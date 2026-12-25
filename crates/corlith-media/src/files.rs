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
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use corlith_cache::Clock;
use corlith_core::{Error, Identifier, Result, msg};
use corlith_db::sea_query::{Asterisk, Cond, Expr, ExprTrait, Func, Order, Query, SelectStatement};
use corlith_db::{Db, IN_LIST_MAX, Timestamp, Tx, in_chunks, insert_ignore, upsert};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::image::RasterFormat;
use crate::key::StorageKey;
use crate::storage::{Storage, StorageRegistry};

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
    /// Stored objects (`backend:key`) a file's row names that were found missing when looked at
    /// again after the claim of a deletion stopped while it ran had ended (thirty-eighth review
    /// AE7): the late deletion may have landed on an object written there afterwards. Each is
    /// reported here (and logged as an error) once. A rendition is rendered again on its next
    /// request; an original stays listed by [`FileStore::lost_originals`] until its file goes
    /// (thirty-ninth review AF8).
    pub lost: Vec<String>,
}

/// An original found missing after a deletion of its key stopped while it ran
/// ([`FileStore::lost_originals`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostObject {
    pub backend: String,
    pub storage_key: String,
    pub file_id: Uuid,
    /// When the look found it missing (the database's clock).
    pub lost_at: Timestamp,
}

/// The table of looks after stopped deletions (thirty-ninth review AF8).
const LOOKS: &str = "file_removal_looks";

/// What a look at a stored object found ([`FileStore::examine`]).
enum Looked {
    /// A writer holds it: look again later.
    Held,
    /// No file's row names it: nothing to lose.
    Unnamed,
    /// It is in the store.
    Present,
    /// A file's row names it and the store does not have it: an `original`, or a rendition.
    Missing { original: bool },
}

/// What is outstanding of the hold protocol ([`FileStore::outstanding`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outstanding {
    /// Records carrying a writer's hold (live, or lapsed and not yet taken).
    pub holds: u64,
    /// Records of stored objects not settled (to remove, or awaiting their last pass).
    pub removals: u64,
    /// Uploads whose bytes are not confirmed stored.
    pub storing: u64,
}

impl Outstanding {
    /// Nothing outstanding: an earlier release may be started.
    pub fn is_clear(&self) -> bool {
        self.holds == 0 && self.removals == 0 && self.storing == 0
    }
}

/// The first wait before a failed removal is tried again; it doubles with each failure.
pub const REMOVAL_RETRY_FIRST: Duration = Duration::from_secs(30);
/// The longest wait between two attempts at one removal.
pub const REMOVAL_RETRY_MOST: Duration = Duration::from_secs(6 * 3600);
/// How long a hold on a stored object lasts unless renewed ([`Hold`]): a writer renews it
/// every quarter of this while it writes; a writer that stopped leaves bytes the removal job
/// deletes after this (unless a file's row names them by then).
pub const HOLD_LEASE: Duration = Duration::from_secs(3600);
/// How long a hold on a rendition lasts unless renewed (thirty-sixth review AC4): renditions are
/// rendered again on demand, so a renderer that died blocks its rendition, on every instance,
/// only this long. Shorter than [`HOLD_LEASE`], which [`FINAL_PASS_AFTER`] is measured on.
pub const RENDITION_HOLD_LEASE: Duration = Duration::from_secs(300);
/// How long a removal's claim on an object lasts (thirty-fifth review AB1): no writer may hold
/// the object meanwhile. A deletion the job stops waiting for keeps its claim, renewed, until it
/// has ended (thirty-sixth review AC1), so a deletion still running is never overtaken by a
/// write.
pub const REMOVAL_CLAIM_LEASE: Duration = Duration::from_secs(300);
/// How long the removal job waits for one store deletion; one that takes longer counts as
/// failed and is retried — but keeps its claim until it has ended (thirty-sixth review AC1).
pub const REMOVAL_DELETE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a deletion the removal job stopped waiting for may run on (thirty-seventh review
/// AD12): then it is stopped, and its claim is left to run out rather than released.
pub const DETACHED_DELETION_LIMIT: Duration = Duration::from_secs(3600);
/// How many deletions the removal job stopped waiting for may run on at once, per store: one
/// more is stopped at once, its claim left to run out (thirty-seventh review AD12).
pub const MAX_DETACHED_DELETIONS: usize = 16;
/// How long after an object's removal its key is deleted once more, before its record is
/// settled (thirty-fifth review AB3): two leases, so no writer's lease on the key can still run
/// and bytes a stalled writer landed late are gone even if that writer then stopped. An erasure
/// is reported complete only after this last pass.
pub const FINAL_PASS_AFTER: Duration = Duration::from_secs(2 * HOLD_LEASE.as_secs());
/// How often a running write looks at the clock to renew its hold (every quarter of
/// [`HOLD_LEASE`] of the injected clock).
const RENEWAL_POLL: Duration = Duration::from_secs(1);

/// `at + by` on the database clock's timeline.
fn after(at: Timestamp, by: Duration) -> Timestamp {
    Timestamp::saturating(
        at.as_datetime() + chrono::TimeDelta::from_std(by).unwrap_or(chrono::TimeDelta::MAX),
    )
}

/// `at - by`.
fn before(at: Timestamp, by: Duration) -> Timestamp {
    Timestamp::saturating(
        at.as_datetime() - chrono::TimeDelta::from_std(by).unwrap_or(chrono::TimeDelta::MAX),
    )
}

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
    /// Nothing to do: settled, held, claimed, not due, or no longer recorded.
    Nothing,
    /// A file's row names the object: its record was dropped, the object kept.
    Kept,
    /// Claimed for removal under the claim's token: the record's attempts so far, whether this
    /// is the last pass (the object was removed once already), and when the claim ends.
    Claimed {
        attempts: i32,
        last_pass: bool,
        until: Timestamp,
    },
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
        "claimed_by",
        "claimed_until",
        "verified_at",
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
                Option::<Uuid>::None.into(),
                Option::<Timestamp>::None.into(),
                Option::<Timestamp>::None.into(),
            ])
            .map_err(Error::internal)?;
    }
    if !update.is_empty() {
        insert.on_conflict(upsert(&["backend", "storage_key"], update));
    }
    Ok(insert)
}

/// Record, in `tx`, that `objects` (backend, key) of file `file` are to be removed, from
/// `due` on, replacing the cause and due time of any earlier record of the same object — but
/// never its hold or a removal's claim (thirty-fourth review AA2; thirty-fifth review AB1): an
/// object still being written is removed only once its writer is done with it
/// ([`FileStore::give_up_write`]) or its lease is over.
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
                "verified_at",
            ],
        )?)
        .await?;
    }
    Ok(())
}

/// No writer's hold on the record is live at `now` (none, or its lease is over).
fn no_live_hold(now: Timestamp) -> Cond {
    Cond::any()
        .add(Expr::col("holder").is_null())
        .add(Expr::col("held_until").lte(now))
}

/// No removal's claim on the record is live at `now`.
fn no_live_claim(now: Timestamp) -> Cond {
    Cond::any()
        .add(Expr::col("claimed_by").is_null())
        .add(Expr::col("claimed_until").lte(now))
}

/// **Due** (the state machine in ARCHITECTURE "Holds"): not settled, its next attempt (a first
/// removal, a retry or the last pass) has come, and neither a writer's hold nor a removal's claim
/// is live — all on the database's clock (`now`).
fn removal_due(now: Timestamp) -> Cond {
    Cond::all()
        .add(Expr::col("verified_at").is_null())
        .add(Expr::col("next_attempt_at").lte(now))
        .add(no_live_hold(now))
        .add(no_live_claim(now))
}

/// **The one hold on a stored object** (thirty-fourth review AA1, AA2, AA7; thirty-fifth review
/// AB1; the state machine in ARCHITECTURE "Holds"): no object — an upload's original or a
/// rendition — is written without first holding its removal record under a fresh token, and no
/// recorded object is removed without first claiming it. A hold is taken only where no other
/// writer's hold and no removal's claim is live, in a transaction that sees the file's row (for
/// an original, the one that inserts it); a deletion meanwhile changes the record's cause and due
/// time but never its hold, so its removal waits for the holder. A writer confirms its write
/// ([`FileStore::confirm_write`]) only while its file exists and the hold is still its own, and
/// otherwise gives the object up for removal ([`FileStore::give_up_write`]). A writer renews its
/// lease while it writes ([`FileStore::held`]); once a lease is over, the removal job may claim
/// the object, and the writer, finding its hold gone, gives its object up.
#[derive(Debug, Clone)]
pub(crate) struct Hold {
    pub file_id: Uuid,
    pub backend: String,
    pub storage_key: String,
    token: Uuid,
    /// How long the hold lasts unless renewed: [`HOLD_LEASE`], or [`RENDITION_HOLD_LEASE`].
    lease: Duration,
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

/// Whether a hold was taken ([`FileStore::hold_write`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Take {
    Taken,
    /// Another writer's hold or a removal's claim on the object is live: wait for it.
    Busy,
}

impl Hold {
    /// A hold on an upload's original ([`HOLD_LEASE`]).
    pub(crate) fn new(file_id: Uuid, backend: &str, storage_key: &StorageKey) -> Self {
        Self {
            file_id,
            backend: backend.to_owned(),
            storage_key: storage_key.as_str().to_owned(),
            token: Uuid::now_v7(),
            lease: HOLD_LEASE,
        }
    }

    /// A hold on a rendition ([`RENDITION_HOLD_LEASE`]).
    pub(crate) fn rendition(file_id: Uuid, backend: &str, storage_key: &StorageKey) -> Self {
        Self {
            lease: RENDITION_HOLD_LEASE,
            ..Self::new(file_id, backend, storage_key)
        }
    }

    fn of_object(&self) -> Cond {
        Cond::all()
            .add(Expr::col("backend").eq(self.backend.as_str()))
            .add(Expr::col("storage_key").eq(self.storage_key.as_str()))
    }

