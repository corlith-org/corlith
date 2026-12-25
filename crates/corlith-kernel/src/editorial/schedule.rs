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
//! **What a publish schedule publishes** (twelfth review C6; thirteenth review D11, D12). A
//! publish schedule is a decision about the item as its scheduler saw it: setting one names
//! the revision the scheduler saw (the form sends the revision it was rendered with) and is
//! refused when the item has changed since; the schedule records it (`base_revision`). When
//! the scheduling account itself saves the item afterwards, the schedule follows its save
//! (`entity.updated`, a compare-and-swap from the revision the save replaced): their own later
//! edits are theirs to publish. Only a save counts that the person made in a request, through a
//! front named in [`made_by_the_person`]: what an agent, a package, an import or work nobody waits
//! for saves in that account's name, its owner did not see. Nor does the save of a call that the
//! person approved: a program asked for it. When due, it publishes only if the item's current revision is
//! still the recorded one — any save by anyone else, and any save whose follow-up did not
//! happen, leaves it behind. No clock decides this: revision ids are compared, never times.
//! Otherwise it is skipped ("changed since it was scheduled") and audited; to publish the
//! current version, someone sets (or re-saves) the schedule again. An unpublish schedule
//! unpublishes whatever the item holds (taking it offline needs no review of its content),
//! also when someone published the item by hand after it was set: whether a manual publish
//! should cancel a pending unpublish is an **open owner decision** (thirteenth review D13,
//! fourteenth review E12; `docs/ROADMAP.md`), so until it is made the behaviour is kept and
//! made explicit — the content form tells whoever saves the item published that the unpublish
//! still stands ([`pending_unpublish_notice`]).
//!
//! **A run is performed once** (thirteenth review D13). The save a run makes records the
//! schedule in its revision's log message, in the same write; a run that takes over a
//! schedule whose claim ran out (a crash between the save and recording the outcome) finds that
//! revision and only records the outcome — it never repeats the change over a manual one made
//! since. Recording the outcome is a compare-and-swap on the run's own claim, so two runs
//! never both record (nor audit) one schedule.
//!
//! **Items in review stages** (`crate::stages`). For an item of a staged content type a
//! schedule makes a **move**: a publish schedule the stage set's `scheduled_publish` move of the
//! item's latest version (its pending version, when it has one), an unpublish schedule the set's
//! `scheduled_unpublish` move of its live version. Setting one needs, beyond the above, the
//! move's permission and the move to be possible from where the version is then; running it
//! makes the move as the scheduling account is **then** — the move's permission, the stage it
//! starts from and the own-work rule are all checked again, exactly as a move by hand, so a
//! schedule never makes a move its account could not make at that moment. A publish schedule is
//! bound to the latest revision its author saw (the pending one); the account's own later
//! saves of the row move it along as above, but its saves of a pending version do not (they
//! leave the schedule behind: set it again).
//!
//! **A manual unpublish cancels pending publishes**, of the item and of its translations (a
//! translation is shown only where its original is, so a takedown takes every language down,
//! and stays down). When an item goes from published to unpublished by any save other than a
//! schedule's own run (the content form, the web API, a revert, a plugin), its pending (and
//! running) publish schedules, and those of its translations, are cancelled and the
//! cancellation is audited (`content.schedule.cancel`, as who unpublished it: the account, with
//! the token and the agent it acted through).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, TimeDelta, Utc};
use corlith_auth::Principal;
use corlith_core::{Error, Identifier, Result, Text, msg};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Func, Order, Query};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{PUBLISHING_SCHEDULE, SCHEDULES, db_now};
use crate::access::EntityEdit;
use crate::context::AppContext;
use crate::governance::{Actor, Governance, Recorded, Source, Target as AuditTarget};
use corlith_core::{HookBus, handler_fn};
use corlith_db::Db;
use corlith_entity::{Attribution, Entity, EntityHook, EntityService};

/// Audit actions.
pub const SCHEDULE_SET: crate::governance::AuditAction =
    crate::governance::actions::CONTENT_SCHEDULE_SET;
