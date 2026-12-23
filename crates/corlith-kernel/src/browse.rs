//! The catalogue of plugins this site can browse (`docs/design/browse-plugins.md`): fetching it,
//! keeping it, and bringing a package from it.
//!
//! * **Nothing is asked before an administrator opened it.** [`look`] refuses until
//!   [`crate::governance::browse::open`] was called, and then always asks for the whole file: the
//!   server that has it learns this server's address and nothing else. A picture or a package
//!   is asked for when somebody opens or installs that plugin.
//! * **Only the configured place is asked**: one server by `https` ([`crate::plugin_outside`]'s
//!   guards: public addresses only, connected to as checked, no redirect, bounded size and
//!   time), or one folder of this machine.
//! * **What came is kept as it came**, signatures and all, and checked again each time it is
//!   read, so changing the database adds nothing to it. Whose signature counts and which file is
//!   newer is [`corlith_plugin::catalogue::trust`]'s.
//! * **A package from here is an uploaded file** once its size, SHA-256 and contents are what
//!   the catalogue says: [`crate::governance::plugins`] decides the rest.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::settings::{CatalogueSettings, PluginSettings};
use corlith_core::{Error, Identifier, Result, msg};
use corlith_db::schema::{Column, Migration, Step, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Db, Timestamp, insert_ignore};
pub use corlith_plugin::catalogue::Misfit;
use corlith_plugin::catalogue::trust::{Anchors, Kept, Refusal, Seen, Trust};
use corlith_plugin::catalogue::{
    Catalogue, Entry, MAX_FILE_BYTES, OLD_AFTER_DAYS, Release, SignedCatalogue, picture_type,
    sha256,
};
use corlith_plugin::{InstallPolicy, InstalledPlugin, PluginStatus};
use semver::Version;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;

use crate::context::AppContext;
use crate::governance::said;
use crate::plugin_services::PLUGIN_SERVICES_MODULE;

const KEPT: &str = "plugin_catalogue";
/// The catalogue's file in its folder.
const INDEX: &str = "index.json";
/// What is kept in the plugin directory (no plugin's id begins with a dot): pictures already
/// fetched, and [`SEEN`].
const OUTSIDE: &str = ".catalogue";
/// The numbers of the newest list taken, a second time and outside the database, as the head of
/// the plugins' ledger is: whoever can only write to the database cannot bring back an older list.
const SEEN: &str = "seen.json";
const WAIT_LIST: Duration = Duration::from_secs(30);
const WAIT_PICTURE: Duration = Duration::from_secs(15);
const WAIT_PACKAGE: Duration = Duration::from_secs(120);
/// How often the daily look happens.
const DAILY: TimeDelta = TimeDelta::hours(24);
/// Tries to write what was learnt while another server writes too.
const TRIES: usize = 5;

/// One row per catalogue: another address is another catalogue, with its own past.
const TABLE: Table = Table::new(KEPT)
    .columns(&[
        // The digest of the address.
        Column::new("id", Type::Text { max: Some(64) }),
        Column::new("file", Type::Text { max: None }).nullable(),
        // What its keys said and the newest number seen, as JSON.
        Column::new("kept", Type::Text { max: None }),
        Column::new("opened_at", Type::Timestamp).nullable(),
        // The last look, and the last that brought a list this site takes.
        Column::new("tried_at", Type::Timestamp).nullable(),
        Column::new("looked_at", Type::Timestamp).nullable(),
        Column::new("problem", Type::Text { max: None }).nullable(),
        // Unanswered until somebody answers.
        Column::new("daily", Type::Bool).nullable(),
        Column::new("revision", Type::BigInt),
    ])
    .primary_key(&["id"]);

pub(crate) const MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0014_catalogue",
    &[Step::CreateTable(TABLE)],
);

/// Why the last look brought nothing new.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Problem {
    /// No answer, or not the file.
    Unreachable,
    /// A file this site does not take: why.
    Refused { why: Refused },
}

/// [`Refusal`], as it is kept and shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refused {
    NoKeys,
    NotSigned,
    Older,
    Changed,
    Unreadable,
}

impl From<&Refusal> for Refused {
    fn from(refusal: &Refusal) -> Self {
        match refusal {
            Refusal::NoKeys => Self::NoKeys,
            Refusal::NotSigned => Self::NotSigned,
            Refusal::Older => Self::Older,
            Refusal::Changed => Self::Changed,
            Refusal::Unreadable { .. } => Self::Unreadable,
        }
    }
}

