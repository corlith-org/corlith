//! Two tiers: a bounded memory store in front of the shared database.
//!
//! # Coherence across instances
//!
//! Each instance keeps the tag versions it knows ([`TagVersions`]) and validates memory
//! hits against them. Before serving from memory it *syncs* when the last sync began
//! `sync_interval` or longer ago: it reads the sequence and floor, then the tags whose
//! version moved since its cursor (O(changed tags), never O(entries)). Invalidations made
//! through this instance are applied locally at once.
//!
//! **Staleness bound (a security property: what a change hides is hidden on every instance
//! within it).** An entry whose tag was invalidated by a commit at `T` is never served from any
//! instance's memory tier once `sync_interval` (1 s by default) has passed after `T` on that
//! instance's monotonic clock: a read then either starts a sync or follows one that began after
//! `T`, and such a sync sees the invalidation, because
//!
//! * a sync is complete up to the sequence it applies — it reads every tag row with a version
//!   above its cursor, with no upper bound, so a tag invalidated again between its sequence
//!   read and its tag read is not lost (thirtieth review W1);
//! * the interval is measured on [`Clock::monotonic`], so a wall clock stepped back does not
//!   postpone the next sync (thirtieth review W2);
//! * a sync that fails fails the read: nothing is served from memory until one succeeds.
//!
//! The database tier is strict, so a memory miss never returns invalidated data.
//! `sync_interval = 0` syncs on every read.
//!
//! **Stamps come from this instance's view** (twenty-ninth review): the sequence its tag
//! versions were last synced at, never a later one. A value computed within the window may be
//! built from memory-tier reads that are as old as that view (which the bound allows); stamped
//! with the database's sequence *now*, it would claim to be newer than what it was built from
//! and stay valid after the window — on every instance, through the database tier. Stamped with
//! the view's sequence, it is invalid wherever an invalidation after that view is known: on
//! this instance from its next sync, on the others and in the database tier at once. So the
//! bound holds for what is computed from cached values too, and an entry one instance computes
//! while another invalidates one of its tags is invalid everywhere.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::Result;

use crate::backend::{BinSpec, BinUsage, CacheBackend, Entry, Stamp, TagVersions};
use crate::clock::Clock;
use crate::database::DatabaseBackend;
use crate::memory::{MemoryLimits, MemoryStore};
use crate::tag::Tag;

/// Memory in front of the database. See the [module docs](self).
#[derive(Debug)]
pub struct ChainBackend {
    front: MemoryStore,
    back: DatabaseBackend,
    versions: Mutex<TagVersions>,
    /// When the last sync began, on the clock's monotonic reading (never the wall time, which
    /// can step back: thirtieth review W2); held across the sync so concurrent readers wait for
    /// it.
    synced: tokio::sync::Mutex<Option<Duration>>,
    /// The highest sequence of an invalidation made through this instance: while it is ahead
    /// of the synced view, a snapshot syncs first, so what this instance computes after its
    /// own invalidation is not stamped below it.
    ahead: Mutex<Stamp>,
    interval: Duration,
    clock: Arc<dyn Clock>,
}

impl ChainBackend {
    pub fn new(
        limits: MemoryLimits,
        back: DatabaseBackend,
        sync_interval: Duration,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            front: MemoryStore::new(limits),
            back,
            versions: Mutex::new(TagVersions::new(limits.max_tracked_tags)),
            synced: tokio::sync::Mutex::new(None),
            ahead: Mutex::new(0),
            interval: sync_interval,
            clock,
        }
    }

    pub fn sync_interval(&self) -> Duration {
        self.interval
    }

    /// `(entries, bytes)` held by the memory tier.
    pub fn memory_usage(&self) -> (u64, u64) {
        self.front.usage()
    }

    fn note_ahead(&self, seq: Stamp) {
        let mut ahead = self.ahead.lock().unwrap_or_else(PoisonError::into_inner);
        *ahead = (*ahead).max(seq);
    }

    fn versions(&self) -> std::sync::MutexGuard<'_, TagVersions> {
        self.versions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sync tag versions from the database if the last sync began `interval` or longer ago.
    async fn sync(&self) -> Result<()> {
        self.sync_if(false).await
    }

    /// [`sync`](Self::sync), or now whatever the interval when `forced`.
    async fn sync_if(&self, forced: bool) -> Result<()> {
        let mut synced = self.synced.lock().await;
        let started = self.clock.monotonic();
        let due = forced
            || match *synced {
                None => true,
                Some(last) => last
                    .checked_add(self.interval)
                    .is_none_or(|next| next <= started),
            };
        if !due {
            return Ok(());
        }
        let cursor = self.versions().seq;
        let cap = self.front.limits().max_tracked_tags;
        let changes = self.back.changes(cursor, cap).await?;
        {
            let mut versions = self.versions();
            if changes.truncated {
                // Too many changes to track: everything older than now is invalid.
                versions.apply(changes.seq, changes.seq, []);
            } else {
                versions.apply(changes.seq, changes.floor, changes.tags);
            }
        }
        *synced = Some(started);
        Ok(())
    }
}

