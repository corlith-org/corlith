//! The in-process tier: a bounded least-recently-used store.
//!
//! Bounded by entry count and bytes, globally and per bin. When an insert needs room it
//! evicts least-recently-used entries: from its own bin first while the bin is over its
//! limits, then globally. A **confined** bin only ever evicts its own entries; when it has
//! nothing left to evict the insert is refused, so a sandboxed producer cannot push other
//! bins' entries out.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use corlith_core::Result;

use crate::backend::{BinSpec, BinUsage, CacheBackend, Entry, Stamp, TagVersions, Tier};
use crate::clock::Clock;
use crate::tag::Tag;

/// Global bounds of a memory store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MemoryLimits {
    pub max_entries: u64,
    pub max_bytes: u64,
    /// Largest single entry.
    pub max_entry_bytes: u64,
    /// Most tag versions remembered before older entries are dropped wholesale.
    pub max_tracked_tags: usize,
}

impl Default for MemoryLimits {
    fn default() -> Self {
        Self {
            max_entries: 10_000,
            max_bytes: 64 * 1024 * 1024,
            max_entry_bytes: 1024 * 1024,
            max_tracked_tags: 100_000,
        }
    }
}

type Key = (String, String);

#[derive(Debug)]
struct Slot {
    entry: Entry,
    size: u64,
    tick: u64,
    /// When the entry expires on the clock's monotonic reading ([`deadline`]): within this
    /// process its lifetime is measured on it, so a wall clock stepped back does not lengthen it
    /// (thirty-first review X5).
    deadline: Option<std::time::Duration>,
}

/// When `entry` expires on `clock`'s monotonic reading: its wall-clock lifetime left now, from
/// the monotonic reading now.
pub(crate) fn deadline(
    clock: &dyn crate::clock::Clock,
    entry: &Entry,
) -> Option<std::time::Duration> {
    entry.expires_at().map(|at| {
        clock.monotonic()
            + (at - clock.now())
                .to_std()
                .unwrap_or(std::time::Duration::ZERO)
    })
}

#[derive(Debug, Default)]
struct BinState {
    entries: u64,
    bytes: u64,
    /// Recency order within the bin: tick → key.
    order: BTreeMap<u64, String>,
}

#[derive(Debug, Default)]
struct Lru {
    tick: u64,
    slots: HashMap<Key, Slot>,
    /// Global recency order: tick → (bin, key).
    order: BTreeMap<u64, Key>,
    bins: HashMap<String, BinState>,
    entries: u64,
    bytes: u64,
}

impl Lru {
    fn next_tick(&mut self) -> u64 {
        self.tick += 1;
        self.tick
    }

    fn remove(&mut self, key: &Key) -> Option<Slot> {
        let slot = self.slots.remove(key)?;
        self.order.remove(&slot.tick);
        if let Some(bin) = self.bins.get_mut(&key.0) {
            bin.order.remove(&slot.tick);
            bin.entries -= 1;
            bin.bytes -= slot.size;
            if bin.entries == 0 {
                self.bins.remove(&key.0);
            }
        }
        self.entries -= 1;
        self.bytes -= slot.size;
        Some(slot)
    }

    fn touch(&mut self, key: &Key) {
        let tick = self.next_tick();
        if let Some(slot) = self.slots.get_mut(key) {
            let old = std::mem::replace(&mut slot.tick, tick);
            self.order.remove(&old);
            self.order.insert(tick, key.clone());
            if let Some(bin) = self.bins.get_mut(&key.0) {
                bin.order.remove(&old);
                bin.order.insert(tick, key.1.clone());
            }
        }
    }

    fn evict_from_bin(&mut self, bin: &str) -> bool {
        let oldest = self
            .bins
            .get(bin)
            .and_then(|state| state.order.values().next().cloned());
        match oldest {
            Some(key) => self.remove(&(bin.to_owned(), key)).is_some(),
            None => false,
        }
    }

    fn evict_oldest(&mut self) -> bool {
        match self.order.values().next().cloned() {
            Some(key) => self.remove(&key).is_some(),
            None => false,
        }
    }

