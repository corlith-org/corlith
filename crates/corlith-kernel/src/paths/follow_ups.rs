//! What follows an address write or a change through the authority gate: recorded in that
//! write's own transaction, carried out after it (twenty-fourth review Q1, Q2).
//!
//! * **Recorded, never refused.** The record is one plain insert into `path_follow_ups` with a
//!   fresh key: no quota, no shared row, no unique key another transaction could hold. So a
//!   change that reduces authority — a role's permission removed, a plugin revoked, the start's
//!   revocation of forbidden grants — is never refused or held back by what follows it, and
//!   what follows is never lost to a crash after the commit (twenty-third review P6).
//! * **Carried out after the commit** by this process's runner ([`start`]: woken by each
//!   record; a change under the gate wakes it before its commit, and it first waits until the
//!   gate is free; every other write wakes it once it has committed ([`Wake::wake_after`])),
//!   at every start, and every minute by a scheduled job ([`CarryOutFollowUps`]). One that
//!   cannot be carried out now (the job queue full or locked, a storage error) waits and is
//!   tried again.
//! * `follow` — after a gate change that may change what a visitor who is not signed in sees
//!   ([`VISIBILITY_CHANGES`]): every term set whose pattern names the parents is queued to be
//!   brought in line ([`super::FollowTerm`]), and the record removed, in one transaction.
//!   Meanwhile an address naming a title no longer public already answers like an unknown path
//!   ([`super::sources`]): the regeneration is not what hides it.
//! * `evict` — after an address write that pushed old addresses out of an item's history (the
//!   redirect cap): the audit record `paths.alias.evict` listing them, with `at`, when it
//!   happened — the event's time; the record's place in the chain is when it was carried out —
//!   and as its actor the account whose write caused it (`by`, recorded with the write; the
//!   system for a job or the start). Written under the gate held for records only
//!   ([`crate::governance::RecordLock`]: it can only read, remove follow-ups and write audit
//!   records, so no cached decision is forgotten and no decision epoch moved), and the record
//!   removed in the same transaction, so each eviction is audited once whichever instance
//!   carries it out. The address write itself never takes the gate, so on PostgreSQL, MySQL
//!   and MariaDB a save made by a task holding the gate does not wait for itself; on SQLite,
//!   which has one writer, the gate's open transaction still holds back that save's entity
//!   write.
//! * Until carried out a record waits in `path_follow_ups`, which the hardened runtime role may
//!   change (it is not append-only); one waiting longer than [`STUCK_AFTER`] is reported after
//!   each failed try and by `corlith db check-paths` (twenty-fifth review R3).

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use corlith_core::Identifier;
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, InsertStatement, Order, Query, SelectStatement};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Dialect, Timestamp, Tx, frag};
use corlith_paths::schema::FOLLOW_UPS;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{Actor, Governance, Target};
use crate::jobs::Job;

/// A follow-up after a gate change that may change what visitors see.
const FOLLOW: &str = "follow";
/// A follow-up after an address write that pushed old addresses out.
const EVICT: &str = "evict";
/// How many follow-ups are carried out in one transaction.
const BATCH: u64 = 200;
/// How often the scheduled job carries out what is waiting.
pub(crate) const PERIOD: Duration = Duration::from_secs(60);

/// The audit actions of the gate's changes that may change what a visitor who is not signed in
/// may see — roles and their grants, plugins (their access and field access handlers),
/// configuration imports, content types, presentations, stages, languages — by prefix.
pub(crate) const VISIBILITY_CHANGES: [&str; 8] = [
    "role.",
    "plugin.",
    "plugins.",
    "config.import",
    "subtype.",
    "display.",
    "stage_set.",
    "language.",
];

/// Whether one of the gate's audit `actions` may change what a visitor who is not signed in
/// sees ([`VISIBILITY_CHANGES`]).
pub(crate) fn changes_visibility(actions: &[String]) -> bool {
    actions.iter().any(|action| {
        VISIBILITY_CHANGES
            .iter()
            .any(|prefix| action.starts_with(prefix))
    })
}

/// Wakes this process's runner ([`start`]), and knows the records it leaves alone for now; cheap
/// to clone.
#[derive(Debug, Clone, Default)]
pub(crate) struct Wake(Arc<tokio::sync::Notify>, Arc<Mutex<BTreeSet<Uuid>>>);

impl Wake {
    /// Something was recorded: the runner carries it out once the gate is free.
    pub(crate) fn wake(&self) {
        self.0.notify_one();
    }

    /// Something was recorded in `tx`, which need not hold the gate: the runner is woken once it
    /// has committed. Woken before, it could look too early, find nothing, and leave the record
    /// to the next change or the scheduled job.
    pub(crate) fn wake_after(&self, tx: &mut Tx) {
        let wake = self.clone();
        tx.after_commit(move || wake.wake());
    }

    /// Record `row` is still being counted in, by a bulk run of this process (`super::runs`): it
    /// is not carried until [`Self::let_go`], so that a run is one record. (Another instance may
    /// carry it: the run then begins a second one.)
    pub(super) fn keep(&self, row: Uuid) {
        self.kept_now().insert(row);
    }

    pub(super) fn let_go(&self, row: Uuid) {
        self.kept_now().remove(&row);
    }

    fn kept(&self) -> BTreeSet<Uuid> {
        self.kept_now().clone()
    }

    fn kept_now(&self) -> MutexGuard<'_, BTreeSet<Uuid>> {
        self.1.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The database server's clock as a value of a timestamp column, `stuck` earlier
/// ([`STUCK_AFTER`]) or not: what is recorded and what counts as stuck are both told by the one
/// clock every instance shares, not by each instance's own (twenty-sixth review S6). SQLite's
/// text form is the fixed-width one of [`Timestamp`] (byte order is time order).
fn database_time(dialect: Dialect, stuck: bool) -> Result<Expr> {
    const _: () = assert!(
        STUCK_AFTER.as_secs() == 600,
        "the SQL below says 600 seconds"
    );
    let sql = match (dialect, stuck) {
        (Dialect::Postgres, false) => "clock_timestamp()",
        (Dialect::Postgres, true) => "(clock_timestamp() - interval '600 seconds')",
        (Dialect::MySql, false) => "UTC_TIMESTAMP(6)",
        (Dialect::MySql, true) => "(UTC_TIMESTAMP(6) - INTERVAL 600 SECOND)",
        (Dialect::Sqlite, false) => "(strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')",
        (Dialect::Sqlite, true) => {
            "(strftime('%Y-%m-%dT%H:%M:%f', 'now', '-600 seconds') || '000Z')"
        }
    };
    frag(
        dialect,
        sql,
        std::iter::empty::<corlith_db::sea_query::Value>(),
    )
}

fn insert(dialect: Dialect, kind: &str, summary: Value) -> Result<InsertStatement> {
    Ok(Query::insert()
        .into_table(FOLLOW_UPS)
        .columns(["id", "kind", "summary", "created_at"])
        .values([
            Uuid::now_v7().into(),
            kind.into(),
            summary.into(),
            database_time(dialect, false)?,
        ])
        .map_err(Error::internal)?
        .to_owned())
}

/// What follows every change through `governance`: registered when the gate is made, before
/// its first use (the permissions synchronised while the application is built included). A
/// change that may change what visitors see records a `follow` in its own transaction.
pub(crate) fn follow_gate_changes(governance: &Governance, wake: Wake) {
    governance.on_change(Arc::new(move |db: Db, actions: Vec<String>| {
        let wake = wake.clone();
        Box::pin(async move {
            if !changes_visibility(&actions) {
                return Ok(());
            }
            db.execute(&insert(
                db.dialect(),
                FOLLOW,
                json!({ "actions": actions }),
            )?)
            .await?;
            wake.wake();
            Ok(())
        })
    }));
}

/// Record in `tx` (an address write that pushed old addresses out of an item's history) the
/// audit record to follow; `summary` is its summary (`entity_type`, `id`, `language`, `path`,
/// `evicted`, and who it is by: `by`, `by_plugin`, `within` — see [`super::cause`]).
pub(crate) async fn record_evicted(tx: &mut Tx, summary: Value) -> Result<()> {
    let dialect = tx.dialect();
    tx.execute(&insert(dialect, EVICT, summary)?)
        .await
        .map(drop)
}

/// Record in `tx` — the entity transaction that makes the change — the content audit record
/// `action` about item `item` with `summary`, made by `by` (forty-second review AI3): it commits
/// with the change or not at all, and reaches the audit log when carried out, whatever becomes
/// of the request that made the change (a client that goes away, a crash).
pub(crate) async fn record_content(
    tx: &mut Tx,
    action: crate::governance::AuditAction,
    item: Uuid,
    summary: Value,
    by: &crate::governance::Recorded,
) -> Result<()> {
    let written = json!({ "summary": summary, "by": by });
    insert_record(tx, Uuid::now_v7(), action, item, written).await
}

/// Row `id` among the records waiting for the audit log: `written` is its `summary`, who it is
/// `by` and, when it is not about an item, its `target`.
pub(super) async fn insert_record(
    tx: &mut Tx,
    id: Uuid,
    action: crate::governance::AuditAction,
    item: Uuid,
    written: Value,
) -> Result<()> {
    let dialect = tx.dialect();
    tx.execute(
        &Query::insert()
            .into_table(crate::revisions::RECORDS_TABLE)
            .columns(["id", "action", "item", "summary", "created_at"])
            .values([
                id.into(),
                action.name().into(),
                item.into(),
                written.into(),
                database_time(dialect, false)?,
            ])
            .map_err(Error::internal)?
            .to_owned(),
    )
    .await
    .map(drop)
}

/// How long each wait of a carry-out may last — for the gate held by another instance, for
/// the job queue's producer row or any other lock — before the carry-out gives up, reports what
/// is stuck and leaves the rest to the next try (twenty-fifth review R5). The lock waits are
/// bounded on the database server, and a give-up is an ordinary error after an explicit
/// rollback (twenty-sixth review S2). On SQLite one try for the write lock waits up to
/// [`corlith_db::SQLITE_BUSY_TIMEOUT`] whatever the bound. Taking a connection from the pool is
/// bounded by the pool's own acquire timeout, not by this.
pub(crate) const CARRY_OUT_LIMIT: Duration = Duration::from_secs(30);

/// [`carry_out_within`] with [`CARRY_OUT_LIMIT`]: what the start does.
pub(crate) async fn carry_out(ctx: &AppContext) -> Result<()> {
    carry_out_within(ctx, CARRY_OUT_LIMIT).await
}

/// Carry out every follow-up waiting, each wait bounded by `limit` ([`carry_out_while`], to the
/// end: the application is held throughout, so it is never let go).
pub(crate) async fn carry_out_within(ctx: &AppContext, limit: Duration) -> Result<()> {
    carry_out_while(limit, || Some(ctx.clone())).await.map(drop)
}

/// How a carry-out that did not fail ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(crate) enum Ended {
    /// Nothing was left waiting when it looked last.
    Done,
    /// It was let go between two batches (the application gone, the job told to stop): what
    /// it left waits for the next try (twenty-eighth review U6).
    Stopped,
}

/// The kinds of follow-up, in the order they are carried out.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Follow,
    Evict,
    Record,
}

