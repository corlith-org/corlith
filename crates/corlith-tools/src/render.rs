//! A tool's output for the command line, in the format asked (`--format`), limited to the
//! fields asked (`--fields`): one implementation for every tool command.

use corlith_core::{Error, Result};
use serde_json::{Map, Value};

/// How a command prints its output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Format {
    /// Lines for a person ([`crate::Tool::text`]): the default.
    #[default]
    Text,
    /// Aligned columns: the rows the tool names, else one line per member.
    Table,
    Json,
    Yaml,
}

impl Format {
    pub const ALL: [Self; 4] = [Self::Text, Self::Table, Self::Json, Self::Yaml];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Table => "table",
            Self::Json => "json",
            Self::Yaml => "yaml",
        }
    }
}

/// The error key of a `--fields` entry the output does not have.
pub const FIELDS_FIELD: &str = "fields";

/// Keep only `fields` of `object` (in the order asked); an unknown one is an error.
fn select(object: &Map<String, Value>, fields: &[String]) -> Result<Map<String, Value>> {
    fields
        .iter()
        .map(|field| {
            object
                .get(field)
                .map(|value| (field.clone(), value.clone()))
                .ok_or_else(|| {
                    Error::invalid(
                        FIELDS_FIELD,
                        corlith_core::Text::plain(format!(
                            "`{field}` is not a field of this output (it has: {})",
                            object.keys().cloned().collect::<Vec<_>>().join(", ")
                        )),
                    )
                })
        })
        .collect()
}

/// `output` limited to `fields`: those of each row of `rows` when the tool names its rows,
/// else those of the output itself. No fields: everything.
pub fn limit(output: &Value, rows: Option<&str>, fields: &[String]) -> Result<Value> {
    if fields.is_empty() {
        return Ok(output.clone());
    }
    if let Some(rows) = rows
        && let Some(Value::Array(items)) = output.get(rows)
    {
        let mut limited = output.clone();
        let mut selected = Vec::with_capacity(items.len());
        for item in items {
            match item {
                Value::Object(object) => selected.push(Value::Object(select(object, fields)?)),
                other => selected.push(other.clone()),
            }
        }
        limited[rows] = Value::Array(selected);
        return Ok(limited);
    }
    match output {
        Value::Object(object) => Ok(Value::Object(select(object, fields)?)),
        other => Ok(other.clone()),
    }
}

/// One `--filter`: rows whose `field` is `text`, or with `~` has it in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    field: String,
    text: String,
    within: bool,
}

/// The error key of a `--filter` that does not parse or names no field.
pub const FILTER_FIELD: &str = "filter";

impl Filter {
    /// `field=text` (exactly) or `field~text` (somewhere in it, whatever the case).
    pub fn parse(given: &str) -> Result<Self> {
        let at = given.find(['=', '~']).filter(|at| *at > 0);
        let Some((field, rest)) = at.map(|at| given.split_at(at)) else {
            return Err(Error::invalid(
                FILTER_FIELD,
                corlith_core::Text::plain(format!("`{given}` is not `field=text` or `field~text`")),
            ));
        };
        Ok(Self {
            field: field.trim().to_owned(),
            text: rest.get(1..).unwrap_or_default().to_owned(),
            within: rest.starts_with('~'),
        })
    }

    /// Whether `value` matches: any member of a list does.
    fn admits(&self, value: &Value) -> bool {
        let text = match value {
            Value::Array(items) => return items.iter().any(|item| self.admits(item)),
            Value::Null => String::new(),
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        if self.within {
            text.to_lowercase().contains(&self.text.to_lowercase())
        } else {
            text == self.text
        }
    }
}

/// `output` with only the rows of `rows` that match every one of `filters`; a filter on a field
/// the rows do not have is an error.
pub fn matching(output: &Value, rows: &str, filters: &[Filter]) -> Result<Value> {
    let mut left = output.clone();
    let Some(Value::Array(items)) = left.get_mut(rows) else {
        return Ok(left);
    };
    for filter in filters {
        if let Some(Value::Object(row)) = items.first()
            && !row.contains_key(&filter.field)
        {
            return Err(Error::invalid(
                FILTER_FIELD,
                corlith_core::Text::plain(format!(
                    "`{}` is not a field of a row (it has: {})",
                    filter.field,
                    row.keys().cloned().collect::<Vec<_>>().join(", ")
                )),
            ));
        }
        items.retain(|item| {
            item.get(&filter.field)
                .is_some_and(|value| filter.admits(value))
        });
    }
    Ok(left)
}

/// Whether `c` could steer a terminal or reorder what it shows: a control character (C0,
/// DEL, C1 — the escape sequences start with one), a bidirectional formatting character or
/// mark, or a line or paragraph separator (which can break a table row on some terminals).
fn steers(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
        )
}

