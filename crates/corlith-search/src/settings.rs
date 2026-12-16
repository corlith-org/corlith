//! The search settings: one configuration document, [`DOCUMENT`].
//!
//! ```json
//! { "fields": { "content.article": ["body", "summary"] },
//!   "excluded": ["content.page"],
//!   "page_size": 10 }
//! ```
//!
//! Every subtype of a searched entity type ([`SEARCHED_TYPES`]) is found by its title; the
//! fields named for it (of a text-bearing type, [`TEXT_TYPES`]) add their text; an excluded
//! subtype is not searched at all. Without a document every subtype is searched by title.

use std::collections::BTreeMap;

use corlith_core::{MachineName, ValidationErrors, msg};
use serde::{Deserialize, Serialize};

/// The configuration document.
pub const DOCUMENT: &str = "search.settings";
/// The entity types search covers (those whose items have public pages).
pub const SEARCHED_TYPES: [&str; 2] = ["content", "term"];
/// The field types whose text can be indexed.
pub const TEXT_TYPES: [&str; 4] = ["text", "long_text", "formatted_text", "composition"];
/// Most fields indexed per subtype.
pub const MAX_FIELDS: usize = 10;
/// Most subtypes named in the settings.
pub const MAX_SUBTYPES: usize = 200;
/// Results per page, at most.
pub const MAX_PAGE_SIZE: u32 = 50;
/// Results per page when not set.
pub const DEFAULT_PAGE_SIZE: u32 = 10;

fn default_page_size() -> u32 {
    DEFAULT_PAGE_SIZE
}

/// The settings (see the module documentation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchSettings {
    /// `<entity type>.<subtype>` → the fields whose text is indexed beside the title.
    #[serde(default)]
    pub fields: BTreeMap<String, Vec<MachineName>>,
    /// `<entity type>.<subtype>` not searched at all.
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default = "default_page_size")]
    pub page_size: u32,
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            fields: BTreeMap::new(),
            excluded: Vec::new(),
            page_size: DEFAULT_PAGE_SIZE,
        }
    }
}

/// The settings key of a subtype: `<entity type>.<subtype>`.
pub fn subtype_key(entity_type: &str, subtype: &str) -> String {
    format!("{entity_type}.{subtype}")
}

/// The entity type and subtype of a settings key, if it is well-formed and names a searched
/// type.
pub fn parse_key(key: &str) -> Option<(MachineName, MachineName)> {
    let (entity_type, subtype) = key.split_once('.')?;
    if !SEARCHED_TYPES.contains(&entity_type) {
        return None;
    }
    Some((
        MachineName::new(entity_type).ok()?,
        MachineName::new(subtype).ok()?,
    ))
}

/// A subtype as the checks need it: its fields with their types.
#[derive(Debug, Clone)]
pub struct SubtypeFields {
    pub entity_type: String,
    pub subtype: String,
    /// `(name, field type)`.
    pub fields: Vec<(String, String)>,
}

impl SearchSettings {
    /// Whether subtype `subtype` of `entity_type` is searched.
    pub fn searches(&self, entity_type: &str, subtype: &str) -> bool {
        SEARCHED_TYPES.contains(&entity_type)
            && !self.excluded.contains(&subtype_key(entity_type, subtype))
    }

    /// The fields indexed for subtype `subtype` of `entity_type` (beside the title).
    pub fn fields_of(&self, entity_type: &str, subtype: &str) -> &[MachineName] {
        self.fields
            .get(&subtype_key(entity_type, subtype))
            .map_or(&[], Vec::as_slice)
    }

