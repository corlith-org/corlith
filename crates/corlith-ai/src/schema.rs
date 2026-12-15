//! Strict validation of model output against the JSON Schema subset this crate's tools use:
//! `type` (`object`, `array`, `string`, `integer`, `number`, `boolean`, `null`),
//! `properties`, `required`, `additionalProperties: false`, `items` and `enum`.
//!
//! Hosted APIs with strict tool use guarantee these constraints, but self-hosted servers
//! and the prompted-JSON fallback do not, so every tool input is checked here before it is
//! used. Any keyword outside the subset makes the schema itself an error, so a schema can
//! never be silently weaker than it reads.

use serde_json::Value;

/// Keywords understood by [`validate`]. `description` is documentation only.
const KNOWN: &[&str] = &[
    "type",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "enum",
    "description",
];

/// Every way `value` breaks `schema`, as `"<path>: <problem>"` lines (`$` is the root).
/// Empty when it conforms.
pub(crate) fn validate(schema: &Value, value: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    check(schema, value, "$", &mut problems);
    problems
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn check(schema: &Value, value: &Value, path: &str, problems: &mut Vec<String>) {
    let Some(schema) = schema.as_object() else {
        problems.push(format!("{path}: the schema is not an object"));
        return;
    };
    if let Some(unknown) = schema.keys().find(|key| !KNOWN.contains(&key.as_str())) {
        problems.push(format!("{path}: unsupported schema keyword {unknown:?}"));
        return;
    }
    if let Some(expected) = schema.get("type").and_then(Value::as_str) {
        let actual = type_name(value);
        let matches = actual == expected || (expected == "number" && actual == "integer");
        if !matches {
            problems.push(format!("{path}: expected {expected}, got {actual}"));
            return;
        }
    }
    if let Some(options) = schema.get("enum").and_then(Value::as_array)
        && !options.contains(value)
    {
        problems.push(format!(
            "{path}: must be one of {}",
            Value::Array(options.clone())
        ));
    }
    match value {
        Value::Object(object) => {
            let properties = schema.get("properties").and_then(Value::as_object);
            if let Some(required) = schema.get("required").and_then(Value::as_array) {
                for name in required.iter().filter_map(Value::as_str) {
                    if !object.contains_key(name) {
                        problems.push(format!("{path}: missing required field {name:?}"));
                    }
                }
            }
            let closed = schema.get("additionalProperties") == Some(&Value::Bool(false));
            for (key, item) in object {
                match properties.and_then(|properties| properties.get(key)) {
                    Some(property) => check(property, item, &format!("{path}.{key}"), problems),
                    None if closed => {
                        problems.push(format!("{path}: unexpected field {key:?}"));
                    }
                    None => {}
                }
            }
        }
        Value::Array(items) => {
            if let Some(item_schema) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    check(item_schema, item, &format!("{path}[{index}]"), problems);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["name", "files"],
            "properties": {
                "name": {"type": "string", "description": "d"},
                "count": {"type": "integer"},
                "ratio": {"type": "number"},
                "flag": {"type": "boolean"},
                "mode": {"enum": ["a", "b"]},
                "files": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["path"],
                        "properties": {"path": {"type": "string"}}
                    }
                }
            }
        })
    }

    #[test]
    fn accepts_conforming_values() {
        let value = json!({
            "name": "x", "count": 2, "ratio": 2, "flag": true, "mode": "a",
            "files": [{"path": "a.rs"}]
        });
        assert_eq!(validate(&schema(), &value), Vec::<String>::new());
        assert!(validate(&json!({"type": "null"}), &Value::Null).is_empty());
        assert!(
            validate(&json!({}), &json!({"anything": 1})).is_empty(),
            "open object"
        );
        assert!(validate(&json!({"type": "number"}), &json!(1.5)).is_empty());
    }

    #[test]
    fn reports_every_problem_with_its_path() {
        let value = json!({
            "count": 1.5, "flag": "yes", "mode": "c", "extra": 1,
            "files": [{"path": 3}, {"other": true}]
        });
        let problems = validate(&schema(), &value);
        for needle in [
            "$: missing required field \"name\"",
            "$.count: expected integer, got number",
            "$.flag: expected boolean, got string",
            "$.mode: must be one of [\"a\",\"b\"]",
            "$: unexpected field \"extra\"",
            "$.files[0].path: expected string, got integer",
            "$.files[1]: missing required field \"path\"",
            "$.files[1]: unexpected field \"other\"",
        ] {
            assert!(
                problems.iter().any(|p| p == needle),
                "{needle}: {problems:?}"
            );
        }
        assert_eq!(
            validate(&schema(), &json!("text")),
            ["$: expected object, got string"]
        );
        assert_eq!(
            validate(&json!({"type": "array"}), &Value::Null),
            ["$: expected array, got null"]
        );
    }

    #[test]
    fn unsupported_schemas_fail_closed() {
        assert_eq!(
            validate(&json!({"type": "string", "pattern": "x"}), &json!("x")),
            ["$: unsupported schema keyword \"pattern\""]
        );
        assert_eq!(
            validate(&json!(true), &json!("x")),
            ["$: the schema is not an object"]
        );
    }
}
