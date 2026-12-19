mod common;

use common::{Fixture, fixture, name};
use corlith_core::{Error, handler_fn};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{
    EntityData, HOOK_BEFORE_SAVE, HOOK_DELETED, HOOK_SAVED, NewEntity, RevisionMeta,
};
use serde_json::{Value, json};
use uuid::Uuid;

fn validation(
    result: corlith_core::Result<impl std::fmt::Debug>,
) -> corlith_core::ValidationErrors {
    match result {
        Err(Error::Validation(errors)) => errors,
        other => panic!("expected validation errors, got {other:?}"),
    }
}

#[corlith_db::test]
async fn creates_reads_and_records_the_first_revision(db: Db) {
    let f = fixture(db).await;
    let author = Uuid::now_v7();
    let data = EntityData::new("  Hello  ")
        .published(true)
        .owner(Some(author))
        .language("en")
        .field("body", json!("Body"))
        .field("tags", json!(["a", "b"]))
        .field("published_on", json!("2024-05-01T12:00:00+02:00"))
        .field("meta", json!({ "nested": [1, 2] }))
        .field("subtitle", Value::Null);
    let created = f
        .entities
        .create(
            NewEntity::new(name("content"), name("article"), data),
            RevisionMeta::new(Some(author), "first"),
        )
        .await
        .expect("created");

    assert_eq!(created.id.get_version_num(), 7);
    assert_eq!(created.title, "Hello");
    assert_eq!(created.created_at, created.updated_at);
    assert_eq!(
        created.fields["published_on"],
        json!("2024-05-01T10:00:00.000000Z")
    );
    assert!(!created.fields.contains_key("subtitle"));
    assert_eq!(f.entities.get(created.id).await.expect("found"), created);

    let revisions = f.entities.revisions(created.id).await.expect("revisions");
    assert_eq!(revisions.len(), 1);
    assert_eq!(revisions[0].id, created.revision_id);
    assert_eq!(revisions[0].author_id, Some(author));
    assert_eq!(revisions[0].log, "first");
    assert_eq!(revisions[0].fields, created.fields);
    assert_eq!(
        f.entities
            .get_revision(created.revision_id)
            .await
            .expect("found"),
        revisions[0]
    );
}

#[corlith_db::test]
async fn invalid_entities_are_rejected_with_field_keys_and_nothing_is_written(db: Db) {
    let f = fixture(db).await;
    let errors = validation(
        f.try_create(
            "content",
            "article",
            "",
            json!({
                "subtitle": "this subtitle is far too long",
                "rating": 11,
                "price": "cheap",
                "featured": "yes",
                "published_on": "tomorrow",
                "contact": "nobody",
                "link": "javascript:alert(1)",
                "color": "purple",
                "tags": "not a list",
                "related": ["nope"],
                "topic": 5,
                "unknown": 1,
            }),
        )
        .await,
    );
    for key in [
        "title",
        "fields.body",
        "fields.subtitle",
        "fields.rating",
        "fields.price",
        "fields.featured",
        "fields.published_on",
        "fields.contact",
        "fields.link",
        "fields.color",
        "fields.tags",
        "fields.related",
        "fields.topic",
        "fields.unknown",
    ] {
        assert!(
            !errors.get(key).is_empty(),
            "missing error for {key}: {errors}"
        );
    }
    assert_eq!(f.entity_count().await, 0);

    let errors = validation(f.try_create("nope", "article", "x", json!({})).await);
    assert!(!errors.get("entity_type").is_empty());
    let errors = validation(f.try_create("content", "nope", "x", json!({})).await);
    assert_eq!(errors.get("subtype"), ["unknown subtype `content.nope`"]);
}

