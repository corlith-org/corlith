//! Exploit tests for the thirteenth security review, entity side, on every backend.

mod common;

use common::{Fixture, bare, name};
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{
    Condition, Entity, EntityData, EntityQuery, FieldDefinition, FieldRestriction, NewEntity,
    Quantifier, Restriction, RevisionMeta, Subtype,
};
use serde_json::{Value, json};

/// `content.story`: per-language `summary`, shared `audience`.
async fn stories(db: Db) -> Fixture {
    let f = bare(db).await;
    f.subtypes
        .create(
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(
                    FieldDefinition::new(name("summary"), "Summary", name("text"))
                        .per_language(true),
                )
                .with_field(FieldDefinition::new(
                    name("audience"),
                    "Audience",
                    name("text"),
                )),
        )
        .await
        .expect("subtype");
    f
}

async fn item(f: &Fixture, audience: &str) -> Entity {
    f.entities
        .create(
            NewEntity::new(
                name("content"),
                name("story"),
                EntityData::new("Hello")
                    .published(true)
                    .language("en")
                    .field("audience", json!(audience)),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("original")
}

async fn translate(f: &Fixture, of: &Entity) -> Entity {
    f.entities
        .create(
            NewEntity::new(
                of.entity_type.clone(),
                of.subtype.clone(),
                EntityData::new("Bonjour").published(true).language("fr"),
            )
            .translating(of.id),
            RevisionMeta::default(),
        )
        .await
        .expect("translated")
}

/// D2: a `restrict_query` handler's restriction was evaluated on the translation row only,
/// which holds no shared values and has its own id: `NOT audience = "staff"` held on the
/// translation of a staff-only item, and an id deny list never named it.
#[corlith_db::test]
async fn d2_access_restrictions_apply_to_a_translations_original(db: Db) {
    let f = stories(db).await;
    let staff = item(&f, "staff").await;
    let public = item(&f, "public").await;
    let staff_fr = translate(&f, &staff).await;
    let public_fr = translate(&f, &public).await;
    let denied = staff.id;
    f.hooks.register(
        "entity.restrict_query",
        "audience",
        0,
        handler_fn(move |_payload: Value| async move {
            let audience = Restriction::Field(FieldRestriction {
                name: name("audience"),
                quantifier: Quantifier::Any,
                condition: Condition::Eq(json!("staff")),
            });
            Ok(json!({ "restrictions": [
                Restriction::Not(Box::new(audience)),
                Restriction::Not(Box::new(Restriction::Ids(vec![denied]))),
            ] }))
        }),
    );
    let ids = |page: corlith_entity::Page<Entity>| -> Vec<uuid::Uuid> {
        page.items.into_iter().map(|item| item.id).collect()
    };
    let every = EntityQuery::new(name("content"))
        .every_row()
        .with_context(json!({ "kind": "probe" }));
    let found = ids(f.entities.query(&every).await.expect("query"));
    assert!(
        found.contains(&public.id) && found.contains(&public_fr.id),
        "{found:?}"
    );
    assert!(
        !found.contains(&staff_fr.id),
        "D2: the translation of a restricted original is returned"
    );
    assert_eq!(found.len(), 2, "{found:?}");
    // The caller's own filters are not applied to the original: a lookup by the translation's
    // id finds it.
    let by_id = EntityQuery::new(name("content"))
        .every_row()
        .restrict(Restriction::Ids(vec![public_fr.id]));
    assert_eq!(
        ids(f.entities.query(&by_id).await.expect("query")),
        [public_fr.id]
    );
    let of = EntityQuery::new(name("content")).translations_of([staff.id, public.id]);
    assert_eq!(
        ids(f.entities.query(&of).await.expect("query")),
        [public_fr.id]
    );
    // `original` is a restriction of its own: translations whose original matches.
    let mine = EntityQuery::new(name("content"))
        .every_row()
        .restrict(Restriction::Original(Box::new(Restriction::Ids(vec![
            public.id,
        ]))));
    assert_eq!(
        ids(f.entities.query(&mine).await.expect("query")),
        [public_fr.id]
    );
    assert_eq!(
        serde_json::to_value(Restriction::Original(Box::new(Restriction::Status(true))))
            .expect("json"),
        json!({ "original": { "status": true } })
    );
}

/// D2 again, by the field alone, without the ids that would hide a wrong answer: MySQL finds wrong
/// rows for a condition on a field where it makes one join of a query and the one inside it.
#[corlith_db::test]
async fn d2_a_field_of_the_original_alone_decides_on_its_translation(db: Db) {
    let f = stories(db).await;
    let mut wanted = Vec::new();
    for at in 0..6 {
        let audience = if at % 2 == 0 { "public" } else { "staff" };
        let original = item(&f, audience).await;
        let french = translate(&f, &original).await;
        if audience == "public" {
            wanted.extend([original.id, french.id]);
        }
    }
    f.hooks.register(
        "entity.restrict_query",
        "audience",
        0,
        handler_fn(move |_payload: Value| async move {
            let audience = Restriction::Field(FieldRestriction {
                name: name("audience"),
                quantifier: Quantifier::Any,
                condition: Condition::Eq(json!("staff")),
            });
            Ok(json!({ "restrictions": [Restriction::Not(Box::new(audience))] }))
        }),
    );
    let every = EntityQuery::new(name("content"))
        .every_row()
        .with_context(json!({ "kind": "probe" }));
    let page = f.entities.query(&every).await.expect("query");
    let mut found: Vec<uuid::Uuid> = page.items.into_iter().map(|item| item.id).collect();
    found.sort();
    wanted.sort();
    assert_eq!(found, wanted);
}
