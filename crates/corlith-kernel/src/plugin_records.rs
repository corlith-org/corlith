//! Plugins' own collections of records (interface 0.3, `[records.<collection>]`).
//!
//! What the broker has checked before a call arrives, and what an implementation owes, is
//! [`RecordsService`]'s documentation; [`corlith_plugin::records::MemoryRecords`] is the
//! reference behaviour (`tests/plugin_records.rs` holds this store to it).
//!
//! * **One namespace per plugin.** The plugin's id is part of every key of every table and of
//!   every statement here; it comes from the host, never from the call.
//! * **A plugin's writes run one after another.** Each takes the plugin's row of
//!   `plugin_record_stores` first and holds it to the end of its transaction. Comparing a
//!   version, looking for another record with a unique value, counting the quota and reading
//!   what an increment adds to are therefore one step with the write, on every database and
//!   from any number of servers.
//! * **Declared fields have index rows** (`plugin_record_index`) holding the value as text in
//!   the order of the values ([`sort_key`]), so filters, sorting, groups and extremes are the
//!   same comparison of bytes on every database. They are made with the declaration stored in
//!   `plugin_record_collections`; when a version of the plugin declares other fields, the rows
//!   of those are made anew before its next query or write ([`declare`]).
//! * **Searchable fields have a row for each word** (`plugin_record_words`), made and made anew
//!   with the index rows, so a search compares the start of words as it does indexed text.
//! * **Expiry and people.** Records not written for `retain_days` are deleted by an hourly job
//!   ([`prune`]). [`crate::plugin_personal`] finds what collections with a
//!   `personal` field keep about an address.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::TimeDelta;
use corlith_core::{Error, Identifier, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Func, Order, Query as Sql};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Timestamp, Tx, in_chunks, insert_ignore, upsert};
use corlith_plugin::records::{
    ABSENT, Aggregate, Change, Changed, Collection, Groups, Increment, IndexType, IndexValue, Page,
    Query, Stored, words_of,
};
use corlith_plugin::services::ServiceError;
use corlith_plugin::{RecordsService, ServiceResult};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::context::AppContext;
use crate::host::Site;
use crate::plugin_personal::Person;
use crate::plugin_records_read as read;
use crate::plugin_services::{
    Fault, RECORD_COLLECTIONS, RECORD_INDEX, RECORD_STORES, RECORD_WORDS, RECORDS, transact,
};

/// How long a write waits for SQLite's write lock (a call into a plugin is shorter anyway).
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// How long the database may work on a changed declaration.
const DECLARING: Duration = Duration::from_secs(60);
/// Records read or deleted per statement by the passes over many.
const BATCH: u64 = 200;

/// The service behind `records-*`.
pub(crate) fn service(site: Site) -> Arc<dyn RecordsService> {
    Arc::new(Records { site })
}

/// The records service of a running application (tests).
#[cfg(any(test, feature = "testing"))]
pub fn service_of(ctx: &AppContext) -> Arc<dyn RecordsService> {
    service(Site::of(ctx))
}

/// The page cache tag of what `plugin` shows: a write of its records evicts it.
pub fn plugin_tag(plugin: &Identifier) -> Result<corlith_cache::Tag> {
    crate::plugin_public::pieces::tag(plugin)
}

struct Records {
    site: Site,
}

/// The value of an indexed field as text that sorts, byte by byte, as the values do.
pub(crate) fn sort_key(value: &IndexValue) -> String {
    const SIGN: u64 = 1 << 63;
    match value {
        IndexValue::Text(text) => text.clone(),
        IndexValue::Boolean(flag) => u8::from(*flag).to_string(),
        IndexValue::Integer(whole) => format!("{:016x}", whole.cast_unsigned() ^ SIGN),
        IndexValue::Number(number) => {
            // -0 equals 0.
            let bits = if *number == 0.0 { 0 } else { number.to_bits() };
            let ordered = if bits & SIGN == 0 { bits ^ SIGN } else { !bits };
            format!("{ordered:016x}")
        }
    }
}

/// The JSON value [`sort_key`] was made of.
pub(crate) fn from_sort_key(kind: IndexType, key: &str) -> Value {
    const SIGN: u64 = 1 << 63;
    let bits = || u64::from_str_radix(key, 16).unwrap_or(SIGN);
    match kind {
        IndexType::Text | IndexType::Time => Value::from(key),
        IndexType::Boolean => Value::from(key == "1"),
        IndexType::Integer => Value::from((bits() ^ SIGN).cast_signed()),
        IndexType::Number => {
            let ordered = bits();
            let bits = if ordered & SIGN == 0 {
                !ordered
            } else {
                ordered ^ SIGN
            };
            number(f64::from_bits(bits))
        }
    }
}

/// `value` as JSON, without a fraction it does not have.
pub(crate) fn number(value: f64) -> Value {
    const EXACT: f64 = 9_007_199_254_740_992.0;
    if value.fract() == 0.0 && value.abs() < EXACT {
        Value::from(value as i64)
    } else {
        Value::from(value)
    }
}

/// Text with a NUL character is JSON, but no value of a text column on every database.
pub(crate) fn storable(text: &str) -> ServiceResult<()> {
    if text.contains('\0') {
        Err(ServiceError::invalid(
            "an indexed text may not contain a NUL character",
        ))
    } else {
        Ok(())
    }
}

