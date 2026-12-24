//! Markup read into a plain tree, for a program that turns it into something else (an importer
//! turning a page's body into parts).
//!
//! The tree is what the bounded WHATWG parser of this crate made of the text ([`crate::dom`]):
//! nothing in it is safe to write into a page. Whoever writes markup from it passes that
//! through the [`Sanitiser`](crate::Sanitiser), as anything an author wrote.

use crate::dom::{self, NodeId, NodeKind, OtherKind, Tree};
use crate::error::TextError;
use crate::limits::Limits;

/// One node of parsed markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkupNode {
    /// An element. `name` is empty for one outside HTML (SVG, MathML).
    Element {
        name: String,
        attributes: Vec<(String, String)>,
        children: Vec<MarkupNode>,
    },
    Text(String),
    Comment(String),
}

impl MarkupNode {
    /// The element's name, or an empty text for any other node.
    pub fn name(&self) -> &str {
        match self {
            Self::Element { name, .. } => name,
            _ => "",
        }
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        match self {
            Self::Element { attributes, .. } => attributes
                .iter()
                .find(|(known, _)| known == name)
                .map(|(_, value)| value.as_str()),
            _ => None,
        }
    }

    pub fn children(&self) -> &[MarkupNode] {
        match self {
            Self::Element { children, .. } => children,
            _ => &[],
        }
    }
}

/// `markup` as a tree, within `limits` (bytes, elements, attributes and nesting; what nests
/// deeper is refused, so a caller may recurse through the tree).
pub fn read_markup(markup: &str, limits: &Limits) -> Result<Vec<MarkupNode>, TextError> {
    if markup.len() > limits.max_input_bytes {
        return Err(TextError::InputTooLarge {
            size: markup.len(),
            limit: limits.max_input_bytes,
        });
    }
    let tree = dom::parse(markup, limits)?;
    if tree.max_depth() > limits.max_depth {
        return Err(TextError::TooDeep {
            limit: limits.max_depth,
        });
    }
    Ok(nodes(&tree, tree.root()))
}

/// The nodes below `parent`; recursion is bounded by the depth checked in [`read_markup`].
fn nodes(tree: &Tree, parent: NodeId) -> Vec<MarkupNode> {
    tree.children(parent)
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Element { attrs } => Some(MarkupNode::Element {
                name: tree.html_local(id).unwrap_or_default().to_owned(),
                attributes: attrs
                    .iter()
                    .map(|a| (a.name.local.to_string(), a.value.to_string()))
                    .collect(),
                children: nodes(tree, id),
            }),
            NodeKind::Text(text) => Some(MarkupNode::Text(text.clone())),
            NodeKind::Other(OtherKind::Comment(text)) => Some(MarkupNode::Comment(text.clone())),
            NodeKind::Other(_) | NodeKind::Document => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_read_as_the_parser_understands_it_and_within_its_limits() {
        let read =
            read_markup("<!-- note --><p class=a>One<b>two</p>", &Limits::DEFAULT).expect("parses");
        assert_eq!(read[0], MarkupNode::Comment(" note ".to_owned()));
        assert_eq!(read[1].name(), "p");
        assert_eq!(read[1].attribute("class"), Some("a"));
        assert_eq!(read[1].children()[0], MarkupNode::Text("One".to_owned()));
        assert_eq!(read[1].children()[1].name(), "b");

        let deep = "<div>".repeat(Limits::DEFAULT.max_depth + 5);
        assert!(read_markup(&deep, &Limits::DEFAULT).is_err());
        let long = "a".repeat(Limits::DEFAULT.max_input_bytes + 1);
        assert!(matches!(
            read_markup(&long, &Limits::DEFAULT),
            Err(TextError::InputTooLarge { .. })
        ));
    }
}