/// `text` safe to print on a terminal (thirty-seventh review AD11): every character that
/// [`steers`] it written as its escape (`\u{1b}`), so stored text — a role's label, a
/// username, a job's error — cannot send escape sequences to whoever runs the command.
pub fn printable(text: &str) -> String {
    if !text.chars().any(steers) {
        return text.to_owned();
    }
    text.chars()
        .map(|c| {
            if steers(c) {
                c.escape_unicode().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// `text` of several lines, each [`printable`].
pub fn printable_text(text: &str) -> String {
    text.lines().map(printable).collect::<Vec<_>>().join("\n")
}

/// `json` with the characters that [`steers`] a terminal and JSON leaves as they are (DEL,
/// C1, bidirectional formatting) escaped as `\uXXXX`: they occur only inside strings, where
/// the escape reads back as the same character.
pub fn printable_json(json: &str) -> String {
    json.chars()
        .map(|c| {
            if steers(c) && !matches!(c, '\n' | '\r' | '\t') {
                format!("\\u{:04x}", u32::from(c))
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// `value` as pretty JSON, [`printable_json`].
fn json(value: &Value) -> Result<String> {
    Ok(printable_json(
        &serde_json::to_string_pretty(value).map_err(Error::internal)?,
    ))
}

/// A cell: strings as they are (made [`printable`]), lists joined by `, `, nothing as empty,
/// the rest as JSON.
fn cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => printable(text),
        Value::Array(items) => items.iter().map(cell).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// Columns aligned on the widest cell, a header first.
fn columns(header: &[String], rows: &[Vec<String>]) -> String {
    let widths: Vec<usize> = (0..header.len())
        .map(|column| {
            std::iter::once(&header[column])
                .chain(rows.iter().filter_map(|row| row.get(column)))
                .map(|text| text.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: &[String]| {
        cells
            .iter()
            .zip(&widths)
            .map(|(text, width)| format!("{text:<width$}"))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_owned()
    };
    let mut out = vec![line(header)];
    out.extend(rows.iter().map(|row| line(row)));
    out.join("\n")
}

/// `output` as a table: its rows (`rows`) with one column per member of the first, else one
/// line per member.
fn table(output: &Value, rows: Option<&str>) -> String {
    if let Some(rows) = rows
        && let Some(Value::Array(items)) = output.get(rows)
    {
        let header: Vec<String> = match items.first() {
            Some(Value::Object(first)) => first.keys().cloned().collect(),
            _ => vec![rows.to_owned()],
        };
        let cells: Vec<Vec<String>> = items
            .iter()
            .map(|item| match item {
                Value::Object(object) => header
                    .iter()
                    .map(|key| object.get(key).map(cell).unwrap_or_default())
                    .collect(),
                other => vec![cell(other)],
            })
            .collect();
        return columns(&header, &cells);
    }
    match output {
        Value::Object(object) => {
            let cells: Vec<Vec<String>> = object
                .iter()
                .map(|(key, value)| vec![key.clone(), cell(value)])
                .collect();
            columns(&["field".to_owned(), "value".to_owned()], &cells)
        }
        other => cell(other),
    }
}

/// `output` in `format`, limited to `fields` (`text` is the tool's own lines, which `fields`
/// does not limit: ask for another format to choose fields).
pub fn render(
    output: &Value,
    text: &[String],
    format: Format,
    rows: Option<&str>,
    fields: &[String],
) -> Result<String> {
    let limited = limit(output, rows, fields)?;
    Ok(match format {
        Format::Text if fields.is_empty() => text
            .iter()
            .map(|line| printable(line))
            .collect::<Vec<_>>()
            .join("\n"),
        Format::Text | Format::Table => table(&limited, rows),
        Format::Json => json(&limited)?,
        Format::Yaml => {
            let yaml = serde_yaml_ng::to_string(&limited)
                .map_err(Error::internal)?
                .trim_end()
                .to_owned();
            // The emitter escapes control characters but writes a bidirectional formatting
            // character as it is: then the output is the escaped JSON, which is YAML too and
            // reads back the same.
            if yaml.chars().any(|c| steers(c) && c != '\n') {
                json(&limited)?
            } else {
                yaml
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn roles() -> Value {
        json!({ "roles": [
            { "label": "Editor", "name": "editor", "permissions": ["a", "b"] },
            { "label": "Administrator", "name": "administrator", "permissions": [] },
        ] })
    }

    #[test]
    fn rows_are_filtered_by_what_their_fields_say() {
        let left = |given: &[&str]| {
            let filters: Vec<Filter> = given
                .iter()
                .map(|filter| Filter::parse(filter).expect("parses"))
                .collect();
            matching(&roles(), "roles", &filters).map(|output| {
                output["roles"]
                    .as_array()
                    .expect("rows")
                    .iter()
                    .map(|row| row["name"].as_str().unwrap_or_default().to_owned())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(left(&["name=editor"]).expect("rows"), ["editor"]);
        assert_eq!(left(&["name~IT"]).expect("rows"), ["editor"]);
        assert_eq!(left(&["permissions=b"]).expect("rows"), ["editor"]);
        assert_eq!(left(&["label~o"]).expect("rows").len(), 2);
        assert!(
            left(&["label~o", "name=x"]).expect("rows").is_empty(),
            "every condition holds"
        );
        assert!(left(&["nope=1"]).is_err());
        for wrong in ["name", "", "=x", "~x"] {
            assert!(Filter::parse(wrong).is_err(), "{wrong}");
        }
        assert_eq!(
            Filter::parse("a=b~c").expect("parses"),
            Filter {
                field: "a".to_owned(),
                text: "b~c".to_owned(),
                within: false
            }
        );
    }

    #[test]
    fn every_format_shows_the_same_output() {
        let text = vec!["two roles".to_owned()];
        let rows = Some("roles");
        assert_eq!(
            render(&roles(), &text, Format::Text, rows, &[]).expect("text"),
            "two roles"
        );
        assert_eq!(
            render(&roles(), &text, Format::Table, rows, &[]).expect("table"),
            "label          name           permissions\n\
             Editor         editor         a, b\n\
             Administrator  administrator"
        );
        let json: Value =
            serde_json::from_str(&render(&roles(), &text, Format::Json, rows, &[]).expect("json"))
                .expect("parses");
        assert_eq!(json, roles());
        let yaml: Value =
            serde_yaml_ng::from_str(&render(&roles(), &text, Format::Yaml, rows, &[]).expect("y"))
                .expect("parses");
        assert_eq!(yaml, roles());
    }

    /// Thirty-seventh review AD11: stored text cannot steer the terminal of whoever prints it,
    /// in any format; the structured formats still read back exactly.
    /// Thirty-eighth review AE10: the Arabic letter mark (a bidirectional mark) and the line and
    /// paragraph separators, which can break a table row on some terminals, are escaped too.
    #[test]
    fn bidirectional_marks_and_separators_are_escaped() {
        for c in ['\u{061c}', '\u{2028}', '\u{2029}'] {
            let text = format!("a{c}b");
            let shown = printable(&text);
            assert!(!shown.contains(c), "{c:?}: {shown}");
            assert_eq!(shown, format!("a{}b", c.escape_unicode()));
            let json = printable_json(&serde_json::to_string(&text).expect("JSON"));
            assert!(!json.contains(c), "{c:?}: {json}");
            assert_eq!(serde_json::from_str::<String>(&json).expect("JSON"), text);
        }
    }

    #[test]
    fn stored_text_cannot_send_escape_sequences_to_a_terminal() {
        let hostile = "Editor\u{1b}]0;owned\u{7}\u{1b}[2J\u{9b}31m\u{7f}\u{202e}txt.exe\r\nroot";
        let output = json!({ "roles": [{ "label": hostile, "name": "editor" }] });
        let text = vec![format!("editor ({hostile})")];
        for format in Format::ALL {
            let printed = render(&output, &text, format, Some("roles"), &[]).expect("rendered");
            assert!(
                !printed.chars().any(|c| steers(c) && c != '\n'),
                "{format:?}: {printed:?}"
            );
            match format {
                Format::Json => assert_eq!(
                    serde_json::from_str::<Value>(&printed).expect("JSON"),
                    output
                ),
                Format::Yaml => assert_eq!(
                    serde_yaml_ng::from_str::<Value>(&printed).expect("YAML"),
                    output
                ),
                Format::Text | Format::Table => {
                    assert!(printed.contains("\\u{1b}"), "{format:?}: {printed}");
                    assert_eq!(
                        printed.lines().count(),
                        if format == Format::Text { 1 } else { 2 }
                    );
                }
            }
        }
    }

    #[test]
    fn fields_limit_rows_or_members_and_an_unknown_one_is_refused() {
        let fields = vec!["label".to_owned(), "name".to_owned()];
        assert_eq!(
            limit(&roles(), Some("roles"), &fields).expect("limited"),
            json!({ "roles": [
                { "label": "Editor", "name": "editor" },
                { "label": "Administrator", "name": "administrator" },
            ] })
        );
        assert_eq!(
            render(
                &roles(),
                &[],
                Format::Text,
                Some("roles"),
                &["name".to_owned()]
            )
            .expect("a table"),
            "name\neditor\nadministrator"
        );
        let status = json!({ "database": "sqlite", "version": "1" });
        assert_eq!(
            limit(&status, None, &["database".to_owned()]).expect("limited"),
            json!({ "database": "sqlite" })
        );
        assert_eq!(
            render(&status, &[], Format::Table, None, &[]).expect("table"),
            "field     value\ndatabase  sqlite\nversion   1"
        );
        let error = limit(&status, None, &["nope".to_owned()]).expect_err("unknown");
        assert!(
            matches!(&error, Error::Validation(errors) if !errors.get(FIELDS_FIELD).is_empty())
        );
    }
}
