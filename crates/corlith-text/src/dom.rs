//! A small arena tree for HTML fragments, built by the WHATWG parser (`html5ever`) and
//! written back with its serializer.
//!
//! Every pass of this crate that looks at markup (the sanitiser, the tree-based filters and
//! the extractors) works on this tree, never on text with patterns. Parsing is bounded: the
//! input is fed to the parser in small pieces and parsing stops at the first piece after a budget
//! is spent (elements, nodes, depth, attributes or steps), so a hostile fragment can neither make
//! the parser build an unbounded tree nor keep it busy. [`steps`](crate::steps) lists what costs
//! more than constant time, and which budget pays for it. Siblings are a linked list, so every
//! insertion the tree builder makes (including foster parenting) is constant time.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::io;

use html5ever::interface::{
    ElemName, ElementFlags, NodeOrText, QuirksMode, Tracer, TreeSink, create_element,
};
use html5ever::serialize::{HtmlSerializer, SerializeOpts, Serializer, TraversalScope};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts};
use html5ever::{Attribute, LocalName, Namespace, QualName, TokenizerResult, local_name, ns};

use crate::error::TextError;
use crate::limits::Limits;
use crate::scan::{OutOfSteps, Scanner};
use crate::steps::{self, COPY, LIST, Steps, VISIT};

/// Index of a node in its [`Tree`].
pub(crate) type NodeId = usize;

/// The document node every tree starts with.
const DOCUMENT: NodeId = 0;
/// Nodes of any kind a tree may have, for each element it may have. Adjoining texts are one node,
/// so markup without comments has at most two texts for each element.
const NODES_PER_ELEMENT: usize = 4;

#[derive(Debug, Clone)]
pub(crate) enum NodeKind {
    Document,
    Element {
        attrs: Vec<Attribute>,
    },
    Text(String),
    /// Comments, processing instructions and document types: kept only so that a filter's
    /// output still shows them to the sanitiser, which drops them.
    Other(OtherKind),
}

#[derive(Debug, Clone)]
pub(crate) enum OtherKind {
    Comment(String),
    Doctype(String),
    /// Boxed: the parser makes none from HTML, and every node would be larger for it.
    Instruction(Box<(String, String)>),
}

#[derive(Debug, Clone)]
pub(crate) struct Node {
    /// The element's name; a placeholder for every other kind of node.
    pub(crate) name: QualName,
    pub(crate) kind: NodeKind,
    parent: Option<NodeId>,
    first_child: Option<NodeId>,
    last_child: Option<NodeId>,
    prev_sibling: Option<NodeId>,
    next_sibling: Option<NodeId>,
    /// Depth below the fragment root as of insertion (an estimate while parsing; see
    /// [`Tree::max_depth`] for the exact value).
    depth: usize,
    /// Steps it takes to copy and sort the attributes ([`sorting`]).
    sorting: usize,
    /// The last walk over the elements the parser holds that met this one ([`Held`]).
    met: Cell<u32>,
    /// A MathML `annotation-xml` that holds HTML by its `encoding`: an HTML integration point.
    holds_html: bool,
}

impl Node {
    fn new(name: QualName, kind: NodeKind) -> Self {
        Self {
            name,
            kind,
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
            depth: 0,
            sorting: 0,
            met: Cell::new(0),
            holds_html: false,
        }
    }
}

fn placeholder_name() -> QualName {
    QualName::new(None, ns!(), local_name!(""))
}

/// The HTML-namespace name `local`.
pub(crate) fn html_name(local: &str) -> QualName {
    QualName::new(None, ns!(html), LocalName::from(local))
}

/// An attribute in no namespace.
pub(crate) fn attribute(name: &str, value: &str) -> Attribute {
    Attribute {
        name: QualName::new(None, ns!(), LocalName::from(name)),
        value: StrTendril::from_slice(value),
    }
}

/// A parsed fragment.
#[derive(Debug, Clone)]
pub(crate) struct Tree {
    nodes: Vec<Node>,
    /// The element the fragment's nodes are children of.
    root: NodeId,
    /// Elements the parser created, including ones it later discarded.
    elements_created: usize,
    /// Steps taken by insertions beyond a constant each: ancestors climbed, text copied.
    moved: Cell<usize>,
}

impl Tree {
    /// An empty fragment, to build into.
    pub(crate) fn new() -> Self {
        let mut tree = Self {
            nodes: Vec::new(),
            root: DOCUMENT,
            elements_created: 0,
            moved: Cell::new(0),
        };
        tree.nodes
            .push(Node::new(placeholder_name(), NodeKind::Document));
        let root = tree.push(Node::new(
            html_name("html"),
            NodeKind::Element { attrs: Vec::new() },
        ));
        tree.append(DOCUMENT, root);
        tree.root = root;
        tree
    }

    fn push(&mut self, node: Node) -> NodeId {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    pub(crate) fn root(&self) -> NodeId {
        self.root
    }

    pub(crate) fn node(&self, id: NodeId) -> &Node {
        self.nodes.get(id).unwrap_or(&self.nodes[DOCUMENT])
    }

    fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(id)
    }

    /// Whether `id` is an element in the HTML namespace named `local`.
    pub(crate) fn is_html(&self, id: NodeId, local: &str) -> bool {
        let node = self.node(id);
        matches!(node.kind, NodeKind::Element { .. })
            && node.name.ns == ns!(html)
            && &*node.name.local == local
    }

    /// The local name of an HTML-namespace element, `None` for anything else.
    pub(crate) fn html_local(&self, id: NodeId) -> Option<&str> {
        let node = self.node(id);
        (matches!(node.kind, NodeKind::Element { .. }) && node.name.ns == ns!(html))
            .then_some(&*node.name.local)
    }

    pub(crate) fn attrs(&self, id: NodeId) -> &[Attribute] {
        match &self.node(id).kind {
            NodeKind::Element { attrs } => attrs,
            _ => &[],
        }
    }

    pub(crate) fn attr(&self, id: NodeId, name: &str) -> Option<&str> {
        self.attrs(id)
            .iter()
            .find(|a| a.name.ns == ns!() && &*a.name.local == name)
            .map(|a| &*a.value)
    }

    /// Sets (or replaces) attribute `name` of element `id`.
    pub(crate) fn set_attr(&mut self, id: NodeId, name: &str, value: &str) {
        if let Some(Node {
            kind: NodeKind::Element { attrs },
            ..
        }) = self.node_mut(id)
        {
            attrs.retain(|a| !(a.name.ns == ns!() && &*a.name.local == name));
            attrs.push(attribute(name, value));
        }
    }

