//! Exploit tests for the tenth security review, paths crate side (A12, A14, A15); the
//! storage ones on every backend.

use corlith_core::Error;
use corlith_db::Db;
use corlith_paths::schema::NO_LANGUAGE;
use corlith_paths::slug::{clean_alias, clean_segment, fit_alias};
use corlith_paths::store::{self, PathStore, RedirectWrite, StoredTarget};
use corlith_paths::{Reserved, SCHEMA, Status, canonicalise, encode, parse_target};

/// A15: cleaning kept letters and marks the resolver refuses as invisible (Hangul fillers,
/// variation selectors), so an item could get an alias nobody can reach. Every alias the
/// cleaner produces must be its own canonical form.
#[test]
fn a15_every_cleaned_alias_is_reachable() {
    for text in [
        "a\u{3164}b",
        "a\u{fe0f}",
        "\u{115f}x",
        "a\u{e0100}",
        "x\u{1160}y",
        "q\u{ffa0}",
        "\u{3164}",
        "caf\u{e9}\u{fe0f}/a\u{3164}b",
    ] {
        for transliterating in [false, true] {
            for cleaned in [
                clean_alias(text, transliterating).ok(),
                fit_alias(text, transliterating).ok(),
            ]
            .into_iter()
            .flatten()
            {
                assert_eq!(
                    canonicalise(&encode(&cleaned)),
                    Some(cleaned.clone()),
                    "A15: {text:?} cleaned to the unreachable alias {cleaned:?}"
                );
            }
            let segment = clean_segment(text, transliterating);
            assert!(
                !segment.chars().any(corlith_paths::canonical::is_forbidden),
                "A15: {text:?} cleaned to the segment {segment:?}"
            );
        }
    }
    // Letters around the refused characters are kept.
    assert_eq!(clean_alias("a\u{3164}b", false).as_deref(), Ok("/a-b"));
}

/// A14: `/.well-known/*` (and any first segment starting with a dot) belongs to the site
/// and to protocols that trust it (ACME HTTP-01, password managers): no alias or redirect may
/// take it.
#[test]
fn a14_dot_prefixed_first_segments_are_reserved() {
    let reserved = Reserved::from_routes(["/admin", "/login"]);
    for path in [
        "/.well-known/acme-challenge/x",
        "/.well-known/change-password",
        "/.well-known",
        "/.env",
        "/.git/config",
    ] {
        assert!(reserved.is_reserved(path), "A14: {path} is not reserved");
    }
    for path in ["/about", "/well-known", "/a/.b"] {
        assert!(!reserved.is_reserved(path), "{path}");
    }
}

async fn save(store: &PathStore, source: &str, target: &str) -> Result<store::Redirect, Error> {
    // As the kernel stores them: the source canonical, the target as `parse_target` spells it.
    let source = canonicalise(&encode(source)).expect("a canonical source");
    let target = match parse_target(target).expect("a target") {
        corlith_paths::Target::Internal(path) => StoredTarget::Path { path },
        other => panic!("not internal: {other:?}"),
    };
    let mut tx = store.db().begin_write().await.expect("tx");
    let saved = store::save_redirect(
        &mut tx,
        &RedirectWrite {
            id: None,
            langcode: NO_LANGUAGE.into(),
            source,
            target,
            status: Status::Moved,
        },
    )
    .await;
    match &saved {
        Ok(_) => tx.commit().await.expect("commit"),
        Err(_) => tx.rollback().await.expect("rollback"),
    }
    saved
}

/// A12: targets are stored encoded (`/a%5B1%5D`, `/caf%C3%A9`) but sources decoded, and the
/// chain check looked hops up by the encoded spelling, so a loop through such a source was
/// accepted and visitors bounced forever.
#[corlith_db::test]
async fn a12_loops_through_encoded_spellings_are_refused(db: Db) {
    db.migrate(SCHEMA).await.expect("paths schema");
    let store = PathStore::new(db);
    save(&store, "/a[1]", "/b").await.expect("a[1] → b");
    let looped = save(&store, "/b", "/a[1]").await;
    assert!(looped.is_err(), "A12: /b → /a[1] → /b was accepted");
    save(&store, "/b2", "/caf\u{e9}").await.expect("b2 → café");
    let looped = save(&store, "/caf\u{e9}", "/b2").await;
    assert!(looped.is_err(), "A12: /café → /b2 → /café was accepted");
}
