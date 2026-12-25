//! Stage sets as configuration: saved and deleted through the authority gate, imported with
//! the same checks, and what a change does to the items of the content types it covers.
//!
//! What a change may not do (checked on save, delete and import, against the database under
//! the gate's lock):
//!
//! * **remove a stage in use** — one that an item of the set's content types is in (its
//!   current revision or its pending version);
//! * **make a stage in use live, or not live** — the published state of the items in it would
//!   contradict their stage, and an import could make content public silently;
//! * **take a content type out of the set while one of its items has a pending version** —
//!   the version would be left with no stage to be moved from;
//! * assign a content type that does not exist (as `content`) or that another set covers.
//!
//! What a change does: a content type newly covered has its items' stages **settled** in the
//! change's transaction (each published item into the set's first live stage, each other one
//! into its starting stage, unless it is already in a stage of the set that agrees with its
//! published state). No published state changes, ever. Removed moves retire their
//! permission's grants.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Error, Identifier, Result, Text, ValidationErrors, msg};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::Subtype;
use serde_json::{Value, json};

use super::{
    DOCUMENT_PREFIX, MAX_SETS, SET_DELETE, SET_UPDATE, STAGED_TYPE, STAGES_ADMINISTER, StageSet,
    move_permission, parse,
};
use crate::context::AppContext;
use crate::governance::{Actor, GovernanceLock, Target as AuditTarget};

/// Whether an item of `subtypes` is in stage `stage` (current or pending).
async fn stage_in_use(db: &Db, subtypes: &[Identifier], stage: &str) -> Result<bool> {
    if subtypes.is_empty() {
        return Ok(false);
    }
    let select = Query::select()
        .expr(Expr::val(1))
        .from("entities")
        .and_where(Expr::col("entity_type").eq(STAGED_TYPE))
        .and_where(Expr::col("subtype").is_in(subtypes.iter().map(Identifier::as_str)))
        .and_where(
            Expr::col("stage")
                .eq(stage)
                .or(Expr::col("pending_stage").eq(stage)),
        )
        .limit(1)
        .to_owned();
    Ok(db.fetch_optional::<(i32,)>(&select).await?.is_some())
}

/// Whether an item of `subtype` has a pending version.
async fn has_pending(db: &Db, subtype: &Identifier) -> Result<bool> {
    let select = Query::select()
        .expr(Expr::val(1))
        .from("entities")
        .and_where(Expr::col("entity_type").eq(STAGED_TYPE))
        .and_where(Expr::col("subtype").eq(subtype.as_str()))
        .and_where(Expr::col("pending_revision_id").is_not_null())
        .limit(1)
        .to_owned();
    Ok(db.fetch_optional::<(i32,)>(&select).await?.is_some())
}

/// The problems of going from `before` to `after` (either absent: created, deleted) for the
/// items in the database (see the module documentation).
async fn change_problems(
    db: &Db,
    before: Option<&StageSet>,
    after: Option<&StageSet>,
) -> Result<ValidationErrors> {
    let mut errors = ValidationErrors::new();
    let Some(before) = before else {
        return Ok(errors);
    };
    for stage in &before.stages {
        let kept = after.and_then(|after| after.stage(stage.name.as_str()));
        let problem = match kept {
            None => msg!("kernel-stages-in-use-removed"),
            Some(kept) if kept.live != stage.live => msg!("kernel-stages-in-use-live-changed"),
            Some(_) => continue,
        };
        if stage_in_use(db, &before.subtypes, stage.name.as_str()).await? {
            errors.add(
                "stages",
                msg!(
                    "kernel-stages-title-problem",
                    title = stage.label.trim(),
                    problem = Text::from(problem).current()
                ),
            );
        }
    }
    for subtype in &before.subtypes {
        let kept = after.is_some_and(|after| after.subtypes.contains(subtype));
        if !kept && has_pending(db, subtype).await? {
            errors.add(
                "subtypes",
                msg!("kernel-stages-pending-items", subtype = subtype.as_str()),
            );
        }
    }
    Ok(errors)
}

/// The problems of `set` against the site: its content types exist (`subtype_exists`) and no
/// other of `sets` covers one of them.
fn site_problems(
    set: &StageSet,
    sets: &[StageSet],
    subtype_exists: impl Fn(&Identifier) -> bool,
) -> ValidationErrors {
    let mut errors = set.problems();
    for subtype in &set.subtypes {
        if !subtype_exists(subtype) {
            errors.add(
                "subtypes",
                msg!(
                    "kernel-stages-not-a-content-type",
                    subtype = subtype.as_str()
                ),
            );
        }
        if let Some(other) = sets
            .iter()
            .find(|other| other.name != set.name && other.subtypes.contains(subtype))
        {
            errors.add(
                "subtypes",
                msg!(
                    "kernel-stages-subtype-taken",
                    subtype = subtype.as_str(),
                    set = other.name.as_str()
                ),
            );
        }
    }
    errors
}

