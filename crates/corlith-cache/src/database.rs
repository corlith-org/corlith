//! The database tier: entries and tag versions in the application database, shared by
//! every instance, on Postgres, MySQL/MariaDB and SQLite alike.
//!
//! * **Invalidation** takes the row lock on `cache_state`, increments the sequence and
//!   writes it as the version of every invalidated tag, in one transaction: O(tags), never
//!   O(entries), and serialized so versions are strictly increasing in commit order.
//! * **Reads are strict**: an entry is returned only if its stamp is at or above the floor
//!   and no tag of it has a version above its stamp, checked against the committed rows on
//!   every read. The database tier is never stale.
//! * **Quotas**: every write locks its bin's usage row and refuses an entry that would
//!   take the bin over its limits after expired entries of the bin were removed.
//! * **Pruning** ([`DatabaseBackend::prune`], for a scheduled job): removes expired entries,
//!   compacts tag rows older than the retention by raising the floor, and removes entries
//!   below the floor.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Dialect, Timestamp, Tx, frag, insert_ignore, upsert};
use sha2::{Digest, Sha256};

use crate::backend::{BinSpec, BinUsage, CacheBackend, Entry, Stamp, Tier};
use crate::clock::{Clock, delta};
use crate::tag::Tag;

/// Rows per multi-row statement.
const BATCH: usize = 200;

/// A sync read: the sequence and floor, and tags invalidated since a cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changes {
    pub seq: Stamp,
    pub floor: Stamp,
    pub tags: Vec<(String, Stamp)>,
    /// More tags changed than were asked for: the caller should raise its floor instead.
    pub truncated: bool,
}

/// What one [`DatabaseBackend::prune`] run removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneReport {
    /// Expired entries and entries below the floor.
    pub entries: u64,
    /// Tag rows compacted into the floor.
    pub tags: u64,
    /// The floor after the run.
    pub floor: Stamp,
}

/// Work a test runs between a sync's sequence read and its tag read (feature `testing`).
#[cfg(feature = "testing")]
pub type BetweenReads =
    Box<dyn FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send>;

/// Where [`BetweenReads`] waits for the next sync (feature `testing`).
#[cfg(feature = "testing")]
#[derive(Clone, Default)]
struct Pause(Arc<std::sync::Mutex<Option<BetweenReads>>>);

#[cfg(feature = "testing")]
impl std::fmt::Debug for Pause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pause")
    }
}

#[cfg(feature = "testing")]
impl Pause {
    fn take(&self) -> Option<BetweenReads> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

/// The cache tables in the application database. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct DatabaseBackend {
    db: Db,
    clock: Arc<dyn Clock>,
    #[cfg(feature = "testing")]
    pause: Pause,
}

type EntryRow = (Option<String>, Json<Vec<String>>, i64, Option<Timestamp>);

impl DatabaseBackend {
    /// A backend on `db`, whose schema ([`SCHEMA`](crate::SCHEMA)) must be applied.
    pub fn new(db: Db, clock: Arc<dyn Clock>) -> Self {
        Self {
            db,
            clock,
            #[cfg(feature = "testing")]
            pause: Pause::default(),
        }
    }

