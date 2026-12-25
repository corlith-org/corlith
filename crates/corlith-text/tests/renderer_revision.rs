//! What the built-in formats, and two such as a site makes, produce, tied to [`RENDERER_REVISION`].
//! Rendered text is cached under a key that holds the revision, so output that changes under the
//! same revision is served on as it was (fifty-fourth review, AU5), and the items that hold it are not
//! read again for the files they name (fifty-ninth review, AZ6).
//!
//! **What this notices and what it does not.** Two sets of texts are rendered. [`generated`] is made
//! from the policy's own tables: every element with every attribute it may carry and values on both
//! sides of each rule, every scheme, every element that goes with its content. An element, attribute
//! or scheme that is added is in it at once (an attribute only with values: [`values_of`] fails
//! without them), so a change of one of those rules is noticed, as far as the values reach. The
//! rest is a **sample**: [`TEXTS`] and [`SPELLINGS`], for what no table lists: how bare addresses end,
//! what Markdown reads (its options that are off as well), how the parser repairs markup, how
//! attributes work together, and filters of plugins, which are not rendered at all. A change there
//! may pass unnoticed: whoever makes one adds a text that shows it.

mod common;

use std::fmt::Write as _;

use common::{built_in, compiled};
use corlith_text::policy::{
    DROPPED_WITH_CONTENT, ELEMENT_UNIVERSE, GLOBAL_ATTRIBUTE_UNIVERSE, HEADINGS, SCHEME_UNIVERSE,
};
use corlith_text::{CompiledFormat, FilterConfig, RENDERER_REVISION, RawHtml, TextFormat};
use sha2::{Digest, Sha256};

/// Each revision and the digest of what it makes of [`TEXTS`]. When the output changes, raise the
/// revision and **add** a line: never change the digest of a revision that is there. (A change of
/// the texts or [`formats`] alone changes the digest of the last line, and no revision.)
const OUTPUTS: &[(&str, &str)] = &[
    (
        "corlith-text/4",
        "14e7896bc6ab8a1b14afd00bf06b1f2d4d75b6c7b7a6136ca1168a435313c333",
    ),
    (
        "corlith-text/5",
        "5b335c2db0a428cde1fdc7e812a9c74c2bcde3af0071dc2a610113c14a3c88b5",
    ),
    (
        "corlith-text/6",
        "b8ea830f77d62c86bc1ff49aece528899a73d7854e07dfcb0e606a0f16b9752e",
    ),
];

/// Texts that use each filter, and each decision of the parser and the sanitiser that has changed
/// or may change with a library.
const TEXTS: &[&str] = &[
    "Plain words, 1 < 2 & 3 > 2, \"quoted\" and 'single'.\nA second line.\n\nA second paragraph.",
    "See http://example.org/a?b=1&c=2, www.example.org and someone@example.org.",
    "# Title\n\n## Part *one*\n\n## Part one\n\nSome **bold**, `code` and ~~gone~~ words.",
    "1. one\n2. two\n   - inner\n\n> quoted\n\n```rust\nfn main() {}\n```\n\n---",
    "| a | b |\n|:--|--:|\n| 1 | 2 |\n\n[link][1] ![image](/a.png \"title\") <https://example.org>\n\n[1]: /x",
    "<h2>Intro</h2><p>One <em>two</em><br>three</p><h2>Intro</h2><hr><ul><li>a<li>b</ul>",
    "<p><a href=\"/x\" title=\"t\" target=\"_blank\" onclick=\"x()\">in</a> <a href=\"https://example.org\">out</a> <a href=\"java&#10;script:x()\">bad</a></p>",
    "<img src=\"/a.png\" srcset=\"/a.png 1x, /b.png 2x, javascript:x 3x\" alt=\"a\" width=\"10\" style=\"x\">",
    "<img src=\"/a.png\" srcset=\"/a.png 1x, /b.png 2x\" sizes=\"100vw\" alt=\"\">",
    "<table><caption>c</caption><tr><th scope=col>a<td colspan=2>b</table><pre>\n\n x\n</pre>",
    "<p>a<b>b<i>c</b>d</i>e<div>f</p>g</div><script>x()</script><style>p{}</style><!-- c -->",
    "<table>out<tr><td><font color=red>x</table><blockquote cite=\"/q\">y</blockquote>",
    "<svg><a href=\"/x\">s</a></svg>t<math><mi>u</mi></math>v<template>w</template><textarea>z</textarea>",
    // Revision 4: what this annotation holds is HTML.
    "<p>a</p><math><annotation-xml encoding=\"text/html\"><p>b</p></annotation-xml></math><p>c</p>",
    "<p>a</p><math><annotation-xml encoding=\"text/xml\"><p>b</p></annotation-xml></math><p>c</p>",
    // Fifty-seventh review AX4: characters outside ASCII, in text and in the ids of headings.
    "<h2>\u{c9}t\u{e9} \u{4e0b}</h2><p>a\u{a0}b&nbsp;c \u{1f600} \u{ad}\u{200b}&lt;&amp;&quot;</p>",
    "<a href=\"/x\" title=\"a\u{a0}b &lt; \u{e9}\">in</a>",
    "## \u{c9}t\u{e9} \u{4e0b}\n\na\u{a0}b&nbsp;c",
    "Write to mailto:someone@example.org or see https://example.org/\u{e9}.",
    "<img src=\"/a.png\" alt=\"\" width=\"2000\" height=\"2001\"><img src=\"/a.png\" alt=\"\" width=\"99999\" height=\"1\">",
    "<img src=\"https://images.example.org/a.png\" alt=\"a\"><img src=\"https://example.org/a.png\" alt=\"b\"><img src=\"//images.example.org/a.png\" alt=\"c\">",
    "One <b>bold</b> <img src=\"/a.png\"> word.\n\n<div onclick=\"x()\">\n<p>a block</p>\n</div>\n\n- <i>x\n  y</i>",
];

