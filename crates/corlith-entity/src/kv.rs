//! Namespaced JSON key/value storage. Backs the plugin `kv` capability.
//!
//! Isolation is structural: the only way to read or write values is through a
//! [`KvNamespace`] handle, which binds its namespace into every statement. The host hands a
//! plugin the handle for its own id and nothing else.
//!
//! Quotas: besides the per-key and per-value limits, a namespace holds at most
//! [`KvLimits::max_keys`] keys and [`KvLimits::max_namespace_bytes`] bytes (keys plus JSON
//! values). Usage is kept in `kv_namespaces`, whose row every write locks, so the quota
//! holds under concurrent writers on every backend; deleting frees quota.

use corlith_core::boxed::Boxed;
use corlith_core::{Error, Identifier, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Timestamp, Tx, insert_ignore, json, upsert};
use serde_json::Value;

use crate::config::starts_with;

/// The longest key any limits allow, in bytes (the `kv.key` column holds 512 characters).
pub const MAX_KV_KEY_BYTES: usize = 512;

/// Size limits enforced on every write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KvLimits {
    /// Maximum key length in bytes (never more than [`MAX_KV_KEY_BYTES`]).
    pub max_key_bytes: usize,
    /// Maximum size of a value serialized as JSON, in bytes.
    pub max_value_bytes: usize,
    /// Maximum number of keys returned by one [`KvNamespace::keys`] call.
    pub max_list: usize,
    /// Maximum number of keys in one namespace.
    pub max_keys: u64,
    /// Maximum bytes (keys plus JSON values) in one namespace.
    pub max_namespace_bytes: u64,
}

impl Default for KvLimits {
    fn default() -> Self {
        Self {
            max_key_bytes: 255,
            max_value_bytes: 64 * 1024,
            max_list: 1000,
            max_keys: 10_000,
            max_namespace_bytes: 16 * 1024 * 1024,
        }
    }
}

/// The key/value store. Hands out per-namespace handles.
#[derive(Debug, Clone)]
pub struct KvStore {
    db: Db,
    limits: KvLimits,
    /// What each written value names, recorded with the write ([`KvStore::watch`]).
    watch: crate::watch::Watch,
}

impl KvStore {
    /// A store on `db` with default limits.
    pub fn new(db: impl Into<Db>) -> Self {
        Self::with_limits(db, KvLimits::default())
    }

    /// This store on another handle of the database, e.g. a [`corlith_db::Scope`]'s.
    pub fn on(&self, db: Db) -> Self {
        Self {
            db,
            limits: self.limits,
            watch: self.watch.clone(),
        }
    }

    /// Record what every value names with each write of it from now on, for every clone of
    /// this store ([`crate::watch`]). The first attachment wins.
    pub fn watch(&self, reader: std::sync::Arc<dyn crate::watch::NamedValues>) {
        self.watch.attach(reader);
    }

    pub fn with_limits(db: impl Into<Db>, limits: KvLimits) -> Self {
        Self {
            db: db.into(),
            limits,
            watch: crate::watch::Watch::default(),
        }
    }

    /// This store with other limits, for a namespace of the core's own.
    pub fn limited(&self, limits: KvLimits) -> Self {
        Self {
            limits,
            ..self.clone()
        }
    }

    pub fn limits(&self) -> KvLimits {
        self.limits
    }

    /// A handle confined to `namespace`.
    pub fn namespace(&self, namespace: Identifier) -> KvNamespace {
        KvNamespace {
            store: self.clone(),
            namespace,
        }
    }

    /// Remove everything in `namespace` (e.g. when a plugin is uninstalled), freeing its
    /// quota. Returns the number of keys removed.
    pub async fn delete_namespace(&self, namespace: &Identifier) -> Result<u64> {
        let mut tx = self.db.begin_write().await?;
        if self.watch.get().is_some() {
            let keys: Vec<(String,)> = tx
                .fetch_all(
                    &Query::select()
                        .column("key")
                        .from("kv")
                        .and_where(Expr::col("namespace").eq(namespace.as_str()))
                        .to_owned(),
                )
                .await?;
            for (key,) in keys {
                self.watch
                    .record(
                        &mut tx,
                        &crate::watch::kv_holder(namespace.as_str(), &key),
                        &[],
                    )
                    .await?;
            }
        }
        let removed = tx
            .execute(
                &Query::delete()
                    .from_table("kv")
                    .and_where(Expr::col("namespace").eq(namespace.as_str()))
                    .to_owned(),
            )
            .await?;
        tx.execute(
            &Query::delete()
                .from_table("kv_namespaces")
                .and_where(Expr::col("namespace").eq(namespace.as_str()))
                .to_owned(),
        )
        .await?;
        tx.commit().await?;
        Ok(removed)
    }
}

