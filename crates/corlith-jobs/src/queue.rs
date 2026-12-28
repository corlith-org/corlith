//! The queue: enqueueing, claiming, the state transitions of a claimed job, lease
//! renewal and recovery, and running one claimed job.
//!
//! **Claim protocol.** One transaction per claim:
//!
//! 1. Choose and lock up to `n` due jobs (`state = 'pending' AND queue = ? AND run_at <= now`)
//!    with `FOR UPDATE SKIP LOCKED`: by priority, due time and id, in a queue packages share the
//!    producers in turn (the `claim` module). Postgres, MySQL 8.4 and
//!    MariaDB 11.4 skip rows another claimer has locked, so concurrent workers never wait on
//!    each other or take the same row. SQLite has no row locks (sea-query renders no
//!    locking clause there); the transaction is `BEGIN IMMEDIATE`, which holds the
//!    database's single write lock, so claims are serial and the busy timeout makes a
//!    second claimer wait instead of failing. What a paused queue holds back is not chosen.
//! 2. `UPDATE … SET state = 'running', lease_token = <new>, lease_expires_at = now + lease,
//!    attempts = attempts + 1 WHERE id IN (…) AND state = 'pending'` — the state guard is
//!    a compare-and-swap, so even without row locks a row is claimed once.
//! 3. Read back the rows holding the new token; commit.
//!
//! Every later transition (success, failure, release, heartbeat) is an `UPDATE … WHERE id
//! = ? AND lease_token = ? AND state = 'running'`: a worker whose lease expired and was
//! recovered by another one matches no row and its result is dropped. Delivery is
//! therefore at least once, never concurrently twice while leases are honoured: a lease is
//! renewed by heartbeats every [`WorkerConfig::heartbeat`](crate::WorkerConfig) and a
//! worker that fails to renew aborts its handler.
//!
//! **A cancellation that was acknowledged holds.** `cancel_requested` is only ever set on a running
//! job, and only [`Jobs::retry`] clears it. Every transition but success asks for it in its own
//! `WHERE`: a job somebody asked to cancel is not put back, whoever puts it back and why, but ends
//! cancelled ([`Jobs::give_up`], [`Jobs::recover_expired`]). One that waits with the flag (an older
//! version put it back) ends cancelled when it is claimed.

use std::collections::HashMap;
use std::fmt;
use std::future::{Future, pending};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use corlith_core::hooks::{acting_as, acting_class};
use corlith_core::{Error, HookBus, Result};
use corlith_db::sea_query::{
    Asterisk, Expr, ExprTrait, Func, Nullable, Order, Query, UpdateStatement, Value as SqlValue,
};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Timestamp, Tx, insert_ignore};
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

use crate::attempts::{self, AttemptOutcome, Failure};
use crate::backoff::Backoff;
use crate::clock::{self, Clock, SystemClock, TimeSource};
use crate::hooks;
use crate::job::{
    Effects, Enqueued, ErasedHandler, Handler, Job, JobContext, JobError, JobState, NewJob,
    Producer, ProducerMint, Quota, Typed, check_type,
};
use crate::metrics::{Counter, Metrics};
use crate::redact::bound_error;
use crate::schedule::Schedule;

pub(crate) const TABLE: &str = "jobs";

/// Defaults for jobs and limits for everyone.
#[derive(Debug, Clone, PartialEq)]
pub struct JobsConfig {
    /// Attempts before a job is dead, unless the job says otherwise.
    pub max_attempts: u32,
    /// Wall-clock limit of one attempt, unless the job says otherwise.
    pub timeout: Duration,
    /// Delay between attempts.
    pub backoff: Backoff,
    /// Largest serialized payload anyone may enqueue.
    pub max_payload_bytes: usize,
    /// The quota of every package (sandboxed producer) without one of its own
    /// ([`Jobs::set_quota`]).
    pub package_quota: Quota,
    /// The quota of every module without one of its own: a bound on its unfinished jobs, so
    /// no module (or a client driving one) can grow the queue without limit. Per-client
    /// admission belongs in front of it (as `corlith-mail` does), so one client cannot
    /// fill it for everyone.
    pub module_quota: Quota,
    /// The queue every package's jobs go to, whatever queue they ask for, so a package can
    /// never fill or outrank a core queue (`mail`). Workers must serve it for package jobs
    /// to run.
    pub package_queue: String,
    /// Other queues packages share ([`Quota::queue`]), whose producers take turns as in
    /// `package_queue`.
    pub shared_queues: Vec<String>,
    /// Queues nobody may pause.
    pub never_paused: Vec<String>,
}

impl Default for JobsConfig {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            timeout: Duration::from_secs(300),
            backoff: Backoff::default(),
            max_payload_bytes: 256 * 1024,
            package_quota: Quota::default(),
            module_quota: Quota::MODULE,
            package_queue: PACKAGE_QUEUE.to_owned(),
            shared_queues: Vec::new(),
            never_paused: Vec::new(),
        }
    }
}

/// The default [`JobsConfig::package_queue`].
pub const PACKAGE_QUEUE: &str = "packages";
/// Most attempts any job may have, whatever it asks for (a retry storm bound).
pub const MAX_ATTEMPTS_LIMIT: u32 = 100;
/// Shortest delay of a deferral or `RetryAfter`, so no handler can spin a worker (and the
/// database) in a hot loop.
pub const MIN_RETRY_DELAY: Duration = Duration::from_secs(1);
/// Longest delay a handler's `RetryAfter` or deferral may ask for.
pub const MAX_RETRY_DELAY: Duration = Duration::from_secs(24 * 3600);

/// The jobs system: registry of handlers and schedules, and every operation on the queue.
/// Cheap to clone; clones share everything.
#[derive(Clone)]
pub struct Jobs {
    inner: Arc<Inner>,
}

struct Inner {
    db: Db,
    /// This instance's wall clock (only samples schedule ticks at registration).
    clock: Arc<dyn Clock>,
    /// Every stored or compared time: the database server's clock.
    time: TimeSource,
    config: JobsConfig,
    hooks: Option<Arc<HookBus>>,
    handlers: RwLock<HashMap<&'static str, Registered>>,
    /// The id of the one mint whose producers this system accepts.
    mint: u64,
    pub(crate) schedules: RwLock<Vec<Arc<Schedule>>>,
    quotas: RwLock<HashMap<String, Quota>>,
    metrics: Metrics,
    wake: Notify,
    /// How many of the next claims the storage gives up half-way: in this crate's own tests only,
    /// for no database deadlocks on demand.
    #[cfg(test)]
    claims_given_up: std::sync::atomic::AtomicU32,
}

impl fmt::Debug for Jobs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let handlers: Vec<&str> = read(&self.inner.handlers).keys().copied().collect();
        f.debug_struct("Jobs")
            .field("backend", &self.inner.db.backend())
            .field("handlers", &handlers)
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

fn read<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

fn write<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

/// Builds a [`Jobs`] with a non-default configuration, clock or hook bus.
#[derive(Debug)]
pub struct JobsBuilder {
    db: Db,
    config: JobsConfig,
    clock: Arc<dyn Clock>,
    time: Option<TimeSource>,
    hooks: Option<Arc<HookBus>>,
}

impl JobsBuilder {
    pub fn config(mut self, config: JobsConfig) -> Self {
        self.config = config;
        self
    }

    /// This instance's wall clock (default: the system clock). It decides nothing other
    /// instances rely on: leases, run times and schedule ticks use the database's clock.
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Replace the database's clock with `clock` for everything (tests only: feature
    /// `testing`), so a test can move time.
    #[cfg(any(test, feature = "testing"))]
    pub fn manual_time(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = Arc::clone(&clock);
        self.time = Some(TimeSource::Manual(clock));
        self
    }

