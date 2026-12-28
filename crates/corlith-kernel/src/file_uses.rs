//! Which stored files are in use (thirty-first review X3; thirty-second review Y1–Y3).
//!
//! **The rule.** A file is kept while a row of `file_references` names it; garbage collection
//! applies that one rule (`corlith_media`'s `unused`), and keeps any file it names, whatever
//! its age. Deletion through the library is refused only while a row uses the file *live*
//! (`corlith_media::KEEPS_ONLY` lists the rows that only keep it: an earlier revision, a name
//! introduced by someone who could not attach the file, an unsaved working copy). An administrator's purge
//! ([`crate::media::MediaService::purge`]) deletes a file whatever names it. Every place that
//! can name a file records what it names there, at write time, in the writing transaction:
//!
//! | Place | Recorded by |
//! |---|---|
//! | An entity's file and image fields, and files inside structured values | the media recorder ([`EntityUses`], a `BeforeCommit` of every entity storage), in the entity write's own transaction: rows per field, which may show the file |
//! | Anything else an entity's values name — formatted text, links, URLs, ids | the same recorder, through [`Namer`]: a name a save introduces is in use when that save's writer may attach the file and kept only otherwise; a name already recorded keeps its marker whoever saves (thirty-third review Z1) |
//! | Each revision (a pending version included) | the same recorder: the revision holds what it names; a trimmed or deleted revision holds nothing (its rows go with the entity's delete, or before the next collection) |
//! | Configuration documents (theme settings and their logo, site settings, placements and pieces, menus, listings, mail texts, overlays of configuration translation, imports) | [`ConfigStore::watch`](corlith_entity::ConfigStore::watch): every set, import, rename and removal, in its transaction. Subtype documents are written past the store (open item (b)): read again before each collection |
//! | Key/value entries (plugins' data and settings) | [`KvStore::watch`](corlith_entity::KvStore::watch): every set and removal, in its transaction |
//! | Plugins' records | [`crate::plugin_records`]: every write, deletion and expiry, in its transaction. Those written since are read again before each collection, and all of them once a format changed ([`read_plugin_records`]) |
//! | Files plugins saved | [`crate::plugin_media`]: with the file's note and its removal, in their transaction |
//! | Working copies | [`crate::editorial::working::save`], in its transaction (kept only); copies removed are forgotten before each collection |
//! | Redirects | [`crate::paths::changes::save_redirect`] and `delete_redirect`, in their transaction; removed ones forgotten before each collection |
//!
//! What a value names is read by one function, [`Namer::named`] ([`corlith_media::named`]):
//! any string holding a file's id in any spelling once decoded, and markup read through the
//! text pipeline (formatted text as its format renders it, and as written).
//!
//! **Text formats.** What formatted text names depends on its format, so the record of the items
//! is complete only for the formats they were read with (fifty-seventh review AX1). It holds a
//! digest of those ([`ItemsRead`]); collection runs only while that is the digest of the formats
//! stored at that moment ([`FormatsNow::state`]). Otherwise the collection job first reads every
//! item that holds formatted text again ([`read_items`]), with the formats stored now whatever its
//! instance holds, and goes on at the next run where it was stopped. However often formats change,
//! that is one reading for each run of the job, and the run that ends it collects.
//!
//! **Late saves.** A save is not held up by any of this. It may read its text with formats that are
//! out of date: by the moment another instance takes to notice a change, or because the change
//! lands while it runs. So each collection first reads again, with the formats stored now, the
//! revisions the database recorded since an hour before the last such reading began
//! ([`read_late_saves`], [`LATE_SAVES_MS`]). They are found by `entity_revisions.recorded_at`, the
//! database's clock (fifty-ninth review AZ8): no instance's clock decides whether a save is seen, but
//! for revisions without that time, which a release from before it was stored writes: those are found
//! by the time in their id.
//!
//! That reading has a place of its own ([`LateSaves`]), so a run that is stopped goes on where it
//! was (fifty-ninth review AZ1). A save commits after the moment it is recorded at, so one may
//! appear behind that place. Two things catch it. `since` moves only when a reading reached the end,
//! and then to where that reading *began*: the next one starts an hour before. And a reading that
//! took more than one run compares, before it counts as done, the revisions it read with those
//! that are there now ([`Seen`]), whenever they were recorded. It does so part by part
//! ([`LatePart`]) and reads again only the parts that differ, each once: a revision that was removed
//! makes one part differ, too, but does not send the reading back to its start (sixty-second review
//! BC1). How far such a part was read again is kept as well (sixty-seventh review BH2).
//!
//! **Plugins' records** are late saves, too. They need no time: each plugin's writes are numbered,
//! one after another, and what has a higher number than the last one read is new
//! ([`read_plugin_records`]). All are read again, since a write does not make its instance look whether
//! the formats changed, so it is read with those the instance last looked at.
//!
//! **A clock that was set back** records what is saved now before what was saved then. Each run of
//! the job looks at it first ([`look_at_the_clock`]); if it is behind the moment the last run began,
//! the items are read from the start (sixty-second review BC2).
//!
//! **A place that fails** holds collection, and is listed the moment it fails (fifty-ninth review
//! AZ2). How far the items were read stays before it, so it is read again at each run until it
//! succeeds. The run goes on past it for a while ([`PassLimits::look_on`], or until
//! [`UNREADABLE_LISTED`] places failed), only to list the others: whoever repairs them sees them
//! together, not one each hour, and a run that cannot end in success does not take the job's whole
//! time. A run takes from the list what it has read, and what is gone (sixty-seventh review BH3).
//!
//! What is left, all of it for an address that only parsing brings together ([`corlith_media::named`]
//! lists them; every other spelling is read from the string itself, whatever the format does:
//! fifty-fourth review AU9):
//!
//! - a file only a text names whose format does not show the address **is not in use**, and is
//!   collected. A later change of the format shows a missing file;
//! - a save with outdated formats that commits once the last reading has passed its place, until
//!   the deletions of the same run are over; and one whose transaction stays open for more than an
//!   hour after its revision was recorded, by the database's clock: also for a moment only, if that
//!   clock is set forward meanwhile;
//! - such a save after the database's clock was set back by more than an hour, if the next run of the
//!   job finds it no longer behind the moment the last one began: none began for as long as the clock
//!   was set back by, or it was put right again before one did.
//!
//! **Existing sites.** [`record_existing`] records what was stored before this rule existed
//! (values of every entity and every revision, plugins' records and the files they saved,
//! configuration, key/value entries, working copies, redirects), reads what was saved meanwhile as late saves are (fifty-ninth review AZ3) and
//! then marks the site recorded ([`USES_VERSION`]); collection refuses to run until it has
//! ([`crate::media::MediaService::collect_garbage`]). The collection job does the same first when it
//! is needed, going on where its last run was stopped; `corlith db record-file-uses` runs it on
//! demand, from the start.
//!
//! **Bounded batches** (fifty-ninth review AZ4). A pass reads and records in transactions that each
//! hold at most [`PassLimits::bytes`] of stored values, or one value that is larger, and a number of
//! rows. An item's revisions are read in as many of them as they take, and the item counts as read
//! only with the last ([`ItemPlace`]). On SQLite, a pause before each lets a waiting save have the
//! write lock ([`Pass::begin`]). How far a run got is stored now and then, not after each
//! ([`KEEP_EVERY`]).
//!
//! **Passes that are not the writer only add** (thirty-second review Y2). The backfill and the
//! reading again before each collection read each batch inside a write transaction with the
//! rows locked (so they see what was last committed, never an earlier snapshot; the late saves,
//! whose revisions nobody changes, are read right before it) and add what
//! they find; they never remove or replace a row a writer recorded. Removal is the writers'
//! (and the statements that forget a holder whose row is gone, which check it is gone).
//!
//! [`PLACES`] classifies every stored column that can hold text, JSON or an id of every table;
//! the tripwire test (`tests/file_uses.rs`) fails when a table or column is added without
//! saying whether it can name a file and, if it can, how that is recorded.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::boxed::Boxed;
use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result};
use corlith_db::sea_query::{Cond, Expr, ExprTrait, Func, Order, Query, SelectStatement};
use corlith_db::sqlx::types::Json;
use corlith_db::{Dialect, Timestamp, Tx};
use corlith_entity::{BeforeCommit, Deleting, KvStore, NamedValues, Written};
use corlith_media::{DRAFT, FileStore, KEPT, Markup};
use serde_json::Value;
use uuid::Uuid;

use crate::context::AppContext;
use crate::text::FormatsNow;

/// The version of what [`record_existing`] records; raised whenever a new place is recorded
/// or the record changes shape, so existing sites record it once more before anything is
/// collected. 2: each revision holds what it names (thirty-second review Y1), and a working
/// copy's files are kept only. 3: ids spelled with character references are read from the text
/// itself, also where its markup takes too much to parse (fifty-third review AT1); ids beside line
/// breaks, across a broken percent escape and with Markdown escapes, too (fifty-fourth review AU1,
/// AU2, AU9; no release had recorded version 3 before that). 4: addresses with a NUL character, or
/// that go on in the next line of a Markdown quote or list item, in text and plain values alike;
/// and the formats the items were read with are part of the record (fifty-seventh review AX1, AX6).
/// 5: plugins' records and the files plugins saved: code that marked version 4 without them took a
/// changed format for read once the items were, and collected what only a plugin's record shows.
///
/// Instances on older code must be stopped before the first one on a raised version starts
/// (`docs/guide/self-hosting.md`, "Upgrade"): until the new version is marked they collect on the
/// old record, and what they save afterwards is recorded as they read it.
pub const USES_VERSION: i64 = 5;
/// Where the recorded version is kept (the media module's key/value namespace).
pub(crate) const RECORDED_NAMESPACE: &str = "media";
pub(crate) const RECORDED_KEY: &str = "file_uses_recorded";
/// Where the text formats the items were read with are kept ([`ItemsRead`]), in that namespace.
pub(crate) const ITEMS_KEY: &str = "file_uses_items";
/// The most rows of configuration documents, key/value entries, working copies or redirects read in
/// one transaction.
const BATCH: u64 = 200;
/// The most items, or late saves, read in one transaction: rendering what it read holds the only
/// write lock on SQLite.
const ITEMS_BATCH: u64 = 20;
/// How long before the last reading of the late saves began a revision may have been recorded and
/// still not have been seen by it, in milliseconds: longer than any save's transaction stays open.
const LATE_SAVES_MS: u64 = 3_600_000;
/// After this long without a whole reading of the late saves, in milliseconds, a warning stands.
const BEHIND_MS: u64 = 24 * LATE_SAVES_MS;
/// The longest a pass waits after a transaction on SQLite: a save that waits for the write lock asks
/// for it every tenth of a second at the least.
const TURN: Duration = Duration::from_millis(120);
/// Rows of ids read at a time by [`seen_between`].
const IDS_BATCH: u64 = 1_000;
/// The most parts a reading of the late saves is kept in ([`LateSaves::parts`]). Stored as JSON they
/// take about 150 bytes each, and a key/value entry holds 64 KiB.
const LATE_PARTS: usize = 128;
/// How often at most a pass stores how far it got, once it has done so [`KEPT_AT_FIRST`] times: a
/// run that is stopped reads what it read since again.
const KEEP_EVERY: Duration = Duration::from_secs(1);
/// How many times a run stores how far it got before [`KEEP_EVERY`] counts.
const KEPT_AT_FIRST: u32 = 10;

/// How much a pass reads at once, and how far it goes on once it cannot succeed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassLimits {
    /// Bytes of stored values read in one transaction. A larger value is read alone.
    pub bytes: u64,
    /// Revisions of items read in one transaction.
    pub revisions: u64,
    /// How many transactions of items the collection job goes on for after a place failed, to list
    /// the others that do.
    pub look_on: u32,
}

impl Default for PassLimits {
    fn default() -> Self {
        Self {
            bytes: 512 * 1024,
            revisions: 200,
            look_on: 500,
        }
    }
}

/// Reads what a stored value names ([`corlith_media::named_files`]), markup through the text
/// pipeline.
///
/// Recent readings are remembered for a short while ([`Memo`]; thirty-third review Z5): a save
/// reads its values when it is validated, before its write transaction, and the recorder reads
/// the same values again inside it — on SQLite while holding the database's only write lock.
/// A reading is keyed by the value's content and the version of the text formats it was read
/// with (thirty-fourth review AA6), so a format changed meanwhile is read anew. What it
/// guarantees: the formatted text is rendered outside the lock unless more than
/// [`RECENT_READINGS`] other values (or more than [`REMEMBERED_NAMES`] names) were read in
/// between, or the stored value comes back from the database in another form (MySQL normalises
/// JSON numbers); the recorder then renders it again inside the transaction — the same reading,
/// only slower.
#[derive(Debug, Clone)]
pub struct Namer {
    formats: FormatsNow,
    recent: Arc<std::sync::Mutex<Memo>>,
}

/// The readings [`Namer`] remembers, by digest of (formats version, value), oldest first.
#[derive(Debug, Default)]
struct Memo {
    readings: std::collections::VecDeque<Reading>,
    /// The names all readings hold, to bound the memory they take.
    names: usize,
}

/// One remembered reading: the digest of what was read, when, and what it names.
#[derive(Debug)]
struct Reading {
    digest: [u8; 32],
    at: std::time::Instant,
    named: Vec<Uuid>,
}

/// How many readings [`Namer`] remembers: more than the saves a site validates and records at
/// once.
const RECENT_READINGS: usize = 256;
/// How many names all remembered readings may hold in all (a reading over it is not kept).
const REMEMBERED_NAMES: usize = 65_536;
/// How long a reading is remembered.
const READING_KEPT: std::time::Duration = std::time::Duration::from_secs(60);

impl Memo {
    /// The key of `value` read with formats `version`.
    fn digest(version: &str, value: &Value) -> Option<[u8; 32]> {
        use sha2::Digest as _;
        let bytes = serde_json::to_vec(value).ok()?;
        let mut hash = sha2::Sha256::new();
        hash.update(
            u64::try_from(version.len())
                .unwrap_or(u64::MAX)
                .to_be_bytes(),
        );
        hash.update(version.as_bytes());
        hash.update(&bytes);
        Some(hash.finalize().into())
    }

    /// The remembered reading of `digest` at `now`, forgetting the expired ones.
    fn get(&mut self, digest: &[u8; 32], now: std::time::Instant) -> Option<Vec<Uuid>> {
        while self
            .readings
            .front()
            .is_some_and(|reading| now.duration_since(reading.at) >= READING_KEPT)
        {
            self.pop();
        }
        self.readings
            .iter()
            .find(|reading| &reading.digest == digest)
            .map(|reading| reading.named.clone())
    }

    /// Remember `named` for `digest`, forgetting the oldest readings to make room.
    fn put(&mut self, digest: [u8; 32], at: std::time::Instant, named: &[Uuid]) {
        if named.len() > REMEMBERED_NAMES {
            return;
        }
        while self.readings.len() >= RECENT_READINGS || self.names + named.len() > REMEMBERED_NAMES
        {
            if !self.pop() {
                break;
            }
        }
        self.names += named.len();
        self.readings.push_back(Reading {
            digest,
            at,
            named: named.to_vec(),
        });
    }

    fn pop(&mut self) -> bool {
        match self.readings.pop_front() {
            Some(reading) => {
                self.names = self.names.saturating_sub(reading.named.len());
                true
            }
            None => false,
        }
    }
}

impl Namer {
    pub(crate) fn new(formats: FormatsNow) -> Self {
        Self {
            formats,
            recent: Arc::default(),
        }
    }

    /// The URLs `markup` loads or links to: formatted text as its format renders it (when
    /// this process knows the format) and as written; any other markup as written. Markup that
    /// takes too much to parse is refused and lists none here. The text itself is searched for
    /// ids, too ([`corlith_media::named::ids_in`]), so that loses only an address that parsing
    /// alone brings together; and text its format cannot render is shown escaped, so it loads
    /// nothing.
    fn urls(&self, markup: Markup<'_>) -> Vec<String> {
        let (value, format) = match markup {
            Markup::Formatted { value, format } => (value, Some(format)),
            Markup::Raw(value) => (value, None),
        };
        let mut urls = corlith_text::urls_in(value).unwrap_or_default();
        if let Some(rendered) = format
            .and_then(|format| self.formats.get(format))
            .and_then(|format| format.render(value).ok())
            .and_then(|html| html.urls().ok())
        {
            urls.extend(rendered);
        }
        urls
    }

    /// Every file `value` may name (candidates: recording keeps those that exist).
    pub fn named(&self, value: &Value) -> Vec<Uuid> {
        let Some(digest) = Memo::digest(&self.formats.version(), value) else {
            return self.read(value);
        };
        let now = std::time::Instant::now();
        if let Some(named) = self
            .recent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&digest, now)
        {
            return named;
        }
        let named = self.read(value);
        self.recent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .put(digest, now, &named);
        named
    }

    fn read(&self, value: &Value) -> Vec<Uuid> {
        corlith_media::named_files(value, &|markup| self.urls(markup))
            .into_iter()
            .collect()
    }
}

/// Records what configuration documents and key/value entries name, with their writes.
#[derive(Debug, Clone)]
pub(crate) struct Recorder {
    pub(crate) namer: Namer,
    pub(crate) files: FileStore,
}

#[async_trait]
impl NamedValues for Recorder {
    fn named(&self, data: &Value) -> Vec<Uuid> {
        self.namer.named(data)
    }

    async fn record(&self, tx: &mut Tx, holder: &str, named: &[Uuid]) -> Result<()> {
        self.files.record_held_in(tx, holder, named).await
    }
}

/// Where a pass that reads stored values may be held by a test ([`EntityUses::pause_passes_at`]).
#[cfg(any(test, feature = "testing"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassPoint {
    /// Before a batch of configuration documents is read and recorded.
    Configuration,
    /// Before a batch of items is read again, after a change of a text format or a save.
    Items,
    /// Between two transactions, where the first gave way to other writers.
    GaveWay,
    /// Before the stored state is asked for warnings ([`standing_warnings`]).
    Warnings,
}

/// A test's hold on the passes: called at each [`PassPoint`].
#[cfg(any(test, feature = "testing"))]
pub type PassPause = Arc<
    dyn Fn(PassPoint) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