/// `plugin`'s row, locked until `tx` ends.
struct Store {
    writes: i64,
    records: i64,
    bytes: i64,
}

impl Store {
    async fn lock(tx: &mut Tx, plugin: &Identifier) -> Result<Self> {
        tx.execute(
            &Sql::insert()
                .into_table(RECORD_STORES)
                .columns(["plugin", "writes", "records", "bytes"])
                .values([
                    plugin.as_str().into(),
                    0_i64.into(),
                    0_i64.into(),
                    0_i64.into(),
                ])
                .map_err(Error::internal)?
                .on_conflict(insert_ignore(&["plugin"]))
                .to_owned(),
        )
        .await?;
        let (writes, records, bytes) = tx
            .fetch_one(
                &Sql::select()
                    .columns(["writes", "records", "bytes"])
                    .from(RECORD_STORES)
                    .and_where(Expr::col("plugin").eq(plugin.as_str()))
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?;
        Ok(Self {
            writes,
            records,
            bytes,
        })
    }

    async fn save(&self, tx: &mut Tx, plugin: &Identifier) -> Result<()> {
        tx.execute(
            &Sql::update()
                .table(RECORD_STORES)
                .values([
                    ("writes", Expr::val(self.writes)),
                    ("records", Expr::val(Ord::max(self.records, 0))),
                    ("bytes", Expr::val(Ord::max(self.bytes, 0))),
                ])
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await
        .map(drop)
    }
}

/// Hold `plugin`'s row until `tx` ends: what else is counted per plugin (its messages, its files)
/// is counted one after another too.
pub(crate) async fn lock(tx: &mut Tx, plugin: &Identifier) -> Result<()> {
    Store::lock(tx, plugin).await.map(drop)
}

/// What is stored of one record beside its value.
struct Found {
    version: u64,
    bytes: i64,
    names_files: bool,
}

/// The names of one record: whose it is and where.
#[derive(Clone, Copy)]
struct Key<'a> {
    plugin: &'a Identifier,
    name: &'a str,
    id: &'a str,
}

/// What `file_references` calls the record `id` in `collection` of `plugin`.
pub(crate) fn holder(plugin: &str, collection: &str, id: &str) -> String {
    format!("plugin_record:{plugin}:{collection}:{id}")
}

impl Key<'_> {
    /// The record in `table` (the records, or the index).
    fn conditions(&self) -> [Expr; 3] {
        [
            Expr::col("plugin").eq(self.plugin.as_str()),
            Expr::col("collection").eq(self.name),
            Expr::col("id").eq(self.id),
        ]
    }

    /// What `file_references` calls it.
    fn holder(&self) -> String {
        holder(self.plugin.as_str(), self.name, self.id)
    }

    async fn find(&self, tx: &mut Tx) -> Result<Option<Found>> {
        let mut select = Sql::select();
        select
            .columns(["version", "bytes", "names_files"])
            .from(RECORDS);
        self.conditions().into_iter().for_each(|condition| {
            select.and_where(condition);
        });
        let row: Option<(i64, i64, bool)> = tx.fetch_optional(&select).await?;
        Ok(row.map(|(version, bytes, names_files)| Found {
            version: version.cast_unsigned(),
            bytes,
            names_files,
        }))
    }

    /// Delete it with its index rows and what it names, in `tx`.
    async fn remove(&self, ctx: &AppContext, tx: &mut Tx, names_files: bool) -> Result<()> {
        for table in [RECORD_WORDS, RECORD_INDEX, RECORDS] {
            let mut delete = Sql::delete();
            delete.from_table(table);
            self.conditions().into_iter().for_each(|condition| {
                delete.and_where(condition);
            });
            tx.execute(&delete).await?;
        }
        if names_files {
            ctx.media
                .files()
                .record_held_in(tx, &self.holder(), &[])
                .await?;
        }
        Ok(())
    }
}

fn check_version(found: Option<&Found>, expected: Option<u64>) -> ServiceResult<()> {
    match expected {
        None => Ok(()),
        Some(expected) if found.map_or(ABSENT, |found| found.version) == expected => Ok(()),
        Some(_) => Err(ServiceError::conflict("the record changed")),
    }
}

/// Add the index rows of `fields` for each `(id, value)`.
async fn index(
    tx: &mut Tx,
    plugin: &Identifier,
    name: &str,
    collection: &Collection,
    fields: &[&String],
    records: &[(&str, &Value)],
) -> Result<()> {
    let rows: Vec<_> = records
        .iter()
        .flat_map(|(id, record)| {
            fields.iter().filter_map(move |field| {
                let value = collection.value_of(record, field)?;
                let key = sort_key(&value);
                // Only a record written before the field was declared can hold one.
                storable(&key).ok()?;
                let (whole, fraction) = match value {
                    IndexValue::Integer(whole) => (Some(whole), None),
                    IndexValue::Number(number) => (None, Some(format!("{number:e}"))),
                    IndexValue::Text(_) | IndexValue::Boolean(_) => (None, None),
                };
                Some([
                    plugin.as_str().into(),
                    name.into(),
                    field.as_str().into(),
                    (*id).into(),
                    key.into(),
                    whole.into(),
                    fraction.into(),
                ])
            })
        })
        .collect();
    for chunk in in_chunks(&rows) {
        let mut insert = Sql::insert();
        insert.into_table(RECORD_INDEX).columns([
            "plugin",
            "collection",
            "field",
            "id",
            "sort_key",
            "whole",
            "fraction",
        ]);
        for row in chunk {
            insert.values(row.clone()).map_err(Error::internal)?;
        }
        tx.execute(&insert).await?;
    }
    Ok(())
}

