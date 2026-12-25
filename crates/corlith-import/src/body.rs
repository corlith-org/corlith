//! An entry's markup, made into the parts of a composition or into markup for a formatted text
//! field.
//!
//! A body is read once ([`Body::read`]): the markup parsed within the bounds of `corlith-text`,
//! what has no place anywhere (scripts, forms) taken out, comments that delimit blocks undone,
//! blank lines made paragraphs. From that one tree come both forms, and each says what it could
//! not keep ([`Loss`]): the caller takes the parts when they lose nothing the markup would keep
//! ([`Converted::parts_are_whole`]).
//!
//! **Neither form is trusted.** The parts pass `corlith_composition::check` here and again when
//! they are saved; the markup is still to be sanitised.

use std::collections::BTreeMap;

use corlith_composition::check::{InlineRules, Limits as PartLimits, check, check_link};
use corlith_composition::{Composition, CompositionSettings, KindOptions, Mark, Part, Run};
use corlith_core::Identifier;
use corlith_text::{Limits, MarkupNode as Node, TextError, read_markup};
use uuid::Uuid;

use crate::model::{left_out_of_text, plain_line};

/// What a body held that its new form does not, or holds otherwise. In the order they are told.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Loss {
    // What markup keeps and parts do not.
    Formatting,
    NestedList,
    MergedCells,
    NestedBlock,
    NotOffered(&'static str),
    // What neither keeps as it was.
    ImageAway,
    ImageText,
    HeadingLevel,
    Link,
    Embedded,
    Script,
    Form,
    Layout,
    /// A block the importer does not know, by name.
    Block(String),
    /// A short code, by name.
    ShortCode(String),
}

impl Loss {
    /// Whether the markup form keeps what the parts lose.
    fn only_in_parts(&self) -> bool {
        matches!(
            self,
            Self::Formatting
                | Self::NestedList
                | Self::MergedCells
                | Self::NestedBlock
                | Self::NotOffered(_)
        )
    }
}

impl std::fmt::Display for Loss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Formatting => "formatting that parts do not have was left out (its text is kept)",
            Self::NestedList => "a list inside a list was made one list",
            Self::MergedCells => "a table's merged cells were made single ones",
            Self::NestedBlock => "a block inside a quote, a list or a cell was made text of it",
            Self::NotOffered(kind) => {
                return write!(f, "the field offers no {kind}: its text was kept");
            }
            Self::ImageAway => "an image was not brought: its address is kept as a link",
            Self::ImageText => {
                "an image has no text that stands for it: its caption or name was used"
            }
            Self::HeadingLevel => "a heading was given a level the field offers",
            Self::Link => "a link that would lead nowhere was made plain text",
            Self::Embedded => "something embedded was made a link to its address",
            Self::Script => "a script, a style or a drawing was left out",
            Self::Form => "a form was left out",
            Self::Layout => "columns were put one below the other",
            Self::Block(name) => {
                return write!(f, "the block `{name}` is not known: its text was kept");
            }
            Self::ShortCode(name) => {
                return write!(f, "the short code `[{name}]` was kept as text");
            }
        })
    }
}

/// How often each loss was met.
pub(crate) type Losses = BTreeMap<Loss, u64>;

/// The most blocks and short codes named for one body; the rest are not named.
const MAX_NAMED: usize = 50;

