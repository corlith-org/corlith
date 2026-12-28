//! **The record of content saves** (forty-first review, content tools: the four conditions of
//! recording a save as a revision rather than an audit record; forty-second review AI1–AI4,
//! AI7, AI9, AI15).
//!
//! 1. **Who made each revision** is set here, by the save pipeline, from the actor that saves —
//!    never from the save's input: [`meta`] attributes every revision the kernel writes
//!    ([`corlith_entity::Attribution`]: the actor's kind, its token, its front, its source, the
//!    tool), and the revision's time is the database's ([`corlith_entity::chain`]).
//! 2. **Revisions are append-only for every tool**, and whatever destroys revisions — an item's
//!    deletion (and what a `cascade` reference deletes with it), the card revision trim — has
//!    **one** audit record per item: the item, how many revisions went and the newest one's hash.
//!    It is written **at the sink**: [`ContentRecords`], a before-commit step of every entity
//!    storage, writes it in the destroying transaction itself, whoever called (forty-second review
//!    AI2: never opt-in, never silently skipped). Who made the change is the actor the caller
//!    handed over ([`recording`], or the author of a tool's save), else it is recorded as unknown
//!    (the system, from work no request carried).
//! 3. **A hash chain per item** ([`corlith_entity::chain`]), ordered by each revision's place in
//!    it (never an instance's clock: AI4), checked by `corlith audit verify --content`
//!    ([`verify`]).
//! 4. **The audit chain anchors the item chains**: a compact record (the item, the revision, its
//!    hash; no title, no stage, no field value) whenever an item's published state changes other
//!    than by a stage move — written at the sink too, for every writer: the content form, the web
//!    API, a tool, a translation, a plugin's host call (AI9) —; and a record of every item's
//!    chain head (`content.heads`, [`anchor_heads`]): the check compares each item with both
//!    (AI1).
//!
//! **The records wait in the change's own transaction** (forty-second review AI3): each is a
//! follow-up written in the entity transaction (`crate::paths` follow-ups, kind `record`), which
//! commits with the change or not at all, and is carried into the audit log under the gate by
//! this process's runner, at every start and every minute by the scheduled job — never by the
//! request that made the change, so a client that goes away, a crash or a busy gate after the
//! commit loses nothing and holds no request.

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use corlith_auth::Principal;
use corlith_core::{Error, Result};
use corlith_db::Tx;
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_entity::chain::{Anchors, Break, Link};
use corlith_entity::{BeforeCommit, Deleting, RevisionMeta, Written};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{self, Actor, AuditQuery, Recorded, actions};

/// The revision metadata of a save `principal` makes, with `log`: attributed to who makes it
/// ([`governance::author_of`]: the author the caller handed over, else the request's actor).
pub(crate) fn meta(principal: &Principal, log: impl Into<String>) -> RevisionMeta {
    let mut log = log.into();
    if let Ok(plugin) = THROUGH.try_with(Clone::clone) {
        log = format!("{log} (through plugin {plugin})")
            .trim_start()
            .to_owned();
    }
    RevisionMeta::new(principal.user_id(), log).by(governance::author_of(principal).attribution())
}

tokio::task_local! {
    /// The package through which a person makes this task's saves ([`through`]).
    static THROUGH: corlith_core::Identifier;
}

/// Run `work` — saves a person makes through `plugin` — so that each revision's log, which its
/// hash covers, names the package beside its author.
pub(crate) async fn through<F>(plugin: &corlith_core::Identifier, work: F) -> F::Output
where
    F: std::future::Future,
{
    THROUGH.scope(plugin.clone(), work).await
}

/// What destroyed revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    /// The item was deleted.
    Deleted,
    /// Its oldest revisions were trimmed (the card revision trim).
    Trimmed,
}

tokio::task_local! {
    /// Who makes the destructions of revisions this task's transactions make ([`recording`]).
    static RECORDER: Recorded;
}

/// Run `work` — a deletion, a card save — with `actor` as who makes the destructions of
/// revisions it causes: what their records name. Without it they are still recorded, as made by
/// no one known ([`Recorded::unknown`]).
pub(crate) async fn recording<T, F>(actor: &Actor, work: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    RECORDER.scope(actor.recorded(), work).await
}

