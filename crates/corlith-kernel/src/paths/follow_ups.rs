//! What follows an address write or a change through the authority gate: recorded in that
//! write's own transaction, carried out after it (twenty-fourth review Q1, Q2).
//!
//! * **Recorded, never refused.** The record is one plain insert into `path_follow_ups` with a
//!   fresh key: no quota, no shared row, no unique key another transaction could hold. So a
//!   change that reduces authority — a role's permission removed, a plugin revoked, the start's
//!   revocation of forbidden grants — is never refused or held back by what follows it, and
//!   what follows is never lost to a crash after the commit (twenty-third review P6).
//! * **Carried out after the commit** by this process's runner ([`start`]: woken by each
//!   record, it first waits until the gate is free, so the change that woke it has committed),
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

use std::sync::Arc;
use std::time::Duration;

use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, InsertStatement, Order, Query, SelectStatement};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Timestamp, Tx};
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

/// Wakes this process's runner ([`start`]); cheap to clone.
#[derive(Debug, Clone, Default)]
pub(crate) struct Wake(Arc<tokio::sync::Notify>);

impl Wake {
    /// Something was recorded: the runner carries it out once the gate is free.
    pub(crate) fn wake(&self) {
        self.0.notify_one();
    }
}

fn insert(kind: &str, summary: Value) -> Result<InsertStatement> {
    Ok(Query::insert()
        .into_table(FOLLOW_UPS)
        .columns(["id", "kind", "summary", "created_at"])
        .values([
            Uuid::now_v7().into(),
            kind.into(),
            summary.into(),
            Timestamp::now().into(),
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
            db.execute(&insert(FOLLOW, json!({ "actions": actions }))?)
                .await?;
            wake.wake();
            Ok(())
        })
    }));
}

/// Record in `tx` (an address write that pushed old addresses out of an item's history) the
/// audit record to follow; `summary` is its summary (`entity_type`, `id`, `language`, `path`,
/// `evicted`).
pub(crate) async fn record_evicted(tx: &mut Tx, summary: Value) -> Result<()> {
    tx.execute(&insert(EVICT, summary)?).await.map(drop)
}

/// Carry out every follow-up waiting (each kind even if the other fails; the first failure is
/// returned, and what failed waits for the next try; what has waited longer than
/// [`STUCK_AFTER`] is then reported).
pub(crate) async fn carry_out(ctx: &AppContext) -> Result<()> {
    let follows = carry_out_follows(ctx).await;
    let evictions = carry_out_evictions(ctx).await;
    let outcome = follows.and(evictions);
    if outcome.is_err() {
        report_stuck(ctx.paths.store().db()).await;
    }
    outcome
}

/// How long one carry-out by the start or the runner may wait (for the gate held by another
/// instance, for the job queue's producer row, for a busy database) before it gives up, reports
/// what is stuck and leaves the rest to the next try (twenty-fifth review R5).
pub(crate) const CARRY_OUT_LIMIT: Duration = Duration::from_secs(30);

/// [`carry_out`], given up after `limit`: an error, logged loudly by the caller, and what is
/// waiting stays (nothing done is lost: each batch commits or rolls back whole).
pub(crate) async fn carry_out_within(ctx: &AppContext, limit: Duration) -> Result<()> {
    match tokio::time::timeout(limit, carry_out(ctx)).await {
        Ok(outcome) => outcome,
        Err(_) => {
            report_stuck(ctx.paths.store().db()).await;
            Err(Error::internal(format!(
                "carrying out what follows address writes and authority changes waited more than {} s (the authority gate or the job queue held elsewhere?)",
                limit.as_secs_f32()
            )))
        }
    }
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
    /// When it was recorded: for `evict`, when the addresses were pushed out.
    pub recorded_at: Timestamp,
}

