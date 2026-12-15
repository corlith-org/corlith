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
//! **Staleness bound.** An invalidation committed at time `T` is never served from another
//! instance's memory tier at or after `T + sync_interval` on that instance's clock:
//! a read at that time either starts a sync (which begins after `T` and so sees the
//! commit) or follows a sync that began after `T`. The database tier is strict, so a
//! memory miss never returns invalidated data. `sync_interval = 0` syncs on every read.
//!
//! Stamps come from the database sequence, so an entry one instance computes while
//! another invalidates one of its tags carries a stamp below the new version and is
//! invalid everywhere.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_core::Result;

use crate::backend::{BinSpec, CacheBackend, Entry, Stamp, TagVersions};
use crate::clock::{Clock, after};
use crate::database::DatabaseBackend;
use crate::memory::{MemoryLimits, MemoryStore};
use crate::tag::Tag;

/// Memory in front of the database. See the [module docs](self).
#[derive(Debug)]
pub struct ChainBackend {
    front: MemoryStore,
    back: DatabaseBackend,
    versions: Mutex<TagVersions>,
    /// When the last sync began; held across the sync so concurrent readers wait for it.
    synced: tokio::sync::Mutex<Option<DateTime<Utc>>>,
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

    fn versions(&self) -> std::sync::MutexGuard<'_, TagVersions> {
        self.versions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sync tag versions from the database if the last sync began `interval` or longer ago.
    async fn sync(&self) -> Result<()> {
        let mut synced = self.synced.lock().await;
        let started = self.clock.now();
        let due = match *synced {
            None => true,
            Some(last) => after(last, self.interval).is_none_or(|next| next <= started),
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
    async fn snapshot(&self) -> Result<Stamp> {
        self.back.snapshot().await
    }

    async fn get(&self, bin: &BinSpec, key: &str) -> Result<Option<Entry>> {
        self.sync().await?;
        let now = self.clock.now();
        let hit = {
            let versions = self.versions();
            self.front.get(bin, key, |entry| {
                !entry.expired(now) && versions.is_valid(entry)
            })
        };
        if hit.is_some() {
            return Ok(hit);
        }
        let found = self.back.get(bin, key).await?;
        if let Some(entry) = &found {
            self.front.insert(bin, key, entry.clone());
        }
        Ok(found)
    }

    async fn set(&self, bin: &BinSpec, key: &str, entry: Entry) -> Result<bool> {
        self.front.remove(bin, key);
        let stored = self.back.set(bin, key, entry.clone()).await?;
        if stored {
            self.front.insert(bin, key, entry);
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
}