    /// Fire the lifecycle hooks ([`hooks`](crate::hooks)) on `bus`.
    pub fn hooks(mut self, bus: Arc<HookBus>) -> Self {
        self.hooks = Some(bus);
        self
    }

    /// The jobs system, and the one [`ProducerMint`] that creates producers for it: the
    /// host keeps the mint and hands out [`Producer`]s.
    pub fn build(self) -> (Jobs, ProducerMint) {
        let time = self
            .time
            .unwrap_or_else(|| TimeSource::Database(self.db.clone()));
        let mint = ProducerMint::new();
        let jobs = Jobs {
            inner: Arc::new(Inner {
                db: self.db,
                clock: self.clock,
                time,
                config: self.config,
                hooks: self.hooks,
                handlers: RwLock::default(),
                mint: mint.id(),
                schedules: RwLock::default(),
                quotas: RwLock::default(),
                metrics: Metrics::default(),
                wake: Notify::new(),
                #[cfg(test)]
                claims_given_up: std::sync::atomic::AtomicU32::new(0),
            }),
        };
        (jobs, mint)
    }
}

/// A registered handler and who may enqueue its type.
#[derive(Clone)]
struct Registered {
    handler: Arc<dyn ErasedHandler>,
    /// Registered with [`Jobs::register_package_type`]: packages granted the type may
    /// enqueue it. Otherwise it is a core type, enqueued only by modules.
    packages: bool,
    /// Its jobs wait while their queue is paused, and the queue they go to by default.
    waits: bool,
    queue: &'static str,
}

/// A job a worker has claimed: what it needs to run it and to report back.
#[derive(Clone)]
pub(crate) struct Claimed {
    pub id: Uuid,
    pub job_type: String,
    pub queue: String,
    pub payload: Value,
    /// This attempt, from 1.
    pub attempt: u32,
    pub max_attempts: u32,
    pub timeout: Duration,
    pub sensitive: bool,
    pub producer: String,
    pub token: Uuid,
    /// Who claimed it, and when by the database's clock.
    pub worker: String,
    pub started_at: Timestamp,
    /// This process's monotonic time just before the claim was sent: the lease cannot have
    /// started earlier, so `claimed_at + lease` is never later than the stored expiry.
    pub claimed_at: tokio::time::Instant,
}

impl fmt::Debug for Claimed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Claimed")
            .field("id", &self.id)
            .field("job_type", &self.job_type)
            .field("attempt", &self.attempt)
            .finish_non_exhaustive()
    }
}

#[derive(sqlx::FromRow)]
struct ClaimRow {
    id: Uuid,
    job_type: String,
    queue: String,
    payload: Option<Json<Value>>,
    attempts: i32,
    max_attempts: i32,
    timeout_ms: i64,
    sensitive: bool,
    producer: String,
    cancel_requested: bool,
}

/// A running job whose lease ran out.
#[derive(sqlx::FromRow)]
struct ExpiredRow {
    id: Uuid,
    lease_token: Option<Uuid>,
    locked_by: Option<String>,
    attempts: i32,
    max_attempts: i32,
    cancel_requested: bool,
    sensitive: bool,
    started_at: Option<Timestamp>,
}

/// How an attempt ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    Succeeded,
    Failed(JobError),
    Panicked,
    TimedOut,
    Cancelled,
    /// Another worker took the job over; nothing is written.
    LeaseLost,
    /// Handed back unfinished (shutdown); the attempt does not count.
    Released,
}

/// What [`Jobs::heartbeat`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Beat {
    Alive,
    CancelRequested,
    Lost,
}

/// How one claimed job is supervised while it runs.
#[derive(Debug, Clone, Default)]
pub(crate) struct Supervision {
    /// Renew the lease this often, for this long. `None`: no heartbeats (inline runner).
    pub heartbeat: Option<(Duration, Duration)>,
    /// Becomes `true` when unfinished jobs must be handed back now.
    pub release: Option<watch::Receiver<bool>>,
}

/// Tries of a self-contained write that failed with a storage error (deadlock, busy), and
/// the first pause between them (doubling).
const STORAGE_ATTEMPTS: u32 = 5;
const RETRY_DELAY: Duration = Duration::from_millis(10);
/// How long a handler gets to stop by itself after cancellation is requested.
const CANCEL_GRACE: Duration = Duration::from_secs(5);
/// When this instance has no handler for a claimed job's type (a rolling deploy), the job is
/// put back for this long without counting the attempt.
const UNKNOWN_TYPE_DEFER: Duration = Duration::from_secs(60);
/// The principal class of what a job does ([`acting_as`]).
const SYSTEM: &str = "system";
/// How many jobs whose lease ran out are read at a time.
const RECOVERY_BATCH: u64 = 200;
const LEASE_EXPIRED: &str = "the worker stopped renewing its lease (crashed or stalled)";

impl Jobs {
    /// A jobs system on `db` with the default configuration and database time, and its
    /// [`ProducerMint`].
    pub fn new(db: Db) -> (Self, ProducerMint) {
        Self::builder(db).build()
    }

    pub fn builder(db: Db) -> JobsBuilder {
        JobsBuilder {
            db,
            config: JobsConfig::default(),
            clock: Arc::new(SystemClock),
            time: None,
            hooks: None,
        }
    }

    pub fn db(&self) -> &Db {
        &self.inner.db
    }

    pub fn config(&self) -> &JobsConfig {
        &self.inner.config
    }