#[derive(Default)]
struct UsesState {
    recorder: OnceLock<Arc<dyn BeforeCommit>>,
    #[cfg(any(test, feature = "testing"))]
    fail: std::sync::atomic::AtomicBool,
    #[cfg(any(test, feature = "testing"))]
    pause: OnceLock<PassPause>,
    #[cfg(any(test, feature = "testing"))]
    fail_places: std::sync::Mutex<BTreeSet<String>>,
    #[cfg(any(test, feature = "testing"))]
    limits: std::sync::Mutex<Option<PassLimits>>,
}

/// The work every entity write transaction runs to record what it names (thirty-second review
/// Y3): the media module's recorder, bound once it is built ([`bind`](Self::bind)). A write
/// before that fails — a save that cannot record what it names is not made. Cheap to clone.
#[derive(Clone, Default)]
pub struct EntityUses {
    state: Arc<UsesState>,
}

impl std::fmt::Debug for EntityUses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EntityUses")
            .field("bound", &self.state.recorder.get().is_some())
            .finish()
    }
}

impl EntityUses {
    /// Bind the recorder (once; a second binding is refused and logged).
    pub(crate) fn bind(&self, recorder: Arc<dyn BeforeCommit>) {
        if self.state.recorder.set(recorder).is_err() {
            tracing::error!("the recorder of what entities name was bound twice");
        }
    }

    fn recorder(&self) -> Result<&Arc<dyn BeforeCommit>> {
        #[cfg(any(test, feature = "testing"))]
        if self
            .state
            .fail
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(Error::internal(
                "recording what an entity names failed (a test's failure)",
            ));
        }
        self.state
            .recorder
            .get()
            .ok_or_else(|| Error::internal("what entities name cannot be recorded yet"))
    }

    /// Make the next recording fail (tests only).
    #[cfg(any(test, feature = "testing"))]
    pub fn fail_next(&self) {
        self.state
            .fail
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Hold every later pass at its [`PassPoint`]s with `at` (tests only; once).
    #[cfg(any(test, feature = "testing"))]
    pub fn pause_passes_at(&self, at: PassPause) {
        if self.state.pause.set(at).is_err() {
            tracing::error!("passes were paused twice");
        }
    }

    /// Make every pass fail to record the places named in `places` (`item <id>`, or a holder name
    /// such as `config:<name>`), or none (tests only).
    #[cfg(any(test, feature = "testing"))]
    pub fn fail_recording_of(&self, places: impl IntoIterator<Item = String>) {
        *self
            .state
            .fail_places
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = places.into_iter().collect();
    }

    #[cfg(any(test, feature = "testing"))]
    fn fails(&self, place: &str) -> bool {
        self.state
            .fail_places
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(place)
    }

    /// Have every later pass read within `limits` (tests only).
    #[cfg(any(test, feature = "testing"))]
    pub fn limit_passes(&self, limits: PassLimits) {
        *self
            .state
            .limits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(limits);
    }

    fn limits(&self) -> PassLimits {
        #[cfg(any(test, feature = "testing"))]
        if let Some(limits) = *self
            .state
            .limits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            return limits;
        }
        PassLimits::default()
    }

    #[cfg(any(test, feature = "testing"))]
    async fn pause(&self, point: PassPoint) {
        if let Some(pause) = self.state.pause.get() {
            pause(point).await;
        }
    }
}

#[async_trait]
impl BeforeCommit for EntityUses {
    async fn run(&self, tx: &mut Tx, written: &[Written]) -> Result<()> {
        self.recorder()?.run(tx, written).await
    }

    async fn deleting(&self, tx: &mut Tx, deleting: &[Deleting]) -> Result<()> {
        self.recorder()?.deleting(tx, deleting).await
    }
}

/// The holder name of working copy `id`.
pub fn working_copy_holder(id: Uuid) -> String {
    format!("working_copy:{}", id.hyphenated())
}

/// The holder name of redirect `id`.
pub fn redirect_holder(id: Uuid) -> String {
    format!("redirect:{}", id.hyphenated())
}

/// What the places [`unreadable`] lists begin with where they are items, and plugins' records.
const ITEM: &str = "item ";
const PLUGIN_RECORD: &str = "plugin_record:";

/// What [`record_existing`] read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recorded {
    pub entities: u64,
    pub revisions: u64,
    pub documents: u64,
    pub entries: u64,
    pub working_copies: u64,
    pub redirects: u64,
    /// Plugins' records, and the files plugins saved.
    pub plugins: u64,
    /// Places whose recording failed (thirty-third review Z4): the site is not marked recorded
    /// while any does, and they are listed by [`unreadable`].
    pub failed: u64,
}

/// Where the places a pass could not record are kept (the media module's key/value
/// namespace): `{ "total": n, "listed": [..] }`, replaced by each full pass.
pub(crate) const UNREADABLE_KEY: &str = "file_uses_unreadable";
/// The most failed places one pass lists by name.
const UNREADABLE_LISTED: usize = 20;

/// What a pass could not record (thirty-third review Z4): how many places, and the first few
/// by name (an item's id, a configuration document's, key/value entry's, working copy's or
/// redirect's holder name).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Unreadable {
    pub total: u64,
    pub listed: Vec<String>,
}

impl Unreadable {
    fn add(&mut self, place: String, error: &Error) {
        tracing::warn!(%place, %error, "a stored place's file uses could not be recorded");
        self.total += 1;
        if self.listed.len() < UNREADABLE_LISTED {
            self.listed.push(place);
        }
    }
}

/// The places the last pass could not record (empty when it recorded every one).
pub async fn unreadable(ctx: &AppContext) -> Result<Unreadable> {
    let namespace = Identifier::new(RECORDED_NAMESPACE)?;
    Ok(ctx
        .kv
        .namespace(namespace)
        .get(UNREADABLE_KEY)
        .await?
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default())
}

/// Keep what a pass could not record, shown by `corlith db check-file-uses` and as a warning
/// ([`standing_warnings`]) while any place fails.
async fn remember_unreadable(ctx: &AppContext, found: &Unreadable) -> Result<()> {
    let store = ctx.kv.namespace(Identifier::new(RECORDED_NAMESPACE)?);
    if found.total == 0 {
        store.delete(UNREADABLE_KEY).await?;
        return Ok(());
    }
    store
        .set(
            UNREADABLE_KEY,
            &serde_json::to_value(found).map_err(Error::internal)?,
        )
        .await
}

/// What an administrator should know about the record of file uses, from what is stored: the same
/// on every instance, whichever ran the collection job (fifty-ninth review AZ7).
pub async fn standing_warnings(ctx: &AppContext) -> Result<Vec<String>> {
    #[cfg(any(test, feature = "testing"))]
    ctx.media.uses().pause(PassPoint::Warnings).await;
    let mut found = Vec::new();
    let unreadable = unreadable(ctx).await?;
    if unreadable.total > 0 {
        found.push(format!(
            "{} stored place(s) could not be read for the files they name: no file is collected \
             until they are (see `corlith db check-file-uses`)",
            unreadable.total
        ));
    }
    let version = recorded_version(ctx).await?;
    let read = items_read(&ctx.kv).await?;
    if version < USES_VERSION {
        if read.is_some_and(|read| read.recording) {
            found.push(
                "The files stored content names are being recorded for this version: no file is \
                 collected until that is done, which each hourly collection run goes on with (see \
                 `corlith db check-file-uses`)"
                    .to_owned(),
            );
        }
    } else if version == USES_VERSION {
        // The formats as this instance keeps them, looked at again as for any page.
        ctx.text.formats().await?;
        match read {
            Some(read) if read.is_whole_with(&ctx.text.formats_now()) => {
                if let Some(since) = read.behind(ctx).await? {
                    let why = if unreadable.total > 0 {
                        "a stored place cannot be read, which holds it"
                    } else {
                        "the hourly collection runs go on with it, but none got to its end in its \
                         time"
                    };
                    found.push(format!(
                        "What was saved since {since} has not been read in full for the files it \
                         names: {why}. No file is collected until it has (see `corlith db \
                         check-file-uses`)"
                    ));
                }
            }
            _ => found.push(
                "The text formats have changed since the items were read for the files they name, \
                 or the database's clock was set back: no file is collected until they have been \
                 read again, which each hourly collection run goes on with (see `corlith db \
                 check-file-uses`)"
                    .to_owned(),
            ),
        }
    }
    Ok(found)
}

/// Since when what was saved has not been read in full, when that is a day or more and a run began
/// to: collection waits for it (fifty-ninth review AZ1). Either a place fails ([`unreadable`]), or no
/// run gets to the end in its time.
pub async fn late_saves_behind(ctx: &AppContext) -> Result<Option<Timestamp>> {
    match items_read(&ctx.kv).await? {
        Some(read) => read.behind(ctx).await,
        None => Ok(None),
    }
}

/// One place a pass records, as read.
enum Stored {
    Entity {
        id: Uuid,
        entity_type: String,
        named: BTreeSet<Uuid>,
        revisions: BTreeMap<Uuid, BTreeSet<Uuid>>,
    },
    Held {
        holder: String,
        named: Vec<Uuid>,
        marker: &'static str,
    },
    /// A plugin's record, whose row says whether it holds anything: its removal goes by that. Read
    /// in the plugin's life `life` ([`RecordsPlace`]).
    PluginRecord {
        life: Uuid,
        at: RecordPlace,
        version: i64,
        named: Vec<Uuid>,
    },
}

/// A plugin's record: the plugin, the collection and the id.
#[derive(Debug, Clone)]
struct RecordPlace(String, String, String);

impl RecordPlace {
    fn holder(&self) -> String {
        crate::plugin_records::holder(&self.0, &self.1, &self.2)
    }

    /// The version of the record, if there is one in the plugin's life `life`, which nobody changes
    /// until `tx` ends: what writes for a plugin takes its row first.
    async fn version_in(&self, tx: &mut Tx, life: Uuid) -> Result<Option<i64>> {
        let Self(plugin, collection, id) = self;
        if records_row(tx, plugin)
            .await?
            .is_none_or(|row| row.life != Some(life))
        {
            return Ok(None);
        }
        let found: Option<(i64,)> = tx
            .fetch_optional(
                &Query::select()
                    .column("version")
                    .from(crate::plugin_services::RECORDS)
                    .and_where(Expr::col("plugin").eq(plugin.as_str()))
                    .and_where(Expr::col("collection").eq(collection.as_str()))
                    .and_where(Expr::col("id").eq(id.as_str()))
                    .lock_shared()
                    .to_owned(),
            )
            .await?;
        Ok(found.map(|(version,)| version))
    }
}

impl Stored {
    fn label(&self) -> String {
        match self {
            Self::Entity { id, .. } => format!("{ITEM}{id}"),
            Self::Held { holder, .. } => holder.clone(),
            Self::PluginRecord { at, .. } => at.holder(),
        }
    }

    async fn record(&self, ctx: &AppContext, tx: &mut Tx) -> Result<()> {
        #[cfg(any(test, feature = "testing"))]
        if ctx.media.uses().fails(&self.label()) {
            return Err(Error::internal(
                "recording this place fails (a test's failure)",
            ));
        }
        let files = ctx.media.files();
        match self {
            Self::Entity {
                id,
                entity_type,
                named,
                revisions,
            } => {
                files
                    .keep_for_entity_in(tx, entity_type, *id, named, revisions)
                    .await
            }
            Self::Held {
                holder,
                named,
                marker,
            } => files.keep_held_in(tx, holder, named, marker).await,
            Self::PluginRecord {
                life,
                at,
                version,
                named,
            } => {
                if named.is_empty() {
                    return Ok(());
                }
                // Not of a record written again or deleted since it was read, where this
                // transaction is not the one that read it: nothing would take it back.
                if at.version_in(tx, *life).await? != Some(*version) {
                    return Ok(());
                }
                tx.execute(
                    &Query::update()
                        .table(crate::plugin_services::RECORDS)
                        .value("names_files", true)
                        .and_where(Expr::col("plugin").eq(at.0.as_str()))
                        .and_where(Expr::col("collection").eq(at.1.as_str()))
                        .and_where(Expr::col("id").eq(at.2.as_str()))
                        .and_where(Expr::col("names_files").eq(false))
                        .to_owned(),
                )
                .await?;
                files.keep_held_in(tx, &at.holder(), named, KEPT).await
            }
        }
    }
}

/// What the parts of one pass share.
struct Pass<'a> {
    ctx: &'a AppContext,
    namer: Namer,
    limits: PassLimits,
    /// Run by the collection job, which has a time limit, and not on demand.
    by_job: bool,
    failed: Unreadable,
    /// What earlier runs could not record and this one has not read yet.
    earlier: Unreadable,
    /// When the last transaction got the write lock.
    turn: Instant,
    /// Whether plugins' records are to be read from the start, whatever was read of them: on demand,
    /// the first time ([`read_plugin_records`]).
    records_from_start: bool,
    /// The plugins' records read.
    plugins: u64,
}

impl<'a> Pass<'a> {
    async fn new(ctx: &'a AppContext, formats: &FormatsNow, by_job: bool) -> Result<Self> {
        Ok(Self {
            ctx,
            namer: Namer::new(formats.clone()),
            limits: ctx.media.uses().limits(),
            by_job,
            failed: Unreadable::default(),
            earlier: unreadable(ctx).await?,
            turn: Instant::now(),
            records_from_start: !by_job,
            plugins: 0,
        })
    }

    /// The next transaction of the pass, once the last one gave way.
    async fn begin(&mut self) -> Result<Tx> {
        self.give_way().await;
        let tx = self.ctx.db.begin_write().await?;
        // The wait for the lock is no reason to leave it alone for longer.
        self.turn = Instant::now();
        Ok(tx)
    }

    /// Leave the write lock of SQLite alone for as long as the last transaction held it, up to
    /// [`TURN`], whether it recorded anything or was dropped (sixty-second review BC4). A save waits
    /// by asking again and again, so one transaction right behind the other would keep it out until
    /// it gives up, however short each is (fifty-ninth review AZ4).
    async fn give_way(&mut self) {
        if self.ctx.db.dialect() == Dialect::Sqlite {
            tokio::time::sleep(self.turn.elapsed().min(TURN)).await;
        }
        #[cfg(any(test, feature = "testing"))]
        self.ctx.media.uses().pause(PassPoint::GaveWay).await;
        self.turn = Instant::now();
    }

    /// Record one batch, read locked in `tx`, in `tx`. If one place fails, the batch is rolled
    /// back and each place recorded in a transaction of its own, from what was read (recording
    /// only adds, so a value read before a later write never takes anything away): one place that
    /// cannot be recorded never stops the others, and is counted in `failed` (thirty-third review
    /// Z4). What failed is stored at once: the run may be stopped before it ends (fifty-ninth
    /// review AZ2).
    ///
    /// Boxed ([`corlith_core::boxed`]).
    fn record<'p>(&'p mut self, tx: Tx, places: &'p [Stored]) -> Boxed<'p, Result<()>> {
        Box::pin(self.record_now(tx, places))
    }

    async fn record_now(&mut self, tx: Tx, places: &[Stored]) -> Result<()> {
        let ctx = self.ctx;
        let mut tx = tx;
        let mut whole = Ok(());
        for place in places {
            whole = place.record(ctx, &mut tx).await;
            if whole.is_err() {
                break;
            }
        }
        if whole.is_ok() {
            tx.commit().await?;
            return self.were_read(places).await;
        }
        drop(tx);
        let failures = self.failed.total;
        for place in places {
            self.give_way().await;
            // Recording only adds, from what was read: a place that loses a lock conflict is
            // recorded again (thirty-fifth review AB4).
            let recorded = ctx
                .db
                .retry_transient(|| async {
                    let mut tx = ctx.db.begin_write().await?;
                    place.record(ctx, &mut tx).await?;
                    tx.commit().await
                })
                .await;
            if let Err(error) = recorded {
                self.failed.add(place.label(), &error);
            }
        }
        if self.failed.total > failures {
            remember_unreadable(ctx, &self.failed).await?;
        }
        self.were_read(places).await
    }

    /// These were read: those an earlier run listed fail no longer.
    async fn were_read(&mut self, places: &[Stored]) -> Result<()> {
        if self.earlier.listed.is_empty() {
            return Ok(());
        }
        let read: BTreeSet<String> = places.iter().map(Stored::label).collect();
        self.no_longer_fail(|place| read.contains(place)).await
    }

    /// Take the places `read` knows from the list an earlier run left: they were read since, or are
    /// gone (sixty-seventh review BH3). Once this run has found one that fails, its own list stands.
    async fn no_longer_fail(&mut self, read: impl Fn(&str) -> bool) -> Result<()> {
        let listed = self.earlier.listed.len();
        self.earlier.listed.retain(|place| !read(place));
        let taken = u64::try_from(listed - self.earlier.listed.len()).unwrap_or(u64::MAX);
        if taken == 0 || self.failed.total > 0 {
            return Ok(());
        }
        // Those beyond the listed ones have no name to know them by. The next run that finds one
        // lists it.
        self.earlier.total = if self.earlier.listed.is_empty() {
            0
        } else {
            self.earlier.total.saturating_sub(taken)
        };
        remember_unreadable(self.ctx, &self.earlier).await
    }

    /// Whether a part that had `failures` before it and has a place that failed now is to end:
    /// it went on for `went_on` transactions since.
    fn has_seen_enough(&self, failures: u64, went_on: &mut u32) -> bool {
        *went_on = went_on.saturating_add(1);
        let listed = u64::try_from(UNREADABLE_LISTED).unwrap_or(u64::MAX);
        self.by_job && (self.failed.total - failures >= listed || *went_on > self.limits.look_on)
    }
}

/// The bytes the value of `column` takes as text.
fn size_of(dialect: Dialect, column: &'static str) -> Result<Expr> {
    let column = [Expr::col(column)];
    match dialect {
        Dialect::Postgres => corlith_db::frag_with(
            dialect,
            "CAST(octet_length(CAST(? AS text)) AS bigint)",
            column,
        ),
        Dialect::MySql => corlith_db::frag_with(dialect, "CAST(length(?) AS SIGNED)", column),
        Dialect::Sqlite => corlith_db::frag_with(dialect, "length(CAST(? AS BLOB))", column),
    }
}

