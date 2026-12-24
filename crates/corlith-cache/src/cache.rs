//! The caller-facing API: [`Cache`] hands out [`CacheBin`] handles; every read and write
//! goes through a bin, which binds its name into every operation.
//!
//! # Stamps are taken before computing
//!
//! Every write needs a [`Snapshot`]: the invalidation sequence read *before* the value was
//! computed. The only writes are closures — [`CacheBin::get_or_compute`],
//! [`CacheBin::get_or_compute_json`] and [`CacheBin::get_or_render`] — that take the snapshot
//! themselves and only then run the caller's computation, so there is no way to store a
//! value — plain, JSON, negative or rendered output — stamped after its data was read, and
//! no way to forge a snapshot that outlives later invalidations:
//!
//! ```compile_fail
//! # use corlith_cache::Snapshot;
//! let forged = Snapshot { stamp: i64::MAX, origin: 0 };
//! ```
//!
//! ```compile_fail
//! # async fn f(bin: corlith_cache::CacheBin, metadata: corlith_cache::CacheMetadata) {
//! // Rendered output cannot be stored without the snapshot taken before rendering.
//! bin.set_rendered("/front", b"page".to_vec(), &metadata, &()).await;
//! # }
//! ```
//!
//! F10c (fourth review): a caller cannot take the snapshot itself — it could take it
//! *after* reading its data — so the raw snapshot is not public…
//!
//! ```compile_fail
//! # async fn f(bin: corlith_cache::CacheBin) {
//! let late = bin.snapshot().await;
//! # }
//! ```
//!
//! …nor are the writes that take one…
//!
//! ```compile_fail
//! # async fn f(bin: corlith_cache::CacheBin) {
//! let options = corlith_cache::SetOptions::default();
//! let _ = bin.set("k", b"v".to_vec(), &options, todo!()).await;
//! # }
//! ```
//!
//! …nor a path around them through the backend: an [`Entry`](crate::Entry) cannot be
//! built outside this crate, and the cache does not hand out its backend.
//!
//! ```compile_fail
//! let entry = corlith_cache::Entry { value: None, tags: Vec::new(), stamp: 0, expires_at: None };
//! ```
//!
//! ```compile_fail
//! # fn f(cache: corlith_cache::Cache) {
//! let backend = cache.backend();
//! # }
//! ```
//!
//! # Failed invalidations
//!
//! An invalidation that fails (the database is unreachable) is kept as *pending* and
//! retried before every later read; until it lands, every read of this [`Cache`] misses
//! (fails closed), so this process never serves an entry the failed invalidation should
//! have removed. For changes whose invalidation must survive a crash of this process (an
//! access revocation, an unpublish), record it in the change's own transaction with
//! [`Cache::invalidate_in`].

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use corlith_core::boxed::Boxed;
use corlith_core::{Error, Identifier, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::backend::{BinLimits, BinSpec, CacheBackend, Entry, Stamp};
use crate::clock::{Clock, after};
use crate::lifetime;
use crate::metadata::{CacheMetadata, ContextValues, variation_key};
use crate::tag::Tag;

/// Longest key in bytes. Keys are hashed for storage, so any content is allowed.
pub const MAX_KEY_BYTES: usize = 1024;
/// Most tags on one entry.
pub const MAX_TAGS: usize = 256;
/// Most distinct tags kept pending after failed invalidations; beyond it the next retry
/// invalidates everything instead.
pub const MAX_PENDING_TAGS: usize = 10_000;

/// The outcome of a read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cached {
    Value(Vec<u8>),
    /// A negative entry: the thing was looked up and does not exist.
    Absent,
}

/// The invalidation sequence read before a value was computed, from
/// the crate before it runs a computation. Required by every write; only this crate can
/// make one.
#[derive(Debug)]
#[must_use = "take the snapshot before computing and pass it to the write"]
pub struct Snapshot {
    stamp: Stamp,
    /// The backend it was read from: a stamp means nothing to another backend.
    origin: usize,
}

impl Snapshot {
    /// The sequence number it carries.
    #[cfg(any(test, feature = "testing"))]
    pub fn stamp(&self) -> Stamp {
        self.stamp
    }
}

/// How to store an entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetOptions {
    /// `None`: until a tag is invalidated.
    pub ttl: Option<Duration>,
    pub tags: Vec<Tag>,
}

impl SetOptions {
    pub fn ttl(ttl: Duration) -> Self {
        Self {
            ttl: Some(ttl),
            ..Self::default()
        }
    }

    pub fn tags(tags: impl IntoIterator<Item = Tag>) -> Self {
        Self {
            tags: tags.into_iter().collect(),
            ..Self::default()
        }
    }

    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = Some(ttl);
        self
    }

    /// Tags and time to live of rendered output; `None` when it is uncacheable.
    pub fn from_metadata(metadata: &CacheMetadata) -> Option<Self> {
        metadata.is_cacheable().then(|| Self {
            ttl: metadata.max_age.ttl(),
            tags: metadata.tags.iter().cloned().collect(),
        })
    }
}

/// What a computation produced for [`CacheBin::get_or_compute`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computed<T> {
    /// `None` is cached as a negative entry.
    pub value: Option<T>,
    pub ttl: Option<Duration>,
    pub tags: Vec<Tag>,
}

impl<T> Computed<T> {
    /// A value cached until one of `tags` is invalidated.
    pub fn value(value: T, tags: Vec<Tag>) -> Self {
        Self {
            value: Some(value),
            ttl: None,
            tags,
        }
    }

    /// "Does not exist", cached for `ttl` (negative caching).
    pub fn absent(ttl: Duration, tags: Vec<Tag>) -> Self {
        Self {
            value: None,
            ttl: Some(ttl),
            tags,
        }
    }
}

/// One computation's lock, shared by everyone waiting for it.
type FlightLock = Arc<tokio::sync::Mutex<()>>;

/// Per-key single-flight locks.
#[derive(Debug, Default)]
struct Flights {
    locks: Mutex<HashMap<(String, String), FlightLock>>,
}

impl Flights {
    fn lock_for(&self, bin: &str, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.locks.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(locks.entry((bin.to_owned(), key.to_owned())).or_default())
    }

