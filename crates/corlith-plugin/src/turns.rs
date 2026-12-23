//! Turns at the site's database, for the host calls of plugins ([`crate::admission`], "Turns").
//!
//! A turn stands for a connection. How they are given:
//!
//! * There are [`Limits::max_database_calls`](crate::Limits::max_database_calls) in all, fewer
//!   than the site has connections. Each class of principal may hold a quarter of them, at least
//!   one; calls for the system count to the administrators' quarter, but never take all of it.
//! * One turn is out of everybody's reach but administrators'. With a single turn in all there is
//!   none to spare: then they are next.
//! * **Between plugins turns are shared, not first come, first served.** The next goes to the
//!   plugin that holds the fewest of that class, and among equals to the one that has waited
//!   longest since its last. So while another plugin waits nobody is given a second one.
//! * **One is kept free for a call that goes on.** A call that had a turn mostly wants another. While
//!   it runs and its plugin holds none of the class, no other plugin is given a second one if that
//!   were the last: else a call would wait for a slow plugin's statements at each of its own.
//! * One plugin holds at most half of all turns, and always one for each class of visitors where
//!   there are enough, not counting what administrators ask of it.
//! * A call that gives up leaves a statement at work on its connection. Its turn is then *left
//!   behind* until that has ended: it counts to the whole and to the plugin's half, no longer to
//!   the class, and its plugin is given no other of that class meanwhile.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use corlith_core::{Error, Identifier, Result};
use tokio::sync::oneshot;

use crate::admission::PrincipalClass;

/// The class, as a holder's place in the rules above.
fn index(class: PrincipalClass) -> usize {
    match class {
        PrincipalClass::Anonymous => 0,
        PrincipalClass::Unattributed => 1,
        PrincipalClass::Authenticated => 2,
        PrincipalClass::System => 3,
        PrincipalClass::Administrator => 4,
    }
}

const SYSTEM: usize = 3;
const ADMINISTRATOR: usize = 4;

/// How long a call in the queue has waited for what **other** plugins hold. What its own plugin
/// holds is its own doing: only while there would be a turn for it without the others does time
/// count.
#[derive(Debug, Default)]
pub(crate) struct Behind(Mutex<(Duration, Option<Instant>)>);

impl Behind {
    /// Whether others keep it waiting from now on.
    fn others(&self, waiting: bool) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(since) = state.1.take() {
            state.0 += since.elapsed();
        }
        state.1 = waiting.then(Instant::now);
    }

    /// The call waits no longer: how long it was.
    pub(crate) fn end(&self) -> Duration {
        self.others(false);
        self.0.lock().unwrap_or_else(PoisonError::into_inner).0
    }
}

#[derive(Debug, Clone)]
struct Holder {
    number: u64,
    plugin: Identifier,
    class: usize,
    left_behind: bool,
}

struct Waiter {
    number: u64,
    plugin: Identifier,
    class: usize,
    behind_others: Arc<Behind>,
    give: oneshot::Sender<Turn>,
}

/// A call that has had a turn, and goes on.
struct Staying {
    number: u64,
    plugin: Identifier,
    class: usize,
}

#[derive(Default)]
struct State {
    staying: Vec<Staying>,
    holders: Vec<Holder>,
    /// In the order they came.
    waiting: Vec<Waiter>,
    /// When each plugin was last given a turn, counted in turns.
    last: HashMap<Identifier, u64>,
    count: u64,
}

pub(crate) struct Turns {
    all: usize,
    state: Mutex<State>,
}

/// A turn, given back when dropped.
pub(crate) struct Turn {
    turns: Arc<Turns>,
    number: u64,
}

/// That a call goes on, until dropped.
pub(crate) struct Stay {
    turns: Arc<Turns>,
    number: u64,
}

impl Drop for Stay {
    fn drop(&mut self) {
        let number = self.number;
        self.turns.lock().staying.retain(|s| s.number != number);
        self.turns.serve();
    }
}

/// A place in the queue, given up when dropped.
struct Queued<'a> {
    turns: &'a Turns,
    number: u64,
}

impl Drop for Queued<'_> {
    fn drop(&mut self) {
        let number = self.number;
        self.turns.lock().waiting.retain(|w| w.number != number);
    }
}

impl Turns {
    pub(crate) fn new(all: usize) -> Arc<Self> {
        Arc::new(Self {
            all: all.max(1),
            state: Mutex::new(State::default()),
        })
    }

