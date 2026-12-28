//! The frontend's unit tests format with the browser's English catalogues, written to
//! `frontend/src/test/catalogues/` by `cargo xtask catalogues` (this test with
//! `CORLITH_WRITE_CATALOGUES=1`). Without it, the test fails while a written file is stale.

use std::path::PathBuf;

use corlith_i18n::{ADMIN_PAGE_PREFIXES, Additions, PUBLIC_PAGE_PREFIXES, Scope, client_catalogue};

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

/// Pages that show none of what only some pages show get their wording without it (the
/// designer's alone is a good quarter of the administration's); nothing that is left refers to
/// what is gone.
#[test]
fn the_wording_of_some_pages_alone_can_be_left_out() {
    let lists = [
        (Scope::Admin, ADMIN_PAGE_PREFIXES),
        (Scope::Public, PUBLIC_PAGE_PREFIXES),
    ];
    for (language, (scope, prefixes)) in ["en", "fr"]
        .into_iter()
        .flat_map(|language| lists.map(|list| (language, list)))
    {
        let whole = client_catalogue(language, false, &Additions::default(), scope);
        let rest = whole.without(prefixes);
        assert_ne!(whole.hash, rest.hash);
        assert_eq!(whole.without(&["no-message-is-called-so"]), whole);
        let of = |json: &str| -> serde_json::Value { serde_json::from_str(json).expect("json") };
        let (whole, rest) = (of(&whole.json), of(&rest.json));
        assert_eq!(
            (&whole["lang"], &whole["rtl"]),
            (&rest["lang"], &rest["rtl"])
        );
        let gone = |id: &str| prefixes.iter().any(|prefix| id.starts_with(prefix));
        for prefix in prefixes {
            let mut ids = whole["m"].as_object().expect("messages").keys();
            assert!(ids.any(|id| id.starts_with(prefix)), "{language}: {prefix}");
        }
        for (id, message) in whole["m"].as_object().expect("messages") {
            let kept = (!gone(id)).then_some(message);
            assert_eq!(rest["m"].get(id), kept, "{id}");
        }
        for (id, message) in rest["m"].as_object().expect("messages") {
            for prefix in prefixes {
                let reference = format!("\"m\":\"{prefix}");
                assert!(
                    !message.to_string().contains(&reference),
                    "{language}: {id}"
                );
            }
        }
    }
}
