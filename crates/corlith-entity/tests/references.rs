//! Reference integrity: per-field delete policies and the reference index.

mod common;

use std::sync::{Arc, Mutex};

use common::{Fixture, fixture, name};
use corlith_core::{Error, handler_fn};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Db, Timestamp};
use corlith_entity::{
    Cardinality, Entity, EntityData, EntityHook, FieldDefinition, MAX_REFERENCE_CASCADE, NewEntity,
    RevisionMeta, Subtype,
};
use serde_json::{Value, json};
use uuid::Uuid;

fn reference(field: &str, target: &str, policy: Option<&str>) -> FieldDefinition {
    let mut settings = json!({ "target_type": target });
    if let Some(policy) = policy {
        settings["on_delete"] = json!(policy);
    }
    FieldDefinition::new(name(field), field, name("entity_reference")).settings(settings)
}

/// `content.note`: `about` (restrict), `tags` (many terms, set_null), `parent` (cascade),
/// `see` (single, set_null).
async fn notes(db: Db) -> Fixture {
    let f = fixture(db).await;
    f.subtypes
        .create(
            Subtype::new(name("content"), name("note"), "Note")
                .with_field(reference("about", "content", None))
                .with_field(
                    reference("tags", "term", Some("set_null")).cardinality(Cardinality::Unlimited),
                )
                .with_field(reference("parent", "content", Some("cascade")))
                .with_field(reference("see", "content", Some("set_null"))),
        )
        .await
        .expect("subtype");
    f
}

async fn note(f: &Fixture, title: &str, fields: Value) -> Entity {
    f.create("content", "note", title, fields).await
}

async fn term(f: &Fixture, title: &str) -> Entity {
    f.create("term", "tags", title, json!({})).await
}

async fn set(f: &Fixture, entity: &Entity, field: &str, value: Value) -> Entity {
    let current = f.entities.get(entity.id).await.expect("current");
    let mut data = current.data();
    data.fields.insert(field.into(), value);
    f.entities
        .update(
            current.id,
            current.revision_id,
            data,
            RevisionMeta::default(),
        )
        .await
        .expect("updated")
}

async fn exists(f: &Fixture, id: Uuid) -> bool {
    f.entities.get(id).await.is_ok()
}

#[corlith_db::test]
async fn restrict_is_the_default_and_the_index_follows_saves(db: Db) {
    let f = notes(db).await;
    let target = f.article("target").await;
    let referrer = note(&f, "ref", json!({ "about": target.id.to_string() })).await;

    let found = f.entities.references_to(target.id).await.expect("refs");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].source_id, referrer.id);
    assert_eq!(found[0].field.as_str(), "about");
    assert_eq!(
        (found[0].entity_type.as_str(), found[0].subtype.as_str()),
        ("content", "note")
    );
    assert_eq!(found[0].delta, 0);
    assert_eq!(found[0].target_id, target.id);

    assert!(matches!(
        f.entities.delete(target.id).await,
        Err(Error::Conflict(message)) if message.contains(&referrer.id.to_string())
    ));
    assert!(exists(&f, target.id).await);

    // Dropping the reference updates the index; then the delete goes through.
    let mut data = referrer.data();
    data.fields.remove("about");
    f.entities
        .update(
            referrer.id,
            referrer.revision_id,
            data,
            RevisionMeta::default(),
        )
        .await
        .expect("updated");
    assert!(
        f.entities
            .references_to(target.id)
            .await
            .expect("refs")
            .is_empty()
    );
    f.entities.delete(target.id).await.expect("deleted");

    // Deleting the referrer removes its index rows.
    let other = f.article("other").await;
    let referrer = set(&f, &referrer, "about", json!(other.id.to_string())).await;
    f.entities.delete(referrer.id).await.expect("deleted");
    assert!(
        f.entities
            .references_to(other.id)
            .await
            .expect("refs")
            .is_empty()
    );
}

