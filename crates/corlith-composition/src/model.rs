//! The stored shape of a composition.
//!
//! ```json
//! { "parts": [
//!   { "kind": "heading", "id": "h1", "level": 2, "text": [{ "text": "Hello" }] },
//!   { "kind": "paragraph", "id": "p1", "text": [
//!       { "text": "Read " },
//!       { "text": "this", "marks": ["strong"], "link": "/about" } ] },
//!   { "kind": "columns", "id": "c1", "columns": [
//!       { "parts": [{ "kind": "image", "id": "i1", "file": "<uuid>", "alt": "A tree" }] },
//!       { "parts": [{ "kind": "embed", "id": "e1", "entity_type": "content", "item": "<uuid>" }] } ] }
//! ] }
//! ```
//!
//! Every object refuses keys it does not declare, and `kind` must be a registered part kind:
//! nothing else is ever stored. Part ids are short lower-case identifiers the editor chooses,
//! unique within the composition (they give parts a stable identity for editing and undo).

use corlith_core::Identifier;
use corlith_display::tree::Run;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One composition: the value of a `composition` field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Composition {
    pub parts: Vec<Part>,
}

/// One column of a `columns` part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub parts: Vec<Part>,
}

/// One part, by kind. Inline text (`text`, `items`, `caption`, table cells) is a list of runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Part {
    Paragraph {
        id: String,
        text: Vec<Run>,
    },
    Heading {
        id: String,
        level: u8,
        text: Vec<Run>,
    },
    List {
        id: String,
        #[serde(default)]
        ordered: bool,
        items: Vec<Vec<Run>>,
    },
    Quote {
        id: String,
        text: Vec<Run>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        citation: Option<String>,
    },
    Code {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<Identifier>,
    },
    Separator {
        id: String,
    },
    Image {
        id: String,
        file: Uuid,
        alt: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        caption: Vec<Run>,
    },
    File {
        id: String,
        file: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
    Embed {
        id: String,
        entity_type: Identifier,
        item: Uuid,
    },
    Table {
        id: String,
        #[serde(default)]
        header: bool,
        rows: Vec<Vec<Vec<Run>>>,
    },
    Columns {
        id: String,
        columns: Vec<Column>,
    },
    Group {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        parts: Vec<Part>,
    },
    /// What a plugin shows here: one of its pieces, with the settings filled in for it.
    Piece {
        id: String,
        plugin: Identifier,
        name: Identifier,
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        settings: serde_json::Map<String, serde_json::Value>,
    },
}

impl Part {
    /// The part's kind name.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Paragraph { .. } => "paragraph",
            Self::Heading { .. } => "heading",
            Self::List { .. } => "list",
            Self::Quote { .. } => "quote",
            Self::Code { .. } => "code",
            Self::Separator { .. } => "separator",
            Self::Image { .. } => "image",
            Self::File { .. } => "file",
            Self::Embed { .. } => "embed",
            Self::Table { .. } => "table",
            Self::Columns { .. } => "columns",
            Self::Group { .. } => "group",
            Self::Piece { .. } => "piece",
        }
    }

    /// The part's id.
    pub fn id(&self) -> &str {
        match self {
            Self::Paragraph { id, .. }
            | Self::Heading { id, .. }
            | Self::List { id, .. }
            | Self::Quote { id, .. }
            | Self::Code { id, .. }
            | Self::Separator { id }
            | Self::Image { id, .. }
            | Self::File { id, .. }
            | Self::Embed { id, .. }
            | Self::Table { id, .. }
            | Self::Columns { id, .. }
            | Self::Group { id, .. }
            | Self::Piece { id, .. } => id,
        }
    }

    /// The parts directly inside this one (containers only).
    pub fn children(&self) -> Vec<&Part> {
        match self {
            Self::Columns { columns, .. } => columns.iter().flat_map(|c| c.parts.iter()).collect(),
            Self::Group { parts, .. } => parts.iter().collect(),
            _ => Vec::new(),
        }
    }

    /// Every run list of this part (not of the parts inside it).
    pub fn inline(&self) -> Vec<&[Run]> {
        match self {
            Self::Paragraph { text, .. }
            | Self::Heading { text, .. }
            | Self::Quote { text, .. } => vec![text.as_slice()],
            Self::List { items, .. } => items.iter().map(Vec::as_slice).collect(),
            Self::Image { caption, .. } => vec![caption.as_slice()],
            Self::Table { rows, .. } => rows.iter().flatten().map(Vec::as_slice).collect(),
            _ => Vec::new(),
        }
    }
}

impl Composition {
    /// Parse a stored or submitted value (strict: unknown kinds and keys refused; a value
    /// nested deeper than [`MAX_JSON_DEPTH`](crate::MAX_JSON_DEPTH) is not even parsed, so no
    /// caller recurses through a hostile tree).
    pub fn from_value(value: &serde_json::Value) -> Option<Self> {
        if json_depth_exceeds(value, crate::MAX_JSON_DEPTH) {
            return None;
        }
        serde_json::from_value(value.clone()).ok()
    }

