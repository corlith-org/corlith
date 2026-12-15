//! Generated input: markup assembled from fragments that matter to parsers and to
//! attackers, and arbitrary text. For every built-in format and policy the output is safe
//! (checked on an independent parse), well formed and stable, sanitising it again changes
//! nothing, and the limits hold.

mod common;

use common::{built_in, compiled, problems};
use corlith_text::{FilterRegistry, Limits, Policy, Sanitiser, TextError, TextFormat};
use proptest::prelude::*;

/// Fragments that change how HTML parses or what it can do.
const PIECES: &[&str] = &[
    "<",
    ">",
    "</",
    "/>",
    "=",
    "\"",
    "'",
    " ",
    "\n",
    "\t",
    "\u{0}",
    "\u{1}",
    "&",
    "&#",
    "&#x",
    ";",
    "&amp;",
    "&lt;",
    "&quot;",
    "&#106;",
    "&#x3A;",
    "&colon;",
    "&Tab;",
    "&NewLine;",
    "a",
    "p",
    "b",
    "i",
    "em",
    "div",
    "span",
    "table",
    "tr",
    "td",
    "th",
    "tbody",
    "caption",
    "col",
    "colgroup",
    "ul",
    "ol",
    "li",
    "pre",
    "code",
    "h1",
    "h2",
    "h6",
    "img",
    "figure",
    "select",
    "option",
    "template",
    "noscript",
    "script",
    "style",
    "textarea",
    "title",
    "xmp",
    "iframe",
    "svg",
    "math",
    "mtext",
    "mglyph",
    "foreignObject",
    "annotation-xml",
    "plaintext",
    "base",
    "meta",
    "form",
    "button",
    "input",
    "details",
    "!--",
    "--",
    "-->",
    "<!--",
    "<![CDATA[",
    "]]>",
    "<?",
    "?>",
    "<!DOCTYPE html>",
    " href=",
    " src=",
    " srcset=",
    " cite=",
    " id=",
    " name=",
    " class=",
    " style=",
    " rel=",
    " target=",
    " title=",
    " onerror=",
    " onclick=",
    " formaction=",
    " xlink:href=",
    " xmlns=",
    "javascript:",
    "JaVaScRiPt:",
    "java\tscript:",
    "vbscript:",
    "data:",
    "https://x.test/",
    "http://",
    "mailto:a@x.test",
    "tel:1",
    "#",
    "//",
    "\\",
    "1x",
    "2w",
    ",",
    "_blank",
    "alert(1)",
    "location",
    "__proto__",
    "text-",
    "[",
    "]",
    "(",
    ")",
    "*",
    "`",
    "|",
    "-",
    "!",
    "](",
    "]: ",
    "\n\n",
    "    ",
    "> ",
    "# ",
    "é",
    "\u{a0}",
    "\u{feff}",
];

fn markup() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(PIECES), 0..80).prop_map(|pieces| pieces.concat())
}

fn any_text() -> impl Strategy<Value = String> {
    prop_oneof![markup(), any::<String>(), "[ -~\\n\\t]{0,200}"]
}

fn policies() -> Vec<Policy> {
    vec![Policy::plain(), Policy::basic(), Policy::rich()]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Rendering in every built-in format gives safe, stable, idempotent output.
    #[test]
    fn rendered_output_is_safe_and_stable(input in any_text()) {
        for format in built_in() {
            common::render_checked(&format, &input);
        }
    }

    /// The bare sanitiser of every policy: output holds only allowed elements, attributes
    /// and schemes; sanitising it again returns it unchanged; it parses back to itself.
    #[test]
    fn sanitiser_output_is_allowed_and_idempotent(input in any_text()) {
        for policy in policies() {
            let sanitiser = Sanitiser::new(policy.clone(), Limits::default()).expect("valid");
            match sanitiser.sanitise(&input) {
                Ok(once) => {
                    let found = problems(once.as_str(), &policy);
                    prop_assert!(found.is_empty(), "{:?} -> {:?}: {:?}", input, once, found);
                    let twice = sanitiser.sanitise(once.as_str()).expect("sanitised again");
                    prop_assert_eq!(&once, &twice);
                    prop_assert_eq!(common::reserialize(once.as_str()), once.as_str());
                }
                Err(error) => prop_assert!(error.is_input_error(), "{error}"),
            }
        }
    }

    /// Plain text from rendered output and summaries never contain markup that survived
    /// unescaped, and summaries are safe output themselves.
    #[test]
    fn extraction_is_safe(input in markup(), keep in 0usize..120) {
        let format = compiled(TextFormat::rich().expect("built in"));
        if let Ok(html) = format.render(&input) {
            let summary = format.summary(&html, keep).expect("summary");
            common::assert_safe(summary.as_str(), &format, &input);
            let text = summary.plain_text().expect("text");
            // Plain text adds line breaks between blocks; the cut counts the text itself.
            let visible = text.chars().filter(|c| !c.is_whitespace()).count();
            prop_assert!(visible <= keep + 1 || summary == html, "{} visible of {}", visible, keep);
            prop_assert!(html.toc().expect("toc").iter().all(|entry| entry.id.as_deref().is_none_or(|id| id.starts_with("text-"))));
        }
    }

    /// Small limits are never exceeded and never cause a panic or an untyped failure.
    #[test]
    fn limits_hold(
        input in markup(),
        max_input in 1usize..400,
        extra in 0usize..800,
        depth in 1usize..8,
        elements in 1usize..30,
    ) {
        let limits = Limits {
            max_input_bytes: max_input,
            max_output_bytes: max_input + extra,
            max_depth: depth,
            max_elements: elements,
        };
        for mut format in TextFormat::built_in().expect("built in") {
            format.limits = limits;
            let format = format.compile(&FilterRegistry::new()).expect("valid");
            match format.render(&input) {
                Ok(html) => {
                    prop_assert!(input.len() <= limits.max_input_bytes);
                    prop_assert!(html.len() <= limits.max_output_bytes);
                    let parsed = common::parse(html.as_str());
                    let (count, deepest) = measure(&parsed.root);
                    prop_assert!(count <= limits.max_elements, "{} elements", count);
                    prop_assert!(deepest <= limits.max_depth, "depth {}", deepest);
                }
                Err(TextError::InputTooLarge { size, limit }) => {
                    prop_assert_eq!(limit, limits.max_input_bytes);
                    prop_assert_eq!(size, input.len());
                }
                Err(error) => prop_assert!(error.is_input_error(), "{error}"),
            }
        }
    }
}

/// Elements and the deepest nesting below `root`.
fn measure(root: &markup5ever_rcdom::Handle) -> (usize, usize) {
    let mut count = 0;
    let mut deepest = 0;
    let mut stack: Vec<(markup5ever_rcdom::Handle, usize)> = root
        .children
        .borrow()
        .iter()
        .map(|c| (c.clone(), 1))
        .collect();
    while let Some((node, depth)) = stack.pop() {
        if let markup5ever_rcdom::NodeData::Element { .. } = node.data {
            count += 1;
            deepest = deepest.max(depth);
            stack.extend(
                node.children
                    .borrow()
                    .iter()
                    .map(|c| (c.clone(), depth + 1)),
            );
        }
    }
    (count, deepest)
}
