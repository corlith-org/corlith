//! Bounds on concurrent image work.
//!
//! Decoding and encoding run on the blocking pool and cannot be interrupted, so how many
//! run, how many wait, and how much of that one requester or one class of requester may
//! hold are all bounded here:
//!
//! * at most `running` jobs run at once, site-wide;
//! * at most `waiting` more wait for a slot, each for at most `wait_millis`; past that a
//!   request is refused at once as busy (`409`), so a burst never builds an unbounded
//!   queue of held connections;
//! * each requester has at most `per_requester` jobs running or waiting. Anonymous
//!   uploaders are told apart by a [`ClientKey`] (their IPv4 address or IPv6 /64), so one
//!   anonymous client at its limit does not lock out the others;
//! * each class has at most its cap running or waiting: all anonymous uploaders together
//!   `anonymous`, all derivative generation (visitors requesting signed derivative URLs)
//!   `derivatives`, all signed-in uploaders together `users`. The caps are kept below
//!   `running`, and `anonymous + derivatives` below it too, so neither one requester nor
//!   one class can hold every slot, and signed-in users always have one.
//!
//! A slot is released when the blocking job finishes, not when the request that started it
//! goes away: a client that disconnects cannot free its slot while the work continues. The
//! caller is answered at the job's deadline plus a short grace at the latest (a watchdog);
//! a job still running then keeps its slot accounted until it really returns, and the
//! image pipeline's cost model ([`crate::image`]) refuses up front any job that could not
//! finish within its deadline, so that does not happen in practice.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use corlith_core::{Error, Result, msg};
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

/// Concurrency limits for image work. [`ImageWork::new`] keeps their shape whatever is
/// configured (see the module documentation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImageWorkLimits {
    /// Jobs running at once, site-wide (at least 3: one requester, one class and the
    /// reserved slot need room).
    pub running: usize,
    /// Jobs waiting for a slot, site-wide.
    pub waiting: usize,
    /// Jobs one requester may have running or waiting (below `running`).
    pub per_requester: usize,
    /// Jobs all anonymous uploaders together may have running or waiting.
    pub anonymous: usize,
    /// Derivative jobs that may be running or waiting.
    pub derivatives: usize,
    /// Jobs all signed-in uploaders together may have running or waiting.
    pub users: usize,
    /// Longest wait for a slot, milliseconds.
    pub wait_millis: u64,
}

impl Default for ImageWorkLimits {
    fn default() -> Self {
        Self {
            running: 4,
            waiting: 8,
            per_requester: 1,
            anonymous: 2,
            derivatives: 1,
            users: 3,
            wait_millis: 30_000,
        }
    }
}

impl ImageWorkLimits {
    /// The same limits with the invariants restored: `running` at least 3, every cap at
    /// least 1 and below `running`, and `anonymous + derivatives` below `running`.
    fn shaped(self) -> Self {
        let running = self.running.max(3);
        let below = running - 1;
        let anonymous = self.anonymous.clamp(1, running - 2);
        Self {
            running,
            per_requester: self.per_requester.clamp(1, below),
            anonymous,
            derivatives: self.derivatives.clamp(1, below - anonymous),
            users: self.users.clamp(1, below),
            ..self
        }
    }
}

/// An anonymous client, as image work tells them apart: an IPv4 address, or the /64 of an
/// IPv6 address (one host usually holds a whole /64). Built from the peer address only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ClientKey {
    Ip(IpAddr),
    /// Every client whose address is not known: one shared key.
    #[default]
    Unknown,
}

impl ClientKey {
    pub fn from_ip(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(_) => Self::Ip(ip),
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => Self::Ip(IpAddr::V4(v4)),
                None => {
                    let [a, b, c, d, ..] = v6.segments();
                    Self::Ip(IpAddr::V6(std::net::Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0)))
                }
            },
        }
    }
}

impl ClientKey {
    /// The wider network the client belongs to: the /24 of an IPv4 address, the /48 of an IPv6
    /// one (`None` for clients whose address is not known: they already share one key).
    pub fn network(&self) -> Option<Self> {
        match self {
            Self::Ip(IpAddr::V4(v4)) => {
                let [a, b, c, _] = v4.octets();
                Some(Self::Ip(IpAddr::V4(std::net::Ipv4Addr::new(a, b, c, 0))))
            }
            Self::Ip(IpAddr::V6(v6)) => {
                let [a, b, c, ..] = v6.segments();
                Some(Self::Ip(IpAddr::V6(std::net::Ipv6Addr::new(
                    a, b, c, 0, 0, 0, 0, 0,
                ))))
            }
            Self::Unknown => None,
        }
    }
}

impl From<IpAddr> for ClientKey {
    fn from(ip: IpAddr) -> Self {
        Self::from_ip(ip)
    }
}

