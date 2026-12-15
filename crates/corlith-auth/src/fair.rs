//! Fair sharing of password hashing (tenth review A1).
//!
//! The hashing semaphore bounds how many Argon2 computations run at once, but not *who*
//! runs them. Throttle rows only count failures, and a success clears them, so a client that
//! loops a correct password could hold every permit and make every other login, step-up and
//! token redemption answer "busy". The invariant kept here: **no single client, network or
//! account holds more than a bounded share of hashing capacity, whatever the outcome of its
//! attempts.** Every computation names who it is for (a [`HashClaim`]) and, before it hashes:
//!
//! * takes a permit of each of its keys: one key holds at most
//!   [`FairShare::per_key_concurrency`] computations at once (by default a quarter of the
//!   permits, at least one), so the rest of the permits stay with everyone else;
//! * is charged against each key's *rate* budget (computations per minute) when it starts.
//!   Nothing resets that budget, success least of all. A key over its budget is refused
//!   ("busy") only when it would have to wait for a permit, so nobody is ever refused while
//!   hashing has room: the budget decides who gives way under contention, and a legitimate
//!   user, NAT or proxy is never locked out of an idle server.
//!
//! The counts are kept per process and in memory (a key with nothing in flight and nothing
//! in its window is forgotten).

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use crate::throttle;

/// The window of the rate budgets.
pub const FAIR_SHARE_WINDOW: Duration = Duration::from_secs(60);

/// How many keys are kept before forgotten ones are swept (at most once a second).
const SWEEP_AT: usize = 1024;

/// What a claim key stands for; each kind has its own rate budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    Client,
    Network,
    Account,
}

/// Who a password computation is for: its client (address and network) and the account it
/// concerns, when known. Each named key may hold only its share of hashing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HashClaim {
    keys: Vec<(Kind, String)>,
}

impl HashClaim {
    /// A claim with no key: bounded only by the hashing's overall concurrency (trusted
    /// callers such as the command line, and tests).
    pub fn new() -> Self {
        Self::default()
    }

    /// Add the client at `ip` (its address bucket and its network), when known.
    #[must_use]
    pub fn client(mut self, ip: Option<IpAddr>) -> Self {
        if let Some(ip) = ip {
            self.keys.push((Kind::Client, throttle::ip_bucket(ip)));
            self.keys
                .push((Kind::Network, throttle::network_bucket(ip)));
        }
        self
    }

    /// Add the account (or typed identifier) the computation is for, by its throttle key.
    #[must_use]
    pub fn account(mut self, key: impl Into<String>) -> Self {
        self.keys.push((Kind::Account, key.into()));
        self
    }

    /// The keys, sorted and without duplicates (so permits are always taken in one order).
    fn sorted(&self) -> Vec<(Kind, String)> {
        let mut keys = self.keys.clone();
        keys.sort();
        keys.dedup();
        keys
    }
}

/// The bounds of [`HashClaim`] keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FairShare {
    /// Computations one key may hold at once; `0` means a quarter of the hashing's
    /// concurrency, at least one.
    pub per_key_concurrency: usize,
    /// Computations started per [`FAIR_SHARE_WINDOW`] by one client address (bucket) before
    /// it gives way under contention.
    pub per_client_per_minute: usize,
    /// The same for one network (IPv4 /24, IPv6 /48), shared by its clients.
    pub per_network_per_minute: usize,
    /// The same for one account (or typed identifier).
    pub per_account_per_minute: usize,
}

impl Default for FairShare {
    fn default() -> Self {
        Self {
            per_key_concurrency: 0,
            per_client_per_minute: 60,
            per_network_per_minute: 600,
            per_account_per_minute: 30,
        }
    }
}

impl FairShare {
    /// The per-key concurrency for a hashing of `concurrency` permits.
    pub fn share_of(&self, concurrency: usize) -> usize {
        match self.per_key_concurrency {
            0 => (concurrency / 4).max(1),
            share => share.clamp(1, concurrency.max(1)),
        }
    }

    fn budget(&self, kind: Kind) -> usize {
        match kind {
            Kind::Client => self.per_client_per_minute,
            Kind::Network => self.per_network_per_minute,
            Kind::Account => self.per_account_per_minute,
        }
    }
}

#[derive(Debug)]
struct KeyUse {
    permits: Arc<Semaphore>,
    started: VecDeque<Instant>,
}

impl KeyUse {
    fn prune(&mut self, now: Instant) {
        while self
            .started
            .front()
            .is_some_and(|at| now.duration_since(*at) >= FAIR_SHARE_WINDOW)
        {
            self.started.pop_front();
        }
    }
}

#[derive(Debug)]
struct State {
    keys: HashMap<(Kind, String), KeyUse>,
    swept: Instant,
}

/// The per-key permits and rate windows of one hashing (shared by its clones).
#[derive(Debug)]
pub(crate) struct Ledger {
    share: usize,
    bounds: FairShare,
    state: Mutex<State>,
}

impl Ledger {
    pub(crate) fn new(bounds: FairShare, concurrency: usize) -> Self {
        Self {
            share: bounds.share_of(concurrency),
            bounds,
            state: Mutex::new(State {
                keys: HashMap::new(),
                swept: Instant::now(),
            }),
        }
    }

