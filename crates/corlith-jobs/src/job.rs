use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Timestamp, Tx, insert_ignore, is_transient, unique_violation};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use uuid::Uuid;

use crate::clock::TimeSource;
use crate::schema::{KEY_MAX, PRODUCER_MAX, QUEUE_MAX, TYPE_MAX};

/// The queue a job goes to unless its type or [`NewJob::queue`] says otherwise.
pub const DEFAULT_QUEUE: &str = "default";

/// How often a job asks for a unique key that others take in the same moment
/// ([`JobContext::take_unique_key`]), the first pause between two tries (doubling), and when it
/// comes back if none got it the key.
const TAKE_TRIES: u32 = 5;
const TAKE_PAUSE: Duration = Duration::from_millis(10);
const TAKE_LATER: Duration = Duration::from_secs(1);

/// A kind of background work: a serde payload with a stable type name.
///
/// ```
/// use corlith_jobs::Job;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Serialize, Deserialize)]
/// struct RebuildIndex { entity_type: String }
///
/// impl Job for RebuildIndex {
///     const TYPE: &'static str = "search.rebuild_index";
///     fn summary(&self) -> serde_json::Value {
///         serde_json::json!({ "entity_type": self.entity_type })
///     }
/// }
/// ```
///
/// The type name is stored with every job, so it must never change once jobs of that type
/// may exist; a payload must keep deserializing from what older code enqueued.
pub trait Job: Serialize + DeserializeOwned + Send + Sync + 'static {
    /// Stable name: dot-separated lower-case `snake_case` segments (`mail.send`), at most
    /// 128 characters.
    const TYPE: &'static str;
    /// The queue jobs of this type go to by default.
    const QUEUE: &'static str = DEFAULT_QUEUE;
    /// Payloads hold secrets (tokens, credentials): the stored payload is erased as soon as
    /// the job reaches a final state, and it cannot be retried after that.
    const SENSITIVE: bool = false;
    /// How long a succeeded job of this type is kept, if shorter than
    /// [`Retention::succeeded`](crate::Retention::succeeded): types enqueued in bulk on a
    /// client's behalf (mail) say so, so the queue's history stays small. Applied by every
    /// [`Jobs::prune`](crate::Jobs::prune) of a jobs system that registered the type.
    const SUCCEEDED_RETENTION: Option<Duration> = None;

    /// Whether jobs of this type wait while their queue is paused. A type that does not say so
    /// runs on, so that a pause never silently stops what security or the law needs: say it of
    /// work that may come late, such as making a smaller version of an image. (Types packages
    /// enqueue always wait: [`Jobs::register_package_type`](crate::Jobs::register_package_type).)
    const WAITS_WHILE_PAUSED: bool = false;

    /// What administrators may see of this job. The payload itself is never shown or
    /// logged; the default shows nothing.
    fn summary(&self) -> Value {
        Value::Null
    }

    /// Remove anything sensitive from a handler's error text before it is stored, logged
    /// or put into hooks. Strings that occur in the payload are removed afterwards anyway.
    fn redact_error(&self, message: &str) -> String {
        message.to_owned()
    }
}

/// Why a handler did not finish its job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    /// A transient failure: run again after the backoff delay, until the attempts run out.
    Retry(String),
    /// A transient failure with a known delay (a server's `Retry-After`). Counts as an
    /// attempt.
    RetryAfter { after: Duration, message: String },
    /// Not a failure: run again after `0` (a rate limit was reached). Does not count as an
    /// attempt.
    Defer(Duration),
    /// A failure retrying cannot fix: the job goes straight to `dead`.
    Permanent(String),
    /// There is nothing to do after all, and nothing failed that anybody should look into (the
    /// request was one too many, or what it was for is gone): the job ends `cancelled`, with this
    /// reason as its last error. It counts as no failed attempt.
    Dropped(String),
}

impl JobError {
    pub fn retry(message: impl fmt::Display) -> Self {
        Self::Retry(message.to_string())
    }

    pub fn permanent(message: impl fmt::Display) -> Self {
        Self::Permanent(message.to_string())
    }
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Retry(message)
            | Self::RetryAfter { message, .. }
            | Self::Permanent(message)
            | Self::Dropped(message) => f.write_str(message),
            Self::Defer(after) => write!(f, "deferred for {}ms", after.as_millis()),
        }
    }
}

/// Framework errors: what the caller got wrong is permanent, what the system failed at is
/// worth retrying.
impl From<Error> for JobError {
    fn from(error: Error) -> Self {
        match error {
            Error::NotFound(_)
            | Error::Unauthenticated
            | Error::AccessDenied(_)
            | Error::Validation(_)
            | Error::Config(_) => Self::Permanent(error.to_string()),
            Error::Conflict(_)
            | Error::RateLimited { .. }
            | Error::Plugin(_)
            | Error::Storage(_)
            | Error::Internal(_) => Self::Retry(error.to_string()),
        }
    }
}

/// Where a job is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Waiting for its `run_at` and a free worker.
    Pending,
    /// Claimed by a worker that holds its lease.
    Running,
    Succeeded,
    /// Failed permanently or ran out of attempts.
    Dead,
    Cancelled,
}

impl JobState {
    pub const ALL: [Self; 5] = [
        Self::Pending,
        Self::Running,
        Self::Succeeded,
        Self::Dead,
        Self::Cancelled,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Dead => "dead",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == text)
    }

    /// A job in this state will not run again by itself.
    pub fn is_final(self) -> bool {
        matches!(self, Self::Succeeded | Self::Dead | Self::Cancelled)
    }
}