/// Who makes the change this task's transaction is making: the actor handed over
/// ([`recording`]), else the author of a tool's save ([`governance::authoring`]), else no one
/// known.
fn recorder() -> Recorded {
    RECORDER
        .try_with(Clone::clone)
        .ok()
        .or_else(governance::current_author)
        .unwrap_or_else(Recorded::unknown)
}

/// Record, inside the transaction that does it, that `revisions` of `item` are destroyed:
/// read the newest one's hash first (the highest place in the item's chain, else the newest by
/// id for revisions written before places existed). **Unconditional** (forty-second review AI2):
/// the record is written in the destroying transaction whoever called, so no path destroys
/// revisions unrecorded.
pub(crate) async fn destroying(
    tx: &mut Tx,
    item: Uuid,
    revisions: &[Uuid],
    cause: Cause,
) -> Result<()> {
    if revisions.is_empty() {
        return Ok(());
    }
    let newest: Option<(Option<String>,)> = tx
        .fetch_optional(
            &Query::select()
                .column("hash")
                .from("entity_revisions")
                .and_where(Expr::col("id").is_in(revisions.iter().copied()))
                .order_by_expr(Expr::col("seq").is_null(), Order::Asc)
                .order_by("seq", Order::Desc)
                .order_by("id", Order::Desc)
                .limit(1)
                .to_owned(),
        )
        .await?;
    let action = match cause {
        Cause::Deleted => actions::CONTENT_DELETE,
        Cause::Trimmed => actions::CONTENT_REVISIONS_TRIM,
    };
    let mut summary = json!({
        "item": item,
        "revisions": u64::try_from(revisions.len()).unwrap_or(u64::MAX),
        "newest_hash": newest.and_then(|(hash,)| hash),
    });
    // A trim names every revision it cut: the check excuses an anchor's revision only when a
    // trim of the item cut that very revision (forty-third review AJ2).
    if cause == Cause::Trimmed {
        summary["destroyed"] = json!(revisions);
    }
    crate::paths::record_content(tx, action, item, summary, &recorder()).await
}

/// The kernel's part of every entity transaction (a before-commit step of every entity
/// storage): one record per item whose revisions it destroys ([`destroying`]), and one per
/// item whose published state it changes other than by a stage move — the item, its revision
/// and the revision's hash, made by whoever the revision says made it (forty-second review AI9:
/// at the sink, for every writer). `wake` tells this process's runner that records wait, once they
/// are committed.
#[derive(Debug, Clone)]
pub(crate) struct ContentRecords {
    pub wake: crate::paths::FollowUpWake,
}

#[async_trait]
impl BeforeCommit for ContentRecords {
    async fn run(&self, tx: &mut Tx, written: &[Written]) -> Result<()> {
        let mut recorded = false;
        for write in written.iter().filter(|write| !write.pending) {
            let Some(revision) = corlith_entity::revision_in(tx, write.revision_id).await? else {
                continue;
            };
            // A stage move is recorded by the move itself. Only the engine's own write is
            // left to it: an item whose type has no stages any more keeps the stage it had,
            // and publishing it is recorded here (forty-third review AJ16).
            if revision.stage.is_some()
                && crate::stages::writing_in_stage(write.entity_id, revision.parent_id.is_none())
            {
                continue;
            }
            let before = match revision.parent_id {
                Some(parent) => corlith_entity::revision_in(tx, parent)
                    .await?
                    .is_some_and(|parent| parent.status),
                None => false,
            };
            if before == revision.status {
                continue;
            }
            let action = if revision.status {
                actions::CONTENT_PUBLISH
            } else {
                actions::CONTENT_UNPUBLISH
            };
            let by = revision
                .attribution
                .as_ref()
                .map_or_else(Recorded::unknown, |attribution| {
                    Recorded::of_revision(attribution, revision.author_id)
                });
            crate::paths::record_content(
                tx,
                action,
                write.entity_id,
                json!({
                    "item": write.entity_id,
                    "revision": revision.id,
                    "hash": revision.hash,
                }),
                &by,
            )
            .await?;
            recorded = true;
        }
        if recorded {
            self.wake.wake_after(tx);
        }
        Ok(())
    }

    async fn deleting(&self, tx: &mut Tx, deleting: &[Deleting]) -> Result<()> {
        for item in deleting {
            destroying(tx, item.entity_id, &item.revisions, Cause::Deleted).await?;
        }
        if deleting.iter().any(|item| !item.revisions.is_empty()) {
            self.wake.wake_after(tx);
        }
        Ok(())
    }
}

