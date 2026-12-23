//! What packages exchange with each other: actions one asks of another, filters others
//! answer, and the shapes both sides are held to.
//!
//! Like [`crate::records`] this file is compiled into both the guest SDK and the host, so it
//! may only depend on `serde`, `serde_json` and `std`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::records::{is_name, is_time};
use crate::services::ServiceError;

/// Most packages one call may pass through: the first caller, and two more.
pub const MAX_CALL_DEPTH: usize = 3;
/// Deepest nesting of a [`Shape`], and most fields of it altogether.
pub const MAX_SHAPE_DEPTH: usize = 4;
pub const MAX_SHAPE_FIELDS: usize = 100;
/// Most entries of one list in a payload.
pub const MAX_SHAPE_ITEMS: usize = 1_000;
/// Largest payload or answer, serialized.
pub const MAX_CALL_BYTES: usize = 128 * 1024;
/// Most packages one action may list as callers.
pub const MAX_CALLERS: usize = 32;

type Checked<T = ()> = Result<T, ServiceError>;

/// The type of one plain value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Plain {
    Text,
    Integer,
    Number,
    Boolean,
    /// `YYYY-MM-DDTHH:MM:SSZ`.
    Time,
    /// Any JSON: whoever reads it checks it.
    Json,
}

/// What a payload must look like, as a manifest writes it: `"text"`, a table of fields (a
/// name ending in `?` may be left out), or a list of one shape in brackets.
///
/// ```toml
/// input = { event = "text", seats = "integer", "note?" = "text", lines = [{ sku = "text" }] }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Shape {
    Plain(Plain),
    Fields(BTreeMap<String, Shape>),
    List(Vec<Shape>),
}

/// No fields.
impl Default for Shape {
    fn default() -> Self {
        Self::Fields(BTreeMap::new())
    }
}

impl Shape {
    /// What is wrong with the declaration, for the manifest check.
    pub fn problem(&self) -> Option<String> {
        let mut fields = 0;
        let problem = self.problem_at(1, &mut fields);
        problem.or_else(|| {
            (fields > MAX_SHAPE_FIELDS).then(|| format!("at most {MAX_SHAPE_FIELDS} fields"))
        })
    }

    fn problem_at(&self, depth: usize, count: &mut usize) -> Option<String> {
        if depth > MAX_SHAPE_DEPTH {
            return Some(format!("nested deeper than {MAX_SHAPE_DEPTH} levels"));
        }
        match self {
            Self::Plain(_) => None,
            Self::List(shapes) => match shapes.as_slice() {
                [shape] => shape.problem_at(depth + 1, count),
                _ => Some("a list names the one shape of its entries".to_owned()),
            },
            Self::Fields(fields) => {
                *count += fields.len();
                let mut seen = BTreeSet::new();
                fields.iter().find_map(|(key, shape)| {
                    let name = key.strip_suffix('?').unwrap_or(key);
                    if !is_name(name) || !seen.insert(name) {
                        return Some(format!("`{key}` is not a field name, or is there twice"));
                    }
                    shape.problem_at(depth + 1, count)
                })
            }
        }
    }

    /// Whether `value` has exactly this shape: nothing missing, nothing more. `what` names it
    /// in the error.
    pub fn check(&self, what: &str, value: &Value) -> Checked {
        if value.to_string().len() > MAX_CALL_BYTES {
            return Err(ServiceError::too_large(format!(
                "{what} is at most {MAX_CALL_BYTES} bytes"
            )));
        }
        self.check_at(what, value)
    }

    fn check_at(&self, at: &str, value: &Value) -> Checked {
        let refuse = |why: &str| Err(ServiceError::invalid(format!("{at}: {why}")));
        match (self, value) {
            (Self::Plain(plain), value) => {
                let fits = match plain {
                    Plain::Text => value.is_string(),
                    Plain::Integer => value.as_i64().is_some(),
                    Plain::Number => value.is_number(),
                    Plain::Boolean => value.is_boolean(),
                    Plain::Time => value.as_str().is_some_and(is_time),
                    Plain::Json => true,
                };
                if fits {
                    Ok(())
                } else {
                    refuse("another type is declared")
                }
            }
            (Self::List(shapes), Value::Array(items)) => {
                if items.len() > MAX_SHAPE_ITEMS {
                    return refuse("too many entries");
                }
                let Some(shape) = shapes.first() else {
                    return refuse("no shape is declared");
                };
                items.iter().try_for_each(|item| shape.check_at(at, item))
            }
            (Self::Fields(fields), Value::Object(object)) => {
                let mut known = 0;
                for (key, shape) in fields {
                    let name = key.strip_suffix('?').unwrap_or(key);
                    match object.get(name) {
                        Some(value) => {
                            known += 1;
                            shape.check_at(&format!("{at}.{name}"), value)?;
                        }
                        None if key.ends_with('?') => {}
                        None => return refuse(&format!("`{name}` is missing")),
                    }
                }
                if known == object.len() {
                    Ok(())
                } else {
                    refuse("it has fields that are not declared")
                }
            }
            _ => refuse("another type is declared"),
        }
    }
}