impl fmt::Display for JobState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Who enqueued a job: its identity, which namespaces its unique keys and schedules and
/// selects the [`Quota`] it is held to, and its [`Grants`]: the job types and queues it
/// may enqueue.
///
/// A producer cannot be constructed from a string: only the host holds the
/// [`ProducerMint`] (returned once, by [`JobsBuilder::build`](crate::JobsBuilder::build)),
/// and hands each module its producer and each package (sandboxed plugin) a package
/// producer bound to the package's verified id. So no code can enqueue in another's name.
/// A producer is bound to the jobs system whose mint made it: another build's mint makes
/// producers this one refuses.
///
/// ```compile_fail
/// // There is no public constructor.
/// let producer = corlith_jobs::Producer::package("someone-else");
/// ```
///
/// ```compile_fail
/// // Grants are fixed when the producer is minted; a holder cannot widen them.
/// # fn f(producer: &mut corlith_jobs::Producer) {
/// producer.grants = corlith_jobs::Grants::new().job_type("mail.send");
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Producer {
    kind: ProducerKind,
    name: String,
    grants: Arc<Grants>,
    /// The mint (and so the jobs system) that made it.
    mint: u64,
}

/// What a [`Producer`] may enqueue: job types, and (for modules) the queues they may go
/// to. Given once, when the producer is minted.
///
/// A package producer may in addition only enqueue types registered with
/// [`Jobs::register_package_type`](crate::Jobs::register_package_type): a core type
/// ([`Jobs::register`](crate::Jobs::register), such as `mail.send`) is never enqueueable
/// by a package, whatever its grants say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Grants {
    types: BTreeSet<String>,
    queues: BTreeSet<String>,
}

impl Grants {
    /// Nothing at all.
    pub fn new() -> Self {
        Self::default()
    }

    /// Job type `J`, in its default queue.
    pub fn job<J: Job>(mut self) -> Self {
        self.types.insert(J::TYPE.to_owned());
        self.queues.insert(J::QUEUE.to_owned());
        self
    }

    /// A job type by name (for types defined elsewhere, such as a package's own).
    pub fn job_type(mut self, job_type: impl Into<String>) -> Self {
        self.types.insert(job_type.into());
        self
    }

    /// A queue the producer may send its jobs to (modules; a package's jobs always go to
    /// the package queue).
    pub fn queue(mut self, queue: impl Into<String>) -> Self {
        self.queues.insert(queue.into());
        self
    }

    pub fn allows_type(&self, job_type: &str) -> bool {
        self.types.contains(job_type)
    }

    pub fn allows_queue(&self, queue: &str) -> bool {
        self.queues.contains(queue)
    }

