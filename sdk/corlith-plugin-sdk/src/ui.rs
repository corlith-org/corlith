//! Declarative UI documents.
//!
//! Plugins never ship JavaScript. A plugin route that wants to show something in the admin
//! returns a [`UiDocument`] with content type [`UI_CONTENT_TYPE`]; one generic frontend page
//! renders it. All text is plain text (the renderer escapes it) and every link or form
//! action must stay inside the plugin's own mount (`/plugins/<id>/`).
//!
//! This file is the single definition of the format. It is compiled into both the guest SDK
//! (`corlith-plugin-sdk`) and the host (`corlith-plugin`, via `#[path]`), so it may only
//! depend on `serde` and `std`.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Content type of a response body holding a [`UiDocument`].
pub const UI_CONTENT_TYPE: &str = "application/vnd.corlith.ui+json";
/// The document format version this code understands.
pub const UI_VERSION: u32 = 1;
/// Largest accepted serialized document.
pub const MAX_DOCUMENT_BYTES: usize = 256 * 1024;
/// Deepest accepted nesting of [`UiNode::Section`]s.
pub const MAX_DEPTH: usize = 8;
/// Budget for nodes plus table cells, key/value items, form fields and select options.
pub const MAX_ELEMENTS: usize = 5_000;
/// Longest accepted single text value.
pub const MAX_TEXT_LEN: usize = 10_000;
/// Longest accepted link or form action.
pub const MAX_HREF_LEN: usize = 2_048;

/// A complete page of declarative UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiDocument {
    /// Always [`UI_VERSION`].
    pub version: u32,
    pub title: String,
    #[serde(default)]
    pub body: Vec<UiNode>,
}

/// One block of a [`UiDocument`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum UiNode {
    /// `level` 1–6.
    Heading {
        level: u8,
        text: String,
    },
    Text {
        text: String,
    },
    KeyValue {
        items: Vec<KeyValue>,
    },
    /// Every row has exactly one cell per column.
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
    /// `href` is relative to the plugin mount, or an absolute path inside it.
    Link {
        text: String,
        href: String,
    },
    Form(Form),
    /// Groups children; the only node that nests.
    Section {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        children: Vec<UiNode>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyValue {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// A form that submits to one of the plugin's own routes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Form {
    /// Relative to the plugin mount, like [`UiNode::Link::href`].
    pub action: String,
    #[serde(default)]
    pub method: FormMethod,
    pub fields: Vec<FormField>,
    pub submit_label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum FormMethod {
    Get,
    #[default]
    Post,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormField {
    /// Lowercase letter first, then lowercase letters, digits or `_`; unique in the form.
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub required: bool,
    pub input: Input,
}

/// The typed input of a [`FormField`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    Text {
        #[serde(default)]
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_length: Option<u32>,
    },
    Textarea {
        #[serde(default)]
        value: String,
    },
    Number {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
    },
    Checkbox {
        #[serde(default)]
        checked: bool,
    },
    Select {
        options: Vec<SelectOption>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    Email {
        #[serde(default)]
        value: String,
    },
    Url {
        #[serde(default)]
        value: String,
    },
    Hidden {
        value: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

/// One problem found by [`UiDocument::validate`]; `path` locates it (`body[2].rows[0]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiError {
    pub path: String,
    pub message: String,
}

impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl UiDocument {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            version: UI_VERSION,
            title: title.into(),
            body: Vec::new(),
        }
    }

    /// Append a node (builder style).
    pub fn push(mut self, node: UiNode) -> Self {
        self.body.push(node);
        self
    }

    /// Parse and validate a serialized document for a plugin mounted at `mount`
    /// (e.g. `/plugins/hello/`).
    pub fn parse(bytes: &[u8], mount: &str) -> Result<Self, Vec<UiError>> {
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(vec![UiError::new(
                "",
                format!("document exceeds {MAX_DOCUMENT_BYTES} bytes"),
            )]);
        }
        let document: Self = serde_json::from_slice(bytes)
            .map_err(|error| vec![UiError::new("", format!("malformed document: {error}"))])?;
        document.validate(mount)?;
        Ok(document)
    }

    /// Check version, nesting depth, size budgets, form field names and that every link
    /// and form action stays inside `mount`.
    pub fn validate(&self, mount: &str) -> Result<(), Vec<UiError>> {
        let mut checker = Checker {
            mount,
            errors: Vec::new(),
            elements: 0,
        };
        if self.version != UI_VERSION {
            checker.error(
                "version",
                format!(
                    "unsupported version {} (expected {UI_VERSION})",
                    self.version
                ),
            );
        }
        checker.text("title", &self.title);
        checker.nodes("body", &self.body, 1);
        if checker.elements > MAX_ELEMENTS {
            checker.error(
                "",
                format!("document has more than {MAX_ELEMENTS} elements"),
            );
        }
        if checker.errors.is_empty() {
            Ok(())
        } else {
            Err(checker.errors)
        }
    }
}