#[corlith_db::test]
async fn entity_references_must_exist_and_match_type_and_subtype(db: Db) {
    let f = fixture(db).await;
    let target = f.article("Target").await;
    let page = f.create("content", "page", "Page", json!({})).await;
    let term = f.create("term", "tags", "Rust", json!({})).await;

    let ok = f
        .create(
            "content",
            "article",
            "Refs",
            json!({ "body": "b", "related": [target.id.to_string()], "topic": term.id.to_string() }),
        )
        .await;
    assert_eq!(ok.fields["topic"], json!(term.id.to_string()));

    let errors = validation(
        f.try_create(
            "content",
            "article",
            "Bad refs",
            json!({
                "body": "b",
                "related": [page.id.to_string(), Uuid::now_v7().to_string()],
                "topic": target.id.to_string(),
            }),
        )
        .await,
    );
    // Second review L10: a missing entity, one of another subtype and one of another type
    // get the same message (from the field's settings), so the errors reveal nothing about
    // entities the editor may not see.
    let related = errors.get("fields.related");
    assert_eq!(
        related,
        [
            "must reference an existing `content` entity of one of these subtypes: article",
            "must reference an existing `content` entity of one of these subtypes: article"
        ],
        "{errors}"
    );
    assert_eq!(
        errors.get("fields.topic"),
        ["must reference an existing `term` entity"]
    );
    assert!(!errors.to_string().contains(&page.id.to_string()));
}

#[corlith_db::test]
async fn before_save_can_alter_and_veto(db: Db) {
    let f = fixture(db).await;
    f.hooks.register(
        HOOK_BEFORE_SAVE,
        "shouty",
        0,
        handler_fn(|mut entity: Value| async move {
            let title = entity["title"].as_str().unwrap_or_default().to_uppercase();
            if title.contains("FORBIDDEN") {
                return Err(Error::invalid("title", "is forbidden"));
            }
            entity["title"] = json!(title);
            entity["fields"]["subtitle"] = json!("added by hook");
            // Identity fields cannot be altered by a filter.
            entity["id"] = json!(Uuid::nil());
            Ok(entity)
        }),
    );

    let saved = f.article("quiet").await;
    assert_eq!(saved.title, "QUIET");
    assert_eq!(saved.fields["subtitle"], json!("added by hook"));
    assert_ne!(saved.id, Uuid::nil());

    let vetoed = f
        .try_create("content", "article", "forbidden", json!({ "body": "b" }))
        .await;
    assert_eq!(validation(vetoed).get("title"), ["is forbidden"]);

    // A hook-supplied value is validated like any other.
    f.hooks.register(
        HOOK_BEFORE_SAVE,
        "sloppy",
        1,
        handler_fn(|mut entity: Value| async move {
            entity["fields"]["rating"] = json!(99);
            Ok(entity)
        }),
    );
    let invalid = f
        .try_create("content", "article", "x", json!({ "body": "b" }))
        .await;
    assert!(!validation(invalid).get("fields.rating").is_empty());
    assert_eq!(f.entity_count().await, 1);
}

#[corlith_db::test]
async fn before_save_returning_garbage_is_a_plugin_error(db: Db) {
    let f = fixture(db).await;
    f.hooks.register(
        HOOK_BEFORE_SAVE,
        "broken",
        0,
        handler_fn(|_| async { Ok(json!("not an entity")) }),
    );
    let result = f
        .try_create("content", "article", "x", json!({ "body": "b" }))
        .await;
    assert!(matches!(result, Err(Error::Plugin(message)) if message.contains(HOOK_BEFORE_SAVE)));
    assert_eq!(f.entity_count().await, 0);
}