/// Fifty-ninth review AZ6: a sample of what no table lists.
const SPELLINGS: &[&str] = &[
    // The longest id a heading is given.
    "## aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa b\n\n## aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    // Where a bare address ends.
    "(see http://example.org/a) or http://example.org/a_(b), http://example.org/a_(b)).",
    "[http://example.org/a] http://example.org/a[1] http://example.org/a[1]]; http://example.org/a?!",
    "http://example.org/a\"b 'http://example.org/c' <http://example.org/d> http://example.org/e&gt;f",
    "HTTPS://EXAMPLE.ORG/A www.example.org/a). a.b@example.org) tel:+123 ftp://example.org/a",
    // Markdown that is off, and must stay so without a revision.
    "A note[^1].\n\n[^1]: The note.",
    "- [ ] open\n- [x] done\n\nTerm\n: What it is\n\n# Title {#own .class}",
    "\"Quoted\" -- and --- so... H~2~O, x^2^, $a+b$, $$c$$, [[page]] and ||hidden||",
    "> [!NOTE]\n> Read this.\n\n---\ntitle: x\n---\n\n+++\ntitle = 1\n+++",
    // Markdown that is on.
    "Title\n=====\n\nPart\n----\n\n    indented\n\n~~~\nfenced\n~~~\n\n* a\n* b\n\n3) c\n4) d\n\nline  \nbreak\\\nbreak",
    "\\*as it is\\* &copy; &#169; `` a`b `` ![a *b*](/a.png) [a](</x y> 'title') <someone@example.org>",
];

/// Values of attribute `name` on both sides of each rule about it.
fn values_of(name: &str) -> Vec<String> {
    let listed: &[&str] = match name {
        "href" | "src" | "cite" => &[
            "/a",
            "a b.html",
            "#part",
            "?q=1",
            " \n/a\t/b ",
            "",
            "//example.org/a",
            "\\\\example.org/a",
            "/\\example.org/a",
            "javascript:x()",
            "data:text/html,x",
            "https://images.example.org/a.png",
            "https://IMAGES.example.org/a.png",
            "https://a@images.example.org/a.png",
            "https://images.example.org:444/a.png",
            "http://images.example.org/a.png",
            "https://example.org/\u{e9}?a=1&b=\"2\"",
        ],
        "srcset" => &[
            "/a.png",
            "/a.png 1x, /b.png 2x",
            "/a.png 100w, /b.png 200w",
            "/a.png 1.5x",
            "/a.png -1x",
            "/a.png 1x 2x",
            "/a.png,/b.png",
            "/a.png 1x, javascript:x 2x",
            "https://images.example.org/a.png 1x, /b.png 2x",
            "https://example.org/a.png 1x",
        ],
        "alt" | "title" | "abbr" => &["", "a", " <b> & \"q\" 'r' ", "\u{e9}\u{a0}\n"],
        "width" | "height" | "colspan" | "rowspan" | "span" | "start" | "value" => &[
            "0", "1", "007", " 5 ", "2000", "2001", "10000", "999999", "1000000", "-3", "-0",
            "--3", "+3", "1.5", "50%", "x", "",
        ],
        "loading" => &["lazy", "eager", "LAZY", "auto", ""],
        "dir" => &["ltr", "rtl", "auto", " RTL ", "up", ""],
        "scope" => &["row", "col", "rowgroup", "colgroup", "ROW", "auto", ""],
        "type" => &["1", "a", "A", "i", "I", " i ", "disc", "2", ""],
        "reversed" | "open" => &["", "false", "x"],
        "lang" => &["en", "zh-Hant-TW", " de ", "en_US", "\u{e9}", ""],
        "datetime" => &[
            "2026-12-22",
            "2026-12-22T10:00:00.5+01:00",
            "P3DT4H",
            "2026/12/22",
            "10;00",
            "",
        ],
        other => panic!("give `{other}` values on both sides of its rule"),
    };
    let mut values: Vec<String> = listed.iter().map(|value| (*value).to_owned()).collect();
    match name {
        "href" | "src" | "cite" => {
            for scheme in SCHEME_UNIVERSE {
                values.push(format!("{scheme}:x"));
                values.push(format!("{}://example.org/a", scheme.to_ascii_uppercase()));
            }
        }
        // The longest kept, one below and one above; and what is well within.
        "lang" => values.extend([21, 34, 35, 36].map(|length| "a".repeat(length))),
        "datetime" => values.extend([63, 64, 65].map(|length| "1".repeat(length))),
        _ => {}
    }
    values
}