/// How many values of these `sizes`, in order, fit in the `room` left, which they take. With
/// `one`, the first fits however large it is.
fn fitting(sizes: impl IntoIterator<Item = i64>, room: &mut u64, one: bool) -> u64 {
    let mut fit = 0;
    for size in sizes {
        let size = u64::try_from(size).unwrap_or(0);
        if size > *room && !(one && fit == 0) {
            break;
        }
        *room = room.saturating_sub(size);
        fit += 1;
    }
    fit
}

/// Whether what was stored before [`USES_VERSION`] has been recorded.
pub async fn recorded(ctx: &AppContext) -> Result<bool> {
    Ok(recorded_version(ctx).await? >= USES_VERSION)
}

/// The version of the record of what is stored ([`USES_VERSION`] once [`record_existing`] ran
/// on this code; 0 before any).
pub async fn recorded_version(ctx: &AppContext) -> Result<i64> {
    let namespace = Identifier::new(RECORDED_NAMESPACE)?;
    Ok(ctx
        .kv
        .namespace(namespace)
        .get(RECORDED_KEY)
        .await?
        .and_then(|value| value.as_i64())
        .unwrap_or(0))
}

/// The reading of the items the record rests on. Each part is true by itself, whoever wrote it
/// last: of two passes at once, either's may stand.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ItemsRead {
    /// The [`USES_VERSION`] of the code that read them: another finds more or less in them.
    version: i64,
    /// Whether this belongs to a recording of the whole site ([`record_existing`]) that has not
    /// marked it yet: every item is read then, and otherwise only those with formatted text.
    recording: bool,
    /// The formats they were read with ([`FormatsNow::state`]; fifty-seventh review AX1).
    formats: String,
    /// How far they were read; none once every one has been.
    after: Option<ItemPlace>,
    /// What was recorded before this (the database's clock, in milliseconds) has been read, but for
    /// saves that took their time to commit: what was recorded from [`LATE_SAVES_MS`] before it on
    /// is read again before each collection. When the reading of the items began, then when the last
    /// reading of the late saves that reached the end did.
    since: u64,
    /// The reading of the late saves that has not reached the end, if a run was stopped in one.
    late: Option<LateSaves>,
    /// The database's clock when a run of the job last began, in milliseconds
    /// ([`look_at_the_clock`]); 0 where an earlier build stored this.
    #[serde(default)]
    clock: u64,
}

/// How far the items were read, in the order of their ids: all before `item`, and of `item` its
/// own values and its revisions up to `revision`; all of it when there is none (fifty-ninth review
/// AZ4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ItemPlace {
    item: Uuid,
    revision: Option<Uuid>,
}

impl ItemPlace {
    /// Behind all of `item`.
    fn behind(item: Uuid) -> Self {
        Self {
            item,
            revision: None,
        }
    }
}

/// A reading of the late saves under way (fifty-ninth review AZ1).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct LateSaves {
    /// When it began (the database's clock, in milliseconds): what [`ItemsRead::since`] becomes.
    began: u64,
    /// The last revision read.
    after: LatePlace,
    /// The revisions read.
    seen: Seen,
    /// The same, in parts that lie one behind the other: where revisions appeared or went since,
    /// only their part is read again (sixty-second review BC1). What is not in one of these yet is
    /// the last part, up to `after` ([`part`](Self::part)). A part being read again is two: what was
    /// read again, and the rest (sixty-seventh review BH2).
    #[serde(default)]
    parts: Vec<LatePart>,
    /// How many revisions a part holds at least before the next begins, where that is more than
    /// [`ITEMS_BATCH`].
    #[serde(default)]
    each: u64,
}

/// The revisions a reading of the late saves read behind the part before this, up to `last`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct LatePart {
    last: LatePlace,
    seen: Seen,
}

impl LateSaves {
    /// A reading that begins at `began` with what was recorded from `from` on.
    fn begin(began: u64, from: u64) -> Self {
        Self {
            began,
            after: LatePlace::before(from),
            seen: Seen::default(),
            parts: Vec::new(),
            each: 0,
        }
    }

    /// These, in their order, were read next.
    fn read(&mut self, places: &[LatePlace]) {
        for place in places {
            self.seen.add(place.id);
            self.after = *place;
        }
        let each = std::cmp::Ord::max(self.each, ITEMS_BATCH);
        let Some(open) = self.part(self.parts.len()) else {
            return;
        };
        if open.seen.count < each {
            return;
        }
        self.parts.push(open);
        self.join_parts();
    }

    /// Join the parts two by two once there are [`LATE_PARTS`]: one holds a few batches, or about a
    /// sixty-fourth of what was read.
    fn join_parts(&mut self) {
        if self.parts.len() < LATE_PARTS {
            return;
        }
        self.parts = self
            .parts
            .chunks(2)
            .filter_map(|joined| {
                let mut part = *joined.last()?;
                if let [first, _] = joined {
                    part.seen = part.seen.with(first.seen);
                }
                Some(part)
            })
            .collect();
        self.each = std::cmp::Ord::max(self.each, ITEMS_BATCH).saturating_mul(2);
    }

    /// The part at `index`; behind the stored ones the one not stored yet, and then none.
    fn part(&self, index: usize) -> Option<LatePart> {
        if index == self.parts.len() {
            let stored = self
                .parts
                .iter()
                .fold(Seen::default(), |all, part| all.with(part.seen));
            return Some(LatePart {
                last: self.after,
                seen: self.seen.without(stored),
            });
        }
        self.parts.get(index).copied()
    }

    /// The part at `index`, which begins behind `start`, is to be read again: it becomes a part with
    /// what was read again, nothing yet, and one with the rest.
    fn split(&mut self, index: usize, start: LatePlace) {
        self.parts.insert(
            std::cmp::Ord::min(index, self.parts.len()),
            LatePart {
                last: start,
                seen: Seen::default(),
            },
        );
    }

    /// `places`, in their order, were read again and go from the part behind `index` to the one there.
    /// The rest now holds what was seen of the whole but for these: that is what is there only if
    /// nothing changed in the whole. So a run that goes on here reads the rest again, too.
    fn read_again(&mut self, index: usize, places: &[LatePlace]) {
        for place in places {
            if let Some(rest) = self.parts.get_mut(index + 1) {
                rest.seen.take(place.id);
            }
            if let Some(part) = self.parts.get_mut(index) {
                part.seen.add(place.id);
                part.last = *place;
            }
        }
    }

    /// All behind the part at `index` up to the end of the next was read again: they are one part,
    /// which holds what was read.
    fn join_read_again(&mut self, index: usize) {
        let Some(rest) = self.part(index + 1) else {
            return;
        };
        self.seen = self.seen.without(rest.seen);
        let read = self.parts.remove(index);
        if let Some(part) = self.parts.get_mut(index) {
            part.seen = read.seen;
        }
    }
}

/// A place in the order the database recorded the revisions in: by time (microseconds), then id.
/// Those without a time come first: a release from before it was stored wrote them, and one that
/// runs beside this may still.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
struct LatePlace {
    at: Option<i64>,
    id: Uuid,
}

impl LatePlace {
    fn of(at: Option<Timestamp>, id: Uuid) -> Self {
        Self {
            at: at.map(|at| at.as_datetime().timestamp_micros()),
            id,
        }
    }

    /// Before everything recorded from `from` (milliseconds) on. Without a time, the one in the id
    /// has to do.
    fn before(from: u64) -> Self {
        Self {
            at: None,
            id: Uuid::from_u128(u128::from(from) << 80),
        }
    }

    /// Before every revision with a time recorded from `from` on.
    fn before_recorded(from: u64) -> Self {
        Self {
            at: Some(i64::try_from(from.saturating_mul(1_000)).unwrap_or(i64::MAX)),
            id: Uuid::nil(),
        }
    }

    /// The time of a place that has one.
    fn recorded(self) -> Option<Timestamp> {
        self.at.map(|at| {
            Timestamp::saturating(
                chrono::DateTime::from_timestamp_micros(at).unwrap_or(chrono::DateTime::UNIX_EPOCH),
            )
        })
    }
}

/// Where a reading of the late saves ends, so that saves made meanwhile do not keep it from ending:
/// the last revision without a time (nil for none), and the latest time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LateEnd {
    untimed: Uuid,
    recorded: Option<Timestamp>,
}

/// Which revisions a reading saw: how many, and their ids combined so that order does not matter.
/// Two sets that differ, by a revision that appeared or by one that is gone, are as good as never
/// the same here: version 7 ids hold 74 random bits, and none is chosen by who saves.
///
/// The count wraps: of the rest of a part being read again ([`LateSaves::read_again`]) more may have
/// been taken than it had, and both add up to what there is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Seen {
    count: u64,
    ids: Uuid,
}

impl Seen {
    fn add(&mut self, id: Uuid) {
        *self = self.with(Self { count: 1, ids: id });
    }

    fn take(&mut self, id: Uuid) {
        *self = self.without(Self { count: 1, ids: id });
    }

    /// These and `other`, which has none of them.
    fn with(self, other: Self) -> Self {
        Self {
            count: self.count.wrapping_add(other.count),
            ids: Uuid::from_u128(self.ids.as_u128() ^ other.ids.as_u128()),
        }
    }

    /// These but for `some` of them.
    fn without(self, some: Self) -> Self {
        Self {
            count: self.count.wrapping_sub(some.count),
            ids: Uuid::from_u128(self.ids.as_u128() ^ some.ids.as_u128()),
        }
    }
}

impl ItemsRead {
    /// A reading of the items with `formats` that begins now.
    async fn begin(ctx: &AppContext, formats: &FormatsNow, recording: bool) -> Result<Self> {
        let now = database_now(ctx).await?;
        Ok(Self {
            version: USES_VERSION,
            recording,
            formats: formats.state(),
            after: Some(ItemPlace::behind(Uuid::nil())),
            since: now,
            late: None,
            clock: now,
        })
    }

    /// Whether this code reads the items with `formats` as this reading does.
    fn is_with(&self, formats: &FormatsNow) -> bool {
        self.version == USES_VERSION && self.formats == formats.state()
    }

    /// What plugins' records are marked as read with (`plugin_record_stores.names_read_with`). Code
    /// from before their rows had an identity left out the word, and a number it stored may count the
    /// records of a plugin's earlier life (sixty-seventh review BH1): that is not relied on.
    fn records_read_with(&self) -> String {
        format!("{}:life:{}", self.version, self.formats)
    }

    /// Whether every item was read with `formats`.
    fn is_whole_with(&self, formats: &FormatsNow) -> bool {
        self.is_with(formats) && self.after.is_none()
    }

    async fn behind(&self, ctx: &AppContext) -> Result<Option<Timestamp>> {
        if self.late.is_none() || database_now(ctx).await? < self.since.saturating_add(BEHIND_MS) {
            return Ok(None);
        }
        let since = i64::try_from(self.since).unwrap_or(i64::MAX);
        Ok(chrono::DateTime::from_timestamp_millis(since).map(Timestamp::saturating))
    }
}

/// How far a pass got, and whether that is stored as it goes: not by a recording on demand of a
/// site whose record is whole (it stays whole if the recording is stopped), nor where newer code
/// keeps its own.
struct Progress {
    read: ItemsRead,
    stored: bool,
    kept: Kept,
}

/// How often this run stored how far it got, and when last.
#[derive(Debug, Default)]
struct Kept {
    times: u32,
    last: Option<Instant>,
}

impl Kept {
    /// Whether it is to be stored again at `now`: each time takes a transaction of its own, which
    /// can take longer than the batch before it (sixty-second review BC5).
    fn is_due(&self, now: Instant) -> bool {
        self.times < KEPT_AT_FIRST
            || self
                .last
                .is_none_or(|last| now.saturating_duration_since(last) >= KEEP_EVERY)
    }
}

impl Progress {
    fn new(read: ItemsRead, stored: bool) -> Self {
        Self {
            read,
            stored,
            kept: Kept::default(),
        }
    }

    async fn keep(&mut self, ctx: &AppContext) -> Result<()> {
        if self.stored {
            remember_items_read(ctx, &self.read).await?;
            self.kept.times = self.kept.times.saturating_add(1);
            self.kept.last = Some(Instant::now());
        }
        Ok(())
    }

    /// [`keep`](Self::keep) after a batch, unless that was done a moment ago.
    async fn keep_when_due(&mut self, ctx: &AppContext) -> Result<()> {
        if self.kept.is_due(Instant::now()) {
            self.keep(ctx).await?;
        }
        Ok(())
    }
}

/// The database's clock, in milliseconds.
async fn database_now(ctx: &AppContext) -> Result<u64> {
    let (now,): (Timestamp,) = ctx
        .db
        .fetch_one(&corlith_db::database_clock(ctx.db.dialect())?)
        .await?;
    Ok(u64::try_from(now.as_datetime().timestamp_millis()).unwrap_or(0))
}

async fn items_read(kv: &KvStore) -> Result<Option<ItemsRead>> {
    Ok(kv
        .namespace(Identifier::new(RECORDED_NAMESPACE)?)
        .get(ITEMS_KEY)
        .await?
        .and_then(|value| serde_json::from_value(value).ok()))
}

async fn remember_items_read(ctx: &AppContext, read: &ItemsRead) -> Result<()> {
    ctx.kv
        .namespace(Identifier::new(RECORDED_NAMESPACE)?)
        .set(
            ITEMS_KEY,
            &serde_json::to_value(read).map_err(Error::internal)?,
        )
        .await
}

/// Before a run of the job: notice that the database's clock was set back since the last one began.
/// What was saved since may be recorded at any earlier time, also one the readings are done with
/// (sixty-second review BC2), and nothing stored says since when. So the items are read from the
/// start once more, in as many runs as that takes; nothing is collected before.
///
/// Looked at before anything else: a run stopped in its first part counts as well.
async fn look_at_the_clock(ctx: &AppContext) -> Result<()> {
    let Some(mut read) = items_read(&ctx.kv).await? else {
        return Ok(());
    };
    if read.version != USES_VERSION {
        return Ok(());
    }
    let now = database_now(ctx).await?;
    if now < std::cmp::Ord::max(read.since, read.clock) {
        tracing::warn!(
            "the database's clock was set back: reading the items again for the files they name \
             before any file is collected"
        );
        read.after = Some(ItemPlace::behind(Uuid::nil()));
        read.since = now;
        read.late = None;
    }
    read.clock = now;
    remember_items_read(ctx, &read).await
}

/// Whether every item was read with `formats`.
pub(crate) async fn items_read_with(kv: &KvStore, formats: &FormatsNow) -> Result<bool> {
    Ok(items_read(kv)
        .await?
        .is_some_and(|read| read.is_whole_with(formats)))
}

/// Whether every item was read for the files it names with the text formats stored now: nothing
/// is collected until it was.
pub async fn formats_recorded(ctx: &AppContext) -> Result<bool> {
    items_read_with(&ctx.kv, &ctx.text.stored().await?).await
}

/// Read again, with `formats` (those of `pass`), what formatted text in items names: every item
/// unless they were read with these formats already, then what was saved since, plugins' records
/// included. Adds only. Whether the end was reached and every place could be read.
async fn read_items(pass: &mut Pass<'_>, formats: &FormatsNow) -> Result<bool> {
    let ctx = pass.ctx;
    let read = match items_read(&ctx.kv).await? {
        Some(read) if read.is_with(formats) => ItemsRead {
            recording: false,
            ..read
        },
        _ => ItemsRead::begin(ctx, formats, false).await?,
    };
    let mut progress = Progress::new(read, true);
    if progress.read.after.is_some() {
        tracing::warn!(
            "the items are to be read again for the files they name (the text formats have changed, \
             or the database's clock was set back): doing so before any file is collected"
        );
        // Stored before the first batch: whatever stops this run, the next goes on with it.
        progress.keep(ctx).await?;
    }
    forget_removed_items(pass).await?;
    let mut recorded = Recorded::default();
    // Before the items, which may take several runs: a record that fails is listed at once.
    let records =
        progress.read.after.is_none() || read_plugin_records(pass, &progress.read).await?;
    let items = read_every_item(pass, &mut progress, ReadWhat::Formatted, &mut recorded).await?;
    Ok(records && items && read_late_saves(pass, &mut progress, ReadWhat::Formatted).await?)
}

/// Items an earlier run listed as failing that were removed since: no reading comes by them.
async fn forget_removed_items(pass: &mut Pass<'_>) -> Result<()> {
    let item = |place: &str| Uuid::parse_str(place.strip_prefix(ITEM)?).ok();
    let listed: Vec<Uuid> = pass
        .earlier
        .listed
        .iter()
        .filter_map(|place| item(place))
        .collect();
    if listed.is_empty() {
        return Ok(());
    }
    let there: Vec<(Uuid,)> = pass
        .ctx
        .db
        .fetch_all(
            &Query::select()
                .column("id")
                .from("entities")
                .and_where(Expr::col("id").is_in(listed))
                .to_owned(),
        )
        .await?;
    pass.no_longer_fail(|place| item(place).is_some_and(|id| !there.contains(&(id,))))
        .await
}

/// What a reading of one plugin's records finds in its row.
#[derive(sqlx::FromRow)]
struct RecordsRow {
    /// Which row of the plugin this is: none until a reading gives it one ([`RecordsPlace::life`]).
    life: Option<Uuid>,
    writes: i64,
    names_read: Option<i64>,
    names_read_with: Option<String>,
}

/// The row of `plugin`, taken as whatever writes for the plugin takes it first: nothing of the
/// plugin changes until `tx` ends. None where it was removed, and all it had.
async fn records_row(tx: &mut Tx, plugin: &str) -> Result<Option<RecordsRow>> {
    tx.fetch_optional(
        &Query::select()
            .columns(["life", "writes", "names_read", "names_read_with"])
            .from(crate::plugin_services::RECORD_STORES)
            .and_where(Expr::col("plugin").eq(plugin))
            .lock_exclusive()
            .to_owned(),
    )
    .await
}

