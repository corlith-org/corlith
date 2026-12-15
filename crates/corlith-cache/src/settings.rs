//! Cache configuration and backend construction, for the kernel.

use std::sync::Arc;
use std::time::Duration;

use corlith_core::{Error, Result};
use corlith_db::Db;
use serde::{Deserialize, Serialize};

use crate::backend::CacheBackend;
use crate::cache::Cache;
use crate::chain::ChainBackend;
use crate::clock::Clock;
use crate::database::DatabaseBackend;
use crate::memory::{MemoryBackend, MemoryLimits};
use crate::null::NullBackend;

/// Which backend [`CacheSettings::build`] creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    /// Nothing is cached.
    None,
    /// This process only; correct for a single instance.
    Memory,
    /// The shared database only.
    Database,
    /// Memory in front of the database: the default, correct for several instances.
    #[default]
    Chain,
}

/// `[cache]` settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CacheSettings {
    pub backend: BackendKind,
    pub memory: MemoryLimits,
    /// Chain backend: how stale another instance's memory tier may be after an
    /// invalidation (milliseconds). 0 checks the database on every read.
    pub sync_interval_ms: u64,
    /// How long a computation waits for another computing the same key (milliseconds).
    pub flight_timeout_ms: u64,
    /// Pruning: tag versions older than this are compacted into the floor (seconds).
    pub tag_retention_secs: u64,
}

impl Default for CacheSettings {
    fn default() -> Self {
        Self {
            backend: BackendKind::default(),
            memory: MemoryLimits::default(),
            sync_interval_ms: 1000,
            flight_timeout_ms: 10_000,
            tag_retention_secs: 7 * 24 * 3600,
        }
    }
}

impl CacheSettings {
    pub fn sync_interval(&self) -> Duration {
        Duration::from_millis(self.sync_interval_ms)
    }

    pub fn tag_retention(&self) -> Duration {
        Duration::from_secs(self.tag_retention_secs)
    }

    /// The backend these settings describe. `db` is needed for the database and chain
    /// backends; their schema ([`SCHEMA`](crate::SCHEMA)) must be applied.
    pub fn backend(&self, db: Option<&Db>, clock: Arc<dyn Clock>) -> Result<Arc<dyn CacheBackend>> {
        let database = || {
            db.cloned()
                .map(|db| DatabaseBackend::new(db, Arc::clone(&clock)))
                .ok_or_else(|| Error::config("the cache backend needs a database"))
        };
        Ok(match self.backend {
            BackendKind::None => Arc::new(NullBackend),
            BackendKind::Memory => Arc::new(MemoryBackend::new(self.memory, Arc::clone(&clock))),
            BackendKind::Database => Arc::new(database()?),
            BackendKind::Chain => Arc::new(ChainBackend::new(
                self.memory,
                database()?,
                self.sync_interval(),
                Arc::clone(&clock),
            )),
        })
    }

    /// A [`Cache`] over [`backend`](Self::backend).
    pub fn build(&self, db: Option<&Db>, clock: Arc<dyn Clock>) -> Result<Cache> {
        let backend = self.backend(db, Arc::clone(&clock))?;
        Ok(Cache::new(backend, clock)
            .with_flight_timeout(Duration::from_millis(self.flight_timeout_ms)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SystemClock;

    #[test]
    fn defaults_and_construction_without_a_database() {
        let settings = CacheSettings::default();
        assert_eq!(settings.backend, BackendKind::Chain);
        assert_eq!(settings.sync_interval(), Duration::from_secs(1));
        assert_eq!(settings.tag_retention(), Duration::from_secs(604_800));
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        assert!(matches!(
            settings.build(None, Arc::clone(&clock)),
            Err(Error::Config(_))
        ));
        let database = CacheSettings {
            backend: BackendKind::Database,
            ..CacheSettings::default()
        };
        assert!(database.backend(None, Arc::clone(&clock)).is_err());
        for backend in [BackendKind::None, BackendKind::Memory] {
            let settings = CacheSettings {
                backend,
                ..CacheSettings::default()
            };
            assert!(settings.build(None, Arc::clone(&clock)).is_ok());
        }
        let parsed: CacheSettings =
            serde_json::from_str(r#"{"backend": "memory", "memory": {"max_entries": 5}}"#)
                .expect("parses");
        assert_eq!(parsed.backend, BackendKind::Memory);
        assert_eq!(parsed.memory.max_entries, 5);
        assert_eq!(parsed.memory.max_bytes, MemoryLimits::default().max_bytes);
    }
}
