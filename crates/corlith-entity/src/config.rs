//! Named JSON configuration documents, exportable to and importable from YAML.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use corlith_core::{Error, HookBus, Identifier, Result, ValidationErrors};
use corlith_db::sea_query::{
    DeleteStatement, Expr, ExprTrait, InsertStatement, Order, Query, SelectStatement,
};
use corlith_db::sqlx::types::Json;
use corlith_db::{Backend, Db, Timestamp, Tx, frag_with, json, upsert};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// `SELECT data FROM config WHERE name = ?`.
pub(crate) fn select_one(name: &str) -> SelectStatement {
    Query::select()
        .column("data")
        .from("config")
        .and_where(Expr::col("name").eq(name))
        .to_owned()
}

fn upsert_statement(name: &str, data: &Value) -> Result<InsertStatement> {
    Ok(insert_statement(name, data)?
        .on_conflict(upsert(&["name"], &["data", "updated_at"]))
        .to_owned())
}

/// A plain `INSERT` of a new document (a unique violation if the name is taken).
pub(crate) fn insert_statement(name: &str, data: &Value) -> Result<InsertStatement> {
    Query::insert()
        .into_table("config")
        .columns(["name", "data", "updated_at"])
        .values([name.into(), data.clone().into(), Timestamp::now().into()])
        .map(|insert| insert.to_owned())
        .map_err(Error::internal)
}

fn delete_statement(name: &str) -> DeleteStatement {
    Query::delete()
        .from_table("config")
        .and_where(Expr::col("name").eq(name))
        .to_owned()
}

/// `substr(column, 1, <length of prefix>) = prefix`: a literal prefix match (no LIKE, so no
/// wildcards), on binary-collated text.
pub(crate) fn starts_with(backend: Backend, column: &'static str, prefix: &str) -> Result<Expr> {
    let length = i32::try_from(prefix.chars().count()).unwrap_or(i32::MAX);
    frag_with(
        backend.dialect(),
        "(substr(?, 1, ?) = ?)",
        [Expr::col(column), Expr::val(length), Expr::val(prefix)],
    )
}

fn list_statement(backend: Backend, prefix: &str) -> Result<SelectStatement> {
    let mut select = Query::select();
    select.columns(["name", "data"]).from("config");
    if !prefix.is_empty() {
        select.and_where(starts_with(backend, "name", prefix)?);
    }
    select.order_by_expr(
        json::for_backend(backend).text_order(Expr::col("name"))?,
        Order::Asc,
    );
    Ok(select)
}

/// Read one document, locking its row (`FOR UPDATE`) until the transaction ends. SQLite
/// has no row locks; its write transactions already hold the database write lock.
pub(crate) async fn read_for_update(tx: &mut Tx, name: &str) -> Result<Option<Value>> {
    let statement = select_one(name).lock_exclusive().to_owned();
    Ok(tx
        .fetch_optional::<(Json<Value>,)>(&statement)
        .await?
        .map(|(data,)| data.0))
}

/// Insert or replace one document. The caller has validated `name`.
pub(crate) async fn write(tx: &mut Tx, name: &str, data: &Value) -> Result<()> {
    tx.execute(&upsert_statement(name, data)?).await.map(drop)
}

/// Remove one document only, its overlays left for the caller: a move to another name, whose
/// overlays the subtype rename carries ([`ConfigStore::rename_subtype`]).
pub(crate) async fn remove_moved(tx: &mut Tx, name: &str) -> Result<bool> {
    Ok(tx.execute(&delete_statement(name)).await? > 0)
}

/// Remove one document and, in the same transaction, its configuration-translation overlays in
/// every language: an overlay never outlives its original to attach to a successor of the same
/// name (seventeenth review H7).
/// Returns the documents removed (`name`, if it existed, and its overlays).
pub(crate) async fn remove(tx: &mut Tx, name: &str) -> Result<Vec<String>> {
    let mut removed = Vec::new();
    if tx.execute(&delete_statement(name)).await? > 0 {
        removed.push(name.to_owned());
    }
    let overlays: Vec<(String,)> = tx
        .fetch_all(&overlay_names_statement(tx.backend())?)
        .await?;
    for overlay in overlays_of(name, overlays) {
        tx.execute(&delete_statement(&overlay)).await?;
        removed.push(overlay);
    }
    Ok(removed)
}