impl UiNode {
    pub fn heading(level: u8, text: impl Into<String>) -> Self {
        Self::Heading {
            level,
            text: text.into(),
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn notice(level: NoticeLevel, text: impl Into<String>) -> Self {
        Self::Notice {
            level,
            text: text.into(),
        }
    }

    pub fn link(text: impl Into<String>, href: impl Into<String>) -> Self {
        Self::Link {
            text: text.into(),
            href: href.into(),
        }
    }

    pub fn key_value<K: Into<String>, V: Into<String>>(
        items: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self::KeyValue {
            items: items
                .into_iter()
                .map(|(key, value)| KeyValue {
                    key: key.into(),
                    value: value.into(),
                })
                .collect(),
        }
    }

    pub fn table(columns: Vec<String>, rows: Vec<Vec<String>>) -> Self {
        Self::Table { columns, rows }
    }

    pub fn section(title: Option<String>, children: Vec<UiNode>) -> Self {
        Self::Section { title, children }
    }
}

impl Form {
    pub fn new(action: impl Into<String>, submit_label: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            method: FormMethod::Post,
            fields: Vec::new(),
            submit_label: submit_label.into(),
        }
    }

    /// Append a field (builder style).
    pub fn field(
        mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        input: Input,
    ) -> Self {
        self.fields.push(FormField {
            name: name.into(),
            label: label.into(),
            description: String::new(),
            required: false,
            input,
        });
        self
    }
}

impl UiError {
    fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

struct Checker<'a> {
    mount: &'a str,
    errors: Vec<UiError>,
    elements: usize,
}

impl Checker<'_> {
    fn error(&mut self, path: &str, message: impl Into<String>) {
        self.errors.push(UiError::new(path, message));
    }

    fn count(&mut self, n: usize) {
        self.elements = self.elements.saturating_add(n);
    }

    fn text(&mut self, path: &str, text: &str) {
        if text.len() > MAX_TEXT_LEN {
            self.error(path, format!("text exceeds {MAX_TEXT_LEN} bytes"));
        }
    }

    fn href(&mut self, path: &str, href: &str) {
        if let Err(message) = check_href(href, self.mount) {
            self.error(path, message);
        }
    }

    fn nodes(&mut self, path: &str, nodes: &[UiNode], depth: usize) {
        if depth > MAX_DEPTH {
            self.error(path, format!("nesting deeper than {MAX_DEPTH} levels"));
            return;
        }
        for (index, node) in nodes.iter().enumerate() {
            // Stop walking once the budget is blown; the error is reported once at the end.
            if self.elements > MAX_ELEMENTS {
                return;
            }
            self.node(&format!("{path}[{index}]"), node, depth);
        }
    }

    fn node(&mut self, path: &str, node: &UiNode, depth: usize) {
        self.count(1);
        match node {
            UiNode::Heading { level, text } => {
                if !(1..=6).contains(level) {
                    self.error(&format!("{path}.level"), "heading level must be 1-6");
                }
                self.text(&format!("{path}.text"), text);
            }
            UiNode::Text { text } | UiNode::Notice { text, .. } => {
                self.text(&format!("{path}.text"), text);
            }
            UiNode::KeyValue { items } => {
                self.count(items.len());
                for (index, item) in items.iter().enumerate() {
                    self.text(&format!("{path}.items[{index}].key"), &item.key);
                    self.text(&format!("{path}.items[{index}].value"), &item.value);
                }
            }
            UiNode::Table { columns, rows } => {
                self.count(columns.len());
                for (index, column) in columns.iter().enumerate() {
                    self.text(&format!("{path}.columns[{index}]"), column);
                }
                for (index, row) in rows.iter().enumerate() {
                    self.count(row.len());
                    if row.len() != columns.len() {
                        self.error(
                            &format!("{path}.rows[{index}]"),
                            format!("row has {} cells, expected {}", row.len(), columns.len()),
                        );
                    }
                    for (cell_index, cell) in row.iter().enumerate() {
                        self.text(&format!("{path}.rows[{index}][{cell_index}]"), cell);
                    }
                }
            }
            UiNode::Link { text, href } => {
                self.text(&format!("{path}.text"), text);
                self.href(&format!("{path}.href"), href);
            }
            UiNode::Form(form) => self.form(path, form),
            UiNode::Section { title, children } => {
                if let Some(title) = title {
                    self.text(&format!("{path}.title"), title);
                }
                self.nodes(&format!("{path}.children"), children, depth + 1);
            }
        }
    }

