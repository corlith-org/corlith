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

use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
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
    Composition {
        parts: Vec<ShownPart>,
        /// What a design adds for the composition as a whole; none without a design.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        styles: Option<CompositionStyles>,
    },
}

/// The sheets of a designed composition and how its page is framed. Addresses and class names
/// only: the design itself never leaves the server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompositionStyles {
    /// Same-origin sheets in the order they are linked: the site's, then this composition's.
    pub sheets: Vec<String>,
    /// `theme`, `full_width` or `blank`.
    pub frame: String,
    pub hide_title: bool,
    /// Whether a line at the top of the window fills as the page is read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reading_bar: bool,
    /// Whether scrolling comes to rest at the boxes of the page, and whether they are listed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub snaps: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dots: bool,
    /// `arrow`, `words` or `ring`: the button back to the top, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_top: Option<String>,
    /// The class of the page itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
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
        /// Given on the item's own page, after the page cache ([`RenderTree::headed`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        anchor: Option<String>,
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
    /// With braces, so that one with more to it (a look, words) is read as a [`DesignedPart`]:
    /// what a kind without any keys is sent beside is dropped unseen.
    Separator {},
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
    /// A plugin's piece: what it shows is in the page's layout (`parts`), under this key. (On a
    /// designed page it is a [`DesignedPart`], which has no `key`.)
    Piece {
        key: String,
    },
    /// A part of a designed composition, of any kind ([`DesignedPart`]).
    #[serde(untagged)]
    Designed(Box<DesignedPart>),
}

/// The kinds a [`DesignedPart`] may be: every kind of part, as `part` names it.
pub const DESIGNED_PARTS: [&str; 43] = [
    "paragraph",
    "heading",
    "list",
    "quote",
    "code",
    "separator",
    "media",
    "embed",
    "columns",
    "group",
    "table",
    "box",
    "spacer",
    "button",
    "icon",
    "icon_list",
    "video",
    "audio",
    "shape_text",
    "notice",
    "tabs",
    "accordion",
    "slides",
    "flip",
    "side_panel",
    "hint",
    "counter",
    "progress",
    "rating",
    "countdown",
    "chart",
    "gallery",
    "compare",
    "map",
    "changing_text",
    "listing",
    "menu",
    "terms",
    "search",
    "trail",
    "site",
    "item",
    "piece",
];
/// The kinds that show what the site holds. The server fills them in for each viewer, after
/// everything else is decided ([`RenderTree::retain_live`]).
pub const LIVE_PARTS: [&str; 8] = [
    "listing", "menu", "terms", "search", "trail", "site", "item", "piece",
];
/// The kinds whose `items` hold parts.
const HOLDS_ITEMS: [&str; 4] = ["tabs", "accordion", "slides", "flip"];
/// The only keys an item of these may carry beside its parts, and those only a panel may: `open`,
/// and `picture`, the file behind a strip.
const ITEM_KEYS: [&str; 2] = ["title", "icon"];
const PANEL_KEYS: [&str; 2] = ["open", "picture"];
/// The only keys a [`DesignedPart`] may carry beside `part`, `look`, `node` and the parts
/// inside it: no kind has one for markup, a class or a style.
const DESIGNED_KEYS: &[&str] = &[
    "across",
    "across_on",
    "draws",
    "strips",
    "action",
    "after",
    "behind_icon",
    "between",
    "button_on",
    "datetime",
    "document",
    "down",
    "empty",
    "found",
    "layout",
    "links_home",
    "marked",
    "menu",
    "pages",
    "shows",
    "terms",
    "alt",
    "arrows",
    "at_first",
    "at_side",
    "ring",
    "corner",
    "counted",
    "before",
    "caption",
    "captions",
    "citation",
    "copies",
    "file_name",
    "numbers",
    "small",
    "closes",
    "code",
    "decimals",
    "dots",
    "end",
    "file",
    "folds_on",
    "form",
    "from",
    "header",
    "how",
    "icon",
    "icon_after",
    "items",
    "label",
    "language",
    "level",
    "line",
    "link",
    "loop",
    "muted",
    "of",
    "one_open",
    "opens_large",
    "ordered",
    "over",
    "picture",
    "places",
    "plugin",
    "plays_every",
    "plays_itself",
    "questions",
    "reversed",
    "rows",
    "runs",
    "second_text",
    "side",
    "source",
    "start",
    "text",
    "then",
    "time",
    "title",
    "to",
    "tone",
    "turns",
    "units",
    "until",
    "value",
    "words",
    "zoom",
    "button",
];