#[corlith_db::test]
async fn saved_and_deleted_hooks_fire_after_commit_and_failures_are_isolated(db: Db) {
    let f = fixture(db).await;
    f.hooks.register(
        HOOK_SAVED,
        "broken",
        -1,
        handler_fn(|_| async { Err(Error::plugin("trap")) }),
    );
    f.hooks.register(
        HOOK_DELETED,
        "broken",
        -1,
        handler_fn(|_| async { Err(Error::plugin("trap")) }),
    );
    let saved = f.record(HOOK_SAVED);
    let deleted = f.record(HOOK_DELETED);

    let entity = f.article("Hooked").await;
    let updated = f
        .entities
        .update(
            entity.id,
            entity.revision_id,
            EntityData {
                title: "Changed".into(),
                ..entity.data()
            },
            RevisionMeta::default(),
        )
        .await
        .expect("update despite failing handler");
    f.entities
        .delete(entity.id)
        .await
        .expect("delete despite failing handler");

    let saved = saved.lock().expect("lock").clone();
    assert_eq!(
        saved,
        [
            serde_json::to_value(&entity).expect("json"),
            serde_json::to_value(&updated).expect("json"),
        ]
    );
    assert_eq!(saved[0]["entity_type"], json!("content"));
    assert_eq!(saved[0]["fields"]["body"], json!("Body"));
    assert_eq!(
        *deleted.lock().expect("lock"),
        [serde_json::to_value(&updated).expect("json")]
    );

    // A vetoed save fires nothing.
    let before = f.record(HOOK_SAVED);
    f.hooks.register(
        HOOK_BEFORE_SAVE,
        "veto",
        0,
        handler_fn(|_| async { Err(Error::access_denied("no")) }),
    );
    assert!(matches!(
        f.try_create("content", "article", "x", json!({ "body": "b" }))
            .await,
        Err(Error::AccessDenied(_))
    ));
    assert!(before.lock().expect("lock").is_empty());
}

#[corlith_db::test]
async fn updates_use_optimistic_concurrency(db: Db) {
    let f = fixture(db).await;
    let original = f.article("Original").await;
    let edit = |title: &str| EntityData {
        title: title.into(),
        ..original.data()
    };

    let first = f
        .entities
        .update(
            original.id,
            original.revision_id,
            edit("First"),
            RevisionMeta::default(),
        )
        .await
        .expect("first edit wins");
    assert_ne!(first.revision_id, original.revision_id);
    assert!(first.updated_at > original.updated_at);
    assert_eq!(first.created_at, original.created_at);

    let stale = f
        .entities
        .update(
            original.id,
            original.revision_id,
            edit("Stale"),
            RevisionMeta::default(),
        )
        .await;
    assert!(matches!(stale, Err(Error::Conflict(_))));
    assert_eq!(
        f.entities.get(original.id).await.expect("found").title,
        "First"
    );

    // Two writers racing from the same revision: exactly one succeeds.
    let (a, b) = tokio::join!(
        f.entities.update(
            original.id,
            first.revision_id,
            edit("A"),
            RevisionMeta::default()
        ),
        f.entities.update(
            original.id,
            first.revision_id,
            edit("B"),
            RevisionMeta::default()
        ),
    );
    let outcomes = [a, b];
    assert_eq!(outcomes.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        outcomes
            .iter()
            .any(|r| matches!(r, Err(Error::Conflict(_))))
    );
    assert_eq!(
        f.entities
            .revisions(original.id)
            .await
            .expect("revisions")
            .len(),
        3
    );

    let missing = f
        .entities
        .update(
            Uuid::now_v7(),
            Uuid::now_v7(),
            edit("x"),
            RevisionMeta::default(),
        )
        .await;
    assert!(matches!(missing, Err(Error::NotFound(_))));
}