    /// Run `work` once, inside the next sync, between its sequence read and its tag read
    /// (feature `testing`: an exact interleaving of a sync with other instances'
    /// invalidations). Shared by every clone of this backend.
    #[cfg(feature = "testing")]
    pub fn between_sync_reads(&self, work: BetweenReads) {
        *self
            .pause
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(work);
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    fn now(&self) -> Result<Timestamp> {
        Ok(Timestamp::saturating(self.clock.now()))
    }

    /// `(seq, floor)`.
    async fn state(&self) -> Result<(Stamp, Stamp)> {
        self.db
            .fetch_one(
                &Query::select()
                    .columns(["seq", "floor"])
                    .from("cache_state")
                    .and_where(Expr::col("id").eq(1))
                    .to_owned(),
            )
            .await
    }

    /// Invalidate `tags`; returns the sequence number they now carry.
    pub(crate) async fn invalidate(&self, tags: &[Tag]) -> Result<Stamp> {
        let mut tx = self.db.begin_write().await?;
        let seq = self.invalidate_with(&mut tx, tags).await?;
        tx.commit().await?;
        Ok(seq)
    }

    /// Bump the sequence inside `tx` and return it. Takes the `cache_state` row lock until
    /// `tx` ends, which serialises invalidations in commit order.
    async fn bump(tx: &mut Tx) -> Result<Stamp> {
        tx.execute(
            &Query::update()
                .table("cache_state")
                .value("seq", Expr::col("seq").add(1))
                .and_where(Expr::col("id").eq(1))
                .to_owned(),
        )
        .await?;
        let (seq,): (i64,) = tx
            .fetch_one(
                &Query::select()
                    .column("seq")
                    .from("cache_state")
                    .and_where(Expr::col("id").eq(1))
                    .to_owned(),
            )
            .await?;
        Ok(seq)
    }

    /// [`invalidate`](Self::invalidate) inside the caller's transaction.
    pub(crate) async fn invalidate_with(&self, tx: &mut Tx, tags: &[Tag]) -> Result<Stamp> {
        let tags: BTreeSet<&str> = tags.iter().map(Tag::as_str).collect();
        let now = self.now()?;
        let seq = Self::bump(tx).await?;
        let tags: Vec<&str> = tags.into_iter().collect();
        for chunk in tags.chunks(BATCH) {
            let mut insert = Query::insert();
            insert
                .into_table("cache_tags")
                .columns(["tag", "version", "invalidated_at"]);
            for tag in chunk {
                insert
                    .values([(*tag).into(), seq.into(), now.into()])
                    .map_err(Error::internal)?;
            }
            insert.on_conflict(upsert(&["tag"], &["version", "invalidated_at"]));
            tx.execute(&insert).await?;
        }
        Ok(seq)
    }

    /// Invalidate everything stored so far: the next sequence number becomes the floor.
    pub(crate) async fn invalidate_everything(&self) -> Result<Stamp> {
        let mut tx = self.db.begin_write().await?;
        let seq = Self::bump(&mut tx).await?;
        tx.execute(
            &Query::update()
                .table("cache_state")
                .value("floor", seq)
                .and_where(Expr::col("id").eq(1))
                .to_owned(),
        )
        .await?;
        tx.commit().await?;
        Ok(seq)
    }

    /// The sequence, then at most `limit` tags with a version above `since` — whatever their
    /// version, above the sequence too — then the floor.
    ///
    /// The view this returns is complete up to `seq`: every invalidation with a version at or
    /// below `seq` committed before the sequence was read (invalidations take the
    /// `cache_state` row lock in turn, so versions follow commit order), and its tag's row then
    /// holds that version or a newer one, which the tag read returns because it has no upper
    /// bound. Bounding it by `seq` lost a tag invalidated at or below `seq` and again between
    /// the two reads: its one row already held the newer version (thirtieth review W1). A row
    /// above `seq` only makes the view stricter.
    ///
    /// The floor is read *last*: pruning raises the floor and deletes the tag rows it
    /// compacted in one transaction, so a tag row missing from the tag read always comes
    /// with a floor visible to the later read.
    pub(crate) async fn changes(&self, since: Stamp, limit: usize) -> Result<Changes> {
        let (seq, _) = self.state().await?;
        #[cfg(feature = "testing")]
        if let Some(work) = self.pause.take() {
            work().await;
        }
        let rows: Vec<(String, i64)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["tag", "version"])
                    .from("cache_tags")
                    .and_where(Expr::col("version").gt(since))
                    .limit(u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1))
                    .to_owned(),
            )
            .await?;
        let (_, floor) = self.state().await?;
        let truncated = rows.len() > limit;
        Ok(Changes {
            seq,
            floor,
            tags: if truncated { Vec::new() } else { rows },
            truncated,
        })
    }

    /// Whether an entry with `stamp` and `tags` is still valid. Tag versions are read
    /// before the floor, for the reason given at [`changes`](Self::changes).
    async fn is_valid(&self, stamp: Stamp, tags: &[String]) -> Result<bool> {
        if !tags.is_empty() {
            let (newest,): (Option<i64>,) = self
                .db
                .fetch_one(
                    &Query::select()
                        .expr(Func::max(Expr::col("version")))
                        .from("cache_tags")
                        .and_where(Expr::col("tag").is_in(tags.iter().map(String::as_str)))
                        .to_owned(),
                )
                .await?;
            if newest.is_some_and(|newest| newest > stamp) {
                return Ok(false);
            }
        }
        let (_, floor) = self.state().await?;
        Ok(stamp >= floor)
    }

    /// Remove expired entries and entries below the floor, after compacting tag rows
    /// invalidated more than `retention` ago into the floor. For a scheduled job.
    ///
    /// Compaction trades precision for space: entries computed before the newest compacted
    /// invalidation become invalid even if none of their own tags was invalidated. Keep the
    /// retention well above the useful lifetime of permanent entries (days, not minutes).
    pub async fn prune(&self, retention: Duration) -> Result<PruneReport> {
        let now = self.clock.now();
        let cutoff = Timestamp::saturating(now - delta(retention));
        let mut report = PruneReport::default();
        let (newest_old,): (Option<i64>,) = self
            .db
            .fetch_one(
                &Query::select()
                    .expr(Func::max(Expr::col("version")))
                    .from("cache_tags")
                    .and_where(Expr::col("invalidated_at").lt(cutoff))
                    .to_owned(),
            )
            .await?;
        let (_, mut floor) = self.state().await?;
        if let Some(compact) = newest_old.filter(|compact| *compact > floor) {
            let mut tx = self.db.begin_write().await?;
            tx.execute(
                &Query::update()
                    .table("cache_state")
                    .value("floor", compact)
                    .and_where(Expr::col("id").eq(1))
                    .and_where(Expr::col("floor").lt(compact))
                    .to_owned(),
            )
            .await?;
            report.tags = tx
                .execute(
                    &Query::delete()
                        .from_table("cache_tags")
                        .and_where(Expr::col("version").lte(compact))
                        .to_owned(),
                )
                .await?;
            tx.commit().await?;
            floor = compact;
        }
        report.floor = floor;
        let bins: Vec<(String,)> = self
            .db
            .fetch_all(&Query::select().column("bin").from("cache_bins").to_owned())
            .await?;
        let now = Timestamp::saturating(now);
        for (bin,) in bins {
            let mut tx = self.db.begin_write().await?;
            lock_usage(&mut tx, &bin).await?;
            report.entries += tx
                .execute(
                    &Query::delete()
                        .from_table("cache_entries")
                        .and_where(Expr::col("bin").eq(bin.as_str()))
                        .and_where(
                            Expr::col("expires_at")
                                .lte(now)
                                .or(Expr::col("stamp").lt(floor)),
                        )
                        .to_owned(),
                )
                .await?;
            recount(&mut tx, &bin).await?;
            tx.commit().await?;
        }
        Ok(report)
    }
}

