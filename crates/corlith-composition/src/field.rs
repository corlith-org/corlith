//! The `composition` field type.

use corlith_core::Text;
use corlith_entity::{Embedded, EmbeddedFile, FieldType, ReferenceTarget};
use serde_json::Value;

use crate::COMPOSITION;
use crate::check::{DesignedRules, check};
use crate::model::Composition;
use crate::settings::CompositionSettings;
use crate::versions;

/// `composition`: a value is a [`Composition`] (`{"parts": […]}`), checked in full on every
/// save ([`check`]) with every mark and link kind allowed — the kernel narrows marks and links
/// to the field's text format, and checks the author may use it and may view every newly
/// embedded item. An empty composition without a design is stored as no value.
///
/// Its values carry authority when shown (images and files are described and signed on the
/// page, embedded items are shown), so a load handler may only keep or hide one and a save
/// hook may not introduce one ([`FieldType::load_may_rewrite`] is `false`), and the items and
/// files inside a value are held to the system-wide rules ([`FieldType::embedded`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct CompositionField;

impl FieldType for CompositionField {
    fn name(&self) -> &str {
        COMPOSITION
    }

    fn label(&self) -> &str {
        "Composition"
    }

    fn load_may_rewrite(&self) -> bool {
        false
    }

    fn validate_settings(&self, settings: &Value) -> Vec<String> {
        english(self.validate_settings_text(settings))
    }

    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        CompositionSettings::parse(settings)
            .err()
            .unwrap_or_default()
    }

    fn validate_value(&self, value: &Value, settings: &Value) -> Vec<String> {
        english(self.validate_value_text(value, settings))
    }

    fn validate_value_text(&self, value: &Value, settings: &Value) -> Vec<Text> {
        let settings = match CompositionSettings::parse(settings) {
            Ok(settings) => settings,
            Err(problems) => return problems,
        };
        check(value, &settings, DesignedRules::all())
            .err()
            .unwrap_or_default()
    }

    fn normalize(&self, value: Value, _settings: &Value) -> Value {
        match value.get("parts").and_then(Value::as_array) {
            Some(parts) if parts.is_empty() && value.get("design").is_none() => Value::Null,
            _ => value,
        }
    }

    fn embedded(&self, value: &Value, _settings: &Value) -> Embedded {
        let Some(composition) = Composition::from_value(value) else {
            return Embedded::default();
        };
        // Those of parts only a newer Corlith knows too: they must not be taken for unused.
        let unknown = if versions::is_newer(value) {
            versions::named_files(value)
        } else {
            Vec::new()
        };
        Embedded {
            references: composition
                .embeds()
                .into_iter()
                .map(|(entity_type, id)| {
                    (
                        id,
                        ReferenceTarget {
                            entity_type: entity_type.clone(),
                            subtypes: Vec::new(),
                        },
                    )
                })
                .collect(),
            files: composition
                .files()
                .into_iter()
                .chain(unknown.into_iter().map(|id| (id, false)))
                .map(|(id, image)| EmbeddedFile { id, image })
                .collect(),
        }
    }
}

/// The plain English of messages, for the string-based methods of [`FieldType`].
fn english(texts: Vec<Text>) -> Vec<String> {
    texts.iter().map(|text| text.as_str().to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn the_field_type_checks_values_and_reports_what_they_hold() {
        let field = CompositionField;
        assert_eq!(field.name(), "composition");
        assert!(!field.load_may_rewrite());
        assert!(field.validate_settings(&Value::Null).is_empty());
        assert!(
            !field
                .validate_settings(&json!({ "on_delete": "cascade" }))
                .is_empty()
        );
        let (item, image, file) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let value = json!({ "parts": [
            { "kind": "embed", "id": "e", "entity_type": "content", "item": item },
            { "kind": "group", "id": "g", "parts": [
                { "kind": "image", "id": "i", "file": image, "alt": "A" },
                { "kind": "file", "id": "f", "file": file }
            ] }
        ] });
        assert!(field.validate_value(&value, &Value::Null).is_empty());
        let embedded = field.embedded(&value, &Value::Null);
        assert_eq!(embedded.references.len(), 1);
        assert_eq!(embedded.references[0].0, item);
        assert_eq!(embedded.references[0].1.entity_type.as_str(), "content");
        assert_eq!(
            embedded.files,
            [
                EmbeddedFile {
                    id: image,
                    image: true
                },
                EmbeddedFile {
                    id: file,
                    image: false
                }
            ]
        );
        assert_eq!(
            field.embedded(&json!("junk"), &Value::Null),
            Embedded::default()
        );
        assert_eq!(
            field.normalize(json!({ "parts": [] }), &Value::Null),
            Value::Null
        );
        assert!(
            !field
                .validate_value(&json!({ "parts": [{ "kind": "x" }] }), &Value::Null)
                .is_empty()
        );
        // Settings that do not parse are reported instead of a value check.
        assert!(
            !field
                .validate_value(&value, &json!({ "max_parts": 0 }))
                .is_empty()
        );
    }
}