/// A shown part of a designed composition (`ShownDesignedPart` of
/// `frontend/src/types/design.ts`): the content of its kind as data, the class names of its
/// look, and what is inside it typed as every tree is, so that items and files in it are
/// resolved like any other.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DesignedPart {
    /// One of [`DESIGNED_PARTS`].
    pub part: String,
    /// `ShownLook`: class names, element, anchor, label, motion, pictures behind.
    pub look: Map<String, Value>,
    /// The leaf node of `media` and `embed`.
    pub node: Option<Node>,
    /// What the kind itself says ([`DESIGNED_KEYS`]).
    pub content: Map<String, Value>,
    pub inside: Inside,
}

/// The parts inside a [`DesignedPart`].
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Inside {
    #[default]
    None,
    /// `parts`.
    Parts(Vec<ShownPart>),
    /// `columns`.
    Columns(Vec<Vec<ShownPart>>),
    /// `items`, each with its own words and its parts.
    Items(Vec<(Map<String, Value>, Vec<ShownPart>)>),
}

impl DesignedPart {
    /// Tell `seen` of this part if it is a heading: one of level 0 only looks like one.
    fn headed(&mut self, seen: &mut dyn FnMut(Headed<'_>)) {
        let level = self.content.get("level").and_then(Value::as_u64);
        let Some(level) = level.and_then(|level| u8::try_from(level).ok()) else {
            return;
        };
        if self.part != "heading" || level == 0 {
            return;
        }
        let runs = self.content.get("runs").and_then(Value::as_array);
        let text = runs
            .into_iter()
            .flatten()
            .filter_map(|run| run["text"].as_str())
            .collect();
        let own = self.look.get("anchor").and_then(Value::as_str);
        let mut anchor = own.map(str::to_owned);
        seen(Headed::Heading {
            level,
            text,
            anchor: &mut anchor,
        });
        if let Some(anchor) = anchor {
            self.look.insert("anchor".to_owned(), Value::String(anchor));
        }
    }

    fn slots(&self) -> Vec<&Vec<ShownPart>> {
        match &self.inside {
            Inside::None => Vec::new(),
            Inside::Parts(parts) => vec![parts],
            Inside::Columns(columns) => columns.iter().collect(),
            Inside::Items(items) => items.iter().map(|(_, parts)| parts).collect(),
        }
    }

    fn slots_mut(&mut self) -> Vec<&mut Vec<ShownPart>> {
        match &mut self.inside {
            Inside::None => Vec::new(),
            Inside::Parts(parts) => vec![parts],
            Inside::Columns(columns) => columns.iter_mut().collect(),
            Inside::Items(items) => items.iter_mut().map(|(_, parts)| parts).collect(),
        }
    }

    fn read(mut map: Map<String, Value>) -> Result<Self, String> {
        fn typed<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
            serde_json::from_value(value).map_err(|error| error.to_string())
        }
        let part = match map.remove("part") {
            Some(Value::String(part)) if DESIGNED_PARTS.contains(&part.as_str()) => part,
            _ => return Err("not a kind of part".to_owned()),
        };
        let look = match map.remove("look") {
            None => Map::new(),
            Some(look) => typed(look)?,
        };
        let node = map.remove("node").map(typed).transpose()?;
        let inside = if let Some(parts) = map.remove("parts") {
            Inside::Parts(typed(parts)?)
        } else if let Some(columns) = map.remove("columns") {
            Inside::Columns(typed(columns)?)
        } else if HOLDS_ITEMS.contains(&part.as_str()) {
            let items: Vec<Map<String, Value>> =
                typed(map.remove("items").unwrap_or(Value::Array(Vec::new())))?;
            Inside::Items(
                items
                    .into_iter()
                    .map(|mut item| {
                        let parts = item.remove("parts").unwrap_or(Value::Array(Vec::new()));
                        let known = |key: &str| {
                            ITEM_KEYS.contains(&key)
                                || (part == "accordion" && PANEL_KEYS.contains(&key))
                        };
                        if let Some(key) = item.keys().find(|key| !known(key.as_str())) {
                            return Err(format!("unknown key `{key}`"));
                        }
                        if !item.get("picture").is_none_or(is_file) {
                            return Err("`picture` is no file".to_owned());
                        }
                        Ok((item, typed(parts)?))
                    })
                    .collect::<Result<_, String>>()?,
            )
        } else {
            Inside::None
        };
        if let Some(key) = map
            .keys()
            .find(|key| !DESIGNED_KEYS.contains(&key.as_str()))
        {
            return Err(format!("unknown key `{key}`"));
        }
        // The picture of a video before it plays; every other picture is a node.
        if !map
            .get("picture")
            .is_none_or(|picture| part == "video" && is_file(picture))
        {
            return Err("`picture` is no file".to_owned());
        }
        if !map.get("over").is_none_or(Value::is_boolean) {
            return Err("`over` is no yes or no".to_owned());
        }
        // A run is text, marks, a link and a colour, wherever it is.
        let fine = map.iter().all(|(key, value)| match key.as_str() {
            "runs" | "caption" => are_runs(value),
            "text" => value.is_string() || are_runs(value),
            "items" if part == "list" => are_runs(value),
            "rows" if part == "table" => are_runs(value),
            "items" if part == "icon_list" => value.as_array().is_some_and(|items| {
                items.iter().all(|item| {
                    item.as_object().is_some_and(|item| {
                        item.keys().all(|key| key == "icon" || key == "text")
                            && item.get("text").is_some_and(are_runs)
                    })
                })
            }),
            _ => true,
        });
        if !fine {
            return Err("not a run".to_owned());
        }
        Ok(Self {
            part,
            look,
            node,
            content: map,
            inside,
        })
    }
}

