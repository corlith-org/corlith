//! File records, quotas, usage tracking and garbage collection.
//!
//! A file starts **temporary** (just uploaded). Entity saves record which fields reference
//! it ([`FileStore::sync_references`]), which makes it **permanent**; when its last
//! reference goes it becomes temporary again. [`FileStore::collect_garbage`] (for a
//! scheduled job) deletes temporary, unreferenced files once they have not changed for a
//! grace period, together with their derivatives and stored bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use corlith_cache::Clock;
use corlith_core::{Error, Identifier, Result, msg};
use corlith_db::sea_query::{Asterisk, Cond, Expr, ExprTrait, Func, Order, Query};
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
    /// Only while nothing references it and no save claimed or released it since `before`
    /// (a file never claimed since its upload is not waited for).
    Unreferenced { before: Timestamp },
    /// Only while it is temporary, unreferenced and unchanged since `before`.
    Garbage { before: Timestamp },
}

fn not_referenced() -> corlith_db::sea_query::SimpleExpr {
    Expr::col("id").not_in_subquery(
        Query::select()
            .column("file_id")
            .from("file_references")
            .to_owned(),
    )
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

    /// Delete a file: its row (with references and derivative rows), its quota usage, and
    /// then its stored bytes and derivatives. `false` if it did not exist.
    pub async fn delete(&self, id: Uuid, storages: &StorageRegistry) -> Result<bool> {
        Ok(self
            .delete_where(id, Guard::None, storages)
            .await?
            .is_some())
    }

    /// Delete a file nothing references, checked by the deleting statement itself: `false`
    /// if it does not exist, a conflict ([`IN_USE`]) while an entity references it or a save
    /// claimed or released it within [`RECENT_CLAIM`] (its reference may be about to be
    /// recorded). A file whose deletion races a save is never deleted under the save.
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

    /// How many references each of `ids` has (files without any are left out).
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
                delete.and_where(not_referenced()).cond_where(
                    Cond::any()
                        .add(Expr::col("updated_at").lt(before))
                        .add(Expr::col("updated_at").equals("created_at")),
                );
            }
            Guard::Garbage { before } => {
                delete
                    .and_where(Expr::col("status").eq(FileStatus::Temporary.as_str()))
                    .and_where(Expr::col("updated_at").lt(before))
                    .and_where(not_referenced());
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
    /// replacing what was recorded before. Referenced files become permanent; files that
    /// lost their last reference become temporary (and so collectable after the grace
    /// period). Ids of files that do not exist are ignored.
    pub async fn sync_references(
        &self,
        entity_type: &Identifier,
        entity_id: Uuid,
        references: &[(Identifier, Uuid)],
    ) -> Result<()> {
        let now = self.now();
        let mut tx = self.db.begin_write().await?;
        let previous: Vec<(Uuid,)> = tx
            .fetch_all(
                &Query::select()
                    .column("file_id")
                    .from("file_references")
                    .and_where(Expr::col("entity_id").eq(entity_id))
                    .to_owned(),
            )
            .await?;
        tx.execute(
            &Query::delete()
                .from_table("file_references")
                .and_where(Expr::col("entity_id").eq(entity_id))
                .to_owned(),
        )
        .await?;
        let wanted: BTreeSet<Uuid> = references.iter().map(|(_, file)| *file).collect();
        let existing: BTreeSet<Uuid> = if wanted.is_empty() {
            BTreeSet::new()
        } else {
            tx.fetch_all::<(Uuid,)>(
                &Query::select()
                    .column("id")
                    .from("files")
                    .and_where(Expr::col("id").is_in(wanted.iter().copied()))
                    .to_owned(),
            )
            .await?
            .into_iter()
            .map(|(id,)| id)
            .collect()
        };
        for missing in wanted.difference(&existing) {
            tracing::warn!(file = %missing, entity = %entity_id, "a saved entity references a file that does not exist");
        }
        let rows: BTreeMap<(Uuid, &str), ()> = references
            .iter()
            .filter(|(_, file)| existing.contains(file))
            .map(|(field, file)| ((*file, field.as_str()), ()))
            .collect();
        if !rows.is_empty() {
            let mut insert = Query::insert();
            insert.into_table("file_references").columns([
                "file_id",
                "entity_id",
                "entity_type",
                "field_name",
            ]);
            for (file, field) in rows.keys() {
                insert
                    .values([
                        (*file).into(),
                        entity_id.into(),
                        entity_type.as_str().into(),
                        (*field).into(),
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
        }
        let released: Vec<Uuid> = previous
            .into_iter()
            .map(|(id,)| id)
            .filter(|id| !existing.contains(id))
            .collect();
        if !released.is_empty() {
            tx.execute(
                &Query::update()
                    .table("files")
                    .values([
                        ("status", Expr::val(FileStatus::Temporary.as_str())),
                        ("updated_at", Expr::val(now)),
                    ])
                    .and_where(Expr::col("id").is_in(released))
                    .and_where(
                        Expr::col("id").not_in_subquery(
                            Query::select()
                                .column("file_id")
                                .from("file_references")
                                .to_owned(),
                        ),
                    )
                    .to_owned(),
            )
            .await?;
        }
        tx.commit().await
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
                    .and_where(
                        Expr::col("id").not_in_subquery(
                            Query::select()
                                .column("file_id")
                                .from("file_references")
                                .to_owned(),
                        ),
                    )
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
