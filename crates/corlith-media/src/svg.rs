//! A strict check for SVG uploads: real XML parsing, then an allow-list of elements and
//! attributes resolved by namespace.
//!
//! SVG is XML that browsers render as a document, with scripts, event handlers, external
//! references, embedded HTML and entity tricks. A deny-list over the raw text misses what
//! a parser resolves (a namespace prefix such as `<h:script>`, a CSS escape spelling
//! `url(`), so this parses the document with a namespace-aware XML reader and accepts it
//! only if **every** element and attribute is on the allow-list below, after namespaces
//! are resolved and values unescaped. Nothing is rewritten: a document is accepted
//! exactly as uploaded or refused.
//!
//! Refused outright: a document type declaration (so no entities beyond the five XML
//! built-ins), processing instructions (style sheets), CDATA sections, elements or
//! attributes in any namespace other than SVG (and `xlink:href`, `xml:space`,
//! `xml:lang`), `script`, `style`, `foreignObject`, `a`, `image`, animation elements,
//! event attributes, `href`/`xlink:href` to anything but a same-document fragment, and any
//! value with a CSS `url(` other than `url(#id)`, `@import`, `expression(`, a backslash
//! escape or a `javascript:`-style scheme.
//!
//! Accepted SVG is still never served inline (see [`sniff::SUPPORTED`](crate::sniff::SUPPORTED)):
//! it is a download, with `nosniff` and a sandboxing CSP. Both layers stay because a
//! deployment may serve the storage directly (a public bucket), where only this check
//! applies.

use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{Namespace, ResolveResult};
use quick_xml::{NsReader, XmlVersion};

/// Largest SVG accepted, in bytes (the check reads the whole document).
pub const MAX_SVG_BYTES: usize = 1024 * 1024;
/// Deepest element nesting accepted.
pub const MAX_DEPTH: usize = 64;
/// Most elements in one document.
pub const MAX_ELEMENTS: usize = 20_000;

const SVG_NS: &[u8] = b"http://www.w3.org/2000/svg";
const XLINK_NS: &[u8] = b"http://www.w3.org/1999/xlink";
const XML_NS: &[u8] = b"http://www.w3.org/XML/1998/namespace";

/// Elements of the SVG namespace that draw, group or define paint: nothing that runs,
/// links, loads, animates or embeds.
const ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "title",
    "desc",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "textPath",
    "linearGradient",
    "radialGradient",
    "stop",
    "pattern",
    "clipPath",
    "mask",
    "marker",
];

/// Attributes without a namespace: geometry, presentation and identification.
const ATTRIBUTES: &[&str] = &[
    "id",
    "class",
    "style",
    "version",
    "baseProfile",
    "width",
    "height",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "fx",
    "fy",
    "fr",
    "d",
    "points",
    "pathLength",
    "viewBox",
    "preserveAspectRatio",
    "transform",
    "gradientUnits",
    "gradientTransform",
    "spreadMethod",
    "offset",
    "patternUnits",
    "patternContentUnits",
    "patternTransform",
    "clipPathUnits",
    "maskUnits",
    "maskContentUnits",
    "markerUnits",
    "markerWidth",
    "markerHeight",
    "refX",
    "refY",
    "orient",
    "dx",
    "dy",
    "rotate",
    "textLength",
    "lengthAdjust",
    "startOffset",
    "method",
    "spacing",
    "side",
    "href",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "opacity",
    "stop-color",
    "stop-opacity",
    "clip-path",
    "clip-rule",
    "mask",
    "marker-start",
    "marker-mid",
    "marker-end",
    "color",
    "display",
    "visibility",
    "overflow",
    "vector-effect",
    "shape-rendering",
    "text-rendering",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "font-variant",
    "font-stretch",
    "letter-spacing",
    "word-spacing",
    "text-anchor",
    "text-decoration",
    "dominant-baseline",
    "alignment-baseline",
    "baseline-shift",
    "writing-mode",
    "direction",
    "paint-order",
    "mix-blend-mode",
    "isolation",
];