impl From<Option<IpAddr>> for ClientKey {
    fn from(ip: Option<IpAddr>) -> Self {
        ip.map_or(Self::Unknown, Self::from_ip)
    }
}

/// Who image work is done for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Requester {
    /// A signed-in uploader.
    User(Uuid),
    /// An anonymous uploader, by client.
    Anonymous(ClientKey),
    /// Derivative generation (requests for signed derivative URLs and eager generation).
    Derivatives,
}

impl Requester {
    /// The requester of an upload by `owner` (or, anonymously, by `client`).
    pub fn uploader(owner: Option<Uuid>, client: ClientKey) -> Self {
        owner.map_or(Self::Anonymous(client), Self::User)
    }

    pub fn anonymous(client: ClientKey) -> Self {
        Self::Anonymous(client)
    }

    fn class(self) -> Class {
        match self {
            Self::User(_) => Class::Users,
            Self::Anonymous(_) => Class::Anonymous,
            Self::Derivatives => Class::Derivatives,
        }
    }
}

/// A class of requesters, with its own cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Class {
    Users,
    Anonymous,
    Derivatives,
}

/// What is counted: a requester's jobs, and a class's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Counted {
    Requester(Requester),
    Class(Class),
}

/// How long past its deadline a caller waits for a job before it is answered.
pub const WATCHDOG_GRACE: Duration = Duration::from_millis(100);

fn busy() -> Error {
    Error::conflict("image processing is busy; try again shortly")
}

/// The limiter. Cheap to clone; clones share their limits.
#[derive(Debug, Clone)]
pub struct ImageWork {
    limits: ImageWorkLimits,
    running: Arc<Semaphore>,
    waiting: Arc<AtomicUsize>,
    counts: Arc<Mutex<HashMap<Counted, usize>>>,
    abandoned: Arc<AtomicUsize>,
}

/// A requester's (and its class's) claim on one job; released on drop.
#[derive(Debug)]
struct Claim {
    requester: Requester,
    counts: Arc<Mutex<HashMap<Counted, usize>>>,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        for counted in [
            Counted::Requester(self.requester),
            Counted::Class(self.requester.class()),
        ] {
            if let Some(count) = counts.get_mut(&counted) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    counts.remove(&counted);
                }
            }
        }
    }
}

/// A place in the waiting line; released on drop.
#[derive(Debug)]
struct Waiting(Arc<AtomicUsize>);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A job's state between its worker and its caller's watchdog.
const RUNNING: u8 = 0;
const FINISHED: u8 = 1;
const ABANDONED: u8 = 2;

impl ImageWork {
    pub fn new(limits: ImageWorkLimits) -> Self {
        let limits = limits.shaped();
        Self {
            limits,
            running: Arc::new(Semaphore::new(limits.running)),
            waiting: Arc::new(AtomicUsize::new(0)),
            counts: Arc::new(Mutex::new(HashMap::new())),
            abandoned: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn limits(&self) -> ImageWorkLimits {
        self.limits
    }

    /// Jobs `requester` has running or waiting now.
    pub fn in_flight(&self, requester: Requester) -> usize {
        self.counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&Counted::Requester(requester))
            .copied()
            .unwrap_or(0)
    }

    /// Jobs whose caller was answered at the watchdog but which still run (and hold their
    /// slot). Non-zero means a job outran the cost model: report it in health checks.
    pub fn abandoned(&self) -> usize {
        self.abandoned.load(Ordering::SeqCst)
    }

    fn claim(&self, requester: Requester) -> Result<Claim> {
        let class = requester.class();
        let cap = match class {
            Class::Users => self.limits.users,
            Class::Anonymous => self.limits.anonymous,
            Class::Derivatives => self.limits.derivatives,
        };
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let own = counts
            .get(&Counted::Requester(requester))
            .copied()
            .unwrap_or(0);
        let all = counts.get(&Counted::Class(class)).copied().unwrap_or(0);
        if own >= self.limits.per_requester || all >= cap {
            return Err(busy());
        }
        *counts.entry(Counted::Requester(requester)).or_insert(0) += 1;
        *counts.entry(Counted::Class(class)).or_insert(0) += 1;
        Ok(Claim {
            requester,
            counts: Arc::clone(&self.counts),
        })
    }

    async fn slot(&self) -> Result<OwnedSemaphorePermit> {
        if let Ok(permit) = Arc::clone(&self.running).try_acquire_owned() {
            return Ok(permit);
        }
        let waiting = Waiting(Arc::clone(&self.waiting));
        if self.waiting.fetch_add(1, Ordering::SeqCst) >= self.limits.waiting {
            return Err(busy());
        }
        let wait = Duration::from_millis(self.limits.wait_millis);
        let permit = tokio::time::timeout(wait, Arc::clone(&self.running).acquire_owned())
            .await
            .map_err(|_| busy())?
            .map_err(|_| Error::internal("image work is shut down"))?;
        drop(waiting);
        Ok(permit)
    }

    /// Run `job` on the blocking pool for `requester`, within the limits. The caller is
    /// answered when the job returns, or at `deadline` (the job's own budget, from when it
    /// starts running) plus [`WATCHDOG_GRACE`] with a "took too long" error; the job then
    /// keeps its slot until it really returns.
    pub async fn run<T: Send + 'static>(
        &self,
        requester: Requester,
        deadline: Duration,
        job: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let claim = self.claim(requester)?;
        let permit = self.slot().await?;
        let abandoned = Arc::clone(&self.abandoned);
        let state = Arc::new(AtomicU8::new(RUNNING));
        let worker_state = Arc::clone(&state);
        let task = tokio::task::spawn_blocking(move || {
            // Held until the work itself ends, even if the caller stopped waiting.
            let _held = (claim, permit);
            let result = job();
            if worker_state.swap(FINISHED, Ordering::SeqCst) == ABANDONED {
                abandoned.fetch_sub(1, Ordering::SeqCst);
            }
            result
        });
        match tokio::time::timeout(deadline.saturating_add(WATCHDOG_GRACE), task).await {
            Ok(joined) => {
                joined.map_err(|error| Error::internal(format!("image work failed: {error}")))?
            }
            Err(_) => {
                // Counted before it is marked, so the worker never counts down first.
                self.abandoned.fetch_add(1, Ordering::SeqCst);
                if state
                    .compare_exchange(RUNNING, ABANDONED, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    self.abandoned.fetch_sub(1, Ordering::SeqCst);
                }
                tracing::warn!(
                    ?requester,
                    "image work outran its deadline; answering now, the slot stays held until it returns"
                );
                Err(Error::invalid("file", msg!("media-too-slow")))
            }
        }
    }
}

