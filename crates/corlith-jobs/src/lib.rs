//! Durable background jobs and scheduling, stored in the application database.
//!
//! There is no broker: the `jobs` table is the queue, so a site runs the same way as one
//! process on SQLite or as several instances against one Postgres, MySQL or MariaDB server.
//!
//! * **Jobs** are typed payloads ([`Job`]): serde values registered under a stable type name
//!   with a [`Handler`] ([`Jobs::register`]). [`Jobs::enqueue`] commits a job on its own;
//!   [`Jobs::enqueue_in`] writes it inside the caller's [`Tx`](corlith_db::Tx), so the job
//!   exists exactly when the data change that caused it commits (the transactional outbox).
//!   A [`NewJob`] carries the options: queue, priority, delay or `run_at`, a unique key
//!   (deduplication while the job is unfinished), attempts, timeout, sensitivity and the
//!   [`Producer`] (created only by the host, through the [`ProducerMint`]) that namespaces
//!   its unique keys and whose [`Quota`] applies.
//! * **Workers** ([`Worker`]) claim jobs per queue up to a concurrency limit, run each
//!   handler in its own task (a panic fails that job, not the worker), keep a lease alive
//!   with heartbeats, retry failures with exponential backoff and jitter ([`Backoff`]),
//!   and move a job that keeps failing to the `dead` state with a bounded, redacted error.
//!   Delivery is at least once: a job whose worker dies is recovered when its lease runs
//!   out, so handlers must be idempotent; [`JobContext::claim_effect`] performs a side effect
//!   at most once across attempts and instances (fenced by the lease). A worker that cannot
//!   renew its lease in time cancels and aborts the handler before the lease expires.
//! * **Claiming** takes `SELECT … FOR UPDATE SKIP LOCKED` on Postgres, MySQL and MariaDB,
//!   and the database write lock (`BEGIN IMMEDIATE`) on SQLite; every later transition is
//!   a compare-and-swap on the claim's lease token (see `docs/ARCHITECTURE.md`,
//!   "Background jobs"). In a queue packages share, producers take turns, so none delays the
//!   others.
//! * **Pausing** a queue ([`Jobs::pause_in`]) holds back the jobs that may wait
//!   ([`Job::WAITS_WHILE_PAUSED`]), in every process, until it is resumed.
//! * **Schedules** ([`Schedule`]) fire a job by cron expression (in a time zone) or fixed
//!   interval. Every instance runs the scheduler; a compare-and-swap on the schedule's
//!   next tick makes exactly one of them fire each tick, with no leader.
//! * **Administration**: counts, listing and inspection (payloads never shown, only the
//!   job's own redacted [`Job::summary`]), why each attempt failed ([`Jobs::attempts`]), retry, cancel, purge and retention pruning;
//!   in-process [`Metrics`]; lifecycle hooks on the [`HookBus`](corlith_core::HookBus)
//!   ([`hooks`]).
//! * Time comes from the database server's clock for everything instances compare
//!   (leases, run times, schedule ticks), so clock skew between instances cannot recover a
//!   live job; tests replace it (`testing` feature: `testing::ManualClock` with
//!   `JobsBuilder::manual_time`, and `testing::InlineRunner`).

mod admin;
mod attempts;
mod backoff;
mod claim;
mod clock;
mod due;
pub mod hooks;
mod job;
mod metrics;
mod pause;
mod queue;
mod redact;
mod schedule;
mod schema;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod worker;

pub use crate::admin::{CancelOutcome, JobCount, JobFilter, JobInfo, Purge, Retention};
pub use crate::attempts::{AttemptOutcome, JobAttempt};
pub use crate::backoff::Backoff;
pub use crate::clock::{Clock, SystemClock};
pub use crate::due::DueReport;
pub use crate::job::{
    AbandonedEffect, DEFAULT_QUEUE, EFFECT_NAME_MAX, EffectClaim, Enqueued, Grants, Handler, Job,
    JobContext, JobError, JobState, KeyHolder, NewJob, Producer, ProducerMint, Quota,
};
pub use crate::metrics::{Metrics, MetricsSnapshot};
pub use crate::pause::PausedQueue;
pub use crate::queue::{
    Jobs, JobsBuilder, JobsConfig, MAX_ATTEMPTS_LIMIT, MAX_RETRY_DELAY, MIN_RETRY_DELAY,
    PACKAGE_QUEUE,
};
pub use crate::redact::MAX_ERROR_CHARS;
pub use crate::schedule::{Every, MissedRuns, Schedule};
pub use crate::schema::SCHEMA;
pub use crate::worker::{QueueConfig, ShutdownReport, Worker, WorkerConfig};

/// The provider name of this module's migrations.
pub const PROVIDER: &str = "jobs";