pub const SCHEDULE_CANCEL: crate::governance::AuditAction =
    crate::governance::actions::CONTENT_SCHEDULE_CANCEL;
pub const SCHEDULE_RUN: crate::governance::AuditAction =
    crate::governance::actions::CONTENT_SCHEDULE_RUN;
pub const SCHEDULE_SKIP: crate::governance::AuditAction =
    crate::governance::actions::CONTENT_SCHEDULE_SKIP;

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
    action: crate::governance::AuditAction,
    item: Uuid,
    summary: serde_json::Value,
) -> Result<()> {
    record_with(&ctx.governance, actor, action, item, summary).await
}

async fn record_with(
    governance: &Governance,
    actor: &Actor,
    action: crate::governance::AuditAction,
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
/// item's pending schedule of that action. A time is set only on the version its author saw:
/// `seen_revision` must be the item's current revision (thirteenth review D11; errors keyed
/// `revision_id`). Audited as `actor`.
#[allow(clippy::too_many_arguments)]
pub async fn set(
    ctx: &AppContext,
    principal: &Principal,
    actor: &Actor,
    entity_type: &Identifier,
    id: Uuid,
    action: Action,
    run_at: Option<DateTime<Utc>>,
    seen_revision: Option<Uuid>,
) -> Result<Option<Scheduled>> {
    if !principal.can(PUBLISHING_SCHEDULE) {
        return Err(Error::access_denied(
            Text::from(msg!("kernel-editorial-may-not-schedule")).current(),
        ));
    }
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    let (stored, _) = ctx.entity_access.load_latest(principal, id).await?;
    if &stored.entity_type != entity_type {
        return Err(Error::not_found("page"));
    }
    if run_at.is_some() {
        staged_schedule_problem(ctx, principal, &stored, action).await?;
    }
    // A schedule is a decision about the revision its author saw (thirteenth review D11).
    let base = match (run_at, seen_revision) {
        (None, _) => stored.latest_revision_id(),
        (Some(_), None) => {
            return Err(Error::invalid(
                "revision_id",
                msg!("kernel-editorial-revision-required"),
            ));
        }
        (Some(_), Some(seen)) if seen != stored.latest_revision_id() => {
            return Err(Error::invalid(
                "revision_id",
                msg!("kernel-editorial-item-changed"),
            ));
        }
        (Some(_), Some(seen)) => seen,
    };
    let now = db_now(&ctx.db).await?;
    let field = format!("{}_at", action.as_str());
    if let Some(at) = run_at {
        if at <= now {
            return Err(Error::invalid(
                field,
                msg!("kernel-editorial-must-be-future"),
            ));
        }
        if at > now + TimeDelta::days(MAX_AHEAD_DAYS) {
            return Err(Error::invalid(
                field,
                msg!("kernel-editorial-within-ten-years"),
            ));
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
                base_revision: Some(base),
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
                        base.into(),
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
        // Never when: an embargo's time is shown only to whoever may view the item (twenty-ninth
        // review V1); the schedule itself keeps it.
        json!({ "action": action, "revision": base }),
    )
    .await?;
    Ok(created)
}

/// The move a schedule of `action` makes on `stored` when its content type has stages, and
/// the version it acts on (`None`: no stages, an ordinary save).
async fn scheduled_move(
    ctx: &AppContext,
    stored: &Entity,
    action: Action,
) -> Result<Option<(String, crate::stages::items::Version)>> {
    let Some(set) = ctx.entity_access.stage_set_of(stored).await? else {
        return Ok(None);
    };
    let (chosen, version) = match action {
        Action::Publish => (
            &set.scheduled_publish,
            crate::stages::items::Version::Latest,
        ),
        Action::Unpublish => (
            &set.scheduled_unpublish,
            crate::stages::items::Version::Live,
        ),
    };
    let name = chosen.as_ref().ok_or_else(|| {
        Error::invalid(
            format!("{}_at", action.as_str()),
            msg!("kernel-editorial-no-stage-move"),
        )
    })?;
    Ok(Some((name.to_string(), version)))
}

/// Why `principal` may not schedule `action` on `stored` (of a staged content type), if they
/// may not: the move it would make must be one they may make now from where the version is.
async fn staged_schedule_problem(
    ctx: &AppContext,
    principal: &Principal,
    stored: &Entity,
    action: Action,
) -> Result<()> {
    let Some((name, version)) = scheduled_move(ctx, stored, action).await? else {
        return Ok(());
    };
    let state = ctx.entity_access.item_stage(principal, stored).await?;
    let offered = state.is_some_and(|state| {
        state
            .moves
            .iter()
            .any(|mv| mv.name.as_str() == name && mv.version == version && !mv.own_work)
    });
    if offered {
        Ok(())
    } else {
        Err(Error::invalid(
            format!("{}_at", action.as_str()),
            msg!("kernel-editorial-may-not-move"),
        ))
    }
}

/// What the author of a manual save that leaves item `entity` published must be told about
/// a pending unpublish of it (thirteenth review D13): the unpublish still runs and takes the
/// item offline whatever it holds then, a republish just made included. Whether a manual
/// publish should cancel a pending unpublish is an open owner decision (`docs/ROADMAP.md`);
/// until then the behaviour stands and is said, never silent. `None` when the item is not
/// published or no unpublish is pending.
pub async fn pending_unpublish_notice(
    ctx: &AppContext,
    entity: &corlith_entity::Entity,
) -> Result<Option<Text>> {
    if !entity.status {
        return Ok(None);
    }
    let Some(unpublish) = pending_for(ctx, entity.id)
        .await?
        .into_iter()
        .find(|schedule| schedule.action == Action::Unpublish)
    else {
        return Ok(None);
    };
    let settings = super::settings(ctx).await?;
    Ok(Some(
        msg!(
            "kernel-editorial-pending-unpublish",
            time = settings.local(unpublish.run_at).replace('T', " "),
            zone = settings.time_zone
        )
        .into(),
    ))
}

/// How many changes wait for their time. Each is kept as a moment, not as a time of day, so none
/// moves when the site's time zone changes; whoever changes it is told how many read differently.
pub async fn pending_count(ctx: &AppContext) -> Result<u64> {
    let query = Query::select()
        .expr(Func::count(Expr::col("id")))
        .from(SCHEDULES)
        .and_where(Expr::col("state").eq("pending"))
        .to_owned();
    let (count,): (i64,) = ctx.db.fetch_one(&query).await?;
    Ok(u64::try_from(count).unwrap_or_default())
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

/// Most pending schedules [`pending_list`] looks at, the viewable ones and the others.
const LIST_SCANNED: u64 = 10 * LIST_LIMIT;

/// The pending schedules of the items `principal` may view (the soonest [`LIST_LIMIT`] of
/// them, among the soonest [`LIST_SCANNED`] of all), with each item's title.
pub async fn pending_list(
    ctx: &AppContext,
    principal: &Principal,
) -> Result<Vec<(Scheduled, String)>> {
    let mut list = Vec::new();
    let mut offset = 0;
    // A page at a time: schedules of items the principal may not view must not push the
    // ones they may out of the list.
    while offset < LIST_SCANNED {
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
                    .offset(offset)
                    .to_owned(),
            )
            .await?;
        let read = rows.len() as u64;
        list.extend(viewable(ctx, principal, rows).await?);
        offset += LIST_LIMIT;
        if read < LIST_LIMIT || list.len() as u64 >= LIST_LIMIT {
            break;
        }
    }
    list.truncate(usize::try_from(LIST_LIMIT).unwrap_or(usize::MAX));
    Ok(list)
}

/// Those of `rows` whose item `principal` may view, with its title, in order.
async fn viewable(
    ctx: &AppContext,
    principal: &Principal,
    rows: Vec<Row>,
) -> Result<Vec<(Scheduled, String)>> {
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
    /// What is recorded (a fixed text), and what the error said, for the administrators'
    /// `audit.failure_detail` record (thirtieth review W6).
    Failed(String, Option<serde_json::Value>),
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
            if finish(ctx, &schedule, outcome, claim_until(now)).await? {
                finished += 1;
            }
        }
    }
    Ok(finished)
}

