//! Entity and revision values, and the one place they are mapped to and from rows.

use chrono::{DateTime, SubsecRound, Utc};
use corlith_core::{Error, MachineName, Result};
use corlith_db::Timestamp;
use corlith_db::sea_query::{
    Expr, ExprTrait, InsertStatement, Order, Query, SelectStatement, UpdateStatement,
};
use corlith_db::sqlx::types::Json;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

/// Alias of `entities` in every statement that reads it.
pub(crate) const E: &str = "e";

/// The columns an [`Entity`] is read from (`title_folded` and `fields_search` are only
/// searched, never read back).
pub(crate) const ENTITY_COLUMNS: [&str; 15] = [
    "id",
    "entity_type",
    "subtype",
    "title",
    "status",
    "owner_id",
    "langcode",
    "fields",
    "revision_id",
    "created_at",
    "updated_at",
    "translation_of",
    "stage",
    "pending_revision_id",
    "pending_stage",
];

/// `e.<column>`.
pub(crate) fn col(column: &'static str) -> Expr {
    Expr::col((E, column))
}

/// `SELECT <entity columns> FROM entities e`.
pub(crate) fn select_entities() -> SelectStatement {
    Query::select()
        .columns(ENTITY_COLUMNS.map(|column| (E, column)))
        .from_as("entities", E)
        .to_owned()
}

/// One stored entity row, decodable on every backend.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct EntityRow {
    id: Uuid,
    entity_type: String,
    subtype: String,
    title: String,
    status: bool,
    owner_id: Option<Uuid>,
    langcode: String,
    fields: Json<Value>,
    revision_id: Uuid,
    created_at: Timestamp,
    updated_at: Timestamp,
    translation_of: Option<Uuid>,
    stage: Option<String>,
    pending_revision_id: Option<Uuid>,
    pending_stage: Option<String>,
}

/// One stored revision row.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct RevisionRow {
    id: Uuid,
    entity_id: Uuid,
    title: String,
    status: bool,
    fields: Json<Value>,
    author_id: Option<Uuid>,
    log: String,
    created_at: Timestamp,
    stage: Option<String>,
    parent_id: Option<Uuid>,
}

pub(crate) fn revisions_of(entity_id: Uuid) -> SelectStatement {
    select_revisions()
        .and_where(Expr::col("entity_id").eq(entity_id))
        .order_by("created_at", Order::Desc)
        .order_by("id", Order::Desc)
        .to_owned()
}

pub(crate) fn revision(id: Uuid) -> SelectStatement {
    select_revisions()
        .and_where(Expr::col("id").eq(id))
        .to_owned()
}

fn select_revisions() -> SelectStatement {
    Query::select()
        .columns([
            "id",
            "entity_id",
            "title",
            "status",
            "fields",
            "author_id",
            "log",
            "created_at",
            "stage",
            "parent_id",
        ])
        .from("entity_revisions")
        .to_owned()
}

/// A stored entity.
///
/// This is also the JSON shape of the entity in every `entity.*` hook payload (see
/// [`hooks`](crate::hooks) for the extra keys each hook adds beside it):
///
/// ```json
/// {
///   "id": "0190…",              // UUID v7
///   "entity_type": "content",
///   "subtype": "article",
///   "title": "Hello",
///   "status": true,             // published
///   "owner_id": "0190…",        // or null
///   "langcode": "en",
///   "fields": { "body": "…", "tags": ["…"] },
///   "revision_id": "0190…",
///   "created_at": "2025-01-01T00:00:00.123456Z",
///   "updated_at": "2025-01-01T00:00:00.123456Z",
///   "translation_of": "0190…"   // only on a translation: the original's id
/// }
/// ```
///
/// # Translations
///
/// A translation of an item is an entity of its own (same type and subtype) whose
/// [`translation_of`](Self::translation_of) names the original — the item as first written —
/// and whose `langcode` is the translation's language (at most one per original and language).
/// It holds the title, published state and the values of the subtype's **per-language** fields
/// only ([`FieldDefinition::per_language`](crate::FieldDefinition::per_language)); the shared
/// fields live on the original alone, so no translation can carry or change them. Everything
/// else — revisions, hooks, access, reference integrity — treats it as the entity it is.
///
/// # Stages
///
/// A row and each revision may carry a **stage**, a label this crate does not interpret (the
/// kernel's `stages` module decides what stages exist and who may move an item between them).
/// The row is always the **current** revision: what every reader shows, its `status` the one
/// source of truth for visibility. An item may also hold one **pending** revision
/// ([`pending`](Self::pending)): a revision written after the current one, which the row does
/// not show (its values live in `entity_revisions` only), so that a published item stays as it
/// is while a newer version waits. The latest revision is the pending one when there is one,
/// else the current one ([`latest_revision_id`](Self::latest_revision_id)). Only
/// [`EntityService::save_pending`](crate::EntityService::save_pending) writes a pending
/// revision and only [`EntityService::promote`](crate::EntityService::promote) makes one
/// current; every other save writes the row and leaves a pending revision as it is. The stage
/// is not part of [`EntityData`]: no hook reply and no caller of the ordinary saves changes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub id: Uuid,
    pub entity_type: MachineName,
    pub subtype: MachineName,
    pub title: String,
    /// Published.
    pub status: bool,
    pub owner_id: Option<Uuid>,
    pub langcode: String,
    /// Field values keyed by field name. Single-valued fields hold the value; multi-valued
    /// fields hold an array. Empty fields are absent.
    pub fields: Map<String, Value>,
    /// The current revision.
    pub revision_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// The original this entity translates (`None` for an original). Set when the
    /// translation is created ([`NewEntity::translation_of`]) and never changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_of: Option<Uuid>,
    /// The review stage of the current revision (see [`Entity`]'s "Stages"); `None` when the
    /// item has never been saved in one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The item's pending revision, if it has one (see [`Entity`]'s "Stages").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Pending>,
}