/// What this site has of its catalogue.
#[derive(Debug, Clone)]
pub struct Shelf {
    /// `plugins.catalogue.enabled`; nothing else is filled in when it is not.
    pub enabled: bool,
    /// The server or folder it comes from, as people read it.
    pub from: String,
    /// It is a server, which sees the address of whoever asks.
    pub remote: bool,
    pub opened: bool,
    /// `None`: nobody answered yet.
    pub daily: Option<bool>,
    /// `plugins.catalogue.daily_look`.
    pub may_look_daily: bool,
    pub looked_at: Option<DateTime<Utc>>,
    pub problem: Option<Problem>,
    /// This build has no keys for the official list, which is the one that is set: it asks
    /// nobody, and takes nothing.
    pub no_keys: bool,
    /// It has not been renewed for longer than it should.
    pub old: bool,
    pub catalogue: Option<Arc<Catalogue>>,
}

/// The list this process checked last, by its digest and what was kept then: a page of plugins asks
/// for it many times.
#[derive(Debug, Clone, Default)]
pub(crate) struct Memory(Arc<Mutex<Option<(String, Remembered)>>>);

type Remembered = std::result::Result<Arc<Catalogue>, Refused>;

/// Where the catalogue is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    /// The address of the file, and the one its paths continue.
    Web {
        file: String,
        base: String,
    },
    Folder(PathBuf),
}

impl Place {
    fn of(settings: &CatalogueSettings) -> Result<Self> {
        if settings.is_folder() {
            return Ok(Self::Folder(PathBuf::from(&settings.address)));
        }
        let (base, _) = settings
            .address
            .rsplit_once('/')
            .ok_or_else(|| Error::config("plugins.catalogue.address is not an address"))?;
        Ok(Self::Web {
            file: settings.address.clone(),
            base: format!("{base}/"),
        })
    }

    /// At most `most` bytes of the file at `path` (of the catalogue itself: `None`).
    async fn fetch(
        &self,
        ctx: &AppContext,
        path: Option<&str>,
        most: usize,
        wait: Duration,
    ) -> Result<Vec<u8>> {
        // Checked when the catalogue was read; nothing is fetched by a path that was not.
        if let Some(Err(why)) = path.map(corlith_plugin::catalogue::check_path) {
            return Err(Error::invalid("catalogue", why.to_owned()));
        }
        match self {
            Self::Web { file, base } => {
                let url = path.map_or_else(|| file.clone(), |path| format!("{base}{path}"));
                let headers = vec![("user-agent".to_owned(), "Corlith".to_owned())];
                let answer =
                    crate::plugin_outside::ask(ctx, "GET", &url, headers, Vec::new(), most, wait)
                        .await?;
                if answer.status != 200 {
                    return Err(Error::plugin(format!("{url} answered {}", answer.status)));
                }
                Ok(answer.body)
            }
            Self::Folder(folder) => read_below(folder, path.unwrap_or(INDEX), most).await,
        }
    }
}

/// The file at `path` in `folder`, refused when it is elsewhere (a link) or larger than `most`.
async fn read_below(folder: &Path, path: &str, most: usize) -> Result<Vec<u8>> {
    let failed = |error: std::io::Error| Error::storage(format!("{path}: {error}"));
    let folder = tokio::fs::canonicalize(folder).await.map_err(failed)?;
    let file = tokio::fs::canonicalize(folder.join(path))
        .await
        .map_err(failed)?;
    if !file.starts_with(&folder) {
        return Err(Error::storage(format!("{path} is outside the catalogue")));
    }
    let limit = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    let file = tokio::fs::File::open(file).await.map_err(failed)?;
    file.take(limit)
        .read_to_end(&mut bytes)
        .await
        .map_err(failed)?;
    if bytes.len() > most {
        return Err(Error::storage(format!(
            "{path} is larger than {most} bytes"
        )));
    }
    Ok(bytes)
}

/// The keys a catalogue of this site is checked with: the site's own, or, for the official
/// catalogue only, those that come with Corlith.
fn anchors(settings: &PluginSettings) -> Anchors {
    let own = &settings.catalogue;
    if !own.keys.is_empty() {
        return Anchors {
            working: own.keys.clone(),
            charter: 0,
            reserve: own.reserve.clone(),
        };
    }
    if own.is_official() {
        return Anchors {
            working: settings.official.working.clone(),
            charter: settings.official.charter,
            reserve: settings.official.reserve.clone(),
        };
    }
    Anchors::default()
}