/// Every follow-up waiting longer than [`STUCK_AFTER`] (oldest first, at most [`BATCH`]).
pub async fn stuck(db: &Db) -> Result<Vec<StuckFollowUp>> {
    let before = Timestamp::saturating(
        chrono::Utc::now()
            - chrono::TimeDelta::from_std(STUCK_AFTER).unwrap_or(chrono::TimeDelta::zero()),
    );
    let rows: Vec<(String, Timestamp)> = db
        .fetch_all(
            &Query::select()
                .columns(["kind", "created_at"])
                .from(FOLLOW_UPS)
                .and_where(Expr::col("created_at").lt(before))
                .order_by("created_at", Order::Asc)
                .order_by("id", Order::Asc)
                .limit(BATCH)
                .to_owned(),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|(kind, recorded_at)| StuckFollowUp { kind, recorded_at })
        .collect())
}

/// Log, after a failed try, the follow-ups waiting longer than [`STUCK_AFTER`] as an error
/// naming how many and since when, so a carry-out that keeps failing is seen rather than
/// silent.
async fn report_stuck(db: &Db) {
    match stuck(db).await {
        Ok(stuck) if !stuck.is_empty() => {
            let since = stuck
                .first()
                .map(|oldest| oldest.recorded_at.to_text())
                .unwrap_or_default();
            tracing::error!(
                count = stuck.len(),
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

/// `follow`: the term sets naming their parents queued, and the records removed, in one
/// transaction (two instances doing it at once queue one job per set: the jobs' unique keys).
async fn carry_out_follows(ctx: &AppContext) -> Result<()> {
    let db = ctx.paths.store().db();
    loop {
        if waiting(db, FOLLOW).await?.is_empty() {
            return Ok(());
        }
        // Read before the transaction (no read through the pool while it is held).
        let sets = super::generated::sets_naming_parents(ctx).await?;
        let mut tx = db.begin_write().await?;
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
            tx.rollback().await?;
            return Ok(());
        }
        let full = ids.len() as u64 == BATCH;
        if let Err(error) = super::generated::follow_sets(ctx, &sets, &mut tx).await {
            // Released now, not when the connection is next used (SQLite has one writer).
            tx.rollback().await?;
            return Err(error);
        }
        tx.execute(&remove(ids.into_iter().map(|(id,)| id).collect()))
            .await?;
        tx.commit().await?;
        ctx.jobs.jobs().wake();
        if !full {
            return Ok(());
        }
    }
}

/// The actor of an eviction's audit record: the account whose write pushed the addresses out
/// (`by` in the summary, recorded with the write), else the system (a job, a start, the site).
fn eviction_actor(summary: &Value) -> Actor {
    summary["by"]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .map_or_else(Actor::system, |id| {
            Actor::unattended(id).via(crate::governance::Source::System)
        })
}

/// `evict`: the audit records written, and the follow-ups removed, under the gate held for
/// records only. Each record names the account whose write caused it and carries `at`, when
/// the addresses were pushed out: the time of the event. Its place in the chain (`seq`) is when
/// it was carried out, so a later write that took a freed path can precede it there.
async fn carry_out_evictions(ctx: &AppContext) -> Result<()> {
    loop {
        // Nothing waiting: the gate is not taken at all.
        if waiting(ctx.paths.store().db(), EVICT).await?.is_empty() {
            return Ok(());
        }
        let lock = ctx.governance.lock_for_records().await?;
        // Read again under the gate: another instance may have carried them out meanwhile.
        let rows: Vec<Waiting> = lock.fetch_all(&waiting_query(EVICT)).await?;
        if rows.is_empty() {
            return Ok(());
        }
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
        lock.remove_follow_ups(ids).await?;
        lock.release().await?;
        if !full {
            return Ok(());
        }
    }
}

/// How often the runner tries again after a failure (with a doubling pause), before leaving
/// what is waiting to the next wake, the next start or the scheduled job.
const RUNNER_ATTEMPTS: u32 = 5;
/// The runner's first pause after a failure.
const RUNNER_PAUSE: Duration = Duration::from_millis(200);

/// Start this process's runner, once the start has carried out what was recorded before it:
/// woken by each follow-up recorded from now on, it waits until the gate is free (the change
/// that recorded it has committed) and carries out what is waiting, trying again a few times
/// after a failure (a busy database). A wake stored before it started is kept, not dropped: it
/// may be for a follow-up recorded after the start's carry-out read the table (twenty-fifth
/// review R2), and a spurious one costs a read. It holds the application only while it works —
/// never while it waits or pauses — and ends once the application is gone.
pub(crate) async fn start(ctx: &AppContext, wake: &Wake) {
    let notify = Arc::clone(&wake.0);
    let weak = ctx.downgrade();
    tokio::spawn(async move {
        loop {
            // Woken, or every period to see whether the application is gone (then it ends
            // rather than staying parked).
            if tokio::time::timeout(PERIOD, notify.notified())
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
                let Some(governance) = weak.upgrade().map(|ctx| ctx.governance.clone()) else {
                    return;
                };
                governance.idle().await;
                drop(governance);
                let Some(ctx) = weak.upgrade() else {
                    return;
                };
                let outcome = carry_out_within(&ctx, CARRY_OUT_LIMIT).await;
                drop(ctx);
                match outcome {
                    Ok(()) => break,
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
    });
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
mod tests {
    use super::*;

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
        start(ctx, &wake).await;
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
                action: Some(super::super::ALIAS_EVICT.to_owned()),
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
    }

    /// Missing test 4 of the twenty-fifth review, within one process: two carry-outs of the
    /// same rows at once audit each eviction once (the second reads again under the gate).
    #[corlith_db::test]
    async fn two_carry_outs_at_once_audit_each_eviction_once(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        evicted(ctx, "/twice", None).await;
        let (first, second) = tokio::join!(carry_out(ctx), carry_out(ctx));
        first.expect("carried out");
        second.expect("carried out");
        assert_eq!(eviction_records(ctx, "/twice").await.len(), 1);
    }

    /// Twenty-fifth review R5 and missing test 5: a carry-out that cannot take the gate (held
    /// elsewhere) gives up within its limit instead of waiting without end; what was waiting is
    /// kept, and carried out once when the gate is free.
    #[corlith_db::test]
    async fn a_carry_out_held_back_gives_up_in_time_and_loses_nothing(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        evicted(ctx, "/held-back", None).await;
        let gate = ctx.governance.lock().await.expect("the gate");
        let started = std::time::Instant::now();
        let outcome = carry_out_within(ctx, Duration::from_millis(300)).await;
        assert!(
            outcome.is_err(),
            "R5: a held-back carry-out reported success"
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "R5: a held-back carry-out waited past its limit"
        );
        drop(gate);
        let store = ctx.paths.store().db().clone();
        assert_eq!(waiting(&store, EVICT).await.expect("read").len(), 1, "kept");
        assert!(eviction_records(ctx, "/held-back").await.is_empty());
        carry_out_within(ctx, CARRY_OUT_LIMIT)
            .await
            .expect("carried out");
        carry_out_within(ctx, CARRY_OUT_LIMIT)
            .await
            .expect("nothing left");
        assert_eq!(eviction_records(ctx, "/held-back").await.len(), 1);
        assert!(waiting(&store, EVICT).await.expect("read").is_empty());
    }

    /// Twenty-fifth review R3: a follow-up waiting longer than [`STUCK_AFTER`] is listed; a
    /// fresh one is not.
    #[corlith_db::test]
    async fn a_follow_up_waiting_too_long_is_listed_as_stuck(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let store = ctx.paths.store().db().clone();
        assert!(stuck(&store).await.expect("read").is_empty());
        let old = Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
        store
            .execute(
                &Query::insert()
                    .into_table(FOLLOW_UPS)
                    .columns(["id", "kind", "summary", "created_at"])
                    .values([
                        Uuid::now_v7().into(),
                        EVICT.into(),
                        json!({ "evicted": ["/old"] }).into(),
                        old.into(),
                    ])
                    .expect("values")
                    .to_owned(),
            )
            .await
            .expect("inserted");
        evicted(ctx, "/fresh", None).await;
        let listed = stuck(&store).await.expect("read");
        assert_eq!(
            listed,
            vec![StuckFollowUp {
                kind: EVICT.to_owned(),
                recorded_at: old,
            }]
        );
    }
}