/// Carry out the follow-ups waiting, batch by batch, each wait bounded by `limit`: each kind
/// even if the other fails (the first failure is returned, and what failed waits for the next
/// try — nothing done is lost: each batch commits or rolls back whole; what has waited longer
/// than [`STUCK_AFTER`] is then reported). `hold` gives the application before each batch and
/// is let go after it; when it gives none — the application is gone, the job was told to
/// stop — the carry-out stops there, between two batches, never inside one (twenty-seventh
/// review T3, T5), and says so ([`Ended::Stopped`]): what it leaves waits for the next try.
pub(crate) async fn carry_out_while(
    limit: Duration,
    hold: impl Fn() -> Option<AppContext>,
) -> Result<Ended> {
    let mut outcome = Ok(());
    let mut store = None;
    let mut ended = Ended::Done;
    'kinds: for kind in [Kind::Follow, Kind::Evict, Kind::Record] {
        loop {
            let Some(ctx) = hold() else {
                ended = Ended::Stopped;
                break 'kinds;
            };
            store.get_or_insert_with(|| ctx.paths.store().db().clone());
            let step = match kind {
                Kind::Follow => follow_step(&ctx, limit).await,
                Kind::Evict => evict_step(&ctx, limit).await,
                Kind::Record => record_step(&ctx, limit).await,
            };
            drop(ctx);
            match step {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    outcome = outcome.and(Err(error));
                    break;
                }
            }
        }
    }
    if let (Err(_), Some(store)) = (&outcome, &store) {
        report_stuck(store).await;
    }
    outcome.map(|()| ended)
}

/// Sets its flag when dropped: how a carry-out running in a task of its own learns that the
/// job that started it was stopped.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// The scheduled job's carry-out ([`CarryOutFollowUps`]). The job system stops a handler by
/// aborting it — when it is cancelled, loses its lease, runs past its time or the worker stops
/// — and an abort inside a transaction would leave a statement on the server and the
/// transaction to be rolled back whenever the connection is next used (twenty-seventh review
/// T3). So the carry-out runs in a task of its own that no abort reaches, holding the
/// application only for each batch: once the job is stopped (`stopped`, or this future
/// dropped) or the application is gone, it finishes the batch under way and stops before the
/// next, and reports that it stopped ([`Ended::Stopped`]), never that it was done
/// (twenty-eighth review U6).
pub(crate) async fn carry_out_detached(
    weak: crate::context::WeakContext,
    stopped: impl Fn() -> bool + Send + Sync + 'static,
) -> Result<Ended> {
    let flag = Arc::new(AtomicBool::new(false));
    let _stop = StopOnDrop(Arc::clone(&flag));
    #[cfg(test)]
    let probe = tests::DETACHED_PROBE.try_with(Clone::clone).ok();
    detached(async move {
        #[cfg(test)]
        if let Some(probe) = probe {
            return probe.ended().await;
        }
        carry_out_while(CARRY_OUT_LIMIT, || {
            if flag.load(Ordering::Acquire) || stopped() {
                return None;
            }
            weak.upgrade()
        })
        .await
    })
    .await
}

/// Run `work` in a task of its own that no abort of the caller reaches, and wait for it. A
/// panic of `work`, and an error it ends with once the caller is gone, are logged (through
/// `tracing`) by a watcher that outlives the caller: once the caller is aborted nothing else
/// would see them (twenty-eighth review U6, twenty-ninth review V9).
async fn detached<T: Send + 'static>(
    work: impl std::future::Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(work);
    tokio::spawn(async move {
        let (outcome, logged) = match task.await {
            Ok(outcome) => (outcome, false),
            Err(error) => {
                let panicked = error.is_panic();
                if panicked {
                    tracing::error!(%error, "a carry-out of follow-ups panicked; what it left waits for the next try");
                }
                (
                    Err(Error::internal(format!("the carry-out stopped: {error}"))),
                    panicked,
                )
            }
        };
        // The caller may be gone (its job aborted): then nobody waits for the outcome, and an
        // error it ended with is logged here or nowhere.
        if let Err(Err(error)) = sender.send(outcome)
            && !logged
        {
            tracing::error!(%error, "a carry-out of follow-ups failed after its job was gone; what it left waits for the next try");
        }
    });
    receiver
        .await
        .map_err(|_| Error::internal("the carry-out's watcher is gone"))?
}

/// Up to [`BATCH`] waiting follow-ups of `kind` (id, summary, when recorded), oldest first.
fn waiting_query(kind: &str) -> SelectStatement {
    Query::select()
        .columns(["id", "summary", "created_at"])
        .from(FOLLOW_UPS)
        .and_where(Expr::col("kind").eq(kind))
        .order_by("created_at", Order::Asc)
        .order_by("id", Order::Asc)
        .limit(BATCH)
        .to_owned()
}

/// [`waiting_query`], read through `db`.
async fn waiting(db: &Db, kind: &str) -> Result<Vec<Waiting>> {
    db.fetch_all(&waiting_query(kind)).await
}

/// One waiting follow-up: its id, summary and when it was recorded.
type Waiting = (Uuid, Json<Value>, Timestamp);

/// How long a follow-up may wait before it counts as stuck: reported on every failed try and
/// by `corlith db check-paths` (twenty-fifth review R3). Normal is under a second, at most a
/// minute when only the scheduled job carries it out.
pub const STUCK_AFTER: Duration = Duration::from_secs(10 * 60);

/// A follow-up waiting longer than [`STUCK_AFTER`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckFollowUp {
    /// `follow` (after a gate change) or `evict` (an eviction's audit record).
    pub kind: String,
    /// When it was recorded (by the database's clock): for `evict`, when the addresses were
    /// pushed out.
    pub recorded_at: Timestamp,
}

/// The follow-ups waiting longer than [`STUCK_AFTER`] (by the database's clock), oldest first:
/// at most [`BATCH`] of them listed, and whether there are more.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stuck {
    pub listed: Vec<StuckFollowUp>,
    /// More are stuck than are listed: the count is "at least" `listed.len()`.
    pub more: bool,
}

impl Stuck {
    pub fn is_empty(&self) -> bool {
        self.listed.is_empty()
    }

    /// How many, as a phrase: `3`, or `at least 200` when more are stuck than listed.
    pub fn count(&self) -> String {
        if self.more {
            format!("at least {}", self.listed.len())
        } else {
            self.listed.len().to_string()
        }
    }
}

/// Every follow-up waiting longer than [`STUCK_AFTER`] (see [`Stuck`]), the content records
/// waiting to reach the audit log among them (kind `record`; forty-third review AJ4).
pub async fn stuck(db: &Db) -> Result<Stuck> {
    let mut rows: Vec<(String, Timestamp)> = db
        .fetch_all(
            &Query::select()
                .columns(["kind", "created_at"])
                .from(FOLLOW_UPS)
                .and_where(Expr::col("created_at").lt(database_time(db.dialect(), true)?))
                .order_by("created_at", Order::Asc)
                .order_by("id", Order::Asc)
                .limit(BATCH + 1)
                .to_owned(),
        )
        .await?;
    let records: Vec<(Timestamp,)> = db
        .fetch_all(
            &Query::select()
                .column("created_at")
                .from(crate::revisions::RECORDS_TABLE)
                .and_where(Expr::col("created_at").lt(database_time(db.dialect(), true)?))
                .order_by("created_at", Order::Asc)
                .order_by("id", Order::Asc)
                .limit(BATCH + 1)
                .to_owned(),
        )
        .await?;
    rows.extend(records.into_iter().map(|(at,)| ("record".to_owned(), at)));
    rows.sort_by_key(|row| row.1);
    let more = rows.len() as u64 > BATCH;
    rows.truncate(usize::try_from(BATCH).unwrap_or(usize::MAX));
    Ok(Stuck {
        listed: rows
            .into_iter()
            .map(|(kind, recorded_at)| StuckFollowUp { kind, recorded_at })
            .collect(),
        more,
    })
}

/// Log, after a failed try, the follow-ups waiting longer than [`STUCK_AFTER`] as an error
/// naming how many and since when, so a carry-out that keeps failing is seen rather than
/// silent.
async fn report_stuck(db: &Db) {
    match stuck(db).await {
        Ok(stuck) if !stuck.is_empty() => {
            let since = stuck
                .listed
                .first()
                .map(|oldest| oldest.recorded_at.to_text())
                .unwrap_or_default();
            tracing::error!(
                count = %stuck.count(),
                %since,
                "follow-ups of address writes and authority changes are stuck (eviction audit records among them reach the audit log only once carried out); see `corlith db check-paths`"
            );
        }
        Ok(_) => {}
        Err(error) => {
            tracing::warn!(%error, "could not read the follow-ups waiting");
        }
    }
}

/// Delete the follow-ups `ids` (carried out).
pub(crate) fn remove(ids: Vec<Uuid>) -> corlith_db::sea_query::DeleteStatement {
    Query::delete()
        .from_table(FOLLOW_UPS)
        .and_where(Expr::col("id").is_in(ids))
        .to_owned()
}

/// One batch of `follow`: the term sets naming their parents queued, and the records removed,
/// in one transaction (two instances doing it at once queue one job per set: the jobs' unique
/// keys), its lock waits bounded by `limit` and rolled back explicitly on every failure;
/// whether more may wait.
async fn follow_step(ctx: &AppContext, limit: Duration) -> Result<bool> {
    let db = ctx.paths.store().db();
    if waiting(db, FOLLOW).await?.is_empty() {
        return Ok(false);
    }
    // Read before the transaction (no read through the pool while it is held).
    let sets = super::generated::sets_naming_parents(ctx).await?;
    let mut tx = db.begin_write().await?;
    match follow_batch(ctx, &sets, &mut tx, limit).await {
        Ok(None) => {
            tx.rollback().await?;
            Ok(false)
        }
        Ok(Some(full)) => {
            tx.commit().await?;
            ctx.jobs.jobs().wake();
            Ok(full)
        }
        Err(error) => {
            // Released now, not when the connection is next used (SQLite has one writer).
            if let Err(rollback) = tx.rollback().await {
                tracing::warn!(%rollback, %error, "rolling back a carry-out failed");
            }
            Err(error)
        }
    }
}

/// One batch of `follow` records in `tx`: `None` when none is waiting, else whether the batch
/// was full (more may wait).
async fn follow_batch(
    ctx: &AppContext,
    sets: &[String],
    tx: &mut Tx,
    limit: Duration,
) -> Result<Option<bool>> {
    tx.bound_lock_waits(limit).await?;
    let ids: Vec<(Uuid,)> = tx
        .fetch_all(
            &Query::select()
                .column("id")
                .from(FOLLOW_UPS)
                .and_where(Expr::col("kind").eq(FOLLOW))
                .order_by("created_at", Order::Asc)
                .order_by("id", Order::Asc)
                .limit(BATCH)
                .to_owned(),
        )
        .await?;
    if ids.is_empty() {
        return Ok(None);
    }
    let full = ids.len() as u64 == BATCH;
    super::generated::follow_sets(ctx, sets, tx).await?;
    tx.execute(&remove(ids.into_iter().map(|(id,)| id).collect()))
        .await?;
    Ok(Some(full))
}

