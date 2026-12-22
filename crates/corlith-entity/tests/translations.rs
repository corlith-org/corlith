//! Translations as rows of their own: what the entity service holds a translation to, how
//! queries read them, and that an original's delete takes its translations with it.

mod common;

use common::{Fixture, bare, name};
use corlith_core::{Error, handler_fn};
use corlith_db::Db;
use corlith_entity::{
    Entity, EntityData, EntityQuery, FieldDefinition, NewEntity, Restriction, RevisionMeta, Subtype,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// `content.story`: a required per-language `summary`, a shared required `code`.
async fn stories(db: Db) -> Fixture {
    let f = bare(db).await;
    f.subtypes
        .create(
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(
                    FieldDefinition::new(name("summary"), "Summary", name("text"))
                        .per_language(true)
                        .required(true),
                )
                .with_field(
                    FieldDefinition::new(name("code"), "Code", name("text")).required(true),
                ),
        )
        .await
        .expect("subtype");
    f
}

async fn original(f: &Fixture) -> Entity {
    f.entities
        .create(
            NewEntity::new(
                name("content"),
                name("story"),
                EntityData::new("Hello")
                    .published(true)
                    .language("en")
                    .field("summary", json!("Greeting"))
                    .field("code", json!("S-1")),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("original")
}

async fn translate(
    f: &Fixture,
    of: &Entity,
    code: &str,
    fields: Value,
) -> corlith_core::Result<Entity> {
    let Value::Object(fields) = fields else {
        panic!("an object")
    };
    let mut data = EntityData::new(format!("{code} title")).language(code);
    data.fields = fields;
    f.entities
        .create(
            NewEntity::new(of.entity_type.clone(), of.subtype.clone(), data).translating(of.id),
            RevisionMeta::default(),
        )
        .await
}

fn refused_on<T: std::fmt::Debug>(result: &corlith_core::Result<T>, key: &str) -> bool {
    matches!(result, Err(Error::Validation(errors)) if !errors.get(key).is_empty())
}

#[corlith_db::test]
async fn a_translation_holds_per_language_fields_only(db: Db) {
    let f = stories(db).await;
    let original = original(&f).await;
    // A shared value is refused; a required shared field is not asked of a translation.
    let refused = translate(
        &f,
        &original,
        "fr",
        json!({ "summary": "Salut", "code": "X" }),
    )
    .await;
    assert!(refused_on(&refused, "fields.code"), "{refused:?}");
    let missing = translate(&f, &original, "fr", json!({})).await;
    assert!(refused_on(&missing, "fields.summary"), "{missing:?}");
    let french = translate(&f, &original, "fr", json!({ "summary": "Salut" }))
        .await
        .expect("translated");
    assert_eq!(french.translation_of, Some(original.id));
    assert_eq!(french.item_id(), original.id);
    // Its language and original never change; no second French one; not the original's.
    let mut moved = french.data();
    moved.language = "de".into();
    let refused = f
        .entities
        .update(
            french.id,
            french.revision_id,
            moved,
            RevisionMeta::default(),
        )
        .await;
    assert!(refused_on(&refused, "language"), "{refused:?}");
    let twice = translate(&f, &original, "fr", json!({ "summary": "Encore" })).await;
    assert!(refused_on(&twice, "language"), "{twice:?}");
    let same = translate(&f, &original, "en", json!({ "summary": "Again" })).await;
    assert!(refused_on(&same, "language"), "{same:?}");
    // A translation of a translation, or of nothing, is refused.
    let nested = translate(&f, &french, "de", json!({ "summary": "Hallo" })).await;
    assert!(refused_on(&nested, "translation_of"), "{nested:?}");
    let mut orphan = original.clone();
    orphan.id = uuid::Uuid::now_v7();
    let orphaned = translate(&f, &orphan, "de", json!({ "summary": "Hallo" })).await;
    assert!(refused_on(&orphaned, "translation_of"), "{orphaned:?}");
    // The original cannot take the language of one of its translations.
    let mut renamed = original.data();
    renamed.language = "fr".into();
    let refused = f
        .entities
        .update(
            original.id,
            original.revision_id,
            renamed,
            RevisionMeta::default(),
        )
        .await;
    assert!(refused_on(&refused, "language"), "{refused:?}");
}

/// A before_save handler cannot put a shared value into a translation either.
#[corlith_db::test]
async fn hooks_cannot_give_a_translation_a_shared_value(db: Db) {
    let f = stories(db).await;
    let original = original(&f).await;
    f.hooks.register(
        "entity.before_save",
        "probe",
        0,
        handler_fn(|mut payload: Value| async move {
            payload["fields"]["code"] = json!("INJECTED");
            Ok(payload)
        }),
    );
    let refused = translate(&f, &original, "fr", json!({ "summary": "Salut" })).await;
    assert!(refused_on(&refused, "fields.code"), "{refused:?}");
}

#[corlith_db::test]
async fn listings_read_originals_unless_asked(db: Db) {
    let f = stories(db).await;
    let original = original(&f).await;
    let french = translate(&f, &original, "fr", json!({ "summary": "Salut" }))
        .await
        .expect("translated");
    let content = || EntityQuery::new(name("content"));
    let ids = |page: corlith_entity::Page<Entity>| -> Vec<uuid::Uuid> {
        page.items.into_iter().map(|item| item.id).collect()
    };
    assert_eq!(
        ids(f.entities.query(&content()).await.expect("query")),
        [original.id]
    );
    let every = ids(f
        .entities
        .query(&content().every_row())
        .await
        .expect("query"));
    assert_eq!(every.len(), 2);
    assert_eq!(
        ids(f
            .entities
            .query(&content().translations_of([original.id]))
            .await
            .expect("query")),
        [french.id]
    );
    assert!(
        ids(f
            .entities
            .query(&content().translations_of([]))
            .await
            .expect("query"))
        .is_empty()
    );
    assert_eq!(
        ids(f
            .entities
            .query(&content().every_row().languages(["fr".to_owned()]))
            .await
            .expect("query")),
        [french.id]
    );
    // The restrictions translations add to the access rule.
    for (restriction, expected) in [
        (Restriction::Translation(true), vec![french.id]),
        (Restriction::Translation(false), vec![original.id]),
        (Restriction::Languages(vec!["en".into()]), vec![original.id]),
        (Restriction::Languages(Vec::new()), Vec::new()),
    ] {
        let found = ids(f
            .entities
            .query(&content().every_row().restrict(restriction.clone()))
            .await
            .expect("query"));
        assert_eq!(found, expected, "{restriction:?}");
    }
    assert_eq!(
        Restriction::Languages(vec!["a".into(), "b".into()]).size(),
        3
    );
}

/// Deleting an original deletes its translations, each through `before_delete` (with
/// `deleted_with`) and `deleted`; deleting a translation leaves the original.
#[corlith_db::test]
async fn translations_go_with_their_original(db: Db) {
    let f = stories(db).await;
    let original = original(&f).await;
    let french = translate(&f, &original, "fr", json!({ "summary": "Salut" }))
        .await
        .expect("translated");
    let german = translate(&f, &original, "de", json!({ "summary": "Hallo" }))
        .await
        .expect("translated");
    f.entities.delete(german.id).await.expect("deleted");
    assert!(f.entities.get_raw(original.id).await.is_ok());
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = Arc::clone(&seen);
    f.hooks.register(
        "entity.before_delete",
        "probe",
        0,
        handler_fn(move |payload: Value| {
            let log = Arc::clone(&log);
            async move {
                log.lock().expect("log").push(json!({
                    "id": payload["id"],
                    "deleted_with": payload["deleted_with"],
                }));
                Ok(payload)
            }
        }),
    );
    f.entities.delete(original.id).await.expect("deleted");
    assert!(matches!(
        f.entities.get_raw(french.id).await,
        Err(Error::NotFound(_))
    ));
    let seen = seen.lock().expect("log").clone();
    assert!(
        seen.contains(&json!({ "id": french.id, "deleted_with": original.id })),
        "{seen:?}"
    );
    // A before_delete veto on a translation refuses the original's delete as a whole.
    let original = self::original(&f).await;
    let french = translate(&f, &original, "fr", json!({ "summary": "Salut" }))
        .await
        .expect("translated");
    let vetoed = french.id.to_string();
    f.hooks.register(
        "entity.before_delete",
        "veto",
        1,
        handler_fn(move |payload: Value| {
            let vetoed = vetoed.clone();
            async move {
                if payload["id"] == json!(vetoed) {
                    return Err(Error::access_denied("keep the French one"));
                }
                Ok(payload)
            }
        }),
    );
    assert!(f.entities.delete(original.id).await.is_err());
    assert!(f.entities.get_raw(french.id).await.is_ok());
}

/// Forty-seventh review AN4: a deletion planned before a translation of the same item was made
/// left the translation without its original. A translation made while the deletion's checks run
/// is a conflict, nothing deleted; an original deleted while a translation's checks run refuses
/// the translation. The other direction: tried again, the deletion takes the translation with it.
#[corlith_db::test]
async fn a_translation_and_the_deletion_of_its_original_never_pass_each_other(db: Db) {
    let f = stories(db).await;
    let story = original(&f).await;
    let once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (entities, first, of) = (f.entities.clone(), Arc::clone(&once), story.clone());
    f.hooks.register(
        "entity.before_delete",
        "meanwhile",
        0,
        handler_fn(move |payload: Value| {
            let (entities, first, of) = (entities.clone(), Arc::clone(&first), of.clone());
            async move {
                if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    let data = EntityData::new("fr title")
                        .language("fr")
                        .field("summary", json!("Salut"));
                    entities
                        .create(
                            NewEntity::new(of.entity_type.clone(), of.subtype.clone(), data)
                                .translating(of.id),
                            RevisionMeta::default(),
                        )
                        .await?;
                }
                Ok(payload)
            }
        }),
    );
    let deleted = f.entities.delete(story.id).await;
    assert!(matches!(deleted, Err(Error::Conflict(_))), "{deleted:?}");
    assert_eq!(f.entity_count().await, 2, "nothing deleted");
    f.entities.delete(story.id).await.expect("deleted");
    assert_eq!(f.entity_count().await, 0, "with its translation");
    f.hooks.remove_provider("meanwhile");

    let story = original(&f).await;
    let (entities, of) = (f.entities.clone(), story.id);
    f.hooks.register(
        "entity.validate",
        "meanwhile",
        0,
        handler_fn(move |payload: Value| {
            let entities = entities.clone();
            async move {
                if payload["translation_of"] == json!(of) {
                    entities.delete(of).await?;
                }
                Ok(json!({ "errors": {} }))
            }
        }),
    );
    let late = translate(&f, &story, "fr", json!({ "summary": "Salut" })).await;
    assert!(refused_on(&late, "translation_of"), "{late:?}");
    assert_eq!(f.entity_count().await, 0, "no translation of nothing");
}
