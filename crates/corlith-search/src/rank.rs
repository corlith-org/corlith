//! The check, the order and the snippet of a result: computed here, from the text the
//! searcher may see, never by a database.
//!
//! An index only proposes rows; whether a row is a result, where it ranks and what is quoted
//! from it are decided on its visible text alone (the index entry of the row's current
//! revision when every field of it is visible to whoever may view the item, else text built
//! from the fields the searcher may see). So no text the searcher cannot see — another
//! language's, a hidden field's, an older revision's — decides anything they are shown, and
//! every database gives the same answer in the same order.

use serde::Serialize;

use crate::text::{self, Terms};

/// Characters of body text a snippet shows at most (around the first hit).
pub const SNIPPET_CHARS: usize = 180;
/// Weight of a hit in the title over one in the body.
const TITLE_WEIGHT: u32 = 8;
/// Hits counted per term, in the title and in the body.
const TITLE_HITS: u32 = 3;
const BODY_HITS: u32 = 10;

/// How a row is matched: every field visible to whoever may view it (title and body), or the
/// title only (a field access or load handler may hide something of it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    TitleAndBody,
    TitleOnly,
}

/// The score of a text that holds every term (see [`score`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Score(pub u32);

/// Whether the space-separated index words `title_terms` (and `body_terms` when `reach`
/// allows) hold every term as the start of a word, and how well: hits in the title weigh
/// more, repeats count up to a bound. `None` when a term is missing.
pub fn score(terms: &Terms, title_terms: &str, body_terms: &str, reach: Reach) -> Option<Score> {
    if terms.is_empty() {
        return None;
    }
    let mut total = 0u32;
    for term in terms.as_slice() {
        let count = |words: &str, bound: u32| -> u32 {
            let found = words
                .split(' ')
                .filter(|word| word.starts_with(term.as_str()))
                .count();
            u32::try_from(found).unwrap_or(u32::MAX).min(bound)
        };
        let in_title = count(title_terms, TITLE_HITS);
        let in_body = match reach {
            Reach::TitleAndBody => count(body_terms, BODY_HITS),
            Reach::TitleOnly => 0,
        };
        if in_title == 0 && in_body == 0 {
            return None;
        }
        total += in_title * TITLE_WEIGHT + in_body;
    }
    Some(Score(total))
}

/// A piece of shown text: plain text, marked where it holds a term. Rendered as text, never
/// as markup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Segment {
    pub text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mark: bool,
}

/// `text` (characters `from..to` of it) as segments, the words holding a term marked.
fn segments(text: &str, from: usize, to: usize, terms: &Terms) -> Vec<Segment> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Segment> = Vec::new();
    let mut push = |piece: String, mark: bool| {
        if piece.is_empty() {
            return;
        }
        match out.last_mut() {
            Some(last) if last.mark == mark => last.text.push_str(&piece),
            _ => out.push(Segment { text: piece, mark }),
        }
    };
    let mut at = from;
    for word in text::words(text) {
        if word.end <= from || word.start >= to {
            continue;
        }
        if !(text::indexed(&word.folded) && terms.hits(&word.folded)) {
            continue;
        }
        let (start, end) = (word.start.max(from), word.end.min(to));
        push(chars[at..start].iter().collect(), false);
        push(chars[start..end].iter().collect(), true);
        at = end;
    }
    push(chars[at..to].iter().collect(), false);
    out
}

/// `title` as segments, the words holding a term marked.
pub fn title_segments(title: &str, terms: &Terms) -> Vec<Segment> {
    segments(title, 0, title.chars().count(), terms)
}

/// A snippet of `body` around its first word holding a term (its start when none does), at
/// most [`SNIPPET_CHARS`] characters cut at word boundaries, with an ellipsis where text was
/// left out; empty for an empty body.
pub fn snippet(body: &str, terms: &Terms) -> Vec<Segment> {
    let chars: Vec<char> = body.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let words = text::words(body);
    let first = words
        .iter()
        .find(|word| text::indexed(&word.folded) && terms.hits(&word.folded))
        .map_or(0, |word| word.start);
    let mut from = first.saturating_sub(SNIPPET_CHARS / 3);
    let mut to = (from + SNIPPET_CHARS).min(chars.len());
    // Move the edges to word boundaries: back to a word's start, back to a word's end.
    if from > 0
        && let Some(word) = words
            .iter()
            .find(|word| word.end > from && word.start <= first)
    {
        from = word.start;
    }
    if to < chars.len()
        && let Some(word) = words
            .iter()
            .rev()
            .find(|word| word.end <= to && word.end > from)
    {
        to = word.end;
    }
    let mut out = Vec::new();
    if from > 0 {
        out.push(Segment {
            text: "… ".to_owned(),
            mark: false,
        });
    }
    let body_segments = segments(body, from, to, terms);
    // A leading run of spaces is not shown.
    for (index, mut segment) in body_segments.into_iter().enumerate() {
        if index == 0 {
            segment.text = segment.text.trim_start().to_owned();
        }
        if !segment.text.is_empty() {
            out.push(segment);
        }
    }
    if to < chars.len() {
        out.push(Segment {
            text: " …".to_owned(),
            mark: false,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(segments: &[Segment]) -> String {
        segments
            .iter()
            .map(|s| {
                if s.mark {
                    format!("[{}]", s.text)
                } else {
                    s.text.clone()
                }
            })
            .collect()
    }

    #[test]
    fn every_term_must_start_a_word() {
        let terms = Terms::parse("garden tools");
        assert!(score(&terms, "garden", "tools", Reach::TitleAndBody).is_some());
        assert!(score(&terms, "gardening", "toolshed", Reach::TitleAndBody).is_some());
        assert!(score(&terms, "garden", "tools", Reach::TitleOnly).is_none());
        assert!(score(&terms, "garden", "stools", Reach::TitleAndBody).is_none());
        assert!(score(&Terms::default(), "garden", "", Reach::TitleAndBody).is_none());
    }

    #[test]
    fn title_hits_rank_above_body_hits_and_repeats_are_bounded() {
        let terms = Terms::parse("garden");
        let title = score(&terms, "garden", "", Reach::TitleAndBody).expect("hit");
        let body = score(&terms, "notes", "garden garden", Reach::TitleAndBody).expect("hit");
        assert!(title > body);
        let spam = "garden ".repeat(1000);
        let bounded = score(&terms, "notes", &spam, Reach::TitleAndBody).expect("hit");
        assert_eq!(bounded, Score(BODY_HITS));
    }

    #[test]
    fn snippets_quote_around_the_first_hit_and_mark_terms() {
        let terms = Terms::parse("garden");
        let body = format!(
            "{} The Gardens of the city are open. {}",
            "lorem ipsum ".repeat(40),
            "dolor sit ".repeat(40)
        );
        let snippet = snippet(&body, &terms);
        let text = joined(&snippet);
        assert!(text.starts_with("… "), "{text}");
        assert!(text.ends_with(" …"), "{text}");
        assert!(text.contains("[Gardens]"), "{text}");
        let shown: usize = snippet.iter().map(|s| s.text.chars().count()).sum();
        assert!(shown <= SNIPPET_CHARS + 4, "{shown}");
        // No hit: the start of the text.
        let plain = super::snippet("Short text only.", &terms);
        assert_eq!(joined(&plain), "Short text only.");
        assert!(super::snippet("", &terms).is_empty());
        assert_eq!(
            joined(&title_segments("A Garden <b>party</b>", &terms)),
            "A [Garden] <b>party</b>"
        );
    }
}
