//! **What imports did**: the runs, the record of every foreign id and what it became, and the
//! messages of each run (ARCHITECTURE "Importers"). The tools that run an import are
//! `crate::tools`' (`import.run`, `import.status`, `import.messages`, `import.rollback`); what is
//! read and how it is mapped is `corlith-import`'s. This module keeps the record and writes
//! nothing else.
//!
//! * **One record per foreign id** ([`RECORDS_TABLE`]): unique by the source, the old site, the
//!   kind and the id, so the same thing is never made twice, whichever file or run names it.
//! * **Written with the save** ([`Records`], a before-commit step of the entity storage, as an
//!   item's stable key is): an item an import makes and the record of it commit together or not
//!   at all. A run killed at any moment leaves no item without its record, and of two runs that
//!   make the same thing at once one fails. A menu link, a redirect and a file are written first
//!   and recorded after; each is found again by what it is (the link's id, the address, the
//!   bytes), so a run killed in between records it on its next time (a file of its owner as one
//!   that was here: whether the import or the owner brought it is not known any more).
//! * **One at a time** ([`Lease`]): of the runs and rollbacks over what came from one site, one
//!   works. It gives a sign of life every few seconds; one that gave none for [`SIGN_LASTS`] was
//!   killed, and its place may be taken. Nothing else tells a killed run from one at work. The
//!   signs are given and judged by the database's clock ([`clock`]), never by a machine's.
//! * **What was written is held to its revision**: a record names the revision the import wrote
//!   last. An item with a later one was changed by someone since: it is neither updated nor
//!   rolled back.

pub mod page;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Timestamp, Tx};
use corlith_entity::{BeforeCommit, Written};
use corlith_import::Kind;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppContext;
use crate::governance::{Actor, AuditAction, GovernanceLock, Target};

pub const RUNS_TABLE: &str = "import_runs";
pub const RECORDS_TABLE: &str = "import_records";
pub const MESSAGES_TABLE: &str = "import_messages";

/// Who may read what imports did, and — on the command line — run one and roll it back
/// (declared by the system module).
pub const IMPORT_ADMINISTER: &str = "import.administer";

/// The most messages kept of one run: past them, only their number.
pub(crate) const MAX_MESSAGES: u64 = 50_000;
/// The longest message, in characters.
const MAX_MESSAGE: usize = 1_000;

/// How a run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// It works, or it was killed ([`Lease`]).
    Running,
    /// Its rollback works, or was killed.
    RollingBack,
    /// It ended with an error.
    Stopped,
    /// It ended at its `--limit`.
    Limited,
    Completed,
    /// Everything it made is gone again.
    RolledBack,
    /// Rolled back, but for what was changed since.
    PartlyRolledBack,
}

impl State {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::RollingBack => "rolling_back",
            Self::Stopped => "stopped",
            Self::Limited => "limited",
            Self::Completed => "completed",
            Self::RolledBack => "rolled_back",
            Self::PartlyRolledBack => "partly_rolled_back",
        }
    }
}

/// A run, as stored.
#[derive(Debug, Clone)]
pub(crate) struct Run {
    pub id: Uuid,
    pub source: String,
    pub site: String,
    pub file: String,
    pub state: String,
    pub counts: Value,
    pub started_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Run {
    /// Whether it works at `now`, the database's time ([`clock`]): it says so, and gave a sign
    /// of life not long ago.
    pub(crate) fn works(&self, now: Timestamp) -> Option<State> {
        [State::Running, State::RollingBack]
            .into_iter()
            .find(|state| state.name() == self.state)
            .filter(|_| age(self.updated_at, now) < SIGN_LASTS)
    }

    /// Refuse to begin beside this run while it works at `now`, the database's time.
    pub(crate) fn refuse_if_alive(&self, now: Timestamp) -> Result<()> {
        match self.works(now) {
            Some(state) => Err(Error::conflict(format!(
                "{} {} of the same site is at work, or was killed less than {} seconds ago. \
                 Nothing was changed. If it was killed, wait that long and try again",
                if state == State::Running {
                    "import"
                } else {
                    "the rollback of import"
                },
                self.id,
                SIGN_LASTS.as_secs()
            ))),
            None => Ok(()),
        }
    }
}

/// The database's time: the one clock every machine that imports into the site shares.
pub(crate) async fn clock(db: &Db) -> Result<Timestamp> {
    let (now,): (Timestamp,) = db
        .fetch_one(&corlith_db::database_clock(db.dialect())?)
        .await?;
    Ok(now)
}

/// How often what works gives a sign of life.
const SIGN_EVERY: Duration = Duration::from_secs(5);
/// How long one lasts: whoever gave none for so long does not work any more.
pub(crate) const SIGN_LASTS: Duration = Duration::from_secs(30);

/// How far `at` is from `now`: a time far ahead (the database's clock was set back) is no sign of
/// life either.
fn age(at: Timestamp, now: Timestamp) -> Duration {
    let away = now.as_datetime() - at.as_datetime();
    away.abs().to_std().unwrap_or(Duration::MAX)
}

/// The right of one run, or one rollback, to work on what came from its site (seventy-first review
/// BL11). It is held by the run's row: whoever holds it moves the row's `updated_at` on every
/// [`SIGN_EVERY`], and only from the value it wrote last, so one that slept through
/// [`SIGN_LASTS`] and lost its place finds that out and ends.
#[derive(Debug)]
pub(crate) struct Lease {
    held: Arc<Held>,
    signs: tokio::task::JoinHandle<()>,
}

#[derive(Debug)]
struct Held {
    db: Db,
    run: Uuid,
    state: State,
    /// The last sign, as the row has it, and when it was given by this process's own timer;
    /// `None` once the place is lost or given up.
    sign: tokio::sync::Mutex<Option<(Timestamp, Instant)>>,
}

impl Held {
    /// Give a sign, with `counts` when they are given. With `end`, the last one.
    async fn give(&self, counts: Option<&Value>, end: Option<State>) -> Result<()> {
        let mut sign = self.sign.lock().await;
        let Some((last, _)) = *sign else {
            return Err(taken());
        };
        let given = Instant::now();
        let now = clock(&self.db).await?;
        let mut update = Query::update()
            .table(RUNS_TABLE)
            .value("state", end.unwrap_or(self.state).name())
            .value("updated_at", now)
            .and_where(Expr::col("id").eq(self.run))
            .and_where(Expr::col("updated_at").eq(last))
            .to_owned();
        if let Some(counts) = counts {
            update.value("counts", counts.clone());
        }
        let ours = self.db.execute(&update).await? > 0;
        *sign = (ours && end.is_none()).then_some((now, given));
        if ours { Ok(()) } else { Err(taken()) }
    }
}

fn taken() -> Error {
    Error::conflict(format!(
        "this import gave no sign of life for {} seconds, and another took its place: it ends \
         here. What it brought is recorded",
        SIGN_LASTS.as_secs()
    ))
}

impl Lease {
    /// Hold run `run`, whose row says `state` since `sign`, given at `given`.
    fn hold(db: Db, run: Uuid, state: State, sign: (Timestamp, Instant)) -> Self {
        let held = Arc::new(Held {
            db,
            run,
            state,
            sign: tokio::sync::Mutex::new(Some(sign)),
        });
        let giving = Arc::clone(&held);
        let signs = tokio::spawn(async move {
            loop {
                tokio::time::sleep(SIGN_EVERY).await;
                match giving.give(None, None).await {
                    Ok(()) => {}
                    Err(Error::Conflict(_)) => return,
                    Err(error) => tracing::warn!(%error, "an import could not give a sign of life"),
                }
            }
        });
        Self { held, signs }
    }