fn note(losses: &mut Losses, loss: Loss) {
    if losses.len() < MAX_NAMED || losses.contains_key(&loss) {
        *losses.entry(loss).or_default() += 1;
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BodyError {
    #[error("the body is too long, nests too deep or holds too much markup")]
    TooMuch(#[from] TextError),
}

/// A file as a body names it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ImageRef {
    /// The foreign id, when the body gives one.
    pub id: Option<String>,
    pub address: String,
}

/// A file of the old site that is here now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundFile {
    pub id: Uuid,
    /// The text that stands for it, by the old site's library.
    pub alt: String,
    pub title: String,
}

/// What a body is read against: the old site, and which of its files are here.
pub trait Site {
    /// The host the old site answered at.
    fn host(&self) -> &str;
    /// The file, if it was brought.
    fn brought(&self, file: &ImageRef) -> Option<FoundFile>;
    /// Whether `address` is a file of the old site's library.
    fn is_file(&self, address: &str) -> bool;
}

/// What the composition field takes.
#[derive(Debug, Clone)]
pub struct Shape {
    pub settings: CompositionSettings,
    pub rules: InlineRules,
}

/// A body read.
#[derive(Debug, Clone)]
pub struct Body {
    nodes: Vec<Node>,
    losses: Losses,
}

/// A body in one form.
#[derive(Debug, Clone)]
pub struct Converted<T> {
    pub value: T,
    pub losses: BTreeMap<Loss, u64>,
}

impl<T> Converted<T> {
    /// Whether nothing was lost that the markup form would keep.
    pub fn parts_are_whole(&self) -> bool {
        !self.losses.keys().any(Loss::only_in_parts)
    }
}

/// Blocks whose markup says everything they hold.
const KNOWN_BLOCKS: &[&str] = &[
    "paragraph",
    "heading",
    "list",
    "list-item",
    "quote",
    "pullquote",
    "image",
    "gallery",
    "code",
    "preformatted",
    "verse",
    "table",
    "separator",
    "spacer",
    "html",
    "freeform",
    "group",
    "more",
    "nextpage",
    "embed",
    "video",
    "audio",
    "file",
    "buttons",
    "button",
    "cover",
    "details",
];

const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

fn is_block(node: &Node) -> bool {
    BLOCKS.contains(&node.name())
}

fn element(name: &str, attributes: &[(&str, &str)], children: Vec<Node>) -> Node {
    Node::Element {
        name: name.to_owned(),
        attributes: attributes
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
        children,
    }
}

impl Body {
    pub fn read(markup: &str) -> Result<Self, BodyError> {
        let read = read_markup(markup, &Limits::DEFAULT)?;
        let mut losses = Losses::new();
        let nodes = tidied(read, false, &mut losses);
        Ok(Self {
            nodes: paragraphs(nodes),
            losses,
        })
    }

    /// The files of the old site the body shows or links to.
    pub fn files(&self, site: &dyn Site) -> Vec<ImageRef> {
        let mut found = Vec::new();
        let mut left: Vec<&Node> = self.nodes.iter().rev().collect();
        while let Some(node) = left.pop() {
            match node.name() {
                "img" => found.extend(image_ref(node, site)),
                "a" => found.extend(
                    node.attribute("href")
                        .map(|href| absolute(href, site))
                        .filter(|address| site.is_file(address))
                        .map(|address| ImageRef { id: None, address }),
                ),
                _ => {}
            }
            left.extend(node.children().iter().rev());
        }
        found.sort();
        found.dedup();
        found
    }

    /// The body as the parts of a composition: `None` when the field would not take them.
    pub fn parts(&self, site: &dyn Site, shape: &Shape) -> Converted<Option<Composition>> {
        let mut builder = Builder {
            site,
            shape,
            parts: Vec::new(),
            losses: self.losses.clone(),
            line: Line::default(),
        };
        builder.blocks(&self.nodes);
        builder.flush();
        let composition = Composition {
            parts: builder.parts,
            design: None,
        };
        let value = serde_json::to_value(&composition)
            .ok()
            .and_then(|value| check(&value, &shape.settings, &shape.rules).ok());
        Converted {
            value,
            losses: builder.losses,
        }
    }

    /// The body as markup, still to be sanitised.
    pub fn markup(&self, site: &dyn Site) -> Converted<String> {
        let mut writer = Writer {
            site,
            out: String::new(),
            losses: self.losses.clone(),
        };
        for node in &self.nodes {
            writer.node(node);
            if is_block(node) {
                writer.out.push('\n');
            }
        }
        Converted {
            value: writer.out.trim().to_owned(),
            losses: writer.losses,
        }
    }
}

/// The text of `markup`, its elements gone and its references resolved. What does not parse
/// within bounds is given back as it is: it is text either way.
pub(crate) fn plain_text(markup: &str) -> String {
    if !markup.contains(['<', '&']) {
        return markup.trim().to_owned();
    }
    let Ok(nodes) = read_markup(markup, &Limits::DEFAULT) else {
        return markup.trim().to_owned();
    };
    let mut losses = Losses::new();
    let nodes = paragraphs(tidied(nodes, false, &mut losses));
    let blocks: Vec<String> = nodes
        .iter()
        .map(|node| all_text(std::slice::from_ref(node)).trim().to_owned())
        .filter(|text| !text.is_empty())
        .collect();
    blocks.join("\n\n")
}

impl Body {
    /// The body's text alone.
    pub fn text(&self) -> String {
        let blocks: Vec<String> = self
            .nodes
            .iter()
            .map(|node| all_text(std::slice::from_ref(node)).trim().to_owned())
            .filter(|text| !text.is_empty())
            .collect();
        blocks.join("\n\n")
    }
}

fn all_text(nodes: &[Node]) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            Node::Text(text) => {
                out.extend(text.chars().filter(|c| *c == '\n' || !left_out_of_text(*c)))
            }
            Node::Comment(_) => {}
            Node::Element { name, children, .. } => {
                if name == "br" {
                    out.push('\n');
                }
                out.push_str(&all_text(children));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------------------

/// `nodes` without what has no place anywhere. `raw`: inside code, where brackets are text.
fn tidied(nodes: Vec<Node>, raw: bool, losses: &mut Losses) -> Vec<Node> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            Node::Text(text) => {
                if !raw {
                    short_codes(&text, losses);
                }
                out.push(Node::Text(text));
            }
            Node::Comment(text) => out.extend(block_marker(&text, losses)),
            Node::Element {
                name,
                attributes,
                children,
            } => match name.as_str() {
                "" | "script" | "style" | "template" | "noscript" | "link" | "meta" | "title" => {
                    note(losses, Loss::Script);
                }
                "input" | "button" | "select" | "textarea" | "form" => {
                    note(losses, Loss::Form);
                }
                "iframe" | "video" | "audio" | "embed" | "object" => {
                    note(losses, Loss::Embedded);
                    let shown = Node::Element {
                        name,
                        attributes,
                        children,
                    };
                    let address = shown
                        .attribute("src")
                        .or_else(|| shown.attribute("data"))
                        .or_else(|| {
                            shown
                                .children()
                                .iter()
                                .find(|child| child.name() == "source")
                                .and_then(|child| child.attribute("src"))
                        })
                        .unwrap_or_default()
                        .to_owned();
                    if !address.is_empty() {
                        let link = element(
                            "a",
                            &[("href", &address)],
                            vec![Node::Text(address.clone())],
                        );
                        out.push(element("p", &[], vec![link]));
                    }
                }
                _ => {
                    let raw = raw || matches!(name.as_str(), "pre" | "code");
                    let mut children = tidied(children, raw, losses);
                    let holds_blocks = matches!(
                        name.as_str(),
                        "blockquote" | "div" | "section" | "article" | "aside" | "main" | "center"
                    );
                    let blank_line = |child: &Node| matches!(child, Node::Text(text) if blank_line(text).is_some());
                    if holds_blocks && children.iter().any(blank_line) {
                        children = paragraphs(children);
                    }
                    out.push(Node::Element {
                        name,
                        attributes,
                        children,
                    });
                }
            },
        }
    }
    out
}

/// What the comment `text` leaves behind: nothing, or the words of a block that has no markup
/// of its own.
fn block_marker(text: &str, losses: &mut Losses) -> Option<Node> {
    let marker = text.trim().strip_prefix("wp:")?;
    let empty = marker.ends_with('/');
    let marker = marker.trim_end_matches('/').trim();
    let name = marker.split_whitespace().next()?;
    let name = name.strip_prefix("core/").unwrap_or(name);
    if KNOWN_BLOCKS.contains(&name) {
        return None;
    }
    if matches!(name, "columns" | "column") {
        if name == "columns" {
            note(losses, Loss::Layout);
        }
        return None;
    }
    note(losses, Loss::Block(plain_line(name, 60)));
    empty.then(|| {
        element(
            "p",
            &[],
            vec![Node::Text(format!("[{}]", plain_line(marker, 500)))],
        )
    })
}

