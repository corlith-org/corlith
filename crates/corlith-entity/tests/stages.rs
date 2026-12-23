//! Stages and pending revisions: the row stays the current revision (what every reader shows)
//! while a newer revision waits; promoting makes it current; every write is a compare-and-swap.

mod common;

use common::{bare, name};
use corlith_core::{Error, handler_fn};
use corlith_db::Db;
use corlith_entity::{
    DeletionHold, EntityData, EntityQuery, FieldDefinition, HeldVersions, NewEntity, Restriction,
    RevisionMeta, Subtype,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

async fn fixture(db: Db) -> common::Fixture {
    let f = bare(db).await;
    f.subtypes
        .create(
            Subtype::new(name("content"), name("page"), "Page").with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("text"),
            )),
        )
        .await
        .expect("subtype");
    f
}

fn data(title: &str, published: bool, body: &str) -> EntityData {
    EntityData::new(title)
        .published(published)
        .field("body", json!(body))
}

#[corlith_db::test]
async fn a_pending_revision_leaves_the_row_as_it_is(db: Db) {
    let f = fixture(db).await;
    let live = f
        .entities
        .create(
            NewEntity::new(name("content"), name("page"), data("Live", true, "one"))
                .in_stage(Some("published".into())),
            RevisionMeta::default(),
        )
        .await
        .expect("create");
    assert_eq!(live.stage.as_deref(), Some("published"));
    assert_eq!(live.latest_revision_id(), live.revision_id);

    let pending = f
        .entities
        .save_pending(
            live.id,
            live.revision_id,
            data("Draft", false, "two"),
            "draft".into(),
            RevisionMeta::new(None, "edited"),
        )
        .await
        .expect("pending");
    let row = f.entities.get_raw(live.id).await.expect("row");
    // What the row shows did not change: title, status, fields and revision.
    assert_eq!(row.title, "Live");
    assert!(row.status);
    assert_eq!(row.fields["body"], json!("one"));
    assert_eq!(row.revision_id, live.revision_id);
    let recorded = row.pending.clone().expect("a pending revision");
    assert_eq!(recorded.revision_id, pending.revision_id);
    assert_eq!(recorded.stage, "draft");
    assert_eq!(row.latest_revision_id(), pending.revision_id);
    let latest = f.entities.latest(&row).await.expect("latest");
    assert_eq!(latest.title, "Draft");
    assert_eq!(latest.stage.as_deref(), Some("draft"));
    assert!(!latest.status);
    let revision = f
        .entities
        .get_revision(pending.revision_id)
        .await
        .expect("revision");
    assert_eq!(revision.parent_id, Some(live.revision_id));
    assert_eq!(revision.stage.as_deref(), Some("draft"));
    // Searches read the row: the pending title is not found.
    let found = f
        .entities
        .query(&EntityQuery::new(name("content")).title_contains("Draft"))
        .await
        .expect("query");
    assert_eq!(found.total, 0);

    // Another pending save must name the pending revision it edits.
    let stale = f
        .entities
        .save_pending(
            live.id,
            live.revision_id,
            data("Other", false, "x"),
            "draft".into(),
            RevisionMeta::default(),
        )
        .await;
    assert!(matches!(stale, Err(Error::Conflict(_))), "{stale:?}");
    let second = f
        .entities
        .save_pending(
            live.id,
            pending.revision_id,
            data("Draft 2", false, "three"),
            "in_review".into(),
            RevisionMeta::default(),
        )
        .await
        .expect("second pending");
    let second_revision = f
        .entities
        .get_revision(second.revision_id)
        .await
        .expect("revision");
    assert_eq!(second_revision.parent_id, Some(pending.revision_id));

    // An ordinary save of the row keeps the pending revision.
    let edited = f
        .entities
        .update(
            live.id,
            live.revision_id,
            data("Live edited", true, "one"),
            RevisionMeta::default(),
        )
        .await
        .expect("row save");
    assert_eq!(edited.stage.as_deref(), Some("published"));
    assert_eq!(
        f.entities
            .get_raw(live.id)
            .await
            .expect("row")
            .pending
            .map(|p| p.revision_id),
        Some(second.revision_id)
    );

    // Promoting needs the pending revision it names, and the row's.
    let wrong = f
        .entities
        .promote(
            live.id,
            pending.revision_id,
            data("Draft 2", true, "three"),
            Some("published".into()),
            RevisionMeta::default(),
        )
        .await;
    assert!(matches!(wrong, Err(Error::Conflict(_))), "{wrong:?}");
    // The row's title changed after the pending revision was saved: promoting it would undo
    // that change silently, so it is a conflict (sixteenth review G5) until the pending
    // revision is saved again over the row as it is now.
    let undone = f
        .entities
        .promote(
            live.id,
            second.revision_id,
            data("Draft 2", true, "three"),
            Some("published".into()),
            RevisionMeta::default(),
        )
        .await;
    assert!(matches!(undone, Err(Error::Conflict(_))), "{undone:?}");
    let second = f
        .entities
        .save_pending(
            live.id,
            second.revision_id,
            data("Draft 2", false, "three"),
            "draft".into(),
            RevisionMeta::default(),
        )
        .await
        .expect("saved again");
    let promoted = f
        .entities
        .promote(
            live.id,
            second.revision_id,
            data("Draft 2", true, "three"),
            Some("published".into()),
            RevisionMeta::default(),
        )
        .await
        .expect("promote");
    assert_eq!(promoted.title, "Draft 2");
    assert!(promoted.pending.is_none());
    let row = f.entities.get_raw(live.id).await.expect("row");
    assert_eq!(row.title, "Draft 2");
    assert!(row.pending.is_none());
    assert_eq!(row.stage.as_deref(), Some("published"));
    let made = f
        .entities
        .get_revision(row.revision_id)
        .await
        .expect("revision");
    assert_eq!(made.parent_id, Some(second.revision_id));
}