    fn insert(
        &mut self,
        global: &MemoryLimits,
        bin: &BinSpec,
        key: &str,
        entry: Entry,
        deadline: Option<std::time::Duration>,
    ) -> bool {
        let id = (bin.storage_name(), key.to_owned());
        self.remove(&id);
        let size = entry.size(key);
        let limits = bin.limits;
        if size > global.max_entry_bytes
            || size > limits.max_entry_bytes
            || size > limits.max_bytes
            || size > global.max_bytes
            || limits.max_entries == 0
            || global.max_entries == 0
        {
            return false;
        }
        let storage = bin.storage_name();
        let bin_name = storage.as_str();
        loop {
            let (entries, bytes) = self
                .bins
                .get(bin_name)
                .map_or((0, 0), |state| (state.entries, state.bytes));
            if entries < limits.max_entries && bytes + size <= limits.max_bytes {
                break;
            }
            if !self.evict_from_bin(bin_name) {
                return false;
            }
        }
        while self.entries >= global.max_entries || self.bytes + size > global.max_bytes {
            let evicted = if bin.confined {
                self.evict_from_bin(bin_name)
            } else {
                self.evict_oldest()
            };
            if !evicted {
                return false;
            }
        }
        let tick = self.next_tick();
        let state = self.bins.entry(bin_name.to_owned()).or_default();
        state.entries += 1;
        state.bytes += size;
        state.order.insert(tick, key.to_owned());
        self.order.insert(tick, id.clone());
        self.slots.insert(
            id,
            Slot {
                entry,
                size,
                tick,
                deadline,
            },
        );
        self.entries += 1;
        self.bytes += size;
        true
    }
}

/// The LRU storage itself, without any notion of validity: the owner decides what is
/// valid ([`MemoryBackend`] with its own tag versions, the chain with versions synced
/// from the database).
#[derive(Debug)]
pub(crate) struct MemoryStore {
    limits: MemoryLimits,
    lru: Mutex<Lru>,
}

impl MemoryStore {
    pub fn new(limits: MemoryLimits) -> Self {
        Self {
            limits,
            lru: Mutex::new(Lru::default()),
        }
    }

    /// What each bin holds now.
    pub fn usage_by_bin(&self) -> Vec<BinUsage> {
        self.lru
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bins
            .iter()
            .map(|(bin, state)| BinUsage {
                tier: Tier::Memory,
                bin: bin.clone(),
                entries: state.entries,
                bytes: state.bytes,
            })
            .collect()
    }

    pub fn limits(&self) -> MemoryLimits {
        self.limits
    }

    fn lru(&self) -> std::sync::MutexGuard<'_, Lru> {
        self.lru.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The entry if `keep` accepts it; an entry `keep` rejects is removed.
    #[cfg(test)]
    pub fn get(&self, bin: &BinSpec, key: &str, keep: impl Fn(&Entry) -> bool) -> Option<Entry> {
        self.get_at(bin, key, keep, None)
    }

    /// [`get`](Self::get), an entry past its monotonic deadline at `monotonic` rejected too.
    pub fn get_at(
        &self,
        bin: &BinSpec,
        key: &str,
        keep: impl Fn(&Entry) -> bool,
        monotonic: Option<std::time::Duration>,
    ) -> Option<Entry> {
        let id = (bin.storage_name(), key.to_owned());
        let mut lru = self.lru();
        let found = lru.slots.get(&id).map(|slot| {
            let past = monotonic
                .zip(slot.deadline)
                .is_some_and(|(now, deadline)| deadline <= now);
            !past && keep(&slot.entry)
        })?;
        if found {
            lru.touch(&id);
            lru.slots.get(&id).map(|slot| slot.entry.clone())
        } else {
            lru.remove(&id);
            None
        }
    }

    #[cfg(test)]
    pub fn insert(&self, bin: &BinSpec, key: &str, entry: Entry) -> bool {
        self.insert_until(bin, key, entry, None)
    }

    /// [`insert`](Self::insert), the entry expiring at `deadline` on the monotonic clock too.
    pub fn insert_until(
        &self,
        bin: &BinSpec,
        key: &str,
        entry: Entry,
        deadline: Option<std::time::Duration>,
    ) -> bool {
        self.lru().insert(&self.limits, bin, key, entry, deadline)
    }

    pub fn remove(&self, bin: &BinSpec, key: &str) {
        self.lru().remove(&(bin.storage_name(), key.to_owned()));
    }

    pub fn clear_bin(&self, bin: &BinSpec) {
        let mut lru = self.lru();
        let keys: Vec<String> = lru
            .bins
            .get(bin.storage_name().as_str())
            .map(|state| state.order.values().cloned().collect())
            .unwrap_or_default();
        for key in keys {
            lru.remove(&(bin.storage_name(), key));
        }
    }

    /// `(entries, bytes)` held, globally.
    pub fn usage(&self) -> (u64, u64) {
        let lru = self.lru();
        (lru.entries, lru.bytes)
    }

    /// `(entries, bytes)` held by one bin.
    pub fn bin_usage(&self, bin: &BinSpec) -> (u64, u64) {
        self.lru()
            .bins
            .get(bin.storage_name().as_str())
            .map_or((0, 0), |state| (state.entries, state.bytes))
    }
}

/// A cache in this process only. Tag invalidation is immediate but local: use the
/// database or chain backend when several instances share data.
#[derive(Debug)]
pub struct MemoryBackend {
    store: MemoryStore,
    versions: Mutex<TagVersions>,
    clock: Arc<dyn Clock>,
}

