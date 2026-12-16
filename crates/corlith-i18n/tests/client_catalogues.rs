//! The frontend's unit tests format with the browser's English catalogues, written to
//! `frontend/src/test/catalogues/` by `cargo xtask catalogues` (this test with
//! `CORLITH_WRITE_CATALOGUES=1`). Without it, the test fails while a written file is stale.

use std::path::PathBuf;

use corlith_i18n::{Additions, Scope, client_catalogue};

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
