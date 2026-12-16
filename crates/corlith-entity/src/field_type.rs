//! Field types: what a field's value may look like and which settings configure it.

use std::fmt::Debug;
use std::sync::Arc;

use chrono::{DateTime, SecondsFormat, Utc};
use corlith_core::{MachineName, Result, Text, msg};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use uuid::Uuid;

use crate::registry::ProviderRegistry;

/// A kind of field value (`text`, `integer`, ...).
///
/// Implementations are pure: no I/O. Checks that need storage (such as whether a referenced
/// entity exists) are declared through [`reference_target`](Self::reference_target) and
/// performed by the [`EntityService`](crate::EntityService).
///
/// `settings` is the field definition's settings object (`null` when none were given).
/// Messages returned from the `validate_*` methods are user-facing.
pub trait FieldType: Send + Sync + Debug {
    /// Machine name, e.g. `text`.
    fn name(&self) -> &str;

    /// Human-readable label.
    fn label(&self) -> &str;

    /// Problems with a field definition's settings; empty when they are acceptable.
    fn validate_settings(&self, settings: &Value) -> Vec<String>;

    /// Like [`validate_settings`](Self::validate_settings), as messages shown in the
    /// viewer's language. Defaults to the plain text of `validate_settings`; the built-in
    /// types answer with catalogue messages.
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        self.validate_settings(settings)
            .into_iter()
            .map(Text::from)
            .collect()
    }

    /// Problems with one value of the field; empty when it is acceptable. For multi-valued
    /// fields this is called once per item.
    fn validate_value(&self, value: &Value, settings: &Value) -> Vec<String>;

    /// Like [`validate_value`](Self::validate_value), as messages shown in the viewer's
    /// language. Defaults to the plain text of `validate_value`.
    fn validate_value_text(&self, value: &Value, settings: &Value) -> Vec<Text> {
        self.validate_value(value, settings)
            .into_iter()
            .map(Text::from)
            .collect()
    }

    /// Canonicalise a value before validation and storage. Defaults to the identity.
    fn normalize(&self, value: Value, _settings: &Value) -> Value {
        value
    }

    /// For reference fields: the entity type and subtypes a value must point at.
    fn reference_target(&self, _settings: &Value) -> Option<ReferenceTarget> {
        None
    }

    /// Whether an `entity.load` handler may replace a stored value of this type with another
    /// valid one (tenth review A3, A4). A type whose values carry authority when shown —
    /// text rendered as markup under a format, files described and signed on the page —
    /// answers `false`, as does every reference type ([`reference_target`]): a load reply
    /// may then keep or hide stored items but never introduce one. Defaults to `true`.
    ///
    /// [`reference_target`]: Self::reference_target
    fn load_may_rewrite(&self) -> bool {
        true
    }

    /// References and files held *inside* one value of a structured type (a composition's
    /// embedded items and images), for the checks every reference and file gets: references
    /// are checked against storage and kept in the reference index (their delete policy is
    /// always `restrict`), files are checked and their usage tracked by the media rules.
    /// Defaults to nothing. Only called on a value that passed
    /// [`validate_value`](Self::validate_value).
    fn embedded(&self, _value: &Value, _settings: &Value) -> Embedded {
        Embedded::default()
    }
}

/// What one structured value holds that needs the system-wide reference and file rules
/// ([`FieldType::embedded`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Embedded {
    /// Items the value points at, each with what it may point at.
    pub references: Vec<(Uuid, ReferenceTarget)>,
    /// Files the value shows or links to.
    pub files: Vec<EmbeddedFile>,
}

/// A file inside a structured value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbeddedFile {
    pub id: Uuid,
    /// Shown as an image (so it must be a raster image, as an `image` field's file).
    pub image: bool,
}

/// What a reference field may point at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceTarget {
    pub entity_type: MachineName,
    /// Allowed subtypes; empty means any subtype of `entity_type`.
    pub subtypes: Vec<MachineName>,
}

/// The format datetimes are stored in: UTC, microseconds, `Z` suffix. Fixed width, so
/// stored values compare correctly as text (the query builder relies on this).
pub fn canonical_datetime(value: &DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Micros, true)
}

/// Deserialize settings (`null` means defaults) or describe why they are malformed.
fn parse<S: DeserializeOwned + Default>(settings: &Value) -> std::result::Result<S, Text> {
    if settings.is_null() {
        return Ok(S::default());
    }
    serde_json::from_value(settings.clone())
        .map_err(|error| msg!("entity-field-settings-invalid", error = error.to_string()).into())
}