/// Add the rows of the words in the searchable fields of each `(id, value)`.
async fn index_words(
    tx: &mut Tx,
    plugin: &Identifier,
    name: &str,
    collection: &Collection,
    records: &[(&str, &Value)],
) -> Result<()> {
    let rows: BTreeSet<(&str, String)> = records
        .iter()
        .flat_map(|(id, record)| {
            let fields = collection.searchable.iter();
            fields
                .filter_map(|field| match collection.value_of(record, field)? {
                    IndexValue::Text(text) => Some(text),
                    _ => None,
                })
                .flat_map(|text| words_of(&text).collect::<Vec<_>>())
                .map(|word| (*id, word))
        })
        .collect();
    let rows: Vec<_> = rows
        .into_iter()
        .map(|(id, word)| [plugin.as_str().into(), name.into(), word.into(), id.into()])
        .collect();
    for chunk in in_chunks(&rows) {
        let mut insert = Sql::insert();
        insert
            .into_table(RECORD_WORDS)
            .columns(["plugin", "collection", "word", "id"]);
        for row in chunk {
            insert.values(row.clone()).map_err(Error::internal)?;
        }
        tx.execute(&insert).await?;
    }
    Ok(())
}

/// The declaration the index rows of collection `name` were made with, if it was ever used.
async fn declared(db: &Db, plugin: &Identifier, name: &str) -> Result<Option<Collection>> {
    let row: Option<(Json<Value>,)> = db.fetch_optional(&declaration(plugin, name)).await?;
    Ok(row.map(|(stored,)| parse(stored.0)))
}

fn declaration(plugin: &Identifier, name: &str) -> corlith_db::sea_query::SelectStatement {
    Sql::select()
        .column("declaration")
        .from(RECORD_COLLECTIONS)
        .and_where(Expr::col("plugin").eq(plugin.as_str()))
        .and_where(Expr::col("collection").eq(name))
        .to_owned()
}

/// One this version cannot read declares nothing: every field is indexed anew.
fn parse(stored: Value) -> Collection {
    serde_json::from_value(stored).unwrap_or_default()
}

