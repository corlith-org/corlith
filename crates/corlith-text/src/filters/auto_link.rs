//! Links for bare URLs.

use super::{Filter, FilterContext};
use crate::dom::{self, NodeId, NodeKind, Tree, attribute, html_name};
use crate::error::TextError;

/// Text inside these elements is never linked (it is already a link, code, or not
/// rendered as text).
const SKIP: &[&str] = &[
    "a",
    "code",
    "kbd",
    "pre",
    "samp",
    "script",
    "style",
    "textarea",
    "title",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "noscript",
    "plaintext",
    "template",
    "svg",
    "math",
];

/// Schemes recognised in bare text, lower case.
const SCHEMES: &[&str] = &["https://", "http://", "mailto:"];

/// Turns bare `http://`, `https://` and `mailto:` URLs in text into links. Works on the
/// parsed tree, so it never touches attributes or text inside links, code or raw-text
/// elements. Stops adding links once the format's element budget would be spent. Linear in
/// the input.
#[derive(Debug, Clone, Copy, Default)]
pub struct AutoLink;

impl Filter for AutoLink {
    fn revision(&self) -> &str {
        "auto_link/1"
    }

    fn apply(&self, input: &str, context: &FilterContext<'_>) -> Result<String, TextError> {
        if !SCHEMES.iter().any(|s| contains_ignore_case(input, s)) {
            return Ok(input.to_owned());
        }
        let mut tree = dom::parse(input, context.limits)?;
        let mut budget = context
            .limits
            .max_elements
            .saturating_sub(tree.element_count());
        let texts: Vec<NodeId> = tree
            .descendants()
            .filter(|&id| matches!(tree.node(id).kind, NodeKind::Text(_)) && !skipped(&tree, id))
            .collect();
        for id in texts {
            if budget == 0 {
                break;
            }
            link_text(&mut tree, id, &mut budget);
        }
        tree.serialize()
    }
}

fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

/// Whether `id` is inside an element whose text is never linked.
fn skipped(tree: &Tree, id: NodeId) -> bool {
    let mut node = tree.parent(id);
    while let Some(current) = node {
        if current == tree.root() {
            return false;
        }
        let name = &tree.node(current).name;
        if SKIP.contains(&&*name.local) {
            return true;
        }
        node = tree.parent(current);
    }
    false
}

/// Replaces text node `id` with text and links.
fn link_text(tree: &mut Tree, id: NodeId, budget: &mut usize) {
    let NodeKind::Text(text) = &tree.node(id).kind else {
        return;
    };
    let text = text.clone();
    let urls = find_urls(&text, *budget);
    if urls.is_empty() {
        return;
    }
    *budget -= urls.len();
    let mut last = 0;
    for (start, end) in urls {
        if start > last {
            let before = tree.create_text(&text[last..start]);
            tree.insert_before(id, before);
        }
        let url = &text[start..end];
        let link = tree.create_element(html_name("a"), vec![attribute("href", url)]);
        let label = tree.create_text(url);
        tree.append(link, label);
        tree.insert_before(id, link);
        last = end;
    }
    let rest = text[last..].to_owned();
    if rest.is_empty() {
        tree.detach(id);
    } else if let Some(node) = tree.node_text_mut(id) {
        *node = rest;
    }
}

/// Byte ranges of at most `max` URLs in `text`.
pub(crate) fn find_urls(text: &str, max: usize) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() && found.len() < max {
        let at_boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let scheme = at_boundary
            .then(|| {
                SCHEMES.iter().find(|s| {
                    bytes.len() >= i + s.len()
                        && bytes[i..i + s.len()].eq_ignore_ascii_case(s.as_bytes())
                })
            })
            .flatten();
        let Some(scheme) = scheme else {
            i += 1;
            continue;
        };
        let mut end = i + scheme.len();
        while end < bytes.len() {
            let b = bytes[end];
            if b.is_ascii_whitespace()
                || b.is_ascii_control()
                || matches!(b, b'<' | b'>' | b'"' | b'`')
            {
                break;
            }
            end += 1;
        }
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let end = trim_url_end(&text[i..end]) + i;
        let body = &text[i + scheme.len()..end];
        let valid = if scheme.starts_with("mailto") {
            body.split_once('@').is_some_and(|(user, host)| {
                !user.is_empty() && host.contains('.') && !host.ends_with('.')
            })
        } else {
            body.chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '[')
        };
        if valid {
            found.push((i, end));
            i = end;
        } else {
            i += scheme.len();
        }
    }
    found
}

