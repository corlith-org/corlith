//! **Backups on a schedule**, what the kernel has of them (ARCHITECTURE "Backups on a schedule"):
//! what the settings ask for ([`plan`]), the record of every run ([`RUNS_TABLE`]) and what is said
//! of them ([`report`]: `corlith status`, `corlith doctor`, the dashboard; [`tell_failed`]: mail).
//! The work itself is `corlith-backup`'s, which knows how to write one.
//!
//! * **One at a time**, whatever number of servers: a run holds the table's one [`SLOT`], and says
//!   every so often that it is alive ([`beat`]). One that stopped saying so for [`STALE`] is over.
//! * **Only what is recorded as `kept` counts**, and only a run that is still `running` becomes it.
//!   The table is never in a backup, so after a restore a run that began before it finds no record
//!   of its own, and nothing the replaced site wrote is taken for this site's to delete.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_auth::User;
use corlith_core::settings::{BACKUPS_KEPT, BackupContents, Settings};
use corlith_core::{Error, Identifier, Result};
use corlith_db::Timestamp;
use corlith_db::schema::{Column, Index, Table, Type};
use corlith_db::sea_query::{Condition, Expr, ExprTrait, Order, Query, UpdateStatement};
use corlith_entity::KvNamespace;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::context::AppContext;
use crate::jobs::{Every, Job};

/// The job that makes one, as its schedule names it.
pub const JOB: &str = "backup.scheduled";
/// The module that runs it (`corlith-backup`), whose jobs it is.
pub const MODULE: &str = "backup";
/// How often a run is tried, and how long one attempt may take.
pub const LIMITS: (u32, Duration) = (3, Duration::from_secs(24 * 60 * 60));

/// Make a backup, as `[backup.schedule]` says.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MakeBackup {
    /// A person asked for this one ([`crate::governance::operations::start_backup`]): it is made however
    /// lately the last one was.
    #[serde(default)]
    pub asked: bool,
}

impl Job for MakeBackup {
    const TYPE: &'static str = JOB;
    /// Its own (`jobs.queues`): one may take hours, which no other job waits for.
    const QUEUE: &'static str = "backups";
    /// It may come late: a pause of its queue holds it back.
    const WAITS_WHILE_PAUSED: bool = true;
}
/// The runs.
pub const RUNS_TABLE: &str = "scheduled_backups";
/// What the one run that is at work has in the column `slot`, which is unique.
const SLOT: &str = "running";
/// How long a run may be silent before it is taken for one that was killed.
pub const STALE: TimeDelta = TimeDelta::minutes(15);
/// How late a backup may be before that is a problem.
pub const LATE: TimeDelta = TimeDelta::hours(6);
/// The least time between two backups.
const MIN_GAP: TimeDelta = TimeDelta::hours(1);
/// How long a run that left nothing behind stays on record.
const REMEMBERED: TimeDelta = TimeDelta::days(90);
/// How often administrators are told that backups go on failing.
const TOLD_AGAIN: TimeDelta = TimeDelta::hours(24);
/// What is said of a run whose server stopped.
const KILLED: &str = "the server stopped while it was written";
const MAX_PLACE: usize = 700;
const MAX_ERROR_CHARS: usize = 500;