/// Take schedule `id` for this run, if it is still due and nobody holds it: one
/// compare-and-swap statement, so of two runs (two instances, or a run and a retry) exactly
/// one gets it.
pub async fn claim(ctx: &AppContext, id: Uuid, now: DateTime<Utc>) -> Result<Option<Scheduled>> {
    let now_stamp = Timestamp::saturating(now);
    let until = claim_until(now);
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

/// The end of a claim taken at `now`: what the claim writes and what `finish` compares.
fn claim_until(now: DateTime<Utc>) -> Timestamp {
    Timestamp::saturating(now + TimeDelta::seconds(CLAIM_SECS))
}

/// The log message of the revision schedule `id`'s run saves: the record, in the same write
/// as the change, that this schedule made it.
fn run_log(schedule: &Scheduled) -> String {
    format!(
        "Scheduled {} ({})",
        schedule.action.as_str(),
        schedule.id.hyphenated()
    )
}

/// Whether `schedule`'s change was already saved (by an earlier run that lost its claim before
/// recording the outcome).
async fn already_performed(ctx: &AppContext, schedule: &Scheduled) -> Result<bool> {
    let log = run_log(schedule);
    Ok(ctx
        .entities
        .revisions(schedule.entity_id)
        .await?
        .iter()
        .any(|revision| revision.log == log && revision.author_id == Some(schedule.scheduled_by)))
}

/// Perform `schedule` as its account is now.
async fn perform(ctx: &AppContext, schedule: &Scheduled) -> Outcome {
    let principal = match ctx.access.principal_for(Some(schedule.scheduled_by)).await {
        Ok(principal) => principal,
        Err(error) => return failed("could not resolve the account", &error),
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
            Err(error) => return failed("could not read the item", &error),
        };
        // A published item whose pending version a publish schedule is to publish is not done.
        if stored.status == wanted
            && (schedule.action == Action::Unpublish || stored.pending.is_none())
        {
            return Outcome::Done(format!("the item was already {}", state_word(wanted)));
        }
        // Taken over after an earlier run of it saved the change: someone changed the item by
        // hand since, and that stands (thirteenth review D13).
        match already_performed(ctx, schedule).await {
            Ok(true) => {
                return Outcome::Skipped(format!(
                    "an earlier run {} the item; it was changed by hand since",
                    state_word(wanted)
                ));
            }
            Ok(false) => {}
            Err(error) => {
                return failed("could not read the item's history", &error);
            }
        }
        if schedule.action == Action::Publish
            && let Some(reason) = unconfirmed_change(schedule, &stored)
        {
            return Outcome::Skipped(reason);
        }
        // An item in review stages: the schedule's move, made as its account is now.
        match scheduled_move(ctx, &stored, schedule.action).await {
            Ok(None) => {}
            Ok(Some((name, version))) => {
                let expected = match version {
                    crate::stages::items::Version::Latest => stored.latest_revision_id(),
                    crate::stages::items::Version::Live => stored.revision_id,
                };
                let request = crate::stages::items::MoveRequest::new(name, run_log(schedule));
                // The move is recorded as the schedule's other records are: its account, with no
                // one present, through the system (thirty-ninth review AF5: never the account's
                // actor as a request would have made it).
                let moved = RUNNING
                    .scope(
                        (),
                        crate::governance::acting_for_request(
                            Actor::unattended(schedule.scheduled_by).via(Source::System),
                            &principal,
                            ctx.entity_access
                                .make_move(&principal, stored.id, expected, version, &request),
                        ),
                    )
                    .await;
                match moved {
                    Ok(_) => return Outcome::Done(state_word(wanted).to_owned()),
                    Err(Error::Conflict(_)) => continue,
                    Err(error) => return refused(error),
                }
            }
            Err(error) => return refused(error),
        }
        let edit = EntityEdit {
            title: stored.title.clone(),
            published: wanted,
            fields: stored.fields.clone(),
        };
        // The schedule's own run: not a manual unpublish (see the module documentation); its
        // revision records the schedule.
        let log = run_log(schedule);
        let saved = RUNNING
            .scope(
                (),
                ctx.entity_access.update_logged(
                    &principal,
                    stored.id,
                    stored.revision_id,
                    edit,
                    &log,
                ),
            )
            .await;
        match saved {
            Ok(_) => return Outcome::Done(state_word(wanted).to_owned()),
            Err(Error::Conflict(_)) => continue,
            Err(error) => return refused(error),
        }
    }
    Outcome::Failed(
        "the item kept changing while it was being saved".to_owned(),
        None,
    )
}