    /// Hold the object in `tx` until `until` (`now` and `until` on the database's clock), from
    /// **no record**, **due** or **removed** only: never over another writer's live hold or a
    /// removal's live claim (thirty-fifth review AB1). The caller has seen the file's row in `tx`.
    async fn take_in(&self, tx: &mut Tx, now: Timestamp, until: Timestamp) -> Result<Take> {
        let object = (self.backend.clone(), self.storage_key.clone());
        let mut insert = removal_records(
            self.file_id,
            RemovalCause::Collect,
            &[&object],
            now,
            until,
            Some((self.token, until)),
            &[],
        )?;
        insert.on_conflict(insert_ignore(&["backend", "storage_key"]));
        tx.execute(&insert).await?;
        // The affected-row count of an ignored insert differs between backends: whose hold the
        // record carries says whether it was this one's.
        let holder: Option<(Option<Uuid>,)> = tx
            .fetch_optional(
                &Query::select()
                    .column("holder")
                    .from("file_removals")
                    .cond_where(self.of_object())
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?;
        if holder == Some((Some(self.token),)) {
            return Ok(Take::Taken);
        }
        let taken = tx
            .execute(
                &Query::update()
                    .table("file_removals")
                    .values([
                        ("file_id", Expr::val(self.file_id)),
                        ("cause", Expr::val(RemovalCause::Collect.as_str())),
                        ("attempts", Expr::val(0_i32)),
                        ("requested_at", Expr::val(now)),
                        ("next_attempt_at", Expr::val(until)),
                        ("removed_at", Expr::val(Option::<Timestamp>::None)),
                        ("verified_at", Expr::val(Option::<Timestamp>::None)),
                        ("holder", Expr::val(self.token)),
                        ("held_until", Expr::val(until)),
                        ("claimed_by", Expr::val(Option::<Uuid>::None)),
                        ("claimed_until", Expr::val(Option::<Timestamp>::None)),
                    ])
                    .cond_where(self.of_object())
                    .cond_where(no_live_hold(now))
                    .cond_where(no_live_claim(now))
                    .to_owned(),
            )
            .await?;
        Ok(if taken == 1 { Take::Taken } else { Take::Busy })
    }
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
    /// Only while nothing names it at all (an upload that did not complete: thirty-fifth review
    /// AB2).
    Abandoned,
}

/// **The one predicate of a usable file** (thirty-fifth review AB2): its bytes are stored. An
/// upload's row carries `storing_since` from its insert until its write is confirmed; until
/// then no reader lists, finds, deduplicates to, claims or records it as named.
fn usable() -> corlith_db::sea_query::SimpleExpr {
    Expr::col("storing_since").is_null()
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

/// How a save decides the names it records ([`FileStore::record_entity_in`]).
pub struct Decision<'a> {
    /// Whether the save's values could be read in full (no more candidates than
    /// [`crate::hooks::MAX_PINNING_CANDIDATES`]): only then does it decide a name.
    pub decides: bool,
    /// The account of the save's writer, recorded with a name it introduces undecided; the nil
    /// id when no account writes (such a name then stays undecided).
    pub introducer: Uuid,
    /// Whether an account may attach a file owned by the given owner: `None` asks for the save's
    /// writer, `Some(account)` for that account as it is now (the introducer of an undecided
    /// name, whose rights were read through the save's own transaction before anything was
    /// recorded: thirty-sixth review AC2). `None` when that account cannot be judged (it does not
    /// exist any more, or is blocked: its names then stay undecided).
    pub may_attach: &'a (dyn Fn(Option<Uuid>, Option<Uuid>) -> Option<bool> + Send + Sync),
}

impl std::fmt::Debug for Decision<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decision")
            .field("decides", &self.decides)
            .field("introducer", &self.introducer)
            .finish_non_exhaustive()
    }
}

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

/// What one holder is recorded to name: (file, marker or field) → who introduced the name (an
/// [`UNDECIDED`] name only: thirty-fifth review AB5; `None` for every other row).
pub(crate) type Rows = BTreeMap<(Uuid, String), Option<Uuid>>;

/// `rows` (file, marker or field), none of them undecided by someone.
fn plain_rows(rows: impl IntoIterator<Item = (Uuid, String)>) -> Rows {
    rows.into_iter().map(|row| (row, None)).collect()
}

/// How a recording locks a file's row (thirty-fifth review AB4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lock {
    /// The row must exist until the reference is added (a file already permanent).
    Shared,
    /// The recording may change the row's status (a temporary file it names, a file it
    /// releases).
    Exclusive,
}

/// Replace what `(holder_type, holder)` was recorded to name with `rows`, in `tx`. Files of
/// `rows` that exist become permanent; files that lost their last reference become temporary.
async fn record_in(
    tx: &mut Tx,
    holder_type: &str,
    holder: Uuid,
    rows: &Rows,
    now: Timestamp,
) -> Result<()> {
    write_rows(tx, &[HolderWrite::replace(holder_type, holder, rows)], now).await
}

/// Add `rows` for `holder` in `tx` (rows already there stay); the files that exist become
/// permanent.
async fn add_in(
    tx: &mut Tx,
    holder_type: &str,
    holder: Uuid,
    rows: &Rows,
    now: Timestamp,
) -> Result<()> {
    write_rows(tx, &[HolderWrite::add(holder_type, holder, rows)], now).await
}

/// One holder's part of a recording ([`write_rows`]).
struct HolderWrite<'a> {
    holder_type: &'a str,
    holder: Uuid,
    rows: &'a Rows,
    /// Exactly `rows` (rows no longer wanted go), or `rows` added to what is there.
    replace: bool,
}

impl<'a> HolderWrite<'a> {
    fn replace(holder_type: &'a str, holder: Uuid, rows: &'a Rows) -> Self {
        Self {
            holder_type,
            holder,
            rows,
            replace: true,
        }
    }

    fn add(holder_type: &'a str, holder: Uuid, rows: &'a Rows) -> Self {
        Self {
            holder_type,
            holder,
            rows,
            replace: false,
        }
    }
}

/// One holder's changes, worked out before anything is locked.
struct Changes<'a> {
    write: &'a HolderWrite<'a>,
    added: Vec<(&'a (Uuid, String), &'a Option<Uuid>)>,
    gone: Vec<(Uuid, String)>,
}