/// Whether the official catalogue is to be browsed by a build that came without its keys.
pub fn lacks_keys(settings: &PluginSettings) -> bool {
    settings.catalogue.enabled
        && settings.catalogue.is_official()
        && anchors(settings).working.is_empty()
}

/// What is said at every start of such a build.
pub const NO_KEYS: &str = "this build of Corlith has no keys for the official plugins: \
     Browse shows none, and packages signed by Corlith are not trusted. Releases are built with \
     CORLITH_RELEASE=1, which refuses to leave them out";

fn outside(ctx: &AppContext) -> PathBuf {
    ctx.settings.plugins.dir.join(OUTSIDE)
}

/// The newest numbers by the file outside the database, for each catalogue (by [`row_id`]).
fn seen_outside(ctx: &AppContext) -> BTreeMap<String, Seen> {
    let text = match std::fs::read_to_string(outside(ctx).join(SEEN)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return BTreeMap::new(),
        Err(error) => {
            tracing::warn!(%error, "could not read which list of plugins was the newest");
            return BTreeMap::new();
        }
    };
    serde_json::from_str(&text).unwrap_or_else(|error| {
        tracing::warn!(%error, "the file about the newest list of plugins is damaged");
        BTreeMap::new()
    })
}

/// Note `seen` there, unless something newer is.
fn note_seen_outside(ctx: &AppContext, seen: &Seen) -> std::io::Result<()> {
    let mut all = seen_outside(ctx);
    let id = row_id(ctx);
    if all.get(&id).is_some_and(|known| known >= seen) {
        return Ok(());
    }
    all.insert(id, seen.clone());
    let folder = outside(ctx);
    std::fs::create_dir_all(&folder)?;
    let part = folder.join(format!("{SEEN}.{}.partial", uuid::Uuid::new_v4()));
    std::fs::write(&part, serde_json::to_vec(&all)?)?;
    std::fs::rename(&part, folder.join(SEEN))
}

/// The version of Corlith that runs.
pub fn corlith_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version::new(0, 0, 0))
}

#[derive(Debug, Clone, Default)]
struct Row {
    file: Option<String>,
    kept: Kept,
    opened_at: Option<DateTime<Utc>>,
    tried_at: Option<DateTime<Utc>>,
    looked_at: Option<DateTime<Utc>>,
    problem: Option<Problem>,
    daily: Option<bool>,
    revision: i64,
}

type Stored = (
    Option<String>,
    String,
    Option<Timestamp>,
    Option<Timestamp>,
    Option<Timestamp>,
    Option<String>,
    Option<bool>,
    i64,
);

fn row_id(ctx: &AppContext) -> String {
    sha256(ctx.settings.plugins.catalogue.address.as_bytes())
}

async fn row(ctx: &AppContext, db: &Db) -> Result<Row> {
    let stored: Option<Stored> = db
        .fetch_optional(
            &Query::select()
                .columns([
                    "file",
                    "kept",
                    "opened_at",
                    "tried_at",
                    "looked_at",
                    "problem",
                    "daily",
                    "revision",
                ])
                .from(KEPT)
                .and_where(Expr::col("id").eq(row_id(ctx)))
                .to_owned(),
        )
        .await?;
    let Some((file, kept, opened, tried, looked, problem, daily, revision)) = stored else {
        return Ok(Row::default());
    };
    let time = |at: Option<Timestamp>| at.map(|at| at.as_datetime());
    // Losing what was kept would let an old catalogue in again, unseen.
    let mut kept: Kept = serde_json::from_str(&kept).map_err(Error::internal)?;
    kept.seen = kept.seen.max(seen_outside(ctx).remove(&row_id(ctx)));
    Ok(Row {
        file,
        kept,
        opened_at: time(opened),
        tried_at: time(tried),
        looked_at: time(looked),
        problem: problem.and_then(|problem| serde_json::from_str(&problem).ok()),
        daily,
        revision,
    })
}