/// The English wording of `texts`: what the string-based trait methods
/// ([`FieldType::validate_settings`], [`FieldType::validate_value`]) answer with for a type
/// that writes its messages as [`Text`] through the `_text` methods.
pub fn english(texts: Vec<Text>) -> Vec<String> {
    texts.iter().map(|text| text.as_str().to_owned()).collect()
}

/// Implements the string-based trait methods of a built-in type from its message-based ones.
macro_rules! english_checks {
    () => {
        fn validate_settings(&self, settings: &Value) -> Vec<String> {
            english(self.validate_settings_text(settings))
        }
        fn validate_value(&self, value: &Value, settings: &Value) -> Vec<String> {
            english(self.validate_value_text(value, settings))
        }
    };
}

/// Run `check` against parsed settings, reporting malformed settings instead.
fn with_settings<S: DeserializeOwned + Default>(
    settings: &Value,
    check: impl FnOnce(S) -> Vec<Text>,
) -> Vec<Text> {
    match parse(settings) {
        Ok(parsed) => check(parsed),
        Err(message) => vec![message],
    }
}

fn messages(problem: Option<Text>) -> Vec<Text> {
    problem.into_iter().collect()
}

fn expect_string(value: &Value, check: impl FnOnce(&str) -> Option<Text>) -> Vec<Text> {
    match value.as_str() {
        Some(text) => messages(check(text)),
        None => vec![msg!("entity-field-must-be-string").into()],
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoSettings {}

fn no_settings(settings: &Value) -> Vec<Text> {
    with_settings(settings, |NoSettings {}| Vec::new())
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Range<T> {
    min: Option<T>,
    max: Option<T>,
}

impl<T: PartialOrd + std::fmt::Display + Copy> Range<T> {
    fn check_settings(&self) -> Vec<Text> {
        match (self.min, self.max) {
            (Some(min), Some(max)) if min > max => {
                vec![
                    msg!(
                        "entity-field-range-order",
                        min = min.to_string(),
                        max = max.to_string()
                    )
                    .into(),
                ]
            }
            _ => Vec::new(),
        }
    }

    fn check(&self, value: T) -> Option<Text> {
        if let Some(min) = self.min.filter(|min| value < *min) {
            return Some(msg!("entity-field-at-least", min = min.to_string()).into());
        }
        self.max
            .filter(|max| value > *max)
            .map(|max| msg!("entity-field-at-most", max = max.to_string()).into())
    }
}

/// Single-line text. Settings: `max_length` (characters, default 255).
#[derive(Debug)]
struct TextField;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TextSettings {
    #[serde(default = "TextSettings::default_max")]
    max_length: usize,
}

impl TextSettings {
    fn default_max() -> usize {
        255
    }
}

impl Default for TextSettings {
    fn default() -> Self {
        Self {
            max_length: Self::default_max(),
        }
    }
}

impl FieldType for TextField {
    english_checks!();
    fn name(&self) -> &str {
        "text"
    }
    fn label(&self) -> &str {
        "Text"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        with_settings(settings, |s: TextSettings| {
            messages((s.max_length == 0).then(|| msg!("entity-field-max-length-min").into()))
        })
    }
    fn validate_value_text(&self, value: &Value, settings: &Value) -> Vec<Text> {
        with_settings(settings, |s: TextSettings| {
            expect_string(value, |text| {
                (text.chars().count() > s.max_length)
                    .then(|| msg!("entity-field-too-long", max = s.max_length).into())
            })
        })
    }
}

/// Multi-line text without a length limit.
#[derive(Debug)]
struct LongTextField;

impl FieldType for LongTextField {
    english_checks!();
    fn name(&self) -> &str {
        "long_text"
    }
    fn label(&self) -> &str {
        "Long text"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        no_settings(settings)
    }
    fn validate_value_text(&self, value: &Value, _settings: &Value) -> Vec<Text> {
        expect_string(value, |_| None)
    }
}

/// Whole number (64-bit). Settings: optional `min`, `max`.
#[derive(Debug)]
struct IntegerField;

impl FieldType for IntegerField {
    english_checks!();
    fn name(&self) -> &str {
        "integer"
    }
    fn label(&self) -> &str {
        "Integer"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        with_settings(settings, |range: Range<i64>| range.check_settings())
    }
    fn validate_value_text(&self, value: &Value, settings: &Value) -> Vec<Text> {
        with_settings(settings, |range: Range<i64>| match value.as_i64() {
            Some(number) => messages(range.check(number)),
            None => vec![msg!("entity-field-must-be-integer").into()],
        })
    }
}

/// Any JSON number. Settings: optional `min`, `max`.
#[derive(Debug)]
struct DecimalField;

impl FieldType for DecimalField {
    english_checks!();
    fn name(&self) -> &str {
        "decimal"
    }
    fn label(&self) -> &str {
        "Decimal"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        with_settings(settings, |range: Range<f64>| range.check_settings())
    }
    fn validate_value_text(&self, value: &Value, settings: &Value) -> Vec<Text> {
        with_settings(settings, |range: Range<f64>| match value.as_f64() {
            Some(number) => messages(range.check(number)),
            None => vec![msg!("entity-field-must-be-number").into()],
        })
    }
}

#[derive(Debug)]
struct BooleanField;

impl FieldType for BooleanField {
    english_checks!();
    fn name(&self) -> &str {
        "boolean"
    }
    fn label(&self) -> &str {
        "Boolean"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        no_settings(settings)
    }
    fn validate_value_text(&self, value: &Value, _settings: &Value) -> Vec<Text> {
        messages((!value.is_boolean()).then(|| msg!("entity-field-must-be-boolean").into()))
    }
}

/// RFC 3339 timestamp, stored canonically in UTC (see [`canonical_datetime`]).
#[derive(Debug)]
struct DateTimeField;

impl FieldType for DateTimeField {
    english_checks!();
    fn name(&self) -> &str {
        "datetime"
    }
    fn label(&self) -> &str {
        "Date and time"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        no_settings(settings)
    }
    fn validate_value_text(&self, value: &Value, _settings: &Value) -> Vec<Text> {
        expect_string(value, |text| {
            DateTime::parse_from_rfc3339(text)
                .err()
                .map(|_| msg!("entity-field-must-be-datetime").into())
        })
    }
    fn normalize(&self, value: Value, _settings: &Value) -> Value {
        match value.as_str().map(DateTime::parse_from_rfc3339) {
            Some(Ok(parsed)) => Value::String(canonical_datetime(&parsed.with_timezone(&Utc))),
            _ => value,
        }
    }
}

#[derive(Debug)]
struct EmailField;

impl EmailField {
    const MAX_LEN: usize = 254;

    fn is_valid(text: &str) -> bool {
        let Some((local, domain)) = text.split_once('@') else {
            return false;
        };
        let labels_ok = domain.split('.').count() >= 2
            && domain
                .split('.')
                .all(|label| !label.is_empty() && !label.starts_with('-'));
        text.len() <= Self::MAX_LEN
            && !local.is_empty()
            && labels_ok
            && !domain.contains('@')
            && !text.chars().any(|c| c.is_whitespace() || c.is_control())
    }
}

impl FieldType for EmailField {
    english_checks!();
    fn name(&self) -> &str {
        "email"
    }
    fn label(&self) -> &str {
        "Email"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        no_settings(settings)
    }
    fn validate_value_text(&self, value: &Value, _settings: &Value) -> Vec<Text> {
        expect_string(value, |text| {
            (!Self::is_valid(text)).then(|| msg!("entity-field-must-be-email").into())
        })
    }
    fn normalize(&self, value: Value, _settings: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(text.trim().to_owned()),
            other => other,
        }
    }
}

/// Absolute `http` or `https` URL.
#[derive(Debug)]
struct UrlField;

impl UrlField {
    const MAX_LEN: usize = 2048;

    fn is_valid(text: &str) -> bool {
        let lower = text.to_ascii_lowercase();
        let Some(rest) = lower
            .strip_prefix("https://")
            .or_else(|| lower.strip_prefix("http://"))
        else {
            return false;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host = authority.rsplit('@').next().unwrap_or_default();
        text.len() <= Self::MAX_LEN
            && !host.is_empty()
            && !host.starts_with(':')
            && !text.chars().any(|c| c.is_whitespace() || c.is_control())
    }
}

impl FieldType for UrlField {
    english_checks!();
    fn name(&self) -> &str {
        "url"
    }
    fn label(&self) -> &str {
        "URL"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        no_settings(settings)
    }
    fn validate_value_text(&self, value: &Value, _settings: &Value) -> Vec<Text> {
        expect_string(value, |text| {
            (!Self::is_valid(text)).then(|| msg!("entity-field-must-be-url").into())
        })
    }
}

/// One of a fixed set of strings. Settings: `allowed_values` (non-empty, unique).
#[derive(Debug)]
struct ListField;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListSettings {
    #[serde(default)]
    allowed_values: Vec<String>,
}

impl FieldType for ListField {
    english_checks!();
    fn name(&self) -> &str {
        "list"
    }
    fn label(&self) -> &str {
        "List"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        with_settings(settings, |s: ListSettings| {
            let mut problems = Vec::new();
            if s.allowed_values.is_empty() {
                problems.push(msg!("entity-field-allowed-values-empty").into());
            }
            let mut seen = std::collections::BTreeSet::new();
            for value in &s.allowed_values {
                if !seen.insert(value) {
                    problems.push(msg!("entity-field-allowed-value-twice", value = value).into());
                }
            }
            problems
        })
    }
    fn validate_value_text(&self, value: &Value, settings: &Value) -> Vec<Text> {
        with_settings(settings, |s: ListSettings| {
            expect_string(value, |text| {
                (!s.allowed_values.iter().any(|allowed| allowed == text))
                    .then(|| msg!("entity-field-not-allowed", value = text).into())
            })
        })
    }
}

/// UUID of another entity. Settings: `target_type` (required), `target_subtypes`, and
/// `on_delete` (`restrict` (default), `set_null` or `cascade`; see
/// [`OnDelete`](crate::OnDelete)).
#[derive(Debug)]
struct EntityReferenceField;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReferenceSettings {
    target_type: Option<MachineName>,
    #[serde(default)]
    target_subtypes: Vec<MachineName>,
    #[serde(default)]
    #[allow(dead_code)] // parsed here for validation; read through `OnDelete::from_settings`
    on_delete: crate::references::OnDelete,
}

impl FieldType for EntityReferenceField {
    english_checks!();
    fn name(&self) -> &str {
        "entity_reference"
    }
    fn label(&self) -> &str {
        "Entity reference"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        with_settings(settings, |s: ReferenceSettings| match s.target_type {
            None => messages(Some(msg!("entity-field-target-type-required").into())),
            // No field may point at a type only its own module reads and writes (nineteenth
            // review K3): a reference would pin it against deletion, or delete content with it.
            Some(target) if corlith_core::is_closed_entity_type(target.as_str()) => messages(Some(
                msg!("entity-field-target-type-closed", name = target.as_str()).into(),
            )),
            Some(_) => Vec::new(),
        })
    }
    fn validate_value_text(&self, value: &Value, _settings: &Value) -> Vec<Text> {
        expect_string(value, |text| {
            Uuid::parse_str(text)
                .err()
                .map(|_| msg!("entity-field-must-be-entity-id").into())
        })
    }
    fn normalize(&self, value: Value, _settings: &Value) -> Value {
        match value.as_str().map(Uuid::parse_str) {
            Some(Ok(id)) => Value::String(id.to_string()),
            _ => value,
        }
    }
    fn reference_target(&self, settings: &Value) -> Option<ReferenceTarget> {
        let s: ReferenceSettings = parse(settings).ok()?;
        Some(ReferenceTarget {
            entity_type: s.target_type?,
            subtypes: s.target_subtypes,
        })
    }
}

/// Arbitrary JSON.
#[derive(Debug)]
struct JsonField;

impl FieldType for JsonField {
    english_checks!();
    fn name(&self) -> &str {
        "json"
    }
    fn label(&self) -> &str {
        "JSON"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        no_settings(settings)
    }
    fn validate_value_text(&self, _value: &Value, _settings: &Value) -> Vec<Text> {
        Vec::new()
    }
}

/// Name of the [`FormattedText`] field type.
pub const FORMATTED_TEXT: &str = "formatted_text";

/// One value of a `formatted_text` field: what the author wrote, and the machine name of
/// the text format it is written in. The rendered HTML is never stored: it is produced from
/// these on output, through the format's filters and sanitiser.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormattedText {
    /// The author's source text (markup, Markdown or plain text, as the format reads it).
    pub value: String,
    /// The text format's machine name.
    pub format: MachineName,
}

impl FormattedText {
    /// The value stored in `value`, if it has the `formatted_text` shape.
    pub fn from_value(value: &Value) -> Option<Self> {
        serde_json::from_value(value.clone()).ok()
    }
}

/// Formatted text: [`FormattedText`] (`{"value": "<source>", "format": "<format>"}`).
/// Settings: `allowed_formats` (format names; absent or empty: any). An empty source is
/// stored as no value.
///
/// This type checks the shape and the field's format list only. That the format exists,
/// that the author may use it and that the text renders within its limits is checked by
/// the application when it saves (the kernel's text module, on `entity.validate`).
#[derive(Debug)]
struct FormattedTextField;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FormattedTextSettings {
    #[serde(default)]
    allowed_formats: Vec<MachineName>,
}

impl FieldType for FormattedTextField {
    english_checks!();
    fn name(&self) -> &str {
        FORMATTED_TEXT
    }
    /// Text a load handler wrote would be rendered as if an author had written it, in a
    /// format the handler chose (tenth review A4).
    fn load_may_rewrite(&self) -> bool {
        false
    }
    fn label(&self) -> &str {
        "Formatted text"
    }
    fn validate_settings_text(&self, settings: &Value) -> Vec<Text> {
        with_settings(settings, |s: FormattedTextSettings| {
            let mut seen = std::collections::BTreeSet::new();
            s.allowed_formats
                .iter()
                .filter(|format| !seen.insert(*format))
                .map(|format| msg!("entity-field-format-twice", format = format.as_str()).into())
                .collect()
        })
    }
    fn validate_value_text(&self, value: &Value, settings: &Value) -> Vec<Text> {
        // The author's text is never quoted back: only the (machine-name) format is named.
        let Some(text) = FormattedText::from_value(value) else {
            return vec![msg!("entity-field-formatted-shape").into()];
        };
        with_settings(settings, |s: FormattedTextSettings| {
            messages(
                (!s.allowed_formats.is_empty() && !s.allowed_formats.contains(&text.format)).then(
                    || {
                        msg!(
                            "entity-field-format-not-offered",
                            format = text.format.as_str()
                        )
                        .into()
                    },
                ),
            )
        })
    }
    fn normalize(&self, value: Value, _settings: &Value) -> Value {
        match value.get("value").and_then(Value::as_str) {
            Some("") => Value::Null,
            _ => value,
        }
    }
}

/// Every field type known to the system, each tagged with the module or plugin that
/// registered it.
#[derive(Debug)]
pub struct FieldTypeRegistry {
    inner: ProviderRegistry<dyn FieldType>,
}

impl Default for FieldTypeRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl FieldTypeRegistry {
    /// A registry holding the built-in types (provider [`PROVIDER`](crate::PROVIDER)).
    pub fn new() -> Self {
        let registry = Self::empty();
        let builtins: [Arc<dyn FieldType>; 12] = [
            Arc::new(TextField),
            Arc::new(LongTextField),
            Arc::new(FormattedTextField),
            Arc::new(IntegerField),
            Arc::new(DecimalField),
            Arc::new(BooleanField),
            Arc::new(DateTimeField),
            Arc::new(EmailField),
            Arc::new(UrlField),
            Arc::new(ListField),
            Arc::new(EntityReferenceField),
            Arc::new(JsonField),
        ];
        for field_type in builtins {
            // Built-in names are valid and distinct (covered by a test), so this cannot fail.
            let _ = registry.register(crate::PROVIDER, field_type);
        }
        registry
    }

    /// A registry with no types at all.
    pub fn empty() -> Self {
        Self {
            inner: ProviderRegistry::new("field type", |name| {
                msg!("entity-unknown-field-type", name = name)
            }),
        }
    }

    /// Add a type. Fails if its name is not a machine name or is already taken.
    pub fn register(&self, provider: &str, field_type: Arc<dyn FieldType>) -> Result<()> {
        let name = field_type.name().to_owned();
        self.inner.register(provider, &name, field_type)
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn FieldType>> {
        self.inner.get(name)
    }

    /// Like [`get`](Self::get) but a missing type is a validation error keyed `field`.
    pub fn require(&self, field: &str, name: &str) -> Result<Arc<dyn FieldType>> {
        self.inner.require(field, name)
    }

    /// The provider that registered `name`.
    pub fn provider_of(&self, name: &str) -> Option<String> {
        self.inner.provider_of(name)
    }

    /// Registered type names, sorted.
    pub fn names(&self) -> Vec<String> {
        self.inner.names()
    }

    /// Every registered type, sorted by name.
    pub fn all(&self) -> Vec<Arc<dyn FieldType>> {
        self.inner.all()
    }

    /// Remove every type `provider` registered (e.g. when a plugin is disabled).
    pub fn remove_provider(&self, provider: &str) -> usize {
        self.inner.remove_provider(provider)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn registry() -> FieldTypeRegistry {
        FieldTypeRegistry::new()
    }

    fn field(name: &str) -> Arc<dyn FieldType> {
        registry().get(name).expect("built-in type")
    }

    fn ok(name: &str, value: Value, settings: Value) {
        let problems = field(name).validate_value(&value, &settings);
        assert!(problems.is_empty(), "{name} {value}: {problems:?}");
    }

    fn bad(name: &str, value: Value, settings: Value, needle: &str) {
        let problems = field(name).validate_value(&value, &settings);
        assert!(
            problems.iter().any(|p| p.contains(needle)),
            "{name} {value}: expected {needle:?} in {problems:?}"
        );
    }

    fn settings_ok(name: &str, settings: Value) {
        let problems = field(name).validate_settings(&settings);
        assert!(problems.is_empty(), "{name} {settings}: {problems:?}");
    }

    fn settings_bad(name: &str, settings: Value, needle: &str) {
        let problems = field(name).validate_settings(&settings);
        assert!(
            problems.iter().any(|p| p.contains(needle)),
            "{name} {settings}: expected {needle:?} in {problems:?}"
        );
    }

    #[test]
    fn registry_holds_all_builtins_with_labels() {
        let registry = registry();
        assert_eq!(
            registry.names(),
            [
                "boolean",
                "datetime",
                "decimal",
                "email",
                "entity_reference",
                "formatted_text",
                "integer",
                "json",
                "list",
                "long_text",
                "text",
                "url"
            ]
        );
        for field_type in registry.all() {
            assert!(!field_type.label().is_empty());
            assert_eq!(
                registry.provider_of(field_type.name()).as_deref(),
                Some(crate::PROVIDER)
            );
        }
        assert!(FieldTypeRegistry::default().get("text").is_some());
        assert!(FieldTypeRegistry::empty().names().is_empty());
        assert!(registry.require("field_type", "nope").is_err());
        assert!(registry.require("field_type", "json").is_ok());
    }

    #[derive(Debug)]
    struct Color;

    impl FieldType for Color {
        fn name(&self) -> &str {
            "color"
        }
        fn label(&self) -> &str {
            "Color"
        }
        fn validate_settings(&self, _settings: &Value) -> Vec<String> {
            Vec::new()
        }
        fn validate_value(&self, value: &Value, settings: &Value) -> Vec<String> {
            english(self.validate_value_text(value, settings))
        }
        fn validate_value_text(&self, value: &Value, _settings: &Value) -> Vec<Text> {
            expect_string(value, |text| {
                (!text.starts_with('#')).then(|| Text::from("must start with #"))
            })
        }
    }

    #[test]
    fn modules_can_add_and_remove_types() {
        let registry = registry();
        registry
            .register("palette", Arc::new(Color))
            .expect("registers");
        assert!(registry.register("other", Arc::new(Color)).is_err());
        let color = registry.get("color").expect("present");
        assert!(
            color
                .validate_value(&json!("#fff"), &Value::Null)
                .is_empty()
        );
        assert_eq!(color.normalize(json!("x"), &Value::Null), json!("x"));
        assert!(color.reference_target(&Value::Null).is_none());
        assert_eq!(registry.remove_provider("palette"), 1);
        assert!(registry.get("color").is_none());
        assert!(registry.get("text").is_some());
    }

    #[test]
    fn text_and_long_text() {
        ok("text", json!("hello"), Value::Null);
        ok("text", json!("é".repeat(255)), Value::Null);
        bad("text", json!("a".repeat(256)), Value::Null, "at most 255");
        ok("text", json!("abc"), json!({ "max_length": 3 }));
        bad(
            "text",
            json!("abcd"),
            json!({ "max_length": 3 }),
            "at most 3",
        );
        bad("text", json!(5), Value::Null, "must be a string");
        settings_ok("text", json!({ "max_length": 10 }));
        settings_ok("text", json!({}));
        settings_bad("text", json!({ "max_length": 0 }), "at least 1");
        settings_bad("text", json!({ "max_length": -1 }), "invalid settings");
        settings_bad("text", json!({ "maxlen": 3 }), "unknown field");
        bad(
            "text",
            json!("x"),
            json!({ "bogus": 1 }),
            "invalid settings",
        );

        ok("long_text", json!("a".repeat(10_000)), Value::Null);
        bad("long_text", json!(null), Value::Null, "must be a string");
        settings_ok("long_text", json!({}));
        settings_bad("long_text", json!({ "max_length": 1 }), "unknown field");
    }

    #[test]
    fn formatted_text() {
        ok(
            "formatted_text",
            json!({ "value": "<p>Hi</p>", "format": "basic" }),
            Value::Null,
        );
        for malformed in [
            json!("<p>Hi</p>"),
            json!({ "value": "x" }),
            json!({ "value": 1, "format": "basic" }),
            json!({ "value": "x", "format": "Not A Name" }),
            json!({ "value": "x", "format": "basic", "html": "<script>" }),
        ] {
            bad(
                "formatted_text",
                malformed,
                Value::Null,
                "must be an object",
            );
        }
        // The text itself is never echoed in a message.
        let problems = field("formatted_text").validate_value(
            &json!({ "value": "<script>secret()</script>" }),
            &Value::Null,
        );
        assert!(
            problems.iter().all(|p| !p.contains("secret")),
            "{problems:?}"
        );
        let only_plain = json!({ "allowed_formats": ["plain"] });
        ok(
            "formatted_text",
            json!({ "value": "x", "format": "plain" }),
            only_plain.clone(),
        );
        bad(
            "formatted_text",
            json!({ "value": "x", "format": "rich" }),
            only_plain.clone(),
            "not offered",
        );
        settings_ok("formatted_text", only_plain);
        settings_ok("formatted_text", json!({}));
        settings_bad(
            "formatted_text",
            json!({ "allowed_formats": ["plain", "plain"] }),
            "twice",
        );
        settings_bad(
            "formatted_text",
            json!({ "allowed_formats": ["Bad"] }),
            "invalid settings",
        );
        settings_bad(
            "formatted_text",
            json!({ "max_length": 3 }),
            "unknown field",
        );
        let normalize = |value: Value| field("formatted_text").normalize(value, &Value::Null);
        assert_eq!(
            normalize(json!({ "value": "", "format": "plain" })),
            Value::Null
        );
        assert_eq!(
            normalize(json!({ "value": " ", "format": "plain" })),
            json!({ "value": " ", "format": "plain" })
        );
        assert_eq!(normalize(json!("x")), json!("x"));
        assert_eq!(
            FormattedText::from_value(&json!({ "value": "a", "format": "basic" })),
            Some(FormattedText {
                value: "a".into(),
                format: MachineName::new("basic").expect("name"),
            })
        );
    }

    #[test]
    fn integer_and_decimal() {
        let range = json!({ "min": -1, "max": 10 });
        ok("integer", json!(10), range.clone());
        ok("integer", json!(-1), range.clone());
        bad("integer", json!(11), range.clone(), "at most 10");
        bad("integer", json!(-2), range.clone(), "at least -1");
        bad("integer", json!(1.5), Value::Null, "must be an integer");
        bad("integer", json!("1"), Value::Null, "must be an integer");
        settings_ok("integer", range);
        settings_bad("integer", json!({ "min": 5, "max": 1 }), "must not exceed");
        settings_bad("integer", json!({ "min": 1.5 }), "invalid settings");

        let range = json!({ "min": 0.5, "max": 1.5 });
        ok("decimal", json!(1), range.clone());
        ok("decimal", json!(1.5), range.clone());
        bad("decimal", json!(0.25), range.clone(), "at least 0.5");
        bad("decimal", json!(2), range.clone(), "at most 1.5");
        bad("decimal", json!("1"), Value::Null, "must be a number");
        settings_ok("decimal", range);
        settings_bad(
            "decimal",
            json!({ "min": 2.0, "max": 1.0 }),
            "must not exceed",
        );
    }

    #[test]
    fn boolean_datetime_json() {
        ok("boolean", json!(true), Value::Null);
        bad("boolean", json!("true"), Value::Null, "true or false");
        settings_bad("boolean", json!({ "x": 1 }), "unknown field");

        ok("datetime", json!("2024-02-29T12:00:00+02:00"), Value::Null);
        bad("datetime", json!("2024-02-30"), Value::Null, "RFC 3339");
        bad("datetime", json!(0), Value::Null, "must be a string");
        let datetime = field("datetime");
        assert_eq!(
            datetime.normalize(json!("2024-02-29T12:00:00+02:00"), &Value::Null),
            json!("2024-02-29T10:00:00.000000Z")
        );
        assert_eq!(
            datetime.normalize(json!("garbage"), &Value::Null),
            json!("garbage")
        );
        assert_eq!(datetime.normalize(json!(1), &Value::Null), json!(1));

        ok("json", json!({ "deep": [1, { "x": null }] }), Value::Null);
        settings_ok("json", Value::Null);
    }

    #[test]
    fn email_and_url() {
        for valid in ["a@example.com", "first.last+tag@sub.example.org"] {
            ok("email", json!(valid), Value::Null);
        }
        for invalid in [
            "",
            "plain",
            "@example.com",
            "a@",
            "a@localhost",
            "a@@example.com",
            "a@b@example.com",
            "a b@example.com",
            "a@example..com",
            "a@-example.com",
        ] {
            bad("email", json!(invalid), Value::Null, "valid email");
        }
        bad(
            "email",
            json!(format!("{}@example.com", "a".repeat(250))),
            Value::Null,
            "valid email",
        );
        let email = field("email");
        assert_eq!(
            email.normalize(json!("  a@example.com "), &Value::Null),
            json!("a@example.com")
        );
        assert_eq!(email.normalize(json!(3), &Value::Null), json!(3));

        for valid in [
            "http://example.com",
            "HTTPS://Example.com/path?q=1#frag",
            "https://user@host:8080/",
        ] {
            ok("url", json!(valid), Value::Null);
        }
        for invalid in [
            "javascript:alert(1)",
            "ftp://example.com",
            "//example.com",
            "https://",
            "https:///path",
            "https://:80",
            "https://exa mple.com",
            "data:text/html,hi",
        ] {
            bad("url", json!(invalid), Value::Null, "http(s) URL");
        }
        bad(
            "url",
            json!(format!("https://example.com/{}", "a".repeat(2048))),
            Value::Null,
            "http(s) URL",
        );
    }

    #[test]
    fn list() {
        let settings = json!({ "allowed_values": ["red", "green"] });
        ok("list", json!("red"), settings.clone());
        bad(
            "list",
            json!("blue"),
            settings.clone(),
            "not an allowed value",
        );
        bad("list", json!(1), settings.clone(), "must be a string");
        settings_ok("list", settings);
        settings_bad("list", Value::Null, "must not be empty");
        settings_bad("list", json!({ "allowed_values": ["a", "a"] }), "twice");
    }

    #[test]
    fn entity_reference() {
        let settings = json!({ "target_type": "term", "target_subtypes": ["tags"] });
        settings_ok("entity_reference", settings.clone());
        settings_bad("entity_reference", json!({}), "target_type is required");
        settings_bad(
            "entity_reference",
            json!({ "target_type": "Bad Type" }),
            "invalid settings",
        );
        for policy in ["restrict", "set_null", "cascade"] {
            settings_ok(
                "entity_reference",
                json!({ "target_type": "term", "on_delete": policy }),
            );
        }
        settings_bad(
            "entity_reference",
            json!({ "target_type": "term", "on_delete": "explode" }),
            "invalid settings",
        );
        let id = Uuid::now_v7();
        ok("entity_reference", json!(id.to_string()), settings.clone());
        bad("entity_reference", json!("nope"), settings.clone(), "UUID");

        let reference = field("entity_reference");
        assert_eq!(
            reference.normalize(json!(id.simple().to_string()), &settings),
            json!(id.to_string())
        );
        assert_eq!(reference.normalize(json!("x"), &settings), json!("x"));
        let target = reference.reference_target(&settings).expect("target");
        assert_eq!(target.entity_type.as_str(), "term");
        assert_eq!(target.subtypes[0].as_str(), "tags");
        assert!(reference.reference_target(&json!({})).is_none());
        assert!(reference.reference_target(&json!(5)).is_none());
    }
}