/// Carry every content record waiting into the audit log now (what the runner does after each
/// change; the content check and tests ask for it before they read the log).
pub async fn carry_out(ctx: &AppContext) -> Result<()> {
    crate::paths::carry_out_follow_ups(ctx).await
}

/// Carry waiting content record `row`, of an action this version does not know, as invalid: the
/// operator's way out of a record stuck for ever (forty-fifth review AL10;
/// `corlith audit carry-unknown`). Refused for anyone but the operator, for a row of a known
/// action, for one that has not waited ten minutes yet and, unless `cut`, for one too long to be
/// carried whole (forty-seventh review AN10).
pub async fn carry_unknown(ctx: &AppContext, actor: &Actor, row: Uuid, cut: bool) -> Result<()> {
    crate::paths::carry_unknown(ctx, actor, row, cut).await
}

/// What [`carry_unknown`] would carry for `row`, to show the operator first; nothing is changed.
pub async fn unknown_record(
    ctx: &AppContext,
    actor: &Actor,
    row: Uuid,
) -> Result<crate::paths::UnknownRecord> {
    crate::paths::unknown_record(ctx, actor, row).await
}

/// The content records waiting in the change's own transaction to be carried into the audit log
/// (forty-second review AI3). Records of an item's address and page metadata wait here too.
pub const RECORDS_TABLE: &str = "content_records";

/// The table of recorded chain heads: one row per item per anchor (`content.heads`).
pub const HEADS_TABLE: &str = "content_heads";

/// What `corlith audit verify --content` found.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ContentReport {
    /// Items read.
    pub items: u64,
    /// Revisions read.
    pub revisions: u64,
    /// Revisions written before the chain existed (no hash).
    pub unchained: u64,
    /// Where an item's chain breaks.
    pub breaks: Vec<Break>,
    /// Runs of `content.import` with a record of their start and none of their end: cut short,
    /// or still running. The run and when it started.
    pub unfinished_imports: Vec<(Uuid, String)>,
    /// Runs of `content.import` whose record does not give the digest of the revisions it
    /// names: what the run wrote was changed since.
    pub changed_imports: Vec<Uuid>,
    /// The latest record of the chain heads, if one was taken: its id and when.
    pub heads: Option<(Uuid, String)>,
    /// How many records of the chain heads were checked (every one: forty-third review AJ1).
    pub anchors: u64,
    /// The rows of a heads record do not give its digest: the table was changed.
    pub heads_changed: bool,
    /// Content records waiting longer than the follow-ups' bound to reach the audit log: they
    /// count as recorded no longer, and the check fails on them (forty-third review AJ4).
    pub stuck_records: u64,
    /// No record of the chain heads exists yet, so no baseline: revisions without a hash and the
    /// heads were not checked against one.
    pub no_baseline: bool,
}

/// Items read per batch.
const BATCH: u64 = 200;

/// One item's head as an anchor records it: its newest revision (the highest place in its chain,
/// else the newest by id), that revision's hash, and how many of its revisions have no hash.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Head {
    revision: Option<Uuid>,
    hash: Option<String>,
    unhashed: i64,
}

/// An item's revisions in the order of its chain: those without a place first, by id (written
/// before places existed), then by place (forty-second review AI4: never by an instance's clock).
fn in_chain_order(revisions: &mut [corlith_entity::Revision]) {
    revisions.sort_by_key(|revision| (revision.seq.is_some(), revision.seq, revision.id));
}

fn head_of(revisions: &[corlith_entity::Revision]) -> Head {
    let newest = revisions.last();
    Head {
        revision: newest.map(|revision| revision.id),
        hash: newest.and_then(|revision| revision.hash.clone()),
        unhashed: i64::try_from(revisions.iter().filter(|r| r.hash.is_none()).count())
            .unwrap_or(i64::MAX),
    }
}

/// The digest a heads record carries: SHA-256 over its rows, sorted by item.
fn heads_digest(heads: &BTreeMap<Uuid, Head>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"corlith.content-heads.1\n");
    for (item, head) in heads {
        hasher.update(
            format!(
                "{item}|{}|{}|{}\n",
                head.revision.map(|id| id.to_string()).unwrap_or_default(),
                head.hash.as_deref().unwrap_or_default(),
                head.unhashed
            )
            .as_bytes(),
        );
    }
    hex::encode(hasher.finalize())
}