/// `tag` where the parser leaves an `element` in place.
fn placed(element: &str, tag: &str) -> String {
    match element {
        "caption" | "colgroup" | "thead" | "tbody" | "tfoot" => format!("<table>{tag}</table>"),
        "col" => format!("<table><colgroup>{tag}</colgroup></table>"),
        "tr" => format!("<table><tbody>{tag}</tbody></table>"),
        "td" | "th" => format!("<table><tbody><tr>{tag}</tr></tbody></table>"),
        _ => tag.to_owned(),
    }
}

/// Texts made from the policy's tables: the element, the attribute, and the texts with its values.
fn generated() -> Vec<(&'static str, &'static str, Vec<String>)> {
    let with = |element: &'static str, attribute: &str, values: Vec<String>| {
        // An image without a source is none.
        let source = if element == "img" && attribute != "src" {
            " src=\"/a.png\""
        } else {
            ""
        };
        values
            .into_iter()
            .map(|value| {
                let value = value.replace('&', "&amp;").replace('"', "&quot;");
                let tag = format!("<{element}{source} {attribute}=\"{value}\">x</{element}>");
                placed(element, &tag)
            })
            .collect::<Vec<String>>()
    };
    let owned = |values: &[&str]| values.iter().map(|value| (*value).to_owned()).collect();
    let mut all = Vec::new();
    for (element, attributes) in ELEMENT_UNIVERSE {
        for attribute in attributes.iter().chain(GLOBAL_ATTRIBUTE_UNIVERSE) {
            all.push((
                *element,
                *attribute,
                with(element, attribute, values_of(attribute)),
            ));
        }
        // What the policy decides apart from its table of attributes.
        all.push((
            *element,
            "class",
            with(
                element,
                "class",
                owned(&["kept", "other", "kept other kept", ""]),
            ),
        ));
        let ids: Vec<String> = ["Part One", "text-part", "\u{e9}", ""]
            .into_iter()
            .map(str::to_owned)
            .chain([79, 80, 81].map(|length| "a".repeat(length)))
            .collect();
        all.push((*element, "id", with(element, "id", ids)));
    }
    all.push((
        "a",
        "target",
        with(
            "a",
            "target",
            owned(&["_blank", " _BLANK ", "_top", "x", ""]),
        ),
    ));
    all.push(("a", "rel", with("a", "rel", owned(&["opener", "me", ""]))));
    for element in DROPPED_WITH_CONTENT {
        all.push((
            *element,
            "",
            vec![format!("<p>a</p><{element}>b</{element}><p>c</p>")],
        ));
    }
    all
}

/// Formats that keep all a policy can, with one image host, and that are as strict about links as
/// a policy can be.
fn widest() -> Vec<CompiledFormat> {
    let mut wide = TextFormat::rich().expect("built in");
    wide.name = corlith_core::Identifier::new("wide").expect("name");
    let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    wide.policy.elements = ELEMENT_UNIVERSE
        .iter()
        .map(|(element, attributes)| ((*element).to_owned(), owned(attributes)))
        .collect();
    wide.policy.global_attributes = owned(GLOBAL_ATTRIBUTE_UNIVERSE);
    wide.policy.url_schemes = owned(SCHEME_UNIVERSE);
    wide.policy.classes = ELEMENT_UNIVERSE
        .iter()
        .map(|(element, _)| ((*element).to_owned(), owned(&["kept"])))
        .collect();
    wide.policy.images.hosts = owned(&["images.example.org"]);
    // The filter that gives headings their ids would replace the ones written.
    wide.filters
        .retain(|filter| !matches!(filter, FilterConfig::HeadingIds));
    let mut strict = wide.clone();
    strict.name = corlith_core::Identifier::new("strict").expect("name");
    strict.policy.links.allow_relative = false;
    strict.policy.links.allow_target_blank = false;
    strict.policy.links.nofollow = false;
    strict.policy.heading_ids = false;
    vec![compiled(wide), compiled(strict)]
}