/// `SELECT name FROM config` of every overlay document.
fn overlay_names_statement(backend: Backend) -> Result<SelectStatement> {
    Ok(Query::select()
        .column("name")
        .from("config")
        .and_where(starts_with(
            backend,
            "name",
            crate::config_translation::OVERLAY_PREFIX,
        )?)
        .to_owned())
}

/// Of overlay document names `found`, those translating document `name`.
fn overlays_of(name: &str, found: Vec<(String,)>) -> Vec<String> {
    found
        .into_iter()
        .map(|(overlay,)| overlay)
        .filter(|overlay| {
            crate::config_translation::overlay_target(overlay)
                .is_some_and(|(_, original)| original == name)
        })
        .collect()
}

/// What a secret document's value is replaced with when it leaves the server, and the
/// value that, sent back, keeps the stored secret ([`ConfigStore::mark_secret`]).
pub const REDACTED: &str = "[secret: kept as stored]";

/// File extension used by [`ConfigStore::export_to_dir`].
const EXTENSION: &str = "yml";

/// Check a config name: dot-separated [`Identifier`] segments, e.g. `subtype.content.article`.
///
/// Because every segment is an identifier, config names are also safe file names.
pub fn validate_config_name(name: &str) -> Result<()> {
    if name
        .split('.')
        .all(|segment| Identifier::new(segment).is_ok())
    {
        Ok(())
    } else {
        Err(Error::invalid(
            "name",
            format!("`{name}` is not a valid config name (dot-separated identifiers)"),
        ))
    }
}

/// What an import changed (or, for [`ConfigStore::diff_dir`], would change). Names sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ImportSummary {
    pub created: Vec<String>,
    pub updated: Vec<String>,
    pub deleted: Vec<String>,
    /// Things worth knowing that do not stop the import (set by the kernel, for example
    /// installed but disabled plugins bound to a subtype the import deletes).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Documents that do not come back with the one an undo puts back, by name, and why (set by
    /// the kernel).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub left: BTreeMap<String, String>,
}

impl ImportSummary {
    pub fn is_empty(&self) -> bool {
        self.created.is_empty() && self.updated.is_empty() && self.deleted.is_empty()
    }
}

/// The shape of a family of configuration documents, checked on import.
///
/// A schema governs every document whose name starts with its [`prefix`](Self::prefix).
/// [`SubtypeStore::new`](crate::SubtypeStore::new) registers the schema for `subtype.*`
/// documents, so imported subtypes go through exactly the checks the subtype store applies.
pub trait ConfigSchema: Send + Sync + Debug {
    /// Names this schema governs start with this, e.g. `subtype.`.
    fn prefix(&self) -> &str;

    /// Problems with `data` as the document `name`, keyed by path within the document.
    /// `current` is the stored document it would replace.
    fn validate(&self, name: &str, data: &Value, current: Option<&Value>) -> ValidationErrors;

    /// What renaming a subtype does to document `name` (`data` its value): its new name and
    /// value when it names the renamed subtype, `None` when it does not. Every schema answers
    /// (there is no default), so configuration that names a subtype by name — and decides
    /// something by it, such as which review stages a content type goes through — cannot be
    /// left behind by a rename ([`ConfigStore::rename_subtype`]; sixteenth review G1). The
    /// overlays translating a document move with it (the store's, not the schema's, concern).
    fn rename_subtype(
        &self,
        name: &str,
        data: &Value,
        rename: &SubtypeRename,
    ) -> Option<(String, Value)>;

    /// The translatable text members of `data` as the document `name`
    /// ([`crate::config_translation`]): human-readable text a site may show in another
    /// language through an overlay. Every schema answers (there is no default), so text a
    /// schema adds is never left untranslatable by omission; a document without
    /// human-readable text answers with none.
    fn translatable(&self, name: &str, data: &Value) -> Vec<crate::TranslatableText>;