    pub(crate) fn bounds(&self) -> FairShare {
        self.bounds
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        // A panic while holding this lock leaves only counts behind; keep using them.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The semaphore of `key`, created on first use.
    fn semaphore(&self, key: &(Kind, String)) -> Arc<Semaphore> {
        let now = Instant::now();
        let mut state = self.lock();
        if state.keys.len() >= SWEEP_AT && now.duration_since(state.swept) >= Duration::from_secs(1)
        {
            state.swept = now;
            // Only the map holds a forgotten key's semaphore: nobody holds or awaits it.
            state.keys.retain(|_, used| {
                used.prune(now);
                Arc::strong_count(&used.permits) > 1 || !used.started.is_empty()
            });
        }
        let share = self.share;
        let used = state.keys.entry(key.clone()).or_insert_with(|| KeyUse {
            permits: Arc::new(Semaphore::new(share)),
            started: VecDeque::new(),
        });
        Arc::clone(&used.permits)
    }

    /// Whether any of `keys` has spent its rate budget in the current window.
    fn over_budget(&self, keys: &[(Kind, String)]) -> bool {
        let now = Instant::now();
        let mut state = self.lock();
        keys.iter().any(|key| {
            state.keys.get_mut(key).is_some_and(|used| {
                used.prune(now);
                used.started.len() >= self.bounds.budget(key.0)
            })
        })
    }

    /// Charge one started computation to each of `keys`.
    fn charge(&self, keys: &[(Kind, String)]) {
        let now = Instant::now();
        let mut state = self.lock();
        for key in keys {
            if let Some(used) = state.keys.get_mut(key) {
                used.prune(now);
                used.started.push_back(now);
                // A key never needs more history than its budget (and one over it).
                let keep = self.bounds.budget(key.0).saturating_add(1);
                while used.started.len() > keep {
                    used.started.pop_front();
                }
            }
        }
    }
}

/// What a computation holds while it runs: its keys' permits and one of the hashing's.
#[derive(Debug)]
pub(crate) struct Admitted {
    _keys: Vec<tokio::sync::OwnedSemaphorePermit>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

/// Why a computation was not admitted.
pub(crate) enum Refused {
    /// No permit came free in time, or a key over its budget would have had to wait.
    Busy,
    /// The hashing semaphore is closed.
    Closed(String),
}

/// Admit one computation for `claim`: its keys' permits, then a hashing permit, all by
/// `deadline`; a key over its rate budget is refused instead of waiting for the latter.
pub(crate) async fn admit(
    ledger: &Ledger,
    permits: &Arc<Semaphore>,
    claim: &HashClaim,
    deadline: tokio::time::Instant,
) -> Result<Admitted, Refused> {
    let keys = claim.sorted();
    let mut held = Vec::with_capacity(keys.len());
    for key in &keys {
        let semaphore = ledger.semaphore(key);
        let permit = tokio::time::timeout_at(deadline, semaphore.acquire_owned())
            .await
            .map_err(|_| Refused::Busy)?
            .map_err(|error| Refused::Closed(error.to_string()))?;
        held.push(permit);
    }
    let permit = match Arc::clone(permits).try_acquire_owned() {
        Ok(permit) => permit,
        Err(tokio::sync::TryAcquireError::Closed) => {
            return Err(Refused::Closed("closed".to_owned()));
        }
        Err(tokio::sync::TryAcquireError::NoPermits) => {
            if ledger.over_budget(&keys) {
                return Err(Refused::Busy);
            }
            tokio::time::timeout_at(deadline, Arc::clone(permits).acquire_owned())
                .await
                .map_err(|_| Refused::Busy)?
                .map_err(|error| Refused::Closed(error.to_string()))?
        }
    };
    ledger.charge(&keys);
    Ok(Admitted {
        _keys: held,
        _permit: permit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_share_is_a_quarter_and_at_least_one() {
        let bounds = FairShare::default();
        assert_eq!(bounds.share_of(1), 1);
        assert_eq!(bounds.share_of(2), 1);
        assert_eq!(bounds.share_of(16), 4);
        let explicit = FairShare {
            per_key_concurrency: 9,
            ..FairShare::default()
        };
        assert_eq!(explicit.share_of(4), 4);
    }

    #[test]
    fn a_client_claim_names_its_address_and_its_network() {
        let claim = HashClaim::new()
            .client(Some("198.51.100.7".parse().expect("an address")))
            .account("user:x")
            .account("user:x");
        let keys = claim.sorted();
        assert_eq!(keys.len(), 3, "{keys:?}");
        assert!(HashClaim::new().client(None).sorted().is_empty());
    }

    #[tokio::test]
    async fn a_key_over_budget_gives_way_only_under_contention() {
        let bounds = FairShare {
            per_key_concurrency: 1,
            per_account_per_minute: 2,
            ..FairShare::default()
        };
        let ledger = Ledger::new(bounds, 1);
        let permits = Arc::new(Semaphore::new(1));
        let claim = HashClaim::new().account("user:a");
        let soon = || tokio::time::Instant::now() + Duration::from_millis(50);
        // Uncontended: admitted past the budget.
        for _ in 0..4 {
            assert!(admit(&ledger, &permits, &claim, soon()).await.is_ok());
        }
        // Contended: the key over its budget gives way at once; another key waits its turn.
        let holder = admit(&ledger, &permits, &HashClaim::new(), soon()).await;
        assert!(holder.is_ok());
        assert!(matches!(
            admit(&ledger, &permits, &claim, soon()).await,
            Err(Refused::Busy)
        ));
        let other = HashClaim::new().account("user:b");
        let waiting = tokio::spawn({
            let permits = Arc::clone(&permits);
            async move {
                let ledger = Ledger::new(bounds, 1);
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                admit(&ledger, &permits, &other, deadline).await.is_ok()
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        drop(holder);
        assert!(waiting.await.expect("joins"));
    }
}
