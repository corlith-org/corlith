//! An oracle for sanitised output that shares no code with the crate's sanitiser: it parses
//! with a different tree (`markup5ever_rcdom`) and checks the tree a browser would build
//! against hard rules (no script-capable element, attribute or URL) and the policy.

#![allow(dead_code)]

use std::rc::Rc;

use corlith_text::{CompiledFormat, FilterRegistry, Policy, TextError, TextFormat};
use html5ever::serialize::{SerializeOpts, serialize};
use html5ever::tendril::TendrilSink;
use html5ever::{LocalName, QualName, ns};
use markup5ever_rcdom::{Handle, NodeData, RcDom, SerializableHandle};

/// Elements that must never appear, whatever the policy says.
pub const NEVER: &[&str] = &[
    "script",
    "style",
    "iframe",
    "frame",
    "frameset",
    "object",
    "embed",
    "applet",
    "form",
    "input",
    "button",
    "textarea",
    "select",
    "option",
    "template",
    "noscript",
    "base",
    "meta",
    "link",
    "svg",
    "math",
    "title",
    "xmp",
    "noembed",
    "noframes",
    "plaintext",
    "isindex",
    "video",
    "audio",
    "source",
    "marquee",
    "body",
    "html",
    "head",
];

/// Attributes that must never appear.
pub const NEVER_ATTRS: &[&str] = &[
    "style",
    "name",
    "formaction",
    "action",
    "srcdoc",
    "xmlns",
    "background",
    "poster",
    "data",
    "codebase",
    "dynsrc",
    "lowsrc",
    "form",
    "is",
    "autofocus",
    "contenteditable",
    "http-equiv",
    "content",
    "integrity",
    "ping",
];

pub fn compiled(format: TextFormat) -> CompiledFormat {
    format.compile(&FilterRegistry::new()).expect("compiles")
}

pub fn built_in() -> Vec<CompiledFormat> {
    TextFormat::built_in()
        .expect("built in")
        .into_iter()
        .map(compiled)
        .collect()
}

/// A parsed fragment. The document is kept alive with the root: dropping an `RcDom`
/// empties every node below it.
pub struct Parsed {
    _dom: RcDom,
    pub root: Handle,
}

/// Parses `html` as a browser parses markup assigned to a `div`'s inner HTML.
pub fn parse(html: &str) -> Parsed {
    let dom = html5ever::parse_fragment(
        RcDom::default(),
        Default::default(),
        QualName::new(None, ns!(html), LocalName::from("div")),
        Vec::new(),
        true,
    )
    .one(html);
    let root = dom
        .document
        .children
        .borrow()
        .first()
        .cloned()
        .expect("fragment root");
    Parsed { _dom: dom, root }
}

pub fn reserialize(html: &str) -> String {
    let parsed = parse(html);
    // The reference serializer lacks the rule that writes one extra newline after `<pre>`
    // (and `textarea`, `listing`) when the text starts with one, which the parser drops
    // again; without it a leading newline would be lost on every round. Apply it here.
    let mut stack = vec![Rc::clone(&parsed.root)];
    while let Some(node) = stack.pop() {
        if let NodeData::Element { name, .. } = &node.data
            && matches!(&*name.local, "pre" | "textarea" | "listing")
            && let Some(first) = node.children.borrow().first()
            && let NodeData::Text { contents } = &first.data
            && contents.borrow().starts_with('\n')
        {
            let mut text = contents.borrow_mut();
            let mut with = html5ever::tendril::StrTendril::from_slice("\n");
            with.push_tendril(&text);
            *text = with;
        }
        stack.extend(node.children.borrow().iter().cloned());
    }
    let mut out = Vec::new();
    serialize(
        &mut out,
        &SerializableHandle::from(Rc::clone(&parsed.root)),
        SerializeOpts::default(),
    )
    .expect("serialized");
    String::from_utf8(out).expect("utf-8")
}

/// A browser's view of a URL attribute value: leading and trailing C0 controls and spaces
/// removed, tabs and newlines removed, lower case.
fn browser_url(value: &str) -> String {
    value
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect::<String>()
        .to_ascii_lowercase()
}