/// The digest a `completed` record of `content.import` carries over every (item, revision,
/// hash) its run wrote.
fn import_digest<'a>(written: impl Iterator<Item = (Uuid, Uuid, &'a str)>) -> String {
    use sha2::{Digest, Sha256};
    let mut lines: Vec<String> = written
        .map(|(item, revision, hash)| format!("{item}|{revision}|{hash}\n"))
        .collect();
    lines.sort();
    let mut hasher = Sha256::new();
    hasher.update(b"corlith.content-import.1\n");
    for line in &lines {
        hasher.update(line.as_bytes());
    }
    hex::encode(hasher.finalize())
}

/// What the records of `content.import` show of its runs: those with a `started` record and no
/// `completed` one, and those whose `completed` record does not give the digest of the revisions
/// it names (forty-fifth review AL3). A run that names a revision that is no longer there is not
/// compared: what may be gone is the chains' to say.
async fn import_runs(ctx: &AppContext, report: &mut ContentReport) -> Result<()> {
    let records = records_of(ctx, actions::CONTENT_IMPORT).await?;
    let run = |summary: &Value| {
        summary["run"]
            .as_str()
            .and_then(|id| Uuid::try_parse(id).ok())
    };
    let ended: BTreeSet<Uuid> = records
        .iter()
        .filter(|record| record.summary["phase"] == "completed")
        .filter_map(|record| run(&record.summary))
        .collect();
    for record in &records {
        let Some(run) = run(&record.summary) else {
            continue;
        };
        if record.summary["phase"] == "started" {
            if !ended.contains(&run) {
                report
                    .unfinished_imports
                    .push((run, record.at.to_rfc3339()));
            }
            continue;
        }
        let Some(named) = record.summary["revision_ids"].as_array() else {
            continue;
        };
        let named: Vec<Uuid> = named
            .iter()
            .filter_map(|id| id.as_str().and_then(|id| Uuid::try_parse(id).ok()))
            .collect();
        let mut rows: Vec<(Uuid, Uuid, Option<String>)> = Vec::new();
        for chunk in named.chunks(500) {
            rows.extend(
                ctx.db
                    .fetch_all::<(Uuid, Uuid, Option<String>)>(
                        &Query::select()
                            .columns(["entity_id", "id", "hash"])
                            .from("entity_revisions")
                            .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                            .to_owned(),
                    )
                    .await?,
            );
        }
        if rows.len() != named.len() {
            continue;
        }
        let digest =
            import_digest(rows.iter().map(|(item, revision, hash)| {
                (*item, *revision, hash.as_deref().unwrap_or_default())
            }));
        if record.summary["digest"].as_str() != Some(&digest) {
            report.changed_imports.push(run);
        }
    }
    Ok(())
}

/// **Record a run of `content.import`** (forty-first review, the record of a content save,
/// condition 4; forty-fifth review AL3): an audit record through the gate as `actor` (who needs
/// [`crate::content_files::CONTENT_FILES`] under its lock), twice per run — `started` before
/// anything is written (so a run cut short, a crash included, leaves a `started` record with no
/// `completed` one), and `completed` after the last save, also when a save failed part way — each
/// naming the run. The `completed` record carries what was done: `summary` (the counts of what
/// was saved), the menus changed, the id of every revision written and a digest over every (item,
/// revision, hash) of `written`, read back from the stored revisions, so the digest can be
/// recomputed from the revisions the record names. Each revision stays recorded on its own as
/// made by the run's tool.
pub(crate) async fn record_import(
    ctx: &AppContext,
    actor: &Actor,
    run: Uuid,
    (written, menus): (&[(Uuid, Uuid)], &[String]),
    mut summary: Value,
) -> Result<()> {
    let mut hashes = BTreeMap::new();
    for chunk in written.chunks(500) {
        let rows: Vec<(Uuid, Option<String>)> = ctx
            .db
            .fetch_all(
                &Query::select()
                    .columns(["id", "hash"])
                    .from("entity_revisions")
                    .and_where(Expr::col("id").is_in(chunk.iter().map(|(_, revision)| *revision)))
                    .to_owned(),
            )
            .await?;
        hashes.extend(rows);
    }
    let digest = import_digest(written.iter().map(|(item, revision)| {
        let hash = hashes.get(revision).and_then(Option::as_deref);
        (*item, *revision, hash.unwrap_or_default())
    }));
    let mut revisions: Vec<String> = written
        .iter()
        .map(|(_, revision)| revision.to_string())
        .collect();
    revisions.sort();
    if let Some(fields) = summary.as_object_mut() {
        fields.insert("run".to_owned(), json!(run));
        fields.insert("revisions".to_owned(), json!(written.len()));
        fields.insert("revision_ids".to_owned(), json!(revisions));
        fields.insert("menus".to_owned(), json!(menus));
        fields.insert("digest".to_owned(), json!(digest));
    }
    record_content_files(ctx, actor, actions::CONTENT_IMPORT, "import", summary).await
}

