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
    pub subtype: String,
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
    /// An image from the page's `media` prop, in image rendition `rendition` when given.
    Image {
        file: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rendition: Option<String>,
        alt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// A file from the page's `media` prop, as a download link.
    File { file: Uuid },
    /// Data shown as preformatted text (JSON values).
    Code { text: String },
    /// A composition (`composition` field): its parts, each a fixed kind the frontend renders
    /// with its own component. Inline text is a list of [`Run`]s (text, never markup); images,
    /// files and embedded items are the leaf nodes above, resolved like any other.
    Composition { parts: Vec<ShownPart> },
}

/// A stress mark on a [`Run`] (a fixed set: never a class name, a style or an element).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Strong,
    Emphasis,
    Code,
}

/// A span of inline text: plain text with marks and, optionally, a link. The text is text —
/// the frontend escapes it — and `link` is a checked address: an absolute `http(s)` URL, a
/// `mailto:` address or a path of this site (`/…`, never `//…`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// One part of a composition as presented.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "part", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShownPart {
    Paragraph {
        runs: Vec<Run>,
    },
    Heading {
        level: u8,
        runs: Vec<Run>,
    },
    List {
        ordered: bool,
        items: Vec<Vec<Run>>,
    },
    Quote {
        runs: Vec<Run>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        citation: Option<String>,
    },
    Code {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
    },
    Separator,
    /// An image or a file ([`Node::Image`] or [`Node::File`]), with an optional caption.
    Media {
        node: Node,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        caption: Vec<Run>,
    },
    /// Another item ([`Node::Item`]): shown only when the viewer may view it.
    Embed {
        node: Node,
    },
    Columns {
        columns: Vec<Vec<ShownPart>>,
    },
    Group {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        parts: Vec<ShownPart>,
    },
    Table {
        header: bool,
        rows: Vec<Vec<Vec<Run>>>,
    },
    /// A plugin's piece: what it shows is in the page's layout (`parts`), under this key.
    Piece {
        key: String,
    },
}

impl ShownPart {
    /// The leaf nodes of this part and the parts inside it, in order.
    fn collect<'a>(&'a self, out: &mut Vec<&'a Node>) {
        match self {
            Self::Media { node, .. } | Self::Embed { node } => {
                out.push(node);
            }
            Self::Columns { columns } => {
                for part in columns.iter().flatten() {
                    part.collect(out);
                }
            }
            Self::Group { parts, .. } => {
                for part in parts {
                    part.collect(out);
                }
            }
            _ => {}
        }
    }
}

/// Keep the parts of `parts` whose leaf node `keep` accepts (it may change the node), at any
/// depth; a media or embed part whose node is refused is removed with its caption.
fn retain_parts(parts: &mut Vec<ShownPart>, keep: &mut dyn FnMut(&mut Node) -> bool) {
    parts.retain_mut(|part| match part {
        ShownPart::Media { node, .. } | ShownPart::Embed { node } => keep(node),
        ShownPart::Columns { columns } => {
            for column in columns.iter_mut() {
                retain_parts(column, keep);
            }
            true
        }
        ShownPart::Group { parts, .. } => {
            retain_parts(parts, keep);
            true
        }
        _ => true,
    });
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
    /// Every node of the tree, sections flattened, and the leaf nodes inside compositions
    /// (their images, files and embedded items) after the composition node itself.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        let mut out = Vec::new();
        for node in self
            .items
            .iter()
            .flat_map(Item::fields)
            .flat_map(|field| field.values.iter())
        {
            out.push(node);
            if let Node::Composition { parts } = node {
                for part in parts {
                    part.collect(&mut out);
                }
            }
        }
        out.into_iter()
    }

    /// Keep the nodes `keep` accepts (it may change them, as the server fills titles), at
    /// every level: a field's values, and the images, files and embedded items inside its
    /// compositions (a refused one leaves its part out). Fields and sections left empty stay
    /// until [`prune_empty`](Self::prune_empty).
    pub fn retain_nodes(&mut self, mut keep: impl FnMut(&mut Node) -> bool) {
        for field in self.fields_mut() {
            field.values.retain_mut(|node| match node {
                Node::Composition { parts } => {
                    retain_parts(parts, &mut keep);
                    true
                }
                other => keep(other),
            });
        }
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
    fn composition_parts_have_a_closed_shape_and_their_leaves_are_nodes() {
        let (a, b, file) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let item = |id| Node::Item {
            entity_type: "content".into(),
            id,
            title: String::new(),
            link: true,
        };
        let composition = Node::Composition {
            parts: vec![
                ShownPart::Paragraph {
                    runs: vec![Run {
                        text: "<b>x</b>".into(),
                        marks: vec![Mark::Strong],
                        link: None,
                    }],
                },
                ShownPart::Embed { node: item(a) },
                ShownPart::Columns {
                    columns: vec![
                        vec![ShownPart::Media {
                            node: Node::File { file },
                            caption: Vec::new(),
                        }],
                        vec![ShownPart::Group {
                            label: None,
                            parts: vec![ShownPart::Embed { node: item(b) }, ShownPart::Separator],
                        }],
                    ],
                },
            ],
        };
        let json = serde_json::to_value(&composition).expect("json");
        assert_eq!(json["kind"], "composition");
        assert_eq!(
            json["parts"][2]["columns"][1][0]["parts"][1],
            json!({ "part": "separator" })
        );
        assert_eq!(
            serde_json::from_value::<Node>(json).expect("round trip"),
            composition
        );
        for bad in [
            json!({ "kind": "composition", "parts": [{ "part": "html", "html": "<b>" }] }),
            json!({ "kind": "composition", "parts": [{ "part": "paragraph", "runs": [], "html": "x" }] }),
            json!({ "kind": "composition", "parts": [{ "part": "paragraph", "runs": [{ "text": "x", "style": "color:red" }] }] }),
            json!({ "kind": "composition", "parts": [{ "part": "paragraph", "runs": [{ "text": "x", "marks": ["blink"] }] }] }),
        ] {
            assert!(
                serde_json::from_value::<Node>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        let mut tree = RenderTree {
            entity_type: "content".into(),
            subtype: "page".into(),
            id: Uuid::now_v7(),
            presentation: "full".into(),
            items: vec![Item::Field(FieldItem {
                key: "field:body".into(),
                field: "body".into(),
                label: "Body".into(),
                label_position: LabelPlacement::None,
                multiple: false,
                values: vec![composition],
                note: None,
                emphasis: Emphasis::Normal,
            })],
        };
        let items: Vec<Uuid> = tree
            .nodes()
            .filter_map(|node| match node {
                Node::Item { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(items, [a, b]);
        assert_eq!(tree.nodes().count(), 4);
        // Refusing `b` removes its part, wherever it is; the others stay.
        tree.retain_nodes(|node| !matches!(node, Node::Item { id, .. } if *id == b));
        let left: Vec<String> = tree
            .nodes()
            .map(|node| serde_json::to_value(node).expect("json")["kind"].to_string())
            .collect();
        assert_eq!(left, ["\"composition\"", "\"item\"", "\"file\""]);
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
            subtype: "article".into(),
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