/// The entry id: the SHA-256 of the key, in hex.
fn entry_id(key: &str) -> String {
    hex::encode(Sha256::digest(key.as_bytes()))
}

fn entry_where(bin: &str, key: &str) -> Expr {
    Expr::col("bin")
        .eq(bin)
        .and(Expr::col("id").eq(entry_id(key)))
}

fn signed(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

fn unsigned(count: i64) -> u64 {
    u64::try_from(count).unwrap_or(0)
}

/// Create the bin's usage row if needed and lock it until the transaction ends;
/// `(entries, bytes)`.
async fn lock_usage(tx: &mut Tx, bin: &str) -> Result<(u64, u64)> {
    tx.execute(
        &Query::insert()
            .into_table("cache_bins")
            .columns(["bin", "entries", "bytes"])
            .values([bin.into(), 0_i64.into(), 0_i64.into()])
            .map_err(Error::internal)?
            .on_conflict(insert_ignore(&["bin"]))
            .to_owned(),
    )
    .await?;
    let (entries, bytes): (i64, i64) = tx
        .fetch_one(
            &Query::select()
                .columns(["entries", "bytes"])
                .from("cache_bins")
                .and_where(Expr::col("bin").eq(bin))
                .lock_exclusive()
                .to_owned(),
        )
        .await?;
    Ok((unsigned(entries), unsigned(bytes)))
}

/// Recompute a bin's usage from its entries (inside the transaction holding its lock).
async fn recount(tx: &mut Tx, bin: &str) -> Result<(u64, u64)> {
    // SUM is numeric on Postgres and DECIMAL on MySQL: cast back to a 64-bit integer.
    let total = match tx.dialect() {
        Dialect::Postgres => "CAST(COALESCE(SUM(size), 0) AS BIGINT)",
        Dialect::MySql => "CAST(COALESCE(SUM(size), 0) AS SIGNED)",
        Dialect::Sqlite => "COALESCE(SUM(size), 0)",
    };
    let (entries, bytes): (i64, Option<i64>) = tx
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .expr(frag(tx.dialect(), total, Vec::<i64>::new())?)
                .from("cache_entries")
                .and_where(Expr::col("bin").eq(bin))
                .to_owned(),
        )
        .await?;
    let usage = (unsigned(entries), unsigned(bytes.unwrap_or(0)));
    save_usage(tx, bin, usage).await?;
    Ok(usage)
}