/// Why an SVG document was refused; `None` when it is acceptable.
pub fn problem(document: &[u8]) -> Option<&'static str> {
    if document.len() > MAX_SVG_BYTES {
        return Some("is too large for an SVG image");
    }
    let Ok(text) = std::str::from_utf8(document) else {
        return Some("is not valid UTF-8");
    };
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return Some("contains control characters");
    }
    check(text).err()
}

/// The refusal of an upload for the `problem` [`problem`] found, as a sentence for the person
/// who uploaded it, in their language.
pub fn refusal(problem: &str) -> corlith_core::Message {
    use corlith_core::msg;
    match problem {
        "contains a CDATA section" => msg!("media-svg-cdata"),
        "contains a CSS escape" => msg!("media-svg-css-escape"),
        "contains a processing instruction" => msg!("media-svg-processing-instruction"),
        "contains a script or data URL" => msg!("media-svg-script-url"),
        "contains an element that is not allowed in an SVG image" => msg!("media-svg-element"),
        "contains an event handler" => msg!("media-svg-event-handler"),
        "contains an invalid character reference" => msg!("media-svg-character-reference"),
        "declares a document type" => msg!("media-svg-document-type"),
        "declares a namespace that is not allowed in an SVG image" => msg!("media-svg-namespace"),
        "declares an encoding other than UTF-8" => msg!("media-svg-encoding"),
        "has an attribute that is not allowed in an SVG image" => msg!("media-svg-attribute"),
        "has more than one root element" => msg!("media-svg-root-elements"),
        "has text outside the root element" => msg!("media-svg-text-outside-root"),
        "has too many elements" => msg!("media-svg-too-many-elements"),
        "imports a style sheet" => msg!("media-svg-style-import"),
        "is not XML 1.0" => msg!("media-svg-xml-version"),
        "is not an SVG document" => msg!("media-svg-not-svg"),
        "is not well-formed XML" => msg!("media-svg-not-well-formed"),
        "nests elements too deeply" => msg!("media-svg-too-deep"),
        "references an external resource" => msg!("media-svg-external-resource"),
        "uses an entity other than the XML built-ins" => msg!("media-svg-entity"),
        "contains control characters" => msg!("media-svg-control-characters"),
        "is not valid UTF-8" => msg!("media-svg-not-utf8"),
        "is too large for an SVG image" => msg!("media-svg-too-large"),
        other => msg!("media-svg-other", problem = other),
    }
}

type Check = std::result::Result<(), &'static str>;

fn check(text: &str) -> Check {
    let mut reader = NsReader::from_str(text);
    let config = reader.config_mut();
    config.check_end_names = true;
    config.check_comments = true;
    config.allow_unmatched_ends = false;
    let mut depth = 0_usize;
    let mut elements = 0_usize;
    let mut root_seen = false;
    loop {
        let event = reader
            .read_resolved_event()
            .map_err(|_| "is not well-formed XML");
        let (namespace, event) = event?;
        match event {
            Event::Start(ref start) | Event::Empty(ref start) => {
                if root_seen && depth == 0 {
                    return Err("has more than one root element");
                }
                elements += 1;
                if elements > MAX_ELEMENTS {
                    return Err("has too many elements");
                }
                let svg = matches!(namespace, ResolveResult::Bound(Namespace(ns)) if ns == SVG_NS);
                let local = start.local_name();
                let name = std::str::from_utf8(local.as_ref()).map_err(|_| "is not valid UTF-8")?;
                if !svg || !ELEMENTS.contains(&name) {
                    return Err("contains an element that is not allowed in an SVG image");
                }
                if depth == 0 && name != "svg" {
                    return Err("is not an SVG document");
                }
                attributes(&reader, start)?;
                root_seen = true;
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        return Err("nests elements too deeply");
                    }
                }
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Text(text) => {
                let raw = text.decode().map_err(|_| "is not valid UTF-8")?;
                if depth == 0 && !raw.trim().is_empty() {
                    return Err("has text outside the root element");
                }
            }
            Event::GeneralRef(reference) => {
                if depth == 0 {
                    return Err("has text outside the root element");
                }
                match reference.resolve_char_ref() {
                    Ok(Some(c)) if !c.is_control() || matches!(c, '\t' | '\n' | '\r') => {}
                    Ok(Some(_)) | Err(_) => return Err("contains an invalid character reference"),
                    Ok(None) => {
                        let name = reference.decode().map_err(|_| "is not valid UTF-8")?;
                        if !matches!(name.as_ref(), "amp" | "lt" | "gt" | "quot" | "apos") {
                            return Err("uses an entity other than the XML built-ins");
                        }
                    }
                }
            }
            Event::Comment(_) => {}
            Event::Decl(declaration) => {
                // The bytes are UTF-8 (checked above); a declaration claiming another
                // encoding would make a browser read them differently.
                if declaration
                    .version()
                    .map_err(|_| "is not well-formed XML")?
                    .as_ref()
                    != b"1.0"
                {
                    return Err("is not XML 1.0");
                }
                if let Some(encoding) = declaration.encoding() {
                    let encoding = encoding.map_err(|_| "is not well-formed XML")?;
                    if !encoding.eq_ignore_ascii_case(b"utf-8") {
                        return Err("declares an encoding other than UTF-8");
                    }
                }
            }
            Event::DocType(_) => return Err("declares a document type"),
            Event::PI(_) => return Err("contains a processing instruction"),
            Event::CData(_) => return Err("contains a CDATA section"),
            Event::Eof => break,
        }
    }
    if !root_seen {
        return Err("is not an SVG document");
    }
    if depth != 0 {
        return Err("is not well-formed XML");
    }
    Ok(())
}