impl MemoryBackend {
    pub fn new(limits: MemoryLimits, clock: Arc<dyn Clock>) -> Self {
        Self {
            store: MemoryStore::new(limits),
            versions: Mutex::new(TagVersions::new(limits.max_tracked_tags)),
            clock,
        }
    }

    /// `(entries, bytes)` held.
    pub fn usage(&self) -> (u64, u64) {
        self.store.usage()
    }

    /// `(entries, bytes)` held by one bin.
    pub fn bin_usage(&self, bin: &BinSpec) -> (u64, u64) {
        self.store.bin_usage(bin)
    }

    fn versions(&self) -> std::sync::MutexGuard<'_, TagVersions> {
        self.versions.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl CacheBackend for MemoryBackend {
    async fn snapshot(&self) -> Result<Stamp> {
        Ok(self.versions().seq)
    }

    async fn usage(&self) -> Result<Vec<BinUsage>> {
        Ok(self.store.usage_by_bin())
    }

    async fn get(&self, bin: &BinSpec, key: &str) -> Result<Option<Entry>> {
        let now = self.clock.now();
        let versions = self.versions();
        Ok(self.store.get_at(
            bin,
            key,
            |entry| !entry.expired(now) && versions.is_valid(entry),
            Some(self.clock.monotonic()),
        ))
    }

    async fn set(&self, bin: &BinSpec, key: &str, entry: Entry) -> Result<bool> {
        let until = deadline(self.clock.as_ref(), &entry);
        Ok(self.store.insert_until(bin, key, entry, until))
    }

    async fn delete(&self, bin: &BinSpec, key: &str) -> Result<()> {
        self.store.remove(bin, key);
        Ok(())
    }

    async fn clear(&self, bin: &BinSpec) -> Result<()> {
        self.store.clear_bin(bin);
        Ok(())
    }

    async fn invalidate_tags(&self, tags: &[Tag]) -> Result<()> {
        if !tags.is_empty() {
            self.versions().bump(tags);
        }
        Ok(())
    }

    async fn invalidate_all(&self) -> Result<()> {
        self.versions().bump_all();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use corlith_core::Identifier;

    use super::*;
    use crate::backend::BinLimits;
    use crate::clock::ManualClock;

    fn bin(name: &str, limits: BinLimits, confined: bool) -> BinSpec {
        BinSpec {
            name: Identifier::new(name).expect("valid"),
            limits,
            confined,
        }
    }

    fn value(bytes: usize) -> Entry {
        Entry {
            value: Some(vec![7; bytes]),
            tags: Vec::new(),
            stamp: 0,
            expires_at: None,
        }
    }

    fn limits(max_entries: u64, max_bytes: u64) -> MemoryLimits {
        MemoryLimits {
            max_entries,
            max_bytes,
            max_entry_bytes: max_bytes,
            max_tracked_tags: 10,
        }
    }

    #[test]
    fn evicts_the_least_recently_used_entry() {
        let store = MemoryStore::new(limits(2, 10_000));
        let b = bin("b", BinLimits::UNLIMITED, false);
        assert!(store.insert(&b, "one", value(1)));
        assert!(store.insert(&b, "two", value(1)));
        // Reading "one" makes "two" the oldest.
        assert!(store.get(&b, "one", |_| true).is_some());
        assert!(store.insert(&b, "three", value(1)));
        assert!(store.get(&b, "two", |_| true).is_none());
        assert!(store.get(&b, "one", |_| true).is_some());
        assert_eq!(store.usage().0, 2);
    }

    #[test]
    fn bounded_by_bytes_and_refuses_oversized_entries() {
        let store = MemoryStore::new(limits(100, 300));
        let b = bin("b", BinLimits::UNLIMITED, false);
        assert!(store.insert(&b, "a", value(100)));
        assert!(store.insert(&b, "b", value(100)));
        // 165 + 165 > 300: the oldest goes.
        assert!(store.get(&b, "a", |_| true).is_none());
        assert!(store.usage().1 <= 300);
        assert!(!store.insert(&b, "huge", value(1000)));
        // A refused set drops the previous value under the key.
        assert!(store.insert(&b, "k", value(1)));
        assert!(!store.insert(&b, "k", value(1000)));
        assert!(store.get(&b, "k", |_| true).is_none());
        // Zero limits store nothing.
        let none = MemoryStore::new(limits(0, 300));
        assert!(!none.insert(&b, "a", value(1)));
    }

    #[test]
    fn a_bin_over_its_quota_evicts_only_its_own_entries() {
        let store = MemoryStore::new(limits(100, 100_000));
        let quota = BinLimits {
            max_entries: 2,
            max_bytes: 10_000,
            max_entry_bytes: 1000,
            max_invalidations_per_minute: 0,
        };
        let other = bin("other", BinLimits::UNLIMITED, false);
        let small = bin("small", quota, true);
        assert!(store.insert(&other, "keep", value(1)));
        for key in ["a", "b", "c", "d"] {
            assert!(store.insert(&small, key, value(1)));
        }
        assert_eq!(store.bin_usage(&small).0, 2);
        assert!(store.get(&other, "keep", |_| true).is_some());
        assert!(
            !store.insert(&small, "big", value(2000)),
            "over the entry limit"
        );
        let byte_quota = bin(
            "bytes",
            BinLimits {
                max_entries: 100,
                max_bytes: 200,
                max_entry_bytes: 200,
                max_invalidations_per_minute: 0,
            },
            true,
        );
        assert!(store.insert(&byte_quota, "x", value(100)));
        assert!(store.insert(&byte_quota, "y", value(100)));
        assert_eq!(store.bin_usage(&byte_quota).0, 1);
    }

    #[test]
    fn a_confined_bin_never_evicts_others_when_the_store_is_full() {
        let store = MemoryStore::new(limits(3, 100_000));
        let trusted = bin("trusted", BinLimits::UNLIMITED, false);
        let sandbox = bin("sandbox", BinLimits::UNLIMITED, true);
        assert!(store.insert(&trusted, "a", value(1)));
        assert!(store.insert(&trusted, "b", value(1)));
        assert!(store.insert(&sandbox, "x", value(1)));
        // Full: the confined bin makes room from its own entries only…
        assert!(store.insert(&sandbox, "y", value(1)));
        assert!(store.get(&sandbox, "x", |_| true).is_none());
        assert!(store.get(&trusted, "a", |_| true).is_some());
        assert!(store.get(&trusted, "b", |_| true).is_some());
        store.clear_bin(&sandbox);
        assert!(store.insert(&trusted, "c", value(1)));
        // …and with nothing of its own to evict, it is refused.
        assert!(!store.insert(&sandbox, "z", value(1)));
        assert_eq!(store.usage().0, 3);
        // A trusted bin evicts globally.
        assert!(store.insert(&trusted, "d", value(1)));
        assert!(store.get(&trusted, "a", |_| true).is_none());
    }

    #[tokio::test]
    async fn backend_expires_and_invalidates() {
        let clock = ManualClock::fixed();
        let backend = MemoryBackend::new(MemoryLimits::default(), clock.clone());
        let b = bin("b", BinLimits::UNLIMITED, false);
        let tag = Tag::new("t").expect("valid");
        let stamp = backend.snapshot().await.expect("snapshot");
        let entry = Entry {
            value: Some(b"v".to_vec()),
            tags: vec![tag.clone()],
            stamp,
            expires_at: Some(clock.now() + chrono::TimeDelta::seconds(10)),
        };
        assert!(backend.set(&b, "k", entry.clone()).await.expect("set"));
        assert!(backend.get(&b, "k").await.expect("get").is_some());
        clock.advance(std::time::Duration::from_secs(10));
        assert!(backend.get(&b, "k").await.expect("get").is_none());
        assert_eq!(backend.usage().0, 0, "an expired entry is dropped on read");

        // Thirty-first review X5: within the process the lifetime is measured on the monotonic
        // clock — a wall clock stepped back does not lengthen it.
        let short = Entry {
            expires_at: Some(clock.now() + chrono::TimeDelta::seconds(10)),
            ..entry.clone()
        };
        assert!(backend.set(&b, "k", short).await.expect("set"));
        clock.set(clock.now() - chrono::TimeDelta::hours(1));
        clock.advance(std::time::Duration::from_secs(10));
        assert!(
            backend.get(&b, "k").await.expect("get").is_none(),
            "a wall clock stepped back kept an entry past its lifetime"
        );

        let permanent = Entry {
            expires_at: None,
            ..entry
        };
        assert!(backend.set(&b, "k", permanent.clone()).await.expect("set"));
        backend.invalidate_tags(&[]).await.expect("no-op");
        assert!(backend.get(&b, "k").await.expect("get").is_some());
        backend.invalidate_tags(&[tag]).await.expect("invalidate");
        assert!(backend.get(&b, "k").await.expect("get").is_none());
        let fresh = Entry {
            stamp: backend.snapshot().await.expect("snapshot"),
            ..permanent
        };
        assert!(backend.set(&b, "k", fresh).await.expect("set"));
        assert_eq!(backend.bin_usage(&b).0, 1);
        backend.delete(&b, "k").await.expect("delete");
        assert!(backend.get(&b, "k").await.expect("get").is_none());
        backend.clear(&b).await.expect("clear");
    }
}