/// Whether `value` names a file.
fn is_file(value: &Value) -> bool {
    value.as_str().is_some_and(|id| Uuid::parse_str(id).is_ok())
}

/// Why the tree `value` cannot be read back, and in which of its parts, without a word of what it
/// says: `tabs > video: unknown key \`x\``.
pub fn unreadable(value: &Value) -> String {
    fault(value).unwrap_or_else(|| "not a render tree".to_owned())
}

fn fault(value: &Value) -> Option<String> {
    let map = match value {
        Value::Array(values) => return values.iter().find_map(fault),
        Value::Object(map) => map,
        _ => return None,
    };
    let kind = map.get("part").and_then(Value::as_str);
    let kind = kind.filter(|kind| *kind == "image" || DESIGNED_PARTS.contains(kind));
    // The innermost part says it best; what surrounds it fails only because of it.
    if let Some(inner) = map.values().find_map(fault) {
        return Some(match kind {
            Some(kind) if inner.contains(':') => format!("{kind} > {inner}"),
            Some(kind) => format!("{kind}: {inner}"),
            None => inner,
        });
    }
    if map.contains_key("part") {
        serde_json::from_value::<ShownPart>(value.clone()).err()?;
        let why = DesignedPart::read(map.clone()).err().unwrap_or_default();
        // Its own words name a key or nothing; those of the format may quote what is there.
        let own = ["unknown key `", "`picture` is", "`over` is", "not a "];
        let why = if own.iter().any(|own| why.starts_with(own)) {
            why.chars().take(80).collect()
        } else {
            "a value of another form".to_owned()
        };
        return Some(format!("{}: {why}", kind.unwrap_or("a part")));
    }
    // A leaf node: its kind, if it is one there is.
    let node = map.get("kind").and_then(Value::as_str)?;
    let known = [
        "text", "time", "link", "email", "item", "markup", "image", "file", "code",
    ];
    if known.contains(&node) {
        serde_json::from_value::<Node>(value.clone()).err()?;
        return Some(format!("a node `{node}` of another form"));
    }
    (!["composition", "field", "section"].contains(&node))
        .then(|| "a node of no known kind".to_owned())
}

/// The marks of a designed run.
const RUN_MARKS: [&str; 7] = [
    "strong",
    "emphasis",
    "code",
    "underline",
    "strike",
    "raised",
    "lowered",
];
/// The colours of a designed run: the theme's, each a fixed class.
const RUN_COLOURS: [&str; 7] = [
    "text",
    "muted",
    "background",
    "surface",
    "accent",
    "accent_text",
    "link",
];