#[corlith_db::test]
async fn concurrent_update_detected_at_write_time(db: Db) {
    let f = fixture(db).await;
    let original = f.article("Original").await;
    // A before_save handler that lets another writer slip in after the revision check.
    let sneaky = f.entities.clone();
    let id = original.id;
    let expected = original.revision_id;
    let fired = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let once = std::sync::Arc::clone(&fired);
    f.hooks.register(
        HOOK_BEFORE_SAVE,
        "racer",
        0,
        handler_fn(move |entity: Value| {
            let sneaky = sneaky.clone();
            let once = std::sync::Arc::clone(&once);
            async move {
                if entity["title"] == json!("Slow")
                    && !once.swap(true, std::sync::atomic::Ordering::SeqCst)
                {
                    let current = sneaky.get(id).await?;
                    sneaky
                        .update(
                            id,
                            expected,
                            EntityData {
                                title: "Fast".into(),
                                ..current.data()
                            },
                            RevisionMeta::default(),
                        )
                        .await?;
                }
                Ok(entity)
            }
        }),
    );
    let slow = f
        .entities
        .update(
            id,
            expected,
            EntityData {
                title: "Slow".into(),
                ..original.data()
            },
            RevisionMeta::default(),
        )
        .await;
    assert!(matches!(slow, Err(Error::Conflict(_))), "{slow:?}");
    assert_eq!(f.entities.get(id).await.expect("found").title, "Fast");
}