    /// This instance's wall clock (see [`JobsBuilder::clock`]).
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.inner.clock
    }

    pub fn metrics(&self) -> &Metrics {
        &self.inner.metrics
    }

    /// The current time by the jobs system's time source (the database server's clock):
    /// the same on every instance.
    pub async fn now(&self) -> Result<DateTime<Utc>> {
        self.inner.time.now().await
    }

    pub(crate) async fn stamp(&self) -> Result<Timestamp> {
        Ok(Timestamp::saturating(self.now().await?))
    }

    pub(crate) async fn stamp_in(&self, tx: &mut Tx) -> Result<Timestamp> {
        Ok(Timestamp::saturating(self.inner.time.now_in(tx).await?))
    }

    pub(crate) fn schedules(&self) -> &RwLock<Vec<Arc<Schedule>>> {
        &self.inner.schedules
    }

    /// Register the handler of core job type `J`: only module producers granted it may
    /// enqueue it, never a package. Each type has one handler.
    pub fn register<J: Job, H: Handler<J>>(&self, handler: H) -> Result<()> {
        self.register_as::<J, H>(handler, false)
    }

    /// Register the handler of job type `J` and let package producers granted it enqueue
    /// it (a package's own work, run by a host-provided handler).
    pub fn register_package_type<J: Job, H: Handler<J>>(&self, handler: H) -> Result<()> {
        self.register_as::<J, H>(handler, true)
    }

    fn register_as<J: Job, H: Handler<J>>(&self, handler: H, packages: bool) -> Result<()> {
        check_type(J::TYPE)?;
        let mut handlers = write(&self.inner.handlers);
        if handlers.contains_key(J::TYPE) {
            return Err(Error::conflict(format!(
                "job type `{}` already has a handler",
                J::TYPE
            )));
        }
        handlers.insert(
            J::TYPE,
            Registered {
                handler: Arc::new(Typed::<J, H>::new(handler)),
                packages,
                waits: packages || J::WAITS_WHILE_PAUSED,
                queue: J::QUEUE,
            },
        );
        Ok(())
    }

    /// Whether a handler is registered for `job_type`.
    pub fn is_registered(&self, job_type: &str) -> bool {
        read(&self.inner.handlers).contains_key(job_type)
    }

    fn handler(&self, job_type: &str) -> Option<Arc<dyn ErasedHandler>> {
        read(&self.inner.handlers)
            .get(job_type)
            .map(|registered| Arc::clone(&registered.handler))
    }

    /// The registered job types that wait while their queue is paused.
    pub(crate) fn held_types(&self) -> Vec<&'static str> {
        read(&self.inner.handlers)
            .iter()
            .filter(|(_, registered)| registered.waits)
            .map(|(job_type, _)| *job_type)
            .collect()
    }

    /// The registered job types that a pause of `queue` holds back, of those that go there unless
    /// told otherwise, by name.
    pub fn held_in(&self, queue: &str) -> Vec<&'static str> {
        let mut types: Vec<&'static str> = read(&self.inner.handlers)
            .iter()
            .filter(|(_, registered)| {
                let own = if registered.packages {
                    self.inner.config.package_queue.as_str()
                } else {
                    registered.queue
                };
                registered.waits && own == queue
            })
            .map(|(job_type, _)| *job_type)
            .collect();
        types.sort_unstable();
        types
    }

    /// Registered job types that keep succeeded jobs for less than the general retention,
    /// with that time.
    pub(crate) fn short_retentions(&self) -> Vec<(&'static str, Duration)> {
        read(&self.inner.handlers)
            .iter()
            .filter_map(|(job_type, registered)| {
                registered
                    .handler
                    .succeeded_retention()
                    .map(|keep| (*job_type, keep))
            })
            .collect()
    }

    /// Refuse `job` unless its producer was minted for this system and may enqueue it:
    /// the type (and for a module, the queue) must be granted, and a package may only
    /// enqueue package types. Nothing is written when refused.
    pub(crate) fn check_producer(&self, job: &NewJob) -> Result<()> {
        let producer = &job.producer;
        if producer.mint() != self.inner.mint {
            return Err(Error::access_denied(format!(
                "{} was not minted for this jobs system",
                producer.key()
            )));
        }
        if !producer.grants().allows_type(job.job_type) {
            return Err(Error::access_denied(format!(
                "{} may not enqueue `{}`",
                producer.key(),
                job.job_type
            )));
        }
        if producer.is_package() {
            let package_type = read(&self.inner.handlers)
                .get(job.job_type)
                .is_some_and(|registered| registered.packages);
            if !package_type {
                return Err(Error::access_denied(format!(
                    "`{}` is not a job type packages may enqueue",
                    job.job_type
                )));
            }
        } else if !producer.grants().allows_queue(&job.queue) {
            return Err(Error::access_denied(format!(
                "{} may not enqueue into queue `{}`",
                producer.key(),
                job.queue
            )));
        }
        Ok(())
    }

    /// Give `producer` its own quota (replacing the package or module default).
    pub fn set_quota(&self, producer: &Producer, quota: Quota) {
        write(&self.inner.quotas).insert(producer.key(), quota);
    }

    /// The quota `producer` is held to: its own, or the package or module default.
    pub fn quota(&self, producer: &Producer) -> Quota {
        if let Some(quota) = read(&self.inner.quotas).get(&producer.key()) {
            return *quota;
        }
        if producer.is_package() {
            self.inner.config.package_quota
        } else {
            self.inner.config.module_quota
        }
    }

    /// The queue `job` goes to: a package's to that of its quota or of all packages, whatever it
    /// asks for.
    pub(crate) fn queue_of(&self, job: &NewJob) -> String {
        if !job.producer.is_package() {
            return job.queue.clone();
        }
        self.quota(&job.producer)
            .queue
            .unwrap_or(&self.inner.config.package_queue)
            .to_owned()
    }

    /// Wake idle workers of this process (after an enqueue they cannot see yet, e.g. one
    /// committed in the caller's transaction).
    pub fn wake(&self) {
        self.inner.wake.notify_waiters();
    }

    /// Resolves at the next [`Jobs::wake`]; registered as soon as it is created.
    pub(crate) fn woken(&self) -> tokio::sync::futures::Notified<'_> {
        self.inner.wake.notified()
    }

    /// Do `write`, which is whole in itself and may be done again, until it does not fail for the
    /// storage's sake (a deadlock, a busy database), [`STORAGE_ATTEMPTS`] times at most.
    pub(crate) async fn insist<T, Fut>(&self, mut write: impl FnMut() -> Fut) -> Result<T>
    where
        Fut: Future<Output = Result<T>>,
    {
        let mut delay = RETRY_DELAY;
        for attempt in 1..STORAGE_ATTEMPTS {
            match write().await {
                Err(Error::Storage(error)) => {
                    tracing::debug!(%error, attempt, "a write of the queue failed; trying again");
                    tokio::time::sleep(delay).await;
                    delay *= 2;
                }
                result => return result,
            }
        }
        write().await
    }

    /// Enqueue `job` in its own transaction and wake this process's workers.
    ///
    /// A storage failure (a deadlock or busy database) rolls the transaction back, so the
    /// whole enqueue is retried a few times before the error is returned.
    pub async fn enqueue(&self, job: NewJob) -> Result<Enqueued> {
        let enqueued = self.insist(|| self.try_enqueue(job.clone())).await?;
        self.wake();
        Ok(enqueued)
    }

    async fn try_enqueue(&self, job: NewJob) -> Result<Enqueued> {
        let mut tx = self.inner.db.begin_write().await?;
        let enqueued = self.enqueue_in(&mut tx, job).await?;
        tx.commit().await?;
        Ok(enqueued)
    }

    /// Enqueue `job` inside the caller's transaction: it is visible to workers only once
    /// `tx` commits, and never exists if `tx` rolls back. (Call [`Jobs::wake`] after the
    /// commit for prompt pickup by this process.)
    ///
    /// Refused (with nothing written): an unregistered type, a producer not minted for this
    /// system or not granted the type (or, for a module, the queue), a core type enqueued by
    /// a package, invalid options, a payload over the size limit, a producer at its quota of
    /// unfinished jobs, or a package job due further ahead than its quota allows.
    ///
    /// A package's job always goes to [`JobsConfig::package_queue`] (or its [`Quota::queue`]), its
    /// priority is lowered to its quota's `max_priority`, and its attempts and timeout to the
    /// configured defaults. Every job's attempts are capped at [`MAX_ATTEMPTS_LIMIT`].
    pub async fn enqueue_in(&self, tx: &mut Tx, mut job: NewJob) -> Result<Enqueued> {
        job.validate()?;
        let config = &self.inner.config;
        let quota = self.quota(&job.producer);
        job.queue = self.queue_of(&job);
        if job.producer.is_package() {
            job.priority = Ord::min(job.priority, quota.max_priority);
            job.max_attempts = Some(Ord::min(
                job.max_attempts.unwrap_or(config.max_attempts),
                config.max_attempts,
            ));
            job.timeout = Some(Ord::min(
                job.timeout.unwrap_or(config.timeout),
                config.timeout,
            ));
        }
        if !self.is_registered(job.job_type) {
            return Err(Error::invalid(
                "job_type",
                format!("no handler is registered for `{}`", job.job_type),
            ));
        }
        self.check_producer(&job)?;
        let bytes = serde_json::to_vec(&job.payload)
            .map_err(Error::internal)?
            .len();
        let max = quota
            .max_payload_bytes
            .min(self.inner.config.max_payload_bytes);
        if bytes > max {
            return Err(Error::invalid(
                "payload",
                format!("is {bytes} bytes; the limit is {max}"),
            ));
        }
        let producer = job.producer.key();
        let now = self.inner.time.now_in(tx).await?;
        let run_at = match (job.run_at, job.delay) {
            (Some(at), _) => Timestamp::saturating(at),
            (None, Some(delay)) => clock::after(now, delay),
            (None, None) => Timestamp::saturating(now),
        };
        if job.producer.is_package() && run_at > clock::after(now, quota.max_delay) {
            return Err(Error::invalid(
                "run_at",
                format!(
                    "{producer} may schedule jobs at most {}s ahead",
                    quota.max_delay.as_secs()
                ),
            ));
        }
        self.check_pending(tx, &producer, &quota, bytes).await?;
        let stamp = Timestamp::saturating(now);
        let id = Uuid::now_v7();
        let max_attempts = job
            .max_attempts
            .unwrap_or(self.inner.config.max_attempts)
            .clamp(1, MAX_ATTEMPTS_LIMIT);
        let unique_key = job
            .unique_key
            .as_ref()
            .map(|key| key.stored(&job.producer, job.job_type));
        let timeout = job.timeout.unwrap_or(self.inner.config.timeout);
        let summary = match job.summary {
            Value::Null => SqlValue::Json(None),
            summary => summary.into(),
        };
        let mut insert = Query::insert();
        insert
            .into_table(TABLE)
            .columns([
                "id",
                "queue",
                "job_type",
                "payload",
                "summary",
                "payload_bytes",
                "sensitive",
                "state",
                "priority",
                "run_at",
                "attempts",
                "max_attempts",
                "timeout_ms",
                "unique_key",
                "producer",
                "cancel_requested",
                "created_at",
                "updated_at",
            ])
            .values([
                id.into(),
                job.queue.as_str().into(),
                job.job_type.into(),
                job.payload.into(),
                summary.into(),
                i64::try_from(bytes).unwrap_or(i64::MAX).into(),
                job.sensitive.into(),
                JobState::Pending.as_str().into(),
                job.priority.into(),
                run_at.into(),
                0_i32.into(),
                i32::try_from(max_attempts).unwrap_or(i32::MAX).into(),
                clock::millis(timeout).into(),
                unique_key.clone().into(),
                producer.as_str().into(),
                false.into(),
                stamp.into(),
                stamp.into(),
            ])
            .map_err(Error::internal)?;
        let Some(key) = unique_key else {
            tx.execute(&insert).await?;
            self.inner.metrics.bump(Counter::Enqueued);
            return Ok(Enqueued {
                id,
                deduplicated: false,
            });
        };
        // No statement may fail inside the caller's transaction (Postgres would abort it),
        // so a duplicate key is ignored and the holder of the key read back.
        insert.on_conflict(insert_ignore(&["unique_key"]));
        tx.execute(&insert).await?;
        let (holder,): (Uuid,) = tx
            .fetch_one(
                &Query::select()
                    .column("id")
                    .from(TABLE)
                    .and_where(Expr::col("unique_key").eq(key.as_str()))
                    .to_owned(),
            )
            .await?;
        let deduplicated = holder != id;
        self.inner.metrics.bump(if deduplicated {
            Counter::Deduplicated
        } else {
            Counter::Enqueued
        });
        Ok(Enqueued {
            id: holder,
            deduplicated,
        })
    }

    /// Refuse when one more of `bytes` is over what `quota` lets `producer` have unfinished. The producer's row is
    /// locked first, so concurrent enqueues of one producer are counted one after another.
    async fn check_pending(
        &self,
        tx: &mut Tx,
        producer: &str,
        quota: &Quota,
        bytes: usize,
    ) -> Result<()> {
        let max = quota.max_pending;
        tx.execute(
            &Query::insert()
                .into_table("job_producers")
                .columns(["producer"])
                .values([producer.into()])
                .map_err(Error::internal)?
                .on_conflict(insert_ignore(&["producer"]))
                .to_owned(),
        )
        .await?;
        let _: (String,) = tx
            .fetch_one(
                &Query::select()
                    .column("producer")
                    .from("job_producers")
                    .and_where(Expr::col("producer").eq(producer))
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?;
        let (count,): (i64,) = tx
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col(Asterisk)))
                    .from(TABLE)
                    .and_where(Expr::col("producer").eq(producer))
                    .and_where(
                        Expr::col("state")
                            .is_in([JobState::Pending.as_str(), JobState::Running.as_str()]),
                    )
                    .to_owned(),
            )
            .await?;
        if u64::try_from(count).unwrap_or(0) >= max {
            return Err(Error::invalid(
                "producer",
                format!("{producer} has {count} unfinished jobs; its quota is {max}"),
            ));
        }
        if quota.max_pending_bytes == u64::MAX {
            return Ok(());
        }
        // Read as text: the sum of a big integer has another type on every database.
        let (held,): (Option<String>,) = tx
            .fetch_one(
                &Query::select()
                    .expr(Expr::expr(Func::sum(Expr::col("payload_bytes"))).cast_as(TEXT_CAST))
                    .from(TABLE)
                    .and_where(Expr::col("producer").eq(producer))
                    .and_where(
                        Expr::col("state")
                            .is_in([JobState::Pending.as_str(), JobState::Running.as_str()]),
                    )
                    .to_owned(),
            )
            .await?;
        let held = bytes_held(held.as_deref())?;
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        if held.saturating_add(bytes) > quota.max_pending_bytes {
            return Err(Error::invalid(
                "producer",
                format!(
                    "{producer} has unfinished jobs of {held} bytes; its quota is {}",
                    quota.max_pending_bytes
                ),
            ));
        }
        Ok(())
    }

    /// Claim up to `limit` due jobs of `queue` (any queue when `None`) for `worker`, leased
    /// for `lease`. See the module documentation for the protocol.
    pub(crate) async fn claim(
        &self,
        worker: &str,
        queue: Option<&str>,
        limit: usize,
        lease: Duration,
    ) -> Result<Vec<Claimed>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        loop {
            // Again when the storage gave it up: on MariaDB two claims can deadlock over the index
            // both move their jobs in, and `run-due` would end there (eighty-second review BW12).
            let (claimed, cancelled) = self
                .insist(|| self.try_claim(worker, queue, limit, lease))
                .await?;
            for id in &cancelled {
                self.inner.metrics.bump(Counter::Cancelled);
                self.notify(hooks::CANCELLED, json!({ "id": id })).await;
            }
            // Nothing to run though something was due: look again. Each round ends at least one job,
            // so there is an end to it.
            if !claimed.is_empty() || cancelled.is_empty() {
                return Ok(claimed);
            }
        }
    }

    /// One claim: the jobs to run, and those it ended because somebody had asked to cancel them.
    async fn try_claim(
        &self,
        worker: &str,
        queue: Option<&str>,
        limit: usize,
        lease: Duration,
    ) -> Result<(Vec<Claimed>, Vec<Uuid>)> {
        let claimed_at = tokio::time::Instant::now();
        let mut tx = self.inner.db.begin_write().await?;
        let now = self.inner.time.now_in(&mut tx).await?;
        let stamp = Timestamp::saturating(now);
        let taken = self.take(&mut tx, queue, limit, stamp).await?;
        if taken.ids.is_empty() {
            tx.commit().await?;
            return Ok((Vec::new(), Vec::new()));
        }
        let token = Uuid::now_v7();
        tx.execute(
            &Query::update()
                .table(TABLE)
                .values([
                    ("state", JobState::Running.as_str().into()),
                    ("lease_token", token.into()),
                    ("locked_by", worker.into()),
                    ("lease_expires_at", clock::after(now, lease).into()),
                    ("started_at", stamp.into()),
                    ("updated_at", stamp.into()),
                ])
                .value("attempts", Expr::col("attempts").add(1))
                .and_where(Expr::col("id").is_in(taken.ids))
                .and_where(Expr::col("state").eq(JobState::Pending.as_str()))
                .to_owned(),
        )
        .await?;
        #[cfg(test)]
        self.give_up_a_claim()?;
        let rows: Vec<ClaimRow> = tx
            .fetch_all(
                &Query::select()
                    .columns([
                        "id",
                        "job_type",
                        "queue",
                        "payload",
                        "attempts",
                        "max_attempts",
                        "timeout_ms",
                        "sensitive",
                        "producer",
                        "cancel_requested",
                    ])
                    .from(TABLE)
                    .and_where(Expr::col("lease_token").eq(token))
                    .and_where(Expr::col("state").eq(JobState::Running.as_str()))
                    .order_by("priority", Order::Desc)
                    .order_by("run_at", Order::Asc)
                    .order_by("id", Order::Asc)
                    .to_owned(),
            )
            .await?;
        let (cancelled, rows): (Vec<ClaimRow>, Vec<ClaimRow>) =
            rows.into_iter().partition(|row| row.cancel_requested);
        for row in &cancelled {
            let mut update = Query::update();
            update
                .table(TABLE)
                .value("state", JobState::Cancelled.as_str())
                .value("attempts", Expr::col("attempts").sub(1))
                .and_where(Expr::col("id").eq(row.id));
            Self::finalize(&mut update, stamp, row.sensitive);
            tx.execute(&update).await?;
        }
        for turn in taken.turns {
            Self::end_turn(&mut tx, turn).await?;
        }
        tx.commit().await?;
        self.inner.metrics.add(Counter::Claimed, rows.len() as u64);
        let claimed = rows
            .into_iter()
            .map(|row| Claimed {
                id: row.id,
                job_type: row.job_type,
                queue: row.queue,
                payload: row.payload.map_or(Value::Null, |json| json.0),
                attempt: u32::try_from(row.attempts).unwrap_or(1),
                max_attempts: u32::try_from(row.max_attempts).unwrap_or(1),
                timeout: Duration::from_millis(u64::try_from(row.timeout_ms).unwrap_or(1)),
                sensitive: row.sensitive,
                producer: row.producer,
                token,
                worker: worker.to_owned(),
                started_at: stamp,
                claimed_at,
            })
            .collect();
        Ok((claimed, cancelled.into_iter().map(|row| row.id).collect()))
    }

    #[cfg(test)]
    fn give_up_a_claim(&self) -> Result<()> {
        use std::sync::atomic::Ordering::SeqCst;
        let left = &self.inner.claims_given_up;
        match left.load(SeqCst) {
            0 => Ok(()),
            more => {
                left.store(more - 1, SeqCst);
                Err(Error::storage("deadlock found"))
            }
        }
    }

    /// An update of `job` that applies only while this claim still holds it.
    fn owned(job: &Claimed) -> UpdateStatement {
        Query::update()
            .table(TABLE)
            .and_where(Expr::col("id").eq(job.id))
            .and_where(Expr::col("lease_token").eq(job.token))
            .and_where(Expr::col("state").eq(JobState::Running.as_str()))
            .to_owned()
    }

    /// Clear the lease columns.
    fn unlease(update: &mut UpdateStatement, stamp: Timestamp) {
        update.values([
            ("lease_token", SqlValue::Uuid(None).into()),
            ("locked_by", SqlValue::String(None).into()),
            ("lease_expires_at", <Timestamp as Nullable>::null().into()),
            ("updated_at", stamp.into()),
        ]);
    }

    /// Columns every final state sets.
    pub(crate) fn finalize(update: &mut UpdateStatement, stamp: Timestamp, sensitive: bool) {
        Self::unlease(update, stamp);
        update.values([
            ("finished_at", stamp.into()),
            ("unique_key", SqlValue::String(None).into()),
        ]);
        if sensitive {
            update.value("payload", SqlValue::Json(None));
        }
    }

    /// Renew `job`'s lease; reports whether it is still ours and whether cancellation was
    /// requested.
    pub(crate) async fn heartbeat(&self, job: &Claimed, lease: Duration) -> Result<Beat> {
        let now = self.now().await?;
        let mut update = Self::owned(job);
        update.values([
            ("lease_expires_at", clock::after(now, lease).into()),
            ("updated_at", Timestamp::saturating(now).into()),
        ]);
        if self.inner.db.execute(&update).await? == 0 {
            return Ok(Beat::Lost);
        }
        let (cancel,): (bool,) = self
            .inner
            .db
            .fetch_one(
                &Query::select()
                    .column("cancel_requested")
                    .from(TABLE)
                    .and_where(Expr::col("id").eq(job.id))
                    .to_owned(),
            )
            .await?;
        Ok(if cancel {
            Beat::CancelRequested
        } else {
            Beat::Alive
        })
    }

    /// Run one claimed job: its handler in a task of its own (so a panic fails only this
    /// job), under its timeout, with heartbeats and release as `supervision` says; then
    /// record the outcome. Returns the outcome, [`Outcome::Cancelled`] of one that was not put back
    /// because somebody had asked to cancel it.
    pub(crate) async fn execute(&self, job: Claimed, supervision: Supervision) -> Outcome {
        let Some(handler) = self.handler(&job.job_type) else {
            tracing::warn!(
                job_type = %job.job_type,
                "no handler registered here for a claimed job; putting it back"
            );
            let outcome = Outcome::Failed(JobError::Defer(UNKNOWN_TYPE_DEFER));
            return self.record(&job, outcome, None).await;
        };
        self.notify(hooks::STARTED, self.event(&job)).await;
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let ctx = JobContext {
            id: job.id,
            job_type: job.job_type.clone(),
            queue: job.queue.clone(),
            attempt: job.attempt,
            max_attempts: job.max_attempts,
            cancel: cancel_rx,
            token: job.token,
            effects: Some(Effects {
                db: self.inner.db.clone(),
            }),
            time: self.inner.time.clone(),
        };
        let runner = Arc::clone(&handler);
        let payload = job.payload.clone();
        // Nobody asked for what a job does now: the hooks it fires are the system's.
        let mut task = tokio::spawn(acting_as(
            SYSTEM,
            async move { runner.run(payload, ctx).await },
        ));
        let deadline = tokio::time::sleep(job.timeout);
        tokio::pin!(deadline);
        let mut beats = supervision.heartbeat.map(|(every, lease)| {
            let start = tokio::time::Instant::now() + every;
            (tokio::time::interval_at(start, every), lease)
        });
        // When the lease, as this process last renewed it, runs out (minus a margin): the
        // handler is stopped then, whether renewals failed or hang, because another
        // instance may recover the job as soon as the stored lease expires.
        let mut lease_end = supervision
            .heartbeat
            .map(|(_, lease)| lease_deadline(job.claimed_at, lease));
        // How long a handler told to stop for lack of renewal may take: half the margin that
        // `lease_deadline` keeps before the stored expiry, so it is gone before then.
        let stop_grace = supervision
            .heartbeat
            .map_or(Duration::ZERO, |(_, lease)| lease / 10);
        let mut release = supervision.release;
        let outcome = loop {
            let expiry = async {
                match lease_end {
                    Some(end) => tokio::time::sleep_until(end).await,
                    None => pending::<()>().await,
                }
            };
            let beat = async {
                match beats.as_mut() {
                    Some((interval, _)) => {
                        interval.tick().await;
                    }
                    None => pending::<()>().await,
                }
            };
            let released = async {
                match release.as_mut() {
                    Some(signal) => crate::worker::raised(signal).await,
                    None => pending::<()>().await,
                }
            };
            tokio::select! {
                joined = &mut task => break match joined {
                    Ok(Ok(())) => Outcome::Succeeded,
                    Ok(Err(error)) => Outcome::Failed(error),
                    Err(error) if error.is_panic() => Outcome::Panicked,
                    Err(_) => Outcome::Released,
                },
                () = &mut deadline => {
                    break stopped(&mut task, &job.id, ABORT_WAIT).await.or(Outcome::TimedOut);
                }
                () = released => {
                    break stopped(&mut task, &job.id, ABORT_WAIT).await.or(Outcome::Released);
                }
                () = expiry => {
                    tracing::warn!(job_id = %job.id, "the lease could not be renewed in time; stopping the handler");
                    break stop_within(&mut task, &cancel_tx, stop_grace).await;
                }
                () = beat => {
                    let lease = beats.as_ref().map_or(Duration::ZERO, |(_, lease)| *lease);
                    let started = tokio::time::Instant::now();
                    let renewal = self.heartbeat(&job, lease);
                    let renewed = match lease_end {
                        Some(end) => tokio::time::timeout_at(end, renewal).await.ok(),
                        None => Some(renewal.await),
                    };
                    let Some(renewed) = renewed else {
                        tracing::warn!(job_id = %job.id, "lease renewal hung past the lease; stopping the handler");
                        break stop_within(&mut task, &cancel_tx, stop_grace).await;
                    };
                    match renewed {
                        Ok(Beat::Alive) => {
                            lease_end = Some(lease_deadline(started, lease));
                        }
                        Ok(Beat::Lost) => {
                            let _ = cancel_tx.send(true);
                            // Whatever it answers: the job is another worker's now.
                            let _ = stopped(&mut task, &job.id, ABORT_WAIT).await;
                            break Outcome::LeaseLost;
                        }
                        Ok(Beat::CancelRequested) => {
                            lease_end = Some(lease_deadline(started, lease));
                            let _ = cancel_tx.send(true);
                            let grace = lease_end.map_or(CANCEL_GRACE, |end| {
                                end.saturating_duration_since(tokio::time::Instant::now())
                                    .min(CANCEL_GRACE)
                            });
                            break match tokio::time::timeout(grace, &mut task).await {
                                Ok(Ok(Ok(()))) => Outcome::Succeeded,
                                // It returned (an error, a panic): it has stopped already.
                                Ok(_) => Outcome::Cancelled,
                                Err(_) => match stopped(&mut task, &job.id, ABORT_WAIT).await {
                                    Stopped::Returned(Ok(())) => Outcome::Succeeded,
                                    Stopped::Running => Outcome::LeaseLost,
                                    _ => Outcome::Cancelled,
                                },
                            };
                        }
                        Err(error) => {
                            // The lease may still be valid until `lease_end`; the next
                            // renewal may succeed. If none does in time, `expiry` stops the
                            // handler.
                            tracing::warn!(%error, job_id = %job.id, "lease renewal failed");
                        }
                    }
                }
            }
        };
        self.record(&job, outcome, Some(handler.as_ref())).await
    }
}

