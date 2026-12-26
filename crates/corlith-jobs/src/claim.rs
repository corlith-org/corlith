//! Which due jobs a claim takes.
//!
//! **A queue of modules**: by priority, then due time, whoever enqueued them.
//!
//! **A queue packages share** ([`JobsConfig::package_queue`] and [`JobsConfig::shared_queues`]):
//! one producer after another, in the circle of their names, beginning after the one whose turn was
//! last (`job_queues.turn`); within a producer by priority, then due time. So a package with a
//! thousand due jobs has one turn in every round, as one with a single job has.
//!
//! * The producers with something due are found by one probe of `jobs_turn_idx` for each row of
//!   `job_producers`, however many jobs wait.
//! * A producer's best jobs are chosen without a lock and then locked by their ids, `FOR UPDATE
//!   SKIP LOCKED` and only while still pending. A lock taken by the ordered statement itself would,
//!   on MySQL and MariaDB, hold every row it sorts, and other workers would find nothing.
//! * `turn` moves by compare-and-swap as the last statement of the claim. Of two workers that begin
//!   at the same turn both get jobs (never the same), and one of them moves it.
//!
//! **Any queue** (`corlith jobs run-due`, which runs what is due without a worker; workers claim
//! queue by queue): the modules' queues first, and after every [`MODULES_IN_A_ROW`] jobs of theirs
//! one job of a shared queue, if one is due. So a package's job is reached however much the modules
//! have to do, and however many jobs packages have, of whatever priority, they get no more than that
//! one place while a module's job waits. The shared queues take turns at it. How many jobs of the
//! modules it has been, and which shared queue was last, is kept in the row [`ANY_QUEUE`] of
//! `job_queues`, as each run of the command is a process of its own.
//!
//! In a shared queue that is four statements more for a claim that finds something (the queue's
//! row, the producers, the choice, the turn), two for one that finds nothing, and no index more:
//! `jobs_turn_idx` took the place of the narrower `jobs_producer_idx`.
//!
//! [`JobsConfig::package_queue`]: crate::JobsConfig::package_queue
//! [`JobsConfig::shared_queues`]: crate::JobsConfig::shared_queues

use corlith_core::{Error, Result};
use corlith_db::sea_query::{
    Expr, ExprTrait, LockBehavior, LockType, Order, Query, SelectStatement,
};
use corlith_db::{Timestamp, Tx, insert_ignore};
use uuid::Uuid;

use crate::job::JobState;
use crate::pause::{Held, QUEUES_TABLE, QueueRow};
use crate::queue::{Jobs, TABLE};

const PRODUCERS: &str = "job_producers";
/// The row of `job_queues` for claims over all queues; no queue can have this name. Its `turn` is
/// `<jobs of modules since>:<the shared queue whose turn was last>`.
const ANY_QUEUE: &str = "*";
/// How many jobs of the modules' queues a claim over all queues takes before one of a shared queue.
const MODULES_IN_A_ROW: usize = 3;

/// The turn a claim used up.
pub(crate) struct Turn {
    pub queue: String,
    pub was: Option<QueueRow>,
    pub now: String,
}

/// What a claim takes: the jobs, their rows locked, and the turns to move.
#[derive(Default)]
pub(crate) struct Taken {
    pub ids: Vec<Uuid>,
    pub turns: Vec<Turn>,
}

/// What the row [`ANY_QUEUE`] says: how many jobs of modules were taken since the last one of a
/// shared queue, and which queue that was. What cannot be read is begun anew.
fn since_shared(turn: Option<&str>) -> (usize, &str) {
    turn.and_then(|turn| turn.split_once(':'))
        .and_then(|(since, last)| Some((since.parse().ok()?, last)))
        .unwrap_or_default()
}

/// Jobs of `queue` (of any, `None`) that are due at `now` and not held.
fn due(queue: Option<&str>, held: &Held, now: Timestamp) -> SelectStatement {
    let mut select = Query::select();
    select
        .from(TABLE)
        .and_where(Expr::col((TABLE, "state")).eq(JobState::Pending.as_str()))
        .and_where(Expr::col((TABLE, "run_at")).lte(now));
    if let Some(queue) = queue {
        select.and_where(Expr::col((TABLE, "queue")).eq(queue));
    }
    if let Some(free) = held.free(queue) {
        select.cond_where(free);
    }
    select
}

fn best_first(select: &mut SelectStatement) {
    select
        .order_by("priority", Order::Desc)
        .order_by("run_at", Order::Asc)
        .order_by("id", Order::Asc);
}

impl Jobs {
    /// The queues whose producers take turns.
    fn shared_queues(&self) -> impl Iterator<Item = &str> {
        let config = self.config();
        std::iter::once(&config.package_queue)
            .chain(&config.shared_queues)
            .map(String::as_str)
    }