#[async_trait]
impl CacheBackend for ChainBackend {
    /// The sequence this instance's view of the tag versions was synced at (syncing first
    /// when due): see the module documentation.
    async fn snapshot(&self) -> Result<Stamp> {
        let ahead = *self.ahead.lock().unwrap_or_else(PoisonError::into_inner);
        let behind = self.versions().seq < ahead;
        self.sync_if(behind).await?;
        Ok(self.versions().seq)
    }

    async fn get(&self, bin: &BinSpec, key: &str) -> Result<Option<Entry>> {
        self.sync().await?;
        let now = self.clock.now();
        let hit = {
            let versions = self.versions();
            self.front.get_at(
                bin,
                key,
                |entry| !entry.expired(now) && versions.is_valid(entry),
                Some(self.clock.monotonic()),
            )
        };
        if hit.is_some() {
            return Ok(hit);
        }
        let found = self.back.get(bin, key).await?;
        if let Some(entry) = &found {
            let until = crate::memory::deadline(self.clock.as_ref(), entry);
            self.front.insert_until(bin, key, entry.clone(), until);
        }
        Ok(found)
    }

    async fn set(&self, bin: &BinSpec, key: &str, entry: Entry) -> Result<bool> {
        self.front.remove(bin, key);
        let stored = self.back.set(bin, key, entry.clone()).await?;
        if stored {
            let until = crate::memory::deadline(self.clock.as_ref(), &entry);
            self.front.insert_until(bin, key, entry, until);
        }
        Ok(stored)
    }

    async fn delete(&self, bin: &BinSpec, key: &str) -> Result<()> {
        self.front.remove(bin, key);
        self.back.delete(bin, key).await
    }

    async fn clear(&self, bin: &BinSpec) -> Result<()> {
        self.front.clear_bin(bin);
        self.back.clear(bin).await
    }

    async fn invalidate_tags(&self, tags: &[Tag]) -> Result<()> {
        if tags.is_empty() {
            return Ok(());
        }
        let seq = self.back.invalidate(tags).await?;
        self.note_ahead(seq);
        let mut versions = self.versions();
        let floor = versions.floor;
        // Only the version: the sequence cursor stays where the last sync left it, so the
        // next sync still fetches other instances' invalidations below `seq`.
        let cursor = versions.seq;
        versions.apply(
            cursor,
            floor,
            tags.iter().map(|tag| (tag.as_str().to_owned(), seq)),
        );
        Ok(())
    }

    async fn invalidate_all(&self) -> Result<()> {
        let seq = self.back.invalidate_everything().await?;
        self.note_ahead(seq);
        let mut versions = self.versions();
        let cursor = versions.seq;
        versions.apply(cursor, seq, []);
        Ok(())
    }

    /// Recorded in the database inside `tx`; this instance's memory tier learns of it at
    /// its next sync (within `sync_interval`), like every other instance.
    async fn invalidate_in(&self, tx: &mut corlith_db::Tx, tags: &[Tag]) -> Result<bool> {
        self.back.invalidate_in(tx, tags).await
    }

    /// Both tiers: this process's memory and the shared database.
    async fn usage(&self) -> Result<Vec<BinUsage>> {
        let mut usage = self.front.usage_by_bin();
        usage.extend(self.back.usage().await?);
        Ok(usage)
    }
}