/// Bring the index of collection `name` in line with `collection`, in `tx`, which holds the
/// plugin's row: rows of fields no longer declared, or declared with another type, go; those of
/// new ones are made from the records.
async fn declare(
    tx: &mut Tx,
    plugin: &Identifier,
    name: &str,
    collection: &Collection,
) -> Result<()> {
    let row: Option<(Json<Value>,)> = tx.fetch_optional(&declaration(plugin, name)).await?;
    let stored = row.map(|(stored,)| parse(stored.0));
    if stored.as_ref() == Some(collection) {
        return Ok(());
    }
    let stored = stored.unwrap_or_default();
    let other_words = stored.searchable != collection.searchable;
    let before = stored.indexes;
    let gone: Vec<&str> = before
        .iter()
        .filter(|(field, kind)| collection.indexes.get(*field) != Some(kind))
        .map(|(field, _)| field.as_str())
        .collect();
    let new: Vec<&String> = collection
        .indexes
        .iter()
        .filter(|(field, kind)| before.get(*field) != Some(kind))
        .map(|(field, _)| field)
        .collect();
    if !gone.is_empty() {
        tx.execute(
            &Sql::delete()
                .from_table(RECORD_INDEX)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("collection").eq(name))
                .and_where(Expr::col("field").is_in(gone))
                .to_owned(),
        )
        .await?;
    }
    if other_words {
        tx.execute(
            &Sql::delete()
                .from_table(RECORD_WORDS)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("collection").eq(name))
                .to_owned(),
        )
        .await?;
    }
    let find_words = other_words && !collection.searchable.is_empty();
    if !new.is_empty() || find_words {
        let mut after = String::new();
        loop {
            let batch: Vec<(String, String)> = tx
                .fetch_all(
                    &Sql::select()
                        .columns(["id", "value"])
                        .from(RECORDS)
                        .and_where(Expr::col("plugin").eq(plugin.as_str()))
                        .and_where(Expr::col("collection").eq(name))
                        .and_where(Expr::col("id").gt(after.as_str()))
                        .order_by("id", Order::Asc)
                        .limit(BATCH)
                        .to_owned(),
                )
                .await?;
            let Some((last, _)) = batch.last() else { break };
            after.clone_from(last);
            let records = batch
                .iter()
                .map(|(id, value)| Ok((id.as_str(), decode(value)?)))
                .collect::<Result<Vec<_>>>()?;
            let records: Vec<(&str, &Value)> =
                records.iter().map(|(id, value)| (*id, value)).collect();
            index(tx, plugin, name, collection, &new, &records).await?;
            if find_words {
                index_words(tx, plugin, name, collection, &records).await?;
            }
        }
    }
    let stored = serde_json::to_value(collection).map_err(Error::internal)?;
    tx.execute(
        &Sql::insert()
            .into_table(RECORD_COLLECTIONS)
            .columns(["plugin", "collection", "declaration"])
            .values([plugin.as_str().into(), name.into(), stored.into()])
            .map_err(Error::internal)?
            .on_conflict(upsert(&["plugin", "collection"], &["declaration"]))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// [`declare`] before a query, if anything was ever stored with another declaration. Done on a
/// task of its own: a call that runs out of time does not undo it, so the next finds it done. It has
/// a limit of its own, since the call's turn at the database is held meanwhile (forty-ninth
/// review AP12).
pub(crate) async fn ensure_declared(
    db: &Db,
    plugin: &Identifier,
    name: &str,
    collection: &Collection,
) -> Result<()> {
    match declared(db, plugin, name).await? {
        Some(stored) if stored != *collection => {}
        _ => return Ok(()),
    }
    let (db, plugin) = (db.clone(), plugin.clone());
    let (name, collection) = (name.to_owned(), collection.clone());
    tokio::spawn(async move {
        let declaring = db.retry_transient(|| async {
            let mut tx = db.begin_locked_within(LOCK_WAIT).await?;
            Store::lock(&mut tx, &plugin).await?;
            declare(&mut tx, &plugin, &name, &collection).await?;
            tx.commit().await
        });
        corlith_core::deadline::within(Instant::now() + DECLARING, declaring).await
    })
    .await
    .map_err(Error::internal)?
}

pub(crate) fn decode(value: &str) -> Result<Value> {
    serde_json::from_str(value).map_err(Error::internal)
}

fn signed(size: usize) -> i64 {
    i64::try_from(size).unwrap_or(i64::MAX)
}

impl Records {
    /// Write `value` under `key` in `tx`, which holds the plugin's row (`store`, counted on but
    /// not saved): returns its version.
    async fn store(
        ctx: &AppContext,
        tx: &mut Tx,
        store: &mut Store,
        key: Key<'_>,
        collection: &Collection,
        found: Option<&Found>,
        value: &Value,
    ) -> std::result::Result<u64, Fault> {
        collection.check_record(value)?;
        for field in collection.indexes.keys() {
            if let Some(IndexValue::Text(text)) = collection.value_of(value, field) {
                storable(&text)?;
            }
        }
        for field in &collection.unique {
            let Some(wanted) = collection.value_of(value, field) else {
                continue;
            };
            let other: Option<(String,)> = tx
                .fetch_optional(
                    &Sql::select()
                        .column("id")
                        .from(RECORD_INDEX)
                        .and_where(Expr::col("plugin").eq(key.plugin.as_str()))
                        .and_where(Expr::col("collection").eq(key.name))
                        .and_where(Expr::col("field").eq(field.as_str()))
                        .and_where(Expr::col("sort_key").eq(sort_key(&wanted)))
                        .and_where(Expr::col("id").ne(key.id))
                        .limit(1)
                        .to_owned(),
                )
                .await?;
            if other.is_some() {
                return Err(
                    ServiceError::conflict(format!("another record has this `{field}`")).into(),
                );
            }
        }
        let text = value.to_string();
        let bytes = signed(text.len() + key.id.len());
        let grown = bytes - found.map_or(0, |found| found.bytes);
        let quotas = &ctx.settings.plugins.quotas;
        let over = |held: i64, limit: u64| u64::try_from(held).unwrap_or(0) > limit;
        if found.is_none() {
            store.records += 1;
            if over(store.records, quotas.max_records) {
                return Err(ServiceError::limit("the plugin's record quota is used up").into());
            }
        }
        store.bytes += grown;
        if grown > 0 && over(store.bytes, quotas.max_record_bytes) {
            return Err(ServiceError::limit("the plugin's storage quota is used up").into());
        }
        store.writes += 1;
        let named = ctx.media.namer().named(value);
        let names_files = !named.is_empty();
        tx.execute(
            &Sql::insert()
                .into_table(RECORDS)
                .columns([
                    "plugin",
                    "collection",
                    "id",
                    "version",
                    "value",
                    "bytes",
                    "names_files",
                    "written_at",
                ])
                .values([
                    key.plugin.as_str().into(),
                    key.name.into(),
                    key.id.into(),
                    store.writes.into(),
                    text.into(),
                    bytes.into(),
                    names_files.into(),
                    Timestamp::saturating(ctx.clock.now()).into(),
                ])
                .map_err(Error::internal)?
                .on_conflict(upsert(
                    &["plugin", "collection", "id"],
                    &["version", "value", "bytes", "names_files", "written_at"],
                ))
                .to_owned(),
        )
        .await?;
        if found.is_some() {
            for table in [RECORD_WORDS, RECORD_INDEX] {
                let mut delete = Sql::delete();
                delete.from_table(table);
                key.conditions().into_iter().for_each(|condition| {
                    delete.and_where(condition);
                });
                tx.execute(&delete).await?;
            }
        }
        let record = [(key.id, value)];
        let fields: Vec<&String> = collection.indexes.keys().collect();
        index(tx, key.plugin, key.name, collection, &fields, &record).await?;
        index_words(tx, key.plugin, key.name, collection, &record).await?;
        if names_files || found.is_some_and(|found| found.names_files) {
            ctx.media
                .files()
                .record_held_in(tx, &key.holder(), &named)
                .await?;
        }
        Ok(store.writes.cast_unsigned())
    }

    async fn put_in(
        ctx: &AppContext,
        tx: &mut Tx,
        store: &mut Store,
        key: Key<'_>,
        collection: &Collection,
        value: &Value,
        expected: Option<u64>,
    ) -> std::result::Result<u64, Fault> {
        let found = key.find(tx).await?;
        check_version(found.as_ref(), expected)?;
        Self::store(ctx, tx, store, key, collection, found.as_ref(), value).await
    }

    /// Whether it existed.
    async fn delete_in(
        ctx: &AppContext,
        tx: &mut Tx,
        store: &mut Store,
        key: Key<'_>,
        expected: Option<u64>,
    ) -> std::result::Result<bool, Fault> {
        let found = key.find(tx).await?;
        check_version(found.as_ref(), expected)?;
        let Some(found) = found else {
            return Ok(false);
        };
        key.remove(ctx, tx, found.names_files).await?;
        store.records -= 1;
        store.bytes -= found.bytes;
        Ok(true)
    }

    /// The new value.
    async fn increment_in(
        ctx: &AppContext,
        tx: &mut Tx,
        store: &mut Store,
        key: Key<'_>,
        collection: &Collection,
        increment: &Increment,
    ) -> std::result::Result<i64, Fault> {
        let found = key
            .find(tx)
            .await?
            .ok_or_else(|| ServiceError::not_found("no such record"))?;
        let mut select = Sql::select();
        select.column("value").from(RECORDS);
        for condition in key.conditions() {
            select.and_where(condition);
        }
        let (value,): (String,) = tx.fetch_one(&select).await?;
        let mut value = decode(&value)?;
        let current = value
            .get(&increment.field)
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let next = increment.apply(current)?;
        if let Value::Object(object) = &mut value {
            object.insert(increment.field.clone(), Value::from(next));
        }
        Self::store(ctx, tx, store, key, collection, Some(&found), &value).await?;
        Ok(next)
    }
}

/// Evict what is cached of `plugin`'s pages. A failure leaves the invalidation pending in the
/// cache, which answers nothing until it lands.
async fn evict(ctx: &AppContext, plugin: &Identifier) {
    crate::plugin_public::pieces::changed(&ctx.cache, plugin).await;
}

#[async_trait]
impl RecordsService for Records {
    async fn put(
        &self,
        plugin: &Identifier,
        name: &str,
        collection: &Collection,
        id: &str,
        value: Value,
        expected: Option<u64>,
    ) -> ServiceResult<u64> {
        let ctx = self.site.context()?;
        let key = Key { plugin, name, id };
        let version = transact(&ctx.db, || async {
            let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
            let mut store = Store::lock(&mut tx, plugin).await?;
            declare(&mut tx, plugin, name, collection).await?;
            let version =
                Self::put_in(&ctx, &mut tx, &mut store, key, collection, &value, expected).await?;
            store.save(&mut tx, plugin).await?;
            tx.commit().await?;
            Ok(version)
        })
        .await?;
        evict(&ctx, plugin).await;
        Ok(version)
    }

    async fn get(
        &self,
        plugin: &Identifier,
        name: &str,
        id: &str,
    ) -> ServiceResult<Option<Stored>> {
        let ctx = self.site.context()?;
        let mut select = Sql::select();
        select.columns(["version", "value"]).from(RECORDS);
        for condition in (Key { plugin, name, id }).conditions() {
            select.and_where(condition);
        }
        let row: Option<(i64, String)> = ctx.db.fetch_optional(&select).await?;
        row.map(|(version, value)| {
            Ok(Stored {
                id: id.to_owned(),
                version: version.cast_unsigned(),
                value: decode(&value)?,
            })
        })
        .transpose()
    }

    async fn delete(
        &self,
        plugin: &Identifier,
        name: &str,
        id: &str,
        expected: Option<u64>,
    ) -> ServiceResult<bool> {
        let ctx = self.site.context()?;
        let key = Key { plugin, name, id };
        let existed = transact(&ctx.db, || async {
            let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
            let mut store = Store::lock(&mut tx, plugin).await?;
            if !Self::delete_in(&ctx, &mut tx, &mut store, key, expected).await? {
                return Ok(false);
            }
            store.save(&mut tx, plugin).await?;
            tx.commit().await?;
            Ok(true)
        })
        .await?;
        if existed {
            evict(&ctx, plugin).await;
        }
        Ok(existed)
    }

    async fn query(
        &self,
        plugin: &Identifier,
        name: &str,
        collection: &Collection,
        query: Query,
    ) -> ServiceResult<Page> {
        let ctx = self.site.context()?;
        ensure_declared(&ctx.db, plugin, name, collection).await?;
        read::query(&ctx.db, plugin, name, collection, &query).await
    }

    async fn aggregate(
        &self,
        plugin: &Identifier,
        name: &str,
        collection: &Collection,
        aggregate: Aggregate,
    ) -> ServiceResult<Groups> {
        let ctx = self.site.context()?;
        ensure_declared(&ctx.db, plugin, name, collection).await?;
        read::aggregate(&ctx.db, plugin, name, collection, &aggregate).await
    }

    async fn increment(
        &self,
        plugin: &Identifier,
        name: &str,
        collection: &Collection,
        id: &str,
        increment: Increment,
    ) -> ServiceResult<i64> {
        let ctx = self.site.context()?;
        let key = Key { plugin, name, id };
        let next = transact(&ctx.db, || async {
            let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
            let mut store = Store::lock(&mut tx, plugin).await?;
            declare(&mut tx, plugin, name, collection).await?;
            let next =
                Self::increment_in(&ctx, &mut tx, &mut store, key, collection, &increment).await?;
            store.save(&mut tx, plugin).await?;
            tx.commit().await?;
            Ok(next)
        })
        .await?;
        evict(&ctx, plugin).await;
        Ok(next)
    }

    async fn batch(
        &self,
        plugin: &Identifier,
        declared: &BTreeMap<String, Collection>,
        changes: Vec<Change>,
    ) -> ServiceResult<Vec<Changed>> {
        let ctx = self.site.context()?;
        let (site, changes) = (&ctx, &changes);
        let done = transact(&ctx.db, || async move {
            let ctx = site;
            let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
            let mut store = Store::lock(&mut tx, plugin).await?;
            let named: BTreeSet<&str> = changes.iter().map(Change::collection).collect();
            for (name, collection) in declared {
                if named.contains(name.as_str()) {
                    declare(&mut tx, plugin, name, collection).await?;
                }
            }
            let mut done = Vec::with_capacity(changes.len());
            for change in changes {
                let name = change.collection();
                let collection = declared
                    .get(name)
                    .ok_or_else(|| ServiceError::invalid("no such collection"))?;
                let (tx, store) = (&mut tx, &mut store);
                done.push(match change {
                    Change::Put {
                        id,
                        value,
                        expected,
                        ..
                    } => {
                        let key = Key { plugin, name, id };
                        let version =
                            Self::put_in(ctx, tx, store, key, collection, value, *expected).await?;
                        Changed::Put { version }
                    }
                    Change::Delete { id, expected, .. } => {
                        let key = Key { plugin, name, id };
                        let existed = Self::delete_in(ctx, tx, store, key, *expected).await?;
                        Changed::Delete { existed }
                    }
                    Change::Increment { id, change, .. } => {
                        let key = Key { plugin, name, id };
                        let value =
                            Self::increment_in(ctx, tx, store, key, collection, change).await?;
                        Changed::Increment { value }
                    }
                });
            }
            store.save(&mut tx, plugin).await?;
            tx.commit().await?;
            Ok(done)
        })
        .await?;
        evict(&ctx, plugin).await;
        Ok(done)
    }

    async fn search(
        &self,
        plugin: &Identifier,
        name: &str,
        collection: &Collection,
        query: Query,
    ) -> ServiceResult<Page> {
        self.query(plugin, name, collection, query).await
    }
}

/// Every collection anything was stored in, with the declaration it was stored with.
async fn collections(db: &Db) -> Result<Vec<(Identifier, String, Collection)>> {
    let rows: Vec<(String, String, Json<Value>)> = db
        .fetch_all(
            &Sql::select()
                .columns(["plugin", "collection", "declaration"])
                .from(RECORD_COLLECTIONS)
                .order_by("plugin", Order::Asc)
                .order_by("collection", Order::Asc)
                .to_owned(),
        )
        .await?;
    rows.into_iter()
        .map(|(plugin, name, stored)| Ok((Identifier::new(plugin)?, name, parse(stored.0))))
        .collect()
}

/// Delete the records of `ids` that still match `still`, in one transaction holding the
/// plugin's row. How many went.
async fn delete_batch(
    ctx: &AppContext,
    plugin: &Identifier,
    name: &str,
    ids: &[String],
    still: impl Fn(&mut corlith_db::sea_query::SelectStatement),
) -> Result<u64> {
    ctx.db
        .retry_transient(|| async {
            let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
            let mut store = Store::lock(&mut tx, plugin).await?;
            let mut select = Sql::select();
            select
                .columns(["id", "bytes", "names_files"])
                .from(RECORDS)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("collection").eq(name))
                .and_where(Expr::col("id").is_in(ids));
            still(&mut select);
            let rows: Vec<(String, i64, bool)> = tx.fetch_all(&select).await?;
            for (id, bytes, names_files) in &rows {
                Key { plugin, name, id }
                    .remove(ctx, &mut tx, *names_files)
                    .await?;
                store.records -= 1;
                store.bytes -= bytes;
            }
            store.save(&mut tx, plugin).await?;
            tx.commit().await?;
            Ok(u64::try_from(rows.len()).unwrap_or(u64::MAX))
        })
        .await
}

