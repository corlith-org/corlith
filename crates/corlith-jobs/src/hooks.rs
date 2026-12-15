//! Lifecycle notifications on the [`HookBus`](corlith_core::HookBus).
//!
//! All are notifications (dispatched after the state change is committed; a failing handler
//! is logged and skipped). Payloads never contain the job's payload, only:
//! `{ "id", "job_type", "queue", "attempt", "producer" }`, plus `"error"` (redacted and
//! bounded, see [`MAX_ERROR_CHARS`](crate::MAX_ERROR_CHARS)) for [`FAILED`] and [`DEAD`],
//! and `"retry_at"` for [`FAILED`].
//!
//! | Hook | When |
//! |---|---|
//! | `job.started` | a worker claimed the job and starts an attempt |
//! | `job.succeeded` | the handler finished |
//! | `job.failed` | an attempt failed and the job will be retried |
//! | `job.dead` | the job failed permanently or ran out of attempts |
//! | `job.cancelled` | the job was cancelled (pending, or running and stopped) |
//! | `job.recovered` | expired leases were reclaimed; payload `{ "count" }` |
//! | `schedule.fired` | this instance fired a schedule's tick; payload `{ "schedule", "tick", "job_id" }` |

pub const STARTED: &str = "job.started";
pub const SUCCEEDED: &str = "job.succeeded";
pub const FAILED: &str = "job.failed";
pub const DEAD: &str = "job.dead";
pub const CANCELLED: &str = "job.cancelled";
pub const RECOVERED: &str = "job.recovered";
pub const SCHEDULE_FIRED: &str = "schedule.fired";

/// Every hook this crate fires.
pub const ALL: [&str; 7] = [
    STARTED,
    SUCCEEDED,
    FAILED,
    DEAD,
    CANCELLED,
    RECOVERED,
    SCHEDULE_FIRED,
];
