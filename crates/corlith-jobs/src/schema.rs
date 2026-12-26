//! The jobs schema, in the dialect-neutral DSL of `corlith_db::schema`.
//!
//! * `jobs` is the queue and the history. `unique_key` holds a job's deduplication key only
//!   while the job is unfinished (it is cleared on every terminal transition), so the
//!   plain unique constraint behaves like a partial one on every backend (all four allow
//!   any number of `NULL`s in a unique key).
//! * `lease_token` is set by each claim; every later transition of a running job is a
//!   compare-and-swap on it, so a worker that lost its lease cannot overwrite the result
//!   of the worker that recovered the job.
//! * `job_producers` has a row for every producer that ever enqueued. It is row-locked while one
//!   enqueues, so its pending-job count is checked exactly under concurrency, and says whose turn
//!   can come in a queue packages share (the `claim` module). Its rows stay.
//! * `job_queues` holds what is kept of a queue: since when it is paused, and whose turn was last;
//!   and in the row `*` the turn of claims over all queues.
//! * `job_attempts` says why attempts failed, one row each, and goes with the job.
//! * `job_schedules` holds each schedule's next tick; firing is a compare-and-swap on it.
//! * `job_effects` records side effects claimed by attempts, so a job delivered twice performs
//!   each claimed effect at most once.
//! * Every timestamp comes from the database server's clock (read in its own statement and
//!   bound), never from an instance's wall clock, so instances agree on leases.

use corlith_db::schema::{Check, Column, Index, Migration, Step, Table, Type, Unique};

use crate::PROVIDER;
use crate::attempts::ATTEMPTS_TABLE;
use crate::pause::QUEUES_TABLE;

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

/// Queue names: `Identifier`-like, at most 64 characters.
pub(crate) const QUEUE_MAX: usize = 64;
/// Job type names (`mail.send`), at most 128 characters.
pub(crate) const TYPE_MAX: usize = 128;
/// Deduplication keys, at most 255 characters.
pub(crate) const KEY_MAX: usize = 255;
/// `module:<name>` / `package:<id>`.
pub(crate) const PRODUCER_MAX: usize = 160;
/// Worker ids.
pub(crate) const WORKER_MAX: usize = 128;
/// Schedule names.
pub(crate) const SCHEDULE_MAX: usize = 128;
/// Stored schedule rows: `<producer key>/<name>`.
pub(crate) const SCHEDULE_ROW_MAX: usize = PRODUCER_MAX + 1 + SCHEDULE_MAX;
/// A schedule's timing, as text (`cron:<expr>@<zone>` or `every:<micros>`).
pub(crate) const SPEC_MAX: usize = 255;