pub const RUNS: Table = Table::new(RUNS_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        // The background job that made it.
        Column::new("job_id", Type::Uuid),
        // `running` while it works, else null: the column is unique, so one runs at a time.
        Column::new("slot", Type::Text { max: Some(16) }).nullable(),
        // The directory or the bucket, and the name it has there.
        Column::new("place", Type::Text { max: Some(700) }),
        Column::new("name", Type::Text { max: Some(120) }),
        // `running`, `kept`, `failed`, `stopped`, `deleted`, `missing` or `changed`.
        Column::new("state", Type::Text { max: Some(16) }),
        Column::new("contents", Type::Text { max: Some(16) }),
        Column::new("encrypted", Type::Bool),
        // Of the whole file, and of its beginning and its end: what it is known by.
        Column::new("digest", Type::Text { max: Some(64) }).nullable(),
        Column::new("edges", Type::Text { max: Some(64) }).nullable(),
        Column::new("bytes", Type::BigInt).nullable(),
        Column::new("started_at", Type::Timestamp),
        Column::new("seen_at", Type::Timestamp),
        Column::new("ended_at", Type::Timestamp).nullable(),
        // Whether nothing half written is left of it.
        Column::new("cleared", Type::Bool),
        // Why it failed; of a kept one, what could not be done after it.
        Column::new("error", Type::Text { max: Some(500) }).nullable(),
        // When administrators were told.
        Column::new("told_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["id"]);

/// Whether a person asked for it. Null for those made before that was recorded, all of them the
/// schedule's.
pub const ASKED: Column = Column::new("asked", Type::Bool).nullable();

pub const SLOT_INDEX: Index = Index::new("scheduled_backups_slot", RUNS_TABLE, &["slot"]).unique();
pub const STATE_INDEX: Index = Index::new(
    "scheduled_backups_state",
    RUNS_TABLE,
    &["state", "started_at"],
);

/// Which backups stay: of those the schedule made, and of those people asked for, each counted by
/// itself, so that nobody pushes the scheduled ones out by asking (eightieth review BU10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// The newest so many.
    Newest(u32),
    /// Those of the last so many days, and always the newest.
    Days(u32),
}

/// What the settings ask for.
#[derive(Debug, Clone)]
pub struct Plan {
    pub every: Every,
    pub keep: Keep,
    pub contents: BackupContents,
    pub encrypted: bool,
    /// Where backups go, as it is recorded and shown.
    pub place: String,
}

/// What `[backup.schedule]` asks for, `None` when it is off. An error says which setting cannot be
/// used. Whether the directory can be written to is found when a backup is.
pub fn plan(settings: &Settings) -> Result<Option<Plan>> {
    let plan = asked(settings)?;
    if plan.is_some() {
        check_place(settings)?;
    }
    Ok(plan)
}

/// Refuse a place for backups that visitors may be able to read: when the server starts, and before
/// each backup, as a directory may have become a link since. With a bucket that is also where one
/// is written before it is sent: for as long as that takes, all of the site is there.
pub fn check_place(settings: &Settings) -> Result<()> {
    let given = &settings.backup.schedule;
    match &given.dir {
        Some(dir) => outside_the_web("dir", dir, settings),
        None => {
            own_bucket(settings)?;
            match &given.work_dir {
                Some(work) => outside_the_web("work_dir", work, settings),
                None => outside_the_web("work_dir", &work_dir(settings), settings).map_err(|why| {
                    Error::config(format!(
                        "a backup for the bucket cannot be written beside storage.files_dir \
                         first: set backup.schedule.work_dir to a directory on this server that \
                         no web server serves ({why})"
                    ))
                }),
            }
        }
    }
}

/// Where a backup for a bucket is written before it is sent.
pub fn work_dir(settings: &Settings) -> PathBuf {
    if let Some(given) = &settings.backup.schedule.work_dir {
        return given.clone();
    }
    let files = &settings.storage.files_dir;
    let files = std::path::absolute(files).unwrap_or_else(|_| files.clone());
    files.parent().unwrap_or(&files).join("backup-work")
}

/// [`plan`] without a look at the place.
pub fn asked(settings: &Settings) -> Result<Option<Plan>> {
    let given = &settings.backup.schedule;
    let Some(when) = &given.when else {
        return Ok(None);
    };
    let zone = match &given.time_zone {
        None => chrono_tz::Tz::UTC,
        Some(name) => name.trim().parse().map_err(|_| {
            Error::config(format!(
                "backup.schedule.time_zone: `{name}` is no time zone (such as Europe/Paris)"
            ))
        })?,
    };
    let every = Every::cron(when, zone).map_err(|error| {
        Error::config(format!(
            "backup.schedule.when: {error} (`0 3 * * *` is every night at three)"
        ))
    })?;
    if shortest_gap(&every, Utc::now()).is_none_or(|gap| gap < MIN_GAP) {
        return Err(Error::config(
            "backup.schedule.when must name times that come, at least an hour apart",
        ));
    }
    let place = match (&given.dir, &given.bucket) {
        (Some(dir), None) => format!("dir:{}", whereabouts(dir).display()),
        (None, Some(bucket)) => format!(
            "bucket:{}/{}/{}",
            bucket.endpoint.trim_end_matches('/'),
            bucket.bucket,
            bucket.prefix.trim_matches('/')
        ),
        _ => {
            return Err(Error::config(
                "backup.schedule: set either dir or bucket, where backups go",
            ));
        }
    };
    if place.len() > MAX_PLACE {
        return Err(Error::config(
            "backup.schedule: the place backups go to is too long",
        ));
    }
    Ok(Some(Plan {
        every,
        keep: match (given.keep, given.keep_days) {
            (_, Some(days)) => Keep::Days(days),
            (count, None) => Keep::Newest(count.unwrap_or(BACKUPS_KEPT)),
        },
        contents: given.contents,
        encrypted: settings.backup.key.is_some(),
        place,
    }))
}

/// The least time between two of the next ticks of `every`; `None` when fewer than two come.
fn shortest_gap(every: &Every, from: DateTime<Utc>) -> Option<TimeDelta> {
    let mut last = every.next_after(from)?;
    let mut shortest = None;
    for _ in 0..200 {
        let Some(next) = every.next_after(last) else {
            break;
        };
        let gap = next - last;
        shortest = Some(shortest.map_or(gap, |least: TimeDelta| least.min(gap)));
        last = next;
    }
    shortest
}

/// `path` with every link in the part of it that exists resolved.
fn whereabouts(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    for there in path.ancestors() {
        if let Ok(real) = there.canonicalize() {
            return match path.strip_prefix(there) {
                Ok(rest) if !rest.as_os_str().is_empty() => real.join(rest),
                _ => real,
            };
        }
    }
    path
}

/// Names directories have that web servers serve.
const WEB_ROOTS: &[&str] = &[
    "htdocs",
    "httpdocs",
    "public",
    "public_html",
    "webroot",
    "www",
    "wwwroot",
];

/// Refuse a directory for backups, the one `[backup.schedule]` calls `name`, that is served, or may
/// well be: one below what Corlith serves or keeps files in, and one below a directory named as web
/// servers' own are.
fn outside_the_web(name: &str, dir: &Path, settings: &Settings) -> Result<()> {
    let real = whereabouts(dir);
    for (setting, kept) in [
        ("assets.build_dir", &settings.assets.build_dir),
        ("storage.files_dir", &settings.storage.files_dir),
        ("plugins.dir", &settings.plugins.dir),
    ] {
        if real.starts_with(whereabouts(kept)) {
            return Err(Error::config(format!(
                "backup.schedule.{name} is inside {setting}: give backups a directory of their own, \
                 which no web server serves"
            )));
        }
    }
    let served = real.components().find_map(|part| match part {
        Component::Normal(name) => {
            let name = name.to_string_lossy().to_lowercase();
            WEB_ROOTS.contains(&name.as_str()).then_some(name)
        }
        _ => None,
    });
    match served {
        None => Ok(()),
        Some(served) => Err(Error::config(format!(
            "backup.schedule.{name} is below a directory named `{served}`, which web servers serve: \
             anybody could download the site. Choose another"
        ))),
    }
}

/// Refuse the bucket the site's own files are in: visitors may be able to read that one.
fn own_bucket(settings: &Settings) -> Result<()> {
    let Some(ours) = &settings.backup.schedule.bucket else {
        return Ok(());
    };
    let media = settings.media.to_value();
    let theirs = media.get("s3").and_then(|s3| {
        let text = |name: &str| s3.get(name).and_then(Value::as_str);
        Some((text("endpoint")?, text("bucket")?))
    });
    let same = |a: &str, b: &str| {
        a.trim_end_matches('/')
            .eq_ignore_ascii_case(b.trim_end_matches('/'))
    };
    if theirs.is_some_and(|(endpoint, bucket)| {
        same(endpoint, &ours.endpoint) && same(bucket, &ours.bucket)
    }) {
        return Err(Error::config(
            "backup.schedule.bucket is the bucket of the site's files (media.s3): give backups \
             one of their own, which nobody else can read",
        ));
    }
    Ok(())
}

/// Where a run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    /// Whole, checked and in its place.
    Kept,
    Failed,
    /// Given up because maintenance began: made later, and no failure.
    Stopped,
    /// Kept, and deleted by the schedule since.
    Deleted,
    /// Kept, and not in its place any more: somebody took it away.
    Missing,
    /// What has its name is not what was written: it is left alone.
    Changed,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Kept => "kept",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
            Self::Deleted => "deleted",
            Self::Missing => "missing",
            Self::Changed => "changed",
        }
    }
}