/// The outcome of a scheduled save or move refused with `error`.
fn refused(error: Error) -> Outcome {
    match error {
        Error::NotFound(_) | Error::AccessDenied(_) | Error::Unauthenticated => {
            Outcome::Skipped("the account that scheduled it may no longer edit the item".to_owned())
        }
        Error::Validation(errors)
            if !errors.get("move").is_empty() || !errors.get("note").is_empty() =>
        {
            Outcome::Skipped(
                "the schedule's move cannot be made from the stage the item is in now".to_owned(),
            )
        }
        Error::Validation(errors) => Outcome::Failed(
            format!(
                "the item does not pass validation ({} problem(s))",
                errors.iter().count()
            ),
            None,
        ),
        error => failed("the save failed", &error),
    }
}

/// A failure, recorded (in the schedule and its audit record) as `what` only: the error's text
/// may carry a value of the item — an address, a field's text (twenty-ninth review V1). It is
/// logged, and kept for administrators in an `audit.failure_detail` record (thirtieth review
/// W6).
fn failed(what: &str, error: &Error) -> Outcome {
    tracing::warn!(%error, "a scheduled change failed: {what}");
    Outcome::Failed(
        what.to_owned(),
        crate::governance::failure_detail(SCHEDULE_SKIP, error),
    )
}