/// Whether `value` is runs: a list of them, or lists of such lists.
fn are_runs(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().all(are_runs),
        run => is_run(run),
    }
}

fn is_run(run: &Value) -> bool {
    let one_of =
        |value: &Value, words: &[&str]| value.as_str().is_some_and(|word| words.contains(&word));
    run.as_object().is_some_and(|run| {
        run.contains_key("text")
            && run.iter().all(|(key, value)| match key.as_str() {
                "text" | "link" => value.is_string(),
                "marks" => value
                    .as_array()
                    .is_some_and(|marks| marks.iter().all(|mark| one_of(mark, &RUN_MARKS))),
                "colour" => one_of(value, &RUN_COLOURS),
                _ => false,
            })
    })
}

impl Serialize for DesignedPart {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let mut map = to.serialize_map(None)?;
        map.serialize_entry("part", &self.part)?;
        for (key, value) in &self.content {
            map.serialize_entry(key, value)?;
        }
        if let Some(node) = &self.node {
            map.serialize_entry("node", node)?;
        }
        match &self.inside {
            Inside::None => {}
            Inside::Parts(parts) => map.serialize_entry("parts", parts)?,
            Inside::Columns(columns) => map.serialize_entry("columns", columns)?,
            Inside::Items(items) => {
                #[derive(Serialize)]
                struct ShownItem<'a> {
                    #[serde(flatten)]
                    content: &'a Map<String, Value>,
                    parts: &'a Vec<ShownPart>,
                }
                let items: Vec<ShownItem<'_>> = items
                    .iter()
                    .map(|(content, parts)| ShownItem { content, parts })
                    .collect();
                map.serialize_entry("items", &items)?;
            }
        }
        if !self.look.is_empty() {
            map.serialize_entry("look", &self.look)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for DesignedPart {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Self::read(Map::deserialize(from)?).map_err(serde::de::Error::custom)
    }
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
            Self::Designed(designed) => {
                out.extend(&designed.node);
                for part in designed.slots().into_iter().flatten() {
                    part.collect(out);
                }
            }
            _ => {}
        }
    }
}

/// What holds headings in a tree.
#[derive(Debug)]
pub enum Headed<'a> {
    /// The formatted text sent under this key.
    Markup(&'a str),
    /// A heading of a composition.
    Heading {
        level: u8,
        text: String,
        /// The one it has, by the hand of whoever designed the page, or the one it gets.
        anchor: &'a mut Option<String>,
    },
}

