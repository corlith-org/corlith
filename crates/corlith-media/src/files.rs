//! File records, quotas, usage tracking and garbage collection.
//!
//! A file starts **temporary** (just uploaded). Whatever names it is recorded in
//! `file_references` — entity saves, in their own transaction
//! ([`FileStore::record_entity_in`]: the fields showing it, the values naming it, each
//! revision naming it) and every other holder ([`FileStore::record_held_in`]) — which makes it
//! **permanent**; when its last reference goes it becomes temporary again.
//! [`FileStore::collect_garbage`] (for a scheduled job) deletes temporary, unreferenced files
//! once they have not changed for a grace period, together with their derivatives. Deletion
//! through the library ([`FileStore::delete_unreferenced`]) is refused only while something
//! uses the file live; an administrator's purge ([`FileStore::delete`]) deletes it whatever
//! names it. Every deletion records the file's stored objects for removal in its own
//! transaction (`file_removals`), and they are removed until storage confirms each gone
//! ([`FileStore::remove_pending`]; thirty-third review Z2).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use corlith_cache::Clock;
use corlith_core::{Error, Identifier, Result, msg};
use corlith_db::sea_query::{Asterisk, Cond, Expr, ExprTrait, Func, Order, Query, SelectStatement};
use corlith_db::{Db, Timestamp, Tx, in_chunks, insert_ignore, upsert};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::key::StorageKey;
use crate::storage::StorageRegistry;

/// Who may fetch a file without a signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    /// Anyone with the URL; cacheable by shared caches.
    Public,
    /// Only through a signed, expiring URL or an access-checked route; never cached by
    /// shared caches.
    Private,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "public" => Ok(Self::Public),
            "private" => Ok(Self::Private),
            _ => Err(Error::storage("a file has an unknown visibility")),
        }
    }
}

/// Whether anything references a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileStatus {
    Temporary,
    Permanent,
}

impl FileStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Temporary => "temporary",
            Self::Permanent => "permanent",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "temporary" => Ok(Self::Temporary),
            "permanent" => Ok(Self::Permanent),
            _ => Err(Error::storage("a file has an unknown status")),
        }
    }
}

/// One stored file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileRecord {
    pub id: Uuid,
    pub backend: String,
    pub storage_key: StorageKey,
    pub size: u64,
    /// SHA-256 of the stored bytes, hex.
    pub sha256: String,
    /// The sniffed type.
    pub mime: String,
    /// Sanitized display name.
    pub filename: String,
    pub owner_id: Option<Uuid>,
    pub visibility: Visibility,
    pub status: FileStatus,
    pub width: Option<u32>,
    pub height: Option<u32>,
    #[serde(serialize_with = "instant")]
    pub created_at: Timestamp,
    #[serde(serialize_with = "instant")]
    pub updated_at: Timestamp,
}

fn instant<S: serde::Serializer>(
    at: &Timestamp,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    at.as_datetime().serialize(serializer)
}

impl Serialize for StorageKey {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(sqlx::FromRow)]
struct FileRow {
    id: Uuid,
    backend: String,
    storage_key: String,
    size: i64,
    sha256: String,
    mime: String,
    filename: String,
    owner_id: Option<Uuid>,
    visibility: String,
    status: String,
    width: Option<i32>,
    height: Option<i32>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

const COLUMNS: [&str; 14] = [
    "id",
    "backend",
    "storage_key",
    "size",
    "sha256",
    "mime",
    "filename",
    "owner_id",
    "visibility",
    "status",
    "width",
    "height",
    "created_at",
    "updated_at",
];

impl TryFrom<FileRow> for FileRecord {
    type Error = Error;

    fn try_from(row: FileRow) -> Result<Self> {
        Ok(Self {
            id: row.id,
            backend: row.backend,
            storage_key: StorageKey::parse(&row.storage_key)
                .map_err(|_| Error::storage("a file has an invalid storage key"))?,
            size: unsigned(row.size),
            sha256: row.sha256,
            mime: row.mime,
            filename: row.filename,
            owner_id: row.owner_id,
            visibility: Visibility::parse(&row.visibility)?,
            status: FileStatus::parse(&row.status)?,
            width: row.width.and_then(|w| u32::try_from(w).ok()),
            height: row.height.and_then(|h| u32::try_from(h).ok()),
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

/// Upload quotas; `None` is unlimited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Quotas {
    pub user_bytes: Option<u64>,
    pub user_files: Option<u64>,
    pub site_bytes: Option<u64>,
    pub site_files: Option<u64>,
}

/// Files and bytes counted against a quota scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub files: u64,
    pub bytes: u64,
}

/// A recorded reference from an entity field to a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReference {
    pub entity_id: Uuid,
    pub entity_type: String,
    pub field_name: String,
}

impl FileReference {
    /// Whether the reference is an entity field showing the file (one that may let a viewer
    /// of the entity see it), not a value, revision or other holder that only keeps it.
    pub fn shows(&self) -> bool {
        !self.field_name.starts_with('~')
    }
}

/// A generated derivative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivativeRecord {
    pub backend: String,
    pub storage_key: StorageKey,
    pub mime: String,
    pub size: u64,
    pub created_at: Timestamp,
}

/// What one garbage collection removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GcReport {
    pub files: u64,
    pub bytes: u64,
    /// Stored objects of collected files the store has not confirmed gone yet: recorded for
    /// removal, retried by [`FileStore::remove_pending`].
    pub pending_objects: u64,
}

/// Why a stored object is recorded for removal (`file_removals.cause`; thirty-third review
/// Z2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalCause {
    /// An administrator's erasure ([`FileStore::delete`]): its completion is audited.
    Purge,
    /// A deletion through the library ([`FileStore::delete_unreferenced`]).
    Delete,
    /// Garbage collection ([`FileStore::collect_garbage`]), and an object being written
    /// ([`Hold`]) or given up by its writer: removed unless a file's row names it by then.
    /// (Earlier versions recorded a rendition being written as `render`; such a record is
    /// read as this one.)
    Collect,
}

impl RemovalCause {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Purge => "purge",
            Self::Delete => "delete",
            Self::Collect => "collect",
        }
    }
}

/// What deleting one file did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deleted {
    /// What named the file as it was deleted: read in the deleting transaction, after its row
    /// was locked (thirty-fourth review AA9).
    pub named_by: Vec<FileReference>,
    /// The file's size.
    pub bytes: u64,
    /// Its stored objects (the original and each rendition), all recorded for removal in the
    /// transaction that deleted its row.
    pub objects: u64,
    /// Of those, how many the store has not confirmed gone yet ([`FileStore::remove_pending`]
    /// retries them).
    pub pending: u64,
}

/// One stored object recorded for removal and not confirmed gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRemoval {
    pub file_id: Uuid,
    pub backend: String,
    pub storage_key: String,
    /// [`RemovalCause::as_str`].
    pub cause: String,
    pub attempts: u32,
    pub requested_at: Timestamp,
    pub next_attempt_at: Timestamp,
}

/// What one run of [`FileStore::remove_pending`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemovalReport {
    /// Objects confirmed gone.
    pub removed: u64,
    /// Attempts that failed (each retried later).
    pub failed: u64,
    /// Erased files whose every stored object is now confirmed gone. Their records stay until
    /// [`FileStore::clear_erased`], so that the completion can be recorded first; a run that
    /// stops in between reports them again.
    pub erased: Vec<Uuid>,
}

/// The first wait before a failed removal is tried again; it doubles with each failure.
pub const REMOVAL_RETRY_FIRST: Duration = Duration::from_secs(30);
/// The longest wait between two attempts at one removal.
pub const REMOVAL_RETRY_MOST: Duration = Duration::from_secs(6 * 3600);
/// How long a hold on a stored object lasts unless renewed ([`Hold`]): a writer renews it
/// every quarter of this while it writes; a writer that stopped leaves bytes the removal job
/// deletes after this (unless a file's row names them by then).
pub const HOLD_LEASE: Duration = Duration::from_secs(3600);

/// The wait after the `attempts`-th failed attempt at one removal.
fn removal_backoff(attempts: i32) -> Duration {
    let doublings = u32::try_from(attempts.saturating_sub(1).clamp(0, 20)).unwrap_or(20);
    REMOVAL_RETRY_FIRST
        .saturating_mul(2_u32.saturating_pow(doublings))
        .min(REMOVAL_RETRY_MOST)
}

#[derive(sqlx::FromRow)]
struct RemovalRow {
    backend: String,
    storage_key: String,
    file_id: Uuid,
    cause: String,
    attempts: i32,
    requested_at: Timestamp,
    next_attempt_at: Timestamp,
}

/// What [`FileStore::claim_removal`] found.
enum Claim {
    /// Nothing to do: removed, held, not due, or no longer recorded.
    Nothing,
    /// A file's row names the object: its record was dropped, the object kept.
    Kept,
    /// Held for removal under the claim's token; the record's attempts so far.
    Claimed { attempts: i32 },
}

const REMOVAL_COLUMNS: [&str; 7] = [
    "backend",
    "storage_key",
    "file_id",
    "cause",
    "attempts",
    "requested_at",
    "next_attempt_at",
];

impl From<RemovalRow> for PendingRemoval {
    fn from(row: RemovalRow) -> Self {
        Self {
            file_id: row.file_id,
            backend: row.backend,
            storage_key: row.storage_key,
            cause: row.cause,
            attempts: u32::try_from(row.attempts).unwrap_or(0),
            requested_at: row.requested_at,
            next_attempt_at: row.next_attempt_at,
        }
    }
}