/// Write `row` if nobody did since it was read.
async fn write(ctx: &AppContext, db: &Db, row: &Row) -> Result<bool> {
    let id = row_id(ctx);
    let kept = serde_json::to_string(&row.kept).map_err(Error::internal)?;
    db.execute(
        &Query::insert()
            .into_table(KEPT)
            .columns(["id", "kept", "revision"])
            .values([
                id.as_str().into(),
                serde_json::to_string(&Kept::default())
                    .map_err(Error::internal)?
                    .into(),
                0_i64.into(),
            ])
            .map_err(Error::internal)?
            .on_conflict(insert_ignore(&["id"]))
            .to_owned(),
    )
    .await?;
    let time = |at: Option<DateTime<Utc>>| at.map(Timestamp::saturating);
    let problem = match &row.problem {
        Some(problem) => Some(serde_json::to_string(problem).map_err(Error::internal)?),
        None => None,
    };
    let written = db
        .execute(
            &Query::update()
                .table(KEPT)
                .value("file", row.file.clone())
                .value("kept", kept)
                .value("opened_at", time(row.opened_at))
                .value("tried_at", time(row.tried_at))
                .value("looked_at", time(row.looked_at))
                .value("problem", problem)
                .value("daily", row.daily)
                .value("revision", row.revision + 1)
                .and_where(Expr::col("id").eq(id))
                .and_where(Expr::col("revision").eq(row.revision))
                .to_owned(),
        )
        .await?;
    Ok(written == 1)
}

/// Change what is kept, again from the start when another server was faster.
async fn change<T>(ctx: &AppContext, db: &Db, mut by: impl FnMut(&mut Row) -> T) -> Result<T> {
    for _ in 0..TRIES {
        let mut row = row(ctx, db).await?;
        let made = by(&mut row);
        if write(ctx, db, &row).await? {
            return Ok(made);
        }
    }
    Err(Error::conflict("the catalogue is being updated"))
}

/// Remember that an administrator opened it: from now on it may be fetched.
pub(crate) async fn store_opened(ctx: &AppContext, db: &Db) -> Result<()> {
    let now = ctx.clock.now();
    change(ctx, db, |row| {
        row.opened_at.get_or_insert(now);
    })
    .await
}

pub(crate) async fn store_daily(ctx: &AppContext, db: &Db, daily: bool) -> Result<()> {
    change(ctx, db, |row| row.daily = Some(daily)).await
}

/// What this site has.
pub async fn shelf(ctx: &AppContext) -> Result<Shelf> {
    let settings = &ctx.settings.plugins.catalogue;
    let mut shelf = Shelf {
        enabled: settings.enabled,
        from: settings.place(),
        remote: !settings.is_folder(),
        opened: false,
        daily: None,
        may_look_daily: settings.daily_look,
        looked_at: None,
        problem: None,
        no_keys: lacks_keys(&ctx.settings.plugins),
        old: false,
        catalogue: None,
    };
    if !settings.enabled {
        return Ok(shelf);
    }
    let row = row(ctx, &ctx.db).await?;
    shelf.opened = row.opened_at.is_some();
    shelf.daily = row.daily;
    shelf.looked_at = row.looked_at;
    shelf.problem.clone_from(&row.problem);
    let Some(file) = &row.file else {
        return Ok(shelf);
    };
    // By what it says: a copy that was changed in the database is another.
    let digest = sha256(file.as_bytes());
    let known = format!("{digest} {} {:?}", row.revision, row.kept.seen);
    let remembered = {
        let memory = ctx.browse.0.lock().unwrap_or_else(PoisonError::into_inner);
        memory.clone().filter(|(name, _)| *name == known)
    };
    let checked = if let Some((_, checked)) = remembered {
        checked
    } else {
        // Checked as when it came: the keys may have changed since, or the database.
        let trust = Trust::new(anchors(&ctx.settings.plugins), row.kept);
        let checked = SignedCatalogue::read(file.as_bytes())
            .map_err(|_| Refused::Unreadable)
            .and_then(|file| {
                trust
                    .read_again(&file)
                    .map(|accepted| Arc::new(accepted.catalogue))
                    .map_err(|refusal| Refused::from(&refusal))
            });
        *ctx.browse.0.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((known, checked.clone()));
        checked
    };
    match checked {
        Ok(catalogue) => {
            let now = u64::try_from(ctx.clock.now().timestamp()).unwrap_or(0);
            shelf.old = catalogue.age_days(now) > OLD_AFTER_DAYS;
            shelf.catalogue = Some(catalogue);
        }
        Err(why) => shelf.problem = Some(Problem::Refused { why }),
    }
    Ok(shelf)
}