tokio::task_local! {
    /// Set while a schedule's own save runs.
    static RUNNING: ();
}

/// Why a publish schedule may not publish `stored` (the item now), if it may not: the item's
/// revision is no longer the one the schedule records (see the module documentation; revision
/// ids are compared, never clocks).
fn unconfirmed_change(schedule: &Scheduled, stored: &Entity) -> Option<String> {
    const AGAIN: &str = "; set the schedule again to publish the current version";
    let Some(base) = schedule.base_revision else {
        return Some(format!("it records no revision it was scheduled on{AGAIN}"));
    };
    (stored.latest_revision_id() != base)
        .then(|| format!("the item was changed since it was scheduled{AGAIN}"))
}

/// Whether the account a revision names as its author made it itself, in a request: a revision made
/// for the account by an agent (found with seventy-second review BM3) or by work no request carried
/// names the same author, and a schedule that followed it would publish what its owner did not see.
/// The fronts are listed one by one, so that a new one moves no schedule until somebody decides that
/// it shows people what they save (seventy-fourth review BO5).
fn made_by_the_person(by: &Attribution) -> bool {
    by.kind == "account"
        && by.agent.is_none()
        // A call a person approved is made in their name, but somebody else worded it (question of
        // the seventy-sixth review): they agreed to that change, not to publish what it left.
        && by.approval.is_none()
        && match Source::named(&by.source) {
            // The form: a tool run there carries out what somebody else worded (an approval, a
            // plan of the site assistant), whose words are no promise to publish either.
            Some(Source::Admin) => by.tool.is_none(),
            // The web API with the person's own session or token.
            Some(Source::Api) => true,
            // A program on the agent interface, an import of many items and a package's code may
            // all hold a person's name for what the person has not looked at; at the others there
            // is no person, or none present.
            Some(
                Source::Agent
                | Source::Import
                | Source::Plugin
                | Source::Cli
                | Source::System
                | Source::SelfService
                | Source::Unattended,
            )
            | None => false,
        }
}