/// What a finished file is known by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proof {
    /// SHA-256 of all of it.
    pub digest: String,
    /// SHA-256 of its length, its beginning and its end.
    pub edges: String,
    pub bytes: u64,
}

/// A run, as recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub id: Uuid,
    /// The background job that made it.
    pub job: Uuid,
    /// A person asked for it.
    pub asked: bool,
    pub name: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    /// Once its file was whole.
    pub proof: Option<Proof>,
}

type Row = (
    Uuid,
    Uuid,
    String,
    Timestamp,
    Option<Timestamp>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<bool>,
);

const COLUMNS: [&str; 9] = [
    "id",
    "job_id",
    "name",
    "started_at",
    "ended_at",
    "digest",
    "edges",
    "bytes",
    "asked",
];

fn run((id, job, name, started_at, ended_at, digest, edges, bytes, asked): Row) -> Run {
    let proof = match (
        digest,
        edges,
        bytes.and_then(|bytes| u64::try_from(bytes).ok()),
    ) {
        (Some(digest), Some(edges), Some(bytes)) => Some(Proof {
            digest,
            edges,
            bytes,
        }),
        _ => None,
    };
    Run {
        id,
        job,
        asked: asked.unwrap_or(false),
        name,
        started_at: started_at.as_datetime(),
        ended_at: ended_at.map(|at| at.as_datetime()),
        proof,
    }
}

fn stamp(ctx: &AppContext) -> Timestamp {
    Timestamp::saturating(ctx.clock.now())
}

fn update(id: Uuid) -> UpdateStatement {
    Query::update()
        .table(RUNS_TABLE)
        .and_where(Expr::col("id").eq(id))
        .to_owned()
}

fn working(id: Uuid) -> UpdateStatement {
    update(id)
        .and_where(Expr::col("state").eq(State::Running.as_str()))
        .to_owned()
}