/// Length of `url` without trailing punctuation that belongs to the sentence, keeping a
/// closing bracket that closes one in the URL. Counts brackets once, so it stays linear.
fn trim_url_end(url: &str) -> usize {
    let count = |c: char| url.chars().filter(|&x| x == c).count();
    let (open_paren, mut close_paren) = (count('('), count(')'));
    let (open_bracket, mut close_bracket) = (count('['), count(']'));
    let mut end = url.len();
    while let Some(last) = url[..end].chars().next_back() {
        let strip = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | '~' => true,
            ')' => open_paren < close_paren,
            ']' => open_bracket < close_bracket,
            _ => false,
        };
        if !strip {
            return end;
        }
        match last {
            ')' => close_paren -= 1,
            ']' => close_bracket -= 1,
            _ => {}
        }
        end -= last.len_utf8();
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::Limits;

    fn link(input: &str) -> String {
        AutoLink
            .apply(
                input,
                &FilterContext {
                    limits: &Limits::DEFAULT,
                    id_prefix: "text-",
                },
            )
            .expect("ok")
    }

    #[test]
    fn links_bare_urls_in_text() {
        assert_eq!(
            link("see https://x.test/a?b=c. Or mailto:me@x.test!"),
            "see <a href=\"https://x.test/a?b=c\">https://x.test/a?b=c</a>. Or \
             <a href=\"mailto:me@x.test\">mailto:me@x.test</a>!"
        );
        assert_eq!(
            link("(http://x.test/wiki/A_(b))"),
            "(<a href=\"http://x.test/wiki/A_(b)\">http://x.test/wiki/A_(b)</a>)"
        );
        assert_eq!(
            link("HTTP://X.TEST"),
            "<a href=\"HTTP://X.TEST\">HTTP://X.TEST</a>"
        );
        assert_eq!(
            link("<p>a http://x.test b</p>"),
            "<p>a <a href=\"http://x.test\">http://x.test</a> b</p>"
        );
    }

    #[test]
    fn leaves_other_text_alone() {
        for input in [
            "no links here",
            "javascript:alert(1)",
            "xhttp://x.test",
            "http://",
            "https://.",
            "mailto:nobody",
            "mailto:a@b.",
        ] {
            assert_eq!(link(input), input, "{input}");
        }
        assert_eq!(
            link("<a href=\"https://x.test\">https://y.test</a>"),
            "<a href=\"https://x.test\">https://y.test</a>"
        );
        assert_eq!(
            link("<code>https://x.test</code>"),
            "<code>https://x.test</code>"
        );
        assert_eq!(
            link("<img title=\"https://x.test\">"),
            "<img title=\"https://x.test\">"
        );
    }

    #[test]
    fn stops_at_the_element_budget() {
        let limits = Limits {
            max_elements: 3,
            ..Limits::DEFAULT
        };
        let out = AutoLink
            .apply(
                "<p>http://a.test http://b.test http://c.test http://d.test</p>",
                &FilterContext {
                    limits: &limits,
                    id_prefix: "text-",
                },
            )
            .expect("ok");
        assert_eq!(out.matches("<a ").count(), 2);
        assert_eq!(find_urls("http://a.test http://b.test", 1), vec![(0, 13)]);
    }

    #[test]
    fn trailing_brackets_and_punctuation() {
        assert_eq!(trim_url_end("http://x.test/a)."), 15);
        assert_eq!(trim_url_end("http://x.test/[a]]"), 17);
        assert_eq!(trim_url_end("..."), 0);
        let long = format!("http://x.test/{}", ")".repeat(200_000));
        assert_eq!(trim_url_end(&long), 14);
    }

    #[test]
    fn multibyte_text_around_urls() {
        assert_eq!(
            link("é https://x.test/é ü"),
            "é <a href=\"https://x.test/é\">https://x.test/é</a> ü"
        );
    }
}