/// **Record a run of `content.export`** (forty-fifth review AL4): a bulk read past every view
/// check — unpublished items and values access hides included — recorded through the gate as
/// `actor` with `summary` (its counts).
pub(crate) async fn record_export(ctx: &AppContext, actor: &Actor, summary: Value) -> Result<()> {
    record_content_files(ctx, actor, actions::CONTENT_EXPORT, "export", summary).await
}

/// One record of the content file tools, through the gate as `actor`, who needs
/// [`crate::content_files::CONTENT_FILES`] under its lock.
async fn record_content_files(
    ctx: &AppContext,
    actor: &Actor,
    action: governance::AuditAction,
    what: &str,
    summary: Value,
) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, crate::content_files::CONTENT_FILES)
        .await?;
    lock.record(
        actor,
        action,
        governance::Target::of("content", what),
        summary,
    )
    .await?;
    lock.release().await
}

/// Every item id (with its current and pending revision and its entity type), in batches of
/// [`BATCH`].
async fn item_batches(
    ctx: &AppContext,
    after: Uuid,
) -> Result<Vec<(Uuid, Uuid, Option<Uuid>, String)>> {
    ctx.db
        .fetch_all(
            &Query::select()
                .columns(["id", "revision_id", "pending_revision_id", "entity_type"])
                .from("entities")
                .and_where(Expr::col("id").gt(after))
                .order_by("id", Order::Asc)
                .limit(BATCH)
                .to_owned(),
        )
        .await
}

/// **Record every item's chain head** (forty-second review AI1, AI7): one row per item in
/// [`HEADS_TABLE`] — its newest revision, that revision's hash and how many of its revisions have
/// no hash — and one audit record `content.heads` with their count and digest, which the content
/// check compares every item with: a history rewritten with recomputed hashes, or cut at its
/// tail, before this record no longer matches it. The first one is the baseline the check holds
/// revisions without a hash to. Taken at the start when none exists, and daily by the scheduled
/// job ([`AnchorHeads`]). Returns the anchor's id.
pub async fn anchor_heads(ctx: &AppContext) -> Result<Uuid> {
    let anchor = Uuid::now_v7();
    let mut heads = BTreeMap::new();
    let mut after = Uuid::nil();
    loop {
        let items = item_batches(ctx, after).await?;
        let Some((last, _, _, _)) = items.last() else {
            break;
        };
        after = *last;
        for (item, _, _, _) in items {
            let mut revisions = ctx.entities.revisions(item).await?;
            in_chain_order(&mut revisions);
            heads.insert(item, head_of(&revisions));
        }
    }
    for chunk in heads.iter().collect::<Vec<_>>().chunks(100) {
        let mut insert = Query::insert();
        insert.into_table(HEADS_TABLE).columns([
            "anchor_id",
            "item",
            "revision_id",
            "hash",
            "unhashed",
        ]);
        for (item, head) in chunk {
            insert
                .values([
                    anchor.into(),
                    (**item).into(),
                    head.revision.into(),
                    head.hash.clone().into(),
                    head.unhashed.into(),
                ])
                .map_err(Error::internal)?;
        }
        ctx.db.execute(&insert).await?;
    }
    // Rows without their record are never read: the record is written last.
    let lock = ctx.governance.lock_for_records().await?;
    let recorded = lock
        .record(
            &Actor::system(),
            actions::CONTENT_HEADS,
            governance::Target::of("content", "heads"),
            json!({
                "anchor": anchor,
                "items": heads.len(),
                "digest": heads_digest(&heads),
            }),
        )
        .await;
    match recorded {
        Ok(()) => lock.release().await?,
        Err(error) => return Err(lock.abandon(error).await),
    }
    Ok(anchor)
}

