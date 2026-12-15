//! A small arena tree for HTML fragments, built by the WHATWG parser (`html5ever`) and
//! written back with its serializer.
//!
//! Every pass of this crate that looks at markup (the sanitiser, the tree-based filters and
//! the extractors) works on this tree, never on text with patterns. Parsing is bounded: the
//! input is fed to the parser in small chunks and parsing stops at the first chunk after
//! the element or depth budget of [`Limits`] is spent, so a hostile fragment cannot make the
//! parser build an unbounded tree. Siblings are a linked list, so every insertion the tree
//! builder makes (including foster parenting) is constant time.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;

use html5ever::interface::{ElemName, ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::serialize::{Serialize, SerializeOpts, Serializer, TraversalScope, serialize};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{Attribute, LocalName, Namespace, ParseOpts, QualName, local_name, ns};

use crate::error::TextError;
use crate::limits::Limits;

/// Index of a node in its [`Tree`].
pub(crate) type NodeId = usize;

/// The document node every tree starts with.
const DOCUMENT: NodeId = 0;
/// Bytes handed to the parser per step; parsing stops at the next step once a budget is
/// spent. Within one step the parser can create at most a few elements per byte times the
/// depth (re-creating open formatting elements), so the overshoot stays small.
const CHUNK: usize = 512;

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
    Instruction(String, String),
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
}

