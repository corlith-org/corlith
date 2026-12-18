//! The raw write path, for this crate's own tests only (feature `testing`, never enabled in
//! production builds; the kernel and packages have no use for it).
//!
//! It exposes what the public API deliberately hides — taking a snapshot and writing with
//! it as two separate steps — so tests can reproduce the stale-store race (a snapshot taken
//! after the data was read) and prove the closure API closes it. Production code that
//! imports this module reintroduces that race.

use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::Result;
use serde::Serialize;

use crate::backend::CacheBackend;
pub use crate::cache::Snapshot;
use crate::cache::{Cache, CacheBin, SetOptions};
pub use crate::database::BetweenReads;
use crate::metadata::{CacheMetadata, ContextValues};

/// The raw snapshot and writes of a [`CacheBin`]. Bring it into scope to call them.
#[async_trait]
pub trait RawWrites {
    /// The invalidation sequence now.
    async fn snapshot(&self) -> Result<Snapshot>;
    async fn set(
        &self,
        key: &str,
        value: Vec<u8>,
        options: &SetOptions,
        snapshot: &Snapshot,
    ) -> Result<bool>;
    async fn set_absent(
        &self,
        key: &str,
        options: &SetOptions,
        snapshot: &Snapshot,
    ) -> Result<bool>;
    async fn set_json<T: Serialize + Sync>(
        &self,
        key: &str,
        value: &T,
        options: &SetOptions,
        snapshot: &Snapshot,
    ) -> Result<bool>;
    async fn set_rendered(
        &self,
        base: &str,
        output: Vec<u8>,
        metadata: &CacheMetadata,
        values: &dyn ContextValues,
        snapshot: &Snapshot,
    ) -> Result<bool>;
}

#[async_trait]
impl RawWrites for CacheBin {
    async fn snapshot(&self) -> Result<Snapshot> {
        self.take_snapshot().await
    }

    async fn set(
        &self,
        key: &str,
        value: Vec<u8>,
        options: &SetOptions,
        snapshot: &Snapshot,
    ) -> Result<bool> {
        self.put(key, value, options, snapshot).await
    }

    async fn set_absent(
        &self,
        key: &str,
        options: &SetOptions,
        snapshot: &Snapshot,
    ) -> Result<bool> {
        self.put_absent(key, options, snapshot).await
    }

    async fn set_json<T: Serialize + Sync>(
        &self,
        key: &str,
        value: &T,
        options: &SetOptions,
        snapshot: &Snapshot,
    ) -> Result<bool> {
        self.put_json(key, value, options, snapshot).await
    }

    async fn set_rendered(
        &self,
        base: &str,
        output: Vec<u8>,
        metadata: &CacheMetadata,
        values: &dyn ContextValues,
        snapshot: &Snapshot,
    ) -> Result<bool> {
        self.put_rendered(base, output, metadata, values, snapshot)
            .await
    }
}

/// The backend behind `cache`.
pub fn backend(cache: &Cache) -> &Arc<dyn CacheBackend> {
    cache.backend()
}
