//! Pausing one queue: its waiting jobs wait on, whoever would run them.
//!
//! A pause is one row of `job_queues`, which every claim reads in its own transaction, so all
//! workers of all processes obey it from their next claim on; jobs that run already go on to their
//! end. It holds back only the job types that say they may wait ([`Job::WAITS_WHILE_PAUSED`]) and
//! those packages enqueue. Everything else in the queue runs on: a type whose author said nothing
//! may be one that security or the law needs. Queues of [`JobsConfig::never_paused`] cannot be
//! paused at all, and a row that says otherwise is not believed.
//!
//! A schedule whose jobs a pause would hold does not fire meanwhile. Its tick stays due, so that
//! one job, not one for every tick missed, follows when the queue is resumed.
//!
//! [`Job::WAITS_WHILE_PAUSED`]: crate::Job::WAITS_WHILE_PAUSED
//! [`JobsConfig::never_paused`]: crate::JobsConfig::never_paused

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Condition, Expr, ExprTrait, Nullable, Query, SelectStatement};
use corlith_db::{Timestamp, Tx, insert_ignore};
use serde::Serialize;

use crate::job::check_queue;
use crate::queue::Jobs;

pub(crate) const QUEUES_TABLE: &str = "job_queues";

/// A queue somebody paused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PausedQueue {
    pub queue: String,
    pub paused_at: DateTime<Utc>,
}

/// What is stored of a queue.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct QueueRow {
    pub queue: String,
    pub paused_at: Option<Timestamp>,
    /// The producer whose turn was last; in the row of all queues more ([`crate::claim`]).
    pub turn: Option<String>,
}

fn all() -> SelectStatement {
    Query::select()
        .columns(["queue", "paused_at", "turn"])
        .from(QUEUES_TABLE)
        .to_owned()
}

/// What pauses hold back now, as a claim or a schedule sees it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Held {
    queues: Vec<String>,
    types: Vec<&'static str>,
}

impl Held {
    pub fn holds(&self, queue: &str, job_type: &str) -> bool {
        self.queues.iter().any(|paused| paused == queue) && self.types.contains(&job_type)
    }

    /// The condition of the jobs that are not held, among those of `queue` or of any.
    pub fn free(&self, queue: Option<&str>) -> Option<Condition> {
        if self.types.is_empty() {
            return None;
        }
        let kind = Expr::col(("jobs", "job_type")).is_not_in(self.types.iter().copied());
        match queue {
            Some(queue) if self.queues.iter().any(|paused| paused == queue) => {
                Some(Condition::all().add(kind))
            }
            None if !self.queues.is_empty() => Some(
                Condition::any()
                    .add(Expr::col(("jobs", "queue")).is_not_in(self.queues.iter().cloned()))
                    .add(kind),
            ),
            _ => None,
        }
    }
}

impl Jobs {
    /// The queues that are paused, by name.
    pub async fn paused(&self) -> Result<Vec<PausedQueue>> {
        let rows: Vec<QueueRow> = self.db().fetch_all(&all()).await?;
        let mut paused: Vec<PausedQueue> = rows
            .into_iter()
            .filter(|row| self.may_be_paused(&row.queue))
            .filter_map(|row| {
                Some(PausedQueue {
                    paused_at: row.paused_at?.as_datetime(),
                    queue: row.queue,
                })
            })
            .collect();
        paused.sort_by(|a, b| a.queue.cmp(&b.queue));
        Ok(paused)
    }

    /// Whether `queue` is one that may be paused.
    pub fn may_be_paused(&self, queue: &str) -> bool {
        !self
            .config()
            .never_paused
            .iter()
            .any(|never| never == queue)
    }

    /// What is stored of every queue, and what the pauses among it hold back.
    pub(crate) async fn queues_in(&self, tx: &mut Tx) -> Result<(Vec<QueueRow>, Held)> {
        let rows: Vec<QueueRow> = tx.fetch_all(&all()).await?;
        let held = Held {
            queues: rows
                .iter()
                .filter(|row| row.paused_at.is_some() && self.may_be_paused(&row.queue))
                .map(|row| row.queue.clone())
                .collect(),
            types: self.held_types(),
        };
        Ok((rows, held))
    }

    /// Pause `queue` in the caller's transaction; `false` when it was paused already. Refused for
    /// one that must never wait.
    pub async fn pause_in(&self, tx: &mut Tx, queue: &str) -> Result<bool> {
        check_queue(queue)?;
        if !self.may_be_paused(queue) {
            return Err(Error::invalid(
                "queue",
                format!("`{queue}` cannot be paused: what waits there must not"),
            ));
        }
        let now = self.stamp_in(tx).await?;
        tx.execute(
            &Query::insert()
                .into_table(QUEUES_TABLE)
                .columns(["queue"])
                .values([queue.into()])
                .map_err(Error::internal)?
                .on_conflict(insert_ignore(&["queue"]))
                .to_owned(),
        )
        .await?;
        let paused = tx
            .execute(
                &Query::update()
                    .table(QUEUES_TABLE)
                    .value("paused_at", now)
                    .and_where(Expr::col("queue").eq(queue))
                    .and_where(Expr::col("paused_at").is_null())
                    .to_owned(),
            )
            .await?;
        Ok(paused > 0)
    }

    /// Let the jobs of `queue` run again, in the caller's transaction; `false` when it was not
    /// paused. ([`Jobs::wake`] after the commit has this process look at once.)
    pub async fn resume_in(&self, tx: &mut Tx, queue: &str) -> Result<bool> {
        let resumed = tx
            .execute(
                &Query::update()
                    .table(QUEUES_TABLE)
                    .value("paused_at", <Timestamp as Nullable>::null())
                    .and_where(Expr::col("queue").eq(queue))
                    .and_where(Expr::col("paused_at").is_not_null())
                    .to_owned(),
            )
            .await?;
        Ok(resumed > 0)
    }
}
