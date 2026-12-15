//! Scheduled publishing: publish-at and unpublish-at per item (see the module documentation).
//!
//! A schedule row is `pending` until its time; the `editorial.publish_due` job (every minute,
//! exactly one instance fires each tick) runs the due ones: each is **claimed** with a
//! compare-and-swap (`pending` → `running` with a lease, or a `running` one whose lease ran
//! out after a crash), then performed, then finished (`done`, `skipped` or `failed`, with its
//! outcome). A row is never performed twice by two runs; and performing is idempotent anyway
//! (an item already in the wanted state is not saved again).
//!
//! **Authority at execution time.** The change is made by the scheduling account as it is
//! *then*: the account is resolved afresh (a blocked or deleted one resolves to nobody), must
//! still hold [`PUBLISHING_SCHEDULE`], and the save goes through `EntityAccess::update` with
//! that principal, so an account that may no longer edit the item changes nothing. Whatever
//! happens is audited (`content.schedule.run`, `content.schedule.skip`), as are setting and
//! cancelling a schedule (`content.schedule.set`, `content.schedule.cancel`).
//!
//! **What a publish schedule publishes** (twelfth review C6). A publish schedule is a decision
//! about the item as its scheduler saw it: it records the item's revision when it is set
//! (`base_revision`), and when it is due it publishes the item only if
//!
//! * every revision saved since then was saved by the scheduling account itself (their own
//!   later edits are theirs to publish), and
//! * the item was not unpublished since (a takedown, by anyone, stands).
//!
//! Otherwise it is skipped ("changed since it was scheduled") and audited; to publish the
//! current version, someone sets (or re-saves) the schedule again, which binds it to the
//! revision they now see. This also makes a run idempotent after a crash or an expired claim:
//! a second run after the first published sees either the published item (nothing to do) or
//! the unpublish since (skipped), never re-publishes over a takedown. An unpublish schedule
//! unpublishes whatever the item holds (taking it offline needs no review of its content).
//!
//! **A manual unpublish cancels pending publishes.** When an item goes from published to
//! unpublished by any save other than a schedule's own run (the content form, the web API, a
//! revert, a plugin), its pending (and running) publish schedules are cancelled and the
//! cancellation is audited (`content.schedule.cancel`, as the account that unpublished it).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, TimeDelta, Utc};
use corlith_auth::Principal;
use corlith_core::{Error, MachineName, Result};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{PUBLISHING_SCHEDULE, SCHEDULES, db_now};
use crate::access::{EntityEdit, Operation};
use crate::context::AppContext;
use crate::governance::{Actor, Governance, Source, Target as AuditTarget};
use corlith_core::{HookBus, handler_fn};
use corlith_db::Db;
use corlith_entity::{Entity, EntityHook, EntityService};

/// Audit actions.
pub const SCHEDULE_SET: &str = "content.schedule.set";
pub const SCHEDULE_CANCEL: &str = "content.schedule.cancel";
pub const SCHEDULE_RUN: &str = "content.schedule.run";
pub const SCHEDULE_SKIP: &str = "content.schedule.skip";

/// How long a claimed schedule is held before another run may take it over (a crash).
pub const CLAIM_SECS: i64 = 300;
/// The furthest ahead a schedule may be set.
pub const MAX_AHEAD_DAYS: i64 = 3660;
/// Schedules one run performs at most (the rest wait for the next minute).
pub const BATCH: u64 = 50;
/// Pending schedules the admin list reads at most.
pub const LIST_LIMIT: u64 = 500;

/// What a schedule does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Publish,
    Unpublish,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Publish => "publish",
            Self::Unpublish => "unpublish",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "publish" => Some(Self::Publish),
            "unpublish" => Some(Self::Unpublish),
            _ => None,
        }
    }

    /// The published state it leads to.
    fn published(self) -> bool {
        self == Self::Publish
    }
}

/// One schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Scheduled {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub entity_type: String,
    pub action: Action,
    /// When it is due (UTC).
    pub run_at: DateTime<Utc>,
    pub scheduled_by: Uuid,
    /// The item's revision when it was set: what the scheduler decided about.
    pub base_revision: Option<Uuid>,
    /// `pending`, `running`, `done`, `skipped`, `failed` or `cancelled`.
    pub state: String,
    pub outcome: Option<String>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

type Row = (
    Uuid,
    Uuid,
    String,
    String,
    Timestamp,
    Uuid,
    String,
    Option<String>,
    Timestamp,
    Option<Timestamp>,
    Option<Uuid>,
);

