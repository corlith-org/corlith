//! Bundles and their field definitions, persisted as configuration.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;

use corlith_core::{Error, HookBus, MachineName, Result, ValidationErrors, msg};
use corlith_db::sea_query::{Expr, ExprTrait as _, Query};
use corlith_db::{Db, Tx, json};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{self, ConfigSchema, ConfigStore, ImportPlan};
use crate::hooks::{self, BundleHook, FieldHook};
use crate::{EntityTypeRegistry, FieldTypeRegistry};

const CONFIG_PREFIX: &str = "bundle";

/// `entity_type = ? AND bundle = ?` on `entities`.
fn of_bundle(entity_type: &MachineName, name: &MachineName) -> Expr {
    Expr::col("entity_type")
        .eq(entity_type.as_str())
        .and(Expr::col("bundle").eq(name.as_str()))
}

/// Store a new bundle document; a conflict if the name is taken. A plain insert: an
/// insert-ignore's row count differs between backends.
async fn insert_new(tx: &mut Tx, key: &str, bundle: &Bundle) -> Result<()> {
    let data = serde_json::to_value(bundle).map_err(Error::internal)?;
    match tx.execute(&config::insert_statement(key, &data)?).await {
        Err(Error::Conflict(_)) => Err(Error::conflict(format!(
            "bundle `{}.{}` already exists",
            bundle.entity_type, bundle.name
        ))),
        other => other.map(drop),
    }
}

/// How many values a field holds. Serialized as a positive integer or `"unlimited"`.
///
/// A single-valued field stores its value directly; a multi-valued field stores an array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "CardinalityRepr", into = "CardinalityRepr")]
pub enum Cardinality {
    Limited(NonZeroU32),
    Unlimited,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum CardinalityRepr {
    Count(u32),
    Keyword(String),
}

impl Cardinality {
    pub const SINGLE: Self = Self::Limited(NonZeroU32::MIN);

    /// Whether values are stored as an array.
    pub fn is_multiple(self) -> bool {
        self != Self::SINGLE
    }

    /// Whether `count` values are allowed.
    pub fn allows(self, count: usize) -> bool {
        match self {
            Self::Limited(max) => usize::try_from(max.get()).is_ok_and(|max| count <= max),
            Self::Unlimited => true,
        }
    }
}

impl Default for Cardinality {
    fn default() -> Self {
        Self::SINGLE
    }
}

impl fmt::Display for Cardinality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limited(max) => write!(f, "{max}"),
            Self::Unlimited => f.write_str("unlimited"),
        }
    }
}

impl TryFrom<CardinalityRepr> for Cardinality {
    type Error = String;

    fn try_from(repr: CardinalityRepr) -> std::result::Result<Self, String> {
        match repr {
            CardinalityRepr::Count(count) => NonZeroU32::new(count)
                .map(Self::Limited)
                .ok_or_else(|| "cardinality must be at least 1".to_owned()),
            CardinalityRepr::Keyword(word) if word == "unlimited" => Ok(Self::Unlimited),
            CardinalityRepr::Keyword(word) => Err(format!(
                "cardinality must be a positive number or \"unlimited\", not {word:?}"
            )),
        }
    }
}

impl From<Cardinality> for CardinalityRepr {
    fn from(cardinality: Cardinality) -> Self {
        match cardinality {
            Cardinality::Limited(max) => Self::Count(max.get()),
            Cardinality::Unlimited => Self::Keyword("unlimited".to_owned()),
        }
    }
}

/// One field on a bundle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldDefinition {
    pub name: MachineName,
    pub label: String,
    /// Name of a type in the [`FieldTypeRegistry`].
    pub field_type: MachineName,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub cardinality: Cardinality,
    /// Type-specific settings (`null` for defaults).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub settings: Value,
    #[serde(default)]
    pub description: String,
    /// Whether the field holds a value per language (each translation of an item has its own)
    /// or one value shared by every language (kept on the original only; the default). See
    /// [`Entity`](crate::Entity)'s "Translations".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub per_language: bool,
}

impl FieldDefinition {
    pub fn new(name: MachineName, label: impl Into<String>, field_type: MachineName) -> Self {
        Self {
            name,
            label: label.into(),
            field_type,
            required: false,
            cardinality: Cardinality::SINGLE,
            settings: Value::Null,
            description: String::new(),
            per_language: false,
        }
    }

    /// Whether each language has its own value (see [`per_language`](Self::per_language)).
    #[must_use]
    pub fn per_language(mut self, per_language: bool) -> Self {
        self.per_language = per_language;
        self
    }

