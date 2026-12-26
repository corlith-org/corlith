//! Why the attempts of a job failed, one row each (`job_attempts`).
//!
//! Only an attempt that failed is written down, in the transaction that records its failure: one
//! that succeeded is told by its job alone, so the usual job costs nothing more. An attempt handed
//! back at a shutdown or put off by its handler did not fail and is not here. The rows go with
//! their job.
//!
//! What is stored is what the job's `last_error` says, with the payload's words and mail addresses
//! taken out already (the `redact` module).

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::{Timestamp, Tx};
use serde::Serialize;
use uuid::Uuid;

use crate::queue::Jobs;

pub(crate) const ATTEMPTS_TABLE: &str = "job_attempts";
/// At most this many are shown of one job, the newest: an administrator may have it tried again
/// any number of times.
const MOST_SHOWN: u64 = 200;

/// How an attempt failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptOutcome {
    /// The handler said so.
    Failed,
    TimedOut,
    Panicked,
    /// The worker stopped renewing its lease: it crashed or stalled.
    Lost,
}

impl AttemptOutcome {
    pub const ALL: [Self; 4] = [Self::Failed, Self::TimedOut, Self::Panicked, Self::Lost];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Panicked => "panicked",
            Self::Lost => "lost",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == text)
    }
}

/// A failed attempt, as administrators see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JobAttempt {
    /// From 1; it starts again when somebody has the job tried again.
    pub attempt: u32,
    pub outcome: AttemptOutcome,
    /// Redacted and bounded.
    pub error: String,
    pub worker: Option<String>,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
}

/// An attempt that failed, to be written down.
pub(crate) struct Failure<'a> {
    pub job: Uuid,
    pub attempt: u32,
    pub outcome: AttemptOutcome,
    /// Redacted and bounded already.
    pub error: &'a str,
    pub worker: Option<&'a str>,
    pub started_at: Timestamp,
    pub ended_at: Timestamp,
}

/// Write `failure` down in the transaction that records what becomes of its job.
pub(crate) async fn note(tx: &mut Tx, failure: &Failure<'_>) -> Result<()> {
    let insert = Query::insert()
        .into_table(ATTEMPTS_TABLE)
        .columns([
            "id",
            "job_id",
            "attempt",
            "outcome",
            "error",
            "worker",
            "started_at",
            "ended_at",
        ])
        .values([
            Uuid::now_v7().into(),
            failure.job.into(),
            i32::try_from(failure.attempt).unwrap_or(i32::MAX).into(),
            failure.outcome.as_str().into(),
            failure.error.into(),
            failure.worker.map(ToOwned::to_owned).into(),
            failure.started_at.into(),
            failure.ended_at.into(),
        ])
        .map_err(Error::internal)?
        .to_owned();
    tx.execute(&insert).await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Row {
    attempt: i32,
    outcome: String,
    error: String,
    worker: Option<String>,
    started_at: Timestamp,
    ended_at: Timestamp,
}

impl Jobs {
    /// The failed attempts of job `id`, oldest first.
    pub async fn attempts(&self, id: Uuid) -> Result<Vec<JobAttempt>> {
        let rows: Vec<Row> = self
            .db()
            .fetch_all(
                &Query::select()
                    .columns([
                        "attempt",
                        "outcome",
                        "error",
                        "worker",
                        "started_at",
                        "ended_at",
                    ])
                    .from(ATTEMPTS_TABLE)
                    .and_where(Expr::col("job_id").eq(id))
                    .order_by("ended_at", Order::Desc)
                    .order_by("id", Order::Desc)
                    .limit(MOST_SHOWN)
                    .to_owned(),
            )
            .await?;
        rows.into_iter()
            .rev()
            .map(|row| {
                Ok(JobAttempt {
                    attempt: u32::try_from(row.attempt).unwrap_or(0),
                    outcome: AttemptOutcome::parse(&row.outcome).ok_or_else(|| {
                        Error::storage(format!("unknown attempt outcome `{}`", row.outcome))
                    })?,
                    error: row.error,
                    worker: row.worker,
                    started_at: row.started_at.as_datetime(),
                    ended_at: row.ended_at.as_datetime(),
                })
            })
            .collect()
    }
}