    /// `data` as the administration's own form would store it as the document `name` — texts
    /// cleaned, addresses in one spelling, lists in order —, asked of a document an import brings
    /// ([`ConfigStore::normalised`]). `None`: as it is (nothing to change, or `data` is refused by
    /// [`validate`](Self::validate) anyway).
    fn normalised(&self, _name: &str, _data: &Value) -> Option<Value> {
        None
    }

    /// The most documents of this schema a site holds, where its forms bound them
    /// ([`ConfigStore::too_many`]).
    fn most(&self) -> Option<usize> {
        None
    }

    /// Whether the stored document `name` is never deleted (a type's one fixed subtype):
    /// [`ConfigStore::delete`] refuses it, and an import whose documents lack it keeps it
    /// (an export taken before the document existed imports cleanly; eighteenth review J6).
    fn kept(&self, _name: &str) -> bool {
        false
    }
}

/// A subtype being renamed: `entity_type`'s subtype `from` becomes `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtypeRename {
    pub entity_type: Identifier,
    pub from: Identifier,
    pub to: Identifier,
}

impl SubtypeRename {
    /// `names` with `from` replaced by `to`, if it held `from` (a JSON list of names).
    pub fn in_list(&self, names: &Value) -> Option<Value> {
        let list = names.as_array()?;
        if !list
            .iter()
            .any(|name| name.as_str() == Some(self.from.as_str()))
        {
            return None;
        }
        Some(Value::Array(
            list.iter()
                .map(|name| {
                    if name.as_str() == Some(self.from.as_str()) {
                        Value::String(self.to.to_string())
                    } else {
                        name.clone()
                    }
                })
                .collect(),
        ))
    }

    /// `data` with the list at `key` renamed ([`in_list`](Self::in_list)), if it changed.
    pub fn in_list_at(&self, data: &Value, key: &str) -> Option<Value> {
        let renamed = self.in_list(data.get(key)?)?;
        let mut data = data.clone();
        data[key] = renamed;
        Some(data)
    }

    /// `key` (`<entity type>.<subtype>` followed by nothing or a `.`) naming the renamed
    /// subtype, renamed; `None` when it names another.
    pub fn in_key(&self, key: &str) -> Option<String> {
        let old = format!("{}.{}", self.entity_type, self.from);
        let rest = key.strip_prefix(&old)?;
        (rest.is_empty() || rest.starts_with('.'))
            .then(|| format!("{}.{}{rest}", self.entity_type, self.to))
    }

    /// Whether document `name` names the subtype under its new name (`<entity_type>.<to>`
    /// among its dot-separated segments).
    pub fn names_new(&self, name: &str) -> bool {
        let segments: Vec<&str> = name.split('.').collect();
        segments
            .windows(2)
            .any(|pair| pair == [self.entity_type.as_str(), self.to.as_str()])
    }

    /// Document name `name` with the dotted segments `<entity type>.<subtype>` naming the
    /// renamed subtype (anywhere, as whole segments) renamed; `None` when it names it nowhere.
    pub fn in_name(&self, name: &str) -> Option<String> {
        let segments: Vec<&str> = name.split('.').collect();
        let mut renamed = segments.clone();
        let mut changed = false;
        for index in 1..segments.len() {
            if segments[index - 1] == self.entity_type.as_str()
                && segments[index] == self.from.as_str()
            {
                renamed[index] = self.to.as_str();
                changed = true;
            }
        }
        changed.then(|| renamed.join("."))
    }
}

/// State shared by every clone of one store.
#[derive(Debug, Default)]
struct Shared {
    schemas: RwLock<Vec<Arc<dyn ConfigSchema>>>,
    hooks: OnceLock<Arc<HookBus>>,
    /// Name prefixes of documents holding secrets (see [`ConfigStore::mark_secret`]).
    secrets: RwLock<Vec<String>>,
    /// Whole names of documents holding secrets ([`ConfigStore::mark_secret_document`]).
    secret_documents: RwLock<std::collections::BTreeSet<String>>,
    /// What each written document names, recorded with the write ([`ConfigStore::watch`]).
    watch: crate::watch::Watch,
    /// What a subtype change that strips a removed field's values from its entities runs for
    /// them in its transaction ([`ConfigStore::record_entity_writes`]).
    entity_writes: OnceLock<Arc<dyn crate::BeforeCommit>>,
}