#[corlith_db::test]
async fn pending_saves_run_the_validate_hook_and_send_no_save_notification(db: Db) {
    let f = fixture(db).await;
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let saved: Arc<Mutex<u32>> = Arc::default();
    {
        let seen = Arc::clone(&seen);
        f.hooks.register(
            "entity.validate",
            "test",
            0,
            handler_fn(move |payload: Value| {
                let seen = Arc::clone(&seen);
                async move {
                    seen.lock().expect("lock").push(payload.clone());
                    let refused = payload["fields"]["body"] == json!("forbidden");
                    Ok(if refused {
                        json!({ "errors": { "fields.body": ["is forbidden"] } })
                    } else {
                        Value::Null
                    })
                }
            }),
        );
        let saved = Arc::clone(&saved);
        f.hooks.register(
            "entity.saved",
            "test",
            0,
            handler_fn(move |_payload: Value| {
                let saved = Arc::clone(&saved);
                async move {
                    *saved.lock().expect("lock") += 1;
                    Ok(Value::Null)
                }
            }),
        );
    }
    let live = f
        .entities
        .create(
            NewEntity::new(name("content"), name("page"), data("Live", true, "one")),
            RevisionMeta::default(),
        )
        .await
        .expect("create");
    let refused = f
        .entities
        .save_pending(
            live.id,
            live.revision_id,
            data("Live", false, "forbidden"),
            "draft".into(),
            RevisionMeta::default(),
        )
        .await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    f.entities
        .save_pending(
            live.id,
            live.revision_id,
            data("Live", false, "fine"),
            "draft".into(),
            RevisionMeta::default(),
        )
        .await
        .expect("pending");
    let payloads = seen.lock().expect("lock").clone();
    let last = payloads.last().expect("validated");
    // The validate hook sees the new version in its stage, and the latest version before it.
    assert_eq!(last["stage"], json!("draft"));
    assert_eq!(last["original"]["revision_id"], json!(live.revision_id));
    assert_eq!(*saved.lock().expect("lock"), 1, "only the create notified");
}