const COLUMNS: [&str; 11] = [
    "id",
    "entity_id",
    "entity_type",
    "action",
    "run_at",
    "scheduled_by",
    "state",
    "outcome",
    "created_at",
    "finished_at",
    "base_revision",
];

fn from_row(row: Row) -> Option<Scheduled> {
    let (
        id,
        entity_id,
        entity_type,
        action,
        run_at,
        scheduled_by,
        state,
        outcome,
        created_at,
        finished_at,
        base_revision,
    ) = row;
    Some(Scheduled {
        id,
        entity_id,
        entity_type,
        action: Action::parse(&action)?,
        run_at: run_at.as_datetime(),
        scheduled_by,
        base_revision,
        state,
        outcome,
        created_at: created_at.as_datetime(),
        finished_at: finished_at.map(|at| at.as_datetime()),
    })
}

/// An audit record about item `item` as `actor`, under the authority gate's lock.
async fn record(
    ctx: &AppContext,
    actor: &Actor,
    action: &str,
    item: Uuid,
    summary: serde_json::Value,
) -> Result<()> {
    record_with(&ctx.governance, actor, action, item, summary).await
}

async fn record_with(
    governance: &Governance,
    actor: &Actor,
    action: &str,
    item: Uuid,
    summary: serde_json::Value,
) -> Result<()> {
    let lock = governance.lock().await?;
    lock.record(
        actor,
        action,
        AuditTarget::of("content", item.hyphenated().to_string()),
        summary,
    )
    .await?;
    lock.release().await
}

/// Set (`Some`) or cancel (`None`) the `action` schedule of item `id` as `principal`, who
/// needs [`PUBLISHING_SCHEDULE`] and edit access to the item. A time must be in the future
/// (by the database's clock) and at most [`MAX_AHEAD_DAYS`] ahead; setting one replaces the
/// item's pending schedule of that action. Audited as `actor`.
pub async fn set(
    ctx: &AppContext,
    principal: &Principal,
    actor: &Actor,
    entity_type: &MachineName,
    id: Uuid,
    action: Action,
    run_at: Option<DateTime<Utc>>,
) -> Result<Option<Scheduled>> {
    if !principal.can(PUBLISHING_SCHEDULE) {
        return Err(Error::access_denied("you may not schedule publishing"));
    }
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    let stored = ctx
        .entity_access
        .load(principal, id, Operation::Update)
        .await?;
    if &stored.entity_type != entity_type {
        return Err(Error::not_found("page"));
    }
    let now = db_now(&ctx.db).await?;
    let field = format!("{}_at", action.as_str());
    if let Some(at) = run_at {
        if at <= now {
            return Err(Error::invalid(field, "must be in the future"));
        }
        if at > now + TimeDelta::days(MAX_AHEAD_DAYS) {
            return Err(Error::invalid(field, "must be within ten years"));
        }
    }
    let now_stamp = Timestamp::saturating(now);
    let mut tx = ctx.db.begin_write().await?;
    tx.execute(
        &Query::update()
            .table(SCHEDULES)
            .value("state", "cancelled")
            .value("finished_at", now_stamp)
            .and_where(Expr::col("entity_id").eq(id))
            .and_where(Expr::col("action").eq(action.as_str()))
            .and_where(Expr::col("state").eq("pending"))
            .to_owned(),
    )
    .await?;
    let created = match run_at {
        None => None,
        Some(at) => {
            let row = Scheduled {
                id: Uuid::now_v7(),
                entity_id: id,
                entity_type: stored.entity_type.to_string(),
                action,
                run_at: Timestamp::from_datetime(at)?.as_datetime(),
                scheduled_by: account,
                base_revision: Some(stored.revision_id),
                state: "pending".to_owned(),
                outcome: None,
                created_at: now_stamp.as_datetime(),
                finished_at: None,
            };
            tx.execute(
                &Query::insert()
                    .into_table(SCHEDULES)
                    .columns([
                        "id",
                        "entity_id",
                        "entity_type",
                        "action",
                        "run_at",
                        "scheduled_by",
                        "state",
                        "created_at",
                        "base_revision",
                    ])
                    .values([
                        row.id.into(),
                        id.into(),
                        row.entity_type.as_str().into(),
                        action.as_str().into(),
                        Timestamp::from_datetime(at)?.into(),
                        account.into(),
                        "pending".into(),
                        now_stamp.into(),
                        stored.revision_id.into(),
                    ])
                    .map_err(Error::internal)?
                    .to_owned(),
            )
            .await?;
            Some(row)
        }
    };
    tx.commit().await?;
    record(
        ctx,
        actor,
        if run_at.is_some() {
            SCHEDULE_SET
        } else {
            SCHEDULE_CANCEL
        },
        id,
        json!({ "action": action, "run_at": run_at, "revision": stored.revision_id }),
    )
    .await?;
    Ok(created)
}