    /// Every part, depth first, with its depth (1 for a part directly in the composition).
    pub fn walk(&self) -> Vec<(&Part, u8)> {
        fn visit<'a>(parts: &[&'a Part], depth: u8, out: &mut Vec<(&'a Part, u8)>) {
            for part in parts {
                out.push((part, depth));
                visit(&part.children(), depth.saturating_add(1), out);
            }
        }
        let mut out = Vec::new();
        visit(&self.parts.iter().collect::<Vec<_>>(), 1, &mut out);
        out
    }

    /// The items embedded anywhere in the composition (`(entity type, id)`), in order.
    pub fn embeds(&self) -> Vec<(&Identifier, Uuid)> {
        self.walk()
            .into_iter()
            .filter_map(|(part, _)| match part {
                Part::Embed {
                    entity_type, item, ..
                } => Some((entity_type, *item)),
                _ => None,
            })
            .collect()
    }

    /// The files shown or linked anywhere in the composition (`(id, shown as an image)`).
    pub fn files(&self) -> Vec<(Uuid, bool)> {
        self.walk()
            .into_iter()
            .filter_map(|(part, _)| match part {
                Part::Image { file, .. } => Some((*file, true)),
                Part::File { file, .. } => Some((*file, false)),
                _ => None,
            })
            .collect()
    }

    /// This composition without the embeds `keep` refuses, at any depth.
    pub fn retain_embeds(&mut self, keep: &dyn Fn(Uuid) -> bool) {
        fn retain(parts: &mut Vec<Part>, keep: &dyn Fn(Uuid) -> bool) {
            parts.retain_mut(|part| match part {
                Part::Embed { item, .. } => keep(*item),
                Part::Columns { columns, .. } => {
                    for column in columns.iter_mut() {
                        retain(&mut column.parts, keep);
                    }
                    true
                }
                Part::Group { parts, .. } => {
                    retain(parts, keep);
                    true
                }
                _ => true,
            });
        }
        retain(&mut self.parts, keep);
    }
}

/// Whether `value` is nested deeper than `limit`, counted without recursion.
pub(crate) fn json_depth_exceeds(value: &serde_json::Value, limit: usize) -> bool {
    use serde_json::Value;
    let mut stack = vec![(value, 1_usize)];
    while let Some((value, depth)) = stack.pop() {
        if depth > limit {
            return true;
        }
        match value {
            Value::Array(items) => stack.extend(items.iter().map(|item| (item, depth + 1))),
            Value::Object(map) => stack.extend(map.values().map(|item| (item, depth + 1))),
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_shape_is_closed_and_walks_in_order() {
        let (file, item) = (Uuid::now_v7(), Uuid::now_v7());
        let value = json!({ "parts": [
            { "kind": "heading", "id": "h", "level": 2, "text": [{ "text": "Hi" }] },
            { "kind": "columns", "id": "c", "columns": [
                { "parts": [{ "kind": "image", "id": "i", "file": file, "alt": "A" }] },
                { "parts": [{ "kind": "group", "id": "g", "parts": [
                    { "kind": "embed", "id": "e", "entity_type": "content", "item": item }
                ] }] }
            ] },
            { "kind": "separator", "id": "s" }
        ] });
        let mut composition = Composition::from_value(&value).expect("valid");
        let walked: Vec<(&str, u8)> = composition
            .walk()
            .into_iter()
            .map(|(part, depth)| (part.id(), depth))
            .collect();
        assert_eq!(
            walked,
            [("h", 1), ("c", 1), ("i", 2), ("g", 2), ("e", 3), ("s", 1)]
        );
        assert_eq!(composition.files(), [(file, true)]);
        assert_eq!(composition.embeds().len(), 1);
        assert_eq!(
            serde_json::to_value(&composition).expect("json"),
            value,
            "round trips exactly"
        );
        composition.retain_embeds(&|_| false);
        assert!(composition.embeds().is_empty());

        let mut deep = json!({ "kind": "separator", "id": "s" });
        for level in 0..30 {
            deep = json!({ "kind": "group", "id": format!("g{level}"), "parts": [deep] });
        }
        assert!(Composition::from_value(&json!({ "parts": [deep] })).is_none());
        for bad in [
            json!({ "parts": [{ "kind": "script", "id": "x" }] }),
            json!({ "parts": [{ "kind": "paragraph", "id": "x", "text": [], "html": "<b>" }] }),
            json!({ "parts": [{ "kind": "paragraph", "id": "x", "text": [{ "text": "a", "class": "x" }] }] }),
            json!({ "parts": [{ "kind": "paragraph", "id": "x", "text": "<b>a</b>" }] }),
            json!({ "parts": [{ "kind": "embed", "id": "x", "entity_type": "Bad Type", "item": item }] }),
            json!({ "parts": [], "style": "x" }),
            json!([{ "kind": "separator", "id": "x" }]),
        ] {
            assert!(Composition::from_value(&bad).is_none(), "{bad}");
        }
    }
}