/// Begin run `id` of background job `job`, which a person `asked` for or the schedule, and whose
/// backup will be named `name`: `false` when another one is
/// at work. A run of the same job, and one silent for [`STALE`], was killed: it has failed.
pub async fn begin(
    ctx: &AppContext,
    plan: &Plan,
    (job, asked): (Uuid, bool),
    id: Uuid,
    name: &str,
) -> Result<bool> {
    let now = ctx.clock.now();
    ctx.db
        .execute(
            &Query::update()
                .table(RUNS_TABLE)
                .value("state", State::Failed.as_str())
                .value("slot", Option::<String>::None)
                .value("ended_at", Timestamp::saturating(now))
                .value("error", KILLED)
                .and_where(Expr::col("state").eq(State::Running.as_str()))
                .cond_where(
                    Condition::any()
                        .add(Expr::col("seen_at").lt(Timestamp::saturating(now - STALE)))
                        .add(Expr::col("job_id").eq(job)),
                )
                .to_owned(),
        )
        .await?;
    let now = Timestamp::saturating(now);
    let begun = ctx
        .db
        .execute(
            &Query::insert()
                .into_table(RUNS_TABLE)
                .columns([
                    "id",
                    "job_id",
                    "slot",
                    "place",
                    "name",
                    "state",
                    "contents",
                    "encrypted",
                    "started_at",
                    "seen_at",
                    "cleared",
                    "asked",
                ])
                .values([
                    id.into(),
                    job.into(),
                    SLOT.into(),
                    plan.place.as_str().into(),
                    name.into(),
                    State::Running.as_str().into(),
                    contents_name(plan.contents).into(),
                    plan.encrypted.into(),
                    now.into(),
                    now.into(),
                    false.into(),
                    asked.into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await;
    match begun {
        Ok(_) => Ok(true),
        // The slot is taken.
        Err(Error::Conflict(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

fn contents_name(contents: BackupContents) -> &'static str {
    match contents {
        BackupContents::Whole => "whole",
        BackupContents::Sanitised => "sanitised",
    }
}

/// Whether a run is at work, at whatever place: one silent for [`STALE`] is not.
pub async fn at_work(ctx: &AppContext) -> Result<bool> {
    let since = Timestamp::saturating(ctx.clock.now() - STALE);
    let found: Option<(Uuid,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(RUNS_TABLE)
                .and_where(Expr::col("state").eq(State::Running.as_str()))
                .and_where(Expr::col("seen_at").gte(since))
                .to_owned(),
        )
        .await?;
    Ok(found.is_some())
}

/// Say that run `id` is alive: `false` when it is not the running one any more (the site was
/// restored, or it was taken for dead), and must leave nothing behind.
pub async fn beat(ctx: &AppContext, id: Uuid) -> Result<bool> {
    let beat = working(id).value("seen_at", stamp(ctx)).to_owned();
    // Counted, not taken from the update: a database may say 0 for a row that did not change.
    ctx.db.execute(&beat).await?;
    is_running(ctx, id).await
}

async fn is_running(ctx: &AppContext, id: Uuid) -> Result<bool> {
    let found: Option<(Uuid,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(RUNS_TABLE)
                .and_where(Expr::col("id").eq(id))
                .and_where(Expr::col("state").eq(State::Running.as_str()))
                .to_owned(),
        )
        .await?;
    Ok(found.is_some())
}

/// Record what the finished file of run `id` is known by, before it goes to its place.
pub async fn finished(ctx: &AppContext, id: Uuid, proof: &Proof) -> Result<bool> {
    let bytes = i64::try_from(proof.bytes).map_err(Error::internal)?;
    ctx.db
        .execute(
            &working(id)
                .value("digest", proof.digest.as_str())
                .value("edges", proof.edges.as_str())
                .value("bytes", bytes)
                .value("seen_at", stamp(ctx))
                .to_owned(),
        )
        .await?;
    is_running(ctx, id).await
}

/// Run `id` is whole and in its place: it counts from now on. `false` when it is not the running
/// one any more.
pub async fn keep(ctx: &AppContext, id: Uuid) -> Result<bool> {
    let kept = working(id)
        .value("state", State::Kept.as_str())
        .value("slot", Option::<String>::None)
        .value("ended_at", stamp(ctx))
        .to_owned();
    Ok(ctx.db.execute(&kept).await? == 1)
}

/// Whether run `id` is a backup that counts.
pub async fn counts(ctx: &AppContext, id: Uuid) -> Result<bool> {
    let kept: Option<(Uuid,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(RUNS_TABLE)
                .and_where(Expr::col("id").eq(id))
                .and_where(Expr::col("state").eq(State::Kept.as_str()))
                .to_owned(),
        )
        .await?;
    Ok(kept.is_some())
}

/// End run `id`, which made no backup: [`State::Failed`] with why, or [`State::Stopped`].
pub async fn give_up(ctx: &AppContext, id: Uuid, state: State, why: &str) -> Result<()> {
    ctx.db
        .execute(
            &working(id)
                .value("state", state.as_str())
                .value("slot", Option::<String>::None)
                .value("ended_at", stamp(ctx))
                .value("error", shown(why))
                .to_owned(),
        )
        .await
        .map(drop)
}

/// `error` as it is kept: without what looks like a secret, and bounded.
fn shown(error: &str) -> String {
    crate::events::redact(error)
        .chars()
        .take(MAX_ERROR_CHARS)
        .collect()
}

/// Say of kept run `id` what could not be done after it.
pub async fn note(ctx: &AppContext, id: Uuid, what: &str) -> Result<()> {
    ctx.db
        .execute(&update(id).value("error", shown(what)).to_owned())
        .await
        .map(drop)
}

async fn runs(ctx: &AppContext, place: &str, which: Condition) -> Result<Vec<Run>> {
    let rows: Vec<Row> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(COLUMNS)
                .from(RUNS_TABLE)
                .and_where(Expr::col("place").eq(place))
                .cond_where(which)
                .order_by("started_at", Order::Desc)
                .order_by("id", Order::Desc)
                .to_owned(),
        )
        .await?;
    Ok(rows.into_iter().map(run).collect())
}

/// The backups this schedule made at `place` and has not deleted, newest first.
pub async fn kept(ctx: &AppContext, place: &str) -> Result<Vec<Run>> {
    let kept = Expr::col("state").eq(State::Kept.as_str());
    runs(ctx, place, Condition::all().add(kept)).await
}

/// The runs at `place` that made no backup and may have left something half written.
pub async fn uncleared(ctx: &AppContext, place: &str) -> Result<Vec<Run>> {
    let which = Condition::all()
        .add(Expr::col("state").is_in([State::Failed.as_str(), State::Stopped.as_str()]))
        .add(Expr::col("cleared").eq(false));
    runs(ctx, place, which).await
}

/// Nothing half written is left of run `id`.
pub async fn cleared(ctx: &AppContext, id: Uuid) -> Result<()> {
    ctx.db
        .execute(&update(id).value("cleared", true).to_owned())
        .await
        .map(drop)
}

/// Run `id`, whose server stopped, had put its whole file in its place: it is a backup after all.
pub async fn adopt(ctx: &AppContext, id: Uuid) -> Result<()> {
    ctx.db
        .execute(
            &update(id)
                .value("state", State::Kept.as_str())
                .value("error", Option::<String>::None)
                .and_where(
                    Expr::col("state").is_in([State::Failed.as_str(), State::Stopped.as_str()]),
                )
                .to_owned(),
        )
        .await
        .map(drop)
}

/// Kept run `id` is one no more: `state` says why.
pub async fn gone(ctx: &AppContext, id: Uuid, state: State) -> Result<()> {
    ctx.db
        .execute(
            &update(id)
                .value("state", state.as_str())
                .and_where(Expr::col("state").eq(State::Kept.as_str()))
                .to_owned(),
        )
        .await
        .map(drop)
}

/// Forget the runs that ended long ago and are no backup.
pub async fn forget_old(ctx: &AppContext) -> Result<u64> {
    let before = Timestamp::saturating(ctx.clock.now() - REMEMBERED);
    ctx.db
        .execute(
            &Query::delete()
                .from_table(RUNS_TABLE)
                .and_where(
                    Expr::col("state").is_not_in([State::Kept.as_str(), State::Running.as_str()]),
                )
                .and_where(Expr::col("ended_at").lt(before))
                .to_owned(),
        )
        .await
}

/// The most records that are listed.
pub const LISTED: u64 = 100;

/// One run as it is listed, whatever came of it. Times are RFC 3339 in UTC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Record {
    /// `running`, `kept`, `failed`, `stopped`, `deleted`, `missing` or `changed`.
    pub state: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    /// The size of its file, once that was whole.
    pub bytes: Option<u64>,
    pub encrypted: bool,
    /// A person asked for it; else the schedule made it.
    pub asked: bool,
    pub place: String,
    /// Why it failed; of a kept one, what could not be done after it.
    pub error: Option<String>,
}

/// The newest [`LISTED`] runs, newest first. For whoever may see the site's status, which the
/// caller has established.
pub async fn records(ctx: &AppContext) -> Result<Vec<Record>> {
    type Listed = (
        String,
        Timestamp,
        Option<Timestamp>,
        Option<i64>,
        bool,
        Option<bool>,
        String,
        Option<String>,
        Timestamp,
    );
    let rows: Vec<Listed> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns([
                    "state",
                    "started_at",
                    "ended_at",
                    "bytes",
                    "encrypted",
                    "asked",
                    "place",
                    "error",
                    "seen_at",
                ])
                .from(RUNS_TABLE)
                .order_by("started_at", Order::Desc)
                .order_by("id", Order::Desc)
                .limit(LISTED)
                .to_owned(),
        )
        .await?;
    let silent_since = ctx.clock.now() - STALE;
    Ok(rows
        .into_iter()
        .map(
            |(state, started, ended, bytes, encrypted, asked, place, error, seen)| {
                // One that was killed is recorded as failed by the next run only.
                let killed = state == State::Running.as_str() && seen.as_datetime() < silent_since;
                Record {
                    state: if killed {
                        State::Failed.as_str().to_owned()
                    } else {
                        state
                    },
                    started_at: time(started.as_datetime()),
                    ended_at: ended.map(|at| time(at.as_datetime())),
                    bytes: bytes.and_then(|bytes| u64::try_from(bytes).ok()),
                    encrypted,
                    asked: asked.unwrap_or(false),
                    place,
                    error: if killed {
                        Some(KILLED.to_owned())
                    } else {
                        error
                    },
                }
            },
        )
        .collect())
}

/// The store of who wants no mail about a failed backup.
fn choices(ctx: &AppContext) -> Result<KvNamespace> {
    Ok(ctx.kv.namespace(Identifier::new("backup_notices")?))
}

/// Where it is kept that an account wants no such mail.
fn off(account: Uuid) -> String {
    format!("off:{}", account.hyphenated())
}

/// Whether `account` wants mail about a failed backup: every one does until it says otherwise.
pub async fn mail_wanted(ctx: &AppContext, account: Uuid) -> Result<bool> {
    Ok(choices(ctx)?.get(&off(account)).await?.is_none())
}

/// Keep what `account` chose for itself. Whoever calls this has established that it is the
/// account that asks.
pub async fn choose_mail(ctx: &AppContext, account: Uuid, wanted: bool) -> Result<()> {
    let choices = choices(ctx)?;
    if wanted {
        choices.delete(&off(account)).await.map(drop)
    } else {
        choices.set(&off(account), &json!(true)).await
    }
}

/// The administrators mail reaches, and whether each wants to be told.
async fn reached(ctx: &AppContext) -> Result<Vec<(User, bool)>> {
    let mut reached = Vec::new();
    for admin in ctx.users.active_admin_ids().await? {
        let found = async {
            let user = ctx.users.get(admin).await?;
            let may = ctx.mail.may_notify(&user).await?;
            Ok::<_, Error>(may.then_some((user, mail_wanted(ctx, admin).await?)))
        }
        .await;
        match found {
            Ok(found) => reached.extend(found),
            // One person's trouble keeps nobody else from being told.
            Err(error) => {
                tracing::warn!(%error, "an administrator could not be told that a backup failed");
            }
        }
    }
    Ok(reached)
}

/// Whether a failure is told to every administrator although each turned it off: somebody has to
/// hear of it.
pub async fn mail_to_all(ctx: &AppContext) -> Result<bool> {
    let reached = reached(ctx).await?;
    Ok(!reached.is_empty() && reached.iter().all(|(_, wanted)| !wanted))
}

/// Record in the audit log a backup the schedule made, and what it deleted after it: as the site
/// itself, which nobody asked. `detail` never holds a name, an address or a key.
pub async fn record(ctx: &AppContext, detail: Value) -> Result<()> {
    crate::governance::record_scheduled_backup(ctx, detail).await
}

/// How scheduled backups stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    /// None was made yet, and none is late.
    Waiting,
    Good,
    /// The last one failed.
    Failed,
    /// One should have been made hours ago.
    Overdue,
}

/// What is said of scheduled backups. Times are RFC 3339 in UTC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Report {
    pub health: Health,
    /// Where they go.
    pub place: String,
    /// How many are kept there.
    pub kept: usize,
    /// Whether the next one is encrypted: whoever has the file of one that is not can read it.
    pub encrypted: bool,
    /// How many of those kept are not encrypted.
    pub kept_unencrypted: usize,
    /// When the last good one was finished.
    pub last_good: Option<String>,
    /// When the last one failed, if none succeeded after it, and why.
    pub failed_at: Option<String>,
    pub error: Option<String>,
    /// What could not be done after the last good one, such as deleting an old one.
    pub note: Option<String>,
    pub next: Option<String>,
    /// Whether one is being written now.
    pub running: bool,
}

fn time(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Every check above, as one sentence.
impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let last = match &self.last_good {
            Some(at) => format!("the last good one is of {at}"),
            None => "there is no good one yet".to_owned(),
        };
        match self.health {
            Health::Waiting => write!(f, "none made yet")?,
            Health::Good => write!(f, "{} kept, {last}", self.kept)?,
            Health::Failed => write!(
                f,
                "the last one failed ({}): {}; {last}",
                self.failed_at.as_deref().unwrap_or("at an unknown time"),
                self.error.as_deref().unwrap_or("no reason recorded")
            )?,
            Health::Overdue => write!(
                f,
                "none was made when it was due: does a worker run (`corlith serve`, or `corlith \
                 jobs work`)? {last}"
            )?,
        }
        if !self.encrypted {
            write!(f, "; not encrypted")?;
        } else if self.kept_unencrypted > 0 {
            write!(f, "; {} of those kept not encrypted", self.kept_unencrypted)?;
        }
        if self.running {
            write!(f, "; one is being written")?;
        }
        if let Some(next) = &self.next {
            write!(f, "; next {next}")?;
        }
        if let Some(note) = &self.note {
            write!(f, "; {note}")?;
        }
        Ok(())
    }
}