/// Read the plugins' records that were written since they were last read with these formats, or all
/// of them where that was with others. Whether every one could be read.
///
/// A plugin's writes run one after another and each has a number of its own, the record's version
/// ([`crate::plugin_records`]). So what is new needs no clock: it is what has a higher number than the
/// last one read (`plugin_record_stores.names_read`, stored with what is read, in its transaction,
/// up to the first place that fails), whichever instance wrote it and with whatever formats. Each
/// plugin is read up to the last write there was as its turn began: one that writes all the time does
/// not keep this from ending.
///
/// A plugin that is removed and installed again counts from the start. So its row has an identity
/// ([`RecordsPlace::life`]), and a run that finds another ends (sixty-seventh review BH1).
async fn read_plugin_records(pass: &mut Pass<'_>, read: &ItemsRead) -> Result<bool> {
    let with = read.records_read_with();
    let from_start = std::mem::take(&mut pass.records_from_start);
    let failures = pass.failed.total;
    let mut went_on = 0;
    for plugin in plugins_with_records_to_read(pass.ctx, &with, from_start).await? {
        let Some(mut place) = begin_plugin_records(pass, &plugin, &with, from_start).await? else {
            continue;
        };
        while place.after < place.until {
            place.after = keep_plugin_records(pass, &plugin, &with, place, failures).await?;
            if pass.failed.total > failures && pass.has_seen_enough(failures, &mut went_on) {
                return Ok(false);
            }
        }
    }
    // A listed record that is still there was read, and one that is not needs no reading.
    pass.no_longer_fail(|place| place.starts_with(PLUGIN_RECORD))
        .await?;
    Ok(pass.failed.total == failures)
}

/// The plugins of which something was written since their records were read `with` what decides what
/// is found in them, or whose records were read with something else; all of them `from_start`.
async fn plugins_with_records_to_read(
    ctx: &AppContext,
    with: &str,
    from_start: bool,
) -> Result<Vec<String>> {
    let mut select = Query::select();
    select
        .column("plugin")
        .from(crate::plugin_services::RECORD_STORES)
        .order_by("plugin", Order::Asc);
    if !from_start {
        select.cond_where(
            Cond::any()
                .add(Expr::col("names_read").is_null())
                .add(Expr::col("names_read_with").is_null())
                .add(Expr::col("names_read_with").ne(with))
                .add(Expr::col("names_read").ne(Expr::col("writes"))),
        );
    }
    let found: Vec<(String,)> = ctx.db.fetch_all(&select).await?;
    Ok(found.into_iter().map(|(plugin,)| plugin).collect())
}

/// How far the reading of one plugin's records got.
#[derive(Debug, Clone, Copy)]
struct RecordsPlace {
    /// Which row of the plugin the numbers count for. The first reading of a row gives it this at
    /// random, so a row made again has none or another, whichever release made it.
    life: Uuid,
    /// The last write read.
    after: i64,
    /// The last write to read.
    until: i64,
}

/// Where the reading of the records of `plugin` begins, for good before any is read; none when it
/// was removed.
async fn begin_plugin_records(
    pass: &mut Pass<'_>,
    plugin: &str,
    with: &str,
    from_start: bool,
) -> Result<Option<RecordsPlace>> {
    let mut tx = pass.begin().await?;
    let Some(row) = records_row(&mut tx, plugin).await? else {
        return Ok(None);
    };
    let life = match row.life {
        Some(life) => life,
        None => {
            let life = Uuid::new_v4();
            tx.execute(
                &Query::update()
                    .table(crate::plugin_services::RECORD_STORES)
                    .value("life", life)
                    .and_where(Expr::col("plugin").eq(plugin))
                    .to_owned(),
            )
            .await?;
            tx.commit().await?;
            life
        }
    };
    let read = row
        .names_read
        .filter(|read| *read <= row.writes && row.names_read_with.as_deref() == Some(with));
    Ok(Some(RecordsPlace {
        life,
        after: if from_start { 0 } else { read.unwrap_or(0) },
        until: row.writes,
    }))
}

/// The next records of `plugin` behind `place`, recorded as [`keep_configuration`] does documents.
/// The last write read then.
async fn keep_plugin_records(
    pass: &mut Pass<'_>,
    plugin: &str,
    with: &str,
    place: RecordsPlace,
    failures: u64,
) -> Result<i64> {
    let RecordsPlace { life, after, until } = place;
    let mut tx = pass.begin().await?;
    let Some(row) = records_row(&mut tx, plugin).await? else {
        return Ok(until);
    };
    if row.life != Some(life) || row.writes < until {
        return Err(Error::conflict(format!(
            "the plugin {plugin} was removed and installed again while its records were read for \
             the files they name: run this again"
        )));
    }
    let next = |limit: u64| {
        Query::select()
            .from(crate::plugin_services::RECORDS)
            .and_where(Expr::col("plugin").eq(plugin))
            .and_where(Expr::col("version").gt(after))
            .and_where(Expr::col("version").lte(until))
            .order_by("version", Order::Asc)
            .limit(limit)
            .lock_shared()
            .to_owned()
    };
    let fit = next_fitting(pass, &mut tx, next(BATCH), "value").await?;
    let batch: Vec<(String, String, i64, String)> = if fit == 0 {
        Vec::new()
    } else {
        tx.fetch_all(next(fit).columns(["collection", "id", "version", "value"]))
            .await?
    };
    // Behind the last there are only numbers of records written again or deleted since.
    let last = batch.last().map_or(until, |(_, _, version, _)| *version);
    let mut unread = false;
    let mut places = Vec::new();
    for (collection, id, version, text) in batch {
        pass.plugins += 1;
        let at = RecordPlace(plugin.to_owned(), collection, id);
        match serde_json::from_str::<Value>(&text) {
            Ok(value) => places.push(Stored::PluginRecord {
                life,
                named: pass.namer.named(&value),
                at,
                version,
            }),
            Err(error) => {
                pass.failed.add(at.holder(), &Error::internal(error));
                unread = true;
            }
        }
    }
    if pass.failed.total == failures {
        tx.execute(
            &Query::update()
                .table(crate::plugin_services::RECORD_STORES)
                .value("names_read", last)
                .value("names_read_with", with)
                .and_where(Expr::col("plugin").eq(plugin))
                .to_owned(),
        )
        .await?;
    }
    pass.record(tx, &places).await?;
    if unread {
        // Once the transaction is over: this takes one of its own.
        remember_unreadable(pass.ctx, &pass.failed).await?;
    }
    Ok(last)
}

/// Read the items `progress` has not, `what` of them. How far it got is kept after each batch, up
/// to the first place that fails. Whether every one has been read.
async fn read_every_item(
    pass: &mut Pass<'_>,
    progress: &mut Progress,
    what: ReadWhat,
    recorded: &mut Recorded,
) -> Result<bool> {
    let ctx = pass.ctx;
    let Some(mut after) = progress.read.after else {
        return Ok(true);
    };
    let failures = pass.failed.total;
    let mut went_on = 0;
    loop {
        #[cfg(any(test, feature = "testing"))]
        ctx.media.uses().pause(PassPoint::Items).await;
        let Some(batch) = keep_items(pass, after, what).await? else {
            break;
        };
        after = batch.last;
        recorded.entities += batch.entities;
        recorded.revisions += batch.revisions;
        if pass.failed.total == failures {
            progress.read.after = Some(after);
            progress.keep_when_due(ctx).await?;
        } else if pass.has_seen_enough(failures, &mut went_on) {
            return Ok(false);
        }
    }
    if pass.failed.total > failures {
        return Ok(false);
    }
    progress.read.after = None;
    progress.keep(ctx).await?;
    tracing::info!("read the items for the files they name with the text formats as they are now");
    Ok(true)
}

/// Read again, `what` of them, the revisions recorded since [`LATE_SAVES_MS`] before `since`, going
/// on where a run was stopped. Whether the end was reached and every one could be read.
///
/// The end is the last revision there is when the reading gets to where the last one was as it
/// began: a site that saves faster than this reads does not keep it from ending.
async fn read_late_saves(
    pass: &mut Pass<'_>,
    progress: &mut Progress,
    what: ReadWhat,
) -> Result<bool> {
    let ctx = pass.ctx;
    let now = database_now(ctx).await?;
    // Where the clock was set back since this run began, what is saved now is recorded before
    // `since`; what was set back before that, `look_at_the_clock` noticed.
    let from = std::cmp::Ord::min(progress.read.since, now).saturating_sub(LATE_SAVES_MS);
    let stopped = progress.read.late.clone();
    let went_on = stopped.is_some();
    let mut late = stopped.unwrap_or_else(|| LateSaves::begin(now, from));
    if !plugins_with_records_to_read(ctx, &progress.read.records_read_with(), false)
        .await?
        .is_empty()
    {
        // Stored first: if no run gets to the end of the records, the warning says so.
        progress.read.late = Some(late.clone());
        progress.keep(ctx).await?;
    }
    if !read_plugin_records(pass, &progress.read).await? {
        return Ok(false);
    }
    if !read_to_the_end(pass, progress, what, from, &mut late).await? {
        return Ok(false);
    }
    // Of a reading that began in an earlier run: what appeared behind its place since would be read
    // by the next reading only, after this run's deletions.
    if went_on && !read_what_changed(pass, progress, what, from, &mut late).await? {
        return Ok(false);
    }
    // What plugins wrote while the revisions were read.
    if !read_plugin_records(pass, &progress.read).await? {
        return Ok(false);
    }
    progress.read.late = None;
    progress.read.since = late.began;
    progress.keep(ctx).await?;
    Ok(true)
}

/// The part of [`read_late_saves`] that reads, from `late` on.
async fn read_to_the_end(
    pass: &mut Pass<'_>,
    progress: &mut Progress,
    what: ReadWhat,
    from: u64,
    late: &mut LateSaves,
) -> Result<bool> {
    let ctx = pass.ctx;
    let failures = pass.failed.total;
    let mut went_on = 0;
    let mut until = last_late_saves(ctx).await?;
    let mut looked_again = false;
    loop {
        #[cfg(any(test, feature = "testing"))]
        ctx.media.uses().pause(PassPoint::Items).await;
        let read = keep_late_saves(pass, late.after, until, what).await?;
        if !read.is_empty() {
            late.read(&read);
            if pass.failed.total == failures {
                progress.read.late = Some(late.clone());
                progress.keep_when_due(ctx).await?;
            } else if pass.has_seen_enough(failures, &mut went_on) {
                return Ok(false);
            }
        } else if late.after.at.is_none() {
            // Those without a time, too, are looked for once more, and then no longer.
            let untimed = until.untimed;
            until = last_late_saves(ctx).await?;
            if looked_again || until.untimed == untimed {
                looked_again = false;
                late.after = LatePlace::before_recorded(from);
            } else {
                looked_again = true;
            }
        } else if !looked_again {
            looked_again = true;
            until = last_late_saves(ctx).await?;
        } else {
            return Ok(pass.failed.total == failures);
        }
    }
}

/// Read again the parts of `late` in which the revisions are not those that were read: one appeared
/// or went. Each part is looked at once, so this ends whatever is saved or removed meanwhile, and
/// what it did is kept batch by batch: a run that is stopped here leaves less to the next, however
/// long one part takes (sixty-second review BC1, sixty-seventh BH2). Whether every one could be read.
async fn read_what_changed(
    pass: &mut Pass<'_>,
    progress: &mut Progress,
    what: ReadWhat,
    from: u64,
    late: &mut LateSaves,
) -> Result<bool> {
    let ctx = pass.ctx;
    let failures = pass.failed.total;
    let last_untimed = last_late_saves(ctx).await?.untimed;
    let mut start = LatePlace::before(from);
    if last_untimed <= start.id && late.after.at.is_some() {
        // There are none without a time to look at.
        start = LatePlace::before_recorded(from);
    }
    // A run stopped in a part leaves one more.
    late.join_parts();
    let mut index = 0;
    while let Some(part) = late.part(index) {
        let until = LateEnd {
            untimed: if part.last.at.is_none() {
                part.last.id
            } else {
                last_untimed
            },
            recorded: part.last.recorded(),
        };
        if seen_between(ctx, from, start, part.last, until).await? != part.seen {
            late.split(index, start);
            let mut after = start;
            while after < part.last {
                #[cfg(any(test, feature = "testing"))]
                ctx.media.uses().pause(PassPoint::Items).await;
                let mut read = keep_late_saves(pass, after, until, what).await?;
                if pass.failed.total > failures {
                    return Ok(false);
                }
                if let Some(last) = read.last() {
                    after = *last;
                    read.retain(|place| *place <= part.last);
                    late.read_again(index, &read);
                    progress.read.late = Some(late.clone());
                    progress.keep_when_due(ctx).await?;
                } else if after.at.is_none() && part.last.at.is_some() {
                    after = LatePlace::before_recorded(from);
                } else {
                    break;
                }
            }
            late.join_read_again(index);
            progress.read.late = Some(late.clone());
            progress.keep_when_due(ctx).await?;
        }
        start = part.last;
        index += 1;
    }
    Ok(true)
}

/// The last revisions there are now, in the order of [`LatePlace`].
async fn last_late_saves(ctx: &AppContext) -> Result<LateEnd> {
    let (recorded,): (Option<Timestamp>,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(Func::max(Expr::col("recorded_at")))
                .from("entity_revisions")
                .to_owned(),
        )
        .await?;
    // Ordered as the index is, so that its end is looked at and no more.
    let untimed: Option<(Uuid,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from("entity_revisions")
                .and_where(Expr::col("recorded_at").is_null())
                .order_by("recorded_at", Order::Desc)
                .order_by("id", Order::Desc)
                .limit(1)
                .to_owned(),
        )
        .await?;
    Ok(LateEnd {
        untimed: untimed.map_or(Uuid::nil(), |(id,)| id),
        recorded,
    })
}

/// The next `limit` revisions after `after`, up to `until`, in the order of [`LatePlace`]: a range of
/// the index `entity_revisions_recorded`. The caller names the columns.
fn late_saves_after(after: LatePlace, until: LateEnd, limit: u64) -> SelectStatement {
    let mut select = Query::select();
    select
        .from("entity_revisions")
        .order_by("recorded_at", Order::Asc)
        .order_by("id", Order::Asc)
        .limit(limit);
    match after.recorded() {
        None => select
            .and_where(Expr::col("recorded_at").is_null())
            .and_where(Expr::col("id").gt(after.id))
            .and_where(Expr::col("id").lte(until.untimed)),
        // The first condition is what the index can be entered at.
        Some(at) => select
            .and_where(Expr::col("recorded_at").gte(at))
            .cond_where(
                Cond::any()
                    .add(Expr::col("recorded_at").gt(at))
                    .add(Expr::col("id").gt(after.id)),
            )
            .and_where(Expr::col("recorded_at").lte(until.recorded.unwrap_or(at))),
    };
    select
}

/// [`late_saves_after`] as a pass reads it, to look at how a backend finds the rows (tests only).
#[cfg(any(test, feature = "testing"))]
pub fn late_saves_statement(since: Timestamp) -> SelectStatement {
    late_saves_after(
        LatePlace::of(Some(since), Uuid::nil()),
        LateEnd {
            untimed: Uuid::nil(),
            recorded: Some(Timestamp::now()),
        },
        ITEMS_BATCH,
    )
    .columns(["id", "entity_id", "fields"])
    .to_owned()
}

/// The revisions that are there now behind `start` up to `last`, which `until` does not end before,
/// by their ids alone.
async fn seen_between(
    ctx: &AppContext,
    from: u64,
    start: LatePlace,
    last: LatePlace,
    until: LateEnd,
) -> Result<Seen> {
    let mut seen = Seen::default();
    let mut after = start;
    loop {
        let found: Vec<(Uuid, Option<Timestamp>)> = ctx
            .db
            .fetch_all(
                &late_saves_after(after, until, IDS_BATCH)
                    .columns(["id", "recorded_at"])
                    .to_owned(),
            )
            .await?;
        if found.is_empty() {
            if after.at.is_some() || last.at.is_none() {
                return Ok(seen);
            }
            after = LatePlace::before_recorded(from);
        }
        for (id, at) in found {
            after = LatePlace::of(at, id);
            if after > last {
                return Ok(seen);
            }
            seen.add(id);
        }
    }
}

/// Record every file named by what is stored now (see the module documentation), then mark
/// the site recorded at [`USES_VERSION`] (unless newer code marked it higher). Adds references
/// only (and moves the record of earlier versions to its current shape): safe to run at any
/// time and more than once. The mark is set last, and only when every place was recorded: a
/// pass that fails part way, or that could not record a place ([`Recorded::failed`], listed by
/// [`unreadable`]), leaves it unset.
///
/// Reads everything, whatever an earlier recording read: after an instance on older code ran
/// beside this one, that is what is needed.
pub async fn record_existing(ctx: &AppContext) -> Result<Recorded> {
    record(ctx, false).await
}

/// [`record_existing`]; `by_job`, going on where a run of the job was stopped (found beside
/// fifty-seventh review AX1), and what is counted is what this run read.
async fn record(ctx: &AppContext, by_job: bool) -> Result<Recorded> {
    let formats = ctx.text.stored().await?;
    let mut pass = Pass::new(ctx, &formats, by_job).await?;
    let begun = if by_job {
        items_read(&ctx.kv).await?
    } else {
        None
    };
    let mut progress = Progress::new(
        match begun {
            Some(read) if read.recording && read.is_with(&formats) => read,
            _ => ItemsRead::begin(ctx, &formats, true).await?,
        },
        recorded_version(ctx).await? < USES_VERSION,
    );
    progress.keep(ctx).await?;
    let mut recorded = Recorded::default();
    let everything = ReadWhat::Everything;
    let records = read_plugin_records(&mut pass, &progress.read).await?;
    let items = read_every_item(&mut pass, &mut progress, everything, &mut recorded).await?;
    let read = records && items;
    let media = keep_plugin_media(&mut pass).await?;
    recorded.documents = keep_configuration(&mut pass).await?;
    recorded.entries = keep_entries(&mut pass).await?;
    recorded.working_copies = keep_working_copies(&mut pass).await?;
    recorded.redirects = keep_redirects(&mut pass).await?;
    // Last, as before every collection: the job deletes in this same run (fifty-ninth review AZ3).
    // Every value, not only formatted text: an instance on older code may have saved it.
    if read && pass.failed.total == 0 {
        read_late_saves(&mut pass, &mut progress, everything).await?;
    }
    recorded.plugins = pass.plugins + media;
    recorded.failed = pass.failed.total;
    remember_unreadable(ctx, &pass.failed).await?;
    // A working copy's files were in use under the first record; they are kept only now.
    let mut tx = ctx.db.begin_write().await?;
    tx.execute(
        &Query::update()
            .table("file_references")
            .value("field_name", DRAFT)
            .and_where(Expr::col("entity_type").eq(corlith_media::holder_type("working_copy:")))
            .and_where(Expr::col("field_name").eq(KEPT))
            .to_owned(),
    )
    .await?;
    tx.commit().await?;
    if recorded.failed > 0 {
        tracing::warn!(
            failed = recorded.failed,
            "what stored content names is not fully recorded: nothing is collected until it is"
        );
        return Ok(recorded);
    }
    // Never lowered: a site newer code recorded stays marked as it did, so this code's
    // collection keeps refusing (thirty-second review Y4). Nor are the items marked as read then:
    // newer code may find more in them.
    let version = recorded_version(ctx).await?;
    if version <= USES_VERSION {
        progress.read.recording = false;
        remember_items_read(ctx, &progress.read).await?;
    }
    if version < USES_VERSION {
        let namespace = Identifier::new(RECORDED_NAMESPACE)?;
        ctx.kv
            .namespace(namespace)
            .set(RECORDED_KEY, &Value::from(USES_VERSION))
            .await?;
    }
    tracing::info!(?recorded, "recorded the files stored content names");
    Ok(recorded)
}