    #[must_use]
    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    #[must_use]
    pub fn cardinality(mut self, cardinality: Cardinality) -> Self {
        self.cardinality = cardinality;
        self
    }

    #[must_use]
    pub fn settings(mut self, settings: Value) -> Self {
        self.settings = settings;
        self
    }

    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }
}

/// A subtype of an entity type with an ordered list of fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    pub entity_type: MachineName,
    pub name: MachineName,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub fields: Vec<FieldDefinition>,
}

impl Bundle {
    pub fn new(entity_type: MachineName, name: MachineName, label: impl Into<String>) -> Self {
        Self {
            entity_type,
            name,
            label: label.into(),
            description: String::new(),
            fields: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_field(mut self, field: FieldDefinition) -> Self {
        self.fields.push(field);
        self
    }

    pub fn field(&self, name: &str) -> Option<&FieldDefinition> {
        self.fields.iter().find(|field| field.name.as_str() == name)
    }

    /// The config key the bundle is stored under: `bundle.<entity_type>.<name>`.
    pub fn config_name(entity_type: &MachineName, name: &MachineName) -> String {
        format!("{CONFIG_PREFIX}.{entity_type}.{name}")
    }
}

/// Persists bundles through the config table so structure is exportable configuration.
///
/// Every change fires the bundle and field notifications of [`crate::hooks`] after commit,
/// once a hook bus is attached ([`attach_hooks`](Self::attach_hooks);
/// [`EntityService::new`](crate::EntityService::new) does it).
#[derive(Debug, Clone)]
pub struct BundleStore {
    config: ConfigStore,
    entity_types: Arc<EntityTypeRegistry>,
    field_types: Arc<FieldTypeRegistry>,
}

impl BundleStore {
    /// Also registers the bundle [`ConfigSchema`] with `config`, so config imports validate
    /// bundle documents exactly as this store does.
    pub fn new(
        config: ConfigStore,
        entity_types: Arc<EntityTypeRegistry>,
        field_types: Arc<FieldTypeRegistry>,
    ) -> Self {
        config.register_schema(Arc::new(BundleSchema {
            entity_types: Arc::clone(&entity_types),
            field_types: Arc::clone(&field_types),
        }));
        Self {
            config,
            entity_types,
            field_types,
        }
    }

    /// This store on another handle of the database, e.g. a [`corlith_db::Scope`]'s, so a
    /// rename or change joins that transaction.
    pub fn on(&self, db: corlith_db::Db) -> Self {
        Self {
            config: self.config.on(db),
            entity_types: Arc::clone(&self.entity_types),
            field_types: Arc::clone(&self.field_types),
        }
    }

    /// Send bundle and field events to `hooks` (shared by every clone of this store and of
    /// its config store; the first attachment wins).
    pub fn attach_hooks(&self, hooks: Arc<HookBus>) {
        self.config.attach_hooks(hooks);
    }

    pub fn entity_types(&self) -> &Arc<EntityTypeRegistry> {
        &self.entity_types
    }

    pub fn field_types(&self) -> &Arc<FieldTypeRegistry> {
        &self.field_types
    }

    /// Whether `entity_type.name` is the only bundle its type may have (it is never deleted).
    pub fn is_fixed(&self, entity_type: &MachineName, name: &MachineName) -> bool {
        is_fixed(&self.entity_types, entity_type, name)
    }

    /// The configuration store the bundles are kept in (on the same database handle), so
    /// documents that describe a bundle can change in the same transaction as it.
    pub fn config(&self) -> &ConfigStore {
        &self.config
    }

    pub async fn get(&self, entity_type: &MachineName, name: &MachineName) -> Result<Bundle> {
        let key = Bundle::config_name(entity_type, name);
        self.config
            .get_as(&key)
            .await?
            .ok_or_else(|| not_found(entity_type, name))
    }

    /// [`get`](Self::get) in language `code` (`None`: as stored): its labels and descriptions
    /// translated by the language's overlay ([`ConfigStore::get_in`]). For readers that show
    /// them; never save what this returns.
    pub async fn get_in(
        &self,
        entity_type: &MachineName,
        name: &MachineName,
        code: Option<&str>,
    ) -> Result<Bundle> {
        let key = Bundle::config_name(entity_type, name);
        self.config
            .get_as_in(&key, code)
            .await?
            .ok_or_else(|| not_found(entity_type, name))
    }

    /// Bundles of `entity_type`, sorted by name.
    pub async fn list(&self, entity_type: &MachineName) -> Result<Vec<Bundle>> {
        self.list_prefix(&format!("{CONFIG_PREFIX}.{entity_type}."))
            .await
    }

    /// Every bundle of every entity type, sorted by entity type then name.
    pub async fn list_all(&self) -> Result<Vec<Bundle>> {
        self.list_prefix(&format!("{CONFIG_PREFIX}.")).await
    }

    /// Names of the stored bundles of `entity_type`, without parsing the documents.
    pub(crate) async fn names(&self, entity_type: &MachineName) -> Result<Vec<MachineName>> {
        let prefix = format!("{CONFIG_PREFIX}.{entity_type}.");
        Ok(self
            .config
            .list(&prefix)
            .await?
            .into_keys()
            .filter_map(|key| {
                key.strip_prefix(&prefix)
                    .and_then(|name| MachineName::new(name).ok())
            })
            .collect())
    }

    async fn list_prefix(&self, prefix: &str) -> Result<Vec<Bundle>> {
        self.config
            .list(prefix)
            .await?
            .into_iter()
            .map(|(key, data)| parse_bundle(&key, data))
            .collect()
    }

    /// Store a new bundle. Conflict if one with the same name exists.
    pub async fn create(&self, bundle: Bundle) -> Result<Bundle> {
        self.validate(&bundle, None)?;
        let mut tx = self.config.db().begin_write().await?;
        let key = Bundle::config_name(&bundle.entity_type, &bundle.name);
        insert_new(&mut tx, &key, &bundle).await?;
        tx.commit().await?;
        self.events(BundleHook::Created, Some(&bundle), None).await;
        Ok(bundle)
    }

    /// Replace an existing bundle's label, description and fields.
    ///
    /// The type of a retained field cannot change. Fields that are dropped are also removed
    /// from every entity of the bundle (revisions keep their historical values).
    pub async fn update(&self, bundle: Bundle) -> Result<Bundle> {
        let (entity_type, name) = (bundle.entity_type.clone(), bundle.name.clone());
        self.modify(&entity_type, &name, move |current| {
            *current = bundle;
            Ok(())
        })
        .await
    }

    /// Remove a bundle. Refused with a conflict while entities of the bundle exist.
    ///
    /// The check holds under concurrency: the bundle document is locked exclusively here,
    /// and every entity save share-locks it until its own commit, so a save either
    /// finishes first (and is seen by the check) or finds the bundle gone.
    pub async fn delete(&self, entity_type: &MachineName, name: &MachineName) -> Result<()> {
        if self.is_fixed(entity_type, name) {
            return Err(fixed_bundle(entity_type));
        }
        let key = Bundle::config_name(entity_type, name);
        let mut tx = self.config.db().begin_write().await?;
        let Some(data) = config::read_for_update(&mut tx, &key).await? else {
            return Err(not_found(entity_type, name));
        };
        if in_use_tx(&mut tx, entity_type, name).await? {
            return Err(still_has_entities(entity_type, name));
        }
        config::remove(&mut tx, &key).await?;
        tx.commit().await?;
        let deleted = parse_bundle(&key, data).ok();
        self.events(BundleHook::Deleted, None, deleted.as_ref())
            .await;
        Ok(())
    }

    /// Change a bundle's machine name.
    ///
    /// In one transaction: the config document moves to the new key, every entity of the
    /// bundle is moved to it (revisions do not record the bundle, so history is unaffected)
    /// and reference fields of every bundle that name the old bundle in `target_bundles`
    /// are rewritten. Conflict if the new name is taken. Fires `bundle.renamed` (scoped by
    /// the old name) and `bundle.updated` for each bundle whose reference settings changed.
    pub async fn rename(
        &self,
        entity_type: &MachineName,
        name: &MachineName,
        new_name: MachineName,
    ) -> Result<Bundle> {
        if name == &new_name {
            return Err(Error::invalid("name", msg!("entity-bundle-rename-same")));
        }
        let key = Bundle::config_name(entity_type, name);
        let new_key = Bundle::config_name(entity_type, &new_name);
        let mut tx = self.config.db().begin_write().await?;
        let Some(data) = config::read_for_update(&mut tx, &key).await? else {
            return Err(not_found(entity_type, name));
        };
        let current = parse_bundle(&key, data)?;
        let mut renamed = current.clone();
        renamed.name = new_name.clone();
        retarget(
            &mut renamed,
            &self.field_types,
            entity_type,
            name,
            &new_name,
        );
        self.validate(&renamed, Some(&current))?;

        insert_new(&mut tx, &new_key, &renamed).await?;
        // Moved, not deleted: the bundle rename carries its overlays.
        config::remove_moved(&mut tx, &key).await?;
        tx.execute(
            &Query::update()
                .table("entities")
                .value("bundle", new_name.as_str())
                .and_where(of_bundle(entity_type, name))
                .to_owned(),
        )
        .await?;

        let mut retargeted = Vec::new();
        for (other_key, other) in config::list_in(&mut tx, &format!("{CONFIG_PREFIX}.")).await? {
            if other_key == new_key {
                continue;
            }
            let Ok(before) = parse_bundle(&other_key, other) else {
                continue;
            };
            let mut after = before.clone();
            if retarget(&mut after, &self.field_types, entity_type, name, &new_name) {
                config::read_for_update(&mut tx, &other_key).await?;
                let data = serde_json::to_value(&after).map_err(Error::internal)?;
                config::write(&mut tx, &other_key, &data).await?;
                retargeted.push((before, after));
            }
        }
        tx.commit().await?;

        if let Some(hooks) = self.config.hooks() {
            let payload = json!({ "bundle": renamed, "original": current });
            hooks::notify(
                hooks,
                &BundleHook::Renamed.scoped(entity_type, name),
                &payload,
            )
            .await;
        }
        for (before, after) in retargeted {
            self.events(BundleHook::Updated, Some(&after), Some(&before))
                .await;
        }
        Ok(renamed)
    }

    /// Append a field.
    pub async fn add_field(
        &self,
        entity_type: &MachineName,
        name: &MachineName,
        field: FieldDefinition,
    ) -> Result<Bundle> {
        self.modify(entity_type, name, move |bundle| {
            bundle.fields.push(field);
            Ok(())
        })
        .await
    }

    /// Replace the definition of the field named `field.name`, keeping its position.
    pub async fn update_field(
        &self,
        entity_type: &MachineName,
        name: &MachineName,
        field: FieldDefinition,
    ) -> Result<Bundle> {
        self.modify(entity_type, name, move |bundle| {
            let slot = field_slot(bundle, &field.name)?;
            bundle.fields[slot] = field;
            Ok(())
        })
        .await
    }

    /// Remove a field from the bundle and its values from every entity of the bundle.
    pub async fn remove_field(
        &self,
        entity_type: &MachineName,
        name: &MachineName,
        field: &MachineName,
    ) -> Result<Bundle> {
        self.modify(entity_type, name, |bundle| {
            let slot = field_slot(bundle, field)?;
            bundle.fields.remove(slot);
            Ok(())
        })
        .await
    }

    /// Reorder fields. `order` must name every field exactly once.
    pub async fn reorder_fields(
        &self,
        entity_type: &MachineName,
        name: &MachineName,
        order: &[MachineName],
    ) -> Result<Bundle> {
        self.modify(entity_type, name, |bundle| {
            let mut by_name: BTreeMap<MachineName, FieldDefinition> = bundle
                .fields
                .drain(..)
                .map(|field| (field.name.clone(), field))
                .collect();
            let reordered: Vec<FieldDefinition> = order
                .iter()
                .filter_map(|field| by_name.remove(field))
                .collect();
            if !by_name.is_empty() || reordered.len() != order.len() {
                return Err(Error::invalid(
                    "fields",
                    msg!("entity-bundle-order-invalid"),
                ));
            }
            bundle.fields = reordered;
            Ok(())
        })
        .await
    }

    /// Lock, load, change, validate and store a bundle in one transaction.
    async fn modify(
        &self,
        entity_type: &MachineName,
        name: &MachineName,
        change: impl FnOnce(&mut Bundle) -> Result<()>,
    ) -> Result<Bundle> {
        let key = Bundle::config_name(entity_type, name);
        let mut tx = self.config.db().begin_write().await?;
        let current = match config::read_for_update(&mut tx, &key).await? {
            Some(data) => parse_bundle(&key, data)?,
            None => return Err(not_found(entity_type, name)),
        };
        let mut next = current.clone();
        change(&mut next)?;
        self.validate(&next, Some(&current))?;
        strip_removed_fields(&mut tx, &current, &next).await?;
        let data = serde_json::to_value(&next).map_err(Error::internal)?;
        config::write(&mut tx, &key, &data).await?;
        tx.commit().await?;
        self.events(BundleHook::Updated, Some(&next), Some(&current))
            .await;
        Ok(next)
    }

    /// Check a bundle against the registries. `previous` is the stored version when updating.
    fn validate(&self, bundle: &Bundle, previous: Option<&Bundle>) -> Result<()> {
        check_bundle(&self.entity_types, &self.field_types, bundle, previous).into_result()
    }

    /// Fire a bundle event and the field events it implies, if a hook bus is attached.
    async fn events(&self, event: BundleHook, bundle: Option<&Bundle>, original: Option<&Bundle>) {
        if let Some(hooks) = self.config.hooks() {
            bundle_events(hooks, event, bundle, original).await;
        }
    }
}

/// `bundle.*` events plus the `field.*` events for every field definition that appeared,
/// changed or disappeared between `original` and `bundle`.
pub(crate) async fn bundle_events(
    hooks: &HookBus,
    event: BundleHook,
    bundle: Option<&Bundle>,
    original: Option<&Bundle>,
) {
    let Some(subject) = bundle.or(original) else {
        return;
    };
    let (entity_type, name) = (&subject.entity_type, &subject.name);
    let payload = match event {
        BundleHook::Deleted => json!({ "bundle": original, "original": null }),
        _ => json!({ "bundle": bundle, "original": original }),
    };
    hooks::notify(hooks, &event.scoped(entity_type, name), &payload).await;

    let empty = Vec::new();
    let old_fields = original.map_or(&empty, |b| &b.fields);
    let new_fields = bundle.map_or(&empty, |b| &b.fields);
    let field_payload = |field: &FieldDefinition, previous: Option<&FieldDefinition>| {
        json!({
            "entity_type": entity_type,
            "bundle": name,
            "field": field,
            "original": previous,
        })
    };
    for field in new_fields {
        let event = match old_fields.iter().find(|old| old.name == field.name) {
            None => Some((FieldHook::Created, field_payload(field, None))),
            Some(old) if old != field => {
                Some((FieldHook::Updated, field_payload(field, Some(old))))
            }
            Some(_) => None,
        };
        if let Some((event, payload)) = event {
            hooks::notify(hooks, &event.scoped(entity_type, name), &payload).await;
        }
    }
    for old in old_fields {
        if !new_fields.iter().any(|field| field.name == old.name) {
            hooks::notify(
                hooks,
                &FieldHook::Deleted.scoped(entity_type, name),
                &field_payload(old, None),
            )
            .await;
        }
    }
}

/// Point reference fields of `bundle` that allow `entity_type.from` at `to` instead.
/// Returns whether anything changed.
fn retarget(
    bundle: &mut Bundle,
    field_types: &FieldTypeRegistry,
    entity_type: &MachineName,
    from: &MachineName,
    to: &MachineName,
) -> bool {
    let mut changed = false;
    for field in &mut bundle.fields {
        let targets_type = field_types
            .get(field.field_type.as_str())
            .and_then(|field_type| field_type.reference_target(&field.settings))
            .is_some_and(|target| &target.entity_type == entity_type);
        if !targets_type {
            continue;
        }
        if let Some(Value::Array(bundles)) = field.settings.get_mut("target_bundles") {
            for allowed in bundles.iter_mut() {
                if allowed.as_str() == Some(from.as_str()) {
                    *allowed = Value::String(to.to_string());
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Problems with a bundle definition. `previous` is the stored version when updating.
pub(crate) fn check_bundle(
    entity_types: &EntityTypeRegistry,
    field_types: &FieldTypeRegistry,
    bundle: &Bundle,
    previous: Option<&Bundle>,
) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    let definition = entity_types.get(bundle.entity_type.as_str());
    match &definition {
        None => {
            errors.add(
                "entity_type",
                msg!(
                    "entity-unknown-entity-type",
                    name = bundle.entity_type.as_str()
                ),
            );
        }
        // A type that owns its only bundle has no other (rename included: the renamed bundle
        // is checked under its new name).
        Some(definition) if !definition.allows_bundle(bundle.name.as_str()) => {
            errors.add(
                "name",
                msg!(
                    "entity-bundle-single",
                    entity_type = bundle.entity_type.as_str()
                ),
            );
        }
        Some(_) => {}
    }
    if bundle.label.trim().is_empty() {
        errors.add("label", msg!("entity-required"));
    }
    let mut seen = BTreeSet::new();
    for field in &bundle.fields {
        let key = format!("fields.{}", field.name);
        if !seen.insert(&field.name) {
            errors.add(key.clone(), msg!("entity-bundle-field-duplicate"));
        }
        if definition
            .as_ref()
            .is_some_and(|definition| !definition.allows_field(field.name.as_str()))
        {
            errors.add(
                format!("{key}.name"),
                msg!("entity-bundle-field-reserved", name = field.name.as_str()),
            );
        }
        if field.label.trim().is_empty() {
            errors.add(format!("{key}.label"), msg!("entity-required"));
        }
        if let Some(old) = previous.and_then(|previous| previous.field(field.name.as_str()))
            && old.field_type != field.field_type
        {
            errors.add(
                format!("{key}.field_type"),
                msg!("entity-bundle-field-type-fixed"),
            );
        }
        let Some(field_type) = field_types.get(field.field_type.as_str()) else {
            errors.add(
                format!("{key}.field_type"),
                msg!(
                    "entity-unknown-field-type",
                    name = field.field_type.as_str()
                ),
            );
            continue;
        };
        for problem in field_type.validate_settings_text(&field.settings) {
            errors.add(format!("{key}.settings"), problem);
        }
        if let Some(target) = field_type.reference_target(&field.settings)
            && entity_types.get(target.entity_type.as_str()).is_none()
        {
            errors.add(
                format!("{key}.settings"),
                msg!(
                    "entity-unknown-target-type",
                    name = target.entity_type.as_str()
                ),
            );
        }
    }
    errors
}

/// The [`ConfigSchema`] of `bundle.<entity_type>.<name>` documents.
#[derive(Debug)]
struct BundleSchema {
    entity_types: Arc<EntityTypeRegistry>,
    field_types: Arc<FieldTypeRegistry>,
}

impl ConfigSchema for BundleSchema {
    fn prefix(&self) -> &str {
        "bundle."
    }

    /// The bundle's own document and the reference settings of other bundles naming it are
    /// moved by [`BundleStore::rename`] itself, in the same transaction.
    fn rename_bundle(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &crate::config::BundleRename,
    ) -> Option<(String, Value)> {
        None
    }

    fn validate(&self, name: &str, data: &Value, current: Option<&Value>) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        let bundle: Bundle = match serde_json::from_value(data.clone()) {
            Ok(bundle) => bundle,
            Err(error) => {
                errors.add(
                    "",
                    msg!("entity-bundle-malformed", error = error.to_string()),
                );
                return errors;
            }
        };
        if Bundle::config_name(&bundle.entity_type, &bundle.name) != name {
            errors.add(
                "name",
                msg!(
                    "entity-bundle-stored-name",
                    bundle = format!("{}.{}", bundle.entity_type, bundle.name),
                    key = Bundle::config_name(&bundle.entity_type, &bundle.name)
                ),
            );
        }
        let previous = current.and_then(|data| serde_json::from_value::<Bundle>(data.clone()).ok());
        for (key, messages) in check_bundle(
            &self.entity_types,
            &self.field_types,
            &bundle,
            previous.as_ref(),
        )
        .iter()
        {
            for message in messages {
                errors.add(key, message.clone());
            }
        }
        errors
    }

    fn translatable(&self, _name: &str, data: &Value) -> Vec<crate::TranslatableText> {
        bundle_translatable(data)
    }

    /// A type's one fixed bundle is never deleted, by an import either.
    fn kept(&self, name: &str) -> bool {
        bundle_key(name).is_some_and(|(entity_type, bundle)| {
            is_fixed(&self.entity_types, &entity_type, &bundle)
        })
    }
}

/// Longest translation of a bundle's or field's label.
pub const MAX_LABEL_TRANSLATION_CHARS: usize = 255;
/// Longest translation of a bundle's or field's description (its help text).
pub const MAX_DESCRIPTION_TRANSLATION_CHARS: usize = 2_000;

/// The translatable members of a bundle document (content types and term sets alike): its
/// label and description, and each field's label and description (keyed by the field's machine
/// name).
pub fn bundle_translatable(data: &Value) -> Vec<crate::TranslatableText> {
    use crate::config_translation::pointer;
    let mut members = crate::Members::new(data);
    members.line("label", pointer(&["label"]), MAX_LABEL_TRANSLATION_CHARS);
    members.lines(
        "description",
        pointer(&["description"]),
        MAX_DESCRIPTION_TRANSLATION_CHARS,
    );
    for (index, name) in members.named("/fields", "name") {
        let at = index.to_string();
        members.line(
            format!("fields.{name}.label"),
            pointer(&["fields", &at, "label"]),
            MAX_LABEL_TRANSLATION_CHARS,
        );
        members.lines(
            format!("fields.{name}.description"),
            pointer(&["fields", &at, "description"]),
            MAX_DESCRIPTION_TRANSLATION_CHARS,
        );
    }
    members.finish()
}

fn parse_bundle(key: &str, data: Value) -> Result<Bundle> {
    serde_json::from_value(data)
        .map_err(|error| Error::config(format!("config `{key}` is malformed: {error}")))
}

/// `(entity_type, name)` of a `bundle.<entity_type>.<name>` config key.
/// Whether `entity_type.name` is its type's one fixed bundle: the one rule every path that
/// deletes a bundle asks (the bundle store's delete, a document delete, an import).
fn is_fixed(
    entity_types: &EntityTypeRegistry,
    entity_type: &MachineName,
    name: &MachineName,
) -> bool {
    entity_types
        .get(entity_type.as_str())
        .and_then(|definition| definition.single_bundle.clone())
        .is_some_and(|only| &only == name)
}

fn bundle_key(key: &str) -> Option<(MachineName, MachineName)> {
    let rest = key.strip_prefix("bundle.")?;
    let (entity_type, name) = rest.split_once('.')?;
    Some((
        MachineName::new(entity_type).ok()?,
        MachineName::new(name).ok()?,
    ))
}

fn in_use_statement(
    entity_type: &MachineName,
    name: &MachineName,
) -> corlith_db::sea_query::SelectStatement {
    Query::select()
        .expr(Expr::val(1))
        .from("entities")
        .and_where(of_bundle(entity_type, name))
        .limit(1)
        .to_owned()
}

async fn in_use_tx(tx: &mut Tx, entity_type: &MachineName, name: &MachineName) -> Result<bool> {
    Ok(tx
        .fetch_optional::<(i32,)>(&in_use_statement(entity_type, name))
        .await?
        .is_some())
}

/// Remove the values (and reference index rows) of fields `next` dropped from `current`.
///
/// `fields` and its search mirror `fields_search` are rewritten in the same statement.
async fn strip_removed_fields(tx: &mut Tx, current: &Bundle, next: &Bundle) -> Result<()> {
    let removed: Vec<MachineName> = current
        .fields
        .iter()
        .filter(|field| next.field(field.name.as_str()).is_none())
        .map(|field| field.name.clone())
        .collect();
    if removed.is_empty() {
        return Ok(());
    }
    let json = json::for_backend(tx.backend());
    let (entity_type, name) = (&current.entity_type, &current.name);
    tx.execute(
        &Query::update()
            .table("entities")
            .values([
                ("fields", json.remove_keys(Expr::col("fields"), &removed)?),
                (
                    "fields_search",
                    json.remove_keys(Expr::col("fields_search"), &removed)?,
                ),
            ])
            .and_where(of_bundle(entity_type, name))
            .and_where(json.has_any_key(Expr::col("fields"), &removed)?)
            .to_owned(),
    )
    .await?;
    tx.execute(
        &Query::delete()
            .from_table("entity_references")
            .and_where(
                Expr::col("source_id").in_subquery(
                    Query::select()
                        .column("id")
                        .from("entities")
                        .and_where(of_bundle(entity_type, name))
                        .to_owned(),
                ),
            )
            .and_where(Expr::col("field_name").is_in(removed.iter().map(MachineName::as_str)))
            .to_owned(),
    )
    .await?;
    Ok(())
}

/// The bundle changes an import plans: `(key, stored, incoming)` for each bundle document
/// created, updated or deleted.
fn planned_bundles(plan: &ImportPlan) -> Vec<(&String, Option<&Value>, Option<&Value>)> {
    let summary = &plan.summary;
    summary
        .created
        .iter()
        .chain(&summary.updated)
        .chain(&summary.deleted)
        .filter(|key| bundle_key(key).is_some())
        .map(|key| (key, plan.existing.get(key), plan.incoming.get(key)))
        .collect()
}

/// Read-only checks an import needs beyond the schema: deleting a bundle that still has
/// entities is refused.
pub(crate) async fn import_problems(
    db: &Db,
    plan: &ImportPlan,
    errors: &mut ValidationErrors,
) -> Result<()> {
    for key in &plan.summary.deleted {
        if let Some((entity_type, name)) = bundle_key(key)
            && db
                .fetch_optional::<(i32,)>(&in_use_statement(&entity_type, &name))
                .await?
                .is_some()
        {
            errors.add(key.clone(), msg!("entity-bundle-has-entities"));
        }
    }
    Ok(())
}

/// Inside the import transaction: lock every bundle document the import touches, re-check
/// deletions under the lock and strip the values of removed fields.
pub(crate) async fn apply_import(tx: &mut Tx, plan: &ImportPlan) -> Result<()> {
    for (key, _, incoming) in planned_bundles(plan) {
        let Some((entity_type, name)) = bundle_key(key) else {
            continue;
        };
        let stored = config::read_for_update(tx, key).await?;
        match incoming {
            None => {
                if in_use_tx(tx, &entity_type, &name).await? {
                    return Err(still_has_entities(&entity_type, &name));
                }
            }
            Some(incoming) => {
                let current = stored.and_then(|data| serde_json::from_value::<Bundle>(data).ok());
                let next = serde_json::from_value::<Bundle>(incoming.clone()).ok();
                if let (Some(current), Some(next)) = (current, next) {
                    strip_removed_fields(tx, &current, &next).await?;
                }
            }
        }
    }
    Ok(())
}

/// After an import commits: the bundle and field events for every bundle it changed.
pub(crate) async fn import_events(hooks: &HookBus, plan: &ImportPlan) {
    for (_, stored, incoming) in planned_bundles(plan) {
        let parse = |data: Option<&Value>| {
            data.and_then(|data| serde_json::from_value::<Bundle>(data.clone()).ok())
        };
        let (before, after) = (parse(stored), parse(incoming));
        let event = match (&before, &after) {
            (None, Some(_)) => BundleHook::Created,
            (Some(_), Some(_)) => BundleHook::Updated,
            _ => BundleHook::Deleted,
        };
        bundle_events(hooks, event, after.as_ref(), before.as_ref()).await;
    }
}

fn still_has_entities(entity_type: &MachineName, name: &MachineName) -> Error {
    Error::conflict(format!("bundle `{entity_type}.{name}` still has entities"))
}

fn fixed_bundle(entity_type: &MachineName) -> Error {
    Error::conflict(
        corlith_core::Text::from(msg!(
            "entity-bundle-fixed",
            entity_type = entity_type.as_str()
        ))
        .current(),
    )
}

fn not_found(entity_type: &MachineName, name: &MachineName) -> Error {
    Error::not_found(format!("bundle `{entity_type}.{name}`"))
}

fn field_slot(bundle: &Bundle, field: &MachineName) -> Result<usize> {
    bundle
        .fields
        .iter()
        .position(|candidate| &candidate.name == field)
        .ok_or_else(|| Error::not_found(format!("field `{field}`")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn cardinality_serializes_as_number_or_keyword() {
        let three = Cardinality::Limited(NonZeroU32::new(3).expect("non-zero"));
        assert_eq!(serde_json::to_value(three).expect("ser"), json!(3));
        assert_eq!(
            serde_json::to_value(Cardinality::Unlimited).expect("ser"),
            json!("unlimited")
        );
        assert_eq!(
            serde_json::from_value::<Cardinality>(json!("unlimited")).expect("de"),
            Cardinality::Unlimited
        );
        assert_eq!(
            serde_json::from_value::<Cardinality>(json!(1)).expect("de"),
            Cardinality::SINGLE
        );
        for bad in [json!(0), json!("many"), json!(-1), json!(null)] {
            assert!(serde_json::from_value::<Cardinality>(bad).is_err());
        }
        assert_eq!(three.to_string(), "3");
        assert_eq!(Cardinality::Unlimited.to_string(), "unlimited");
        assert_eq!(Cardinality::default(), Cardinality::SINGLE);
    }

    #[test]
    fn cardinality_limits() {
        let two = Cardinality::Limited(NonZeroU32::new(2).expect("non-zero"));
        assert!(!Cardinality::SINGLE.is_multiple());
        assert!(two.is_multiple() && Cardinality::Unlimited.is_multiple());
        assert!(two.allows(2) && !two.allows(3));
        assert!(Cardinality::Unlimited.allows(10_000));
    }

    #[test]
    fn field_definitions_have_defaults_and_builders() {
        let name = |s: &str| MachineName::new(s).expect("valid");
        let field: FieldDefinition = serde_json::from_value(json!({
            "name": "body", "label": "Body", "field_type": "long_text"
        }))
        .expect("de");
        assert_eq!(
            field,
            FieldDefinition::new(name("body"), "Body", name("long_text"))
        );
        let built = FieldDefinition::new(name("tags"), "Tags", name("text"))
            .required(true)
            .cardinality(Cardinality::Unlimited)
            .settings(json!({ "max_length": 20 }))
            .description("Keywords");
        let json = serde_json::to_value(&built).expect("ser");
        assert_eq!(json["cardinality"], json!("unlimited"));
        assert_eq!(json["settings"]["max_length"], json!(20));
        assert!(
            Value::is_null(&serde_json::to_value(&field).expect("ser")["settings"])
                && !serde_json::to_value(&field)
                    .expect("ser")
                    .as_object()
                    .expect("object")
                    .contains_key("settings")
        );
        let bundle = Bundle::new(name("content"), name("article"), "Article").with_field(built);
        assert!(bundle.field("tags").is_some() && bundle.field("nope").is_none());
        assert_eq!(
            Bundle::config_name(&bundle.entity_type, &bundle.name),
            "bundle.content.article"
        );
    }
}