async fn save_usage(tx: &mut Tx, bin: &str, (entries, bytes): (u64, u64)) -> Result<()> {
    tx.execute(
        &Query::update()
            .table("cache_bins")
            .values([
                ("entries", Expr::val(signed(entries))),
                ("bytes", Expr::val(signed(bytes))),
            ])
            .and_where(Expr::col("bin").eq(bin))
            .to_owned(),
    )
    .await
    .map(drop)
}

async fn stored_size(tx: &mut Tx, bin: &str, key: &str) -> Result<Option<u64>> {
    Ok(tx
        .fetch_optional::<(i64,)>(
            &Query::select()
                .column("size")
                .from("cache_entries")
                .and_where(entry_where(bin, key))
                .to_owned(),
        )
        .await?
        .map(|(size,)| unsigned(size)))
}

/// Remove the entry under `key` inside `tx`, adjusting usage.
async fn remove_entry(tx: &mut Tx, bin: &str, key: &str, usage: (u64, u64)) -> Result<(u64, u64)> {
    let Some(size) = stored_size(tx, bin, key).await? else {
        return Ok(usage);
    };
    tx.execute(
        &Query::delete()
            .from_table("cache_entries")
            .and_where(entry_where(bin, key))
            .to_owned(),
    )
    .await?;
    let usage = (usage.0.saturating_sub(1), usage.1.saturating_sub(size));
    save_usage(tx, bin, usage).await?;
    Ok(usage)
}

fn decode(row: EntryRow, now: DateTime<Utc>) -> Result<Option<(Entry, Vec<String>)>> {
    let (value, Json(tags), stamp, expires_at) = row;
    let expires_at = expires_at.map(|at| at.as_datetime());
    if expires_at.is_some_and(|at| at <= now) {
        return Ok(None);
    }
    let value = value
        .map(|text| STANDARD.decode(text))
        .transpose()
        .map_err(|_| Error::storage("a cache entry is not valid base64"))?;
    let parsed = tags
        .iter()
        .map(|tag| Tag::new(tag.as_str()))
        .collect::<Result<Vec<_>>>()?;
    Ok(Some((
        Entry {
            value,
            tags: parsed,
            stamp,
            expires_at,
        },
        tags,
    )))
}

#[async_trait]
impl CacheBackend for DatabaseBackend {
    async fn snapshot(&self) -> Result<Stamp> {
        Ok(self.state().await?.0)
    }