/// Fetch the catalogue and keep it if this site takes it. `None`: it did.
pub async fn look(ctx: &AppContext) -> Result<Option<Problem>> {
    let settings = &ctx.settings.plugins.catalogue;
    if !settings.enabled {
        return Err(Error::access_denied(said(msg!("kernel-browse-off"))));
    }
    if row(ctx, &ctx.db).await?.opened_at.is_none() {
        return Err(Error::access_denied(said(msg!("kernel-browse-not-opened"))));
    }
    if lacks_keys(&ctx.settings.plugins) {
        // Nobody is asked for what could not be taken.
        return Ok(Some(Problem::Refused {
            why: Refused::NoKeys,
        }));
    }
    let place = Place::of(settings)?;
    let fetched = place.fetch(ctx, None, MAX_FILE_BYTES, WAIT_LIST).await;
    let now = ctx.clock.now();
    let read = match &fetched {
        Ok(bytes) => as_kept(bytes).map_err(|error| (Refused::Unreadable, error)),
        Err(error) => {
            tracing::warn!(%error, "could not fetch the catalogue of plugins");
            let problem = Some(Problem::Unreachable);
            return change(ctx, &ctx.db, |row| {
                row.tried_at = Some(now);
                row.problem.clone_from(&problem);
                problem.clone()
            })
            .await;
        }
    };
    let anchors = anchors(&ctx.settings.plugins);
    let problem = change(ctx, &ctx.db, |row| {
        let mut trust = Trust::new(anchors.clone(), row.kept.clone());
        let taken = match &read {
            Ok((file, text)) => trust
                .accept(file)
                .map(|_| text)
                .map_err(|refusal| (Refused::from(&refusal), refusal.to_string())),
            Err((why, error)) => Err((*why, error.to_string())),
        };
        row.tried_at = Some(now);
        // The reserve's word counts, whatever came with it.
        row.kept = trust.kept().clone();
        row.problem = match taken {
            Ok(text) => {
                row.file = Some(text.clone());
                row.looked_at = Some(now);
                None
            }
            Err((why, reason)) => {
                tracing::warn!(%reason, "the catalogue of plugins was refused");
                Some(Problem::Refused { why })
            }
        };
        row.problem.clone()
    })
    .await?;
    if problem.is_none() {
        if let Some(seen) = &row(ctx, &ctx.db).await?.kept.seen
            && let Err(error) = note_seen_outside(ctx, seen)
        {
            tracing::warn!(%error, "could not note which list of plugins is the newest");
        }
        if let Some(catalogue) = shelf(ctx).await?.catalogue {
            forget_pictures(ctx, &catalogue).await;
        }
    }
    Ok(problem)
}

/// The file in `bytes`, and the text of it that is kept: what was read, written anew, and tried.
/// Whatever else stood in the file is not kept, so nothing can be taken now and be unreadable
/// later.
fn as_kept(bytes: &[u8]) -> Result<(SignedCatalogue, String)> {
    let file = SignedCatalogue::read(bytes)?;
    let text = serde_json::to_string(&file).map_err(Error::internal)?;
    if SignedCatalogue::read(text.as_bytes())? != file {
        return Err(Error::invalid(
            "catalogue",
            "it does not read back the same",
        ));
    }
    Ok((file, text))
}

/// The daily look, if an administrator wanted one and it is due. Whether it looked.
pub async fn look_daily(ctx: &AppContext) -> Result<bool> {
    let settings = &ctx.settings.plugins.catalogue;
    if !settings.enabled || !settings.daily_look {
        return Ok(false);
    }
    let row = row(ctx, &ctx.db).await?;
    let due = row
        .tried_at
        .is_none_or(|at| ctx.clock.now().signed_duration_since(at) >= DAILY);
    if row.opened_at.is_none() || row.daily != Some(true) || !due {
        return Ok(false);
    }
    look(ctx).await?;
    Ok(true)
}

/// The package of `release`, if it is the one the catalogue lists.
pub(crate) async fn package(ctx: &AppContext, release: &Release) -> Result<Vec<u8>> {
    let place = Place::of(&ctx.settings.plugins.catalogue)?;
    let most = usize::try_from(release.size).unwrap_or(usize::MAX);
    let bytes = place
        .fetch(ctx, Some(&release.path), most, WAIT_PACKAGE)
        .await
        .map_err(|error| {
            tracing::warn!(%error, "could not fetch a package from the catalogue");
            Error::invalid("plugin", msg!("kernel-browse-package-unreachable"))
        })?;
    release.check_file(&bytes).map_err(|error| {
        tracing::error!(%error, path = %release.path, "a package is not the one the catalogue lists");
        Error::invalid("plugin", msg!("kernel-browse-package-differs"))
    })?;
    Ok(bytes)
}

fn pictures(ctx: &AppContext) -> PathBuf {
    outside(ctx)
}

