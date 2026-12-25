mod common;

use common::{article, bare, fixture, name, page};
use corlith_core::{Error, ValidationErrors};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait};
use corlith_entity::{Cardinality, FieldDefinition, RevisionMeta, Subtype};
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
    let created = f.subtypes.create(article()).await.expect("created");
    assert_eq!(created, article());
    f.subtypes.create(page()).await.expect("created");
    f.subtypes.create(common::tags()).await.expect("created");

    let fetched = f
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("found");
    assert_eq!(fetched, article());
    let names: Vec<String> = f
        .subtypes
        .list(&name("content"))
        .await
        .expect("list")
        .into_iter()
        .map(|subtype| subtype.name.to_string())
        .collect();
    assert_eq!(names, ["article", "page"]);
    assert_eq!(f.subtypes.list_all().await.expect("list").len(), 3);
    assert!(
        f.subtypes
            .list(&name("media"))
            .await
            .expect("list")
            .is_empty()
    );

    // Structure is plain config, so it exports with everything else.
    let stored = f
        .config
        .get("subtype.content.article")
        .await
        .expect("get")
        .expect("present");
    assert_eq!(stored["fields"][0]["name"], json!("body"));

    assert!(matches!(
        f.subtypes.create(page()).await,
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        f.subtypes.get(&name("content"), &name("missing")).await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn subtype_validation(db: Db) {
    let f = bare(db).await;
    let bad = Subtype::new(name("nonsense"), name("x"), " ")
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
    let errors = validation(f.subtypes.create(bad).await);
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
    assert!(f.subtypes.list_all().await.expect("list").is_empty());
}

#[corlith_db::test]
async fn field_operations(db: Db) {
    let f = bare(db).await;
    let (content, page_name) = (name("content"), name("page"));
    f.subtypes.create(page()).await.expect("created");

    let subtype = f
        .subtypes
        .add_field(&content, &page_name, text_field("subtitle"))
        .await
        .expect("added");
    assert_eq!(subtype.fields.len(), 2);
    assert!(
        f.subtypes
            .add_field(&content, &page_name, text_field("subtitle"))
            .await
            .is_err_and(|e| matches!(e, Error::Validation(_)))
    );

    let updated = f
        .subtypes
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
        .subtypes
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
        f.subtypes
            .update_field(&content, &page_name, text_field("ghost"))
            .await,
        Err(Error::NotFound(_))
    ));

    let reordered = f
        .subtypes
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
        let errors = validation(f.subtypes.reorder_fields(&content, &page_name, &bad).await);
        assert!(!errors.get("fields").is_empty());
    }

    let removed = f
        .subtypes
        .remove_field(&content, &page_name, &name("subtitle"))
        .await
        .expect("removed");
    assert!(removed.field("subtitle").is_none());
    assert!(matches!(
        f.subtypes
            .remove_field(&content, &page_name, &name("subtitle"))
            .await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        f.subtypes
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
    // What it is going to take is counted beforehand: of this type, of who has a value.
    f.create("content", "article", "Without", json!({ "body": "b" }))
        .await;
    let article = f.subtypes.get(&name("content"), &name("article")).await;
    let article = article.expect("the type");
    let held = f.subtypes.holding(&article, &name("subtitle")).await;
    assert_eq!(held.expect("counted"), 1);
    let held = f.subtypes.holding(&article, &name("body")).await;
    assert_eq!(held.expect("counted"), 2, "none of another type");
    f.subtypes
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
    let updated = f.subtypes.update(next.clone()).await.expect("updated");
    assert_eq!(updated, next);
    assert_eq!(
        f.subtypes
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
        !validation(f.subtypes.update(invalid).await)
            .get("label")
            .is_empty()
    );
    assert!(matches!(
        f.subtypes
            .update(Subtype::new(name("content"), name("ghost"), "Ghost"))
            .await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn delete_refuses_subtypes_in_use(db: Db) {
    let f = fixture(db).await;
    let (content, page_name) = (name("content"), name("page"));
    let entity = f.create("content", "page", "Page", json!({})).await;
    assert!(matches!(
        f.subtypes.delete(&content, &page_name).await,
        Err(Error::Conflict(message)) if message.contains("still has entities")
    ));
    f.entities.delete(entity.id).await.expect("deleted");
    f.subtypes
        .delete(&content, &page_name)
        .await
        .expect("deleted");
    assert!(matches!(
        f.subtypes.delete(&content, &page_name).await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn malformed_subtype_config_is_a_config_error(db: Db) {
    let f = bare(db).await;
    f.config
        .set("subtype.content.broken", &json!({ "label": 5 }))
        .await
        .expect("set");
    let (content, broken) = (name("content"), name("broken"));
    assert!(matches!(
        f.subtypes.get(&content, &broken).await,
        Err(Error::Config(_))
    ));
    assert!(matches!(
        f.subtypes.list(&content).await,
        Err(Error::Config(_))
    ));
    assert!(matches!(
        f.subtypes
            .add_field(&content, &broken, text_field("x"))
            .await,
        Err(Error::Config(_))
    ));
}

#[corlith_db::test]
async fn subtype_delete_cannot_race_a_create(db: Db) {
    use corlith_core::handler_fn;
    use corlith_entity::EntityHook;
    use serde_json::Value;

    // Deterministic interleaving: the subtype is deleted after the create validated against
    // it but before the create writes.
    let f = fixture(db).await;
    let subtypes = f.subtypes.clone();
    f.hooks.register(
        EntityHook::Validate.for_subtype(&name("content"), &name("page")),
        "racer",
        0,
        handler_fn(move |_: Value| {
            let subtypes = subtypes.clone();
            async move {
                subtypes.delete(&name("content"), &name("page")).await?;
                Ok(json!({}))
            }
        }),
    );
    let result = f.try_create("content", "page", "orphan?", json!({})).await;
    assert_eq!(
        validation(result).get("subtype"),
        ["unknown subtype `content.page`"]
    );
    let orphans = common::count(&f.db, "entities", Some(Expr::col("subtype").eq("page"))).await;
    assert_eq!(orphans, 0);
    f.hooks.remove_provider("racer");

    // Truly concurrent tasks: whatever the interleaving, a deleted subtype has no entities.
    for round in 0..8 {
        let subtype_name = name(&format!("race{round}"));
        f.subtypes
            .create(Subtype::new(name("content"), subtype_name.clone(), "Race"))
            .await
            .expect("subtype");
        let mut creates = Vec::new();
        for index in 0..6 {
            let entities = f.entities.clone();
            let subtype_name = subtype_name.clone();
            creates.push(tokio::spawn(async move {
                entities
                    .create(
                        corlith_entity::NewEntity::new(
                            name("content"),
                            subtype_name,
                            corlith_entity::EntityData::new(format!("e{index}")),
                        ),
                        RevisionMeta::default(),
                    )
                    .await
                    .is_ok()
            }));
        }
        let store = f.subtypes.clone();
        let target = subtype_name.clone();
        let deleted = tokio::spawn(async move { store.delete(&name("content"), &target).await });
        let deleted = deleted.await.expect("task").is_ok();
        let mut created = 0;
        for task in creates {
            created += i64::from(task.await.expect("task"));
        }
        let stored = common::count(
            &f.db,
            "entities",
            Some(Expr::col("subtype").eq(subtype_name.as_str())),
        )
        .await;
        assert_eq!(stored, created);
        if deleted {
            assert_eq!(stored, 0, "round {round}: deleted subtype kept entities");
        }
    }
}

#[corlith_db::test]
async fn rename_moves_config_entities_and_references_atomically(db: Db) {
    use corlith_entity::{EntityQuery, SubtypeHook};

    let f = fixture(db).await;
    let renamed_events =
        f.record(&SubtypeHook::Renamed.for_subtype(&name("content"), &name("article")));
    let updated_events = f.record(SubtypeHook::Updated.name());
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
        .subtypes
        .rename(&name("content"), &name("article"), name("story"))
        .await
        .expect("renamed");
    assert_eq!(renamed.name.as_str(), "story");
    assert_eq!(renamed.label, "Article", "the label is unchanged");
    // The subtype's own self-reference follows the rename.
    assert_eq!(
        renamed.field("related").expect("field").settings["target_subtypes"],
        json!(["story"])
    );
    assert!(
        f.config
            .get("subtype.content.article")
            .await
            .expect("get")
            .is_none()
    );
    assert!(
        f.config
            .get("subtype.content.story")
            .await
            .expect("get")
            .is_some()
    );
    let moved = f.entities.get(referrer.id).await.expect("found");
    assert_eq!(moved.subtype.as_str(), "story");
    assert_eq!(
        f.entities
            .query(&EntityQuery::new(name("content")).subtype(name("story")))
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
    assert_eq!(events[0]["subtype"]["name"], json!("story"));
    assert!(
        updated_events.lock().expect("lock").is_empty(),
        "no other subtype pointed at it"
    );

    // Other subtypes that target the old name are rewritten too.
    f.subtypes
        .create(
            Subtype::new(name("content"), name("digest"), "Digest").with_field(
                FieldDefinition::new(name("pick"), "Pick", name("entity_reference")).settings(
                    json!({ "target_type": "content", "target_subtypes": ["story", "page"] }),
                ),
            ),
        )
        .await
        .expect("digest");
    f.subtypes
        .rename(&name("content"), &name("story"), name("news"))
        .await
        .expect("renamed again");
    let digest = f
        .subtypes
        .get(&name("content"), &name("digest"))
        .await
        .expect("digest");
    assert_eq!(
        digest.field("pick").expect("pick").settings["target_subtypes"],
        json!(["news", "page"])
    );
    assert_eq!(updated_events.lock().expect("lock").len(), 1);

    // Refusals change nothing.
    assert!(matches!(
        f.subtypes
            .rename(&name("content"), &name("news"), name("page"))
            .await,
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        f.subtypes
            .rename(&name("content"), &name("news"), name("news"))
            .await,
        Err(Error::Validation(_))
    ));
    assert!(matches!(
        f.subtypes
            .rename(&name("content"), &name("ghost"), name("spirit"))
            .await,
        Err(Error::NotFound(_))
    ));
    assert_eq!(
        f.entities
            .get(referrer.id)
            .await
            .expect("found")
            .subtype
            .as_str(),
        "news"
    );
}

#[corlith_db::test]
async fn subtype_and_field_events_fire_after_commit(db: Db) {
    use corlith_entity::{FieldHook, SubtypeHook};

    let f = bare(db).await;
    let created = f.record(SubtypeHook::Created.name());
    let updated = f.record(&SubtypeHook::Updated.for_type(&name("content")));
    let deleted = f.record(&SubtypeHook::Deleted.for_subtype(&name("content"), &name("page")));
    let field_created = f.record(&FieldHook::Created.for_subtype(&name("content"), &name("page")));
    let field_updated = f.record(FieldHook::Updated.name());
    let field_deleted = f.record(&FieldHook::Deleted.for_type(&name("content")));

    f.subtypes.create(page()).await.expect("created");
    assert_eq!(
        created.lock().expect("lock")[0]["subtype"]["name"],
        json!("page")
    );
    assert_eq!(created.lock().expect("lock")[0]["original"], json!(null));
    assert_eq!(
        field_created.lock().expect("lock")[0]["field"]["name"],
        json!("body")
    );

    let (content, page_name) = (name("content"), name("page"));
    f.subtypes
        .add_field(&content, &page_name, text_field("subtitle"))
        .await
        .expect("added");
    f.subtypes
        .update_field(&content, &page_name, text_field("subtitle").required(true))
        .await
        .expect("changed");
    f.subtypes
        .reorder_fields(&content, &page_name, &[name("subtitle"), name("body")])
        .await
        .expect("reordered");
    f.subtypes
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
        updated[0]["subtype"]["fields"].as_array().map(Vec::len),
        Some(2)
    );
    let field_created = field_created.lock().expect("lock").clone();
    assert_eq!(field_created.len(), 2);
    assert_eq!(field_created[1]["entity_type"], json!("content"));
    assert_eq!(field_created[1]["subtype"], json!("page"));
    let field_updated = field_updated.lock().expect("lock").clone();
    assert_eq!(field_updated.len(), 1, "reordering is not a field change");
    assert_eq!(field_updated[0]["field"]["required"], json!(true));
    assert_eq!(field_updated[0]["original"]["required"], json!(false));
    assert_eq!(
        field_deleted.lock().expect("lock")[0]["field"]["name"],
        json!("subtitle")
    );

    f.subtypes
        .delete(&content, &page_name)
        .await
        .expect("deleted");
    let deleted = deleted.lock().expect("lock").clone();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0]["subtype"]["name"], json!("page"));
    assert_eq!(field_deleted.lock().expect("lock").len(), 2);

    // A refused change fires nothing.
    let before = created.lock().expect("lock").len();
    assert!(
        f.subtypes
            .create(Subtype::new(name("nope"), name("x"), "X"))
            .await
            .is_err()
    );
    assert_eq!(created.lock().expect("lock").len(), before);
}