    /// As every write keeps it, bin by bin.
    async fn usage(&self) -> Result<Vec<BinUsage>> {
        let rows: Vec<(String, i64, i64)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["bin", "entries", "bytes"])
                    .from("cache_bins")
                    .to_owned(),
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|(bin, entries, bytes)| BinUsage {
                tier: Tier::Database,
                bin,
                entries: unsigned(entries),
                bytes: unsigned(bytes),
            })
            .collect())
    }

    async fn get(&self, bin: &BinSpec, key: &str) -> Result<Option<Entry>> {
        let row: Option<EntryRow> = self
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["value", "tags", "stamp", "expires_at"])
                    .from("cache_entries")
                    .and_where(entry_where(&bin.storage_name(), key))
                    .to_owned(),
            )
            .await?;
        let Some((entry, tags)) = row
            .map(|row| decode(row, self.clock.now()))
            .transpose()?
            .flatten()
        else {
            return Ok(None);
        };
        Ok(self.is_valid(entry.stamp, &tags).await?.then_some(entry))
    }

    async fn set(&self, bin: &BinSpec, key: &str, entry: Entry) -> Result<bool> {
        let storage = bin.storage_name();
        let name = storage.as_str();
        let size = entry.size(key);
        let limits = bin.limits;
        let now = self.clock.now();
        let mut tx = self.db.begin_write().await?;
        let usage = lock_usage(&mut tx, name).await?;
        let mut usage = remove_entry(&mut tx, name, key, usage).await?;
        let fits = |(entries, bytes): (u64, u64)| {
            entries < limits.max_entries && bytes.saturating_add(size) <= limits.max_bytes
        };
        let storable = size <= limits.max_entry_bytes && size <= limits.max_bytes;
        if storable && !fits(usage) {
            // Make room from the bin's own expired entries before refusing.
            tx.execute(
                &Query::delete()
                    .from_table("cache_entries")
                    .and_where(Expr::col("bin").eq(name))
                    .and_where(Expr::col("expires_at").lte(Timestamp::saturating(now)))
                    .to_owned(),
            )
            .await?;
            usage = recount(&mut tx, name).await?;
        }
        if !storable || !fits(usage) {
            tx.commit().await?;
            return Ok(false);
        }
        let tags: Vec<String> = entry
            .tags
            .iter()
            .map(|tag| tag.as_str().to_owned())
            .collect();
        let value: Option<String> = entry.value.as_ref().map(|bytes| STANDARD.encode(bytes));
        let expires_at: Option<Timestamp> = entry.expires_at.map(Timestamp::saturating);
        tx.execute(
            &Query::insert()
                .into_table("cache_entries")
                .columns([
                    "bin",
                    "id",
                    "value",
                    "tags",
                    "stamp",
                    "size",
                    "expires_at",
                    "created_at",
                ])
                .values([
                    name.into(),
                    entry_id(key).into(),
                    value.into(),
                    serde_json::Value::from(tags).into(),
                    entry.stamp.into(),
                    signed(size).into(),
                    expires_at.into(),
                    Timestamp::saturating(now).into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await?;
        save_usage(&mut tx, name, (usage.0 + 1, usage.1.saturating_add(size))).await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn delete(&self, bin: &BinSpec, key: &str) -> Result<()> {
        let storage = bin.storage_name();
        let name = storage.as_str();
        let mut tx = self.db.begin_write().await?;
        let usage = lock_usage(&mut tx, name).await?;
        remove_entry(&mut tx, name, key, usage).await?;
        tx.commit().await
    }

    async fn clear(&self, bin: &BinSpec) -> Result<()> {
        let storage = bin.storage_name();
        let name = storage.as_str();
        let mut tx = self.db.begin_write().await?;
        lock_usage(&mut tx, name).await?;
        tx.execute(
            &Query::delete()
                .from_table("cache_entries")
                .and_where(Expr::col("bin").eq(name))
                .to_owned(),
        )
        .await?;
        save_usage(&mut tx, name, (0, 0)).await?;
        tx.commit().await
    }

    async fn invalidate_tags(&self, tags: &[Tag]) -> Result<()> {
        if !tags.is_empty() {
            self.invalidate(tags).await?;
        }
        Ok(())
    }

    async fn invalidate_all(&self) -> Result<()> {
        self.invalidate_everything().await.map(drop)
    }

    async fn invalidate_in(&self, tx: &mut Tx, tags: &[Tag]) -> Result<bool> {
        if !tags.is_empty() {
            self.invalidate_with(tx, tags).await?;
        }
        Ok(true)
    }
}