/// How scheduled backups stand, `None` when the site makes none.
pub async fn report(ctx: &AppContext) -> Result<Option<Report>> {
    let settings = &ctx.settings;
    // A preview makes none, whatever its settings say.
    if settings.preview.is_on() {
        return Ok(None);
    }
    let Some(plan) = asked(settings)? else {
        return Ok(None);
    };
    let now = ctx.clock.now();
    let kept = kept(ctx, &plan.place).await?;
    let good = kept.first();
    let (kept_unencrypted,): (i64,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(Expr::col("id").count())
                .from(RUNS_TABLE)
                .and_where(Expr::col("place").eq(plan.place.as_str()))
                .and_where(Expr::col("state").eq(State::Kept.as_str()))
                .and_where(Expr::col("encrypted").eq(false))
                .to_owned(),
        )
        .await?;
    type Failure = (Timestamp, Option<Timestamp>, Option<String>);
    let failed: Option<Failure> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(["started_at", "ended_at", "error"])
                .from(RUNS_TABLE)
                .and_where(Expr::col("state").eq(State::Failed.as_str()))
                .order_by("started_at", Order::Desc)
                .limit(1)
                .to_owned(),
        )
        .await?;
    let failed =
        failed.filter(|(at, _, _)| good.is_none_or(|good| at.as_datetime() > good.started_at));
    let note: Option<(Option<String>,)> = match good {
        Some(good) => {
            ctx.db
                .fetch_optional(
                    &Query::select()
                        .column("error")
                        .from(RUNS_TABLE)
                        .and_where(Expr::col("id").eq(good.id))
                        .to_owned(),
                )
                .await?
        }
        None => None,
    };
    let running: Option<(Timestamp,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("seen_at")
                .from(RUNS_TABLE)
                .and_where(Expr::col("state").eq(State::Running.as_str()))
                .and_where(Expr::col("seen_at").gte(Timestamp::saturating(now - STALE)))
                .to_owned(),
        )
        .await?;
    let health = if failed.is_some() {
        Health::Failed
    } else if running.is_none() && late(ctx, good, now).await? {
        Health::Overdue
    } else if good.is_some() {
        Health::Good
    } else {
        Health::Waiting
    };
    Ok(Some(Report {
        health,
        kept: kept.len(),
        encrypted: plan.encrypted,
        kept_unencrypted: usize::try_from(kept_unencrypted).unwrap_or(0),
        last_good: good.and_then(|good| good.ended_at).map(time),
        failed_at: failed
            .as_ref()
            .map(|(began, ended, _)| time(ended.unwrap_or(*began).as_datetime())),
        error: failed.and_then(|(_, _, error)| error),
        note: note.and_then(|(note,)| note),
        next: plan.every.next_after(now).map(time),
        running: running.is_some(),
        place: plan.place,
    }))
}