/// Delete every record not written for its collection's `retain_days`, by the declaration of
/// the version that runs, or the last one that did. How many went.
pub async fn prune(ctx: &AppContext) -> Result<u64> {
    let installed = ctx.plugins.list().await?;
    let mut deleted = 0;
    for (plugin, name, stored) in collections(&ctx.db).await? {
        let running = installed
            .iter()
            .find(|installed| installed.id == plugin && installed.active)
            .and_then(|installed| installed.manifest.records.get(&name));
        let Some(days) = running.unwrap_or(&stored).retain_days else {
            continue;
        };
        let before = ctx
            .clock
            .now()
            .checked_sub_signed(TimeDelta::days(i64::from(days)))
            .map(Timestamp::saturating)
            .ok_or_else(|| Error::internal("a retention before all time"))?;
        let expired = || Expr::col("written_at").lt(before);
        let mut gone = 0;
        loop {
            let ids: Vec<(String,)> = ctx
                .db
                .fetch_all(
                    &Sql::select()
                        .column("id")
                        .from(RECORDS)
                        .and_where(Expr::col("plugin").eq(plugin.as_str()))
                        .and_where(Expr::col("collection").eq(name.as_str()))
                        .and_where(expired())
                        .limit(BATCH)
                        .to_owned(),
                )
                .await?;
            if ids.is_empty() {
                break;
            }
            let ids: Vec<String> = ids.into_iter().map(|(id,)| id).collect();
            gone += delete_batch(ctx, &plugin, &name, &ids, |select| {
                select.and_where(expired());
            })
            .await?;
        }
        if gone > 0 {
            tracing::info!(%plugin, collection = %name, records = gone, "deleted expired plugin records");
            evict(ctx, &plugin).await;
        }
        deleted += gone;
    }
    Ok(deleted)
}