    /// Choose and lock up to `limit` due jobs of `queue`, or of any (`None`).
    pub(crate) async fn take(
        &self,
        tx: &mut Tx,
        queue: Option<&str>,
        limit: usize,
        now: Timestamp,
    ) -> Result<Taken> {
        let (rows, held) = self.queues_in(tx).await?;
        match queue {
            None => self.of_any(tx, limit, now, &rows, &held).await,
            Some(queue) if self.shared_queues().any(|shared| shared == queue) => {
                self.in_turn(tx, queue, limit, now, &rows, &held).await
            }
            Some(_) => {
                let ids = self.of_modules(tx, queue, limit, now, &held).await?;
                Ok(Taken {
                    ids,
                    ..Taken::default()
                })
            }
        }
    }

    /// The best jobs of `queue`, or of all queues that packages do not share.
    async fn of_modules(
        &self,
        tx: &mut Tx,
        queue: Option<&str>,
        limit: usize,
        now: Timestamp,
        held: &Held,
    ) -> Result<Vec<Uuid>> {
        let mut select = due(queue, held, now);
        select
            .column("id")
            .limit(u64::try_from(limit).unwrap_or(u64::MAX))
            .lock_with_behavior(LockType::Update, LockBehavior::SkipLocked);
        best_first(&mut select);
        if queue.is_none() {
            select.and_where(Expr::col("queue").is_not_in(self.shared_queues()));
        }
        let ids: Vec<(Uuid,)> = tx.fetch_all(&select).await?;
        Ok(ids.into_iter().map(|(id,)| id).collect())
    }

    /// Jobs of whatever queue: the module documentation says in which order.
    async fn of_any(
        &self,
        tx: &mut Tx,
        limit: usize,
        now: Timestamp,
        rows: &[QueueRow],
        held: &Held,
    ) -> Result<Taken> {
        let was = rows.iter().find(|row| row.queue == ANY_QUEUE).cloned();
        let turn = was.as_ref().and_then(|row| row.turn.as_deref());
        let (since, last) = since_shared(turn);
        let last = last.to_owned();
        let moved = |since: usize, last: &str| Turn {
            queue: ANY_QUEUE.to_owned(),
            was: was.clone(),
            now: format!("{since}:{last}"),
        };
        let shared_first = since >= MODULES_IN_A_ROW;
        if shared_first
            && let Some((queue, mut taken)) = self.of_shared(tx, &last, 1, now, rows, held).await?
        {
            taken.turns.push(moved(0, &queue));
            return Ok(taken);
        }
        let ids = self.of_modules(tx, None, limit, now, held).await?;
        if !ids.is_empty() {
            // It stands still once a shared queue is next, so nothing is written meanwhile.
            let since = since.saturating_add(ids.len()).min(MODULES_IN_A_ROW);
            return Ok(Taken {
                ids,
                turns: vec![moved(since, &last)],
            });
        }
        if !shared_first
            && let Some((queue, mut taken)) =
                self.of_shared(tx, &last, limit, now, rows, held).await?
        {
            taken.turns.push(moved(0, &queue));
            return Ok(taken);
        }
        Ok(Taken::default())
    }

    /// Jobs of the first shared queue after `last` that has any due, and which it is.
    async fn of_shared(
        &self,
        tx: &mut Tx,
        last: &str,
        limit: usize,
        now: Timestamp,
        rows: &[QueueRow],
        held: &Held,
    ) -> Result<Option<(String, Taken)>> {
        let mut queues: Vec<&str> = self.shared_queues().collect();
        if let Some(at) = queues.iter().position(|queue| *queue == last) {
            queues.rotate_left(at + 1);
        }
        for queue in queues {
            let taken = self.in_turn(tx, queue, limit, now, rows, held).await?;
            if !taken.ids.is_empty() {
                return Ok(Some((queue.to_owned(), taken)));
            }
        }
        Ok(None)
    }

    async fn in_turn(
        &self,
        tx: &mut Tx,
        queue: &str,
        limit: usize,
        now: Timestamp,
        rows: &[QueueRow],
        held: &Held,
    ) -> Result<Taken> {
        let mut any = due(Some(queue), held, now);
        any.expr(Expr::val(1_i32))
            .and_where(Expr::col((TABLE, "producer")).equals((PRODUCERS, "producer")));
        let mut waiting: Vec<String> = tx
            .fetch_all::<(String,)>(
                &Query::select()
                    .column("producer")
                    .from(PRODUCERS)
                    .and_where(Expr::exists(any))
                    .to_owned(),
            )
            .await?
            .into_iter()
            .map(|(producer,)| producer)
            .collect();
        let was = rows.iter().find(|row| row.queue == queue).cloned();
        waiting.sort_unstable();
        if let Some(turn) = was.as_ref().and_then(|row| row.turn.as_deref()) {
            let next = waiting.partition_point(|producer| producer.as_str() <= turn);
            waiting.rotate_left(next);
        }
        let (mut ids, mut tried): (Vec<Uuid>, Vec<Uuid>) = (Vec::new(), Vec::new());
        let mut last = None;
        while ids.len() < limit && !waiting.is_empty() {
            // One each, and more only while there are more places than producers.
            let share = ((limit - ids.len()) / waiting.len()).max(1);
            let mut left = Vec::with_capacity(waiting.len());
            for producer in std::mem::take(&mut waiting) {
                if ids.len() >= limit {
                    break;
                }
                let chosen = Self::choose(tx, queue, &producer, share, now, held, &tried).await?;
                let more = chosen.len() == share;
                let locked = Self::lock(tx, &chosen, now).await?;
                tried.extend(chosen);
                if !locked.is_empty() {
                    ids.extend(locked);
                    last = Some(producer.clone());
                }
                // What another worker holds is not to be had; the next of this producer may be.
                if more {
                    left.push(producer);
                }
            }
            waiting = left;
        }
        Ok(Taken {
            ids,
            turns: last
                .map(|now| Turn {
                    queue: queue.to_owned(),
                    was,
                    now,
                })
                .into_iter()
                .collect(),
        })
    }