/// Configuration documents keyed by dotted names (see [`validate_config_name`]).
#[derive(Debug, Clone)]
pub struct ConfigStore {
    db: Db,
    shared: Arc<Shared>,
}

impl ConfigStore {
    /// A store on `db`.
    pub fn new(db: impl Into<Db>) -> Self {
        let store = Self {
            db: db.into(),
            shared: Arc::default(),
        };
        // Overlays of configuration translation are configuration of every site.
        store.register_schema(Arc::new(crate::config_translation::OverlaySchema));
        store
    }

    /// This store (its schemas and hooks included) on another handle of the database,
    /// e.g. a [`corlith_db::Scope`]'s, so its reads and writes join that transaction.
    pub fn on(&self, db: Db) -> Self {
        Self {
            db,
            shared: Arc::clone(&self.shared),
        }
    }

    pub(crate) fn db(&self) -> &Db {
        &self.db
    }

    /// Check imported documents against `schema` from now on (for every clone of this
    /// store). Replaces a schema registered earlier for the same prefix.
    pub fn register_schema(&self, schema: Arc<dyn ConfigSchema>) {
        let mut schemas = self
            .shared
            .schemas
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        schemas.retain(|existing| existing.prefix() != schema.prefix());
        schemas.push(schema);
    }

    /// Record what every document names with each write of it from now on, for every clone of
    /// this store ([`crate::watch`]): set, import, rename and removal alike, in the writing
    /// transaction. The first attachment wins.
    /// Run `recorder` — the same work an entity storage runs before each commit
    /// ([`crate::DbEntityStorage::recorded`]) — for the entities whose values a subtype change
    /// strips (a removed field's values), in that change's transaction (thirty-third review
    /// Z12): what those values named is released as an entity save would release it. Once, for
    /// every clone of this store; a second is refused and logged.
    pub fn record_entity_writes(&self, recorder: Arc<dyn crate::BeforeCommit>) {
        if self.shared.entity_writes.set(recorder).is_err() {
            tracing::error!("the recorder of stripped entity values was set twice");
        }
    }

    /// Run [`record_entity_writes`](Self::record_entity_writes)' recorder for `written`, in
    /// `tx`.
    pub(crate) async fn record_stripped(
        &self,
        tx: &mut Tx,
        written: &[crate::Written],
    ) -> Result<()> {
        match self.shared.entity_writes.get() {
            Some(recorder) if !written.is_empty() => recorder.run(tx, written).await,
            _ => Ok(()),
        }
    }

    pub fn watch(&self, reader: Arc<dyn crate::watch::NamedValues>) {
        self.shared.watch.attach(reader);
    }

    /// Mark every document whose name starts with `prefix` as a secret (for every clone of
    /// this store). A secret document is still stored and read as usual; what changes is
    /// how it leaves the server: exports and administration pages show
    /// [`REDACTED`] instead of its value, and receiving [`REDACTED`] back (an import, a
    /// form) keeps the stored value.
    pub fn mark_secret(&self, prefix: impl Into<String>) {
        let prefix = prefix.into();
        let mut secrets = self
            .shared
            .secrets
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if !secrets.contains(&prefix) {
            secrets.push(prefix);
        }
    }