/// One record about a person.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PersonalRecord {
    pub plugin: Identifier,
    pub collection: String,
    pub id: String,
    pub value: Value,
}

impl PersonalRecord {
    /// What `file_references` calls it.
    pub(crate) fn holder(&self) -> String {
        let (plugin, name, id) = (&self.plugin, self.collection.as_str(), self.id.as_str());
        Key { plugin, name, id }.holder()
    }
}

/// The ids in the index of `field` whose value, in any case of its letters, is one of `values`.
fn indexed(
    plugin: &Identifier,
    name: &str,
    field: &str,
    values: &[String],
) -> corlith_db::sea_query::SelectStatement {
    let mut select = Sql::select();
    select
        .column("id")
        .from(RECORD_INDEX)
        .and_where(Expr::col("plugin").eq(plugin.as_str()))
        .and_where(Expr::col("collection").eq(name))
        .and_where(Expr::col("field").eq(field))
        .and_where(Expr::expr(Func::lower(Expr::col("sort_key"))).is_in(values.iter().cloned()));
    select
}

/// Which records of collection `name` are about `person`, by what `collection` declares: those
/// with their address, and those with an id of theirs that name no address (another address
/// makes it another person's). `None` if it declares neither.
fn about(
    plugin: &Identifier,
    name: &str,
    collection: &Collection,
    person: &Person,
) -> Option<Expr> {
    let address = &person.spellings;
    let by_address = collection
        .personal
        .as_ref()
        .map(|field| Expr::col("id").in_subquery(indexed(plugin, name, field, address)));
    let by_id = collection.personal_id.as_ref().map(|field| {
        let named = Expr::col("id").in_subquery(indexed(plugin, name, field, &person.names()));
        let Some(address) = &collection.personal else {
            return named;
        };
        let addressed = Sql::select()
            .column("id")
            .from(RECORD_INDEX)
            .and_where(Expr::col("plugin").eq(plugin.as_str()))
            .and_where(Expr::col("collection").eq(name))
            .and_where(Expr::col("field").eq(address.as_str()))
            .and_where(Expr::col("sort_key").ne(""))
            .to_owned();
        named.and(Expr::col("id").not_in_subquery(addressed))
    });
    match (by_address, by_id) {
        (Some(address), Some(id)) => Some(address.or(id)),
        (one, other) => one.or(other),
    }
}