#[corlith_db::test]
async fn revisions_can_be_listed_and_reverted(db: Db) {
    let f = fixture(db).await;
    let v1 = f
        .create(
            "content",
            "article",
            "v1",
            json!({ "body": "one", "rating": 1 }),
        )
        .await;
    let mut current = v1.clone();
    for (title, body) in [("v2", "two"), ("v3", "three")] {
        let mut data = current.data();
        data.title = title.into();
        data.fields.insert("body".into(), json!(body));
        current = f
            .entities
            .update(
                current.id,
                current.revision_id,
                data,
                RevisionMeta::new(None, title),
            )
            .await
            .expect("updated");
    }
    let revisions = f.entities.revisions(v1.id).await.expect("revisions");
    let titles: Vec<&str> = revisions.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles, ["v3", "v2", "v1"]);

    let author = Uuid::now_v7();
    let reverted = f
        .entities
        .revert_to_revision(v1.id, v1.revision_id, RevisionMeta::new(Some(author), ""))
        .await
        .expect("reverted");
    assert_eq!(reverted.title, "v1");
    assert_eq!(reverted.fields, v1.fields);
    assert_ne!(reverted.revision_id, v1.revision_id);
    let latest = &f.entities.revisions(v1.id).await.expect("revisions")[0];
    assert_eq!(latest.id, reverted.revision_id);
    assert_eq!(
        latest.log,
        format!("Reverted to revision {}", v1.revision_id)
    );
    assert_eq!(latest.author_id, Some(author));

    let custom = f
        .entities
        .revert_to_revision(
            v1.id,
            revisions[0].id,
            RevisionMeta::new(None, "back to v3"),
        )
        .await
        .expect("reverted");
    assert_eq!(custom.title, "v3");
    assert_eq!(
        f.entities.revisions(v1.id).await.expect("revisions")[0].log,
        "back to v3"
    );

    let other = f.article("Other").await;
    assert!(matches!(
        f.entities
            .revert_to_revision(other.id, v1.revision_id, RevisionMeta::default())
            .await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        f.entities.get_revision(Uuid::now_v7()).await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        f.entities.revisions(Uuid::now_v7()).await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn delete_removes_entity_and_revisions(db: Db) {
    let f = fixture(db).await;
    let entity = f.article("Doomed").await;
    f.entities.delete(entity.id).await.expect("deleted");
    assert!(matches!(
        f.entities.get(entity.id).await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        f.entities.get_revision(entity.revision_id).await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        f.entities.delete(entity.id).await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn get_many_keeps_requested_order_and_skips_missing(db: Db) {
    let f = fixture(db).await;
    let a = f.article("A").await;
    let b = f.article("B").await;
    let found = f
        .entities
        .get_many(&[b.id, Uuid::now_v7(), a.id])
        .await
        .expect("found");
    assert_eq!(found, [b, a]);
    assert!(f.entities.get_many(&[]).await.expect("empty").is_empty());
}

#[corlith_db::test]
async fn saving_fails_cleanly_when_a_field_type_disappears(db: Db) {
    let f: Fixture = fixture(db).await;
    let entity = f.article("Before").await;
    f.subtypes
        .field_types()
        .remove_provider(corlith_entity::PROVIDER);
    let result = f
        .entities
        .update(
            entity.id,
            entity.revision_id,
            entity.data(),
            RevisionMeta::default(),
        )
        .await;
    assert_eq!(
        validation(result).get("fields.body"),
        ["field type `long_text` is not available"]
    );
}

#[corlith_db::test]
async fn corrupt_rows_surface_as_storage_errors(db: Db) {
    let f = fixture(db).await;
    let entity = f.article("Corrupt").await;
    let corrupt = |column: &'static str, value: Expr| {
        Query::update()
            .table("entities")
            .value(column, value)
            .and_where(Expr::col("id").eq(entity.id))
            .to_owned()
    };
    f.db.execute(&corrupt("subtype", Expr::val("Not Valid")))
        .await
        .expect("corrupt subtype");
    assert!(matches!(
        f.entities.get(entity.id).await,
        Err(Error::Storage(_))
    ));
    f.db.execute(&corrupt("subtype", Expr::val("article")))
        .await
        .expect("subtype restored");
    f.db.execute(&corrupt("fields", Expr::val(json!([]))))
        .await
        .expect("corrupt fields");
    assert!(matches!(
        f.entities.get(entity.id).await,
        Err(Error::Storage(_))
    ));
}

/// A save racing a subtype rename or deletion (found by `subtype_rename_has_no_window_under_
/// concurrency` on SQLite): the entity was read in its old subtype, which is gone by the
/// time the save looks it up. That is a concurrent change — a conflict the editor retries —
/// never a validation error about a field the editor did not touch.
#[corlith_db::test]
async fn a_save_racing_a_subtype_change_is_a_conflict(db: Db) {
    let f = fixture(db).await;
    let item = f.article("Moved meanwhile").await;
    // What the rename or deletion leaves behind for a save that read the entity before it
    // committed: the stored subtype no longer exists.
    assert!(
        f.config
            .delete("subtype.content.article")
            .await
            .expect("deleted")
    );
    let saved = f
        .entities
        .update(
            item.id,
            item.revision_id,
            item.data(),
            corlith_entity::RevisionMeta::default(),
        )
        .await;
    assert!(matches!(saved, Err(Error::Conflict(_))), "{saved:?}");
}

/// Fifth review V5: a write transaction nested in an enclosing one (the authority gate's) does
/// not run the commit marker: the enclosing transaction's owner moves the counter, once, as its
/// last write. Running it here would hold the counter's row from the middle of that transaction.
#[corlith_db::test]
async fn a_commit_marker_is_left_to_the_enclosing_transaction(db: Db) {
    use corlith_db::schema::{Column, Migration, Step, Table, Type};
    use corlith_db::{Scope, sea_query::Func};
    use corlith_entity::{DbEntityStorage, EntityService};
    use std::sync::Arc;

    const PROBE: Table = Table::new("marker_probe")
        .columns(&[Column::new("id", Type::Int), Column::new("n", Type::BigInt)])
        .primary_key(&["id"]);
    let f = fixture(db.clone()).await;
    db.migrate(&[Migration::new(
        "probe",
        "0001_marker_probe",
        &[Step::CreateTable(PROBE)],
    )])
    .await
    .expect("probe table");
    db.execute(
        &Query::insert()
            .into_table("marker_probe")
            .columns(["id", "n"])
            .values_panic([1.into(), 0_i64.into()])
            .to_owned(),
    )
    .await
    .expect("seeded");
    let marker = Query::update()
        .table("marker_probe")
        .value("n", Expr::col("n").add(1))
        .and_where(Expr::col("id").eq(1))
        .to_owned();
    let counter = || async {
        let (n,): (i64,) = db
            .fetch_one(
                &Query::select()
                    .expr(Func::max(Expr::col("n")))
                    .from("marker_probe")
                    .to_owned(),
            )
            .await
            .expect("reads");
        n
    };
    let service = |on: Db| {
        EntityService::with_storage(
            Arc::new(DbEntityStorage::new(on).with_commit_marker(marker.clone())),
            Arc::clone(&f.hooks),
            f.subtypes.clone(),
        )
    };
    // Its own transaction: the marker runs.
    service(db.clone())
        .create(
            NewEntity::new(name("content"), name("page"), EntityData::new("own")),
            RevisionMeta::default(),
        )
        .await
        .expect("created");
    assert_eq!(counter().await, 1);
    // Nested in an enclosing transaction: it does not; the enclosing one's owner does.
    let scope = Scope::begin(&db).await.expect("scope");
    service(scope.db())
        .create(
            NewEntity::new(name("content"), name("page"), EntityData::new("nested")),
            RevisionMeta::default(),
        )
        .await
        .expect("created in the scope");
    scope.commit().await.expect("committed");
    assert_eq!(counter().await, 1, "a nested transaction moved the counter");
}

/// Nineteenth review K4, K5: what the owner of the entities records beside a write (the card
/// module: a link, a consent, trimmed revisions) runs in the write's own transaction, after the
/// entity writes and before the commit marker. It is told what was written, and a failure
/// rolls back the entity and the marker with it: nobody can see the entity, or the moved
/// counter, without what was recorded beside it.
#[corlith_db::test]
async fn work_before_the_commit_commits_with_the_write_or_not_at_all(db: Db) {
    use corlith_db::schema::{Column, Migration, Step, Table, Type};
    use corlith_db::sea_query::Func;
    use corlith_entity::{BeforeCommit, DbEntityStorage, EntityService, Written};
    use std::sync::{Arc, Mutex};

    const PROBE: Table = Table::new("before_commit_probe")
        .columns(&[
            Column::new("id", Type::Uuid),
            Column::new("revision", Type::Uuid),
        ])
        .primary_key(&["id"]);

    #[derive(Debug)]
    struct Record {
        fail: bool,
        seen: Mutex<Vec<Written>>,
    }

    #[async_trait::async_trait]
    impl BeforeCommit for Record {
        async fn run(
            &self,
            tx: &mut corlith_db::Tx,
            written: &[Written],
        ) -> corlith_core::Result<()> {
            self.seen.lock().expect("lock").extend_from_slice(written);
            for item in written {
                tx.execute(
                    &Query::insert()
                        .into_table("before_commit_probe")
                        .columns(["id", "revision"])
                        .values_panic([item.entity_id.into(), item.revision_id.into()])
                        .to_owned(),
                )
                .await?;
            }
            if self.fail {
                return Err(Error::conflict("refused"));
            }
            Ok(())
        }
    }

    let f = fixture(db.clone()).await;
    db.migrate(&[Migration::new(
        "probe",
        "0001_before_commit_probe",
        &[Step::CreateTable(PROBE)],
    )])
    .await
    .expect("probe table");
    let probes = || async {
        let (n,): (i64,) = db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col("id")))
                    .from("before_commit_probe")
                    .to_owned(),
            )
            .await
            .expect("reads");
        n
    };
    let entities = || async {
        let (n,): (i64,) = db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col("id")))
                    .from("entities")
                    .to_owned(),
            )
            .await
            .expect("reads");
        n
    };
    let service = |work: Arc<Record>| {
        EntityService::with_storage(
            Arc::new(DbEntityStorage::new(db.clone()).with_before_commit(work)),
            Arc::clone(&f.hooks),
            f.subtypes.clone(),
        )
    };
    let failing = Arc::new(Record {
        fail: true,
        seen: Mutex::default(),
    });
    let refused = service(Arc::clone(&failing))
        .create(
            NewEntity::new(name("content"), name("page"), EntityData::new("refused")),
            RevisionMeta::default(),
        )
        .await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    assert_eq!(failing.seen.lock().expect("lock").len(), 1, "it ran");
    assert_eq!(entities().await, 0, "the entity went with the refusal");
    assert_eq!(probes().await, 0, "and so did what was recorded");
    let recording = Arc::new(Record {
        fail: false,
        seen: Mutex::default(),
    });
    let created = service(Arc::clone(&recording))
        .create(
            NewEntity::new(name("content"), name("page"), EntityData::new("kept")),
            RevisionMeta::default(),
        )
        .await
        .expect("created");
    assert_eq!(
        *recording.seen.lock().expect("lock"),
        [Written {
            entity_id: created.id,
            revision_id: created.revision_id,
            pending: false,
        }]
    );
    assert_eq!(probes().await, 1);
}