/// The pending schedules of item `id`, soonest first.
pub async fn pending_for(ctx: &AppContext, id: Uuid) -> Result<Vec<Scheduled>> {
    let rows: Vec<Row> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(COLUMNS)
                .from(SCHEDULES)
                .and_where(Expr::col("entity_id").eq(id))
                .and_where(Expr::col("state").eq("pending"))
                .order_by("run_at", Order::Asc)
                .to_owned(),
        )
        .await?;
    Ok(rows.into_iter().filter_map(from_row).collect())
}

/// The pending schedules of the items `principal` may view (the soonest [`LIST_LIMIT`]),
/// with each item's title.
pub async fn pending_list(
    ctx: &AppContext,
    principal: &Principal,
) -> Result<Vec<(Scheduled, String)>> {
    let rows: Vec<Row> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(COLUMNS)
                .from(SCHEDULES)
                .and_where(Expr::col("state").eq("pending"))
                .order_by("run_at", Order::Asc)
                .order_by("id", Order::Asc)
                .limit(LIST_LIMIT)
                .to_owned(),
        )
        .await?;
    let schedules: Vec<Scheduled> = rows.into_iter().filter_map(from_row).collect();
    let mut wanted: BTreeMap<String, BTreeSet<Uuid>> = BTreeMap::new();
    for schedule in &schedules {
        wanted
            .entry(schedule.entity_type.clone())
            .or_default()
            .insert(schedule.entity_id);
    }
    let mut titles = BTreeMap::new();
    // At most `MAX_REFERENCES` items per decision round: ask in rounds.
    let mut round: BTreeMap<String, BTreeSet<Uuid>> = BTreeMap::new();
    let mut count = 0;
    for (entity_type, ids) in wanted {
        for id in ids {
            round.entry(entity_type.clone()).or_default().insert(id);
            count += 1;
            if count == crate::display::MAX_REFERENCES {
                titles.extend(
                    crate::display::viewable_titles(ctx, principal, std::mem::take(&mut round))
                        .await?,
                );
                count = 0;
            }
        }
    }
    if !round.is_empty() {
        titles.extend(crate::display::viewable_titles(ctx, principal, round).await?);
    }
    Ok(schedules
        .into_iter()
        .filter_map(|schedule| {
            let title = titles.get(&schedule.entity_id)?.clone();
            Some((schedule, title))
        })
        .collect())
}

/// How one due schedule ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Done(String),
    Skipped(String),
    Failed(String),
}

/// Run the due schedules (the `editorial.publish_due` job): claim, perform, finish, at most
/// [`BATCH`] per run. How many were performed or skipped.
pub async fn run_due(ctx: &AppContext) -> Result<u64> {
    let now = db_now(&ctx.db).await?;
    let now_stamp = Timestamp::saturating(now);
    let due: Vec<(Uuid,)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .column("id")
                .from(SCHEDULES)
                .and_where(Expr::col("run_at").lte(now_stamp))
                .and_where(
                    Expr::col("state").eq("pending").or(Expr::col("state")
                        .eq("running")
                        .and(Expr::col("claimed_until").lt(now_stamp))),
                )
                .order_by("run_at", Order::Asc)
                .limit(BATCH)
                .to_owned(),
        )
        .await?;
    let mut finished = 0;
    for (id,) in due {
        if let Some(schedule) = claim(ctx, id, now).await? {
            let outcome = perform(ctx, &schedule).await;
            finish(ctx, &schedule, outcome).await?;
            finished += 1;
        }
    }
    Ok(finished)
}