/// Every attribute of `start` must be a namespace declaration of an allowed namespace or
/// on the allow-list, with a safe value.
fn attributes(reader: &NsReader<&[u8]>, start: &BytesStart<'_>) -> Check {
    for attribute in start.attributes().with_checks(true) {
        let attribute = attribute.map_err(|_| "is not well-formed XML")?;
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|_| "uses an entity other than the XML built-ins")?;
        if attribute.key.as_namespace_binding().is_some() {
            // `xmlns` / `xmlns:p`: only the SVG and XLink namespaces may be declared.
            if value.as_bytes() != SVG_NS && value.as_bytes() != XLINK_NS {
                return Err("declares a namespace that is not allowed in an SVG image");
            }
            continue;
        }
        let (namespace, local) = reader.resolver().resolve_attribute(attribute.key);
        let local = std::str::from_utf8(local.as_ref()).map_err(|_| "is not valid UTF-8")?;
        let allowed = match namespace {
            ResolveResult::Unbound => ATTRIBUTES.contains(&local),
            ResolveResult::Bound(Namespace(ns)) if ns == XLINK_NS => local == "href",
            ResolveResult::Bound(Namespace(ns)) if ns == XML_NS => {
                matches!(local, "space" | "lang")
            }
            _ => false,
        };
        if !allowed && local.len() > 2 && local[..2].eq_ignore_ascii_case("on") {
            return Err("contains an event handler");
        }
        if !allowed {
            return Err("has an attribute that is not allowed in an SVG image");
        }
        if local == "href" {
            if !value.trim_start().starts_with('#') || value.contains(['(', ':', '\\']) {
                return Err("references an external resource");
            }
        } else {
            safe_value(&value)?;
        }
    }
    Ok(())
}