    /// The granted job types, sorted.
    pub fn types(&self) -> impl Iterator<Item = &str> {
        self.types.iter().map(String::as_str)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ProducerKind {
    /// Trusted code compiled into the application.
    Module,
    /// A sandboxed package: held to a [`Quota`], its own queue and clamped options.
    Package,
}

impl Producer {
    /// `module:<name>` or `package:<id>`, as stored.
    pub fn key(&self) -> String {
        match self.kind {
            ProducerKind::Module => format!("module:{}", self.name),
            ProducerKind::Package => format!("package:{}", self.name),
        }
    }

    /// The module name or package id.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// A sandboxed package (untrusted), not a module.
    pub fn is_package(&self) -> bool {
        self.kind == ProducerKind::Package
    }

    /// What it may enqueue.
    pub fn grants(&self) -> &Grants {
        &self.grants
    }

    pub(crate) fn mint(&self) -> u64 {
        self.mint
    }

    fn checked(kind: ProducerKind, name: &str, grants: Grants, mint: u64) -> Result<Self> {
        let producer = Self {
            kind,
            name: name.to_owned(),
            grants: Arc::new(grants),
            mint,
        };
        let valid = !name.is_empty()
            && producer.key().len() <= PRODUCER_MAX
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.-".contains(c));
        if valid {
            Ok(producer)
        } else {
            Err(Error::invalid(
                "producer",
                "must be lower-case letters, digits, `_`, `.` or `-`",
            ))
        }
    }
}

/// The host's capability to create [`Producer`]s. Exactly one exists per
/// [`JobsBuilder::build`](crate::JobsBuilder::build), which consumes its builder; it can
/// be neither cloned nor constructed elsewhere, and the producers it makes are accepted
/// only by the jobs system built with it. The host keeps it and never hands it to modules
/// or packages.
///
/// ```compile_fail
/// # fn f(mint: &corlith_jobs::ProducerMint) {
/// let second: corlith_jobs::ProducerMint = mint.clone();
/// # }
/// ```
#[derive(Debug)]
pub struct ProducerMint {
    id: u64,
}

/// Distinct ids for the mints of one process.
static MINTS: AtomicU64 = AtomicU64::new(1);

impl ProducerMint {
    pub(crate) fn new() -> Self {
        Self {
            id: MINTS.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// The producer of a trusted module (`module:<name>`), allowed to enqueue what
    /// `grants` names.
    pub fn module(&self, name: &str, grants: Grants) -> Result<Producer> {
        Producer::checked(ProducerKind::Module, name, grants, self.id)
    }

    /// The producer of a sandboxed package (`package:<id>`); pass the package's verified id,
    /// never a name the package chose. It may enqueue only types of `grants` that are
    /// registered as package types.
    pub fn package(&self, id: &str, grants: Grants) -> Result<Producer> {
        Producer::checked(ProducerKind::Package, id, grants, self.id)
    }
}

/// Limits on an untrusted producer (every package; a module only if given one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quota {
    /// Unfinished (pending or running) jobs it may have at once.
    pub max_pending: u64,
    /// Largest serialized payload it may enqueue.
    pub max_payload_bytes: usize,
    /// Payload bytes its unfinished jobs may hold together.
    pub max_pending_bytes: u64,
    /// The queue a package's jobs go to, if not to the one of all packages.
    pub queue: Option<&'static str>,
    /// Shortest gap between two firings of a schedule it registers.
    pub min_schedule_interval: Duration,
    /// Schedules it may register.
    pub max_schedules: usize,
    /// Highest priority it may use (higher values are lowered to this).
    pub max_priority: i32,
    /// Furthest in the future a job of it may be due.
    pub max_delay: Duration,
}

impl Quota {
    /// The default for modules ([`JobsConfig::module_quota`](crate::JobsConfig)): at most
    /// 100,000 unfinished jobs each, so no module can grow the queue without bound; no
    /// other restriction (modules are trusted code).
    pub const MODULE: Self = Self {
        max_pending: 100_000,
        max_payload_bytes: usize::MAX,
        max_pending_bytes: u64::MAX,
        queue: None,
        min_schedule_interval: Duration::ZERO,
        max_schedules: usize::MAX,
        max_priority: i32::MAX,
        max_delay: Duration::from_secs(10 * 365 * 24 * 3600),
    };
}

impl Default for Quota {
    /// The default for packages: 1000 unfinished jobs, 64 KiB payloads, at most 10
    /// schedules firing at most every five minutes, priority at most 0, due within 7 days.
    fn default() -> Self {
        Self {
            max_pending: 1000,
            max_payload_bytes: 64 * 1024,
            max_pending_bytes: u64::MAX,
            queue: None,
            min_schedule_interval: Duration::from_secs(300),
            max_schedules: 10,
            max_priority: 0,
            max_delay: Duration::from_secs(7 * 24 * 3600),
        }
    }
}

/// A deduplication key, as given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UniqueKey {
    /// From [`NewJob::unique_key`]: scoped to the producer and job type.
    Producer(String),
    /// A schedule tick: scoped to the producer and schedule, in the scheduler's own
    /// namespace, which no [`NewJob::unique_key`] can reach.
    Tick { schedule: String, tick: i64 },
}

impl UniqueKey {
    /// The stored key: a digest of the namespace and the key, so keys of different
    /// producers, job types or schedules can never be equal (no separator ambiguity, and a
    /// fixed length whatever the parts).
    pub(crate) fn stored(&self, producer: &Producer, job_type: &str) -> String {
        let mut digest = Sha256::new();
        let field = |digest: &mut Sha256, part: &[u8]| {
            digest.update((part.len() as u64).to_be_bytes());
            digest.update(part);
        };
        field(&mut digest, producer.key().as_bytes());
        let prefix = match self {
            Self::Producer(key) => {
                field(&mut digest, job_type.as_bytes());
                field(&mut digest, key.as_bytes());
                "u"
            }
            Self::Tick { schedule, tick } => {
                field(&mut digest, schedule.as_bytes());
                field(&mut digest, &tick.to_be_bytes());
                "s"
            }
        };
        format!("{prefix}:{}", hex::encode(digest.finalize()))
    }
}

/// A job to enqueue, with its options. Built from a typed [`Job`] with [`NewJob::new`].
#[derive(Clone)]
pub struct NewJob {
    pub(crate) job_type: &'static str,
    pub(crate) queue: String,
    pub(crate) payload: Value,
    pub(crate) summary: Value,
    pub(crate) priority: i32,
    pub(crate) run_at: Option<DateTime<Utc>>,
    pub(crate) delay: Option<Duration>,
    pub(crate) unique_key: Option<UniqueKey>,
    pub(crate) max_attempts: Option<u32>,
    pub(crate) timeout: Option<Duration>,
    pub(crate) sensitive: bool,
    pub(crate) producer: Producer,
}

/// Never shows the payload.
impl fmt::Debug for NewJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewJob")
            .field("job_type", &self.job_type)
            .field("queue", &self.queue)
            .field("priority", &self.priority)
            .field("run_at", &self.run_at)
            .field("delay", &self.delay)
            .field("unique_key", &self.unique_key)
            .field("producer", &self.producer)
            .finish_non_exhaustive()
    }
}

impl NewJob {
    /// Serialize `job`, enqueued by `producer`; defaults: its type's queue, priority 0, due
    /// now, the configured attempts and timeout.
    pub fn new<J: Job>(producer: &Producer, job: &J) -> Result<Self> {
        let payload = serde_json::to_value(job).map_err(Error::internal)?;
        Ok(Self {
            job_type: J::TYPE,
            queue: J::QUEUE.to_owned(),
            payload,
            summary: job.summary(),
            priority: 0,
            run_at: None,
            delay: None,
            unique_key: None,
            max_attempts: None,
            timeout: None,
            sensitive: J::SENSITIVE,
            producer: producer.clone(),
        })
    }

    /// The queue (a package's jobs always go to
    /// [`JobsConfig::package_queue`](crate::JobsConfig::package_queue)).
    pub fn queue(mut self, queue: impl Into<String>) -> Self {
        self.queue = queue.into();
        self
    }

    /// Higher runs first among due jobs of a queue.
    pub fn priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    /// Not before `at`.
    pub fn run_at(mut self, at: DateTime<Utc>) -> Self {
        self.run_at = Some(at);
        self.delay = None;
        self
    }

