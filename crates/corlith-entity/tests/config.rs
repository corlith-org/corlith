mod common;

use std::path::PathBuf;

use common::migrate;
use corlith_core::Error;
use corlith_db::Db;
use corlith_entity::{ConfigStore, ImportSummary};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// A unique scratch directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("corlith-entity-test-{}", Uuid::now_v7())))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn store(db: Db) -> ConfigStore {
    migrate(&db).await;
    ConfigStore::new(db)
}

#[corlith_db::test]
async fn crud_and_prefix_listing(db: Db) {
    let config = store(db).await;
    assert_eq!(config.get("system.site").await.expect("get"), None);
    config
        .set("system.site", &json!({ "name": "Corlith" }))
        .await
        .expect("set");
    config.set("system.mail", &json!(1)).await.expect("set");
    config.set("systemic", &json!(true)).await.expect("set");
    config
        .set("system.site", &json!({ "name": "Renamed" }))
        .await
        .expect("overwrite");
    assert_eq!(
        config.get("system.site").await.expect("get"),
        Some(json!({ "name": "Renamed" }))
    );
    let listed: Vec<String> = config
        .list("system.")
        .await
        .expect("list")
        .into_keys()
        .collect();
    assert_eq!(listed, ["system.mail", "system.site"]);
    assert_eq!(config.list("").await.expect("list").len(), 3);
    assert!(
        config.list("%").await.expect("list").is_empty(),
        "no wildcards"
    );
    assert!(config.delete("system.mail").await.expect("delete"));
    assert!(!config.delete("system.mail").await.expect("delete again"));

    for bad in [
        "",
        "System",
        "a..b",
        "a.b-c",
        "../x",
        "x'; DROP TABLE config; --",
    ] {
        assert!(
            matches!(config.get(bad).await, Err(Error::Validation(_))),
            "{bad}"
        );
        assert!(matches!(
            config.set(bad, &json!(1)).await,
            Err(Error::Validation(_))
        ));
        assert!(matches!(
            config.delete(bad).await,
            Err(Error::Validation(_))
        ));
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Site {
    name: String,
    slogan: Option<String>,
}

#[corlith_db::test]
async fn typed_access(db: Db) {
    let config = store(db).await;
    let site = Site {
        name: "Corlith".into(),
        slogan: None,
    };
    config.set_as("system.site", &site).await.expect("set");
    assert_eq!(
        config.get_as::<Site>("system.site").await.expect("get"),
        Some(site)
    );
    assert_eq!(
        config.get_as::<Site>("system.none").await.expect("get"),
        None
    );
    config.set("system.bad", &json!([1])).await.expect("set");
    assert!(matches!(
        config.get_as::<Site>("system.bad").await,
        Err(Error::Config(message)) if message.contains("system.bad")
    ));
}

#[corlith_db::test]
async fn yaml_export_import_round_trip_with_dry_run(db: Db) {
    let config = store(db).await;
    let tricky = json!({
        "strings": ["yes", "no", "null", "~", "1.0", "", " padded ", "multi\nline", "émoji ✓", "#hash", "key: value"],
        "numbers": [0, -1, 1.5, 1.0e10, 9_007_199_254_740_993_i64],
        "nested": { "list": [{ "a": null }, true, false] },
    });
    config.set("system.tricky", &tricky).await.expect("set");
    config
        .set("system.site", &json!({ "name": "Corlith" }))
        .await
        .expect("set");
    config
        .set("subtype.content.page", &json!({ "label": "Page" }))
        .await
        .expect("set");

    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).expect("mkdir");
    std::fs::write(dir.0.join("stale.yml"), "old: true").expect("stale file");
    std::fs::write(dir.0.join("README.txt"), "not config").expect("other file");
    assert_eq!(config.export_to_dir(&dir.0).await.expect("export"), 3);
    assert!(dir.0.join("system.tricky.yml").exists());
    assert!(
        !dir.0.join("stale.yml").exists(),
        "stale exports are removed"
    );
    assert!(
        dir.0.join("README.txt").exists(),
        "other files are left alone"
    );

    // Nothing changed yet: the directory matches the store.
    assert!(config.diff_dir(&dir.0).await.expect("diff").is_empty());

    // Diverge the store, then preview and apply the import.
    config
        .set("system.site", &json!({ "name": "Changed" }))
        .await
        .expect("set");
    config.set("system.extra", &json!(1)).await.expect("set");
    config.delete("subtype.content.page").await.expect("delete");
    let expected = ImportSummary {
        created: vec!["subtype.content.page".into()],
        updated: vec!["system.site".into()],
        deleted: vec!["system.extra".into()],
        ..ImportSummary::default()
    };
    assert_eq!(config.diff_dir(&dir.0).await.expect("diff"), expected);
    assert_eq!(
        config.get("system.extra").await.expect("get"),
        Some(json!(1)),
        "dry run changes nothing"
    );
    assert_eq!(
        config.import_from_dir(&dir.0).await.expect("import"),
        expected
    );
    assert_eq!(
        config.get("system.tricky").await.expect("get"),
        Some(tricky)
    );
    assert_eq!(
        config.get("system.site").await.expect("get"),
        Some(json!({ "name": "Corlith" }))
    );
    assert_eq!(config.get("system.extra").await.expect("get"), None);
    assert!(config.diff_dir(&dir.0).await.expect("diff").is_empty());
}

#[corlith_db::test]
async fn bad_import_directories_change_nothing(db: Db) {
    let config = store(db).await;
    config
        .set("system.site", &json!({ "name": "Keep" }))
        .await
        .expect("set");

    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).expect("mkdir");
    std::fs::write(dir.0.join("system.new.yml"), "fine: 1").expect("write");
    std::fs::write(dir.0.join("system.broken.yml"), "a: [unclosed").expect("write");
    assert!(matches!(
        config.import_from_dir(&dir.0).await,
        Err(Error::Validation(errors)) if !errors.get("system.broken").is_empty()
    ));
    std::fs::remove_file(dir.0.join("system.broken.yml")).expect("rm");
    std::fs::write(dir.0.join("Bad Name.yml"), "x: 1").expect("write");
    assert!(matches!(
        config.diff_dir(&dir.0).await,
        Err(Error::Validation(_))
    ));
    assert_eq!(config.list("").await.expect("list").len(), 1);
    assert_eq!(config.get("system.new").await.expect("get"), None);

    let missing = dir.0.join("does-not-exist");
    assert!(matches!(
        config.import_from_dir(&missing).await,
        Err(Error::Storage(_))
    ));

    // Exporting into a path that is a file fails cleanly.
    let file = dir.0.join("system.new.yml");
    assert!(matches!(
        config.export_to_dir(&file).await,
        Err(Error::Storage(_))
    ));
}

