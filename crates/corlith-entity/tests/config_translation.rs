//! Configuration translation in the store, on every backend: overlays read with their
//! original in one query, applied by the one function, checked as configuration.

mod common;

use common::{fixture, name};
use corlith_db::Db;
use corlith_entity::{OVERLAY_PREFIX, overlay_document};
use serde_json::json;

#[corlith_db::test]
async fn documents_are_read_in_a_language(db: Db) {
    let fixture = fixture(db).await;
    let config = &fixture.config;
    config
        .set(
            &overlay_document("fr", "subtype.content.article"),
            &json!({ "texts": { "label": "Article (fr)", "fields.body.label": "Corps", "name": "pirate" } }),
        )
        .await
        .expect("overlay");
    let original = config
        .get("subtype.content.article")
        .await
        .expect("read")
        .expect("original");
    let shown = config
        .get_in("subtype.content.article", Some("fr"))
        .await
        .expect("read")
        .expect("shown");
    assert_eq!(shown["label"], "Article (fr)");
    assert_eq!(shown["fields"][0]["label"], "Corps");
    assert_eq!(
        shown["name"], original["name"],
        "only marked members change"
    );
    assert_eq!(
        shown["fields"].as_array().map(Vec::len),
        original["fields"].as_array().map(Vec::len)
    );
    // Another language, no language and a missing document.
    assert_eq!(
        config
            .get_in("subtype.content.article", Some("de"))
            .await
            .expect("read"),
        Some(original.clone())
    );
    assert_eq!(
        config
            .get_in("subtype.content.article", None)
            .await
            .expect("read"),
        Some(original.clone())
    );
    assert_eq!(
        config
            .get_in("subtype.content.nope", Some("fr"))
            .await
            .expect("read"),
        None
    );
    // Lists apply each document's own overlay.
    let listed = config
        .list_in("subtype.content.", Some("fr"))
        .await
        .expect("list");
    assert_eq!(listed["subtype.content.article"]["label"], "Article (fr)");
    assert_eq!(
        listed["subtype.content.page"]["label"],
        config
            .get("subtype.content.page")
            .await
            .expect("read")
            .expect("page")["label"]
    );
    assert!(!listed.keys().any(|key| key.starts_with(OVERLAY_PREFIX)));
    // Typed reads.
    let subtype = fixture
        .subtypes
        .get_in(&name("content"), &name("article"), Some("fr"))
        .await
        .expect("subtype");
    assert_eq!(subtype.label, "Article (fr)");
    assert_eq!(
        fixture
            .subtypes
            .get(&name("content"), &name("article"))
            .await
            .expect("subtype")
            .label,
        original["label"].as_str().expect("label")
    );
}

#[corlith_db::test]
async fn a_malformed_overlay_is_ignored(db: Db) {
    let fixture = fixture(db).await;
    let config = &fixture.config;
    let original = config
        .get("subtype.content.article")
        .await
        .expect("read")
        .expect("original");
    for overlay in [
        json!("not an object"),
        json!({ "texts": { "label": 3 } }),
        json!({ "texts": {}, "label": "x" }),
        json!({ "texts": { "label": "a\u{202e}b" } }),
    ] {
        config
            .set(&overlay_document("fr", "subtype.content.article"), &overlay)
            .await
            .expect("stored directly");
        assert_eq!(
            config
                .get_in("subtype.content.article", Some("fr"))
                .await
                .expect("read"),
            Some(original.clone()),
            "{overlay}"
        );
    }
}

#[corlith_db::test]
async fn overlays_are_checked_as_configuration(db: Db) {
    let fixture = fixture(db).await;
    let config = &fixture.config;
    let original = config
        .get("subtype.content.article")
        .await
        .expect("read")
        .expect("original");
    let name = overlay_document("fr", "subtype.content.article");
    assert!(
        config
            .overlay_problems(
                &name,
                &json!({ "texts": { "label": "Article" } }),
                Some(&original)
            )
            .is_empty()
    );
    for (data, against) in [
        (json!({ "texts": { "name": "x" } }), Some(&original)),
        (
            json!({ "texts": { "fields.body.field_type": "json" } }),
            Some(&original),
        ),
        (
            json!({ "texts": { "label": "x\u{2067}" } }),
            Some(&original),
        ),
        (json!({ "texts": { "label": "Article" } }), None),
    ] {
        assert!(
            !config.overlay_problems(&name, &data, against).is_empty(),
            "{data}"
        );
    }
    // The registered schema checks the shape on import (keys against the original are the
    // kernel's import check, which sees the originals as they will be stored).
    assert!(
        config
            .validate_document(&name, &json!({ "texts": { "label": "Article" } }), None)
            .is_empty()
    );
    assert!(
        !config
            .validate_document(&name, &json!({ "texts": [] }), None)
            .is_empty()
    );
    let dir = std::env::temp_dir().join(format!("corlith-overlay-{}", uuid::Uuid::now_v7()));
    config.export_to_dir(&dir).await.expect("export");
    std::fs::write(
        dir.join(format!("{name}.yml")),
        "texts:\n  label: \"a\\u202Eb\"\n",
    )
    .expect("written");
    let refused = config.import_from_dir(&dir).await;
    let _ = std::fs::remove_dir_all(&dir);
    assert!(refused.is_err());
    assert_eq!(config.get(&name).await.expect("read"), None);
}
