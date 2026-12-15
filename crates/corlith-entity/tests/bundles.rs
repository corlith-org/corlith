mod common;

use common::{article, bare, fixture, name, page};
use corlith_core::{Error, ValidationErrors};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait};
use corlith_entity::{Bundle, Cardinality, FieldDefinition, RevisionMeta};
use serde_json::json;

fn validation<T: std::fmt::Debug>(result: corlith_core::Result<T>) -> ValidationErrors {
    match result {
        Err(Error::Validation(errors)) => errors,
        other => panic!("expected validation errors, got {other:?}"),
    }
}

fn text_field(field: &str) -> FieldDefinition {
    FieldDefinition::new(name(field), field, name("text"))
}

#[corlith_db::test]
async fn create_get_list_and_store_as_config(db: Db) {
    let f = bare(db).await;
    let created = f.bundles.create(article()).await.expect("created");
    assert_eq!(created, article());
    f.bundles.create(page()).await.expect("created");
    f.bundles.create(common::tags()).await.expect("created");

    let fetched = f
        .bundles
        .get(&name("content"), &name("article"))
        .await
        .expect("found");
    assert_eq!(fetched, article());
    let names: Vec<String> = f
        .bundles
        .list(&name("content"))
        .await
        .expect("list")
        .into_iter()
        .map(|bundle| bundle.name.to_string())
        .collect();
    assert_eq!(names, ["article", "page"]);
    assert_eq!(f.bundles.list_all().await.expect("list").len(), 3);
    assert!(
        f.bundles
            .list(&name("media"))
            .await
            .expect("list")
            .is_empty()
    );

    // Structure is plain config, so it exports with everything else.
    let stored = f
        .config
        .get("bundle.content.article")
        .await
        .expect("get")
        .expect("present");
    assert_eq!(stored["fields"][0]["name"], json!("body"));

    assert!(matches!(
        f.bundles.create(page()).await,
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        f.bundles.get(&name("content"), &name("missing")).await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn bundle_validation(db: Db) {
    let f = bare(db).await;
    let bad = Bundle::new(name("nonsense"), name("x"), " ")
        .with_field(text_field("dup"))
        .with_field(text_field("dup"))
        .with_field(FieldDefinition::new(name("blank"), "", name("text")))
        .with_field(FieldDefinition::new(
            name("mystery"),
            "Mystery",
            name("hologram"),
        ))
        .with_field(text_field("short").settings(json!({ "max_length": 0 })))
        .with_field(
            FieldDefinition::new(name("ref"), "Ref", name("entity_reference"))
                .settings(json!({ "target_type": "spaceship" })),
        )
        .with_field(FieldDefinition::new(
            name("noref"),
            "No ref",
            name("entity_reference"),
        ));
    let errors = validation(f.bundles.create(bad).await);
    assert_eq!(
        errors.get("entity_type"),
        ["unknown entity type `nonsense`"]
    );
    assert_eq!(errors.get("label"), ["is required"]);
    assert_eq!(errors.get("fields.dup"), ["duplicate field name"]);
    assert_eq!(errors.get("fields.blank.label"), ["is required"]);
    assert_eq!(
        errors.get("fields.mystery.field_type"),
        ["unknown field type `hologram`"]
    );
    assert_eq!(
        errors.get("fields.short.settings"),
        ["max_length must be at least 1"]
    );
    assert_eq!(
        errors.get("fields.ref.settings"),
        ["unknown target entity type `spaceship`"]
    );
    assert_eq!(
        errors.get("fields.noref.settings"),
        ["target_type is required"]
    );
    assert!(f.bundles.list_all().await.expect("list").is_empty());
}

#[corlith_db::test]
async fn field_operations(db: Db) {
    let f = bare(db).await;
    let (content, page_name) = (name("content"), name("page"));
    f.bundles.create(page()).await.expect("created");

    let bundle = f
        .bundles
        .add_field(&content, &page_name, text_field("subtitle"))
        .await
        .expect("added");
    assert_eq!(bundle.fields.len(), 2);
    assert!(
        f.bundles
            .add_field(&content, &page_name, text_field("subtitle"))
            .await
            .is_err_and(|e| matches!(e, Error::Validation(_)))
    );

    let updated = f
        .bundles
        .update_field(
            &content,
            &page_name,
            text_field("subtitle")
                .required(true)
                .cardinality(Cardinality::Unlimited)
                .settings(json!({ "max_length": 5 })),
        )
        .await
        .expect("updated");
    let subtitle = updated.field("subtitle").expect("present");
    assert!(subtitle.required);
    assert_eq!(subtitle.cardinality, Cardinality::Unlimited);

    let retyped = f
        .bundles
        .update_field(
            &content,
            &page_name,
            FieldDefinition::new(name("subtitle"), "Subtitle", name("integer")),
        )
        .await;
    assert!(
        !validation(retyped)
            .get("fields.subtitle.field_type")
            .is_empty()
    );
    assert!(matches!(
        f.bundles
            .update_field(&content, &page_name, text_field("ghost"))
            .await,
        Err(Error::NotFound(_))
    ));

    let reordered = f
        .bundles
        .reorder_fields(&content, &page_name, &[name("subtitle"), name("body")])
        .await
        .expect("reordered");
    let order: Vec<&str> = reordered
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .collect();
    assert_eq!(order, ["subtitle", "body"]);
    for bad in [
        vec![name("body")],
        vec![name("body"), name("body")],
        vec![name("body"), name("subtitle"), name("ghost")],
        vec![name("body"), name("ghost")],
    ] {
        let errors = validation(f.bundles.reorder_fields(&content, &page_name, &bad).await);
        assert!(!errors.get("fields").is_empty());
    }

    let removed = f
        .bundles
        .remove_field(&content, &page_name, &name("subtitle"))
        .await
        .expect("removed");
    assert!(removed.field("subtitle").is_none());
    assert!(matches!(
        f.bundles
            .remove_field(&content, &page_name, &name("subtitle"))
            .await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        f.bundles
            .add_field(&content, &name("ghost"), text_field("x"))
            .await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn removing_a_field_strips_its_values_from_entities(db: Db) {
    let f = fixture(db).await;
    let entity = f
        .create(
            "content",
            "article",
            "With subtitle",
            json!({ "body": "b", "subtitle": "s" }),
        )
        .await;
    let other = f
        .create("content", "page", "Page", json!({ "body": "b" }))
        .await;
    f.bundles
        .remove_field(&name("content"), &name("article"), &name("subtitle"))
        .await
        .expect("removed");
    let reloaded = f.entities.get(entity.id).await.expect("found");
    assert!(!reloaded.fields.contains_key("subtitle"));
    assert_eq!(reloaded.fields["body"], json!("b"));
    assert_eq!(f.entities.get(other.id).await.expect("found"), other);
    // The entity stays saveable, and history still has the old value.
    f.entities
        .update(
            entity.id,
            entity.revision_id,
            reloaded.data(),
            RevisionMeta::default(),
        )
        .await
        .expect("still valid");
    let revision = f
        .entities
        .get_revision(entity.revision_id)
        .await
        .expect("revision");
    assert_eq!(revision.fields["subtitle"], json!("s"));
}

#[corlith_db::test]
async fn update_replaces_metadata_and_fields(db: Db) {
    let f = fixture(db).await;
    let entity = f
        .create("content", "page", "Page", json!({ "body": "b" }))
        .await;
    let mut next = page();
    next.label = "Basic page".into();
    next.description = "Static content".into();
    next.fields = vec![text_field("summary")];
    let updated = f.bundles.update(next.clone()).await.expect("updated");
    assert_eq!(updated, next);
    assert_eq!(
        f.bundles
            .get(&name("content"), &name("page"))
            .await
            .expect("found"),
        next
    );
    assert!(
        f.entities
            .get(entity.id)
            .await
            .expect("found")
            .fields
            .is_empty()
    );

    let mut invalid = page();
    invalid.label = String::new();
    assert!(
        !validation(f.bundles.update(invalid).await)
            .get("label")
            .is_empty()
    );
    assert!(matches!(
        f.bundles
            .update(Bundle::new(name("content"), name("ghost"), "Ghost"))
            .await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn delete_refuses_bundles_in_use(db: Db) {
    let f = fixture(db).await;
    let (content, page_name) = (name("content"), name("page"));
    let entity = f.create("content", "page", "Page", json!({})).await;
    assert!(matches!(
        f.bundles.delete(&content, &page_name).await,
        Err(Error::Conflict(message)) if message.contains("still has entities")
    ));
    f.entities.delete(entity.id).await.expect("deleted");
    f.bundles
        .delete(&content, &page_name)
        .await
        .expect("deleted");
    assert!(matches!(
        f.bundles.delete(&content, &page_name).await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn malformed_bundle_config_is_a_config_error(db: Db) {
    let f = bare(db).await;
    f.config
        .set("bundle.content.broken", &json!({ "label": 5 }))
        .await
        .expect("set");
    let (content, broken) = (name("content"), name("broken"));
    assert!(matches!(
        f.bundles.get(&content, &broken).await,
        Err(Error::Config(_))
    ));
    assert!(matches!(
        f.bundles.list(&content).await,
        Err(Error::Config(_))
    ));
    assert!(matches!(
        f.bundles
            .add_field(&content, &broken, text_field("x"))
            .await,
        Err(Error::Config(_))
    ));
}

#[corlith_db::test]
async fn bundle_delete_cannot_race_a_create(db: Db) {
    use corlith_core::handler_fn;
    use corlith_entity::EntityHook;
    use serde_json::Value;

    // Deterministic interleaving: the bundle is deleted after the create validated against
    // it but before the create writes.
    let f = fixture(db).await;
    let bundles = f.bundles.clone();
    f.hooks.register(
        EntityHook::Validate.for_bundle(&name("content"), &name("page")),
        "racer",
        0,
        handler_fn(move |_: Value| {
            let bundles = bundles.clone();
            async move {
                bundles.delete(&name("content"), &name("page")).await?;
                Ok(json!({}))
            }
        }),
    );
    let result = f.try_create("content", "page", "orphan?", json!({})).await;
    assert_eq!(
        validation(result).get("bundle"),
        ["unknown bundle `content.page`"]
    );
    let orphans = common::count(&f.db, "entities", Some(Expr::col("bundle").eq("page"))).await;
    assert_eq!(orphans, 0);
    f.hooks.remove_provider("racer");

    // Truly concurrent tasks: whatever the interleaving, a deleted bundle has no entities.
    for round in 0..8 {
        let bundle_name = name(&format!("race{round}"));
        f.bundles
            .create(Bundle::new(name("content"), bundle_name.clone(), "Race"))
            .await
            .expect("bundle");
        let mut creates = Vec::new();
        for index in 0..6 {
            let entities = f.entities.clone();
            let bundle_name = bundle_name.clone();
            creates.push(tokio::spawn(async move {
                entities
                    .create(
                        corlith_entity::NewEntity::new(
                            name("content"),
                            bundle_name,
                            corlith_entity::EntityData::new(format!("e{index}")),
                        ),
                        RevisionMeta::default(),
                    )
                    .await
                    .is_ok()
            }));
        }
        let store = f.bundles.clone();
        let target = bundle_name.clone();
        let deleted = tokio::spawn(async move { store.delete(&name("content"), &target).await });
        let deleted = deleted.await.expect("task").is_ok();
        let mut created = 0;
        for task in creates {
            created += i64::from(task.await.expect("task"));
        }
        let stored = common::count(
            &f.db,
            "entities",
            Some(Expr::col("bundle").eq(bundle_name.as_str())),
        )
        .await;
        assert_eq!(stored, created);
        if deleted {
            assert_eq!(stored, 0, "round {round}: deleted bundle kept entities");
        }
    }
}

#[corlith_db::test]
async fn rename_moves_config_entities_and_references_atomically(db: Db) {
    use corlith_entity::{BundleHook, EntityQuery};

    let f = fixture(db).await;
    let renamed_events =
        f.record(&BundleHook::Renamed.for_bundle(&name("content"), &name("article")));
    let updated_events = f.record(BundleHook::Updated.name());
    let target = f.article("target").await;
    let referrer = f
        .create(
            "content",
            "article",
            "ref",
            json!({ "body": "b", "related": [target.id.to_string()] }),
        )
        .await;

    let renamed = f
        .bundles
        .rename(&name("content"), &name("article"), name("story"))
        .await
        .expect("renamed");
    assert_eq!(renamed.name.as_str(), "story");
    assert_eq!(renamed.label, "Article", "the label is unchanged");
    // The bundle's own self-reference follows the rename.
    assert_eq!(
        renamed.field("related").expect("field").settings["target_bundles"],
        json!(["story"])
    );
    assert!(
        f.config
            .get("bundle.content.article")
            .await
            .expect("get")
            .is_none()
    );
    assert!(
        f.config
            .get("bundle.content.story")
            .await
            .expect("get")
            .is_some()
    );
    let moved = f.entities.get(referrer.id).await.expect("found");
    assert_eq!(moved.bundle.as_str(), "story");
    assert_eq!(
        f.entities
            .query(&EntityQuery::new(name("content")).bundle(name("story")))
            .await
            .expect("query")
            .total,
        2
    );
    // History is intact and entities stay valid under the new name.
    assert_eq!(
        f.entities.revisions(referrer.id).await.expect("revs").len(),
        1
    );
    f.entities
        .update(
            moved.id,
            moved.revision_id,
            moved.data(),
            RevisionMeta::default(),
        )
        .await
        .expect("still valid, references included");

    let events = renamed_events.lock().expect("lock").clone();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["original"]["name"], json!("article"));
    assert_eq!(events[0]["bundle"]["name"], json!("story"));
    assert!(
        updated_events.lock().expect("lock").is_empty(),
        "no other bundle pointed at it"
    );

    // Other bundles that target the old name are rewritten too.
    f.bundles
        .create(
            Bundle::new(name("content"), name("digest"), "Digest").with_field(
                FieldDefinition::new(name("pick"), "Pick", name("entity_reference")).settings(
                    json!({ "target_type": "content", "target_bundles": ["story", "page"] }),
                ),
            ),
        )
        .await
        .expect("digest");
    f.bundles
        .rename(&name("content"), &name("story"), name("news"))
        .await
        .expect("renamed again");
    let digest = f
        .bundles
        .get(&name("content"), &name("digest"))
        .await
        .expect("digest");
    assert_eq!(
        digest.field("pick").expect("pick").settings["target_bundles"],
        json!(["news", "page"])
    );
    assert_eq!(updated_events.lock().expect("lock").len(), 1);

    // Refusals change nothing.
    assert!(matches!(
        f.bundles
            .rename(&name("content"), &name("news"), name("page"))
            .await,
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        f.bundles
            .rename(&name("content"), &name("news"), name("news"))
            .await,
        Err(Error::Validation(_))
    ));
    assert!(matches!(
        f.bundles
            .rename(&name("content"), &name("ghost"), name("spirit"))
            .await,
        Err(Error::NotFound(_))
    ));
    assert_eq!(
        f.entities
            .get(referrer.id)
            .await
            .expect("found")
            .bundle
            .as_str(),
        "news"
    );
}

#[corlith_db::test]
async fn bundle_and_field_events_fire_after_commit(db: Db) {
    use corlith_entity::{BundleHook, FieldHook};

    let f = bare(db).await;
    let created = f.record(BundleHook::Created.name());
    let updated = f.record(&BundleHook::Updated.for_type(&name("content")));
    let deleted = f.record(&BundleHook::Deleted.for_bundle(&name("content"), &name("page")));
    let field_created = f.record(&FieldHook::Created.for_bundle(&name("content"), &name("page")));
    let field_updated = f.record(FieldHook::Updated.name());
    let field_deleted = f.record(&FieldHook::Deleted.for_type(&name("content")));

    f.bundles.create(page()).await.expect("created");
    assert_eq!(
        created.lock().expect("lock")[0]["bundle"]["name"],
        json!("page")
    );
    assert_eq!(created.lock().expect("lock")[0]["original"], json!(null));
    assert_eq!(
        field_created.lock().expect("lock")[0]["field"]["name"],
        json!("body")
    );

    let (content, page_name) = (name("content"), name("page"));
    f.bundles
        .add_field(&content, &page_name, text_field("subtitle"))
        .await
        .expect("added");
    f.bundles
        .update_field(&content, &page_name, text_field("subtitle").required(true))
        .await
        .expect("changed");
    f.bundles
        .reorder_fields(&content, &page_name, &[name("subtitle"), name("body")])
        .await
        .expect("reordered");
    f.bundles
        .remove_field(&content, &page_name, &name("subtitle"))
        .await
        .expect("removed");
    let updated = updated.lock().expect("lock").clone();
    assert_eq!(updated.len(), 4);
    assert_eq!(
        updated[0]["original"]["fields"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        updated[0]["bundle"]["fields"].as_array().map(Vec::len),
        Some(2)
    );
    let field_created = field_created.lock().expect("lock").clone();
    assert_eq!(field_created.len(), 2);
    assert_eq!(field_created[1]["entity_type"], json!("content"));
    assert_eq!(field_created[1]["bundle"], json!("page"));
    let field_updated = field_updated.lock().expect("lock").clone();
    assert_eq!(field_updated.len(), 1, "reordering is not a field change");
    assert_eq!(field_updated[0]["field"]["required"], json!(true));
    assert_eq!(field_updated[0]["original"]["required"], json!(false));
    assert_eq!(
        field_deleted.lock().expect("lock")[0]["field"]["name"],
        json!("subtitle")
    );

    f.bundles
        .delete(&content, &page_name)
        .await
        .expect("deleted");
    let deleted = deleted.lock().expect("lock").clone();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0]["bundle"]["name"], json!("page"));
    assert_eq!(field_deleted.lock().expect("lock").len(), 2);

    // A refused change fires nothing.
    let before = created.lock().expect("lock").len();
    assert!(
        f.bundles
            .create(Bundle::new(name("nope"), name("x"), "X"))
            .await
            .is_err()
    );
    assert_eq!(created.lock().expect("lock").len(), before);
}
