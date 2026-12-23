//! The part kind registry: every kind a composition may hold, with its label, whether it
//! contains other parts, and its typed settings (what a field may set for it).
//!
//! The registry is fixed: each kind has one frontend component, so a kind can only be added
//! together with its component. What plugins contribute is one kind, `piece`: a document of the
//! host's own components.

use std::collections::BTreeSet;

use corlith_core::{Identifier, Text, msg};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One registered part kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PartKind {
    pub name: &'static str,
    pub label: &'static str,
    /// Holds other parts (`columns`, `group`).
    pub container: bool,
    /// Holds inline text (runs).
    pub inline: bool,
}

/// The kinds, in the order an inserter offers them.
pub const KINDS: &[PartKind] = &[
    kind("paragraph", "Paragraph", false, true),
    kind("heading", "Heading", false, true),
    kind("list", "List", false, true),
    kind("quote", "Quote", false, true),
    kind("image", "Image", false, true),
    kind("file", "File", false, false),
    kind("embed", "Embedded item", false, false),
    kind("table", "Table", false, true),
    kind("code", "Code", false, false),
    kind("separator", "Separator", false, false),
    kind("columns", "Columns", true, false),
    kind("group", "Group", true, false),
    kind("piece", "From a plugin", false, false),
];

const fn kind(name: &'static str, label: &'static str, container: bool, inline: bool) -> PartKind {
    PartKind {
        name,
        label,
        container,
        inline,
    }
}

/// The registry ([`KINDS`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct PartKinds;

impl PartKinds {
    pub fn all(self) -> &'static [PartKind] {
        KINDS
    }

    pub fn get(self, name: &str) -> Option<&'static PartKind> {
        KINDS.iter().find(|kind| kind.name == name)
    }

    /// The settings of `kind` from a field's settings (`null`: the defaults), or why they are
    /// not valid.
    pub fn options(self, kind: &str, settings: &Value) -> Result<KindOptions, Vec<Text>> {
        let options = match kind {
            "heading" => KindOptions::Heading(parse_options(kind, settings)?),
            "code" => KindOptions::Code(parse_options(kind, settings)?),
            "columns" => KindOptions::Columns(parse_options(kind, settings)?),
            "table" => KindOptions::Table(parse_options(kind, settings)?),
            "embed" => KindOptions::Embed(parse_options(kind, settings)?),
            "list" => KindOptions::List(parse_options(kind, settings)?),
            name if self.get(name).is_some() => {
                let NoSettings {} = parse_options(kind, settings)?;
                KindOptions::Plain
            }
            other => {
                return Err(vec![msg!("composition-kind-unknown", name = other).into()]);
            }
        };
        let problems = options.problems(kind);
        if problems.is_empty() {
            Ok(options)
        } else {
            Err(problems)
        }
    }
}

/// The settings `S` of the part kind `kind`, or why they are not valid.
fn parse_options<S: DeserializeOwned + Default>(
    kind: &str,
    settings: &Value,
) -> Result<S, Vec<Text>> {
    match settings {
        Value::Null => Ok(S::default()),
        other => serde_json::from_value(other.clone()).map_err(|error| {
            vec![
                msg!(
                    "composition-kind-settings-invalid",
                    name = kind,
                    detail = error.to_string()
                )
                .into(),
            ]
        }),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoSettings {}

/// The typed settings of one kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KindOptions {
    /// Kinds without settings.
    Plain,
    Heading(HeadingOptions),
    List(ListOptions),
    Code(CodeOptions),
    Columns(ColumnsOptions),
    Table(TableOptions),
    Embed(EmbedOptions),
}

impl KindOptions {
    fn problems(&self, name: &str) -> Vec<Text> {
        let mut problems = Vec::new();
        match self {
            Self::Heading(options) => {
                if options.levels.is_empty() {
                    problems.push(msg!("composition-kind-heading-empty", name = name).into());
                }
                if options.levels.iter().any(|level| !(1..=6).contains(level)) {
                    problems.push(msg!("composition-kind-heading-range", name = name).into());
                }
            }
            Self::List(options) => {
                if !(1..=500).contains(&options.max_items) {
                    problems.push(msg!("composition-kind-list-max", name = name).into());
                }
            }
            Self::Columns(options) => {
                if !(2..=4).contains(&options.max) {
                    problems.push(msg!("composition-kind-columns-max", name = name).into());
                }
            }
            Self::Table(options) => {
                if !(1..=200).contains(&options.max_rows) {
                    problems.push(msg!("composition-kind-table-rows", name = name).into());
                }
                if !(1..=12).contains(&options.max_columns) {
                    problems.push(msg!("composition-kind-table-columns", name = name).into());
                }
            }
            Self::Embed(options) => {
                if options.types.is_empty() {
                    problems.push(msg!("composition-kind-embed-empty", name = name).into());
                }
            }
            Self::Plain | Self::Code(_) => {}
        }
        problems
    }
}

/// `heading`: which levels an author may pick (default 2, 3 and 4: the page title is the
/// level-1 heading).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeadingOptions {
    #[serde(default = "HeadingOptions::default_levels")]
    pub levels: BTreeSet<u8>,
}

