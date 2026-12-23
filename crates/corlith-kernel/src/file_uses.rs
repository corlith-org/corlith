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
//! A save is not held up by any of this. It may read its text with formats that are out of date: by
//! the moment another instance takes to notice a change, or because the change lands while it runs.
//! So each collection first reads again, with the formats stored now, the revisions written since
//! an hour before the last such reading ([`LATE_SAVES_MS`]).
//!
//! What is left, all of it for an address that only parsing brings together ([`corlith_media::named`]
//! lists them; every other spelling is read from the string itself, whatever the format does:
//! fifty-fourth review AU9):
//!
//! - a file only a text names whose format does not show the address **is not in use**, and is
//!   collected. A later change of the format shows a missing file;
//! - a save with outdated formats that commits between the last reading and the deletions of the
//!   same run, or with an id more than an hour behind the clock of the instance that collects.
//!
//! **Existing sites.** [`record_existing`] records what was stored before this rule existed
//! (values of every entity and every revision, configuration, key/value entries, working
//! copies, redirects) and then marks the site recorded ([`USES_VERSION`]); collection refuses
//! to run until it has ([`crate::media::MediaService::collect_garbage`]). The collection job
//! runs it first when it is needed, and `corlith db record-file-uses` runs it on demand.
//!
//! **Passes that are not the writer only add** (thirty-second review Y2). The backfill and the
//! reading again before each collection read each batch inside a write transaction with the
//! rows locked (so they see what was last committed, never an earlier snapshot) and add what
//! they find; they never remove or replace a row a writer recorded. Removal is the writers'
//! (and the statements that forget a holder whose row is gone, which check it is gone).
//!
//! [`PLACES`] classifies every stored column that can hold text, JSON or an id of every table;
//! the tripwire test (`tests/file_uses.rs`) fails when a table or column is added without
//! saying whether it can name a file and, if it can, how that is recorded.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result};
use corlith_db::Tx;
use corlith_db::sea_query::{Cond, Expr, ExprTrait, Order, Query};
use corlith_db::sqlx::types::Json;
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
///
/// Instances on older code must be stopped before the first one on a raised version starts
/// (`docs/guide/self-hosting.md`, "Upgrade"): until the new version is marked they collect on the
/// old record, and what they save afterwards is recorded as they read it.
pub const USES_VERSION: i64 = 4;
/// Where the recorded version is kept (the media module's key/value namespace).
pub(crate) const RECORDED_NAMESPACE: &str = "media";
pub(crate) const RECORDED_KEY: &str = "file_uses_recorded";
/// Where the text formats the items were read with are kept ([`ItemsRead`]), in that namespace.
pub(crate) const ITEMS_KEY: &str = "file_uses_items";
/// Rows read per batch while recording.
const BATCH: u64 = 200;
/// Items or revisions read per batch by [`read_items`], which runs beside the site's saves whenever
/// a format changes: rendering a batch holds the only write lock on SQLite.
const ITEMS_BATCH: u64 = 20;
/// How long before the last reading of the items a revision may have got its id and still not have
/// been seen by it, in milliseconds: longer than any save takes and servers' clocks are apart.
const LATE_SAVES_MS: u64 = 3_600_000;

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
    fail_place: std::sync::Mutex<Option<String>>,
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

    /// Make every pass fail to record the place named `place` (`item <id>`, or a holder name
    /// such as `config:<name>`), or none (tests only).
    #[cfg(any(test, feature = "testing"))]
    pub fn fail_recording_of(&self, place: Option<String>) {
        *self
            .state
            .fail_place
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = place;
    }

    #[cfg(any(test, feature = "testing"))]
    fn fails(&self, place: &str) -> bool {
        self.state
            .fail_place
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_deref()
            == Some(place)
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

/// What [`record_existing`] read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recorded {
    pub entities: u64,
    pub revisions: u64,
    pub documents: u64,
    pub entries: u64,
    pub working_copies: u64,
    pub redirects: u64,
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

/// Keep what a full pass could not record, shown by `corlith db check-file-uses` and the
/// status page (a warning while any place fails).
async fn remember_unreadable(ctx: &AppContext, found: &Unreadable) -> Result<()> {
    let namespace = Identifier::new(RECORDED_NAMESPACE)?;
    let store = ctx.kv.namespace(namespace);
    if found.total == 0 {
        store.delete(UNREADABLE_KEY).await?;
        ctx.warnings.clear(crate::warnings::FILE_USES_UNREADABLE);
    } else {
        store
            .set(
                UNREADABLE_KEY,
                &serde_json::to_value(found).map_err(Error::internal)?,
            )
            .await?;
        ctx.warnings.note(
            crate::warnings::FILE_USES_UNREADABLE,
            &format!(
                "{} stored place(s) could not be read for the files they name: no file is \
                 collected until they are (see `corlith db check-file-uses`)",
                found.total
            ),
        );
    }
    Ok(())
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
}

impl Stored {
    fn label(&self) -> String {
        match self {
            Self::Entity { id, .. } => format!("item {id}"),
            Self::Held { holder, .. } => holder.clone(),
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
        }
    }
}

/// Record one batch, read locked in `tx`, in `tx`. If one place fails, the batch is rolled
/// back and each place recorded in a transaction of its own, from what was read (recording
/// only adds, so a value read before a later write never takes anything away): one place that
/// cannot be recorded never stops the others, and is counted in `failed` (thirty-third review
/// Z4).
async fn record_batch(
    ctx: &AppContext,
    tx: Tx,
    places: &[Stored],
    failed: &mut Unreadable,
) -> Result<()> {
    let mut tx = tx;
    let mut whole = Ok(());
    for place in places {
        whole = place.record(ctx, &mut tx).await;
        if whole.is_err() {
            break;
        }
    }
    if whole.is_ok() {
        return tx.commit().await;
    }
    drop(tx);
    for place in places {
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
            failed.add(place.label(), &error);
        }
    }
    Ok(())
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

/// The reading of the items the record rests on, as far as text formats are concerned
/// (fifty-seventh review AX1). Each part is true by itself, whoever wrote it last: of two passes
/// at once, either's may stand.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ItemsRead {
    /// The formats they were read with ([`FormatsNow::state`]).
    formats: String,
    /// The last item read so far; none once every one has been.
    after: Option<Uuid>,
    /// Which revisions were there to be read, by the time in their ids (milliseconds): those from
    /// [`LATE_SAVES_MS`] before this on are read again before each collection.
    since: u64,
}