/// The actor of an eviction's audit record, from what the write recorded ([`super::cause`]):
/// the plugin whose host call caused it (`by_plugin`), else the account with the token and the
/// agent it acted through (`actor`; `by` alone in what an older version left waiting), else the
/// system (a job, a start, the site, a hook handler's own save).
fn eviction_actor(summary: &Value) -> Actor {
    if let Some(plugin) = summary["by_plugin"]
        .as_str()
        .and_then(|id| Identifier::new(id).ok())
    {
        return Actor::plugin(plugin);
    }
    if let Ok(recorded) =
        serde_json::from_value::<crate::governance::Recorded>(summary["actor"].clone())
    {
        return Actor::from_recorded(&recorded);
    }
    summary["by"]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .map_or_else(Actor::system, |id| {
            Actor::unattended(id).via(crate::governance::Source::System)
        })
}

/// One batch of `evict`: the audit records written, and the follow-ups removed, under the gate
/// held for records only, taken within `limit` (its waits bounded by it, and rolled back
/// explicitly on every failure); whether more may wait. Each record names who caused it and
/// carries `at`, when the addresses were pushed out: the time of the event, by the database's
/// clock. The record's own `at` is when it was written, by this instance's clock, as for every
/// audit record; its place in the chain (`seq`) is when it was carried out, so a later write
/// that took a freed path can precede it there.
async fn evict_step(ctx: &AppContext, limit: Duration) -> Result<bool> {
    // Nothing waiting: the gate is not taken at all.
    if waiting(ctx.paths.store().db(), EVICT).await?.is_empty() {
        return Ok(false);
    }
    #[cfg(test)]
    tests::between_read_and_gate(&ctx.governance).await;
    let lock = ctx.governance.lock_for_records_within(limit).await?;
    match eviction_batch(&lock).await {
        Ok(full) => {
            lock.release().await?;
            Ok(full)
        }
        Err(error) => Err(lock.abandon(error).await),
    }
}

/// One batch of `evict` records under `lock` (read again under it: another instance may have
/// carried them out meanwhile); whether the batch was full (more may wait).
async fn eviction_batch(lock: &crate::governance::RecordLock) -> Result<bool> {
    let rows: Vec<Waiting> = lock.fetch_all(&waiting_query(EVICT)).await?;
    let full = rows.len() as u64 == BATCH;
    let mut ids = Vec::with_capacity(rows.len());
    for (id, Json(mut summary), at) in rows {
        let item = format!(
            "{}:{}",
            summary["entity_type"].as_str().unwrap_or_default(),
            summary["id"].as_str().unwrap_or_default()
        );
        let actor = eviction_actor(&summary);
        if let Some(fields) = summary.as_object_mut() {
            // In the record's own columns.
            fields.remove("actor");
            fields.insert("at".to_owned(), json!(at.to_text()));
        }
        lock.record(
            &actor,
            super::ALIAS_EVICT,
            Target::of("alias", item),
            summary,
        )
        .await?;
        ids.push(id);
    }
    if !ids.is_empty() {
        lock.remove_follow_ups(ids).await?;
    }
    Ok(full)
}

/// The actions a `record` follow-up may name: what it may write and nothing else (content's, and
/// those of an item's addresses and page metadata, and of the runs that change many).
const RECORD_ACTIONS: [crate::governance::AuditAction; 8] = [
    crate::governance::actions::ALIAS_UPDATE,
    crate::governance::actions::ALIAS_DELETE,
    crate::governance::actions::ALIAS_REGENERATE,
    crate::governance::actions::ALIAS_FOLLOW,
    crate::governance::actions::CONTENT_DELETE,
    crate::governance::actions::CONTENT_REVISIONS_TRIM,
    crate::governance::actions::CONTENT_PUBLISH,
    crate::governance::actions::CONTENT_UNPUBLISH,
];

/// Up to [`BATCH`] waiting content records of an action this version knows (id, action, item,
/// what was written, when), oldest first. A row naming an action this version does not know —
/// one a newer release wrote, read by an older instance during a rolling upgrade or after a
/// rollback — is left waiting for a release that knows it, never carried as something else nor
/// removed (forty-fourth review AK4); it blocks nothing behind it, and once it has waited longer
/// than [`STUCK_AFTER`] it is listed as stuck and fails the content check. Those `kept`
/// ([`Wake::keep`]) are left out.
fn waiting_records_query(kept: &BTreeSet<Uuid>) -> SelectStatement {
    Query::select()
        .columns(["id", "action", "item", "summary", "created_at"])
        .from(crate::revisions::RECORDS_TABLE)
        .and_where(Expr::col("action").is_in(RECORD_ACTIONS.map(|action| action.name())))
        .and_where_option(
            (!kept.is_empty()).then(|| Expr::col("id").is_not_in(kept.iter().copied())),
        )
        .order_by("created_at", Order::Asc)
        .order_by("id", Order::Asc)
        .limit(BATCH)
        .to_owned()
}

/// One waiting content record.
type WaitingRecord = (Uuid, String, Uuid, Json<Value>, Timestamp);

/// One batch of content records: the audit records written, and the waiting rows removed, under
/// the gate held for records only, taken within `limit`; whether more may wait. Each record
/// names who made the change (as written with it) and carries `at`, when the change was made,
/// by the database's clock; its place in the chain is when it was carried out.
async fn record_step(ctx: &AppContext, limit: Duration) -> Result<bool> {
    let waiting: Vec<WaitingRecord> = ctx
        .paths
        .store()
        .db()
        .fetch_all(
            &waiting_records_query(&ctx.paths.follow_ups().kept())
                .limit(1)
                .to_owned(),
        )
        .await?;
    if waiting.is_empty() {
        return Ok(false);
    }
    let lock = ctx.governance.lock_for_records_within(limit).await?;
    match record_batch(&lock, ctx.paths.follow_ups()).await {
        Ok(full) => {
            lock.release().await?;
            Ok(full)
        }
        Err(error) => Err(lock.abandon(error).await),
    }
}

/// One batch of content records under `lock` (read again under it).
async fn record_batch(lock: &crate::governance::RecordLock, wake: &Wake) -> Result<bool> {
    let rows: Vec<WaitingRecord> = lock.fetch_all(&waiting_records_query(&wake.kept())).await?;
    // Asked again: a run may have begun its record since.
    let kept = wake.kept();
    let full = rows.len() as u64 == BATCH;
    let mut ids = Vec::with_capacity(rows.len());
    for (id, action, item, Json(written), at) in rows {
        if kept.contains(&id) {
            continue;
        }
        let known = RECORD_ACTIONS
            .into_iter()
            .find(|known| known.name() == action);
        let Some(action) = known else {
            // Not selected by the query: left waiting for a release that knows it.
            continue;
        };
        let written = if [
            crate::governance::actions::ALIAS_REGENERATE,
            crate::governance::actions::ALIAS_FOLLOW,
        ]
        .contains(&action)
        {
            // Its run may still be counting in it (`super::runs`).
            let row: Vec<WaitingRecord> = lock.fetch_all(&super::runs::waiting(id)).await?;
            let Some((_, _, _, Json(written), _)) = row.into_iter().next() else {
                continue;
            };
            written
        } else {
            written
        };
        let by = serde_json::from_value::<crate::governance::Recorded>(written["by"].clone());
        let Ok(by) = by else {
            // Carried as what it is — a record whose actor cannot be read — rather than
            // blocking every record behind it (forty-third review AJ4), and carrying what the
            // row said, bounded and marked as unverified data, so nothing of it is lost
            // (forty-fourth review AK4).
            lock.record(
                &Actor::system(),
                crate::governance::actions::CONTENT_RECORD_INVALID,
                Target::of("content", item.hyphenated().to_string()),
                json!({
                    "row": id,
                    "item": item,
                    "action": action.name(),
                    "problem": "its actor cannot be read",
                    "at": at.to_text(),
                    "unverified": {
                        "by": bounded(&written["by"]),
                        "summary": bounded(&written["summary"]),
                    },
                }),
            )
            .await?;
            ids.push(id);
            continue;
        };
        let mut summary = written["summary"].clone();
        if let Some(fields) = summary.as_object_mut() {
            fields.insert("at".to_owned(), json!(at.to_text()));
        }
        let kind = if [
            crate::governance::actions::ALIAS_UPDATE,
            crate::governance::actions::ALIAS_DELETE,
            crate::governance::actions::ALIAS_REGENERATE,
            crate::governance::actions::ALIAS_FOLLOW,
        ]
        .contains(&action)
        {
            "alias"
        } else {
            "content"
        };
        let target = written["target"]
            .as_str()
            .map_or_else(|| item.hyphenated().to_string(), str::to_owned);
        lock.record(
            &Actor::from_recorded(&by),
            action,
            Target::of(kind, target),
            summary,
        )
        .await?;
        ids.push(id);
    }
    if !ids.is_empty() {
        lock.remove_content_records(ids).await?;
    }
    Ok(full)
}

/// How long the operator's carry of a stuck record waits for the gate.
const CARRY_WAIT: Duration = Duration::from_secs(30);

/// **Carry a stuck content record as invalid, by the operator** (forty-fifth review AL10): a
/// waiting row naming an action this version does not know — left by a rollback with no newer
/// release to follow, or written by anyone who can write the database — fails the content check
/// for ever once stuck. The operator names it (`corlith audit carry-unknown <ROW> --yes`): it is
/// carried as a `content.record_invalid` record made by the operator, with what the row said
/// (bounded, marked unverified), and the row is removed, under the gate held for records. Refused
/// for anyone but the operator, for a row this version knows (the runner carries those), for a row
/// that is not there, for one younger than [`STUCK_AFTER`] — a newer release running beside this
/// one may be about to carry it properly — and, unless `cut`, for one whose author or summary
/// would be cut (forty-seventh review AN10).
pub(crate) async fn carry_unknown(
    ctx: &AppContext,
    actor: &Actor,
    row: Uuid,
    cut: bool,
) -> Result<()> {
    operator_carries(actor)?;
    let dialect = ctx.paths.store().db().dialect();
    let lock = ctx.governance.lock_for_records_within(CARRY_WAIT).await?;
    // An error rolls the whole transaction back, the audit record with it: a second try writes
    // no second record.
    match carry_unknown_under(&lock, dialect, actor, row, cut).await {
        Ok(()) => lock.release().await,
        Err(error) => Err(lock.abandon(error).await),
    }
}

fn operator_carries(actor: &Actor) -> Result<()> {
    if actor.is_operator() {
        Ok(())
    } else {
        Err(Error::access_denied(
            "only the site's operator carries a stuck record",
        ))
    }
}