/// Settle the stages of the items of `set`'s content types (see the module documentation), on
/// `db` (the gate's transaction).
async fn settle(db: &Db, set: &StageSet) -> Result<()> {
    if set.subtypes.is_empty() {
        return Ok(());
    }
    for published in [true, false] {
        let target = set.effective(None, published).ok_or_else(|| {
            Error::internal("a stage set that passed its checks has a starting and a live stage")
        })?;
        let agreeing: Vec<&str> = set
            .stages
            .iter()
            .filter(|stage| stage.live == published)
            .map(|stage| stage.name.as_str())
            .collect();
        db.execute(
            &Query::update()
                .table("entities")
                .value("stage", target.name.as_str())
                .and_where(Expr::col("entity_type").eq(STAGED_TYPE))
                .and_where(Expr::col("subtype").is_in(set.subtypes.iter().map(Identifier::as_str)))
                .and_where(Expr::col("status").eq(published))
                .and_where(
                    Expr::col("stage")
                        .is_null()
                        .or(Expr::col("stage").is_not_in(agreeing)),
                )
                .to_owned(),
        )
        .await?;
    }
    Ok(())
}

/// The move permissions of `before` that `after` no longer has, or whose move means
/// something else in `after`: other stages it starts from, another target or a target whose
/// liveness changed, the own-work rule or the note requirement changed. A grant is consent to
/// what the move did when it was given: new semantics need a new grant (sixteenth review G14).
fn retired_moves(before: Option<&StageSet>, after: Option<&StageSet>) -> BTreeSet<String> {
    let Some(before) = before else {
        return BTreeSet::new();
    };
    let meaning = |set: &StageSet, mv: &super::StageMove| {
        let mut from: Vec<&str> = mv.from.iter().map(Identifier::as_str).collect();
        from.sort_unstable();
        (
            from.join(","),
            mv.to.to_string(),
            set.stage(mv.to.as_str()).is_some_and(|stage| stage.live),
            mv.not_by_author,
            mv.note_required,
        )
    };
    before
        .moves
        .iter()
        .filter(|mv| {
            after.is_none_or(|after| {
                after
                    .move_named(mv.name.as_str())
                    .is_none_or(|kept| meaning(after, kept) != meaning(before, mv))
            })
        })
        .map(|mv| move_permission(before.name.as_str(), mv.name.as_str()))
        .collect()
}

/// The stored sets on the gate's connection, by name.
async fn stored_sets(
    lock: &GovernanceLock,
    ctx: &AppContext,
) -> Result<BTreeMap<String, StageSet>> {
    Ok(ctx
        .config
        .on(lock.db())
        .list(DOCUMENT_PREFIX)
        .await?
        .iter()
        .filter_map(|(name, data)| parse(name, data).ok())
        .map(|set| (set.name.to_string(), set))
        .collect())
}

/// Store `set` as `actor` ([`STAGES_ADMINISTER`]): `create` refuses a name in use, an update
/// one that is not. Checked against the site and the items (see the module documentation);
/// settles the stages of newly covered content types and retires the grants of removed moves,
/// in the change's transaction; audited [`SET_UPDATE`].
pub async fn save(
    ctx: &AppContext,
    actor: &Actor,
    set: StageSet,
    create: bool,
) -> Result<StageSet> {
    set.problems().into_result()?;
    let name = set.document_name();
    let lock = ctx.governance.lock().await?;
    lock.require(actor, STAGES_ADMINISTER).await?;
    let mut sets = stored_sets(&lock, ctx).await?;
    let before = sets.remove(set.name.as_str());
    match (&before, create) {
        (Some(_), true) => return Err(Error::invalid("name", msg!("kernel-stages-set-name-used"))),
        (None, false) => return Err(Error::not_found("stage set")),
        _ => {}
    }
    if create && sets.len() >= MAX_SETS {
        return Err(Error::invalid(
            "name",
            msg!("kernel-stages-too-many-sets", max = MAX_SETS),
        ));
    }
    let subtypes: BTreeSet<Identifier> = ctx
        .subtypes
        .on(lock.db())
        .list(&Identifier::new(STAGED_TYPE)?)
        .await?
        .into_iter()
        .map(|subtype| subtype.name)
        .collect();
    let others: Vec<StageSet> = sets.into_values().collect();
    let mut errors = site_problems(&set, &others, |subtype| subtypes.contains(subtype));
    merge(
        &mut errors,
        change_problems(&lock.db(), before.as_ref(), Some(&set)).await?,
    );
    errors.into_result()?;
    let config = ctx.config.on(lock.db());
    config
        .set(&name, &serde_json::to_value(&set).map_err(Error::internal)?)
        .await?;
    drop(config);
    settle(&lock.db(), &set).await?;
    lock.record(
        actor,
        SET_UPDATE,
        AuditTarget::config(&name),
        json!({ "before": before, "after": set }),
    )
    .await?;
    let retired = retired_moves(before.as_ref(), Some(&set));
    if !retired.is_empty() {
        lock.revoke_retired(
            actor,
            |permission| retired.contains(permission),
            "move removed from its stage set",
        )
        .await?;
    }
    lock.release().await?;
    ctx.stages.sets().await?;
    Ok(set)
}