    fn form(&mut self, path: &str, form: &Form) {
        self.href(&format!("{path}.action"), &form.action);
        self.text(&format!("{path}.submit_label"), &form.submit_label);
        self.count(form.fields.len());
        let mut names = BTreeSet::new();
        for (index, field) in form.fields.iter().enumerate() {
            let field_path = format!("{path}.fields[{index}]");
            if !is_field_name(&field.name) {
                self.error(
                    &format!("{field_path}.name"),
                    "field names are a lowercase letter, then lowercase letters, digits or _",
                );
            } else if !names.insert(field.name.as_str()) {
                self.error(&format!("{field_path}.name"), "duplicate field name");
            }
            self.text(&format!("{field_path}.label"), &field.label);
            self.text(&format!("{field_path}.description"), &field.description);
            match &field.input {
                Input::Text { value, .. }
                | Input::Textarea { value }
                | Input::Email { value }
                | Input::Url { value }
                | Input::Hidden { value } => self.text(&format!("{field_path}.value"), value),
                Input::Number { .. } | Input::Checkbox { .. } => {}
                Input::Select { options, value } => {
                    self.count(options.len());
                    if options.is_empty() {
                        self.error(&format!("{field_path}.options"), "select needs options");
                    }
                    for option in options {
                        self.text(&format!("{field_path}.options"), &option.value);
                        self.text(&format!("{field_path}.options"), &option.label);
                    }
                    if let Some(value) = value
                        && !options.iter().any(|option| &option.value == value)
                    {
                        self.error(&format!("{field_path}.value"), "value is not an option");
                    }
                }
            }
        }
    }
}