    /// [`mark_secret`](Self::mark_secret) for the document `name` alone, not for the others
    /// its name is a prefix of.
    pub fn mark_secret_document(&self, name: impl Into<String>) {
        self.shared
            .secret_documents
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.into());
    }

    /// Whether document `name` holds a secret ([`mark_secret`](Self::mark_secret),
    /// [`mark_secret_document`](Self::mark_secret_document)).
    pub fn is_secret(&self, name: &str) -> bool {
        let exact = self
            .shared
            .secret_documents
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(name);
        if exact {
            return true;
        }
        self.shared
            .secrets
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|prefix| name.starts_with(prefix.as_str()))
    }

    /// The prefix of every registered schema ([`ConfigSchema::prefix`]): what a caller
    /// classifying documents by kind walks.
    pub fn schema_prefixes(&self) -> Vec<String> {
        self.shared
            .schemas
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|schema| schema.prefix().to_owned())
            .collect()
    }

    /// The schemas governing document `name`.
    pub(crate) fn schemas_for(&self, name: &str) -> Vec<Arc<dyn ConfigSchema>> {
        self.shared
            .schemas
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|schema| name.starts_with(schema.prefix()))
            .cloned()
            .collect()
    }

    /// Whether document `name` is never deleted ([`ConfigSchema::kept`]): the one check every
    /// path that deletes documents asks.
    pub fn is_kept(&self, name: &str) -> bool {
        self.schemas_for(name)
            .iter()
            .any(|schema| schema.kept(name))
    }

    /// `data` as document `name` the way the administration's forms store it
    /// ([`ConfigSchema::normalised`]): what an import takes in the place of what it was given.
    pub fn normalised(&self, name: &str, data: Value) -> Value {
        self.schemas_for(name).iter().fold(data, |data, schema| {
            match schema.normalised(name, &data) {
                Some(normalised) => normalised,
                None => data,
            }
        })
    }

    /// The families of documents of which `after` holds more than a site may have
    /// ([`ConfigSchema::most`]) and more than `before` did — a site that has too many already can
    /// still be changed —: the prefix of each, and the most.
    pub fn too_many(
        &self,
        before: &BTreeMap<String, Value>,
        after: &BTreeMap<String, Value>,
    ) -> Vec<(String, usize)> {
        let count = |documents: &BTreeMap<String, Value>, prefix: &str| {
            let named = documents.keys().filter(|name| name.starts_with(prefix));
            named.count()
        };
        self.shared
            .schemas
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter_map(|schema| {
                let (prefix, most) = (schema.prefix(), schema.most()?);
                let now = count(after, prefix);
                (now > most && now > count(before, prefix)).then(|| (prefix.to_owned(), most))
            })
            .collect()
    }

    /// Problems with `data` as document `name` under every matching schema.
    pub fn validate_document(
        &self,
        name: &str,
        data: &Value,
        current: Option<&Value>,
    ) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        for schema in self.schemas_for(name) {
            for (key, messages) in schema.validate(name, data, current).iter() {
                for message in messages {
                    errors.add(key, message.clone());
                }
            }
        }
        errors
    }

    /// The hook bus subtype and field events go to, once one is attached.
    pub(crate) fn hooks(&self) -> Option<&Arc<HookBus>> {
        self.shared.hooks.get()
    }

    /// Attach the hook bus (the first attachment wins).
    pub(crate) fn attach_hooks(&self, hooks: Arc<HookBus>) {
        let _ = self.shared.hooks.set(hooks);
    }

    pub async fn get(&self, name: &str) -> Result<Option<Value>> {
        validate_config_name(name)?;
        Ok(self
            .db
            .fetch_optional::<(Json<Value>,)>(&select_one(name))
            .await?
            .map(|(data,)| data.0))
    }

    /// Store `data` as document `name`. A write that loses a lock conflict (a deadlock with
    /// another write recording the same files) runs again: it is one transaction that only
    /// writes the document and records what it names (thirty-fourth review AA5).
    pub async fn set(&self, name: &str, data: &Value) -> Result<()> {
        validate_config_name(name)?;
        let named = self.shared.watch.named(Some(data));
        let holder = crate::watch::config_holder(name);
        self.db
            .retry_transient(|| async {
                let mut tx = self.db.begin_write().await?;
                tx.execute(&upsert_statement(name, data)?).await?;
                self.shared.watch.record(&mut tx, &holder, &named).await?;
                tx.commit().await
            })
            .await
    }

    /// Record in `tx` that `name` (removed, or moved away) names nothing now.
    async fn unrecord(&self, tx: &mut Tx, name: &str) -> Result<()> {
        self.shared
            .watch
            .record(tx, &crate::watch::config_holder(name), &[])
            .await
    }

    /// Remove a document; `false` if it did not exist. Its configuration-translation overlays
    /// go with it (seventeenth review H7): on a transaction's handle, in that transaction.
    pub async fn delete(&self, name: &str) -> Result<bool> {
        validate_config_name(name)?;
        if self.is_kept(name) {
            return Err(Error::conflict(
                corlith_core::Text::from(corlith_core::msg!("entity-config-kept", name = name))
                    .current(),
            ));
        }
        let mut tx = self.db.begin_write().await?;
        let removed = tx.execute(&delete_statement(name)).await? > 0;
        self.unrecord(&mut tx, name).await?;
        let overlays: Vec<(String,)> = tx
            .fetch_all(&overlay_names_statement(self.db.backend())?)
            .await?;
        for overlay in overlays_of(name, overlays) {
            tx.execute(&delete_statement(&overlay)).await?;
            self.unrecord(&mut tx, &overlay).await?;
        }
        tx.commit().await?;
        Ok(removed)
    }

    /// Inside a subtype rename (on its transaction's handle): rewrite every document a
    /// registered schema says names the renamed subtype ([`ConfigSchema::rename_subtype`]), and
    /// the configuration-translation overlays of every document that moved or names the subtype
    /// with them ([`crate::config_translation`]). Returns the names of the documents written.
    pub async fn rename_subtype(&self, rename: &SubtypeRename) -> Result<Vec<String>> {
        let schemas: Vec<Arc<dyn ConfigSchema>> = self
            .shared
            .schemas
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut written = Vec::new();
        let mut rewritten = BTreeMap::new();
        for schema in schemas {
            for (name, data) in self.list(schema.prefix()).await? {
                let Some((renamed, new_data)) = schema.rename_subtype(&name, &data, rename) else {
                    continue;
                };
                self.set(&renamed, &new_data).await?;
                if renamed != name {
                    // Moved, not deleted: its overlays are carried below.
                    let mut tx = self.db.begin_write().await?;
                    tx.execute(&delete_statement(&name)).await?;
                    self.unrecord(&mut tx, &name).await?;
                    tx.commit().await?;
                }
                written.push(renamed.clone());
                rewritten.insert(
                    name,
                    crate::config_translation::Rewritten {
                        name: renamed,
                        before: data,
                        after: new_data,
                    },
                );
            }
        }
        written.extend(self.carry_overlays(rename, &rewritten).await?);
        Ok(written)
    }

    /// Every document whose name starts with `prefix` (plain prefix match, no wildcards).
    pub async fn list(&self, prefix: &str) -> Result<BTreeMap<String, Value>> {
        let rows: Vec<(String, Json<Value>)> = self
            .db
            .fetch_all(&list_statement(self.db.backend(), prefix)?)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(name, data)| (name, data.0))
            .collect())
    }

    /// Read a document as `T`. A document that does not match `T` is a config error.
    pub async fn get_as<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        self.get(name)
            .await?
            .map(|data| {
                serde_json::from_value(data).map_err(|error| {
                    Error::config(format!("config `{name}` is malformed: {error}"))
                })
            })
            .transpose()
    }

    pub async fn set_as<T: Serialize>(&self, name: &str, data: &T) -> Result<()> {
        let data = serde_json::to_value(data).map_err(Error::internal)?;
        self.set(name, &data).await
    }

    /// Write every document to `dir` as `<name>.yml`, creating `dir` if needed and removing
    /// `.yml` files for documents that no longer exist, so the directory mirrors the store.
    /// Returns the number of files written.
    pub async fn export_to_dir(&self, dir: &Path) -> Result<usize> {
        let documents = self.list("").await?;
        tokio::fs::create_dir_all(dir).await.map_err(io(dir))?;
        for stale in read_dir_entries(dir).await?.into_keys() {
            if !documents.contains_key(&stale) {
                let path = file_for(dir, &stale);
                tokio::fs::remove_file(&path).await.map_err(io(&path))?;
            }
        }
        for (name, data) in &documents {
            let yaml = serde_yaml_ng::to_string(data).map_err(Error::internal)?;
            let path = file_for(dir, name);
            tokio::fs::write(&path, yaml).await.map_err(io(&path))?;
        }
        Ok(documents.len())
    }

    /// What [`import_from_dir`](Self::import_from_dir) would change, without changing it.
    /// Fails with the same per-file validation errors the import would.
    pub async fn diff_dir(&self, dir: &Path) -> Result<ImportSummary> {
        Ok(self.plan(dir).await?.summary)
    }

    /// What importing exactly `documents` would change
    /// ([`import_values_deferred`](Self::import_values_deferred)), without changing it and
    /// without touching the disk: the same checks and the same validation errors (thirty-ninth review AF6: a dry run stages
    /// nothing, stored secrets least of all). Each document is read as a file of it would be
    /// (written as YAML and read back), so the answer is the import's.
    pub async fn diff_values(&self, documents: &BTreeMap<String, Value>) -> Result<ImportSummary> {
        Ok(self.plan_values(documents).await?.summary)
    }

    /// Make the store match `dir` exactly: documents found there are created or updated,
    /// documents missing from it are deleted.
    ///
    /// Every file is parsed and checked against its [`ConfigSchema`] first; any problem
    /// fails the whole import with validation errors keyed by config name (one entry per
    /// bad file, messages prefixed with the path inside the document), before anything
    /// changes. The changes are then written in one transaction, with the side effects the
    /// subtype store would apply (values of removed fields are stripped from entities;
    /// deleting a subtype that still has entities is refused). Subtype and field events fire
    /// after commit.
    pub async fn import_from_dir(&self, dir: &Path) -> Result<ImportSummary> {
        let (summary, events) = self.import_from_dir_deferred(dir).await?;
        events.fire().await;
        Ok(summary)
    }

    /// [`import_from_dir`](Self::import_from_dir) without firing the subtype and field
    /// events: they are returned, to be fired once the enclosing transaction (when this
    /// store runs in a [`corlith_db::Scope`]) has committed.
    pub async fn import_from_dir_deferred(
        &self,
        dir: &Path,
    ) -> Result<(ImportSummary, ImportEvents)> {
        let plan = self.plan(dir).await?;
        self.apply(plan).await
    }

    /// Make the store hold exactly `documents`, as
    /// [`import_from_dir_deferred`](Self::import_from_dir_deferred) does from a directory of
    /// them, without staging them on disk (thirty-ninth review AF6).
    pub async fn import_values_deferred(
        &self,
        documents: &BTreeMap<String, Value>,
    ) -> Result<(ImportSummary, ImportEvents)> {
        let plan = self.plan_values(documents).await?;
        self.apply(plan).await
    }

    async fn apply(&self, plan: ImportPlan) -> Result<(ImportSummary, ImportEvents)> {
        let named: BTreeMap<&String, Vec<uuid::Uuid>> = plan
            .incoming
            .iter()
            .map(|(name, data)| (name, self.shared.watch.named(Some(data))))
            .collect();
        let mut tx = self.db.begin_write().await?;
        let stripped = crate::subtype::apply_import(&mut tx, &plan).await?;
        for name in plan.summary.created.iter().chain(&plan.summary.updated) {
            if let Some(data) = plan.incoming.get(name) {
                write(&mut tx, name, data).await?;
                let named = named.get(name).map_or(&[][..], Vec::as_slice);
                self.shared
                    .watch
                    .record(&mut tx, &crate::watch::config_holder(name), named)
                    .await?;
            }
        }
        for name in &plan.summary.deleted {
            for removed in remove(&mut tx, name).await? {
                self.unrecord(&mut tx, &removed).await?;
            }
        }
        // With the subtypes as imported: what stripped values named is released.
        self.record_stripped(&mut tx, &stripped).await?;
        tx.commit().await?;
        let summary = plan.summary.clone();
        Ok((
            summary,
            ImportEvents {
                hooks: self.hooks().cloned(),
                plan,
            },
        ))
    }

    async fn plan(&self, dir: &Path) -> Result<ImportPlan> {
        let mut texts = BTreeMap::new();
        for (name, path) in read_dir_entries(dir).await? {
            let text = tokio::fs::read_to_string(&path).await.map_err(io(&path))?;
            texts.insert(name, text);
        }
        self.plan_texts(texts).await
    }

    /// [`plan`](Self::plan) of `documents`, each written as the YAML of its file and read back.
    async fn plan_values(&self, documents: &BTreeMap<String, Value>) -> Result<ImportPlan> {
        let mut texts = BTreeMap::new();
        for (name, data) in documents {
            validate_config_name(name)?;
            let text = serde_yaml_ng::to_string(data).map_err(Error::internal)?;
            texts.insert(name.clone(), text);
        }
        self.plan_texts(texts).await
    }

    /// The plan of an import of the documents whose YAML is `texts`, by name.
    async fn plan_texts(&self, texts: BTreeMap<String, String>) -> Result<ImportPlan> {
        let mut incoming = BTreeMap::new();
        let mut errors = ValidationErrors::new();
        for (name, text) in texts {
            match serde_yaml_ng::from_str::<Value>(&text) {
                Ok(data) => {
                    incoming.insert(name, data);
                }
                Err(error) => {
                    errors.add(name, format!("invalid YAML: {error}"));
                }
            }
        }
        let existing = self.list("").await?;
        for (name, data) in &incoming {
            for (key, messages) in self
                .validate_document(name, data, existing.get(name))
                .iter()
            {
                for message in messages {
                    let message = if key.is_empty() {
                        message.clone()
                    } else {
                        corlith_core::Text::plain(format!("{key}: {message}"))
                    };
                    errors.add(name.clone(), message);
                }
            }
        }
        let mut summary = ImportSummary::default();
        for (name, data) in &incoming {
            match existing.get(name) {
                None => summary.created.push(name.clone()),
                Some(current) if current != data => summary.updated.push(name.clone()),
                Some(_) => {}
            }
        }
        summary.deleted = existing
            .keys()
            .filter(|name| !incoming.contains_key(*name) && !self.is_kept(name))
            .cloned()
            .collect();
        let plan = ImportPlan {
            summary,
            incoming,
            existing,
        };
        crate::subtype::import_problems(&self.db, &plan, &mut errors).await?;
        errors.into_result()?;
        Ok(plan)
    }
}

