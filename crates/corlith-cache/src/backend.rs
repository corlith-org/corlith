//! The storage contract every cache backend implements, and the tag-version bookkeeping
//! shared by the in-process tiers.

use std::collections::HashMap;
use std::fmt::Debug;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_core::{Identifier, Result};

use crate::tag::Tag;

/// The invalidation sequence number an entry was computed at (see the crate docs).
pub type Stamp = i64;

/// One stored entry. Only this crate makes entries (from a snapshot taken before the value
/// was computed), so no caller can hand a backend an entry stamped after the fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The bytes, or `None` for a negative entry ("known not to exist").
    pub(crate) value: Option<Vec<u8>>,
    pub(crate) tags: Vec<Tag>,
    /// The invalidation sequence read *before* the value was computed. The entry is valid
    /// while no tag of it has been invalidated after that point.
    pub(crate) stamp: Stamp,
    /// `None`: until invalidated.
    pub(crate) expires_at: Option<DateTime<Utc>>,
}

impl Entry {
    /// An entry with these parts (feature `testing` only: backend tests).
    #[cfg(feature = "testing")]
    pub fn new(
        value: Option<Vec<u8>>,
        tags: Vec<Tag>,
        stamp: Stamp,
        expires_at: Option<DateTime<Utc>>,
    ) -> Self {
        Self {
            value,
            tags,
            stamp,
            expires_at,
        }
    }

    /// The bytes, or `None` for a negative entry.
    pub fn value(&self) -> Option<&[u8]> {
        self.value.as_deref()
    }

    pub fn tags(&self) -> &[Tag] {
        &self.tags
    }

    pub fn stamp(&self) -> Stamp {
        self.stamp
    }

    pub fn expires_at(&self) -> Option<DateTime<Utc>> {
        self.expires_at
    }

    /// Bytes the entry counts against memory and quotas: key, value and tags plus a fixed
    /// overhead for bookkeeping.
    pub(crate) fn size(&self, key: &str) -> u64 {
        const OVERHEAD: usize = 64;
        let tags: usize = self.tags.iter().map(|tag| tag.as_str().len() + 8).sum();
        let value = self.value.as_ref().map_or(0, Vec::len);
        u64::try_from(OVERHEAD + key.len() + value + tags).unwrap_or(u64::MAX)
    }

    pub(crate) fn expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|at| at <= now)
    }
}

/// Limits of one bin, enforced by every storing backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BinLimits {
    pub max_entries: u64,
    pub max_bytes: u64,
    /// Largest single entry (see [`Entry`] for how size is counted).
    pub max_entry_bytes: u64,
    /// Confined bins only: most own tags the bin may invalidate per minute, in this
    /// process. Every invalidated tag is tracked by every instance, and a tracker that
    /// overflows invalidates *every* bin's entries, so a sandboxed producer must not be
    /// able to invalidate tags at will.
    pub max_invalidations_per_minute: u64,
}

impl BinLimits {
    /// No per-bin limits (the backend's global limits still apply).
    pub const UNLIMITED: Self = Self {
        max_entries: u64::MAX,
        max_bytes: u64::MAX,
        max_entry_bytes: u64::MAX,
        max_invalidations_per_minute: u64::MAX,
    };

    /// Conservative limits for a sandboxed producer's bin.
    pub const CONFINED: Self = Self {
        max_entries: 1_000,
        max_bytes: 4 * 1024 * 1024,
        max_entry_bytes: 256 * 1024,
        max_invalidations_per_minute: 60,
    };
}

impl Default for BinLimits {
    fn default() -> Self {
        Self::UNLIMITED
    }
}

/// A bin as a backend sees it: its name, limits, and whether it is confined (a confined
/// bin never makes room by evicting another bin's entries).
///
/// Confined bins live in their own namespace ([`storage_name`](Self::storage_name)), so a
/// sandboxed producer handed the bin `render` never reaches the trusted bin `render`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinSpec {
    pub name: Identifier,
    pub limits: BinLimits,
    pub confined: bool,
}