/// The removal records of `objects` (backend, key) of file `file`, with `cause`, due from
/// `due`, and held by `holder` (its token and the end of its lease) if any; on a record of the
/// same object already there, `update` says which columns are replaced.
fn removal_records(
    file: Uuid,
    cause: RemovalCause,
    objects: &[&(String, String)],
    now: Timestamp,
    due: Timestamp,
    holder: Option<(Uuid, Timestamp)>,
    update: &[&'static str],
) -> Result<corlith_db::sea_query::InsertStatement> {
    let mut insert = Query::insert();
    insert.into_table("file_removals").columns([
        "backend",
        "storage_key",
        "file_id",
        "cause",
        "attempts",
        "requested_at",
        "next_attempt_at",
        "removed_at",
        "holder",
        "held_until",
    ]);
    for (backend, key) in objects {
        insert
            .values([
                backend.as_str().into(),
                key.as_str().into(),
                file.into(),
                cause.as_str().into(),
                0_i32.into(),
                now.into(),
                due.into(),
                Option::<Timestamp>::None.into(),
                holder.map(|(token, _)| token).into(),
                holder.map(|(_, until)| until).into(),
            ])
            .map_err(Error::internal)?;
    }
    insert.on_conflict(upsert(&["backend", "storage_key"], update));
    Ok(insert)
}

/// Record, in `tx`, that `objects` (backend, key) of file `file` are to be removed, from
/// `due` on, replacing the cause and due time of any earlier record of the same object — but
/// never its hold (thirty-fourth review AA2): an object still being written is removed only
/// once its writer is done with it ([`FileStore::give_up_write`]) or its lease is over.
async fn request_removal_in(
    tx: &mut Tx,
    file: Uuid,
    cause: RemovalCause,
    objects: &[(String, String)],
    now: Timestamp,
    due: Timestamp,
) -> Result<()> {
    for chunk in in_chunks(objects) {
        let refs: Vec<&(String, String)> = chunk.iter().collect();
        tx.execute(&removal_records(
            file,
            cause,
            &refs,
            now,
            due,
            None,
            &[
                "file_id",
                "cause",
                "attempts",
                "requested_at",
                "next_attempt_at",
                "removed_at",
            ],
        )?)
        .await?;
    }
    Ok(())
}

/// What a removal may do now: not yet removed, due, and not held by a writer (or a removal)
/// whose lease still runs.
fn removal_due(now: Timestamp) -> Cond {
    Cond::all()
        .add(Expr::col("removed_at").is_null())
        .add(Expr::col("next_attempt_at").lte(now))
        .add(
            Cond::any()
                .add(Expr::col("holder").is_null())
                .add(Expr::col("held_until").lte(now)),
        )
}

/// **The one hold on a stored object** (thirty-fourth review AA1, AA2, AA7): no object — an
/// upload's original or a rendition — is written, and no recorded object is removed, without
/// first holding its removal record under a fresh token. The hold is written in a transaction
/// that sees the file's row (for an original, the one that inserts it); a deletion meanwhile
/// changes the record's cause and due time but never its hold, so its removal waits for the
/// holder. A writer confirms its write ([`FileStore::confirm_write`]) only while its file exists
/// and the hold is still its own, and otherwise gives the object up for removal
/// ([`FileStore::give_up_write`]); a removal marks an object removed only while it still holds
/// it. A writer renews its lease while it writes ([`FileStore::held`]); once a lease is over,
/// the removal job may take the hold, and the writer, finding it gone, gives its object up.
#[derive(Debug, Clone)]
pub(crate) struct Hold {
    pub file_id: Uuid,
    pub backend: String,
    pub storage_key: String,
    token: Uuid,
}

/// How a held write ended ([`FileStore::confirm_write`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Written {
    /// The file exists and the hold was still the writer's: the object is its file's.
    Confirmed,
    /// The file was deleted meanwhile.
    FileGone,
    /// The hold was taken (its lease ran out): the object may be removed under the writer.
    HoldLost,
}

impl Hold {
    pub(crate) fn new(file_id: Uuid, backend: &str, storage_key: &StorageKey) -> Self {
        Self {
            file_id,
            backend: backend.to_owned(),
            storage_key: storage_key.as_str().to_owned(),
            token: Uuid::now_v7(),
        }
    }

    fn of_object(&self) -> Cond {
        Cond::all()
            .add(Expr::col("backend").eq(self.backend.as_str()))
            .add(Expr::col("storage_key").eq(self.storage_key.as_str()))
    }

    /// Hold the object in `tx` until `until`, whatever recorded it before. The caller has
    /// seen the file's row in `tx`.
    async fn take_in(&self, tx: &mut Tx, now: Timestamp, until: Timestamp) -> Result<()> {
        let object = (self.backend.clone(), self.storage_key.clone());
        tx.execute(&removal_records(
            self.file_id,
            RemovalCause::Collect,
            &[&object],
            now,
            until,
            Some((self.token, until)),
            &[
                "file_id",
                "cause",
                "attempts",
                "requested_at",
                "next_attempt_at",
                "removed_at",
                "holder",
                "held_until",
            ],
        )?)
        .await?;
        Ok(())
    }
}

/// The end of a lease taken or renewed at `now`.
fn lease_end(now: Timestamp) -> Timestamp {
    Timestamp::saturating(
        now.as_datetime()
            + chrono::TimeDelta::from_std(HOLD_LEASE).unwrap_or(chrono::TimeDelta::MAX),
    )
}

/// One page of file records, newest first, and how many there are in all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePage {
    pub files: Vec<FileRecord>,
    pub total: u64,
}

/// How long after a save claimed a file ([`FileStore::claim_for_save`]) or released it
/// [`FileStore::delete_unreferenced`] still refuses to delete it: the save's validation saw
/// the file, and its reference may not be recorded yet.
pub const RECENT_CLAIM: Duration = Duration::from_secs(120);

/// Why [`FileStore::delete_unreferenced`] refuses a file.
pub const IN_USE: &str = "is in use by content; remove it there first (or wait a minute after \
     attaching or removing it)";

/// What the deleting statement re-checks.
#[derive(Debug, Clone, Copy)]
enum Guard {
    /// Nothing: delete the file.
    None,
    /// Only while nothing uses it live ([`not_in_live_use`]) and no save claimed or released
    /// it since `before` (a file never claimed since its upload is not waited for).
    Unreferenced { before: Timestamp },
    /// Only while it is temporary, unreferenced and unchanged since `before`.
    Garbage { before: Timestamp },
}

/// **The one rule of what is in use:** a file is unused while no row of `file_references`
/// names it — an entity field, a value naming it by id or address, a revision, or another
/// holder (configuration, key/value entries, working copies, redirects). Collection selects
/// and deletes only under this condition.
fn unused() -> corlith_db::sea_query::SimpleExpr {
    Expr::col("id").not_in_subquery(
        Query::select()
            .column("file_id")
            .from("file_references")
            .to_owned(),
    )
}

/// **What refuses a deletion through the library** (thirty-second review Y1): a row that is
/// not only keeping the file ([`KEEPS_ONLY`]: an earlier revision, a name written by someone
/// who may not attach the file, an unsaved working copy). Those keep a file from collection;
/// none of them pins it against its owner or an administrator.
fn not_in_live_use() -> corlith_db::sea_query::SimpleExpr {
    Expr::col("id").not_in_subquery(
        Query::select()
            .column("file_id")
            .from("file_references")
            .and_where(Expr::col("field_name").is_not_in(KEEPS_ONLY))
            .to_owned(),
    )
}

/// The marker (`field_name`) of a file an entity names by its id or address in a value
/// rather than in a file field (formatted text, a link), introduced by a save of someone who
/// may attach the file (and kept by later saves, whoever makes them: thirty-third review Z1):
/// kept, and in use (the library refuses to delete it); never served through it.
pub const NAMED: &str = "~named";
/// The marker of a file an entity's values name, introduced by a save of someone who may not
/// attach it (someone else's private file pasted into one's own text), and kept so by later
/// saves whoever makes them (thirty-third review Z1): kept from collection only — its owner may
/// still delete it (thirty-second review Y1).
pub const CITED: &str = "~cited";
/// The marker of a file an entity's values name whose use is not decided yet (thirty-fourth
/// review AA8): introduced by a save whose values could not be read in full (more candidates
/// than [`crate::hooks::MAX_PINNING_CANDIDATES`]) or first recorded by the pass that records
/// what was stored before uses were recorded with each save. Kept from collection only, like
/// [`CITED`], and decided — [`NAMED`] or [`CITED`] — by the next save that names it and can be
/// read in full, for that save's writer.
pub const UNDECIDED: &str = "~undecided";
/// The marker of a file a revision names: the row's holder is the revision
/// ([`REVISION_HOLDER`], the revision's id), so the file is kept while that revision exists —
/// a trimmed or deleted revision keeps nothing (thirty-second review Y1).
pub const REVISION: &str = "~revision";
/// The `entity_type` of a revision's rows ([`REVISION`]).
pub const REVISION_HOLDER: &str = "~revision";
/// The marker of a file a holder other than an entity names ([`FileStore::record_held_in`]):
/// configuration, key/value entries, redirects. In use.
pub const KEPT: &str = "~kept";
/// The marker of a file an unsaved working copy names ([`FileStore::record_draft_in`]): kept
/// from collection only.
pub const DRAFT: &str = "~draft";
/// The markers that keep a file from collection and never refuse its deletion.
pub const KEEPS_ONLY: [&str; 4] = [REVISION, CITED, DRAFT, UNDECIDED];
/// The holder kinds whose name carries the holder's own row id (`<kind>:<id>`), which
/// [`FileStore::forget_orphans`] compares with the rows that exist. Every other holder's id is
/// derived from its whole name (thirty-second review Y6).
const ROW_KINDS: [&str; 2] = ["working_copy", "redirect"];

