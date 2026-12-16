//! Words and query terms: the one way text is cut into words and folded, for the index, the
//! query and the check of every result, so all four databases see the same words.
//!
//! * A **word** is a maximal run of letters, digits and combining marks. It is **folded**:
//!   compatibility-decomposed, its combining marks removed, lower-cased — `Éclair` and
//!   `eclair` are one word. Words shorter than [`MIN_TERM_CHARS`] or longer than
//!   [`MAX_WORD_CHARS`] and the [`STOPWORDS`] are not index words: no database is asked about
//!   them, and no check counts them.
//! * The **terms** of a query are its index words, distinct, at most [`MAX_TERMS`]; the input
//!   is at most [`MAX_QUERY_CHARS`] characters (the rest is ignored). A result must hold
//!   every term as the start of one of its words (`photo` finds "photographs").
//!
//! Terms are made of letters and digits only, so no database's query syntax can be reached
//! through them: the index renders each term inside its own query language, bound as a value.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// The shortest term (MySQL and MariaDB index no shorter word by default).
pub const MIN_TERM_CHARS: usize = 3;
/// The longest word indexed or searched for.
pub const MAX_WORD_CHARS: usize = 64;
/// Most terms of one query.
pub const MAX_TERMS: usize = 8;
/// Most characters of a query read.
pub const MAX_QUERY_CHARS: usize = 200;

/// Words never indexed nor searched for: InnoDB's default full-text stopwords of three or more
/// letters, so MySQL and MariaDB, which skip them, answer like the other databases.
pub const STOPWORDS: [&str; 18] = [
    "about", "are", "com", "for", "from", "how", "that", "the", "this", "und", "was", "what",
    "when", "where", "who", "will", "with", "www",
];

fn word_char(c: char) -> bool {
    (c.is_alphanumeric() && !symbol_letter(c)) || is_combining_mark(c)
}

/// Symbols Unicode counts as alphabetic (enclosed and squared letters with no compatibility
/// decomposition, such as U+1F150): the databases' full-text parsers read them as separators,
/// so they are never part of a word (sixteenth review G17).
fn symbol_letter(c: char) -> bool {
    matches!(c, '\u{1F100}'..='\u{1F1FF}')
}

/// `word` folded: compatibility-decomposed, without combining marks, lower case, letters and
/// digits only.
pub fn fold(word: &str) -> String {
    // Lower-casing can yield characters that decompose further (`İ`), so decompose again.
    let lowered: String = word
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect();
    lowered
        .nfkd()
        .filter(|c| c.is_alphanumeric() && !is_combining_mark(*c) && !symbol_letter(*c))
        .collect()
}

/// Whether the folded word `folded` is an index word.
pub fn indexed(folded: &str) -> bool {
    let length = folded.chars().count();
    (MIN_TERM_CHARS..=MAX_WORD_CHARS).contains(&length) && !STOPWORDS.contains(&folded)
}

/// One word of a text: where it is (in characters of the text) and its folded form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub start: usize,
    pub end: usize,
    pub folded: String,
}

/// Every word of `text`, in order (index words or not).
pub fn words(text: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut start = 0;
    let mut count = 0;
    for c in text.chars() {
        if word_char(c) {
            if current.is_empty() {
                start = count;
            }
            current.push(c);
        } else if !current.is_empty() {
            out.push(Word {
                start,
                end: count,
                folded: fold(&current),
            });
            current.clear();
        }
        count += 1;
    }
    if !current.is_empty() {
        out.push(Word {
            start,
            end: count,
            folded: fold(&current),
        });
    }
    out
}

/// The index words of `text`, folded, in order (repeats kept).
pub fn index_words(text: &str) -> impl Iterator<Item = String> {
    words(text)
        .into_iter()
        .map(|word| word.folded)
        .filter(|folded| indexed(folded))
}

/// The terms of a query (see the module documentation).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Terms(Vec<String>);

impl Terms {
    /// The terms of `input`: its first [`MAX_QUERY_CHARS`] characters, index words only,
    /// distinct, at most [`MAX_TERMS`].
    pub fn parse(input: &str) -> Self {
        let head: String = input.chars().take(MAX_QUERY_CHARS).collect();
        let mut terms: Vec<String> = Vec::new();
        for word in index_words(&head) {
            if terms.len() == MAX_TERMS {
                break;
            }
            if !terms.contains(&word) {
                terms.push(word);
            }
        }
        Self(terms)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn as_slice(&self) -> &[String] {
        &self.0
    }

    /// The canonical spelling: the terms joined by single spaces (what a cache key holds).
    pub fn canonical(&self) -> String {
        self.0.join(" ")
    }

    /// Whether the folded word `word` starts with one of the terms.
    pub fn hits(&self, word: &str) -> bool {
        self.0.iter().any(|term| word.starts_with(term.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn words_are_folded_letters_and_digits() {
        let found: Vec<String> = words("Éclair, café-crème! 2024 ½ x_y")
            .into_iter()
            .map(|w| w.folded)
            .collect();
        assert_eq!(found, ["eclair", "cafe", "creme", "2024", "12", "x", "y"]);
        let positions: Vec<(usize, usize)> =
            words("ab  cd").iter().map(|w| (w.start, w.end)).collect();
        assert_eq!(positions, [(0, 2), (4, 6)]);
        assert_eq!(fold("ŒUVRE"), "œuvre");
        assert_eq!(fold("ＡＢＣ"), "abc");
    }

    #[test]
    fn index_words_skip_short_long_and_common_words() {
        let long = "x".repeat(MAX_WORD_CHARS + 1);
        let text = format!("The cat is on the mat with {long} catalogues");
        let found: Vec<String> = index_words(&text).collect();
        assert_eq!(found, ["cat", "mat", "catalogues"]);
        assert!(indexed(&"y".repeat(MAX_WORD_CHARS)));
    }

    #[test]
    fn terms_are_distinct_bounded_and_canonical() {
        let terms = Terms::parse("  Cat CAT cats, the dog; a +b -c* \"d\" (e) ~f");
        assert_eq!(terms.as_slice(), ["cat", "cats", "dog"]);
        assert_eq!(terms.canonical(), "cat cats dog");
        assert!(terms.hits("catalogue"));
        assert!(!terms.hits("ca"));
        let many = (0..20)
            .map(|i| format!("word{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(Terms::parse(&many).len(), MAX_TERMS);
        let late = format!("{} zebra", "a ".repeat(MAX_QUERY_CHARS));
        assert!(Terms::parse(&late).is_empty());
        assert!(Terms::parse("").is_empty());
        assert!(Terms::parse("a an of to").is_empty());
    }

    proptest! {
        /// Whatever the input, every term is letters and digits only, an index word, folded.
        #[test]
        fn terms_are_plain_index_words(input in ".{0,300}") {
            let terms = Terms::parse(&input);
            prop_assert!(terms.len() <= MAX_TERMS);
            for term in terms.as_slice() {
                prop_assert!(term.chars().all(char::is_alphanumeric));
                prop_assert!(indexed(term));
                prop_assert_eq!(&fold(term), term);
            }
        }
    }
}
