//! Administration: counts, listing and inspection, retry, cancel, purge and retention.
//!
//! Nothing here ever returns a payload: a job is shown through its type's own
//! [`Job::summary`](crate::Job::summary), stored when it was enqueued.

use std::time::Duration;

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use corlith_db::sea_query::{
    Asterisk, Expr, ExprTrait, Func, Order, Query, SelectStatement, Value as SqlValue,
};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Timestamp};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::attempts::ATTEMPTS_TABLE;
use crate::clock;
use crate::hooks;
use crate::job::{EFFECTS_TABLE, Job, JobState, Producer, UniqueKey};
use crate::metrics::Counter;
use crate::queue::{Jobs, TABLE, bounded_delay};
use crate::redact::without_addresses;

/// Jobs in one state of one queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JobCount {
    pub queue: String,
    pub state: JobState,
    pub count: u64,
}

/// Which jobs to list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobFilter {
    pub state: Option<JobState>,
    pub queue: Option<String>,
    pub job_type: Option<String>,
    pub producer: Option<String>,
    /// At most [`JobFilter::MAX_LIMIT`]; 0 means [`JobFilter::DEFAULT_LIMIT`].
    pub limit: u32,
    pub offset: u32,
}

impl JobFilter {
    pub const DEFAULT_LIMIT: u32 = 50;
    pub const MAX_LIMIT: u32 = 500;
}

/// What administrators see of a job. Never the payload.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JobInfo {
    pub id: Uuid,
    pub queue: String,
    pub job_type: String,
    pub state: JobState,
    pub priority: i32,
    pub attempts: u32,
    pub max_attempts: u32,
    pub run_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub locked_by: Option<String>,
    /// Never shown: whoever queued it chose it, and may have put a name in it.
    #[serde(skip)]
    pub unique_key: Option<String>,
    pub producer: String,
    /// Redacted and bounded.
    pub last_error: Option<String>,
    pub cancel_requested: bool,
    /// The job type's [`Job::summary`](crate::Job::summary).
    pub summary: Value,
    /// Its payload holds secrets or says who somebody is.
    pub sensitive: bool,
    /// The payload was erased (a finished sensitive job); it cannot be retried.
    pub payload_erased: bool,
    pub payload_bytes: u64,
}

impl JobInfo {
    /// Whether [`Jobs::retry`] takes it.
    pub fn can_retry(&self) -> bool {
        matches!(self.state, JobState::Dead | JobState::Cancelled) && !self.payload_erased
    }

    /// Whether [`Jobs::cancel`] does something to it.
    pub fn can_cancel(&self) -> bool {
        !self.state.is_final()
    }
}

#[derive(sqlx::FromRow)]
struct InfoRow {
    id: Uuid,
    queue: String,
    job_type: String,
    state: String,
    priority: i32,
    attempts: i32,
    max_attempts: i32,
    run_at: Timestamp,
    created_at: Timestamp,
    updated_at: Timestamp,
    started_at: Option<Timestamp>,
    finished_at: Option<Timestamp>,
    lease_expires_at: Option<Timestamp>,
    locked_by: Option<String>,
    unique_key: Option<String>,
    producer: String,
    last_error: Option<String>,
    cancel_requested: bool,
    summary: Option<Json<Value>>,
    payload_missing: i64,
    sensitive: bool,
    payload_bytes: i64,
}

const INFO_COLUMNS: [&str; 19] = [
    "id",
    "queue",
    "job_type",
    "state",
    "priority",
    "attempts",
    "max_attempts",
    "run_at",
    "created_at",
    "updated_at",
    "started_at",
    "finished_at",
    "lease_expires_at",
    "locked_by",
    "unique_key",
    "producer",
    "last_error",
    "cancel_requested",
    "summary",
];