/// At the start: the baseline, when no record of the chain heads exists yet (the first start of
/// a version that records them). A failure is logged and left to the scheduled job.
pub(crate) async fn anchor_at_start(ctx: &AppContext) {
    match heads_records(ctx).await {
        Ok(records) if records.is_empty() => {
            if let Err(error) = anchor_heads(ctx).await {
                tracing::error!(%error, "could not record the content chains' heads; the scheduled job tries again");
            }
        }
        Ok(_) => {}
        Err(error) => tracing::error!(%error, "could not read the content chains' heads"),
    }
}

/// The scheduled job recording every item's chain head (daily: [`anchor_heads`]).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct AnchorHeads {}

impl crate::jobs::Job for AnchorHeads {
    const TYPE: &'static str = "content.anchor_heads";

    fn summary(&self) -> Value {
        json!({ "job": Self::TYPE })
    }
}

/// How often [`AnchorHeads`] runs.
pub(crate) const ANCHOR_PERIOD: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// Every audit record of `action`, oldest first.
async fn records_of(
    ctx: &AppContext,
    action: governance::AuditAction,
) -> Result<Vec<governance::AuditEntry>> {
    let mut out = Vec::new();
    let mut offset = 0;
    loop {
        let page = governance::audit_log(
            ctx,
            &AuditQuery {
                action: Some(action.name().to_owned()),
                limit: 500,
                offset,
                ..AuditQuery::default()
            },
        )
        .await?;
        let count = page.entries.len();
        out.extend(page.entries);
        if count < 500 {
            break;
        }
        offset += 500;
    }
    out.reverse();
    Ok(out)
}

/// The `content.heads` records, oldest first: (anchor, digest, when).
async fn heads_records(ctx: &AppContext) -> Result<Vec<(Uuid, String, String)>> {
    Ok(records_of(ctx, actions::CONTENT_HEADS)
        .await?
        .into_iter()
        .filter(|entry| entry.seq.is_some())
        .filter_map(|entry| {
            let anchor = Uuid::try_parse(entry.summary["anchor"].as_str()?).ok()?;
            let digest = entry.summary["digest"].as_str()?.to_owned();
            Some((anchor, digest, entry.at.to_rfc3339()))
        })
        .collect())
}

/// The rows of anchor `anchor`.
async fn heads_of(ctx: &AppContext, anchor: Uuid) -> Result<BTreeMap<Uuid, Head>> {
    let rows: Vec<(Uuid, Option<Uuid>, Option<String>, i64)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["item", "revision_id", "hash", "unhashed"])
                .from(HEADS_TABLE)
                .and_where(Expr::col("anchor_id").eq(anchor))
                .to_owned(),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|(item, revision, hash, unhashed)| {
            (
                item,
                Head {
                    revision,
                    hash,
                    unhashed,
                },
            )
        })
        .collect())
}

/// What the audit log (and the records still waiting to reach it) says of the items.
#[derive(Debug, Default)]
struct Logged {
    /// Hashes a history may start from: the newest destroyed revision of each deletion.
    anchors: Anchors,
    /// The same, of each trim: a history may start from one only for a type that trims
    /// ([`TRIMMED_TYPES`]; forty-third review AJ2).
    trim_anchors: Anchors,
    /// The revisions each trim of an item cut, by item: the only revisions an anchor may name
    /// and the chain miss, for a type that trims.
    trimmed: BTreeMap<Uuid, BTreeSet<Uuid>>,
    /// Records waiting longer than the follow-ups' bound: counted as recorded no longer.
    stuck: u64,
    /// Items whose deletion is recorded.
    deleted: BTreeSet<Uuid>,
    /// Revisions a publication or an unpublication names, with their hash, by item.
    published: BTreeMap<Uuid, Vec<(Uuid, String)>>,
}