/// The scheme of a URL as a browser would see it, if it has one.
fn scheme(url: &str) -> Option<String> {
    let url = browser_url(url);
    let at = url.find([':', '/', '?', '#', '\\'])?;
    url[at..].starts_with(':').then(|| url[..at].to_owned())
}

fn check_url(url: &str, policy: &Policy, problems: &mut Vec<String>) {
    let seen = browser_url(url);
    for bad in ["javascript:", "vbscript:", "data:", "livescript:", "mocha:"] {
        if seen.contains(bad) && scheme(url).is_some_and(|s| format!("{s}:") == bad) {
            problems.push(format!("script URL {url:?}"));
        }
    }
    if let Some(scheme) = scheme(url)
        && !policy.url_schemes.contains(&scheme)
    {
        problems.push(format!("scheme {scheme:?} in {url:?}"));
    }
    if url
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        problems.push(format!("control character in URL {url:?}"));
    }
}

/// An image URL must stay on the site (relative, never `//host` or `\\host`) or be
/// `https://` to a host the policy lists (eighth review Y13), as a browser reads it.
fn check_image_url(url: &str, policy: &Policy, problems: &mut Vec<String>) {
    let seen = browser_url(url).replace('\\', "/");
    if seen.starts_with("//") {
        problems.push(format!("network-path image URL {url:?}"));
        return;
    }
    if scheme(url).is_none() {
        return;
    }
    let host = seen
        .strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .unwrap_or_default();
    if host.contains('@') || !policy.images.hosts.contains(host) {
        problems.push(format!("image from another host {url:?}"));
    }
}