/// When a lease renewed (or claimed) at `start` must be treated as lost by this process:
/// `start + lease` less a fifth of the lease, so the handler is stopped before the stored
/// expiry (which is at least `start + lease`, by the database's clock) lets another
/// instance recover the job.
/// Tell a handler to stop and give it `grace` to do so (its lease still holds that long);
/// then abort it. Its own result counts if it finished in time (the transition is still a
/// compare-and-swap on the lease token); otherwise the attempt is abandoned.
async fn stop_within(
    task: &mut tokio::task::JoinHandle<Result<(), JobError>>,
    cancel: &watch::Sender<bool>,
    grace: Duration,
) -> Outcome {
    let _ = cancel.send(true);
    match tokio::time::timeout(grace, &mut *task).await {
        Ok(Ok(Ok(()))) => Outcome::Succeeded,
        Ok(Ok(Err(error))) => Outcome::Failed(error),
        Ok(Err(error)) if error.is_panic() => Outcome::Panicked,
        _ => {
            task.abort();
            Outcome::LeaseLost
        }
    }
}

/// How long a handler told to stop by an abort may take to reach its next await and stop.
const ABORT_WAIT: Duration = Duration::from_secs(10);

/// What an aborted handler's task came to ([`stopped`]).
#[derive(Debug)]
enum Stopped {
    /// It had returned before the abort reached it: its own result.
    Returned(Result<(), JobError>),
    Panicked,
    /// It stopped at an await, unfinished.
    Aborted,
    /// It has not stopped: work that reaches no await.
    Running,
}

