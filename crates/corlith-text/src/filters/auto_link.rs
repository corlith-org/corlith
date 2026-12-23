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
        "auto_link/2"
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
        let texts = linkable_texts(&tree);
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

/// The texts not inside an element whose text is never linked, in document order. Visits each
/// node once, however deep it stands.
fn linkable_texts(tree: &Tree) -> Vec<NodeId> {
    let mut texts = Vec::new();
    let mut stack = vec![tree.first_child(tree.root())];
    while let Some(next) = stack.pop() {
        let Some(id) = next else {
            continue;
        };
        stack.push(tree.next_sibling(id));
        let node = tree.node(id);
        match &node.kind {
            NodeKind::Text(_) => texts.push(id),
            NodeKind::Element { .. } if !SKIP.contains(&&*node.name.local) => {
                stack.push(tree.first_child(id));
            }
            _ => {}
        }
    }
    texts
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
        tree.insert_before(id, link);
        tree.append(link, label);
        last = end;
    }
    let rest = text[last..].to_owned();
    if rest.is_empty() {
        tree.detach(id);
    } else if let Some(node) = tree.node_text_mut(id) {
        *node = rest;
    }
}

/// A stretch of text a URL may stand in: up to white space, a control character or a delimiter.
struct Run {
    end: usize,
    /// Where the punctuation that ends the run starts.
    tail: usize,
    /// The last dot before `tail`.
    last_dot: Option<usize>,
    /// The first `@` at or after the last place asked about.
    at: Option<usize>,
}

impl Run {
    /// The run `start` stands in.
    fn new(text: &str, start: usize) -> Self {
        let end = text[start..]
            .find(|c: char| {
                c.is_ascii_whitespace()
                    || c.is_ascii_control()
                    || matches!(c, '<' | '>' | '"' | '`')
            })
            .map_or(text.len(), |at| start + at);
        let run = &text[start..end];
        let body = run.trim_end_matches(|c| is_sentence_end(c) || matches!(c, ')' | ']'));
        Self {
            end,
            tail: start + body.len(),
            last_dot: body.rfind('.').map(|at| start + at),
            at: run.find('@').map(|at| start + at),
        }
    }

    /// Whether an address stands at `start`: something, `@`, and a host with a dot in it.
    fn has_address(&mut self, text: &str, start: usize) -> bool {
        if self.at.is_some_and(|at| at < start) {
            self.at = text[start..self.end].find('@').map(|at| start + at);
        }
        self.at
            .is_some_and(|at| at > start && self.last_dot.is_some_and(|dot| dot > at))
    }
}

/// Byte ranges of at most `max` URLs in `text`. A run is searched once however many schemes
/// stand in it, so this is linear.
pub(crate) fn find_urls(text: &str, max: usize) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut run: Option<Run> = None;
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
        let body = i + scheme.len();
        let mut current = match run.take() {
            Some(run) if i < run.end => run,
            _ => Run::new(text, i),
        };
        let valid = if scheme.starts_with("mailto") {
            current.has_address(text, body)
        } else {
            text[body..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '[')
        };
        if valid {
            // What makes it valid is never trimmed, so the URL reaches past its scheme.
            debug_assert!(current.tail > body);
            let end = i + trim_url_end(&text[i..current.end]);
            found.push((i, end));
            i = end;
        } else {
            i = body;
        }
        run = Some(current);
    }
    found
}

/// Whether `c` ends a sentence rather than a URL when it comes last.
fn is_sentence_end(c: char) -> bool {
    matches!(
        c,
        '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | '~'
    )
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
            c if is_sentence_end(c) => true,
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
            "mailto:",
            "write mailto: me",
            "MAILTO:.",
            "mailto:@b.c",
            "mailto:(a@b.)",
            "mailto:a@b mailto:c.d",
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
    fn finding_urls_is_linear() {
        let dots = ".".repeat(16 * 1024);
        for (unit, suffix) in [
            ("mailto:", ""),
            ("mailto:a@", ""),
            ("mailto:@", "b.c"),
            ("mailto:a@", dots.as_str()),
            ("http://-", ""),
            ("http://a.b)(", ""),
            ("http://a.b ", ""),
        ] {
            crate::growth::assert_linear("", unit, suffix, |text| {
                find_urls(text, usize::MAX);
            });
        }
    }

    #[test]
    fn finds_a_url_after_a_scheme_that_starts_none() {
        for (text, url) in [
            ("mailto:@mailto:a@b.c", "mailto:a@b.c"),
            ("http://-http://x.test.", "http://x.test"),
            ("mailto:;https://[::1]/)", "https://[::1]/"),
            ("mailto:mailto:a@b.c", "mailto:mailto:a@b.c"),
        ] {
            let found: Vec<&str> = find_urls(text, 9)
                .iter()
                .map(|&(a, b)| &text[a..b])
                .collect();
            assert_eq!(found, [url], "{text}");
        }
    }

    proptest::proptest! {
        /// One search per run finds what a search per scheme finds.
        #[test]
        fn finds_what_a_search_per_scheme_finds(
            pieces in proptest::collection::vec(proptest::sample::select(vec![
                "mailto:", "http://", "HTTPS://", "a", "é", "@", ".", "b.c", "(", ")", "[", "]",
                ":", ";", "-", " ", "<", "\u{a0}", "\n",
            ]), 0..24),
        ) {
            let text = pieces.concat();
            proptest::prop_assert_eq!(find_urls(&text, 99), one_by_one(&text));
        }
    }

    /// [`find_urls`] without its shortcuts.
    fn one_by_one(text: &str) -> Vec<(usize, usize)> {
        let mut found = Vec::new();
        let mut i = 0;
        while i < text.len() {
            let boundary = i == 0 || !text.as_bytes()[i - 1].is_ascii_alphanumeric();
            let rest = &text.as_bytes()[i..];
            let scheme = SCHEMES.iter().find(|s| {
                boundary
                    && rest.len() >= s.len()
                    && rest[..s.len()].eq_ignore_ascii_case(s.as_bytes())
            });
            let Some(scheme) = scheme else {
                i += 1;
                continue;
            };
            let run = &text[i..];
            let run = &run[..run
                .find(|c: char| c.is_ascii_whitespace() || matches!(c, '<' | '>' | '"' | '`'))
                .unwrap_or(run.len())];
            let stripped = run.trim_end_matches(|c: char| ".,;:!?'*_~)]".contains(c));
            let valid = if *scheme == "mailto:" {
                stripped
                    .get(scheme.len()..)
                    .and_then(|body| body.split_once('@'))
                    .is_some_and(|(user, host)| !user.is_empty() && host.contains('.'))
            } else {
                run[scheme.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '[')
            };
            if valid {
                let end = i + trim_url_end(run);
                found.push((i, end));
                i = end;
            } else {
                i += scheme.len();
            }
        }
        found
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