impl Logged {
    fn note(&mut self, action: &str, item: Uuid, summary: &Value) {
        let hash = |key: &str| summary[key].as_str().map(str::to_owned);
        if action == actions::CONTENT_DELETE.name() {
            if let Some(newest) = hash("newest_hash") {
                self.anchors.entry(item).or_default().insert(newest);
            }
            self.deleted.insert(item);
        } else if action == actions::CONTENT_REVISIONS_TRIM.name() {
            if let Some(newest) = hash("newest_hash") {
                self.trim_anchors.entry(item).or_default().insert(newest);
            }
            let cut = summary["destroyed"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().and_then(|id| Uuid::try_parse(id).ok()));
            self.trimmed.entry(item).or_default().extend(cut);
        } else if action == actions::CONTENT_PUBLISH.name()
            || action == actions::CONTENT_UNPUBLISH.name()
        {
            let revision = summary["revision"]
                .as_str()
                .and_then(|id| Uuid::try_parse(id).ok());
            if let (Some(revision), Some(hash)) = (revision, hash("hash")) {
                self.published
                    .entry(item)
                    .or_default()
                    .push((revision, hash));
            }
        }
    }
}

async fn recorded(ctx: &AppContext) -> Result<Logged> {
    let mut found = Logged::default();
    for action in [
        actions::CONTENT_REVISIONS_TRIM,
        actions::CONTENT_DELETE,
        actions::CONTENT_PUBLISH,
        actions::CONTENT_UNPUBLISH,
    ] {
        for entry in records_of(ctx, action).await? {
            if let Some(item) = entry.summary["item"]
                .as_str()
                .and_then(|id| Uuid::try_parse(id).ok())
            {
                found.note(action.name(), item, &entry.summary);
            }
        }
    }
    // A record written with its change and not carried into the log yet is recorded
    // (forty-second review AI15) — while it is young: one waiting longer than the follow-ups'
    // bound excuses nothing and fails the check (forty-third review AJ2, AJ4).
    for (action, item, summary, young) in crate::paths::waiting_records(&ctx.db).await? {
        if young {
            found.note(&action, item, &summary);
        } else {
            found.stuck += 1;
        }
    }
    Ok(found)
}

/// The entity types whose revisions are trimmed (the card revision trim): a trim record of any
/// other item excuses nothing.
const TRIMMED_TYPES: [&str; 1] = [crate::cards::CARD];

/// The breaks of item `item` of `entity_type` (whose row names `named`), its revisions read now,
/// against `found` and every record of the chain heads (`heads`, oldest first; the first is the
/// baseline).
async fn item_breaks(
    ctx: &AppContext,
    (item, entity_type): (Uuid, &str),
    named: &[Uuid],
    found: &Logged,
    heads: &[BTreeMap<Uuid, Head>],
    report: Option<&mut ContentReport>,
) -> Result<Vec<Break>> {
    let baseline = heads.first();
    let trims = TRIMMED_TYPES.contains(&entity_type);
    let mut revisions = ctx.entities.revisions(item).await?;
    in_chain_order(&mut revisions);
    let mut links = Vec::with_capacity(revisions.len());
    for revision in &revisions {
        links.push(Link {
            id: revision.id,
            hash: revision.hash.clone(),
            previous_hash: revision.previous_hash.clone(),
            computed: revision.hashed()?,
        });
    }
    if let Some(report) = report {
        report.revisions += links.len() as u64;
        report.unchained += links.iter().filter(|link| link.hash.is_none()).count() as u64;
    }
    let mut starts: BTreeSet<String> = found.anchors.get(&item).cloned().unwrap_or_default();
    if trims {
        starts.extend(found.trim_anchors.get(&item).cloned().unwrap_or_default());
    }
    let mut breaks = corlith_entity::chain::verify_item(item, &links, Some(&starts), named);
    let broken = |revision: Uuid, problem| Break {
        item,
        revision,
        problem,
    };
    // AI7: no more revisions without a hash than the baseline found (none for an item made after
    // it).
    if let Some(baseline) = baseline {
        let allowed = baseline.get(&item).map_or(0, |head| head.unhashed);
        let unhashed: Vec<&Link> = links.iter().filter(|link| link.hash.is_none()).collect();
        if i64::try_from(unhashed.len()).unwrap_or(i64::MAX) > allowed
            && let Some(first) = unhashed.first()
        {
            breaks.push(broken(first.id, corlith_entity::chain::Problem::Downgraded));
        }
    }
    // AI1, AJ1: what the audit log names must be there with its hash — the head **every**
    // record of the chain heads took, and every publication — unless a recorded trim of a type
    // that trims cut that very revision (AJ2). A rewrite re-anchored later still contradicts the
    // anchors before it.
    let holds = |revision: Uuid, hash: &str| {
        links.iter().any(|link| {
            link.id == revision
                && link.hash.as_deref() == Some(hash)
                && link.computed.as_deref() == Some(hash)
        })
    };
    let mut named_by_log: Vec<(Uuid, String)> =
        found.published.get(&item).cloned().unwrap_or_default();
    for anchor in heads {
        if let Some(head) = anchor.get(&item)
            && let (Some(revision), Some(hash)) = (head.revision, head.hash.clone())
        {
            named_by_log.push((revision, hash));
        }
    }
    let cut = |revision: Uuid| {
        trims
            && found
                .trimmed
                .get(&item)
                .is_some_and(|cut| cut.contains(&revision))
    };
    let mut seen = BTreeSet::new();
    for (revision, hash) in named_by_log {
        if seen.insert((revision, hash.clone())) && !holds(revision, &hash) && !cut(revision) {
            breaks.push(broken(revision, corlith_entity::chain::Problem::Unanchored));
        }
    }
    Ok(breaks)
}