    pub(crate) fn first_child(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).first_child
    }

    pub(crate) fn next_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).next_sibling
    }

    pub(crate) fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    /// The children of `id`, in order.
    pub(crate) fn children(&self, id: NodeId) -> Children<'_> {
        Children {
            tree: self,
            next: self.first_child(id),
        }
    }

    /// Every node below the root, in document order.
    pub(crate) fn descendants(&self) -> Descendants<'_> {
        self.descendants_of(self.root)
    }

    /// Every node below `top`, in document order.
    pub(crate) fn descendants_of(&self, top: NodeId) -> Descendants<'_> {
        Descendants {
            tree: self,
            top,
            next: self.first_child(top),
        }
    }

    /// The text of text node `id`.
    pub(crate) fn node_text(&self, id: NodeId) -> Option<&str> {
        match &self.node(id).kind {
            NodeKind::Text(text) => Some(text),
            _ => None,
        }
    }

    /// The text of text node `id`, to change it.
    pub(crate) fn node_text_mut(&mut self, id: NodeId) -> Option<&mut String> {
        match self.nodes.get_mut(id) {
            Some(Node {
                kind: NodeKind::Text(text),
                ..
            }) => Some(text),
            _ => None,
        }
    }

    /// Creates a detached element.
    pub(crate) fn create_element(&mut self, name: QualName, attrs: Vec<Attribute>) -> NodeId {
        self.push(Node::new(name, NodeKind::Element { attrs }))
    }

    /// Creates a detached text node.
    pub(crate) fn create_text(&mut self, text: &str) -> NodeId {
        self.push(Node::new(
            placeholder_name(),
            NodeKind::Text(text.to_owned()),
        ))
    }

    /// Detaches `id` from its parent (its subtree goes with it).
    pub(crate) fn detach(&mut self, id: NodeId) {
        let Some(node) = self.nodes.get(id) else {
            return;
        };
        let (parent, prev, next) = (node.parent, node.prev_sibling, node.next_sibling);
        let Some(parent) = parent else {
            return;
        };
        match prev {
            Some(prev) => {
                if let Some(p) = self.node_mut(prev) {
                    p.next_sibling = next;
                }
            }
            None => {
                if let Some(p) = self.node_mut(parent) {
                    p.first_child = next;
                }
            }
        }
        match next {
            Some(next) => {
                if let Some(n) = self.node_mut(next) {
                    n.prev_sibling = prev;
                }
            }
            None => {
                if let Some(p) = self.node_mut(parent) {
                    p.last_child = prev;
                }
            }
        }
        if let Some(node) = self.node_mut(id) {
            node.parent = None;
            node.prev_sibling = None;
            node.next_sibling = None;
        }
    }

    /// Whether `ancestor` is `node` or one of its ancestors. Moving a node below itself
    /// would make a cycle; the tree refuses such a move (the parser never asks for one). Climbs
    /// only for a node that has something below it.
    fn is_inclusive_ancestor(&self, ancestor: NodeId, node: NodeId) -> bool {
        if self.first_child(ancestor).is_none() {
            return ancestor == node;
        }
        let mut current = Some(node);
        while let Some(id) = current {
            self.moved.set(self.moved.get() + VISIT);
            if id == ancestor {
                return true;
            }
            current = self.node(id).parent;
        }
        false
    }

    /// Appends the detached node `child` as the last child of `parent`, merging adjacent
    /// text.
    pub(crate) fn append(&mut self, parent: NodeId, child: NodeId) {
        if self.is_inclusive_ancestor(child, parent) {
            return;
        }
        self.detach(child);
        let last = self.node(parent).last_child;
        if self.merge_text(last, child) {
            return;
        }
        let depth = self.node(parent).depth + 1;
        if let Some(node) = self.node_mut(child) {
            node.parent = Some(parent);
            node.prev_sibling = last;
            node.next_sibling = None;
            node.depth = depth;
        }
        match last {
            Some(last) => {
                if let Some(l) = self.node_mut(last) {
                    l.next_sibling = Some(child);
                }
            }
            None => {
                if let Some(p) = self.node_mut(parent) {
                    p.first_child = Some(child);
                }
            }
        }
        if let Some(p) = self.node_mut(parent) {
            p.last_child = Some(child);
        }
    }

    /// Moves the text of the detached node `child` to the end of `before`, if both are texts.
    fn merge_text(&mut self, before: Option<NodeId>, child: NodeId) -> bool {
        let Some(before) = before.filter(|&id| self.node_text(id).is_some()) else {
            return false;
        };
        let Some(text) = self.node_text_mut(child).map(std::mem::take) else {
            return false;
        };
        self.moved.set(self.moved.get() + text.len());
        self.extend_text(Some(before), &text)
    }

    /// Adds `text` to the end of `before`, if that is a text.
    fn extend_text(&mut self, before: Option<NodeId>, text: &str) -> bool {
        match before.and_then(|id| self.node_text_mut(id)) {
            Some(existing) => {
                existing.push_str(text);
                true
            }
            None => false,
        }
    }

    /// Appends text to `parent`, merging with a text node that ends it.
    pub(crate) fn append_text(&mut self, parent: NodeId, text: &str) {
        if text.is_empty() || self.extend_text(self.node(parent).last_child, text) {
            return;
        }
        let node = self.create_text(text);
        self.append(parent, node);
    }

    /// Inserts text immediately before `sibling`, merging with a text node before it.
    fn insert_text_before(&mut self, sibling: NodeId, text: &str) {
        if self.extend_text(self.node(sibling).prev_sibling, text) {
            return;
        }
        let node = self.create_text(text);
        self.insert_before(sibling, node);
    }

    /// Inserts the node `child` immediately before `sibling`, merging text with a text
    /// node before it.
    pub(crate) fn insert_before(&mut self, sibling: NodeId, child: NodeId) {
        let Some(parent) = self.node(sibling).parent else {
            return;
        };
        if sibling == child || self.is_inclusive_ancestor(child, parent) {
            return;
        }
        self.detach(child);
        let prev = self.node(sibling).prev_sibling;
        if self.merge_text(prev, child) {
            return;
        }
        let depth = self.node(parent).depth + 1;
        if let Some(node) = self.node_mut(child) {
            node.parent = Some(parent);
            node.prev_sibling = prev;
            node.next_sibling = Some(sibling);
            node.depth = depth;
        }
        if let Some(s) = self.node_mut(sibling) {
            s.prev_sibling = Some(child);
        }
        match prev {
            Some(prev) => {
                if let Some(p) = self.node_mut(prev) {
                    p.next_sibling = Some(child);
                }
            }
            None => {
                if let Some(p) = self.node_mut(parent) {
                    p.first_child = Some(child);
                }
            }
        }
    }

    /// The deepest element nesting below the root, counted exactly.
    pub(crate) fn max_depth(&self) -> usize {
        let mut deepest = 0;
        let mut stack: Vec<(NodeId, usize)> = self.children(self.root).map(|c| (c, 1)).collect();
        while let Some((node, depth)) = stack.pop() {
            if matches!(self.node(node).kind, NodeKind::Element { .. }) {
                deepest = deepest.max(depth);
                stack.extend(self.children(node).map(|c| (c, depth + 1)));
            }
        }
        deepest
    }

    /// Elements below the root.
    pub(crate) fn element_count(&self) -> usize {
        self.descendants()
            .filter(|&id| matches!(self.node(id).kind, NodeKind::Element { .. }))
            .count()
    }

    /// Serializes the fragment (the root's children) with the WHATWG serializer. Linear in the
    /// size of the tree: see [`Output`].
    pub(crate) fn serialize(&self) -> Result<String, TextError> {
        let mut out = Output::new();
        self.write(&mut out).map_err(|_| TextError::Unstable)?;
        String::from_utf8(out.0.writer).map_err(|_| TextError::Unstable)
    }
}

/// Iterator over a node's children.
#[derive(Debug)]
pub(crate) struct Children<'a> {
    tree: &'a Tree,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let current = self.next?;
        self.next = self.tree.next_sibling(current);
        Some(current)
    }
}

/// Pre-order iterator below a node, without recursion.
#[derive(Debug)]
pub(crate) struct Descendants<'a> {
    tree: &'a Tree,
    top: NodeId,
    next: Option<NodeId>,
}

impl Iterator for Descendants<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let current = self.next?;
        self.next = match self.tree.first_child(current) {
            Some(child) => Some(child),
            None => {
                let mut node = current;
                loop {
                    if node == self.top {
                        break None;
                    }
                    if let Some(sibling) = self.tree.next_sibling(node) {
                        break Some(sibling);
                    }
                    match self.tree.parent(node) {
                        Some(parent) if parent != self.top => node = parent,
                        _ => break None,
                    }
                }
            }
        };
        Some(current)
    }
}

/// Most bytes of a text handed to the library's serializer at once.
const TEXT_CHUNK: usize = 256;

/// The library's HTML serializer, kept linear. After every `&` its escaping searches all the rest
/// of a value for the next `<` or `>` (html5ever 0.40), so a long value of `&` takes quadratic
/// time. Texts are therefore handed over in short pieces, and attribute values are escaped here.
/// What is written is the library's output, byte for byte.
struct Output(HtmlSerializer<Vec<u8>>);

impl Output {
    fn new() -> Self {
        Self(HtmlSerializer::new(
            Vec::new(),
            SerializeOpts {
                traversal_scope: TraversalScope::ChildrenOnly(None),
                ..SerializeOpts::default()
            },
        ))
    }

    fn start_elem(&mut self, name: QualName, attrs: &[Attribute]) -> io::Result<()> {
        let before = self.0.writer.len();
        self.0.start_elem(name, std::iter::empty())?;
        let out = &mut self.0.writer;
        // Nothing is written for what stands inside a void element.
        if out.len() == before || attrs.is_empty() {
            return Ok(());
        }
        // Reopens the tag just written, `<name>`.
        out.pop();
        for attr in attrs {
            out.push(b' ');
            let prefix = match attr.name.ns {
                ns!() => "",
                ns!(xml) => "xml:",
                ns!(xmlns) if attr.name.local == local_name!("xmlns") => "",
                ns!(xmlns) => "xmlns:",
                ns!(xlink) => "xlink:",
                _ => "unknown_namespace:",
            };
            out.extend_from_slice(prefix.as_bytes());
            out.extend_from_slice(attr.name.local.as_bytes());
            out.extend_from_slice(b"=\"");
            escape_attribute(out, &attr.value);
            out.push(b'"');
        }
        out.push(b'>');
        Ok(())
    }

    fn write_text(&mut self, text: &str) -> io::Result<()> {
        let mut rest = text;
        while !rest.is_empty() {
            let (piece, after) = rest.split_at(rest.floor_char_boundary(TEXT_CHUNK));
            self.0.write_text(piece)?;
            rest = after;
        }
        Ok(())
    }
}

/// Appends an attribute's value, escaped as the library escapes it.
fn escape_attribute(out: &mut Vec<u8>, value: &str) {
    for c in value.chars() {
        let escaped = match c {
            '&' => "&amp;",
            '"' => "&quot;",
            '<' => "&lt;",
            '>' => "&gt;",
            '\u{a0}' => "&nbsp;",
            _ => {
                out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                continue;
            }
        };
        out.extend_from_slice(escaped.as_bytes());
    }
}

enum Op {
    Open(NodeId),
    Close(QualName),
}