impl InfoRow {
    fn into_info(self) -> Result<JobInfo> {
        let state = JobState::parse(&self.state)
            .ok_or_else(|| Error::storage(format!("unknown job state `{}`", self.state)))?;
        Ok(JobInfo {
            id: self.id,
            queue: self.queue,
            job_type: self.job_type,
            state,
            priority: self.priority,
            attempts: u32::try_from(self.attempts).unwrap_or(0),
            max_attempts: u32::try_from(self.max_attempts).unwrap_or(0),
            run_at: self.run_at.as_datetime(),
            created_at: self.created_at.as_datetime(),
            updated_at: self.updated_at.as_datetime(),
            started_at: self.started_at.map(|at| at.as_datetime()),
            finished_at: self.finished_at.map(|at| at.as_datetime()),
            lease_expires_at: self.lease_expires_at.map(|at| at.as_datetime()),
            locked_by: self.locked_by,
            unique_key: self.unique_key,
            producer: self.producer,
            // As it is written, and here for those an older version stored.
            last_error: self.last_error.as_deref().map(without_addresses),
            sensitive: self.sensitive,
            cancel_requested: self.cancel_requested,
            summary: self.summary.map_or(Value::Null, |json| json.0),
            payload_erased: self.sensitive && self.payload_missing == 1,
            payload_bytes: u64::try_from(self.payload_bytes).unwrap_or(0),
        })
    }
}

/// What [`Jobs::cancel`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CancelOutcome {
    /// It was pending and is now cancelled.
    Cancelled,
    /// It is running; its worker stops it at the next heartbeat.
    Requested,
    /// It had already finished.
    AlreadyFinished,
}

/// Which finished jobs [`Jobs::purge`] deletes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Purge {
    /// A final state; purging pending or running jobs is refused (cancel them first).
    pub state: JobState,
    /// Only jobs finished before this instant.
    pub finished_before: DateTime<Utc>,
    pub queue: Option<String>,
}

/// How long finished jobs are kept before [`Jobs::prune`] deletes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retention {
    pub succeeded: Duration,
    pub dead: Duration,
    pub cancelled: Duration,
    /// Most succeeded jobs kept per job type: the oldest beyond it are deleted whatever
    /// their age, so a burst of work cannot grow the history without bound. (Types may
    /// also keep succeeded jobs for less time: [`Job::SUCCEEDED_RETENTION`](crate::Job).)
    pub max_succeeded_per_type: u64,
}

impl Default for Retention {
    /// Succeeded and cancelled jobs for a day (succeeded ones at most 10,000 per type);
    /// dead jobs for 30 days, for investigation.
    fn default() -> Self {
        Self {
            succeeded: Duration::from_secs(24 * 3600),
            dead: Duration::from_secs(30 * 24 * 3600),
            cancelled: Duration::from_secs(24 * 3600),
            max_succeeded_per_type: 10_000,
        }
    }
}

/// Rows deleted per statement while pruning, so one prune never holds many locks.
const PRUNE_BATCH: u64 = 500;