fn is_field_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Whether `href` stays inside the plugin mounted at `mount` (which ends with `/`).
///
/// Accepted: a relative reference such as `items/42?page=2` or `?page=2`, or an absolute
/// path starting with `mount`. Rejected: schemes (`javascript:`), protocol-relative `//`,
/// absolute paths elsewhere, `.`/`..` segments, percent-encoding in the path, backslashes,
/// whitespace and control characters.
pub fn check_href(href: &str, mount: &str) -> Result<(), String> {
    if href.len() > MAX_HREF_LEN {
        return Err(format!("link exceeds {MAX_HREF_LEN} bytes"));
    }
    if href
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err("link contains whitespace, control characters or backslashes".into());
    }
    let path_end = href.find(['?', '#']).unwrap_or(href.len());
    let path = &href[..path_end];
    let relative = match path.strip_prefix(mount) {
        Some(rest) => rest,
        None if path.starts_with('/') => {
            return Err(format!("link must stay inside the plugin mount `{mount}`"));
        }
        None => path,
    };
    if relative.is_empty() {
        return Ok(());
    }
    let trimmed = relative.strip_suffix('/').unwrap_or(relative);
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err("link path has an empty, `.` or `..` segment".into());
        }
        if !segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'))
        {
            return Err("link path may only contain letters, digits, `-`, `_`, `.` and `~`".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNT: &str = "/plugins/hello/";

    fn sample() -> UiDocument {
        UiDocument::new("Hello")
            .push(UiNode::heading(1, "Greetings"))
            .push(UiNode::text("plain <b>text</b>"))
            .push(UiNode::key_value([("visits", "3")]))
            .push(UiNode::table(
                vec!["a".into(), "b".into()],
                vec![vec!["1".into(), "2".into()]],
            ))
            .push(UiNode::notice(NoticeLevel::Info, "fyi"))
            .push(UiNode::link("More", "items/42?page=2"))
            .push(UiNode::Form(
                Form::new("greet", "Save")
                    .field(
                        "name",
                        "Name",
                        Input::Text {
                            value: String::new(),
                            max_length: Some(40),
                        },
                    )
                    .field(
                        "color",
                        "Color",
                        Input::Select {
                            options: vec![SelectOption {
                                value: "red".into(),
                                label: "Red".into(),
                            }],
                            value: Some("red".into()),
                        },
                    ),
            ))
            .push(UiNode::section(
                Some("More".into()),
                vec![UiNode::text("x")],
            ))
    }

    #[test]
    fn valid_document_round_trips() {
        let document = sample();
        document.validate(MOUNT).expect("valid");
        let bytes = serde_json::to_vec(&document).expect("serializes");
        assert_eq!(UiDocument::parse(&bytes, MOUNT).expect("parses"), document);
    }

    #[test]
    fn accepts_links_inside_the_mount() {
        for href in [
            "",
            "?page=2",
            "#top",
            "items",
            "items/42/",
            "a.b/c~d_e-f",
            "/plugins/hello/",
            "/plugins/hello/items/1?x=%2F",
        ] {
            assert!(
                check_href(href, MOUNT).is_ok(),
                "{href:?} should be accepted"
            );
        }
    }

    #[test]
    fn rejects_links_escaping_the_mount() {
        let long = "a".repeat(MAX_HREF_LEN + 1);
        for href in [
            "javascript:alert(1)",
            "JAVASCRIPT:alert(1)",
            "https://evil.example/",
            "//evil.example/x",
            "/admin/people",
            "/plugins/other/",
            "/plugins/hello",
            "../other",
            "items/../../admin",
            "./items",
            "items//x",
            "%2e%2e/admin",
            "items\\..\\admin",
            "items x",
            "items\n",
            "data:text/html,x",
            &long,
        ] {
            assert!(
                check_href(href, MOUNT).is_err(),
                "{href:?} should be rejected"
            );
        }
    }

    #[test]
    fn reports_structural_problems() {
        let mut document = sample();
        document.version = 2;
        document.body.push(UiNode::heading(7, "x"));
        document.body.push(UiNode::table(
            vec!["a".into()],
            vec![vec!["1".into(), "2".into()]],
        ));
        document.body.push(UiNode::Form(
            Form::new("/admin", "Go")
                .field("Bad Name", "x", Input::Checkbox { checked: false })
                .field("ok", "x", Input::Checkbox { checked: false })
                .field("ok", "x", Input::Checkbox { checked: false })
                .field(
                    "sel",
                    "x",
                    Input::Select {
                        options: Vec::new(),
                        value: Some("nope".into()),
                    },
                ),
        ));
        document
            .body
            .push(UiNode::text("x".repeat(MAX_TEXT_LEN + 1)));
        let errors = document.validate(MOUNT).expect_err("invalid");
        let paths: Vec<&str> = errors.iter().map(|e| e.path.as_str()).collect();
        for expected in [
            "version",
            "body[8].level",
            "body[9].rows[0]",
            "body[10].action",
            "body[10].fields[0].name",
            "body[10].fields[2].name",
            "body[10].fields[3].options",
            "body[10].fields[3].value",
            "body[11].text",
        ] {
            assert!(paths.contains(&expected), "missing {expected} in {paths:?}");
        }
    }

    #[test]
    fn enforces_depth_and_element_budget() {
        let mut node = UiNode::text("leaf");
        for _ in 0..MAX_DEPTH {
            node = UiNode::section(None, vec![node]);
        }
        let deep = UiDocument::new("deep").push(node);
        assert!(deep.validate(MOUNT).is_err());

        let mut shallow = UiNode::text("leaf");
        for _ in 0..MAX_DEPTH - 1 {
            shallow = UiNode::section(None, vec![shallow]);
        }
        UiDocument::new("ok")
            .push(shallow)
            .validate(MOUNT)
            .expect("depth at the limit is fine");

        let wide = UiDocument {
            body: vec![UiNode::text("x"); MAX_ELEMENTS + 1],
            ..UiDocument::new("wide")
        };
        assert!(wide.validate(MOUNT).is_err());
    }

    #[test]
    fn parse_rejects_oversize_unknown_fields_and_malformed_json() {
        let big = vec![b' '; MAX_DOCUMENT_BYTES + 1];
        assert!(UiDocument::parse(&big, MOUNT).is_err());
        assert!(UiDocument::parse(b"{", MOUNT).is_err());
        let unknown = br#"{"version":1,"title":"x","body":[],"script":"alert(1)"}"#;
        assert!(UiDocument::parse(unknown, MOUNT).is_err());
        let unknown_node =
            br#"{"version":1,"title":"x","body":[{"type":"html","html":"<script>"}]}"#;
        assert!(UiDocument::parse(unknown_node, MOUNT).is_err());
        let extra_field =
            br#"{"version":1,"title":"x","body":[{"type":"text","text":"a","html":"b"}]}"#;
        assert!(UiDocument::parse(extra_field, MOUNT).is_err());
    }
}