fn write_yaml(dir: &std::path::Path, name: &str, value: &serde_json::Value) {
    std::fs::write(
        dir.join(format!("{name}.yml")),
        serde_yaml_ng::to_string(value).expect("yaml"),
    )
    .expect("write");
}

#[corlith_db::test]
async fn import_validates_subtypes_like_the_subtype_store(db: Db) {
    let f = common::fixture(db).await;
    let dir = TempDir::new();
    f.config.export_to_dir(&dir.0).await.expect("export");

    // Several bad documents: every one is reported, keyed by file.
    write_yaml(
        &dir.0,
        "subtype.content.broken",
        &json!({ "entity_type": "content", "name": "broken", "label": "", "fields": [
            { "name": "x", "label": "X", "field_type": "hologram" }
        ]}),
    );
    write_yaml(
        &dir.0,
        "subtype.content.misfiled",
        &json!({ "entity_type": "content", "name": "elsewhere", "label": "M" }),
    );
    write_yaml(&dir.0, "subtype.content.junk", &json!({ "label": 5 }));
    let mut article = serde_json::to_value(common::article()).expect("json");
    article["fields"][2]["field_type"] = json!("text"); // rating: integer -> text
    write_yaml(&dir.0, "subtype.content.article", &article);
    std::fs::write(dir.0.join("system.bad.yml"), "a: [unclosed").expect("write");

    let before = f.config.list("").await.expect("list");
    for result in [
        f.config.diff_dir(&dir.0).await,
        f.config.import_from_dir(&dir.0).await,
    ] {
        let Err(Error::Validation(errors)) = result else {
            panic!("expected validation errors, got {result:?}");
        };
        let broken = errors.get("subtype.content.broken");
        assert!(broken.iter().any(|m| m == "label: is required"), "{errors}");
        assert!(
            broken
                .iter()
                .any(|m| m.contains("fields.x.field_type: unknown field type")),
            "{errors}"
        );
        assert!(
            errors.get("subtype.content.misfiled")[0].starts_with("name: "),
            "{errors}"
        );
        assert!(
            errors.get("subtype.content.junk")[0].contains("is not a subtype"),
            "{errors}"
        );
        assert!(
            errors.get("subtype.content.article")[0].contains("cannot change"),
            "{errors}"
        );
        assert!(
            errors.get("system.bad")[0].contains("invalid YAML"),
            "{errors}"
        );
        assert_eq!(errors.iter().count(), 5);
    }
    assert_eq!(
        f.config.list("").await.expect("list"),
        before,
        "atomic: nothing changed"
    );
}