/// An attribute value (including `style`) that loads nothing and runs nothing.
fn safe_value(value: &str) -> Check {
    let lower = value.to_ascii_lowercase();
    if lower.contains('\\') {
        return Err("contains a CSS escape");
    }
    if lower.contains("@import") || lower.contains("expression(") {
        return Err("imports a style sheet");
    }
    for scheme in ["javascript:", "vbscript:", "data:"] {
        if lower
            .split_whitespace()
            .collect::<String>()
            .contains(scheme)
        {
            return Err("contains a script or data URL");
        }
    }
    let mut rest = lower.as_str();
    while let Some(at) = rest.find("url") {
        let after = rest[at + 3..].trim_start_matches([' ', '\t', '\n', '\r']);
        if let Some(inside) = after.strip_prefix('(') {
            let target = inside.trim_start_matches([' ', '\t', '\n', '\r', '"', '\'']);
            if !target.starts_with('#') {
                return Err("references an external resource");
            }
        }
        rest = &rest[at + 3..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = r##"<?xml version="1.0"?>
<!-- a comment -->
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 10" xml:space="preserve">
  <title>A drawing</title>
  <defs><linearGradient id="g"><stop offset="0" stop-color="#fff"/></linearGradient></defs>
  <rect width="10" height="10" fill="url(#g)" style="fill: url( '#g' ); stroke: black"/>
  <use xlink:href="#g"/>
  <use href="#g"/>
  <text>Tom &amp; Jerry, one &lt; two &#233;</text>
  <circle cx="5" cy="5" r="2" fill="none" stroke="black"/>
</svg>"##;

    #[test]
    fn static_drawings_pass() {
        assert_eq!(problem(OK.as_bytes()), None);
        assert_eq!(
            problem(br#"<svg xmlns="http://www.w3.org/2000/svg"><text font-family="mono">cotton=soft</text></svg>"#),
            None
        );
        assert_eq!(
            problem(br#"<s:svg xmlns:s="http://www.w3.org/2000/svg"><s:g/></s:svg>"#),
            None
        );
    }

    #[test]
    fn hostile_documents_are_refused() {
        let hostile: &[&str] = &[
            // Not SVG, or not namespaced as SVG.
            "<svg><rect/></svg>",
            "<html xmlns=\"http://www.w3.org/2000/svg\"/>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/><svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            "<g xmlns=\"http://www.w3.org/2000/svg\"/>",
            "",
            "just text",
            "<svg xmlns=\"http://www.w3.org/2000/svg\">",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><g></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"></g></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>trailing",
            // Scripts, handlers, embedding.
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"/>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect ONCLICK='x'/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><foreignObject/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><a href=\"#x\"><text>x</text></a></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><image href=\"#x\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><style>rect{}</style></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><animate attributeName=\"x\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><set attributeName=\"href\" to=\"x\"/></svg>",
            // Foreign namespaces, declared or not.
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:h=\"http://www.w3.org/1999/xhtml\"/>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><h:p/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"><use xlink:show=\"new\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect xml:base=\"https://evil.example/\"/></svg>",
            // References and URLs.
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><use href=\"https://evil.example/#x\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><use href=\" other.svg#x\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><use href=\"#x(\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect fill=\"url(https://evil.example/#x)\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect style=\"fill:URL ( 'x.svg' )\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect style=\"fill: u\\72l(x)\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect style=\"@import 'x.css'\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect style=\"width: expression(alert(1))\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect class=\"java script:x\" fill=\"java&#9;script:x\"/></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect fill=\"data:image/png,x\"/></svg>",
            // Document types, entities, instructions, CDATA.
            "<!DOCTYPE svg [<!ENTITY lol \"lol\">]><svg xmlns=\"http://www.w3.org/2000/svg\">&lol;</svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><text>&lol;</text></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><text>&#0;</text></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><text>&#xZZ;</text></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect id=\"&lol;\"/></svg>",
            "&amp;<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            "<?xml version=\"1.1\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            "<?xml-stylesheet href=\"https://evil.example/x.css\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><![CDATA[<script>]]></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" id=\"a\" id=\"b\"/>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\">\u{0}</svg>",
        ];
        for document in hostile {
            assert!(problem(document.as_bytes()).is_some(), "{document}");
        }
        assert!(problem(&[0xFF, 0xFE]).is_some());
        assert!(problem(&vec![b' '; MAX_SVG_BYTES + 1]).is_some());
        let deep = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\">{}{}</svg>",
            "<g>".repeat(MAX_DEPTH + 1),
            "</g>".repeat(MAX_DEPTH + 1)
        );
        assert_eq!(problem(deep.as_bytes()), Some("nests elements too deeply"));
        assert_eq!(
            refusal("nests elements too deeply").id,
            "media-svg-too-deep"
        );
        assert_eq!(refusal("something new").id, "media-svg-other");
        let many = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\">{}</svg>",
            "<g/>".repeat(MAX_ELEMENTS)
        );
        assert_eq!(problem(many.as_bytes()), Some("has too many elements"));
    }
}