/// Everything wrong with `html` as sanitised output of `policy`; empty when it is safe.
pub fn problems(html: &str, policy: &Policy) -> Vec<String> {
    let mut problems = Vec::new();
    let parsed = parse(html);
    let mut stack: Vec<Handle> = parsed.root.children.borrow().clone();
    while let Some(node) = stack.pop() {
        match &node.data {
            NodeData::Text { .. } => {}
            NodeData::Element {
                name,
                attrs,
                template_contents,
                ..
            } => {
                let local = &*name.local;
                if name.ns != ns!(html) {
                    problems.push(format!("foreign element {local}"));
                }
                if NEVER.contains(&local) {
                    problems.push(format!("forbidden element {local}"));
                }
                if !policy.elements.contains_key(local) {
                    problems.push(format!("element {local} outside the policy"));
                }
                if template_contents.borrow().is_some() {
                    problems.push("template contents".into());
                }
                let attrs = attrs.borrow();
                for attr in attrs.iter() {
                    let attr_name = &*attr.name.local;
                    let value = &*attr.value;
                    if !attr.name.ns.is_empty()
                        || attr.name.prefix.is_some()
                        || attr_name.contains(':')
                    {
                        problems.push(format!("namespaced attribute {attr_name}"));
                    }
                    if attr_name.starts_with("on") {
                        problems.push(format!("event handler {attr_name} on {local}"));
                    }
                    if NEVER_ATTRS.contains(&attr_name) {
                        problems.push(format!("forbidden attribute {attr_name} on {local}"));
                    }
                    let allowed = policy
                        .elements
                        .get(local)
                        .is_some_and(|a| a.contains(attr_name))
                        || policy.global_attributes.contains(attr_name)
                        || matches!(attr_name, "class" | "id")
                        || (local == "a" && matches!(attr_name, "rel" | "target"))
                        || (local == "img" && matches!(attr_name, "loading" | "referrerpolicy"));
                    if !allowed {
                        problems.push(format!(
                            "attribute {attr_name} outside the policy on {local}"
                        ));
                    }
                    match attr_name {
                        "src" if local == "img" => {
                            check_url(value, policy, &mut problems);
                            check_image_url(value, policy, &mut problems);
                        }
                        "href" | "src" | "cite" => check_url(value, policy, &mut problems),
                        "srcset" => {
                            for candidate in value.split(',') {
                                let url = candidate.split_whitespace().next().unwrap_or_default();
                                check_url(url, policy, &mut problems);
                                if local == "img" {
                                    check_image_url(url, policy, &mut problems);
                                }
                            }
                        }
                        "width" | "height" if local == "img" => {
                            if value
                                .parse::<u32>()
                                .map_or(true, |size| size > policy.images.max_dimension)
                            {
                                problems.push(format!("image {attr_name} {value:?}"));
                            }
                        }
                        "id" => {
                            let ok = policy.heading_ids
                                && matches!(local, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
                                && value.starts_with(&policy.id_prefix)
                                && value.len() > policy.id_prefix.len()
                                && value.bytes().all(|b| {
                                    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'
                                });
                            if !ok {
                                problems.push(format!("id {value:?} on {local}"));
                            }
                        }
                        "class" => {
                            let allowed = policy.classes.get(local);
                            for class in value.split_ascii_whitespace() {
                                if !allowed.is_some_and(|a| a.contains(class)) {
                                    problems.push(format!("class {class:?} on {local}"));
                                }
                            }
                        }
                        "target" if value != "_blank" || !policy.links.allow_target_blank => {
                            problems.push(format!("target {value:?}"));
                        }
                        _ => {}
                    }
                }
                if local == "img" {
                    let value = |name: &str| {
                        attrs
                            .iter()
                            .find(|a| &*a.name.local == name)
                            .map(|a| a.value.to_string())
                    };
                    if value("loading").as_deref() != Some("lazy")
                        || value("referrerpolicy").as_deref() != Some("no-referrer")
                    {
                        problems.push("image without loading=lazy and no-referrer".into());
                    }
                }
                if local == "a" {
                    let rel = attrs
                        .iter()
                        .find(|a| &*a.name.local == "rel")
                        .map(|a| a.value.to_string());
                    // A link that stays on the site (an address with no scheme that names no
                    // host) is never `nofollow`; anything else carries the policy's.
                    let stays = attrs.iter().any(|a| {
                        let url = &*a.value;
                        &*a.name.local == "href"
                            && !url
                                .split(['/', '?', '#'])
                                .next()
                                .unwrap_or_default()
                                .contains(':')
                            && !["//", "/\\", "\\/", "\\\\"]
                                .iter()
                                .any(|start| url.starts_with(start))
                    });
                    let expected = if stays {
                        "noopener noreferrer"
                    } else {
                        policy.links.rel()
                    };
                    if rel.as_deref() != Some(expected) {
                        problems.push(format!("link rel {rel:?}"));
                    }
                }
                stack.extend(node.children.borrow().iter().cloned());
            }
            NodeData::Comment { .. } => problems.push("comment".into()),
            NodeData::ProcessingInstruction { .. } => {
                problems.push("processing instruction".into())
            }
            NodeData::Doctype { .. } => problems.push("doctype".into()),
            NodeData::Document => problems.push("document".into()),
        }
    }
    if reserialize(html) != html {
        problems.push(format!(
            "not stable under parse and serialize: {:?}",
            reserialize(html)
        ));
    }
    problems
}

/// Asserts `html` is safe output of `format`, and that the format leaves it unchanged.
pub fn assert_safe(html: &str, format: &CompiledFormat, context: &str) {
    let found = problems(html, &format.format().policy);
    assert!(
        found.is_empty(),
        "{context}: format {} produced {html:?}: {found:?}",
        format.format().name
    );
    let restored = format.restore(html).expect("restores");
    assert_eq!(restored.as_str(), html, "{context}: not idempotent");
}

/// Renders `input` with `format` and checks the output (an input error is acceptable).
pub fn render_checked(format: &CompiledFormat, input: &str) -> Option<String> {
    match format.render(input) {
        Ok(html) => {
            assert_safe(html.as_str(), format, input);
            Some(html.into_string())
        }
        Err(error) => {
            assert!(
                error.is_input_error(),
                "{input:?} with {}: unexpected error {error}",
                format.format().name
            );
            assert!(matches!(
                error,
                TextError::InputTooLarge { .. }
                    | TextError::OutputTooLarge { .. }
                    | TextError::TooDeep { .. }
                    | TextError::TooManyElements { .. }
                    | TextError::Unstable
            ));
            None
        }
    }
}