impl Default for ImageWork {
    fn default() -> Self {
        Self::new(ImageWorkLimits::default())
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};
    use std::sync::mpsc;

    use super::*;

    const LONG: Duration = Duration::from_secs(60);

    fn limits(running: usize, waiting: usize) -> ImageWorkLimits {
        ImageWorkLimits {
            running,
            waiting,
            per_requester: 1,
            anonymous: 1,
            derivatives: 1,
            users: running,
            wait_millis: 2_000,
        }
    }

    /// A job that runs until `release` is sent to.
    fn blocking(
        work: &ImageWork,
        requester: Requester,
    ) -> (tokio::task::JoinHandle<Result<()>>, mpsc::Sender<()>) {
        let (release, wait) = mpsc::channel::<()>();
        let work = work.clone();
        let task = tokio::spawn(async move {
            work.run(requester, LONG, move || {
                let _ = wait.recv();
                Ok(())
            })
            .await
        });
        (task, release)
    }

    async fn settle() {
        for _ in 0..50 {
            tokio::task::yield_now().await;
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    fn user(n: u128) -> Requester {
        Requester::User(Uuid::from_u128(n))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn requesters_classes_and_waiting_are_bounded() {
        let work = ImageWork::new(limits(3, 1));
        let (alice, bob, carol) = (user(1), user(2), user(3));
        let (first, release_first) = blocking(&work, alice);
        settle().await;
        assert_eq!(work.in_flight(alice), 1);
        // Alice's second job: over her own limit.
        let refused = work.run(alice, LONG, || Ok(())).await;
        assert!(matches!(refused, Err(Error::Conflict(_))));
        let (second, release_second) = blocking(&work, bob);
        settle().await;
        // The users class (capped at 2 of the 3 slots) is full.
        let full = work.run(carol, LONG, || Ok(())).await;
        assert!(matches!(full, Err(Error::Conflict(_))), "{full:?}");
        // The anonymous class still has its slot.
        let anonymous = Requester::anonymous(ClientKey::Unknown);
        work.run(anonymous, LONG, || Ok(()))
            .await
            .expect("anonymous work runs");
        release_first.send(()).expect("released");
        first.await.expect("joined").expect("ran");
        release_second.send(()).expect("released");
        second.await.expect("joined").expect("ran");
        assert_eq!(work.in_flight(alice), 0);
        assert_eq!(work.in_flight(bob), 0);
        // Errors from the job come back as they are.
        let failed: Result<()> = work
            .run(Requester::Derivatives, LONG, || Err(Error::storage("x")))
            .await;
        assert!(matches!(failed, Err(Error::Storage(_))));
        assert_eq!(
            Requester::uploader(None, ClientKey::Unknown),
            Requester::Anonymous(ClientKey::Unknown)
        );
        assert_eq!(
            Requester::uploader(Some(Uuid::nil()), ClientKey::Unknown),
            user(0)
        );
        assert_eq!(ImageWork::default().limits(), ImageWorkLimits::default());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn waiting_places_are_bounded() {
        let work = ImageWork::new(limits(3, 0));
        let held: Vec<_> = (1..=2).map(|n| blocking(&work, user(n))).collect();
        let anonymous = blocking(&work, Requester::anonymous(ClientKey::Unknown));
        settle().await;
        // Every slot is taken (two users, one anonymous). Derivative work has room in its
        // class, but there is no waiting place: it is refused at once.
        let started = std::time::Instant::now();
        let refused = work.run(Requester::Derivatives, LONG, || Ok(())).await;
        assert!(matches!(refused, Err(Error::Conflict(_))));
        assert!(started.elapsed() < Duration::from_secs(1));
        for (task, release) in held.into_iter().chain([anonymous]) {
            release.send(()).expect("released");
            task.await.expect("joined").expect("ran");
        }
    }

    #[test]
    fn limits_keep_their_shape() {
        let shaped = ImageWork::new(ImageWorkLimits {
            running: 0,
            per_requester: 0,
            anonymous: 0,
            derivatives: 0,
            users: 0,
            ..ImageWorkLimits::default()
        })
        .limits();
        assert_eq!(
            (
                shaped.running,
                shaped.per_requester,
                shaped.anonymous,
                shaped.derivatives,
                shaped.users
            ),
            (3, 1, 1, 1, 1)
        );
        let generous = ImageWork::new(ImageWorkLimits {
            running: 10,
            per_requester: 50,
            anonymous: 50,
            derivatives: 50,
            users: 50,
            ..ImageWorkLimits::default()
        })
        .limits();
        assert_eq!(generous.per_requester, 9);
        assert_eq!(generous.users, 9);
        assert_eq!(generous.anonymous, 8);
        assert_eq!(generous.derivatives, 1);
    }

    #[test]
    fn client_keys_group_ipv6_by_64() {
        let a = ClientKey::from(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 3, 4, 5, 6)));
        let b = ClientKey::from(Some(IpAddr::V6(Ipv6Addr::new(
            0x2001, 0xdb8, 1, 2, 9, 9, 9, 9,
        ))));
        assert_eq!(a, b);
        let v4 = Ipv4Addr::new(192, 0, 2, 1);
        assert_eq!(
            ClientKey::from_ip(IpAddr::V6(v4.to_ipv6_mapped())),
            ClientKey::from_ip(IpAddr::V4(v4))
        );
        assert_eq!(ClientKey::from(None), ClientKey::Unknown);
        assert_eq!(ClientKey::default(), ClientKey::Unknown);
    }

    #[test]
    fn client_networks_are_a_v4_24_and_a_v6_48() {
        let network = |ip: IpAddr| ClientKey::from(ip).network();
        assert_eq!(
            network(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))),
            network(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 200)))
        );
        assert_ne!(
            network(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))),
            network(IpAddr::V4(Ipv4Addr::new(192, 0, 3, 1)))
        );
        assert_eq!(
            network(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 0, 0, 0, 1))),
            network(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 7, 0, 0, 0, 1)))
        );
        assert_ne!(
            network(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 0, 0, 0, 1))),
            network(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 2, 2, 0, 0, 0, 1)))
        );
        assert_eq!(ClientKey::Unknown.network(), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_slot_is_held_until_the_work_ends_even_if_the_caller_leaves() {
        let work = ImageWork::new(ImageWorkLimits {
            wait_millis: 50,
            ..limits(3, 4)
        });
        let (first, release) = blocking(&work, Requester::Derivatives);
        settle().await;
        // The caller gives up; the blocking job still runs and keeps its slot (and its
        // class's only place).
        first.abort();
        settle().await;
        let busy = work.run(Requester::Derivatives, LONG, || Ok(())).await;
        assert!(matches!(busy, Err(Error::Conflict(_))), "{busy:?}");
        release.send(()).expect("released");
        settle().await;
        work.run(Requester::Derivatives, LONG, || Ok(()))
            .await
            .expect("the slot is free again");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_watchdog_answers_at_the_deadline_and_keeps_the_slot_accounted() {
        let work = ImageWork::new(limits(3, 0));
        let (release, wait) = mpsc::channel::<()>();
        let started = std::time::Instant::now();
        let late = work
            .run(user(1), Duration::from_millis(50), move || {
                let _ = wait.recv();
                Ok(())
            })
            .await;
        assert!(matches!(late, Err(Error::Validation(_))), "{late:?}");
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(work.abandoned(), 1);
        assert_eq!(work.in_flight(user(1)), 1, "the slot is still accounted");
        release.send(()).expect("released");
        for _ in 0..200 {
            if work.abandoned() == 0 && work.in_flight(user(1)) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!((work.abandoned(), work.in_flight(user(1))), (0, 0));
    }
}