/// Note the short codes in `text`: `[name …]` with a name of two or more lower-case letters,
/// digits, `_` or `-`.
fn short_codes(text: &str, losses: &mut Losses) {
    for piece in text.split('[').skip(1) {
        let name: String = piece
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
            .take(61)
            .collect();
        let begins = name.starts_with(|c: char| c.is_ascii_lowercase());
        let after = piece[name.len()..].chars().next();
        let closed = piece.contains(']');
        if begins
            && (2..=60).contains(&name.len())
            && closed
            && matches!(after, Some(']' | ' ' | '/' | '\n'))
        {
            note(losses, Loss::ShortCode(name));
        }
    }
}

/// Where the first blank line of `text` begins and ends.
fn blank_line(text: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(found) = text[from..].find('\n') {
        let begin = from + found;
        let rest = &text[begin + 1..];
        let spaces = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if rest[spaces..].starts_with('\n') {
            let after = rest[spaces..].trim_start_matches(['\n', ' ', '\t']);
            return Some((begin, text.len() - after.len()));
        }
        from = begin + 1;
    }
    None
}

/// `nodes` with every run of text that stands in no block put into paragraphs, split at blank
/// lines; a single line end in it is a line break.
fn paragraphs(nodes: Vec<Node>) -> Vec<Node> {
    fn flush(line: &mut Vec<Node>, out: &mut Vec<Node>) {
        let blank = |node: &Node| {
            node.name() == "br" || matches!(node, Node::Text(text) if text.trim().is_empty())
        };
        while line.last().is_some_and(blank) {
            line.pop();
        }
        let begin = line.iter().take_while(|node| blank(node)).count();
        let held: Vec<Node> = line.drain(..).skip(begin).collect();
        if !held.is_empty() {
            out.push(element("p", &[], held));
        }
    }
    fn lines(text: &str, line: &mut Vec<Node>) {
        for (index, piece) in text.split('\n').enumerate() {
            if index > 0 {
                line.push(element("br", &[], Vec::new()));
            }
            if !piece.is_empty() {
                line.push(Node::Text(piece.to_owned()));
            }
        }
    }
    let mut out = Vec::new();
    let mut line = Vec::new();
    for node in nodes {
        match node {
            Node::Text(text) => {
                let mut rest = text.as_str();
                while let Some((begin, end)) = blank_line(rest) {
                    lines(&rest[..begin], &mut line);
                    flush(&mut line, &mut out);
                    rest = &rest[end..];
                }
                lines(rest, &mut line);
            }
            block if is_block(&block) => {
                flush(&mut line, &mut out);
                out.push(block);
            }
            inline => line.push(inline),
        }
    }
    flush(&mut line, &mut out);
    out
}

// ---------------------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------------------

/// `address` in full, when it is written without its scheme or its host.
fn absolute(address: &str, site: &dyn Site) -> String {
    let address = address.trim();
    if address.starts_with("//") {
        format!("https:{address}")
    } else if address.starts_with('/') {
        format!("https://{}{address}", site.host())
    } else {
        address.to_owned()
    }
}

fn image_ref(image: &Node, site: &dyn Site) -> Option<ImageRef> {
    let address = absolute(image.attribute("src")?, site);
    let web = address.starts_with("https://") || address.starts_with("http://");
    let id = image
        .attribute("class")
        .unwrap_or_default()
        .split_whitespace()
        .find_map(|class| class.strip_prefix("wp-image-"))
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_owned);
    web.then_some(ImageRef { id, address })
}

/// The path (with query and fragment) of `address`, if it is on the old site.
fn own_path<'a>(address: &'a str, site: &dyn Site) -> Option<&'a str> {
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    (host.eq_ignore_ascii_case(site.host())).then_some(path)
}

/// Where the link `href` of the old site leads from here: a brought file's address, a path of
/// this site (the old addresses are kept as redirects), or the address as it is.
fn link_address(href: &str, site: &dyn Site) -> String {
    let address = absolute(href, site);
    if site.is_file(&address) {
        let named = ImageRef {
            id: None,
            address: address.clone(),
        };
        return match site.brought(&named) {
            Some(file) => file_address(file.id),
            None => address,
        };
    }
    match own_path(&address, site) {
        Some("") => "/".to_owned(),
        Some(path) if path.starts_with('/') && !path.starts_with("//") => path.to_owned(),
        Some(path) => format!("/{}", path.trim_start_matches('/')),
        None => address,
    }
}

fn file_address(id: Uuid) -> String {
    format!("/files/{id}")
}

/// The last piece of an address, for want of better words.
fn last_piece(address: &str) -> String {
    let path = address.split(['?', '#']).next().unwrap_or_default();
    plain_line(path.rsplit('/').next().unwrap_or_default(), 200)
}

// ---------------------------------------------------------------------------------------
// Parts
// ---------------------------------------------------------------------------------------

/// Inline text being gathered.
#[derive(Debug, Default)]
struct Line {
    runs: Vec<Run>,
    /// A space is due before the next word, as it was written: its marks and link.
    space: Option<(Vec<Mark>, Option<String>)>,
}

impl Line {
    fn push(&mut self, text: &str, marks: &[Mark], link: Option<&str>) {
        for c in text.chars() {
            if c.is_whitespace() {
                if self.space.is_none() && !self.at_line_start() {
                    self.space = Some((marks.to_vec(), link.map(str::to_owned)));
                }
                continue;
            }
            if left_out_of_text(c) {
                continue;
            }
            if let Some((marks, link)) = self.space.take() {
                self.put(' ', &marks, link.as_deref());
            }
            self.put(c, marks, link);
        }
    }

    fn at_line_start(&self) -> bool {
        self.runs.last().is_none_or(|run| run.text.ends_with('\n'))
    }

