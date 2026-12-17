//! The `file` and `image` field types.
//!
//! A value references a stored file by id:
//!
//! * `file`: `{"file_id": "<uuid>", "description": "…"}` (description optional);
//! * `image`: `{"file_id": "<uuid>", "alt": "…", "title": "…"}` (alt required unless the
//!   settings say otherwise; title optional).
//!
//! Settings (all optional): `allowed_types` (MIME types, a subset of what uploads
//! support; images: raster types only), `max_size` (bytes), and for images `max_width`,
//! `max_height` and `alt_required` (default `true`).
//!
//! Field types are pure, so these check shape and settings only. That the file exists,
//! may be attached by this entity's owner, and has an allowed type, size and dimensions
//! is checked by the `entity.validate` handler in [`hooks`](crate::hooks).

use corlith_core::{Text, msg};
use corlith_entity::{FieldType, english};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::image::RasterFormat;
use crate::sniff;

/// Longest alt text, in characters.
pub const MAX_ALT_CHARS: usize = 512;
/// Longest title or description, in characters.
pub const MAX_TEXT_CHARS: usize = 1024;

/// Field settings of `file` and `image` fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileFieldSettings {
    #[serde(default)]
    pub allowed_types: Vec<String>,
    #[serde(default)]
    pub max_size: Option<u64>,
    #[serde(default)]
    pub max_width: Option<u32>,
    #[serde(default)]
    pub max_height: Option<u32>,
    #[serde(default = "yes")]
    pub alt_required: bool,
}

fn yes() -> bool {
    true
}

impl Default for FileFieldSettings {
    fn default() -> Self {
        Self {
            allowed_types: Vec::new(),
            max_size: None,
            max_width: None,
            max_height: None,
            alt_required: true,
        }
    }
}

impl FileFieldSettings {
    /// Parse settings (`null` means defaults).
    pub fn parse(settings: &Value) -> Result<Self, Text> {
        if settings.is_null() {
            return Ok(Self::default());
        }
        serde_json::from_value(settings.clone())
            .map_err(|error| msg!("media-field-settings-invalid", error = error.to_string()).into())
    }

    /// Whether `mime` is allowed (an empty list allows every type the field kind takes).
    pub fn allows(&self, mime: &str, image: bool) -> bool {
        if image && RasterFormat::from_mime(mime).is_none() {
            return false;
        }
        self.allowed_types.is_empty()
            || self
                .allowed_types
                .iter()
                .any(|allowed| sniff::canonical(allowed) == mime)
    }
}

/// `file` and `image` field types; register both (e.g. `FileField::all()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileField {
    image: bool,
}

impl FileField {
    pub const FILE: Self = Self { image: false };
    pub const IMAGE: Self = Self { image: true };

    /// Both field types, ready for `FieldTypeRegistry::register`.
    pub fn all() -> [std::sync::Arc<dyn FieldType>; 2] {
        [
            std::sync::Arc::new(Self::FILE),
            std::sync::Arc::new(Self::IMAGE),
        ]
    }

    pub fn is_image(self) -> bool {
        self.image
    }

    /// The file id of a value, if it has a valid one.
    pub fn file_id(value: &Value) -> Option<Uuid> {
        value
            .get("file_id")
            .and_then(Value::as_str)
            .and_then(|id| Uuid::parse_str(id).ok())
    }
}

fn text(
    object: &Map<String, Value>,
    key: &str,
    max: usize,
    problems: &mut Vec<Text>,
) -> Option<String> {
    match object.get(key) {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => {
            if text.chars().count() > max {
                problems.push(msg!("media-field-text-too-long", key = key, max = max).into());
            }
            if text.chars().any(char::is_control) {
                problems.push(msg!("media-field-text-control", key = key).into());
            }
            Some(text.clone())
        }
        Some(_) => {
            problems.push(msg!("media-field-text-not-string", key = key).into());
            None
        }
    }
}

impl FieldType for FileField {
    fn name(&self) -> &str {
        if self.image { "image" } else { "file" }
    }

    /// A file a load handler named would be described, and its renditions signed, on the page
    /// (tenth review A3): only files the entity stores are shown.
    fn load_may_rewrite(&self) -> bool {
        false
    }

    fn label(&self) -> &str {
        if self.image { "Image" } else { "File" }
    }

    fn validate_settings(&self, settings: &Value) -> Vec<String> {
        english(self.validate_settings_text(settings))
    }

