//! The render tree: what a presentation of one item yields, as data.
//!
//! A fixed set of node kinds ([`Node`]) that the frontend renders with a fixed set of
//! components. Nothing here is markup: text is text (the frontend escapes it), links carry
//! only checked `http(s)` addresses or an item to link to (addressed by the server), images
//! and files name a file the page's `media` prop describes, and formatted text is a
//! [`Node::Markup`] *reference*: the server renders it through the text formats (sanitised
//! `SafeHtml`) after the page cache and sends it beside the tree, keyed by [`Node::Markup`]'s
//! `key`. A tree is therefore safe to cache with the page: it holds no rendered markup and
//! nothing that differs between visitors of one principal class.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::document::LabelPlacement;

/// Most characters of a hook's note on an item.
pub const MAX_NOTE_CHARS: usize = 280;

/// One item shown in one presentation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenderTree {
    pub entity_type: String,
    pub bundle: String,
    pub id: Uuid,
    /// The presentation's name.
    pub presentation: String,
    pub items: Vec<Item>,
}

/// How a hook may stress an item (a fixed set: never a class name or a style).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Emphasis {
    #[default]
    Normal,
    Strong,
    Muted,
}

impl Emphasis {
    fn is_normal(&self) -> bool {
        *self == Self::Normal
    }
}

/// A top-level entry of a tree: a field, or a section grouping fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Item {
    Field(FieldItem),
    Section(SectionItem),
}

impl Item {
    /// `field:<name>` or `section:<name>`: unique within a tree.
    pub fn key(&self) -> &str {
        match self {
            Self::Field(field) => &field.key,
            Self::Section(section) => &section.key,
        }
    }

    /// Every field item, in order, sections flattened.
    pub fn fields(&self) -> Vec<&FieldItem> {
        match self {
            Self::Field(field) => vec![field],
            Self::Section(section) => section.items.iter().collect(),
        }
    }
}

/// One field's values as presented.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldItem {
    /// `field:<name>`.
    pub key: String,
    pub field: String,
    pub label: String,
    pub label_position: LabelPlacement,
    /// Whether the field holds a list (shown as a list even with one value).
    pub multiple: bool,
    pub values: Vec<Node>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Emphasis::is_normal")]
    pub emphasis: Emphasis,
}

/// A labelled group of fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionItem {
    /// `section:<name>`.
    pub key: String,
    pub label: String,
    pub items: Vec<FieldItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Emphasis::is_normal")]
    pub emphasis: Emphasis,
}

/// How a point in time is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeStyle {
    Date,
    #[default]
    DateTime,
    /// "3 days ago".
    Relative,
}

/// One presented value. The frontend has one component per kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Node {
    /// Plain text; `multiline` keeps its line breaks.
    Text {
        text: String,
        #[serde(default)]
        multiline: bool,
    },
    /// A point in time (RFC 3339), formatted by the frontend in the visitor's locale.
    Time { datetime: String, style: TimeStyle },
    /// A link to another site: `href` is an absolute `http(s)` URL (the field type checked
    /// it when saved; the frontend checks it again).
    Link { href: String, text: String },
    /// An email address (a `mailto:` link).
    Email { address: String },
    /// Another item, by title. `title` is filled by the server only when the viewer may see
    /// the item (a node for an item they may not see is removed, title and all); `link` asks
    /// for a link to its page, whose address the server sends beside the tree (`urls`).
    Item {
        entity_type: String,
        id: Uuid,
        title: String,
        link: bool,
    },
    /// Formatted text, rendered and sanitised by the server after the page cache and sent
    /// beside the tree under `key` (`<id>:<field>:<index>:<mode>`). `summary` asks for a
    /// teaser of at most that many characters.
    Markup {
        key: String,
        field: String,
        index: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<u32>,
    },
    /// An image from the page's `media` prop, in image style `style` when given.
    Image {
        file: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<String>,
        alt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// A file from the page's `media` prop, as a download link.
    File { file: Uuid },
    /// Data shown as preformatted text (JSON values).
    Code { text: String },
}