/// A revision newer than an item's current one that the row does not show: the item's latest
/// revision, waiting in a stage (see [`Entity`]'s "Stages").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub revision_id: Uuid,
    pub stage: String,
}

impl Entity {
    /// The item this entity is a language version of: the original's id for a translation,
    /// its own otherwise.
    pub fn item_id(&self) -> Uuid {
        self.translation_of.unwrap_or(self.id)
    }

    /// Whether this is a translation of another entity.
    pub fn is_translation(&self) -> bool {
        self.translation_of.is_some()
    }

    /// The latest revision: the pending one when there is one, else the current one.
    pub fn latest_revision_id(&self) -> Uuid {
        self.pending
            .as_ref()
            .map_or(self.revision_id, |pending| pending.revision_id)
    }

    /// The editable part of the entity.
    pub fn data(&self) -> EntityData {
        EntityData {
            title: self.title.clone(),
            status: self.status,
            owner_id: self.owner_id,
            langcode: self.langcode.clone(),
            fields: self.fields.clone(),
        }
    }

    /// Replace the editable part.
    pub(crate) fn apply(&mut self, data: EntityData) {
        self.title = data.title;
        self.status = data.status;
        self.owner_id = data.owner_id;
        self.langcode = data.langcode;
        self.fields = data.fields;
    }
}

/// Language code used when none is given ("undetermined").
pub const DEFAULT_LANGCODE: &str = "und";

/// The editable part of an entity: what callers supply on create and update.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityData {
    pub title: String,
    #[serde(default)]
    pub status: bool,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default = "default_langcode")]
    pub langcode: String,
    #[serde(default)]
    pub fields: Map<String, Value>,
}

fn default_langcode() -> String {
    DEFAULT_LANGCODE.to_owned()
}

impl Default for EntityData {
    fn default() -> Self {
        Self {
            title: String::new(),
            status: false,
            owner_id: None,
            langcode: default_langcode(),
            fields: Map::new(),
        }
    }
}

impl EntityData {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn published(mut self, status: bool) -> Self {
        self.status = status;
        self
    }

    #[must_use]
    pub fn owner(mut self, owner_id: Option<Uuid>) -> Self {
        self.owner_id = owner_id;
        self
    }

    #[must_use]
    pub fn langcode(mut self, langcode: impl Into<String>) -> Self {
        self.langcode = langcode.into();
        self
    }

    #[must_use]
    pub fn field(mut self, name: impl Into<String>, value: Value) -> Self {
        self.fields.insert(name.into(), value);
        self
    }
}

/// A new entity: where it goes plus its data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewEntity {
    pub entity_type: MachineName,
    pub subtype: MachineName,
    #[serde(flatten)]
    pub data: EntityData,
    /// Make the new entity a translation of this original (same type and subtype; its
    /// `data.langcode` is the translation's language). See [`Entity`]'s "Translations".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_of: Option<Uuid>,
    /// The stage the new entity's first revision is in (see [`Entity`]'s "Stages").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
}

impl NewEntity {
    pub fn new(entity_type: MachineName, subtype: MachineName, data: EntityData) -> Self {
        Self {
            entity_type,
            subtype,
            data,
            translation_of: None,
            stage: None,
        }
    }

    /// The new entity's first revision in `stage`.
    #[must_use]
    pub fn in_stage(mut self, stage: Option<String>) -> Self {
        self.stage = stage;
        self
    }

    /// The new entity as a translation of `original` (its `data.langcode` is the language).
    #[must_use]
    pub fn translating(mut self, original: Uuid) -> Self {
        self.translation_of = Some(original);
        self
    }
}