    fn line_break(&mut self) {
        self.space = None;
        if !self.runs.is_empty() {
            self.put('\n', &[], None);
        }
    }

    /// The end of a block, or its beginning: a new line, unless one has just begun.
    fn block_edge(&mut self) {
        if !self.at_line_start() {
            self.line_break();
        }
    }

    fn put(&mut self, c: char, marks: &[Mark], link: Option<&str>) {
        // `len` counts bytes: a run is never longer in characters.
        if let Some(run) = self.runs.last_mut()
            && run.text.len() < PartLimits::RUN_CHARS - 4
            && run.marks == marks
            && run.link.as_deref() == link
        {
            run.text.push(c);
            return;
        }
        self.runs.push(Run {
            text: c.to_string(),
            marks: marks.to_vec(),
            link: link.map(str::to_owned),
            colour: None,
        });
    }

    fn take(&mut self) -> Vec<Run> {
        self.space = None;
        let mut runs = std::mem::take(&mut self.runs);
        while let Some(run) = runs.last_mut() {
            run.text.truncate(run.text.trim_end().len());
            if !run.text.is_empty() {
                break;
            }
            runs.pop();
        }
        runs
    }
}

struct Builder<'a> {
    site: &'a dyn Site,
    shape: &'a Shape,
    parts: Vec<Part>,
    losses: Losses,
    line: Line,
}

/// What an inline element does to its text.
#[derive(Clone, Default)]
struct Style {
    marks: Vec<Mark>,
    link: Option<String>,
    /// Images are parts of their own here, not text.
    images: bool,
}