/// Whether the scheduler's last tick brought no backup within [`LATE`], or no scheduler has fired
/// a tick that was due that long ago.
async fn late(ctx: &AppContext, good: Option<&Run>, now: DateTime<Utc>) -> Result<bool> {
    let schedules = ctx.jobs.schedules().await?;
    let Some(schedule) = schedules
        .iter()
        .find(|schedule| schedule.name.ends_with(&format!("/{JOB}")))
    else {
        return Ok(false);
    };
    let unfired = schedule.next_at.is_some_and(|at| at + LATE < now);
    let unmade = schedule.last_fired_at.is_some_and(|fired| {
        fired + LATE < now && good.is_none_or(|good| good.ended_at.is_none_or(|at| at < fired))
    });
    Ok(unfired || unmade)
}

/// Tell the administrators by mail that run `id` failed for good; at most once in
/// [`TOLD_AGAIN`], unless a backup succeeded in between. Never why: that is on the site. One who
/// turned the mail off ([`choose_mail`]) is left out, unless that would leave nobody.
pub async fn tell_failed(ctx: &AppContext, id: Uuid) -> Result<()> {
    let now = ctx.clock.now();
    let last = |column: &'static str, which: Condition| {
        Query::select()
            .column(column)
            .from(RUNS_TABLE)
            .cond_where(which)
            .order_by(column, Order::Desc)
            .limit(1)
            .to_owned()
    };
    let told: Option<(Option<Timestamp>,)> = ctx
        .db
        .fetch_optional(&last(
            "told_at",
            Condition::all().add(Expr::col("told_at").is_not_null()),
        ))
        .await?;
    let good: Option<(Option<Timestamp>,)> = ctx
        .db
        .fetch_optional(&last(
            "ended_at",
            Condition::all().add(Expr::col("state").eq(State::Kept.as_str())),
        ))
        .await?;
    let told = told.and_then(|(at,)| at).map(|at| at.as_datetime());
    let good = good.and_then(|(at,)| at).map(|at| at.as_datetime());
    if told.is_some_and(|told| now - told < TOLD_AGAIN && good.is_none_or(|good| good < told)) {
        return Ok(());
    }
    ctx.db
        .execute(
            &update(id)
                .value("told_at", Timestamp::saturating(now))
                .to_owned(),
        )
        .await?;
    let reached = reached(ctx).await?;
    let to_all = reached.iter().all(|(_, wanted)| !wanted);
    for (user, _) in reached.iter().filter(|(_, wanted)| to_all || *wanted) {
        if let Err(error) = ctx.mail.backup_failed(user, id, good).await {
            tracing::warn!(%error, "an administrator could not be told that a backup failed");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use corlith_core::settings::{BackupBucketSettings, SecretText};

    /// A site in `root` whose backups go to `backups`.
    fn settings(root: &Path, backups: &Path) -> Settings {
        let mut settings = Settings::default();
        settings.assets.build_dir = root.join("dist");
        settings.storage.files_dir = root.join("files");
        settings.plugins.dir = root.join("plugins");
        settings.backup.schedule.when = Some("0 3 * * *".to_owned());
        settings.backup.schedule.dir = Some(backups.to_path_buf());
        settings
    }

    fn bucket(name: &str) -> BackupBucketSettings {
        BackupBucketSettings {
            endpoint: "https://s3.example.com/".to_owned(),
            region: "r".to_owned(),
            bucket: name.to_owned(),
            prefix: "backups".to_owned(),
            access_key_id: SecretText::new("AKID"),
            secret_access_key: SecretText::new("very-secret"),
            virtual_hosted_style: false,
            allow_http: false,
            timeout_secs: 5,
        }
    }

    fn refused(settings: &Settings) -> String {
        match plan(settings) {
            Err(Error::Config(why)) => why.to_string(),
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn the_times_come_and_are_an_hour_apart() {
        let root = tempfile::tempdir().expect("a directory");
        let mut site = settings(root.path(), &root.path().join("backups"));
        let planned = plan(&site).expect("good").expect("on");
        assert_eq!(planned.keep, Keep::Newest(BACKUPS_KEPT));
        for when in ["*/30 * * * *", "0,59 3 * * *", "0 0 31 2 *", "nightly"] {
            site.backup.schedule.when = Some(when.to_owned());
            refused(&site);
        }
        site.backup.schedule.when = Some("0 3 * * *".to_owned());
        site.backup.schedule.time_zone = Some("Mars/Olympus".to_owned());
        refused(&site);
        site.backup.schedule.when = None;
        assert!(plan(&site).expect("off").is_none());
    }

    #[test]
    fn no_backup_goes_where_a_web_server_looks() {
        let root = tempfile::tempdir().expect("a directory");
        let root = root.path();
        for dir in [
            "dist",
            "dist/backups",
            "files/backups",
            "plugins",
            "public/backups",
            "Public_HTML/a/b",
            "www/site/backups",
            "htdocs",
            "files/x/../backups",
        ] {
            refused(&settings(root, &root.join(dir)));
        }
        for dir in ["backups", "public-backups", "files-backups"] {
            plan(&settings(root, &root.join(dir))).expect(dir);
        }
        // Whatever name leads there.
        std::fs::create_dir_all(root.join("public")).expect("made");
        let link = root.join("safe");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(root.join("public"), &link);
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(root.join("public"), &link);
        if linked.is_ok() {
            refused(&settings(root, &link.join("backups")));
        }
    }

    #[test]
    fn backups_have_a_bucket_of_their_own() {
        let root = tempfile::tempdir().expect("a directory");
        let mut site = settings(root.path(), root.path());
        site.backup.schedule.dir = None;
        site.backup.schedule.bucket = Some(bucket("site"));
        let planned = plan(&site).expect("good").expect("on");
        assert_eq!(planned.place, "bucket:https://s3.example.com/site/backups");
        site.media = serde_json::from_value(serde_json::json!({
            "s3": { "endpoint": "https://S3.example.com", "bucket": "site" }
        }))
        .expect("settings");
        assert!(refused(&site).contains("media.s3"));
    }

    /// For as long as a backup for a bucket is written and sent it is a file of this server: held
    /// to the rule of `dir` (seventy-ninth review BT7).
    #[test]
    fn a_backup_for_a_bucket_is_not_written_where_a_web_server_looks() {
        let root = tempfile::tempdir().expect("a directory");
        let root = root.path();
        let mut site = settings(root, root);
        site.backup.schedule.dir = None;
        site.backup.schedule.unencrypted = true;
        site.backup.schedule.bucket = Some(bucket("backups"));
        plan(&site).expect("beside the files");
        assert_eq!(work_dir(&site), root.join("backup-work"));
        for bad in ["files", "files/work", "dist/work", "plugins", "www/work"] {
            site.backup.schedule.work_dir = Some(root.join(bad));
            let why = refused(&site);
            assert!(why.contains("backup.schedule.work_dir"), "{bad}: {why}");
        }
        site.backup.schedule.work_dir = Some(root.join("elsewhere"));
        plan(&site).expect("elsewhere");
        // Beside the files is no place either: the error says what to set.
        site.backup.schedule.work_dir = None;
        site.storage.files_dir = root.join("public").join("files");
        let why = refused(&site);
        assert!(why.contains("set backup.schedule.work_dir"), "{why}");
    }
}