impl Tree {
    fn write(&self, serializer: &mut Output) -> io::Result<()> {
        let tree = self;
        let mut ops: Vec<Op> = tree.children(tree.root).map(Op::Open).collect();
        ops.reverse();
        while let Some(op) = ops.pop() {
            match op {
                Op::Open(id) => {
                    let node = tree.node(id);
                    match &node.kind {
                        NodeKind::Element { attrs } => {
                            serializer.start_elem(node.name.clone(), attrs)?;
                            // The parser drops one newline right after these start tags,
                            // so one is written for a text that starts with a newline
                            // (otherwise it would be lost on every parse).
                            if node.name.ns == ns!(html)
                                && matches!(&*node.name.local, "pre" | "textarea" | "listing")
                                && let Some(first) = tree.first_child(id)
                                && let NodeKind::Text(text) = &tree.node(first).kind
                                && text.starts_with('\n')
                            {
                                serializer.write_text("\n")?;
                            }
                            ops.push(Op::Close(node.name.clone()));
                            let start = ops.len();
                            ops.extend(tree.children(id).map(Op::Open));
                            ops[start..].reverse();
                        }
                        NodeKind::Text(text) => serializer.write_text(text)?,
                        NodeKind::Other(OtherKind::Comment(text)) => {
                            serializer.0.write_comment(text)?;
                        }
                        NodeKind::Other(OtherKind::Doctype(name)) => {
                            serializer.0.write_doctype(name)?;
                        }
                        NodeKind::Other(OtherKind::Instruction(instruction)) => {
                            let (target, data) = &**instruction;
                            serializer.0.write_processing_instruction(target, data)?;
                        }
                        NodeKind::Document => {}
                    }
                }
                Op::Close(name) => serializer.0.end_elem(name)?,
            }
        }
        Ok(())
    }
}

/// Why parsing stopped early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overflow {
    Elements,
    Nodes,
    Depth,
    Attributes,
    AttributeBytes,
    Steps,
}

/// The parser's view of a [`Tree`] under construction.
struct Sink<'a> {
    tree: RefCell<Tree>,
    max_elements: usize,
    max_nodes: usize,
    max_depth: usize,
    /// Bytes of attribute names and values the tree may hold. The parser copies the attributes
    /// of an unclosed formatting element into every later paragraph, so a small input could
    /// otherwise build a tree of many gigabytes.
    attribute_bytes: Cell<usize>,
    /// Attributes the tree may hold: an empty one has hardly a byte to count, but takes
    /// `size_of::<Attribute>()` bytes of memory.
    attributes: Cell<usize>,
    steps: &'a Steps,
    /// Whether a `template` was made.
    template: Cell<bool>,
    /// Elements that can have left a marker behind in the list of active formatting elements,
    /// see [`Sink::note_marker`].
    markers: Cell<usize>,
    overflow: Cell<Option<Overflow>>,
}

/// The name the tree builder asks for: owned, so no borrow of the tree outlives a call.
#[derive(Debug)]
struct Name(QualName);

impl ElemName for Name {
    fn ns(&self) -> &Namespace {
        &self.0.ns
    }

    fn local_name(&self) -> &LocalName {
        &self.0.local
    }
}

/// Takes `amount` off a budget; `false` if there is not that much left.
fn spend(budget: &Cell<usize>, amount: usize) -> bool {
    let left = budget.get().checked_sub(amount);
    budget.set(left.unwrap_or(0));
    left.is_some()
}

/// Steps it takes to copy `attrs` and to sort the copies by name. An empty list asks for no
/// memory.
fn sorting(attrs: &[Attribute]) -> usize {
    let Some(rounds) = attrs.len().checked_ilog2() else {
        return 0;
    };
    let names: usize = attrs.iter().map(|a| a.name.local.len()).sum();
    LIST + attrs.len() * COPY + (attrs.len() * 2 * VISIT + names / 8) * rounds as usize
}

impl<'a> Sink<'a> {
    /// A sink with the budgets for `html` (see [`steps`](crate::steps)).
    fn new(html: &str, limits: &Limits, steps: &'a Steps) -> Self {
        let max_elements = steps::elements(html, limits);
        Self {
            tree: RefCell::new(Tree {
                nodes: vec![Node::new(placeholder_name(), NodeKind::Document)],
                root: DOCUMENT,
                elements_created: 0,
                moved: Cell::new(0),
            }),
            max_elements,
            max_nodes: limits.max_elements.saturating_mul(NODES_PER_ELEMENT),
            max_depth: limits.max_depth,
            attribute_bytes: Cell::new(steps::attribute_bytes(html, limits)),
            attributes: Cell::new(steps::attributes(html, limits)),
            steps,
            template: Cell::new(false),
            markers: Cell::new(0),
            overflow: Cell::new(None),
        }
    }

    fn overflowed(&self, why: Overflow) {
        if self.overflow.get().is_none() {
            self.overflow.set(Some(why));
        }
    }

    fn pay(&self, steps: usize) {
        if !self.steps.spend(steps) {
            self.overflowed(Overflow::Steps);
        }
    }

    /// Pays for what an insertion did, and checks what it made.
    fn inserted(&self, tree: &Tree, child: Option<NodeId>) {
        self.pay(tree.moved.take());
        if tree.nodes.len() > self.max_nodes {
            self.overflowed(Overflow::Nodes);
        }
        if child.is_some_and(|id| tree.node(id).depth > self.max_depth.saturating_add(1)) {
            self.overflowed(Overflow::Depth);
        }
    }

    /// Counts the markers that may stay in the list of active formatting elements for good.
    ///
    /// The tree builder adds one with each of the elements below. Closing such an element
    /// removes the last marker only, so one stays behind when another of them was still open
    /// inside. The end of a cell or caption, and table tags, look past `object`, `applet` and
    /// `marquee`, but never past another cell; the end of a `template` looks past anything. All
    /// other markers belong to open elements.
    fn note_marker(&self, name: &QualName) {
        if name.ns != ns!(html) {
            return;
        }
        let counts = match &*name.local {
            "object" | "applet" | "marquee" => true,
            "template" => {
                self.template.set(true);
                true
            }
            "td" | "th" | "caption" => self.template.get(),
            _ => false,
        };
        if counts {
            self.markers.set(self.markers.get() + 1);
        }
    }
}

impl TreeSink for Sink<'_> {
    type Handle = NodeId;
    type Output = Tree;
    type ElemName<'a>
        = Name
    where
        Self: 'a;

    fn finish(self) -> Tree {
        self.tree.into_inner()
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> NodeId {
        DOCUMENT
    }

    /// Asked for at each stop of a walk over the open elements.
    fn elem_name<'a>(&'a self, target: &'a NodeId) -> Name {
        self.pay(VISIT);
        Name(self.tree.borrow().node(*target).name.clone())
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> NodeId {
        let mut tree = self.tree.borrow_mut();
        tree.elements_created += 1;
        if tree.elements_created > self.max_elements {
            self.overflowed(Overflow::Elements);
        }
        let bytes: usize = attrs
            .iter()
            .map(|a| a.name.local.len() + a.value.len())
            .sum();
        if !spend(&self.attribute_bytes, bytes) {
            self.overflowed(Overflow::AttributeBytes);
        }
        if !spend(&self.attributes, attrs.len()) {
            self.overflowed(Overflow::Attributes);
        }
        // An element made again has its attributes copied up to three times, and is looked for
        // in the list of active formatting elements twice; once more when it is taken off the
        // stack.
        self.pay(3 * (attrs.len() * COPY + self.markers.get()));
        self.note_marker(&name);
        let overflowed = self.overflow.get().is_some();
        // The result is discarded at the end of this step; keep the tree builder's view
        // consistent (names matter to it) but store nothing more than needed.
        let attrs = if overflowed { Vec::new() } else { attrs };
        let sorting = sorting(&attrs);
        let id = tree.create_element(name, attrs);
        if let Some(node) = tree.node_mut(id) {
            node.sorting = sorting;
            node.holds_html = flags.mathml_annotation_xml_integration_point;
        }
        id
    }

    fn create_comment(&self, text: StrTendril) -> NodeId {
        self.tree.borrow_mut().push(Node::new(
            placeholder_name(),
            NodeKind::Other(OtherKind::Comment(text.to_string())),
        ))
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> NodeId {
        let instruction = Box::new((target.to_string(), data.to_string()));
        self.tree.borrow_mut().push(Node::new(
            placeholder_name(),
            NodeKind::Other(OtherKind::Instruction(instruction)),
        ))
    }

    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        let mut tree = self.tree.borrow_mut();
        let child = match child {
            NodeOrText::AppendText(text) => {
                tree.append_text(*parent, &text);
                None
            }
            NodeOrText::AppendNode(child) => {
                tree.append(*parent, child);
                Some(child)
            }
        };
        self.inserted(&tree, child);
    }

    fn append_based_on_parent_node(
        &self,
        element: &NodeId,
        prev_element: &NodeId,
        child: NodeOrText<NodeId>,
    ) {
        let has_parent = self.tree.borrow().parent(*element).is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&self, name: StrTendril, _: StrTendril, _: StrTendril) {
        let mut tree = self.tree.borrow_mut();
        let node = tree.push(Node::new(
            placeholder_name(),
            NodeKind::Other(OtherKind::Doctype(name.to_string())),
        ));
        tree.append(DOCUMENT, node);
        self.inserted(&tree, None);
    }

    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        // Template contents are kept as the element's own children: every pass of this
        // crate either drops `template` with its subtree or reads it as markup.
        *target
    }

    /// Asked at each stop of a walk over the open or the active formatting elements.
    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        self.pay(VISIT);
        x == y
    }

    fn is_mathml_annotation_xml_integration_point(&self, target: &NodeId) -> bool {
        self.tree.borrow().node(*target).holds_html
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &NodeId, child: NodeOrText<NodeId>) {
        let mut tree = self.tree.borrow_mut();
        let child = match child {
            NodeOrText::AppendText(text) => {
                tree.insert_text_before(*sibling, &text);
                None
            }
            NodeOrText::AppendNode(child) => {
                tree.insert_before(*sibling, child);
                Some(child)
            }
        };
        self.inserted(&tree, child);
    }

    /// Only for a second `html` or `body` tag: the attributes would go to the root, which is
    /// never written or read.
    fn add_attrs_if_missing(&self, _: &NodeId, _: Vec<Attribute>) {}

    fn remove_from_parent(&self, target: &NodeId) {
        self.tree.borrow_mut().detach(*target);
    }

    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        let mut tree = self.tree.borrow_mut();
        let children: Vec<NodeId> = tree.children(*node).collect();
        self.pay(children.len() * VISIT);
        for child in children {
            tree.append(*new_parent, child);
            self.inserted(&tree, Some(child));
        }
    }
}