/// Every file one entity names now, for [`FileStore::record_entity_in`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntityFiles {
    /// File fields (and structured values) and the file each holds: what the entity shows.
    pub fields: Vec<(Identifier, Uuid)>,
    /// Files named by id or address elsewhere in its values.
    pub named: Vec<Uuid>,
}

/// The `entity_type` recorded for a holder that is not an entity: `~` and the holder's
/// kind (`config:<name>` is `~config`). No entity type starts with `~`.
pub fn holder_type(holder: &str) -> String {
    let kind = holder.split(':').next().unwrap_or_default();
    let mut recorded = String::from("~");
    recorded.extend(kind.chars().take(62));
    recorded
}

/// The id recorded for a holder that is not an entity: a row's own id when the holder is
/// `<kind>:<id>` of a kind that names rows ([`ROW_KINDS`]: a working copy, a redirect;
/// [`FileStore::forget_orphans`] compares it with the rows that exist), otherwise derived from
/// its name, so the same holder always has the same id. Rows are always selected by kind and
/// id together.
pub fn holder_id(holder: &str) -> Uuid {
    use sha2::Digest;
    if let Some(id) = holder
        .split_once(':')
        .filter(|(kind, _)| ROW_KINDS.contains(kind))
        .and_then(|(_, rest)| Uuid::try_parse(rest).ok())
    {
        return id;
    }
    let digest = sha2::Sha256::digest(holder.as_bytes());
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}

/// The rows of holder `(holder_type, holder)`.
fn of_holder(holder_type: &str, holder: Uuid) -> Cond {
    Cond::all()
        .add(Expr::col("entity_type").eq(holder_type))
        .add(Expr::col("entity_id").eq(holder))
}

/// Replace what `(holder_type, holder)` was recorded to name with `rows` (file, marker or
/// field), in `tx`. Files of `rows` that exist become permanent; files that lost their last
/// reference become temporary.
async fn record_in(
    tx: &mut Tx,
    holder_type: &str,
    holder: Uuid,
    rows: &BTreeSet<(Uuid, String)>,
    now: Timestamp,
) -> Result<()> {
    let previous: Vec<(Uuid,)> = tx
        .fetch_all(
            &Query::select()
                .column("file_id")
                .from("file_references")
                .cond_where(of_holder(holder_type, holder))
                .to_owned(),
        )
        .await?;
    tx.execute(
        &Query::delete()
            .from_table("file_references")
            .cond_where(of_holder(holder_type, holder))
            .to_owned(),
    )
    .await?;
    let existing = add_in(tx, holder_type, holder, rows, now).await?;
    release_in(
        tx,
        previous
            .into_iter()
            .map(|(id,)| id)
            .filter(|id| !existing.contains(id))
            .collect(),
        now,
    )
    .await
}

/// Add `rows` (file, marker or field) for `holder` in `tx` (rows already there stay); the
/// files that exist become permanent. Returns the files that exist.
async fn add_in(
    tx: &mut Tx,
    holder_type: &str,
    holder: Uuid,
    rows: &BTreeSet<(Uuid, String)>,
    now: Timestamp,
) -> Result<BTreeSet<Uuid>> {
    let wanted: BTreeSet<Uuid> = rows.iter().map(|(file, _)| *file).collect();
    if wanted.is_empty() {
        return Ok(BTreeSet::new());
    }
    let wanted: Vec<Uuid> = wanted.into_iter().collect();
    let existing = lock_named_in(tx, &wanted).await?;
    let rows: Vec<&(Uuid, String)> = rows
        .iter()
        .filter(|(file, _)| existing.contains(file))
        .collect();
    if rows.is_empty() {
        return Ok(existing);
    }
    for chunk in in_chunks(&rows) {
        let mut insert = Query::insert();
        insert.into_table("file_references").columns([
            "file_id",
            "entity_id",
            "entity_type",
            "field_name",
        ]);
        for (file, field) in chunk {
            insert
                .values([
                    (*file).into(),
                    holder.into(),
                    holder_type.into(),
                    field.as_str().into(),
                ])
                .map_err(Error::internal)?;
        }
        insert.on_conflict(insert_ignore(&["file_id", "entity_id", "field_name"]));
        tx.execute(&insert).await?;
    }
    #[cfg(feature = "testing")]
    testing::after_references_added().await;
    let existing_ids: Vec<Uuid> = existing.iter().copied().collect();
    for chunk in in_chunks(&existing_ids) {
        tx.execute(
            &Query::update()
                .table("files")
                .values([
                    ("status", Expr::val(FileStatus::Permanent.as_str())),
                    ("updated_at", Expr::val(now)),
                ])
                .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                .and_where(Expr::col("status").eq(FileStatus::Temporary.as_str()))
                .to_owned(),
        )
        .await?;
    }
    Ok(existing)
}

/// Make `released` files that nothing names any more temporary (their grace period starts
/// now), in `tx`. Their rows are locked first, in id order, and only then updated: on
/// PostgreSQL the update's "nothing names it" is read as of the statement's start, so an update
/// that waited for a save naming the file would otherwise still see it unnamed and make a
/// named file temporary.
async fn release_in(tx: &mut Tx, released: Vec<Uuid>, now: Timestamp) -> Result<()> {
    lock_files_in(tx, &released).await?;
    for chunk in in_chunks(&released) {
        tx.execute(
            &Query::update()
                .table("files")
                .values([
                    ("status", Expr::val(FileStatus::Temporary.as_str())),
                    ("updated_at", Expr::val(now)),
                ])
                .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                .and_where(unused())
                .to_owned(),
        )
        .await?;
    }
    Ok(())
}

/// Which of `files` exist, read in `tx` with every row locked, in id order (thirty-third review
/// Z5; thirty-fourth review AA5). Each row this write may update to permanent is locked before
/// the reference that names it is added: without it two saves naming the same new file each
/// took the foreign key's shared lock on its row (the reference) and then each waited for the
/// other to update it, a deadlock on MySQL and MariaDB. Every row is locked, not only those
/// read as temporary: a file released to temporary between an unlocked read and the lock would
/// otherwise be updated without having been locked first.
async fn lock_named_in(tx: &mut Tx, files: &[Uuid]) -> Result<BTreeSet<Uuid>> {
    let existing = lock_files_in(tx, files).await?;
    #[cfg(feature = "testing")]
    testing::after_files_locked().await;
    Ok(existing)
}

