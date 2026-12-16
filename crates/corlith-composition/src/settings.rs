//! A `composition` field's settings.
//!
//! ```json
//! { "format": "basic",
//!   "kinds": { "paragraph": {}, "heading": { "levels": [2, 3] }, "image": {}, "embed": { "types": ["content"] } },
//!   "max_parts": 200, "max_depth": 3, "max_bytes": 262144 }
//! ```
//!
//! * `format`: the text format whose permission an author needs to write the composition's
//!   text, and whose markup decides which marks and links runs may carry (default `basic`).
//! * `kinds`: the part kinds offered, each with its settings ([`crate::kinds`]); absent:
//!   every kind with its defaults.
//! * `max_parts` (≤ [`MAX_PARTS`]), `max_depth` (≤ [`MAX_DEPTH`]), `max_bytes`
//!   (≤ [`MAX_BYTES`]).
//!
//! A composition's embedded items are never protected from deletion by being embedded (an
//! author could otherwise pin anyone's item): deleting one leaves the embed dangling, and it is
//! shown as unavailable (removed when rendered). There is no `on_delete` setting.

use std::collections::BTreeMap;

use corlith_core::{MachineName, Text, msg};
use serde::Deserialize;
use serde_json::Value;

use crate::kinds::{KindOptions, PartKinds};
use crate::{MAX_BYTES, MAX_DEPTH, MAX_PARTS};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    format: Option<MachineName>,
    #[serde(default)]
    kinds: Option<BTreeMap<String, Value>>,
    #[serde(default = "default_parts")]
    max_parts: u32,
    #[serde(default = "default_depth")]
    max_depth: u8,
    #[serde(default = "default_bytes")]
    max_bytes: u32,
}

fn default_parts() -> u32 {
    200
}
fn default_depth() -> u8 {
    3
}
fn default_bytes() -> u32 {
    256 * 1024
}

/// Parsed and checked settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositionSettings {
    pub format: MachineName,
    /// The kinds offered, each with its settings.
    pub kinds: BTreeMap<String, KindOptions>,
    pub max_parts: u32,
    pub max_depth: u8,
    pub max_bytes: u32,
}

impl CompositionSettings {
    /// Parse a field's settings (`null`: the defaults), or every problem with them.
    pub fn parse(settings: &Value) -> Result<Self, Vec<Text>> {
        let raw: Raw = match settings {
            Value::Null => serde_json::from_value(Value::Object(serde_json::Map::new())),
            other => serde_json::from_value(other.clone()),
        }
        .map_err(|error| {
            vec![msg!("composition-settings-invalid", detail = error.to_string()).into()]
        })?;
        let mut problems = Vec::new();
        let registry = PartKinds;
        let mut kinds = BTreeMap::new();
        match raw.kinds {
            None => {
                for kind in registry.all() {
                    if let Ok(options) = registry.options(kind.name, &Value::Null) {
                        kinds.insert(kind.name.to_owned(), options);
                    }
                }
            }
            Some(chosen) => {
                if chosen.is_empty() {
                    problems.push(msg!("composition-kinds-empty").into());
                }
                for (name, options) in chosen {
                    match registry.options(&name, &options) {
                        Ok(options) => {
                            kinds.insert(name, options);
                        }
                        Err(found) => problems.extend(found),
                    }
                }
            }
        }
        if !(1..=MAX_PARTS).contains(&raw.max_parts) {
            problems.push(msg!("composition-max-parts", max = MAX_PARTS).into());
        }
        if !(1..=MAX_DEPTH).contains(&raw.max_depth) {
            problems.push(msg!("composition-max-depth", max = MAX_DEPTH).into());
        }
        if !(1024..=MAX_BYTES).contains(&raw.max_bytes) {
            problems.push(msg!("composition-max-bytes", max = MAX_BYTES).into());
        }
        let format = match raw.format {
            Some(format) => format,
            None => {
                MachineName::new("basic").map_err(|error| vec![Text::plain(error.to_string())])?
            }
        };
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Self {
            format,
            kinds,
            max_parts: raw.max_parts,
            max_depth: raw.max_depth,
            max_bytes: raw.max_bytes,
        })
    }

    /// The settings of `kind`, if the field offers it.
    pub fn kind(&self, kind: &str) -> Option<&KindOptions> {
        self.kinds.get(kind)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn settings_default_to_every_kind_and_refuse_anything_unknown() {
        let defaults = CompositionSettings::parse(&Value::Null).expect("defaults");
        assert_eq!(defaults.format.as_str(), "basic");
        assert_eq!(defaults.kinds.len(), PartKinds.all().len());
        assert_eq!(CompositionSettings::parse(&json!({})), Ok(defaults.clone()));
        let narrow = CompositionSettings::parse(&json!({
            "format": "plain",
            "kinds": { "paragraph": {}, "heading": { "levels": [2] } },
            "max_parts": 10,
        }))
        .expect("valid");
        assert_eq!(narrow.kinds.len(), 2);
        assert!(narrow.kind("image").is_none());
        for bad in [
            json!({ "on_delete": "cascade" }),
            json!({ "kinds": {} }),
            json!({ "kinds": { "script": {} } }),
            json!({ "kinds": { "heading": { "levels": [9] } } }),
            json!({ "max_parts": 0 }),
            json!({ "max_parts": 100_000 }),
            json!({ "max_depth": 9 }),
            json!({ "max_bytes": 10_000_000 }),
            json!({ "format": "Not A Name" }),
            json!("basic"),
        ] {
            assert!(CompositionSettings::parse(&bad).is_err(), "{bad}");
        }
    }
}
