//! The frontend's unit tests format with the browser's English catalogues, written to
//! `frontend/src/test/catalogues/` by `cargo xtask catalogues` (this test with
//! `CORLITH_WRITE_CATALOGUES=1`). Without it, the test fails while a written file is stale.

use std::path::PathBuf;

use corlith_i18n::{Additions, DESIGNER_PREFIX, Scope, client_catalogue};

fn written(scope: Scope) -> (PathBuf, String) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../frontend/src/test/catalogues")
        .join(format!("en.{}.json", scope.as_str()));
    let catalogue = client_catalogue("en", false, &Additions::default(), scope);
    let value: serde_json::Value = serde_json::from_str(&catalogue.json).expect("json");
    let mut text = serde_json::to_string_pretty(&value).expect("pretty");
    text.push('\n');
    (path, text)
}

#[test]
fn the_frontends_test_catalogues_are_current() {
    let write = std::env::var_os("CORLITH_WRITE_CATALOGUES").is_some();
    for scope in [Scope::Public, Scope::Admin] {
        let (path, text) = written(scope);
        if write {
            std::fs::write(&path, &text).expect("write the catalogue");
            continue;
        }
        let current = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert!(
            current == text,
            "{} is stale: run `cargo xtask catalogues`",
            path.display()
        );
    }
}

/// The administration's pages but the designer's get their wording without the designer's, a good
/// quarter of the whole; nothing that is left refers to what is gone.
#[test]
fn the_designers_wording_can_be_left_out() {
    for language in ["en", "fr"] {
        let whole = client_catalogue(language, false, &Additions::default(), Scope::Admin);
        let rest = whole.without(DESIGNER_PREFIX);
        assert!(whole.json.contains(DESIGNER_PREFIX));
        assert!(!rest.json.contains(DESIGNER_PREFIX), "{language}");
        assert_ne!(whole.hash, rest.hash);
        assert_eq!(whole.without("no-message-is-called-so"), whole);
        let of = |json: &str| -> serde_json::Value { serde_json::from_str(json).expect("json") };
        let (whole, rest) = (of(&whole.json), of(&rest.json));
        assert_eq!(
            (&whole["lang"], &whole["rtl"]),
            (&rest["lang"], &rest["rtl"])
        );
        for (id, message) in whole["m"].as_object().expect("messages") {
            let kept = (!id.starts_with(DESIGNER_PREFIX)).then_some(message);
            assert_eq!(rest["m"].get(id), kept, "{id}");
        }
    }
}