impl Stopped {
    /// How the attempt ended: as the handler itself ended it when it had (a result in hand is
    /// never thrown away), `unfinished` when it was stopped, and — still running — given up
    /// without a word: the job stays leased until the lease runs out, as a dead process's would,
    /// never handed back to run a second time beside the first (forty-seventh review AN7).
    fn or(self, unfinished: Outcome) -> Outcome {
        match self {
            Self::Returned(Ok(())) => Outcome::Succeeded,
            Self::Returned(Err(error)) => Outcome::Failed(error),
            Self::Panicked => Outcome::Panicked,
            Self::Aborted => unfinished,
            Self::Running => Outcome::LeaseLost,
        }
    }
}

/// Abort the handler's task — one whose result was not taken yet — and wait, at most `wait`,
/// until it has stopped (forty-fifth review AL11), so the job is handed back — made pending, or
/// recorded as timed out — only once its handler runs no more, never while another instance could
/// claim it and run it beside the old one.
async fn stopped(
    task: &mut tokio::task::JoinHandle<Result<(), JobError>>,
    job: &Uuid,
    wait: Duration,
) -> Stopped {
    task.abort();
    match tokio::time::timeout(wait, &mut *task).await {
        Ok(Ok(result)) => Stopped::Returned(result),
        Ok(Err(error)) if error.is_panic() => Stopped::Panicked,
        Ok(Err(_)) => Stopped::Aborted,
        Err(_) => {
            tracing::error!(job_id = %job, "an aborted handler did not stop in time; its job is left to its lease, not handed back while it may still run");
            Stopped::Running
        }
    }
}