impl Builder<'_> {
    fn note(&mut self, loss: Loss) {
        note(&mut self.losses, loss);
    }

    fn id(&self) -> String {
        format!("i{}", self.parts.len() + 1)
    }

    fn offers(&self, kind: &str) -> bool {
        self.shape.settings.kind(kind).is_some()
    }

    /// End the paragraph being gathered.
    fn flush(&mut self) {
        let runs = self.line.take();
        for chunk in runs.chunks(PartLimits::RUNS) {
            let id = self.id();
            self.parts.push(Part::Paragraph {
                id,
                text: chunk.to_vec(),
            });
        }
    }

    fn blocks(&mut self, nodes: &[Node]) {
        for node in nodes {
            self.block(node);
        }
    }

    fn block(&mut self, node: &Node) {
        let loose = Style {
            images: true,
            ..Style::default()
        };
        if !is_block(node) {
            self.inline(node, &loose);
            return;
        }
        self.flush();
        let children = node.children();
        match node.name() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.heading(node),
            "ul" | "ol" => self.list(node),
            "blockquote" => self.quote(node),
            "pre" => self.code(node),
            "hr" => {
                if self.offers("separator") {
                    let id = self.id();
                    self.parts.push(Part::Separator {
                        id,
                        text: None,
                        icon: None,
                    });
                }
            }
            "table" => self.table(node),
            "figure" => self.figure(node),
            "dl" | "details" => {
                self.note(Loss::NestedBlock);
                self.blocks(children);
            }
            _ => self.blocks(children),
        }
        self.flush();
    }

    /// `node` as text of the line being gathered; a block in it begins a new line.
    fn inline(&mut self, node: &Node, style: &Style) {
        let (name, children) = match node {
            Node::Text(text) => {
                self.line.push(text, &style.marks, style.link.as_deref());
                return;
            }
            Node::Comment(_) => return,
            Node::Element { name, children, .. } => (name.as_str(), children),
        };
        let mut style = style.clone();
        match name {
            "br" => {
                self.line.line_break();
                return;
            }
            "img" => {
                self.image_in_text(node, &style);
                return;
            }
            "strong" | "b" => self.mark(&mut style, Mark::Strong),
            "em" | "i" | "cite" | "dfn" | "var" => self.mark(&mut style, Mark::Emphasis),
            "code" | "kbd" | "samp" | "tt" => self.mark(&mut style, Mark::Code),
            "a" => {
                let link = node
                    .attribute("href")
                    .map(|href| link_address(href, self.site))
                    .filter(|_| style.link.is_none());
                if let Some(link) = link {
                    if check_link(&link, &self.shape.rules).is_none() {
                        style.link = Some(link);
                    } else {
                        self.note(Loss::Link);
                    }
                }
            }
            "sub" | "sup" | "del" | "s" | "strike" | "ins" | "u" | "mark" | "q" | "ruby" => {
                self.note(Loss::Formatting);
            }
            _ if is_block(node) => {
                if !matches!(name, "p" | "div") {
                    self.note(Loss::NestedBlock);
                }
                self.line.block_edge();
                for child in children {
                    self.inline(child, &style);
                }
                self.line.block_edge();
                return;
            }
            _ => {}
        }
        for child in children {
            self.inline(child, &style);
        }
    }

    fn mark(&mut self, style: &mut Style, mark: Mark) {
        let rules = &self.shape.rules;
        let allowed = match mark {
            Mark::Strong => rules.strong,
            Mark::Emphasis => rules.emphasis,
            Mark::Code => rules.code,
            // Only a designed field's; nothing here makes one.
            Mark::Underline | Mark::Strike | Mark::Raised | Mark::Lowered => false,
        };
        if !allowed {
            self.note(Loss::Formatting);
        } else if !style.marks.contains(&mark) {
            style.marks.push(mark);
            style.marks.sort_unstable();
        }
    }

    fn image_in_text(&mut self, image: &Node, style: &Style) {
        if style.images {
            if let Some(part) = self.image(image, Vec::new()) {
                self.flush();
                self.parts.push(part);
                return;
            }
        } else if image_ref(image, self.site).is_some_and(|at| self.site.brought(&at).is_some()) {
            self.note(Loss::NestedBlock);
        }
        self.image_as_link(image, style);
    }

    /// The image's own text, as a link to where it was.
    fn image_as_link(&mut self, image: &Node, style: &Style) {
        let Some(at) = image_ref(image, self.site) else {
            return;
        };
        self.note(Loss::ImageAway);
        let alt = plain_line(image.attribute("alt").unwrap_or_default(), 500);
        let words = if alt.is_empty() {
            last_piece(&at.address)
        } else {
            alt
        };
        let link =
            Some(at.address).filter(|address| check_link(address, &self.shape.rules).is_none());
        self.line.push(&words, &style.marks, link.as_deref());
    }

    /// The image as a part, if its file is here and the field offers images.
    fn image(&mut self, image: &Node, caption: Vec<Run>) -> Option<Part> {
        let at = image_ref(image, self.site)?;
        let file = self.site.brought(&at)?;
        if !self.offers("image") {
            self.note(Loss::NotOffered("image"));
            return None;
        }
        let own = plain_line(
            image.attribute("alt").unwrap_or_default(),
            PartLimits::SHORT_CHARS,
        );
        let library = plain_line(&file.alt, PartLimits::SHORT_CHARS);
        let alt = if !own.is_empty() {
            own
        } else if !library.is_empty() {
            library
        } else {
            self.note(Loss::ImageText);
            let words: String = caption.iter().map(|run| run.text.as_str()).collect();
            [words, file.title, last_piece(&at.address)]
                .iter()
                .map(|text| plain_line(text, PartLimits::SHORT_CHARS))
                .find(|text| !text.is_empty())
                .unwrap_or_else(|| "Image".to_owned())
        };
        Some(Part::Image {
            id: self.id(),
            file: file.id,
            alt,
            caption,
            link: None,
            opens_large: None,
            small: None,
        })
    }

    /// The runs of `nodes` as one piece of text, images and blocks in it made text.
    fn runs(&mut self, nodes: &[Node]) -> Vec<Run> {
        let before = std::mem::take(&mut self.line);
        for node in nodes {
            self.inline(node, &Style::default());
        }
        let mut runs = self.line.take();
        self.line = before;
        if runs.len() > PartLimits::RUNS {
            self.note(Loss::Formatting);
            let text: String = runs.iter().map(|run| run.text.as_str()).collect();
            let mut plain = Line::default();
            for c in text.chars() {
                plain.put(c, &[], None);
            }
            runs = plain.take();
        }
        runs
    }

    fn heading(&mut self, node: &Node) {
        let text = self.runs(node.children());
        // An image in a heading, and nothing else: the image.
        if text.is_empty() {
            return;
        }
        let level = node
            .name()
            .as_bytes()
            .get(1)
            .map_or(2, |digit| digit - b'0');
        let Some(KindOptions::Heading(options)) = self.shape.settings.kind("heading") else {
            self.note(Loss::NotOffered("heading"));
            let id = self.id();
            self.parts.push(Part::Paragraph { id, text });
            return;
        };
        let near = options
            .levels
            .iter()
            .copied()
            .min_by_key(|offered| offered.abs_diff(level))
            .unwrap_or(level);
        if near != level {
            self.note(Loss::HeadingLevel);
        }
        let id = self.id();
        self.parts.push(Part::Heading {
            id,
            level: near,
            text,
            link: None,
        });
    }

    fn list(&mut self, node: &Node) {
        let mut items = Vec::new();
        self.items(node, &mut items);
        if items.is_empty() {
            return;
        }
        if !self.offers("list") {
            self.note(Loss::NotOffered("list"));
            for text in items {
                let id = self.id();
                self.parts.push(Part::Paragraph { id, text });
            }
            return;
        }
        let id = self.id();
        self.parts.push(Part::List {
            id,
            ordered: node.name() == "ol",
            items,
            icon: None,
        });
    }

    /// The items of a list, those of the lists in it after the item that holds them.
    fn items(&mut self, list: &Node, items: &mut Vec<Vec<Run>>) {
        for item in list.children() {
            let nested = |node: &Node| matches!(node.name(), "ul" | "ol");
            if nested(item) {
                self.note(Loss::NestedList);
                self.items(item, items);
                continue;
            }
            let (inner, own): (Vec<Node>, Vec<Node>) =
                item.children().iter().cloned().partition(nested);
            let runs = match item {
                Node::Element { .. } => self.runs(&own),
                _ => self.runs(std::slice::from_ref(item)),
            };
            if !runs.is_empty() {
                items.push(runs);
            }
            for list in &inner {
                self.note(Loss::NestedList);
                self.items(list, items);
            }
        }
    }

    fn quote(&mut self, node: &Node) {
        let (cites, said): (Vec<Node>, Vec<Node>) = node
            .children()
            .iter()
            .cloned()
            .partition(|child| matches!(child.name(), "cite" | "footer"));
        let text = self.runs(&said);
        let citation = plain_line(&all_text(&cites), PartLimits::SHORT_CHARS);
        if text.is_empty() && citation.is_empty() {
            return;
        }
        let id = self.id();
        if !self.offers("quote") {
            self.note(Loss::NotOffered("quote"));
            self.parts.push(Part::Paragraph { id, text });
            return;
        }
        self.parts.push(Part::Quote {
            id,
            text,
            citation: Some(citation).filter(|citation| !citation.is_empty()),
        });
    }

    fn code(&mut self, node: &Node) {
        let text = all_text(node.children());
        let text = text.trim_matches('\n');
        if text.trim().is_empty() {
            return;
        }
        let id = self.id();
        let Some(KindOptions::Code(options)) = self.shape.settings.kind("code") else {
            self.note(Loss::NotOffered("code"));
            let text = self.runs(node.children());
            self.parts.push(Part::Paragraph { id, text });
            return;
        };
        let language = std::iter::once(node)
            .chain(node.children())
            .filter_map(|node| node.attribute("class"))
            .flat_map(str::split_whitespace)
            .find_map(|class| class.strip_prefix("language-"))
            .and_then(|name| Identifier::new(name).ok())
            .filter(|name| options.languages.is_empty() || options.languages.contains(name));
        self.parts.push(Part::Code {
            id,
            text: text.to_owned(),
            language,
            file_name: None,
            numbers: None,
            copies: None,
        });
    }

    fn table(&mut self, node: &Node) {
        let mut rows: Vec<&Node> = Vec::new();
        let mut header = false;
        for child in node.children() {
            match child.name() {
                "caption" => {
                    let text = self.runs(child.children());
                    if !text.is_empty() {
                        let id = self.id();
                        self.parts.push(Part::Paragraph { id, text });
                    }
                }
                "tr" => rows.push(child),
                "thead" | "tbody" | "tfoot" => {
                    header |= child.name() == "thead" && rows.is_empty();
                    rows.extend(child.children().iter().filter(|row| row.name() == "tr"));
                }
                _ => {}
            }
        }
        fn cells(row: &Node) -> impl Iterator<Item = &Node> {
            row.children()
                .iter()
                .filter(|cell| matches!(cell.name(), "td" | "th"))
        }
        rows.retain(|row| cells(row).next().is_some());
        let Some(first) = rows.first() else {
            return;
        };
        header |= cells(first).all(|cell| cell.name() == "th");
        let merged = rows.iter().copied().flat_map(cells).any(|cell| {
            ["colspan", "rowspan"]
                .iter()
                .any(|span| cell.attribute(span).is_some_and(|by| by.trim() != "1"))
        });
        if merged {
            self.note(Loss::MergedCells);
        }
        let rows: Vec<Vec<Vec<Run>>> = rows
            .into_iter()
            .map(|row| cells(row).map(|cell| self.runs(cell.children())).collect())
            .collect();
        if !self.offers("table") {
            self.note(Loss::NotOffered("table"));
            for text in rows.into_iter().flatten().filter(|text| !text.is_empty()) {
                let id = self.id();
                self.parts.push(Part::Paragraph { id, text });
            }
            return;
        }
        let id = self.id();
        self.parts.push(Part::Table { id, header, rows });
    }

    /// A figure: an image with its caption, or whatever else it holds with the caption as a
    /// paragraph after it.
    fn figure(&mut self, node: &Node) {
        let (captions, shown): (Vec<Node>, Vec<Node>) = node
            .children()
            .iter()
            .cloned()
            .partition(|child| child.name() == "figcaption");
        let caption = self.runs(
            &captions
                .iter()
                .flat_map(|c| c.children().to_vec())
                .collect::<Vec<_>>(),
        );
        let mut images = Vec::new();
        let mut others = false;
        let mut left: Vec<&Node> = shown.iter().collect();
        while let Some(node) = left.pop() {
            match node {
                Node::Element { name, .. } if name == "img" => images.push(node),
                Node::Element { name, children, .. } => {
                    others |= !matches!(name.as_str(), "a" | "div" | "span" | "picture");
                    left.extend(children);
                }
                Node::Text(text) => others |= !text.trim().is_empty(),
                Node::Comment(_) => {}
            }
        }
        if let ([image], false) = (images.as_slice(), others)
            && let Some(part) = self.image(image, caption.clone())
        {
            self.parts.push(part);
            return;
        }
        self.blocks(&shown);
        self.flush();
        if !caption.is_empty() {
            let id = self.id();
            self.parts.push(Part::Paragraph { id, text: caption });
        }
    }
}