/// The account and guest ids that records with one of the spellings of an `address` name, where a
/// collection declares both fields.
pub(crate) async fn ids_beside(ctx: &AppContext, address: &[String]) -> Result<BTreeSet<Uuid>> {
    let mut found = BTreeSet::new();
    for (plugin, name, collection) in collections(&ctx.db).await? {
        let (Some(field), Some(id)) = (&collection.personal, &collection.personal_id) else {
            continue;
        };
        let rows: Vec<(String,)> = ctx
            .db
            .fetch_all(
                &Sql::select()
                    .distinct()
                    .column("sort_key")
                    .from(RECORD_INDEX)
                    .and_where(Expr::col("plugin").eq(plugin.as_str()))
                    .and_where(Expr::col("collection").eq(name.as_str()))
                    .and_where(Expr::col("field").eq(id.as_str()))
                    .and_where(Expr::col("id").in_subquery(indexed(&plugin, &name, field, address)))
                    .to_owned(),
            )
            .await?;
        found.extend(rows.iter().filter_map(|(value,)| {
            let id = value.rsplit(':').next().unwrap_or_default();
            Uuid::parse_str(id).ok()
        }));
    }
    Ok(found)
}

/// The collections with records that still say something of `person`, in their id or anywhere in
/// their value: what no declaration covers.
pub(crate) async fn naming(
    ctx: &AppContext,
    person: &Person,
) -> Result<BTreeSet<(Identifier, String)>> {
    let rows: Vec<(String, String, String, String)> = ctx
        .db
        .fetch_all(
            &Sql::select()
                .columns(["plugin", "collection", "id", "value"])
                .from(RECORDS)
                .and_where(person.like("value").or(person.like("id")))
                .to_owned(),
        )
        .await?;
    rows.into_iter()
        .filter(|(_, _, id, value)| person.is_named_in(id) || person.is_named_in(value))
        .map(|(plugin, name, ..)| Ok((Identifier::new(plugin)?, name)))
        .collect()
}

