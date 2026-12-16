//! Exploit tests for the sixteenth security review, entity crate, on every backend. Each test
//! failed against the code the review read (`aa28ea8`) and passes with its fix.

mod common;

use common::{fixture, name};
use corlith_core::Error;
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use serde_json::json;

fn reference(field: &str, policy: Option<&str>) -> FieldDefinition {
    let mut settings = json!({ "target_type": "content" });
    if let Some(policy) = policy {
        settings["on_delete"] = json!(policy);
    }
    FieldDefinition::new(name(field), field, name("entity_reference")).settings(settings)
}

/// G15: references held only by a pending version were invisible to reference integrity: an
/// item a pending version named was deleted even under `restrict` (and `set_null` never
/// detached it), leaving the version to dangle or fail at promotion.
#[corlith_db::test]
async fn g15_restrict_and_set_null_count_pending_references(db: Db) {
    let f = fixture(db).await;
    f.subtypes
        .create(
            Subtype::new(name("content"), name("note"), "Note")
                .with_field(reference("about", None))
                .with_field(reference("see", Some("set_null"))),
        )
        .await
        .expect("subtype");
    let about = f.create("content", "note", "About", json!({})).await;
    let see = f.create("content", "note", "See", json!({})).await;
    let live = f
        .entities
        .create(
            NewEntity::new(name("content"), name("note"), EntityData::new("Live"))
                .in_stage(Some("published".into())),
            RevisionMeta::default(),
        )
        .await
        .expect("live");
    f.entities
        .save_pending(
            live.id,
            live.revision_id,
            EntityData::new("Pending")
                .field("about", json!(about.id))
                .field("see", json!(see.id)),
            "draft".into(),
            RevisionMeta::default(),
        )
        .await
        .expect("pending");
    let referrers = f.entities.references_to(about.id).await.expect("refs");
    assert_eq!(referrers.len(), 1, "{referrers:?}");
    assert!(referrers[0].pending);
    for target in [about.id, see.id] {
        let refused = f.entities.delete(target).await;
        assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
        assert!(f.entities.get_raw(target).await.is_ok(), "still there");
    }
    // Once the version is promoted, its references are the row's (and the index of pending
    // references is empty again).
    let row = f.entities.get_raw(live.id).await.expect("row");
    let pending = row.pending.clone().expect("pending").revision_id;
    let latest = f.entities.latest(&row).await.expect("latest");
    f.entities
        .promote(
            live.id,
            pending,
            latest.data(),
            Some("published".into()),
            RevisionMeta::default(),
        )
        .await
        .expect("promoted");
    let referrers = f.entities.references_to(about.id).await.expect("refs");
    assert_eq!(referrers.len(), 1);
    assert!(!referrers[0].pending);
}