/// Take schedule `id` for this run, if it is still due and nobody holds it: one
/// compare-and-swap statement, so of two runs (two instances, or a run and a retry) exactly
/// one gets it.
pub async fn claim(ctx: &AppContext, id: Uuid, now: DateTime<Utc>) -> Result<Option<Scheduled>> {
    let now_stamp = Timestamp::saturating(now);
    let until = Timestamp::saturating(now + TimeDelta::seconds(CLAIM_SECS));
    let taken = ctx
        .db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value("state", "running")
                .value("claimed_until", until)
                .and_where(Expr::col("id").eq(id))
                .and_where(Expr::col("run_at").lte(now_stamp))
                .and_where(
                    Expr::col("state").eq("pending").or(Expr::col("state")
                        .eq("running")
                        .and(Expr::col("claimed_until").lt(now_stamp))),
                )
                .to_owned(),
        )
        .await?;
    if taken != 1 {
        return Ok(None);
    }
    let row: Option<Row> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(COLUMNS)
                .from(SCHEDULES)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    Ok(row.and_then(from_row))
}

/// Perform `schedule` as its account is now.
async fn perform(ctx: &AppContext, schedule: &Scheduled) -> Outcome {
    let principal = match ctx.access.principal_for(Some(schedule.scheduled_by)).await {
        Ok(principal) => principal,
        Err(error) => return Outcome::Failed(format!("could not resolve the account: {error}")),
    };
    // A blocked or deleted account resolves to nobody.
    if principal.user_id() != Some(schedule.scheduled_by) {
        return Outcome::Skipped("the account that scheduled it is blocked or deleted".to_owned());
    }
    if !principal.can(PUBLISHING_SCHEDULE) {
        return Outcome::Skipped(
            "the account that scheduled it may no longer schedule publishing".to_owned(),
        );
    }
    let wanted = schedule.action.published();
    // A save that lost a race with another edit is tried once more on the new revision.
    for _ in 0..2 {
        let stored = match ctx.entities.get_raw(schedule.entity_id).await {
            Ok(stored) => stored,
            Err(Error::NotFound(_)) => {
                return Outcome::Skipped("the item no longer exists".to_owned());
            }
            Err(error) => return Outcome::Failed(format!("could not read the item: {error}")),
        };
        if stored.status == wanted {
            return Outcome::Done(format!("the item was already {}", state_word(wanted)));
        }
        if schedule.action == Action::Publish {
            match unconfirmed_change(ctx, schedule, &stored).await {
                Ok(None) => {}
                Ok(Some(reason)) => return Outcome::Skipped(reason),
                Err(error) => {
                    return Outcome::Failed(format!("could not read the item's history: {error}"));
                }
            }
        }
        let edit = EntityEdit {
            title: stored.title.clone(),
            published: wanted,
            fields: stored.fields.clone(),
        };
        // The schedule's own run: not a manual unpublish (see the module documentation).
        let saved = RUNNING
            .scope(
                (),
                ctx.entity_access
                    .update(&principal, stored.id, stored.revision_id, edit),
            )
            .await;
        match saved {
            Ok(_) => return Outcome::Done(state_word(wanted).to_owned()),
            Err(Error::Conflict(_)) => continue,
            Err(Error::NotFound(_) | Error::AccessDenied(_) | Error::Unauthenticated) => {
                return Outcome::Skipped(
                    "the account that scheduled it may no longer edit the item".to_owned(),
                );
            }
            Err(Error::Validation(errors)) => {
                return Outcome::Failed(format!(
                    "the item does not pass validation ({} problem(s))",
                    errors.iter().count()
                ));
            }
            Err(error) => return Outcome::Failed(format!("the save failed: {error}")),
        }
    }
    Outcome::Failed("the item kept changing while it was being saved".to_owned())
}

tokio::task_local! {
    /// Set while a schedule's own save runs.
    static RUNNING: ();
}

/// Why a publish schedule may not publish `stored` (the item now), if it may not: a revision
/// since the schedule's was saved by someone else, or the item was unpublished since (see the
/// module documentation).
async fn unconfirmed_change(
    ctx: &AppContext,
    schedule: &Scheduled,
    stored: &Entity,
) -> Result<Option<String>> {
    const AGAIN: &str = "; set the schedule again to publish the current version";
    let Some(base) = schedule.base_revision else {
        return Ok(Some(format!(
            "it records no revision it was scheduled on{AGAIN}"
        )));
    };
    if stored.revision_id == base {
        return Ok(None);
    }
    // Newest first, down to the revision the schedule was set on.
    let mut newer = Vec::new();
    let mut base_status = None;
    for revision in ctx.entities.revisions(stored.id).await? {
        if revision.id == base {
            base_status = Some(revision.status);
            break;
        }
        newer.push(revision);
    }
    let Some(mut published) = base_status else {
        return Ok(Some(format!(
            "the revision it was scheduled on no longer exists{AGAIN}"
        )));
    };
    if newer
        .iter()
        .any(|revision| revision.author_id != Some(schedule.scheduled_by))
    {
        return Ok(Some(format!(
            "the item was changed by someone else since it was scheduled{AGAIN}"
        )));
    }
    for revision in newer.iter().rev() {
        if published && !revision.status {
            return Ok(Some(format!(
                "the item was unpublished since it was scheduled{AGAIN}"
            )));
        }
        published = revision.status;
    }
    Ok(None)
}