/// The sum of the payloads, as a database wrote it; `None` of no jobs.
fn bytes_held(sum: Option<&str>) -> Result<u64> {
    let Some(sum) = sum else {
        return Ok(0);
    };
    sum.trim()
        .parse()
        .map_err(|_| Error::internal(format!("the jobs' payloads add up to {sum:?} bytes")))
}

/// A type every database can turn a sum into, whatever it adds up in.
const TEXT_CAST: &str = "char(40)";

/// A handler-chosen delay, kept within [`MIN_RETRY_DELAY`] and [`MAX_RETRY_DELAY`].
pub(crate) fn bounded_delay(delay: Duration) -> Duration {
    delay.clamp(MIN_RETRY_DELAY, MAX_RETRY_DELAY)
}

pub(crate) fn lease_deadline(start: tokio::time::Instant, lease: Duration) -> tokio::time::Instant {
    start + lease.saturating_sub(lease / 5)
}

impl Jobs {
    /// Store the outcome of an attempt, update metrics and fire hooks; what became of it. Storage
    /// failures are logged: the lease then expires and the job is recovered.
    async fn record(
        &self,
        job: &Claimed,
        outcome: Outcome,
        handler: Option<&dyn ErasedHandler>,
    ) -> Outcome {
        match outcome {
            Outcome::Panicked => self.inner.metrics.bump(Counter::Panicked),
            Outcome::TimedOut => self.inner.metrics.bump(Counter::TimedOut),
            _ => {}
        }
        // Transitions are compare-and-swaps on the lease token, so retrying one that failed
        // (an InnoDB deadlock against concurrent claims, a busy SQLite) is safe.
        let recorded = self
            .insist(|| self.try_record(job, &outcome, handler))
            .await;
        match recorded {
            Ok(true) => Outcome::Cancelled,
            Ok(false) => outcome,
            Err(error) => {
                tracing::error!(%error, job_id = %job.id, "recording a job outcome failed");
                outcome
            }
        }
    }