    /// Forget the lock when nobody else holds a handle to it.
    fn release(&self, bin: &str, key: &str, lock: Arc<tokio::sync::Mutex<()>>) {
        let mut locks = self.locks.lock().unwrap_or_else(PoisonError::into_inner);
        // The map's handle and ours: nobody is waiting.
        if Arc::strong_count(&lock) <= 2 {
            locks.remove(&(bin.to_owned(), key.to_owned()));
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

/// Invalidations that failed and have not landed yet.
#[derive(Debug, Default)]
struct PendingState {
    tags: BTreeSet<Tag>,
    /// Too many tags were pending: invalidate everything instead.
    everything: bool,
}

impl PendingState {
    fn is_empty(&self) -> bool {
        !self.everything && self.tags.is_empty()
    }
}

/// Per confined bin: the start of the current minute and the tags invalidated in it.
type Budgets = HashMap<String, (DateTime<Utc>, u64)>;

/// The cache: a backend plus single-flight and pending-invalidation bookkeeping. Cheap to
/// clone; clones share everything.
#[derive(Debug, Clone)]
pub struct Cache {
    backend: Arc<dyn CacheBackend>,
    clock: Arc<dyn Clock>,
    flights: Arc<Flights>,
    flight_timeout: Duration,
    pending: Arc<Mutex<PendingState>>,
    budgets: Arc<Mutex<Budgets>>,
}

impl Cache {
    /// Default wait for another task computing the same key.
    pub const DEFAULT_FLIGHT_TIMEOUT: Duration = Duration::from_secs(10);

    pub fn new(backend: Arc<dyn CacheBackend>, clock: Arc<dyn Clock>) -> Self {
        Self {
            backend,
            clock,
            flights: Arc::new(Flights::default()),
            flight_timeout: Self::DEFAULT_FLIGHT_TIMEOUT,
            pending: Arc::new(Mutex::new(PendingState::default())),
            budgets: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// How long [`CacheBin::get_or_compute`] waits for another task computing the same
    /// key before computing itself.
    pub fn with_flight_timeout(mut self, timeout: Duration) -> Self {
        self.flight_timeout = timeout;
        self
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn backend(&self) -> &Arc<dyn CacheBackend> {
        &self.backend
    }

    /// A trusted bin: no per-bin quota, may invalidate any tag.
    pub fn bin(&self, name: Identifier) -> CacheBin {
        self.make_bin(name, BinLimits::UNLIMITED, false)
    }

    /// A confined bin, for a sandboxed producer: limited by `limits` (see
    /// [`BinLimits::CONFINED`]), never evicts other bins' entries, may invalidate only its
    /// own tags ([`CacheBin::own_tag`]) and only so many per minute. It lives in its own
    /// namespace: the confined bin `render` is not the trusted bin `render`. Names are at
    /// most [`BinSpec::MAX_CONFINED_NAME`] bytes.
    pub fn confined_bin(&self, name: Identifier, limits: BinLimits) -> Result<CacheBin> {
        if name.as_str().len() > BinSpec::MAX_CONFINED_NAME {
            return Err(Error::invalid(
                "bin",
                format!(
                    "a confined bin name has at most {} characters",
                    BinSpec::MAX_CONFINED_NAME
                ),
            ));
        }
        Ok(self.make_bin(name, limits, true))
    }

    fn make_bin(&self, name: Identifier, limits: BinLimits, confined: bool) -> CacheBin {
        CacheBin {
            cache: self.clone(),
            spec: BinSpec {
                name,
                limits,
                confined,
            },
        }
    }

    /// Identity of the backend, bound into every [`Snapshot`].
    fn origin(&self) -> usize {
        Arc::as_ptr(&self.backend).cast::<()>().addr()
    }

    /// Invalidate every entry carrying any of `tags`, in every bin. On failure the tags
    /// stay pending: they are retried before every later read, and reads miss until they
    /// land.
    pub async fn invalidate_tags(&self, tags: &[Tag]) -> Result<()> {
        if tags.is_empty() {
            return Ok(());
        }
        let result = self.backend.invalidate_tags(tags).await;
        if result.is_err() {
            self.defer(tags, false);
        }
        result
    }

    /// Invalidate every entry stored so far, in every bin (pending on failure, like
    /// [`invalidate_tags`](Self::invalidate_tags)).
    pub async fn invalidate_all(&self) -> Result<()> {
        let result = self.backend.invalidate_all().await;
        if result.is_err() {
            self.defer(&[], true);
        }
        result
    }

    /// Record an invalidation of `tags` inside the caller's write transaction, so it
    /// commits or rolls back with the change that needs it and survives a crash between
    /// commit and the after-commit notification. Call it last in the transaction (it
    /// takes the cache's sequence lock until the transaction ends).
    ///
    /// `Ok(false)`: the backend keeps no durable invalidation state (memory, null); the
    /// after-commit invalidation, which cannot fail for those, does the work. The
    /// after-commit [`invalidation`](crate::invalidation) hooks still run either way and
    /// apply the change to this process's memory tier at once.
    pub async fn invalidate_in(&self, tx: &mut corlith_db::Tx, tags: &[Tag]) -> Result<bool> {
        self.backend.invalidate_in(tx, tags).await
    }

    /// What each bin holds now, by tier and bin ([`CacheBackend::usage`]).
    pub async fn usage(&self) -> Result<Vec<crate::BinUsage>> {
        let mut usage = self.backend.usage().await?;
        usage.sort_by(|a, b| (a.tier, &a.bin).cmp(&(b.tier, &b.bin)));
        Ok(usage)
    }

    /// How many failed invalidations have not landed yet (`usize::MAX` once everything
    /// must be invalidated). Non-zero means every read of this cache misses: report it in
    /// health checks.
    pub fn pending_invalidations(&self) -> usize {
        let pending = self.lock_pending();
        if pending.everything {
            usize::MAX
        } else {
            pending.tags.len()
        }
    }

    /// Retry pending invalidations now; `true` when nothing is pending any more. Reads
    /// call this themselves; the kernel may also call it on a schedule.
    pub async fn retry_pending(&self) -> bool {
        let (tags, everything) = {
            let pending = self.lock_pending();
            if pending.is_empty() {
                return true;
            }
            (
                pending.tags.iter().cloned().collect::<Vec<_>>(),
                pending.everything,
            )
        };
        let landed = if everything {
            self.backend.invalidate_all().await
        } else {
            self.backend.invalidate_tags(&tags).await
        };
        if let Err(error) = landed {
            tracing::warn!(%error, "a pending cache invalidation failed again");
            return false;
        }
        let mut pending = self.lock_pending();
        for tag in &tags {
            pending.tags.remove(tag);
        }
        if everything {
            pending.everything = false;
        }
        pending.is_empty()
    }

    fn lock_pending(&self) -> std::sync::MutexGuard<'_, PendingState> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn defer(&self, tags: &[Tag], everything: bool) {
        let mut pending = self.lock_pending();
        pending.everything |= everything;
        pending.tags.extend(tags.iter().cloned());
        if pending.tags.len() > MAX_PENDING_TAGS {
            pending.everything = true;
            pending.tags.clear();
        }
        tracing::warn!(
            tags = pending.tags.len(),
            everything = pending.everything,
            "a cache invalidation failed; reads miss until it is retried"
        );
    }

    /// Charge `count` invalidated tags to a confined bin's budget for this minute.
    fn charge(&self, bin: &BinSpec, count: usize) -> Result<()> {
        let now = self.clock.now();
        let count = u64::try_from(count).unwrap_or(u64::MAX);
        let mut budgets = self.budgets.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = budgets.entry(bin.storage_name()).or_insert((now, 0));
        if after(slot.0, Duration::from_secs(60)).is_none_or(|end| end <= now) || slot.0 > now {
            *slot = (now, 0);
        }
        let used = slot.1.saturating_add(count);
        if used > bin.limits.max_invalidations_per_minute {
            return Err(Error::access_denied(format!(
                "cache bin `{}` is over its invalidation budget",
                bin.name
            )));
        }
        slot.1 = used;
        Ok(())
    }
}

/// Cache access confined to one bin.
#[derive(Debug, Clone)]
pub struct CacheBin {
    cache: Cache,
    spec: BinSpec,
}

/// Plain keys and the keys of rendered output live in separate namespaces of a bin, so
/// no key a caller picks can name rendered output (or the reverse).
fn plain_key(key: &str) -> String {
    format!("p:{key}")
}

/// The key under which rendered output's context list is stored.
fn contexts_key(base: &str) -> String {
    format!("c:{base}")
}

/// The key of one variation of rendered output.
fn variant_key(key: &str) -> String {
    format!("v:{key}")
}

impl CacheBin {
    /// The time now on the cache's clock (what lifetimes are compared with).
    pub fn now(&self) -> chrono::DateTime<chrono::Utc> {
        self.cache.clock.now()
    }

    pub fn name(&self) -> &Identifier {
        &self.spec.name
    }

    pub fn is_confined(&self) -> bool {
        self.spec.confined
    }

    /// `bin:<name>:<suffix>` (`bin:~<name>:<suffix>` for a confined bin): a tag this bin
    /// owns and, even when confined, may invalidate.
    pub fn own_tag(&self, suffix: &str) -> Result<Tag> {
        Tag::new(format!("{}{suffix}", self.tag_prefix()))
    }

    fn tag_prefix(&self) -> String {
        format!("bin:{}:", self.spec.storage_name())
    }

    fn check_key(key: &str) -> Result<()> {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(Error::invalid(
                "key",
                format!("a cache key must be 1 to {MAX_KEY_BYTES} bytes"),
            ));
        }
        Ok(())
    }

    /// Note a read of `key` answered from an entry (feature `observe`; nothing otherwise).
    #[cfg_attr(not(any(test, feature = "observe")), allow(unused_variables))]
    fn note_hit(&self, key: &str) {
        #[cfg(any(test, feature = "observe"))]
        crate::observe::hit(&self.spec.storage_name(), key);
    }

    /// Note a computation or render of `key` (feature `observe`; nothing otherwise).
    #[cfg_attr(not(any(test, feature = "observe")), allow(unused_variables))]
    fn note_computed(&self, key: &str) {
        #[cfg(any(test, feature = "observe"))]
        crate::observe::computed(&self.spec.storage_name(), key);
    }

    /// The invalidation sequence now. Taken by this crate *before* it runs the caller's
    /// computation, so an invalidation that happens while computing is never lost; never
    /// public (a caller could take it after reading its data).
    pub(crate) async fn take_snapshot(&self) -> Result<Snapshot> {
        Ok(Snapshot {
            stamp: self.cache.backend.snapshot().await?,
            origin: self.cache.origin(),
        })
    }

    pub fn get<'a>(&'a self, key: &'a str) -> Boxed<'a, Result<Option<Cached>>> {
        Box::pin(self.get_now(key))
    }

    async fn get_now(&self, key: &str) -> Result<Option<Cached>> {
        Self::check_key(key)?;
        let found = self.read(&plain_key(key)).await?;
        if found.is_some() {
            self.note_hit(key);
        }
        Ok(found)
    }

    /// A read under an internal key. Misses while a failed invalidation is pending.
    async fn read(&self, key: &str) -> Result<Option<Cached>> {
        Ok(self.read_expiring(key).await?.map(|(cached, _)| cached))
    }

    /// [`read`](Self::read), with when the entry expires.
    async fn read_expiring(
        &self,
        key: &str,
    ) -> Result<Option<(Cached, Option<chrono::DateTime<chrono::Utc>>)>> {
        if !self.cache.retry_pending().await {
            return Ok(None);
        }
        Ok(self.cache.backend.get(&self.spec, key).await?.map(|entry| {
            // What is computed from this value expires no later than it.
            if let Some(at) = entry.expires_at {
                lifetime::valid_until(at);
            }
            let cached = match entry.value {
                Some(bytes) => Cached::Value(bytes),
                None => Cached::Absent,
            };
            (cached, entry.expires_at)
        }))
    }

    /// Declare to whatever is being computed around this call that the value just computed
    /// expires after `ttl` (see [`lifetime`]).
    fn pass_on(&self, ttl: Option<Duration>) {
        if let Some(at) = ttl.and_then(|ttl| after(self.cache.clock.now(), ttl)) {
            lifetime::valid_until(at);
        }
    }

    /// Store `value`, computed after `snapshot` was taken; `false` when the backend
    /// refused it (too large, quota).
    #[cfg(any(test, feature = "testing"))]
    pub(crate) async fn put(
        &self,
        key: &str,
        value: Vec<u8>,
        options: &SetOptions,
        snapshot: &Snapshot,
    ) -> Result<bool> {
        Self::check_key(key)?;
        self.store(&plain_key(key), Some(value), options, snapshot)
            .await
    }

    /// Remember that `key` does not exist (negative caching). Give it a TTL or a tag that
    /// is invalidated when the thing appears.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) async fn put_absent(
        &self,
        key: &str,
        options: &SetOptions,
        snapshot: &Snapshot,
    ) -> Result<bool> {
        Self::check_key(key)?;
        self.store(&plain_key(key), None, options, snapshot).await
    }

    async fn store(
        &self,
        key: &str,
        value: Option<Vec<u8>>,
        options: &SetOptions,
        snapshot: &Snapshot,
    ) -> Result<bool> {
        if snapshot.origin != self.cache.origin() {
            return Err(Error::invalid(
                "snapshot",
                "the snapshot was taken from another cache",
            ));
        }
        if options.tags.len() > MAX_TAGS {
            return Err(Error::invalid(
                "tags",
                format!("an entry may carry at most {MAX_TAGS} tags"),
            ));
        }
        if options.ttl == Some(Duration::ZERO) {
            self.cache.backend.delete(&self.spec, key).await?;
            return Ok(false);
        }
        let mut tags = options.tags.clone();
        tags.sort();
        tags.dedup();
        let entry = Entry {
            value,
            tags,
            stamp: snapshot.stamp,
            expires_at: options
                .ttl
                .and_then(|ttl| after(self.cache.clock.now(), ttl)),
        };
        self.cache.backend.set(&self.spec, key, entry).await
    }

    pub async fn delete(&self, key: &str) -> Result<()> {
        Self::check_key(key)?;
        self.cache.backend.delete(&self.spec, &plain_key(key)).await
    }

    /// Remove every entry of this bin.
    pub async fn clear(&self) -> Result<()> {
        self.cache.backend.clear(&self.spec).await
    }

    /// Invalidate tags. A confined bin may only invalidate its own tags
    /// ([`own_tag`](Self::own_tag)), at most [`BinLimits::max_invalidations_per_minute`]
    /// of them; anything else is refused before anything happens.
    pub async fn invalidate_tags(&self, tags: &[Tag]) -> Result<()> {
        if self.spec.confined {
            let prefix = self.tag_prefix();
            if let Some(foreign) = tags.iter().find(|tag| !tag.as_str().starts_with(&prefix)) {
                return Err(Error::access_denied(format!(
                    "cache bin `{}` may not invalidate `{foreign}`",
                    self.spec.name
                )));
            }
            let distinct: BTreeSet<&Tag> = tags.iter().collect();
            self.cache.charge(&self.spec, distinct.len())?;
        }
        self.cache.invalidate_tags(tags).await
    }

    /// The deserialized value; `None` for a miss, a negative entry, or a value that no
    /// longer deserializes as `T` (written by an older version: it is dropped).
    pub async fn get_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        match self.get(key).await? {
            Some(Cached::Value(bytes)) => self.decode_or_drop(&plain_key(key), &bytes).await,
            _ => Ok(None),
        }
    }

    /// `bytes` as `T`, or `None` after deleting the entry under the internal `key`.
    async fn decode_or_drop<T: DeserializeOwned>(
        &self,
        key: &str,
        bytes: &[u8],
    ) -> Result<Option<T>> {
        match decode(bytes) {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                tracing::debug!(%error, bin = %self.spec.name, "dropping a cached value of another shape");
                self.cache.backend.delete(&self.spec, key).await?;
                Ok(None)
            }
        }
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) async fn put_json<T: Serialize>(
        &self,
        key: &str,
        value: &T,
        options: &SetOptions,
        snapshot: &Snapshot,
    ) -> Result<bool> {
        self.put(key, encode(value)?, options, snapshot).await
    }

    /// The cached value, or compute and cache it. Concurrent callers for the same key in
    /// this process wait for one computation (single flight) up to the cache's flight
    /// timeout, then compute themselves. `Ok(None)` is a (possibly cached) negative
    /// result. The snapshot is taken before computing, so an invalidation racing the
    /// computation is never lost.
    pub async fn get_or_compute<F, Fut>(&self, key: &str, compute: F) -> Result<Option<Vec<u8>>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Computed<Vec<u8>>>>,
    {
        self.compute_with(key, |bytes| Some(bytes.to_vec()), compute)
            .await
    }

    /// The single-flight read-or-compute behind [`get_or_compute`](Self::get_or_compute):
    /// a cached value `accept` rejects is treated as a miss.
    async fn compute_with<F, Fut>(
        &self,
        key: &str,
        accept: impl Fn(&[u8]) -> Option<Vec<u8>>,
        compute: F,
    ) -> Result<Option<Vec<u8>>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Computed<Vec<u8>>>>,
    {
        let found = |cached: Option<Cached>| match cached {
            Some(Cached::Value(bytes)) => accept(&bytes).map(Some),
            Some(Cached::Absent) => Some(None),
            None => None,
        };
        if let Some(hit) = found(self.get(key).await?) {
            return Ok(hit);
        }
        let storage = self.spec.storage_name();
        let lock = self.cache.flights.lock_for(&storage, key);
        let guard =
            tokio::time::timeout(self.cache.flight_timeout, Arc::clone(&lock).lock_owned()).await;
        let result = async {
            if guard.is_ok() {
                // Whoever held the lock may have filled the entry.
                if let Some(hit) = found(self.get(key).await?) {
                    return Ok(hit);
                }
            }
            let snapshot = self.take_snapshot().await?;
            self.note_computed(key);
            // Stored no longer than anything it was made of holds (see `lifetime`).
            let (computed, bound) = lifetime::bounded(compute()).await;
            let computed = computed?;
            let options = SetOptions {
                ttl: lifetime::shorter(computed.ttl, bound.until(), self.cache.clock.now()),
                tags: computed.tags,
            };
            self.pass_on(options.ttl);
            self.store(&plain_key(key), computed.value.clone(), &options, &snapshot)
                .await?;
            Ok(computed.value)
        }
        .await;
        drop(guard);
        self.cache.flights.release(&storage, key, lock);
        result
    }

    /// [`get_or_compute`](Self::get_or_compute) for a serde value. A cached value that no
    /// longer deserializes as `T` is recomputed.
    pub async fn get_or_compute_json<T, F, Fut>(&self, key: &str, compute: F) -> Result<Option<T>>
    where
        T: Serialize + DeserializeOwned,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Computed<T>>>,
    {
        let accept = |bytes: &[u8]| decode::<T>(bytes).ok().map(|_| bytes.to_vec());
        let bytes = self
            .compute_with(key, accept, || async {
                let computed = compute().await?;
                Ok(Computed {
                    value: computed.value.as_ref().map(encode).transpose()?,
                    ttl: computed.ttl,
                    tags: computed.tags,
                })
            })
            .await?;
        bytes.as_deref().map(decode).transpose()
    }

    /// Store rendered output that varies by the contexts in `metadata`, rendered after
    /// `snapshot` was taken. Two entries are written: under `base`, the list of contexts
    /// (so a later read knows what to vary by), and under the variation key, the metadata
    /// and the output (so a hit can still set the response's headers). Nothing is stored
    /// when the output is uncacheable or a context has no value. Both carry the output's
    /// tags and the snapshot's stamp.
    pub(crate) async fn put_rendered(
        &self,
        base: &str,
        output: Vec<u8>,
        metadata: &CacheMetadata,
        values: &dyn ContextValues,
        snapshot: &Snapshot,
    ) -> Result<bool> {
        Self::check_key(base)?;
        let Some(options) = SetOptions::from_metadata(metadata) else {
            return Ok(false);
        };
        let Some(key) = metadata.cache_key(base, values) else {
            return Ok(false);
        };
        let contexts: Vec<&str> = metadata.contexts.iter().map(|c| c.as_str()).collect();
        let redirect = encode(&contexts)?;
        let stored = self
            .store(&contexts_key(base), Some(redirect), &options, snapshot)
            .await?;
        Ok(stored
            && self
                .store(
                    &variant_key(&key),
                    Some(frame(metadata, output)?),
                    &options,
                    snapshot,
                )
                .await?)
    }

    /// The cached page under `base` for the current request's context values, or render
    /// it with `render` and cache it. The snapshot that makes the stored page invalid once
    /// any of its data changes is taken here, *before* `render` runs, so there is no way to
    /// store a page stamped after its data was read. `render` returns the output and its
    /// metadata (tags, contexts and max-age, merged from every fragment); uncacheable
    /// output, or output varying by a context `values` cannot answer, is returned without
    /// being stored.
    pub async fn get_or_render<F, Fut>(
        &self,
        base: &str,
        values: &dyn ContextValues,
        render: F,
    ) -> Result<RenderedPage>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<(Vec<u8>, CacheMetadata)>>,
    {
        if let Some(page) = self.read_rendered(base, values).await? {
            self.note_hit(base);
            return Ok(page);
        }
        let snapshot = self.take_snapshot().await?;
        self.note_computed(base);
        let (rendered, bound) = lifetime::bounded(render()).await;
        let (output, metadata) = rendered?;
        // Kept (and reused by HTTP caches) no longer than anything it was made of holds.
        let metadata = lifetime::capped(metadata, &bound, self.cache.clock.now());
        self.pass_on(metadata.max_age.ttl());
        self.put_rendered(base, output.clone(), &metadata, values, &snapshot)
            .await?;
        Ok(RenderedPage {
            output,
            metadata,
            hit: false,
        })
    }

    /// Output stored by [`get_or_render`](Self::get_or_render) for the current request's
    /// context values; `None` when not cached for exactly these values.
    pub async fn get_rendered(
        &self,
        base: &str,
        values: &dyn ContextValues,
    ) -> Result<Option<Vec<u8>>> {
        Ok(self
            .read_rendered(base, values)
            .await?
            .map(|page| page.output))
    }

    async fn read_rendered(
        &self,
        base: &str,
        values: &dyn ContextValues,
    ) -> Result<Option<RenderedPage>> {
        Self::check_key(base)?;
        let redirect = contexts_key(base);
        let Some(Cached::Value(bytes)) = self.read(&redirect).await? else {
            return Ok(None);
        };
        let Some(contexts) = self
            .decode_or_drop::<Vec<String>>(&redirect, &bytes)
            .await?
        else {
            return Ok(None);
        };
        let Ok(contexts) = contexts
            .into_iter()
            .map(crate::metadata::Context::new)
            .collect::<Result<_>>()
        else {
            self.cache.backend.delete(&self.spec, &redirect).await?;
            return Ok(None);
        };
        let Some(key) = variation_key(base, &contexts, values) else {
            return Ok(None);
        };
        let variant = variant_key(&key);
        match self.read_expiring(&variant).await? {
            Some((Cached::Value(bytes), expires_at)) => match unframe(&bytes) {
                // Reused no longer than the entry has left now, not what it had when it was
                // stored (thirty-first review X1).
                Some((metadata, output)) => Ok(Some(RenderedPage {
                    output,
                    metadata: lifetime::left_of(metadata, expires_at, self.cache.clock.now()),
                    hit: true,
                })),
                None => {
                    self.cache.backend.delete(&self.spec, &variant).await?;
                    Ok(None)
                }
            },
            _ => Ok(None),
        }
    }
}

/// A page from [`CacheBin::get_or_render`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPage {
    pub output: Vec<u8>,
    /// What the output varies by and how long it may be reused: derive the response's
    /// `Cache-Control` and `Vary` from it ([`CacheMetadata::http_policy`]), on a hit too.
    pub metadata: CacheMetadata,
    /// Served from the cache.
    pub hit: bool,
}