/// Who may ask for an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Callers {
    /// Every package that holds `package:call:<id>`.
    Any(Any),
    /// These packages. An empty list: only the host itself (a panel, a card, a list action).
    These(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Any {
    Any,
}

impl Default for Callers {
    fn default() -> Self {
        Self::These(Vec::new())
    }
}

impl Callers {
    pub fn include(&self, package: &str) -> bool {
        match self {
            Self::Any(_) => true,
            Self::These(packages) => packages.iter().any(|listed| listed == package),
        }
    }
}

/// One `[[actions]]` entry: something the package does when asked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionSpec {
    pub name: String,
    #[serde(default)]
    pub callers: Callers,
    #[serde(default)]
    pub input: Shape,
    #[serde(default)]
    pub output: Shape,
}

/// One `[[filters]]` entry: a value of this package that others may change, in turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilterSpec {
    pub name: String,
    /// What a handler is given, and what it answers with.
    pub input: Shape,
    pub output: Shape,
}

/// What `handle-action` is called with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionCall {
    pub from: CallFrom,
    pub payload: Value,
}

/// Who asks. The host writes it; nothing a caller sends can.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CallFrom {
    /// Another package, for one of `[[actions]]`.
    Package { id: String },
    /// Another package, for one of its filters (`[[filter_handlers]]`).
    Filter { id: String },
    /// The host, for something the manifest declares that names the action.
    Host { feature: HostFeature },
}

/// What of the host asks for an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostFeature {
    /// A guest signed in: `guest_moved`.
    GuestMoved,
    Panel,
    Card,
    ListColumn,
    ListAction,
}

/// One package that answers a filter, in the order the host calls them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterHandler {
    pub package: String,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn shape() -> Shape {
        serde_json::from_value(json!({
            "event": "text", "seats": "integer", "note?": "text", "at?": "time",
            "lines": [{"sku": "text", "price": "number"}],
        }))
        .expect("shape")
    }

    #[test]
    fn payloads_have_exactly_the_declared_shape() {
        let shape = shape();
        assert_eq!(shape.problem(), None);
        let good = json!({"event": "e", "seats": 2, "lines": [{"sku": "a", "price": 1.5}]});
        shape.check("the payload", &good).expect("fits");
        for (what, change) in [
            ("missing", json!({"event": "e", "lines": []})),
            (
                "more",
                json!({"event": "e", "seats": 1, "lines": [], "admin": true}),
            ),
            ("type", json!({"event": "e", "seats": "1", "lines": []})),
            ("fraction", json!({"event": "e", "seats": 1.5, "lines": []})),
            (
                "null",
                json!({"event": "e", "seats": 1, "note": null, "lines": []}),
            ),
            (
                "time",
                json!({"event": "e", "seats": 1, "at": "soon", "lines": []}),
            ),
            (
                "nested",
                json!({"event": "e", "seats": 1, "lines": [{"sku": "a"}]}),
            ),
            ("list", json!({"event": "e", "seats": 1, "lines": {}})),
            ("scalar", json!("e")),
        ] {
            let error = shape.check("the payload", &change).expect_err(what);
            assert_eq!(error.code, "invalid", "{what}");
        }
        let large = json!({"event": "x".repeat(MAX_CALL_BYTES), "seats": 1, "lines": []});
        assert_eq!(
            shape.check("it", &large).expect_err("large").code,
            "too_large"
        );
        Shape::default().check("it", &json!({})).expect("nothing");
        assert!(Shape::default().check("it", &json!({"a": 1})).is_err());
    }

    #[test]
    fn declarations_are_checked() {
        for bad in [
            json!({"A": "text"}),
            json!({"a": "text", "a?": "text"}),
            json!(["text", "text"]),
            json!([]),
            json!({"a": {"b": {"c": {"d": "text"}}}}),
        ] {
            let shape: Shape = serde_json::from_value(bad.clone()).expect("parses");
            assert!(shape.problem().is_some(), "{bad}");
        }
        assert!(serde_json::from_value::<Shape>(json!("html")).is_err());
        let many: BTreeMap<String, Shape> = (0..=MAX_SHAPE_FIELDS)
            .map(|n| (format!("f{n}"), Shape::Plain(Plain::Text)))
            .collect();
        assert!(Shape::Fields(many).problem().is_some());
    }

    #[test]
    fn callers_are_named_or_any() {
        let callers = |value: Value| serde_json::from_value::<Callers>(value);
        assert!(callers(json!("any")).expect("any").include("tickets"));
        let these = callers(json!(["tickets"])).expect("list");
        assert!(these.include("tickets") && !these.include("ticket"));
        assert!(!Callers::default().include("tickets"));
        assert!(callers(json!("tickets")).is_err());
    }
}