/// Who made a revision and why.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionMeta {
    pub author_id: Option<Uuid>,
    pub log: String,
}

impl RevisionMeta {
    pub fn new(author_id: Option<Uuid>, log: impl Into<String>) -> Self {
        Self {
            author_id,
            log: log.into(),
        }
    }
}

/// A snapshot of an entity's title, status and fields at one save.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub title: String,
    pub status: bool,
    pub fields: Map<String, Value>,
    pub author_id: Option<Uuid>,
    pub log: String,
    pub created_at: DateTime<Utc>,
    /// The stage the revision was saved in (see [`Entity`]'s "Stages").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The revision this one was made from (`None` for an entity's first revision, and for
    /// revisions written before parents were recorded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Uuid>,
}

/// Current time at the precision every backend stores, so values round-trip exactly.
pub(crate) fn now() -> DateTime<Utc> {
    Utc::now().trunc_subsecs(6)
}

/// Case folding for search: the same function folds stored text and the needle.
pub(crate) fn fold(text: &str) -> String {
    text.to_lowercase()
}

/// `value` with every string folded (keys are kept): the `fields_search` mirror.
pub(crate) fn fold_json(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(fold(text)),
        Value::Array(items) => Value::Array(items.iter().map(fold_json).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), fold_json(value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

pub(crate) fn stored_name(raw: String, column: &str) -> Result<MachineName> {
    MachineName::new(raw).map_err(|_| Error::storage(format!("corrupt `{column}` in storage")))
}

fn stored_fields(fields: Value) -> Result<Map<String, Value>> {
    match fields {
        Value::Object(fields) => Ok(fields),
        _ => Err(Error::storage("corrupt `fields`: not an object")),
    }
}

impl TryFrom<EntityRow> for Entity {
    type Error = Error;

    fn try_from(row: EntityRow) -> Result<Self> {
        Ok(Self {
            id: row.id,
            entity_type: stored_name(row.entity_type, "entity_type")?,
            subtype: stored_name(row.subtype, "subtype")?,
            title: row.title,
            status: row.status,
            owner_id: row.owner_id,
            langcode: row.langcode,
            fields: stored_fields(row.fields.0)?,
            revision_id: row.revision_id,
            created_at: row.created_at.as_datetime(),
            updated_at: row.updated_at.as_datetime(),
            translation_of: row.translation_of,
            stage: row.stage,
            pending: match (row.pending_revision_id, row.pending_stage) {
                (Some(revision_id), Some(stage)) => Some(Pending { revision_id, stage }),
                (None, None) => None,
                _ => return Err(Error::storage("corrupt pending revision in `entities`")),
            },
        })
    }
}

impl TryFrom<RevisionRow> for Revision {
    type Error = Error;

    fn try_from(row: RevisionRow) -> Result<Self> {
        Ok(Self {
            id: row.id,
            entity_id: row.entity_id,
            title: row.title,
            status: row.status,
            fields: stored_fields(row.fields.0)?,
            author_id: row.author_id,
            log: row.log,
            created_at: row.created_at.as_datetime(),
            stage: row.stage,
            parent_id: row.parent_id,
        })
    }
}

/// Decode rows, failing on the first corrupt one.
pub(crate) fn decode<R, T: TryFrom<R, Error = Error>>(rows: Vec<R>) -> Result<Vec<T>> {
    rows.into_iter().map(T::try_from).collect()
}

fn at(value: DateTime<Utc>) -> Result<Timestamp> {
    Timestamp::from_datetime(value)
}

/// The written columns of `entity`, `title_folded` and `fields_search` included (they are
/// always written together with what they mirror).
fn written(entity: &Entity) -> Result<Vec<(&'static str, Expr)>> {
    let fields = Value::Object(entity.fields.clone());
    Ok(vec![
        ("title", Expr::val(entity.title.clone())),
        ("title_folded", Expr::val(fold(&entity.title))),
        ("status", Expr::val(entity.status)),
        ("owner_id", Expr::val(entity.owner_id)),
        ("langcode", Expr::val(entity.langcode.clone())),
        ("fields_search", Expr::val(fold_json(&fields))),
        ("fields", Expr::val(fields)),
        ("revision_id", Expr::val(entity.revision_id)),
        ("updated_at", Expr::val(at(entity.updated_at)?)),
        ("stage", Expr::val(entity.stage.clone())),
    ])
}

/// `INSERT` of a new entity.
pub(crate) fn insert(entity: &Entity) -> Result<InsertStatement> {
    let mut columns = vec![
        ("id", Expr::val(entity.id)),
        ("entity_type", Expr::val(entity.entity_type.as_str())),
        ("subtype", Expr::val(entity.subtype.as_str())),
        ("created_at", Expr::val(at(entity.created_at)?)),
        // Written once: a translation's original never changes.
        ("translation_of", Expr::val(entity.translation_of)),
    ];
    columns.extend(written(entity)?);
    let (names, values): (Vec<_>, Vec<_>) = columns.into_iter().unzip();
    Query::insert()
        .into_table("entities")
        .columns(names)
        .values(values)
        .map(|insert| insert.to_owned())
        .map_err(Error::internal)
}

/// `UPDATE` of `entity` if its stored revision is still `expected`. With `clear_pending`, also
/// only if the stored pending revision is that one, which the update then clears (a promotion).
pub(crate) fn update(
    entity: &Entity,
    expected: Uuid,
    clear_pending: Option<Uuid>,
) -> Result<UpdateStatement> {
    let mut statement = Query::update()
        .table("entities")
        .values(written(entity)?)
        .and_where(Expr::col("id").eq(entity.id))
        .and_where(Expr::col("revision_id").eq(expected))
        .to_owned();
    if let Some(pending) = clear_pending {
        statement
            .value("pending_revision_id", Option::<Uuid>::None)
            .value("pending_stage", Option::<String>::None)
            .and_where(Expr::col("pending_revision_id").eq(pending));
    }
    Ok(statement)
}

/// `UPDATE` recording `pending` as the pending revision of entity `id`, if its current
/// revision is still `expected` and its pending revision still `expected_pending` (`None`: it
/// has none).
pub(crate) fn set_pending(
    id: Uuid,
    expected: Uuid,
    expected_pending: Option<Uuid>,
    pending: &Pending,
) -> UpdateStatement {
    let mut statement = Query::update()
        .table("entities")
        .value("pending_revision_id", pending.revision_id)
        .value("pending_stage", pending.stage.as_str())
        .and_where(Expr::col("id").eq(id))
        .and_where(Expr::col("revision_id").eq(expected))
        .to_owned();
    match expected_pending {
        Some(previous) => statement.and_where(Expr::col("pending_revision_id").eq(previous)),
        None => statement.and_where(Expr::col("pending_revision_id").is_null()),
    };
    statement
}

/// `INSERT` of the revision for `entity`'s current state, made from revision `parent`.
pub(crate) fn insert_revision(
    entity: &Entity,
    meta: &RevisionMeta,
    parent: Option<Uuid>,
) -> Result<InsertStatement> {
    Query::insert()
        .into_table("entity_revisions")
        .columns([
            "id",
            "entity_id",
            "title",
            "status",
            "fields",
            "author_id",
            "log",
            "created_at",
            "stage",
            "parent_id",
        ])
        .values([
            entity.revision_id.into(),
            entity.id.into(),
            entity.title.clone().into(),
            entity.status.into(),
            Value::Object(entity.fields.clone()).into(),
            meta.author_id.into(),
            meta.log.clone().into(),
            at(entity.updated_at)?.into(),
            entity.stage.clone().into(),
            parent.into(),
        ])
        .map(|insert| insert.to_owned())
        .map_err(Error::internal)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn entity_data_builders_and_defaults() {
        let owner = Uuid::now_v7();
        let data = EntityData::new("Hello")
            .published(true)
            .owner(Some(owner))
            .langcode("en")
            .field("body", json!("text"));
        assert!(data.status);
        assert_eq!(data.owner_id, Some(owner));
        assert_eq!(data.fields["body"], json!("text"));
        let parsed: EntityData = serde_json::from_value(json!({ "title": "x" })).expect("de");
        assert_eq!(parsed, EntityData::new("x"));
        assert_eq!(parsed.langcode, DEFAULT_LANGCODE);

        let new: NewEntity = serde_json::from_value(json!({
            "entity_type": "content", "subtype": "page", "title": "T", "status": true
        }))
        .expect("flattened");
        assert!(new.data.status);
        assert_eq!(RevisionMeta::new(None, "log").log, "log");
    }

    #[test]
    fn now_is_truncated_to_microseconds() {
        assert_eq!(now().timestamp_subsec_nanos() % 1000, 0);
    }

    #[test]
    fn search_mirror_folds_strings_but_not_keys() {
        assert_eq!(fold("ÀB İ"), "àb i̇");
        assert_eq!(
            fold_json(&json!({ "Key": ["ABC", 1, true, null, { "In": "Ü" }] })),
            json!({ "Key": ["abc", 1, true, null, { "In": "ü" }] })
        );
    }

    #[test]
    fn corrupt_rows_are_storage_errors() {
        assert!(matches!(
            stored_name("Not Valid".into(), "subtype"),
            Err(Error::Storage(_))
        ));
        assert!(matches!(stored_fields(json!([])), Err(Error::Storage(_))));
    }
}