impl Node {
    /// The key a formatted-text value of `field` at `index` is sent under.
    pub fn markup_key(id: Uuid, field: &str, index: usize, summary: Option<u32>) -> String {
        match summary {
            Some(chars) => format!("{id}:{field}:{index}:summary{chars}"),
            None => format!("{id}:{field}:{index}:full"),
        }
    }
}

impl RenderTree {
    /// Every node of the tree, sections flattened.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.items
            .iter()
            .flat_map(Item::fields)
            .flat_map(|field| field.values.iter())
    }

    /// Every node, mutably (the server fills titles and drops nodes it may not show).
    pub fn fields_mut(&mut self) -> Vec<&mut FieldItem> {
        let mut out = Vec::new();
        for item in &mut self.items {
            match item {
                Item::Field(field) => out.push(field),
                Item::Section(section) => out.extend(section.items.iter_mut()),
            }
        }
        out
    }

    /// The names of the fields the tree shows.
    pub fn field_names(&self) -> Vec<&str> {
        self.items
            .iter()
            .flat_map(Item::fields)
            .map(|field| field.field.as_str())
            .collect()
    }

    /// Fields that ended up without values and sections without fields are left out.
    pub fn prune_empty(&mut self) {
        self.items.retain_mut(|item| match item {
            Item::Field(field) => !field.values.is_empty(),
            Item::Section(section) => {
                section.items.retain(|field| !field.values.is_empty());
                !section.items.is_empty()
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn nodes_have_a_closed_shape() {
        let id = Uuid::now_v7();
        let node = Node::Markup {
            key: Node::markup_key(id, "body", 0, Some(300)),
            field: "body".into(),
            index: 0,
            summary: Some(300),
        };
        let json = serde_json::to_value(&node).expect("json");
        assert_eq!(json["kind"], "markup");
        assert_eq!(json["key"], format!("{id}:body:0:summary300"));
        // Anything beyond the declared shape is refused: no node carries markup.
        for bad in [
            json!({ "kind": "text", "text": "x", "html": "<b>" }),
            json!({ "kind": "markup", "key": "k", "field": "b", "index": 0, "safe_html": "<script>" }),
            json!({ "kind": "html", "html": "<b>" }),
            json!({ "kind": "link", "href": "x" }),
        ] {
            assert!(
                serde_json::from_value::<Node>(bad.clone()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn empty_fields_and_sections_are_pruned() {
        let field = |name: &str, values: Vec<Node>| FieldItem {
            key: format!("field:{name}"),
            field: name.into(),
            label: name.into(),
            label_position: LabelPlacement::Top,
            multiple: false,
            values,
            note: None,
            emphasis: Emphasis::Normal,
        };
        let text = || Node::Text {
            text: "x".into(),
            multiline: false,
        };
        let mut tree = RenderTree {
            entity_type: "content".into(),
            bundle: "article".into(),
            id: Uuid::now_v7(),
            presentation: "full".into(),
            items: vec![
                Item::Field(field("a", vec![text()])),
                Item::Field(field("b", Vec::new())),
                Item::Section(SectionItem {
                    key: "section:s".into(),
                    label: "S".into(),
                    items: vec![field("c", Vec::new())],
                    note: None,
                    emphasis: Emphasis::Normal,
                }),
                Item::Section(SectionItem {
                    key: "section:t".into(),
                    label: "T".into(),
                    items: vec![field("d", vec![text()]), field("e", Vec::new())],
                    note: None,
                    emphasis: Emphasis::Normal,
                }),
            ],
        };
        tree.prune_empty();
        assert_eq!(tree.field_names(), ["a", "d"]);
        assert_eq!(tree.items.len(), 2);
        assert_eq!(tree.nodes().count(), 2);
        assert_eq!(tree.fields_mut().len(), 2);
        assert_eq!(tree.items[1].key(), "section:t");
    }
}