    pub(crate) fn run(&self) -> Uuid {
        self.held.run
    }

    /// Whether the place is held still: asked before each thing that is written.
    pub(crate) async fn check(&self) -> Result<()> {
        let sign = *self.held.sign.lock().await;
        match sign {
            None => Err(taken()),
            Some((_, given)) if given.elapsed() > SIGN_LASTS / 2 => {
                self.held.give(None, None).await
            }
            Some(_) => Ok(()),
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.signs.abort();
    }
}

/// How an item an import brought stands now.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stands {
    /// The revision of its latest version.
    pub revision: Uuid,
    pub published: bool,
    /// The item it is a translation of.
    pub original: Option<Uuid>,
}

/// What begins a run.
#[derive(Debug, Clone)]
pub(crate) struct NewRun {
    pub source: String,
    pub site: String,
    /// The file's name, without its directory.
    pub file: String,
    /// The digest of its bytes.
    pub digest: String,
}

/// What a foreign id became.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub id: Uuid,
    pub kind: String,
    pub foreign_id: String,
    /// What it is here: `item`, `file`, `redirect`, `menu`, `menu_link`.
    pub target_kind: String,
    /// `content/article`, `term/tags`; the menu of a link; empty for the others.
    pub target_type: String,
    pub target: String,
    /// The digest of what was written, to know whether a later file says something else.
    pub digest: String,
    /// The revision the import wrote last, of an item.
    pub revision: Option<Uuid>,
    /// The run that made it.
    pub run: Uuid,
    /// The import made it; else it was here and is used.
    pub made: bool,
}

/// Which foreign id a record is of.
#[derive(Debug, Clone)]
pub(crate) struct Foreign {
    pub source: String,
    pub site: String,
    pub kind: Kind,
    /// As [`corlith_import::foreign_key`] gives it.
    pub id: String,
}

type RecordRow = (
    Uuid,
    String,
    String,
    String,
    String,
    String,
    String,
    Option<Uuid>,
    Uuid,
    bool,
);

const RECORD_COLUMNS: [&str; 10] = [
    "id",
    "kind",
    "foreign_id",
    "target_kind",
    "target_type",
    "target",
    "digest",
    "revision",
    "run_id",
    "made",
];

fn record(row: RecordRow) -> Record {
    let (id, kind, foreign_id, target_kind, target_type, target, digest, revision, run, made) = row;
    Record {
        id,
        kind,
        foreign_id,
        target_kind,
        target_type,
        target,
        digest,
        revision,
        run,
        made,
    }
}

/// The records of `ids` (at most a few hundred), by foreign id.
pub(crate) async fn records(
    db: &Db,
    (source, site): (&str, &str),
    kind: Kind,
    ids: &[String],
) -> Result<BTreeMap<String, Record>> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<RecordRow> = db
        .fetch_all(
            &Query::select()
                .columns(RECORD_COLUMNS)
                .from(RECORDS_TABLE)
                .and_where(Expr::col("source").eq(source))
                .and_where(Expr::col("site").eq(site))
                .and_where(Expr::col("kind").eq(kind.name()))
                .and_where(Expr::col("foreign_id").is_in(ids.iter().map(String::as_str)))
                .to_owned(),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(record)
        .map(|record| (record.foreign_id.clone(), record))
        .collect())
}

/// What run `run` made, of `kind`, after record `after`, newest first: at most `limit`.
pub(crate) async fn made_by(
    db: &Db,
    run: Uuid,
    kind: &str,
    after: Option<Uuid>,
    limit: u64,
) -> Result<Vec<Record>> {
    let mut select = Query::select()
        .columns(RECORD_COLUMNS)
        .from(RECORDS_TABLE)
        .and_where(Expr::col("run_id").eq(run))
        .and_where(Expr::col("kind").eq(kind))
        .order_by("id", Order::Desc)
        .limit(limit)
        .to_owned();
    if let Some(after) = after {
        select.and_where(Expr::col("id").lt(after));
    }
    Ok(db
        .fetch_all::<RecordRow>(&select)
        .await?
        .into_iter()
        .map(record)
        .collect())
}