impl BinSpec {
    /// Longest name of a confined bin: one character of the storage column is taken by
    /// the namespace marker.
    pub const MAX_CONFINED_NAME: usize = Identifier::MAX_LEN - 1;

    /// The name backends store and key entries under: the bin name, prefixed with `~`
    /// for a confined bin. `~` never occurs in an identifier, so the two namespaces
    /// cannot meet.
    pub fn storage_name(&self) -> String {
        if self.confined {
            format!("~{}", self.name)
        } else {
            self.name.as_str().to_owned()
        }
    }
}

/// What one bin holds in one tier of the cache.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BinUsage {
    pub tier: Tier,
    /// The bin's storage name (a confined bin's carries its prefix).
    pub bin: String,
    pub entries: u64,
    pub bytes: u64,
}

/// Where cached entries are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// This process's memory.
    Memory,
    /// The database, shared by every instance.
    Database,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            Self::Database => "database",
        }
    }
}

/// A cache storage backend. Callers use [`Cache`](crate::Cache) and
/// [`CacheBin`](crate::CacheBin); this is the contract between them and storage.
///
/// `get` returns only entries that are unexpired and valid with respect to tag
/// invalidations, within the backend's documented staleness bound.
#[async_trait]
pub trait CacheBackend: Send + Sync + Debug {
    /// The current invalidation sequence. Read it before computing a value and store the
    /// value with it, so an invalidation that happens while computing is not lost.
    async fn snapshot(&self) -> Result<Stamp>;

    async fn get(&self, bin: &BinSpec, key: &str) -> Result<Option<Entry>>;

    /// Store `entry`; `false` when it was refused (too large, or its bin is full and cannot
    /// make room). A refused set also drops any previous entry under the key.
    async fn set(&self, bin: &BinSpec, key: &str, entry: Entry) -> Result<bool>;

    async fn delete(&self, bin: &BinSpec, key: &str) -> Result<()>;

    /// Remove every entry of a bin.
    async fn clear(&self, bin: &BinSpec) -> Result<()>;

    /// Invalidate every entry carrying any of `tags`, everywhere.
    async fn invalidate_tags(&self, tags: &[Tag]) -> Result<()>;

    /// Invalidate every entry stored so far, in every bin. The default refuses, which
    /// [`Cache`](crate::Cache) treats as "still pending" (reads keep missing).
    async fn invalidate_all(&self) -> Result<()> {
        Err(corlith_core::Error::storage(
            "this cache backend cannot invalidate everything",
        ))
    }

    /// Record an invalidation of `tags` inside the caller's write transaction, so it
    /// commits (or rolls back) atomically with the change that requires it. `Ok(false)`:
    /// this backend keeps no durable invalidation state (memory, null) and relies on the
    /// after-commit invalidation, which cannot fail for it.
    async fn invalidate_in(&self, _tx: &mut corlith_db::Tx, _tags: &[Tag]) -> Result<bool> {
        Ok(false)
    }

    /// What each bin holds now, by tier and bin. Entries that were invalidated or have expired
    /// count until they are pruned or evicted. The default says nothing: a backend that keeps
    /// no entries.
    async fn usage(&self) -> Result<Vec<BinUsage>> {
        Ok(Vec::new())
    }
}

/// What one process knows of the tag versions: the invalidation sequence it has seen, a
/// floor below which every entry is invalid, and the version of each tag invalidated
/// since the floor.
///
/// The map is bounded: once it holds more than `cap` tags, the floor is raised to the
/// sequence seen so far and the map cleared, which invalidates the older entries instead
/// of remembering why.
#[derive(Debug)]
pub(crate) struct TagVersions {
    pub seq: Stamp,
    pub floor: Stamp,
    versions: HashMap<String, Stamp>,
    cap: usize,
}

impl TagVersions {
    pub fn new(cap: usize) -> Self {
        Self {
            seq: 0,
            floor: 0,
            versions: HashMap::new(),
            cap: cap.max(1),
        }
    }

    pub fn is_valid(&self, entry: &Entry) -> bool {
        entry.stamp >= self.floor
            && entry.tags.iter().all(|tag| {
                self.versions
                    .get(tag.as_str())
                    .is_none_or(|version| *version <= entry.stamp)
            })
    }