// ---------------------------------------------------------------------------------------
// Markup
// ---------------------------------------------------------------------------------------

/// Attributes that say something without the old site's styles.
const ATTRIBUTES: &[&str] = &[
    "alt", "cite", "colspan", "datetime", "dir", "headers", "height", "lang", "reversed",
    "rowspan", "scope", "start", "title", "value", "width",
];

const VOID: &[&str] = &["br", "hr", "img", "wbr", "col"];

struct Writer<'a> {
    site: &'a dyn Site,
    out: String,
    losses: Losses,
}

fn escaped(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c != '\n' && c != '\t' && left_out_of_text(c) => {}
            c => out.push(c),
        }
    }
}

impl Writer<'_> {
    fn attribute(&mut self, name: &str, value: &str) {
        self.out.push(' ');
        self.out.push_str(name);
        self.out.push_str("=\"");
        escaped(value, &mut self.out);
        self.out.push('"');
    }

    fn node(&mut self, node: &Node) {
        let (name, attributes, children) = match node {
            Node::Text(text) => {
                escaped(text, &mut self.out);
                return;
            }
            Node::Comment(_) => return,
            Node::Element {
                name,
                attributes,
                children,
            } => (name.as_str(), attributes, children),
        };
        // A name the parser made of odd characters is not written: its content is.
        if !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        {
            children.iter().for_each(|child| self.node(child));
            return;
        }
        let mut image = None;
        if name == "img" {
            let Some(at) = image_ref(node, self.site) else {
                return;
            };
            let Some(file) = self.site.brought(&at) else {
                note(&mut self.losses, Loss::ImageAway);
                let alt = plain_line(node.attribute("alt").unwrap_or_default(), 500);
                let words = if alt.is_empty() {
                    last_piece(&at.address)
                } else {
                    alt
                };
                self.out.push_str("<a");
                self.attribute("href", &at.address);
                self.out.push('>');
                escaped(&words, &mut self.out);
                self.out.push_str("</a>");
                return;
            };
            image = Some(file);
        }
        self.out.push('<');
        self.out.push_str(name);
        if let Some(file) = image {
            self.attribute("src", &file_address(file.id));
            if node
                .attribute("alt")
                .is_none_or(|alt| alt.trim().is_empty())
            {
                self.attribute("alt", &plain_line(&file.alt, 500));
            }
        }
        if name == "a"
            && let Some(href) = node.attribute("href")
        {
            let link = if href.trim().starts_with('#') {
                href.trim().to_owned()
            } else {
                link_address(href, self.site)
            };
            self.attribute("href", &link);
        }
        for (key, value) in attributes {
            let twice = name == "img" && key == "alt" && value.trim().is_empty();
            if ATTRIBUTES.contains(&key.as_str()) && !twice {
                self.attribute(key, value);
            }
        }
        self.out.push('>');
        if VOID.contains(&name) {
            return;
        }
        children.iter().for_each(|child| self.node(child));
        self.out.push_str("</");
        self.out.push_str(name);
        self.out.push('>');
    }
}

