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
//! * `design` (default `false`): whether values may hold a design and the kinds only designs have
//!   ([`PartKinds::designed`]). It raises the limits a field may set to
//!   [`MAX_DESIGNED_DEPTH`] and [`MAX_DESIGNED_BYTES`], and makes the highest limits, every kind
//!   and every heading level (0 included) the defaults.
//! * `max_parts` (≤ [`MAX_PARTS`]), `max_depth` (≤ [`MAX_DEPTH`]), `max_bytes`
//!   (≤ [`MAX_BYTES`]).
//!
//! A composition's embedded items are never protected from deletion by being embedded (an
//! author could otherwise pin anyone's item): deleting one leaves the embed dangling, and it is
//! shown as unavailable (removed when rendered). There is no `on_delete` setting.

use std::collections::BTreeMap;

use corlith_core::{Identifier, Text, msg};
use serde::Deserialize;
use serde_json::Value;

use crate::kinds::{KindOptions, PartKinds};
use crate::{MAX_BYTES, MAX_DEPTH, MAX_DESIGNED_BYTES, MAX_DESIGNED_DEPTH, MAX_PARTS};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    format: Option<Identifier>,
    #[serde(default)]
    kinds: Option<BTreeMap<String, Value>>,
    #[serde(default)]
    design: bool,
    #[serde(default)]
    max_parts: Option<u32>,
    #[serde(default)]
    max_depth: Option<u8>,
    #[serde(default)]
    max_bytes: Option<u32>,
}

/// The defaults of a field without a design.
const DEFAULT_PARTS: u32 = 200;
const DEFAULT_DEPTH: u8 = 3;
const DEFAULT_BYTES: u32 = 256 * 1024;

/// Parsed and checked settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositionSettings {
    pub format: Identifier,
    /// The kinds offered, each with its settings.
    pub kinds: BTreeMap<String, KindOptions>,
    /// Whether values may hold a design.
    pub design: bool,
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
                let designed = registry.designed().iter().filter(|_| raw.design);
                for kind in registry.all().iter().chain(designed) {
                    if let Ok(options) = registry.options(kind.name, &Value::Null, raw.design) {
                        kinds.insert(kind.name.to_owned(), options);
                    }
                }
            }
            Some(chosen) => {
                if chosen.is_empty() {
                    problems.push(msg!("composition-kinds-empty").into());
                }
                for (name, options) in chosen {
                    match registry.options(&name, &options, raw.design) {
                        Ok(options) => {
                            kinds.insert(name, options);
                        }
                        Err(found) => problems.extend(found),
                    }
                }
            }
        }
        let (depth, bytes) = if raw.design {
            (MAX_DESIGNED_DEPTH, MAX_DESIGNED_BYTES)
        } else {
            (MAX_DEPTH, MAX_BYTES)
        };
        let or = |ordinary: u32, designed: u32| if raw.design { designed } else { ordinary };
        let max_parts = raw.max_parts.unwrap_or(or(DEFAULT_PARTS, MAX_PARTS));
        let max_depth = raw
            .max_depth
            .unwrap_or(if raw.design { depth } else { DEFAULT_DEPTH });
        let max_bytes = raw.max_bytes.unwrap_or(or(DEFAULT_BYTES, bytes));
        if !(1..=MAX_PARTS).contains(&max_parts) {
            problems.push(msg!("composition-max-parts", max = MAX_PARTS).into());
        }
        if !(1..=depth).contains(&max_depth) {
            problems.push(msg!("composition-max-depth", max = depth).into());
        }
        if !(1024..=bytes).contains(&max_bytes) {
            problems.push(msg!("composition-max-bytes", max = bytes).into());
        }
        let format = match raw.format {
            Some(format) => format,
            None => {
                Identifier::new("basic").map_err(|error| vec![Text::plain(error.to_string())])?
            }
        };
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Self {
            format,
            kinds,
            design: raw.design,
            max_parts,
            max_depth,
            max_bytes,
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
            json!({ "max_parts": null, "max_depth": 5 }),
            json!({ "max_bytes": 512 * 1024 + 1 }),
            json!({ "kinds": { "box": {} } }),
            json!({ "design": "yes" }),
            json!({ "design": true, "max_parts": 1001 }),
            json!({ "design": true, "max_depth": 9 }),
            json!({ "design": true, "max_bytes": 768 * 1024 + 1 }),
            json!({ "design": true, "kinds": { "script": {} } }),
            json!({ "design": true, "kinds": { "box": { "class": "x" } } }),
            json!({ "design": true, "kinds": { "heading": { "levels": [7] } } }),
            json!({ "format": "Not A Name" }),
            json!("basic"),
        ] {
            assert!(CompositionSettings::parse(&bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn a_design_adds_kinds_and_raises_the_limits() {
        assert_eq!(
            CompositionSettings::parse(&json!({ "max_depth": 4, "max_bytes": 512 * 1024 }))
                .map(|settings| (settings.design, settings.max_depth, settings.max_bytes)),
            Ok((false, 4, 512 * 1024))
        );
        let designed = CompositionSettings::parse(&json!({ "design": true })).expect("valid");
        assert!(designed.design);
        assert_eq!(
            (designed.max_parts, designed.max_depth, designed.max_bytes),
            (1000, 8, 768 * 1024)
        );
        assert_eq!(
            designed.kinds.len(),
            PartKinds.all().len() + PartKinds.designed().len()
        );
        let Some(KindOptions::Heading(heading)) = designed.kind("heading") else {
            panic!("headings are offered")
        };
        assert!(heading.levels.iter().copied().eq(0..=6));
        let off = json!({ "design": false });
        assert_eq!(
            CompositionSettings::parse(&off),
            CompositionSettings::parse(&Value::Null)
        );
    }
}