    /// How many turns one class may hold, of `all`.
    pub(crate) fn of_a_class(all: usize) -> usize {
        (all / 4).max(1)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Note that a call of `plugin` for `class` that has a turn goes on after it.
    pub(crate) fn stay(self: &Arc<Self>, plugin: &Identifier, class: PrincipalClass) -> Stay {
        let mut state = self.lock();
        state.count += 1;
        let number = state.count;
        state.staying.push(Staying {
            number,
            plugin: plugin.clone(),
            class: index(class),
        });
        Stay {
            turns: Arc::clone(self),
            number,
        }
    }

    /// A turn for a call of `plugin` for `class`. `behind_others` counts how long it waits because
    /// of what other plugins hold.
    pub(crate) async fn take(
        self: &Arc<Self>,
        plugin: &Identifier,
        class: PrincipalClass,
        behind_others: &Arc<Behind>,
    ) -> Result<Turn> {
        let (give, given) = oneshot::channel();
        let class = index(class);
        let number = {
            let mut state = self.lock();
            state.count += 1;
            let number = state.count;
            state.waiting.push(Waiter {
                number,
                plugin: plugin.clone(),
                class,
                behind_others: Arc::clone(behind_others),
                give,
            });
            number
        };
        let queued = Queued {
            turns: self,
            number,
        };
        self.serve();
        let turn = given.await.map_err(Error::internal);
        drop(queued);
        turn
    }

    /// Whether `class` holds fewer than it may.
    fn class_has_room(&self, holders: &[Holder], class: usize) -> bool {
        let held = |class: usize| {
            let of_class = |h: &&Holder| h.class == class && !h.left_behind;
            holders.iter().filter(of_class).count()
        };
        let quarter = Self::of_a_class(self.all);
        match class {
            // Their quarter is one and the same, the last of it the administrators' own.
            ADMINISTRATOR if quarter > 1 => held(ADMINISTRATOR) + held(SYSTEM) < quarter,
            SYSTEM if quarter > 1 => {
                held(ADMINISTRATOR) + held(SYSTEM) < quarter && held(SYSTEM) < quarter - 1
            }
            class => held(class) < quarter,
        }
    }

    /// Whether any turn is left that `class` may have.
    fn whole_has_room(&self, holders: &[Holder], class: usize) -> bool {
        let others = holders.iter().filter(|h| h.class != ADMINISTRATOR);
        let in_reach = class == ADMINISTRATOR || self.all == 1 || others.count() < self.all - 1;
        in_reach && holders.len() < self.all
    }

    /// Whether `plugin` may be given one more of `class`, as far as it goes for itself. What its
    /// visitors make it hold never keeps an administrator waiting.
    fn may_hold(&self, holders: &[Holder], plugin: &Identifier, class: usize) -> bool {
        let own = || holders.iter().filter(|h| h.plugin == *plugin);
        let share = (self.all / 2).max((self.all - 1).clamp(1, 3));
        let half = class == ADMINISTRATOR || own().count() < share;
        half && !own().any(|h| h.class == class && h.left_behind)
    }

    /// Whether there is a turn of `class` for `plugin` beside what `holders` hold.
    fn has_turn_for(&self, holders: &[Holder], plugin: &Identifier, class: usize) -> bool {
        self.class_has_room(holders, class)
            && self.whole_has_room(holders, class)
            && self.may_hold(holders, plugin, class)
    }

    /// Whether a turn for `waiter`, whose plugin holds one already, leaves one for each other
    /// plugin whose call goes on and that holds none.
    fn leaves_one(&self, state: &State, waiter: &Waiter) -> bool {
        let mut holders = state.holders.clone();
        holders.push(Holder {
            number: waiter.number,
            plugin: waiter.plugin.clone(),
            class: waiter.class,
            left_behind: false,
        });
        state
            .staying
            .iter()
            .filter(|call| call.class == waiter.class && call.plugin != waiter.plugin)
            .filter(|call| {
                let theirs = |h: &Holder| h.plugin == call.plugin && h.class == call.class;
                !state.holders.iter().any(theirs)
            })
            .all(|call| self.has_turn_for(&holders, &call.plugin, call.class))
    }

    /// Give every turn that can be given now.
    fn serve(self: &Arc<Self>) {
        // Those whose call is gone: dropped, and so given back, once the lock is.
        let mut unwanted = Vec::new();
        let mut state = self.lock();
        while let Some(at) = self.next(&state) {
            let waiter = state.waiting.remove(at);
            state.count += 1;
            let count = state.count;
            state.last.insert(waiter.plugin.clone(), count);
            state.holders.push(Holder {
                number: waiter.number,
                plugin: waiter.plugin,
                class: waiter.class,
                left_behind: false,
            });
            let turn = Turn {
                turns: Arc::clone(self),
                number: waiter.number,
            };
            unwanted.extend(waiter.give.send(turn).err());
        }
        for waiter in &state.waiting {
            let own = |h: &&Holder| h.plugin == waiter.plugin;
            let own: Vec<Holder> = state.holders.iter().filter(own).cloned().collect();
            let others = self.has_turn_for(&own, &waiter.plugin, waiter.class);
            waiter.behind_others.others(others);
        }
        drop(state);
        drop(unwanted);
    }

    /// Who is next, as a place in the queue.
    fn next(&self, state: &State) -> Option<usize> {
        let held = |waiter: &Waiter| {
            let same = |h: &&Holder| h.plugin == waiter.plugin && h.class == waiter.class;
            state.holders.iter().filter(same).count()
        };
        let can = |(_, waiter): &(usize, &Waiter)| {
            self.has_turn_for(&state.holders, &waiter.plugin, waiter.class)
                && (held(waiter) == 0 || self.leaves_one(state, waiter))
        };
        let order = |(_, waiter): &(usize, &Waiter)| {
            let last = state.last.get(&waiter.plugin).copied().unwrap_or_default();
            (
                waiter.class != ADMINISTRATOR,
                held(waiter),
                last,
                waiter.number,
            )
        };
        let next = state
            .waiting
            .iter()
            .enumerate()
            .filter(can)
            .min_by_key(order);
        next.map(|(at, _)| at)
    }
}

impl Turn {
    /// The call is gone, its statement is not.
    pub(crate) fn leave_behind(&self) {
        let mut state = self.turns.lock();
        for holder in &mut state.holders {
            if holder.number == self.number {
                holder.left_behind = true;
            }
        }
        drop(state);
        self.turns.serve();
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let number = self.number;
        self.turns.lock().holders.retain(|h| h.number != number);
        self.turns.serve();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PrincipalClass::{Administrator, Anonymous, Authenticated, System, Unattributed};

    /// Asks for turns without waiting: what is given at once, or later, is seen by polling.
    struct Asked {
        turn: tokio::task::JoinHandle<Turn>,
        behind_others: Arc<Behind>,
    }

    async fn ask(turns: &Arc<Turns>, plugin: &str, class: PrincipalClass) -> Asked {
        let behind_others = Arc::new(Behind::default());
        let (turns, plugin) = (Arc::clone(turns), Identifier::new(plugin).expect("id"));
        let flag = Arc::clone(&behind_others);
        let take = async move { turns.take(&plugin, class, &flag).await.expect("a turn") };
        let turn = tokio::spawn(take);
        settle().await;
        Asked {
            turn,
            behind_others,
        }
    }

    async fn settle() {
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }

    impl Asked {
        fn served(&self) -> bool {
            self.turn.is_finished()
        }
        fn behind_others(&self) -> bool {
            let state = self.behind_others.0.lock().expect("whole");
            state.1.is_some() || !state.0.is_zero()
        }
        async fn give_back(self) {
            drop(self.turn.await.expect("joined"));
            settle().await;
        }
    }

    #[tokio::test]
    async fn plugins_take_turns_and_nobody_gets_a_second_while_another_waits() {
        let turns = Turns::new(8);
        let (one, two) = (
            ask(&turns, "busy", Anonymous).await,
            ask(&turns, "busy", Anonymous).await,
        );
        assert!(one.served() && two.served(), "alone it has both");
        let (third, fourth) = (
            ask(&turns, "busy", Anonymous).await,
            ask(&turns, "busy", Anonymous).await,
        );
        assert!(!third.served() && !third.behind_others(), "its own load");
        let other = ask(&turns, "other", Anonymous).await;
        assert!(!other.served() && other.behind_others());
        one.give_back().await;
        assert!(other.served() && !third.served(), "though it came later");
        let again = ask(&turns, "other", Anonymous).await;
        two.give_back().await;
        assert!(third.served() && !again.served(), "one each");
        assert!(again.behind_others());
        third.give_back().await;
        // Each holds what the other does not: whoever waited longer since its last.
        assert!(fourth.served() && !again.served());
        other.give_back().await;
        assert!(again.served());
    }

    /// AP7: what a plugin waits for its own calls is not counted, before or after another came by.
    #[tokio::test]
    async fn only_the_time_behind_others_counts() {
        const LONG: Duration = Duration::from_millis(60);
        let turns = Turns::new(8);
        let (one, two) = (
            ask(&turns, "a", Anonymous).await,
            ask(&turns, "a", Anonymous).await,
        );
        let waits = ask(&turns, "a", Anonymous).await;
        std::thread::sleep(LONG);
        assert!(!waits.behind_others(), "its own two");
        assert_eq!(waits.behind_others.end(), Duration::ZERO);
        let next = ask(&turns, "b", Anonymous).await;
        std::thread::sleep(LONG);
        one.give_back().await;
        assert!(next.served() && next.behind_others.end() >= LONG);
        // Now one of the two is another's.
        assert!(!waits.served() && waits.behind_others());
        two.give_back().await;
        assert!(waits.served());
    }

    #[tokio::test]
    async fn one_is_kept_for_a_call_that_goes_on() {
        let turns = Turns::new(8);
        let (one, two) = (
            ask(&turns, "slow", Anonymous).await,
            ask(&turns, "slow", Anonymous).await,
        );
        let (third, fourth) = (
            ask(&turns, "slow", Anonymous).await,
            ask(&turns, "slow", Anonymous).await,
        );
        let first = ask(&turns, "other", Anonymous).await;
        one.give_back().await;
        assert!(first.served());
        let goes_on = turns.stay(&Identifier::new("other").expect("id"), Anonymous);
        first.give_back().await;
        assert!(!third.served(), "it would be the last");
        let second = ask(&turns, "other", Anonymous).await;
        assert!(second.served(), "at once");
        second.give_back().await;
        two.give_back().await;
        assert!(third.served() && !fourth.served(), "one it may have");
        drop(goes_on);
        settle().await;
        assert!(fourth.served(), "the call is over");
    }

    #[tokio::test]
    async fn an_administrator_has_a_turn_at_every_size_that_has_two() {
        for all in 2..=12 {
            let turns = Turns::new(all);
            let mut held = Vec::new();
            for plugin in ["a", "b", "c", "d", "e", "f"] {
                for class in [Anonymous, Unattributed, Authenticated, System] {
                    held.push(ask(&turns, plugin, class).await);
                }
            }
            let given = held.iter().filter(|asked| asked.served()).count();
            assert!(given < all, "{all}: {given}");
            // Also of the plugin whose visitors are waiting.
            assert!(ask(&turns, "a", Administrator).await.served(), "{all}");
        }
        // The only one there is: next in the queue.
        let turns = Turns::new(1);
        let first = ask(&turns, "a", Anonymous).await;
        let (visitor, administrator) = (
            ask(&turns, "b", Anonymous).await,
            ask(&turns, "c", Administrator).await,
        );
        first.give_back().await;
        assert!(administrator.served() && !visitor.served());
    }

    #[test]
    fn a_site_shares_what_connections_it_can_spare() {
        let turns = |connections| {
            let limits = crate::Limits::default().sharing_connections(connections);
            limits.max_database_calls
        };
        let shared: Vec<usize> = [1, 2, 3, 4, 5, 6, 10, 20].map(turns).to_vec();
        assert_eq!(shared, [1, 1, 2, 4, 4, 4, 8, 16]);
        let enough = crate::Limits::ENOUGH_CONNECTIONS;
        assert!(turns(enough) > 1 && turns(enough - 1) == 1);
    }

    #[tokio::test]
    async fn the_system_never_takes_the_administrators_turn() {
        let turns = Turns::new(8);
        let (one, two) = (
            ask(&turns, "a", System).await,
            ask(&turns, "b", System).await,
        );
        assert!(one.served() && !two.served());
        assert!(ask(&turns, "a", Administrator).await.served());
    }

    #[tokio::test]
    async fn one_plugin_holds_at_most_half() {
        let turns = Turns::new(8);
        let mut held = Vec::new();
        for class in [Anonymous, Unattributed, Authenticated, System] {
            held.push(ask(&turns, "a", class).await);
            held.push(ask(&turns, "a", class).await);
        }
        assert_eq!(held.iter().filter(|asked| asked.served()).count(), 4);
        assert!(ask(&turns, "b", Authenticated).await.served());
        assert!(ask(&turns, "a", Administrator).await.served());
    }

    #[tokio::test]
    async fn what_is_left_behind_frees_the_class_for_others_only() {
        let turns = Turns::new(8);
        let mut left = Vec::new();
        for asked in [
            ask(&turns, "stuck", Anonymous).await,
            ask(&turns, "stuck", Anonymous).await,
        ] {
            left.push(asked.turn.await.expect("joined"));
        }
        for turn in &left {
            turn.leave_behind();
        }
        let others = [
            ask(&turns, "b", Anonymous).await,
            ask(&turns, "c", Anonymous).await,
        ];
        assert!(others.iter().all(Asked::served));
        let own = ask(&turns, "stuck", Anonymous).await;
        for other in others {
            other.give_back().await;
        }
        assert!(!own.served(), "its statements are still at work");
        left.clear();
        settle().await;
        assert!(own.served());
    }

    /// Calls that give up in the queue, or as they are served, leave nothing behind.
    #[tokio::test]
    async fn who_gives_up_leaves_no_trace() {
        let turns = Turns::new(1);
        let first = ask(&turns, "a", Anonymous).await;
        for _ in 0..3 {
            ask(&turns, "b", Anonymous).await.turn.abort();
        }
        settle().await;
        assert!(turns.lock().waiting.is_empty());
        let last = ask(&turns, "c", Anonymous).await;
        first.give_back().await;
        assert!(last.served());
        last.give_back().await;
        assert!(turns.lock().holders.is_empty());
    }
}