impl HeadingOptions {
    fn default_levels() -> BTreeSet<u8> {
        BTreeSet::from([2, 3, 4])
    }
}

impl Default for HeadingOptions {
    fn default() -> Self {
        Self {
            levels: Self::default_levels(),
        }
    }
}

/// `list`: most items in one list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListOptions {
    #[serde(default = "ListOptions::default_max")]
    pub max_items: u16,
}

impl ListOptions {
    fn default_max() -> u16 {
        200
    }
}

impl Default for ListOptions {
    fn default() -> Self {
        Self {
            max_items: Self::default_max(),
        }
    }
}

/// `code`: the language names an author may give (empty: any identifier).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeOptions {
    #[serde(default)]
    pub languages: BTreeSet<Identifier>,
}

/// `columns`: most columns side by side (2 to 4).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnsOptions {
    #[serde(default = "ColumnsOptions::default_max")]
    pub max: u8,
}

impl ColumnsOptions {
    fn default_max() -> u8 {
        3
    }
}

impl Default for ColumnsOptions {
    fn default() -> Self {
        Self {
            max: Self::default_max(),
        }
    }
}

/// `table`: most rows and columns.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableOptions {
    #[serde(default = "TableOptions::default_rows")]
    pub max_rows: u16,
    #[serde(default = "TableOptions::default_columns")]
    pub max_columns: u8,
}

impl TableOptions {
    fn default_rows() -> u16 {
        50
    }
    fn default_columns() -> u8 {
        8
    }
}

impl Default for TableOptions {
    fn default() -> Self {
        Self {
            max_rows: Self::default_rows(),
            max_columns: Self::default_columns(),
        }
    }
}

/// `embed`: the entity types whose items may be embedded (default `content`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmbedOptions {
    #[serde(default = "EmbedOptions::default_types")]
    pub types: BTreeSet<Identifier>,
}

impl EmbedOptions {
    fn default_types() -> BTreeSet<Identifier> {
        Identifier::new("content").into_iter().collect()
    }
}

impl Default for EmbedOptions {
    fn default() -> Self {
        Self {
            types: Self::default_types(),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_kind_has_typed_settings_that_refuse_unknown_keys() {
        let kinds = PartKinds;
        assert_eq!(kinds.all().len(), 13);
        for kind in kinds.all() {
            assert!(Identifier::new(kind.name).is_ok());
            assert!(
                kinds.options(kind.name, &Value::Null).is_ok(),
                "{}",
                kind.name
            );
            assert!(
                kinds.options(kind.name, &json!({ "bogus": 1 })).is_err(),
                "{}",
                kind.name
            );
        }
        assert!(kinds.options("script", &Value::Null).is_err());
        assert_eq!(
            kinds.options("heading", &json!({ "levels": [2] })),
            Ok(KindOptions::Heading(HeadingOptions {
                levels: BTreeSet::from([2])
            }))
        );
        for bad in [
            ("heading", json!({ "levels": [] })),
            ("heading", json!({ "levels": [7] })),
            ("columns", json!({ "max": 5 })),
            ("columns", json!({ "max": 1 })),
            ("table", json!({ "max_rows": 0 })),
            ("table", json!({ "max_columns": 13 })),
            ("embed", json!({ "types": [] })),
            ("embed", json!({ "types": ["Not A Name"] })),
            ("code", json!({ "languages": ["<script>"] })),
            ("list", json!({ "max_items": 501 })),
        ] {
            assert!(kinds.options(bad.0, &bad.1).is_err(), "{bad:?}");
        }
    }
}