/// The tree builder, watched: what it is told and what it answers show the [`Scanner`] where the
/// tokenizer stands.
struct Watch<'a> {
    builder: TreeBuilder<NodeId, Sink<'a>>,
    /// A token came (parse errors are none).
    token: Cell<bool>,
    /// A comment or a document type came.
    declaration: Cell<bool>,
    /// The tokenizer reads raw text.
    raw: Cell<bool>,
    /// Attributes the scanner counted in the tag being read.
    counted: Cell<usize>,
    /// Walks made by [`Held`].
    walks: Cell<u32>,
}

impl Watch<'_> {
    /// Pays for what a formatting tag makes the tree builder do without a call to the sink. It
    /// walks back over the list of active formatting elements. For a start tag it copies and
    /// sorts the attributes of every element of that name it passes, and those of the tag as
    /// often, and compares the two; for an end tag it copies those of one. What it holds is
    /// asked for, and that walk is paid for as well. It cannot tell the list from the open
    /// elements, so an element open but no longer in the list counts, too: never too little.
    fn charge_formatting(&self, tag: &Tag) {
        let formatting = matches!(
            &*tag.name,
            "a" | "b"
                | "big"
                | "code"
                | "em"
                | "font"
                | "i"
                | "nobr"
                | "s"
                | "small"
                | "strike"
                | "strong"
                | "tt"
                | "u"
        );
        if !formatting {
            return;
        }
        let sink = &self.builder.sink;
        self.walks.set(self.walks.get().wrapping_add(1));
        let held = Held {
            tree: &sink.tree,
            tag,
            walk: self.walks.get(),
            passed: Cell::new(0),
            named: Cell::new(0),
            sorting: Cell::new(0),
            most: Cell::new(0),
        };
        self.builder.trace_handles(&held);
        let mut steps = held.passed.get() * VISIT + 2 * sink.markers.get();
        steps += held.most.get() * COPY;
        if tag.kind == TagKind::StartTag {
            let bytes: usize = tag.attrs.iter().map(|a| a.value.len()).sum();
            let compared = sorting(&tag.attrs) + bytes / 16;
            steps += held.sorting.get() + held.named.get() * compared;
        }
        sink.pay(steps);
    }
}

/// Meets the elements the tree builder holds, and adds up those with the name of `tag`, each once.
struct Held<'a> {
    tree: &'a RefCell<Tree>,
    tag: &'a Tag,
    walk: u32,
    /// Elements met, open ones that are in the list twice.
    passed: Cell<usize>,
    /// Elements of the tag's name, the steps to sort their attributes, and the most attributes
    /// one of them has.
    named: Cell<usize>,
    sorting: Cell<usize>,
    most: Cell<usize>,
}

impl Tracer for Held<'_> {
    type Handle = NodeId;

    fn trace_handle(&self, id: &NodeId) {
        self.passed.set(self.passed.get() + 1);
        let tree = self.tree.borrow();
        let node = tree.node(*id);
        if node.name.local == self.tag.name
            && node.name.ns == ns!(html)
            && node.met.replace(self.walk) != self.walk
        {
            self.named.set(self.named.get() + 1);
            self.sorting.set(self.sorting.get() + node.sorting);
            self.most.set(self.most.get().max(tree.attrs(*id).len()));
        }
    }
}

impl TokenSink for Watch<'_> {
    type Handle = NodeId;

    fn process_token(&self, token: Token, line: u64) -> TokenSinkResult<NodeId> {
        match &token {
            Token::ParseError(_) => return self.builder.process_token(token, line),
            Token::CommentToken(_) | Token::DoctypeToken(_) => self.declaration.set(true),
            Token::TagToken(tag) => {
                debug_assert!(
                    tag.attrs.len() <= self.counted.get(),
                    "the scanner is out of step: {} attributes, {} counted",
                    tag.attrs.len(),
                    self.counted.get()
                );
                self.charge_formatting(tag);
            }
            _ => {}
        }
        if self.builder.sink.overflow.get().is_some() {
            // The tree is given up at the end of this piece.
            return TokenSinkResult::Continue;
        }
        self.token.set(true);
        let tag = matches!(token, Token::TagToken(_));
        let answer = self.builder.process_token(token, line);
        if tag {
            self.raw.set(matches!(
                answer,
                TokenSinkResult::RawData(_) | TokenSinkResult::Plaintext
            ));
        }
        answer
    }

    fn end(&self) {
        self.builder.end();
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.builder
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}

/// Parses `html` as the content of a `div`, the way a browser parses markup assigned to an
/// element's inner HTML, within `limits` (elements, nodes, depth, attributes and steps; the
/// caller checks bytes).
pub(crate) fn parse(html: &str, limits: &Limits) -> Result<Tree, TextError> {
    parse_within(html, limits, &Steps::to_parse(html, limits))
}

