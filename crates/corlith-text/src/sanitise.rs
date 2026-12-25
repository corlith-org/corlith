//! The allow-list sanitiser and the only constructors of [`SafeHtml`].
//!
//! Sanitising parses the markup with the WHATWG HTML parser into a tree, copies into a new
//! tree only what the [`Policy`] allows, and serializes that. The result is accepted only
//! at a **fixed point**: it is parsed again, and both the re-parsed tree and its cleaned
//! copy must serialize to exactly the same bytes. Markup whose meaning changes when it is
//! parsed again (mutation cross-site scripting relies on that) therefore either settles in
//! a few rounds or is refused with [`TextError::Unstable`]; it is never returned. A
//! consequence is idempotence: sanitising sanitised output returns it unchanged.

use std::fmt;

use html5ever::ns;
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};

use crate::dom::{self, NodeId, NodeKind, Tree};
use crate::error::TextError;
use crate::limits::Limits;
use crate::policy::{DROPPED_WITH_CONTENT, LinkPlace, Policy};

/// Rounds of clean-and-reparse before markup is declared unstable. Ordinary markup is
/// stable after one; the parser's corrections (implied end tags, foster parenting) settle
/// in two.
const MAX_ROUNDS: usize = 4;

/// HTML that this crate's sanitiser produced (or text it escaped), and so may be placed
/// into a page without escaping **as element content** — and nowhere else.
///
/// There is no other way to make one: the field is private, there is no public
/// constructor, no `From<String>`, no `Deserialize` and no `Default` that takes content.
///
/// # Element content only (eighth review Y4)
///
/// Sanitised markup contains `"` and `<`: placed in an attribute value, a `<title>`, a
/// `<textarea>`, a `<script>` (JSON included) or a style, it changes the surrounding markup.
/// So the type offers no way to be written into markup by accident:
///
/// * no `Display` and no `AsRef<str>`: `format!("{html}")`, `write!` and generic string
///   code do not accept it (the `compile_fail` examples in the crate root show it);
/// * it serializes as an object, `{"safe_html": "<markup>"}` ([`SAFE_HTML_KEY`]), not as a
///   string: a page prop of this type cannot be passed where a string is expected (an
///   attribute, a `<title>`, a meta tag), and a template engine given it renders an
///   escaped object, never the markup;
/// * the application emits it in exactly one place: the frontend's `FormattedText`
///   component, which places it as the content of its own `div` (see `docs/PAGES.md`).
///
/// [`SafeHtml::as_str`] exists for storing and comparing output (caches, tests). Text that
/// is meant as text — [`SafeHtml::plain_text`], [`crate::TocEntry`] titles, format labels
/// — is a plain `String` and must be escaped like any other.
///
/// To cache rendered output, store [`SafeHtml::as_str`] and turn it back into `SafeHtml`
/// with [`Sanitiser::sanitise`] (or `CompiledFormat::restore`) when reading it: stored
/// text is data, and sanitising already-sanitised markup returns it unchanged.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct SafeHtml(String);

/// The one key of a serialized [`SafeHtml`]: `{"safe_html": "<markup>"}`.
pub const SAFE_HTML_KEY: &str = "safe_html";

impl SafeHtml {
    /// Sanitised markup whose headings were given anchors ([`crate::Anchors`]).
    pub(crate) fn with_anchors(html: String) -> Self {
        Self(html)
    }

    /// The markup, for storing and comparing. Never write it into markup yourself: see the
    /// type's documentation.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl fmt::Debug for SafeHtml {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SafeHtml").field(&self.0).finish()
    }
}

/// Serializes as `{"safe_html": "<markup>"}` (for page props); deliberately not a string
/// and not deserializable.
impl Serialize for SafeHtml {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry(SAFE_HTML_KEY, &self.0)?;
        map.end()
    }
}

/// Escapes plain text for use as HTML element content or a quoted attribute value.
pub fn escape(text: &str) -> SafeHtml {
    SafeHtml(escape_str(text))
}

/// [`escape`] as a plain string, for filters that build markup.
pub(crate) fn escape_str(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// A validated policy with its limits: the last stage of every text format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sanitiser {
    policy: Policy,
    limits: Limits,
    /// Decides the `rel` of links only.
    pub(crate) place: LinkPlace,
}