/// The picture with this digest and its type, from this server's copy if there is one. Only a
/// picture the catalogue lists is fetched.
pub async fn picture(ctx: &AppContext, digest: &str) -> Result<Option<(Vec<u8>, &'static str)>> {
    let Some(catalogue) = shelf(ctx).await?.catalogue else {
        return Ok(None);
    };
    let listed = catalogue
        .plugins
        .iter()
        .flat_map(|entry| &entry.pictures)
        .find(|picture| picture.sha256 == digest);
    let Some(listed) = listed else {
        return Ok(None);
    };
    let copy = pictures(ctx).join(&listed.sha256);
    if let Ok(bytes) = tokio::fs::read(&copy).await
        && sha256(&bytes) == listed.sha256
        && let Some(mime) = picture_type(&bytes)
    {
        return Ok(Some((bytes, mime)));
    }
    let place = Place::of(&ctx.settings.plugins.catalogue)?;
    let most = usize::try_from(listed.size).unwrap_or(usize::MAX);
    let fetched = place
        .fetch(ctx, Some(&listed.path), most, WAIT_PICTURE)
        .await;
    let bytes = match fetched {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!(%error, "could not fetch a picture of the catalogue");
            return Ok(None);
        }
    };
    let Some(mime) = picture_type(&bytes).filter(|_| sha256(&bytes) == listed.sha256) else {
        tracing::warn!(path = %listed.path, "a picture is not the one the catalogue lists");
        return Ok(None);
    };
    // A copy is a convenience: without one it is fetched again.
    let _ = tokio::fs::create_dir_all(pictures(ctx)).await;
    if let Err(error) = tokio::fs::write(&copy, &bytes).await {
        tracing::debug!(%error, "could not keep a picture of the catalogue");
    }
    Ok(Some((bytes, mime)))
}

/// Delete the copies of pictures `catalogue` does not list.
async fn forget_pictures(ctx: &AppContext, catalogue: &Catalogue) {
    let Ok(mut files) = tokio::fs::read_dir(pictures(ctx)).await else {
        return;
    };
    while let Ok(Some(file)) = files.next_entry().await {
        let name = file.file_name();
        let listed = catalogue
            .plugins
            .iter()
            .flat_map(|entry| &entry.pictures)
            .any(|picture| name.to_str() == Some(picture.sha256.as_str()));
        if !listed && name.to_str().is_some_and(|name| !name.starts_with(SEEN)) {
            let _ = tokio::fs::remove_file(file.path()).await;
        }
    }
}

/// Where a plugin of the catalogue stands on this site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum State {
    /// It can be installed. `before`: it was here and was uninstalled.
    Available { version: Version, before: bool },
    /// The version on offer, or a newer one, is here.
    Installed { installed: Version, enabled: bool },
    /// A newer version is on offer.
    Update {
        installed: Version,
        version: Version,
        /// It, or one it skips, closes a known hole.
        security: bool,
        /// Signed by another key than the installed one: it will be reviewed as such.
        other_publisher: bool,
    },
    /// The newer version is here and waits: for its age (until then, Unix seconds) or for a
    /// decision.
    Waiting {
        installed: Version,
        version: Version,
        until: Option<u64>,
        security: bool,
    },
    /// No version works with this Corlith: why the newest does not.
    Misfit { misfit: Misfit },
    /// Every version that would work was withdrawn: why the newest was.
    Withdrawn { reason: String },
    /// This site does not trust who signed it: the key's fingerprint, and the name the catalogue
    /// gives, if it presents them.
    Untrusted {
        publisher: String,
        name: Option<String>,
    },
}

/// Why an installed version is no longer to be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Withdrawn {
    pub reason: String,
    /// Not this version alone: everything its publisher's key signed. Revoking the key stops it.
    pub by_key: bool,
}

/// The site's side of the comparison with the catalogue.
#[derive(Debug)]
pub struct Here {
    installed: BTreeMap<Identifier, InstalledPlugin>,
    /// Every plugin that was ever installed.
    before: BTreeSet<Identifier>,
    policy: InstallPolicy,
    corlith: Version,
}

impl Here {
    pub async fn now(ctx: &AppContext) -> Result<Self> {
        let installed = ctx.plugins.list().await?;
        Ok(Self {
            installed: installed
                .into_iter()
                .map(|plugin| (plugin.id.clone(), plugin))
                .collect(),
            before: ctx.plugins.manager().ever_installed().await,
            policy: crate::governance::plugins::install_policy(ctx).await?,
            corlith: corlith_version(),
        })
    }

    pub fn installed(&self, id: &Identifier) -> Option<&InstalledPlugin> {
        self.installed.get(id)
    }