/// Thirty-second review Y3: the work run in a write's transaction is told about every write a
/// module records beside an entity — a pending version (marked pending; the row is unchanged)
/// and a delete, before it happens, with the revisions that go with it — so what is recorded
/// beside entities commits with each of them.
#[corlith_db::test]
async fn work_before_the_commit_sees_pending_versions_and_deletes(db: Db) {
    use corlith_entity::{BeforeCommit, DbEntityStorage, Deleting, EntityService, Written};
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct Seen {
        written: Mutex<Vec<Written>>,
        deleting: Mutex<Vec<Deleting>>,
    }

    #[async_trait::async_trait]
    impl BeforeCommit for Seen {
        async fn run(
            &self,
            _: &mut corlith_db::Tx,
            written: &[Written],
        ) -> corlith_core::Result<()> {
            self.written
                .lock()
                .expect("lock")
                .extend_from_slice(written);
            Ok(())
        }

        async fn deleting(
            &self,
            tx: &mut corlith_db::Tx,
            deleting: &[Deleting],
        ) -> corlith_core::Result<()> {
            // Before the delete: the entity is still there in the transaction.
            for one in deleting {
                assert!(
                    corlith_entity::entity_in(tx, one.entity_id)
                        .await?
                        .is_some(),
                    "told after the delete"
                );
            }
            self.deleting
                .lock()
                .expect("lock")
                .extend_from_slice(deleting);
            Ok(())
        }
    }

    let f = fixture(db.clone()).await;
    let seen = Arc::new(Seen::default());
    let service = EntityService::with_storage(
        Arc::new(DbEntityStorage::new(db.clone()).with_before_commit(Arc::clone(&seen) as _)),
        Arc::clone(&f.hooks),
        f.subtypes.clone(),
    );
    let live = service
        .create(
            NewEntity::new(name("content"), name("page"), EntityData::new("Live"))
                .in_stage(Some("published".into())),
            RevisionMeta::default(),
        )
        .await
        .expect("created");
    let pending = service
        .save_pending(
            live.id,
            live.revision_id,
            EntityData::new("Draft"),
            "draft".into(),
            RevisionMeta::default(),
        )
        .await
        .expect("pending");
    assert_eq!(
        *seen.written.lock().expect("lock"),
        [
            Written {
                entity_id: live.id,
                revision_id: live.revision_id,
                pending: false,
            },
            Written {
                entity_id: live.id,
                revision_id: pending.revision_id,
                pending: true,
            },
        ]
    );
    service.delete(live.id).await.expect("deleted");
    let deleting = seen.deleting.lock().expect("lock").clone();
    assert_eq!(deleting.len(), 1);
    assert_eq!(deleting[0].entity_id, live.id);
    assert_eq!(deleting[0].entity_type.as_str(), "content");
    let mut revisions = deleting[0].revisions.clone();
    revisions.sort();
    let mut expected = vec![live.revision_id, pending.revision_id];
    expected.sort();
    assert_eq!(revisions, expected);
}