impl Sanitiser {
    /// Validates both and builds the sanitiser.
    pub fn new(policy: Policy, limits: Limits) -> Result<Self, TextError> {
        policy.validate()?;
        limits.validate()?;
        Ok(Self {
            policy,
            limits,
            place: LinkPlace::default(),
        })
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Sanitises `html` submitted directly (at most `max_input_bytes`).
    pub fn sanitise(&self, html: &str) -> Result<SafeHtml, TextError> {
        if html.len() > self.limits.max_input_bytes {
            return Err(TextError::InputTooLarge {
                size: html.len(),
                limit: self.limits.max_input_bytes,
            });
        }
        self.sanitise_output(html)
    }

    /// Sanitises the output of a format's filters (at most `max_output_bytes`).
    pub(crate) fn sanitise_output(&self, html: &str) -> Result<SafeHtml, TextError> {
        self.settle(html, MAX_ROUNDS)
    }

    /// Cleans and re-parses until the markup is a fixed point, for at most `rounds`
    /// rounds.
    fn settle(&self, html: &str, rounds: usize) -> Result<SafeHtml, TextError> {
        let limit = self.limits.max_output_bytes;
        let mut current = html.to_owned();
        for _ in 0..rounds {
            if current.len() > limit {
                return Err(TextError::OutputTooLarge { limit });
            }
            let parsed = dom::parse(&current, &self.limits)?;
            let cleaned = clean(&parsed, &self.policy, &self.place).serialize()?;
            if cleaned == current && parsed.serialize()? == current {
                return Ok(SafeHtml(current));
            }
            current = cleaned;
        }
        Err(TextError::Unstable)
    }

    /// Re-checks markup this crate rebuilt from a tree of sanitised output (a summary).
    pub(crate) fn resanitise(&self, html: &str) -> Result<SafeHtml, TextError> {
        self.sanitise_output(html)
    }
}

/// What happens to a node of the source tree.
enum Action {
    Keep,
    Unwrap,
    Drop,
}

fn action(tree: &Tree, id: NodeId, policy: &Policy) -> Action {
    let node = tree.node(id);
    match &node.kind {
        NodeKind::Text(_) => Action::Keep,
        NodeKind::Element { .. } => {
            if node.name.ns != ns!(html) {
                // SVG, MathML: a different parsing context. Removed with everything in it.
                return Action::Drop;
            }
            let local = &*node.name.local;
            if DROPPED_WITH_CONTENT.contains(&local) {
                Action::Drop
            } else if policy.allows_element(local) {
                Action::Keep
            } else {
                Action::Unwrap
            }
        }
        NodeKind::Document | NodeKind::Other(_) => Action::Drop,
    }
}

/// A new tree holding only what `policy` allows of `source`.
fn clean(source: &Tree, policy: &Policy, place: &LinkPlace) -> Tree {
    let mut out = Tree::new();
    let mut stack: Vec<(NodeId, NodeId)> = Vec::new();
    let push_children = |stack: &mut Vec<(NodeId, NodeId)>, from: NodeId, into: NodeId| {
        let start = stack.len();
        stack.extend(source.children(from).map(|child| (child, into)));
        stack[start..].reverse();
    };
    push_children(&mut stack, source.root(), out.root());
    while let Some((id, parent)) = stack.pop() {
        match action(source, id, policy) {
            Action::Drop => {}
            Action::Unwrap => push_children(&mut stack, id, parent),
            Action::Keep => {
                let node = source.node(id);
                match &node.kind {
                    NodeKind::Text(text) => out.append_text(parent, text),
                    NodeKind::Element { attrs } => {
                        let attrs = policy.clean_attributes(place, &node.name.local, attrs);
                        let element = out.create_element(node.name.clone(), attrs);
                        out.append(parent, element);
                        push_children(&mut stack, id, element);
                    }
                    NodeKind::Document | NodeKind::Other(_) => {}
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basic() -> Sanitiser {
        Sanitiser::new(Policy::basic(), Limits::default()).expect("valid")
    }

    fn rich() -> Sanitiser {
        Sanitiser::new(Policy::rich(), Limits::default()).expect("valid")
    }

    #[test]
    fn keeps_allowed_markup_and_unwraps_the_rest() {
        let s = basic();
        assert_eq!(
            s.sanitise("<p>Hi <em>there</em> <font>you</font></p>")
                .expect("ok")
                .as_str(),
            "<p>Hi <em>there</em> you</p>"
        );
        assert_eq!(
            s.sanitise("<a href=\"https://x.test\" onclick=\"x()\">x</a>")
                .expect("ok")
                .as_str(),
            "<a href=\"https://x.test\" rel=\"noopener noreferrer nofollow\">x</a>"
        );
    }

    #[test]
    fn drops_dangerous_elements_with_their_content() {
        let s = rich();
        for html in [
            "<script>alert(1)</script>",
            "<style>*{}</style>",
            "<svg><a href=\"javascript:x\">x</a></svg>",
            "<math><mi>x</mi></math>",
            "<math><annotation-xml encoding=text/html><p>x</p></annotation-xml></math>",
            "<template><img src=x></template>",
            "<iframe src=\"https://x.test\"></iframe>",
            "<!-- comment -->",
            "<noscript><p>x</p></noscript>",
        ] {
            assert_eq!(s.sanitise(html).expect("ok").as_str(), "", "{html}");
        }
    }

    #[test]
    fn output_is_a_fixed_point() {
        let s = rich();
        for html in [
            "<p>a<p>b",
            "<table>x<tr><td>y</td></tr></table>",
            "<b>1<p>2</b>3</p>",
            "<pre>\n\nx</pre>",
            "<ul><li>a<li>b</ul>",
            "<p><div>x</div></p>",
            "<a href=x><a href=y>z</a></a>",
        ] {
            let once = s.sanitise(html).expect("ok");
            let twice = s.sanitise(once.as_str()).expect("ok");
            assert_eq!(once, twice, "{html}");
        }
    }

    #[test]
    fn preformatted_text_with_leading_blank_lines_settles() {
        // Eighth review: html5ever's own serializer does not write the newline the parser
        // drops after `<pre>`, so this crate's serializer adds exactly one and the fixed
        // point settles; were both to add one, these would grow every round and end
        // `Unstable`.
        for policy in [Policy::basic(), Policy::rich()] {
            let s = Sanitiser::new(policy, Limits::default()).expect("valid");
            for html in [
                "<pre>\nx</pre>",
                "<pre>\n\nx</pre>",
                "<pre>\n\n\n\nx</pre>",
                "<pre>\n\n</pre>",
                "<pre><code>\n\nx</code></pre>",
            ] {
                let once = s.sanitise(html).expect("settles");
                assert_eq!(s.sanitise(once.as_str()).expect("settles"), once, "{html}");
            }
            assert_eq!(
                s.sanitise("<pre>\n\nx</pre>").expect("settles").as_str(),
                "<pre>\n\nx</pre>"
            );
        }
    }

    #[test]
    fn markup_that_does_not_settle_in_time_is_refused() {
        // The parser closes the first paragraph, so this needs a second round.
        let s = rich();
        assert_eq!(s.settle("<p>a<p>b", 1).err(), Some(TextError::Unstable));
        assert_eq!(
            s.settle("<p>a<p>b", 2).expect("settles").as_str(),
            "<p>a</p><p>b</p>"
        );
        assert_eq!(
            s.settle("<p>a</p>", 1).expect("settles").as_str(),
            "<p>a</p>"
        );
    }

    #[test]
    fn output_must_parse_back_to_itself_not_only_clean_back_to_itself() {
        // A policy that allows table rows but not the `tbody` the parser inserts around
        // them (validation refuses it; built here directly). Cleaning the parse of
        // `<table><tr>…` drops the inserted `tbody` and so reproduces the markup, but the
        // markup itself still parses to a tree with an element outside the policy: the
        // second condition of the fixed point refuses it.
        let mut policy = Policy::basic();
        for element in ["table", "tr", "td"] {
            policy.elements.insert(element.into(), Default::default());
        }
        assert!(policy.validate().is_err());
        let s = Sanitiser {
            place: LinkPlace::default(),
            policy,
            limits: Limits::default(),
        };
        assert_eq!(
            s.sanitise("<table><tr><td>x</td></tr></table>").err(),
            Some(TextError::Unstable)
        );
    }

    #[test]
    fn enforces_size_limits() {
        let s = Sanitiser::new(
            Policy::basic(),
            Limits {
                max_input_bytes: 10,
                max_output_bytes: 20,
                ..Limits::default()
            },
        )
        .expect("valid");
        assert_eq!(
            s.sanitise("01234567890").err(),
            Some(TextError::InputTooLarge {
                size: 11,
                limit: 10
            })
        );
        // Escaping grows `&&&&&` past the output budget.
        assert_eq!(
            s.sanitise("&&&&&&&&").err(),
            Some(TextError::OutputTooLarge { limit: 20 })
        );
    }

    #[test]
    fn escape_and_safe_html_accessors() {
        let e = escape("<a href='x'>&\"");
        assert_eq!(e.as_str(), "&lt;a href=&#39;x&#39;&gt;&amp;&quot;");
        assert_eq!(format!("{e:?}"), format!("SafeHtml({:?})", e.as_str()));
        assert_eq!(e.len(), e.as_str().len());
        assert!(!e.is_empty());
        assert!(SafeHtml::default().is_empty());
        // An object, never a bare string (eighth review Y4).
        assert_eq!(
            serde_json::to_string(&escape("<")).expect("json"),
            "{\"safe_html\":\"&lt;\"}"
        );
        assert_eq!(e.clone().into_string(), e.as_str());
        assert_eq!(basic().policy(), &Policy::basic());
        assert_eq!(basic().limits(), &Limits::default());
        assert!(
            Sanitiser::new(
                Policy::basic(),
                Limits {
                    max_depth: 0,
                    ..Limits::default()
                }
            )
            .is_err()
        );
    }
}
