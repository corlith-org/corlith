//! Versions of a design.
//!
//! `design.version` is a whole number. A document of an older version is brought up to
//! [`CURRENT`] each time it is read, by one pure function for each step ([`UPGRADES`]); the new
//! form is stored at the next save, and a stored revision is never rewritten. A document of a
//! newer version (after going back to an older Corlith) is kept as it is: its design is not
//! understood, so nothing of it is drawn (half a page would mislead), its files stay counted as
//! used, and it cannot be saved over ([`may_replace`]).
//!
//! `samples/design-v<n>/` holds documents of each version that must open for ever.

use std::borrow::Cow;

use corlith_core::{Text, msg};
use serde_json::Value;
use uuid::Uuid;

use crate::model::Part;

/// The version this Corlith writes.
pub const CURRENT: u32 = 1;

/// Turns a whole composition of one version into the next. The version itself is set by
/// [`open`].
pub type Upgrade = fn(Value) -> Value;

/// `UPGRADES[n - 1]` turns version `n` into `n + 1`.
pub const UPGRADES: [Upgrade; CURRENT as usize - 1] = [];

/// The version of `design`, if it names one (from 1 up).
pub(crate) fn of_design(design: &Value) -> Option<u32> {
    let version = design.get("version")?.as_u64()?;
    u32::try_from(version).ok().filter(|version| *version > 0)
}

/// Whether `value` is a composition whose design a newer Corlith wrote.
pub fn is_newer(value: &Value) -> bool {
    value
        .get("design")
        .and_then(of_design)
        .is_some_and(|version| version > CURRENT)
}

/// `value` as this version reads it. Nothing when its design has no version.
pub(crate) fn open(value: &Value) -> Option<Cow<'_, Value>> {
    let Some(design) = value.get("design") else {
        return Some(Cow::Borrowed(value));
    };
    let version = of_design(design)?;
    if version > CURRENT {
        return Some(Cow::Owned(known_parts(value)));
    }
    Some(upgrade(value, version, &UPGRADES))
}

/// `value` in the present form of a design; as it is when it has none, or that of a newer version.
pub fn present(value: &Value) -> Value {
    match value.get("design").and_then(of_design) {
        Some(version) if version <= CURRENT => upgrade(value, version, &UPGRADES).into_owned(),
        _ => value.clone(),
    }
}

fn upgrade<'a>(value: &'a Value, version: u32, upgrades: &[Upgrade]) -> Cow<'a, Value> {
    let mut out = Cow::Borrowed(value);
    for (step, upgrade) in upgrades.iter().enumerate().skip(version as usize - 1) {
        let mut next = upgrade(out.into_owned());
        if let Some(design) = next.get_mut("design").and_then(Value::as_object_mut) {
            design.insert("version".to_owned(), Value::from(step + 2));
        }
        out = Cow::Owned(next);
    }
    out
}

/// A document of a newer version with the top-level parts this one knows.
fn known_parts(value: &Value) -> Value {
    let mut out = value.clone();
    if let Some(parts) = out.get_mut("parts").and_then(Value::as_array_mut) {
        parts.retain(|part| serde_json::from_value::<Part>(part.clone()).is_ok());
    }
    out
}

/// Every file the parts of a document of a newer version name, by the keys files have.
pub(crate) fn named_files(value: &Value) -> Vec<Uuid> {
    let id = |value: &Value| value.as_str().and_then(|id| Uuid::parse_str(id).ok());
    let mut out = Vec::new();
    let mut stack: Vec<&Value> = value.get("parts").into_iter().collect();
    while let Some(value) = stack.pop() {
        match value {
            Value::Array(values) => stack.extend(values),
            Value::Object(map) => {
                for (key, value) in map {
                    match key.as_str() {
                        "file" | "picture" | "captions" => out.extend(id(value)),
                        "files" => {
                            out.extend(value.as_array().into_iter().flatten().filter_map(id))
                        }
                        _ => {}
                    }
                    stack.push(value);
                }
            }
            _ => {}
        }
    }
    out
}

/// Why `sent` may not take the place of `stored`: a design of a newer version is never saved
/// over, not even by a value that left it out.
pub fn may_replace(stored: &Value, sent: &Value) -> Result<(), Text> {
    if is_newer(stored) && stored != sent {
        Err(msg!("composition-design-newer").into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{Composition, Design};

    #[test]
    fn upgrades_run_in_order_from_the_stored_version_and_only_when_needed() {
        fn first(mut value: Value) -> Value {
            value["log"] = json!("1");
            value
        }
        fn second(mut value: Value) -> Value {
            value["log"] = json!(format!("{}2", value["log"].as_str().unwrap_or("")));
            value
        }
        let steps: [Upgrade; 2] = [first, second];
        let document = |version: u32| json!({ "parts": [], "design": { "version": version } });
        let from_one = upgrade(&document(1), 1, &steps).into_owned();
        assert_eq!(from_one["log"], "12");
        assert_eq!(from_one["design"]["version"], 3);
        let from_two = upgrade(&document(2), 2, &steps).into_owned();
        assert_eq!(from_two["log"], "2");
        assert_eq!(from_two["design"]["version"], 3);
        let current = document(3);
        assert!(matches!(upgrade(&current, 3, &steps), Cow::Borrowed(_)));
    }

    #[test]
    fn a_newer_design_is_kept_whole_and_never_saved_over() {
        let (file, inside) = (Uuid::now_v7(), Uuid::now_v7());
        let stored = json!({
            "parts": [
                { "kind": "separator", "id": "s" },
                { "kind": "hologram", "id": "h", "layers": [{ "file": inside }] }
            ],
            "design": { "version": CURRENT + 1, "sparkle": [1.5, { "file": file }],
                        "parts": { "s": { "conditions": { "moon": "full" } } } }
        });
        let opened = Composition::from_value(&stored).expect("opens");
        assert_eq!(opened.parts.len(), 1, "what this version knows can be read");
        let design = opened.design.as_ref().expect("kept");
        assert!(matches!(design, Design::Newer(_)));
        assert_eq!(
            serde_json::to_value(design).expect("json"),
            stored["design"]
        );
        assert_eq!(opened.files(), [(file, true)], "its pictures stay in use");
        assert_eq!(named_files(&stored), [inside]);
        assert!(design.has_conditions("s") && !design.has_conditions("h"));

        assert!(is_newer(&stored));
        assert!(may_replace(&stored, &stored).is_ok());
        for sent in [
            json!({ "parts": [] }),
            Value::Null,
            json!({ "parts": stored["parts"] }),
        ] {
            assert!(may_replace(&stored, &sent).is_err(), "{sent}");
        }
        assert!(may_replace(&json!({ "parts": [] }), &Value::Null).is_ok());
    }

    #[test]
    fn versions_are_whole_numbers_from_one() {
        for version in [
            json!(0),
            json!(-1),
            json!(1.0),
            json!("1"),
            Value::Null,
            json!(u64::MAX),
        ] {
            let value = json!({ "parts": [], "design": { "version": version } });
            assert!(Composition::from_value(&value).is_none(), "{version}");
        }
        assert!(Composition::from_value(&json!({ "parts": [], "design": {} })).is_none());
        assert!(Composition::from_value(&json!({ "parts": [], "design": null })).is_none());
    }
}