#[corlith_db::test]
async fn import_applies_subtype_side_effects_and_events(db: Db) {
    use corlith_entity::{FieldHook, SubtypeHook};

    let f = common::fixture(db).await;
    let entity = f
        .create("content", "page", "p", json!({ "body": "keep?" }))
        .await;
    let dir = TempDir::new();
    f.config.export_to_dir(&dir.0).await.expect("export");

    // Deleting a subtype that still has entities is refused, in the dry run too.
    std::fs::remove_file(dir.0.join("subtype.content.page.yml")).expect("rm");
    for result in [
        f.config.diff_dir(&dir.0).await,
        f.config.import_from_dir(&dir.0).await,
    ] {
        assert!(matches!(
            result,
            Err(Error::Validation(errors)) if errors.get("subtype.content.page")[0].contains("still has entities")
        ));
    }

    // Dropping a field strips its values; new subtypes are created; events fire after commit.
    let created = f.record(SubtypeHook::Created.name());
    let updated = f.record(SubtypeHook::Updated.name());
    let deleted = f.record(SubtypeHook::Deleted.name());
    let field_deleted = f.record(FieldHook::Deleted.name());
    write_yaml(
        &dir.0,
        "subtype.content.page",
        &json!({ "entity_type": "content", "name": "page", "label": "Page" }),
    );
    write_yaml(
        &dir.0,
        "subtype.content.event",
        &json!({ "entity_type": "content", "name": "event", "label": "Event" }),
    );
    std::fs::remove_file(dir.0.join("subtype.term.tags.yml")).expect("rm");
    let summary = f.config.import_from_dir(&dir.0).await.expect("import");
    assert_eq!(summary.created, ["subtype.content.event"]);
    assert_eq!(summary.updated, ["subtype.content.page"]);
    assert_eq!(summary.deleted, ["subtype.term.tags"]);
    assert!(
        f.entities
            .get(entity.id)
            .await
            .expect("found")
            .fields
            .is_empty()
    );
    assert_eq!(
        created.lock().expect("lock")[0]["subtype"]["name"],
        json!("event")
    );
    assert_eq!(
        updated.lock().expect("lock")[0]["original"]["fields"][0]["name"],
        json!("body")
    );
    assert_eq!(
        deleted.lock().expect("lock")[0]["subtype"]["name"],
        json!("tags")
    );
    assert_eq!(
        field_deleted.lock().expect("lock")[0]["field"]["name"],
        json!("body")
    );
}

#[corlith_db::test]
async fn custom_schemas_validate_their_documents(db: Db) {
    use corlith_core::ValidationErrors;
    use corlith_entity::ConfigSchema;

    #[derive(Debug)]
    struct SiteSchema;
    impl ConfigSchema for SiteSchema {
        fn prefix(&self) -> &str {
            "system.site"
        }
        fn validate(
            &self,
            _name: &str,
            data: &serde_json::Value,
            current: Option<&serde_json::Value>,
        ) -> ValidationErrors {
            let mut errors = ValidationErrors::new();
            if !data["name"].is_string() {
                errors.add("name", "must be a string");
            }
            if current.is_some_and(|current| current["locked"] == json!(true)) {
                errors.add("", "is locked");
            }
            errors
        }
        fn rename_subtype(
            &self,
            _name: &str,
            _data: &serde_json::Value,
            _rename: &corlith_entity::SubtypeRename,
        ) -> Option<(String, serde_json::Value)> {
            None
        }
        fn translatable(
            &self,
            _name: &str,
            _data: &serde_json::Value,
        ) -> Vec<corlith_entity::TranslatableText> {
            Vec::new()
        }
    }
    let config = store(db).await;
    config.register_schema(std::sync::Arc::new(SiteSchema));
    config
        .set("system.site", &json!({ "name": "A", "locked": true }))
        .await
        .expect("set");
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).expect("mkdir");
    write_yaml(&dir.0, "system.site", &json!({ "name": 5 }));
    write_yaml(&dir.0, "system.other", &json!({ "name": 5 }));
    let Err(Error::Validation(errors)) = config.import_from_dir(&dir.0).await else {
        panic!("expected errors");
    };
    assert_eq!(
        errors.get("system.site"),
        ["is locked", "name: must be a string"]
    );
    assert!(errors.get("system.other").is_empty(), "outside the prefix");
    assert!(
        config
            .validate_document("system.other", &json!(1), None)
            .is_empty()
    );
}