fn headed_parts(parts: &mut [ShownPart], seen: &mut dyn FnMut(Headed<'_>)) {
    for part in parts {
        match part {
            ShownPart::Heading {
                level,
                runs,
                anchor,
            } => seen(Headed::Heading {
                level: *level,
                text: runs.iter().map(|run| run.text.as_str()).collect(),
                anchor,
            }),
            ShownPart::Columns { columns } => {
                for column in columns {
                    headed_parts(column, seen);
                }
            }
            ShownPart::Group { parts, .. } => headed_parts(parts, seen),
            ShownPart::Designed(designed) => {
                designed.headed(seen);
                for parts in designed.slots_mut() {
                    headed_parts(parts, seen);
                }
            }
            _ => {}
        }
    }
}

/// The anchors the designer of a page named, of parts of every kind.
fn own_anchors<'a>(parts: &'a [ShownPart], out: &mut Vec<&'a str>) {
    for part in parts {
        match part {
            ShownPart::Columns { columns } => {
                for column in columns {
                    own_anchors(column, out);
                }
            }
            ShownPart::Group { parts, .. } => own_anchors(parts, out),
            ShownPart::Designed(designed) => {
                out.extend(designed.look.get("anchor").and_then(Value::as_str));
                for parts in designed.slots() {
                    own_anchors(parts, out);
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
        ShownPart::Designed(designed) => {
            if !designed.node.as_mut().is_none_or(&mut *keep) {
                return false;
            }
            for parts in designed.slots_mut() {
                retain_parts(parts, keep);
            }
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
            if let Node::Composition { parts, .. } = node {
                for part in parts {
                    part.collect(&mut out);
                }
            }
        }
        out.into_iter()
    }

    /// The anchors the designer of the page gave parts: no other heading may get one of them.
    pub fn own_anchors(&self) -> Vec<&str> {
        let mut out = Vec::new();
        let fields = self.items.iter().flat_map(Item::fields);
        for node in fields.flat_map(|field| field.values.iter()) {
            if let Node::Composition { parts, .. } = node {
                own_anchors(parts, &mut out);
            }
        }
        out
    }

    /// Everything that holds headings, in the order it is shown.
    pub fn headed(&mut self, mut seen: impl FnMut(Headed<'_>)) {
        for field in self.fields_mut() {
            for node in &mut field.values {
                match node {
                    Node::Markup { key, .. } => seen(Headed::Markup(key)),
                    Node::Composition { parts, .. } => headed_parts(parts, &mut seen),
                    _ => {}
                }
            }
        }
    }

    /// Keep the nodes `keep` accepts (it may change them, as the server fills titles), at
    /// every level: a field's values, and the images, files and embedded items inside its
    /// compositions (a refused one leaves its part out). Fields and sections left empty stay
    /// until [`prune_empty`](Self::prune_empty).
    pub fn retain_nodes(&mut self, mut keep: impl FnMut(&mut Node) -> bool) {
        for field in self.fields_mut() {
            field.values.retain_mut(|node| match node {
                Node::Composition { parts, .. } => {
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

    /// Every part of a kind of [`LIVE_PARTS`], in order, wherever it is in the tree's
    /// compositions; `keep` may fill it in, and takes it out by refusing it.
    pub fn retain_live(&mut self, mut keep: impl FnMut(&mut DesignedPart) -> bool) {
        fn visit(parts: &mut Vec<ShownPart>, keep: &mut dyn FnMut(&mut DesignedPart) -> bool) {
            parts.retain_mut(|part| match part {
                ShownPart::Columns { columns } => {
                    for column in columns {
                        visit(column, keep);
                    }
                    true
                }
                ShownPart::Group { parts, .. } => {
                    visit(parts, keep);
                    true
                }
                ShownPart::Designed(part) => {
                    for parts in part.slots_mut() {
                        visit(parts, keep);
                    }
                    !LIVE_PARTS.contains(&part.part.as_str()) || keep(part)
                }
                _ => true,
            });
        }
        for field in self.fields_mut() {
            for node in &mut field.values {
                if let Node::Composition { parts, .. } = node {
                    visit(parts, &mut keep);
                }
            }
        }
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

    /// Each key holds only what the site sends under it.
    #[test]
    fn a_picture_is_a_file_and_over_is_yes_or_no() {
        let file = Uuid::now_v7();
        let read = |part: Value| serde_json::from_value::<ShownPart>(part).is_ok();
        let holds = |part: &str, item: Value| read(json!({ "part": part, "items": [item] }));
        assert!(holds(
            "accordion",
            json!({ "title": "x", "open": true, "picture": file, "parts": [] })
        ));
        assert!(!holds(
            "accordion",
            json!({ "title": "x", "picture": "https://elsewhere.example/x.png", "parts": [] })
        ));
        assert!(!holds(
            "accordion",
            json!({ "title": "x", "picture": { "kind": "image" }, "parts": [] })
        ));
        for part in ["tabs", "slides", "flip"] {
            assert!(holds(part, json!({ "title": "x", "parts": [] })));
            assert!(
                !holds(part, json!({ "title": "x", "picture": file, "parts": [] })),
                "{part}"
            );
        }
        assert!(read(
            json!({ "part": "video", "title": "x", "picture": file })
        ));
        assert!(!read(
            json!({ "part": "video", "title": "x", "picture": "x" })
        ));
        assert!(!read(
            json!({ "part": "box", "parts": [], "picture": file })
        ));
        let over = |over: Value| read(json!({ "part": "countdown", "over": over }));
        assert!(over(json!(true)));
        for odd in [json!("yes"), json!(1), json!({ "href": "/" })] {
            assert!(!over(odd.clone()), "{odd}");
        }
    }

    /// What is written to the log names the part and the key, and quotes nothing of the page.
    #[test]
    fn why_a_tree_cannot_be_read_is_said_without_its_content() {
        let tree = |parts: Value| {
            json!({ "entity_type": "content", "subtype": "page", "id": Uuid::now_v7(), "presentation": "full", "items": [
            { "kind": "field", "key": "field:body", "field": "body", "label": "Body", "label_position": "none", "multiple": false, "values": [{ "kind": "composition", "parts": parts }] },
        ] })
        };
        let secret = json!({ "part": "paragraph", "runs": [{ "text": "zebra" }] });
        let fine = tree(json!([secret]));
        assert!(serde_json::from_value::<RenderTree>(fine.clone()).is_ok());
        assert_eq!(fault(&fine), None);
        for (part, why) in [
            (
                json!({ "part": "video", "title": "zebra", "wings": 2 }),
                "video: unknown key `wings`",
            ),
            (
                json!({ "part": "tabs", "items": [{ "title": "zebra", "parts": [{ "part": "countdown", "over": "zebra" }] }] }),
                "tabs > countdown: `over` is no yes or no",
            ),
            (
                json!({ "part": "heading", "level": 2, "runs": "zebra", "look": "zebra" }),
                "heading: a value of another form",
            ),
            (json!({ "part": "zebra" }), "a part: not a kind of part"),
            (
                json!({ "part": "media", "node": { "kind": "image", "file": "zebra", "alt": "zebra" } }),
                "media: a node `image` of another form",
            ),
        ] {
            let broken = tree(json!([secret, part]));
            assert!(
                serde_json::from_value::<RenderTree>(broken.clone()).is_err(),
                "{part}"
            );
            assert_eq!(unreadable(&broken), why);
        }
        assert_eq!(unreadable(&json!({ "zebra": 1 })), "not a render tree");
    }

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
            styles: None,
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
                            parts: vec![
                                ShownPart::Embed { node: item(b) },
                                ShownPart::Separator {},
                            ],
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
    fn designed_parts_have_a_closed_shape_and_their_leaves_are_nodes() {
        let (item, file) = (Uuid::now_v7(), Uuid::now_v7());
        let parts = json!([
            { "part": "box", "look": { "class": "d-abcdefghij", "element": "section" }, "parts": [
                { "part": "paragraph", "runs": [{ "text": "x", "marks": ["underline"], "colour": "accent" }] },
                { "part": "tabs", "label": "T", "items": [
                    { "title": "One", "parts": [
                        { "part": "embed", "look": { "class": "s-card" }, "node": { "kind": "item", "entity_type": "content", "id": item, "title": "", "link": true } },
                    ] },
                ] },
                { "part": "columns", "look": { "anchor": "here" }, "columns": [
                    [{ "part": "media", "opens_large": true, "node": { "kind": "file", "file": file } }],
                ] },
            ] },
        ]);
        let mut node: Node =
            serde_json::from_value(json!({ "kind": "composition", "parts": parts, "styles": {
                "sheets": ["/design-styles/site/0123456789abcdef.css"], "frame": "blank", "hide_title": true } }))
            .expect("read");
        assert_eq!(serde_json::to_value(&node).expect("json")["parts"], parts);
        let Node::Composition { parts, .. } = &mut node else {
            panic!("a composition");
        };
        let mut leaves = Vec::new();
        for part in parts.iter() {
            part.collect(&mut leaves);
        }
        assert_eq!(leaves.len(), 2, "{leaves:?}");
        retain_parts(parts, &mut |node| !matches!(node, Node::Item { .. }));
        let left = serde_json::to_value(&*parts).expect("json");
        assert_eq!(left[0]["parts"][1]["items"][0]["parts"], json!([]));
        assert_eq!(left[0]["parts"][2]["columns"][0][0]["part"], "media");
        for bad in [
            json!({ "part": "html", "look": {}, "text": "<b>" }),
            json!({ "part": "box", "parts": [], "html": "<b>" }),
            json!({ "part": "box", "parts": [{ "part": "script" }] }),
            json!({ "part": "tabs", "items": [{ "title": "x", "parts": [], "style": "x" }] }),
            json!({ "part": "notice", "text": [{ "text": "x", "colour": "#ff0000" }] }),
            json!({ "part": "notice", "text": [{ "text": "x", "style": "color:red" }] }),
        ] {
            assert!(
                serde_json::from_value::<ShownPart>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        for never in [
            "class",
            "style",
            "html",
            "id",
            "design",
            "conditions",
            "name",
        ] {
            assert!(!DESIGNED_KEYS.contains(&never));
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