/// The time new ids are given now, in milliseconds.
fn id_time() -> u64 {
    time_of(Uuid::now_v7())
}

/// The time in the version 7 id `id`, in milliseconds.
fn time_of(id: Uuid) -> u64 {
    u64::try_from(id.as_u128() >> 80).unwrap_or(u64::MAX)
}

/// The least id of the time `at`.
fn least_id(at: u64) -> Uuid {
    Uuid::from_u128(u128::from(at) << 80)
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

/// Whether every item was read with `formats`.
pub(crate) async fn items_read_with(kv: &KvStore, formats: &FormatsNow) -> Result<bool> {
    Ok(items_read(kv)
        .await?
        .is_some_and(|read| read.after.is_none() && read.formats == formats.state()))
}

/// Whether every item was read for the files it names with the text formats stored now: nothing
/// is collected until it was.
pub async fn formats_recorded(ctx: &AppContext) -> Result<bool> {
    items_read_with(&ctx.kv, &ctx.text.stored().await?).await
}

/// Read again, with `formats`, what formatted text in items names: every item unless they were
/// read with these formats already, then what was saved since. Adds only. How far it got is kept
/// after each batch, up to the first place that fails.
async fn read_items(ctx: &AppContext, formats: &FormatsNow, failed: &mut Unreadable) -> Result<()> {
    let namer = Namer::new(formats.clone());
    let mut read = match items_read(&ctx.kv).await? {
        Some(read) if read.formats == formats.state() => read,
        _ => ItemsRead {
            formats: formats.state(),
            after: Some(Uuid::nil()),
            since: id_time(),
        },
    };
    let failures = failed.total;
    if let Some(mut after) = read.after {
        note_formats_changed(ctx);
        loop {
            #[cfg(any(test, feature = "testing"))]
            ctx.media.uses().pause(PassPoint::Items).await;
            let Some(batch) =
                keep_items(ctx, &namer, after, ITEMS_BATCH, ReadWhat::Formatted, failed).await?
            else {
                break;
            };
            after = batch.last;
            if failed.total == failures {
                read.after = Some(after);
                remember_items_read(ctx, &read).await?;
            }
        }
        if failed.total > failures {
            return Ok(());
        }
        read.after = None;
        remember_items_read(ctx, &read).await?;
        tracing::info!("read the items again with the text formats as they are now");
    }
    let started = id_time();
    let mut after = least_id(read.since.saturating_sub(LATE_SAVES_MS));
    loop {
        #[cfg(any(test, feature = "testing"))]
        ctx.media.uses().pause(PassPoint::Items).await;
        let Some(last) = keep_revisions(ctx, &namer, after, failed).await? else {
            break;
        };
        after = last;
        // An instance whose clock is ahead gives ids of a time to come: never past now.
        let reached = std::cmp::Ord::min(time_of(last), started);
        if failed.total == failures && reached > read.since {
            read.since = reached;
            remember_items_read(ctx, &read).await?;
        }
    }
    if failed.total == failures {
        read.since = started;
        remember_items_read(ctx, &read).await?;
    }
    Ok(())
}

fn note_formats_changed(ctx: &AppContext) {
    ctx.warnings.note(
        crate::warnings::FILE_USES_FORMATS,
        "The text formats have changed since the items were read for the files they name: no \
         file is collected until they have been read again, which each hourly collection run \
         goes on with (see `corlith db check-file-uses`)",
    );
}

/// Record every file named by what is stored now (see the module documentation), then mark
/// the site recorded at [`USES_VERSION`] (unless newer code marked it higher). Adds references
/// only (and moves the record of earlier versions to its current shape): safe to run at any
/// time and more than once. The mark is set last, and only when every place was recorded: a
/// pass that fails part way, or that could not record a place ([`Recorded::failed`], listed by
/// [`unreadable`]), leaves it unset.
pub async fn record_existing(ctx: &AppContext) -> Result<Recorded> {
    let mut failed = Unreadable::default();
    let mut recorded = Recorded::default();
    let formats = ctx.text.stored().await?;
    let read = ItemsRead {
        formats: formats.state(),
        after: None,
        since: id_time(),
    };
    let namer = Namer::new(formats);
    let mut after = Uuid::nil();
    while let Some(batch) =
        keep_items(ctx, &namer, after, BATCH, ReadWhat::Everything, &mut failed).await?
    {
        after = batch.last;
        recorded.entities += batch.entities;
        recorded.revisions += batch.revisions;
    }
    recorded.documents = keep_configuration(ctx, &namer, &mut failed).await?;
    recorded.entries = keep_entries(ctx, &namer, &mut failed).await?;
    recorded.working_copies = keep_working_copies(ctx, &namer, &mut failed).await?;
    recorded.redirects = keep_redirects(ctx, &namer, &mut failed).await?;
    recorded.failed = failed.total;
    remember_unreadable(ctx, &failed).await?;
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
    if failed.total > 0 {
        tracing::warn!(
            failed = failed.total,
            "what stored content names is not fully recorded: nothing is collected until it is"
        );
        return Ok(recorded);
    }
    // Never lowered: a site newer code recorded stays marked as it did, so this code's
    // collection keeps refusing (thirty-second review Y4). Nor are the items marked as read then:
    // newer code may find more in them.
    let version = recorded_version(ctx).await?;
    if version <= USES_VERSION {
        remember_items_read(ctx, &read).await?;
        ctx.warnings.clear(crate::warnings::FILE_USES_FORMATS);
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
    last: Uuid,
    entities: u64,
    revisions: u64,
}

/// The next `limit` entities after `after` and their revisions, read locked in the transaction that
/// records them. None when there are no more.
async fn keep_items(
    ctx: &AppContext,
    namer: &Namer,
    after: Uuid,
    limit: u64,
    what: ReadWhat,
    failed: &mut Unreadable,
) -> Result<Option<ItemBatch>> {
    let mut tx = ctx.db.begin_write().await?;
    let batch: Vec<(Uuid, String, Json<Value>)> = tx
        .fetch_all(
            &Query::select()
                .columns(["id", "entity_type", "fields"])
                .from("entities")
                .and_where(Expr::col("id").gt(after))
                .order_by("id", Order::Asc)
                .limit(limit)
                .lock_shared()
                .to_owned(),
        )
        .await?;
    let Some((last, ..)) = batch.last() else {
        return Ok(None);
    };
    let last = *last;
    let ids: Vec<Uuid> = batch.iter().map(|(id, ..)| *id).collect();
    let stored: Vec<(Uuid, Uuid, Json<Value>)> = tx
        .fetch_all(
            &Query::select()
                .columns(["id", "entity_id", "fields"])
                .from("entity_revisions")
                .and_where(Expr::col("entity_id").is_in(ids))
                .to_owned(),
        )
        .await?;
    let read = ItemBatch {
        last,
        entities: u64::try_from(batch.len()).unwrap_or(u64::MAX),
        revisions: u64::try_from(stored.len()).unwrap_or(u64::MAX),
    };
    let places = item_places(namer, batch, &stored, what);
    record_batch(ctx, tx, &places, failed).await?;
    Ok(Some(read))
}

/// The next revisions after `after` and the items they belong to, as [`keep_items`]: those that
/// hold formatted text. The last revision read; none when there are no more.
async fn keep_revisions(
    ctx: &AppContext,
    namer: &Namer,
    after: Uuid,
    failed: &mut Unreadable,
) -> Result<Option<Uuid>> {
    let mut tx = ctx.db.begin_write().await?;
    let mut stored: Vec<(Uuid, Uuid, Json<Value>)> = tx
        .fetch_all(
            &Query::select()
                .columns(["id", "entity_id", "fields"])
                .from("entity_revisions")
                .and_where(Expr::col("id").gt(after))
                .order_by("id", Order::Asc)
                .limit(ITEMS_BATCH)
                .to_owned(),
        )
        .await?;
    let Some((last, ..)) = stored.last() else {
        return Ok(None);
    };
    let last = *last;
    stored.retain(|(_, _, fields)| ReadWhat::Formatted.wants(&fields.0));
    if stored.is_empty() {
        return Ok(Some(last));
    }
    let items: BTreeSet<Uuid> = stored.iter().map(|(_, item, _)| *item).collect();
    let batch: Vec<(Uuid, String, Json<Value>)> = tx
        .fetch_all(
            &Query::select()
                .columns(["id", "entity_type", "fields"])
                .from("entities")
                .and_where(Expr::col("id").is_in(items))
                .order_by("id", Order::Asc)
                .lock_shared()
                .to_owned(),
        )
        .await?;
    let places = item_places(namer, batch, &stored, ReadWhat::Formatted);
    record_batch(ctx, tx, &places, failed).await?;
    Ok(Some(last))
}

/// What `entities` and those of `revisions` that are theirs name. An item's record from before
/// each revision had its own (version 1) goes when it is recorded, so not every revision of an item
/// may be left out unless the site was recorded since: `ReadWhat::Formatted` is for such sites.
fn item_places(
    namer: &Namer,
    entities: Vec<(Uuid, String, Json<Value>)>,
    revisions: &[(Uuid, Uuid, Json<Value>)],
    what: ReadWhat,
) -> Vec<Stored> {
    entities
        .into_iter()
        .filter_map(|(id, entity_type, fields)| {
            let revisions: BTreeMap<Uuid, BTreeSet<Uuid>> = revisions
                .iter()
                .filter(|(_, entity, fields)| *entity == id && what.wants(&fields.0))
                .map(|(revision, _, fields)| {
                    (*revision, namer.named(&fields.0).into_iter().collect())
                })
                .collect();
            (!revisions.is_empty() || what.wants(&fields.0)).then(|| Stored::Entity {
                id,
                entity_type,
                named: namer.named(&fields.0).into_iter().collect(),
                revisions,
            })
        })
        .collect()
}

/// Read again, and record adding only, what every configuration document names (each batch
/// read locked in the transaction that records it). How many documents were read.
async fn keep_configuration(
    ctx: &AppContext,
    namer: &Namer,
    failed: &mut Unreadable,
) -> Result<u64> {
    let mut read = 0_u64;
    let mut after = String::new();
    loop {
        #[cfg(any(test, feature = "testing"))]
        ctx.media.uses().pause(PassPoint::Configuration).await;
        let mut tx = ctx.db.begin_write().await?;
        let batch: Vec<(String, Json<Value>)> = tx
            .fetch_all(
                &Query::select()
                    .columns(["name", "data"])
                    .from("config")
                    .and_where(Expr::col("name").gt(after.as_str()))
                    .order_by("name", Order::Asc)
                    .limit(BATCH)
                    .lock_shared()
                    .to_owned(),
            )
            .await?;
        let Some((last, _)) = batch.last() else {
            break;
        };
        after.clone_from(last);
        let places: Vec<Stored> = batch
            .into_iter()
            .map(|(name, data)| Stored::Held {
                holder: corlith_entity::config_holder(&name),
                named: namer.named(&data.0),
                marker: KEPT,
            })
            .collect();
        read += u64::try_from(places.len()).unwrap_or(u64::MAX);
        record_batch(ctx, tx, &places, failed).await?;
    }
    Ok(read)
}

/// Key/value entries, as [`keep_configuration`] reads documents.
async fn keep_entries(ctx: &AppContext, namer: &Namer, failed: &mut Unreadable) -> Result<u64> {
    let mut read = 0_u64;
    let mut after = (String::new(), String::new());
    loop {
        let mut tx = ctx.db.begin_write().await?;
        let batch: Vec<(String, String, Json<Value>)> = tx
            .fetch_all(
                &Query::select()
                    .columns(["namespace", "key", "value"])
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
                    .limit(BATCH)
                    .lock_shared()
                    .to_owned(),
            )
            .await?;
        let Some((namespace, key, _)) = batch.last() else {
            break;
        };
        after = (namespace.clone(), key.clone());
        let places: Vec<Stored> = batch
            .into_iter()
            .map(|(namespace, key, value)| Stored::Held {
                holder: corlith_entity::kv_holder(&namespace, &key),
                named: namer.named(&value.0),
                marker: KEPT,
            })
            .collect();
        read += u64::try_from(places.len()).unwrap_or(u64::MAX);
        record_batch(ctx, tx, &places, failed).await?;
    }
    Ok(read)
}

/// Working copies (kept only), as [`keep_configuration`] reads documents.
async fn keep_working_copies(
    ctx: &AppContext,
    namer: &Namer,
    failed: &mut Unreadable,
) -> Result<u64> {
    keep_rows(
        ctx,
        namer,
        crate::editorial::WORKING_COPIES,
        "data",
        working_copy_holder,
        DRAFT,
        failed,
    )
    .await
}

/// Redirects, as [`keep_configuration`] reads documents.
async fn keep_redirects(ctx: &AppContext, namer: &Namer, failed: &mut Unreadable) -> Result<u64> {
    keep_rows(
        ctx,
        namer,
        corlith_paths::schema::REDIRECTS,
        "target",
        redirect_holder,
        KEPT,
        failed,
    )
    .await
}

/// The rows of `table` (keyed by a UUID `id`), batch by batch: what column `value` (JSON, or
/// text) names is added for the holder `holder(id)`, with `marker`.
async fn keep_rows(
    ctx: &AppContext,
    namer: &Namer,
    table: &'static str,
    value: &'static str,
    holder: fn(Uuid) -> String,
    marker: &'static str,
    failed: &mut Unreadable,
) -> Result<u64> {
    let mut read = 0_u64;
    let mut after = Uuid::nil();
    loop {
        let mut tx = ctx.db.begin_write().await?;
        let select = Query::select()
            .column("id")
            .column(value)
            .from(table)
            .and_where(Expr::col("id").gt(after))
            .order_by("id", Order::Asc)
            .limit(BATCH)
            .lock_shared()
            .to_owned();
        let batch: Vec<(Uuid, Value)> = if value == "target" {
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
                named: namer.named(&data),
                marker,
            })
            .collect();
        read += u64::try_from(places.len()).unwrap_or(u64::MAX);
        record_batch(ctx, tx, &places, failed).await?;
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
    let complete = if version < USES_VERSION {
        record_existing(ctx).await?.failed == 0
    } else {
        let mut failed = Unreadable::default();
        let formats = ctx.text.stored().await?;
        let namer = Namer::new(formats.clone());
        keep_configuration(ctx, &namer, &mut failed).await?;
        keep_entries(ctx, &namer, &mut failed).await?;
        keep_working_copies(ctx, &namer, &mut failed).await?;
        keep_redirects(ctx, &namer, &mut failed).await?;
        // Newer code reads the items its own way, and this code collects nothing there.
        if version == USES_VERSION {
            read_items(ctx, &formats, &mut failed).await?;
        }
        remember_unreadable(ctx, &failed).await?;
        failed.total == 0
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
/// places were read (a warning stands until a later run has read the items again). How many files
/// were collected.
pub async fn collect(ctx: &AppContext) -> Result<u64> {
    if !before_collection(ctx).await? {
        tracing::warn!(
            "no file is collected this time: a stored place could not be read for the files it \
             names (see `corlith db check-file-uses`)"
        );
        return Ok(0);
    }
    if recorded_version(ctx).await? == USES_VERSION {
        if !formats_recorded(ctx).await? {
            note_formats_changed(ctx);
            return Ok(0);
        }
        ctx.warnings.clear(crate::warnings::FILE_USES_FORMATS);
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
const KEY_VALUE: &str = "KvStore::watch, with every write in its transaction";
const WORKING_COPIES: &str =
    "editorial::working::save, in its transaction; removed copies forgotten before each collection";
const REDIRECTS: &str = "paths::save_redirect and delete_redirect, in their transaction; removed ones forgotten before each collection";
const IDENTIFIER: &str = "an identifier, name, key, state or code: never a file's id or address";
const HISTORY: &str = "a record of what happened: it shows no file, and a file it mentions is not in use because of it";
const DERIVED: &str =
    "derived from content recorded elsewhere (a cache, an index, a folded copy, a stored response)";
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
    ("api_token_use", "token_id", Place::NotAUse(ROW_ID)),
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
    ("content_records", "id", Place::NotAUse(ROW_ID)),
    ("content_records", "item", Place::NotAUse(ROW_ID)),
    ("content_records", "summary", Place::NotAUse(QUEUED)),
    ("content_heads", "hash", Place::NotAUse(SECRET)),
    ("content_heads", "item", Place::NotAUse(ROW_ID)),
    ("content_heads", "revision_id", Place::NotAUse(ROW_ID)),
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
    ("job_effects", "claimed_by", Place::NotAUse(ROW_ID)),
    ("job_effects", "job_id", Place::NotAUse(ROW_ID)),
    ("job_effects", "name", Place::NotAUse(IDENTIFIER)),
    ("job_producers", "producer", Place::NotAUse(IDENTIFIER)),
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
    ("plugin_ledger", "entry", Place::NotAUse(HISTORY)),
    ("plugin_state", "state", Place::NotAUse(IDENTIFIER)),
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
    ("two_step_methods", "pending_secret", Place::NotAUse(SECRET)),
    ("two_step_methods", "secret", Place::NotAUse(SECRET)),
    ("two_step_methods", "user_id", Place::NotAUse(ROW_ID)),
    ("two_step_recovery_codes", "digest", Place::NotAUse(SECRET)),
    ("two_step_recovery_codes", "id", Place::NotAUse(ROW_ID)),
    ("two_step_recovery_codes", "user_id", Place::NotAUse(ROW_ID)),
    ("two_step_roles", "role", Place::NotAUse(IDENTIFIER)),
    ("user_roles", "role", Place::NotAUse(IDENTIFIER)),
    ("user_roles", "user_id", Place::NotAUse(ROW_ID)),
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