/// What holds of every body, asserted by the fuzz target too.
#[cfg(test)]
#[path = "../fuzz/invariants.rs"]
mod invariants;

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const PICTURE: Uuid = Uuid::from_u128(7);

    struct Old;

    impl Site for Old {
        fn host(&self) -> &str {
            "old.example"
        }
        fn brought(&self, file: &ImageRef) -> Option<FoundFile> {
            (file.id.as_deref() == Some("9") || file.address.ends_with("/cat.jpg")).then(|| {
                FoundFile {
                    id: PICTURE,
                    alt: String::new(),
                    title: "A cat".to_owned(),
                }
            })
        }
        fn is_file(&self, address: &str) -> bool {
            address.contains("/uploads/")
        }
    }

    fn shape() -> Shape {
        Shape {
            settings: CompositionSettings::parse(&Value::Null).expect("defaults"),
            rules: InlineRules::all(),
        }
    }

    fn parts(markup: &str) -> (Value, Vec<Loss>, bool) {
        let converted = Body::read(markup).expect("reads").parts(&Old, &shape());
        let whole = converted.parts_are_whole();
        let mut value = serde_json::to_value(converted.value.expect("a composition"))
            .expect("json")["parts"]
            .take();
        for part in value.as_array_mut().expect("parts") {
            part.as_object_mut().expect("a part").remove("id");
        }
        (value, converted.losses.into_keys().collect(), whole)
    }

    fn markup(text: &str) -> String {
        Body::read(text).expect("reads").markup(&Old).value
    }

    #[test]
    fn a_body_keeps_the_joiners_a_script_is_spelled_with() {
        let persian = "\u{645}\u{6CC}\u{200C}\u{631}\u{648}\u{645}";
        let text = format!("<p>{persian} \u{1F468}\u{200D}\u{1F469}\u{200B}\u{202E}</p>");
        let kept = format!("{persian} \u{1F468}\u{200D}\u{1F469}");
        assert_eq!(parts(&text).0[0]["text"], json!([{ "text": kept }]));
        assert_eq!(markup(&text), format!("<p>{kept}</p>"));
        assert_eq!(Body::read(&text).expect("reads").text(), kept);
    }

    #[test]
    fn blocks_become_parts() {
        let (value, losses, whole) = parts(
            "<!-- wp:heading -->\n<h2 class=\"x\">Hi <em>you</em></h2>\n<!-- /wp:heading -->\n\n\
             <!-- wp:paragraph -->\n<p>One\ntwo <a href=\"https://old.example/about/?a=1\">three</a><br>four</p>\n<!-- /wp:paragraph -->\n\
             <!-- wp:list --><ul><!-- wp:list-item --><li>a</li><!-- /wp:list-item --><li><p>b</p></li></ul><!-- /wp:list -->\
             <!-- wp:quote --><blockquote><p>Said</p><p>so</p><cite>Me</cite></blockquote><!-- /wp:quote -->\
             <!-- wp:code --><pre class=\"wp-block-code\"><code>let a = [b];\n  c</code></pre><!-- /wp:code -->\
             <!-- wp:separator --><hr/><!-- /wp:separator -->\
             <!-- wp:table --><figure><table><thead><tr><th>A</th></tr></thead><tbody><tr><td>1</td></tr></tbody></table><figcaption>T</figcaption></figure><!-- /wp:table -->\
             <!-- wp:image {\"id\":9} --><figure><a href=\"x\"><img src=\"https://old.example/uploads/c.jpg\" alt=\"\" class=\"wp-image-9\"/></a><figcaption>My <b>cat</b></figcaption></figure><!-- /wp:image -->",
        );
        assert_eq!(
            value,
            json!([
                { "kind": "heading", "level": 2, "text": [{ "text": "Hi " }, { "text": "you", "marks": ["emphasis"] }] },
                { "kind": "paragraph", "text": [
                    { "text": "One two " }, { "text": "three", "link": "/about/?a=1" }, { "text": "\nfour" } ] },
                { "kind": "list", "ordered": false, "items": [[{ "text": "a" }], [{ "text": "b" }]] },
                { "kind": "quote", "text": [{ "text": "Said\nso" }], "citation": "Me" },
                { "kind": "code", "text": "let a = [b];\n  c" },
                { "kind": "separator" },
                { "kind": "table", "header": true, "rows": [[[{ "text": "A" }]], [[{ "text": "1" }]]] },
                { "kind": "paragraph", "text": [{ "text": "T" }] },
                { "kind": "image", "file": PICTURE, "alt": "My cat",
                  "caption": [{ "text": "My " }, { "text": "cat", "marks": ["strong"] }] },
            ])
        );
        assert_eq!(losses, [Loss::ImageText]);
        assert!(whole);
    }

    #[test]
    fn a_body_without_blocks_gets_its_paragraphs_from_blank_lines() {
        let text = "First\nline\n \nSecond <b>bold</b>\n\n<h3>Head</h3>\nAfter\n\n<img src=\"/uploads/cat.jpg\" alt=\"Cat\">";
        let (value, _, whole) = parts(text);
        assert_eq!(
            value,
            json!([
                { "kind": "paragraph", "text": [{ "text": "First\nline" }] },
                { "kind": "paragraph", "text": [{ "text": "Second " }, { "text": "bold", "marks": ["strong"] }] },
                { "kind": "heading", "level": 3, "text": [{ "text": "Head" }] },
                { "kind": "paragraph", "text": [{ "text": "After" }] },
                { "kind": "image", "file": PICTURE, "alt": "Cat" },
            ])
        );
        assert!(whole);
        assert_eq!(
            markup(text),
            format!(
                "<p>First<br>line</p>\n<p>Second <b>bold</b></p>\n<h3>Head</h3>\n<p>After</p>\n<p><img src=\"/files/{PICTURE}\" alt=\"Cat\"></p>"
            )
        );
    }

    #[test]
    fn what_parts_would_lose_is_said_and_markup_keeps_it() {
        for (text, loss) in [
            ("<p>H<sub>2</sub>O</p>", Loss::Formatting),
            ("<ul><li>a<ul><li>b</li></ul></li></ul>", Loss::NestedList),
            (
                "<table><tr><td colspan=2>a</td></tr></table>",
                Loss::MergedCells,
            ),
            (
                "<blockquote><ul><li>a</li></ul></blockquote>",
                Loss::NestedBlock,
            ),
        ] {
            let (_, losses, whole) = parts(text);
            assert!(!whole && losses.contains(&loss), "{text}: {losses:?}");
        }
        assert_eq!(markup("<p>H<sub>2</sub>O</p>"), "<p>H<sub>2</sub>O</p>");
    }

    #[test]
    fn short_codes_and_unknown_blocks_stay_as_text_and_are_named() {
        let (value, losses, _) = parts(
            "[gallery ids=\"1,2\"]\n\nSee [1] and [sic].\n\n<!-- wp:acme/map {\"zoom\":3} /-->\n\n\
             <!-- wp:acme/box --><div>Boxed</div><!-- /wp:acme/box --><pre>[not_one]</pre>",
        );
        assert_eq!(
            value,
            json!([
                { "kind": "paragraph", "text": [{ "text": "[gallery ids=\"1,2\"]" }] },
                { "kind": "paragraph", "text": [{ "text": "See [1] and [sic]." }] },
                { "kind": "paragraph", "text": [{ "text": "[acme/map {\"zoom\":3}]" }] },
                { "kind": "paragraph", "text": [{ "text": "Boxed" }] },
                { "kind": "code", "text": "[not_one]" },
            ])
        );
        assert_eq!(
            losses,
            [
                Loss::Block("acme/box".to_owned()),
                Loss::Block("acme/map".to_owned()),
                Loss::ShortCode("gallery".to_owned()),
                Loss::ShortCode("sic".to_owned()),
            ]
        );
    }

    #[test]
    fn hostile_markup_leaves_no_script_and_no_odd_address() {
        let text = "<p onclick=\"x()\">a<a href=\"javascript:alert(1)\">b</a></p><script>alert(2)</script>\
                    <iframe src=\"https://video.example/1\"></iframe><form><input name=a></form><svg><script>3</script></svg>\
                    <a href=\"//evil.example/x\">c</a>";
        let (value, losses, _) = parts(text);
        assert_eq!(
            value,
            json!([
                { "kind": "paragraph", "text": [{ "text": "ab" }] },
                { "kind": "paragraph", "text": [{ "text": "https://video.example/1", "link": "https://video.example/1" }] },
                { "kind": "paragraph", "text": [{ "text": "c", "link": "https://evil.example/x" }] },
            ])
        );
        assert_eq!(
            losses,
            [Loss::Link, Loss::Embedded, Loss::Script, Loss::Form]
        );
        invariants::markup(&markup(text));
        let written = markup(text);
        assert!(
            !written.contains("onclick")
                && !written.contains("alert(2)")
                && !written.contains("<form"),
            "{written}"
        );
    }

    /// The invariants find what they are for.
    #[test]
    fn the_invariants_refuse_what_they_are_for() {
        for bad in [
            "<script>x</script>",
            "<p onclick=\"x\">a</p>",
            "<form>",
            "<iframe src=\"x\">",
            "<p>a < b</p>",
        ] {
            assert!(
                std::panic::catch_unwind(|| invariants::markup(bad)).is_err(),
                "{bad}"
            );
        }
        for bad in [
            json!(null),
            json!({ "parts": [{ "kind": "paragraph", "text": [{ "text": "a", "link": "javascript:x" }] }] }),
        ] {
            assert!(
                std::panic::catch_unwind(|| invariants::parts(&bad)).is_err(),
                "{bad}"
            );
        }
        assert!(std::panic::catch_unwind(|| invariants::text("a", "<a>")).is_err());
    }

    #[test]
    fn an_image_that_was_not_brought_is_a_link_to_where_it_was() {
        let (value, losses, _) =
            parts("<p>See <img src=\"https://other.example/dog.png\" alt=\"A dog\"></p>");
        assert_eq!(
            value,
            json!([{ "kind": "paragraph", "text": [
                { "text": "See " }, { "text": "A dog", "link": "https://other.example/dog.png" } ] }])
        );
        assert_eq!(losses, [Loss::ImageAway]);
    }

    #[test]
    fn the_files_a_body_names_are_found_once() {
        let body = Body::read(
            "<img src=\"/uploads/a.jpg\"><img class=\"size-full wp-image-9\" src=\"https://old.example/uploads/b.jpg\">\
             <a href=\"https://old.example/uploads/c.pdf\">c</a><a href=\"/about\">d</a><img src=\"/uploads/a.jpg\"><img src=\"data:x\">",
        )
        .expect("reads");
        let files = body.files(&Old);
        assert_eq!(files.len(), 3, "{files:?}");
        assert!(files.contains(&ImageRef {
            id: Some("9".to_owned()),
            address: "https://old.example/uploads/b.jpg".to_owned()
        }));
    }

    proptest::proptest! {
        /// Whatever a body is, both forms come out or it is refused; nothing panics.
        #[test]
        fn any_text_is_read(text in "(<[/!]?(p|b|ul|li|table|tr|td|img|a|pre|h1|blockquote|figure)( [a-z]+=\"[^\"]{0,9}\")?>|<!-- /?wp:[a-z]{0,6} /?-->|\\[[a-z]{0,4}|\\]|\n|.){0,60}") {
            if let Ok(body) = Body::read(&text) {
                let _ = body.files(&Old);
                invariants::markup(&body.markup(&Old).value);
                let made = body.parts(&Old, &shape()).value;
                invariants::parts(&serde_json::to_value(made).expect("json"));
                invariants::text(&text, &body.text());
                let _ = plain_text(&text);
            }
        }
    }
}