/// Write `record` of `foreign`, or what it says now when it is stored already.
async fn put(tx: &mut Tx, foreign: &Foreign, record: &Record) -> Result<()> {
    let now = Timestamp::now();
    let changed = tx
        .execute(
            &Query::update()
                .table(RECORDS_TABLE)
                .value("target_kind", record.target_kind.as_str())
                .value("target_type", record.target_type.as_str())
                .value("target", record.target.as_str())
                .value("digest", record.digest.as_str())
                .value("revision", record.revision)
                .value("updated_at", now)
                .and_where(Expr::col("id").eq(record.id))
                .to_owned(),
        )
        .await?;
    if changed > 0 {
        return Ok(());
    }
    // A record of the same foreign id made meanwhile is a conflict, and this write is undone.
    tx.execute(
        &Query::insert()
            .into_table(RECORDS_TABLE)
            .columns([
                "id",
                "source",
                "site",
                "kind",
                "foreign_id",
                "target_kind",
                "target_type",
                "target",
                "digest",
                "revision",
                "run_id",
                "made",
                "created_at",
                "updated_at",
            ])
            .values([
                record.id.into(),
                foreign.source.clone().into(),
                foreign.site.clone().into(),
                foreign.kind.name().into(),
                foreign.id.clone().into(),
                record.target_kind.clone().into(),
                record.target_type.clone().into(),
                record.target.clone().into(),
                record.digest.clone().into(),
                record.revision.into(),
                record.run.into(),
                record.made.into(),
                now.into(),
                now.into(),
            ])
            .map_err(Error::internal)?
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Record what is no item: a file, a redirect, a menu or a link (an item's record is written
/// with its save, by [`recording`]).
pub(crate) async fn remember(db: &Db, foreign: &Foreign, record: &Record) -> Result<()> {
    let mut tx = db.begin_write().await?;
    put(&mut tx, foreign, record).await?;
    tx.commit().await
}

/// Forget record `id`: what it named is gone.
pub(crate) async fn forget(db: &Db, id: Uuid) -> Result<()> {
    db.execute(
        &Query::delete()
            .from_table(RECORDS_TABLE)
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .map(drop)
}

// ---------------------------------------------------------------------------------------
// The record of an item, written with its save
// ---------------------------------------------------------------------------------------

/// The record a save writes with it: that of the item whose revision carries `log`. Its target
/// and revision are filled in from what the save wrote.
#[derive(Debug, Clone)]
pub(crate) struct Recording {
    pub foreign: Foreign,
    pub record: Record,
    pub log: String,
}

tokio::task_local! {
    static RECORDING: Arc<Mutex<Option<Recording>>>;
    /// Items and the revision each stands at ([`moving`]).
    static MOVED: Arc<Vec<(Uuid, Uuid)>>;
}

/// Run `work` — one save — writing the record of `recording` in its transaction.
pub(crate) async fn recording<T, F>(recording: Recording, work: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    RECORDING
        .scope(Arc::new(Mutex::new(Some(recording))), work)
        .await
}

/// Run `work`, a deletion that takes a reference out of items an import made, with the records of
/// `moved` — each item and the revision it stands at — following them to their new revisions in
/// the deletion's own transaction: they are as the import left them still.
pub(crate) async fn moving<T, F>(moved: Vec<(Uuid, Uuid)>, work: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    MOVED.scope(Arc::new(moved), work).await
}

/// The kernel's imports step in every entity transaction ([`recording`], [`moving`]). As with a
/// stable key, the record belongs to **the** revision whose log names it: another save of the same
/// task (a hook's) neither takes nor writes it, and a transaction tried again writes it again.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Records;

#[async_trait]
impl BeforeCommit for Records {
    async fn run(&self, tx: &mut Tx, written: &[Written]) -> Result<()> {
        if let Ok(moved) = MOVED.try_with(Clone::clone) {
            for write in written {
                let of = |(item, _): &&(Uuid, Uuid)| *item == write.entity_id;
                if let Some((item, before)) = moved.iter().find(of) {
                    tx.execute(
                        &Query::update()
                            .table(RECORDS_TABLE)
                            .value("revision", write.revision_id)
                            .and_where(Expr::col("target").eq(item.to_string()))
                            .and_where(Expr::col("revision").eq(*before))
                            .to_owned(),
                    )
                    .await?;
                }
            }
        }
        let Ok(Some(recording)) =
            RECORDING.try_with(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).clone())
        else {
            return Ok(());
        };
        for write in written {
            let Some(revision) = corlith_entity::revision_in(tx, write.revision_id).await? else {
                continue;
            };
            if revision.log != recording.log {
                continue;
            }
            let record = Record {
                target: write.entity_id.to_string(),
                revision: Some(write.revision_id),
                ..recording.record.clone()
            };
            return put(tx, &recording.foreign, &record).await;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// Runs and messages
// ---------------------------------------------------------------------------------------

type RunRow = (
    Uuid,
    String,
    String,
    String,
    String,
    Json<Value>,
    Timestamp,
    Timestamp,
);

const RUN_COLUMNS: [&str; 8] = [
    "id",
    "source",
    "site",
    "file",
    "state",
    "counts",
    "started_at",
    "updated_at",
];

fn run_of(row: RunRow) -> Run {
    let (id, source, site, file, state, Json(counts), started_at, updated_at) = row;
    Run {
        id,
        source,
        site,
        file,
        state,
        counts,
        started_at,
        updated_at,
    }
}

/// The runs, newest first.
pub(crate) async fn runs(db: &Db, limit: u64) -> Result<Vec<Run>> {
    Ok(db
        .fetch_all::<RunRow>(
            &Query::select()
                .columns(RUN_COLUMNS)
                .from(RUNS_TABLE)
                .order_by("id", Order::Desc)
                .limit(limit)
                .to_owned(),
        )
        .await?
        .into_iter()
        .map(run_of)
        .collect())
}

/// Run `id`; not found if there is none.
pub(crate) async fn run(db: &Db, id: Uuid) -> Result<Run> {
    db.fetch_optional::<RunRow>(
        &Query::select()
            .columns(RUN_COLUMNS)
            .from(RUNS_TABLE)
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await?
    .map(run_of)
    .ok_or_else(|| Error::not_found("import run"))
}

/// The unfinished run over the same file, if there is one: it goes on.
pub(crate) async fn unfinished(db: &Db, new: &NewRun) -> Result<Option<Uuid>> {
    let row: Option<(Uuid,)> = db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(RUNS_TABLE)
                .and_where(Expr::col("source").eq(new.source.as_str()))
                .and_where(Expr::col("site").eq(new.site.as_str()))
                .and_where(Expr::col("digest").eq(new.digest.as_str()))
                .and_where(Expr::col("state").is_in([
                    State::Running.name(),
                    State::Stopped.name(),
                    State::Limited.name(),
                ]))
                .order_by("id", Order::Desc)
                .limit(1)
                .to_owned(),
        )
        .await?;
    Ok(row.map(|(id,)| id))
}

/// Record a phase of run `run` as `actor` under the gate's `lock`, which it releases: what was
/// written under it is there with it.
async fn audited_under(
    lock: GovernanceLock,
    actor: &Actor,
    action: AuditAction,
    run: Uuid,
    mut summary: Value,
) -> Result<()> {
    if let Some(fields) = summary.as_object_mut() {
        fields.insert("run".to_owned(), json!(run));
    }
    lock.record(
        actor,
        action,
        Target::of("import", run.to_string()),
        summary,
    )
    .await?;
    lock.release().await
}

/// Refuse while a run or a rollback over what came from `site` works: what each did is in the same
/// records, whichever file it read.
async fn refuse_beside(db: &Db, source: &str, site: &str, now: Timestamp) -> Result<()> {
    let rows: Vec<RunRow> = db
        .fetch_all(
            &Query::select()
                .columns(RUN_COLUMNS)
                .from(RUNS_TABLE)
                .and_where(Expr::col("source").eq(source))
                .and_where(Expr::col("site").eq(site))
                .and_where(
                    Expr::col("state").is_in([State::Running.name(), State::RollingBack.name()]),
                )
                .to_owned(),
        )
        .await?;
    rows.into_iter()
        .map(run_of)
        .try_for_each(|run| run.refuse_if_alive(now))
}

/// Begin a run, or go on with the unfinished one over the same file: recorded as `started`
/// before anything is written, and refused while another works ([`Lease`]). Asked and written
/// under the gate's lock, so of two that begin at once one does.
pub(crate) async fn begin(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    new: &NewRun,
    summary: Value,
) -> Result<Lease> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, IMPORT_ADMINISTER).await?;
    let db = lock.db();
    let given = Instant::now();
    let now = clock(&db).await?;
    refuse_beside(&db, &new.source, &new.site, now).await?;
    let resumed = unfinished(&db, new).await?;
    let id = resumed.unwrap_or_else(Uuid::now_v7);
    let mut summary = summary;
    if let Some(fields) = summary.as_object_mut() {
        fields.insert("phase".to_owned(), json!("started"));
        fields.insert("resumed".to_owned(), json!(resumed.is_some()));
    }
    if resumed.is_some() {
        // What it said before is said again where it still holds.
        db.execute(
            &Query::delete()
                .from_table(MESSAGES_TABLE)
                .and_where(Expr::col("run_id").eq(id))
                .to_owned(),
        )
        .await?;
        take(&db, id, State::Running, now).await?;
    } else {
        db.execute(
            &Query::insert()
                .into_table(RUNS_TABLE)
                .columns([
                    "id",
                    "source",
                    "site",
                    "file",
                    "digest",
                    "state",
                    "counts",
                    "started_at",
                    "updated_at",
                ])
                .values([
                    id.into(),
                    new.source.clone().into(),
                    new.site.clone().into(),
                    corlith_import::plain_line(&new.file, 255).into(),
                    new.digest.clone().into(),
                    State::Running.name().into(),
                    json!({}).into(),
                    now.into(),
                    now.into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await?;
    }
    drop(db);
    audited_under(lock, actor, action, id, summary).await?;
    Ok(Lease::hold(
        ctx.db.clone(),
        id,
        State::Running,
        (now, given),
    ))
}

/// Run `run` stands as `state` from `now` on, whoever held it before.
async fn take(db: &Db, run: Uuid, state: State, now: Timestamp) -> Result<()> {
    db.execute(
        &Query::update()
            .table(RUNS_TABLE)
            .value("state", state.name())
            .value("updated_at", now)
            .and_where(Expr::col("id").eq(run))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// The end of a run or of its rollback: how it stands, recorded as `completed` through the gate.
/// It asks for no permission: the `lease` was given to who had it, and an end is recorded also, and
/// above all, when the account has lost it in the middle (seventy-sixth review BQ2).
pub(crate) async fn end(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    lease: &Lease,
    state: State,
    counts: Option<&Value>,
    mut summary: Value,
) -> Result<()> {
    lease.held.give(counts, Some(state)).await?;
    if let Some(fields) = summary.as_object_mut() {
        fields.insert("phase".to_owned(), json!("completed"));
        fields.insert("state".to_owned(), json!(state.name()));
    }
    let lock = ctx.governance.lock().await?;
    audited_under(lock, actor, action, lease.run(), summary).await
}

/// The beginning of a rollback, recorded before anything is deleted; refused as [`begin`] is.
pub(crate) async fn begin_rollback(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    id: Uuid,
) -> Result<Lease> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, IMPORT_ADMINISTER).await?;
    let db = lock.db();
    let undone = run(&db, id).await?;
    let given = Instant::now();
    let now = clock(&db).await?;
    refuse_beside(&db, &undone.source, &undone.site, now).await?;
    // What an earlier rollback kept is asked again.
    db.execute(
        &Query::delete()
            .from_table(MESSAGES_TABLE)
            .and_where(Expr::col("run_id").eq(id))
            .and_where(Expr::col("level").eq(KEPT))
            .to_owned(),
    )
    .await?;
    take(&db, id, State::RollingBack, now).await?;
    drop(db);
    audited_under(lock, actor, action, id, json!({ "phase": "started" })).await?;
    Ok(Lease::hold(
        ctx.db.clone(),
        id,
        State::RollingBack,
        (now, given),
    ))
}

/// The level of a message a rollback leaves: what it kept, and why.
pub(crate) const KEPT: &str = "kept";
/// The levels messages have, for whoever filters them.
pub(crate) const LEVELS: [&str; 4] = ["not_imported", "changed", "note", KEPT];

/// Keep what the rollback `lease` holds left here, and why.
pub(crate) async fn note_kept(db: &Db, lease: &Lease, messages: &[Message]) -> Result<()> {
    lease.held.give(None, None).await?;
    say(db, lease.run(), messages).await
}

/// What a run says of one thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    /// `not_imported`, `changed` (brought, but not as it was), `note`, or [`KEPT`].
    pub level: &'static str,
    pub kind: &'static str,
    pub foreign_id: String,
    pub title: String,
    pub text: String,
}

/// A message, as stored.
#[derive(Debug, Clone)]
pub(crate) struct StoredMessage {
    pub id: Uuid,
    pub level: String,
    pub kind: String,
    pub foreign_id: String,
    pub title: String,
    pub text: String,
}

/// Keep `messages` of the run `lease` holds, and what it counted so far.
pub(crate) async fn note(
    db: &Db,
    lease: &Lease,
    counts: &Value,
    messages: &[Message],
) -> Result<()> {
    lease.held.give(Some(counts), None).await?;
    say(db, lease.run(), messages).await
}

async fn say(db: &Db, run: Uuid, messages: &[Message]) -> Result<()> {
    for chunk in messages.chunks(100) {
        let mut insert = Query::insert()
            .into_table(MESSAGES_TABLE)
            .columns([
                "id",
                "run_id",
                "level",
                "kind",
                "foreign_id",
                "title",
                "message",
            ])
            .to_owned();
        for message in chunk {
            insert
                .values([
                    Uuid::now_v7().into(),
                    run.into(),
                    message.level.into(),
                    message.kind.into(),
                    corlith_import::plain_line(&message.foreign_id, 200).into(),
                    corlith_import::plain_line(&message.title, 200).into(),
                    corlith_import::plain_line(&message.text, MAX_MESSAGE).into(),
                ])
                .map_err(Error::internal)?;
        }
        db.execute(&insert).await?;
    }
    Ok(())
}

/// The messages of run `run` after `after`, oldest first, of `level` when it is given.
pub(crate) async fn messages(
    db: &Db,
    run: Uuid,
    level: Option<&str>,
    after: Option<Uuid>,
    limit: u64,
) -> Result<Vec<StoredMessage>> {
    let mut select = Query::select()
        .columns(["id", "level", "kind", "foreign_id", "title", "message"])
        .from(MESSAGES_TABLE)
        .and_where(Expr::col("run_id").eq(run))
        .order_by("id", Order::Asc)
        .limit(limit)
        .to_owned();
    if let Some(level) = level {
        select.and_where(Expr::col("level").eq(level));
    }
    if let Some(after) = after {
        select.and_where(Expr::col("id").gt(after));
    }
    let rows: Vec<(Uuid, String, String, String, String, String)> = db.fetch_all(&select).await?;
    Ok(rows
        .into_iter()
        .map(|(id, level, kind, foreign_id, title, text)| StoredMessage {
            id,
            level,
            kind,
            foreign_id,
            title,
            text,
        })
        .collect())
}

// ---------------------------------------------------------------------------------------
// Rolling back
// ---------------------------------------------------------------------------------------

/// What a rollback does with something a run made.
#[derive(Debug, Clone)]
pub(crate) enum Fate {
    /// Nothing is left to delete: it is gone already, or was here before the import.
    Gone,
    /// It is kept, for this reason.
    Kept(&'static str),
    /// Kept while something else needs it: what needs it may go first.
    Needed(&'static str),
    /// Deleted: an item, held to being alone and as the import left it.
    Item(corlith_entity::DeletionHold),
    /// Deleted: a file, a redirect, a menu or a link.
    Other,
}

const CHANGED: &str = "it was changed since";
/// Why a file is kept that only [`corlith_media::RECENT_CLAIM`] still holds: it passes.
pub(crate) const RELEASED: &str = "what showed it went a moment ago, and a file is kept two minutes longer: roll back once more then";

/// How it is asked what becomes of something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// It goes now, by itself.
    Now,
    /// It goes now, and what the same run made and nobody changed loses its references to it:
    /// asked of what names each other, once nothing else goes.
    Circle,
    /// Nothing is deleted before it, so what the same run made and nobody changed is counted as
    /// gone.
    Rehearsal,
}

/// What a rollback of `record`'s run does with it now.
pub(crate) async fn fate(ctx: &AppContext, record: &Record, asked: Asked) -> Result<Fate> {
    let rehearsing = asked == Asked::Rehearsal;
    if !record.made {
        // It was here before the import, which used it: only the record goes.
        return Ok(Fate::Gone);
    }
    let id = || {
        Uuid::try_parse(&record.target).map_err(|_| Error::internal("an import record names no id"))
    };
    match record.target_kind.as_str() {
        ITEM => item_fate(ctx, record, id()?, asked).await,
        FILE => {
            let (files, id) = (ctx.media.files(), id()?);
            Ok(if files.find(&[id]).await?.is_empty() {
                Fate::Gone
            } else if rehearsing {
                Fate::Other
            } else if !files.just_released(&[id]).await?.is_empty() {
                Fate::Needed(RELEASED)
            } else if !files.reference_counts(&[id]).await?.is_empty() {
                Fate::Needed("something here uses it")
            } else {
                Fate::Other
            })
        }
        REDIRECT => Ok(match crate::paths::stored_redirect(ctx, id()?).await? {
            None => Fate::Gone,
            Some(redirect) if redirect.updated_at != redirect.created_at => Fate::Kept(CHANGED),
            Some(_) => Fate::Other,
        }),
        MENU => {
            let menus = ctx.paths.menus().await?;
            let Some(menu) = menus
                .iter()
                .find(|menu| menu.name.as_str() == record.target)
            else {
                return Ok(Fate::Gone);
            };
            let links = menu.flatten();
            let own = rehearsing && links.iter().all(|(_, _, link)| own_link(&link.id));
            Ok(if links.is_empty() || own {
                Fate::Other
            } else {
                Fate::Kept("it holds links the import did not make")
            })
        }
        MENU_LINK => {
            let menus = ctx.paths.menus().await?;
            let link = menus
                .iter()
                .find(|menu| menu.name.as_str() == record.target_type)
                .and_then(|menu| {
                    menu.flatten()
                        .into_iter()
                        .find(|(_, _, link)| link.id == record.target)
                        .map(|(_, parent, link)| (parent, link))
                });
            Ok(match link {
                None => Fate::Gone,
                Some((parent, link)) if !link_as_left(link, parent, &record.digest) => {
                    Fate::Kept(CHANGED)
                }
                Some((_, link)) if !link.children.is_empty() && !rehearsing => Fate::Needed(BELOW),
                Some(_) => Fate::Other,
            })
        }
        _ => Ok(Fate::Kept("this version does not know what it is")),
    }
}

const BELOW: &str = "it has links below it";

/// `links` without the link `record` names, if it is still as the import left it and has none
/// below it: asked of the menu the change is made on (seventy-first review BL15).
pub(crate) fn without_link(
    links: &[corlith_paths::menu::MenuLink],
    record: &Record,
) -> Result<Vec<corlith_paths::menu::MenuLink>> {
    without_link_below(None, links, record)
}

fn without_link_below(
    parent: Option<&str>,
    links: &[corlith_paths::menu::MenuLink],
    record: &Record,
) -> Result<Vec<corlith_paths::menu::MenuLink>> {
    let mut left = Vec::with_capacity(links.len());
    for link in links {
        if link.id != record.target {
            left.push(corlith_paths::menu::MenuLink {
                children: without_link_below(Some(&link.id), &link.children, record)?,
                ..link.clone()
            });
        } else if !link_as_left(link, parent, &record.digest) {
            return Err(Error::conflict(CHANGED));
        } else if !link.children.is_empty() {
            return Err(Error::conflict(BELOW));
        }
    }
    Ok(left)
}

/// Whether `id` is that of a link an import made.
fn own_link(id: &str) -> bool {
    id.starts_with(LINK_PREFIX)
}

/// How the ids of the links an import makes begin.
pub(crate) const LINK_PREFIX: &str = "import-";

/// What a record's target is.
pub(crate) const ITEM: &str = "item";
pub(crate) const FILE: &str = "file";
pub(crate) const REDIRECT: &str = "redirect";
pub(crate) const MENU: &str = "menu";
pub(crate) const MENU_LINK: &str = "menu_link";

/// A digest of what a menu link says and what it is below, without the links below it.
pub(crate) fn link_digest(link: &corlith_paths::menu::MenuLink, parent: Option<&str>) -> String {
    digest(&json!([
        link.title,
        link.target,
        link.position,
        link.enabled,
        parent
    ]))
}

/// Whether `link`, which is below `parent`, is as an import left it when it recorded `recorded`.
/// Records of the first imports do not say what the link was below.
pub(crate) fn link_as_left(
    link: &corlith_paths::menu::MenuLink,
    parent: Option<&str>,
    recorded: &str,
) -> bool {
    let first = || {
        digest(&json!([
            link.title,
            link.target,
            link.position,
            link.enabled
        ]))
    };
    link_digest(link, parent) == recorded || first() == recorded
}

/// The digest of `value`.
pub(crate) fn digest(value: &Value) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(value.to_string().as_bytes()))
}

async fn item_fate(ctx: &AppContext, record: &Record, id: Uuid, asked: Asked) -> Result<Fate> {
    let stored = match ctx.entities.get_raw(id).await {
        Ok(stored) => stored,
        Err(Error::NotFound(_)) => return Ok(Fate::Gone),
        Err(error) => return Err(error),
    };
    let latest = Some(stored.latest_revision_id());
    // The record may have followed the item since it was read ([`moving`]).
    if latest != record.revision && latest != recorded_revision(ctx, record.id).await? {
        return Ok(Fate::Kept(CHANGED));
    }
    let effects = match ctx.entities.deletion_effects(id).await {
        Ok(effects) => effects,
        Err(Error::Conflict(_) | Error::Validation(_)) => {
            return Ok(Fate::Needed("something else refers to it"));
        }
        Err(error) => return Err(error),
    };
    for other in effects.removes.iter().filter(|removed| removed.id != id) {
        if !(asked == Asked::Rehearsal && made_unchanged(ctx, record.run, other).await?) {
            return Ok(Fate::Needed("deleting it would delete something else too"));
        }
    }
    let mut hold = corlith_entity::DeletionHold::default();
    for other in &effects.rewrites {
        // One with a version in review keeps its reference there.
        let alone = asked == Asked::Now
            || (asked == Asked::Circle && other.revision_id != other.latest_revision_id());
        if alone || !made_unchanged(ctx, record.run, other).await? {
            return Ok(Fate::Needed("something else refers to it"));
        }
        if asked == Asked::Circle {
            hold.rewrites.insert(other.id, other.revision_id);
        }
    }
    hold.removes
        .insert(id, corlith_entity::HeldVersions::of(&stored));
    Ok(Fate::Item(hold))
}

/// The revision record `id` holds now.
async fn recorded_revision(ctx: &AppContext, id: Uuid) -> Result<Option<Uuid>> {
    let row: Option<(Option<Uuid>,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("revision")
                .from(RECORDS_TABLE)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    Ok(row.and_then(|(revision,)| revision))
}

/// Whether run `run` made `item` and nobody changed it since.
async fn made_unchanged(
    ctx: &AppContext,
    run: Uuid,
    item: &corlith_entity::Entity,
) -> Result<bool> {
    let row: Option<(Uuid,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(RECORDS_TABLE)
                .and_where(Expr::col("target").eq(item.id.to_string()))
                .and_where(Expr::col("run_id").eq(run))
                .and_where(Expr::col("revision").eq(item.latest_revision_id()))
                .and_where(Expr::col("made").eq(true))
                .limit(1)
                .to_owned(),
        )
        .await?;
    Ok(row.is_some())
}

// ---------------------------------------------------------------------------------------
// The old site's files
// ---------------------------------------------------------------------------------------

/// How long one file may take to come.
const FETCH_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// The host (and port, when it is not the scheme's own) of the web address `address`.
pub(crate) fn web_host(address: &str) -> Option<String> {
    let url = reqwest::Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

/// The file at `address`, asked through the guarded client every request a plugin causes goes
/// through (`crate::plugin_outside`: public addresses only, the address that was checked is the
/// one connected to, no redirect followed, at most the bytes an upload may have), and only from
/// a host the operator named.
pub(crate) async fn fetch(ctx: &AppContext, address: &str, hosts: &[String]) -> Result<Vec<u8>> {
    let named = web_host(address).is_some_and(|host| hosts.contains(&host));
    if !named {
        return Err(Error::access_denied(
            "its host is not one given with --media-host",
        ));
    }
    let most = usize::try_from(ctx.media.policy().max_bytes).unwrap_or(usize::MAX);
    let answer =
        crate::plugin_outside::ask_web(ctx, "GET", address, Vec::new(), most, FETCH_WAIT).await?;
    if answer.status != 200 {
        return Err(Error::conflict(format!(
            "the old site answered {} for it",
            answer.status
        )));
    }
    Ok(answer.body)
}

// ---------------------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------------------

/// How many items wait between the reading thread and whoever stores them.
const WAITING: usize = 4;

/// Why the file the operator named could not be read, for the operator.
fn unread(error: &corlith_import::ReadError) -> Error {
    Error::invalid("export_file", corlith_core::Text::plain(error.to_string()))
}

/// A first pass over the file at `path`, on a thread that may wait.
pub(crate) async fn survey(
    source: &'static dyn corlith_import::Source,
    path: std::path::PathBuf,
) -> Result<corlith_import::Survey> {
    inspection(source, path).await.map(|(survey, _)| survey)
}

/// [`survey`], and what the values entries have of their own look like.
pub(crate) async fn inspection(
    source: &'static dyn corlith_import::Source,
    path: std::path::PathBuf,
) -> Result<(corlith_import::Survey, corlith_import::Inspection)> {
    tokio::task::spawn_blocking(move || {
        let mut own = corlith_import::Inspection::default();
        let limits = corlith_import::Limits::DEFAULT;
        let survey = corlith_import::Survey::of_file(source, &path, &limits, |item| {
            if let corlith_import::Item::Entry(entry) = item {
                own.note(entry);
            }
        })?;
        Ok((survey, own))
    })
    .await
    .map_err(Error::internal)?
    .map_err(|error| unread(&error))
}

/// Refuse an agent what imports did, whatever its token's scope and whichever front it asks
/// through: it names what is not published here by its title (seventy-fourth review BO2). A
/// person with the permission reads it.
pub(crate) fn by_a_person(actor: &Actor) -> Result<()> {
    crate::governance::agents::may_read(actor, None)
        .map_err(|_| Error::access_denied("an agent does not read what an import did"))
}

/// Write `text` to a new file at `path`; refused, keyed `write`, when something is there.
pub(crate) async fn write_new(path: std::path::PathBuf, text: String) -> Result<()> {
    use std::io::Write as _;
    let written = tokio::task::spawn_blocking(move || {
        // `create_new` follows no link and opens nothing that is there.
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        // It names the people who wrote the old site: for its owner alone, where the system has
        // modes. Elsewhere it has the rights of the folder it is in.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(path)?;
        file.write_all(text.as_bytes())
    })
    .await
    .map_err(Error::internal)?;
    written.map_err(|error| {
        Error::invalid(
            "write",
            corlith_core::Text::plain(format!("the mapping file could not be written: {error}")),
        )
    })
}

/// The entries of the file, one after another, read by a thread that waits for whoever takes
/// them: a few are held at a time, however long the file is.
#[derive(Debug)]
pub(crate) struct Entries {
    items: tokio::sync::mpsc::Receiver<Box<corlith_import::Entry>>,
    reading:
        tokio::task::JoinHandle<std::result::Result<Option<String>, corlith_import::ReadError>>,
}

impl Entries {
    pub(crate) async fn next(&mut self) -> Option<Box<corlith_import::Entry>> {
        self.items.recv().await
    }

    /// The end of the reading: refused unless the whole file was read and it is still the one
    /// with `digest`.
    pub(crate) async fn end(self, digest: &str) -> Result<()> {
        drop(self.items);
        let read = self
            .reading
            .await
            .map_err(Error::internal)?
            .map_err(|error| unread(&error))?;
        if read.as_deref() == Some(digest) {
            Ok(())
        } else {
            Err(Error::conflict(
                "the file was changed while it was read: what was imported stays recorded; run the import again",
            ))
        }
    }
}

/// Begin reading the entries of the file at `path`.
pub(crate) fn entries(
    source: &'static dyn corlith_import::Source,
    path: std::path::PathBuf,
) -> Entries {
    use std::ops::ControlFlow;
    let (sender, items) = tokio::sync::mpsc::channel(WAITING);
    let mut each = move |item| {
        if let corlith_import::Item::Entry(entry) = item
            && sender.blocking_send(entry).is_err()
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    };
    let reading = tokio::task::spawn_blocking(move || {
        corlith_import::read_file(source, &path, &corlith_import::Limits::DEFAULT, &mut each)
    });
    Entries { items, reading }
}

/// The mapping file at `path`.
pub(crate) async fn mapping(path: std::path::PathBuf) -> Result<corlith_import::Mapping> {
    let refused = |why: String| Error::invalid("map", corlith_core::Text::plain(why));
    let bytes = tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut bytes = Vec::new();
        if !std::fs::metadata(&path)?.is_file() {
            return Err(std::io::Error::other("it is not a file"));
        }
        // One byte past what a mapping may hold says that it holds too much.
        std::fs::File::open(&path)?
            .take(corlith_import::MAX_MAPPING_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    })
    .await
    .map_err(Error::internal)?
    .map_err(|error| refused(format!("the mapping file could not be read: {error}")))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| refused("the mapping file is not written in UTF-8".to_owned()))?;
    corlith_import::Mapping::parse(&text).map_err(|error| refused(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_file_that_changed_while_it_was_read_ends_the_run() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("export.xml");
        let sample = include_str!("../../corlith-import/tests/fixtures/wordpress-export.xml");
        std::fs::write(&path, sample).expect("written");
        let source = corlith_import::source_named("wordpress-export").expect("a source");
        let found = survey(source, path.clone()).await.expect("a survey");
        let read = || async {
            let mut reading = entries(source, path.clone());
            let mut count = 0;
            while reading.next().await.is_some() {
                count += 1;
            }
            (count, reading.end(&found.digest).await)
        };
        let (count, end) = read().await;
        assert_eq!(count, 5);
        end.expect("the same file");
        std::fs::write(&path, sample.replace("An old post", "Another")).expect("written");
        let (_, end) = read().await;
        assert!(matches!(end, Err(Error::Conflict(_))));
        // A reader nobody listens to any more ends.
        let left = entries(source, path.clone());
        assert!(left.end(&found.digest).await.is_err());
    }

    /// Seventy-first review BL15: what is taken out of a menu is asked of the menu it is taken out
    /// of, not of the one read before.
    #[test]
    fn a_link_goes_only_while_it_is_as_the_import_left_it() {
        use corlith_paths::menu::{LinkTarget, MenuLink};
        let link = |id: &str, children| MenuLink {
            id: id.to_owned(),
            title: id.to_owned(),
            target: LinkTarget::Path {
                path: "/a".to_owned(),
            },
            position: 0,
            enabled: true,
            children,
        };
        let ours = link("import-1", Vec::new());
        let record = Record {
            id: Uuid::now_v7(),
            kind: "menu_link".to_owned(),
            foreign_id: "1".to_owned(),
            target_kind: MENU_LINK.to_owned(),
            target_type: "main".to_owned(),
            target: ours.id.clone(),
            digest: link_digest(&ours, Some("top")),
            revision: None,
            run: Uuid::now_v7(),
            made: true,
        };
        let below = |ours: MenuLink| vec![link("top", vec![ours])];
        let left = without_link(&below(ours.clone()), &record).expect("as it was");
        assert_eq!(left, below_none(link("top", Vec::new())));
        let changed = MenuLink {
            title: "Edited".to_owned(),
            ..ours.clone()
        };
        let with_child = link("import-1", vec![link("theirs", Vec::new())]);
        for other in [changed, with_child] {
            assert!(matches!(
                without_link(&below(other), &record),
                Err(Error::Conflict(_))
            ));
        }
        assert_eq!(without_link(&[], &record).expect("gone"), Vec::new());
        // Somebody put it elsewhere: it is theirs.
        assert!(without_link(std::slice::from_ref(&ours), &record).is_err());
        // A record of the first imports, which did not say what the link was below.
        let first = Record {
            digest: digest(&json!([
                ours.title,
                ours.target,
                ours.position,
                ours.enabled
            ])),
            ..record
        };
        assert!(without_link(&[ours], &first).is_ok());
    }

    fn below_none(link: corlith_paths::menu::MenuLink) -> Vec<corlith_paths::menu::MenuLink> {
        vec![link]
    }

    #[test]
    fn a_sign_of_life_is_one_of_now() {
        // The database's time, which no machine's is asked about: here a year away from it.
        let now = Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::days(365));
        let at = |seconds: i64| {
            let run = Run {
                id: Uuid::now_v7(),
                source: String::new(),
                site: String::new(),
                file: String::new(),
                state: "running".to_owned(),
                counts: json!({}),
                started_at: now,
                updated_at: Timestamp::saturating(
                    now.as_datetime() + chrono::TimeDelta::seconds(seconds),
                ),
            };
            run.refuse_if_alive(now).is_err()
        };
        assert!(at(0) && at(-20) && at(20));
        assert!(!at(-31) && !at(3_600));
    }

    /// Whether another import works is decided by the database's clock alone: what gives, takes
    /// and judges a sign of life reads no machine's.
    #[test]
    fn no_machines_clock_decides_whether_an_import_works() {
        let source = include_str!("imports.rs");
        let of = |begin: &str, end: &str| {
            let from = source.find(begin).expect(begin);
            let to = source[from..].find(end).expect(end);
            &source[from..from + to]
        };
        for part in [
            of("\nimpl Run {", "\n/// What begins a run."),
            of("\nasync fn refuse_beside(", "\n/// The end of a run"),
            of(
                "\npub(crate) async fn begin_rollback(",
                "\n/// The level of a message",
            ),
        ] {
            for clock in ["Timestamp::now()", "Utc::now()", "SystemTime"] {
                assert!(!part.contains(clock), "{clock} in {part}");
            }
        }
    }

    #[test]
    fn a_host_is_read_as_the_client_reads_it() {
        let host = |address: &str| web_host(address);
        assert_eq!(
            host("https://Old.Example/a.png").as_deref(),
            Some("old.example")
        );
        assert_eq!(
            host("http://old.example:8080/a").as_deref(),
            Some("old.example:8080")
        );
        assert_eq!(
            host("https://old.example:443/a").as_deref(),
            Some("old.example")
        );
        for bad in [
            "https://old.example@evil.example/a",
            "ftp://old.example/a",
            "file:///etc/passwd",
            "//old.example/a",
            "",
        ] {
            assert_eq!(host(bad), None, "{bad}");
        }
    }
}
