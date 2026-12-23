//! The words the frontend shows around a plugin's own: sent with each document rather than in the
//! browser's catalogue, which every page loads.

use corlith_core::Message;
use serde_json::{Map, Value};

/// Each word's name and the variables it has, which the frontend fills in: they are sent as
/// `{name}`.
const WORDS: &[(&str, &[&str])] = &[
    ("unsupported", &[]),
    ("table", &[]),
    ("no-rows", &[]),
    ("filter", &[]),
    ("filtered", &["shown", "total"]),
    ("actions", &[]),
    ("choose-row", &["row"]),
    ("choose-all", &[]),
    ("bulk", &[]),
    ("row-action", &["action", "row"]),
    ("more", &[]),
    ("more-filters", &[]),
    ("cancel", &[]),
    ("form-blocked", &[]),
    ("secret-title", &[]),
    ("secret-body", &[]),
    ("select", &[]),
    ("submit", &[]),
    ("problem", &[]),
    ("trap", &[]),
    ("conditional", &[]),
    ("step", &["step", "steps"]),
    ("next", &[]),
    ("previous", &[]),
    ("total-later", &[]),
    ("total-unknown", &[]),
    ("file-one", &["size", "types"]),
    ("file-many", &["files", "size", "types"]),
    ("file-too-large", &["size"]),
    ("file-too-many", &["files"]),
    ("stars", &["value", "max"]),
    ("reviews", &["count"]),
    ("signature-type", &[]),
    ("signature-draw", &[]),
    ("signature-by-typing", &[]),
    ("signature-by-drawing", &[]),
    ("signature-clear", &[]),
    ("item-id", &[]),
    ("entry", &["number"]),
    ("entry-add", &[]),
    ("entry-remove", &["number"]),
    ("entry-optional", &[]),
    ("chart-data", &[]),
    ("chart-label", &[]),
    ("gallery-open", &["picture"]),
    ("gallery-place", &["number", "total"]),
    ("gallery-previous", &[]),
    ("gallery-next", &[]),
    ("close", &[]),
    ("dismiss", &[]),
    ("video-play", &["title"]),
    ("video-at", &["title", "host"]),
    ("map", &[]),
    ("copy", &[]),
    ("copied", &[]),
    ("copy-failed", &[]),
    ("countdown", &["days", "hours", "minutes", "seconds"]),
    ("until", &[]),
    ("calendar", &["day"]),
    ("calendar-empty", &[]),
    ("page", &["page"]),
    ("page-of", &["page", "pages"]),
    ("pages", &[]),
    ("page-previous", &[]),
    ("page-next", &[]),
    ("slides", &[]),
    ("slide", &[]),
    ("slides-place", &["number", "total"]),
    ("slides-choose", &["number"]),
    ("slides-previous", &[]),
    ("slides-next", &[]),
    ("slides-pause", &[]),
    ("slides-play", &[]),
    ("pdf-save", &[]),
    ("audio-speed", &[]),
    ("audio-chapters", &[]),
    ("transcript", &[]),
    ("compare-before", &[]),
    ("compare-after", &[]),
    ("compare-share", &["share"]),
    ("map-of", &["title"]),
    ("pictures-more", &["shown", "total"]),
    ("schedule-empty", &[]),
    ("move", &[]),
    ("move-starts", &[]),
    ("move-ends", &[]),
    ("move-lane", &[]),
    ("lane-none", &[]),
    ("level-info", &[]),
    ("level-success", &[]),
    ("level-warning", &[]),
    ("level-error", &[]),
    ("grid-row", &[]),
    ("grid-problem", &[]),
    ("update-failed", &[]),
    ("masked", &["mask"]),
    ("colour-choose", &[]),
    ("account-id", &[]),
    ("connection", &["name"]),
    ("opens-beside", &[]),
    ("search-choose", &[]),
    ("search-found", &["count"]),
    ("search-many", &["count"]),
    ("typed", &["count"]),
    ("typed-of", &["count", "max"]),
    ("mail-suggest", &["address"]),
    ("mail-take", &["address"]),
];

/// `document` with the words shown around it: for a document drawn beside a page, such as a card
/// or a panel of the administration.
pub fn with_words(mut document: Value) -> Value {
    if let Value::Object(document) = &mut document {
        document.insert("words".into(), current());
    }
    document
}

/// The words in the language of the request.
pub(super) fn current() -> Value {
    let messages = corlith_i18n::current();
    let words: Map<String, Value> = WORDS
        .iter()
        .map(|(name, variables)| {
            let mut message = Message::new(format!("document-{name}"));
            for variable in *variables {
                message
                    .args
                    .insert((*variable).to_owned(), format!("{{{variable}}}").into());
            }
            ((*name).to_owned(), messages.format(&message).into())
        })
        .collect();
    Value::Object(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Every word exists, and the frontend's unit tests show the same ones: written to
    /// `frontend/src/test/catalogues/en.document.json` with `CORLITH_WRITE_CATALOGUES=1`.
    #[test]
    fn every_word_is_in_english_and_in_the_frontends_tests() {
        let words = current();
        for (name, variables) in WORDS {
            let text = words[*name].as_str().expect("a word is text");
            assert!(!text.starts_with("document-"), "{name}: {text}");
            for variable in *variables {
                assert!(text.contains(&format!("{{{variable}}}")), "{name}: {text}");
            }
        }
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../frontend/src/test/catalogues/en.document.json");
        let mut text = serde_json::to_string_pretty(&words).expect("words are JSON");
        text.push('\n');
        if std::env::var_os("CORLITH_WRITE_CATALOGUES").is_some() {
            std::fs::write(&path, &text).expect("write the words");
        }
        let written = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            written.replace("\r\n", "\n"),
            text,
            "stale: run this test with CORLITH_WRITE_CATALOGUES=1"
        );
    }
}
