//! Reference integrity: the per-field delete policy and the reference index rows.
//!
//! Every value of a reference field (any field type with a
//! [`reference_target`](crate::FieldType::reference_target)) is mirrored into the
//! `entity_references` side table, keyed by target, so "who points at this entity?" is an
//! index lookup instead of a scan of every entity's JSON. The index is written in the same
//! transaction as the entity row, and rows disappear with their source entity.

use corlith_core::MachineName;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::bundle::Bundle;
use crate::entity::Entity;
use crate::field_type::FieldTypeRegistry;

/// Most entities one delete may remove or change through `cascade` and `set_null`
/// policies (the entity itself included). Larger graphs are refused with a conflict.
pub const MAX_REFERENCE_CASCADE: usize = 1000;

/// What happens to entities that reference an entity being deleted. Set per reference
/// field as the `on_delete` setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnDelete {
    /// Refuse the delete while the reference exists (the default).
    #[default]
    Restrict,
    /// Remove the reference from the referring entity, saving it as a new revision.
    SetNull,
    /// Delete the referring entity too (recursively, bounded by [`MAX_REFERENCE_CASCADE`]).
    Cascade,
}

impl OnDelete {
    /// The policy in a field's settings; missing or unreadable settings mean `Restrict`.
    pub fn from_settings(settings: &Value) -> Self {
        settings
            .get("on_delete")
            .and_then(|policy| serde_json::from_value(policy.clone()).ok())
            .unwrap_or_default()
    }
}

/// One value of a reference field, as stored in the reference index.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct IndexedReference {
    pub field: MachineName,
    /// Position within a multi-valued field (0 for a single value).
    pub delta: u32,
    pub target_id: Uuid,
}

/// An entity that references another, as found through the index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Referrer {
    pub source_id: Uuid,
    pub entity_type: MachineName,
    pub bundle: MachineName,
    pub field: MachineName,
    pub delta: u32,
    pub target_id: Uuid,
}

/// The type and bundle of a stored entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityKind {
    pub entity_type: MachineName,
    pub bundle: MachineName,
}

/// The index rows for `entity`'s current reference values.
pub(crate) fn index_rows(
    entity: &Entity,
    bundle: &Bundle,
    field_types: &FieldTypeRegistry,
) -> Vec<IndexedReference> {
    let mut rows = Vec::new();
    for definition in &bundle.fields {
        let is_reference = field_types
            .get(definition.field_type.as_str())
            .and_then(|field_type| field_type.reference_target(&definition.settings))
            .is_some();
        let Some(value) = entity.fields.get(definition.name.as_str()) else {
            continue;
        };
        if !is_reference {
            continue;
        }
        let values = match value {
            Value::Array(items) => items.iter().collect(),
            single => vec![single],
        };
        for (delta, item) in values.into_iter().enumerate() {
            if let (Some(target_id), Ok(delta)) = (
                item.as_str().and_then(|text| Uuid::parse_str(text).ok()),
                u32::try_from(delta),
            ) {
                rows.push(IndexedReference {
                    field: definition.name.clone(),
                    delta,
                    target_id,
                });
            }
        }
    }
    rows
}

/// Remove every value of `field` that points at one of `targets`. Returns whether anything
/// changed. A single-valued field is removed entirely; a list keeps its other items.
pub(crate) fn detach(
    entity: &mut Entity,
    field: &MachineName,
    targets: &std::collections::BTreeSet<Uuid>,
) -> bool {
    let points_at = |value: &Value| {
        value
            .as_str()
            .and_then(|text| Uuid::parse_str(text).ok())
            .is_some_and(|id| targets.contains(&id))
    };
    match entity.fields.get_mut(field.as_str()) {
        Some(Value::Array(items)) => {
            let before = items.len();
            items.retain(|item| !points_at(item));
            before != items.len()
        }
        Some(value) if points_at(value) => {
            entity.fields.remove(field.as_str());
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::*;
    use crate::bundle::{Cardinality, FieldDefinition};
    use crate::entity::now;

    fn name(s: &str) -> MachineName {
        MachineName::new(s).expect("valid")
    }

    #[test]
    fn policies_parse_from_settings_and_default_to_restrict() {
        assert_eq!(OnDelete::from_settings(&Value::Null), OnDelete::Restrict);
        assert_eq!(
            OnDelete::from_settings(&json!({ "on_delete": "cascade" })),
            OnDelete::Cascade
        );
        assert_eq!(
            OnDelete::from_settings(&json!({ "on_delete": "set_null" })),
            OnDelete::SetNull
        );
        assert_eq!(
            OnDelete::from_settings(&json!({ "on_delete": "explode" })),
            OnDelete::Restrict
        );
    }

    #[test]
    fn index_rows_and_detach() {
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        let bundle = Bundle::new(name("content"), name("article"), "Article")
            .with_field(
                FieldDefinition::new(name("many"), "Many", name("entity_reference"))
                    .cardinality(Cardinality::Unlimited)
                    .settings(json!({ "target_type": "content" })),
            )
            .with_field(
                FieldDefinition::new(name("one"), "One", name("entity_reference"))
                    .settings(json!({ "target_type": "content" })),
            )
            .with_field(FieldDefinition::new(name("text"), "Text", name("text")))
            .with_field(FieldDefinition::new(
                name("empty"),
                "Empty",
                name("entity_reference"),
            ));
        let Value::Object(fields) = json!({
            "many": [a.to_string(), b.to_string(), a.to_string(), "junk"],
            "one": b.to_string(),
            "text": a.to_string(),
        }) else {
            panic!("object")
        };
        let mut entity = Entity {
            id: Uuid::now_v7(),
            entity_type: name("content"),
            bundle: name("article"),
            title: "t".into(),
            status: false,
            owner_id: None,
            langcode: "en".into(),
            fields,
            revision_id: Uuid::now_v7(),
            created_at: now(),
            updated_at: now(),
        };
        let rows = index_rows(&entity, &bundle, &FieldTypeRegistry::new());
        let summary: Vec<(&str, u32, Uuid)> = rows
            .iter()
            .map(|row| (row.field.as_str(), row.delta, row.target_id))
            .collect();
        assert_eq!(
            summary,
            [
                ("many", 0, a),
                ("many", 1, b),
                ("many", 2, a),
                ("one", 0, b)
            ]
        );

        let targets = BTreeSet::from([a]);
        assert!(detach(&mut entity, &name("many"), &targets));
        assert_eq!(entity.fields["many"], json!([b.to_string(), "junk"]));
        assert!(!detach(&mut entity, &name("one"), &targets));
        assert!(detach(&mut entity, &name("one"), &BTreeSet::from([b])));
        assert!(!entity.fields.contains_key("one"));
        assert!(!detach(&mut entity, &name("missing"), &targets));
    }
}
