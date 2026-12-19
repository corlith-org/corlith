//! What a stored value names, recorded with the write that stores it.
//!
//! A configuration document or a key/value entry can name something whose life depends on
//! being named — a file of the media library is collected once nothing names it. The store
//! does not know what is named: a [`NamedValues`] attached to it
//! ([`ConfigStore::watch`](crate::ConfigStore::watch), [`KvStore::watch`](crate::KvStore::watch))
//! reads each value before the write ([`NamedValues::named`], no I/O) and records what it
//! names inside the writing transaction ([`NamedValues::record`]), so the value and the
//! record of what it names commit together or not at all. A removed value records nothing
//! named.

use std::fmt::Debug;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use corlith_core::Result;
use corlith_db::Tx;
use serde_json::Value;
use uuid::Uuid;

/// Reads what stored values name and records it (see the module documentation).
#[async_trait]
pub trait NamedValues: Send + Sync + Debug {
    /// What `data` names. Pure: called before the writing transaction begins.
    fn named(&self, data: &Value) -> Vec<Uuid>;

    /// Record, in the writing transaction `tx`, that `holder` (`config:<name>`,
    /// `kv:<namespace>:<key>`) names exactly `named` now (nothing once it is removed).
    async fn record(&self, tx: &mut Tx, holder: &str, named: &[Uuid]) -> Result<()>;
}

/// The attached reader of a store, shared by every clone of it (the first attachment wins).
#[derive(Debug, Clone, Default)]
pub(crate) struct Watch(Arc<OnceLock<Arc<dyn NamedValues>>>);

impl Watch {
    pub(crate) fn attach(&self, reader: Arc<dyn NamedValues>) {
        if self.0.set(reader).is_err() {
            tracing::warn!("a store was handed a second reader of what its values name");
        }
    }

    pub(crate) fn get(&self) -> Option<&Arc<dyn NamedValues>> {
        self.0.get()
    }

    /// What `data` names, read before writing (nothing without a reader).
    pub(crate) fn named(&self, data: Option<&Value>) -> Vec<Uuid> {
        match (self.get(), data) {
            (Some(reader), Some(data)) => reader.named(data),
            _ => Vec::new(),
        }
    }

    /// Record in `tx` that `holder` names `named` (a no-op without a reader).
    pub(crate) async fn record(&self, tx: &mut Tx, holder: &str, named: &[Uuid]) -> Result<()> {
        match self.get() {
            Some(reader) => reader.record(tx, holder, named).await,
            None => Ok(()),
        }
    }
}

/// The holder name of configuration document `name`.
pub fn config_holder(name: &str) -> String {
    format!("config:{name}")
}

/// The holder name of key `key` in key/value namespace `namespace`.
pub fn kv_holder(namespace: &str, key: &str) -> String {
    format!("kv:{namespace}:{key}")
}
