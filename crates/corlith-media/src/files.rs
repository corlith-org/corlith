//! File records, quotas, usage tracking and garbage collection.
//!
//! A file starts **temporary** (just uploaded). Whatever names it is recorded in
//! `file_references` — entity saves, in their own transaction
//! ([`FileStore::record_entity_in`]: the fields showing it, the values naming it, each
//! revision naming it) and every other holder ([`FileStore::record_held_in`]) — which makes it
//! **permanent**; when its last reference goes it becomes temporary again.
//! [`FileStore::collect_garbage`] (for a scheduled job) deletes temporary, unreferenced files
//! once they have not changed for a grace period, together with their derivatives and stored
//! bytes. Deletion through the library ([`FileStore::delete_unreferenced`]) is refused only
//! while something uses the file live; an administrator's purge ([`FileStore::delete`])
//! deletes it whatever names it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use corlith_cache::Clock;
use corlith_core::{Error, Identifier, Result, msg};
use corlith_db::sea_query::{Asterisk, Cond, Expr, ExprTrait, Func, Order, Query, SelectStatement};
use corlith_db::{Db, Timestamp, Tx, insert_ignore};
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
    /// Stored objects that could not be deleted (logged; the rows are gone).
    pub failed_objects: u64,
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
/// rather than in a file field (formatted text, a link), written by someone who may attach
/// the file (or held since such a write): kept, and in use (the library refuses to delete
/// it); never served through it.
pub const NAMED: &str = "~named";
/// The marker of a file an entity's values name, written by someone who may not attach it
/// (someone else's private file pasted into one's own text): kept from collection only — its
/// owner may still delete it (thirty-second review Y1).
pub const CITED: &str = "~cited";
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
pub const KEEPS_ONLY: [&str; 3] = [REVISION, CITED, DRAFT];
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
    let existing: BTreeSet<Uuid> = tx
        .fetch_all::<(Uuid,)>(
            &Query::select()
                .column("id")
                .from("files")
                .and_where(Expr::col("id").is_in(wanted.iter().copied()))
                .to_owned(),
        )
        .await?
        .into_iter()
        .map(|(id,)| id)
        .collect();
    let rows: Vec<&(Uuid, String)> = rows
        .iter()
        .filter(|(file, _)| existing.contains(file))
        .collect();
    if rows.is_empty() {
        return Ok(existing);
    }
    let mut insert = Query::insert();
    insert.into_table("file_references").columns([
        "file_id",
        "entity_id",
        "entity_type",
        "field_name",
    ]);
    for (file, field) in rows {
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
    tx.execute(
        &Query::update()
            .table("files")
            .values([
                ("status", Expr::val(FileStatus::Permanent.as_str())),
                ("updated_at", Expr::val(now)),
            ])
            .and_where(Expr::col("id").is_in(existing.iter().copied()))
            .and_where(Expr::col("status").eq(FileStatus::Temporary.as_str()))
            .to_owned(),
    )
    .await?;
    Ok(existing)
}