    /// Not before `delay` from now.
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = Some(delay);
        self.run_at = None;
        self
    }

    /// Deduplicate: while an unfinished job of the same producer and type holds `key`,
    /// enqueueing another with the same key returns the existing one
    /// ([`Enqueued::deduplicated`]). Keys never match across producers or types.
    pub fn unique_key(mut self, key: impl Into<String>) -> Self {
        self.unique_key = Some(UniqueKey::Producer(key.into()));
        self
    }

    pub(crate) fn tick_key(mut self, schedule: &str, tick: i64) -> Self {
        self.unique_key = Some(UniqueKey::Tick {
            schedule: schedule.to_owned(),
            tick,
        });
        self
    }

    /// Attempts before the job is dead (at least 1).
    pub fn max_attempts(mut self, attempts: u32) -> Self {
        self.max_attempts = Some(attempts);
        self
    }

    /// Wall-clock limit of one attempt; a slower attempt is aborted and counts as failed.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Erase the payload once the job is final (see [`Job::SENSITIVE`]).
    pub fn sensitive(mut self) -> Self {
        self.sensitive = true;
        self
    }

    pub fn producer(&self) -> &Producer {
        &self.producer
    }

    pub fn job_type(&self) -> &'static str {
        self.job_type
    }

    pub(crate) fn validate(&self) -> Result<()> {
        check_type(self.job_type)?;
        check_queue(&self.queue)?;
        if let Some(UniqueKey::Producer(key)) = &self.unique_key
            && (key.is_empty()
                || key.chars().count() > KEY_MAX
                || key.chars().any(char::is_control))
        {
            return Err(Error::invalid(
                "unique_key",
                format!("must be 1 to {KEY_MAX} characters without control characters"),
            ));
        }
        if self.max_attempts == Some(0) || self.max_attempts.is_some_and(|n| n > i32::MAX as u32) {
            return Err(Error::invalid("max_attempts", "must be at least 1"));
        }
        if self.timeout.is_some_and(|timeout| timeout.is_zero()) {
            return Err(Error::invalid("timeout", "must be greater than zero"));
        }
        Ok(())
    }
}

/// Job type names: dot-separated `snake_case` segments.
pub(crate) fn check_type(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= TYPE_MAX
        && name.split('.').all(|segment| {
            segment.starts_with(|c: char| c.is_ascii_lowercase())
                && segment
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        });
    if valid {
        Ok(())
    } else {
        Err(Error::invalid(
            "job_type",
            format!(
                "`{name}` must be dot-separated lower-case snake_case, at most {TYPE_MAX} characters"
            ),
        ))
    }
}

/// Queue names: lower-case `snake_case`.
pub(crate) fn check_queue(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= QUEUE_MAX
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if valid {
        Ok(())
    } else {
        Err(Error::invalid(
            "queue",
            format!("`{name}` must be lower-case snake_case, at most {QUEUE_MAX} characters"),
        ))
    }
}

/// The result of an enqueue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enqueued {
    pub id: Uuid,
    /// An unfinished job with the same unique key already existed; `id` is that job.
    pub deduplicated: bool,
}

/// What a handler knows about the job it runs.
#[derive(Debug, Clone)]
pub struct JobContext {
    pub(crate) id: Uuid,
    pub(crate) job_type: String,
    pub(crate) queue: String,
    pub(crate) attempt: u32,
    pub(crate) max_attempts: u32,
    pub(crate) cancel: watch::Receiver<bool>,
    /// The claim's lease token: unique to this attempt.
    pub(crate) token: Uuid,
    pub(crate) effects: Option<Effects>,
    pub(crate) time: TimeSource,
}

/// What [`JobContext::claim_effect`] needs: the database (absent in unit tests).
#[derive(Debug, Clone)]
pub(crate) struct Effects {
    pub db: Db,
}

/// Longest side-effect name.
pub const EFFECT_NAME_MAX: usize = 64;

/// What [`JobContext::claim_effect`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectClaim {
    /// This attempt holds the claim: perform the side effect now (and
    /// [`release`](JobContext::release_effect) it if it certainly did not happen).
    Claimed,
    /// An earlier attempt (of this job, on any instance) claimed it: it was performed, or
    /// its outcome is unknown. Do not perform it again.
    AlreadyClaimed,
}

/// What [`JobContext::clear_abandoned_effect`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbandonedEffect {
    /// No earlier attempt left the effect claimed.
    None,
    /// One did, and so lately that what it had begun may still be under way: look again then.
    Settling(Duration),
    /// One did. Its claim is gone, and the payload given is the job's.
    Cleared,
}

/// Another job that holds a unique key ([`JobContext::key_holder`]).
#[derive(Clone)]
pub struct KeyHolder {
    pub running: bool,
    /// Its payload: it is of the type of the job that asks.
    pub payload: Value,
}

/// Never shows the payload.
impl fmt::Debug for KeyHolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyHolder")
            .field("running", &self.running)
            .finish_non_exhaustive()
    }
}

impl JobContext {
    /// The job's id: the same on every attempt.
    pub fn id(&self) -> Uuid {
        self.id
    }

    /// A key unique to this attempt (`<job id>:<attempt>:<lease token>`), for side effects
    /// that may be repeated per attempt but never twice within one.
    pub fn attempt_key(&self) -> String {
        format!("{}:{}:{}", self.id, self.attempt, self.token.simple())
    }