    /// Record tag versions (some may be above `seq`: committed after it was read, they only
    /// make the view stricter), then the sequence and floor they were read at.
    pub fn apply(
        &mut self,
        seq: Stamp,
        floor: Stamp,
        changed: impl IntoIterator<Item = (String, Stamp)>,
    ) {
        self.seq = self.seq.max(seq);
        if floor > self.floor {
            self.floor = floor;
            self.versions.retain(|_, version| *version > floor);
        }
        // Versions at or below the floor change nothing: such entries are invalid anyway.
        for (tag, version) in changed.into_iter().filter(|(_, v)| *v > self.floor) {
            let slot = self.versions.entry(tag).or_insert(version);
            *slot = (*slot).max(version);
        }
        if self.versions.len() > self.cap {
            let newest = self.versions.values().copied().max().unwrap_or(0);
            self.floor = self.seq.max(newest);
            self.versions.clear();
        }
    }

    /// A local invalidation of everything: the next sequence number becomes the floor.
    pub fn bump_all(&mut self) -> Stamp {
        let seq = self.seq.saturating_add(1);
        self.apply(seq, seq, []);
        seq
    }

    /// A local invalidation: the next sequence number, applied to `tags`.
    pub fn bump(&mut self, tags: &[Tag]) -> Stamp {
        let seq = self.seq.saturating_add(1);
        let floor = self.floor;
        self.apply(
            seq,
            floor,
            tags.iter().map(|tag| (tag.as_str().to_owned(), seq)),
        );
        seq
    }

    #[cfg(test)]
    pub fn tracked(&self) -> usize {
        self.versions.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(stamp: Stamp, tags: &[&str]) -> Entry {
        Entry {
            value: Some(b"v".to_vec()),
            tags: tags.iter().map(|t| Tag::new(*t).expect("valid")).collect(),
            stamp,
            expires_at: None,
        }
    }

    #[test]
    fn an_entry_is_invalid_once_a_tag_moves_past_its_stamp() {
        let mut versions = TagVersions::new(10);
        let before = entry(versions.seq, &["a", "b"]);
        assert!(versions.is_valid(&before));
        let seq = versions.bump(&[Tag::new("a").expect("valid")]);
        assert_eq!(seq, 1);
        assert!(!versions.is_valid(&before));
        // Computed after the invalidation: valid.
        assert!(versions.is_valid(&entry(seq, &["a", "b"])));
        // Untouched tags stay valid.
        assert!(versions.is_valid(&entry(0, &["b"])));
    }

    #[test]
    fn the_map_is_bounded_by_raising_the_floor() {
        let mut versions = TagVersions::new(2);
        let old = entry(0, &["z"]);
        for name in ["a", "b", "c"] {
            versions.bump(&[Tag::new(name).expect("valid")]);
        }
        assert_eq!(versions.tracked(), 0);
        assert_eq!(versions.floor, 3);
        assert!(!versions.is_valid(&old), "older than the floor");
        assert!(versions.is_valid(&entry(3, &["a"])));
        // A floor from elsewhere drops versions at or below it.
        versions.bump(&[Tag::new("d").expect("valid")]);
        versions.apply(4, 4, []);
        assert_eq!(versions.tracked(), 0);
        // A lower floor or sequence never moves anything back.
        versions.apply(1, 1, [("q".to_owned(), 1)]);
        assert_eq!((versions.seq, versions.floor), (4, 4));
        assert_eq!(
            versions.tracked(),
            0,
            "a version below the floor is not kept"
        );
    }

    #[test]
    fn sizes_and_expiry() {
        let e = entry(0, &["abc"]);
        assert_eq!(e.size("key"), 64 + 3 + 1 + 11);
        let now = Utc::now();
        assert!(!e.expired(now));
        let expired = Entry {
            expires_at: Some(now),
            ..e
        };
        assert!(expired.expired(now));
        assert_eq!(BinLimits::default(), BinLimits::UNLIMITED);
    }
}