/// **Verify every item's chain of revisions** ([`corlith_entity::chain::verify_item`]) against
/// what the audit log records of it (forty-second review AI1, AI4, AI7, AI15): the hashes a
/// history may start from (recorded destructions), the revisions publications and
/// unpublications name, the latest recorded chain heads ([`anchor_heads`]) — whose rows must give
/// the record's digest — and the baseline the first one took of revisions without a hash. An
/// item the heads or a publication name that is gone needs a recorded deletion. Records written
/// with their change and not carried into the log yet count as recorded. No lock is taken: an
/// item that breaks is read again once before it is reported, so a change made meanwhile is not
/// reported as tampering.
pub async fn verify(ctx: &AppContext) -> Result<ContentReport> {
    let found = recorded(ctx).await?;
    let anchors = heads_records(ctx).await?;
    let mut report = ContentReport {
        stuck_records: found.stuck,
        ..ContentReport::default()
    };
    import_runs(ctx, &mut report).await?;
    // Every record of the chain heads, each held to its digest (AJ1, AJ12: the baseline's rows
    // too, whatever came after it).
    let mut heads = Vec::with_capacity(anchors.len());
    for (anchor, digest, at) in &anchors {
        let rows = heads_of(ctx, *anchor).await?;
        if heads_digest(&rows) != *digest {
            report.heads_changed = true;
        }
        report.heads = Some((*anchor, at.clone()));
        report.anchors += 1;
        heads.push(rows);
    }
    if anchors.is_empty() {
        report.no_baseline = true;
    }
    if report.heads_changed {
        heads.clear();
    }
    let mut present = BTreeSet::new();
    let mut after = Uuid::nil();
    loop {
        let items = item_batches(ctx, after).await?;
        let Some((last, _, _, _)) = items.last() else {
            break;
        };
        after = *last;
        for (item, current, pending, entity_type) in items {
            report.items += 1;
            present.insert(item);
            let named: Vec<Uuid> = std::iter::once(current).chain(pending).collect();
            let breaks = item_breaks(
                ctx,
                (item, &entity_type),
                &named,
                &found,
                &heads,
                Some(&mut report),
            )
            .await?;
            if breaks.is_empty() {
                continue;
            }
            // Read again once: a change made between the two reads is not tampering.
            let again: Option<(Uuid, Option<Uuid>)> = ctx
                .db
                .fetch_optional(
                    &Query::select()
                        .columns(["revision_id", "pending_revision_id"])
                        .from("entities")
                        .and_where(Expr::col("id").eq(item))
                        .to_owned(),
                )
                .await?;
            let Some((current, pending)) = again else {
                continue;
            };
            let found = recorded(ctx).await?;
            let named: Vec<Uuid> = std::iter::once(current).chain(pending).collect();
            report.breaks.extend(
                item_breaks(ctx, (item, &entity_type), &named, &found, &heads, None).await?,
            );
        }
    }
    // An item the log names that is gone needs a recorded deletion.
    let named_items: BTreeSet<Uuid> = found
        .published
        .keys()
        .copied()
        .chain(heads.iter().flat_map(|rows| rows.keys().copied()))
        .collect();
    for item in named_items {
        if !present.contains(&item) && !found.deleted.contains(&item) {
            let found = recorded(ctx).await?;
            if !found.deleted.contains(&item) {
                report.breaks.push(Break {
                    item,
                    revision: Uuid::nil(),
                    problem: corlith_entity::chain::Problem::DeletedUnrecorded,
                });
            }
        }
    }
    Ok(report)
}