    /// Claim side effect `name` (sending one email, charging once) for this job, once across
    /// all of its attempts and all instances. The claim is taken in one transaction that
    /// first re-checks that this attempt still holds the job's lease, so an attempt whose
    /// lease was lost (and whose job another instance may be running) can never claim:
    /// delivery is at least once, a claimed side effect at most once.
    ///
    /// Errors: a [`JobError::Retry`] when the lease is no longer held (stop at once; the
    /// result is dropped anyway) or the database failed.
    pub async fn claim_effect(&self, name: &str) -> Result<EffectClaim, JobError> {
        check_effect(name)?;
        let Some(effects) = &self.effects else {
            return Ok(EffectClaim::Claimed);
        };
        let mut tx = effects.db.begin_write().await?;
        let now = self.time.now_in(&mut tx).await?;
        self.check_lease(&mut tx, now).await?;
        tx.execute(
            &Query::insert()
                .into_table(EFFECTS_TABLE)
                .columns(["job_id", "name", "claimed_by", "created_at"])
                .values([
                    self.id.into(),
                    name.into(),
                    self.token.into(),
                    Timestamp::saturating(now).into(),
                ])
                .map_err(Error::internal)?
                .on_conflict(insert_ignore(&["job_id", "name"]))
                .to_owned(),
        )
        .await?;
        let (holder,): (Uuid,) = tx
            .fetch_one(
                &Query::select()
                    .column("claimed_by")
                    .from(EFFECTS_TABLE)
                    .and_where(Expr::col("job_id").eq(self.id))
                    .and_where(Expr::col("name").eq(name))
                    .to_owned(),
            )
            .await?;
        tx.commit().await?;
        Ok(if holder == self.token {
            EffectClaim::Claimed
        } else {
            EffectClaim::AlreadyClaimed
        })
    }