    fn trusts(&self, id: &Identifier, publisher: &str) -> bool {
        !self.policy.revokes(Some(publisher))
            && (self.policy.allow_unsigned
                || self.policy.keys_for(id).iter().any(|key| key == publisher))
    }

    /// The release of `entry` that Install or Update would bring now.
    pub fn offered<'a>(&self, catalogue: &Catalogue, entry: &'a Entry) -> Option<&'a Release> {
        entry
            .offered(&self.corlith, &catalogue.withdrawn_publishers)
            .filter(|release| self.trusts(&entry.id, &release.publisher))
    }

    pub fn state(&self, catalogue: &Catalogue, entry: &Entry) -> State {
        let offered = entry.offered(&self.corlith, &catalogue.withdrawn_publishers);
        if let Some(plugin) = self.installed.get(&entry.id) {
            let installed = plugin.version.clone();
            let newer = |version: &Version| *version > installed;
            if let Some(waiting) = &plugin.candidate
                && newer(&waiting.version)
                && offered.is_none_or(|release| release.version <= waiting.version)
            {
                return State::Waiting {
                    version: waiting.version.clone(),
                    until: waiting.soak_until,
                    security: entry.closes_a_hole(&installed, &waiting.version),
                    installed,
                };
            }
            return match offered {
                Some(release)
                    if newer(&release.version) && self.trusts(&entry.id, &release.publisher) =>
                {
                    State::Update {
                        security: entry.closes_a_hole(&installed, &release.version),
                        other_publisher: plugin.verification.key()
                            != Some(release.publisher.as_str()),
                        version: release.version.clone(),
                        installed,
                    }
                }
                _ => State::Installed {
                    installed,
                    enabled: plugin.status == PluginStatus::Enabled,
                },
            };
        }
        let Some(release) = offered else {
            let newest = entry.versions.first();
            if let Some(misfit) = newest.and_then(|release| release.misfit(&self.corlith)) {
                return State::Misfit { misfit };
            }
            let of_key = newest.and_then(|release| {
                let mut keys = catalogue.withdrawn_publishers.iter();
                keys.find(|key| key.key == release.publisher)
            });
            let reason = newest
                .and_then(|release| release.withdrawn.clone())
                .or_else(|| of_key.map(|key| key.reason.clone()));
            return State::Withdrawn {
                reason: reason.unwrap_or_default(),
            };
        };
        if self.trusts(&entry.id, &release.publisher) {
            State::Available {
                version: release.version.clone(),
                before: self.before.contains(&entry.id),
            }
        } else {
            State::Untrusted {
                publisher: crate::plugins::key_fingerprint(&release.publisher),
                name: catalogue.publisher(&entry.id).map(|by| by.name.clone()),
            }
        }
    }

    /// Why the version that is installed is no longer to be used, if the catalogue says so.
    pub fn withdrawn(&self, catalogue: &Catalogue, id: &Identifier) -> Option<Withdrawn> {
        let installed = self.installed.get(id)?;
        let key = installed.verification.key();
        let of_version = catalogue
            .find(id)
            .and_then(|entry| entry.release(&installed.version))
            // Another publisher's plugin of the same name and number is another plugin.
            .filter(|release| key == Some(release.publisher.as_str()))
            .and_then(|release| release.withdrawn.clone());
        let by_key = of_version.is_none();
        let reason = of_version.or_else(|| {
            let mut keys = catalogue.withdrawn_publishers.iter();
            keys.find(|withdrawn| key == Some(withdrawn.key.as_str()))
                .map(|withdrawn| withdrawn.reason.clone())
        })?;
        Some(Withdrawn { reason, by_key })
    }

    /// Installed plugins (no themes) that the catalogue does not list.
    pub fn unlisted(&self, catalogue: &Catalogue) -> Vec<&InstalledPlugin> {
        self.installed
            .values()
            .filter(|plugin| !plugin.manifest.is_theme() && catalogue.find(&plugin.id).is_none())
            .collect()
    }
}

