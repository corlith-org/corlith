//! Caching with tag invalidation.
//!
//! * [`Cache`] hands out [`CacheBin`]s; every read and write goes through a bin, which binds
//!   its name into every operation. A [`confined`](Cache::confined_bin) bin (for a
//!   sandboxed package) has quotas, never evicts other bins' entries and may invalidate
//!   only its own tags.
//! * Every write is a closure the cache runs after taking the invalidation snapshot itself
//!   ([`CacheBin::get_or_compute`], [`CacheBin::get_or_compute_json`],
//!   [`CacheBin::get_or_render`]); no caller can take a snapshot or build an [`Entry`], so
//!   none can store a value stamped after its data was read. Failed invalidations stay
//!   pending and make reads miss until they land; [`Cache::invalidate_in`] records one
//!   inside the change's transaction.
//! * Entries are bytes ([`CacheBin::get`]) with serde helpers, a TTL, [`Tag`]s, negative
//!   entries ([`Cached::Absent`]) and single-flight computation.
//! * Backends ([`CacheBackend`]): [`MemoryBackend`] (bounded LRU), [`DatabaseBackend`]
//!   (all four databases, with [`DatabaseBackend::prune`]), [`ChainBackend`] (memory in
//!   front of the database) and [`NullBackend`]. [`CacheSettings`] builds one.
//! * [`CacheMetadata`] bubbles tags, [`Context`]s and max-age up through rendered
//!   fragments and derives cache keys and HTTP headers from them.
//! * [`invalidation`] maps entity and subtype hooks to tag invalidations.
//! * [`valid_until`] bounds a value by an input that changes with time alone (see
//!   [`lifetime`]): it, and everything computed from it, is stored no longer.
//!
//! # Invalidation across instances
//!
//! The database holds one invalidation **sequence** and, per tag, the sequence value at
//! which it was last invalidated (its **version**). Invalidating tags increments the
//! sequence once and writes it as the version of each tag: O(tags). Every entry carries a
//! **stamp**, the sequence read *before* its value was computed; it is valid while no tag
//! of it has a version above its stamp (and the stamp is at or above the **floor**, which
//! pruning raises when it compacts old tag rows). Because the stamp predates the
//! computation, a value computed from data that changed while it was being computed is
//! never valid: the change commits, then its invalidation bumps the version above the
//! stamp.
//!
//! The database tier checks validity on every read. The memory tier of the
//! [`ChainBackend`] validates against tag versions it syncs from the database at most
//! every `sync_interval`, which is the staleness bound: an invalidation committed at time
//! `T` is not served by any instance once `sync_interval` has passed after `T` on its
//! monotonic clock (see [`chain`] for why each sync is complete and what the bound rests on).
//! Time is injectable ([`Clock`]).

mod backend;
mod cache;
pub mod chain;
pub mod clock;
mod database;
pub mod invalidation;
pub mod lifetime;
mod memory;
mod metadata;
mod null;
#[cfg(any(test, feature = "observe"))]
pub mod observe;
mod schema;
mod settings;
mod tag;
#[cfg(feature = "testing")]
pub mod testing;

pub use crate::backend::{BinLimits, BinSpec, BinUsage, CacheBackend, Entry, Stamp, Tier};
pub use crate::cache::{
    Cache, CacheBin, Cached, Computed, MAX_KEY_BYTES, MAX_PENDING_TAGS, MAX_TAGS, RenderedPage,
    SetOptions,
};
pub use crate::chain::ChainBackend;
pub use crate::clock::{Clock, ManualClock, SystemClock};
pub use crate::database::{DatabaseBackend, PruneReport};
pub use crate::lifetime::valid_until;
pub use crate::memory::{MemoryBackend, MemoryLimits};
pub use crate::metadata::{CacheMetadata, Context, ContextValues, HttpCachePolicy, MaxAge, Source};
pub use crate::null::NullBackend;
pub use crate::schema::SCHEMA;
pub use crate::settings::{BackendKind, CacheSettings};
pub use crate::tag::{MAX_TAG_BYTES, Tag};

/// Provider name for this crate's migrations and hook registrations.
pub const PROVIDER: &str = "cache";
