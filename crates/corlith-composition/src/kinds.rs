//! The part kind registry: every kind a composition may hold, with its label, whether it
//! contains other parts, and its typed settings (what a field may set for it).
//!
//! The registry is fixed: each kind has one frontend component, so a kind can only be added
//! together with its component. What plugins contribute is one kind, `piece`: a document of the
//! host's own components. The kinds in [`DESIGNED`] are only for fields that allow a design.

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
    /// Holds other parts (`columns`, `group`, `box`, `tabs`…).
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

/// The kinds only a designed field may hold, in the order an inserter offers them.
pub const DESIGNED: &[PartKind] = &[
    kind("box", "Box", true, false),
    kind("spacer", "Spacer", false, false),
    kind("button", "Button", false, false),
    kind("icon", "Icon", false, false),
    kind("icon_list", "Icon list", false, true),
    kind("video", "Video", false, false),
    kind("audio", "Audio", false, false),
    kind("shape_text", "Text on a line", false, false),
    kind("notice", "Notice", false, true),
    kind("tabs", "Tabs", true, false),
    kind("accordion", "Accordion", true, false),
    kind("slides", "Slides", true, false),
    kind("flip", "Flip box", true, false),
    kind("side_panel", "Side panel", true, false),
    kind("hint", "Hint", true, false),
    kind("counter", "Counter", false, false),
    kind("progress", "Progress", false, false),
    kind("rating", "Rating", false, false),
    kind("countdown", "Countdown", false, true),
    kind("chart", "Chart", false, false),
    kind("gallery", "Gallery", false, true),
    kind("compare", "Picture comparison", false, false),
    kind("map", "Map", false, false),
    kind("listing", "Listing", false, false),
    kind("menu", "Menu", false, false),
    kind("terms", "Terms", false, false),
    kind("search", "Search", false, false),
    kind("trail", "Trail", false, false),
    kind("site", "Site identity", false, false),
    kind("item", "Field of the item", false, false),
    kind("changing_text", "Changing text", false, false),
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
    /// The kinds of every field.
    pub fn all(self) -> &'static [PartKind] {
        KINDS
    }

    /// The kinds only a designed field may hold.
    pub fn designed(self) -> &'static [PartKind] {
        DESIGNED
    }

    /// The kind called `name`, whichever fields may hold it.
    pub fn get(self, name: &str) -> Option<&'static PartKind> {
        KINDS.iter().chain(DESIGNED).find(|kind| kind.name == name)
    }

    /// The settings of `kind` from the settings of a field (`null`: the defaults) that allows a
    /// design or does not, or why they are not valid.
    pub fn options(
        self,
        kind: &str,
        settings: &Value,
        design: bool,
    ) -> Result<KindOptions, Vec<Text>> {
        let options = match kind {
            "heading" if design && settings.get("levels").is_none() => {
                let HeadingOptions { .. } = parse_options(kind, settings)?;
                KindOptions::Heading(HeadingOptions {
                    levels: (0..=6).collect(),
                })
            }
            "heading" => KindOptions::Heading(parse_options(kind, settings)?),
            "code" => KindOptions::Code(parse_options(kind, settings)?),
            "columns" => KindOptions::Columns(parse_options(kind, settings)?),
            "table" => KindOptions::Table(parse_options(kind, settings)?),
            "embed" => KindOptions::Embed(parse_options(kind, settings)?),
            "list" => KindOptions::List(parse_options(kind, settings)?),
            name if design && self.get(name).is_some()
                || KINDS.iter().any(|known| known.name == name) =>
            {
                let NoSettings {} = parse_options(kind, settings)?;
                KindOptions::Plain
            }
            other => {
                return Err(vec![msg!("composition-kind-unknown", name = other).into()]);
            }
        };
        let problems = options.problems(kind, design);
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
    fn problems(&self, name: &str, design: bool) -> Vec<Text> {
        let mut problems = Vec::new();
        match self {
            Self::Heading(options) => {
                if options.levels.is_empty() {
                    problems.push(msg!("composition-kind-heading-empty", name = name).into());
                }
                let least = u8::from(!design);
                if options
                    .levels
                    .iter()
                    .any(|level| !(least..=6).contains(level))
                {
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
                kinds.options(kind.name, &Value::Null, false).is_ok(),
                "{}",
                kind.name
            );
            assert!(
                kinds
                    .options(kind.name, &json!({ "bogus": 1 }), false)
                    .is_err(),
                "{}",
                kind.name
            );
        }
        assert!(kinds.options("script", &Value::Null, true).is_err());
        assert_eq!(
            kinds.options("heading", &json!({ "levels": [2] }), false),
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
            assert!(kinds.options(bad.0, &bad.1, false).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_kinds_of_designs_are_the_tables_and_only_for_designs() {
        let kinds = PartKinds;
        let mut names: Vec<&str> = kinds
            .all()
            .iter()
            .chain(kinds.designed())
            .map(|kind| kind.name)
            .collect();
        names.sort_unstable();
        let table = corlith_design::Table::core();
        // `page` is the page itself, not a part.
        let of_table: Vec<_> = table.kinds.keys().filter(|kind| *kind != "page").collect();
        assert_eq!(names, of_table);
        assert!(kinds.options("page", &Value::Null, true).is_err());
        for kind in kinds.designed() {
            assert!(kinds.options(kind.name, &Value::Null, false).is_err());
            assert!(kinds.options(kind.name, &Value::Null, true).is_ok());
            assert!(
                kinds
                    .options(kind.name, &json!({ "bogus": 1 }), true)
                    .is_err()
            );
        }
        for (levels, design, fine) in [
            (json!([0]), false, false),
            (json!([0]), true, true),
            (json!([6]), true, true),
            (json!([7]), true, false),
        ] {
            let settings = json!({ "levels": levels });
            assert_eq!(
                kinds.options("heading", &settings, design).is_ok(),
                fine,
                "{settings} {design}"
            );
        }
    }
}