impl Tree {
    /// An empty fragment, to build into.
    pub(crate) fn new() -> Self {
        let mut tree = Self {
            nodes: Vec::new(),
            root: DOCUMENT,
            elements_created: 0,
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
        Descendants {
            tree: self,
            top: self.root,
            next: self.first_child(self.root),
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
    /// would make a cycle; the tree refuses such a move (the parser never asks for one).
    fn is_inclusive_ancestor(&self, ancestor: NodeId, node: NodeId) -> bool {
        let mut current = Some(node);
        while let Some(id) = current {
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
        if let (Some(last), NodeKind::Text(text)) = (last, &self.node(child).kind) {
            let text = text.clone();
            if let Some(Node {
                kind: NodeKind::Text(existing),
                ..
            }) = self.node_mut(last)
            {
                existing.push_str(&text);
                return;
            }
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

    /// Appends text to `parent`, merging with a text node that ends it.
    pub(crate) fn append_text(&mut self, parent: NodeId, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.node(parent).last_child
            && let Some(Node {
                kind: NodeKind::Text(existing),
                ..
            }) = self.node_mut(last)
        {
            existing.push_str(text);
            return;
        }
        let node = self.create_text(text);
        self.append(parent, node);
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
        if let (Some(prev), NodeKind::Text(text)) = (prev, &self.node(child).kind) {
            let text = text.clone();
            if let Some(Node {
                kind: NodeKind::Text(existing),
                ..
            }) = self.node_mut(prev)
            {
                existing.push_str(&text);
                return;
            }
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

    /// The concatenated text of `id`'s subtree (for an element) or of the node itself.
    pub(crate) fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        if let NodeKind::Text(text) = &self.node(id).kind {
            out.push_str(text);
            return out;
        }
        let mut stack: Vec<NodeId> = self.children(id).collect();
        stack.reverse();
        while let Some(node) = stack.pop() {
            match &self.node(node).kind {
                NodeKind::Text(text) => out.push_str(text),
                NodeKind::Element { .. } => {
                    let start = stack.len();
                    stack.extend(self.children(node));
                    stack[start..].reverse();
                }
                _ => {}
            }
        }
        out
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

    /// Serializes the fragment (the root's children) with the WHATWG serializer.
    pub(crate) fn serialize(&self) -> Result<String, TextError> {
        let mut out = Vec::new();
        serialize(
            &mut out,
            &Serializable { tree: self },
            SerializeOpts {
                traversal_scope: TraversalScope::ChildrenOnly(None),
                ..SerializeOpts::default()
            },
        )
        .map_err(|_| TextError::Unstable)?;
        String::from_utf8(out).map_err(|_| TextError::Unstable)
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

struct Serializable<'a> {
    tree: &'a Tree,
}

enum Op {
    Open(NodeId),
    Close(QualName),
}

impl Serialize for Serializable<'_> {
    fn serialize<S: Serializer>(&self, serializer: &mut S, _: TraversalScope) -> io::Result<()> {
        let tree = self.tree;
        let mut ops: Vec<Op> = tree.children(tree.root).map(Op::Open).collect();
        ops.reverse();
        while let Some(op) = ops.pop() {
            match op {
                Op::Open(id) => {
                    let node = tree.node(id);
                    match &node.kind {
                        NodeKind::Element { attrs } => {
                            serializer.start_elem(
                                node.name.clone(),
                                attrs.iter().map(|a| (&a.name, &*a.value)),
                            )?;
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
                            serializer.write_comment(text)?;
                        }
                        NodeKind::Other(OtherKind::Doctype(name)) => {
                            serializer.write_doctype(name)?;
                        }
                        NodeKind::Other(OtherKind::Instruction(target, data)) => {
                            serializer.write_processing_instruction(target, data)?;
                        }
                        NodeKind::Document => {}
                    }
                }
                Op::Close(name) => serializer.end_elem(name)?,
            }
        }
        Ok(())
    }
}

/// Why parsing stopped early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overflow {
    Elements,
    Depth,
}

/// The parser's view of a [`Tree`] under construction.
struct Sink {
    tree: RefCell<Tree>,
    max_elements: usize,
    max_depth: usize,
    overflow: Rc<Cell<Option<Overflow>>>,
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

impl Sink {
    fn overflowed(&self, why: Overflow) {
        if self.overflow.get().is_none() {
            self.overflow.set(Some(why));
        }
    }

    fn check_depth(&self, tree: &Tree, child: NodeId) {
        if tree.node(child).depth > self.max_depth.saturating_add(1) {
            self.overflowed(Overflow::Depth);
        }
    }

    fn node_for(&self, tree: &mut Tree, child: NodeOrText<NodeId>) -> NodeId {
        match child {
            NodeOrText::AppendNode(node) => node,
            NodeOrText::AppendText(text) => tree.create_text(&text),
        }
    }
}

impl TreeSink for Sink {
    type Handle = NodeId;
    type Output = Tree;
    type ElemName<'a> = Name;

    fn finish(self) -> Tree {
        self.tree.into_inner()
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> NodeId {
        DOCUMENT
    }

    fn elem_name<'a>(&'a self, target: &'a NodeId) -> Name {
        Name(self.tree.borrow().node(*target).name.clone())
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, _: ElementFlags) -> NodeId {
        let mut tree = self.tree.borrow_mut();
        tree.elements_created += 1;
        if tree.elements_created > self.max_elements {
            self.overflowed(Overflow::Elements);
        }
        if self.overflow.get().is_some() {
            // The result is discarded at the end of this step; keep the tree builder's
            // view consistent (names matter to it) but store nothing more than needed.
            return tree.create_element(name, Vec::new());
        }
        tree.create_element(name, attrs)
    }

    fn create_comment(&self, text: StrTendril) -> NodeId {
        self.tree.borrow_mut().push(Node::new(
            placeholder_name(),
            NodeKind::Other(OtherKind::Comment(text.to_string())),
        ))
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> NodeId {
        self.tree.borrow_mut().push(Node::new(
            placeholder_name(),
            NodeKind::Other(OtherKind::Instruction(target.to_string(), data.to_string())),
        ))
    }

    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        let mut tree = self.tree.borrow_mut();
        if let NodeOrText::AppendText(text) = &child {
            tree.append_text(*parent, text);
            return;
        }
        let child = self.node_for(&mut tree, child);
        tree.append(*parent, child);
        self.check_depth(&tree, child);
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
    }

    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        // Template contents are kept as the element's own children: every pass of this
        // crate either drops `template` with its subtree or reads it as markup.
        *target
    }

    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &NodeId, child: NodeOrText<NodeId>) {
        let mut tree = self.tree.borrow_mut();
        let child = self.node_for(&mut tree, child);
        tree.insert_before(*sibling, child);
        self.check_depth(&tree, child);
    }

    fn add_attrs_if_missing(&self, target: &NodeId, attrs: Vec<Attribute>) {
        let mut tree = self.tree.borrow_mut();
        if let Some(Node {
            kind: NodeKind::Element { attrs: existing },
            ..
        }) = tree.node_mut(*target)
        {
            for attr in attrs {
                if !existing.iter().any(|e| e.name == attr.name) {
                    existing.push(attr);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &NodeId) {
        self.tree.borrow_mut().detach(*target);
    }

    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        let mut tree = self.tree.borrow_mut();
        let children: Vec<NodeId> = tree.children(*node).collect();
        for child in children {
            tree.append(*new_parent, child);
            self.check_depth(&tree, child);
        }
    }
}

/// Parses `html` as the content of a `div`, the way a browser parses markup assigned to an
/// element's inner HTML, within `limits` (elements and depth; the caller checks bytes).
pub(crate) fn parse(html: &str, limits: &Limits) -> Result<Tree, TextError> {
    let overflow = Rc::new(Cell::new(None));
    let sink = Sink {
        tree: RefCell::new(Tree {
            nodes: Vec::new(),
            root: DOCUMENT,
            elements_created: 0,
        }),
        max_elements: limits.max_elements,
        max_depth: limits.max_depth,
        overflow: Rc::clone(&overflow),
    };
    sink.tree
        .borrow_mut()
        .nodes
        .push(Node::new(placeholder_name(), NodeKind::Document));
    let mut parser = html5ever::parse_fragment(
        sink,
        ParseOpts::default(),
        html_name("div"),
        Vec::new(),
        true,
    );
    let mut rest = html;
    while !rest.is_empty() {
        let mut cut = rest.len().min(CHUNK);
        while !rest.is_char_boundary(cut) {
            cut += 1;
        }
        let (chunk, tail) = rest.split_at(cut);
        parser.process(StrTendril::from_slice(chunk));
        rest = tail;
        match overflow.get() {
            Some(Overflow::Elements) => {
                return Err(TextError::TooManyElements {
                    limit: limits.max_elements,
                });
            }
            Some(Overflow::Depth) => {
                return Err(TextError::TooDeep {
                    limit: limits.max_depth,
                });
            }
            None => {}
        }
    }
    let mut tree = parser.finish();
    if tree.elements_created > limits.max_elements {
        return Err(TextError::TooManyElements {
            limit: limits.max_elements,
        });
    }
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

    fn roundtrip(html: &str) -> String {
        parse(html, &Limits::default())
            .expect("parsed")
            .serialize()
            .expect("serialized")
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
            let text = unit.repeat(CHUNK);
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
        assert_eq!(tree.text_content(text), "x");
        assert_eq!(tree.text_content(tree.root()), "xy");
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
        assert_eq!(tree.text_content(p), "ab");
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