/// Make `released` files that nothing names any more temporary (their grace period starts
/// now), in `tx`.
async fn release_in(tx: &mut Tx, released: Vec<Uuid>, now: Timestamp) -> Result<()> {
    if released.is_empty() {
        return Ok(());
    }
    tx.execute(
        &Query::update()
            .table("files")
            .values([
                ("status", Expr::val(FileStatus::Temporary.as_str())),
                ("updated_at", Expr::val(now)),
            ])
            .and_where(Expr::col("id").is_in(released))
            .and_where(unused())
            .to_owned(),
    )
    .await
    .map(drop)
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
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<FileRow> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(COLUMNS)
                    .from("files")
                    .and_where(Expr::col("id").is_in(ids.iter().copied()))
                    .to_owned(),
            )
            .await?;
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

    /// Insert `record`, refusing it (nothing written) if it would exceed `quotas`.
    pub(crate) async fn insert(&self, record: &FileRecord, quotas: &Quotas) -> Result<()> {
        let mut tx = self.db.begin_write().await?;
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
    /// Y1): its row (with every reference and derivative row), its quota usage, and then its
    /// stored bytes and derivatives. What named it is left naming nothing. `false` if it did
    /// not exist.
    pub async fn delete(&self, id: Uuid, storages: &StorageRegistry) -> Result<bool> {
        Ok(self
            .delete_where(id, Guard::None, storages)
            .await?
            .is_some())
    }

    /// Delete a file nothing uses live, checked by the deleting statement itself: `false` if
    /// it does not exist, a conflict ([`IN_USE`]) while a row other than [`KEEPS_ONLY`] names
    /// it (a field, a name its writer could attach, configuration, a key/value entry, a
    /// redirect) or a save claimed or released it within [`RECENT_CLAIM`] (its reference may be
    /// about to be recorded). A file whose deletion races a save is never deleted under the
    /// save. An earlier revision, an unsaved working copy or someone else's text naming it
    /// never refuses it (thirty-second review Y1).
    pub async fn delete_unreferenced(&self, id: Uuid, storages: &StorageRegistry) -> Result<bool> {
        let before = Timestamp::saturating(
            self.clock.now()
                - chrono::TimeDelta::from_std(RECENT_CLAIM).unwrap_or(chrono::TimeDelta::MAX),
        );
        match self
            .delete_where(id, Guard::Unreferenced { before }, storages)
            .await?
        {
            Some(_) => Ok(true),
            None if self.find(&[id]).await?.is_empty() => Ok(false),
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
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let rows: Vec<(Uuid, i64)> = self
            .db
            .fetch_all(
                &Query::select()
                    .column("file_id")
                    .expr(Func::count(Expr::col(Asterisk)))
                    .from("file_references")
                    .and_where(Expr::col("file_id").is_in(ids.iter().copied()))
                    .and_where(Expr::col("field_name").is_not_in(KEEPS_ONLY))
                    .group_by_col("file_id")
                    .to_owned(),
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|(id, count)| (id, unsigned(count)))
            .collect())
    }

    /// Delete `id`; with `garbage_before`, only while it is temporary, unreferenced and
    /// unchanged since that cutoff, checked by the deleting statement itself, so a file
    /// claimed meanwhile ([`claim_for_save`](Self::claim_for_save)) or referenced
    /// meanwhile survives. Returns the bytes freed and how many objects failed to delete.
    async fn delete_where(
        &self,
        id: Uuid,
        guard: Guard,
        storages: &StorageRegistry,
    ) -> Result<Option<(u64, u64)>> {
        let mut tx = self.db.begin_write().await?;
        let Some(row) = tx
            .fetch_optional::<FileRow>(
                &Query::select()
                    .columns(COLUMNS)
                    .from("files")
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await?
        else {
            return Ok(None);
        };
        let record = FileRecord::try_from(row)?;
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
        tx.commit().await?;
        let mut failed = 0;
        let objects = std::iter::once((
            record.backend.clone(),
            record.storage_key.as_str().to_owned(),
        ))
        .chain(derivatives);
        for (backend, key) in objects {
            let deleted = match (storages.get(&backend), StorageKey::parse(&key)) {
                (Ok(storage), Ok(key)) => storage.delete(&key).await,
                (Err(error), _) | (_, Err(error)) => Err(error),
            };
            if let Err(error) = deleted {
                tracing::warn!(file = %id, %error, "a deleted file's stored object could not be removed");
                failed += 1;
            }
        }
        Ok(Some((record.size, failed)))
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
    /// name: its fields show their files; a file its values name is [`NAMED`] (in use) when
    /// `may_attach` says the writer may attach it (given the file's owner) or the entity named
    /// it so already, and [`CITED`] (kept only) otherwise. `revision`, when the write made one,
    /// is recorded as a holder of everything that revision names ([`REVISION`]): a file the
    /// entity stops naming stays kept while a revision that names it exists.
    pub async fn record_entity_in(
        &self,
        tx: &mut Tx,
        entity_type: &str,
        entity_id: Uuid,
        files: &EntityFiles,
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
            let already: BTreeSet<Uuid> = tx
                .fetch_all::<(Uuid,)>(
                    &Query::select()
                        .column("file_id")
                        .from("file_references")
                        .cond_where(of_holder(entity_type, entity_id))
                        .and_where(Expr::col("field_name").eq(NAMED))
                        .to_owned(),
                )
                .await?
                .into_iter()
                .map(|(file,)| file)
                .collect();
            let owners: BTreeMap<Uuid, Option<Uuid>> = tx
                .fetch_all::<(Uuid, Option<Uuid>)>(
                    &Query::select()
                        .columns(["id", "owner_id"])
                        .from("files")
                        .and_where(Expr::col("id").is_in(named.iter().copied()))
                        .to_owned(),
                )
                .await?
                .into_iter()
                .collect();
            for (file, owner) in owners {
                let marker = if already.contains(&file) || may_attach(owner) {
                    NAMED
                } else {
                    CITED
                };
                rows.insert((file, marker.to_owned()));
            }
        }
        record_in(tx, entity_type, entity_id, &rows, now).await
    }

    /// Add, removing nothing, what `entity_id` names in its values (`named`, with each file's
    /// owner decided by `may_attach` as in [`record_entity_in`](Self::record_entity_in)) and
    /// what each of its revisions names (`revisions`), leaving out what is already recorded:
    /// for recording what was stored before these were recorded with each save. Rows of the
    /// earlier record of revisions (kept per entity, not per revision) are replaced by these.
    pub async fn keep_for_entity_in(
        &self,
        tx: &mut Tx,
        entity_type: &str,
        entity_id: Uuid,
        named: &BTreeSet<Uuid>,
        may_attach: &(dyn Fn(Option<Uuid>) -> bool + Send + Sync),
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
            let owners: Vec<(Uuid, Option<Uuid>)> = tx
                .fetch_all(
                    &Query::select()
                        .columns(["id", "owner_id"])
                        .from("files")
                        .and_where(Expr::col("id").is_in(wanted))
                        .to_owned(),
                )
                .await?;
            let rows = owners
                .into_iter()
                .map(|(file, owner)| {
                    let marker = if may_attach(owner) { NAMED } else { CITED };
                    (file, marker.to_owned())
                })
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
        if ids.is_empty() {
            return Ok(());
        }
        self.db
            .execute(
                &Query::update()
                    .table("files")
                    .value("updated_at", Expr::val(self.now()))
                    .and_where(Expr::col("id").is_in(ids.iter().copied()))
                    .and_where(Expr::col("status").eq(FileStatus::Temporary.as_str()))
                    .to_owned(),
            )
            .await
            .map(drop)
    }

    /// Where `file_id` is referenced.
    pub async fn references(&self, file_id: Uuid) -> Result<Vec<FileReference>> {
        let rows: Vec<(Uuid, String, String)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["entity_id", "entity_type", "field_name"])
                    .from("file_references")
                    .and_where(Expr::col("file_id").eq(file_id))
                    .to_owned(),
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|(entity_id, entity_type, field_name)| FileReference {
                entity_id,
                entity_type,
                field_name,
            })
            .collect())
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
            if let Some((bytes, failed)) = self
                .delete_where(id, Guard::Garbage { before: cutoff }, storages)
                .await?
            {
                report.files += 1;
                report.bytes += bytes;
                report.failed_objects += failed;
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

    /// Record a generated derivative (a no-op if it is already recorded). Fails with
    /// `NotFound` if the file was deleted meanwhile.
    pub(crate) async fn record_derivative(
        &self,
        file_id: Uuid,
        rendition: &Identifier,
        digest: &str,
        derivative: &DerivativeRecord,
    ) -> Result<()> {
        let inserted = self
            .db
            .execute(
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
                        file_id.into(),
                        rendition.as_str().into(),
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
            .await;
        match inserted {
            Ok(_) => Ok(()),
            Err(Error::Conflict(_)) => Err(Error::not_found("file")),
            Err(error) => Err(error),
        }
    }
}
