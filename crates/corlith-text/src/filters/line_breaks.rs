//! Paragraphs and line breaks from the line structure of the text.

use super::{Filter, FilterContext};
use crate::error::TextError;

/// Elements that start a block of their own: a chunk of text that begins with one is left
/// as the author wrote it.
const BLOCK_ELEMENTS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "caption",
    "details",
    "div",
    "dl",
    "dd",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// Splits the input on blank lines into paragraphs (`<p>`) and turns the remaining line
/// breaks into `<br>`. A chunk that already starts with a block element is left alone, and
/// nothing inside `<pre>` is changed. Linear in the input.
#[derive(Debug, Clone, Copy, Default)]
pub struct LineBreaks;

impl Filter for LineBreaks {
    fn revision(&self) -> &str {
        "line_breaks/1"
    }

    fn apply(&self, input: &str, _: &FilterContext<'_>) -> Result<String, TextError> {
        Ok(line_breaks(input))
    }
}

/// Change in `<pre>` nesting across `line` (lower-cased search, so linear).
fn pre_balance(line: &str) -> i64 {
    let lower = line.to_ascii_lowercase();
    let count = |needle: &str| -> i64 {
        let mut n = 0;
        let mut rest = lower.as_str();
        while let Some(at) = rest.find(needle) {
            let after = rest[at + needle.len()..].chars().next();
            if after.is_none_or(|c| c == '>' || c.is_ascii_whitespace()) {
                n += 1;
            }
            rest = &rest[at + needle.len()..];
        }
        n
    };
    count("<pre") - count("</pre")
}

fn starts_with_block(chunk: &str) -> bool {
    let Some(rest) = chunk.trim_start().strip_prefix('<') else {
        return false;
    };
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    BLOCK_ELEMENTS.contains(&name.as_str())
}

pub(crate) fn line_breaks(input: &str) -> String {
    let text = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut chunks: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let mut pre_depth: i64 = 0;
    for line in text.split('\n') {
        if pre_depth == 0 && line.trim().is_empty() {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(line);
        pre_depth = (pre_depth + pre_balance(line)).max(0);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    let mut out = String::with_capacity(text.len() + 16 * chunks.len());
    for (index, chunk) in chunks.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if chunk.first().is_some_and(|line| starts_with_block(line)) {
            out.push_str(&chunk.join("\n"));
            continue;
        }
        out.push_str("<p>");
        let mut depth: i64 = 0;
        for (i, line) in chunk.iter().enumerate() {
            if i > 0 {
                out.push_str(if depth == 0 { "<br>\n" } else { "\n" });
            }
            out.push_str(if i == 0 { line.trim_start() } else { line });
            depth = (depth + pre_balance(line)).max(0);
        }
        out.push_str("</p>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraphs_and_breaks() {
        assert_eq!(line_breaks("a\nb\n\nc"), "<p>a<br>\nb</p>\n<p>c</p>");
        assert_eq!(
            line_breaks("a\r\n\r\n\r\nb\rc"),
            "<p>a</p>\n<p>b<br>\nc</p>"
        );
        assert_eq!(line_breaks(""), "");
        assert_eq!(line_breaks("\n \n"), "");
    }

    #[test]
    fn leaves_blocks_and_preformatted_text_alone() {
        assert_eq!(
            line_breaks("<ul>\n<li>a</li>\n</ul>"),
            "<ul>\n<li>a</li>\n</ul>"
        );
        assert_eq!(
            line_breaks("<PRE>\nx\n\ny\n</pre>\n\nz"),
            "<PRE>\nx\n\ny\n</pre>\n<p>z</p>"
        );
        assert_eq!(
            line_breaks("see:\n<pre>a\nb</pre>\nend"),
            "<p>see:<br>\n<pre>a\nb</pre><br>\nend</p>"
        );
        assert_eq!(line_breaks("<prefix>\n\nx"), "<p><prefix></p>\n<p>x</p>");
        assert_eq!(line_breaks("</pre>\n\nx"), "</pre>\n<p>x</p>");
    }
}