/// A waiting content record of an action this version does not know, as the operator is shown it
/// before it is carried as invalid ([`carry_unknown`]).
#[derive(Debug, Clone, PartialEq)]
pub struct UnknownRecord {
    pub row: Uuid,
    pub action: String,
    pub item: Uuid,
    /// When it was written, by the database's clock.
    pub recorded_at: Timestamp,
    /// Whether it has waited longer than [`STUCK_AFTER`]: only then may it be carried.
    pub stuck: bool,
    /// Who made the change and what it was, as the row says (unverified), as a record would
    /// carry them.
    pub by: Value,
    pub summary: Value,
    /// Which of the two a record would carry cut, with its size in bytes.
    pub cut: Vec<(&'static str, usize)>,
}

/// Row `row` among the records waiting for the audit log.
pub(super) fn record_row(row: Uuid) -> SelectStatement {
    Query::select()
        .columns(["id", "action", "item", "summary", "created_at"])
        .from(crate::revisions::RECORDS_TABLE)
        .and_where(Expr::col("id").eq(row))
        .to_owned()
}

/// `rows` (what [`record_row`] found of `row`) read against `bound`, the moment before which a
/// record is stuck; refused when it is not there or its action is known.
fn unknown_record_in(
    rows: Vec<WaitingRecord>,
    row: Uuid,
    bound: Timestamp,
) -> Result<UnknownRecord> {
    let Some((id, action, item, Json(written), at)) = rows.into_iter().next() else {
        return Err(Error::not_found(format!("waiting content record {row}")));
    };
    if RECORD_ACTIONS.iter().any(|known| known.name() == action) {
        return Err(Error::conflict(
            "this version knows the record's action: the follow-up runner carries it",
        ));
    }
    let cut = ["by", "summary"]
        .into_iter()
        .map(|part| (part, written[part].to_string().len()))
        .filter(|(_, bytes)| *bytes > UNVERIFIED_BYTES)
        .collect();
    Ok(UnknownRecord {
        row: id,
        action,
        item,
        recorded_at: at,
        stuck: at < bound,
        by: bounded(&written["by"]),
        summary: bounded(&written["summary"]),
        cut,
    })
}

fn stuck_before(dialect: corlith_db::Dialect) -> Result<SelectStatement> {
    Ok(Query::select()
        .expr(database_time(dialect, true)?)
        .to_owned())
}

/// What [`carry_unknown`] would carry for `row`, nothing changed: refused as it refuses, but for
/// the row's age and size, which it says. The operator's only.
pub(crate) async fn unknown_record(
    ctx: &AppContext,
    actor: &Actor,
    row: Uuid,
) -> Result<UnknownRecord> {
    operator_carries(actor)?;
    let db = ctx.paths.store().db();
    let (bound,): (Timestamp,) = db.fetch_one(&stuck_before(db.dialect())?).await?;
    unknown_record_in(db.fetch_all(&record_row(row)).await?, row, bound)
}

/// [`carry_unknown`] under `lock`: the row read again under it.
async fn carry_unknown_under(
    lock: &crate::governance::RecordLock,
    dialect: corlith_db::Dialect,
    actor: &Actor,
    row: Uuid,
    cut: bool,
) -> Result<()> {
    let bound: Vec<(Timestamp,)> = lock.fetch_all(&stuck_before(dialect)?).await?;
    let (bound,) = bound
        .into_iter()
        .next()
        .ok_or_else(|| Error::internal("the database told no time"))?;
    let found = unknown_record_in(lock.fetch_all(&record_row(row)).await?, row, bound)?;
    if !found.stuck {
        return Err(Error::conflict(format!(
            "the record is younger than {} minutes: a newer release running beside this one may still carry it; try again once it is older",
            STUCK_AFTER.as_secs() / 60
        )));
    }
    if !found.cut.is_empty() && !cut {
        return Err(Error::conflict(
            "the record is too long to be carried whole: allow it to be cut (--cut), or keep a copy of the row first",
        ));
    }
    lock.record(
        actor,
        crate::governance::actions::CONTENT_RECORD_INVALID,
        Target::of("content", found.item.hyphenated().to_string()),
        json!({
            "row": found.row,
            "item": found.item,
            "action": bounded(&json!(found.action)),
            "problem": "an action this version does not know: carried by the operator",
            "at": found.recorded_at.to_text(),
            "unverified": { "by": found.by, "summary": found.summary },
        }),
    )
    .await?;
    lock.remove_content_records(vec![found.row]).await
}

/// The most bytes of a row's own text an invalid record carries for each part of it.
const UNVERIFIED_BYTES: usize = 8 * 1024;

/// `value` as an invalid record carries it: whole when its JSON fits [`UNVERIFIED_BYTES`], else
/// its first bytes as text, marked as cut.
fn bounded(value: &Value) -> Value {
    let text = value.to_string();
    if text.len() <= UNVERIFIED_BYTES {
        return value.clone();
    }
    let mut end = UNVERIFIED_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    json!({ "truncated": true, "bytes": text.len(), "text": &text[..end] })
}

/// The content records waiting to be carried out: `(action, item, summary, young)` — what the
/// content check counts as recorded while `young` (forty-second review AI15: a change whose
/// record has not reached the audit log yet is not a break), and no longer once it has waited
/// longer than [`STUCK_AFTER`] by the database's clock (forty-third review AJ2, AJ4: a row
/// written by hand excuses nothing for long).
pub(crate) async fn waiting_records(db: &Db) -> Result<Vec<(String, Uuid, Value, bool)>> {
    // Young or not against one reading of the database's clock: a row at the boundary is one or
    // the other, never both (forty-fourth review AK14).
    let (bound,): (Timestamp,) = db
        .fetch_one(
            &Query::select()
                .expr(database_time(db.dialect(), true)?)
                .to_owned(),
        )
        .await?;
    let rows: Vec<(String, Uuid, Json<Value>, Timestamp)> = db
        .fetch_all(
            &Query::select()
                .columns(["action", "item", "summary", "created_at"])
                .from(crate::revisions::RECORDS_TABLE)
                .to_owned(),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|(action, item, Json(written), at)| {
            (action, item, written["summary"].clone(), at >= bound)
        })
        .collect())
}

/// How often the runner tries again after a failure (with a doubling pause), before leaving
/// what is waiting to the next wake, the next start or the scheduled job.
const RUNNER_ATTEMPTS: u32 = 5;
/// The runner's first pause after a failure.
const RUNNER_PAUSE: Duration = Duration::from_millis(200);

/// How often an idle runner looks whether its application is gone.
const RUNNER_CHECK: Duration = Duration::from_secs(1);

/// Start this process's runner, once the start has carried out what was recorded before it:
/// woken by each follow-up recorded from now on, it waits until the gate is free (the change
/// that recorded it has committed) and carries out what is waiting, trying again a few times
/// after a failure (a busy database). A wake stored before it started is kept, not dropped: it
/// may be for a follow-up recorded after the start's carry-out read the table (twenty-fifth
/// review R2), and a spurious one costs a read. It holds the application only for one batch at
/// a time — never while it waits for a wake, for the gate or between tries — and ends once the
/// application is gone (twenty-sixth review S5, twenty-seventh review T5): within
/// [`RUNNER_CHECK`] while it waits for a wake or for the gate, and otherwise after the batch
/// under way (each of its lock waits bounded by [`CARRY_OUT_LIMIT`]).
pub(crate) async fn start(ctx: &AppContext, wake: &Wake) -> tokio::task::JoinHandle<()> {
    spawn_runner(ctx, wake, CARRY_OUT_LIMIT)
}

/// [`start`], each wait of a carry-out bounded by `limit`.
fn spawn_runner(ctx: &AppContext, wake: &Wake, limit: Duration) -> tokio::task::JoinHandle<()> {
    let notify = Arc::clone(&wake.0);
    let weak = ctx.downgrade();
    tokio::spawn(async move {
        loop {
            // Woken, or every check to see whether the application is gone (then it ends
            // rather than staying parked). Waiting for a wake holds nothing.
            if tokio::time::timeout(RUNNER_CHECK, notify.notified())
                .await
                .is_err()
            {
                if weak.upgrade().is_none() {
                    return;
                }
                continue;
            }
            let mut pause = RUNNER_PAUSE;
            for attempt in 1..=RUNNER_ATTEMPTS {
                if !gate_idle(&weak).await {
                    return;
                }
                let outcome = carry_out_while(limit, || weak.upgrade()).await;
                if weak.upgrade().is_none() {
                    return;
                }
                match outcome {
                    // Let go only when the application is gone, which ended the runner above.
                    Ok(Ended::Done | Ended::Stopped) => break,
                    Err(error) if attempt == RUNNER_ATTEMPTS => {
                        tracing::error!(%error, "could not carry out what follows an address write or an authority change; it waits and is tried again by the scheduled job or the next start");
                    }
                    Err(_) => {
                        tokio::time::sleep(pause).await;
                        pause *= 2;
                    }
                }
            }
        }
    })
}

/// Wait until no change of this process holds the gate; `false` once the application is gone,
/// which is looked at every [`RUNNER_CHECK`]: a change may itself wait, without bound, for
/// another instance's gate (twenty-seventh review T5). Holds the gate's handle (not the
/// application) while it waits.
async fn gate_idle(weak: &crate::context::WeakContext) -> bool {
    let Some(governance) = weak.upgrade().map(|ctx| ctx.governance.clone()) else {
        return false;
    };
    until_idle(|| governance.idle(), || weak.upgrade().is_some()).await
}

/// Wait until `idle` (which begins a wait in the gate mutex's queue) ends, looking every
/// [`RUNNER_CHECK`] whether the application is still `alive` (`false` once it is not). One wait
/// is begun and kept across the checks, so it keeps its place in the queue: a wait begun again
/// at every check would join the back each time, and under a steady stream of changes never
/// reach the front (twenty-eighth review U4).
async fn until_idle<F: std::future::Future<Output = ()>>(
    idle: impl FnOnce() -> F,
    alive: impl Fn() -> bool,
) -> bool {
    let idle = idle();
    tokio::pin!(idle);
    loop {
        tokio::select! {
            () = &mut idle => return true,
            () = tokio::time::sleep(RUNNER_CHECK) => {
                if !alive() {
                    return false;
                }
            }
        }
    }
}

/// The scheduled job carrying out the follow-ups waiting (every [`PERIOD`]): what this
/// process's runner could not do, and what other instances recorded.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CarryOutFollowUps {}

impl Job for CarryOutFollowUps {
    const TYPE: &'static str = "paths.follow_ups";

    fn summary(&self) -> Value {
        json!({ "job": Self::TYPE })
    }
}

#[cfg(test)]
pub(super) mod tests {

    use super::*;

    tokio::task_local! {
        /// A barrier the carry-outs of one test meet at, between reading what waits and taking
        /// the gate ([`between_read_and_gate`]).
        static MEET: Arc<tokio::sync::Barrier>;
    }

    /// Where an eviction carry-out has read what waits, outside the gate, and is about to take
    /// it: carry-outs run inside [`MEET`] wait there for one another, so each has read the same
    /// rows before either takes the gate, and whoever waits for one to get there ([`at_gate`]) is
    /// told. Nothing outside such a test waits.
    pub(super) async fn between_read_and_gate(gate: &crate::governance::Governance) {
        let waiting = AT_GATE
            .lock()
            .expect("not poisoned")
            .get(&gate.gate_id())
            .cloned();
        if let Some(waiting) = waiting {
            waiting.notify_one();
        }
        if let Ok(barrier) = MEET.try_with(Arc::clone) {
            barrier.wait().await;
        }
    }

    type Watchers<K> = std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashMap<K, Arc<tokio::sync::Notify>>>,
    >;

    /// Who waits to learn that an eviction carry-out is about to take the gate, by gate.
    static AT_GATE: Watchers<usize> = std::sync::LazyLock::new(Default::default);

    /// What tells of the next eviction carry-out of `ctx` that has read what waits and is about
    /// to take the gate: with nothing between, it waits for the gate when this task runs again.
    fn at_gate(ctx: &AppContext) -> Arc<tokio::sync::Notify> {
        let notify = Arc::new(tokio::sync::Notify::new());
        AT_GATE
            .lock()
            .expect("not poisoned")
            .insert(ctx.governance.gate_id(), Arc::clone(&notify));
        notify
    }