/// Delete stage set `name` as `actor`, refused while one of its stages is in use or one of its
/// content types has pending versions; retires its move permissions' grants; audited
/// [`SET_DELETE`].
pub async fn delete(ctx: &AppContext, actor: &Actor, name: &str) -> Result<()> {
    let name = Identifier::new(name).map_err(|_| Error::not_found("stage set"))?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, STAGES_ADMINISTER).await?;
    let Some(before) = stored_sets(&lock, ctx).await?.remove(name.as_str()) else {
        return Err(Error::not_found("stage set"));
    };
    change_problems(&lock.db(), Some(&before), None)
        .await?
        .into_result()?;
    let document = before.document_name();
    let config = ctx.config.on(lock.db());
    let summary = json!({ "before": before });
    let summary =
        crate::language::configuration::recorded_with(&config, &document, summary).await?;
    config.delete(&document).await?;
    drop(config);
    lock.record(actor, SET_DELETE, AuditTarget::config(&document), summary)
        .await?;
    let retired = retired_moves(Some(&before), None);
    if !retired.is_empty() {
        lock.revoke_retired(
            actor,
            |permission| retired.contains(permission),
            "stage set deleted",
        )
        .await?;
    }
    lock.release().await?;
    ctx.stages.sets().await?;
    Ok(())
}

fn sets_in(documents: &BTreeMap<String, Value>) -> BTreeMap<String, StageSet> {
    documents
        .iter()
        .filter(|(name, _)| name.starts_with(DOCUMENT_PREFIX))
        // Malformed documents are refused by the schema with their own message.
        .filter_map(|(name, data)| parse(name, data).ok())
        .map(|set| (set.name.to_string(), set))
        .collect()
}

/// A configuration import's stage sets, decided on what the store will hold (`after`):
/// against the content types it will hold, each other, and the items in the database (on
/// `db`, the gate's connection) — the same checks as [`save`] and [`delete`].
pub(crate) async fn check_import(
    db: &Db,
    after: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> Result<()> {
    let mut errors = ValidationErrors::new();
    let (before, now) = (sets_in(stored), sets_in(after));
    let all: Vec<StageSet> = now.values().cloned().collect();
    let content = Identifier::new(STAGED_TYPE)?;
    let subtype_exists =
        |subtype: &Identifier| after.contains_key(&Subtype::config_name(&content, subtype));
    if now.len() > MAX_SETS {
        errors.add(
            DOCUMENT_PREFIX.trim_end_matches('.'),
            msg!("kernel-stages-too-many-sets", max = MAX_SETS),
        );
    }
    let names: BTreeSet<&String> = before.keys().chain(now.keys()).collect();
    for name in names {
        let (old, new) = (before.get(name), now.get(name));
        let mut problems = match new {
            Some(set) => site_problems(set, &all, subtype_exists),
            None => ValidationErrors::new(),
        };
        merge(&mut problems, change_problems(db, old, new).await?);
        for (key, messages) in problems.iter() {
            for message in messages {
                errors.add(
                    format!("{DOCUMENT_PREFIX}{name}"),
                    msg!("kernel-problem-at", key = key, problem = message.current()),
                );
            }
        }
    }
    errors
        .into_result()
        .map_err(crate::config_transfer::on_archive)
}

/// After an import was written (under the lock, in its transaction): settle the stages of the
/// content types the imported sets cover, and retire the grants of the moves it removed.
pub(crate) async fn after_import(
    lock: &GovernanceLock,
    actor: &Actor,
    after: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> Result<()> {
    let (before, now) = (sets_in(stored), sets_in(after));
    let mut retired = BTreeSet::new();
    for (name, set) in &now {
        if before.get(name) != Some(set) {
            settle(&lock.db(), set).await?;
        }
    }
    for (name, old) in &before {
        retired.extend(retired_moves(Some(old), now.get(name)));
    }
    if !retired.is_empty() {
        lock.revoke_retired(
            actor,
            |permission| retired.contains(permission),
            "move removed by a configuration import",
        )
        .await?;
    }
    Ok(())
}

fn merge(errors: &mut ValidationErrors, other: ValidationErrors) {
    for (key, messages) in other.iter() {
        for message in messages {
            errors.add(key, message.clone());
        }
    }
}