    fn validate_value(&self, value: &Value, settings: &Value) -> Vec<String> {
        english(self.validate_value_text(value, settings))
    }

    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        let settings = match FileFieldSettings::parse(settings) {
            Ok(settings) => settings,
            Err(problem) => return vec![problem],
        };
        let mut problems = Vec::new();
        for mime in &settings.allowed_types {
            let supported = sniff::supported(mime).is_some();
            if !supported
                || (self.image && RasterFormat::from_mime(&sniff::canonical(mime)).is_none())
            {
                problems.push(
                    msg!(
                        "media-field-type-not-allowed",
                        mime = mime.as_str(),
                        field = self.name()
                    )
                    .into(),
                );
            }
        }
        if settings.max_size == Some(0) {
            problems.push(msg!("media-field-max-size-min").into());
        }
        if !self.image
            && (settings.max_width.is_some()
                || settings.max_height.is_some()
                || !settings.alt_required)
        {
            problems.push(msg!("media-field-image-only").into());
        }
        if settings.max_width == Some(0) || settings.max_height == Some(0) {
            problems.push(msg!("media-field-dimensions-min").into());
        }
        problems
    }

    fn validate_value_text(&self, value: &Value, settings: &Value) -> Vec<Text> {
        let settings = match FileFieldSettings::parse(settings) {
            Ok(settings) => settings,
            Err(problem) => return vec![problem],
        };
        let Some(object) = value.as_object() else {
            return vec![msg!("media-field-must-be-object").into()];
        };
        let mut problems = Vec::new();
        if Self::file_id(value).is_none() {
            problems.push(msg!("media-field-file-id").into());
        }
        let allowed: &[&str] = if self.image {
            &["file_id", "alt", "title"]
        } else {
            &["file_id", "description"]
        };
        if let Some(unknown) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
            problems.push(
                msg!(
                    "media-field-unknown-property",
                    property = unknown.as_str(),
                    field = self.name()
                )
                .into(),
            );
        }
        if self.image {
            let alt = text(object, "alt", MAX_ALT_CHARS, &mut problems);
            if settings.alt_required && alt.is_none_or(|alt| alt.trim().is_empty()) {
                problems.push(msg!("media-field-alt-required").into());
            }
            text(object, "title", MAX_TEXT_CHARS, &mut problems);
        } else {
            text(object, "description", MAX_TEXT_CHARS, &mut problems);
        }
        problems
    }

    /// Trim the texts.
    fn normalize(&self, mut value: Value, _settings: &Value) -> Value {
        if let Some(object) = value.as_object_mut() {
            for key in ["alt", "title", "description"] {
                if let Some(Value::String(text)) = object.get_mut(key) {
                    *text = text.trim().to_owned();
                }
            }
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ID: &str = "0190f2a0-0000-7000-8000-000000000001";

    #[test]
    fn names_and_registration() {
        let [file, image] = FileField::all();
        assert_eq!((file.name(), file.label()), ("file", "File"));
        assert_eq!((image.name(), image.label()), ("image", "Image"));
        assert!(FileField::IMAGE.is_image());
        let registry = corlith_entity::FieldTypeRegistry::new();
        for field_type in FileField::all() {
            registry.register("media", field_type).expect("registers");
        }
        assert!(registry.get("image").is_some());
    }

    #[test]
    fn settings() {
        let file = FileField::FILE;
        let image = FileField::IMAGE;
        assert!(file.validate_settings(&Value::Null).is_empty());
        assert!(image
            .validate_settings(&json!({"allowed_types": ["image/png"], "max_width": 100, "alt_required": false}))
            .is_empty());
        assert!(
            !image
                .validate_settings(&json!({"allowed_types": ["application/pdf"]}))
                .is_empty()
        );
        assert!(
            !file
                .validate_settings(&json!({"allowed_types": ["text/html"]}))
                .is_empty()
        );
        assert!(!file.validate_settings(&json!({"max_size": 0})).is_empty());
        assert!(!file.validate_settings(&json!({"max_width": 10})).is_empty());
        assert!(
            !image
                .validate_settings(&json!({"max_height": 0}))
                .is_empty()
        );
        assert!(!file.validate_settings(&json!({"surprise": 1})).is_empty());
        let parsed =
            FileFieldSettings::parse(&json!({"allowed_types": ["image/jpg"]})).expect("parses");
        assert!(parsed.allows("image/jpeg", true));
        assert!(!parsed.allows("image/png", true));
        assert!(FileFieldSettings::default().allows("application/pdf", false));
        assert!(!FileFieldSettings::default().allows("application/pdf", true));
    }

    #[test]
    fn values() {
        let image = FileField::IMAGE;
        let file = FileField::FILE;
        assert!(
            image
                .validate_value(&json!({"file_id": ID, "alt": "A cat"}), &Value::Null)
                .is_empty()
        );
        assert!(
            file.validate_value(
                &json!({"file_id": ID, "description": "Report"}),
                &Value::Null
            )
            .is_empty()
        );
        let problems = |field: FileField, value: Value, settings: Value| {
            field.validate_value(&value, &settings)
        };
        assert!(
            !problems(image, json!({"file_id": ID}), Value::Null).is_empty(),
            "alt required"
        );
        assert!(!problems(image, json!({"file_id": ID, "alt": "   "}), Value::Null).is_empty());
        assert!(
            problems(
                image,
                json!({"file_id": ID}),
                json!({"alt_required": false})
            )
            .is_empty()
        );
        assert!(!problems(image, json!({"file_id": "../x", "alt": "a"}), Value::Null).is_empty());
        assert!(!problems(image, json!("just a string"), Value::Null).is_empty());
        assert!(!problems(image, json!({"file_id": ID, "alt": 5}), Value::Null).is_empty());
        assert!(
            !problems(
                image,
                json!({"file_id": ID, "alt": "x".repeat(MAX_ALT_CHARS + 1)}),
                Value::Null
            )
            .is_empty()
        );
        assert!(!problems(image, json!({"file_id": ID, "alt": "a\u{0}b"}), Value::Null).is_empty());
        assert!(
            !problems(
                file,
                json!({"file_id": ID, "alt": "no alt on files"}),
                Value::Null
            )
            .is_empty()
        );
        assert!(!problems(file, json!({"file_id": ID}), json!({"bogus": true})).is_empty());
        assert!(
            problems(
                file,
                json!({"file_id": ID, "description": null}),
                Value::Null
            )
            .is_empty()
        );
        let normalized = image.normalize(json!({"file_id": ID, "alt": "  A cat \n"}), &Value::Null);
        assert_eq!(normalized["alt"], "A cat");
        assert_eq!(file.normalize(json!(3), &Value::Null), json!(3));
        assert_eq!(
            FileField::file_id(&json!({"file_id": ID})),
            Uuid::parse_str(ID).ok()
        );
    }
}