    /// The next `share` jobs of `producer` but those `tried`, not locked.
    async fn choose(
        tx: &mut Tx,
        queue: &str,
        producer: &str,
        share: usize,
        now: Timestamp,
        held: &Held,
        tried: &[Uuid],
    ) -> Result<Vec<Uuid>> {
        let mut select = due(Some(queue), held, now);
        select
            .column("id")
            .and_where(Expr::col("producer").eq(producer))
            .limit(u64::try_from(share).unwrap_or(u64::MAX));
        if !tried.is_empty() {
            select.and_where(Expr::col("id").is_not_in(tried.iter().copied()));
        }
        best_first(&mut select);
        let ids: Vec<(Uuid,)> = tx.fetch_all(&select).await?;
        Ok(ids.into_iter().map(|(id,)| id).collect())
    }

    /// Lock those of `ids` that are still pending and due (another worker may have run one since it
    /// was chosen, and put it off) and that no other claim holds.
    pub(crate) async fn lock(tx: &mut Tx, ids: &[Uuid], now: Timestamp) -> Result<Vec<Uuid>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let locked: Vec<(Uuid,)> = tx
            .fetch_all(
                &Query::select()
                    .column("id")
                    .from(TABLE)
                    .and_where(Expr::col("id").is_in(ids.iter().copied()))
                    .and_where(Expr::col("state").eq(JobState::Pending.as_str()))
                    .and_where(Expr::col("run_at").lte(now))
                    .lock_with_behavior(LockType::Update, LockBehavior::SkipLocked)
                    .to_owned(),
            )
            .await?;
        Ok(locked.into_iter().map(|(id,)| id).collect())
    }

    /// Store whose turn was last, unless another claim moved it since this one read it.
    pub(crate) async fn end_turn(tx: &mut Tx, turn: Turn) -> Result<()> {
        let Some(was) = turn.was else {
            let insert = Query::insert()
                .into_table(QUEUES_TABLE)
                .columns(["queue", "turn"])
                .values([turn.queue.into(), turn.now.into()])
                .map_err(Error::internal)?
                .on_conflict(insert_ignore(&["queue"]))
                .to_owned();
            tx.execute(&insert).await?;
            return Ok(());
        };
        if was.turn.as_ref() == Some(&turn.now) {
            return Ok(());
        }
        let same = match was.turn {
            Some(turn) => Expr::col("turn").eq(turn),
            None => Expr::col("turn").is_null(),
        };
        tx.execute(
            &Query::update()
                .table(QUEUES_TABLE)
                .value("turn", turn.now)
                .and_where(Expr::col("queue").eq(turn.queue))
                .and_where(same)
                .to_owned(),
        )
        .await?;
        Ok(())
    }

    /// Enter the producers of waiting jobs that `job_producers` does not have: a backup carries
    /// the jobs without it, and a producer that is not in it has no turn. Done by every worker as
    /// it starts and with each recovery of leases. How many were missing.
    pub async fn enter_producers(&self) -> Result<u64> {
        let missing: Vec<(String,)> = self
            .db()
            .fetch_all(
                &Query::select()
                    .distinct()
                    .column("producer")
                    .from(TABLE)
                    .and_where(Expr::col("state").eq(JobState::Pending.as_str()))
                    .and_where(Expr::col("queue").is_in(self.shared_queues()))
                    .and_where(
                        Expr::col("producer").not_in_subquery(
                            Query::select()
                                .column("producer")
                                .from(PRODUCERS)
                                .to_owned(),
                        ),
                    )
                    .to_owned(),
            )
            .await?;
        for (producer,) in &missing {
            let insert = Query::insert()
                .into_table(PRODUCERS)
                .columns(["producer"])
                .values([producer.as_str().into()])
                .map_err(Error::internal)?
                .on_conflict(insert_ignore(&["producer"]))
                .to_owned();
            self.db().execute(&insert).await?;
        }
        Ok(missing.len() as u64)
    }
}
