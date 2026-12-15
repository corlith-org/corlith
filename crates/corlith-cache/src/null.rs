//! A backend that stores nothing: every read misses. For disabling caching without
//! changing callers, and for tests of the uncached path.

use async_trait::async_trait;
use corlith_core::Result;

use crate::backend::{BinSpec, CacheBackend, Entry, Stamp};
use crate::tag::Tag;

#[derive(Debug, Clone, Copy, Default)]
pub struct NullBackend;

#[async_trait]
impl CacheBackend for NullBackend {
    async fn snapshot(&self) -> Result<Stamp> {
        Ok(0)
    }

    async fn get(&self, _bin: &BinSpec, _key: &str) -> Result<Option<Entry>> {
        Ok(None)
    }

    async fn set(&self, _bin: &BinSpec, _key: &str, _entry: Entry) -> Result<bool> {
        Ok(false)
    }

    async fn delete(&self, _bin: &BinSpec, _key: &str) -> Result<()> {
        Ok(())
    }

    async fn clear(&self, _bin: &BinSpec) -> Result<()> {
        Ok(())
    }

    async fn invalidate_tags(&self, _tags: &[Tag]) -> Result<()> {
        Ok(())
    }

    async fn invalidate_all(&self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use corlith_core::MachineName;

    use super::*;
    use crate::backend::BinLimits;

    #[tokio::test]
    async fn stores_nothing() {
        let bin = BinSpec {
            name: MachineName::new("b").expect("valid"),
            limits: BinLimits::UNLIMITED,
            confined: false,
        };
        let backend = NullBackend;
        let entry = Entry {
            value: Some(b"v".to_vec()),
            tags: Vec::new(),
            stamp: 0,
            expires_at: None,
        };
        assert_eq!(backend.snapshot().await.expect("snapshot"), 0);
        assert!(!backend.set(&bin, "k", entry).await.expect("set"));
        assert_eq!(backend.get(&bin, "k").await.expect("get"), None);
        backend.delete(&bin, "k").await.expect("delete");
        backend.clear(&bin).await.expect("clear");
        backend
            .invalidate_tags(&[Tag::new("t").expect("valid")])
            .await
            .expect("invalidate");
        backend.invalidate_all().await.expect("invalidate all");
    }
}