    /// How long, in real time, a test waits for something that is certain to come (a busy
    /// machine is slow, not wrong).
    const CERTAIN: Duration = Duration::from_secs(120);

    /// The clock of a test's runtime — the job system's timers: heartbeats, the lease as this
    /// process keeps it, the grace a stopped handler gets — standing still, moved by the test
    /// alone, so how fast the machine works decides nothing. (A paused runtime jumps to its next
    /// timer whenever it is idle, waiting for the database included, unless a blocking task runs:
    /// one is kept running.) Dropped, the clock goes on.
    struct StillClock(#[allow(dead_code)] std::sync::mpsc::Sender<()>);

    impl StillClock {
        fn stop() -> Self {
            let (running, ended) = std::sync::mpsc::channel::<()>();
            tokio::task::spawn_blocking(move || {
                let _ = ended.recv();
            });
            tokio::time::pause();
            Self(running)
        }

        /// Move the clock by `step`, then let everything else run for a moment of real time.
        async fn step(&self, step: Duration) {
            tokio::time::advance(step).await;
            tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(10)))
                .await
                .expect("a pause");
        }

        /// What `work` answers, the clock moved by `step` after `step` while it is waited for: no
        /// wait for the database is ever a wait on a clock that stands still (a pause before a
        /// second try would never end), and a wait that never ends fails the test.
        async fn through<T>(&self, step: Duration, work: impl Future<Output = T>) -> T {
            let began = std::time::Instant::now();
            tokio::pin!(work);
            loop {
                tokio::select! {
                    biased;
                    answer = &mut work => return answer,
                    () = self.step(step) => {}
                }
                assert!(began.elapsed() < CERTAIN, "it never came");
            }
        }
    }

    impl Drop for StillClock {
        fn drop(&mut self) {
            tokio::time::resume();
        }
    }

    /// The clock all but still: a hundredth of a second of real time is a tenth of a millisecond
    /// of the job system's, enough for a write tried again after a pause and nothing of a grace.
    const A_HAIR: Duration = Duration::from_micros(100);

    /// The job once it runs no more, the clock all but still ([`A_HAIR`]).
    async fn ended(ctx: &AppContext, job: Uuid, clock: &StillClock) -> corlith_jobs::JobInfo {
        clock
            .through(A_HAIR, async {
                loop {
                    let now = ctx
                        .jobs
                        .jobs()
                        .get(job)
                        .await
                        .expect("read")
                        .expect("the job");
                    if now.state != corlith_jobs::JobState::Running {
                        return now;
                    }
                    tokio::time::sleep(A_HAIR).await;
                }
            })
            .await
    }

    /// Twenty-fifth review R2: a follow-up recorded after the start's own carry-out read the
    /// table, and before this process's runner waits, wakes the runner when it starts; it is
    /// carried out without another wake, the minutely job or the next start.
    #[corlith_db::test]
    async fn a_follow_up_recorded_before_the_runner_starts_is_carried_out(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        // A runner of its own, so the application's runner (started already) is not the one
        // that carries it out.
        let wake = Wake::default();
        let store = ctx.paths.store().db().clone();
        let mut tx = store.begin_write().await.expect("transaction");
        record_evicted(
            &mut tx,
            json!({
                "entity_type": "content", "id": Uuid::now_v7().to_string(), "language": "",
                "path": "/kept", "evicted": ["/gone"],
            }),
        )
        .await
        .expect("recorded");
        tx.commit().await.expect("committed");
        wake.wake();
        drop(start(ctx, &wake).await);
        let carried_out = tokio::time::timeout(Duration::from_secs(10), async {
            while !waiting(&store, EVICT).await.expect("read").is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(
            carried_out.is_ok(),
            "R2: the wake for a follow-up recorded before the runner started was dropped"
        );
    }

    /// The last work of an entity transaction before its commit: it says that it was reached and
    /// waits to be let go.
    #[derive(Debug, Default)]
    struct Held {
        reached: tokio::sync::Notify,
        go: tokio::sync::Notify,
    }

    impl Held {
        async fn hold(&self) -> Result<()> {
            self.reached.notify_one();
            self.go.notified().await;
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl corlith_entity::BeforeCommit for Held {
        async fn run(&self, _: &mut Tx, _: &[corlith_entity::Written]) -> Result<()> {
            self.hold().await
        }

        async fn deleting(&self, _: &mut Tx, _: &[corlith_entity::Deleting]) -> Result<()> {
            self.hold().await
        }
    }

    /// A content change whose commit takes a while is in the audit log soon after it all the same:
    /// the runner is woken by the commit, not by the record that nobody else can read yet. (It was:
    /// a deletion's record then waited for the next change or the scheduled job.)
    #[corlith_db::test]
    async fn a_slow_commit_does_not_leave_its_record_behind(db: Db) {
        use corlith_entity::{EntityData, NewEntity, RevisionMeta};
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let store = ctx.paths.store().db().clone();
        carry_out(ctx).await.expect("nothing waits");
        let held = Arc::new(Held::default());
        let records = crate::revisions::ContentRecords {
            wake: ctx.paths.follow_ups().clone(),
        };
        let entities = corlith_entity::EntityService::with_storage(
            Arc::new(
                corlith_entity::DbEntityStorage::recorded(store.clone(), Arc::new(records))
                    .with_before_commit(Arc::clone(&held) as Arc<dyn corlith_entity::BeforeCommit>),
            ),
            Arc::clone(&ctx.hooks),
            ctx.subtypes.clone(),
        );
        let slowly =
            async |action: &str, work: std::pin::Pin<Box<dyn Future<Output = Uuid> + Send>>| {
                let work = tokio::spawn(work);
                held.reached.notified().await;
                // Long enough for a runner that was woken already to look and go back to sleep.
                tokio::time::sleep(Duration::from_secs(2)).await;
                held.go.notify_one();
                let id = work.await.expect("no panic");
                let carried = tokio::time::timeout(Duration::from_secs(20), async {
                    loop {
                        let query = crate::governance::AuditQuery {
                            action: Some(action.to_owned()),
                            limit: 100,
                            ..Default::default()
                        };
                        let log = crate::governance::audit_log(ctx, &query).await;
                        let entries = log.expect("the log").entries;
                        if entries.iter().any(|entry| entry.target == id.to_string()) {
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                });
                assert!(carried.await.is_ok(), "{action} was left behind");
                id
            };
        let name = |name: &str| Identifier::new(name).expect("a name");
        let new = NewEntity::new(
            name("content"),
            name("article"),
            EntityData::new("Slow").published(true),
        );
        let writer = entities.clone();
        let publish = async move {
            let made = writer.create(new, RevisionMeta::default()).await;
            made.expect("created").id
        };
        let id = slowly("content.publish", Box::pin(publish)).await;
        let delete = async move {
            entities.delete(id).await.expect("deleted");
            id
        };
        slowly("content.delete", Box::pin(delete)).await;
    }

    /// Record an eviction of `path` (as a write that pushed it out does), by `by`.
    async fn evicted(ctx: &AppContext, path: &str, by: Option<Uuid>) {
        let mut tx = ctx
            .paths
            .store()
            .db()
            .begin_write()
            .await
            .expect("transaction");
        record_evicted(
            &mut tx,
            json!({
                "entity_type": "content", "id": Uuid::now_v7().to_string(), "language": "",
                "path": "/kept", "evicted": [path], "by": by,
            }),
        )
        .await
        .expect("recorded");
        tx.commit().await.expect("committed");
    }

    /// The audit records of `path`'s eviction.
    async fn eviction_records(ctx: &AppContext, path: &str) -> Vec<crate::governance::AuditEntry> {
        crate::governance::audit_log(
            ctx,
            &crate::governance::AuditQuery {
                action: Some(super::super::ALIAS_EVICT.name().to_owned()),
                limit: 500,
                ..Default::default()
            },
        )
        .await
        .expect("audit")
        .entries
        .into_iter()
        .filter(|entry| entry.summary["evicted"] == json!([path]))
        .collect()
    }

    const PROBE: &str = "r4-authority-probe";

    /// Cache an entry that depends on authority; whether it is still there.
    async fn probe_cached(ctx: &AppContext, fill: bool) -> bool {
        let bin = ctx.pages.kernel_bin();
        if fill {
            bin.get_or_compute_json(PROBE, || async {
                Ok(corlith_cache::Computed::value(
                    1_u32,
                    vec![crate::pages::authority_tag()?],
                ))
            })
            .await
            .expect("cached");
        }
        bin.get(PROBE).await.expect("read").is_some()
    }

    /// Twenty-fifth review R4: carrying out an eviction (records under the gate held for records
    /// only) moves no decision epoch and forgets no cached authority decision; an authority
    /// change through the gate does both (so the test can tell).
    #[corlith_db::test]
    async fn an_eviction_moves_no_decision_epoch_and_flushes_no_authority_cache(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        // What the start or another change left is carried out first.
        carry_out(ctx).await.expect("carried out");
        assert!(probe_cached(ctx, true).await, "the probe is cached");
        let epoch = crate::plugins::decision_epoch(&ctx.db)
            .await
            .expect("epoch");
        evicted(ctx, "/r4-gone", None).await;
        carry_out(ctx).await.expect("carried out");
        assert_eq!(eviction_records(ctx, "/r4-gone").await.len(), 1);
        assert_eq!(
            crate::plugins::decision_epoch(&ctx.db)
                .await
                .expect("epoch"),
            epoch,
            "R4: an eviction's audit moved the decision epoch"
        );
        assert!(
            probe_cached(ctx, false).await,
            "R4: an eviction's audit forgot cached authority decisions"
        );
        // The control: a change through the gate itself does both.
        ctx.governance
            .lock()
            .await
            .expect("the gate")
            .release()
            .await
            .expect("released");
        assert_ne!(
            crate::plugins::decision_epoch(&ctx.db)
                .await
                .expect("epoch"),
            epoch
        );
        assert!(!probe_cached(ctx, false).await);
    }

    /// Twenty-fifth review R3: the eviction's record names the account that caused it (else
    /// the system) and keeps the eviction's time.
    #[corlith_db::test]
    async fn an_eviction_is_audited_as_the_account_that_caused_it(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let user = ctx
            .users
            .create(
                &corlith_auth::testing::authorized(),
                corlith_auth::NewUser::new(
                    "evicter",
                    "evicter@example.com",
                    "a long password here",
                ),
            )
            .await
            .expect("user");
        evicted(ctx, "/by-user", Some(user.id)).await;
        evicted(ctx, "/by-nobody", None).await;
        carry_out(ctx).await.expect("carried out");
        let by_user = eviction_records(ctx, "/by-user").await;
        assert_eq!(by_user.len(), 1);
        assert_eq!(by_user[0].actor_kind, "user");
        assert_eq!(by_user[0].actor_id, Some(user.id.to_string()));
        assert!(by_user[0].summary["at"].is_string(), "the eviction's time");
        let by_nobody = eviction_records(ctx, "/by-nobody").await;
        assert_eq!(by_nobody.len(), 1);
        assert_eq!(by_nobody[0].actor_kind, "system");
        // Twenty-sixth review S3: a plugin's, inside an account's operation, is the plugin's.
        let mut tx = ctx
            .paths
            .store()
            .db()
            .begin_write()
            .await
            .expect("transaction");
        record_evicted(
            &mut tx,
            json!({
                "entity_type": "content", "id": Uuid::now_v7().to_string(), "language": "",
                "path": "/kept", "evicted": ["/by-plugin"], "by": null, "by_plugin": "probe",
                "within": user.id,
            }),
        )
        .await
        .expect("recorded");
        tx.commit().await.expect("committed");
        carry_out(ctx).await.expect("carried out");
        let by_plugin = eviction_records(ctx, "/by-plugin").await;
        assert_eq!(by_plugin.len(), 1);
        assert_eq!(by_plugin[0].actor_kind, "plugin");
        assert_eq!(by_plugin[0].summary["within"], json!(user.id));
    }

    /// Two instances of the application on one database (each with its own gate mutex, so
    /// they meet only at the gate's row lock, or SQLite's write lock, in the database), with no
    /// runner of their own: what the tests store and carry out is theirs alone.
    async fn two_instances(db: Db) -> (crate::App, crate::App) {
        let one = alone(db.clone()).await;
        let two = alone(db).await;
        (one, two)
    }

    /// An application without its runner of follow-ups.
    async fn alone(db: Db) -> crate::App {
        crate::AppBuilder::testing(db)
            .without_follow_up_runner()
            .build()
            .await
            .expect("builds")
    }

    /// Statements of this database waiting for a lock another transaction holds, as the server
    /// sees them (none on SQLite, which has no server: a writer there waits in its own call).
    async fn lock_waiters(db: &Db) -> i64 {
        let sql = match db.dialect() {
            Dialect::Postgres => {
                "(SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock')"
            }
            Dialect::MySql => {
                "(SELECT count(*) FROM information_schema.innodb_trx AS t \
                 JOIN information_schema.processlist AS p ON p.id = t.trx_mysql_thread_id \
                 WHERE t.trx_state = 'LOCK WAIT' AND p.db = DATABASE())"
            }
            Dialect::Sqlite => return 0,
        };
        let (count,): (i64,) = db
            .fetch_one(
                &Query::select()
                    .expr(
                        frag(
                            db.dialect(),
                            sql,
                            std::iter::empty::<corlith_db::sea_query::Value>(),
                        )
                        .expect("sql"),
                    )
                    .to_owned(),
            )
            .await
            .expect("read");
        count
    }

    /// Missing test 4 of the twenty-fifth review (twenty-sixth review: the test that ran in one
    /// process was serialised by the process's own mutex): two instances carrying out the same
    /// rows at once audit each eviction once — the second reads them again under the gate. Both
    /// have read the rows outside the gate before either takes it (a barrier between the two:
    /// twenty-seventh review, tests), so a carry-out that trusted its outside read would audit
    /// them twice, every run.
    #[corlith_db::test]
    async fn two_instances_carrying_out_at_once_audit_each_eviction_once(db: Db) {
        let (one, two) = two_instances(db).await;
        for index in 0..3 {
            evicted(one.context(), &format!("/twice-{index}"), None).await;
        }
        let (first, second) = MEET
            .scope(Arc::new(tokio::sync::Barrier::new(2)), async {
                tokio::join!(carry_out(one.context()), carry_out(two.context()))
            })
            .await;
        first.expect("carried out");
        second.expect("carried out");
        for index in 0..3 {
            assert_eq!(
                eviction_records(one.context(), &format!("/twice-{index}"))
                    .await
                    .len(),
                1,
                "an eviction carried out by two instances was audited twice"
            );
        }
    }

    /// Twenty-fifth review R5, twenty-sixth review S2: a carry-out held back by the gate another
    /// instance holds gives up within its bound — on the database server, not by cancelling it
    /// half way — and leaves nothing behind: no statement still queued for the gate's row lock,
    /// no transaction open that would hold back the next change of authority (a revocation).
    /// What was waiting is kept, and carried out once the gate is free.
    #[corlith_db::test]
    async fn a_carry_out_held_back_by_another_instance_gives_up_and_holds_nothing(db: Db) {
        let (one, two) = two_instances(db.clone()).await;
        let ctx = one.context();
        evicted(ctx, "/held-back", None).await;
        let gate = two.context().governance.lock().await.expect("the gate");
        let started = std::time::Instant::now();
        let outcome = carry_out_within(ctx, Duration::from_millis(300)).await;
        assert!(
            outcome.is_err(),
            "R5: a held-back carry-out reported success"
        );
        // SQLite: one try for its write lock waits up to the busy timeout.
        assert!(
            started.elapsed() < corlith_db::SQLITE_BUSY_TIMEOUT + Duration::from_secs(5),
            "R5: a held-back carry-out waited past its bound"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            lock_waiters(&db).await,
            0,
            "S2: the given-up carry-out still waits for the gate's row lock on the server"
        );
        gate.release().await.expect("released");
        // The next change of authority, by either instance, is not held back.
        let next = tokio::time::timeout(Duration::from_secs(2), async {
            two.context()
                .governance
                .lock()
                .await
                .expect("the gate")
                .release()
                .await
                .expect("released");
        })
        .await;
        assert!(
            next.is_ok(),
            "S2: a change of authority waited behind the given-up carry-out"
        );
        let store = ctx.paths.store().db().clone();
        assert_eq!(waiting(&store, EVICT).await.expect("read").len(), 1, "kept");
        assert!(eviction_records(ctx, "/held-back").await.is_empty());
        carry_out(ctx).await.expect("carried out");
        carry_out(ctx).await.expect("nothing left");
        assert_eq!(eviction_records(ctx, "/held-back").await.len(), 1);
        assert!(waiting(&store, EVICT).await.expect("read").is_empty());
    }

    /// Twenty-sixth review S5, twenty-seventh review T5: the runner ends soon after its
    /// application is gone — when idle, and when parked waiting for this process's gate behind a
    /// change that itself waits, without bound, for another instance's gate. Before T5 the
    /// parked runner stayed until that change ended (here: never, while the other instance holds
    /// its gate).
    #[corlith_db::test]
    async fn the_runner_ends_soon_after_its_application_is_gone(db: Db) {
        let (one, two) = two_instances(db).await;
        let idle = spawn_runner(one.context(), &Wake::default(), CARRY_OUT_LIMIT);
        let wake = Wake::default();
        let parked = spawn_runner(one.context(), &wake, CARRY_OUT_LIMIT);
        let gate = two.context().governance.lock().await.expect("the gate");
        // A change of the first instance, waiting for the second's gate: it holds the first's
        // own gate mutex meanwhile (and the gate's handle, not the application).
        let governance = one.context().governance.clone();
        let waiting_change = tokio::spawn(async move {
            governance
                .lock()
                .await
                .expect("the gate")
                .release()
                .await
                .expect("released");
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            !waiting_change.is_finished(),
            "the change waits for the gate"
        );
        wake.wake();
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(one);
        let ended = tokio::time::timeout(
            // A second for each check, and a margin; a fixed bound, not one that grows with
            // the check's period.
            Duration::from_secs(1) + Duration::from_secs(4),
            async {
                idle.await.expect("the idle runner");
                parked.await.expect("the parked runner");
            },
        )
        .await;
        assert!(ended.is_ok(), "S5/T5: a runner outlived its application");
        gate.release().await.expect("released");
        waiting_change
            .await
            .expect("the change ends once the gate is free");
    }

    /// Store `count` evictions directly.
    async fn evicted_many(ctx: &AppContext, count: u64) {
        let mut tx = ctx
            .paths
            .store()
            .db()
            .begin_write()
            .await
            .expect("transaction");
        for index in 0..count {
            record_evicted(
                &mut tx,
                json!({
                    "entity_type": "content", "id": Uuid::now_v7().to_string(), "language": "",
                    "path": "/kept", "evicted": [format!("/many-{index}")],
                }),
            )
            .await
            .expect("recorded");
        }
        tx.commit().await.expect("committed");
    }

    /// How many `paths.alias.evict` records there are.
    async fn eviction_count(ctx: &AppContext) -> usize {
        crate::governance::audit_log(
            ctx,
            &crate::governance::AuditQuery {
                action: Some(super::super::ALIAS_EVICT.name().to_owned()),
                limit: 500,
                ..Default::default()
            },
        )
        .await
        .expect("audit")
        .entries
        .len()
    }

    /// Twenty-seventh review T5: a carry-out whose application goes (`hold` gives none) stops
    /// between two batches — the batch under way is carried out whole, the next is not begun,
    /// and what is left waits.
    #[corlith_db::test]
    async fn a_carry_out_stops_between_batches_once_let_go(db: Db) {
        let app = alone(db).await;
        let ctx = app.context();
        carry_out(ctx).await.expect("carried out");
        let before = eviction_count(ctx).await;
        evicted_many(ctx, BATCH + 5).await;
        let held = std::sync::atomic::AtomicUsize::new(0);
        let ended = carry_out_while(CARRY_OUT_LIMIT, || {
            // Given for the first batch of each kind (nothing waits to follow), then let go.
            (held.fetch_add(1, Ordering::SeqCst) < 2).then(|| ctx.clone())
        })
        .await
        .expect("carried out");
        assert_eq!(
            ended,
            Ended::Stopped,
            "U6: a carry-out let go said it was done"
        );
        let store = ctx.paths.store().db().clone();
        assert_eq!(
            eviction_count(ctx).await - before,
            usize::try_from(BATCH).expect("small"),
            "T5: a carry-out let go did not stop between batches"
        );
        assert_eq!(waiting(&store, EVICT).await.expect("read").len(), 5);
        carry_out(ctx).await.expect("the rest");
        assert!(waiting(&store, EVICT).await.expect("read").is_empty());
    }

    /// Twenty-seventh review T3: the scheduled job's carry-out, stopped by the job system while
    /// it waits inside a batch (here for the gate another instance holds), is not cut short
    /// there: the batch under way is carried out whole once the gate is free, and then it
    /// stops — nothing of the batch is lost, nothing more is begun. Before T3 the abort dropped
    /// the batch half way (no record written; on MySQL/MariaDB the session's lock wait left
    /// bounded on a pooled connection).
    #[corlith_db::test]
    async fn a_stopped_job_finishes_the_batch_under_way_and_begins_no_other(db: Db) {
        let (one, two) = two_instances(db.clone()).await;
        let ctx = one.context();
        carry_out(ctx).await.expect("carried out");
        let before = eviction_count(ctx).await;
        evicted_many(ctx, BATCH + 5).await;
        let gate = two.context().governance.lock().await.expect("the gate");
        let job = tokio::spawn(carry_out_detached(ctx.downgrade(), || false));
        // Time for the carry-out to read what waits and reach the gate inside its first batch
        // (were it not there yet, it would begin no batch and the test would fail, not pass).
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!job.is_finished(), "the carry-out waits for the gate");
        // The job system's abort.
        job.abort();
        assert!(job.await.is_err_and(|error| error.is_cancelled()));
        gate.release().await.expect("released");
        let store = ctx.paths.store().db().clone();
        let carried = tokio::time::timeout(Duration::from_secs(20), async {
            while waiting(&store, EVICT).await.expect("read").len() > 5 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(
            carried.is_ok(),
            "T3: the batch under way was dropped with the job"
        );
        // Long enough for a carry-out that did not stop to begin the next batch.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            eviction_count(ctx).await - before,
            usize::try_from(BATCH).expect("small")
        );
        assert_eq!(
            waiting(&store, EVICT).await.expect("read").len(),
            5,
            "T3: a stopped job began another batch"
        );
    }

    /// Twenty-eighth review U6 and missing test 5, through the job system: the scheduled job's
    /// handler, cancelled while its carry-out waits inside a batch (for this process's gate),
    /// finishes that batch, begins no other, and is recorded as cancelled — not as succeeded.
    /// Run inline in the handler (before twenty-seventh review T3), the carry-out would go on
    /// to the end within the cancel's grace; told nothing of the cancel, it would too; and a
    /// carry-out that stopped and said it was done is recorded as succeeded.
    #[corlith_db::test]
    async fn a_cancelled_carry_out_job_finishes_its_batch_and_is_recorded_as_cancelled(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .without_follow_up_runner()
            .jobs_workers(true)
            .worker_config(|config| {
                config.poll_interval = Duration::from_millis(50);
                config.heartbeat = Duration::from_millis(200);
                config.lease = Duration::from_secs(20);
                config.schedule_interval = None;
            })
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        carry_out(ctx).await.expect("carried out");
        let before = eviction_count(ctx).await;
        evicted_many(ctx, BATCH + 5).await;
        // The carry-out's first batch will wait for this process's gate (nothing is held in
        // the database, so the job system's own writes go on, on SQLite too).
        let gate = ctx.governance.hold_local().await;
        let reached = at_gate(ctx);
        let producer = ctx.paths.producer().expect("a producer");
        let job = ctx
            .jobs
            .jobs()
            .enqueue(
                crate::jobs::NewJob::new(producer, &CarryOutFollowUps::default()).expect("job"),
            )
            .await
            .expect("queued")
            .id;
        let stopped = stop_of(job);
        // The carry-out has read what waits and waits for the gate inside its first batch:
        // observed, not slept for (forty-seventh review AN17).
        tokio::time::timeout(CERTAIN, reached.notified())
            .await
            .expect("the job was claimed and its carry-out reached the gate");
        ctx.jobs.jobs().cancel(job).await.expect("cancel requested");
        // The heartbeats find the request and tell the handler to stop; the grace it then has
        // does not run while the batch is carried out, however slowly.
        let clock = StillClock::stop();
        clock
            .through(Duration::from_millis(50), stopped.notified())
            .await;
        drop(gate);
        let store = ctx.paths.store().db().clone();
        let finished = ended(ctx, job, &clock).await.state;
        drop(clock);
        assert_eq!(
            finished,
            corlith_jobs::JobState::Cancelled,
            "U6: a stopped carry-out job was not recorded as cancelled"
        );
        // Long enough for a carry-out that did not stop to begin the next batch.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            eviction_count(ctx).await - before,
            usize::try_from(BATCH).expect("small"),
            "T3: the batch under way was not carried out whole"
        );
        assert_eq!(
            waiting(&store, EVICT).await.expect("read").len(),
            5,
            "T3: a cancelled job began another batch"
        );
    }

    /// Twenty-ninth review V9: the scheduled job's handler stopped because its lease could not
    /// be renewed in time (the job system's expiry path, `stop_within`: here the renewal waits
    /// for a lock on the job's row past the lease) while its carry-out waits inside a batch
    /// finishes that batch, begins no other, and is recorded as failed and to be tried again —
    /// not as succeeded, not as cancelled, not dead after one attempt. The batch is let go when
    /// the handler is told to stop, observed rather than slept for (thirtieth review), and the
    /// job system's clock is moved by the test alone (forty-seventh review AN17): a batch of two
    /// hundred records had to be written within the stop's grace, a tenth of the lease, by the
    /// real clock, and on a busy machine was not — the job was then abandoned to its lease, as it
    /// must be, and the test waited for a job nobody would recover.
    #[corlith_db::test]
    async fn a_carry_out_job_whose_lease_runs_out_is_tried_again(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .without_follow_up_runner()
            .jobs_workers(true)
            .worker_config(|config| {
                config.poll_interval = Duration::from_millis(50);
                // The one renewal before the lease runs out (at fifteen seconds) is held up
                // below: the handler is stopped at four fifths of the lease (twenty-four
                // seconds, less than the carry-out's own limit for the gate) and given a tenth
                // of it (three seconds) to stop.
                config.lease = Duration::from_secs(30);
                config.heartbeat = Duration::from_secs(15);
                config.recovery_interval = Duration::from_secs(600);
                config.schedule_interval = None;
            })
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        carry_out(ctx).await.expect("carried out");
        let before = eviction_count(ctx).await;
        evicted_many(ctx, BATCH + 5).await;
        let gate = ctx.governance.hold_local().await;
        let reached = at_gate(ctx);
        let producer = ctx.paths.producer().expect("a producer");
        let job = ctx
            .jobs
            .jobs()
            .enqueue(
                crate::jobs::NewJob::new(producer, &CarryOutFollowUps::default()).expect("job"),
            )
            .await
            .expect("queued")
            .id;
        let stopped = stop_of(job);
        tokio::time::timeout(CERTAIN, reached.notified())
            .await
            .expect("the job was claimed and its carry-out reached the gate");
        // The job's row locked (on SQLite: every write waits), so its renewal waits.
        let mut row = ctx.db.begin_write().await.expect("transaction");
        row.execute(
            &Query::update()
                .table("jobs")
                .value("priority", Expr::col("priority"))
                .and_where(Expr::col("id").eq(job))
                .to_owned(),
        )
        .await
        .expect("locked");
        // Once the handler is told to stop (the renewal hung until four fifths of the lease were
        // gone), the batch under way is let finish.
        let clock = StillClock::stop();
        clock
            .through(Duration::from_millis(250), stopped.notified())
            .await;
        clock.through(A_HAIR, row.rollback()).await.expect("let go");
        drop(gate);
        let finished = ended(ctx, job, &clock).await;
        drop(clock);
        assert_eq!(
            finished.state,
            corlith_jobs::JobState::Pending,
            "V9: a carry-out stopped on its lease's expiry is not tried again: {finished:?}"
        );
        assert_eq!(finished.attempts, 1, "{finished:?}");
        assert!(
            finished
                .last_error
                .as_deref()
                .is_some_and(|error| error.contains("stopped before every follow-up")),
            "V9: {finished:?}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
        let store = ctx.paths.store().db().clone();
        assert_eq!(
            eviction_count(ctx).await - before,
            usize::try_from(BATCH).expect("small"),
            "the batch under way was not carried out whole"
        );
        assert_eq!(
            waiting(&store, EVICT).await.expect("read").len(),
            5,
            "a stopped job began another batch"
        );
    }

    /// Twenty-eighth review U4: a runner waiting for the gate keeps its place in the queue
    /// across its checks of whether the application is gone. Two changes take the gate in
    /// turn, each holding it longer than a check and queued again before the other lets go:
    /// a wait begun again at each check joins the back every time and never reaches the front.
    #[tokio::test(start_paused = true)]
    async fn a_runner_waiting_for_the_gate_keeps_its_place_in_the_queue() {
        let gate = Arc::new(tokio::sync::Mutex::new(()));
        // Longer than two checks, and never a whole number of them: no hand-over of the gate
        // falls on a check within the test's time.
        let hold = RUNNER_CHECK * 23 / 10;
        let first = Arc::clone(&gate).lock_owned().await;
        let one = Arc::clone(&gate);
        let two = Arc::clone(&gate);
        let changes = [
            tokio::spawn(async move {
                let mut held = first;
                loop {
                    tokio::time::sleep(hold).await;
                    drop(held);
                    held = Arc::clone(&one).lock_owned().await;
                }
            }),
            tokio::spawn(async move {
                loop {
                    let held = Arc::clone(&two).lock_owned().await;
                    tokio::time::sleep(hold).await;
                    drop(held);
                }
            }),
        ];
        tokio::task::yield_now().await;
        let waited = tokio::time::timeout(
            hold * 6,
            until_idle(
                || async {
                    drop(gate.lock().await);
                },
                || true,
            ),
        )
        .await;
        for change in changes {
            change.abort();
        }
        assert!(
            waited.is_ok_and(|idle| idle),
            "U4: the runner lost its place in the gate's queue and starved"
        );
    }

    /// What the next carry-out begun in this task does instead of carrying out
    /// ([`carry_out_detached`]): waits for `go`, then panics or fails.
    #[derive(Clone)]
    pub(super) struct Probe {
        go: Arc<tokio::sync::Notify>,
        panics: bool,
    }

    impl Probe {
        pub(super) async fn ended(self) -> Result<Ended> {
            self.go.notified().await;
            if self.panics {
                panic!("a probe panic");
            }
            Err(Error::internal("a probe failure"))
        }
    }

    tokio::task_local! {
        pub(super) static DETACHED_PROBE: Probe;
    }

    /// Who waits to learn that a carry-out job was told to stop, by job id.
    static STOPS: Watchers<Uuid> = std::sync::LazyLock::new(Default::default);

    /// Called by the carry-out job's handler: once the job system tells the job to stop, whoever
    /// waits for it ([`stop_of`]) is told.
    pub(in crate::paths) fn watch_stop(context: &corlith_jobs::JobContext) {
        let mut context = context.clone();
        tokio::spawn(async move {
            context.cancelled().await;
            let waiting = STOPS
                .lock()
                .expect("not poisoned")
                .get(&context.id())
                .cloned();
            if let Some(waiting) = waiting {
                waiting.notify_one();
            }
        });
    }

    /// What tells of job `id` being told to stop.
    fn stop_of(id: Uuid) -> Arc<tokio::sync::Notify> {
        Arc::clone(STOPS.lock().expect("not poisoned").entry(id).or_default())
    }

    /// Keeps the messages of the error events it sees.
    struct Errors(Arc<std::sync::Mutex<Vec<String>>>);

    struct Message(String);

    impl tracing::field::Visit for Message {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}");
            }
        }
    }

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Errors {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            if *event.metadata().level() == tracing::Level::ERROR {
                let mut message = Message(String::new());
                event.record(&mut message);
                self.0.lock().expect("not poisoned").push(message.0);
            }
        }
    }

    /// Run the scheduled job's carry-out ([`carry_out_detached`], the function the job's
    /// handler calls) with a probe that panics (`panics`) or fails once released, abort the
    /// job as the job system does, release the probe, and return the error events logged
    /// within a few seconds.
    async fn logged_after_the_job_is_gone(panics: bool) -> Vec<String> {
        use tracing_subscriber::layer::SubscriberExt;
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let _subscriber = tracing::subscriber::set_default(
            tracing_subscriber::registry().with(Errors(Arc::clone(&seen))),
        );
        let go = Arc::new(tokio::sync::Notify::new());
        let probe = Probe {
            go: Arc::clone(&go),
            panics,
        };
        let job = tokio::spawn(DETACHED_PROBE.scope(
            probe,
            carry_out_detached(crate::context::WeakContext::gone(), || false),
        ));
        tokio::task::yield_now().await;
        job.abort();
        assert!(job.await.is_err_and(|error| error.is_cancelled()));
        go.notify_one();
        for _ in 0..100 {
            if !seen.lock().expect("not poisoned").is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Long enough for a second message, were one logged twice.
        tokio::time::sleep(Duration::from_millis(100)).await;
        seen.lock().expect("not poisoned").clone()
    }

    /// Twenty-eighth review U6, twenty-ninth review V9: the scheduled job's carry-out
    /// ([`carry_out_detached`] itself, not only the helper it uses) runs under the watcher: a
    /// panic after its job was aborted is logged, once. Spawned without the watcher, the panic
    /// reaches no log.
    #[tokio::test]
    async fn a_detached_carry_outs_panic_is_logged_after_its_job_is_gone() {
        let logged = logged_after_the_job_is_gone(true).await;
        assert_eq!(
            logged.iter().filter(|m| m.contains("panicked")).count(),
            1,
            "U6/V9: the panic of a carry-out whose job was aborted is logged once: {logged:?}"
        );
        assert_eq!(logged.len(), 1, "{logged:?}");
    }

    /// Twenty-ninth review V9: an error a carry-out ends with after its job was aborted is
    /// logged too: nobody else is left to see it.
    #[tokio::test]
    async fn a_detached_carry_outs_error_is_logged_after_its_job_is_gone() {
        let logged = logged_after_the_job_is_gone(false).await;
        assert!(
            logged
                .iter()
                .any(|m| m.contains("failed after its job was gone")),
            "V9: the error of a carry-out whose job was aborted reached no log: {logged:?}"
        );
    }

    /// Record something under `lock`, so its change hooks run.
    async fn probe_record(lock: &crate::governance::GovernanceLock) {
        lock.record(
            &Actor::system(),
            crate::governance::actions::SITE_KEY_RESET,
            Target::config("probe"),
            json!({}),
        )
        .await
        .expect("recorded");
    }

    /// Twenty-seventh review T2: a change hook that waits for a row lock another connection
    /// holds fails the change within the hooks' bound — on the database server, so no statement
    /// is left waiting and the rollback is not held behind it — and the gate is free at once.
    /// Before T2 a timer cancelled the hook mid-statement after ten seconds, and the rollback
    /// that followed waited for the cancelled statement: for as long as the other connection
    /// held its lock. SQLite has one writer: the gate already holds it, so no hook waits there.
    #[corlith_db::test]
    async fn a_change_hook_held_back_by_a_lock_fails_the_change_and_leaves_nothing(db: Db) {
        let app = alone(db.clone()).await;
        let ctx = app.context();
        // A row of its own, which nothing else in the application reads or writes.
        corlith_db::testing::execute_raw(
            &db,
            "CREATE TABLE t2_probe (id INTEGER PRIMARY KEY, v INTEGER NOT NULL)",
        )
        .await
        .expect("created");
        corlith_db::testing::execute_raw(&db, "INSERT INTO t2_probe (id, v) VALUES (1, 0)")
            .await
            .expect("inserted");
        let touch = Query::update()
            .table("t2_probe")
            .value("v", 1)
            .and_where(Expr::col("id").eq(1))
            .to_owned();
        let armed = Arc::new(AtomicBool::new(false));
        let hook_armed = Arc::clone(&armed);
        let hook_touch = touch.clone();
        // Only for this test's own change (by its action), never for another change of the
        // application's.
        ctx.governance
            .on_change(Arc::new(move |db: Db, actions: Vec<String>| {
                let armed = hook_armed.load(Ordering::SeqCst)
                    && actions
                        .iter()
                        .any(|action| action == crate::governance::actions::SITE_KEY_RESET.name());
                let touch = hook_touch.clone();
                Box::pin(async move {
                    if armed {
                        db.execute(&touch).await?;
                    }
                    Ok(())
                })
            }));
        if db.dialect() == Dialect::Sqlite {
            armed.store(true, Ordering::SeqCst);
            let lock = ctx.governance.lock().await.expect("the gate");
            probe_record(&lock).await;
            lock.release()
                .await
                .expect("a hook on SQLite waits for nothing");
            return;
        }
        let mut holder = db.begin().await.expect("transaction");
        holder.execute(&touch).await.expect("row locked");
        armed.store(true, Ordering::SeqCst);
        let started = std::time::Instant::now();
        let lock = ctx.governance.lock().await.expect("the gate");
        probe_record(&lock).await;
        let released =
            tokio::time::timeout(crate::governance::CHANGE_HOOK_LIMIT * 2, lock.release()).await;
        let elapsed = started.elapsed();
        armed.store(false, Ordering::SeqCst);
        let waiters = lock_waiters(&db).await;
        holder.rollback().await.expect("released");
        let Ok(released) = released else {
            panic!("T2: the change waited behind its hook past the hooks' bound");
        };
        assert!(released.is_err(), "T2: the change committed past its hook");
        assert!(
            elapsed < crate::governance::CHANGE_HOOK_LIMIT + Duration::from_secs(5),
            "T2: {elapsed:?}"
        );
        assert_eq!(
            waiters, 0,
            "T2: the hook's statement still waits on the server"
        );
        // The gate is free, and the next change through it is not bounded.
        let next = tokio::time::timeout(Duration::from_secs(5), async {
            let lock = ctx.governance.lock().await.expect("the gate");
            probe_record(&lock).await;
            lock.release().await.expect("released");
        })
        .await;
        assert!(next.is_ok(), "T2: the gate stayed held");
    }

    /// Twenty-fifth review R3: a follow-up waiting longer than [`STUCK_AFTER`] is listed; a
    /// fresh one is not.
    #[corlith_db::test]
    async fn a_follow_up_waiting_too_long_is_listed_as_stuck(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let store = app.context().paths.store().db().clone();
        // No runner of the application carries out what this test stores: it only lists.
        drop(app);
        tokio::time::sleep(RUNNER_CHECK * 2).await;
        assert!(stuck(&store).await.expect("read").is_empty());
        let old = Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
        let insert_old = |at: Timestamp| {
            Query::insert()
                .into_table(FOLLOW_UPS)
                .columns(["id", "kind", "summary", "created_at"])
                .values([
                    Uuid::now_v7().into(),
                    EVICT.into(),
                    json!({ "evicted": ["/old"] }).into(),
                    at.into(),
                ])
                .expect("values")
                .to_owned()
        };
        store.execute(&insert_old(old)).await.expect("inserted");
        store
            .execute(
                &insert(store.dialect(), EVICT, json!({ "evicted": ["/fresh"] })).expect("insert"),
            )
            .await
            .expect("inserted");
        let listed = stuck(&store).await.expect("read");
        assert_eq!(
            listed.listed,
            vec![StuckFollowUp {
                kind: EVICT.to_owned(),
                recorded_at: old,
            }]
        );
        assert!(!listed.more);
        assert_eq!(listed.count(), "1");
        // Twenty-sixth review S6: more than are listed is reported as "at least".
        for _ in 0..BATCH {
            store.execute(&insert_old(old)).await.expect("inserted");
        }
        let listed = stuck(&store).await.expect("read");
        assert_eq!(listed.listed.len() as u64, BATCH);
        assert!(
            listed.more,
            "S6: a capped listing was reported as the total"
        );
        assert_eq!(listed.count(), format!("at least {BATCH}"));
    }
}

#[cfg(test)]
mod classification {
    use super::*;

    /// The actions whose change leaves what a visitor who is not signed in may view as it was,
    /// or is followed by the save of the items it writes.
    const UNSEEN: &[&str] = &[
        "user.create",
        "user.update",
        "user.status",
        "user.password",
        "user.delete",
        "user.role.lend",
        "user.role.end",
        "user.verify_email",
        "user.password_reset",
        "user.verification_link",
        "user.reset_link",
        "user.address_link",
        "user.address",
        "user.sessions.end",
        "user.sign_in_link",
        "user.sign_in_link.used",
        "user.self_service_summary",
        "user.sign_up",
        "user.sign_ups_pruned",
        "user.resend_verification",
        "user.card",
        "user.two_step.begin",
        "user.two_step.enrol",
        "user.two_step.cancel",
        "user.two_step.recovery_codes",
        "user.two_step.remove",
        "user.two_step.reset",
        "user.two_step.recovery_code_used",
        "user.two_step.enrolment_code",
        "user.two_step.failed",
        "api.token.create",
        "api.token.revoke",
        "agent.create",
        "agent.budgets",
        "agent.pause",
        "agent.resume",
        "agent.delete",
        "agent.pause_all",
        "agent.resume_all",
        "agent.budget.exhausted",
        "approval.ask",
        "approval.approve",
        "approval.refuse",
        "approval.outcome",
        "approval.end",
        "approval.enable",
        "approval.disable",
        "site_assistant.run",
        "site_assistant.outcome",
        "audit.undo",
        "site.key_reset",
        "site.setup",
        "site.file_uses.mark",
        "maintenance.set",
        "deploy.run",
        "deploy.step",
        "config.translation.update",
        "interface.overrides.update",
        "card.settings.update",
        "editorial.settings.update",
        "search.settings.update",
        "search.rebuild",
        "text.format.update",
        "text.format.install",
        "theme.activate",
        "theme.settings.update",
        "theme.placements.update",
        "theme.placements.translation.update",
        "listing.update",
        "listing.delete",
        "content.stage.move",
        "content.schedule.set",
        "content.preview_link",
        "content.schedule.cancel",
        "content.schedule.run",
        "content.schedule.skip",
        "content.delete",
        "content.revisions.trim",
        "content.publish",
        "content.unpublish",
        "content.heads",
        "content.key_release",
        "content.import",
        "content.export",
        "preview.promote",
        "preview.adopt",
        "import.run",
        "import.rollback",
        "content.record_invalid",
        "job.retry",
        "job.cancel",
        "job.purge",
        "job.run_due",
        "job.queue.pause",
        "job.queue.resume",
        "cache.clear",
        "cache.invalidate",
        "cache.warm",
        "state.set",
        "state.delete",
        "mail.suppress",
        "mail.unsuppress",
        "mail.test",
        "mail.sender.add",
        "mail.sender.confirm",
        "mail.sender.remove",
        "design.site.update",
        "media.films.update",
        "media.renditions.update",
        "media.upload",
        "media.renditions.flush",
        "media.renditions.build",
        "audit.failure_detail",
        "media.delete",
        "personal.export",
        "personal.erase",
        "backup.create",
        "backup.start",
        "backup.sanitise",
        "backup.restore",
        "media.purge",
        "paths.alias.update",
        "paths.alias.delete",
        "paths.alias.regenerate",
        "paths.alias.follow",
        "paths.alias.evict",
        "paths.pattern.update",
        "paths.settings.update",
        "redirect.create",
        "redirect.update",
        "redirect.delete",
        "redirect.prune",
        "menu.create",
        "menu.update",
        "menu.delete",
        "menu.install",
        "menu.translation.update",
        "config.translation.unclassified",
    ];

    /// Twenty-third review P6 (rest): a new audit action says whether an address may name a title
    /// no longer public after it, by a prefix in [`VISIBILITY_CHANGES`] or a line above.
    #[test]
    fn every_audit_action_is_classified() {
        let all: Vec<&str> = crate::governance::actions::ALL
            .iter()
            .map(|action| action.name())
            .collect();
        for action in &all {
            assert_ne!(
                changes_visibility(&[(*action).to_owned()]),
                UNSEEN.contains(action),
                "`{action}`: does it change what a visitor may view? Put it under one of the \
                 prefixes, or in the list of those that do not, not both"
            );
        }
        for listed in UNSEEN {
            assert!(all.contains(listed), "`{listed}` is no action");
        }
    }
}