/// Mark the site recorded for this code ([`USES_VERSION`]) when newer code marked it higher:
/// the recovery after a rollback (`corlith db record-file-uses --as-this-version --yes`;
/// thirty-third review Z13), as `actor` — the operator — and audited
/// ([`crate::governance::FILE_USES_MARK`], in the transaction that lowers the mark:
/// thirty-fourth review AA10). Run [`record_existing`] first. The mark it replaced, if it did.
pub async fn mark_recorded_for_this_code(
    ctx: &AppContext,
    actor: &crate::governance::Actor,
) -> Result<Option<i64>> {
    crate::governance::require_step_up(actor)?;
    if !actor.is_operator() {
        return Err(Error::access_denied(
            "only the operator (the command line) marks the record of file uses",
        ));
    }
    let previous = recorded_version(ctx).await?;
    if previous <= USES_VERSION {
        return Ok(None);
    }
    let lock = ctx.governance.lock().await?;
    ctx.kv
        .on(lock.db())
        .namespace(Identifier::new(RECORDED_NAMESPACE)?)
        .set(RECORDED_KEY, &Value::from(USES_VERSION))
        .await?;
    lock.record(
        actor,
        crate::governance::FILE_USES_MARK,
        crate::governance::Target::of("file_uses", RECORDED_KEY),
        serde_json::json!({ "previous": previous, "now": USES_VERSION }),
    )
    .await?;
    lock.release().await?;
    tracing::warn!(
        previous,
        now = USES_VERSION,
        "the record of file uses newer code marked is marked for this code"
    );
    Ok(Some(previous))
}

/// Which items a pass records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadWhat {
    Everything,
    /// Only values that hold formatted text: what others name depends on no format.
    Formatted,
}

impl ReadWhat {
    fn wants(self, values: &Value) -> bool {
        self == Self::Everything || corlith_media::holds_formatted_text(values)
    }
}

/// What [`keep_items`] read.
struct ItemBatch {
    last: ItemPlace,
    entities: u64,
    revisions: u64,
}

/// An item to record: its id, its type and its own values, where they are to be read with it.
type ItemRow = (Uuid, String, Option<Value>);
/// A revision to record: its id, its item's and its values.
type RevisionRow = (Uuid, Uuid, Json<Value>);

/// The next items after `after` and their revisions, read locked in the transaction that records
/// them, as many as [`PassLimits`] lets one hold: the last item's revisions perhaps only in part.
/// None when there are no more.
async fn keep_items(
    pass: &mut Pass<'_>,
    after: ItemPlace,
    what: ReadWhat,
) -> Result<Option<ItemBatch>> {
    let ctx = pass.ctx;
    let size = size_of(ctx.db.dialect(), "fields")?;
    let mut tx = pass.begin().await?;
    // The items this may reach, with what their own values take; nothing where those were read with
    // the item's first revisions.
    let mut items: Vec<(Uuid, String, Option<i64>)> = if after.revision.is_some() {
        tx.fetch_all::<(Uuid, String)>(
            &Query::select()
                .columns(["id", "entity_type"])
                .from("entities")
                .and_where(Expr::col("id").eq(after.item))
                .lock_shared()
                .to_owned(),
        )
        .await?
        .into_iter()
        .map(|(id, entity_type)| (id, entity_type, None))
        .collect()
    } else {
        tx.fetch_all::<(Uuid, String, i64)>(
            &Query::select()
                .columns(["id", "entity_type"])
                .expr(size.clone())
                .from("entities")
                .and_where(Expr::col("id").gt(after.item))
                .order_by("id", Order::Asc)
                .limit(ITEMS_BATCH)
                .lock_shared()
                .to_owned(),
        )
        .await?
        .into_iter()
        .map(|(id, entity_type, own)| (id, entity_type, Some(own)))
        .collect()
    };
    if items.is_empty() {
        // Or the item whose revisions were being read is gone.
        return Ok(after.revision.is_some().then(|| ItemBatch {
            last: ItemPlace::behind(after.item),
            entities: 0,
            revisions: 0,
        }));
    }
    // One more revision than is read, to know whether there are more.
    let mut listing = Query::select();
    listing
        .columns(["id", "entity_id"])
        .from("entity_revisions")
        .and_where(Expr::col("entity_id").is_in(items.iter().map(|(id, ..)| *id)))
        .order_by("entity_id", Order::Asc)
        .order_by("id", Order::Asc)
        .limit(pass.limits.revisions.saturating_add(1));
    if let Some(revision) = after.revision {
        listing.and_where(Expr::col("id").gt(revision));
    }
    let mut listed: Vec<(Uuid, Uuid)> = tx.fetch_all(&listing).await?;
    let most = usize::try_from(pass.limits.revisions).unwrap_or(usize::MAX);
    let beyond = listed.get(most).copied();
    listed.truncate(most);
    let sizes: BTreeMap<Uuid, i64> = if listed.is_empty() {
        BTreeMap::new()
    } else {
        tx.fetch_all::<(Uuid, i64)>(
            Query::select()
                .column("id")
                .expr(size)
                .from("entity_revisions")
                .and_where(Expr::col("id").is_in(listed.iter().map(|(id, _)| *id))),
        )
        .await?
        .into_iter()
        .collect()
    };
    let (reached, last) = within(&items, &listed, beyond, &sizes, after, pass.limits.bytes);
    items.truncate(reached);
    let own: Vec<Uuid> = items
        .iter()
        .filter(|(.., own)| own.is_some())
        .map(|(id, ..)| *id)
        .collect();
    let mut values: BTreeMap<Uuid, Value> = if own.is_empty() {
        BTreeMap::new()
    } else {
        tx.fetch_all::<(Uuid, Json<Value>)>(
            &Query::select()
                .columns(["id", "fields"])
                .from("entities")
                .and_where(Expr::col("id").is_in(own))
                .order_by("id", Order::Asc)
                .lock_shared()
                .to_owned(),
        )
        .await?
        .into_iter()
        .map(|(id, fields)| (id, fields.0))
        .collect()
    };
    let items: Vec<ItemRow> = items
        .into_iter()
        .map(|(id, entity_type, _)| (id, entity_type, values.remove(&id)))
        .collect();
    let taken: Vec<Uuid> = listed
        .into_iter()
        .filter(|(id, item)| {
            *item < last.item
                || (*item == last.item && last.revision.is_none_or(|revision| *id <= revision))
        })
        .map(|(id, _)| id)
        .collect();
    let stored: Vec<RevisionRow> = if taken.is_empty() {
        Vec::new()
    } else {
        tx.fetch_all(
            &Query::select()
                .columns(["id", "entity_id", "fields"])
                .from("entity_revisions")
                .and_where(Expr::col("id").is_in(taken))
                .to_owned(),
        )
        .await?
    };
    let read = ItemBatch {
        last,
        entities: u64::try_from(items.iter().filter(|(.., own)| own.is_some()).count())
            .unwrap_or(u64::MAX),
        revisions: u64::try_from(stored.len()).unwrap_or(u64::MAX),
    };
    let places = item_places(&pass.namer, items, &stored, what);
    pass.record(tx, &places).await?;
    Ok(Some(read))
}

/// How far one transaction gets that reads `items` (with what their own values take) and their
/// revisions `listed`, each item's own values first and then its revisions, within `bytes`: how many
/// of the items it reads from, and the place it gets to. `beyond` is the first revision that is not
/// listed any more. One value is read however large it is.
fn within(
    items: &[(Uuid, String, Option<i64>)],
    listed: &[(Uuid, Uuid)],
    beyond: Option<(Uuid, Uuid)>,
    sizes: &BTreeMap<Uuid, i64>,
    after: ItemPlace,
    bytes: u64,
) -> (usize, ItemPlace) {
    let mut room = bytes;
    let mut first = true;
    let mut last = after;
    let mut revisions = listed.iter().peekable();
    for (reached, (item, _, own)) in items.iter().enumerate() {
        let mut read = after.revision;
        if let Some(own) = own {
            if fitting([*own], &mut room, first) == 0 {
                return (reached, last);
            }
            first = false;
            read = Some(Uuid::nil());
        }
        while let Some((revision, _)) = revisions.next_if(|(_, of)| of == item) {
            let size = sizes.get(revision).copied().unwrap_or_default();
            if fitting([size], &mut room, first) == 0 {
                let place = ItemPlace {
                    item: *item,
                    revision: read,
                };
                return (reached + 1, place);
            }
            first = false;
            read = Some(*revision);
        }
        if beyond.is_some_and(|(_, of)| of == *item) {
            let place = ItemPlace {
                item: *item,
                revision: read,
            };
            return (reached + 1, place);
        }
        last = ItemPlace::behind(*item);
    }
    (items.len(), last)
}

/// The next revisions after `after`, up to `until`, and the items they belong to, recorded as
/// [`keep_items`] does. The places of those read; none when there are no more.
///
/// The revisions are read before the transaction: none is ever changed, and what this adds for one
/// removed meanwhile goes before the collection. So those with nothing to record take no write lock
/// (sixty-second review BC4, BC5).
async fn keep_late_saves(
    pass: &mut Pass<'_>,
    after: LatePlace,
    until: LateEnd,
    what: ReadWhat,
) -> Result<Vec<LatePlace>> {
    let ctx = pass.ctx;
    let mut room = pass.limits.bytes;
    let sizes: Vec<(i64,)> = ctx
        .db
        .fetch_all(
            late_saves_after(after, until, ITEMS_BATCH).expr(size_of(ctx.db.dialect(), "fields")?),
        )
        .await?;
    let fit = fitting(sizes.into_iter().map(|(size,)| size), &mut room, true);
    if fit == 0 {
        return Ok(Vec::new());
    }
    let found: Vec<(Uuid, Uuid, Json<Value>, Option<Timestamp>)> = ctx
        .db
        .fetch_all(late_saves_after(after, until, fit).columns([
            "id",
            "entity_id",
            "fields",
            "recorded_at",
        ]))
        .await?;
    let read = found
        .iter()
        .map(|(id, _, _, at)| LatePlace::of(*at, *id))
        .collect();
    let stored: Vec<RevisionRow> = found
        .into_iter()
        .filter(|(_, _, fields, _)| what.wants(&fields.0))
        .map(|(id, item, fields, _)| (id, item, fields))
        .collect();
    if stored.is_empty() {
        return Ok(read);
    }
    let of: BTreeSet<Uuid> = stored.iter().map(|(_, item, _)| *item).collect();
    let mut tx = pass.begin().await?;
    let items: Vec<ItemRow> = tx
        .fetch_all::<(Uuid, String, Uuid)>(
            &Query::select()
                .columns(["id", "entity_type", "revision_id"])
                .from("entities")
                .and_where(Expr::col("id").is_in(of))
                .order_by("id", Order::Asc)
                .lock_shared()
                .to_owned(),
        )
        .await?
        .into_iter()
        .map(|(id, entity_type, current)| {
            // An item's own values are those of its current revision. Where that is not among
            // these, it was read before or its turn comes.
            let own = stored
                .iter()
                .find(|(revision, ..)| *revision == current)
                .map(|(_, _, fields)| fields.0.clone());
            (id, entity_type, own)
        })
        .collect();
    let places = item_places(&pass.namer, items, &stored, what);
    pass.record(tx, &places).await?;
    Ok(read)
}

/// What `items` and those of `revisions` that are theirs name. An item's record from before
/// each revision had its own (version 1) goes when it is recorded, so not every revision of an item
/// may be left out unless the site was recorded since: `ReadWhat::Formatted` is for such sites. (A
/// first recording reads the rest in its next transactions, and nothing is collected before.)
fn item_places(
    namer: &Namer,
    items: Vec<ItemRow>,
    revisions: &[RevisionRow],
    what: ReadWhat,
) -> Vec<Stored> {
    items
        .into_iter()
        .filter_map(|(id, entity_type, own)| {
            let revisions: BTreeMap<Uuid, BTreeSet<Uuid>> = revisions
                .iter()
                .filter(|(_, item, fields)| *item == id && what.wants(&fields.0))
                .map(|(revision, _, fields)| {
                    (*revision, namer.named(&fields.0).into_iter().collect())
                })
                .collect();
            let wanted = !revisions.is_empty() || own.as_ref().is_some_and(|own| what.wants(own));
            wanted.then(|| Stored::Entity {
                id,
                entity_type,
                named: own
                    .map(|own| namer.named(&own).into_iter().collect())
                    .unwrap_or_default(),
                revisions,
            })
        })
        .collect()
}

/// Read again, and record adding only, what every configuration document names (each batch
/// read locked in the transaction that records it, within [`PassLimits::bytes`]). How many
/// documents were read.
async fn keep_configuration(pass: &mut Pass<'_>) -> Result<u64> {
    let mut read = 0_u64;
    let mut after = String::new();
    loop {
        #[cfg(any(test, feature = "testing"))]
        pass.ctx.media.uses().pause(PassPoint::Configuration).await;
        let mut tx = pass.begin().await?;
        let next = |limit: u64| {
            Query::select()
                .from("config")
                .and_where(Expr::col("name").gt(after.as_str()))
                .order_by("name", Order::Asc)
                .limit(limit)
                .lock_shared()
                .to_owned()
        };
        let fit = next_fitting(pass, &mut tx, next(BATCH), "data").await?;
        let batch: Vec<(String, Json<Value>)> = if fit == 0 {
            Vec::new()
        } else {
            tx.fetch_all(next(fit).columns(["name", "data"])).await?
        };
        let Some((last, _)) = batch.last() else {
            break;
        };
        after.clone_from(last);
        let places: Vec<Stored> = batch
            .into_iter()
            .map(|(name, data)| Stored::Held {
                holder: corlith_entity::config_holder(&name),
                named: pass.namer.named(&data.0),
                marker: KEPT,
            })
            .collect();
        read += u64::try_from(places.len()).unwrap_or(u64::MAX);
        pass.record(tx, &places).await?;
    }
    Ok(read)
}

/// How many of the rows `next` finds, whose values are in `column`, one transaction reads.
async fn next_fitting(
    pass: &Pass<'_>,
    tx: &mut Tx,
    mut next: SelectStatement,
    column: &'static str,
) -> Result<u64> {
    let sizes: Vec<(i64,)> = tx
        .fetch_all(next.expr(size_of(pass.ctx.db.dialect(), column)?))
        .await?;
    let mut room = pass.limits.bytes;
    Ok(fitting(
        sizes.into_iter().map(|(size,)| size),
        &mut room,
        true,
    ))
}

/// Key/value entries, as [`keep_configuration`] reads documents.
async fn keep_entries(pass: &mut Pass<'_>) -> Result<u64> {
    let mut read = 0_u64;
    let mut after = (String::new(), String::new());
    loop {
        let mut tx = pass.begin().await?;
        let next = |limit: u64| {
            Query::select()
                .from("kv")
                .cond_where(
                    Cond::any()
                        .add(Expr::col("namespace").gt(after.0.as_str()))
                        .add(
                            Expr::col("namespace")
                                .eq(after.0.as_str())
                                .and(Expr::col("key").gt(after.1.as_str())),
                        ),
                )
                .order_by("namespace", Order::Asc)
                .order_by("key", Order::Asc)
                .limit(limit)
                .lock_shared()
                .to_owned()
        };
        let fit = next_fitting(pass, &mut tx, next(BATCH), "value").await?;
        let batch: Vec<(String, String, Json<Value>)> = if fit == 0 {
            Vec::new()
        } else {
            tx.fetch_all(next(fit).columns(["namespace", "key", "value"]))
                .await?
        };
        let Some((namespace, key, _)) = batch.last() else {
            break;
        };
        after = (namespace.clone(), key.clone());
        let places: Vec<Stored> = batch
            .into_iter()
            .map(|(namespace, key, value)| Stored::Held {
                holder: corlith_entity::kv_holder(&namespace, &key),
                named: pass.namer.named(&value.0),
                marker: KEPT,
            })
            .collect();
        read += u64::try_from(places.len()).unwrap_or(u64::MAX);
        pass.record(tx, &places).await?;
    }
    Ok(read)
}