/// What is new for the installed plugins, for the line on the plugins page and the dashboard.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct News {
    /// Newer versions on offer that are not here yet.
    pub updates: Vec<NewVersion>,
    /// Newer versions that are here and wait.
    pub waiting: Vec<NewVersion>,
    /// Installed versions that are no longer to be used.
    pub withdrawn: Vec<WithdrawnHere>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewVersion {
    pub id: Identifier,
    pub name: String,
    pub installed: Version,
    pub version: Version,
    pub security: bool,
    /// When a waiting one becomes active on its own (Unix seconds).
    pub until: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WithdrawnHere {
    pub id: Identifier,
    pub name: String,
    pub version: Version,
    #[serde(flatten)]
    pub withdrawn: Withdrawn,
}

impl News {
    pub fn is_empty(&self) -> bool {
        self.updates.is_empty() && self.waiting.is_empty() && self.withdrawn.is_empty()
    }
}

/// [`News`] by what is kept: nothing is asked of anybody.
pub async fn news(ctx: &AppContext) -> Result<News> {
    let mut news = News::default();
    let Some(catalogue) = shelf(ctx).await?.catalogue else {
        return Ok(news);
    };
    let here = Here::now(ctx).await?;
    for plugin in here.installed.values() {
        if let Some(withdrawn) = here.withdrawn(&catalogue, &plugin.id) {
            news.withdrawn.push(WithdrawnHere {
                id: plugin.id.clone(),
                name: plugin.manifest.name.clone(),
                version: plugin.version.clone(),
                withdrawn,
            });
        }
        let Some(entry) = catalogue.find(&plugin.id) else {
            continue;
        };
        let new = |installed, version, security, until| NewVersion {
            id: entry.id.clone(),
            name: entry.name.clone(),
            installed,
            version,
            security,
            until,
        };
        match here.state(&catalogue, entry) {
            State::Update {
                installed,
                version,
                security,
                ..
            } => news.updates.push(new(installed, version, security, None)),
            State::Waiting {
                installed,
                version,
                until,
                security,
            } => news.waiting.push(new(installed, version, security, until)),
            _ => {}
        }
    }
    Ok(news)
}

/// How a list of plugins is ordered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    /// The best match first when words were given, else by name.
    #[default]
    Best,
    Name,
    /// The latest version first.
    Updated,
    /// The plugin that joined last first.
    Newest,
}

/// The plugins with every one of `words` somewhere in what is said of them, in `category`.
pub fn find<'a>(
    catalogue: &'a Catalogue,
    words: &str,
    category: Option<&str>,
    sort: Sort,
) -> Vec<&'a Entry> {
    let words: Vec<String> = words
        .split_whitespace()
        .take(20)
        .map(corlith_search::text::fold)
        .collect();
    // How near the word is to the name: lower is nearer, none is no match.
    let rank = |entry: &Entry| -> Option<usize> {
        let fold = |text: &str| corlith_search::text::fold(text);
        let name = fold(&entry.name);
        let near: Vec<String> = entry
            .keywords
            .iter()
            .chain(&entry.categories)
            .chain([&entry.summary])
            .map(|text| fold(text))
            .collect();
        let far = entry.texts.about.iter().chain(&entry.texts.can);
        let far: Vec<String> = far.map(|text| fold(text)).collect();
        words.iter().try_fold(0, |sum, word| {
            let rank = if name.starts_with(word.as_str()) {
                0
            } else if name.contains(word.as_str()) || entry.id.as_str().contains(word.as_str()) {
                1
            } else if near.iter().any(|text| text.contains(word.as_str())) {
                3
            } else if far.iter().any(|text| text.contains(word.as_str())) {
                9
            } else {
                return None;
            };
            Some(sum + rank)
        })
    };
    let mut found: Vec<(usize, &Entry)> = catalogue
        .plugins
        .iter()
        .filter(|entry| category.is_none_or(|name| entry.categories.iter().any(|c| c == name)))
        .filter_map(|entry| Some((rank(entry)?, entry)))
        .collect();
    let name = |entry: &Entry| (entry.name.to_lowercase(), entry.id.clone());
    let latest = |entry: &Entry| entry.versions.first().map_or(0, |v| v.released_at);
    let first = |entry: &Entry| entry.versions.last().map_or(0, |v| v.released_at);
    found.sort_by(|(a_rank, a), (b_rank, b)| {
        let order = match sort {
            Sort::Best => a_rank.cmp(b_rank),
            Sort::Name => std::cmp::Ordering::Equal,
            Sort::Updated => latest(b).cmp(&latest(a)),
            Sort::Newest => first(b).cmp(&first(a)),
        };
        order.then_with(|| name(a).cmp(&name(b)))
    });
    found.into_iter().map(|(_, entry)| entry).collect()
}

/// The categories in use, by name, with how many plugins each has.
pub fn categories(catalogue: &Catalogue) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for category in catalogue.plugins.iter().flat_map(|entry| &entry.categories) {
        *counts.entry(category).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(name, count)| (name.to_owned(), count))
        .collect()
}