    /// Whether the job was cancelled instead of what `outcome` asked for.
    async fn try_record(
        &self,
        job: &Claimed,
        outcome: &Outcome,
        handler: Option<&dyn ErasedHandler>,
    ) -> Result<bool> {
        let metrics = &self.inner.metrics;
        let now = self.now().await?;
        let stamp = Timestamp::saturating(now);
        let error = match outcome {
            Outcome::Succeeded => {
                let mut update = Self::owned(job);
                update.value("state", JobState::Succeeded.as_str());
                update.value("last_error", SqlValue::String(None));
                Self::finalize(&mut update, stamp, job.sensitive);
                let held = self.inner.db.execute(&update).await? > 0;
                self.tell(job, held, Counter::Succeeded, Some(hooks::SUCCEEDED), None)
                    .await;
                return Ok(false);
            }
            Outcome::Cancelled => {
                let held = self.inner.db.execute(&Self::cancelled(job, stamp)).await? > 0;
                self.tell(job, held, Counter::Cancelled, Some(hooks::CANCELLED), None)
                    .await;
                return Ok(false);
            }
            Outcome::LeaseLost => {
                metrics.bump(Counter::LeaseLost);
                tracing::warn!(job_id = %job.id, "lease lost; the attempt's result is dropped");
                return Ok(false);
            }
            Outcome::Released => {
                let mut update = Self::owned(job);
                update.value("state", JobState::Pending.as_str());
                update.value("run_at", stamp);
                update.value("attempts", Expr::col("attempts").sub(1));
                Self::unlease(&mut update, stamp);
                return self
                    .give_up(job, update, None, stamp, Counter::Released, None, None)
                    .await;
            }
            Outcome::Failed(JobError::Defer(after)) => {
                let mut update = Self::owned(job);
                update.value("state", JobState::Pending.as_str());
                update.value("run_at", clock::after(now, bounded_delay(*after)));
                update.value("attempts", Expr::col("attempts").sub(1));
                Self::unlease(&mut update, stamp);
                return self
                    .give_up(job, update, None, stamp, Counter::Deferred, None, None)
                    .await;
            }
            Outcome::Failed(JobError::Dropped(why)) => {
                let mut update = Self::cancelled(job, stamp);
                let why = Self::told(job, handler, why);
                update.value("last_error", why);
                let held = self.inner.db.execute(&update).await? > 0;
                self.tell(job, held, Counter::Cancelled, Some(hooks::CANCELLED), None)
                    .await;
                return Ok(false);
            }
            Outcome::Panicked => JobError::Retry("the handler panicked".to_owned()),
            Outcome::TimedOut => JobError::Retry(format!(
                "the attempt timed out after {}s",
                job.timeout.as_secs_f64()
            )),
            Outcome::Failed(error) => error.clone(),
        };
        let message = Self::told(job, handler, &error.to_string());
        let failed = match outcome {
            Outcome::Panicked => AttemptOutcome::Panicked,
            Outcome::TimedOut => AttemptOutcome::TimedOut,
            _ => AttemptOutcome::Failed,
        };
        let failure = Failure {
            job: job.id,
            attempt: job.attempt,
            outcome: failed,
            error: &message,
            worker: Some(&job.worker),
            started_at: job.started_at,
            ended_at: stamp,
        };
        let retry_after = match &error {
            JobError::Retry(_) if job.attempt < job.max_attempts => {
                Some(self.inner.config.backoff.delay(job.attempt))
            }
            JobError::RetryAfter { after, .. } if job.attempt < job.max_attempts => {
                Some(bounded_delay(*after))
            }
            _ => None,
        };
        let mut update = Self::owned(job);
        update.value("last_error", message.as_str());
        match retry_after {
            Some(delay) => {
                let retry_at = clock::after(now, delay);
                update.value("state", JobState::Pending.as_str());
                update.value("run_at", retry_at);
                Self::unlease(&mut update, stamp);
                self.give_up(
                    job,
                    update,
                    Some(failure),
                    stamp,
                    Counter::Retried,
                    Some(hooks::FAILED),
                    Some(json!({ "error": message, "retry_at": retry_at.to_string() })),
                )
                .await
            }
            None => {
                update.value("state", JobState::Dead.as_str());
                Self::finalize(&mut update, stamp, job.sensitive);
                tracing::warn!(
                    job_id = %job.id,
                    job_type = %job.job_type,
                    attempt = job.attempt,
                    error = %message,
                    "job is dead"
                );
                self.give_up(
                    job,
                    update,
                    Some(failure),
                    stamp,
                    Counter::Dead,
                    Some(hooks::DEAD),
                    Some(json!({ "error": message })),
                )
                .await
            }
        }
    }

    /// What is stored of `message`, by which the attempt of `job` ended: redacted and bounded.
    fn told(job: &Claimed, handler: Option<&dyn ErasedHandler>, message: &str) -> String {
        let message = match handler {
            Some(handler) => handler.redact_error(&job.payload, message),
            None => message.to_owned(),
        };
        bound_error(&message, Some(&job.payload), job.sensitive)
    }

    /// The end of `job` as cancelled, while this claim still holds it.
    fn cancelled(job: &Claimed, stamp: Timestamp) -> UpdateStatement {
        let mut update = Self::owned(job);
        update.value("state", JobState::Cancelled.as_str());
        Self::finalize(&mut update, stamp, job.sensitive);
        update
    }

    /// Run `update`, which puts `job` back or ends it unfinished, unless somebody asked to cancel
    /// it: then it ends cancelled, and `true` is returned. Either way with `failure` written down.
    /// The flag is asked for by each statement itself, so no request comes between; it is never
    /// taken back while the job runs, so of the two statements one applies while the claim holds.
    #[allow(clippy::too_many_arguments)]
    async fn give_up(
        &self,
        job: &Claimed,
        mut update: UpdateStatement,
        failure: Option<Failure<'_>>,
        stamp: Timestamp,
        counter: Counter,
        hook: Option<&str>,
        extra: Option<Value>,
    ) -> Result<bool> {
        update.and_where(Expr::col("cancel_requested").eq(false));
        if self.fail(&update, failure.as_ref()).await? {
            self.tell(job, true, counter, hook, extra).await;
            return Ok(false);
        }
        let mut cancelled = Self::cancelled(job, stamp);
        cancelled.and_where(Expr::col("cancel_requested").eq(true));
        let held = self.fail(&cancelled, failure.as_ref()).await?;
        self.tell(job, held, Counter::Cancelled, Some(hooks::CANCELLED), None)
            .await;
        Ok(held)
    }

    /// Count a transition of `job` and fire its `hook`, if this claim still `held` the job.
    async fn tell(
        &self,
        job: &Claimed,
        held: bool,
        counter: Counter,
        hook: Option<&str>,
        extra: Option<Value>,
    ) {
        if !held {
            self.inner.metrics.bump(Counter::LeaseLost);
            return;
        }
        self.inner.metrics.bump(counter);
        let Some(hook) = hook else {
            return;
        };
        let mut event = self.event(job);
        if let (Some(Value::Object(fields)), Value::Object(target)) = (extra, &mut event) {
            target.extend(fields);
        }
        self.notify(hook, event).await;
    }