#[corlith_db::test]
async fn stage_restrictions_match_the_row_and_its_pending_revision(db: Db) {
    let f = fixture(db).await;
    let draft = f
        .entities
        .create(
            NewEntity::new(name("content"), name("page"), data("Draft", false, "a"))
                .in_stage(Some("draft".into())),
            RevisionMeta::default(),
        )
        .await
        .expect("draft");
    let live = f
        .entities
        .create(
            NewEntity::new(name("content"), name("page"), data("Live", true, "b"))
                .in_stage(Some("published".into())),
            RevisionMeta::default(),
        )
        .await
        .expect("live");
    let unstaged = f
        .entities
        .create(
            NewEntity::new(name("content"), name("page"), data("Plain", true, "c")),
            RevisionMeta::default(),
        )
        .await
        .expect("plain");
    f.entities
        .save_pending(
            live.id,
            live.revision_id,
            data("Live", false, "b2"),
            "in_review".into(),
            RevisionMeta::default(),
        )
        .await
        .expect("pending");
    let ids = |restriction: Restriction| {
        let entities = f.entities.clone();
        async move {
            let mut ids: Vec<_> = entities
                .query(&EntityQuery::new(name("content")).restrict(restriction))
                .await
                .expect("query")
                .items
                .into_iter()
                .map(|entity| entity.id)
                .collect();
            ids.sort();
            ids
        }
    };
    assert_eq!(
        ids(Restriction::Stages(vec!["draft".into()])).await,
        [draft.id]
    );
    assert_eq!(
        ids(Restriction::Stages(vec!["published".into()])).await,
        [live.id]
    );
    assert_eq!(
        ids(Restriction::PendingStages(vec!["in_review".into()])).await,
        [live.id]
    );
    assert!(ids(Restriction::Stages(Vec::new())).await.is_empty());
    assert!(ids(Restriction::PendingStages(Vec::new())).await.is_empty());
    // A row without a stage matches no stage, and `not` of one is never NULL.
    let mut others = ids(Restriction::Not(Box::new(Restriction::Stages(vec![
        "draft".into(),
    ]))))
    .await;
    others.sort();
    let mut expected = vec![live.id, unstaged.id];
    expected.sort();
    assert_eq!(others, expected);
    // Deleting an item deletes its pending revision with the others.
    f.entities.delete(live.id).await.expect("delete");
    assert!(matches!(
        f.entities.get_revision(live.revision_id).await,
        Err(Error::NotFound(_))
    ));
}

/// Forty-ninth review AP7 (exploit): a deletion held to a listed set compared the latest version
/// alone, so an item with a version in review was deleted at a current revision nobody listed.
/// Either version changed is a conflict with nothing deleted; at both as listed, it is deleted.
#[corlith_db::test]
async fn a_held_deletion_compares_the_current_revision_and_the_one_in_review(db: Db) {
    let f = fixture(db).await;
    let live = f
        .entities
        .create(
            NewEntity::new(name("content"), name("page"), data("Live", true, "one"))
                .in_stage(Some("published".into())),
            RevisionMeta::default(),
        )
        .await
        .expect("create");
    f.entities
        .save_pending(
            live.id,
            live.revision_id,
            data("Draft", false, "two"),
            "draft".into(),
            RevisionMeta::default(),
        )
        .await
        .expect("pending");
    let listed = f.entities.get_raw(live.id).await.expect("row");
    let hold = |versions: HeldVersions| DeletionHold {
        removes: [(live.id, versions)].into(),
        ..DeletionHold::default()
    };
    f.entities
        .update(
            live.id,
            listed.revision_id,
            data("Live, changed", true, "one"),
            RevisionMeta::default(),
        )
        .await
        .expect("the current version changed");
    let row = f.entities.get_raw(live.id).await.expect("row");
    assert_eq!(row.latest_revision_id(), listed.latest_revision_id());
    let (then, now) = (HeldVersions::of(&listed), HeldVersions::of(&row));
    let other_draft = HeldVersions {
        latest: then.current,
        ..now
    };
    for stale in [then, other_draft] {
        let refused = f
            .entities
            .delete_exactly(live.id, Value::Null, &hold(stale))
            .await;
        assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
        assert!(f.entities.get_raw(live.id).await.is_ok());
    }
    f.entities
        .delete_exactly(live.id, Value::Null, &hold(now))
        .await
        .expect("deleted as listed");
    assert!(f.entities.get_raw(live.id).await.is_err());
}