/// Lock the rows of `files` in `tx`, in id order: the ones that exist.
async fn lock_files_in(tx: &mut Tx, files: &[Uuid]) -> Result<BTreeSet<Uuid>> {
    let mut sorted = files.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut existing = BTreeSet::new();
    for chunk in in_chunks(&sorted) {
        let rows: Vec<(Uuid,)> = tx
            .fetch_all(
                &Query::select()
                    .column("id")
                    .from("files")
                    .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                    .order_by("id", Order::Asc)
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?;
        existing.extend(rows.into_iter().map(|(id,)| id));
    }
    Ok(existing)
}

/// Test hooks (`testing` feature only).
#[cfg(feature = "testing")]
pub mod testing {
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    type Hold = (Arc<tokio::sync::Barrier>, Duration);

    static AFTER_REFERENCES: Mutex<Option<Hold>> = Mutex::new(None);

    /// Hold every recording, after it added its references and before it makes their files
    /// permanent, at `barrier` (each waiting at most `wait`), or no longer (`None`).
    pub fn hold_after_references(hold: Option<(Arc<tokio::sync::Barrier>, Duration)>) {
        *AFTER_REFERENCES
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = hold;
    }

    pub(crate) async fn after_references_added() {
        pause(&AFTER_REFERENCES).await;
    }

    static AFTER_LOCKED: Mutex<Option<Hold>> = Mutex::new(None);
    static LOCKED_RELEASE: Mutex<Option<Hold>> = Mutex::new(None);

    /// Hold every recording, after it read (and locked) the files it names and before it adds
    /// its references, first at `arrive`, then at `release` (each waiting at most `wait`), or
    /// no longer (`None`): a test acts between the two.
    pub fn hold_after_files_locked(
        hold: Option<(
            Arc<tokio::sync::Barrier>,
            Arc<tokio::sync::Barrier>,
            Duration,
        )>,
    ) {
        let (arrive, release) = match hold {
            Some((arrive, release, wait)) => (Some((arrive, wait)), Some((release, wait))),
            None => (None, None),
        };
        *AFTER_LOCKED.lock().unwrap_or_else(PoisonError::into_inner) = arrive;
        *LOCKED_RELEASE
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = release;
    }

    pub(crate) async fn after_files_locked() {
        pause(&AFTER_LOCKED).await;
        pause(&LOCKED_RELEASE).await;
    }

    async fn pause(point: &Mutex<Option<Hold>>) {
        let hold = point.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some((barrier, wait)) = hold {
            let _ = tokio::time::timeout(wait, barrier.wait()).await;
        }
    }
}

/// The owner of each of `files` that exists, read in `tx`, a slice at a time
/// ([`in_chunks`]: thirty-third review Z4). The rows are read in id order.
async fn owners_in(tx: &mut Tx, files: &[Uuid]) -> Result<BTreeMap<Uuid, Option<Uuid>>> {
    let mut sorted = files.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut owners = BTreeMap::new();
    for chunk in in_chunks(&sorted) {
        owners.extend(
            tx.fetch_all::<(Uuid, Option<Uuid>)>(
                &Query::select()
                    .columns(["id", "owner_id"])
                    .from("files")
                    .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                    .order_by("id", Order::Asc)
                    .to_owned(),
            )
            .await?,
        );
    }
    Ok(owners)
}

/// The rows naming `file_id` (for [`to_references`]).
fn references_of(file_id: Uuid) -> SelectStatement {
    Query::select()
        .columns(["entity_id", "entity_type", "field_name"])
        .from("file_references")
        .and_where(Expr::col("file_id").eq(file_id))
        .to_owned()
}

fn to_references(rows: Vec<(Uuid, String, String)>) -> Vec<FileReference> {
    rows.into_iter()
        .map(|(entity_id, entity_type, field_name)| FileReference {
            entity_id,
            entity_type,
            field_name,
        })
        .collect()
}

pub(crate) fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

pub(crate) fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

const SITE: &str = "site";

fn user_scope(owner: Uuid) -> String {
    format!("user:{}", owner.simple())
}

/// File records in the database. Cheap to clone.
#[derive(Debug, Clone)]
pub struct FileStore {
    db: Db,
    clock: Arc<dyn Clock>,
}

impl FileStore {
    /// A store on `db`, whose schema ([`SCHEMA`](crate::SCHEMA)) must be applied.
    pub fn new(db: Db, clock: Arc<dyn Clock>) -> Self {
        Self { db, clock }
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub(crate) fn now(&self) -> Timestamp {
        Timestamp::saturating(self.clock.now())
    }

    pub(crate) fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    pub async fn get(&self, id: Uuid) -> Result<FileRecord> {
        self.find(&[id])
            .await?
            .pop()
            .ok_or_else(|| Error::not_found("file"))
    }

    /// The records of `ids` that exist, in no particular order.
    pub async fn find(&self, ids: &[Uuid]) -> Result<Vec<FileRecord>> {
        let mut rows: Vec<FileRow> = Vec::new();
        for chunk in in_chunks(ids) {
            rows.extend(
                self.db
                    .fetch_all::<FileRow>(
                        &Query::select()
                            .columns(COLUMNS)
                            .from("files")
                            .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                            .to_owned(),
                    )
                    .await?,
            );
        }
        rows.into_iter().map(FileRecord::try_from).collect()
    }

    /// An existing file of `owner`, with the same content and the same visibility.
    ///
    /// Deduplication never crosses principals or visibility: the caller must pass the
    /// authenticated owner (anonymous uploads have no owner to match and are never
    /// deduplicated), and a match is only ever the owner's own record, never changed.
    pub async fn find_duplicate(
        &self,
        sha256: &str,
        owner: Uuid,
        visibility: Visibility,
    ) -> Result<Option<FileRecord>> {
        let mut select = Query::select();
        select
            .columns(COLUMNS)
            .from("files")
            .and_where(Expr::col("sha256").eq(sha256))
            .and_where(Expr::col("owner_id").eq(owner))
            .and_where(Expr::col("visibility").eq(visibility.as_str()))
            .limit(1);
        self.db
            .fetch_optional::<FileRow>(&select)
            .await?
            .map(FileRecord::try_from)
            .transpose()
    }

    /// Other files with the content `sha256` than `except`, oldest first, at most `limit`
    /// (thirty-third review Z7: what an erasure of one copy leaves).
    pub async fn same_content(
        &self,
        sha256: &str,
        except: Uuid,
        limit: u64,
    ) -> Result<Vec<FileRecord>> {
        let rows: Vec<FileRow> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(COLUMNS)
                    .from("files")
                    .and_where(Expr::col("sha256").eq(sha256))
                    .and_where(Expr::col("id").ne(except))
                    .order_by("created_at", Order::Asc)
                    .order_by("id", Order::Asc)
                    .limit(limit)
                    .to_owned(),
            )
            .await?;
        rows.into_iter().map(FileRecord::try_from).collect()
    }

    /// Files and bytes counted against `owner` (or the whole site for `None`).
    pub async fn usage(&self, owner: Option<Uuid>) -> Result<Usage> {
        let scope = owner.map_or_else(|| SITE.to_owned(), user_scope);
        Ok(self
            .db
            .fetch_optional::<(i64, i64)>(
                &Query::select()
                    .columns(["files", "bytes"])
                    .from("file_quota")
                    .and_where(Expr::col("scope").eq(scope))
                    .to_owned(),
            )
            .await?
            .map(|(files, bytes)| Usage {
                files: unsigned(files),
                bytes: unsigned(bytes),
            })
            .unwrap_or_default())
    }

    /// Lock the site's and the owner's quota rows (always in that order) for `tx`.
    async fn lock_quota(tx: &mut Tx, owner: Option<Uuid>) -> Result<Vec<(String, Usage)>> {
        let mut scopes = vec![SITE.to_owned()];
        scopes.extend(owner.map(user_scope));
        let mut locked = Vec::new();
        for scope in scopes {
            tx.execute(
                &Query::insert()
                    .into_table("file_quota")
                    .columns(["scope", "files", "bytes"])
                    .values([scope.clone().into(), 0_i64.into(), 0_i64.into()])
                    .map_err(Error::internal)?
                    .on_conflict(insert_ignore(&["scope"]))
                    .to_owned(),
            )
            .await?;
            let (files, bytes): (i64, i64) = tx
                .fetch_one(
                    &Query::select()
                        .columns(["files", "bytes"])
                        .from("file_quota")
                        .and_where(Expr::col("scope").eq(scope.as_str()))
                        .lock_exclusive()
                        .to_owned(),
                )
                .await?;
            locked.push((
                scope,
                Usage {
                    files: unsigned(files),
                    bytes: unsigned(bytes),
                },
            ));
        }
        Ok(locked)
    }

    async fn save_quota(tx: &mut Tx, scope: &str, usage: Usage) -> Result<()> {
        tx.execute(
            &Query::update()
                .table("file_quota")
                .values([
                    ("files", Expr::val(signed(usage.files))),
                    ("bytes", Expr::val(signed(usage.bytes))),
                ])
                .and_where(Expr::col("scope").eq(scope))
                .to_owned(),
        )
        .await
        .map(drop)
    }

    /// Insert `record`, refusing it (nothing written) if it would exceed `quotas`, and, in
    /// the same transaction, take `hold` on its original before its bytes are written
    /// (thirty-fourth review AA1).
    pub(crate) async fn insert(
        &self,
        record: &FileRecord,
        hold: &Hold,
        quotas: &Quotas,
    ) -> Result<()> {
        let mut tx = self.db.begin_write().await?;
        let now = self.now();
        hold.take_in(&mut tx, now, lease_end(now)).await?;
        let locked = Self::lock_quota(&mut tx, record.owner_id).await?;
        for (scope, usage) in &locked {
            let (max_bytes, max_files) = if scope == SITE {
                (quotas.site_bytes, quotas.site_files)
            } else {
                (quotas.user_bytes, quotas.user_files)
            };
            let site = scope == SITE;
            if max_files.is_some_and(|max| usage.files >= max) {
                return Err(Error::invalid(
                    "file",
                    if site {
                        msg!("media-quota-files-site")
                    } else {
                        msg!("media-quota-files-user")
                    },
                ));
            }
            if max_bytes.is_some_and(|max| usage.bytes.saturating_add(record.size) > max) {
                return Err(Error::invalid(
                    "file",
                    if site {
                        msg!("media-quota-bytes-site")
                    } else {
                        msg!("media-quota-bytes-user")
                    },
                ));
            }
        }
        tx.execute(
            &Query::insert()
                .into_table("files")
                .columns(COLUMNS)
                .values([
                    record.id.into(),
                    record.backend.clone().into(),
                    record.storage_key.as_str().into(),
                    signed(record.size).into(),
                    record.sha256.clone().into(),
                    record.mime.clone().into(),
                    record.filename.clone().into(),
                    record.owner_id.into(),
                    record.visibility.as_str().into(),
                    record.status.as_str().into(),
                    record
                        .width
                        .map(|w| i32::try_from(w).unwrap_or(i32::MAX))
                        .into(),
                    record
                        .height
                        .map(|h| i32::try_from(h).unwrap_or(i32::MAX))
                        .into(),
                    record.created_at.into(),
                    record.updated_at.into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await?;
        for (scope, usage) in locked {
            let next = Usage {
                files: usage.files + 1,
                bytes: usage.bytes.saturating_add(record.size),
            };
            Self::save_quota(&mut tx, &scope, next).await?;
        }
        tx.commit().await
    }

    /// Delete a file **whatever names it** (an administrator's purge; thirty-second review
    /// Y1): its row (with every reference and derivative row) and its quota usage, recording in
    /// the same transaction every stored object it had for removal ([`RemovalCause::Purge`]);
    /// the objects are then removed, and what the store does not confirm gone is retried by
    /// [`remove_pending`](Self::remove_pending) (thirty-third review Z2). What named it is left
    /// naming nothing. `None` if it did not exist.
    pub async fn delete(&self, id: Uuid, storages: &StorageRegistry) -> Result<Option<Deleted>> {
        self.delete_where(id, Guard::None, RemovalCause::Purge, storages)
            .await
    }

    /// Delete a file nothing uses live, checked by the deleting statement itself: `false` if
    /// it does not exist, a conflict ([`IN_USE`]) while a row other than [`KEEPS_ONLY`] names
    /// it (a field, a name its writer could attach, configuration, a key/value entry, a
    /// redirect) or a save claimed or released it within [`RECENT_CLAIM`] (its reference may be
    /// about to be recorded). A file whose deletion races a save is never deleted under the
    /// save. An earlier revision, an unsaved working copy or a name introduced by someone who
    /// could not attach it never refuses it (thirty-second review Y1). Its stored objects are
    /// recorded for removal with the row ([`RemovalCause::Delete`]).
    pub async fn delete_unreferenced(&self, id: Uuid, storages: &StorageRegistry) -> Result<bool> {
        Ok(self.delete_unused(id, storages).await?.is_some())
    }

    /// [`delete_unreferenced`](Self::delete_unreferenced), saying what the deletion did
    /// (`None` if the file does not exist).
    pub async fn delete_unused(
        &self,
        id: Uuid,
        storages: &StorageRegistry,
    ) -> Result<Option<Deleted>> {
        let before = Timestamp::saturating(
            self.clock.now()
                - chrono::TimeDelta::from_std(RECENT_CLAIM).unwrap_or(chrono::TimeDelta::MAX),
        );
        match self
            .delete_where(
                id,
                Guard::Unreferenced { before },
                RemovalCause::Delete,
                storages,
            )
            .await?
        {
            Some(deleted) => Ok(Some(deleted)),
            None if self.find(&[id]).await?.is_empty() => Ok(None),
            None => Err(Error::conflict(format!("The file {IN_USE}."))),
        }
    }

    /// Files newest first: all of them, or `owner`'s only.
    pub async fn list(&self, owner: Option<Uuid>, offset: u64, limit: u64) -> Result<FilePage> {
        let mut select = Query::select();
        select
            .columns(COLUMNS)
            .from("files")
            .order_by("created_at", Order::Desc)
            .order_by("id", Order::Desc)
            .limit(limit)
            .offset(offset);
        let mut count = Query::select();
        count.expr(Func::count(Expr::col(Asterisk))).from("files");
        if let Some(owner) = owner {
            select.and_where(Expr::col("owner_id").eq(owner));
            count.and_where(Expr::col("owner_id").eq(owner));
        }
        let rows: Vec<FileRow> = self.db.fetch_all(&select).await?;
        let (total,): (i64,) = self.db.fetch_one(&count).await?;
        Ok(FilePage {
            files: rows
                .into_iter()
                .map(FileRecord::try_from)
                .collect::<Result<_>>()?,
            total: unsigned(total),
        })
    }

    /// How many live uses each of `ids` has — rows other than [`KEEPS_ONLY`], the ones that
    /// refuse a deletion through the library (files without any are left out).
    pub async fn reference_counts(&self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, u64>> {
        let mut counts = BTreeMap::new();
        for chunk in in_chunks(ids) {
            let rows: Vec<(Uuid, i64)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .column("file_id")
                        .expr(Func::count(Expr::col(Asterisk)))
                        .from("file_references")
                        .and_where(Expr::col("file_id").is_in(chunk.iter().copied()))
                        .and_where(Expr::col("field_name").is_not_in(KEEPS_ONLY))
                        .group_by_col("file_id")
                        .to_owned(),
                )
                .await?;
            counts.extend(rows.into_iter().map(|(id, count)| (id, unsigned(count))));
        }
        Ok(counts)
    }

    /// Delete `id` under `guard`, checked by the deleting statement itself (a file claimed
    /// meanwhile — [`claim_for_save`](Self::claim_for_save) — or referenced meanwhile
    /// survives), and, in the same transaction, record every stored object it had (its
    /// original and each rendition) for removal, with `cause` (thirty-third review Z2). The
    /// objects are then removed at once ([`remove_pending`](Self::remove_pending) does what
    /// fails here, later): what is returned says how many the store has not confirmed gone.
    async fn delete_where(
        &self,
        id: Uuid,
        guard: Guard,
        cause: RemovalCause,
        storages: &StorageRegistry,
    ) -> Result<Option<Deleted>> {
        let mut tx = self.db.begin_write().await?;
        // The row is locked first: a rendition being recorded meanwhile needs it (its foreign
        // key), so it is either among those read below or refused once this commits — and its
        // renderer then records its object for removal ([`record_derivative`]).
        let Some(row) = tx
            .fetch_optional::<FileRow>(
                &Query::select()
                    .columns(COLUMNS)
                    .from("files")
                    .and_where(Expr::col("id").eq(id))
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?
        else {
            return Ok(None);
        };
        let record = FileRecord::try_from(row)?;
        let named_by = to_references(tx.fetch_all(&references_of(id)).await?);
        let derivatives: Vec<(String, String)> = tx
            .fetch_all(
                &Query::select()
                    .columns(["backend", "storage_key"])
                    .from("file_derivatives")
                    .and_where(Expr::col("file_id").eq(id))
                    .to_owned(),
            )
            .await?;
        let locked = Self::lock_quota(&mut tx, record.owner_id).await?;
        let mut delete = Query::delete();
        delete.from_table("files").and_where(Expr::col("id").eq(id));
        match guard {
            Guard::None => {}
            Guard::Unreferenced { before } => {
                delete.and_where(not_in_live_use()).cond_where(
                    Cond::any()
                        .add(Expr::col("updated_at").lt(before))
                        .add(Expr::col("updated_at").equals("created_at")),
                );
            }
            Guard::Garbage { before } => {
                delete
                    .and_where(Expr::col("status").eq(FileStatus::Temporary.as_str()))
                    .and_where(Expr::col("updated_at").lt(before))
                    .and_where(unused());
            }
        }
        if tx.execute(&delete).await? == 0 {
            return Ok(None);
        }
        for (scope, usage) in locked {
            let next = Usage {
                files: usage.files.saturating_sub(1),
                bytes: usage.bytes.saturating_sub(record.size),
            };
            Self::save_quota(&mut tx, &scope, next).await?;
        }
        let objects: Vec<(String, String)> = std::iter::once((
            record.backend.clone(),
            record.storage_key.as_str().to_owned(),
        ))
        .chain(derivatives)
        .collect();
        let now = self.now();
        request_removal_in(&mut tx, id, cause, &objects, now, now).await?;
        tx.commit().await?;
        let pending = self.remove_objects_of(id, storages).await?;
        Ok(Some(Deleted {
            named_by,
            bytes: record.size,
            objects: u64::try_from(objects.len()).unwrap_or(u64::MAX),
            pending,
        }))
    }

    /// Try now to remove the objects recorded for removal of file `id`; how many remain.
    async fn remove_objects_of(&self, id: Uuid, storages: &StorageRegistry) -> Result<u64> {
        let due: Vec<RemovalRow> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(REMOVAL_COLUMNS)
                    .from("file_removals")
                    .and_where(Expr::col("file_id").eq(id))
                    .cond_where(removal_due(self.now()))
                    .to_owned(),
            )
            .await?;
        for row in due {
            self.attempt_removal(&row, storages).await?;
        }
        self.settle(Some(id)).await?;
        self.pending_removals(id).await
    }

    /// Remove up to `batch` stored objects whose removal is due (thirty-third review Z2): each
    /// is deleted from its store and marked removed only once the store confirms it is gone (a
    /// missing object is gone); a failure is retried later, each time after a longer wait
    /// ([`REMOVAL_RETRY_FIRST`], doubling up to [`REMOVAL_RETRY_MOST`]). A file whose every
    /// object is gone has its records cleared, except an erased one's: those stay until
    /// [`clear_erased`](Self::clear_erased), so the completion of the erasure can be recorded
    /// first (see [`RemovalReport::erased`]). Run it from a scheduled job.
    pub async fn remove_pending(
        &self,
        storages: &StorageRegistry,
        batch: u64,
    ) -> Result<RemovalReport> {
        let due: Vec<RemovalRow> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(REMOVAL_COLUMNS)
                    .from("file_removals")
                    .cond_where(removal_due(self.now()))
                    .order_by("next_attempt_at", Order::Asc)
                    .limit(batch)
                    .to_owned(),
            )
            .await?;
        let mut report = RemovalReport::default();
        for row in due {
            match self.attempt_removal(&row, storages).await? {
                Some(true) => report.removed += 1,
                Some(false) => report.failed += 1,
                None => {}
            }
        }
        report.erased = self.settle(None).await?;
        Ok(report)
    }

    /// One attempt at removing one recorded object, under a hold of its own (thirty-fourth
    /// review AA7): `Some(true)` once it is confirmed gone (or a file's row turned out to name
    /// it, which keeps it), `Some(false)` if the store failed, `None` if someone else holds it
    /// or it is no longer due.
    async fn attempt_removal(
        &self,
        row: &RemovalRow,
        storages: &StorageRegistry,
    ) -> Result<Option<bool>> {
        let hold = Hold {
            file_id: row.file_id,
            backend: row.backend.clone(),
            storage_key: row.storage_key.clone(),
            token: Uuid::now_v7(),
        };
        let attempts = match self
            .db
            .retry_transient(|| self.claim_removal(&hold))
            .await?
        {
            Claim::Nothing => return Ok(None),
            Claim::Kept => return Ok(Some(true)),
            Claim::Claimed { attempts } => attempts,
        };
        let removed = match (
            storages.get(&row.backend),
            StorageKey::parse(&row.storage_key),
        ) {
            (Ok(storage), Ok(key)) => storage.delete(&key).await,
            (Err(error), _) | (_, Err(error)) => Err(error),
        };
        let now = self.now();
        // Only while the hold is still this removal's: a writer that gave the object up
        // meanwhile (its bytes may have landed after the deletion) has made it due again.
        let mut release = Query::update();
        release
            .table("file_removals")
            .values([
                ("holder", Expr::val(Option::<Uuid>::None)),
                ("held_until", Expr::val(Option::<Timestamp>::None)),
            ])
            .cond_where(hold.of_object())
            .and_where(Expr::col("holder").eq(hold.token));
        match removed {
            Ok(()) => {
                self.db
                    .execute(release.value("removed_at", Expr::val(now)))
                    .await?;
                Ok(Some(true))
            }
            Err(error) => {
                let attempts = attempts.saturating_add(1);
                let wait = removal_backoff(attempts);
                tracing::warn!(
                    file = %row.file_id,
                    attempts,
                    retry_in_secs = wait.as_secs(),
                    %error,
                    "a stored object of a deleted file could not be removed yet"
                );
                self.db
                    .execute(
                        release.values([
                            ("attempts", Expr::val(attempts)),
                            (
                                "next_attempt_at",
                                Expr::val(Timestamp::saturating(
                                    now.as_datetime()
                                        + chrono::TimeDelta::from_std(wait)
                                            .unwrap_or(chrono::TimeDelta::MAX),
                                )),
                            ),
                        ]),
                    )
                    .await?;
                Ok(Some(false))
            }
        }
    }

    /// Hold `hold`'s object for its removal if it is due and no writer holds it (a writer's
    /// lease that is over is taken), in one transaction that locks the record; a record of an
    /// object a file's row names (an original, a recorded rendition) is dropped instead, and
    /// the object kept.
    async fn claim_removal(&self, hold: &Hold) -> Result<Claim> {
        let now = self.now();
        let mut tx = self.db.begin_write().await?;
        let Some((attempts,)) = tx
            .fetch_optional::<(i32,)>(
                &Query::select()
                    .column("attempts")
                    .from("file_removals")
                    .cond_where(hold.of_object())
                    .cond_where(removal_due(now))
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?
        else {
            tx.commit().await?;
            return Ok(Claim::Nothing);
        };
        let named = |table: &'static str, id: &'static str| {
            Query::select()
                .column(id)
                .from(table)
                .and_where(Expr::col(id).eq(hold.file_id))
                .cond_where(hold.of_object())
                .limit(1)
                .to_owned()
        };
        let original: Option<(Uuid,)> = tx.fetch_optional(&named("files", "id")).await?;
        let rendition: Option<(Uuid,)> = tx
            .fetch_optional(&named("file_derivatives", "file_id"))
            .await?;
        if original.is_some() || rendition.is_some() {
            tx.execute(
                &Query::delete()
                    .from_table("file_removals")
                    .cond_where(hold.of_object())
                    .to_owned(),
            )
            .await?;
            tx.commit().await?;
            return Ok(Claim::Kept);
        }
        tx.execute(
            &Query::update()
                .table("file_removals")
                // No lease: deletions are idempotent, so another run (after a restart, say) may
                // take the object over at once; the token only makes sure no run marks it
                // removed after a writer gave it up again.
                .values([
                    ("holder", Expr::val(hold.token)),
                    ("held_until", Expr::val(now)),
                ])
                .cond_where(hold.of_object())
                .to_owned(),
        )
        .await?;
        tx.commit().await?;
        Ok(Claim::Claimed { attempts })
    }

    /// Clear the records of files (of `only`, or all) whose every recorded object is gone,
    /// except erased files' (returned: their completion is recorded before
    /// [`clear_erased`](Self::clear_erased)).
    async fn settle(&self, only: Option<Uuid>) -> Result<Vec<Uuid>> {
        let mut done = Query::select();
        done.distinct()
            .column("file_id")
            .from("file_removals")
            .and_where(Expr::col("removed_at").is_not_null())
            .and_where(
                Expr::col("file_id").not_in_subquery(
                    Query::select()
                        .column("file_id")
                        .from("file_removals")
                        .and_where(Expr::col("removed_at").is_null())
                        .to_owned(),
                ),
            );
        if let Some(id) = only {
            done.and_where(Expr::col("file_id").eq(id));
        }
        let done: Vec<(Uuid,)> = self.db.fetch_all(&done).await?;
        let done: Vec<Uuid> = done.into_iter().map(|(id,)| id).collect();
        let mut erased = BTreeSet::new();
        for chunk in in_chunks(&done) {
            let purged: Vec<(Uuid,)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .distinct()
                        .column("file_id")
                        .from("file_removals")
                        .and_where(Expr::col("file_id").is_in(chunk.iter().copied()))
                        .and_where(Expr::col("cause").eq(RemovalCause::Purge.as_str()))
                        .to_owned(),
                )
                .await?;
            erased.extend(purged.into_iter().map(|(id,)| id));
        }
        let others: Vec<Uuid> = done.into_iter().filter(|id| !erased.contains(id)).collect();
        self.clear_removals(&others).await?;
        Ok(erased.into_iter().collect())
    }

    /// Clear the records of erased files whose every object is gone, once the completion of
    /// their erasure has been recorded ([`RemovalReport::erased`]). Records of an object not yet
    /// confirmed gone are never cleared.
    pub async fn clear_erased(&self, ids: &[Uuid]) -> Result<()> {
        self.clear_removals(ids).await
    }

    /// Delete the records of `ids` that are marked removed (a record not confirmed gone stays,
    /// whenever it was written).
    async fn clear_removals(&self, ids: &[Uuid]) -> Result<()> {
        for chunk in in_chunks(ids) {
            self.db
                .execute(
                    &Query::delete()
                        .from_table("file_removals")
                        .and_where(Expr::col("file_id").is_in(chunk.iter().copied()))
                        .and_where(Expr::col("removed_at").is_not_null())
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    /// How many stored objects of file `id` are recorded for removal and not confirmed gone.
    pub async fn pending_removals(&self, id: Uuid) -> Result<u64> {
        let (count,): (i64,) = self
            .db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col(Asterisk)))
                    .from("file_removals")
                    .and_where(Expr::col("file_id").eq(id))
                    .and_where(Expr::col("removed_at").is_null())
                    .to_owned(),
            )
            .await?;
        Ok(unsigned(count))
    }

    /// Removals not confirmed after `after` (requested before then), oldest first, at most
    /// `limit`, and how many there are in all: for `corlith db check-file-uses` and the
    /// status page (thirty-third review Z2).
    pub async fn stuck_removals(
        &self,
        after: Duration,
        limit: u64,
    ) -> Result<(Vec<PendingRemoval>, u64)> {
        let before = Timestamp::saturating(
            self.clock.now() - chrono::TimeDelta::from_std(after).unwrap_or(chrono::TimeDelta::MAX),
        );
        let now = self.now();
        // A write still under its lease is not stuck, however long it has run.
        let stuck = || {
            Cond::all()
                .add(Expr::col("removed_at").is_null())
                .add(Expr::col("requested_at").lt(before))
                .add(
                    Cond::any()
                        .add(Expr::col("holder").is_null())
                        .add(Expr::col("held_until").lte(now)),
                )
        };
        let rows: Vec<RemovalRow> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(REMOVAL_COLUMNS)
                    .from("file_removals")
                    .cond_where(stuck())
                    .order_by("requested_at", Order::Asc)
                    .limit(limit)
                    .to_owned(),
            )
            .await?;
        let (total,): (i64,) = self
            .db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col(Asterisk)))
                    .from("file_removals")
                    .cond_where(stuck())
                    .to_owned(),
            )
            .await?;
        Ok((
            rows.into_iter().map(PendingRemoval::from).collect(),
            unsigned(total),
        ))
    }

    /// Record that `entity_id`'s fields reference exactly `references` (field, file) now,
    /// replacing what it was recorded to name (its revisions are holders of their own).
    /// Referenced files become permanent; files that lost their last reference become
    /// temporary (and so collectable after the grace period). Ids of files that do not exist
    /// are ignored.
    pub async fn sync_references(
        &self,
        entity_type: &Identifier,
        entity_id: Uuid,
        references: &[(Identifier, Uuid)],
    ) -> Result<()> {
        let rows: BTreeSet<(Uuid, String)> = references
            .iter()
            .map(|(field, file)| (*file, field.as_str().to_owned()))
            .collect();
        let mut tx = self.db.begin_write().await?;
        record_in(&mut tx, entity_type.as_str(), entity_id, &rows, self.now()).await?;
        tx.commit().await
    }

    /// Record, in `tx` (the entity's own write transaction: thirty-second review Y3), every
    /// file entity `entity_id` names now ([`EntityFiles`]), replacing what it was recorded to
    /// name: its fields show their files; a file its values name keeps the marker the entity
    /// recorded for it before ([`NAMED`] or [`CITED`]), whoever writes now (thirty-third review
    /// Z1); a name this write introduces — or one recorded [`UNDECIDED`] — is decided now when
    /// the write's values could be read in full (`decides`): [`NAMED`] (in use) when
    /// `may_attach` says its writer may attach the file (given the file's owner), [`CITED`]
    /// (kept only) otherwise; it stays [`UNDECIDED`] when they could not (thirty-fourth review
    /// AA8). `revision`, when the write made one, is recorded as a holder of everything that
    /// revision names ([`REVISION`]): a file the entity stops naming stays kept while a
    /// revision that names it exists.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_entity_in(
        &self,
        tx: &mut Tx,
        entity_type: &str,
        entity_id: Uuid,
        files: &EntityFiles,
        decides: bool,
        may_attach: &(dyn Fn(Option<Uuid>) -> bool + Send + Sync),
        revision: Option<(Uuid, &BTreeSet<Uuid>)>,
    ) -> Result<()> {
        let now = self.now();
        if let Some((revision, named)) = revision {
            let rows = named
                .iter()
                .map(|file| (*file, REVISION.to_owned()))
                .collect();
            add_in(tx, REVISION_HOLDER, revision, &rows, now).await?;
        }
        let in_fields: BTreeSet<Uuid> = files.fields.iter().map(|(_, file)| *file).collect();
        let named: BTreeSet<Uuid> = files
            .named
            .iter()
            .copied()
            .filter(|file| !in_fields.contains(file))
            .collect();
        let mut rows: BTreeSet<(Uuid, String)> = files
            .fields
            .iter()
            .map(|(field, file)| (*file, field.as_str().to_owned()))
            .collect();
        if !named.is_empty() {
            // The marker each name had before this save: a name the save did not introduce
            // keeps it, whoever saves (thirty-third review Z1) — a later save by someone who
            // may attach the file never turns a cited name into a pin, nor one by someone who
            // may not demote a name in use.
            // A name recorded more than one way (older records) keeps the strongest:
            // `~named`, then `~cited`, then `~undecided`.
            let strength =
                |marker: &str| [UNDECIDED, CITED, NAMED].iter().position(|m| *m == marker);
            let mut before: BTreeMap<Uuid, String> = BTreeMap::new();
            for (file, marker) in tx
                .fetch_all::<(Uuid, String)>(
                    &Query::select()
                        .columns(["file_id", "field_name"])
                        .from("file_references")
                        .cond_where(of_holder(entity_type, entity_id))
                        .and_where(Expr::col("field_name").is_in([NAMED, CITED, UNDECIDED]))
                        .to_owned(),
                )
                .await?
            {
                let stronger = before
                    .get(&file)
                    .is_none_or(|kept| strength(&marker) > strength(kept));
                if stronger {
                    before.insert(file, marker);
                }
            }
            let named: Vec<Uuid> = named.into_iter().collect();
            for (file, owner) in owners_in(tx, &named).await? {
                let marker = match before.get(&file).map(String::as_str) {
                    Some(marker) if marker != UNDECIDED => marker.to_owned(),
                    // Introduced by this save (or not decided yet): decided for its writer
                    // when its values could be read in full.
                    _ if !decides => UNDECIDED.to_owned(),
                    _ if may_attach(owner) => NAMED.to_owned(),
                    _ => CITED.to_owned(),
                };
                rows.insert((file, marker));
            }
        }
        record_in(tx, entity_type, entity_id, &rows, now).await
    }

    /// Add, removing nothing, what `entity_id` names in its values (`named`, recorded
    /// [`UNDECIDED`]: who introduced a name is not known here, so it is kept only until the
    /// next save that names it decides it; thirty-fourth review AA8) and what each of its
    /// revisions names (`revisions`), leaving out what is already recorded: for recording what
    /// was stored before these were recorded with each save. Rows of the earlier record of
    /// revisions (kept per entity, not per revision) are replaced by these.
    pub async fn keep_for_entity_in(
        &self,
        tx: &mut Tx,
        entity_type: &str,
        entity_id: Uuid,
        named: &BTreeSet<Uuid>,
        revisions: &BTreeMap<Uuid, BTreeSet<Uuid>>,
    ) -> Result<()> {
        let now = self.now();
        for (revision, files) in revisions {
            let rows = files
                .iter()
                .map(|file| (*file, REVISION.to_owned()))
                .collect();
            add_in(tx, REVISION_HOLDER, *revision, &rows, now).await?;
        }
        let recorded: BTreeSet<Uuid> = tx
            .fetch_all::<(Uuid,)>(
                &Query::select()
                    .column("file_id")
                    .from("file_references")
                    .cond_where(of_holder(entity_type, entity_id))
                    .and_where(Expr::col("field_name").ne(REVISION))
                    .to_owned(),
            )
            .await?
            .into_iter()
            .map(|(file,)| file)
            .collect();
        let wanted: Vec<Uuid> = named
            .iter()
            .copied()
            .filter(|file| !recorded.contains(file))
            .collect();
        if !wanted.is_empty() {
            let rows = wanted
                .into_iter()
                .map(|file| (file, UNDECIDED.to_owned()))
                .collect();
            add_in(tx, entity_type, entity_id, &rows, now).await?;
        }
        // The earlier record kept what left an entity for all its revisions at once; each
        // revision holds its own files now (recorded above, in this transaction).
        let legacy = Cond::all()
            .add(of_holder(entity_type, entity_id))
            .add(Expr::col("field_name").eq(REVISION));
        let previous: Vec<(Uuid,)> = tx
            .fetch_all(
                &Query::select()
                    .column("file_id")
                    .from("file_references")
                    .cond_where(legacy.clone())
                    .to_owned(),
            )
            .await?;
        if !previous.is_empty() {
            tx.execute(
                &Query::delete()
                    .from_table("file_references")
                    .cond_where(legacy)
                    .to_owned(),
            )
            .await?;
            release_in(tx, previous.into_iter().map(|(id,)| id).collect(), now).await?;
        }
        Ok(())
    }

    /// Remove, in `tx`, every reference of the entities `(entity_type, id)` and of their
    /// `revisions` (they are being deleted). Files that lost their last reference become
    /// temporary.
    pub async fn forget_entities_in(
        &self,
        tx: &mut Tx,
        entities: &[(&str, Uuid)],
        revisions: &[Uuid],
    ) -> Result<()> {
        let now = self.now();
        for (entity_type, id) in entities {
            record_in(tx, entity_type, *id, &BTreeSet::new(), now).await?;
        }
        for revision in revisions {
            record_in(tx, REVISION_HOLDER, *revision, &BTreeSet::new(), now).await?;
        }
        Ok(())
    }

    /// Record, in `tx`, that `holder` (a configuration document, a key/value entry, a
    /// redirect; see [`holder_type`]) names exactly `files` now ([`KEPT`]: in use). A held file
    /// is kept, never shown or served through the holder.
    pub async fn record_held_in(&self, tx: &mut Tx, holder: &str, files: &[Uuid]) -> Result<()> {
        self.hold_in(tx, holder, files, KEPT).await
    }

    /// [`record_held_in`](Self::record_held_in) for an unsaved working copy: its files are
    /// [`DRAFT`] (kept from collection only).
    pub async fn record_draft_in(&self, tx: &mut Tx, holder: &str, files: &[Uuid]) -> Result<()> {
        self.hold_in(tx, holder, files, DRAFT).await
    }

    async fn hold_in(&self, tx: &mut Tx, holder: &str, files: &[Uuid], marker: &str) -> Result<()> {
        let rows: BTreeSet<(Uuid, String)> = files
            .iter()
            .map(|file| (*file, marker.to_owned()))
            .collect();
        record_in(
            tx,
            &holder_type(holder),
            holder_id(holder),
            &rows,
            self.now(),
        )
        .await
    }

    /// Add, in `tx`, removing nothing, that `holder` names `files` (`marker`: [`KEPT`] or
    /// [`DRAFT`]): for a pass that reads stored values and is not their writer, which must
    /// never take away what a writer recorded (thirty-second review Y2).
    pub async fn keep_held_in(
        &self,
        tx: &mut Tx,
        holder: &str,
        files: &[Uuid],
        marker: &str,
    ) -> Result<()> {
        let rows: BTreeSet<(Uuid, String)> = files
            .iter()
            .map(|file| (*file, marker.to_owned()))
            .collect();
        add_in(
            tx,
            &holder_type(holder),
            holder_id(holder),
            &rows,
            self.now(),
        )
        .await
        .map(drop)
    }

    /// Forget what holders of `kind` (the part of their name before `:`) that no longer exist
    /// held: those whose id (`holder_id` of their name, or the holder's own id) is not
    /// selected by `live`, checked by the deleting statement itself. Files that lost their
    /// last reference become temporary. How many references were removed.
    pub async fn forget_orphans(&self, kind: &str, live: SelectStatement) -> Result<u64> {
        let holder_type = holder_type(&format!("{kind}:"));
        let orphaned = || {
            Cond::all()
                .add(Expr::col("entity_type").eq(holder_type.as_str()))
                .add(Expr::col("entity_id").not_in_subquery(live.clone()))
        };
        let mut tx = self.db.begin_write().await?;
        let previous: Vec<(Uuid,)> = tx
            .fetch_all(
                &Query::select()
                    .distinct()
                    .column("file_id")
                    .from("file_references")
                    .cond_where(orphaned())
                    .to_owned(),
            )
            .await?;
        let removed = tx
            .execute(
                &Query::delete()
                    .from_table("file_references")
                    .cond_where(orphaned())
                    .to_owned(),
            )
            .await?;
        release_in(
            &mut tx,
            previous.into_iter().map(|(id,)| id).collect(),
            self.now(),
        )
        .await?;
        tx.commit().await?;
        Ok(removed)
    }

    /// Claim the temporary files among `ids` for a save that is about to reference them:
    /// their grace period restarts now, so garbage collection (which re-checks it in the
    /// deleting statement) cannot delete them between the save's validation and the
    /// reference being recorded after it commits. Run it before checking that the files
    /// exist: a file collected just before the claim is then reported missing instead.
    pub async fn claim_for_save(&self, ids: &[Uuid]) -> Result<()> {
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        for chunk in in_chunks(&sorted) {
            self.db
                .execute(
                    &Query::update()
                        .table("files")
                        .value("updated_at", Expr::val(self.now()))
                        .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                        .and_where(Expr::col("status").eq(FileStatus::Temporary.as_str()))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    /// Where `file_id` is referenced.
    pub async fn references(&self, file_id: Uuid) -> Result<Vec<FileReference>> {
        Ok(to_references(
            self.db.fetch_all(&references_of(file_id)).await?,
        ))
    }

    /// Delete up to `batch` temporary, unreferenced files unchanged for `grace`, with their
    /// derivatives and stored bytes. Run it from a scheduled job until it returns fewer
    /// than `batch` files.
    pub async fn collect_garbage(
        &self,
        storages: &StorageRegistry,
        grace: Duration,
        batch: u64,
    ) -> Result<GcReport> {
        let cutoff = Timestamp::saturating(
            self.clock.now() - chrono::TimeDelta::from_std(grace).unwrap_or(chrono::TimeDelta::MAX),
        );
        let candidates: Vec<(Uuid,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .column("id")
                    .from("files")
                    .and_where(Expr::col("status").eq(FileStatus::Temporary.as_str()))
                    .and_where(Expr::col("updated_at").lt(cutoff))
                    .and_where(unused())
                    .limit(batch)
                    .to_owned(),
            )
            .await?;
        let mut report = GcReport::default();
        for (id,) in candidates {
            if let Some(deleted) = self
                .delete_where(
                    id,
                    Guard::Garbage { before: cutoff },
                    RemovalCause::Collect,
                    storages,
                )
                .await?
            {
                report.files += 1;
                report.bytes += deleted.bytes;
                report.pending_objects += deleted.pending;
            }
        }
        Ok(report)
    }

    /// The derivative of `file_id` for a rendition rendering, if generated.
    pub async fn derivative(
        &self,
        file_id: Uuid,
        rendition: &Identifier,
        digest: &str,
    ) -> Result<Option<DerivativeRecord>> {
        let row: Option<(String, String, String, i64, Timestamp)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["backend", "storage_key", "mime", "size", "created_at"])
                    .from("file_derivatives")
                    .and_where(Expr::col("file_id").eq(file_id))
                    .and_where(Expr::col("rendition").eq(rendition.as_str()))
                    .and_where(Expr::col("digest").eq(digest))
                    .to_owned(),
            )
            .await?;
        row.map(|(backend, key, mime, size, created_at)| {
            Ok(DerivativeRecord {
                backend,
                storage_key: StorageKey::parse(&key)?,
                mime,
                size: unsigned(size),
                created_at,
            })
        })
        .transpose()
    }

    /// Before a rendition's object is written: take `hold` on it in a transaction that locks
    /// its file's row ([`Hold`]). `NotFound` if the file is gone (nothing may be written then).
    pub(crate) async fn hold_write(&self, hold: &Hold) -> Result<()> {
        // Two instances holding the same rendition at once may deadlock here (MySQL's gap
        // locks): the loser runs again.
        self.db
            .retry_transient(|| async {
                let now = self.now();
                let mut tx = self.db.begin_write().await?;
                if Self::lock_file_in(&mut tx, hold.file_id).await?.is_none() {
                    return Err(Error::not_found("file"));
                }
                hold.take_in(&mut tx, now, lease_end(now)).await?;
                tx.commit().await
            })
            .await
    }

    /// Lock file `id`'s row in `tx` (its owner, if it exists).
    async fn lock_file_in(tx: &mut Tx, id: Uuid) -> Result<Option<(Uuid,)>> {
        tx.fetch_optional(
            &Query::select()
                .column("id")
                .from("files")
                .and_where(Expr::col("id").eq(id))
                .lock_exclusive()
                .to_owned(),
        )
        .await
    }

    /// Run `write` (the writing of `hold`'s object), renewing the hold every quarter of
    /// [`HOLD_LEASE`] while it runs, so a slow write keeps it.
    pub(crate) async fn held<T>(
        &self,
        hold: &Hold,
        write: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        let every = HOLD_LEASE / 4;
        let mut renew = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        tokio::pin!(write);
        loop {
            tokio::select! {
                written = &mut write => return written,
                _ = renew.tick() => {
                    let now = self.now();
                    let until = lease_end(now);
                    let renewed = self
                        .db
                        .execute(
                            &Query::update()
                                .table("file_removals")
                                .value("held_until", Expr::val(until))
                                .cond_where(hold.of_object())
                                .and_where(Expr::col("holder").eq(hold.token))
                                .to_owned(),
                        )
                        .await;
                    if let Err(error) = renewed {
                        tracing::warn!(file = %hold.file_id, %error, "a held write's lease could not be renewed");
                    }
                }
            }
        }
    }

    /// After `hold`'s object was written: in one transaction that locks the file's row and
    /// the record, confirm it — only while the file exists and the hold is still the
    /// writer's — recording `rendition` (rendition, digest, record) if it is one, and lifting the
    /// hold. Otherwise nothing is recorded, and the writer must give the object up
    /// ([`give_up_write`](Self::give_up_write)).
    pub(crate) async fn confirm_write(
        &self,
        hold: &Hold,
        rendition: Option<(&Identifier, &str, &DerivativeRecord)>,
    ) -> Result<Written> {
        self.db
            .retry_transient(|| async {
                let mut tx = self.db.begin_write().await?;
                if Self::lock_file_in(&mut tx, hold.file_id).await?.is_none() {
                    return Ok(Written::FileGone);
                }
                let holder: Option<(Option<Uuid>,)> = tx
                    .fetch_optional(
                        &Query::select()
                            .column("holder")
                            .from("file_removals")
                            .cond_where(hold.of_object())
                            .lock_exclusive()
                            .to_owned(),
                    )
                    .await?;
                if holder != Some((Some(hold.token),)) {
                    return Ok(Written::HoldLost);
                }
                if let Some((name, digest, derivative)) = rendition {
                    tx.execute(
                        &Query::insert()
                            .into_table("file_derivatives")
                            .columns([
                                "file_id",
                                "rendition",
                                "digest",
                                "backend",
                                "storage_key",
                                "mime",
                                "size",
                                "created_at",
                            ])
                            .values([
                                hold.file_id.into(),
                                name.as_str().into(),
                                digest.into(),
                                derivative.backend.clone().into(),
                                derivative.storage_key.as_str().into(),
                                derivative.mime.clone().into(),
                                signed(derivative.size).into(),
                                derivative.created_at.into(),
                            ])
                            .map_err(Error::internal)?
                            .on_conflict(insert_ignore(&["file_id", "rendition", "digest"]))
                            .to_owned(),
                    )
                    .await?;
                }
                tx.execute(
                    &Query::delete()
                        .from_table("file_removals")
                        .cond_where(hold.of_object())
                        .and_where(Expr::col("holder").eq(hold.token))
                        .to_owned(),
                )
                .await?;
                tx.commit().await?;
                Ok(Written::Confirmed)
            })
            .await
    }

    /// Give up `hold`'s object — a write that failed, whose file was deleted meanwhile, or
    /// whose hold was taken — and remove it now: its record (whatever recorded it, written now
    /// if there is none) becomes a removal due now that no one holds, so a removal that ran
    /// before the bytes landed runs again. With `abandon`, the file's row goes too (an upload
    /// that did not complete), as an ordinary deletion, never an erasure (thirty-fourth review
    /// AA3). How many of the file's objects are still not confirmed gone (the removal job
    /// retries them).
    pub(crate) async fn give_up_write(
        &self,
        hold: &Hold,
        abandon: bool,
        storages: &StorageRegistry,
    ) -> Result<u64> {
        if abandon {
            self.delete_where(hold.file_id, Guard::None, RemovalCause::Delete, storages)
                .await?;
        }
        let now = self.now();
        let object = (hold.backend.clone(), hold.storage_key.clone());
        self.db
            .execute(&removal_records(
                hold.file_id,
                RemovalCause::Collect,
                &[&object],
                now,
                now,
                None,
                &[
                    "attempts",
                    "next_attempt_at",
                    "removed_at",
                    "holder",
                    "held_until",
                ],
            )?)
            .await?;
        self.remove_objects_of(hold.file_id, storages).await
    }
}