impl Jobs {
    /// How many pending jobs of `queue` have been due for longer than `age` (by the queue's
    /// clock): a queue no worker serves shows here first (ninth review Z2).
    pub async fn overdue(&self, queue: &str, age: Duration) -> Result<u64> {
        let now = self.stamp().await?.as_datetime();
        let before = chrono::TimeDelta::from_std(age)
            .ok()
            .and_then(|age| now.checked_sub_signed(age))
            .unwrap_or(DateTime::<Utc>::MIN_UTC);
        let (count,): (i64,) = self
            .db()
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col(Asterisk)))
                    .from(TABLE)
                    .and_where(Expr::col("queue").eq(queue))
                    .and_where(Expr::col("state").eq(JobState::Pending.as_str()))
                    .and_where(Expr::col("run_at").lt(Timestamp::saturating(before)))
                    .to_owned(),
            )
            .await?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// Jobs per queue and state.
    pub async fn counts(&self) -> Result<Vec<JobCount>> {
        let rows: Vec<(String, String, i64)> = self
            .db()
            .fetch_all(
                &Query::select()
                    .columns(["queue", "state"])
                    .expr(Func::count(Expr::col(Asterisk)))
                    .from(TABLE)
                    .group_by_columns(["queue", "state"])
                    .order_by("queue", Order::Asc)
                    .order_by("state", Order::Asc)
                    .to_owned(),
            )
            .await?;
        rows.into_iter()
            .map(|(queue, state, count)| {
                Ok(JobCount {
                    queue,
                    state: JobState::parse(&state)
                        .ok_or_else(|| Error::storage(format!("unknown job state `{state}`")))?,
                    count: u64::try_from(count).unwrap_or(0),
                })
            })
            .collect()
    }

    fn info_select() -> SelectStatement {
        let mut select = Query::select();
        select
            .columns(INFO_COLUMNS)
            .expr_as(
                Expr::case(Expr::col("payload").is_null(), Expr::val(1_i64))
                    .finally(Expr::val(0_i64)),
                "payload_missing",
            )
            .columns(["sensitive", "payload_bytes"])
            .from(TABLE);
        select
    }

    /// Jobs matching `filter`, newest first.
    pub async fn list(&self, filter: &JobFilter) -> Result<Vec<JobInfo>> {
        let mut select = Self::info_select();
        if let Some(state) = filter.state {
            select.and_where(Expr::col("state").eq(state.as_str()));
        }
        if let Some(queue) = &filter.queue {
            select.and_where(Expr::col("queue").eq(queue.as_str()));
        }
        if let Some(job_type) = &filter.job_type {
            select.and_where(Expr::col("job_type").eq(job_type.as_str()));
        }
        if let Some(producer) = &filter.producer {
            select.and_where(Expr::col("producer").eq(producer.as_str()));
        }
        let limit = match filter.limit {
            0 => JobFilter::DEFAULT_LIMIT,
            n => Ord::min(n, JobFilter::MAX_LIMIT),
        };
        select
            .order_by("created_at", Order::Desc)
            .order_by("id", Order::Desc)
            .limit(u64::from(limit))
            .offset(u64::from(filter.offset));
        let rows: Vec<InfoRow> = self.db().fetch_all(&select).await?;
        rows.into_iter().map(InfoRow::into_info).collect()
    }

    /// One job, or `None`.
    pub async fn get(&self, id: Uuid) -> Result<Option<JobInfo>> {
        let mut select = Self::info_select();
        select.and_where(Expr::col("id").eq(id));
        let row: Option<InfoRow> = self.db().fetch_optional(&select).await?;
        row.map(InfoRow::into_info).transpose()
    }

    /// Run a dead or cancelled job again, from attempt 1, now. Refused for other states and
    /// for sensitive jobs whose payload was erased.
    pub async fn retry(&self, id: Uuid) -> Result<()> {
        let info = self.get(id).await?.ok_or_else(|| Error::not_found("job"))?;
        if !matches!(info.state, JobState::Dead | JobState::Cancelled) {
            return Err(Error::conflict(format!(
                "only dead or cancelled jobs can be retried; this one is {}",
                info.state
            )));
        }
        if info.payload_erased {
            return Err(Error::conflict(
                "the job's payload was erased when it finished, so it cannot run again",
            ));
        }
        let stamp = self.stamp().await?;
        let updated = self
            .db()
            .execute(
                &Query::update()
                    .table(TABLE)
                    .values([
                        ("state", Expr::val(JobState::Pending.as_str())),
                        ("attempts", Expr::val(0_i32)),
                        ("run_at", Expr::val(stamp)),
                        ("updated_at", Expr::val(stamp)),
                        ("finished_at", Expr::val(SqlValue::ChronoDateTimeUtc(None))),
                        ("cancel_requested", Expr::val(false)),
                    ])
                    .and_where(Expr::col("id").eq(id))
                    .and_where(Expr::col("state").eq(info.state.as_str()))
                    .to_owned(),
            )
            .await?;
        if updated == 0 {
            return Err(Error::conflict("the job changed; reload and try again"));
        }
        self.wake();
        Ok(())
    }

    /// Cancel a job: a pending one at once; a running one is stopped by its worker at the
    /// next heartbeat (or recovered as cancelled if its worker is gone). From then on it is never
    /// run again unless somebody has it tried again ([`Jobs::retry`]); one that succeeds before it
    /// is told has succeeded.
    pub async fn cancel(&self, id: Uuid) -> Result<CancelOutcome> {
        let outcome = self.insist(|| self.try_cancel(id)).await?;
        if outcome == CancelOutcome::Cancelled {
            self.metrics().bump(Counter::Cancelled);
            self.notify(hooks::CANCELLED, json!({ "id": id })).await;
        }
        Ok(outcome)
    }

    /// The job's row is locked before its state is read, so the answer is true of the job as it
    /// is, not of one that is claimed, put back or recovered meanwhile.
    async fn try_cancel(&self, id: Uuid) -> Result<CancelOutcome> {
        let mut tx = self.db().begin_write().await?;
        let row: Option<(String, bool)> = tx
            .fetch_optional(
                &Query::select()
                    .columns(["state", "sensitive"])
                    .from(TABLE)
                    .and_where(Expr::col("id").eq(id))
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?;
        let (state, sensitive) = row.ok_or_else(|| Error::not_found("job"))?;
        let stamp = self.stamp_in(&mut tx).await?;
        let mut update = Query::update();
        update.table(TABLE).and_where(Expr::col("id").eq(id));
        let outcome = match JobState::parse(&state) {
            Some(JobState::Pending) => {
                update.value("state", JobState::Cancelled.as_str());
                Self::finalize(&mut update, stamp, sensitive);
                CancelOutcome::Cancelled
            }
            Some(JobState::Running) => {
                update
                    .value("cancel_requested", true)
                    .value("updated_at", stamp);
                CancelOutcome::Requested
            }
            Some(JobState::Succeeded | JobState::Dead | JobState::Cancelled) => {
                return Ok(CancelOutcome::AlreadyFinished);
            }
            None => return Err(Error::storage(format!("unknown job state `{state}`"))),
        };
        tx.execute(&update).await?;
        tx.commit().await?;
        Ok(outcome)
    }

    /// Cancel the pending job of `producer` and type `J` that holds the unique key `key`, if
    /// there is one; whether there was. One that runs already is left alone.
    pub async fn cancel_keyed<J: Job>(&self, producer: &Producer, key: &str) -> Result<bool> {
        let stored = UniqueKey::Producer(key.to_owned()).stored(producer, J::TYPE);
        let stamp = self.stamp().await?;
        let cancelled = self
            .db()
            .execute(
                &Query::update()
                    .table(TABLE)
                    .values([
                        ("state", Expr::val(JobState::Cancelled.as_str())),
                        ("finished_at", Expr::val(stamp)),
                        ("updated_at", Expr::val(stamp)),
                        ("unique_key", Expr::val(SqlValue::String(None))),
                    ])
                    .and_where(Expr::col("unique_key").eq(stored))
                    .and_where(Expr::col("state").eq(JobState::Pending.as_str()))
                    .to_owned(),
            )
            .await?;
        if cancelled > 0 {
            self.scrub().await?;
            self.metrics().bump(Counter::Cancelled);
        }
        Ok(cancelled > 0)
    }

    /// Delete every job of `producer` that is not running, with the times its schedules are
    /// due, in the caller's transaction (a package being removed). How many jobs went.
    pub async fn forget_producer(&self, db: &Db, producer: &Producer) -> Result<u64> {
        let key = producer.key();
        let jobs = || {
            Query::select()
                .column("id")
                .from(TABLE)
                .and_where(Expr::col("producer").eq(key.as_str()))
                .and_where(Expr::col("state").ne(JobState::Running.as_str()))
                .to_owned()
        };
        for table in [EFFECTS_TABLE, ATTEMPTS_TABLE] {
            db.execute(
                &Query::delete()
                    .from_table(table)
                    .and_where(Expr::col("job_id").in_subquery(jobs()))
                    .to_owned(),
            )
            .await?;
        }
        let deleted = db
            .execute(
                &Query::delete()
                    .from_table(TABLE)
                    .and_where(Expr::col("producer").eq(key.as_str()))
                    .and_where(Expr::col("state").ne(JobState::Running.as_str()))
                    .to_owned(),
            )
            .await?;
        let prefix = format!("{key}/");
        let names: Vec<(String,)> = db
            .fetch_all(
                &Query::select()
                    .column("name")
                    .from("job_schedules")
                    .to_owned(),
            )
            .await?;
        for (name,) in names.iter().filter(|(name,)| name.starts_with(&prefix)) {
            db.execute(
                &Query::delete()
                    .from_table("job_schedules")
                    .and_where(Expr::col("name").eq(name.as_str()))
                    .to_owned(),
            )
            .await?;
        }
        Ok(deleted)
    }

    /// Delete those of the jobs `ids` that are not running, with what they recorded, in the
    /// caller's transaction (what they say about a person is to be erased). How many went.
    pub async fn forget_jobs(&self, db: &Db, ids: &[Uuid]) -> Result<u64> {
        let mut deleted = 0;
        for ids in corlith_db::in_chunks(ids) {
            // The jobs first: one that starts running meanwhile keeps both itself and the record
            // of what it has done already.
            deleted += db
                .execute(
                    &Query::delete()
                        .from_table(TABLE)
                        .and_where(Expr::col("state").ne(JobState::Running.as_str()))
                        .and_where(Expr::col("id").is_in(ids.iter().copied()))
                        .to_owned(),
                )
                .await?;
            for table in [EFFECTS_TABLE, ATTEMPTS_TABLE] {
                db.execute(
                    &Query::delete()
                        .from_table(table)
                        .and_where(Expr::col("job_id").is_in(ids.iter().copied()))
                        .and_where(
                            Expr::col("job_id").not_in_subquery(
                                Query::select().column("id").from(TABLE).to_owned(),
                            ),
                        )
                        .to_owned(),
                )
                .await?;
            }
        }
        Ok(deleted)
    }

    /// Let no waiting job of `producer` start within `after`: whoever is to take them cannot now,
    /// and they would only hold up those of others. How many were pushed back.
    pub async fn push_back(&self, producer: &Producer, after: Duration) -> Result<u64> {
        let until = clock::after(self.now().await?, bounded_delay(after));
        self.db()
            .execute(
                &Query::update()
                    .table(TABLE)
                    .value("run_at", until)
                    .and_where(Expr::col("producer").eq(producer.key()))
                    .and_where(Expr::col("state").eq(JobState::Pending.as_str()))
                    .and_where(Expr::col("run_at").lt(until))
                    .to_owned(),
            )
            .await
    }

    /// Give job `id`, unless it runs, another payload, and forget what its failures said, with
    /// `forget_key` also its unique key. Whether it was changed.
    pub async fn rewrite_job(
        &self,
        db: &Db,
        id: Uuid,
        payload: Value,
        forget_key: bool,
    ) -> Result<bool> {
        let mut update = Query::update();
        update
            .table(TABLE)
            .value("payload", payload)
            .value("last_error", Option::<String>::None)
            .and_where(Expr::col("id").eq(id))
            .and_where(Expr::col("state").ne(JobState::Running.as_str()));
        if forget_key {
            update.value("unique_key", Option::<String>::None);
        }
        let changed = db.execute(&update).await?;
        if changed > 0 {
            db.execute(
                &Query::delete()
                    .from_table(ATTEMPTS_TABLE)
                    .and_where(Expr::col("job_id").eq(id))
                    .to_owned(),
            )
            .await?;
        }
        Ok(changed > 0)
    }

    /// Delete finished jobs in one final state that finished before a time.
    pub async fn purge(&self, purge: &Purge) -> Result<u64> {
        if !purge.state.is_final() {
            return Err(Error::invalid(
                "state",
                "only finished (succeeded, dead or cancelled) jobs can be purged",
            ));
        }
        self.delete_finished(
            purge.state,
            Timestamp::saturating(purge.finished_before),
            Scope {
                queue: purge.queue.as_deref(),
                ..Scope::ALL
            },
        )
        .await
    }

    /// Delete finished jobs older than `retention` allows, succeeded jobs of types that keep
    /// them for less ([`Job::SUCCEEDED_RETENTION`](crate::Job)) sooner, with the cancelled ones of
    /// those types whose payload is erased, so that nobody can have them tried again (requests of
    /// visitors that were dropped are as many as those carried out), and the oldest
    /// succeeded jobs of any type beyond [`Retention::max_succeeded_per_type`]. Safe to run
    /// from every instance.
    pub async fn prune(&self, retention: &Retention) -> Result<u64> {
        let now = self.now().await?;
        let mut total = 0;
        for (job_type, keep) in self.short_retentions() {
            let scope = Scope {
                job_type: Some(job_type),
                ..Scope::ALL
            };
            let before = clock::before(now, keep);
            total += self
                .delete_finished(JobState::Succeeded, before, scope)
                .await?;
            let erased = Scope {
                erased: true,
                ..scope
            };
            total += self
                .delete_finished(JobState::Cancelled, before, erased)
                .await?;
        }
        for (state, keep) in [
            (JobState::Succeeded, retention.succeeded),
            (JobState::Dead, retention.dead),
            (JobState::Cancelled, retention.cancelled),
        ] {
            total += self
                .delete_finished(state, clock::before(now, keep), Scope::ALL)
                .await?;
        }
        total += self.cap_succeeded(retention.max_succeeded_per_type).await?;
        self.metrics().add(Counter::Pruned, total);
        Ok(total)
    }

    /// Delete the oldest succeeded jobs of every type holding more than `cap` of them.
    async fn cap_succeeded(&self, cap: u64) -> Result<u64> {
        let cap_i64 = i64::try_from(cap).unwrap_or(i64::MAX);
        let over: Vec<(String, i64)> = self
            .db()
            .fetch_all(
                &Query::select()
                    .column("job_type")
                    .expr(Func::count(Expr::col(Asterisk)))
                    .from(TABLE)
                    .and_where(Expr::col("state").eq(JobState::Succeeded.as_str()))
                    .group_by_col("job_type")
                    .and_having(Func::count(Expr::col(Asterisk)).gt(cap_i64))
                    .to_owned(),
            )
            .await?;
        let mut total = 0;
        for (job_type, count) in over {
            let excess = u64::try_from(count).unwrap_or(0).saturating_sub(cap);
            let scope = Scope {
                job_type: Some(&job_type),
                limit: Some(excess),
                ..Scope::ALL
            };
            total += self
                .delete_finished(
                    JobState::Succeeded,
                    Timestamp::saturating(DateTime::<Utc>::MAX_UTC),
                    scope,
                )
                .await?;
        }
        Ok(total)
    }

    /// Delete in batches, oldest first: select ids, then delete them (MySQL allows no
    /// `LIMIT` in an `IN` subquery, and `DELETE … LIMIT` is not portable).
    async fn delete_finished(
        &self,
        state: JobState,
        before: Timestamp,
        scope: Scope<'_>,
    ) -> Result<u64> {
        let mut total = 0;
        loop {
            let batch = match scope.limit {
                Some(limit) => Ord::min(PRUNE_BATCH, limit.saturating_sub(total)),
                None => PRUNE_BATCH,
            };
            if batch == 0 {
                return Ok(total);
            }
            let mut select = Query::select();
            select
                .column("id")
                .from(TABLE)
                .and_where(Expr::col("state").eq(state.as_str()))
                .and_where(Expr::col("finished_at").lt(before))
                .order_by("finished_at", Order::Asc)
                .order_by("id", Order::Asc)
                .limit(batch);
            if let Some(queue) = scope.queue {
                select.and_where(Expr::col("queue").eq(queue));
            }
            if let Some(job_type) = scope.job_type {
                select.and_where(Expr::col("job_type").eq(job_type));
            }
            if scope.erased {
                select.and_where(Expr::col("payload").is_null());
            }
            let ids: Vec<(Uuid,)> = self.db().fetch_all(&select).await?;
            let found = ids.len() as u64;
            if found == 0 {
                return Ok(total);
            }
            let ids: Vec<Uuid> = ids.into_iter().map(|(id,)| id).collect();
            // The jobs are final, so no attempt can claim an effect of theirs any more.
            for table in [EFFECTS_TABLE, ATTEMPTS_TABLE] {
                self.db()
                    .execute(
                        &Query::delete()
                            .from_table(table)
                            .and_where(Expr::col("job_id").is_in(ids.iter().copied()))
                            .to_owned(),
                    )
                    .await?;
            }
            total += self
                .db()
                .execute(
                    &Query::delete()
                        .from_table(TABLE)
                        .and_where(Expr::col("id").is_in(ids))
                        .and_where(Expr::col("state").eq(state.as_str()))
                        .to_owned(),
                )
                .await?;
            if found < batch {
                return Ok(total);
            }
        }
    }
}

/// Which finished jobs [`Jobs::delete_finished`] may delete.
#[derive(Debug, Clone, Copy)]
struct Scope<'a> {
    queue: Option<&'a str>,
    job_type: Option<&'a str>,
    /// Only those whose payload is erased.
    erased: bool,
    /// At most this many.
    limit: Option<u64>,
}

impl Scope<'_> {
    const ALL: Self = Self {
        queue: None,
        job_type: None,
        erased: false,
        limit: None,
    };
}