/// After a save by the account that scheduled an item's publish, the schedule follows that
/// save: a compare-and-swap from the revision the save replaced to the one it wrote, so a
/// schedule moves only along its scheduler's own saves (see the module documentation), as
/// [`made_by_the_person`] knows them.
async fn follow_own_save(
    db: &Db,
    entities: &EntityService,
    payload: &serde_json::Value,
) -> Result<()> {
    let parse = |value: &serde_json::Value| value.as_str().and_then(|id| Uuid::parse_str(id).ok());
    let (Some(id), Some(previous), Some(revision)) = (
        parse(&payload["id"]),
        parse(&payload["original"]["revision_id"]),
        parse(&payload["revision_id"]),
    ) else {
        return Ok(());
    };
    let written = entities.get_revision(revision).await?;
    let Some(author) = written.author_id else {
        return Ok(());
    };
    if !written.attribution.as_ref().is_some_and(made_by_the_person) {
        return Ok(());
    }
    db.execute(
        &Query::update()
            .table(SCHEDULES)
            .value("base_revision", revision)
            .and_where(Expr::col("entity_id").eq(id))
            .and_where(Expr::col("action").eq(Action::Publish.as_str()))
            .and_where(Expr::col("state").eq("pending"))
            .and_where(Expr::col("scheduled_by").eq(author))
            .and_where(Expr::col("base_revision").eq(previous))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Register the handler that cancels an item's pending publish schedules when it is
/// unpublished by anything but a schedule's own run (`entity.updated`; see the module
/// documentation). Audited as who made the save that unpublished it.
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
                    follow_own_save(&db, &entities, &payload).await?;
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
    // The item and, for an original, its translations: a translation is shown only where its
    // original is, so a takedown cancels every language's pending publish.
    let mut affected = vec![id];
    if serde_json::Value::is_null(&payload["translation_of"])
        && let Some(entity_type) = payload["entity_type"]
            .as_str()
            .and_then(|name| Identifier::new(name).ok())
    {
        affected.extend(
            entities
                .storage()
                .query(
                    &corlith_entity::EntityQuery::new(entity_type)
                        .translations_of([id])
                        .limit(corlith_entity::MAX_LIMIT),
                )
                .await?
                .items
                .into_iter()
                .map(|translation| translation.id),
        );
    }
    let cancelled = db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value("state", "cancelled")
                .value("outcome", "the item was unpublished")
                .value("finished_at", now)
                .value("claimed_until", Option::<Timestamp>::None)
                .and_where(Expr::col("entity_id").is_in(affected))
                .and_where(Expr::col("action").eq(Action::Publish.as_str()))
                .and_where(Expr::col("state").is_in(["pending", "running"]))
                .to_owned(),
        )
        .await?;
    if cancelled == 0 {
        return Ok(());
    }
    // An event handled after the unpublishing that caused it: recorded as the revision names who
    // made it (thirty-ninth review AF5), its token and its agent included (seventy-second review
    // BM3); one from before revisions said so names its account, detached from any request.
    let actor = match payload["revision_id"]
        .as_str()
        .and_then(|revision| Uuid::parse_str(revision).ok())
    {
        Some(revision) => entities
            .get_revision(revision)
            .await
            .ok()
            .and_then(
                |revision| match (&revision.attribution, revision.author_id) {
                    (Some(by), author) => {
                        Some(Actor::from_recorded(&Recorded::of_revision(by, author)))
                    }
                    (None, Some(id)) => Some(Actor::detached(id, &BTreeSet::new())),
                    (None, None) => None,
                },
            ),
        None => None,
    }
    .unwrap_or_else(Actor::system);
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

/// Record how `schedule` ended — only if this run still holds it (its claim ending at
/// `claimed_until`; a compare-and-swap, so of two runs at most one records and audits) — and
/// audit it. Whether this run recorded it.
async fn finish(
    ctx: &AppContext,
    schedule: &Scheduled,
    outcome: Outcome,
    claimed_until: Timestamp,
) -> Result<bool> {
    let (state, message, action) = match &outcome {
        Outcome::Done(message) => ("done", message, SCHEDULE_RUN),
        Outcome::Skipped(message) => ("skipped", message, SCHEDULE_SKIP),
        Outcome::Failed(message, _) => ("failed", message, SCHEDULE_SKIP),
    };
    let message: String = message.chars().take(500).collect();
    let now = Timestamp::saturating(db_now(&ctx.db).await?);
    let recorded = ctx
        .db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value("state", state)
                .value("outcome", message.as_str())
                .value("finished_at", now)
                .value("claimed_until", Option::<Timestamp>::None)
                .and_where(Expr::col("id").eq(schedule.id))
                .and_where(Expr::col("state").eq("running"))
                .and_where(Expr::col("claimed_until").eq(claimed_until))
                .to_owned(),
        )
        .await?;
    if recorded != 1 {
        tracing::warn!(item = %schedule.entity_id, schedule = %schedule.id, "another run took this schedule over; its outcome is theirs to record");
        return Ok(false);
    }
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
        &Actor::unattended(schedule.scheduled_by).via(Source::System),
        action,
        schedule.entity_id,
        // Never when (as `set`); the outcome is one of this module's fixed texts.
        json!({
            "schedule": schedule.id,
            "action": schedule.action,
            "state": state,
            "outcome": message,
        }),
    )
    .await?;
    if let Outcome::Failed(_, Some(detail)) = outcome
        && ctx
            .governance
            .admit_failure_detail(&Actor::unattended(schedule.scheduled_by))
    {
        record(
            ctx,
            &Actor::unattended(schedule.scheduled_by).via(Source::System),
            crate::governance::audit::actions::FAILURE_DETAIL,
            schedule.entity_id,
            detail,
        )
        .await?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seventy-fourth review BO5: the fronts whose saves a schedule follows are these and no more.
    #[test]
    fn a_schedule_follows_a_person_at_two_fronts() {
        let by = |kind: &str, source: Source| Attribution {
            kind: kind.to_owned(),
            source: source.as_str().to_owned(),
            ..Attribution::default()
        };
        let followed: Vec<Source> = Source::ALL
            .into_iter()
            .filter(|source| made_by_the_person(&by("account", *source)))
            .collect();
        assert_eq!(followed, [Source::Admin, Source::Api]);
        for kind in [
            "agent",
            "operator",
            "plugin",
            "self_service",
            "system",
            "unattended",
            "visitor",
        ] {
            assert!(!made_by_the_person(&by(kind, Source::Admin)), "{kind}");
        }
        let agent = Some(Uuid::new_v4());
        let named = Attribution {
            agent,
            ..by("account", Source::Api)
        };
        assert!(!made_by_the_person(&named));
        let approved = Attribution {
            approval: Some(Uuid::new_v4()),
            ..by("account", Source::Admin)
        };
        assert!(!made_by_the_person(&approved), "an approved call");
        let drafted = Attribution {
            tool: Some("content.update".to_owned()),
            ..by("account", Source::Admin)
        };
        assert!(
            !made_by_the_person(&drafted),
            "a step of an assistant's plan"
        );
        let new = Attribution {
            source: "telegraph".to_owned(),
            ..by("account", Source::Api)
        };
        assert!(!made_by_the_person(&new));
    }

    /// Twenty-ninth review V1: what a run records of an error (in the schedule and in its audit
    /// record, which every holder of `audit.view` reads) is one of this module's fixed texts,
    /// never the error's own, which may carry an address or a field's text.
    #[test]
    fn each_failure_is_said_in_a_fixed_text() {
        for error in [
            Error::conflict("duplicate key value (path)=(/embargoed-merger)"),
            Error::internal("storage: /embargoed-merger"),
            Error::config("/embargoed-merger"),
        ] {
            let Outcome::Failed(text, _) = refused(error) else {
                panic!("a failure");
            };
            assert_eq!(text, "the save failed");
        }
        let Outcome::Failed(text, _) = failed(
            "could not read the item",
            &Error::internal("the title is Embargoed merger"),
        ) else {
            panic!("a failure");
        };
        assert_eq!(text, "could not read the item");
    }
}