/// As [`parse`], paid from `steps`.
fn parse_within(html: &str, limits: &Limits, steps: &Steps) -> Result<Tree, TextError> {
    let sink = Sink::new(html, limits, steps);
    let (max_elements, max_nodes) = (sink.max_elements, sink.max_nodes);
    let max_attribute_bytes = sink.attribute_bytes.get();
    let context = create_element(&sink, html_name("div"), Vec::new());
    let builder = TreeBuilder::new_for_fragment(sink, context, None, TreeBuilderOpts::default());
    let options = TokenizerOpts {
        initial_state: Some(builder.tokenizer_state_for_context_elem(true)),
        // It would drop one at the start of every piece.
        discard_bom: false,
        ..TokenizerOpts::default()
    };
    let watch = Watch {
        builder,
        token: Cell::new(false),
        declaration: Cell::new(false),
        raw: Cell::new(false),
        counted: Cell::new(0),
        walks: Cell::new(0),
    };
    let tokenizer = Tokenizer::new(watch, options);
    let watch = &tokenizer.sink;
    let within = || match watch.builder.sink.overflow.get() {
        None => Ok(()),
        Some(Overflow::Elements) => Err(TextError::TooManyElements {
            limit: max_elements,
        }),
        Some(Overflow::Nodes) => Err(TextError::TooManyNodes { limit: max_nodes }),
        Some(Overflow::Depth) => Err(TextError::TooDeep {
            limit: limits.max_depth,
        }),
        Some(Overflow::Attributes) => Err(TextError::TooManyAttributes),
        Some(Overflow::AttributeBytes) => Err(TextError::OutputTooLarge {
            limit: max_attribute_bytes,
        }),
        Some(Overflow::Steps) => Err(steps.error()),
    };
    let input = BufferQueue::default();
    let mut scanner = Scanner::new(html.strip_prefix('\u{feff}').unwrap_or(html));
    while let Some(piece) = scanner
        .piece(watch.raw.get(), steps)
        .map_err(|OutOfSteps| steps.error())?
    {
        watch.counted.set(scanner.attributes());
        input.push_back(StrTendril::from_slice(piece));
        while !matches!(tokenizer.feed(&input), TokenizerResult::Done) {}
        scanner.heard(watch.token.take(), watch.declaration.take());
        within()?;
    }
    tokenizer.end();
    within()?;
    let mut tree = tokenizer.sink.builder.sink.finish();
    tree.root = tree
        .children(DOCUMENT)
        .find(|&id| tree.is_html(id, "html"))
        .unwrap_or(DOCUMENT);
    if tree.max_depth() > limits.max_depth {
        return Err(TextError::TooDeep {
            limit: limits.max_depth,
        });
    }
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::PIECE;

    fn text_of(tree: &Tree, top: NodeId) -> String {
        tree.descendants_of(top)
            .filter_map(|id| tree.node_text(id))
            .collect()
    }

    fn roundtrip(html: &str) -> String {
        parse(html, &Limits::default())
            .expect("parsed")
            .serialize()
            .expect("serialized")
    }

    proptest::proptest! {
        /// The output is the library's own, for every kind of name, value and text.
        #[test]
        fn writes_what_the_library_writes(
            element in proptest::sample::select(vec!["p", "a", "br", "script", "noscript", "pre"]),
            values in proptest::collection::vec("[&<>\"'a\u{a0}\u{c2}\u{e9}\u{1f600} ;]{0,40}", 5),
            text in "[&<>\"'a\u{a0}\u{c2}\u{e9}\u{1f600} \n]{0,700}",
        ) {
            let names = [
                QualName::new(None, ns!(), LocalName::from("href")),
                QualName::new(None, ns!(xml), LocalName::from("lang")),
                QualName::new(None, ns!(xmlns), local_name!("xmlns")),
                QualName::new(None, ns!(xmlns), LocalName::from("xlink")),
                QualName::new(None, ns!(xlink), LocalName::from("href")),
            ];
            let attrs: Vec<Attribute> = names
                .into_iter()
                .zip(&values)
                .map(|(name, value)| Attribute { name, value: StrTendril::from_slice(value) })
                .collect();
            let mut ours = Output::new();
            ours.start_elem(html_name(element), &attrs).expect("written");
            ours.write_text(&text).expect("written");
            ours.start_elem(html_name("i"), &attrs[..1]).expect("written");
            let mut library = Output::new().0;
            library
                .start_elem(html_name(element), attrs.iter().map(|a| (&a.name, &*a.value)))
                .expect("written");
            library.write_text(&text).expect("written");
            library
                .start_elem(html_name("i"), attrs[..1].iter().map(|a| (&a.name, &*a.value)))
                .expect("written");
            proptest::prop_assert_eq!(
                String::from_utf8(ours.0.writer),
                String::from_utf8(library.writer)
            );
        }
    }

    #[test]
    fn writing_a_text_or_an_attribute_is_linear() {
        for unit in ["&", "\u{a0}", "\u{a9}", "\"", "&<"] {
            crate::growth::assert_linear("", unit, "", |text| {
                Output::new().write_text(text).expect("written");
            });
            crate::growth::assert_linear("", unit, "", |value| {
                let attrs = [attribute("title", value)];
                Output::new()
                    .start_elem(html_name("p"), &attrs)
                    .expect("written");
            });
        }
    }

    #[test]
    fn the_attributes_a_tree_may_hold_are_limited_while_parsing() {
        let limits = Limits {
            max_output_bytes: 100,
            ..Limits::default()
        };
        // Eleven bytes in each `b`; the parser makes one per paragraph.
        let paragraphs = |n: usize| format!("<p><b title=abcdef>x{}", "<p>x".repeat(n));
        assert!(parse(&paragraphs(8), &limits).is_ok());
        assert_eq!(
            parse(&paragraphs(9), &limits).err(),
            Some(TextError::OutputTooLarge { limit: 100 })
        );
    }

    /// The library's own reading of `html`, in one piece: the tree, the comparisons its tags
    /// took, and whether a repeated name or an unfinished tag makes ours differ.
    fn library(html: &str) -> (String, usize, bool) {
        struct Whole<'a> {
            builder: TreeBuilder<NodeId, Sink<'a>>,
            comparisons: Cell<usize>,
            differs: Cell<bool>,
        }
        impl TokenSink for Whole<'_> {
            type Handle = NodeId;
            fn process_token(&self, token: Token, line: u64) -> TokenSinkResult<NodeId> {
                match &token {
                    Token::TagToken(tag) => {
                        let n = tag.attrs.len();
                        self.comparisons
                            .set(self.comparisons.get() + n * n.saturating_sub(1) / 2);
                        if tag.had_duplicate_attributes {
                            self.differs.set(true);
                        }
                    }
                    Token::ParseError(error)
                        if error.contains("EOF")
                            && ["Attribute", "Tag"].iter().any(|s| error.contains(s)) =>
                    {
                        self.differs.set(true);
                    }
                    _ => {}
                }
                self.builder.process_token(token, line)
            }
            fn end(&self) {
                self.builder.end();
            }
            fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
                self.builder
                    .adjusted_current_node_present_but_not_in_html_namespace()
            }
        }
        let steps = Steps::for_bytes(1 << 40);
        let unbounded = Limits {
            max_input_bytes: usize::MAX,
            max_output_bytes: usize::MAX,
            max_depth: usize::MAX,
            max_elements: usize::MAX,
        };
        let sink = Sink::new(html, &unbounded, &steps);
        let context = create_element(&sink, html_name("div"), Vec::new());
        let whole = Whole {
            builder: TreeBuilder::new_for_fragment(sink, context, None, TreeBuilderOpts::default()),
            comparisons: Cell::new(0),
            differs: Cell::new(false),
        };
        let tokenizer = Tokenizer::new(whole, TokenizerOpts::default());
        let input = BufferQueue::default();
        input.push_back(StrTendril::from_slice(html));
        while !matches!(tokenizer.feed(&input), TokenizerResult::Done) {}
        tokenizer.end();
        let whole = tokenizer.sink;
        let mut tree = whole.builder.sink.finish();
        tree.root = tree
            .children(DOCUMENT)
            .find(|&id| tree.is_html(id, "html"))
            .expect("a root");
        (
            tree.serialize().expect("serialized"),
            whole.comparisons.get(),
            whole.differs.get(),
        )
    }

    /// Our reading of `html`: the tree and the comparisons charged.
    fn charged(html: &str) -> (String, usize) {
        let steps = Steps::for_bytes(1 << 40);
        let tree = parse_within(html, &Limits::CEILING, &steps).expect("parsed");
        (tree.serialize().expect("serialized"), steps.compared())
    }

    /// Fragments that begin, end and imitate every context a tag can or cannot start in.
    fn soup() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::prelude::*;
        let unit = proptest::sample::select(vec![
            "<p ",
            "<p",
            "</p",
            "<p a b c d>",
            "<p\ta/b='x'c=\"y\"\"d>",
            ">",
            "<",
            "</",
            "/",
            "=",
            "\"",
            "'",
            "\"\"",
            "''",
            " ",
            "\n",
            "\r",
            "\r\n",
            "\x0c",
            "\0",
            "a",
            "b ",
            "c=",
            "d=\"",
            "e='",
            "f=g ",
            "é",
            "h\u{a0}",
            "&",
            "&amp",
            "&am",
            "&#",
            "&#x3",
            ";",
            "<!--",
            "-->",
            "--!>",
            "--",
            "-",
            "!",
            "<!",
            "<!>",
            "<!-->",
            "<!--->",
            "<?",
            "<?php ",
            "</>",
            "</ ",
            "<!DOCTYPE ",
            "<!doctype html PUBLIC \"",
            "SYSTEM '",
            "<![CDATA[",
            "<![cdata[",
            "]]>",
            "]]",
            "]",
            "<svg>",
            "<svg ",
            "</svg>",
            "<math><mi>",
            "<math><annotation-xml encoding=text/html>",
            "</annotation-xml>",
            "<title>",
            "</title",
            "<style>",
            "<style ",
            "</style",
            "</style>",
            "</STYLE ",
            "</style/",
            "<script>",
            "</script",
            "</script>",
            "<script",
            "<textarea>",
            "</textarea ",
            "</textarea>",
            "<xmp>",
            "</xmp ",
            "<iframe>",
            "</iframe>",
            "<noscript>",
            "</noscript ",
            "<table>",
            "<td>",
            "</table>",
            "<select>",
            "<template>",
            "</template>",
            "<frameset>",
            "<html i>",
            "<body j k>",
        ]);
        let long =
            (0..3_usize, 500..515_usize).prop_map(|(kind, n)| ["x", "<", "é"][kind].repeat(n));
        let unit = prop_oneof![
            60 => unit.prop_map(str::to_owned),
            1 => long,
            1 => Just("<plaintext>".to_owned()),
        ];
        proptest::collection::vec(unit, 0..60).prop_map(|units| units.concat())
    }

    /// `soup`, with more cases than usual if the environment asks for them.
    fn cases() -> proptest::test_runner::Config {
        let config = proptest::test_runner::Config::default();
        proptest::test_runner::Config {
            cases: config.cases.max(2_000),
            ..config
        }
    }

    proptest::proptest! {
        #![proptest_config(cases())]

        /// The scanner never counts less than the tokenizer compares, and exactly that much
        /// where no name is repeated; feeding in pieces changes nothing about the tree.
        #[test]
        fn the_scanner_keeps_step_with_the_tokenizer(html in soup()) {
            let (tree, comparisons, differs) = library(&html);
            let (ours, charged) = charged(&html);
            proptest::prop_assert_eq!(ours, tree);
            proptest::prop_assert!(charged >= comparisons, "{} < {}", charged, comparisons);
            if !differs {
                proptest::prop_assert_eq!(charged, comparisons);
            }
        }
    }

    #[test]
    fn a_tag_is_counted_wherever_it_starts() {
        let tag = "<p a b c d e f g h>";
        for before in [
            "",
            "&",
            "&am",
            "a < b </> ",
            "<!-- <b \" -->",
            "<!-- > <b ' --!>",
            "<!--><b>",
            "<!DOCTYPE a \"x>",
            "<![CDATA[ <b \">",
            "<svg><![CDATA[ > <b \" ]]>",
            "<svg><![CDATA[\0> <b \" ]]>",
            "<p title='<b \"'>",
            "<style> a <b \" </style>",
            "<style></b \" </style>",
            "<style></b</style \">\">",
            "<style></b<</style>",
            "<style>&</styl</style>",
            "<textarea>&am</b '</textarea>",
            "<title><!-- </title>",
            "<script> if (a<b && c<\"d) </script>",
            "<script><!-- <script> </script <b \" --></script>",
            "<script><!-- <script> </script> </script>",
            "<select><style></select></style>",
        ] {
            let html = format!("{before}{tag}");
            let (_, comparisons, _) = library(&html);
            assert!(comparisons >= 28, "{html:?} holds the tag");
            assert_eq!(charged(&html).1, comparisons, "{html:?}");
        }
        // Not a tag there, so nothing is counted.
        for before in [
            "<!-- ",
            "<style>",
            "<script>",
            "<plaintext></plaintext>",
            "<i title='",
        ] {
            let html = format!("{before}{tag}");
            assert_eq!(charged(&html).1, 0, "{html:?}");
        }
    }

    #[test]
    fn a_byte_order_mark_is_dropped_only_at_the_start() {
        assert_eq!(
            roundtrip("\u{feff}<p>\u{feff}a</p>\u{feff}b"),
            "<p>\u{feff}a</p>\u{feff}b"
        );
    }

    /// Steps it takes to parse `html`.
    fn steps(html: &str) -> usize {
        let steps = Steps::for_bytes(1 << 40);
        parse_within(html, &Limits::CEILING, &steps).expect("parsed");
        steps.spent()
    }

    /// Steps that `unit` adds to `before` each time it is repeated.
    fn steps_for_each(before: &str, unit: &str) -> usize {
        let of = |n: usize| steps(&format!("{before}{}", unit.repeat(n)));
        (of(300) - of(200)) / 100
    }

    #[test]
    fn every_walk_over_open_elements_is_paid() {
        let added = |before: &str, unit: &str| {
            let of = |depth| {
                let html = format!("{before}{}", "<div>".repeat(depth));
                steps_for_each(&html, unit)
            };
            of(210) - of(10)
        };
        // The scope of a `p` is searched up to the root, with two questions at each element.
        assert!(added("", "</p>") >= 2 * 200 * VISIT);
        // The text and the `br` look for the open `b` among the open elements.
        assert_eq!(added("<b>", "x<br>"), 2 * 200 * VISIT);
    }

    #[test]
    fn walks_over_formatting_elements_left_behind_are_paid() {
        // Each cell ends with its `object` open: the `b` stays behind the cell's marker.
        let cells = |n: usize| format!("<table><tr>{}", "<td><b><object></td>".repeat(n));
        let (few, many) = (cells(10), cells(110));
        for tag in ["</b>", "</i>"] {
            let added = steps_for_each(&many, tag) - steps_for_each(&few, tag);
            // A walk of ours over the elements; the markers, by those that can be there.
            assert!(added >= 100 * VISIT + 2 * 100, "{tag}: {added}");
        }
        // Markers alone, without an element between them.
        let cells = |n: usize| format!("<table>{}", "<object><tbody>".repeat(n));
        let added = steps_for_each(&cells(110), "</b>") - steps_for_each(&cells(10), "</b>");
        assert_eq!(added, 2 * 100);
        // Each element made may be looked for among them, too.
        let added = steps_for_each(&cells(110), "<hr>") - steps_for_each(&cells(10), "<hr>");
        assert_eq!(added, 3 * 100);
        // Cells leave none behind, unless a template ends around them.
        let cells = |n: usize| format!("<table><tr>{}", "<td>x</td>".repeat(n));
        let added = steps_for_each(&cells(110), "</b>") - steps_for_each(&cells(10), "</b>");
        assert_eq!(added, 0);
        let cells = |n: usize| "<template><td><td></template>".repeat(n);
        let added = steps_for_each(&cells(110), "</b>") - steps_for_each(&cells(10), "</b>");
        assert_eq!(added, 3 * 2 * 100);
    }

    #[test]
    fn comparing_formatting_elements_is_paid() {
        let names = |n: usize| (0..n).map(|i| format!(" a{i}")).collect::<String>();
        // What the attributes at `@` add to the steps of the tag `last`.
        let added = |open: &str, last: &str| {
            let of = |attrs: &str| {
                let before = open.replace('@', attrs);
                steps(&format!("{before}{last}")) - steps(&before)
            };
            of(&names(50)) - of("")
        };
        let copied = 50 * COPY;
        // An end tag copies the attributes of one element, also if that is out of scope.
        assert_eq!(added("<b@><table>", "</b>"), copied);
        assert_eq!(added("<b@><b x@><table>", "</b>"), copied);
        // A start tag copies and sorts those of each element of its name, once.
        let sorted = added("<b@>", "<b>") - copied;
        let fifty: Vec<_> = (0..50).map(|i| attribute(&format!("a{i}"), "")).collect();
        assert_eq!(sorted, sorting(&fifty));
        assert!(sorted > copied, "{sorted}");
        let both = added("<b@><b x@>", "<b>") - copied;
        // The `x` is a list to copy with and without them.
        let both = both + LIST;
        assert!((2 * sorted..3 * sorted).contains(&both), "{both}, {sorted}");
        // Those of other names are not looked at.
        assert_eq!(added("<i@>", "<b>"), 0);
        // Its own are copied and sorted as often.
        let own = |open: &str| {
            let tag = format!("{open}<b{}>", names(50));
            steps(&tag) - steps(&format!("{open}<b>"))
        };
        assert_eq!(own("<b><b><b>") - own("<b><b>"), sorted);
        // Each of the two lists of a comparison is asked memory for, however short it is.
        let second = |first: &str, second: &str| steps(&format!("{first}{second}")) - steps(first);
        let copies = 4 * COPY;
        assert_eq!(
            second("<b a>", "<b c>") - second("<b>", "<b>"),
            2 * (LIST + COPY) + copies
        );
        // The size of the charges is calibrated: they pay for the time a comparison was measured
        // to take (fifty-third review, AT2). Measure again before changing a number here.
        assert_eq!((LIST, COPY, VISIT), (48, 16, 4));
        assert_eq!(second("<b a>", "<b c>") - second("<b>", "<b>"), 192);
        // Comparing long values takes longer.
        let long = |length: usize| steps(&format!("<b><b title={}>", "x".repeat(length)));
        assert!(long(16_016) - long(16) >= 1_000);
    }

    #[test]
    fn copying_attributes_into_an_element_made_again_is_paid() {
        // Each paragraph makes the `b` again.
        let made = |attributes: usize| {
            let names: String = (0..attributes).map(|i| format!(" a{i}")).collect();
            steps_for_each(&format!("<p><b{names}>"), "<p>x")
        };
        assert_eq!(made(60) - made(10), 3 * 50 * COPY);
    }

    #[test]
    fn a_text_joined_to_another_is_paid() {
        // The parser only ever moves texts into elements it has just made, so no markup gets
        // here. It would cost the length of the text, so it is charged all the same.
        let mut tree = Tree::new();
        let root = tree.root();
        tree.append_text(root, "a");
        let other = tree.create_element(html_name("p"), Vec::new());
        for before in [false, true] {
            let text = tree.create_text(&"x".repeat(1_000));
            tree.moved.set(0);
            if before {
                tree.append(root, other);
                tree.insert_before(other, text);
            } else {
                tree.append(root, text);
            }
            assert_eq!(tree.moved.get(), 1_000);
        }
        assert_eq!(
            tree.node_text(tree.first_child(root).expect("text"))
                .map(str::len),
            Some(2_001)
        );
    }

    #[test]
    fn nothing_is_built_once_a_budget_is_spent() {
        // Raw text comes in one piece, however long, so the end of the piece is too late to
        // stop. Each of these characters is a token that looks through all of the stack.
        for unit in ["\n", "\0"] {
            let html = format!(
                "<b>{}<plaintext>{}",
                "<div>".repeat(250),
                unit.repeat(100_000)
            );
            let steps = Steps::for_bytes(html.len());
            assert_eq!(
                parse_within(&html, &Limits::CEILING, &steps).err(),
                Some(TextError::TooComplex)
            );
            // The rest of one token's walks.
            assert!(steps.unpaid() < 2_000, "{unit:?}: {}", steps.unpaid());
        }
    }

    #[test]
    fn a_short_text_cannot_make_a_large_tree() {
        // Fifty-third review, AT1: 10 KB made 500,000 nodes, which held 100 MB.
        let open = |n: usize| (0..n).map(|i| format!("<b c{i}>")).collect::<String>();
        let refused = |html: &str| {
            assert_eq!(
                parse(html, &Limits::CEILING).err(),
                Some(TextError::TooManyElements {
                    limit: Limits::DEFAULT.max_elements + html.len() / 4
                })
            );
        };
        refused(&format!("<p>{}{}", open(250), "<p>x".repeat(1_990)));
        refused(&format!("<p>{}{}", open(250), "<p>x".repeat(199)));
        refused(&format!("<p>{}{}", open(25), "<p>x".repeat(2_000)));
        // Attributes and their text follow the length, too.
        let names: String = (0..1_000).map(|i| format!(" a{i}")).collect();
        assert_eq!(
            parse(
                &format!("<p><b{names}>{}", "<p>x".repeat(200)),
                &Limits::CEILING
            )
            .err(),
            Some(TextError::TooManyAttributes)
        );
        let html = format!("<p><b title={}>{}", "x".repeat(9_000), "<p>x".repeat(300));
        assert_eq!(
            parse(&html, &Limits::CEILING).err(),
            Some(TextError::OutputTooLarge {
                limit: Limits::DEFAULT.max_output_bytes + 4 * html.len()
            })
        );
        // What the default limits allow is allowed here.
        assert!(
            parse(
                &format!("<p>{}{}", open(9), "<p>x".repeat(1_990)),
                &Limits::CEILING
            )
            .is_ok()
        );
    }

    #[test]
    fn ordinary_markup_is_accepted_at_raised_limits() {
        // Three times the elements of the default limits.
        for (name, html) in ordinary(60_000, 3 << 20) {
            if let Err(error) = parse(&html, &Limits::CEILING) {
                panic!("{name}: {error}");
            }
        }
    }

    #[test]
    fn how_deep_markup_may_be_at_raised_limits() {
        // Above 512 KiB a text has only the steps of its own bytes: what the documentation of
        // `Limits` says of that.
        let refused = |depth: usize, unit: &str| {
            let html = format!("{}{}", "<div>".repeat(depth), unit.repeat(3_000));
            parse_within(&html, &Limits::CEILING, &Steps::for_bytes(html.len())).err()
        };
        for unit in ["<p>x</p>", "<p></p>", "<li>x</li>", "<p>x <b>y</b></p>"] {
            assert_eq!(refused(95, unit), None, "{unit}");
            assert_eq!(refused(200, unit), Some(TextError::TooComplex), "{unit}");
        }
        for unit in ["<p>some words</p>", "<br>"] {
            assert_eq!(refused(250, unit), None, "{unit}");
        }
    }

    /// What another tree makes of `html`, built by the same parser.
    fn reference(html: &str) -> String {
        use html5ever::tendril::TendrilSink;
        use markup5ever_rcdom::{RcDom, SerializableHandle};
        let dom = html5ever::parse_fragment(
            RcDom::default(),
            Default::default(),
            html_name("div"),
            Vec::new(),
            true,
        )
        .one(html);
        let root = dom.document.children.borrow()[0].clone();
        let mut out = Vec::new();
        html5ever::serialize::serialize(
            &mut out,
            &SerializableHandle::from(root),
            SerializeOpts::default(),
        )
        .expect("serialized");
        String::from_utf8(out).expect("utf-8")
    }

    #[test]
    fn mathml_annotations_in_html_hold_html() {
        for (html, tree) in [
            (
                "<math><annotation-xml encoding=text/html><p>a</p></annotation-xml></math>b",
                "<math><annotation-xml encoding=\"text/html\"><p>a</p></annotation-xml></math>b",
            ),
            (
                "<math><annotation-xml encoding='Application/XHTML+XML'>a<b>c",
                "<math><annotation-xml encoding=\"Application/XHTML+XML\">a<b>c</b></annotation-xml></math>",
            ),
            // In any other, markup in HTML ends the formula.
            (
                "<math><annotation-xml encoding=MathML-Content><p>a</p></annotation-xml></math>b",
                "<math><annotation-xml encoding=\"MathML-Content\"></annotation-xml></math><p>a</p>b",
            ),
            (
                "<math><annotation-xml><p>a",
                "<math><annotation-xml></annotation-xml></math><p>a</p>",
            ),
            (
                "<math><mi encoding=text/html><annotation-xml><p>a",
                "<math><mi encoding=\"text/html\"><annotation-xml><p>a</p></annotation-xml></mi></math>",
            ),
        ] {
            assert_eq!(roundtrip(html), tree, "{html}");
            assert_eq!(reference(html), tree, "{html}");
            assert_eq!(roundtrip(tree), tree, "{html}");
        }
    }

    #[test]
    fn what_an_insertion_moves_is_paid() {
        // Ending the `b` puts the `p` with what it holds into the innermost `span`, and then a
        // new `b` with that into the `p`. The text makes the tree climb from there, twice.
        let climbed = |depth: usize| {
            let open = "<span>".repeat(depth);
            steps(&format!("{open}<b><p>x</b>")) - steps(&format!("{open}<b><p></b>"))
        };
        assert_eq!(climbed(110) - climbed(10), 2 * 100 * VISIT);
        let children = |n: usize| {
            let html = format!("<b><p>{}", "<br>".repeat(n));
            steps(&format!("{html}</b>")) - steps(&html)
        };
        assert_eq!(children(110) - children(10), 100 * VISIT);
    }

    #[test]
    fn a_stack_deeper_than_estimated_is_refused_early() {
        // Ending the `b` eight times over leaves the ninth `div` with a depth of one.
        let nest = format!("<b>{}</b>", "<div>".repeat(9));
        let html = format!("{}{}", nest.repeat(2_000), "</x>".repeat(90_000));
        assert_eq!(
            parse(&html, &Limits::DEFAULT).err(),
            Some(TextError::TooComplex)
        );
        // The end finds out, if nothing else does.
        assert!(matches!(
            parse(&nest.repeat(40), &Limits::DEFAULT).err(),
            Some(TextError::TooDeep { .. })
        ));
    }

    #[test]
    fn every_node_is_counted() {
        // What the README says a node takes.
        assert!(size_of::<Node>() <= 160 && size_of::<Attribute>() == 40);
        let limits = Limits {
            max_elements: 100,
            ..Limits::DEFAULT
        };
        let refused = Some(TextError::TooManyNodes { limit: 400 });
        for unit in [
            "<!>",
            "<?x>",
            "<!--x-->",
            "</ x>",
            "x<!>",
            "<svg></svg><!><!><!><!><!>",
        ] {
            assert_eq!(parse(&unit.repeat(400), &limits).err(), refused, "{unit}");
        }
        assert!(parse(&"<!>".repeat(390), &limits).is_ok());
        // Nodes that are no elements are never copied and take bytes of their own, two or more on
        // average, so their number follows the length of the text without a budget for that.
        // The document itself is one, and a text alone needs one byte.
        for unit in ["x", "<!>", "<?x>", "x<!>", "</ x>", "<table>x<!>"] {
            for times in [1, 2, 3, 10_000] {
                let html = unit.repeat(times);
                let tree = parse(&html, &Limits::CEILING).expect("parsed");
                let others = tree.nodes.len() - tree.elements_created;
                assert!(others <= html.len().div_ceil(2) + 1, "{unit}: {others}");
            }
        }
        // Between elements there are never as many texts.
        assert!(parse(&"x<hr>".repeat(95), &limits).is_ok());
    }

    #[test]
    fn text_put_before_a_table_joins_the_text_there() {
        let html = format!("<table>{}x<tr><td>y", "\n".repeat(5_000));
        let tree = parse(&html, &Limits::DEFAULT).expect("parsed");
        // The document, the context, the root, four elements and two texts.
        assert_eq!(tree.nodes.len(), 9);
        assert!(
            tree.serialize()
                .expect("ok")
                .ends_with("\nx<table><tbody><tr><td>y</td></tr></tbody></table>")
        );
    }

    /// Shapes that make the tokenizer, the tree builder or the tree do more than constant work
    /// for a token: what comes first, then two halves of one thing repeated each.
    #[test]
    fn reading_hostile_markup_is_linear() {
        let nest = format!("<b>{}</b>", "<div>".repeat(9));
        let dense = format!(
            "<td>{}<object></td>",
            ["b", "i", "u", "s", "em", "tt"]
                .map(|t| format!("<{t}>").repeat(3))
                .concat()
        );
        let deep = "<div>".repeat(200);
        let open = "<span>".repeat(200);
        let plaintext = format!("<b>{deep}<plaintext>");
        let differing: String = (0..45).map(|i| format!("<b title={i}>")).collect();
        for (before, unit, after) in [
            ("<table><tr>", "<td><b><object></td>", "</b>"),
            ("<table><tr>", &*dense, "</b>"),
            ("<table><tr>", "<td><b><object></td>", "<i></i>"),
            ("<table>", "<object><tbody>", "<b></b>"),
            ("<table>", "<object><caption>", "<b>"),
            ("", "<template><td><td></template>", "<b></b>"),
            ("", &*nest, "</x>"),
            ("", &*nest, "<li>"),
            ("", &*nest, "x<br>"),
            (&*deep, "<li>", "</li>"),
            (&*deep, "<p>", "</p>"),
            (&*open, "<dd>", "</dd>"),
            (&*open, "</x>", "x"),
            ("", "<b><p>", "</b>"),
            ("", "<a><p>", "</a>"),
            ("", "<nobr>x", "</nobr>"),
            ("<b><p>", "<hr>", "</b><b><p>"),
            ("<p><b a b c d e f g h i j>", "<p>x", "<b>"),
            ("<table>", "\n", "x"),
            ("<table>", "x<b>y</b>", "<tr>"),
            ("<table>", "x<!>", "x"),
            ("", "<!>x", "<!>"),
            ("<select>", "<option>x", "</option>"),
            ("<svg>", "<desc><p>x</p></desc>", "</x>"),
            ("<svg>", "<path a b c d=e/>", "<b>"),
            ("<b", " a=b", ">"),
            ("&", "a", ";"),
            ("<style>", "</b", "</style>"),
            (&*plaintext, "\n", "\0"),
            (&*differing, "<b title=z>", "x</b>"),
            ("<math><annotation-xml encoding=text/html>", "<p>x", "</x>"),
        ] {
            let input = |size: usize| {
                let half = |unit: &str| unit.repeat(size / 2 / unit.len());
                format!("{before}{}{}", half(unit), half(after))
            };
            crate::growth::assert_linear_for(&format!("{unit:?}, {after:?}"), input, |html| {
                // No more than its own bytes pay for: what a short text may take in any case
                // would be reached by the longer input alone.
                let steps = Steps::for_bytes(html.len());
                let _ = std::hint::black_box(parse_within(html, &Limits::CEILING, &steps));
            });
        }
    }

    #[test]
    fn ordinary_markup_takes_a_small_part_of_its_steps() {
        let limits = Limits::DEFAULT;
        for (name, html) in ordinary(limits.max_elements, limits.max_input_bytes) {
            let steps = Steps::to_parse(&html, &limits);
            if let Err(error) = parse_within(&html, &limits, &steps) {
                panic!("{name}: {error}");
            }
            assert!(steps.spent() < limits.max_input_bytes * 32, "{name}");
        }
    }

    /// Ordinary markup, repeated up to `elements` elements or `bytes` bytes.
    fn ordinary(elements: usize, bytes: usize) -> Vec<(&'static str, String)> {
        let attrs = |n: usize| {
            (0..n)
                .map(|i| format!(" data-a{i}=\"v{i}\""))
                .collect::<String>()
        };
        let cell = |n: usize| format!("<td{}>x</td>", attrs(n));
        let row = |n: usize| format!("<tr>{}</tr>", cell(n).repeat(9));
        let list = format!("{}{}", "<ul><li>x".repeat(20), "</li></ul>".repeat(20));
        let deep = "<div>".repeat(44);
        [
            ("paragraphs", "", "<p>Some <b>bold</b> and <a href=\"/x\">link</a>.</p>\n".to_owned(), 3),
            ("legacy font", "", "<p><font face=\"Arial\" size=\"2\" color=\"red\" style=\"x\">text".to_owned(), 5),
            ("legacy font, differing", "", "<p><font face=\"Arial\" size=\"2\"><font color=\"red\" style=\"x\">text".to_owned(), 9),
            ("three wrapper fonts", "<font face=a size=1><font color=b size=2><font face=c lang=en>", "<p><font size=\"3\" color=\"red\">x</font></p>".to_owned(), 2),
            ("office export", "", "<p class=\"n\" style=\"m\"><font face=\"A\"><font size=\"2\"><font color=\"#000\">x</font></font></font></p>".to_owned(), 4),
            ("spreadsheet", "<table><tbody>", row(7), 10),
            ("wide cells", "<table><tbody>", row(8), 10),
            ("cells with open fonts", "<table><tbody>", format!("<tr>{}</tr>", "<td><font size=\"1\"><b>x</td>".repeat(5)), 16),
            ("svg", "<svg>", format!("<path{}/>", attrs(10)), 1),
            ("misnested", "", "<p><b>a<i>b</b>c</i></p>".to_owned(), 4),
            ("open anchors", "", "<p><a href=\"/x\">text</p>".to_owned(), 3),
            ("lists", "", list, 40),
            ("deep paragraphs", &*deep.clone(), "<p>x</p>".to_owned(), 1),
            ("deep formatting", &*deep, "<p>x <b>y</b> <i>z</i></p>".to_owned(), 3),
            ("comments", "", "<!-- block --><p>text</p><!-- /block -->\n".to_owned(), 1),
        ]
        .into_iter()
        .map(|(name, prefix, unit, each): (_, &str, String, usize)| {
            let count = ((elements - 200) / each).min((bytes - prefix.len()) / unit.len());
            (name, format!("{prefix}{}", unit.repeat(count)))
        })
        .collect()
    }

    #[test]
    fn budgets_hold_for_what_the_end_of_the_text_makes() {
        // The text in the table waits for the next token, and then reopens the `b` before it.
        let html = "<p><b>a</p><table>x";
        let elements = parse(html, &Limits::default())
            .expect("parsed")
            .elements_created;
        let limits = |max_elements| Limits {
            max_elements,
            ..Limits::default()
        };
        assert!(parse(html, &limits(elements)).is_ok());
        assert!(parse("<p><b>a</p><table>", &limits(elements - 1)).is_ok());
        assert_eq!(
            parse(html, &limits(elements - 1)).err(),
            Some(TextError::TooManyElements {
                limit: elements - 1
            })
        );
    }

    #[test]
    fn the_number_of_attributes_a_tree_may_hold_is_limited_while_parsing() {
        // Room for 100. The names and values are far too short to count.
        let limits = Limits {
            max_input_bytes: 400,
            ..Limits::default()
        };
        let paragraphs = |n: usize| format!("<p><b a c d e f g h i j k>x{}", "<p>x".repeat(n));
        assert!(parse(&paragraphs(9), &limits).is_ok());
        assert_eq!(
            parse(&paragraphs(10), &limits).err(),
            Some(TextError::TooManyAttributes)
        );
        // A text longer than the input limit, made by a filter, may have more.
        assert!(parse(&"<p a b c d e>some text</p>".repeat(30), &limits).is_ok());
    }

    #[test]
    fn parses_and_serializes_a_fragment() {
        assert_eq!(roundtrip("<p>a<b>b</b></p>"), "<p>a<b>b</b></p>");
        assert_eq!(roundtrip("a &amp; <i>b</i>"), "a &amp; <i>b</i>");
        assert_eq!(roundtrip("<p>x"), "<p>x</p>");
        assert_eq!(roundtrip(""), "");
    }

    #[test]
    fn keeps_comments_doctypes_out_of_the_way() {
        assert_eq!(roundtrip("<!--c-->x"), "<!--c-->x");
        assert_eq!(roundtrip("<?php x ?>y"), "<!--?php x ?-->y");
    }

    #[test]
    fn foster_parenting_and_adoption_build_a_tree() {
        assert_eq!(
            roundtrip("<table>x<tr><td>y</td></tr></table>"),
            "x<table><tbody><tr><td>y</td></tr></tbody></table>"
        );
        assert_eq!(roundtrip("<b>1<p>2</b>3</p>"), "<b>1</b><p><b>2</b>3</p>");
    }

    #[test]
    fn preformatted_text_keeps_its_leading_newlines() {
        assert_eq!(roundtrip("<pre>\n\nx</pre>"), "<pre>\n\nx</pre>");
        assert_eq!(roundtrip("<pre>\nx</pre>"), "<pre>x</pre>");
        assert_eq!(
            roundtrip(&roundtrip("<pre>\n\n\nx</pre>")),
            "<pre>\n\n\nx</pre>"
        );
    }

    #[test]
    fn splits_input_on_character_boundaries() {
        for unit in ["é", "€", "𝄞"] {
            let text = unit.repeat(PIECE);
            assert_eq!(roundtrip(&text), text);
        }
    }

    #[test]
    fn document_level_markup_in_a_fragment() {
        // `html` and `body` start tags inside content add their attributes to elements the
        // fragment does not show; a document type is ignored.
        assert_eq!(
            roundtrip("<!DOCTYPE html><html lang=en><body class=x>a"),
            "a"
        );
        let tree = parse("x<b>y</b>", &Limits::default()).expect("parsed");
        let text = tree.first_child(tree.root()).expect("text");
        assert_eq!(tree.node_text(text), Some("x"));
        assert_eq!(text_of(&tree, tree.root()), "xy");
    }

    #[test]
    fn counts_elements_and_depth() {
        let tree = parse("<div><p><b>x</b></p></div><i></i>", &Limits::default()).expect("ok");
        assert_eq!(tree.element_count(), 4);
        assert_eq!(tree.max_depth(), 3);
        let limits = Limits {
            max_elements: 3,
            ..Limits::default()
        };
        assert_eq!(
            parse("<i></i><i></i><i></i><i></i>", &limits).err(),
            Some(TextError::TooManyElements { limit: 3 })
        );
        let limits = Limits {
            max_depth: 2,
            ..Limits::default()
        };
        assert_eq!(
            parse("<div><div><div>x</div></div></div>", &limits).err(),
            Some(TextError::TooDeep { limit: 2 })
        );
    }

    #[test]
    fn overflow_stops_parsing_early() {
        let limits = Limits {
            max_elements: 10,
            ..Limits::default()
        };
        let html = "<span>".repeat(10_000);
        assert_eq!(
            parse(&html, &limits).err(),
            Some(TextError::TooManyElements { limit: 10 })
        );
        let limits = Limits {
            max_depth: 5,
            ..Limits::default()
        };
        assert_eq!(
            parse(&html, &limits).err(),
            Some(TextError::TooDeep { limit: 5 })
        );
    }

    #[test]
    fn builds_and_edits_trees() {
        let mut tree = Tree::new();
        let root = tree.root();
        let p = tree.create_element(html_name("p"), vec![attribute("title", "t")]);
        tree.append(root, p);
        tree.append_text(p, "a");
        tree.append_text(p, "b");
        let b = tree.create_element(html_name("b"), Vec::new());
        let first = tree.first_child(p).expect("text");
        tree.insert_before(first, b);
        tree.set_attr(p, "title", "u");
        tree.set_attr(p, "lang", "en");
        assert_eq!(tree.attr(p, "title"), Some("u"));
        assert_eq!(
            tree.serialize().expect("ok"),
            "<p title=\"u\" lang=\"en\"><b></b>ab</p>"
        );
        assert_eq!(text_of(&tree, p), "ab");
        // Moving a node below itself is refused.
        tree.append(b, p);
        tree.insert_before(first, p);
        assert_eq!(tree.parent(p), Some(root));
        tree.detach(b);
        assert_eq!(
            tree.serialize().expect("ok"),
            "<p title=\"u\" lang=\"en\">ab</p>"
        );
        assert_eq!(tree.descendants().count(), 2);
        assert_eq!(tree.html_local(p), Some("p"));
        assert!(tree.attrs(first).is_empty());
    }
}