/// Rendered output as stored: the metadata's length (4 bytes, big-endian), the metadata as
/// JSON, then the output.
fn frame(metadata: &CacheMetadata, output: Vec<u8>) -> Result<Vec<u8>> {
    let json = encode(metadata)?;
    let length = u32::try_from(json.len())
        .map_err(|_| Error::invalid("metadata", "is too large to cache"))?;
    let mut framed = Vec::with_capacity(4 + json.len() + output.len());
    framed.extend_from_slice(&length.to_be_bytes());
    framed.extend_from_slice(&json);
    framed.extend(output);
    Ok(framed)
}

/// The parts of a [`frame`]; `None` for anything else (an entry of an older shape).
fn unframe(bytes: &[u8]) -> Option<(CacheMetadata, Vec<u8>)> {
    let length = usize::try_from(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?)).ok()?;
    let end = length.checked_add(4)?;
    let metadata = serde_json::from_slice(bytes.get(4..end)?).ok()?;
    Some((metadata, bytes.get(end..)?.to_vec()))
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(Error::internal)
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|error| Error::internal(format!("cached value: {error}")))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::clock::ManualClock;
    use crate::memory::{MemoryBackend, MemoryLimits};
    use crate::metadata::{Context, MaxAge};

    fn cache() -> (Cache, Arc<ManualClock>) {
        let clock = ManualClock::fixed();
        let backend = Arc::new(MemoryBackend::new(MemoryLimits::default(), clock.clone()));
        (Cache::new(backend, clock.clone()), clock)
    }

    fn name(value: &str) -> Identifier {
        Identifier::new(value).expect("valid")
    }

    fn tag(value: &str) -> Tag {
        Tag::new(value).expect("valid")
    }

    /// A value declared valid until a time (an input that changes with time alone) is stored no
    /// longer, and neither is anything computed from it — whether the inner value was computed
    /// in the same task or read from the cache — nor a rendered page made of it, whose max-age
    /// says so too.
    #[tokio::test]
    async fn a_declared_lifetime_bounds_the_value_and_everything_made_of_it() {
        let (cache, clock) = cache();
        let bin = cache.bin(name("kernel"));
        let pages = cache.bin(name("pages"));
        let until = clock.now() + chrono::TimeDelta::seconds(40);
        let inner = || async {
            bin.get_or_compute_json("recent", || async {
                crate::lifetime::valid_until(until);
                Ok(Computed::value("recent items".to_owned(), vec![]))
            })
            .await
            .expect("inner")
        };
        let outer = |key: &'static str| {
            let bin = &bin;
            async move {
                bin.get_or_compute_json(key, || async {
                    let inner = inner().await.unwrap_or_default();
                    Ok(Computed {
                        value: Some(format!("page of {inner}")),
                        ttl: Some(Duration::from_secs(300)),
                        tags: vec![],
                    })
                })
                .await
                .expect("outer")
            }
        };
        // The inner value computed inside the outer computation, then read from the cache
        // inside another one: both outer values are bounded by it.
        assert!(outer("computed").await.is_some());
        assert!(outer("read").await.is_some());
        let values = ();
        let page = pages
            .get_or_render("page", &values, || async {
                let inner = inner().await.unwrap_or_default();
                Ok((
                    inner.into_bytes(),
                    CacheMetadata::new().with_max_age(MaxAge::Seconds(300)),
                ))
            })
            .await
            .expect("rendered");
        assert_eq!(page.metadata.max_age, MaxAge::Seconds(40));
        // A hit 30 s later offers HTTP caches what is left, never more (thirty-first review X1).
        clock.advance(Duration::from_secs(30));
        let hit = pages
            .get_or_render("page", &values, || async {
                Err::<(Vec<u8>, CacheMetadata), _>(Error::internal("not rendered again"))
            })
            .await
            .expect("hit");
        assert!(hit.hit);
        assert_eq!(hit.metadata.max_age, MaxAge::Seconds(10));
        let policy = hit.metadata.http_policy(3600);
        assert!(
            policy.cache_control.contains("max-age=10"),
            "{}",
            policy.cache_control
        );
        clock.advance(Duration::from_secs(9));
        for key in ["recent", "computed", "read"] {
            assert!(bin.get(key).await.expect("get").is_some(), "{key}");
        }
        assert!(
            pages
                .get_rendered("page", &values)
                .await
                .expect("get")
                .is_some()
        );
        clock.advance(Duration::from_secs(1));
        for key in ["recent", "computed", "read"] {
            assert_eq!(
                bin.get(key).await.expect("get"),
                None,
                "{key} outlived its input"
            );
        }
        assert_eq!(
            pages.get_rendered("page", &values).await.expect("get"),
            None
        );
    }

    /// A single-flight follower that receives the leader's bounded value is bounded by it:
    /// the page it renders says so in its max-age, and its own computation never runs.
    ///
    /// **A regression guard, not an exploit test** (thirty-second review): the follower already
    /// inherited the leader's expiry before the thirty-first review, so this passes on that code
    /// too. The 50 ms wait only makes it likely that the follower is waiting on the leader's
    /// flight when it is released; if it is not, it reads the stored entry instead, which must be
    /// bounded just the same — the assertions hold on either path, so the timing decides which
    /// path is covered, never the verdict.
    #[tokio::test]
    async fn a_single_flight_follower_inherits_the_leaders_lifetime() {
        let (cache, clock) = cache();
        let bin = cache.bin(name("kernel"));
        let pages = cache.bin(name("pages"));
        let until = clock.now() + chrono::TimeDelta::seconds(40);
        let started = tokio::sync::Notify::new();
        let release = tokio::sync::Notify::new();
        let followed = AtomicUsize::new(0);
        let leader = async {
            bin.get_or_compute_json("slow", || async {
                crate::lifetime::valid_until(until);
                started.notify_one();
                release.notified().await;
                Ok(Computed::value("slow".to_owned(), vec![]))
            })
            .await
            .expect("leader")
        };
        let follower = async {
            started.notified().await;
            let page = pages
                .get_or_render("page", &(), || async {
                    // Waits for the leader's flight, then reads what it stored.
                    let value = bin
                        .get_or_compute_json("slow", || async {
                            followed.fetch_add(1, Ordering::SeqCst);
                            Ok(Computed::value("own".to_owned(), vec![]))
                        })
                        .await?
                        .unwrap_or_default();
                    Ok((value.into_bytes(), CacheMetadata::new()))
                })
                .await
                .expect("rendered");
            page.metadata.max_age
        };
        let releaser = async {
            tokio::task::yield_now().await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            release.notify_one();
        };
        let (_, max_age, ()) = tokio::join!(leader, follower, releaser);
        assert_eq!(followed.load(Ordering::SeqCst), 0, "the follower computed");
        assert!(
            matches!(max_age, MaxAge::Seconds(s) if s <= 40),
            "the follower's page is not bounded: {max_age:?}"
        );
    }

    #[tokio::test]
    async fn set_get_delete_and_ttl() {
        let (cache, clock) = cache();
        let bin = cache.bin(name("pages"));
        assert_eq!(bin.name().as_str(), "pages");
        assert!(!bin.is_confined());
        assert!(
            bin.put(
                "a",
                b"1".to_vec(),
                &SetOptions::ttl(Duration::from_secs(5)),
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        assert_eq!(
            bin.get("a").await.expect("get"),
            Some(Cached::Value(b"1".to_vec()))
        );
        clock.advance(Duration::from_secs(5));
        assert_eq!(bin.get("a").await.expect("get"), None);
        assert!(
            bin.put(
                "b",
                b"2".to_vec(),
                &SetOptions::default(),
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        bin.delete("b").await.expect("delete");
        assert_eq!(bin.get("b").await.expect("get"), None);
        assert!(
            bin.put(
                "c",
                b"3".to_vec(),
                &SetOptions::default(),
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        // A zero TTL stores nothing and drops what was there.
        assert!(
            !bin.put(
                "c",
                b"4".to_vec(),
                &SetOptions::ttl(Duration::ZERO),
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        assert_eq!(bin.get("c").await.expect("get"), None);
        assert!(
            bin.put(
                "d",
                b"5".to_vec(),
                &SetOptions::default(),
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        bin.clear().await.expect("clear");
        assert_eq!(bin.get("d").await.expect("get"), None);
    }

    #[tokio::test]
    async fn keys_and_tags_are_bounded() {
        let (cache, _) = cache();
        let bin = cache.bin(name("b"));
        assert!(bin.get("").await.is_err());
        assert!(bin.get(&"k".repeat(MAX_KEY_BYTES + 1)).await.is_err());
        assert!(bin.delete("").await.is_err());
        let many = SetOptions::tags((0..=MAX_TAGS).map(|i| tag(&format!("t{i}"))));
        assert!(
            bin.put(
                "k",
                Vec::new(),
                &many,
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn bins_are_isolated() {
        let (cache, _) = cache();
        let a = cache.bin(name("a"));
        let b = cache.bin(name("b"));
        assert!(
            a.put(
                "k",
                b"a".to_vec(),
                &SetOptions::default(),
                &a.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        assert_eq!(b.get("k").await.expect("get"), None);
        b.clear().await.expect("clear");
        assert!(a.get("k").await.expect("get").is_some());
    }

    #[tokio::test]
    async fn tags_invalidate_and_a_stamp_from_before_computing_wins() {
        let (cache, _) = cache();
        let bin = cache.bin(name("b"));
        let t = tag("entity:content:1");
        let opts = SetOptions::tags([t.clone()]);
        assert!(
            bin.put(
                "k",
                b"v".to_vec(),
                &opts,
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        cache
            .invalidate_tags(std::slice::from_ref(&t))
            .await
            .expect("invalidate");
        assert_eq!(bin.get("k").await.expect("get"), None);
        // A value computed before an invalidation and written after it is invalid at once.
        let before = bin.take_snapshot().await.expect("snapshot");
        bin.invalidate_tags(std::slice::from_ref(&t))
            .await
            .expect("invalidate");
        assert!(
            bin.put("k", b"old".to_vec(), &opts, &before)
                .await
                .expect("set")
        );
        assert_eq!(bin.get("k").await.expect("get"), None);
        // Duplicated tags are stored once.
        let twice = SetOptions::tags([t.clone(), t.clone()]).with_ttl(Duration::from_secs(9));
        assert!(
            bin.put(
                "k",
                b"new".to_vec(),
                &twice,
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        assert!(bin.get("k").await.expect("get").is_some());
    }

    #[tokio::test]
    async fn a_confined_bin_may_only_invalidate_its_own_tags() {
        let (cache, _) = cache();
        let trusted = cache.bin(name("core"));
        let t = tag("entity:content:1");
        assert!(
            trusted
                .put(
                    "k",
                    b"v".to_vec(),
                    &SetOptions::tags([t.clone()]),
                    &trusted.take_snapshot().await.expect("snapshot")
                )
                .await
                .expect("set")
        );
        let sandbox = cache
            .confined_bin(name("plugin_x"), BinLimits::UNLIMITED)
            .expect("valid");
        assert!(sandbox.is_confined());
        let error = sandbox
            .invalidate_tags(std::slice::from_ref(&t))
            .await
            .expect_err("refused");
        assert!(matches!(error, Error::AccessDenied(_)));
        assert!(
            trusted.get("k").await.expect("get").is_some(),
            "nothing was invalidated"
        );
        // Its own tags work, and it may tag its entries with global tags (read-only use).
        let own = sandbox.own_tag("list").expect("valid");
        assert_eq!(own.as_str(), "bin:~plugin_x:list");
        let opts = SetOptions::tags([own.clone(), t.clone()]);
        assert!(
            sandbox
                .put(
                    "k",
                    b"v".to_vec(),
                    &opts,
                    &sandbox.take_snapshot().await.expect("snapshot")
                )
                .await
                .expect("set")
        );
        sandbox.invalidate_tags(&[own]).await.expect("own tag");
        assert_eq!(sandbox.get("k").await.expect("get"), None);
        assert!(sandbox.own_tag("has space").is_err());
        // Another bin with a prefix of this one's name cannot borrow its tags.
        let other = cache
            .confined_bin(name("plugin"), BinLimits::UNLIMITED)
            .expect("valid");
        assert!(
            other
                .invalidate_tags(&[tag("bin:~plugin_x:list")])
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn json_helpers_and_negative_entries() {
        let (cache, _) = cache();
        let bin = cache.bin(name("b"));
        assert!(
            bin.put_json(
                "k",
                &vec![1, 2, 3],
                &SetOptions::default(),
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        assert_eq!(
            bin.get_json::<Vec<i32>>("k").await.expect("get"),
            Some(vec![1, 2, 3])
        );
        // Another shape (an older version of the type) is a miss, and the entry is dropped.
        assert_eq!(bin.get_json::<String>("k").await.expect("get"), None);
        assert_eq!(bin.get("k").await.expect("get"), None);
        assert!(
            bin.put_absent(
                "gone",
                &SetOptions::default(),
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        assert_eq!(bin.get("gone").await.expect("get"), Some(Cached::Absent));
        assert_eq!(bin.get_json::<i32>("gone").await.expect("get"), None);
        assert_eq!(bin.get_json::<i32>("missing").await.expect("get"), None);
    }

    #[tokio::test]
    async fn get_or_compute_caches_values_and_negative_results() {
        let (cache, clock) = cache();
        let bin = cache.bin(name("b"));
        let calls = AtomicUsize::new(0);
        for _ in 0..3 {
            let value = bin
                .get_or_compute_json("user:1", || async {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(Computed::value("alice".to_owned(), vec![tag("user:1")]))
                })
                .await
                .expect("computed");
            assert_eq!(value.as_deref(), Some("alice"));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        for _ in 0..3 {
            let value = bin
                .get_or_compute_json::<String, _, _>("user:2", || async {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(Computed::absent(Duration::from_secs(30), Vec::new()))
                })
                .await
                .expect("computed");
            assert_eq!(value, None);
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "the negative result was cached"
        );
        clock.advance(Duration::from_secs(30));
        let _ = bin
            .get_or_compute("user:2", || async {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(Computed::absent(Duration::from_secs(30), Vec::new()))
            })
            .await
            .expect("computed");
        assert_eq!(calls.load(Ordering::SeqCst), 3, "recomputed after expiry");
        // Errors are returned and not cached.
        let failed = bin
            .get_or_compute("err", || async { Err(Error::storage("down")) })
            .await;
        assert!(failed.is_err());
        assert_eq!(bin.get("err").await.expect("get"), None);
        assert_eq!(cache.flights.len(), 0, "locks are released");
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_misses_compute_once() {
        let (cache, _) = cache();
        let bin = cache.bin(name("b"));
        let calls = Arc::new(AtomicUsize::new(0));
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let bin = bin.clone();
            let calls = Arc::clone(&calls);
            tasks.push(tokio::spawn(async move {
                bin.get_or_compute("hot", || async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    // Simulated slow work (paused time: no real sleeping).
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    Ok(Computed::value(b"v".to_vec(), Vec::new()))
                })
                .await
            }));
        }
        for task in tasks {
            let value = task.await.expect("joined").expect("computed");
            assert_eq!(value.as_deref(), Some(&b"v"[..]));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_follower_stops_waiting_after_the_flight_timeout() {
        let (cache, _) = cache();
        let cache = cache.with_flight_timeout(Duration::from_secs(2));
        let bin = cache.bin(name("b"));
        let calls = Arc::new(AtomicUsize::new(0));
        let slow = {
            let bin = bin.clone();
            let calls = Arc::clone(&calls);
            tokio::spawn(async move {
                bin.get_or_compute("hot", || async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    Ok(Computed::value(b"slow".to_vec(), Vec::new()))
                })
                .await
            })
        };
        tokio::task::yield_now().await;
        let started = tokio::time::Instant::now();
        let fast = bin
            .get_or_compute("hot", || async {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(Computed::value(b"fast".to_vec(), Vec::new()))
            })
            .await
            .expect("computed");
        assert_eq!(fast.as_deref(), Some(&b"fast"[..]));
        let waited = started.elapsed();
        assert!(waited >= Duration::from_secs(2) && waited < Duration::from_secs(60));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        slow.await.expect("joined").expect("computed");
    }

    #[tokio::test]
    async fn rendered_output_is_never_served_to_another_principal() {
        let (cache, _) = cache();
        let pages = cache.bin(name("render"));
        // A public block and a per-user greeting compose one page.
        let block = CacheMetadata::new().with_tag(tag("block:menu"));
        let greeting = CacheMetadata::new()
            .with_tag(tag("entity:user:alice"))
            .with_context(Context::user());
        let page = block.merged(&greeting);
        assert!(page.is_private());
        let alice = [("user", "alice")];
        let bob = [("user", "bob")];
        assert!(
            pages
                .put_rendered(
                    "/front",
                    b"Hello alice".to_vec(),
                    &page,
                    &alice,
                    &pages.take_snapshot().await.expect("snapshot")
                )
                .await
                .expect("stored")
        );
        assert_eq!(
            pages.get_rendered("/front", &alice).await.expect("read"),
            Some(b"Hello alice".to_vec())
        );
        assert_eq!(
            pages.get_rendered("/front", &bob).await.expect("read"),
            None
        );
        // Without a principal the lookup fails closed.
        assert_eq!(pages.get_rendered("/front", &()).await.expect("read"), None);
        // An uncacheable fragment anywhere in the page stores nothing.
        let poisoned = page.clone().merged(&CacheMetadata::uncacheable());
        assert!(
            !pages
                .put_rendered(
                    "/other",
                    b"x".to_vec(),
                    &poisoned,
                    &alice,
                    &pages.take_snapshot().await.expect("snapshot")
                )
                .await
                .expect("not stored")
        );
        assert_eq!(
            pages.get_rendered("/other", &alice).await.expect("read"),
            None
        );
        // A context without a value: not stored either.
        assert!(
            !pages
                .put_rendered(
                    "/third",
                    b"x".to_vec(),
                    &page,
                    &(),
                    &pages.take_snapshot().await.expect("snapshot")
                )
                .await
                .expect("not stored")
        );
        // Invalidating a fragment's tag drops the page.
        cache
            .invalidate_tags(&[tag("block:menu")])
            .await
            .expect("invalidate");
        assert_eq!(
            pages.get_rendered("/front", &alice).await.expect("read"),
            None
        );
        // Public output is shared.
        let public = CacheMetadata::new().with_max_age(MaxAge::Seconds(60));
        assert!(
            pages
                .put_rendered(
                    "/about",
                    b"About".to_vec(),
                    &public,
                    &alice,
                    &pages.take_snapshot().await.expect("snapshot")
                )
                .await
                .expect("stored")
        );
        assert!(
            pages
                .get_rendered("/about", &bob)
                .await
                .expect("read")
                .is_some()
        );
    }

    #[test]
    fn set_options_from_metadata() {
        assert_eq!(
            SetOptions::from_metadata(&CacheMetadata::uncacheable()),
            None
        );
        let options = SetOptions::from_metadata(
            &CacheMetadata::new()
                .with_tag(tag("a"))
                .with_max_age(MaxAge::Seconds(7)),
        )
        .expect("cacheable");
        assert_eq!(options.ttl, Some(Duration::from_secs(7)));
        assert_eq!(options.tags, vec![tag("a")]);
    }
    /// Fails every invalidation while `failing` is set.
    #[derive(Debug)]
    struct Failing {
        inner: MemoryBackend,
        failing: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl CacheBackend for Failing {
        async fn snapshot(&self) -> Result<Stamp> {
            self.inner.snapshot().await
        }
        async fn get(&self, bin: &BinSpec, key: &str) -> Result<Option<Entry>> {
            self.inner.get(bin, key).await
        }
        async fn set(&self, bin: &BinSpec, key: &str, entry: Entry) -> Result<bool> {
            self.inner.set(bin, key, entry).await
        }
        async fn delete(&self, bin: &BinSpec, key: &str) -> Result<()> {
            self.inner.delete(bin, key).await
        }
        async fn clear(&self, bin: &BinSpec) -> Result<()> {
            self.inner.clear(bin).await
        }
        async fn invalidate_tags(&self, tags: &[Tag]) -> Result<()> {
            if self.failing.load(Ordering::SeqCst) {
                return Err(Error::storage("down"));
            }
            self.inner.invalidate_tags(tags).await
        }
        async fn invalidate_all(&self) -> Result<()> {
            if self.failing.load(Ordering::SeqCst) {
                return Err(Error::storage("down"));
            }
            self.inner.invalidate_all().await
        }
    }

    fn failing() -> (Cache, Arc<Failing>) {
        let clock = ManualClock::fixed();
        let backend = Arc::new(Failing {
            inner: MemoryBackend::new(MemoryLimits::default(), clock.clone()),
            failing: std::sync::atomic::AtomicBool::new(true),
        });
        (Cache::new(backend.clone(), clock), backend)
    }

    #[tokio::test]
    async fn too_many_pending_tags_collapse_into_invalidating_everything() {
        let (cache, backend) = failing();
        let bin = cache.bin(name("b"));
        let snapshot = bin.take_snapshot().await.expect("snapshot");
        assert!(
            bin.put(
                "k",
                b"v".to_vec(),
                &SetOptions::tags([tag("keep")]),
                &snapshot
            )
            .await
            .expect("set")
        );
        assert!(cache.invalidate_tags(&[]).await.is_ok(), "nothing to do");
        let many: Vec<Tag> = (0..=MAX_PENDING_TAGS)
            .map(|i| tag(&format!("t{i}")))
            .collect();
        assert!(cache.invalidate_tags(&many).await.is_err());
        assert_eq!(cache.pending_invalidations(), usize::MAX);
        // Still down: reads miss, retries fail.
        assert!(!cache.retry_pending().await);
        assert_eq!(bin.get("k").await.expect("get"), None);
        backend.failing.store(false, Ordering::SeqCst);
        assert!(cache.retry_pending().await);
        assert_eq!(cache.pending_invalidations(), 0);
        // Everything was invalidated, even entries whose tags were never named.
        assert_eq!(bin.get("k").await.expect("get"), None);
        assert!(cache.retry_pending().await, "nothing pending");
    }

    #[tokio::test]
    async fn a_failed_invalidate_all_stays_pending() {
        let (cache, backend) = failing();
        assert!(cache.invalidate_all().await.is_err());
        assert_eq!(cache.pending_invalidations(), usize::MAX);
        backend.failing.store(false, Ordering::SeqCst);
        cache.invalidate_all().await.expect("lands");
        assert!(cache.retry_pending().await);
        // A confined bin's failed own-tag invalidation is pending like any other.
        backend.failing.store(true, Ordering::SeqCst);
        let sandbox = cache
            .confined_bin(name("x"), BinLimits::CONFINED)
            .expect("valid");
        let own = sandbox.own_tag("a").expect("valid");
        assert!(sandbox.invalidate_tags(&[own]).await.is_err());
        assert_eq!(cache.pending_invalidations(), 1);
    }

    #[tokio::test]
    async fn the_default_backend_cannot_invalidate_everything() {
        #[derive(Debug)]
        struct Bare;
        #[async_trait::async_trait]
        impl CacheBackend for Bare {
            async fn snapshot(&self) -> Result<Stamp> {
                Ok(0)
            }
            async fn get(&self, _: &BinSpec, _: &str) -> Result<Option<Entry>> {
                Ok(None)
            }
            async fn set(&self, _: &BinSpec, _: &str, _: Entry) -> Result<bool> {
                Ok(false)
            }
            async fn delete(&self, _: &BinSpec, _: &str) -> Result<()> {
                Ok(())
            }
            async fn clear(&self, _: &BinSpec) -> Result<()> {
                Ok(())
            }
            async fn invalidate_tags(&self, _: &[Tag]) -> Result<()> {
                Ok(())
            }
        }
        assert!(Bare.invalidate_all().await.is_err());
        let cache = Cache::new(Arc::new(Bare), ManualClock::fixed());
        assert!(cache.invalidate_all().await.is_err());
        assert_eq!(cache.pending_invalidations(), usize::MAX);
        let bin = cache.bin(name("b"));
        assert_eq!(bin.get("k").await.expect("get"), None);
        assert_eq!(bin.take_snapshot().await.expect("snapshot").stamp(), 0);
    }

    #[tokio::test]
    async fn a_confined_bin_has_an_invalidation_budget_per_minute() {
        let (cache, clock) = cache();
        let limits = BinLimits {
            max_invalidations_per_minute: 3,
            ..BinLimits::CONFINED
        };
        let sandbox = cache.confined_bin(name("x"), limits).expect("valid");
        let own = |s: &str| sandbox.own_tag(s).expect("valid");
        sandbox
            .invalidate_tags(&[own("a"), own("b"), own("a")])
            .await
            .expect("two distinct tags");
        sandbox.invalidate_tags(&[own("c")]).await.expect("third");
        let error = sandbox
            .invalidate_tags(&[own("d")])
            .await
            .expect_err("over budget");
        assert!(matches!(error, Error::AccessDenied(_)));
        // Another confined bin has its own budget; trusted bins have none.
        let other = cache.confined_bin(name("y"), limits).expect("valid");
        other
            .invalidate_tags(&[other.own_tag("a").expect("valid")])
            .await
            .expect("own budget");
        let trusted = cache.bin(name("x"));
        let tags: Vec<Tag> = (0..10).map(|i| tag(&format!("t{i}"))).collect();
        trusted.invalidate_tags(&tags).await.expect("unlimited");
        // The budget refills after a minute.
        clock.advance(Duration::from_secs(60));
        sandbox
            .invalidate_tags(&[own("d")])
            .await
            .expect("refilled");
        // Too long a name for the confined namespace is refused.
        let long = Identifier::new("a".repeat(Identifier::MAX_LEN)).expect("valid");
        assert!(cache.confined_bin(long, BinLimits::CONFINED).is_err());
    }

    #[tokio::test]
    async fn snapshots_are_ordered_and_rendered_bases_are_bounded() {
        let (cache, _) = cache();
        let bin = cache.bin(name("b"));
        let before = bin.take_snapshot().await.expect("snapshot");
        cache
            .invalidate_tags(&[tag("t")])
            .await
            .expect("invalidate");
        assert!(bin.take_snapshot().await.expect("snapshot").stamp() > before.stamp());
        assert!(bin.get_rendered("", &()).await.is_err());
        let snapshot = bin.take_snapshot().await.expect("snapshot");
        assert!(
            bin.put_rendered("", Vec::new(), &CacheMetadata::new(), &(), &snapshot)
                .await
                .is_err()
        );
        // A context list that no longer parses is a miss, and dropped.
        let raw = bin.take_snapshot().await.expect("snapshot");
        assert!(
            bin.store(
                &contexts_key("/x"),
                Some(encode(&["not a context"]).expect("json")),
                &SetOptions::default(),
                &raw
            )
            .await
            .expect("set")
        );
        assert_eq!(bin.get_rendered("/x", &()).await.expect("read"), None);
        assert_eq!(bin.read(&contexts_key("/x")).await.expect("read"), None);
        assert!(
            bin.store(
                &contexts_key("/y"),
                Some(b"not json".to_vec()),
                &SetOptions::default(),
                &raw
            )
            .await
            .expect("set")
        );
        assert_eq!(bin.get_rendered("/y", &()).await.expect("read"), None);
        assert_eq!(bin.read(&contexts_key("/y")).await.expect("read"), None);
    }
}