#[corlith_db::test]
async fn set_null_detaches_through_the_save_pipeline(db: Db) {
    let f = notes(db).await;
    let (t1, t2) = (term(&f, "t1").await, term(&f, "t2").await);
    let page = f.create("content", "page", "page", json!({})).await;
    let tagged = note(
        &f,
        "tagged",
        json!({
            "tags": [t1.id.to_string(), t2.id.to_string(), t1.id.to_string()],
            "see": page.id.to_string(),
        }),
    )
    .await;
    let deltas: Vec<u32> = f
        .entities
        .references_to(t1.id)
        .await
        .expect("refs")
        .iter()
        .map(|r| r.delta)
        .collect();
    assert_eq!(deltas, [0, 2], "multi-valued fields index every position");

    let before_saves =
        f.record(&EntityHook::BeforeSave.for_subtype(&name("content"), &name("note")));
    let updates = f.record(EntityHook::Updated.name());
    let deleted = f.record(EntityHook::Deleted.name());
    f.entities.delete(t1.id).await.expect("deleted");

    let after = f.entities.get(tagged.id).await.expect("still there");
    assert_eq!(after.fields["tags"], json!([t2.id.to_string()]));
    assert_eq!(after.fields["see"], json!(page.id.to_string()));
    let revisions = f.entities.revisions(tagged.id).await.expect("revisions");
    assert_eq!(revisions.len(), 2);
    assert_eq!(
        revisions[0].log,
        format!("Removed references to deleted entity {}", t1.id)
    );
    assert_eq!(
        before_saves.lock().expect("lock").len(),
        1,
        "ran through before_save"
    );
    let updates = updates.lock().expect("lock").clone();
    assert_eq!(updates.len(), 1);
    assert_eq!(
        updates[0]["original"]["fields"]["tags"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
    assert_eq!(deleted.lock().expect("lock").len(), 1);
    assert_eq!(
        f.entities.references_to(t2.id).await.expect("refs")[0].delta,
        0
    );

    // A single-valued field is removed entirely.
    f.entities.delete(page.id).await.expect("deleted");
    assert!(
        !f.entities
            .get(tagged.id)
            .await
            .expect("found")
            .fields
            .contains_key("see")
    );
}

#[corlith_db::test]
async fn set_null_that_would_leave_a_referrer_invalid_refuses_the_delete(db: Db) {
    let f = fixture(db).await;
    f.subtypes
        .create(
            Subtype::new(name("content"), name("strict"), "Strict")
                .with_field(reference("topic", "term", Some("set_null")).required(true)),
        )
        .await
        .expect("subtype");
    let topic = term(&f, "topic").await;
    let strict = f
        .create(
            "content",
            "strict",
            "s",
            json!({ "topic": topic.id.to_string() }),
        )
        .await;
    assert!(matches!(
        f.entities.delete(topic.id).await,
        Err(Error::Conflict(message)) if message.contains(&strict.id.to_string())
    ));
    assert!(exists(&f, topic.id).await);
    assert_eq!(
        f.entities
            .revisions(strict.id)
            .await
            .expect("revisions")
            .len(),
        1
    );
}

#[corlith_db::test]
async fn cascade_follows_chains_cycles_and_self_references(db: Db) {
    let f = notes(db).await;
    let root = f.article("root").await;
    let child = note(&f, "child", json!({ "parent": root.id.to_string() })).await;
    let grandchild = note(&f, "grandchild", json!({ "parent": child.id.to_string() })).await;
    // A self-reference through a restrict field does not block its own deletion.
    let grandchild = set(&f, &grandchild, "about", json!(grandchild.id.to_string())).await;

    let before_deletes = f.record(EntityHook::BeforeDelete.name());
    let deleted = f.record(EntityHook::Deleted.name());
    f.entities.delete(root.id).await.expect("cascaded");
    for id in [root.id, child.id, grandchild.id] {
        assert!(!exists(&f, id).await);
    }
    let order: Vec<Value> = deleted
        .lock()
        .expect("lock")
        .iter()
        .map(|p| p["title"].clone())
        .collect();
    assert_eq!(order, [json!("root"), json!("child"), json!("grandchild")]);
    assert_eq!(before_deletes.lock().expect("lock").len(), 3);

    // A cycle: a and b point at each other with cascade.
    let a = note(&f, "a", json!({})).await;
    let b = note(&f, "b", json!({ "parent": a.id.to_string() })).await;
    set(&f, &a, "parent", json!(b.id.to_string())).await;
    let me = note(&f, "me", json!({})).await;
    set(&f, &me, "parent", json!(me.id.to_string())).await;
    f.entities.delete(a.id).await.expect("cycle deleted");
    assert!(!exists(&f, a.id).await && !exists(&f, b.id).await);
    f.entities
        .delete(me.id)
        .await
        .expect("self-reference deleted");
}

#[corlith_db::test]
async fn a_veto_or_restrict_anywhere_in_the_cascade_aborts_everything(db: Db) {
    let f = notes(db).await;
    let root = f.article("root").await;
    let child = note(&f, "child", json!({ "parent": root.id.to_string() })).await;
    // Something outside the cascade points at the child with a restrict field.
    let outsider = note(&f, "outsider", json!({ "about": child.id.to_string() })).await;
    assert!(matches!(
        f.entities.delete(root.id).await,
        Err(Error::Conflict(message)) if message.contains(&outsider.id.to_string())
    ));
    assert!(exists(&f, root.id).await && exists(&f, child.id).await);

    // But a restrict reference from an entity that is itself cascaded away is fine.
    let mut data = outsider.data();
    data.fields
        .insert("parent".into(), json!(root.id.to_string()));
    f.entities
        .update(
            outsider.id,
            outsider.revision_id,
            data,
            RevisionMeta::default(),
        )
        .await
        .expect("updated");

    f.hooks.register(
        EntityHook::BeforeDelete.for_subtype(&name("content"), &name("note")),
        "guard",
        0,
        handler_fn(|payload: Value| async move {
            if payload["title"] == json!("child") {
                return Err(Error::access_denied("protected"));
            }
            Ok(payload)
        }),
    );
    assert!(matches!(
        f.entities.delete(root.id).await,
        Err(Error::AccessDenied(_))
    ));
    assert!(exists(&f, root.id).await && exists(&f, child.id).await);
    f.hooks.remove_provider("guard");
    f.entities.delete(root.id).await.expect("deleted");
    for id in [root.id, child.id, outsider.id] {
        assert!(!exists(&f, id).await);
    }
}

#[corlith_db::test]
async fn large_fan_out_and_the_cascade_bound(db: Db) {
    let f = notes(db).await;
    let popular = term(&f, "popular").await;
    let mut tagged = Vec::new();
    for index in 0..250 {
        tagged.push(
            note(
                &f,
                &format!("n{index}"),
                json!({ "tags": [popular.id.to_string()] }),
            )
            .await,
        );
    }
    assert_eq!(
        f.entities
            .references_to(popular.id)
            .await
            .expect("refs")
            .len(),
        250
    );
    f.entities.delete(popular.id).await.expect("deleted");
    for entity in f
        .entities
        .get_many(&tagged.iter().map(|e| e.id).collect::<Vec<_>>())
        .await
        .expect("many")
    {
        assert!(
            !entity.fields.contains_key("tags"),
            "an emptied list is dropped"
        );
    }
    assert!(
        f.entities
            .references_to(popular.id)
            .await
            .expect("refs")
            .is_empty()
    );

    // More than the bound through cascade: refused, nothing changes.
    let root = f.article("root").await;
    let count = MAX_REFERENCE_CASCADE;
    let now = Timestamp::now();
    let mut insert = Query::insert();
    insert.into_table("entities").columns([
        "id",
        "entity_type",
        "subtype",
        "title",
        "title_folded",
        "language",
        "fields",
        "fields_search",
        "revision_id",
        "created_at",
        "updated_at",
    ]);
    for _ in 0..count {
        let fields = json!({ "parent": root.id.to_string() });
        insert
            .values([
                Uuid::now_v7().into(),
                "content".into(),
                "note".into(),
                "c".into(),
                "c".into(),
                "en".into(),
                fields.clone().into(),
                fields.into(),
                Uuid::now_v7().into(),
                now.into(),
                now.into(),
            ])
            .expect("row");
    }
    f.db.execute(&insert).await.expect("insert");
    f.entities.rebuild_reference_index().await.expect("rebuilt");
    assert_eq!(
        f.entities.references_to(root.id).await.expect("refs").len(),
        count
    );
    assert!(matches!(
        f.entities.delete(root.id).await,
        Err(Error::Conflict(message)) if message.contains("more than")
    ));
    assert!(exists(&f, root.id).await);
}

#[corlith_db::test]
async fn rebuild_restores_a_lost_index_and_removed_fields_drop_their_rows(db: Db) {
    let f = notes(db).await;
    let target = f.article("target").await;
    let t = term(&f, "t").await;
    note(
        &f,
        "n",
        json!({ "about": target.id.to_string(), "tags": [t.id.to_string(), t.id.to_string()] }),
    )
    .await;
    f.db.execute(&Query::delete().from_table("entity_references").to_owned())
        .await
        .expect("wipe");
    assert!(
        f.entities
            .references_to(target.id)
            .await
            .expect("refs")
            .is_empty()
    );
    assert_eq!(
        f.entities.rebuild_reference_index().await.expect("rebuilt"),
        3
    );
    assert_eq!(
        f.entities
            .references_to(target.id)
            .await
            .expect("refs")
            .len(),
        1
    );

    f.subtypes
        .remove_field(&name("content"), &name("note"), &name("about"))
        .await
        .expect("removed");
    assert!(
        f.entities
            .references_to(target.id)
            .await
            .expect("refs")
            .is_empty()
    );
    f.entities
        .delete(target.id)
        .await
        .expect("no longer referenced");
    assert_eq!(f.entities.references_to(t.id).await.expect("refs").len(), 2);
}

#[corlith_db::test]
async fn a_reference_created_while_its_target_is_deleted_never_dangles(db: Db) {
    let f = notes(db).await;
    // The target is deleted after the referrer passed validation but before it writes.
    let target = f.article("target").await;
    let deleter = f.entities.clone();
    let target_id = target.id;
    f.hooks.register(
        EntityHook::Validate.for_subtype(&name("content"), &name("note")),
        "racer",
        0,
        handler_fn(move |payload: Value| {
            let deleter = deleter.clone();
            async move {
                if payload["title"] == json!("racing") {
                    deleter.delete(target_id).await?;
                }
                Ok(json!({}))
            }
        }),
    );
    let result = f
        .try_create(
            "content",
            "note",
            "racing",
            json!({ "about": target_id.to_string() }),
        )
        .await;
    assert!(
        matches!(&result, Err(Error::Validation(errors)) if errors.get("fields.about")[0].contains("must reference an existing")),
        "{result:?}"
    );
    assert!(!exists(&f, target_id).await);
    f.hooks.remove_provider("racer");

    // The other way round: a referrer appears after the delete planned its work.
    let target = f.article("target 2").await;
    let creator = f.entities.clone();
    let target_id = target.id;
    let created = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&created);
    f.hooks.register(
        EntityHook::BeforeDelete.for_subtype(&name("content"), &name("article")),
        "sneaky",
        0,
        handler_fn(move |payload: Value| {
            let (creator, slot) = (creator.clone(), Arc::clone(&slot));
            async move {
                let entity = creator
                    .create(
                        NewEntity::new(
                            name("content"),
                            name("note"),
                            EntityData::new("late").field("see", json!(target_id.to_string())),
                        ),
                        RevisionMeta::default(),
                    )
                    .await?;
                *slot.lock().expect("lock") = Some(entity.id);
                Ok(payload)
            }
        }),
    );
    assert!(matches!(
        f.entities.delete(target_id).await,
        Err(Error::Conflict(message)) if message.contains("gained a reference")
    ));
    assert!(exists(&f, target_id).await);
    let late = created.lock().expect("lock").expect("created");
    assert_eq!(
        f.entities.get(late).await.expect("late").fields["see"],
        json!(target_id.to_string())
    );
}

#[corlith_db::test]
async fn concurrent_creates_and_deletes_keep_references_whole(db: Db) {
    let f = notes(db).await;
    for _ in 0..10 {
        let target = f.article("target").await;
        let mut tasks = Vec::new();
        for index in 0..4 {
            let entities = f.entities.clone();
            let id = target.id;
            tasks.push(tokio::spawn(async move {
                entities
                    .create(
                        NewEntity::new(
                            name("content"),
                            name("note"),
                            EntityData::new(format!("n{index}"))
                                .field("about", json!(id.to_string())),
                        ),
                        RevisionMeta::default(),
                    )
                    .await
                    .map(|_| ())
            }));
        }
        let entities = f.entities.clone();
        let id = target.id;
        tasks.push(tokio::spawn(async move { entities.delete(id).await }));
        for task in tasks {
            let _ = task.await.expect("task");
        }
        let dangling = common::count(
            &f.db,
            "entity_references",
            Some(
                Expr::col("target_id")
                    .not_in_subquery(Query::select().column("id").from("entities").to_owned()),
            ),
        )
        .await;
        assert_eq!(dangling, 0);
    }
}

#[corlith_db::test]
async fn cascades_carry_the_deleters_context_to_every_before_delete(db: Db) {
    use corlith_core::handler_fn;
    use corlith_entity::EntityHook;
    use std::sync::{Arc, Mutex};

    let f = notes(db).await;
    // Terms that disappear with the article they describe: a cascade across entity types.
    f.subtypes
        .add_field(
            &name("term"),
            &name("tags"),
            reference("describes", "content", Some("cascade")),
        )
        .await
        .expect("field");
    let article = f.article("article").await;
    let tag = f
        .create(
            "term",
            "tags",
            "tag",
            json!({ "describes": article.id.to_string() }),
        )
        .await;
    // An access hook that lets only administrators delete terms.
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = Arc::clone(&seen);
    f.hooks.register(
        EntityHook::BeforeDelete.for_type(&name("term")),
        "term_access",
        0,
        handler_fn(move |payload: Value| {
            let sink = Arc::clone(&sink);
            async move {
                sink.lock().expect("lock").push(payload.clone());
                if payload["context"]["role"] == json!("admin") {
                    Ok(payload)
                } else {
                    Err(Error::access_denied("only administrators delete terms"))
                }
            }
        }),
    );
    for context in [json!({ "role": "editor" }), Value::Null] {
        assert!(matches!(
            f.entities.delete_with_context(article.id, context).await,
            Err(Error::AccessDenied(_))
        ));
        assert!(exists(&f, article.id).await && exists(&f, tag.id).await);
    }
    let editor = seen.lock().expect("lock")[0].clone();
    assert_eq!(editor["id"], json!(tag.id));
    assert_eq!(editor["deleted_with"], json!(article.id));
    assert_eq!(editor["context"], json!({ "role": "editor" }));

    f.entities
        .delete_with_context(article.id, json!({ "role": "admin" }))
        .await
        .expect("an administrator may");
    assert!(!exists(&f, article.id).await && !exists(&f, tag.id).await);
}