    /// Run `update` of a job whose attempt failed and write `failure` down, both or neither;
    /// whether the update still found the job.
    async fn fail(&self, update: &UpdateStatement, failure: Option<&Failure<'_>>) -> Result<bool> {
        let Some(failure) = failure else {
            return Ok(self.inner.db.execute(update).await? > 0);
        };
        let mut tx = self.inner.db.begin_write().await?;
        if tx.execute(update).await? == 0 {
            tx.rollback().await?;
            return Ok(false);
        }
        attempts::note(&mut tx, failure).await?;
        tx.commit().await?;
        Ok(true)
    }

    fn event(&self, job: &Claimed) -> Value {
        json!({
            "id": job.id,
            "job_type": job.job_type,
            "queue": job.queue,
            "attempt": job.attempt,
            "producer": job.producer,
        })
    }

    pub(crate) async fn notify(&self, hook: &str, payload: Value) {
        if let Some(bus) = &self.inner.hooks {
            let told = bus.dispatch(hook, &payload);
            if acting_class().is_some() {
                told.await;
            } else {
                acting_as(SYSTEM, told).await;
            }
        }
    }

    /// Recover running jobs whose lease expired (their worker died or stalled): cancelled if
    /// cancellation was requested, dead if that was their last attempt, otherwise due again
    /// now. Safe to run from every instance at once. Returns how many were recovered.
    pub async fn recover_expired(&self) -> Result<u64> {
        let mut count = 0;
        loop {
            let stamp = self.stamp().await?;
            let expired = self.expired(stamp).await?;
            let mut recovered = 0;
            for job in &expired {
                recovered += u64::from(self.recover(job, stamp).await?);
            }
            count += recovered;
            // Another instance at the same work takes those this one does not.
            if recovered == 0 || (expired.len() as u64) < RECOVERY_BATCH {
                break;
            }
        }
        if count > 0 {
            self.scrub().await?;
            self.inner.metrics.add(Counter::Recovered, count);
            tracing::warn!(count, "recovered jobs whose lease expired");
            self.notify(hooks::RECOVERED, json!({ "count": count }))
                .await;
        }
        Ok(count)
    }

    /// The running jobs whose lease ran out before `stamp`, at most [`RECOVERY_BATCH`].
    async fn expired(&self, stamp: Timestamp) -> Result<Vec<ExpiredRow>> {
        self.inner
            .db
            .fetch_all(
                &Query::select()
                    .columns([
                        "id",
                        "lease_token",
                        "locked_by",
                        "attempts",
                        "max_attempts",
                        "cancel_requested",
                        "sensitive",
                        "started_at",
                    ])
                    .from(TABLE)
                    .and_where(Expr::col("state").eq(JobState::Running.as_str()))
                    .and_where(Expr::col("lease_expires_at").lt(stamp))
                    .order_by("lease_expires_at", Order::Asc)
                    .limit(RECOVERY_BATCH)
                    .to_owned(),
            )
            .await
    }

    /// Take the attempt of `job` for lost, if its lease has not been renewed or ended since it was
    /// read. When somebody asked to cancel it since, it is cancelled: a request is never taken
    /// back while the lease is the same, so there is no third case.
    async fn recover(&self, job: &ExpiredRow, stamp: Timestamp) -> Result<bool> {
        if !job.cancel_requested && self.recover_as(job, false, stamp).await? {
            return Ok(true);
        }
        self.recover_as(job, true, stamp).await
    }

    /// [`recover`](Self::recover), if whether it is to be `cancelled` is what the job itself says.
    async fn recover_as(
        &self,
        job: &ExpiredRow,
        cancelled: bool,
        stamp: Timestamp,
    ) -> Result<bool> {
        let same = match job.lease_token {
            Some(token) => Expr::col("lease_token").eq(token),
            None => Expr::col("lease_token").is_null(),
        };
        let mut update = Query::update();
        update
            .table(TABLE)
            .and_where(Expr::col("id").eq(job.id))
            .and_where(same)
            .and_where(Expr::col("state").eq(JobState::Running.as_str()))
            .and_where(Expr::col("lease_expires_at").lt(stamp))
            .and_where(Expr::col("cancel_requested").eq(cancelled));
        let state = if cancelled {
            JobState::Cancelled
        } else if job.attempts >= job.max_attempts {
            JobState::Dead
        } else {
            JobState::Pending
        };
        update.value("state", state.as_str());
        if state != JobState::Cancelled {
            update.value("last_error", LEASE_EXPIRED);
        }
        if state.is_final() {
            Self::finalize(&mut update, stamp, job.sensitive);
        } else {
            update.value("run_at", stamp);
            Self::unlease(&mut update, stamp);
        }
        self.fail(
            &update,
            Some(&Failure {
                job: job.id,
                attempt: u32::try_from(job.attempts).unwrap_or(0),
                outcome: AttemptOutcome::Lost,
                error: LEASE_EXPIRED,
                worker: job.locked_by.as_deref(),
                started_at: job.started_at.unwrap_or(stamp),
                ended_at: stamp,
            }),
        )
        .await
    }

    /// Erase the payloads of finished sensitive jobs (after bulk transitions, which cannot
    /// tell sensitive rows apart in one portable statement).
    pub(crate) async fn scrub(&self) -> Result<u64> {
        self.inner
            .db
            .execute(
                &Query::update()
                    .table(TABLE)
                    .value("payload", SqlValue::Json(None))
                    .and_where(Expr::col("sensitive").eq(true))
                    .and_where(Expr::col("payload").is_not_null())
                    .and_where(Expr::col("state").is_in([
                        JobState::Succeeded.as_str(),
                        JobState::Dead.as_str(),
                        JobState::Cancelled.as_str(),
                    ]))
                    .to_owned(),
            )
            .await
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod stale;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sum_that_cannot_be_read_is_not_none() {
        assert_eq!(bytes_held(None).expect("no jobs"), 0);
        // MySQL and Postgres pad and may write a decimal's zeros differently.
        assert_eq!(bytes_held(Some("1200  ")).expect("a sum"), 1200);
        for sum in ["", "1.2e9", "many"] {
            assert!(bytes_held(Some(sum)).is_err(), "{sum}");
        }
    }

    #[test]
    fn config_defaults() {
        let config = JobsConfig::default();
        assert_eq!(config.max_attempts, 5);
        assert_eq!(config.timeout, Duration::from_secs(300));
        assert_eq!(config.max_payload_bytes, 256 * 1024);
    }

    /// Forty-seventh review AN7: a handler that reaches no await is not taken for stopped — its
    /// job is left to its lease —, one that had returned keeps its result, and one stopped at an
    /// await is unfinished, as the caller says.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_aborted_handler_is_taken_for_what_it_came_to() {
        let id = Uuid::now_v7();
        let (end, ended) = std::sync::mpsc::channel::<()>();
        let (begin, begun) = tokio::sync::oneshot::channel();
        let mut stuck = tokio::spawn(async move {
            let _ = begin.send(());
            let _ = ended.recv();
            Ok(())
        });
        begun.await.expect("it runs");
        let came = stopped(&mut stuck, &id, Duration::from_millis(50)).await;
        assert_eq!(came.or(Outcome::Released), Outcome::LeaseLost);
        drop(end);

        for (result, outcome) in [
            (Ok(()), Outcome::Succeeded),
            (
                Err(JobError::permanent("no")),
                Outcome::Failed(JobError::permanent("no")),
            ),
        ] {
            let mut done = tokio::spawn(async move { result });
            while !done.is_finished() {
                tokio::task::yield_now().await;
            }
            let came = stopped(&mut done, &id, ABORT_WAIT).await;
            assert_eq!(came.or(Outcome::TimedOut), outcome);
        }

        let mut waiting = tokio::spawn(std::future::pending());
        let came = stopped(&mut waiting, &id, ABORT_WAIT).await;
        assert_eq!(came.or(Outcome::Released), Outcome::Released);
    }
}