/// Key/value access confined to one namespace.
#[derive(Debug, Clone)]
pub struct KvNamespace {
    store: KvStore,
    namespace: Identifier,
}

/// Keys and bytes a namespace uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KvUsage {
    pub keys: u64,
    pub bytes: u64,
}

impl KvNamespace {
    pub fn name(&self) -> &Identifier {
        &self.namespace
    }

    fn entry(&self, key: &str) -> Expr {
        Expr::col("namespace")
            .eq(self.namespace.as_str())
            .and(Expr::col("key").eq(key))
    }

    pub async fn get(&self, key: &str) -> Result<Option<Value>> {
        self.check_key(key)?;
        let statement = Query::select()
            .column("value")
            .from("kv")
            .and_where(self.entry(key))
            .to_owned();
        Ok(self
            .store
            .db
            .fetch_optional::<(Json<Value>,)>(&statement)
            .await?
            .map(|(value,)| value.0))
    }

    /// Store `value` under `key`. Refused when the value is too large or the namespace
    /// would exceed its quota (see [`KvLimits`]); nothing is written then.
    ///
    /// Boxed ([`corlith_core::boxed`]).
    pub fn set<'a>(&'a self, key: &'a str, value: &'a Value) -> Boxed<'a, Result<()>> {
        Box::pin(self.set_now(key, value))
    }

    async fn set_now(&self, key: &str, value: &Value) -> Result<()> {
        self.check_key(key)?;
        let size = serde_json::to_vec(value).map_err(Error::internal)?.len();
        let max = self.store.limits.max_value_bytes;
        if size > max {
            return Err(Error::invalid(
                "value",
                format!("value is {size} bytes; the limit is {max}"),
            ));
        }
        let entry = bytes(key.len() + size);
        let named = self.store.watch.named(Some(value));
        // One transaction that only reads and writes the namespace's usage and the entry and
        // records what it names: run again when it loses a lock conflict (thirty-fourth review
        // AA5).
        self.store
            .db
            .retry_transient(|| self.set_once(key, value, entry, &named))
            .await
    }

    async fn set_once(
        &self,
        key: &str,
        value: &Value,
        entry: u64,
        named: &[uuid::Uuid],
    ) -> Result<()> {
        let mut tx = self.store.db.begin_write().await?;
        let usage = self.lock_usage(&mut tx).await?;
        let previous = self.stored_size(&mut tx, key).await?;
        let next = KvUsage {
            keys: usage.keys + u64::from(previous.is_none()),
            bytes: (usage.bytes - Ord::min(previous.unwrap_or(0), usage.bytes)) + entry,
        };
        let limits = self.store.limits;
        // A write that does not grow usage is always allowed (e.g. after limits shrank).
        if previous.is_none() && next.keys > limits.max_keys {
            return Err(Error::invalid(
                "key",
                format!(
                    "namespace `{}` is full: it may hold at most {} keys",
                    self.namespace, limits.max_keys
                ),
            ));
        }
        if next.bytes > limits.max_namespace_bytes && next.bytes > usage.bytes {
            return Err(Error::invalid(
                "value",
                format!(
                    "namespace `{}` would hold {} bytes; its quota is {}",
                    self.namespace, next.bytes, limits.max_namespace_bytes
                ),
            ));
        }
        let insert = Query::insert()
            .into_table("kv")
            .columns(["namespace", "key", "value", "size", "updated_at"])
            .values([
                self.namespace.as_str().into(),
                key.into(),
                value.clone().into(),
                signed(entry).into(),
                Timestamp::now().into(),
            ])
            .map_err(Error::internal)?
            .on_conflict(upsert(
                &["namespace", "key"],
                &["value", "size", "updated_at"],
            ))
            .to_owned();
        tx.execute(&insert).await?;
        self.save_usage(&mut tx, next).await?;
        self.store
            .watch
            .record(&mut tx, &self.holder(key), named)
            .await?;
        tx.commit().await
    }

    /// The holder name of `key` ([`crate::watch::kv_holder`]).
    fn holder(&self, key: &str) -> String {
        crate::watch::kv_holder(self.namespace.as_str(), key)
    }

    /// Remove `key`, freeing its quota; `false` if it did not exist.
    pub async fn delete(&self, key: &str) -> Result<bool> {
        self.check_key(key)?;
        let mut tx = self.store.db.begin_write().await?;
        let usage = self.lock_usage(&mut tx).await?;
        let Some(size) = self.stored_size(&mut tx, key).await? else {
            return Ok(false);
        };
        tx.execute(
            &Query::delete()
                .from_table("kv")
                .and_where(self.entry(key))
                .to_owned(),
        )
        .await?;
        let next = KvUsage {
            keys: usage.keys.saturating_sub(1),
            bytes: usage.bytes.saturating_sub(size),
        };
        self.save_usage(&mut tx, next).await?;
        self.store
            .watch
            .record(&mut tx, &self.holder(key), &[])
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Keys starting with `prefix` (literal match; `%` and `_` are not wildcards), sorted
    /// by bytes, at most [`KvLimits::max_list`].
    pub async fn keys(&self, prefix: &str) -> Result<Vec<String>> {
        let db = &self.store.db;
        let mut select = Query::select();
        select
            .column("key")
            .from("kv")
            .and_where(Expr::col("namespace").eq(self.namespace.as_str()));
        if !prefix.is_empty() {
            select.and_where(starts_with(db.backend(), "key", prefix)?);
        }
        select
            .order_by_expr(
                json::for_backend(db.backend()).text_order(Expr::col("key"))?,
                Order::Asc,
            )
            .limit(u64::try_from(self.store.limits.max_list).unwrap_or(u64::MAX));
        let rows: Vec<(String,)> = db.fetch_all(&select).await?;
        Ok(rows.into_iter().map(|(key,)| key).collect())
    }

    /// Remove every key in this namespace.
    pub async fn clear(&self) -> Result<u64> {
        self.store.delete_namespace(&self.namespace).await
    }

    /// Keys and bytes this namespace uses.
    pub async fn usage(&self) -> Result<KvUsage> {
        let statement = Query::select()
            .columns(["keys", "bytes"])
            .from("kv_namespaces")
            .and_where(Expr::col("namespace").eq(self.namespace.as_str()))
            .to_owned();
        Ok(self
            .store
            .db
            .fetch_optional::<(i64, i64)>(&statement)
            .await?
            .map(usage)
            .unwrap_or_default())
    }

    /// Create the usage row if needed and lock it until the transaction ends.
    async fn lock_usage(&self, tx: &mut Tx) -> Result<KvUsage> {
        let create = Query::insert()
            .into_table("kv_namespaces")
            .columns(["namespace", "keys", "bytes"])
            .values([self.namespace.as_str().into(), 0_i64.into(), 0_i64.into()])
            .map_err(Error::internal)?
            .on_conflict(insert_ignore(&["namespace"]))
            .to_owned();
        tx.execute(&create).await?;
        let statement = Query::select()
            .columns(["keys", "bytes"])
            .from("kv_namespaces")
            .and_where(Expr::col("namespace").eq(self.namespace.as_str()))
            .lock_exclusive()
            .to_owned();
        Ok(usage(tx.fetch_one::<(i64, i64)>(&statement).await?))
    }

    async fn save_usage(&self, tx: &mut Tx, next: KvUsage) -> Result<()> {
        tx.execute(
            &Query::update()
                .table("kv_namespaces")
                .values([
                    ("keys", Expr::val(signed(next.keys))),
                    ("bytes", Expr::val(signed(next.bytes))),
                ])
                .and_where(Expr::col("namespace").eq(self.namespace.as_str()))
                .to_owned(),
        )
        .await
        .map(drop)
    }

    async fn stored_size(&self, tx: &mut Tx, key: &str) -> Result<Option<u64>> {
        let statement = Query::select()
            .column("size")
            .from("kv")
            .and_where(self.entry(key))
            .to_owned();
        Ok(tx
            .fetch_optional::<(i64,)>(&statement)
            .await?
            .map(|(size,)| u64::try_from(size).unwrap_or(0)))
    }

    fn check_key(&self, key: &str) -> Result<()> {
        let max = self.store.limits.max_key_bytes.min(MAX_KV_KEY_BYTES);
        let problem = if key.is_empty() {
            Some("key must not be empty".to_owned())
        } else if key.len() > max {
            Some(format!("key is {} bytes; the limit is {max}", key.len()))
        } else if key.chars().any(char::is_control) {
            Some("key must not contain control characters".to_owned())
        } else if key.ends_with(' ') {
            // MySQL and MariaDB compare text ignoring trailing spaces, so `a` and `a ` would
            // be one key there and two elsewhere; refusing them keeps every backend alike.
            Some("key must not end with a space".to_owned())
        } else {
            None
        };
        problem.map_or(Ok(()), |message| Err(Error::invalid("key", message)))
    }
}

fn usage((keys, bytes): (i64, i64)) -> KvUsage {
    KvUsage {
        keys: u64::try_from(keys).unwrap_or(0),
        bytes: u64::try_from(bytes).unwrap_or(0),
    }
}

fn bytes(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

fn signed(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}
