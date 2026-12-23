//! What the built-in formats, and two such as a site makes, produce, tied to [`RENDERER_REVISION`].
//! Rendered text is cached under a key that holds the revision, so output that changes under the
//! same revision is served on as it was (fifty-fourth review, AU5).

mod common;

use std::fmt::Write as _;

use common::{built_in, compiled};
use corlith_text::{CompiledFormat, FilterConfig, RENDERER_REVISION, RawHtml, TextFormat};
use sha2::{Digest, Sha256};

/// Each revision and the digest of what it makes of [`TEXTS`]. When the output changes, raise the
/// revision and **add** a line: never change the digest of a revision that is there. (A change of
/// [`TEXTS`] or [`formats`] alone changes the digest of the last line, and no revision.)
const OUTPUTS: &[(&str, &str)] = &[(
    "corlith-text/4",
    "dc6a2b54c985367bac0638997209eeee03369439add2bb352dac80a7cf65fe70",
)];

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

/// What every one of [`formats`] makes of every one of [`TEXTS`]: its name, the text, the output.
fn outputs() -> Vec<(String, &'static str, String)> {
    let mut all = Vec::new();
    for format in formats() {
        for text in TEXTS {
            let html = format.render(text).expect("rendered");
            all.push((
                format.format().name.to_string(),
                *text,
                html.as_str().to_owned(),
            ));
        }
    }
    all
}

/// The digest of the strings themselves, each behind its length: nothing here depends on how the
/// standard library shows a string.
fn digest_of(outputs: &[(String, &str, String)]) -> String {
    let mut digest = Sha256::new();
    for (format, text, html) in outputs {
        for part in [format.as_str(), text, html.as_str()] {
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