    /// Give back this attempt's claim of `name` because the side effect certainly did not
    /// happen (the server refused before accepting anything), so a later attempt may
    /// perform it. Only the attempt that claimed it, while it holds the lease, can.
    pub async fn release_effect(&self, name: &str) -> Result<(), JobError> {
        check_effect(name)?;
        let Some(effects) = &self.effects else {
            return Ok(());
        };
        let mut tx = effects.db.begin_write().await?;
        let now = self.time.now_in(&mut tx).await?;
        self.check_lease(&mut tx, now).await?;
        tx.execute(
            &Query::delete()
                .from_table(EFFECTS_TABLE)
                .and_where(Expr::col("job_id").eq(self.id))
                .and_where(Expr::col("name").eq(name))
                .and_where(Expr::col("claimed_by").eq(self.token))
                .to_owned(),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Take away the claim of `name` that an attempt which is gone left behind, and keep `payload`
    /// ([`keep`](Self::keep)) with it, both or neither: so what a later attempt makes of the claim
    /// (one more try whose outcome nobody knows, say) is written down exactly once. This attempt
    /// has the lease, so the one that claimed has lost it; `settled` is how long after its claim
    /// what it had begun can still go on, should it not know that yet. A claim younger than that is
    /// left alone.
    ///
    /// Errors: a [`JobError::Retry`] when the lease is no longer held or the database failed.
    pub async fn clear_abandoned_effect(
        &self,
        name: &str,
        settled: Duration,
        payload: &impl Serialize,
    ) -> Result<AbandonedEffect, JobError> {
        check_effect(name)?;
        let Some(effects) = &self.effects else {
            return Ok(AbandonedEffect::None);
        };
        let mut tx = effects.db.begin_write().await?;
        let now = self.time.now_in(&mut tx).await?;
        self.check_lease(&mut tx, now).await?;
        let left: Option<(Timestamp,)> = tx
            .fetch_optional(
                &Query::select()
                    .column("created_at")
                    .from(EFFECTS_TABLE)
                    .and_where(Expr::col("job_id").eq(self.id))
                    .and_where(Expr::col("name").eq(name))
                    .and_where(Expr::col("claimed_by").ne(self.token))
                    .to_owned(),
            )
            .await?;
        let Some((claimed_at,)) = left else {
            return Ok(AbandonedEffect::None);
        };
        let age = (now - claimed_at.as_datetime())
            .to_std()
            .unwrap_or_default();
        if age < settled {
            return Ok(AbandonedEffect::Settling(settled - age));
        }
        tx.execute(
            &Query::delete()
                .from_table(EFFECTS_TABLE)
                .and_where(Expr::col("job_id").eq(self.id))
                .and_where(Expr::col("name").eq(name))
                .to_owned(),
        )
        .await?;
        self.keep_in(&mut tx, payload).await?;
        tx.commit().await?;
        Ok(AbandonedEffect::Cleared)
    }

    /// Keep `payload` as this job's from now on: what a later attempt has to know of this one
    /// (that a request was counted, say). It must read as the job's type does, and is as visible as
    /// the payload was: never a secret that is not to be stored. Only the attempt holding the lease
    /// can.
    ///
    /// Errors: a [`JobError::Retry`] when the lease is no longer held or the database failed.
    pub async fn keep(&self, payload: &impl Serialize) -> Result<(), JobError> {
        let Some(effects) = &self.effects else {
            return Ok(());
        };
        let mut tx = effects.db.begin_write().await?;
        let now = self.time.now_in(&mut tx).await?;
        self.check_lease(&mut tx, now).await?;
        self.keep_in(&mut tx, payload).await?;
        tx.commit().await?;
        Ok(())
    }

    /// [`keep`](Self::keep), in a transaction that found the lease held.
    async fn keep_in(&self, tx: &mut Tx, payload: &impl Serialize) -> Result<(), JobError> {
        let payload = serde_json::to_value(payload).map_err(Error::internal)?;
        let bytes = serde_json::to_vec(&payload).map_err(Error::internal)?.len();
        tx.execute(
            &Query::update()
                .table(crate::queue::TABLE)
                .value("payload", payload)
                .value("payload_bytes", i64::try_from(bytes).unwrap_or(i64::MAX))
                .and_where(Expr::col("id").eq(self.id))
                .to_owned(),
        )
        .await?;
        Ok(())
    }

    /// Give up this job's [`NewJob::unique_key`] while it runs: from now on, enqueueing a job
    /// with the same key makes a new one (which waits to run) instead of returning this one.
    /// For a job that reads what it works on only after it starts, so a change made while it
    /// runs is followed by the next job rather than lost in this one. Only the attempt holding
    /// the lease can.
    ///
    /// Errors: a [`JobError::Retry`] when the lease is no longer held or the database failed.
    pub async fn release_unique_key(&self) -> Result<(), JobError> {
        let Some(effects) = &self.effects else {
            return Ok(());
        };
        let mut tx = effects.db.begin_write().await?;
        let now = self.time.now_in(&mut tx).await?;
        self.check_lease(&mut tx, now).await?;
        tx.execute(
            &Query::update()
                .table(crate::queue::TABLE)
                .value("unique_key", Option::<String>::None)
                .and_where(Expr::col("id").eq(self.id))
                .to_owned(),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The unfinished job of this one's type, other than this one, that holds `key` as its
    /// [`NewJob::unique_key`] by `producer`. (Its payload is as visible to this job as its own.)
    pub async fn key_holder(
        &self,
        producer: &Producer,
        key: &str,
    ) -> Result<Option<KeyHolder>, JobError> {
        let Some(effects) = &self.effects else {
            return Ok(None);
        };
        let stored = UniqueKey::Producer(key.to_owned()).stored(producer, &self.job_type);
        let found: Option<(String, Option<Json<Value>>)> = effects
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["state", "payload"])
                    .from(crate::queue::TABLE)
                    .and_where(Expr::col("unique_key").eq(stored))
                    .and_where(Expr::col("id").ne(self.id))
                    .to_owned(),
            )
            .await?;
        Ok(found.map(|(state, payload)| KeyHolder {
            running: state == JobState::Running.as_str(),
            payload: payload.map_or(Value::Null, |json| json.0),
        }))
    }

    /// Hold `key` instead of the unique key this job has, taking it from whichever job of this type
    /// holds it. `false`, and nothing is changed, when a job took this one's key in the same way
    /// before: that job stands in this one's place. Only the attempt holding the lease can.
    ///
    /// Two jobs may reach for one key at the same moment, and the database lets one of them have
    /// it. The other asks again, a few times at most.
    ///
    /// It is no lock: having taken the key says nothing about what the job that had it does
    /// meanwhile, which may be running still, and goes on. What must not happen twice needs a guard
    /// of its own.
    ///
    /// Errors: a [`JobError::Defer`] when others were first every time, which says nothing about
    /// the job and must not cost it an attempt; a [`JobError::Retry`] when the lease is no longer
    /// held or the database failed.
    pub async fn take_unique_key(&self, producer: &Producer, key: &str) -> Result<bool, JobError> {
        let Some(effects) = &self.effects else {
            return Ok(true);
        };
        let stored = UniqueKey::Producer(key.to_owned()).stored(producer, &self.job_type);
        let mut pause = TAKE_PAUSE;
        for _ in 0..TAKE_TRIES {
            match self.try_take(&effects.db, &stored).await? {
                Some(taken) => return Ok(taken),
                None => tokio::time::sleep(pause).await,
            }
            pause *= 2;
        }
        Err(JobError::Defer(TAKE_LATER))
    }

    /// [`take_unique_key`](Self::take_unique_key), once. `None`, and nothing is changed: another
    /// job took the key in the same moment.
    async fn try_take(&self, db: &Db, stored: &str) -> Result<Option<bool>, JobError> {
        let mut tx = db.begin_write().await?;
        let now = self.time.now_in(&mut tx).await?;
        self.check_lease(&mut tx, now).await?;
        let (held,): (Option<String>,) = tx
            .fetch_one(
                &Query::select()
                    .column("unique_key")
                    .from(crate::queue::TABLE)
                    .and_where(Expr::col("id").eq(self.id))
                    .to_owned(),
            )
            .await?;
        let Some(held) = held else {
            return Ok(Some(false));
        };
        if held == stored {
            return Ok(Some(true));
        }
        // Looked up first: an update that finds nothing locks the gap where the key would be, and two
        // jobs doing that at once give each other up.
        let holder: Option<(Uuid,)> = tx
            .fetch_optional(
                &Query::select()
                    .column("id")
                    .from(crate::queue::TABLE)
                    .and_where(Expr::col("unique_key").eq(stored))
                    .to_owned(),
            )
            .await?;
        let taken = self.hand_over(&mut tx, holder.map(|(id,)| id), stored);
        match taken.await {
            Ok(()) => {}
            Err(error) if unique_violation(&error).is_some() || is_transient(&error) => {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        }
        tx.commit().await?;
        Ok(Some(true))
    }

    /// Take the key `stored` from the job `holder`, if one has it, and give it to this one.
    pub(crate) async fn hand_over(
        &self,
        tx: &mut Tx,
        holder: Option<Uuid>,
        stored: &str,
    ) -> Result<()> {
        let keep = |id: Uuid, key: Option<&str>| {
            Query::update()
                .table(crate::queue::TABLE)
                .value("unique_key", key.map(str::to_owned))
                .and_where(Expr::col("id").eq(id))
                .to_owned()
        };
        if let Some(holder) = holder {
            // Only while it still has this key: it may have ended, or taken another, since it was
            // looked up.
            let mut released = keep(holder, None);
            released.and_where(Expr::col("unique_key").eq(stored));
            tx.execute(&released).await?;
        }
        tx.execute(&keep(self.id, Some(stored))).await?;
        Ok(())
    }

    /// Lock the job's row if this attempt still holds its lease, and the lease has not run
    /// out by the database's clock (an expired lease may be recovered by another instance
    /// at any moment, even if nobody has yet); otherwise fail.
    async fn check_lease(&self, tx: &mut Tx, now: DateTime<Utc>) -> Result<(), JobError> {
        let held: Option<(Uuid,)> = tx
            .fetch_optional(
                &Query::select()
                    .column("id")
                    .from(crate::queue::TABLE)
                    .and_where(Expr::col("id").eq(self.id))
                    .and_where(Expr::col("lease_token").eq(self.token))
                    .and_where(Expr::col("state").eq(JobState::Running.as_str()))
                    .and_where(Expr::col("lease_expires_at").gt(Timestamp::saturating(now)))
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?;
        if held.is_none() {
            return Err(JobError::retry(LEASE_LOST));
        }
        Ok(())
    }

    pub fn job_type(&self) -> &str {
        &self.job_type
    }

    pub fn queue(&self) -> &str {
        &self.queue
    }

    /// This attempt, counted from 1.
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    /// No retry follows a failure of this attempt.
    pub fn is_last_attempt(&self) -> bool {
        self.attempt >= self.max_attempts
    }

    /// Cancellation was requested, or the lease could not be renewed; stop at once. (A
    /// handler that does not check is aborted.)
    pub fn is_cancelled(&self) -> bool {
        *self.cancel.borrow()
    }

    /// Resolves when cancellation is requested or the lease is lost.
    pub async fn cancelled(&mut self) {
        let _ = self.cancel.wait_for(|cancelled| *cancelled).await;
    }

    /// The current time from the jobs system's time source (the database server's clock),
    /// the same on every instance.
    pub async fn now(&self) -> Result<DateTime<Utc>, JobError> {
        Ok(self.time.now().await?)
    }
}

pub(crate) const EFFECTS_TABLE: &str = "job_effects";
pub(crate) const LEASE_LOST: &str = "the attempt no longer holds the job's lease";

fn check_effect(name: &str) -> Result<(), JobError> {
    if name.is_empty() || name.len() > EFFECT_NAME_MAX || name.chars().any(char::is_control) {
        return Err(JobError::permanent(format!(
            "a side-effect name must be 1 to {EFFECT_NAME_MAX} bytes without control characters"
        )));
    }
    Ok(())
}

/// Runs jobs of type `J`. Implemented for async closures `Fn(J, JobContext)`.
#[async_trait]
pub trait Handler<J: Job>: Send + Sync + 'static {
    async fn handle(&self, job: J, ctx: JobContext) -> Result<(), JobError>;
}

#[async_trait]
impl<J, F, Fut> Handler<J> for F
where
    J: Job,
    F: Fn(J, JobContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<(), JobError>> + Send + 'static,
{
    async fn handle(&self, job: J, ctx: JobContext) -> Result<(), JobError> {
        (self)(job, ctx).await
    }
}

/// A handler with its job type erased, as the registry keeps it.
#[async_trait]
pub(crate) trait ErasedHandler: Send + Sync {
    async fn run(&self, payload: Value, ctx: JobContext) -> Result<(), JobError>;
    fn redact_error(&self, payload: &Value, message: &str) -> String;
    fn succeeded_retention(&self) -> Option<Duration>;
}

pub(crate) struct Typed<J, H> {
    handler: H,
    job: PhantomData<fn() -> J>,
}

impl<J, H> Typed<J, H> {
    pub(crate) fn new(handler: H) -> Self {
        Self {
            handler,
            job: PhantomData,
        }
    }
}

#[async_trait]
impl<J: Job, H: Handler<J>> ErasedHandler for Typed<J, H> {
    fn succeeded_retention(&self) -> Option<Duration> {
        J::SUCCEEDED_RETENTION
    }

    async fn run(&self, payload: Value, ctx: JobContext) -> Result<(), JobError> {
        let job: J = serde_json::from_value(payload).map_err(|_| {
            // serde's message may quote payload text, so it is not passed on.
            JobError::Permanent(format!("the payload is not a valid `{}` job", J::TYPE))
        })?;
        self.handler.handle(job, ctx).await
    }

    /// A panic in the job type's own redaction must not escape into the worker (it would
    /// strand the job as running): its error text is then withheld entirely.
    fn redact_error(&self, payload: &Value, message: &str) -> String {
        match serde_json::from_value::<J>(payload.clone()) {
            Ok(job) => std::panic::catch_unwind(AssertUnwindSafe(|| job.redact_error(message)))
                .unwrap_or_else(|_| REDACTION_FAILED.to_owned()),
            Err(_) => message.to_owned(),
        }
    }
}

/// Stored instead of an error text whose redaction panicked.
pub(crate) const REDACTION_FAILED: &str = "[error text withheld: its redaction failed]";

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    #[derive(Serialize, Deserialize)]
    struct Ping {
        to: String,
    }

    impl Job for Ping {
        const TYPE: &'static str = "test.ping";
        const QUEUE: &'static str = "pings";
        fn redact_error(&self, message: &str) -> String {
            message.replace("bad", "***")
        }
    }

    #[test]
    fn names_are_checked() {
        for good in ["mail.send", "a", "a1_b.c2"] {
            assert!(check_type(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "Mail.send",
            "mail..send",
            ".a",
            "1a",
            "a-b",
            &"a".repeat(129),
        ] {
            assert!(check_type(bad).is_err(), "{bad}");
        }
        for good in ["default", "mail", "q_1"] {
            assert!(check_queue(good).is_ok(), "{good}");
        }
        for bad in ["", "Mail", "a.b", "1q", &"q".repeat(65)] {
            assert!(check_queue(bad).is_err(), "{bad}");
        }
        let mint = ProducerMint::new();
        assert!(mint.module("mail", Grants::new()).is_ok());
        assert!(mint.package("my-pkg.v2", Grants::new()).is_ok());
        assert!(mint.package("Bad", Grants::new()).is_err());
        assert!(mint.package("", Grants::new()).is_err());
        let package = mint
            .package("x", Grants::new().job::<Ping>())
            .expect("valid");
        assert_eq!(package.key(), "package:x");
        assert_eq!(package.name(), "x");
        assert!(package.is_package());
        let module = mint.module("app", Grants::new()).expect("valid");
        assert_eq!(module.key(), "module:app");
        assert!(!module.is_package());
        // Keys of different producers, types or schedules never collide.
        let key = UniqueKey::Producer("k".into());
        assert_ne!(key.stored(&package, "a.b"), key.stored(&module, "a.b"));
        assert_ne!(key.stored(&module, "a.b"), key.stored(&module, "a.c"));
        let tick = UniqueKey::Tick {
            schedule: "k".into(),
            tick: 1,
        };
        assert!(tick.stored(&module, "a.b").starts_with("s:"));
        assert!(key.stored(&module, "a.b").starts_with("u:"));
        assert_eq!(key.stored(&module, "a.b").len(), 66);
    }

    #[test]
    fn options_are_validated_and_debug_hides_the_payload() {
        let producer = ProducerMint::new()
            .module("app", Grants::new())
            .expect("valid");
        let job = NewJob::new(
            &producer,
            &Ping {
                to: "secret@example.com".into(),
            },
        )
        .expect("serializes");
        assert_eq!(job.queue, "pings");
        assert_eq!(job.job_type(), "test.ping");
        assert_eq!(job.producer(), &producer);
        assert!(!format!("{job:?}").contains("secret"));
        assert!(job.clone().validate().is_ok());
        assert!(job.clone().unique_key("").validate().is_err());
        assert!(job.clone().unique_key("a\nb").validate().is_err());
        assert!(job.clone().unique_key("k".repeat(256)).validate().is_err());
        assert!(job.clone().max_attempts(0).validate().is_err());
        assert!(job.clone().timeout(Duration::ZERO).validate().is_err());
        assert!(job.clone().queue("Bad").validate().is_err());
        let timed = job.clone().delay(Duration::from_secs(1)).run_at(Utc::now());
        assert!(timed.delay.is_none() && timed.run_at.is_some());
        let delayed = job.run_at(Utc::now()).delay(Duration::from_secs(1));
        assert!(delayed.run_at.is_none() && delayed.delay.is_some());
    }

    #[test]
    fn states_and_errors() {
        for state in JobState::ALL {
            assert_eq!(JobState::parse(state.as_str()), Some(state));
            assert_eq!(state.to_string(), state.as_str());
        }
        assert_eq!(JobState::parse("nope"), None);
        assert!(JobState::Dead.is_final() && !JobState::Running.is_final());
        assert_eq!(
            JobError::from(Error::invalid("a", "b")),
            JobError::Permanent("validation failed: a: b".into())
        );
        assert!(matches!(
            JobError::from(Error::storage("down")),
            JobError::Retry(_)
        ));
        assert_eq!(JobError::retry("x").to_string(), "x");
        assert_eq!(JobError::permanent("y").to_string(), "y");
        assert_eq!(
            JobError::Defer(Duration::from_millis(5)).to_string(),
            "deferred for 5ms"
        );
        assert_eq!(
            JobError::RetryAfter {
                after: Duration::ZERO,
                message: "z".into()
            }
            .to_string(),
            "z"
        );
    }

    #[tokio::test]
    async fn erased_handlers_decode_and_redact() {
        let typed = Typed::<Ping, _>::new(|job: Ping, _ctx: JobContext| async move {
            Err(JobError::retry(format!("bad {}", job.to)))
        });
        let (_cancel, receiver) = watch::channel(false);
        let ctx = JobContext {
            id: Uuid::nil(),
            job_type: "test.ping".into(),
            queue: "pings".into(),
            attempt: 1,
            max_attempts: 1,
            cancel: receiver,
            token: Uuid::nil(),
            effects: None,
            time: TimeSource::Manual(std::sync::Arc::new(crate::SystemClock)),
        };
        assert!(
            ctx.attempt_key()
                .starts_with("00000000-0000-0000-0000-000000000000:1:")
        );
        assert!(ctx.now().await.is_ok());
        assert_eq!(ctx.claim_effect("send").await, Ok(EffectClaim::Claimed));
        assert_eq!(ctx.release_effect("send").await, Ok(()));
        assert!(ctx.claim_effect("").await.is_err());
        assert!(ctx.release_effect(&"x".repeat(65)).await.is_err());
        assert!(ctx.is_last_attempt() && !ctx.is_cancelled());
        let result = typed.run(json!({"to": "x"}), ctx.clone()).await;
        assert_eq!(result, Err(JobError::Retry("bad x".into())));
        let invalid = typed.run(json!({"secret": 1}), ctx).await;
        assert_eq!(
            invalid,
            Err(JobError::Permanent(
                "the payload is not a valid `test.ping` job".into()
            ))
        );
        assert_eq!(typed.redact_error(&json!({"to": "x"}), "bad"), "***");
        assert_eq!(typed.redact_error(&json!(1), "bad"), "bad");
    }

    #[derive(Serialize, Deserialize)]
    struct Panicky;

    impl Job for Panicky {
        const TYPE: &'static str = "test.panicky";
        fn redact_error(&self, _message: &str) -> String {
            panic!("redaction bug")
        }
    }

    #[test]
    fn a_panicking_redaction_withholds_the_text() {
        let typed =
            Typed::<Panicky, _>::new(|_job: Panicky, _ctx: JobContext| async move { Ok(()) });
        assert_eq!(typed.redact_error(&json!(null), "secret"), REDACTION_FAILED);
    }
}