/// Thirty-third review Z11: an entity storage that records nothing of what its entities name
/// (`DbEntityStorage::new`, `EntityService::new`) exists only with the `testing` feature; no
/// other crate's runtime code builds one — each storage is `DbEntityStorage::recorded`.
/// Thirty-fourth review: read with white space removed, so that neither a call split over
/// lines, a function path (`.map(DbEntityStorage::new)`), an import or re-export under another
/// name (`DbEntityStorage as Plain`) nor a type alias (`type Plain = DbEntityStorage;`) passes;
/// and both constructors are compiled only for tests in this crate, which re-exports neither
/// type under another name.
#[test]
fn no_runtime_code_builds_a_storage_without_a_recorder() {
    const TYPES: [&str; 2] = ["DbEntityStorage", "EntityService"];
    /// What `text` (white space removed) does that could reach a constructor without a recorder.
    fn reaches(text: &str) -> Vec<String> {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        let mut found = Vec::new();
        for name in TYPES {
            for needle in [format!("{name}::new"), format!("{name}as")] {
                if compact.contains(&needle) {
                    found.push(needle);
                }
            }
            // `type Alias = path::to::Name;`: the path before `Name;` follows an `=`.
            let terminal = format!("{name};");
            for (at, _) in compact.match_indices(&terminal) {
                let before = compact[..at]
                    .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == ':');
                if before.ends_with('=') {
                    found.push(format!("= {terminal}"));
                }
            }
        }
        found
    }
    fn walk(dir: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("readable") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).expect("source");
                for needle in reaches(&text) {
                    found.push(format!("{}: {needle}", path.display()));
                }
            }
        }
    }
    // The checks catch what they say.
    for sneaky in [
        "let s = DbEntityStorage :: new (db);",
        "storages.map(DbEntityStorage::new)",
        "pub use corlith_entity::DbEntityStorage as Plain;",
        "use corlith_entity::{EntityService as Service};",
        "type Plain = corlith_entity::DbEntityStorage;",
        "type Plain=DbEntityStorage;",
    ] {
        assert!(!reaches(sneaky).is_empty(), "missed: {sneaky}");
    }
    for fine in [
        "use corlith_entity::DbEntityStorage;",
        "let s = DbEntityStorage::recorded(db, recorder);",
        "use corlith_entity::{DbEntityStorage, EntityService};",
    ] {
        assert!(reaches(fine).is_empty(), "flagged: {fine}");
    }
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let crates = manifest.parent().expect("the crates directory");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(crates).expect("crates") {
        let dir = entry.expect("entry").path();
        if dir.ends_with("corlith-entity") {
            continue;
        }
        let src = dir.join("src");
        if src.is_dir() {
            walk(&src, &mut found);
        }
    }
    assert!(found.is_empty(), "{found:#?}");
    // In this crate: each constructor is compiled only for tests, and neither type is
    // re-exported under another name.
    for (file, owner) in [
        ("src/storage.rs", "impl DbEntityStorage {"),
        ("src/service.rs", "impl EntityService {"),
    ] {
        let text = std::fs::read_to_string(manifest.join(file)).expect("source");
        let body = &text[text.find(owner).expect("the impl")..];
        let new = body.find("pub fn new(").expect("the constructor");
        let attributes = body[..new].trim_end();
        let attributes = &attributes[attributes.rfind('}').unwrap_or(0)..];
        assert!(
            attributes.contains("#[cfg(any(test, feature = \"testing\"))]"),
            "{file}: the constructor without a recorder is not test-only"
        );
    }
    let lib = std::fs::read_to_string(manifest.join("src/lib.rs")).expect("source");
    let compact: String = lib.chars().filter(|c| !c.is_whitespace()).collect();
    for name in TYPES {
        assert!(
            !compact.contains(&format!("{name}as")),
            "lib.rs renames {name}"
        );
    }
}
