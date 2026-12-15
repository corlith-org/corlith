//! Exploit tests for the tenth security review, text side (A5).

use corlith_text::TextFormat;
use corlith_text::filters::{FilterConfig, RawHtml};

/// A5: dropping the `Markdown { raw_html: Escape }` filter turns every author's literal HTML
/// from escaped into live markup (up to the policy), yet "leaving filters out" was always
/// read as narrowing. Whether a format escapes the markup authors write is a property of the
/// whole pipeline: losing it is widening, whatever the filter list becomes.
#[test]
fn a5_removing_an_escaping_markdown_filter_is_widening() {
    let markdown = TextFormat::markdown().expect("built in");
    let mut stripped = markdown.clone();
    stripped
        .filters
        .retain(|filter| !matches!(filter, FilterConfig::Markdown { .. }));
    assert!(
        !stripped.widening(&markdown).is_empty(),
        "A5: removing the escaping Markdown filter was not flagged"
    );
    // Moving the escaping step later is the same loss.
    let mut later = markdown.clone();
    later.filters.rotate_left(1);
    assert!(!later.widening(&markdown).is_empty());
    // So is dropping `escape_text` from a plain format by replacing it with Markdown that
    // passes HTML on.
    let plain = TextFormat::plain().expect("built in");
    let mut swapped = plain.clone();
    swapped.filters[0] = FilterConfig::Markdown {
        raw_html: RawHtml::Sanitise,
        tables: false,
        strikethrough: false,
    };
    assert!(!swapped.widening(&plain).is_empty());
    // Narrowing stays narrowing: an escaping format that keeps escaping.
    let mut fewer = markdown.clone();
    fewer
        .filters
        .retain(|filter| *filter != FilterConfig::HeadingIds);
    assert!(
        fewer.widening(&markdown).is_empty(),
        "{:?}",
        fewer.widening(&markdown)
    );
    let mut escaped = markdown.clone();
    escaped.filters.insert(0, FilterConfig::EscapeText);
    escaped.filters.remove(1);
    assert!(
        !escaped
            .widening(&markdown)
            .iter()
            .any(|reason| reason.contains("markup authors write")),
        "{:?}",
        escaped.widening(&markdown)
    );
}
