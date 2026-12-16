//! What the index holds for one entity row (an original or a translation): its plain text,
//! bounded, and the index words of that text.
//!
//! The bounds apply to the text itself, before any database sees it, so every index —
//! each database's own facility and the term table — holds exactly the same words:
//! the title's first [`MAX_TITLE_CHARS`] characters, the body's first [`MAX_BODY_BYTES`] bytes,
//! and words only until [`MAX_DISTINCT_WORDS`] distinct ones were taken.

use std::collections::BTreeSet;

use corlith_core::MachineName;
use uuid::Uuid;

use crate::text;

/// Most characters of a title indexed.
pub const MAX_TITLE_CHARS: usize = 512;
/// Most bytes of a body indexed (cut at a character boundary).
pub const MAX_BODY_BYTES: usize = 32 * 1024;
/// Most distinct words of one document (title and body together).
pub const MAX_DISTINCT_WORDS: usize = 4096;
/// Most characters of the field list a document records (see [`Document::fields`]).
pub const MAX_FIELDS_CHARS: usize = 1024;

/// One row's entry in the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// The entity row (an original's id or a translation's own).
    pub entity_id: Uuid,
    /// The item: the original's id.
    pub item_id: Uuid,
    pub entity_type: MachineName,
    pub subtype: MachineName,
    pub langcode: String,
    /// The row's revision the text was taken from: an entry of another revision matches
    /// nothing (`EntityQuery::rows_at` names both).
    pub revision_id: Uuid,
    /// For a translation, the original's revision its shared values were taken from.
    pub source_revision: Option<Uuid>,
    /// Which fields gave the body, comma-separated (an entry made under other settings is
    /// stale).
    pub fields: String,
    /// The title as plain text, bounded.
    pub title: String,
    /// The body as plain text, bounded; empty when only the title is indexed.
    pub body: String,
    /// The title's index words, space-separated.
    pub title_terms: String,
    /// The body's index words, space-separated.
    pub body_terms: String,
}

/// `text` cut to at most `bytes` bytes at a character boundary.
fn cut_bytes(text: &str, bytes: usize) -> &str {
    if text.len() <= bytes {
        return text;
    }
    let mut end = bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The comma-separated list of `fields` (what [`Document::fields`] records), bounded.
pub fn field_list(fields: &[MachineName]) -> String {
    let mut out = String::new();
    for field in fields {
        if out.len() + field.as_str().len() + 1 > MAX_FIELDS_CHARS {
            break;
        }
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(field.as_str());
    }
    out
}

/// The index words of `title` and `body`, each space-separated, taking words until
/// [`MAX_DISTINCT_WORDS`] distinct ones were seen (later new words are left out, repeats of
/// taken ones kept).
pub fn terms_of(title: &str, body: &str) -> (String, String) {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut take = |text: &str| -> String {
        let mut out: Vec<String> = Vec::new();
        for word in text::index_words(text) {
            if !seen.contains(&word) {
                if seen.len() == MAX_DISTINCT_WORDS {
                    continue;
                }
                seen.insert(word.clone());
            }
            out.push(word);
        }
        out.join(" ")
    };
    let title_terms = take(title);
    let body_terms = take(body);
    (title_terms, body_terms)
}

/// Where a document's text comes from.
#[derive(Debug, Clone)]
pub struct Source {
    pub entity_id: Uuid,
    pub item_id: Uuid,
    pub entity_type: MachineName,
    pub subtype: MachineName,
    pub langcode: String,
    pub revision_id: Uuid,
    pub source_revision: Option<Uuid>,
    pub fields: Vec<MachineName>,
}

impl Document {
    /// The document of `source` with `title` and `body` (plain text), bounded.
    pub fn new(source: Source, title: &str, body: &str) -> Self {
        let title: String = title.chars().take(MAX_TITLE_CHARS).collect();
        let body = cut_bytes(body, MAX_BODY_BYTES).to_owned();
        let (title_terms, body_terms) = terms_of(&title, &body);
        Self {
            entity_id: source.entity_id,
            item_id: source.item_id,
            entity_type: source.entity_type,
            subtype: source.subtype,
            langcode: source.langcode,
            revision_id: source.revision_id,
            source_revision: source.source_revision,
            fields: field_list(&source.fields),
            title,
            body,
            title_terms,
            body_terms,
        }
    }

    /// The distinct words of the document, each with whether it is in the title and in the
    /// body (what the term table stores).
    pub fn distinct_words(&self) -> Vec<(String, bool, bool)> {
        let mut out: std::collections::BTreeMap<String, (bool, bool)> = Default::default();
        for word in self.title_terms.split(' ').filter(|w| !w.is_empty()) {
            out.entry(word.to_owned()).or_default().0 = true;
        }
        for word in self.body_terms.split(' ').filter(|w| !w.is_empty()) {
            out.entry(word.to_owned()).or_default().1 = true;
        }
        out.into_iter()
            .map(|(word, (title, body))| (word, title, body))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> Source {
        Source {
            entity_id: Uuid::nil(),
            item_id: Uuid::nil(),
            entity_type: MachineName::new("content").expect("name"),
            subtype: MachineName::new("article").expect("name"),
            langcode: "en".into(),
            revision_id: Uuid::nil(),
            source_revision: None,
            fields: vec![
                MachineName::new("body").expect("name"),
                MachineName::new("summary").expect("name"),
            ],
        }
    }

    #[test]
    fn documents_are_bounded_before_any_database_sees_them() {
        let title = "Ä".repeat(MAX_TITLE_CHARS + 10);
        let body = format!("{}é", "b".repeat(MAX_BODY_BYTES - 1));
        let document = Document::new(source(), &title, &body);
        assert_eq!(document.title.chars().count(), MAX_TITLE_CHARS);
        assert!(document.body.len() <= MAX_BODY_BYTES);
        assert!(!document.body.ends_with('é'));
        assert_eq!(document.fields, "body,summary");
        // A body of more distinct words than the bound keeps the first ones only.
        let many: String = (0..MAX_DISTINCT_WORDS + 50)
            .map(|i| format!("w{i:05} "))
            .collect();
        let document = Document::new(source(), "Title words", &many);
        let distinct = document.distinct_words();
        assert_eq!(distinct.len(), MAX_DISTINCT_WORDS);
        assert!(distinct.contains(&("title".to_owned(), true, false)));
        assert!(
            !document
                .body_terms
                .contains(&format!("w{:05}", MAX_DISTINCT_WORDS + 10))
        );
    }

    #[test]
    fn terms_are_the_index_words_of_each_part() {
        let (title, body) = terms_of("The Big Café", "big dogs and the cafés of Paris");
        assert_eq!(title, "big cafe");
        assert_eq!(body, "big dogs and cafes paris");
        let long: Vec<MachineName> = (0..40)
            .map(|i| MachineName::new(format!("field_with_a_long_name_{i:02}")).expect("name"))
            .collect();
        assert!(field_list(&long).len() <= MAX_FIELDS_CHARS);
    }
}