/// The subtype and field events of an applied import, not yet fired
/// ([`ConfigStore::import_from_dir_deferred`]).
#[derive(Debug)]
#[must_use = "fire the events once the import has committed"]
pub struct ImportEvents {
    hooks: Option<Arc<HookBus>>,
    plan: ImportPlan,
}

impl ImportEvents {
    /// Fire the events.
    pub async fn fire(self) {
        if let Some(hooks) = &self.hooks {
            crate::subtype::import_events(hooks, &self.plan).await;
        }
    }
}

/// A checked import: what changes, the incoming documents and the stored ones.
#[derive(Debug)]
pub(crate) struct ImportPlan {
    pub(crate) summary: ImportSummary,
    pub(crate) incoming: BTreeMap<String, Value>,
    pub(crate) existing: BTreeMap<String, Value>,
}

/// Every document whose name starts with `prefix`, inside a transaction.
pub(crate) async fn list_in(tx: &mut Tx, prefix: &str) -> Result<BTreeMap<String, Value>> {
    let rows: Vec<(String, Json<Value>)> =
        tx.fetch_all(&list_statement(tx.backend(), prefix)?).await?;
    Ok(rows
        .into_iter()
        .map(|(name, data)| (name, data.0))
        .collect())
}

fn file_for(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.{EXTENSION}"))
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |error| Error::storage(format!("{}: {error}", path.display()))
}

/// Config files in `dir`, keyed by config name. Other files are ignored; a `.yml` file whose
/// stem is not a valid config name is an error rather than being silently skipped.
async fn read_dir_entries(dir: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut entries = tokio::fs::read_dir(dir).await.map_err(io(dir))?;
    let mut found = BTreeMap::new();
    while let Some(entry) = entries.next_entry().await.map_err(io(dir))? {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some(EXTENSION) {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        validate_config_name(&name)?;
        found.insert(name, path);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_names_are_dotted_identifiers() {
        for name in ["system", "subtype.content.article", "a.b_2.c"] {
            assert!(validate_config_name(name).is_ok(), "{name}");
        }
        for name in [
            "", ".", "a.", ".a", "a..b", "A.b", "a/b", "../etc", "a.b-c", "a b",
        ] {
            assert!(validate_config_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn summary_emptiness() {
        let mut summary = ImportSummary::default();
        assert!(summary.is_empty());
        summary.deleted.push("x".into());
        assert!(!summary.is_empty());
    }
}