/// The built-in formats, Markdown that keeps the raw HTML the sanitiser allows, and one that shows
/// images of another host.
fn formats() -> Vec<CompiledFormat> {
    let mut formats = built_in();
    let mut raw = TextFormat::markdown().expect("built in");
    raw.name = corlith_core::Identifier::new("markdown_html").expect("name");
    raw.filters[0] = FilterConfig::Markdown {
        raw_html: RawHtml::Sanitise,
        tables: true,
        strikethrough: true,
    };
    formats.push(compiled(raw));
    let mut hosted = TextFormat::rich().expect("built in");
    hosted.name = corlith_core::Identifier::new("hosted").expect("name");
    hosted
        .policy
        .images
        .hosts
        .insert("images.example.org".to_owned());
    formats.push(compiled(hosted));
    formats
}

/// What every one of [`formats`] makes of every text of the sample, and every one of [`widest`] of
/// every one [`generated`]: its name, the text, the output.
fn outputs() -> Vec<(String, String, String)> {
    let mut all = Vec::new();
    let mut render = |format: &CompiledFormat, text: &str| {
        let html = format.render(text).expect("rendered");
        all.push((
            format.format().name.to_string(),
            text.to_owned(),
            html.as_str().to_owned(),
        ));
    };
    for format in formats() {
        for text in TEXTS.iter().chain(SPELLINGS) {
            render(&format, text);
        }
    }
    for format in widest() {
        for text in generated().iter().flat_map(|(.., texts)| texts) {
            render(&format, text);
        }
    }
    all
}

/// The digest of the strings themselves, each behind its length: nothing here depends on how the
/// standard library shows a string.
fn digest_of(outputs: &[(String, String, String)]) -> String {
    let mut digest = Sha256::new();
    for (format, text, html) in outputs {
        for part in [format, text, html] {
            digest.update(u64::try_from(part.len()).expect("short").to_be_bytes());
            digest.update(part.as_bytes());
        }
    }
    hex::encode(digest.finalize())
}

#[test]
fn a_change_of_output_has_a_revision_of_its_own() {
    let (revision, digest) = OUTPUTS.last().expect("a revision");
    assert_eq!(
        *revision, RENDERER_REVISION,
        "each revision has a line, and the last is the current one"
    );
    for (index, (revision, digest)) in OUTPUTS.iter().enumerate() {
        assert!(
            OUTPUTS[..index]
                .iter()
                .all(|(other, made)| other != revision && made != digest),
            "{revision} is listed twice, or made what an earlier one made"
        );
    }
    let outputs = outputs();
    let mut shown = String::new();
    for (format, text, html) in &outputs {
        writeln!(shown, "{format}: {text:?}\n  {html:?}").expect("written");
    }
    assert_eq!(
        digest_of(&outputs),
        *digest,
        "the output is not that of {revision}: raise RENDERER_REVISION and add a line to OUTPUTS.\n{shown}"
    );
}

/// The values an attribute is given reach both sides of its rule: some keep it and some lose it,
/// unless it is kept or written whatever its value.
#[test]
fn the_values_of_every_attribute_tell_its_rule() {
    let widest = widest();
    let wide = widest.first().expect("the widest format");
    for (element, attribute, texts) in generated() {
        let mut kept = 0;
        let mut others = 0;
        for text in &texts {
            let html = wide.render(text).expect("rendered");
            if html.as_str().contains(&format!(" {attribute}=\"")) {
                kept += 1;
            } else {
                others += 1;
            }
        }
        let always = matches!(
            attribute,
            "alt" | "title" | "abbr" | "reversed" | "open" | "loading" | "rel"
        );
        let never = attribute.is_empty() || (attribute == "id" && !HEADINGS.contains(&element));
        assert_eq!(kept > 0, !never, "{element} {attribute}: {kept} kept");
        assert_eq!(
            others > 0,
            !always,
            "{element} {attribute}: {others} refused"
        );
    }
}