/// Every record about `person`, whether or not the plugin runs.
pub(crate) async fn find_personal(
    ctx: &AppContext,
    person: &Person,
) -> Result<Vec<PersonalRecord>> {
    let mut found = Vec::new();
    for (plugin, name, collection) in collections(&ctx.db).await? {
        let Some(about) = about(&plugin, &name, &collection, person) else {
            continue;
        };
        let rows: Vec<(String, String)> = ctx
            .db
            .fetch_all(
                &Sql::select()
                    .columns(["id", "value"])
                    .from(RECORDS)
                    .and_where(Expr::col("plugin").eq(plugin.as_str()))
                    .and_where(Expr::col("collection").eq(name.as_str()))
                    .and_where(about)
                    .order_by("id", Order::Asc)
                    .to_owned(),
            )
            .await?;
        for (id, value) in rows {
            found.push(PersonalRecord {
                plugin: plugin.clone(),
                collection: name.clone(),
                id,
                value: decode(&value)?,
            });
        }
    }
    Ok(found)
}

/// Delete everything [`find_personal`] would list. How many records went.
pub(crate) async fn erase_personal(ctx: &AppContext, person: &Person) -> Result<u64> {
    let found = find_personal(ctx, person).await?;
    let mut deleted = 0;
    for (plugin, name, collection) in collections(&ctx.db).await? {
        let Some(about) = about(&plugin, &name, &collection, person) else {
            continue;
        };
        let ids: Vec<String> = found
            .iter()
            .filter(|record| record.plugin == plugin && record.collection == name)
            .map(|record| record.id.clone())
            .collect();
        let batch = usize::try_from(BATCH).unwrap_or(1);
        let mut gone = 0;
        for ids in ids.chunks(batch) {
            // One that is about someone else by now stays.
            gone += delete_batch(ctx, &plugin, &name, ids, |select| {
                select.and_where(about.clone());
            })
            .await?;
        }
        if gone > 0 {
            evict(ctx, &plugin).await;
        }
        deleted += gone;
    }
    Ok(deleted)
}

/// Delete everything `plugin` stored, in the transaction `db` stands for. How many records.
pub(crate) async fn forget(ctx: &AppContext, db: &Db, plugin: &Identifier) -> Result<u64> {
    let mut tx = db.begin_write().await?;
    Store::lock(&mut tx, plugin).await?;
    let holders: Vec<(String, String)> = tx
        .fetch_all(
            &Sql::select()
                .columns(["collection", "id"])
                .from(RECORDS)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("names_files").eq(true))
                .to_owned(),
        )
        .await?;
    for (name, id) in &holders {
        let holder = Key { plugin, name, id }.holder();
        ctx.media
            .files()
            .record_held_in(&mut tx, &holder, &[])
            .await?;
    }
    let mut records = 0;
    for table in [
        RECORD_WORDS,
        RECORD_INDEX,
        RECORDS,
        RECORD_COLLECTIONS,
        RECORD_STORES,
    ] {
        let deleted = tx
            .execute(
                &Sql::delete()
                    .from_table(table)
                    .and_where(Expr::col("plugin").eq(plugin.as_str()))
                    .to_owned(),
            )
            .await?;
        if table == RECORDS {
            records = deleted;
        }
    }
    tx.commit().await?;
    Ok(records)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn sort_keys_sort_as_their_values_and_read_back() {
        let integers = [i64::MIN, -300, -1, 0, 1, 9, 10, i64::MAX];
        let numbers = [
            f64::MIN,
            -1.5,
            -1.0,
            -f64::MIN_POSITIVE,
            0.0,
            f64::MIN_POSITIVE,
            0.1,
            1.0,
            10.0,
            1e300,
        ];
        let keys: Vec<String> = integers
            .iter()
            .map(|value| sort_key(&IndexValue::Integer(*value)))
            .collect();
        assert!(keys.is_sorted_by(|a, b| a < b), "{keys:?}");
        for (key, value) in keys.iter().zip(integers) {
            assert_eq!(from_sort_key(IndexType::Integer, key), json!(value));
        }
        let keys: Vec<String> = numbers
            .iter()
            .map(|value| sort_key(&IndexValue::Number(*value)))
            .collect();
        assert!(keys.is_sorted_by(|a, b| a < b), "{keys:?}");
        for (key, value) in keys.iter().zip(numbers) {
            let read = from_sort_key(IndexType::Number, key).as_f64();
            assert_eq!(read, Some(value));
        }
        assert_eq!(
            sort_key(&IndexValue::Number(-0.0)),
            sort_key(&IndexValue::Number(0.0))
        );
        for flag in [true, false] {
            let key = sort_key(&IndexValue::Boolean(flag));
            assert_eq!(from_sort_key(IndexType::Boolean, &key), json!(flag));
        }
        assert_eq!(number(3.0), json!(3));
        assert_eq!(number(0.5), json!(0.5));
        assert!(storable("a\0b").is_err() && storable("ab").is_ok());
    }
}