    /// The problems of the document alone: well-formed keys of searched types, bounds.
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if !(1..=MAX_PAGE_SIZE).contains(&self.page_size) {
            errors.add("page_size", msg!("search-page-size", max = MAX_PAGE_SIZE));
        }
        if self.fields.len() > MAX_SUBTYPES {
            errors.add("fields", msg!("search-types-count", max = MAX_SUBTYPES));
        }
        if self.excluded.len() > MAX_SUBTYPES {
            errors.add("excluded", msg!("search-types-count", max = MAX_SUBTYPES));
        }
        for (key, fields) in &self.fields {
            let at = format!("fields.{key}");
            if parse_key(key).is_none() {
                errors.add(
                    at.clone(),
                    msg!(
                        "search-key-form",
                        pattern = format!("<{}>.<subtype>", SEARCHED_TYPES.join(" or "))
                    ),
                );
            }
            if fields.len() > MAX_FIELDS {
                errors.add(at.clone(), msg!("search-fields-count", max = MAX_FIELDS));
            }
            let mut seen = Vec::new();
            for field in fields {
                if seen.contains(&field) {
                    errors.add(
                        at.clone(),
                        msg!("search-field-twice", field = field.as_str()),
                    );
                }
                seen.push(field);
            }
        }
        for (index, key) in self.excluded.iter().enumerate() {
            if parse_key(key).is_none() {
                errors.add(
                    format!("excluded.{index}"),
                    msg!("search-key-form", pattern = "<type>.<subtype>"),
                );
            }
        }
        errors
    }

    /// The problems against the site's subtypes: every field named exists in its subtype and
    /// has a text-bearing type; every subtype named exists.
    pub fn problems_against(&self, subtypes: &[SubtypeFields]) -> ValidationErrors {
        let mut errors = self.problems();
        let find = |key: &str| {
            subtypes
                .iter()
                .find(|subtype| subtype_key(&subtype.entity_type, &subtype.subtype) == key)
        };
        for (key, fields) in &self.fields {
            let at = format!("fields.{key}");
            let Some(subtype) = find(key) else {
                if parse_key(key).is_some() {
                    errors.add(at, msg!("search-no-such-type"));
                }
                continue;
            };
            for field in fields {
                match subtype
                    .fields
                    .iter()
                    .find(|(name, _)| name == field.as_str())
                {
                    None => {
                        errors.add(
                            at.clone(),
                            msg!("search-not-a-field", field = field.as_str()),
                        );
                    }
                    Some((_, field_type)) if !TEXT_TYPES.contains(&field_type.as_str()) => {
                        errors.add(
                            at.clone(),
                            msg!(
                                "search-no-text",
                                field = field.as_str(),
                                field_type = field_type.as_str(),
                                text_types = TEXT_TYPES.join(", ")
                            ),
                        );
                    }
                    Some(_) => {}
                }
            }
        }
        for (index, key) in self.excluded.iter().enumerate() {
            if parse_key(key).is_some() && find(key).is_none() {
                errors.add(format!("excluded.{index}"), msg!("search-no-such-type"));
            }
        }
        errors
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn site() -> Vec<SubtypeFields> {
        vec![SubtypeFields {
            entity_type: "content".into(),
            subtype: "article".into(),
            fields: vec![
                ("body".into(), "formatted_text".into()),
                ("count".into(), "integer".into()),
            ],
        }]
    }

    #[test]
    fn documents_parse_strictly_and_default() {
        let parsed: SearchSettings = serde_json::from_value(json!({})).expect("defaults");
        assert_eq!(parsed, SearchSettings::default());
        assert!(serde_json::from_value::<SearchSettings>(json!({ "other": 1 })).is_err());
        let settings: SearchSettings = serde_json::from_value(json!({
            "fields": { "content.article": ["body"] },
            "excluded": ["content.page"],
        }))
        .expect("parses");
        assert!(settings.searches("content", "article"));
        assert!(!settings.searches("content", "page"));
        assert!(!settings.searches("block", "basic"));
        assert_eq!(settings.fields_of("content", "article").len(), 1);
        assert!(settings.fields_of("term", "tags").is_empty());
        assert!(settings.problems().is_empty());
    }

    #[test]
    fn checks_name_what_is_wrong() {
        let settings: SearchSettings = serde_json::from_value(json!({
            "fields": {
                "content.article": ["body", "count", "missing", "body"],
                "media.image": [],
                "content.gone": ["body"],
            },
            "excluded": ["nonsense", "content.nowhere"],
            "page_size": 0,
        }))
        .expect("parses");
        let errors = settings.problems_against(&site());
        let all: Vec<String> = errors
            .iter()
            .flat_map(|(key, messages)| messages.iter().map(move |m| format!("{key}: {m}")))
            .collect();
        let text = all.join("\n");
        for expected in [
            "page_size: must be 1 to 50",
            "names `body` twice",
            "`count` holds no text",
            "`missing` is not a field of it",
            "fields.media.image: must name a content type",
            "fields.content.gone: names no content type of this site",
            "excluded.0: must name a content type",
            "excluded.1: names no content type of this site",
        ] {
            assert!(text.contains(expected), "{expected} in\n{text}");
        }
        let many: BTreeMap<String, Vec<MachineName>> = (0..=MAX_SUBTYPES)
            .map(|i| (format!("content.b{i}"), Vec::new()))
            .collect();
        let big = SearchSettings {
            fields: many,
            excluded: Vec::new(),
            page_size: 10,
        };
        assert!(!big.problems().get("fields").is_empty());
        let fields = (0..=MAX_FIELDS)
            .map(|i| MachineName::new(format!("f{i}")).expect("name"))
            .collect();
        let wide = SearchSettings {
            fields: BTreeMap::from([("content.article".to_owned(), fields)]),
            ..SearchSettings::default()
        };
        assert!(!wide.problems().get("fields.content.article").is_empty());
        assert_eq!(subtype_key("term", "tags"), "term.tags");
        assert!(parse_key("term.tags").is_some());
        assert!(parse_key("term").is_none());
    }
}