/// **The one recording of what holders name** (thirty-third review Z5; thirty-fourth review
/// AA5; thirty-fifth review AB4), for every holder one write records (an entity and the
/// revision it wrote). Only what changes is written: rows no longer wanted go (with
/// `replace`), new rows are added, and rows already recorded are left as they are — so a long
/// text saved again unchanged locks and writes nothing for the files it already named. The rows
/// the write changes or depends on are locked first, **in one pass, in file id order, for every
/// holder at once**: a file newly named that is temporary (it becomes permanent) and a file
/// released (it may become temporary) exclusively, a file newly named that is already permanent
/// shared (it must exist until its reference is added). The lock reads the status again: a file
/// released to temporary between the unlocked read and the lock is then locked exclusively too
/// (a rare second lock, which can lose a deadlock to another write doing the same; retried
/// writes run again) and made permanent.
async fn write_rows(tx: &mut Tx, writes: &[HolderWrite<'_>], now: Timestamp) -> Result<()> {
    #[cfg(feature = "testing")]
    for write in writes {
        testing::recording(write.holder_type);
    }
    let mut changes = Vec::with_capacity(writes.len());
    for write in writes {
        let previous: Rows = tx
            .fetch_all::<(Uuid, String, Option<Uuid>)>(
                &Query::select()
                    .columns(["file_id", "field_name", "introduced_by"])
                    .from("file_references")
                    .cond_where(of_holder(write.holder_type, write.holder))
                    .to_owned(),
            )
            .await?
            .into_iter()
            .map(|(file, marker, by)| ((file, marker), by))
            .collect();
        let added = write
            .rows
            .iter()
            .filter(|(row, by)| previous.get(*row) != Some(*by))
            .collect();
        let gone = if write.replace {
            previous
                .into_iter()
                .filter(|(row, by)| write.rows.get(row) != Some(by))
                .map(|(row, _)| row)
                .collect()
        } else {
            Vec::new()
        };
        changes.push(Changes { write, added, gone });
    }
    let named: BTreeSet<Uuid> = writes
        .iter()
        .flat_map(|write| write.rows.keys().map(|(file, _)| *file))
        .collect();
    let released: BTreeSet<Uuid> = changes
        .iter()
        .flat_map(|change| change.gone.iter().map(|(file, _)| *file))
        .filter(|file| !named.contains(file))
        .collect();
    let newly: Vec<Uuid> = changes
        .iter()
        .flat_map(|change| change.added.iter().map(|((file, _), _)| *file))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let read_temporary = temporary_among(tx, &newly).await?;
    let mut locks: BTreeMap<Uuid, Lock> = newly
        .iter()
        .map(|file| {
            let lock = if read_temporary.contains(file) {
                Lock::Exclusive
            } else {
                Lock::Shared
            };
            (*file, lock)
        })
        .collect();
    locks.extend(released.iter().map(|file| (*file, Lock::Exclusive)));
    let locked = lock_files_in(tx, &locks).await?;
    // Released between the read and the lock: locked exclusively now, to be made permanent.
    let turned: BTreeMap<Uuid, Lock> = locked
        .iter()
        .filter(|(file, status)| {
            **status == FileStatus::Temporary && locks.get(*file) == Some(&Lock::Shared)
        })
        .map(|(file, _)| (*file, Lock::Exclusive))
        .collect();
    if !turned.is_empty() {
        lock_files_in(tx, &turned).await?;
    }
    #[cfg(feature = "testing")]
    testing::after_files_locked().await;
    for change in &changes {
        let write = change.write;
        // Pairs bind two values each.
        for chunk in change.gone.chunks(IN_LIST_MAX / 2) {
            let mut pairs = Cond::any();
            for (file, marker) in chunk {
                pairs = pairs.add(
                    Cond::all()
                        .add(Expr::col("file_id").eq(*file))
                        .add(Expr::col("field_name").eq(marker.as_str())),
                );
            }
            tx.execute(
                &Query::delete()
                    .from_table("file_references")
                    .cond_where(of_holder(write.holder_type, write.holder))
                    .cond_where(pairs)
                    .to_owned(),
            )
            .await?;
        }
        let inserted: Vec<&(&(Uuid, String), &Option<Uuid>)> = change
            .added
            .iter()
            .filter(|((file, _), _)| locked.contains_key(file))
            .collect();
        for chunk in in_chunks(&inserted) {
            let mut insert = Query::insert();
            insert.into_table("file_references").columns([
                "file_id",
                "entity_id",
                "entity_type",
                "field_name",
                "introduced_by",
            ]);
            for ((file, field), by) in chunk {
                insert
                    .values([
                        (*file).into(),
                        write.holder.into(),
                        write.holder_type.into(),
                        field.as_str().into(),
                        (**by).into(),
                    ])
                    .map_err(Error::internal)?;
            }
            insert.on_conflict(upsert(
                &["file_id", "entity_id", "field_name"],
                &["entity_type", "introduced_by"],
            ));
            tx.execute(&insert).await?;
        }
    }
    #[cfg(feature = "testing")]
    testing::after_references_added().await;
    // Only rows locked exclusively, read temporary, are made permanent.
    let promoted: Vec<Uuid> = newly
        .iter()
        .copied()
        .filter(|file| {
            locked.get(file) == Some(&FileStatus::Temporary)
                && (read_temporary.contains(file) || turned.contains_key(file))
        })
        .collect();
    for chunk in in_chunks(&promoted) {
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
    let released: Vec<Uuid> = released
        .into_iter()
        .filter(|file| locked.contains_key(file))
        .collect();
    make_temporary_in(tx, &released, now).await
}

/// The usable files among `files` read as temporary, unlocked.
async fn temporary_among(tx: &mut Tx, files: &[Uuid]) -> Result<BTreeSet<Uuid>> {
    let mut temporary = BTreeSet::new();
    for chunk in in_chunks(files) {
        let rows: Vec<(Uuid,)> = tx
            .fetch_all(
                &Query::select()
                    .column("id")
                    .from("files")
                    .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                    .and_where(Expr::col("status").eq(FileStatus::Temporary.as_str()))
                    .and_where(usable())
                    .to_owned(),
            )
            .await?;
        temporary.extend(rows.into_iter().map(|(id,)| id));
    }
    Ok(temporary)
}

/// Make `files` (locked) that nothing names temporary, in `tx`.
async fn make_temporary_in(tx: &mut Tx, files: &[Uuid], now: Timestamp) -> Result<()> {
    for chunk in in_chunks(files) {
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

/// Lock the rows of `files` in `tx`, each as asked, in one pass in id order (one global order,
/// whatever the modes: thirty-fifth review AB4): the usable ones that exist, with their status
/// as read under the lock.
async fn lock_files_in(
    tx: &mut Tx,
    files: &BTreeMap<Uuid, Lock>,
) -> Result<BTreeMap<Uuid, FileStatus>> {
    let ordered: Vec<(Uuid, Lock)> = files.iter().map(|(id, lock)| (*id, *lock)).collect();
    let mut existing = BTreeMap::new();
    let mut start = 0;
    while let Some((_, lock)) = ordered.get(start) {
        let run = ordered[start..]
            .iter()
            .take(IN_LIST_MAX)
            .take_while(|(_, next)| next == lock)
            .count();
        let ids = ordered[start..start + run].iter().map(|(id, _)| *id);
        let mut select = Query::select();
        select
            .columns(["id", "status"])
            .from("files")
            .and_where(Expr::col("id").is_in(ids))
            .and_where(usable())
            .order_by("id", Order::Asc);
        match lock {
            Lock::Shared => select.lock_shared(),
            Lock::Exclusive => select.lock_exclusive(),
        };
        for (id, status) in tx.fetch_all::<(Uuid, String)>(&select).await? {
            existing.insert(id, FileStatus::parse(&status)?);
        }
        start += run;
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

    static RECORDINGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    /// How many recordings of what a holder other than a revision names have run in this
    /// process: one per write transaction of an entity save, so a save run again after a lock
    /// conflict counts twice (thirty-fifth review: a lock test that the retry cannot rescue).
    pub fn recordings() -> u64 {
        RECORDINGS.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn recording(holder_type: &str) {
        if holder_type != super::REVISION_HOLDER {
            RECORDINGS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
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
    /// Microseconds added to the database's clock: zero but in tests
    /// ([`advance_database_clock`](Self::advance_database_clock)).
    skew: Arc<AtomicI64>,
    /// Whether running writes renew their holds: always but in tests
    /// ([`stall_writers`](Self::stall_writers)).
    renewing: Arc<std::sync::atomic::AtomicBool>,
    /// How long the removal job waits for one store deletion, in milliseconds:
    /// [`REMOVAL_DELETE_TIMEOUT`] but in tests ([`wait_for_deletions`](Self::wait_for_deletions)).
    delete_timeout_ms: Arc<std::sync::atomic::AtomicU64>,
    /// The deletions the removal job stopped waiting for, which run on under a renewed claim.
    detached: Arc<Detached>,
}

/// The deletions the removal job stopped waiting for (thirty-seventh review AD12), and their
/// bounds: the real ones but in tests.
#[derive(Debug)]
struct Detached {
    running: AtomicUsize,
    /// The claim's lease, in milliseconds: [`REMOVAL_CLAIM_LEASE`].
    lease_ms: AtomicU64,
    /// How long one may run on, in milliseconds: [`DETACHED_DELETION_LIMIT`].
    limit_ms: AtomicU64,
    /// How many may run at once: [`MAX_DETACHED_DELETIONS`].
    cap: AtomicUsize,
    /// Renewals of their claims fail, as if the database did not answer (tests only).
    failing: AtomicBool,
    /// Renewals of their claims never return, as if the database took the statement and never
    /// answered (tests only).
    hanging: AtomicBool,
    /// How many of the next writes of a look fail, as if the database did not answer (tests
    /// only).
    failing_looks: AtomicUsize,
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

impl Default for Detached {
    fn default() -> Self {
        Self {
            running: AtomicUsize::new(0),
            lease_ms: AtomicU64::new(millis(REMOVAL_CLAIM_LEASE)),
            limit_ms: AtomicU64::new(millis(DETACHED_DELETION_LIMIT)),
            cap: AtomicUsize::new(MAX_DETACHED_DELETIONS),
            failing: AtomicBool::new(false),
            hanging: AtomicBool::new(false),
            failing_looks: AtomicUsize::new(0),
        }
    }
}

impl Detached {
    fn lease(&self) -> Duration {
        Duration::from_millis(self.lease_ms.load(Ordering::SeqCst))
    }

    fn limit(&self) -> Duration {
        Duration::from_millis(self.limit_ms.load(Ordering::SeqCst))
    }

    /// Count one more running, unless as many as allowed already run.
    fn admit(&self) -> bool {
        let cap = self.cap.load(Ordering::SeqCst);
        self.running
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |running| {
                (running < cap).then_some(running + 1)
            })
            .is_ok()
    }
}

/// One detached deletion, counted while it runs.
struct Running(Arc<Detached>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::SeqCst);
    }
}

impl FileStore {
    /// A store on `db`, whose schema ([`SCHEMA`](crate::SCHEMA)) must be applied.
    pub fn new(db: Db, clock: Arc<dyn Clock>) -> Self {
        Self {
            db,
            clock,
            skew: Arc::new(AtomicI64::new(0)),
            renewing: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            delete_timeout_ms: Arc::new(std::sync::atomic::AtomicU64::new(
                u64::try_from(REMOVAL_DELETE_TIMEOUT.as_millis()).unwrap_or(u64::MAX),
            )),
            detached: Arc::new(Detached::default()),
        }
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub(crate) fn now(&self) -> Timestamp {
        Timestamp::saturating(self.clock.now())
    }

    /// **The one clock of holds, claims and removals** (thirty-fifth review AB7): the database's,
    /// read in `tx`, never an instance's own, so an instance whose clock is off neither takes a
    /// live hold nor keeps a lapsed one.
    async fn database_now_in(&self, tx: &mut Tx) -> Result<Timestamp> {
        let (now,): (Timestamp,) = tx
            .fetch_one(&corlith_db::database_clock(tx.dialect())?)
            .await?;
        Ok(self.skewed(now))
    }

    /// [`database_now_in`](Self::database_now_in) outside a transaction.
    async fn database_now(&self) -> Result<Timestamp> {
        let (now,): (Timestamp,) = self
            .db
            .fetch_one(&corlith_db::database_clock(self.db.dialect())?)
            .await?;
        Ok(self.skewed(now))
    }

    fn skewed(&self, now: Timestamp) -> Timestamp {
        match self.skew.load(Ordering::SeqCst) {
            0 => now,
            micros => {
                Timestamp::saturating(now.as_datetime() + chrono::TimeDelta::microseconds(micros))
            }
        }
    }

    /// Stop (or let go on) the renewals of this store's running writes, as if their process were
    /// paused: a test of a writer that stalls past its lease (`testing` feature only).
    #[cfg(feature = "testing")]
    pub fn stall_writers(&self, stalled: bool) {
        self.renewing.store(!stalled, Ordering::SeqCst);
    }

    /// Move the clock holds and removals are measured on forward by `by`, for this store and its
    /// clones: the database's clock cannot be moved by a test (`testing` feature only).
    #[cfg(feature = "testing")]
    pub fn advance_database_clock(&self, by: Duration) {
        let micros = i64::try_from(by.as_micros()).unwrap_or(i64::MAX);
        self.skew.fetch_add(micros, Ordering::SeqCst);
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
                            .and_where(usable())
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
            .and_where(usable())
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
                    .and_where(usable())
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
    /// (thirty-fourth review AA1). The row is not usable until the write is confirmed
    /// ([`confirm_write`](Self::confirm_write); thirty-fifth review AB2).
    pub(crate) async fn insert(
        &self,
        record: &FileRecord,
        hold: &Hold,
        quotas: &Quotas,
    ) -> Result<()> {
        let mut tx = self.db.begin_write().await?;
        let now = self.database_now_in(&mut tx).await?;
        // A fresh id names a fresh key: nothing else can hold it.
        if hold.take_in(&mut tx, now, after(now, hold.lease)).await? == Take::Busy {
            return Err(Error::conflict("the new file's storage key is held"));
        }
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
                .columns(COLUMNS.into_iter().chain(["storing_since"]))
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
                    record.created_at.into(),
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
        self.page((owner, None), offset, limit).await
    }

    /// `owner`'s files newest first: all of them, or those of `visibility` only.
    pub async fn owned(
        &self,
        owner: Uuid,
        visibility: Option<Visibility>,
        offset: u64,
        limit: u64,
    ) -> Result<FilePage> {
        self.page((Some(owner), visibility), offset, limit).await
    }

    async fn page(
        &self,
        (owner, visibility): (Option<Uuid>, Option<Visibility>),
        offset: u64,
        limit: u64,
    ) -> Result<FilePage> {
        let mut select = Query::select();
        select
            .columns(COLUMNS)
            .from("files")
            .order_by("created_at", Order::Desc)
            .and_where(usable())
            .order_by("id", Order::Desc)
            .limit(limit)
            .offset(offset);
        let mut count = Query::select();
        count
            .expr(Func::count(Expr::col(Asterisk)))
            .from("files")
            .and_where(usable());
        if let Some(owner) = owner {
            select.and_where(Expr::col("owner_id").eq(owner));
            count.and_where(Expr::col("owner_id").eq(owner));
        }
        if let Some(visibility) = visibility {
            select.and_where(Expr::col("visibility").eq(visibility.as_str()));
            count.and_where(Expr::col("visibility").eq(visibility.as_str()));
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

    /// Up to `limit` public raster pictures whose id comes after `after`, by id.
    pub async fn public_pictures(
        &self,
        after: Option<Uuid>,
        limit: u64,
    ) -> Result<Vec<FileRecord>> {
        let mut select = Query::select();
        select
            .columns(COLUMNS)
            .from("files")
            .and_where(usable())
            .and_where(Expr::col("visibility").eq(Visibility::Public.as_str()))
            .and_where(Expr::col("mime").is_in(RasterFormat::ALL.map(RasterFormat::mime)))
            .order_by("id", Order::Asc)
            .limit(limit);
        if let Some(after) = after {
            select.and_where(Expr::col("id").gt(after));
        }
        let rows: Vec<FileRow> = self.db.fetch_all(&select).await?;
        rows.into_iter().map(FileRecord::try_from).collect()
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

    /// How many files only `entities` and their `revisions` name: those that lose their last
    /// reference, and are removed after a while, when all of these are deleted
    /// ([`forget_entities_in`](Self::forget_entities_in)).
    pub async fn named_only_by(&self, entities: &[Uuid], revisions: &[Uuid]) -> Result<u64> {
        let revision = Expr::col("entity_type").eq(REVISION_HOLDER);
        let mut held: BTreeMap<Uuid, i64> = BTreeMap::new();
        for (holders, of_revisions) in [(entities, false), (revisions, true)] {
            for chunk in in_chunks(holders) {
                let which = if of_revisions {
                    revision.clone()
                } else {
                    revision.clone().not()
                };
                let rows: Vec<(Uuid, i64)> = self
                    .db
                    .fetch_all(
                        &Query::select()
                            .column("file_id")
                            .expr(Func::count(Expr::col(Asterisk)))
                            .from("file_references")
                            .and_where(which)
                            .and_where(Expr::col("entity_id").is_in(chunk.iter().copied()))
                            .group_by_col("file_id")
                            .to_owned(),
                    )
                    .await?;
                for (file, count) in rows {
                    *held.entry(file).or_default() += count;
                }
            }
        }
        let files: Vec<Uuid> = held.keys().copied().collect();
        let mut alone = 0;
        for chunk in in_chunks(&files) {
            let rows: Vec<(Uuid, i64)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .column("file_id")
                        .expr(Func::count(Expr::col(Asterisk)))
                        .from("file_references")
                        .and_where(Expr::col("file_id").is_in(chunk.iter().copied()))
                        .group_by_col("file_id")
                        .to_owned(),
                )
                .await?;
            // Every reference there is comes from what is deleted.
            alone += rows
                .into_iter()
                .filter(|(file, count)| held.get(file) == Some(count))
                .count() as u64;
        }
        Ok(alone)
    }

    /// Which of `ids` nothing uses live, and only [`RECENT_CLAIM`] still keeps from
    /// [`delete_unused`](Self::delete_unused): a save claimed or released them within it.
    pub async fn just_released(&self, ids: &[Uuid]) -> Result<BTreeSet<Uuid>> {
        let since = Timestamp::saturating(
            self.clock.now()
                - chrono::TimeDelta::from_std(RECENT_CLAIM).unwrap_or(chrono::TimeDelta::MAX),
        );
        let mut found = BTreeSet::new();
        for chunk in in_chunks(ids) {
            let rows: Vec<(Uuid,)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .column("id")
                        .from("files")
                        .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                        .and_where(not_in_live_use())
                        .and_where(Expr::col("updated_at").gte(since))
                        .and_where(Expr::col("updated_at").not_equals("created_at"))
                        .to_owned(),
                )
                .await?;
            found.extend(rows.into_iter().map(|(id,)| id));
        }
        Ok(found)
    }

    /// Which of `ids` a field of an entity of `entity_type` shows ([`FileReference::shows`]).
    pub async fn shown_by(&self, ids: &[Uuid], entity_type: &str) -> Result<BTreeSet<Uuid>> {
        let mut shown = BTreeSet::new();
        for chunk in in_chunks(ids) {
            let rows: Vec<(Uuid, Uuid, String, String)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .columns(["file_id", "entity_id", "entity_type", "field_name"])
                        .from("file_references")
                        .and_where(Expr::col("file_id").is_in(chunk.iter().copied()))
                        .and_where(Expr::col("entity_type").eq(entity_type))
                        .to_owned(),
                )
                .await?;
            for (file, entity_id, entity_type, field_name) in rows {
                let reference = FileReference {
                    entity_id,
                    entity_type,
                    field_name,
                };
                if reference.shows() {
                    shown.insert(file);
                }
            }
        }
        Ok(shown)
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
            Guard::Abandoned => {
                delete.and_where(unused());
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
        let now = self.database_now_in(&mut tx).await?;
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
                    .cond_where(removal_due(self.database_now().await?))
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
                    .cond_where(removal_due(self.database_now().await?))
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
        report.lost = self.look_again(storages, batch).await?;
        Ok(report)
    }

    /// One attempt at removing one recorded object, under a claim of its own (thirty-fourth
    /// review AA7; thirty-fifth review AB1, AB3): `Some(true)` once it is confirmed gone (or a
    /// file's row turned out to name it, which keeps it), `Some(false)` if the store failed or
    /// did not answer within [`REMOVAL_DELETE_TIMEOUT`], `None` if it is not due or someone else
    /// holds or claims it. A first removal leaves the record **removed**, its last pass due
    /// [`FINAL_PASS_AFTER`] later; the last pass settles it.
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
            lease: HOLD_LEASE,
        };
        // Before the claim is taken: its lease is counted from here, never from later.
        let claimed_at = tokio::time::Instant::now();
        let (attempts, last_pass, until) = match self
            .db
            .retry_transient(|| self.claim_removal(&hold))
            .await?
        {
            Claim::Nothing => return Ok(None),
            Claim::Kept => return Ok(Some(true)),
            Claim::Claimed {
                attempts,
                last_pass,
                until,
            } => (attempts, last_pass, until),
        };
        // A deletion that does not answer in time is not stopped by no longer waiting for it: a
        // local unlink runs on the blocking pool and a request already sent may still be carried
        // out (thirty-sixth review AC1). It runs as a task of its own, and its claim stays —
        // renewed while it runs, within bounds — so no writer takes the key until it has ended.
        let mut timed_out = false;
        let removed = match (
            storages.get(&row.backend),
            StorageKey::parse(&row.storage_key),
        ) {
            (Ok(storage), Ok(key)) => {
                let storage = Arc::clone(storage);
                let mut deletion = tokio::spawn(async move { storage.delete(&key).await });
                match tokio::time::timeout(self.delete_timeout(), &mut deletion).await {
                    Ok(joined) => joined.unwrap_or_else(|error| Err(Error::internal(error))),
                    Err(_) => {
                        timed_out = true;
                        // The look at its key is recorded before it is left to run on, so it
                        // survives whatever happens to this process (thirty-ninth review AF8).
                        // A deletion whose look could not be recorded is not left to run on
                        // (forty-first review AH8): it is stopped at once — its claim left to
                        // run out — and its look is written as soon as the database answers.
                        match self.expect_look(&hold).await {
                            Ok(()) => self.claim_while(&hold, claimed_at, deletion),
                            Err(error) => {
                                deletion.abort();
                                tracing::error!(file = %row.file_id, %error, "the look after a deletion could not be recorded: the deletion was stopped, its claim runs out, and its look is written once the database answers");
                                self.look_after_stop(&hold, claimed_at + self.detached.lease());
                            }
                        }
                        Err(Error::storage(
                            "the store did not confirm the deletion in time",
                        ))
                    }
                }
            }
            (Err(error), _) | (_, Err(error)) => Err(error),
        };
        let now = self.database_now().await?;
        // Every release is only while the claim is still this removal's (a claim that ran out
        // may have been taken over meanwhile).
        let release = || {
            let mut release = Query::update();
            release
                .table("file_removals")
                .values([
                    ("claimed_by", Expr::val(Option::<Uuid>::None)),
                    ("claimed_until", Expr::val(Option::<Timestamp>::None)),
                ])
                .cond_where(hold.of_object())
                .and_where(Expr::col("claimed_by").eq(hold.token));
            release
        };
        match removed {
            Ok(()) => {
                // Unless a writer gave the object up while it was claimed (its bytes may have
                // landed after the deletion: it marked the record `next_attempt_at` =
                // `claimed_until`), the object is gone.
                let mut gone = release();
                gone.and_where(Expr::col("next_attempt_at").lt(until))
                    .value("attempts", Expr::val(0_i32));
                if last_pass {
                    gone.value("verified_at", Expr::val(now));
                } else {
                    gone.values([
                        ("removed_at", Expr::val(now)),
                        ("next_attempt_at", Expr::val(after(now, FINAL_PASS_AFTER))),
                    ]);
                }
                if self.db.execute(&gone).await? == 0 {
                    self.db
                        .execute(release().value("next_attempt_at", Expr::val(now)))
                        .await?;
                }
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
                let retry = after(now, wait);
                let (mut failed, retry) = if timed_out {
                    // The claim is kept, and the retry waits for it: the deletion may still be
                    // running.
                    let mut kept = Query::update();
                    kept.table("file_removals")
                        .cond_where(hold.of_object())
                        .and_where(Expr::col("claimed_by").eq(hold.token));
                    (kept, Ord::max(retry, until))
                } else {
                    (release(), retry)
                };
                failed.values([
                    ("attempts", Expr::val(attempts)),
                    ("next_attempt_at", Expr::val(retry)),
                ]);
                self.db.execute(&failed).await?;
                Ok(Some(false))
            }
        }
    }

    /// Keep `hold`'s claim while `deletion` — one the removal job stopped waiting for — still
    /// runs (thirty-sixth review AC1): renewed every quarter of the lease, and released once the
    /// deletion has ended, so no writer takes the key while it may still delete it. Bounded
    /// (thirty-seventh review AD12; thirty-eighth review AE7): the deletion is stopped — and its
    /// claim left to run out, not released — when a renewal finds the claim no longer its own,
    /// when no renewal has succeeded by the time a quarter of the lease is left (a renewal that
    /// has not answered by then counts as failed: every await here has a deadline), after
    /// [`DETACHED_DELETION_LIMIT`], and at once when [`MAX_DETACHED_DELETIONS`] already run.
    ///
    /// Stopping the task stops what this process does with it; it does not recall what already
    /// left it: a request a remote store has received may still be carried out, and a local
    /// unlink on the blocking pool completes. That is why a stopped deletion's claim is left to
    /// run out (a lease after its last renewal: at least a quarter of the lease after the stop)
    /// rather than released. A deletion that lands later still could remove an object written
    /// under a new hold on the same key after the claim ended; nothing but time bounds that, so
    /// the key is looked at again after the claim's end, repeatedly until a limit, by the removal
    /// job ([`look_again`](Self::look_again)), from a record in the database — written before the
    /// deletion was left to run on, brought forward when it is stopped — so a restart of this
    /// process loses neither the look nor what it finds (thirty-ninth review AF8). A landing after
    /// the limit is not caught. If the process itself stops, nobody renews the claim, it runs out
    /// the same way, and the look recorded first is taken when it is due.
    fn claim_while(
        &self,
        hold: &Hold,
        claimed_at: tokio::time::Instant,
        mut deletion: tokio::task::JoinHandle<Result<()>>,
    ) {
        let lease = self.detached.lease();
        if !self.detached.admit() {
            deletion.abort();
            tracing::error!(
                file = %hold.file_id,
                "too many deletions run on after their wait: this one was stopped, and its claim runs out"
            );
            self.look_after_stop(hold, claimed_at + lease);
            return;
        }
        let running = Running(Arc::clone(&self.detached));
        let (files, hold) = (self.clone(), hold.clone());
        tokio::spawn(async move {
            let _running = running;
            let ends_at = tokio::time::Instant::now() + files.detached.limit();
            let mut renewed_at = claimed_at;
            let mine = || {
                let mut mine = Query::update();
                mine.table("file_removals")
                    .cond_where(hold.of_object())
                    .and_where(Expr::col("claimed_by").eq(hold.token));
                mine
            };
            loop {
                // Stop with a quarter of the lease to spare after the last renewal.
                let lapses_at = renewed_at + (lease - lease / 4);
                let next = (tokio::time::Instant::now() + lease / 4)
                    .min(lapses_at)
                    .min(ends_at);
                tokio::select! {
                    ended = &mut deletion => {
                        if let Ok(Err(error)) | Err(error) = ended.map_err(Error::internal) {
                            tracing::warn!(file = %hold.file_id, %error, "a deletion that timed out failed");
                        }
                        let released = mine()
                            .values([
                                ("claimed_by", Expr::val(Option::<Uuid>::None)),
                                ("claimed_until", Expr::val(Option::<Timestamp>::None)),
                            ])
                            .to_owned();
                        // The deletion has ended of itself: nothing of it can land later, so its
                        // key need not be looked at again.
                        if let Ok(Err(error)) =
                            tokio::time::timeout(lease / 4, files.forget_look(&hold)).await
                        {
                            tracing::warn!(file = %hold.file_id, %error, "a look no longer needed could not be taken back; it finds nothing missing");
                        }
                        // A release that fails or does not answer only leaves the claim to run
                        // out.
                        let release = files.db.execute(&released);
                        match tokio::time::timeout(lease / 4, release).await {
                            Ok(Ok(_)) => {}
                            Ok(Err(error)) => {
                                tracing::warn!(file = %hold.file_id, %error, "a removal's claim could not be released; it runs out");
                            }
                            Err(_) => {
                                tracing::warn!(file = %hold.file_id, "a removal's claim release did not answer; the claim runs out");
                            }
                        }
                        return;
                    }
                    () = tokio::time::sleep_until(next) => {
                        let at = tokio::time::Instant::now();
                        let stop = if at >= ends_at {
                            Some("it ran past its limit")
                        } else if at >= lapses_at {
                            Some("its claim could not be renewed")
                        } else {
                            // A renewal that has not answered when the claim would have only a
                            // quarter of its lease left is a renewal that failed.
                            let renewal = files.renew_claim(mine(), lease);
                            match tokio::time::timeout_at(lapses_at, renewal).await {
                                Ok(Ok(true)) => {
                                    renewed_at = at;
                                    None
                                }
                                Ok(Ok(false)) => Some("its claim is no longer its own"),
                                Ok(Err(error)) => {
                                    tracing::warn!(file = %hold.file_id, %error, "a running deletion's claim could not be renewed");
                                    None
                                }
                                Err(_) => Some("its claim could not be renewed (the renewal did not answer)"),
                            }
                        };
                        if let Some(why) = stop {
                            deletion.abort();
                            tracing::error!(
                                file = %hold.file_id,
                                why,
                                "a deletion running on after its wait was stopped; its claim runs out"
                            );
                            files.look_after_stop(&hold, renewed_at + lease);
                            return;
                        }
                    }
                }
            }
        });
    }

    /// Record, before a deletion is left to run on, that its key must be looked at again
    /// (thirty-ninth review AF8): due once its claim has surely ended — a lease after the longest
    /// it may be renewed — and repeated until [`DETACHED_DELETION_LIMIT`] after that. In the
    /// database, so a look survives a restart of this process: what an operator does when the
    /// store hangs. A deletion that then ends of itself takes the look back
    /// ([`forget_look`](Self::forget_look)); one that is stopped brings it forward
    /// ([`look_after_stop`](Self::look_after_stop)).
    async fn expect_look(&self, hold: &Hold) -> Result<()> {
        let lease = self.detached.lease();
        let limit = self.detached.limit();
        let look_at = after(self.database_now().await?, limit + lease);
        self.set_look(hold, look_at, after(look_at, limit)).await
    }

    /// The look at `hold`'s key due at `look_at`, repeated until `look_until` (database clock).
    /// A key already found lost is looked at again (forty-first review AH8): the new look clears
    /// the old finding, and the look finds it again if it is still missing.
    async fn set_look(&self, hold: &Hold, look_at: Timestamp, look_until: Timestamp) -> Result<()> {
        let failing =
            self.detached
                .failing_looks
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                });
        if failing.is_ok() {
            return Err(Error::storage("the database did not answer (a test)"));
        }
        let mut insert = Query::insert();
        insert
            .into_table(LOOKS)
            .columns([
                "backend",
                "storage_key",
                "file_id",
                "look_at",
                "look_until",
                "lost_at",
            ])
            .values([
                hold.backend.as_str().into(),
                hold.storage_key.as_str().into(),
                hold.file_id.into(),
                look_at.into(),
                look_until.into(),
                Option::<Timestamp>::None.into(),
            ])
            .map_err(Error::internal)?
            .on_conflict(upsert(
                &["backend", "storage_key"],
                &["file_id", "look_at", "look_until", "lost_at"],
            ));
        self.db.execute(&insert).await.map(drop)
    }

    /// A deletion of `hold`'s key that ended of itself: nothing of it can land later, so its
    /// look is not needed (one that found something lost stays).
    async fn forget_look(&self, hold: &Hold) -> Result<()> {
        self.db
            .execute(
                &Query::delete()
                    .from_table(LOOKS)
                    .cond_where(hold.of_object())
                    .and_where(Expr::col("lost_at").is_null())
                    .to_owned(),
            )
            .await
            .map(drop)
    }

    /// After a deletion was stopped while it ran (its claim ending at `claim_ends`, on this
    /// instance's clock), bring its look forward: a further lease after the claim's end
    /// (thirty-eighth review AE7), on the database's clock. A write that fails or does not
    /// answer is tried again every quarter lease, kept in this task until it is written or the
    /// deletion's limit has passed (forty-first review AH8: the look recorded when the deletion
    /// was left to run on may not exist — that write can have failed too — so "it is taken
    /// later" is never assumed).
    fn look_after_stop(&self, hold: &Hold, claim_ends: tokio::time::Instant) {
        let (files, hold) = (self.clone(), hold.clone());
        tokio::spawn(async move {
            let lease = files.detached.lease();
            let gives_up_at = tokio::time::Instant::now() + files.detached.limit();
            loop {
                let remaining = claim_ends.saturating_duration_since(tokio::time::Instant::now());
                let brought = async {
                    let look_at = after(files.database_now().await?, remaining + lease);
                    files
                        .set_look(&hold, look_at, after(look_at, files.detached.limit()))
                        .await
                };
                let why = match tokio::time::timeout(lease, brought).await {
                    Ok(Ok(())) => return,
                    Ok(Err(error)) => error.to_string(),
                    Err(_) => "the database did not answer in time".to_owned(),
                };
                if tokio::time::Instant::now() + lease / 4 >= gives_up_at {
                    tracing::error!(file = %hold.file_id, why, "the look after a stopped deletion could not be recorded before its limit: a late deletion of this key will not be caught");
                    return;
                }
                tracing::warn!(file = %hold.file_id, why, "the look after a stopped deletion could not be recorded yet; trying again");
                tokio::time::sleep(lease / 4).await;
            }
        });
    }

    /// Take up to `batch` looks that are due (thirty-eighth review AE7, thirty-ninth review AF8):
    /// a late deletion may have landed on an object written at the key after the stopped
    /// deletion's claim ended. A look that finds the object in place, or a writer holding it, or
    /// cannot look, is repeated a quarter lease later until its limit — never ended at the first
    /// empty answer. An object a file's row names and the store no longer has is logged as an
    /// error and returned (`backend:key`, once): a rendition is rendered again on its next
    /// request (a recorded rendition without bytes always is), and its look ends; an original is
    /// kept on record as lost until its bytes are back in the store (looked at again on every
    /// run; forty-first review AH8) or its file goes ([`lost_originals`](Self::lost_originals)).
    async fn look_again(&self, storages: &StorageRegistry, batch: u64) -> Result<Vec<String>> {
        let now = self.database_now().await?;
        // Lost originals whose file is gone are no one's concern any more.
        self.db
            .execute(
                &Query::delete()
                    .from_table(LOOKS)
                    .and_where(Expr::col("lost_at").is_not_null())
                    .and_where(
                        Expr::exists(
                            Query::select()
                                .expr(Expr::val(1))
                                .from("files")
                                .and_where(
                                    Expr::col(("files", "backend")).equals((LOOKS, "backend")),
                                )
                                .and_where(
                                    Expr::col(("files", "storage_key"))
                                        .equals((LOOKS, "storage_key")),
                                )
                                .to_owned(),
                        )
                        .not(),
                    )
                    .to_owned(),
            )
            .await?;
        let due: Vec<(String, String, Uuid, Timestamp)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["backend", "storage_key", "file_id", "look_until"])
                    .from(LOOKS)
                    .and_where(Expr::col("lost_at").is_null())
                    .and_where(Expr::col("look_at").lte(now))
                    .order_by("look_at", Order::Asc)
                    .limit(batch)
                    .to_owned(),
            )
            .await?;
        let lease = self.detached.lease();
        let mut lost = Vec::new();
        for (backend, storage_key, file_id, look_until) in due {
            let hold = Hold {
                file_id,
                backend,
                storage_key,
                token: Uuid::nil(),
                lease,
            };
            let looked = match (
                storages.get(&hold.backend),
                StorageKey::parse(&hold.storage_key),
            ) {
                (Ok(storage), Ok(key)) => {
                    tokio::time::timeout(lease, self.examine(&hold, storage, &key))
                        .await
                        .unwrap_or_else(|_| Err(Error::storage("the look did not answer in time")))
                }
                (Err(error), _) | (_, Err(error)) => Err(error),
            };
            match looked {
                Ok(Looked::Missing { original }) => {
                    tracing::error!(
                        file = %hold.file_id,
                        key = %hold.storage_key,
                        original,
                        "a stored object was missing after a deletion stopped while it ran: the late deletion may have removed it"
                    );
                    lost.push(format!("{}:{}", hold.backend, hold.storage_key));
                    let mut settle = Query::update();
                    settle.table(LOOKS).cond_where(hold.of_object());
                    if original {
                        self.db
                            .execute(settle.value("lost_at", Expr::val(now)))
                            .await?;
                    } else {
                        self.db
                            .execute(
                                &Query::delete()
                                    .from_table(LOOKS)
                                    .cond_where(hold.of_object())
                                    .to_owned(),
                            )
                            .await?;
                    }
                }
                other => {
                    if let Err(error) = other {
                        tracing::warn!(file = %hold.file_id, %error, "a stored object could not be looked at again after a deletion stopped while it ran");
                    }
                    let next = after(now, lease / 4);
                    if next > look_until {
                        self.db
                            .execute(
                                &Query::delete()
                                    .from_table(LOOKS)
                                    .cond_where(hold.of_object())
                                    .to_owned(),
                            )
                            .await?;
                    } else {
                        self.db
                            .execute(
                                &Query::update()
                                    .table(LOOKS)
                                    .value("look_at", next)
                                    .cond_where(hold.of_object())
                                    .to_owned(),
                            )
                            .await?;
                    }
                }
            }
        }
        // After the looks that are due, which a store slow to answer for what is lost must
        // not hold up.
        self.look_at_lost(storages, batch).await?;
        Ok(lost)
    }

    /// Look again at up to `batch` originals found lost (forty-first review AH8): the check
    /// command tells the operator to restore them from a backup, and one whose bytes are back is
    /// no longer lost — its record goes, and with it the warning of the health endpoint, the
    /// status page and the check command. One the store cannot answer for stays as it is.
    /// Those examined longest ago come first (a lost row's `look_at`), so every one of them
    /// is examined in its turn, however many there are.
    async fn look_at_lost(&self, storages: &StorageRegistry, batch: u64) -> Result<()> {
        let lost: Vec<(String, String, Uuid)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["backend", "storage_key", "file_id"])
                    .from(LOOKS)
                    .and_where(Expr::col("lost_at").is_not_null())
                    .order_by("look_at", Order::Asc)
                    .order_by("storage_key", Order::Asc)
                    .limit(batch)
                    .to_owned(),
            )
            .await?;
        let lease = self.detached.lease();
        for (backend, storage_key, file_id) in lost {
            let examined = self.database_now().await?;
            self.db
                .execute(
                    &Query::update()
                        .table(LOOKS)
                        .value("look_at", examined)
                        .and_where(Expr::col("backend").eq(backend.as_str()))
                        .and_where(Expr::col("storage_key").eq(storage_key.as_str()))
                        .and_where(Expr::col("lost_at").is_not_null())
                        .to_owned(),
                )
                .await?;
            let present = match (storages.get(&backend), StorageKey::parse(&storage_key)) {
                (Ok(storage), Ok(key)) => tokio::time::timeout(lease, storage.exists(&key)).await,
                _ => continue,
            };
            if !matches!(present, Ok(Ok(true))) {
                continue;
            }
            tracing::info!(file = %file_id, key = %storage_key, "an original found lost is in the store again: no longer reported");
            self.db
                .execute(
                    &Query::delete()
                        .from_table(LOOKS)
                        .and_where(Expr::col("backend").eq(backend.as_str()))
                        .and_where(Expr::col("storage_key").eq(storage_key.as_str()))
                        .and_where(Expr::col("lost_at").is_not_null())
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    /// What a look at `hold`'s object finds in `storage`.
    async fn examine(
        &self,
        hold: &Hold,
        storage: &Arc<dyn Storage>,
        key: &StorageKey,
    ) -> Result<Looked> {
        let now = self.database_now().await?;
        let held: Option<(Option<Uuid>, Option<Timestamp>)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["holder", "held_until"])
                    .from("file_removals")
                    .cond_where(hold.of_object())
                    .to_owned(),
            )
            .await?;
        if matches!(held, Some((Some(_), Some(until))) if until > now) {
            return Ok(Looked::Held);
        }
        let named = |table: &'static str, column: &'static str| {
            Query::select()
                .column(column)
                .from(table)
                .cond_where(hold.of_object())
                .limit(1)
                .to_owned()
        };
        let original: Option<(Uuid,)> = self.db.fetch_optional(&named("files", "id")).await?;
        let rendition: Option<(Uuid,)> = self
            .db
            .fetch_optional(&named("file_derivatives", "file_id"))
            .await?;
        if original.is_none() && rendition.is_none() {
            return Ok(Looked::Unnamed);
        }
        Ok(if storage.exists(key).await? {
            Looked::Present
        } else {
            Looked::Missing {
                original: original.is_some(),
            }
        })
    }

    /// Originals a look found missing after a deletion stopped while it ran, their file still
    /// there (thirty-ninth review AF8): oldest first, at most `limit`, and how many there are,
    /// for `corlith db check-file-uses`, the health endpoint and the status page.
    pub async fn lost_originals(&self, limit: u64) -> Result<(Vec<LostObject>, u64)> {
        let rows: Vec<(String, String, Uuid, Timestamp)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["backend", "storage_key", "file_id", "lost_at"])
                    .from(LOOKS)
                    .and_where(Expr::col("lost_at").is_not_null())
                    .order_by("lost_at", Order::Asc)
                    .limit(limit)
                    .to_owned(),
            )
            .await?;
        let (total,): (i64,) = self
            .db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col(Asterisk)))
                    .from(LOOKS)
                    .and_where(Expr::col("lost_at").is_not_null())
                    .to_owned(),
            )
            .await?;
        Ok((
            rows.into_iter()
                .map(|(backend, storage_key, file_id, lost_at)| LostObject {
                    backend,
                    storage_key,
                    file_id,
                    lost_at,
                })
                .collect(),
            unsigned(total),
        ))
    }

    /// The keys (`backend:key`) recorded to be looked at again and not found lost, and when
    /// each is next due (`testing` feature only).
    #[cfg(feature = "testing")]
    pub async fn pending_looks(&self) -> Result<Vec<(String, Timestamp)>> {
        let rows: Vec<(String, String, Timestamp)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["backend", "storage_key", "look_at"])
                    .from(LOOKS)
                    .and_where(Expr::col("lost_at").is_null())
                    .order_by("look_at", Order::Asc)
                    .to_owned(),
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|(backend, key, at)| (format!("{backend}:{key}"), at))
            .collect())
    }

    /// Record that object `storage_key` of `backend`, of file `file_id`, is to be looked at
    /// again now, as after a stopped deletion (`testing` feature only).
    #[cfg(feature = "testing")]
    pub async fn look_again_at(
        &self,
        backend: &str,
        storage_key: &str,
        file_id: Uuid,
    ) -> Result<()> {
        let hold = Hold {
            file_id,
            backend: backend.to_owned(),
            storage_key: storage_key.to_owned(),
            token: Uuid::nil(),
            lease: HOLD_LEASE,
        };
        let now = self.database_now().await?;
        self.set_look(&hold, now, after(now, self.detached.limit()))
            .await
    }

    /// Renew a detached deletion's claim (`mine`: the update of the claim while it is its own)
    /// for `lease`: whether it was still its own.
    async fn renew_claim(
        &self,
        mut mine: corlith_db::sea_query::UpdateStatement,
        lease: Duration,
    ) -> Result<bool> {
        if self.detached.failing.load(Ordering::SeqCst) {
            return Err(Error::storage("the database did not answer (a test)"));
        }
        if self.detached.hanging.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        let now = self.database_now().await?;
        let renewed = self
            .db
            .execute(mine.value("claimed_until", Expr::val(after(now, lease))))
            .await?;
        Ok(renewed > 0)
    }

    /// Bound the deletions the removal job stops waiting for, for this store and its clones:
    /// their claim's `lease`, how long one may run on (`limit`) and how many at once (`cap`)
    /// (`testing` feature only).
    #[cfg(feature = "testing")]
    pub fn bound_detached_deletions(&self, lease: Duration, limit: Duration, cap: usize) {
        self.detached
            .lease_ms
            .store(millis(lease), Ordering::SeqCst);
        self.detached
            .limit_ms
            .store(millis(limit), Ordering::SeqCst);
        self.detached.cap.store(cap, Ordering::SeqCst);
    }

    /// Make the renewals of detached deletions' claims fail, as if the database did not answer
    /// (`testing` feature only).
    #[cfg(feature = "testing")]
    pub fn fail_claim_renewals(&self, failing: bool) {
        self.detached.failing.store(failing, Ordering::SeqCst);
    }

    /// Make the next `count` writes of a look fail, as if the database did not answer
    /// (`testing` feature only).
    #[cfg(feature = "testing")]
    pub fn fail_next_looks(&self, count: usize) {
        self.detached.failing_looks.store(count, Ordering::SeqCst);
    }

    /// Make the renewals of detached deletions' claims never return, as if the database took the
    /// statement and never answered (`testing` feature only).
    #[cfg(feature = "testing")]
    pub fn hang_claim_renewals(&self, hanging: bool) {
        self.detached.hanging.store(hanging, Ordering::SeqCst);
    }

    /// How many deletions run on after the removal job stopped waiting for them (`testing`
    /// feature only).
    #[cfg(feature = "testing")]
    pub fn detached_deletions(&self) -> usize {
        self.detached.running.load(Ordering::SeqCst)
    }

    /// How long the removal job waits for one store deletion.
    fn delete_timeout(&self) -> Duration {
        Duration::from_millis(self.delete_timeout_ms.load(Ordering::SeqCst))
    }

    /// Wait only `by` for each store deletion of the removal job, for this store and its clones
    /// (`testing` feature only): a test of a deletion that outlives its wait.
    #[cfg(feature = "testing")]
    pub fn wait_for_deletions(&self, by: Duration) {
        self.delete_timeout_ms.store(
            u64::try_from(by.as_millis()).unwrap_or(u64::MAX),
            Ordering::SeqCst,
        );
    }

    /// **Due → claimed** (the state machine in ARCHITECTURE "Holds"): claim `hold`'s object for
    /// its removal if it is due — no live hold, no live claim (a lapsed writer's hold is cleared)
    /// — in one transaction that locks the record, for [`REMOVAL_CLAIM_LEASE`]: no writer may
    /// take it meanwhile (thirty-fifth review AB1). A record of an object a file's row names (an
    /// original, a recorded rendition) is dropped instead, and the object kept.
    async fn claim_removal(&self, hold: &Hold) -> Result<Claim> {
        let mut tx = self.db.begin_write().await?;
        let now = self.database_now_in(&mut tx).await?;
        let Some((attempts, removed_at)) = tx
            .fetch_optional::<(i32, Option<Timestamp>)>(
                &Query::select()
                    .columns(["attempts", "removed_at"])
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
        let until = after(now, REMOVAL_CLAIM_LEASE);
        tx.execute(
            &Query::update()
                .table("file_removals")
                .values([
                    ("claimed_by", Expr::val(hold.token)),
                    ("claimed_until", Expr::val(until)),
                    // A lapsed writer's hold is taken away: that writer, resuming, finds its
                    // hold gone and gives its object up.
                    ("holder", Expr::val(Option::<Uuid>::None)),
                    ("held_until", Expr::val(Option::<Timestamp>::None)),
                ])
                .cond_where(hold.of_object())
                .to_owned(),
        )
        .await?;
        tx.commit().await?;
        Ok(Claim::Claimed {
            attempts,
            last_pass: removed_at.is_some(),
            until,
        })
    }

    /// Clear the records of files (of `only`, or all) whose every recorded object is settled
    /// (its last pass done), except erased files' (returned: their completion is recorded
    /// before [`clear_erased`](Self::clear_erased)).
    async fn settle(&self, only: Option<Uuid>) -> Result<Vec<Uuid>> {
        let mut done = Query::select();
        done.distinct()
            .column("file_id")
            .from("file_removals")
            .and_where(Expr::col("verified_at").is_not_null())
            .and_where(
                Expr::col("file_id").not_in_subquery(
                    Query::select()
                        .column("file_id")
                        .from("file_removals")
                        .and_where(Expr::col("verified_at").is_null())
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

    /// Clear the records of erased files whose every object is settled, once the completion of
    /// their erasure has been recorded ([`RemovalReport::erased`]). Records not settled are
    /// never cleared.
    pub async fn clear_erased(&self, ids: &[Uuid]) -> Result<()> {
        self.clear_removals(ids).await
    }

    /// Delete the records of `ids` that are settled (a record not settled stays, whenever it
    /// was written).
    async fn clear_removals(&self, ids: &[Uuid]) -> Result<()> {
        for chunk in in_chunks(ids) {
            self.db
                .execute(
                    &Query::delete()
                        .from_table("file_removals")
                        .and_where(Expr::col("file_id").is_in(chunk.iter().copied()))
                        .and_where(Expr::col("verified_at").is_not_null())
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    /// How many stored objects of file `id` are recorded for removal and not confirmed gone yet
    /// (not even once: an object awaiting only its last pass is gone).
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

    /// Removals not done an `after` past when they were due — a first removal asked for before
    /// then, or a last pass due before then — and not held by a running write or claimed by a
    /// running removal, oldest first, at most `limit`, and how many there are in all: for
    /// `corlith db check-file-uses` and the status page (thirty-third review Z2). On the
    /// database's clock.
    pub async fn stuck_removals(
        &self,
        after: Duration,
        limit: u64,
    ) -> Result<(Vec<PendingRemoval>, u64)> {
        let now = self.database_now().await?;
        let cutoff = before(now, after);
        // A write still under its lease is not stuck, however long it has run.
        let stuck = || {
            Cond::all()
                .add(Expr::col("verified_at").is_null())
                .add(
                    Cond::any()
                        .add(
                            Cond::all()
                                .add(Expr::col("removed_at").is_null())
                                .add(Expr::col("requested_at").lt(cutoff)),
                        )
                        .add(
                            Cond::all()
                                .add(Expr::col("removed_at").is_not_null())
                                .add(Expr::col("next_attempt_at").lt(cutoff)),
                        ),
                )
                .add(no_live_hold(now))
                .add(no_live_claim(now))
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

    /// What is outstanding (thirty-fifth review AB8: an operator waits for all three to be zero
    /// before rolling back to an earlier release, or running one beside this): holds of writes
    /// (live or lapsed), removals not settled, and uploads whose bytes are not confirmed.
    pub async fn outstanding(&self) -> Result<Outstanding> {
        let count = |table: &'static str, cond: Cond| async move {
            let (count,): (i64,) = self
                .db
                .fetch_one(
                    &Query::select()
                        .expr(Func::count(Expr::col(Asterisk)))
                        .from(table)
                        .cond_where(cond)
                        .to_owned(),
                )
                .await?;
            Ok::<u64, Error>(unsigned(count))
        };
        Ok(Outstanding {
            holds: count(
                "file_removals",
                Cond::all().add(Expr::col("holder").is_not_null()),
            )
            .await?,
            removals: count(
                "file_removals",
                Cond::all().add(Expr::col("verified_at").is_null()),
            )
            .await?,
            storing: count(
                "files",
                Cond::all().add(Expr::col("storing_since").is_not_null()),
            )
            .await?,
        })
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
        let rows = plain_rows(
            references
                .iter()
                .map(|(field, file)| (*file, field.as_str().to_owned())),
        );
        let mut tx = self.db.begin_write().await?;
        record_in(&mut tx, entity_type.as_str(), entity_id, &rows, self.now()).await?;
        tx.commit().await
    }

    /// The accounts that introduced the names `entity_id` has recorded undecided (thirty-fifth
    /// review AB5), read in `tx`: whose rights decide them ([`Decision::may_attach`]).
    pub async fn introducers_in(
        &self,
        tx: &mut Tx,
        entity_type: &str,
        entity_id: Uuid,
    ) -> Result<BTreeSet<Uuid>> {
        Ok(tx
            .fetch_all::<(Option<Uuid>,)>(
                &Query::select()
                    .column("introduced_by")
                    .from("file_references")
                    .cond_where(of_holder(entity_type, entity_id))
                    .and_where(Expr::col("field_name").eq(UNDECIDED))
                    .to_owned(),
            )
            .await?
            .into_iter()
            .filter_map(|(by,)| by.filter(|by| !by.is_nil()))
            .collect())
    }

    /// Record, in `tx` (the entity's own write transaction: thirty-second review Y3), every
    /// file entity `entity_id` names now ([`EntityFiles`]), replacing what it was recorded to
    /// name: its fields show their files; a file its values name keeps the marker the entity
    /// recorded for it before ([`NAMED`] or [`CITED`]), whoever writes now (thirty-third review
    /// Z1); a name this write introduces is decided now when the write's values could be read in
    /// full ([`Decision::decides`]) — [`NAMED`] (in use) when its writer may attach the file,
    /// [`CITED`] (kept only) otherwise — and is otherwise recorded [`UNDECIDED`] with the account
    /// that introduced it (thirty-fourth review AA8). An undecided name is decided by the next
    /// write that can be read in full, **with the rights of the account that introduced it**,
    /// whoever writes (thirty-fifth review AB5), and stays undecided while that account cannot be
    /// judged (gone, or no account introduced it); one the pass recorded (who introduced it is not
    /// known) is decided for the writer of the next such write (thirty-fifth review AB6: an owner
    /// decision). `revision`, when the write made one, is recorded as a holder of everything that
    /// revision names ([`REVISION`]): a file the entity stops naming stays kept while a revision
    /// that names it exists.
    pub async fn record_entity_in(
        &self,
        tx: &mut Tx,
        entity_type: &str,
        entity_id: Uuid,
        files: &EntityFiles,
        decision: &Decision<'_>,
        revision: Option<(Uuid, &BTreeSet<Uuid>)>,
    ) -> Result<()> {
        let now = self.now();
        let in_revision = revision.map(|(revision, named)| {
            (
                revision,
                plain_rows(named.iter().map(|file| (*file, REVISION.to_owned()))),
            )
        });
        let in_fields: BTreeSet<Uuid> = files.fields.iter().map(|(_, file)| *file).collect();
        let named: BTreeSet<Uuid> = files
            .named
            .iter()
            .copied()
            .filter(|file| !in_fields.contains(file))
            .collect();
        let mut rows = plain_rows(
            files
                .fields
                .iter()
                .map(|(field, file)| (*file, field.as_str().to_owned())),
        );
        if !named.is_empty() {
            // The marker each name had before this save: a name the save did not introduce
            // keeps it, whoever saves (thirty-third review Z1) — a later save by someone who
            // may attach the file never turns a cited name into a pin, nor one by someone who
            // may not demote a name in use.
            // A name recorded more than one way (older records) keeps the strongest:
            // `~named`, then `~cited`, then `~undecided`.
            let strength =
                |marker: &str| [UNDECIDED, CITED, NAMED].iter().position(|m| *m == marker);
            let mut before: BTreeMap<Uuid, (String, Option<Uuid>)> = BTreeMap::new();
            for (file, marker, by) in tx
                .fetch_all::<(Uuid, String, Option<Uuid>)>(
                    &Query::select()
                        .columns(["file_id", "field_name", "introduced_by"])
                        .from("file_references")
                        .cond_where(of_holder(entity_type, entity_id))
                        .and_where(Expr::col("field_name").is_in([NAMED, CITED, UNDECIDED]))
                        .to_owned(),
                )
                .await?
            {
                let stronger = before
                    .get(&file)
                    .is_none_or(|(kept, _)| strength(&marker) > strength(kept));
                if stronger {
                    before.insert(file, (marker, by));
                }
            }
            let decided = |yes: Option<bool>| match yes {
                Some(true) => Some(NAMED),
                Some(false) => Some(CITED),
                None => None,
            };
            let named: Vec<Uuid> = named.into_iter().collect();
            for (file, owner) in owners_in(tx, &named).await? {
                let (marker, by) = match before.get(&file) {
                    Some((marker, _)) if marker != UNDECIDED => (marker.clone(), None),
                    // Undecided by an account (or by none: the nil id): decided with that
                    // account's rights when this save can be read in full.
                    Some((_, Some(by))) => {
                        let judged = (decision.decides && !by.is_nil())
                            .then(|| (decision.may_attach)(Some(*by), owner))
                            .flatten();
                        match decided(judged) {
                            Some(marker) => (marker.to_owned(), None),
                            None => (UNDECIDED.to_owned(), Some(*by)),
                        }
                    }
                    // Recorded by the pass: nobody known introduced it.
                    Some(_) if !decision.decides => (UNDECIDED.to_owned(), None),
                    // Introduced by this save and not decided now.
                    None if !decision.decides => (UNDECIDED.to_owned(), Some(decision.introducer)),
                    // Introduced by this save (or recorded by the pass): decided for its writer.
                    _ => (
                        decided(Some((decision.may_attach)(None, owner) == Some(true)))
                            .unwrap_or(CITED)
                            .to_owned(),
                        None,
                    ),
                };
                rows.insert((file, marker), by);
            }
        }
        // The revision's rows and the entity's, locked in one pass (thirty-fifth review AB4).
        let mut writes = Vec::with_capacity(2);
        if let Some((revision, revision_rows)) = &in_revision {
            writes.push(HolderWrite::add(REVISION_HOLDER, *revision, revision_rows));
        }
        writes.push(HolderWrite::replace(entity_type, entity_id, &rows));
        write_rows(tx, &writes, now).await
    }

    /// Add, removing nothing, what `entity_id` names in its values (`named`, recorded
    /// [`UNDECIDED`] with no introducer: who introduced a name is not known here, so it is kept
    /// only until the next save that names it decides it; thirty-fourth review AA8) and what
    /// each of its revisions names (`revisions`), leaving out what is already recorded: for
    /// recording what was stored before these were recorded with each save. Rows of the earlier
    /// record of revisions (kept per entity, not per revision) are replaced by these.
    pub async fn keep_for_entity_in(
        &self,
        tx: &mut Tx,
        entity_type: &str,
        entity_id: Uuid,
        named: &BTreeSet<Uuid>,
        revisions: &BTreeMap<Uuid, BTreeSet<Uuid>>,
    ) -> Result<()> {
        let now = self.now();
        let revision_rows: Vec<(Uuid, Rows)> = revisions
            .iter()
            .map(|(revision, files)| {
                (
                    *revision,
                    plain_rows(files.iter().map(|file| (*file, REVISION.to_owned()))),
                )
            })
            .collect();
        // What the entity is recorded to name now, but the earlier record of its revisions
        // (`REVISION` rows on the entity, kept for all its revisions at once): each revision holds
        // its own files now, so those rows go — released in the same one pass that locks
        // everything this recording changes (thirty-sixth review AC3), never in a second.
        let mut rows: Rows = tx
            .fetch_all::<(Uuid, String, Option<Uuid>)>(
                &Query::select()
                    .columns(["file_id", "field_name", "introduced_by"])
                    .from("file_references")
                    .cond_where(of_holder(entity_type, entity_id))
                    .and_where(Expr::col("field_name").ne(REVISION))
                    .to_owned(),
            )
            .await?
            .into_iter()
            .map(|(file, marker, by)| ((file, marker), by))
            .collect();
        let recorded: BTreeSet<Uuid> = rows.keys().map(|(file, _)| *file).collect();
        rows.extend(
            named
                .iter()
                .copied()
                .filter(|file| !recorded.contains(file))
                .map(|file| ((file, UNDECIDED.to_owned()), None)),
        );
        let mut writes: Vec<HolderWrite<'_>> = revision_rows
            .iter()
            .map(|(revision, rows)| HolderWrite::add(REVISION_HOLDER, *revision, rows))
            .collect();
        writes.push(HolderWrite::replace(entity_type, entity_id, &rows));
        write_rows(tx, &writes, now).await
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
        let none = Rows::new();
        let writes: Vec<HolderWrite<'_>> = entities
            .iter()
            .map(|(entity_type, id)| HolderWrite::replace(entity_type, *id, &none))
            .chain(
                revisions
                    .iter()
                    .map(|revision| HolderWrite::replace(REVISION_HOLDER, *revision, &none)),
            )
            .collect();
        write_rows(tx, &writes, self.now()).await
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
        let rows = plain_rows(files.iter().map(|file| (*file, marker.to_owned())));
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
        let rows = plain_rows(files.iter().map(|file| (*file, marker.to_owned())));
        add_in(
            tx,
            &holder_type(holder),
            holder_id(holder),
            &rows,
            self.now(),
        )
        .await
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
        // The files first (in id order, as every path locks them), then their references: a
        // file's deletion locks its row before its references (thirty-sixth review AC3). A
        // deadlock with a write that locks otherwise is retried.
        self.db
            .retry_transient(|| async {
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
                let locks: BTreeMap<Uuid, Lock> = previous
                    .into_iter()
                    .map(|(file,)| (file, Lock::Exclusive))
                    .collect();
                let locked: Vec<Uuid> = lock_files_in(&mut tx, &locks).await?.into_keys().collect();
                let removed = tx
                    .execute(
                        &Query::delete()
                            .from_table("file_references")
                            .cond_where(orphaned())
                            .to_owned(),
                    )
                    .await?;
                make_temporary_in(&mut tx, &locked, self.now()).await?;
                tx.commit().await?;
                Ok(removed)
            })
            .await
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
                        .and_where(usable())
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

    /// The made renditions recorded of `files`: (file, rendition, the digest of its rendering).
    pub async fn renditions_recorded(
        &self,
        files: &[Uuid],
    ) -> Result<BTreeSet<(Uuid, String, String)>> {
        let mut found = BTreeSet::new();
        for chunk in in_chunks(files) {
            let rows: Vec<(Uuid, String, String)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .columns(["file_id", "rendition", "digest"])
                        .from("file_derivatives")
                        .and_where(Expr::col("file_id").is_in(chunk.iter().copied()))
                        .to_owned(),
                )
                .await?;
            found.extend(rows);
        }
        Ok(found)
    }

    /// Usable files in the order of their ids, after `after`: up to `limit`.
    pub async fn after(&self, after: Option<Uuid>, limit: u64) -> Result<Vec<FileRecord>> {
        let mut select = Query::select();
        select
            .columns(COLUMNS)
            .from("files")
            .and_where(usable())
            .order_by("id", Order::Asc)
            .limit(limit);
        if let Some(after) = after {
            select.and_where(Expr::col("id").gt(after));
        }
        let rows: Vec<FileRow> = self.db.fetch_all(&select).await?;
        rows.into_iter().map(FileRecord::try_from).collect()
    }

    /// How many made renditions are recorded, of `rendition` alone or of every one.
    pub async fn count_renditions(&self, rendition: Option<&str>) -> Result<u64> {
        let mut count = Query::select();
        count
            .expr(Func::count(Expr::col(Asterisk)))
            .from("file_derivatives");
        if let Some(rendition) = rendition {
            count.and_where(Expr::col("rendition").eq(rendition));
        }
        let (total,): (i64,) = self.db.fetch_one(&count).await?;
        Ok(unsigned(total))
    }

    /// Forget every made rendition, of `rendition` alone or of every one, and remove its stored
    /// objects (what the store does not confirm at once, the removal job retries): how many were
    /// forgotten. File by file, each in a transaction that holds the file's row, so one being
    /// recorded meanwhile is either forgotten too or recorded after. They are made again when a
    /// page asks for them.
    pub async fn forget_renditions(
        &self,
        rendition: Option<&str>,
        storages: &StorageRegistry,
    ) -> Result<u64> {
        let mut forgotten = 0;
        let mut after: Option<Uuid> = None;
        loop {
            let mut next = Query::select();
            next.column("file_id")
                .from("file_derivatives")
                .order_by("file_id", Order::Asc)
                .limit(1);
            if let Some(after) = after {
                next.and_where(Expr::col("file_id").gt(after));
            }
            if let Some(rendition) = rendition {
                next.and_where(Expr::col("rendition").eq(rendition));
            }
            let Some((file,)) = self.db.fetch_optional::<(Uuid,)>(&next).await? else {
                return Ok(forgotten);
            };
            forgotten += self
                .db
                .retry_transient(|| self.forget_renditions_of(file, rendition))
                .await?;
            self.remove_objects_of(file, storages).await?;
            after = Some(file);
        }
    }

    async fn forget_renditions_of(&self, file: Uuid, rendition: Option<&str>) -> Result<u64> {
        let mut tx = self.db.begin_write().await?;
        tx.fetch_optional::<(Uuid,)>(
            &Query::select()
                .column("id")
                .from("files")
                .and_where(Expr::col("id").eq(file))
                .lock_exclusive()
                .to_owned(),
        )
        .await?;
        let of = |rendition: Option<&str>| {
            let own = Cond::all().add(Expr::col("file_id").eq(file));
            match rendition {
                Some(rendition) => own.add(Expr::col("rendition").eq(rendition)),
                None => own,
            }
        };
        let objects: Vec<(String, String)> = tx
            .fetch_all(
                &Query::select()
                    .columns(["backend", "storage_key"])
                    .from("file_derivatives")
                    .cond_where(of(rendition))
                    .to_owned(),
            )
            .await?;
        tx.execute(
            &Query::delete()
                .from_table("file_derivatives")
                .cond_where(of(rendition))
                .to_owned(),
        )
        .await?;
        let now = self.database_now_in(&mut tx).await?;
        request_removal_in(&mut tx, file, RemovalCause::Collect, &objects, now, now).await?;
        tx.commit().await?;
        Ok(u64::try_from(objects.len()).unwrap_or(u64::MAX))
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
    /// its file's row ([`Hold`]). `NotFound` if the file is gone (nothing may be written then);
    /// [`Take::Busy`] while another writer holds the object or the removal job claims it
    /// (thirty-fifth review AB1).
    pub(crate) async fn hold_write(&self, hold: &Hold) -> Result<Take> {
        // Two instances holding the same rendition at once may deadlock here (MySQL's gap
        // locks): the loser runs again.
        self.db
            .retry_transient(|| async {
                let mut tx = self.db.begin_write().await?;
                if Self::lock_file_in(&mut tx, hold.file_id).await?.is_none() {
                    return Err(Error::not_found("file"));
                }
                let now = self.database_now_in(&mut tx).await?;
                let taken = hold.take_in(&mut tx, now, after(now, hold.lease)).await?;
                tx.commit().await?;
                Ok(taken)
            })
            .await
    }

    /// Whether `hold`'s object looks free to take — no record, or neither a live hold nor a live
    /// claim on it — read without a lock or a write transaction (thirty-sixth review AC4): a
    /// waiting renderer polls this, and tries [`hold_write`](Self::hold_write) only then.
    pub(crate) async fn looks_free(&self, hold: &Hold) -> Result<bool> {
        let now = self.database_now().await?;
        let busy: Option<(Uuid,)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .column("file_id")
                    .from("file_removals")
                    .cond_where(hold.of_object())
                    .cond_where(
                        Cond::any()
                            .add(no_live_hold(now).not())
                            .add(no_live_claim(now).not()),
                    )
                    .to_owned(),
            )
            .await?;
        Ok(busy.is_none())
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

    /// Run `write` (the writing of `hold`'s object), renewing the hold every quarter of its
    /// lease while it runs, so a slow write keeps it. The quarters are counted on the
    /// injected clock (thirty-fifth review: a test moves it), the lease on the database's.
    pub(crate) async fn held<T>(
        &self,
        hold: &Hold,
        write: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        let every = hold.lease / 4;
        let mut renewed = self.clock.monotonic();
        tokio::pin!(write);
        loop {
            tokio::select! {
                written = &mut write => return written,
                () = tokio::time::sleep(RENEWAL_POLL) => {
                    let at = self.clock.monotonic();
                    if at.saturating_sub(renewed) < every || !self.renewing.load(Ordering::SeqCst) {
                        continue;
                    }
                    renewed = at;
                    if let Err(error) = self.renew(hold).await {
                        tracing::warn!(file = %hold.file_id, %error, "a held write's lease could not be renewed");
                    }
                }
            }
        }
    }

    /// Renew `hold`'s lease (only while it is still the writer's), and keep an upload's row —
    /// not usable until its write is confirmed — from looking abandoned to garbage collection.
    async fn renew(&self, hold: &Hold) -> Result<()> {
        // The file's row, then the record: the order every path that locks both takes
        // (thirty-sixth review AC3).
        let mut tx = self.db.begin_write().await?;
        tx.execute(
            &Query::update()
                .table("files")
                .value("updated_at", Expr::val(self.now()))
                .and_where(Expr::col("id").eq(hold.file_id))
                .and_where(Expr::col("storing_since").is_not_null())
                .to_owned(),
        )
        .await?;
        let now = self.database_now_in(&mut tx).await?;
        tx.execute(
            &Query::update()
                .table("file_removals")
                .value("held_until", Expr::val(after(now, hold.lease)))
                .cond_where(hold.of_object())
                .and_where(Expr::col("holder").eq(hold.token))
                .to_owned(),
        )
        .await?;
        tx.commit().await
    }

    /// After `hold`'s object was written: in one transaction that locks the file's row and
    /// the record, confirm it — only while the file exists and the hold is still the
    /// writer's — recording `rendition` (rendition, digest, record) if it is one, or making the
    /// upload's row usable if it is the original (thirty-fifth review AB2), and lifting the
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
                match rendition {
                    Some((name, digest, derivative)) => {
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
                    None => {
                        tx.execute(
                            &Query::update()
                                .table("files")
                                .value("storing_since", Expr::val(Option::<Timestamp>::None))
                                .and_where(Expr::col("id").eq(hold.file_id))
                                .to_owned(),
                        )
                        .await?;
                    }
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
    /// whose hold was taken — and remove it now. **Held → due**, from its own hold only (or one
    /// whose lease is over, or none: its record is written if there is none); another writer's
    /// live hold is left alone — that writer owns the key (thirty-fifth review AB1); during a
    /// removal's live claim the record is marked to be removed again once the claim ends (its
    /// bytes may have landed after that removal's deletion). With `abandon` (an upload that did
    /// not complete), the file's row goes too, as an ordinary deletion, never an erasure
    /// (thirty-fourth review AA3) — **only while nothing names it** (thirty-fifth review AB2):
    /// otherwise the row is kept, usable, without its bytes, and [`GivenUp::kept`] says so.
    pub(crate) async fn give_up_write(
        &self,
        hold: &Hold,
        abandon: bool,
        storages: &StorageRegistry,
    ) -> Result<GivenUp> {
        let mut kept = false;
        if abandon
            && self
                .delete_where(
                    hold.file_id,
                    Guard::Abandoned,
                    RemovalCause::Delete,
                    storages,
                )
                .await?
                .is_none()
        {
            kept = self
                .db
                .execute(
                    &Query::update()
                        .table("files")
                        .value("storing_since", Expr::val(Option::<Timestamp>::None))
                        .and_where(Expr::col("id").eq(hold.file_id))
                        .and_where(Expr::col("storing_since").is_not_null())
                        .to_owned(),
                )
                .await?
                > 0;
        }
        self.db.retry_transient(|| self.release_hold(hold)).await?;
        Ok(GivenUp {
            pending: self.remove_objects_of(hold.file_id, storages).await?,
            kept,
        })
    }

    /// The writer's side of giving an object up ([`give_up_write`](Self::give_up_write)), in
    /// one transaction that locks the record.
    async fn release_hold(&self, hold: &Hold) -> Result<()> {
        let mut tx = self.db.begin_write().await?;
        let now = self.database_now_in(&mut tx).await?;
        let record: Option<HoldAndClaim> = tx
            .fetch_optional(
                &Query::select()
                    .columns(["holder", "held_until", "claimed_by", "claimed_until"])
                    .from("file_removals")
                    .cond_where(hold.of_object())
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?;
        let live = |token: Option<Uuid>, until: Option<Timestamp>| {
            token.is_some() && until.is_some_and(|until| until > now)
        };
        let due_now = [
            ("holder", Expr::val(Option::<Uuid>::None)),
            ("held_until", Expr::val(Option::<Timestamp>::None)),
            ("removed_at", Expr::val(Option::<Timestamp>::None)),
            ("verified_at", Expr::val(Option::<Timestamp>::None)),
        ];
        match record {
            None => {
                let object = (hold.backend.clone(), hold.storage_key.clone());
                let mut insert = removal_records(
                    hold.file_id,
                    RemovalCause::Collect,
                    &[&object],
                    now,
                    now,
                    None,
                    &[],
                )?;
                // Unless a writer took it meanwhile: that writer owns the key.
                insert.on_conflict(insert_ignore(&["backend", "storage_key"]));
                tx.execute(&insert).await?;
            }
            Some((holder, held_until, _, _))
                if holder != Some(hold.token) && live(holder, held_until) => {}
            Some((_, _, claimed_by, claimed_until)) if live(claimed_by, claimed_until) => {
                tx.execute(
                    &Query::update()
                        .table("file_removals")
                        .values(due_now)
                        .value("next_attempt_at", Expr::val(claimed_until))
                        .cond_where(hold.of_object())
                        .to_owned(),
                )
                .await?;
            }
            Some(_) => {
                tx.execute(
                    &Query::update()
                        .table("file_removals")
                        .values(due_now)
                        .values([
                            ("claimed_by", Expr::val(Option::<Uuid>::None)),
                            ("claimed_until", Expr::val(Option::<Timestamp>::None)),
                            ("next_attempt_at", Expr::val(now)),
                        ])
                        .cond_where(hold.of_object())
                        .to_owned(),
                )
                .await?;
            }
        }
        tx.commit().await
    }
}

/// A record's hold and claim: `holder`, `held_until`, `claimed_by`, `claimed_until`.
type HoldAndClaim = (
    Option<Uuid>,
    Option<Timestamp>,
    Option<Uuid>,
    Option<Timestamp>,
);

/// What giving up a write did ([`FileStore::give_up_write`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GivenUp {
    /// The file's objects still not confirmed gone (the removal job retries them).
    pub pending: u64,
    /// An abandoned upload's row was kept, without its bytes, because something names it.
    pub kept: bool,
}
