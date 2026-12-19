//! What can be read out of rendered output: plain text, a table of contents, a teaser.
//!
//! Each works on the parsed tree of [`SafeHtml`], never on its text, so nothing here can
//! split a tag or a character reference.

use serde::Serialize;

use crate::dom::{self, NodeId, NodeKind, Tree};
use crate::error::TextError;
use crate::limits::Limits;
use crate::sanitise::SafeHtml;

/// Elements whose start and end separate lines of plain text.
const BLOCKS: &[&str] = &[
    "blockquote",
    "caption",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "li",
    "ol",
    "p",
    "pre",
    "summary",
    "table",
    "tr",
    "ul",
];

/// One heading of rendered output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TocEntry {
    /// 1 to 6.
    pub level: u8,
    /// The anchor id, if the format gives headings one.
    pub id: Option<String>,
    /// The heading's text, whitespace collapsed (plain text: escape it to display it).
    pub title: String,
}

/// Rendered output parses within the most any format allows.
fn parse(html: &SafeHtml) -> Result<Tree, TextError> {
    dom::parse(html.as_str(), &Limits::CEILING)
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl SafeHtml {
    /// The text of the markup, without any markup: blocks and line breaks become line
    /// breaks, other whitespace is collapsed (kept as written inside `<pre>`). This is
    /// plain text, so it must be escaped wherever it is placed into HTML.
    pub fn plain_text(&self) -> Result<String, TextError> {
        let tree = parse(self)?;
        let mut out = String::new();
        enum Step {
            Enter(NodeId),
            Exit(NodeId),
        }
        let mut stack: Vec<Step> = tree.children(tree.root()).map(Step::Enter).collect();
        stack.reverse();
        let mut pre = 0usize;
        let newline = |out: &mut String| {
            while out.ends_with(' ') {
                out.pop();
            }
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
        };
        while let Some(step) = stack.pop() {
            match step {
                Step::Enter(id) => match &tree.node(id).kind {
                    NodeKind::Text(text) if pre > 0 => out.push_str(text),
                    NodeKind::Text(text) => {
                        let starts_space = text.starts_with(char::is_whitespace);
                        let ends_space = text.ends_with(char::is_whitespace);
                        let collapsed = collapse(text);
                        if starts_space && !out.is_empty() && !out.ends_with([' ', '\n']) {
                            out.push(' ');
                        }
                        out.push_str(&collapsed);
                        if ends_space && !collapsed.is_empty() {
                            out.push(' ');
                        }
                    }
                    NodeKind::Element { .. } => {
                        let local = tree.html_local(id).unwrap_or_default();
                        if local == "br" {
                            while out.ends_with(' ') {
                                out.pop();
                            }
                            out.push('\n');
                        }
                        if BLOCKS.contains(&local) {
                            newline(&mut out);
                        }
                        if local == "pre" {
                            pre += 1;
                        }
                        stack.push(Step::Exit(id));
                        let start = stack.len();
                        stack.extend(tree.children(id).map(Step::Enter));
                        stack[start..].reverse();
                    }
                    _ => {}
                },
                Step::Exit(id) => {
                    let local = tree.html_local(id).unwrap_or_default();
                    if local == "pre" {
                        pre = pre.saturating_sub(1);
                    }
                    if BLOCKS.contains(&local) {
                        newline(&mut out);
                    }
                }
            }
        }
        Ok(out.trim().to_owned())
    }

    /// Every URL the markup loads or links to, in document order: `href`, `src`, `poster`,
    /// `cite` and each `srcset` candidate's URL, as written (see [`urls_in`]).
    pub fn urls(&self) -> Result<Vec<String>, TextError> {
        Ok(urls_of(&parse(self)?))
    }

    /// The headings, in document order.
    pub fn toc(&self) -> Result<Vec<TocEntry>, TextError> {
        let tree = parse(self)?;
        let mut entries = Vec::new();
        for id in tree.descendants() {
            let Some(local) = tree.html_local(id) else {
                continue;
            };
            let level = match local {
                "h1" => 1,
                "h2" => 2,
                "h3" => 3,
                "h4" => 4,
                "h5" => 5,
                "h6" => 6,
                _ => continue,
            };
            entries.push(TocEntry {
                level,
                id: tree.attr(id, "id").map(str::to_owned),
                title: collapse(&tree.text_content(id)),
            });
        }
        Ok(entries)
    }
}

/// The attributes whose value is one URL.
const URL_ATTRIBUTES: &[&str] = &["href", "src", "poster", "cite", "action", "data"];

fn urls_of(tree: &Tree) -> Vec<String> {
    let mut urls = Vec::new();
    for id in tree.descendants() {
        if !matches!(tree.node(id).kind, NodeKind::Element { .. }) {
            continue;
        }
        for attribute in tree.attrs(id) {
            let name = &*attribute.name.local;
            if URL_ATTRIBUTES.contains(&name) {
                urls.push(attribute.value.trim().to_owned());
            } else if name == "srcset" {
                // `url [descriptor], url [descriptor], …`: the URL is each candidate's first
                // word.
                urls.extend(
                    attribute
                        .value
                        .split(',')
                        .filter_map(|candidate| candidate.split_whitespace().next())
                        .map(str::to_owned),
                );
            }
        }
    }
    urls.retain(|url| !url.is_empty());
    urls
}

/// Every URL markup that was **not** sanitised loads or links to (see [`SafeHtml::urls`]),
/// parsed with the same WHATWG parser and limits as rendering: for reading what stored text
/// names (a file it shows, a page it links to), never for showing it. Markup that does not
/// parse within the limits names nothing that could be shown either, and is an error.
pub fn urls_in(markup: &str) -> Result<Vec<String>, TextError> {
    Ok(urls_of(&dom::parse(markup, &Limits::CEILING)?))
}

/// `html` cut after `max_chars` characters of text (see `CompiledFormat::summary`), or
/// `None` if it is no longer than that.
pub(crate) fn truncate(html: &SafeHtml, max_chars: usize) -> Result<Option<String>, TextError> {
    let mut tree = parse(html)?;
    let texts: Vec<NodeId> = tree
        .descendants()
        .filter(|&id| matches!(tree.node(id).kind, NodeKind::Text(_)))
        .collect();
    let mut remaining = max_chars;
    let mut cut = None;
    for id in texts {
        let NodeKind::Text(text) = &tree.node(id).kind else {
            continue;
        };
        let length = text.chars().count();
        if length <= remaining {
            remaining -= length;
            continue;
        }
        cut = Some((id, shorten(text, remaining)));
        break;
    }
    let Some((id, shortened)) = cut else {
        return Ok(None);
    };
    if let Some(text) = tree.node_text_mut(id) {
        *text = shortened;
    }
    let mut node = id;
    while node != tree.root() {
        while let Some(next) = tree.next_sibling(node) {
            tree.detach(next);
        }
        match tree.parent(node) {
            Some(parent) => node = parent,
            None => break,
        }
    }
    tree.serialize().map(Some)
}

/// The first `keep` characters of `text`, back to a word boundary if one is in the second
/// half, trimmed, with an ellipsis.
fn shorten(text: &str, keep: usize) -> String {
    let end = text
        .char_indices()
        .nth(keep)
        .map_or(text.len(), |(at, _)| at);
    let head = &text[..end];
    let boundary = head
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map(|(at, _)| at)
        .filter(|&at| head[..at].chars().count() * 2 >= keep);
    let mut out = head[..boundary.unwrap_or(end)]
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-'))
        .to_owned();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::FilterRegistry;
    use crate::format::TextFormat;

    fn rich(input: &str) -> SafeHtml {
        TextFormat::rich()
            .expect("built in")
            .compile(&FilterRegistry::new())
            .expect("ok")
            .render(input)
            .expect("rendered")
    }

    #[test]
    fn plain_text() {
        let html = rich(
            "<h2>Title</h2><p>One   <em>two</em>\nthree<br>four</p><ul><li>a</li><li>b</li></ul><pre>x\n  y</pre>tail &amp; end",
        );
        assert_eq!(
            html.plain_text().expect("ok"),
            "Title\nOne two three\nfour\na\nb\nx\n  y\ntail & end"
        );
        assert_eq!(SafeHtml::default().plain_text().expect("ok"), "");
    }

    #[test]
    fn urls_are_read_from_every_loading_or_linking_attribute() {
        let html = rich(
            "<p><a href=\"/files/a\">a</a><img src=\"/files/b\" srcset=\"/files/c 2x, /files/d 300w\" alt=\"\"></p>",
        );
        assert_eq!(
            html.urls().expect("ok"),
            ["/files/a", "/files/b", "/files/c", "/files/d"]
        );
        assert_eq!(
            urls_in("<video poster=' /files/e '></video><blockquote cite=/q>x</blockquote>")
                .expect("ok"),
            ["/files/e", "/q"]
        );
        assert!(urls_in("plain words, no markup").expect("ok").is_empty());
    }

    #[test]
    fn table_of_contents() {
        let html = rich("<h2>Intro</h2><p>x</p><h3> Sub  part </h3><h1>Top</h1><h4>Low</h4>");
        // `h1` is not in the rich policy: it is unwrapped, so its text is no heading.
        assert_eq!(
            html.toc().expect("ok"),
            vec![
                TocEntry {
                    level: 2,
                    id: Some("text-intro".into()),
                    title: "Intro".into()
                },
                TocEntry {
                    level: 3,
                    id: Some("text-sub-part".into()),
                    title: "Sub part".into()
                },
                TocEntry {
                    level: 4,
                    id: Some("text-low".into()),
                    title: "Low".into()
                },
            ]
        );
    }

    #[test]
    fn summaries_cut_text_not_markup() {
        let format = TextFormat::rich()
            .expect("built in")
            .compile(&FilterRegistry::new())
            .expect("ok");
        let html = format
            .render("<p>Fish &amp; <b>chips are</b> good</p><p>Second</p><img src=a.png>")
            .expect("ok");
        assert_eq!(
            format.summary(&html, 13).expect("ok").as_str(),
            "<p>Fish &amp; <b>chips…</b></p>"
        );
        assert_eq!(format.summary(&html, 1000).expect("ok"), html);
        assert_eq!(format.summary(&html, 0).expect("ok").as_str(), "<p>…</p>");
        assert_eq!(shorten("abcdefgh", 4), "abcd…");
        assert_eq!(shorten("ab cdefgh", 6), "ab cde…");
        assert_eq!(shorten("abcd efgh", 6), "abcd…");
    }
}