/// Register the handler that cancels an item's pending publish schedules when it is
/// unpublished by anything but a schedule's own run (`entity.updated`; see the module
/// documentation). Audited as the account whose save unpublished it.
pub(crate) fn register_hooks(
    hooks: &HookBus,
    db: Db,
    governance: Governance,
    entities: EntityService,
) {
    hooks.register(
        EntityHook::Updated.name(),
        super::EDITORIAL_MODULE,
        HookBus::DEFAULT_PRIORITY,
        handler_fn(move |payload: serde_json::Value| {
            let (db, governance, entities) = (db.clone(), governance.clone(), entities.clone());
            let running = RUNNING.try_with(|()| ()).is_ok();
            async move {
                if !running {
                    cancel_on_unpublish(&db, &governance, &entities, &payload).await?;
                }
                Ok(serde_json::Value::Null)
            }
        }),
    );
}

async fn cancel_on_unpublish(
    db: &Db,
    governance: &Governance,
    entities: &EntityService,
    payload: &serde_json::Value,
) -> Result<()> {
    let unpublished =
        payload["original"]["status"] == json!(true) && payload["status"] == json!(false);
    let Some(id) = payload["id"]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .filter(|_| unpublished)
    else {
        return Ok(());
    };
    let now = Timestamp::saturating(db_now(db).await?);
    let cancelled = db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value("state", "cancelled")
                .value("outcome", "the item was unpublished")
                .value("finished_at", now)
                .value("claimed_until", Option::<Timestamp>::None)
                .and_where(Expr::col("entity_id").eq(id))
                .and_where(Expr::col("action").eq(Action::Publish.as_str()))
                .and_where(Expr::col("state").is_in(["pending", "running"]))
                .to_owned(),
        )
        .await?;
    if cancelled == 0 {
        return Ok(());
    }
    let author = match payload["revision_id"]
        .as_str()
        .and_then(|revision| Uuid::parse_str(revision).ok())
    {
        Some(revision) => entities
            .get_revision(revision)
            .await
            .ok()
            .and_then(|revision| revision.author_id),
        None => None,
    };
    let actor = author.map_or_else(Actor::system, Actor::user);
    record_with(
        governance,
        &actor,
        SCHEDULE_CANCEL,
        id,
        json!({ "action": Action::Publish, "reason": "unpublished", "cancelled": cancelled }),
    )
    .await
}

fn state_word(published: bool) -> &'static str {
    if published {
        "published"
    } else {
        "unpublished"
    }
}

/// Record how `schedule` ended (only if this run still holds it) and audit it.
async fn finish(ctx: &AppContext, schedule: &Scheduled, outcome: Outcome) -> Result<()> {
    let (state, message, action) = match &outcome {
        Outcome::Done(message) => ("done", message, SCHEDULE_RUN),
        Outcome::Skipped(message) => ("skipped", message, SCHEDULE_SKIP),
        Outcome::Failed(message) => ("failed", message, SCHEDULE_SKIP),
    };
    let message: String = message.chars().take(500).collect();
    let now = Timestamp::saturating(db_now(&ctx.db).await?);
    ctx.db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value("state", state)
                .value("outcome", message.as_str())
                .value("finished_at", now)
                .value("claimed_until", Option::<Timestamp>::None)
                .and_where(Expr::col("id").eq(schedule.id))
                .and_where(Expr::col("state").eq("running"))
                .to_owned(),
        )
        .await?;
    match &outcome {
        Outcome::Done(_) => {
            tracing::info!(item = %schedule.entity_id, action = schedule.action.as_str(), "scheduled change made")
        }
        _ => {
            tracing::warn!(item = %schedule.entity_id, action = schedule.action.as_str(), %message, "scheduled change not made")
        }
    }
    record(
        ctx,
        &Actor::user(schedule.scheduled_by).via(Source::System),
        action,
        schedule.entity_id,
        json!({
            "schedule": schedule.id,
            "action": schedule.action,
            "run_at": schedule.run_at,
            "state": state,
            "outcome": message,
        }),
    )
    .await
}