/// The files plugins saved, as [`keep_configuration`] reads documents.
async fn keep_plugin_media(pass: &mut Pass<'_>) -> Result<u64> {
    let mut read = 0_u64;
    let mut after = (String::new(), Uuid::nil());
    loop {
        let mut tx = pass.begin().await?;
        let batch: Vec<(String, Uuid)> = tx
            .fetch_all(
                &Query::select()
                    .columns(["plugin", "file_id"])
                    .from(crate::plugin_media::PLUGIN_MEDIA)
                    .and_where(Expr::col("saved").eq(true))
                    .cond_where(
                        Cond::any()
                            .add(Expr::col("plugin").gt(after.0.as_str()))
                            .add(
                                Expr::col("plugin")
                                    .eq(after.0.as_str())
                                    .and(Expr::col("file_id").gt(after.1)),
                            ),
                    )
                    .order_by("plugin", Order::Asc)
                    .order_by("file_id", Order::Asc)
                    .limit(BATCH)
                    .lock_shared()
                    .to_owned(),
            )
            .await?;
        let Some(last) = batch.last() else {
            break;
        };
        after = last.clone();
        let places = batch
            .into_iter()
            .map(|(plugin, file)| {
                Ok(Stored::Held {
                    holder: crate::plugin_media::holder(&Identifier::new(plugin)?, file),
                    named: vec![file],
                    marker: KEPT,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        read += u64::try_from(places.len()).unwrap_or(u64::MAX);
        pass.record(tx, &places).await?;
    }
    Ok(read)
}

/// Working copies (kept only), as [`keep_configuration`] reads documents.
async fn keep_working_copies(pass: &mut Pass<'_>) -> Result<u64> {
    keep_rows(
        pass,
        crate::editorial::WORKING_COPIES,
        "data",
        working_copy_holder,
        DRAFT,
    )
    .await
}

/// Redirects, as [`keep_configuration`] reads documents.
async fn keep_redirects(pass: &mut Pass<'_>) -> Result<u64> {
    keep_rows(
        pass,
        corlith_paths::schema::REDIRECTS,
        "target",
        redirect_holder,
        KEPT,
    )
    .await
}

/// The rows of `table` (keyed by a UUID `id`), batch by batch: what column `value` (JSON, or
/// text) names is added for the holder `holder(id)`, with `marker`.
async fn keep_rows(
    pass: &mut Pass<'_>,
    table: &'static str,
    value: &'static str,
    holder: fn(Uuid) -> String,
    marker: &'static str,
) -> Result<u64> {
    let mut read = 0_u64;
    let mut after = Uuid::nil();
    loop {
        let mut tx = pass.begin().await?;
        let next = |limit: u64| {
            Query::select()
                .from(table)
                .and_where(Expr::col("id").gt(after))
                .order_by("id", Order::Asc)
                .limit(limit)
                .lock_shared()
                .to_owned()
        };
        let fit = next_fitting(pass, &mut tx, next(BATCH), value).await?;
        let select = next(fit).columns(["id", value]).to_owned();
        let batch: Vec<(Uuid, Value)> = if fit == 0 {
            Vec::new()
        } else if value == "target" {
            tx.fetch_all::<(Uuid, String)>(&select)
                .await?
                .into_iter()
                .map(|(id, text)| (id, Value::String(text)))
                .collect()
        } else {
            tx.fetch_all::<(Uuid, Json<Value>)>(&select)
                .await?
                .into_iter()
                .map(|(id, data)| (id, data.0))
                .collect()
        };
        let Some((last, _)) = batch.last() else {
            break;
        };
        after = *last;
        let places: Vec<Stored> = batch
            .into_iter()
            .map(|(id, data)| Stored::Held {
                holder: holder(id),
                named: pass.namer.named(&data),
                marker,
            })
            .collect();
        read += u64::try_from(places.len()).unwrap_or(u64::MAX);
        pass.record(tx, &places).await?;
    }
    Ok(read)
}

/// Before a collection: record what was stored before [`USES_VERSION`] if that is not done,
/// otherwise read every place again adding only (a write that did not record — a subtype
/// document, open item (b) — is recorded then), the items as far as [`read_items`] says, and forget
/// the revisions, working copies and redirects that are gone. Whether every place was recorded: when one could not be
/// (thirty-third review Z4), nothing is collected this time, and the places are listed by
/// [`unreadable`] and on the status page.
async fn before_collection(ctx: &AppContext) -> Result<bool> {
    let version = recorded_version(ctx).await?;
    // Newer code keeps its own.
    if version <= USES_VERSION {
        look_at_the_clock(ctx).await?;
    }
    let complete = if version < USES_VERSION {
        record(ctx, true).await?.failed == 0
    } else {
        let formats = ctx.text.stored().await?;
        let mut pass = Pass::new(ctx, &formats, true).await?;
        keep_configuration(&mut pass).await?;
        keep_entries(&mut pass).await?;
        keep_working_copies(&mut pass).await?;
        keep_redirects(&mut pass).await?;
        // All of these there are.
        pass.no_longer_fail(|place| !place.starts_with(ITEM) && !place.starts_with(PLUGIN_RECORD))
            .await?;
        // Newer code reads the items its own way, and this code collects nothing there.
        let read = version > USES_VERSION || read_items(&mut pass, &formats).await?;
        remember_unreadable(ctx, &pass.failed).await?;
        read && pass.failed.total == 0
    };
    let files = ctx.media.files();
    files
        .forget_orphans(
            "revision",
            Query::select()
                .column("id")
                .from("entity_revisions")
                .to_owned(),
        )
        .await?;
    files
        .forget_orphans(
            "working_copy",
            Query::select()
                .column("id")
                .from(crate::editorial::WORKING_COPIES)
                .to_owned(),
        )
        .await?;
    files
        .forget_orphans(
            "redirect",
            Query::select()
                .column("id")
                .from(corlith_paths::schema::REDIRECTS)
                .to_owned(),
        )
        .await?;
    Ok(complete)
}

/// One collection run, as the `media.collect_garbage` job does it: [`before_collection`],
/// then [`crate::media::MediaService::collect_garbage`] — unless a stored place could not be
/// read, when nothing is collected (it is listed instead), or a text format changed while the
/// places were read (a later run reads the items again first). How many files were collected.
pub async fn collect(ctx: &AppContext) -> Result<u64> {
    if !before_collection(ctx).await? {
        tracing::warn!(
            "no file is collected this time: a stored place could not be read for the files it \
             names (see `corlith db check-file-uses`)"
        );
        return Ok(0);
    }
    if recorded_version(ctx).await? == USES_VERSION && !formats_recorded(ctx).await? {
        tracing::warn!(
            "no file is collected this time: a text format changed while the items were read"
        );
        return Ok(0);
    }
    ctx.media.collect_garbage().await
}

/// Whether a stored column can name a file, and if so how that is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// It can name a file; what it names is recorded as described.
    Recorded(&'static str),
    /// It cannot name a file in use, for the reason given.
    NotAUse(&'static str),
}

const ENTITY_HOOKS: &str = "the media recorder (EntityUses, a BeforeCommit of every entity storage), in each write's own transaction (fields, and what values name)";
const REVISIONS: &str = "the media recorder, in each write's own transaction: what the revision it wrote names; record_existing for older ones";
const CONFIGURATION: &str =
    "ConfigStore::watch, with every write in its transaction; read again before each collection";
const PLUGIN_RECORDS: &str = "plugin_records, with every write, deletion and expiry of a record in its transaction; read \
     again before each collection where written since, and all of them once a text format changed";
const PLUGIN_MEDIA: &str =
    "plugin_media, with every file a plugin saves and with its removal, in their transaction";
const KEY_VALUE: &str = "KvStore::watch, with every write in its transaction";
const WORKING_COPIES: &str =
    "editorial::working::save, in its transaction; removed copies forgotten before each collection";
const REDIRECTS: &str = "paths::save_redirect and delete_redirect, in their transaction; removed ones forgotten before each collection";
const IDENTIFIER: &str = "an identifier, name, key, state or code: never a file's id or address";
const HISTORY: &str = "a record of what happened: it shows no file, and a file it mentions is not in use because of it";
const DERIVED: &str =
    "derived from content recorded elsewhere (a cache, an index, a folded copy, a stored response)";
const CATALOGUE: &str = "the signed list of plugins to install, as its publisher wrote it, and what this site saw of it: its pictures are kept outside the library";
const SECRET: &str = "a secret, hash or digest";
const PLAIN_TEXT: &str = "plain text shown as text: a file's address written there is no use of it";
const FILE_RECORD: &str = "the media library's own record of a file, its derivatives, its uses and the stored objects left to remove";
const QUEUED: &str = "work queued for later: a job or follow-up that finds its file gone ends; it keeps nothing shown";
const ROW_ID: &str =
    "the id of a row (its own, or an item's, a revision's, an account's, a job's): never a file's";

/// Every text, JSON or UUID column of every table, classified (see the module documentation). The
/// tripwire test compares this with the columns the migrations create ([`stored_columns`]).
pub const PLACES: &[(&str, &str, Place)] = &[
    ("account_cards", "account_id", Place::NotAUse(ROW_ID)),
    ("account_cards", "card_id", Place::NotAUse(ROW_ID)),
    ("account_cards", "consent", Place::NotAUse(HISTORY)),
    ("api_idempotency", "id", Place::NotAUse(ROW_ID)),
    (
        "api_idempotency",
        "idempotency_key",
        Place::NotAUse(IDENTIFIER),
    ),
    ("api_idempotency", "request_digest", Place::NotAUse(SECRET)),
    ("api_idempotency", "response", Place::NotAUse(DERIVED)),
    ("api_idempotency", "user_id", Place::NotAUse(ROW_ID)),
    ("agent_use", "agent_id", Place::NotAUse(ROW_ID)),
    ("agent_use", "budget", Place::NotAUse(IDENTIFIER)),
    ("agents", "created_by", Place::NotAUse(ROW_ID)),
    ("agents", "id", Place::NotAUse(ROW_ID)),
    ("agents", "name", Place::NotAUse(IDENTIFIER)),
    ("agents", "owner_id", Place::NotAUse(ROW_ID)),
    ("agents", "paused_by", Place::NotAUse(ROW_ID)),
    ("agents", "state", Place::NotAUse(IDENTIFIER)),
    ("approval_requests", "account_id", Place::NotAUse(ROW_ID)),
    ("approval_requests", "agent_id", Place::NotAUse(ROW_ID)),
    ("approval_requests", "call_digest", Place::NotAUse(SECRET)),
    ("approval_requests", "decided_by", Place::NotAUse(ROW_ID)),
    ("approval_requests", "front", Place::NotAUse(IDENTIFIER)),
    ("approval_requests", "id", Place::NotAUse(ROW_ID)),
    ("approval_requests", "input", Place::NotAUse(QUEUED)),
    ("approval_requests", "note", Place::NotAUse(PLAIN_TEXT)),
    ("approval_requests", "plan", Place::NotAUse(QUEUED)),
    ("approval_requests", "plan_digest", Place::NotAUse(SECRET)),
    ("approval_requests", "reason", Place::NotAUse(PLAIN_TEXT)),
    ("approval_requests", "state", Place::NotAUse(IDENTIFIER)),
    ("approval_requests", "token_id", Place::NotAUse(ROW_ID)),
    ("approval_requests", "tool", Place::NotAUse(IDENTIFIER)),
    ("api_token_use", "token_id", Place::NotAUse(ROW_ID)),
    ("api_tokens", "agent_id", Place::NotAUse(ROW_ID)),
    ("api_tokens", "created_by", Place::NotAUse(ROW_ID)),
    ("api_tokens", "digest", Place::NotAUse(SECRET)),
    ("api_tokens", "id", Place::NotAUse(ROW_ID)),
    ("api_tokens", "name", Place::NotAUse(PLAIN_TEXT)),
    ("api_tokens", "parent_id", Place::NotAUse(ROW_ID)),
    ("api_tokens", "prefix", Place::NotAUse(SECRET)),
    ("api_tokens", "revoked_by", Place::NotAUse(ROW_ID)),
    ("api_tokens", "scopes", Place::NotAUse(IDENTIFIER)),
    ("api_tokens", "user_id", Place::NotAUse(ROW_ID)),
    ("authority_audit", "action", Place::NotAUse(HISTORY)),
    ("authority_audit", "actor_id", Place::NotAUse(HISTORY)),
    ("authority_audit", "actor_kind", Place::NotAUse(HISTORY)),
    ("authority_audit", "actor_name", Place::NotAUse(HISTORY)),
    ("authority_audit", "front", Place::NotAUse(HISTORY)),
    ("authority_audit", "form", Place::NotAUse(HISTORY)),
    ("authority_audit", "hash", Place::NotAUse(HISTORY)),
    ("authority_audit", "id", Place::NotAUse(ROW_ID)),
    ("authority_audit", "ip", Place::NotAUse(HISTORY)),
    ("authority_audit", "prev_hash", Place::NotAUse(HISTORY)),
    ("authority_audit", "session", Place::NotAUse(HISTORY)),
    ("authority_audit", "source", Place::NotAUse(HISTORY)),
    ("authority_audit", "summary", Place::NotAUse(HISTORY)),
    ("authority_audit", "target", Place::NotAUse(HISTORY)),
    ("authority_audit", "target_kind", Place::NotAUse(HISTORY)),
    ("authority_audit", "token", Place::NotAUse(HISTORY)),
    ("cache_bins", "bin", Place::NotAUse(DERIVED)),
    ("cache_entries", "bin", Place::NotAUse(DERIVED)),
    ("cache_entries", "id", Place::NotAUse(DERIVED)),
    ("cache_entries", "tags", Place::NotAUse(DERIVED)),
    ("cache_entries", "value", Place::NotAUse(DERIVED)),
    ("cache_tags", "tag", Place::NotAUse(DERIVED)),
    ("config", "data", Place::Recorded(CONFIGURATION)),
    ("config", "name", Place::NotAUse(IDENTIFIER)),
    ("entities", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("entities", "fields", Place::Recorded(ENTITY_HOOKS)),
    ("entities", "fields_search", Place::NotAUse(DERIVED)),
    ("entities", "id", Place::NotAUse(ROW_ID)),
    ("entities", "language", Place::NotAUse(IDENTIFIER)),
    ("entities", "owner_id", Place::NotAUse(ROW_ID)),
    ("entities", "pending_revision_id", Place::NotAUse(ROW_ID)),
    ("entities", "pending_stage", Place::NotAUse(IDENTIFIER)),
    ("entities", "revision_id", Place::NotAUse(ROW_ID)),
    ("entities", "stage", Place::NotAUse(IDENTIFIER)),
    ("entities", "subtype", Place::NotAUse(IDENTIFIER)),
    ("entities", "title", Place::NotAUse(PLAIN_TEXT)),
    ("entities", "title_folded", Place::NotAUse(DERIVED)),
    ("entities", "translation_of", Place::NotAUse(ROW_ID)),
    (
        "entity_pending_references",
        "field_name",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "entity_pending_references",
        "source_id",
        Place::NotAUse(ROW_ID),
    ),
    (
        "entity_pending_references",
        "target_id",
        Place::NotAUse(ROW_ID),
    ),
    (
        "entity_references",
        "field_name",
        Place::NotAUse(IDENTIFIER),
    ),
    ("entity_references", "source_id", Place::NotAUse(ROW_ID)),
    ("entity_references", "target_id", Place::NotAUse(ROW_ID)),
    (
        "entity_revisions",
        "actor_front",
        Place::NotAUse(IDENTIFIER),
    ),
    ("content_heads", "anchor_id", Place::NotAUse(ROW_ID)),
    ("content_records", "action", Place::NotAUse(IDENTIFIER)),
    ("entity_keys", "entity_id", Place::NotAUse(ROW_ID)),
    ("entity_keys", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("entity_keys", "key", Place::NotAUse(IDENTIFIER)),
    ("entity_keys", "subtype", Place::NotAUse(IDENTIFIER)),
    ("import_messages", "foreign_id", Place::NotAUse(HISTORY)),
    ("import_messages", "id", Place::NotAUse(ROW_ID)),
    ("import_messages", "kind", Place::NotAUse(IDENTIFIER)),
    ("import_messages", "level", Place::NotAUse(IDENTIFIER)),
    ("import_messages", "message", Place::NotAUse(HISTORY)),
    ("import_messages", "run_id", Place::NotAUse(ROW_ID)),
    ("import_messages", "title", Place::NotAUse(HISTORY)),
    ("import_records", "digest", Place::NotAUse(SECRET)),
    ("import_records", "foreign_id", Place::NotAUse(HISTORY)),
    ("import_records", "id", Place::NotAUse(ROW_ID)),
    ("import_records", "kind", Place::NotAUse(IDENTIFIER)),
    ("import_records", "revision", Place::NotAUse(ROW_ID)),
    ("import_records", "run_id", Place::NotAUse(ROW_ID)),
    ("import_records", "site", Place::NotAUse(HISTORY)),
    ("import_records", "source", Place::NotAUse(IDENTIFIER)),
    // What a foreign id became, a brought file among it: it shows none, and a file nothing else
    // names is collected as any other.
    ("import_records", "target", Place::NotAUse(HISTORY)),
    ("import_records", "target_kind", Place::NotAUse(IDENTIFIER)),
    ("import_records", "target_type", Place::NotAUse(IDENTIFIER)),
    ("import_runs", "counts", Place::NotAUse(HISTORY)),
    ("import_runs", "digest", Place::NotAUse(SECRET)),
    ("import_runs", "file", Place::NotAUse(HISTORY)),
    ("import_runs", "id", Place::NotAUse(ROW_ID)),
    ("import_runs", "site", Place::NotAUse(HISTORY)),
    ("import_runs", "source", Place::NotAUse(IDENTIFIER)),
    ("import_runs", "state", Place::NotAUse(IDENTIFIER)),
    ("content_preview_links", "digest", Place::NotAUse(SECRET)),
    ("content_preview_links", "id", Place::NotAUse(ROW_ID)),
    ("content_preview_links", "item", Place::NotAUse(ROW_ID)),
    ("content_preview_links", "made_by", Place::NotAUse(ROW_ID)),
    // The digest a session is stored under.
    ("content_preview_links", "made_in", Place::NotAUse(SECRET)),
    ("content_preview_links", "made_with", Place::NotAUse(ROW_ID)),
    ("content_preview_links_left", "id", Place::NotAUse(ROW_ID)),
    ("content_preview_links_left", "what", Place::NotAUse(QUEUED)),
    ("content_records", "id", Place::NotAUse(ROW_ID)),
    ("content_records", "item", Place::NotAUse(ROW_ID)),
    ("content_records", "summary", Place::NotAUse(QUEUED)),
    ("content_heads", "hash", Place::NotAUse(SECRET)),
    ("content_heads", "item", Place::NotAUse(ROW_ID)),
    ("content_heads", "revision_id", Place::NotAUse(ROW_ID)),
    ("entity_revisions", "actor_agent", Place::NotAUse(ROW_ID)),
    ("entity_revisions", "actor_approval", Place::NotAUse(ROW_ID)),
    ("entity_revisions", "actor_kind", Place::NotAUse(IDENTIFIER)),
    (
        "entity_revisions",
        "actor_source",
        Place::NotAUse(IDENTIFIER),
    ),
    ("entity_revisions", "actor_token", Place::NotAUse(ROW_ID)),
    ("entity_revisions", "actor_tool", Place::NotAUse(IDENTIFIER)),
    ("entity_revisions", "author_id", Place::NotAUse(ROW_ID)),
    ("entity_revisions", "entity_id", Place::NotAUse(ROW_ID)),
    ("entity_revisions", "fields", Place::Recorded(REVISIONS)),
    ("entity_revisions", "hash", Place::NotAUse(SECRET)),
    ("entity_revisions", "id", Place::NotAUse(ROW_ID)),
    ("entity_revisions", "log", Place::NotAUse(PLAIN_TEXT)),
    ("entity_revisions", "parent_id", Place::NotAUse(ROW_ID)),
    ("entity_revisions", "previous_hash", Place::NotAUse(SECRET)),
    ("entity_revisions", "stage", Place::NotAUse(IDENTIFIER)),
    ("entity_revisions", "title", Place::NotAUse(PLAIN_TEXT)),
    ("entity_translations", "based_on", Place::NotAUse(ROW_ID)),
    (
        "entity_translations",
        "language",
        Place::NotAUse(IDENTIFIER),
    ),
    ("entity_translations", "original_id", Place::NotAUse(ROW_ID)),
    (
        "entity_translations",
        "source_language",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "entity_translations",
        "translation_id",
        Place::NotAUse(ROW_ID),
    ),
    ("event_log", "code", Place::NotAUse(HISTORY)),
    ("event_log", "detail", Place::NotAUse(HISTORY)),
    ("event_log", "id", Place::NotAUse(ROW_ID)),
    ("event_log", "message", Place::NotAUse(HISTORY)),
    ("event_log", "severity", Place::NotAUse(HISTORY)),
    ("event_log", "source", Place::NotAUse(HISTORY)),
    ("file_derivatives", "backend", Place::NotAUse(FILE_RECORD)),
    ("file_derivatives", "digest", Place::NotAUse(FILE_RECORD)),
    ("file_derivatives", "file_id", Place::NotAUse(FILE_RECORD)),
    ("file_derivatives", "mime", Place::NotAUse(FILE_RECORD)),
    ("file_derivatives", "rendition", Place::NotAUse(FILE_RECORD)),
    (
        "file_derivatives",
        "storage_key",
        Place::NotAUse(FILE_RECORD),
    ),
    ("file_quota", "scope", Place::NotAUse(FILE_RECORD)),
    ("file_references", "entity_id", Place::NotAUse(FILE_RECORD)),
    (
        "file_references",
        "entity_type",
        Place::NotAUse(FILE_RECORD),
    ),
    ("file_references", "field_name", Place::NotAUse(FILE_RECORD)),
    ("file_references", "file_id", Place::NotAUse(FILE_RECORD)),
    (
        "file_references",
        "introduced_by",
        Place::NotAUse(FILE_RECORD),
    ),
    ("file_removal_looks", "backend", Place::NotAUse(FILE_RECORD)),
    ("file_removal_looks", "file_id", Place::NotAUse(FILE_RECORD)),
    (
        "file_removal_looks",
        "storage_key",
        Place::NotAUse(FILE_RECORD),
    ),
    ("file_removals", "backend", Place::NotAUse(FILE_RECORD)),
    ("file_removals", "cause", Place::NotAUse(FILE_RECORD)),
    ("file_removals", "claimed_by", Place::NotAUse(FILE_RECORD)),
    ("file_removals", "file_id", Place::NotAUse(FILE_RECORD)),
    ("file_removals", "holder", Place::NotAUse(FILE_RECORD)),
    ("file_removals", "storage_key", Place::NotAUse(FILE_RECORD)),
    ("files", "backend", Place::NotAUse(FILE_RECORD)),
    ("files", "filename", Place::NotAUse(FILE_RECORD)),
    ("files", "id", Place::NotAUse(FILE_RECORD)),
    ("files", "mime", Place::NotAUse(FILE_RECORD)),
    ("files", "owner_id", Place::NotAUse(FILE_RECORD)),
    ("files", "sha256", Place::NotAUse(FILE_RECORD)),
    ("files", "status", Place::NotAUse(FILE_RECORD)),
    ("files", "storage_key", Place::NotAUse(FILE_RECORD)),
    ("files", "visibility", Place::NotAUse(FILE_RECORD)),
    ("job_attempts", "error", Place::NotAUse(HISTORY)),
    ("job_attempts", "id", Place::NotAUse(ROW_ID)),
    ("job_attempts", "job_id", Place::NotAUse(ROW_ID)),
    ("job_attempts", "outcome", Place::NotAUse(IDENTIFIER)),
    ("job_attempts", "worker", Place::NotAUse(IDENTIFIER)),
    ("job_effects", "claimed_by", Place::NotAUse(ROW_ID)),
    ("job_effects", "job_id", Place::NotAUse(ROW_ID)),
    ("job_effects", "name", Place::NotAUse(IDENTIFIER)),
    ("job_producers", "producer", Place::NotAUse(IDENTIFIER)),
    ("job_queues", "queue", Place::NotAUse(IDENTIFIER)),
    ("job_queues", "turn", Place::NotAUse(IDENTIFIER)),
    ("job_schedules", "name", Place::NotAUse(IDENTIFIER)),
    ("job_schedules", "spec", Place::NotAUse(QUEUED)),
    ("jobs", "id", Place::NotAUse(ROW_ID)),
    ("jobs", "job_type", Place::NotAUse(IDENTIFIER)),
    ("jobs", "last_error", Place::NotAUse(HISTORY)),
    ("jobs", "lease_token", Place::NotAUse(ROW_ID)),
    ("jobs", "locked_by", Place::NotAUse(IDENTIFIER)),
    ("jobs", "payload", Place::NotAUse(QUEUED)),
    ("jobs", "producer", Place::NotAUse(IDENTIFIER)),
    ("jobs", "queue", Place::NotAUse(IDENTIFIER)),
    ("jobs", "state", Place::NotAUse(IDENTIFIER)),
    ("jobs", "summary", Place::NotAUse(HISTORY)),
    ("jobs", "unique_key", Place::NotAUse(IDENTIFIER)),
    ("kv", "key", Place::NotAUse(IDENTIFIER)),
    ("kv", "namespace", Place::NotAUse(IDENTIFIER)),
    ("kv", "value", Place::Recorded(KEY_VALUE)),
    ("kv_namespaces", "namespace", Place::NotAUse(IDENTIFIER)),
    ("login_attempts", "action", Place::NotAUse(HISTORY)),
    ("login_attempts", "id", Place::NotAUse(ROW_ID)),
    ("login_attempts", "identifier", Place::NotAUse(HISTORY)),
    ("login_attempts", "ip", Place::NotAUse(HISTORY)),
    ("mail_deliveries", "message_id", Place::NotAUse(IDENTIFIER)),
    ("mail_rate_counters", "bucket", Place::NotAUse(IDENTIFIER)),
    ("mail_senders", "address", Place::NotAUse(IDENTIFIER)),
    ("mail_senders", "id", Place::NotAUse(ROW_ID)),
    ("mail_senders", "token", Place::NotAUse(IDENTIFIER)),
    ("mail_suppressions", "address", Place::NotAUse(IDENTIFIER)),
    ("mail_suppressions", "reason", Place::NotAUse(HISTORY)),
    ("page_metadata", "description", Place::NotAUse(PLAIN_TEXT)),
    ("page_metadata", "entity_id", Place::NotAUse(ROW_ID)),
    ("page_metadata", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("page_metadata", "title", Place::NotAUse(PLAIN_TEXT)),
    ("path_aliases", "entity_id", Place::NotAUse(ROW_ID)),
    ("path_aliases", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("path_aliases", "id", Place::NotAUse(ROW_ID)),
    ("path_aliases", "language", Place::NotAUse(IDENTIFIER)),
    ("path_aliases", "path", Place::NotAUse(IDENTIFIER)),
    ("path_aliases", "sources", Place::NotAUse(IDENTIFIER)),
    ("path_claims", "owner", Place::NotAUse(IDENTIFIER)),
    ("path_claims", "path", Place::NotAUse(IDENTIFIER)),
    ("path_follow_ups", "id", Place::NotAUse(ROW_ID)),
    ("path_follow_ups", "kind", Place::NotAUse(IDENTIFIER)),
    ("path_follow_ups", "summary", Place::NotAUse(QUEUED)),
    ("path_redirects", "entity_id", Place::NotAUse(ROW_ID)),
    ("path_redirects", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("path_redirects", "id", Place::NotAUse(ROW_ID)),
    ("path_redirects", "language", Place::NotAUse(IDENTIFIER)),
    ("path_redirects", "source", Place::NotAUse(IDENTIFIER)),
    ("path_redirects", "sources", Place::NotAUse(IDENTIFIER)),
    ("path_redirects", "target", Place::Recorded(REDIRECTS)),
    ("path_redirects", "target_kind", Place::NotAUse(IDENTIFIER)),
    ("plugin_catalogue", "file", Place::NotAUse(CATALOGUE)),
    ("plugin_catalogue", "id", Place::NotAUse(DERIVED)),
    ("plugin_catalogue", "kept", Place::NotAUse(CATALOGUE)),
    ("plugin_catalogue", "problem", Place::NotAUse(HISTORY)),
    ("plugin_ledger", "entry", Place::NotAUse(HISTORY)),
    (
        "plugin_connection_attempts",
        "account",
        Place::NotAUse(ROW_ID),
    ),
    (
        "plugin_connection_attempts",
        "declared",
        Place::NotAUse(DERIVED),
    ),
    (
        "plugin_connection_attempts",
        "name",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "plugin_connection_attempts",
        "plugin",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "plugin_connection_attempts",
        "sealed",
        Place::NotAUse(SECRET),
    ),
    (
        "plugin_connection_attempts",
        "state",
        Place::NotAUse(SECRET),
    ),
    ("plugin_connections", "declared", Place::NotAUse(DERIVED)),
    ("plugin_connections", "name", Place::NotAUse(IDENTIFIER)),
    ("plugin_connections", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_connections", "sealed", Place::NotAUse(SECRET)),
    (
        "plugin_content_choices",
        "plugin",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "plugin_content_choices",
        "text_format",
        Place::NotAUse(IDENTIFIER),
    ),
    ("plugin_content_dates", "action", Place::NotAUse(IDENTIFIER)),
    ("plugin_content_dates", "item", Place::NotAUse(ROW_ID)),
    ("plugin_content_dates", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_content_dates", "revision", Place::NotAUse(ROW_ID)),
    (
        "plugin_content_positions",
        "entity_type",
        Place::NotAUse(IDENTIFIER),
    ),
    ("plugin_content_positions", "item", Place::NotAUse(ROW_ID)),
    (
        "plugin_content_positions",
        "list",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "plugin_content_positions",
        "plugin",
        Place::NotAUse(IDENTIFIER),
    ),
    ("plugin_content_previews", "id", Place::NotAUse(ROW_ID)),
    ("plugin_content_previews", "item", Place::NotAUse(ROW_ID)),
    (
        "plugin_content_previews",
        "plugin",
        Place::NotAUse(IDENTIFIER),
    ),
    ("plugin_content_types", "name", Place::NotAUse(IDENTIFIER)),
    ("plugin_content_types", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_deliveries", "delivery", Place::NotAUse(ROW_ID)),
    ("plugin_deliveries", "id", Place::NotAUse(ROW_ID)),
    ("plugin_deliveries", "job", Place::NotAUse(ROW_ID)),
    ("plugin_deliveries", "plugin", Place::NotAUse(IDENTIFIER)),
    (
        "plugin_link_uses",
        "entity_type",
        Place::NotAUse(IDENTIFIER),
    ),
    ("plugin_link_uses", "item", Place::NotAUse(ROW_ID)),
    ("plugin_link_uses", "link", Place::NotAUse(DERIVED)),
    ("plugin_links", "address", Place::NotAUse(DERIVED)),
    ("plugin_links", "id", Place::NotAUse(DERIVED)),
    ("plugin_links", "leads_to", Place::NotAUse(DERIVED)),
    ("plugin_media", "alt", Place::NotAUse(PLAIN_TEXT)),
    ("plugin_media", "file_id", Place::Recorded(PLUGIN_MEDIA)),
    ("plugin_media", "holder", Place::NotAUse(IDENTIFIER)),
    ("plugin_media", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_messages", "id", Place::NotAUse(ROW_ID)),
    ("plugin_messages", "job_id", Place::NotAUse(ROW_ID)),
    ("plugin_messages", "message_key", Place::NotAUse(IDENTIFIER)),
    ("plugin_messages", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_messages", "route", Place::NotAUse(IDENTIFIER)),
    ("plugin_messages", "token", Place::NotAUse(SECRET)),
    ("plugin_file_grants", "file_id", Place::NotAUse(ROW_ID)),
    ("plugin_file_grants", "holder", Place::NotAUse(IDENTIFIER)),
    ("plugin_file_grants", "id", Place::NotAUse(ROW_ID)),
    ("plugin_file_grants", "plugin", Place::NotAUse(IDENTIFIER)),
    (
        "plugin_record_collections",
        "collection",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "plugin_record_collections",
        "declaration",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "plugin_record_collections",
        "plugin",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "plugin_record_index",
        "collection",
        Place::NotAUse(IDENTIFIER),
    ),
    ("plugin_record_index", "field", Place::NotAUse(IDENTIFIER)),
    ("plugin_record_index", "fraction", Place::NotAUse(DERIVED)),
    ("plugin_record_index", "id", Place::NotAUse(IDENTIFIER)),
    ("plugin_record_index", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_record_index", "sort_key", Place::NotAUse(DERIVED)),
    ("plugin_record_stores", "life", Place::NotAUse(ROW_ID)),
    (
        "plugin_record_stores",
        "names_read_with",
        Place::NotAUse(DERIVED),
    ),
    ("plugin_record_stores", "plugin", Place::NotAUse(IDENTIFIER)),
    (
        "plugin_record_words",
        "collection",
        Place::NotAUse(IDENTIFIER),
    ),
    ("plugin_record_words", "id", Place::NotAUse(IDENTIFIER)),
    ("plugin_record_words", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_record_words", "word", Place::NotAUse(DERIVED)),
    ("plugin_records", "collection", Place::NotAUse(IDENTIFIER)),
    ("plugin_records", "id", Place::NotAUse(IDENTIFIER)),
    ("plugin_records", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_records", "value", Place::Recorded(PLUGIN_RECORDS)),
    ("plugin_short_links", "digest", Place::NotAUse(IDENTIFIER)),
    ("plugin_short_links", "path", Place::NotAUse(PLAIN_TEXT)),
    ("plugin_short_links", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_short_links", "target", Place::NotAUse(PLAIN_TEXT)),
    ("plugin_site_rules", "kind", Place::NotAUse(IDENTIFIER)),
    ("plugin_site_rules", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_site_rules", "value", Place::NotAUse(PLAIN_TEXT)),
    ("plugin_spent", "claim", Place::NotAUse(ROW_ID)),
    ("plugin_spent", "digest", Place::NotAUse(SECRET)),
    ("plugin_state", "state", Place::NotAUse(IDENTIFIER)),
    ("plugin_submissions", "client", Place::NotAUse(SECRET)),
    ("plugin_submissions", "holder", Place::NotAUse(IDENTIFIER)),
    ("plugin_submissions", "id", Place::NotAUse(ROW_ID)),
    ("plugin_submissions", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_uploads", "backend", Place::NotAUse(IDENTIFIER)),
    ("plugin_uploads", "client", Place::NotAUse(SECRET)),
    ("plugin_uploads", "holder", Place::NotAUse(IDENTIFIER)),
    ("plugin_uploads", "id", Place::NotAUse(ROW_ID)),
    ("plugin_uploads", "media_type", Place::NotAUse(IDENTIFIER)),
    ("plugin_uploads", "name", Place::NotAUse(PLAIN_TEXT)),
    ("plugin_uploads", "plugin", Place::NotAUse(IDENTIFIER)),
    ("plugin_visit_salts", "day", Place::NotAUse(IDENTIFIER)),
    ("plugin_visit_salts", "salt", Place::NotAUse(SECRET)),
    ("publication_schedule", "action", Place::NotAUse(IDENTIFIER)),
    (
        "publication_schedule",
        "base_revision",
        Place::NotAUse(ROW_ID),
    ),
    ("publication_schedule", "entity_id", Place::NotAUse(ROW_ID)),
    (
        "publication_schedule",
        "entity_type",
        Place::NotAUse(IDENTIFIER),
    ),
    ("publication_schedule", "id", Place::NotAUse(ROW_ID)),
    ("publication_schedule", "outcome", Place::NotAUse(HISTORY)),
    (
        "publication_schedule",
        "scheduled_by",
        Place::NotAUse(ROW_ID),
    ),
    ("publication_schedule", "state", Place::NotAUse(IDENTIFIER)),
    ("role_permissions", "permission", Place::NotAUse(IDENTIFIER)),
    ("role_permissions", "role", Place::NotAUse(IDENTIFIER)),
    ("roles", "label", Place::NotAUse(PLAIN_TEXT)),
    ("roles", "name", Place::NotAUse(IDENTIFIER)),
    ("scheduled_backups", "contents", Place::NotAUse(IDENTIFIER)),
    ("scheduled_backups", "digest", Place::NotAUse(SECRET)),
    ("scheduled_backups", "edges", Place::NotAUse(SECRET)),
    ("scheduled_backups", "error", Place::NotAUse(HISTORY)),
    ("scheduled_backups", "id", Place::NotAUse(ROW_ID)),
    ("scheduled_backups", "job_id", Place::NotAUse(ROW_ID)),
    ("scheduled_backups", "name", Place::NotAUse(HISTORY)),
    ("scheduled_backups", "place", Place::NotAUse(HISTORY)),
    ("scheduled_backups", "slot", Place::NotAUse(IDENTIFIER)),
    ("scheduled_backups", "state", Place::NotAUse(IDENTIFIER)),
    ("search_documents", "body", Place::NotAUse(DERIVED)),
    ("search_documents", "body_terms", Place::NotAUse(DERIVED)),
    ("search_documents", "entity_id", Place::NotAUse(ROW_ID)),
    ("search_documents", "entity_type", Place::NotAUse(DERIVED)),
    ("search_documents", "fields", Place::NotAUse(DERIVED)),
    ("search_documents", "item_id", Place::NotAUse(ROW_ID)),
    ("search_documents", "language", Place::NotAUse(DERIVED)),
    ("search_documents", "revision_id", Place::NotAUse(ROW_ID)),
    (
        "search_documents",
        "source_revision",
        Place::NotAUse(ROW_ID),
    ),
    ("search_documents", "subtype", Place::NotAUse(DERIVED)),
    ("search_documents", "title", Place::NotAUse(DERIVED)),
    ("search_documents", "title_terms", Place::NotAUse(DERIVED)),
    ("search_terms", "document_id", Place::NotAUse(ROW_ID)),
    ("search_terms", "term", Place::NotAUse(DERIVED)),
    (
        "site_assistant_conversations",
        "account_id",
        Place::NotAUse(ROW_ID),
    ),
    // A drafted step may name a file: it is used once the step is carried out, not before.
    (
        "site_assistant_conversations",
        "body",
        Place::NotAUse(QUEUED),
    ),
    ("site_assistant_conversations", "id", Place::NotAUse(ROW_ID)),
    (
        "site_assistant_conversations",
        "lease",
        Place::NotAUse(ROW_ID),
    ),
    (
        "site_assistant_conversations",
        "plan_digest",
        Place::NotAUse(SECRET),
    ),
    (
        "site_assistant_conversations",
        "state",
        Place::NotAUse(IDENTIFIER),
    ),
    ("two_step_enrolment_codes", "digest", Place::NotAUse(SECRET)),
    (
        "two_step_enrolment_codes",
        "source",
        Place::NotAUse(HISTORY),
    ),
    (
        "two_step_enrolment_codes",
        "user_id",
        Place::NotAUse(ROW_ID),
    ),
    ("role_loans", "given_by", Place::NotAUse(IDENTIFIER)),
    ("role_loans", "role", Place::NotAUse(IDENTIFIER)),
    ("role_loans", "user_id", Place::NotAUse(ROW_ID)),
    ("two_step_methods", "pending_secret", Place::NotAUse(SECRET)),
    ("two_step_methods", "secret", Place::NotAUse(SECRET)),
    ("two_step_methods", "user_id", Place::NotAUse(ROW_ID)),
    ("two_step_recovery_codes", "digest", Place::NotAUse(SECRET)),
    ("two_step_recovery_codes", "id", Place::NotAUse(ROW_ID)),
    ("two_step_recovery_codes", "user_id", Place::NotAUse(ROW_ID)),
    ("two_step_roles", "role", Place::NotAUse(IDENTIFIER)),
    ("user_roles", "role", Place::NotAUse(IDENTIFIER)),
    ("user_roles", "user_id", Place::NotAUse(ROW_ID)),
    ("user_tokens", "address", Place::NotAUse(IDENTIFIER)),
    ("user_tokens", "address_folded", Place::NotAUse(IDENTIFIER)),
    ("user_tokens", "id", Place::NotAUse(ROW_ID)),
    ("user_tokens", "purpose", Place::NotAUse(IDENTIFIER)),
    ("user_tokens", "token_hash", Place::NotAUse(SECRET)),
    ("user_tokens", "user_id", Place::NotAUse(ROW_ID)),
    ("users", "email", Place::NotAUse(IDENTIFIER)),
    ("users", "email_folded", Place::NotAUse(IDENTIFIER)),
    ("users", "id", Place::NotAUse(ROW_ID)),
    ("users", "password_hash", Place::NotAUse(SECRET)),
    ("users", "status", Place::NotAUse(IDENTIFIER)),
    ("users", "username", Place::NotAUse(IDENTIFIER)),
    ("users", "username_folded", Place::NotAUse(IDENTIFIER)),
    ("working_copies", "account_id", Place::NotAUse(ROW_ID)),
    ("working_copies", "base_revision", Place::NotAUse(ROW_ID)),
    ("working_copies", "data", Place::Recorded(WORKING_COPIES)),
    ("working_copies", "entity_id", Place::NotAUse(ROW_ID)),
    ("working_copies", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("working_copies", "entry_form", Place::NotAUse(IDENTIFIER)),
    ("working_copies", "id", Place::NotAUse(ROW_ID)),
    ("working_copies", "subject", Place::NotAUse(IDENTIFIER)),
    ("working_copies", "subtype", Place::NotAUse(IDENTIFIER)),
];

/// Raw migration steps the tripwire cannot read, each acknowledged with what it creates: a
/// raw step that creates a table, or adds or changes a column, fails the tripwire unless it is
/// listed here as `"provider/migration"` (thirty-second review Y8).
pub const RAW_STEPS: &[(&str, Place)] = &[(
    "search/0001_create",
    Place::NotAUse(
        "SQLite's full-text index of search documents (a virtual table): derived from content \
         recorded elsewhere",
    ),
)];

/// Every column of a type that can hold a file's id or address — text, JSON and UUID columns
/// (thirty-second review Y8) — that `migrations` leave in the schema, `(table, column)`, and the
/// raw steps that create a table or add or change a column (which the tripwire cannot read, so
/// it refuses them unless [`RAW_STEPS`] acknowledges them), as `"provider/migration"`.
pub fn stored_columns(
    migrations: &[corlith_db::schema::Migration],
) -> (BTreeSet<(String, String)>, Vec<String>) {
    use corlith_db::schema::{Sql, Step, Type};
    let mut columns = BTreeSet::new();
    let mut unreadable = Vec::new();
    let holds_an_id = |ty: Type| matches!(ty, Type::Text { .. } | Type::Json | Type::Uuid);
    for migration in migrations {
        for step in migration.steps {
            match step {
                Step::CreateTable(table) => {
                    for column in table.columns.iter().filter(|column| holds_an_id(column.ty)) {
                        columns.insert((table.name.to_owned(), column.name.to_owned()));
                    }
                }
                Step::AddColumn { table, column } if holds_an_id(column.ty) => {
                    columns.insert(((*table).to_owned(), column.name.to_owned()));
                }
                Step::DropTable(name) => columns.retain(|(table, _)| table != name),
                Step::Raw {
                    postgres,
                    mysql,
                    sqlite,
                } => {
                    let changes_columns = [postgres, mysql, sqlite]
                        .into_iter()
                        .any(|sql| matches!(sql, Sql::Run(sql) if changes_columns(sql)));
                    if changes_columns {
                        unreadable.push(format!("{}/{}", migration.provider, migration.name));
                    }
                }
                _ => {}
            }
        }
    }
    unreadable.dedup();
    (columns, unreadable)
}

/// Whether raw `sql` creates a table (`CREATE [TEMPORARY | VIRTUAL | …] TABLE`, whatever the
/// spacing or case) or adds, changes, renames or drops a column (`ALTER TABLE … ADD` other
/// than an index or a constraint, with or without `COLUMN`; `ALTER`, `MODIFY`, `CHANGE`,
/// `RENAME`, `DROP` in an `ALTER TABLE`).
pub fn changes_columns(sql: &str) -> bool {
    let upper = sql.to_ascii_uppercase();
    let words: Vec<&str> = upper
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .collect();
    const NOT_A_COLUMN: [&str; 9] = [
        "INDEX",
        "FULLTEXT",
        "SPATIAL",
        "UNIQUE",
        "CONSTRAINT",
        "PRIMARY",
        "FOREIGN",
        "CHECK",
        "KEY",
    ];
    words.iter().enumerate().any(|(at, word)| match *word {
        "CREATE" => words[at + 1..].iter().take(3).any(|next| *next == "TABLE"),
        "ALTER" if words.get(at + 1) == Some(&"TABLE") => {
            words[at + 2..]
                .iter()
                .any(|next| matches!(*next, "ALTER" | "MODIFY" | "CHANGE" | "RENAME" | "DROP"))
                || words[at + 2..]
                    .iter()
                    .position(|next| *next == "ADD")
                    .is_some_and(|add| {
                        words
                            .get(at + 2 + add + 1)
                            .is_none_or(|what| !NOT_A_COLUMN.contains(what))
                    })
        }
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BC1: a reading of any length is kept in few parts, which hold together what was read, none of
    /// them much; and what is stored of it stays far below what a key/value entry may take, since a
    /// place that cannot be stored would end every run.
    #[test]
    fn a_reading_of_late_saves_is_kept_in_few_parts() {
        let mut late = LateSaves::begin(0, 0);
        let mut read = 0_i64;
        for size in [20_i64, 7, 1].into_iter().cycle().take(20_000) {
            let places: Vec<LatePlace> = (0..size)
                .map(|n| LatePlace {
                    at: Some(1_800_000_000_000_000 + read + n),
                    id: Uuid::now_v7(),
                })
                .collect();
            read += size;
            late.read(&places);
            assert!(late.parts.len() < LATE_PARTS);
        }
        let all = u64::try_from(read).expect("a count");
        assert_eq!(late.seen.count, all);
        let parts: Vec<LatePart> = (0..).map_while(|index| late.part(index)).collect();
        assert_eq!(parts.len(), late.parts.len() + 1);
        assert!(parts.is_sorted_by(|a, b| a.last <= b.last));
        let together = parts
            .iter()
            .fold(Seen::default(), |all, part| all.with(part.seen));
        assert_eq!(together, late.seen);
        let most = parts.iter().map(|part| part.seen.count).max();
        assert!(most.expect("a part") <= all / 32, "{most:?} of {all}");
        let stored = serde_json::to_vec(&late).expect("stored").len();
        assert!(stored < 32 * 1024, "{stored} bytes");
        // One part changes, stored or not: only that one, and all together.
        let mut expected: Vec<Seen> = parts.iter().map(|part| part.seen).collect();
        for index in [3, parts.len() - 1] {
            expected[index] = Seen {
                count: 1,
                ids: Uuid::now_v7(),
            };
            // Read again, with one revision there now, which it had not.
            let start = index
                .checked_sub(1)
                .map_or(LatePlace::before(0), |before| parts[before].last);
            let place = LatePlace {
                at: parts[index].last.at,
                id: expected[index].ids,
            };
            late.split(index, start);
            late.read_again(index, &[place]);
            assert_eq!(late.part(index).expect("read again").seen, expected[index]);
            assert_ne!(
                late.part(index + 1).expect("the rest").seen,
                Seen::default()
            );
            late.join_read_again(index);
            let now: Vec<Seen> = (0..)
                .map_while(|index| late.part(index))
                .map(|part| part.seen)
                .collect();
            assert_eq!(now, expected);
        }
        // Runs that are stopped in a part, one after another, do not add up either (BH2).
        for _ in 0..1_000 {
            late.join_parts();
            let before = late.part(5).expect("a part").last;
            late.split(6, before);
            late.read_again(6, &[before]);
            assert!(late.parts.len() <= LATE_PARTS);
        }
        let stored = serde_json::to_vec(&late).expect("stored").len();
        assert!(stored < 32 * 1024, "{stored} bytes");
    }

    /// BC1: a place stored by a build that kept no parts is one part.
    #[test]
    fn a_reading_stored_without_parts_goes_on() {
        let stored = serde_json::json!({
            "began": 5,
            "after": { "at": 7, "id": Uuid::from_u128(9) },
            "seen": { "count": 2, "ids": Uuid::from_u128(3) },
        });
        let late: LateSaves = serde_json::from_value(stored).expect("read");
        let part = late.part(0).expect("a part");
        assert_eq!((part.last, part.seen), (late.after, late.seen));
        assert_eq!(late.part(1), None);
    }

    /// BC5: how far a run got is stored at once while it is short, and then once a second.
    #[test]
    fn how_far_a_run_got_is_stored_now_and_then() {
        let start = Instant::now();
        let mut kept = Kept::default();
        let mut stored = 0;
        // Ten seconds, a batch every five milliseconds.
        for batch in 0..2_000 {
            let now = start + Duration::from_millis(5) * batch;
            if kept.is_due(now) {
                kept.times += 1;
                kept.last = Some(now);
                stored += 1;
                assert!(stored <= KEPT_AT_FIRST || batch >= 200);
            }
        }
        assert_eq!(stored, KEPT_AT_FIRST + 9);
    }

    /// AZ4: values are taken in order while they fit, and one is read however large it is.
    #[test]
    fn a_transaction_reads_what_fits() {
        let mut room = 10;
        assert_eq!(fitting([4, 6, 1], &mut room, true), 2);
        assert_eq!(room, 0);
        assert_eq!(fitting([1], &mut room, false), 0);
        assert_eq!(fitting([50, 1], &mut room, true), 1, "alone");
        assert_eq!(fitting([], &mut room, true), 0);
    }

    /// AZ4: a transaction never holds more than its bytes in several values, no item is passed
    /// before its last revision, and every value is reached.
    #[test]
    fn items_are_read_in_parts_and_never_passed_early() {
        let id = |n: u128| Uuid::from_u128(n);
        // Three items: with their own size, and those of their revisions.
        let site: [(u128, i64, &[i64]); 3] =
            [(100, 5, &[5, 5, 5]), (200, 1, &[]), (300, 30, &[2, 40, 2])];
        for (bytes, most) in [(10, 100), (1, 100), (1_000, 2), (1_000, 100), (12, 1)] {
            let mut after = ItemPlace::behind(Uuid::nil());
            let mut seen = Vec::new();
            let mut steps = 0;
            loop {
                steps += 1;
                assert!(steps < 50, "it does not get on: {after:?}");
                let items: Vec<_> = site
                    .iter()
                    .filter(|(item, ..)| match after.revision {
                        Some(_) => id(*item) == after.item,
                        None => id(*item) > after.item,
                    })
                    .map(|(item, own, _)| {
                        let own = after.revision.is_none().then_some(*own);
                        (id(*item), String::new(), own)
                    })
                    .collect();
                if items.is_empty() {
                    break;
                }
                let all: Vec<(Uuid, Uuid, i64)> = site
                    .iter()
                    .filter(|(item, ..)| items.iter().any(|(of, ..)| *of == id(*item)))
                    .flat_map(|(item, _, sizes)| {
                        (1..)
                            .zip(sizes.iter())
                            .map(move |(n, size)| (id(item + n), id(*item), *size))
                    })
                    .filter(|(revision, ..)| after.revision.is_none_or(|read| *revision > read))
                    .collect();
                let sizes = all.iter().map(|(id, _, size)| (*id, *size)).collect();
                let mut listed: Vec<_> = all.iter().map(|(id, of, _)| (*id, *of)).collect();
                let beyond = listed.get(most).copied();
                listed.truncate(most);
                let (reached, last) = within(&items, &listed, beyond, &sizes, after, bytes);
                let mut read: Vec<(Uuid, i64)> = items[..reached]
                    .iter()
                    .filter_map(|(item, _, own)| own.map(|own| (*item, own)))
                    .collect();
                read.extend(
                    all.iter()
                        .filter(|(revision, of, _)| {
                            *of < last.item
                                || (*of == last.item
                                    && last.revision.is_none_or(|read| *revision <= read))
                        })
                        .map(|(revision, _, size)| (*revision, *size)),
                );
                let total: i64 = read.iter().map(|(_, size)| size).sum();
                assert!(
                    read.len() == 1 || u64::try_from(total).expect("a size") <= bytes,
                    "{read:?} with {bytes}"
                );
                seen.extend(read.into_iter().map(|(id, _)| id));
                after = last;
            }
            seen.sort_unstable();
            let every: Vec<Uuid> = [100, 101, 102, 103, 200, 300, 301, 302, 303]
                .map(id)
                .to_vec();
            assert_eq!(
                seen, every,
                "each once, with {bytes} bytes and {most} revisions"
            );
        }
    }

    /// AA6: a reading is remembered by content and formats version together, forgotten after
    /// its time, and the memo stays within its bounds.
    #[test]
    fn the_memo_is_keyed_by_content_and_formats_version_and_bounded() {
        let mut memo = Memo::default();
        let now = std::time::Instant::now();
        let value = serde_json::json!({ "body": { "value": "<p>x</p>", "format": "rich" } });
        let file = Uuid::now_v7();
        let before = Memo::digest("formats-1", &value).expect("digest");
        memo.put(before, now, &[file]);
        assert_eq!(memo.get(&before, now), Some(vec![file]));
        let after = Memo::digest("formats-2", &value).expect("digest");
        assert_ne!(before, after, "a format change is another key");
        assert_eq!(
            memo.get(&after, now),
            None,
            "read anew after a format change"
        );
        let other = Memo::digest("formats-1", &serde_json::json!({ "body": "y" })).expect("d");
        assert_eq!(memo.get(&other, now), None, "another value is another key");
        // Expired.
        assert_eq!(memo.get(&before, now + READING_KEPT), None);
        assert!(memo.readings.is_empty() && memo.names == 0);
        // Bounded in readings…
        for n in 0..(RECENT_READINGS + 10) {
            let digest = Memo::digest(&n.to_string(), &value).expect("digest");
            memo.put(digest, now, &[file]);
        }
        assert_eq!(memo.readings.len(), RECENT_READINGS);
        assert_eq!(memo.names, RECENT_READINGS);
        let first = Memo::digest("0", &value).expect("digest");
        assert_eq!(memo.get(&first, now), None, "the oldest went first");
        let last = Memo::digest(&(RECENT_READINGS + 9).to_string(), &value).expect("digest");
        assert_eq!(memo.get(&last, now), Some(vec![file]));
        // …and in names.
        let many = vec![file; REMEMBERED_NAMES];
        memo.put(first, now, &many);
        assert_eq!(memo.readings.len(), 1, "room was made for it");
        assert_eq!(memo.names, REMEMBERED_NAMES);
        let too_many = vec![file; REMEMBERED_NAMES + 1];
        memo.put(last, now, &too_many);
        assert_eq!(
            memo.get(&last, now),
            None,
            "a reading over the bound is not kept"
        );
    }
}