const JOBS: Table = Table::new("jobs")
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("queue", text(QUEUE_MAX as u32)),
        Column::new("job_type", text(TYPE_MAX as u32)),
        // NULL once a sensitive job has finished.
        Column::new("payload", Type::Json).nullable(),
        // What administrators may see (`Job::summary`).
        Column::new("summary", Type::Json).nullable(),
        Column::new("payload_bytes", Type::BigInt),
        Column::new("sensitive", Type::Bool),
        Column::new("state", text(16)),
        Column::new("priority", Type::Int),
        Column::new("run_at", Type::Timestamp),
        Column::new("attempts", Type::Int),
        Column::new("max_attempts", Type::Int),
        Column::new("timeout_ms", Type::BigInt),
        Column::new("unique_key", text(KEY_MAX as u32)).nullable(),
        Column::new("producer", text(PRODUCER_MAX as u32)),
        Column::new("lease_token", Type::Uuid).nullable(),
        Column::new("locked_by", text(WORKER_MAX as u32)).nullable(),
        Column::new("lease_expires_at", Type::Timestamp).nullable(),
        Column::new("cancel_requested", Type::Bool),
        Column::new("last_error", text(crate::redact::MAX_ERROR_CHARS as u32)).nullable(),
        Column::new("created_at", Type::Timestamp),
        Column::new("updated_at", Type::Timestamp),
        Column::new("started_at", Type::Timestamp).nullable(),
        Column::new("finished_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["id"])
    .uniques(&[Unique::new("jobs_unique_key_key", &["unique_key"])])
    .checks(&[
        Check::new(
            "jobs_state_check",
            "state IN ('pending', 'running', 'succeeded', 'dead', 'cancelled')",
        ),
        Check::new("jobs_attempts_check", "attempts >= 0 AND max_attempts >= 1"),
    ]);

const PRODUCERS: Table = Table::new("job_producers")
    .columns(&[Column::new("producer", text(PRODUCER_MAX as u32))])
    .primary_key(&["producer"]);

/// Side effects claimed by attempts (`JobContext::claim_effect`): at most one row per job
/// and effect, holding the claiming attempt's lease token.
const EFFECTS: Table = Table::new("job_effects")
    .columns(&[
        Column::new("job_id", Type::Uuid),
        Column::new("name", text(crate::job::EFFECT_NAME_MAX as u32)),
        Column::new("claimed_by", Type::Uuid),
        Column::new("created_at", Type::Timestamp),
    ])
    .primary_key(&["job_id", "name"]);

const SCHEDULES: Table = Table::new("job_schedules")
    .columns(&[
        Column::new("name", text(SCHEDULE_ROW_MAX as u32)),
        Column::new("spec", text(SPEC_MAX as u32)),
        Column::new("next_at", Type::Timestamp),
        Column::new("last_fired_at", Type::Timestamp).nullable(),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["name"]);

const QUEUES: Table = Table::new(QUEUES_TABLE)
    .columns(&[
        Column::new("queue", text(QUEUE_MAX as u32)),
        Column::new("paused_at", Type::Timestamp).nullable(),
        Column::new("turn", text(PRODUCER_MAX as u32)).nullable(),
    ])
    .primary_key(&["queue"]);

const ATTEMPTS: Table = Table::new(ATTEMPTS_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("job_id", Type::Uuid),
        Column::new("attempt", Type::Int),
        Column::new("outcome", text(16)),
        Column::new("error", text(crate::redact::MAX_ERROR_CHARS as u32)),
        Column::new("worker", text(WORKER_MAX as u32)).nullable(),
        Column::new("started_at", Type::Timestamp),
        Column::new("ended_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

/// The jobs schema. Apply with `Db::migrate`.
pub const SCHEMA: &[Migration] = &[CREATE, QUEUES_AND_ATTEMPTS];

const CREATE: Migration = Migration::new(
    PROVIDER,
    "0001_create_jobs",
    &[
        Step::CreateTable(JOBS),
        // Claiming: due pending jobs of a queue, best priority first.
        Step::CreateIndex(Index::new(
            "jobs_claim_idx",
            "jobs",
            &["state", "queue", "priority", "run_at"],
        )),
        // Recovery of expired leases.
        Step::CreateIndex(Index::new(
            "jobs_lease_idx",
            "jobs",
            &["state", "lease_expires_at"],
        )),
        // Quotas: unfinished jobs per producer.
        Step::CreateIndex(Index::new(
            "jobs_producer_idx",
            "jobs",
            &["producer", "state"],
        )),
        // Retention pruning.
        Step::CreateIndex(Index::new(
            "jobs_finished_idx",
            "jobs",
            &["state", "finished_at"],
        )),
        Step::CreateTable(PRODUCERS),
        Step::CreateTable(SCHEDULES),
        Step::CreateTable(EFFECTS),
    ],
);

const QUEUES_AND_ATTEMPTS: Migration = Migration::new(
    PROVIDER,
    "0002_queues_and_attempts",
    &[
        Step::CreateTable(QUEUES),
        Step::CreateTable(ATTEMPTS),
        Step::CreateIndex(Index::new(
            "job_attempts_job_idx",
            ATTEMPTS_TABLE,
            &["job_id", "ended_at"],
        )),
        // Whether a producer has something due in a queue, by one probe; and, as the index it
        // replaces, its unfinished jobs.
        Step::CreateIndex(Index::new(
            "jobs_turn_idx",
            "jobs",
            &["producer", "state", "queue", "run_at"],
        )),
        Step::DropIndex {
            table: "jobs",
            name: "jobs_producer_idx",
        },
    ],
);

#[cfg(test)]
mod tests {
    use corlith_db::Dialect;
    use corlith_db::schema::render;

    use super::*;

    #[test]
    fn schema_renders_on_every_dialect() {
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            let statements = render(SCHEMA, dialect).expect("valid schema");
            assert_eq!(statements.len(), 13, "{dialect:?}");
            assert!(statements[0].contains("jobs_unique_key_key"));
        }
        assert!(SCHEMA.iter().all(|m| m.provider == PROVIDER));
    }
}
