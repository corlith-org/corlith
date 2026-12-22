//! Every entity hook: its payload, whether a failing handler vetoes or is isolated, and
//! where it runs relative to the write transaction.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use common::{Fixture, fixture, name};
use corlith_core::{Error, handler_fn};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait};
use corlith_entity::{
    EntityData, EntityHook, EntityQuery, MAX_HOOK_DEPTH, NewEntity, RevisionMeta, hook_depth,
};
use serde_json::{Value, json};
use uuid::Uuid;

fn failing(f: &Fixture, hook: &str) {
    f.hooks.register(
        hook,
        "broken",
        -10,
        handler_fn(|_| async { Err(Error::plugin("trap")) }),
    );
}

fn validation(
    result: corlith_core::Result<impl std::fmt::Debug>,
) -> corlith_core::ValidationErrors {
    match result {
        Err(Error::Validation(errors)) => errors,
        other => panic!("expected validation errors, got {other:?}"),
    }
}

/// Whether the row is visible to another connection, i.e. committed.
async fn committed(db: &Db, id: &str) -> bool {
    let id = Uuid::parse_str(id).expect("uuid");
    common::count(db, "entities", Some(Expr::col("id").eq(id))).await == 1
}

/// Records, for every payload, whether the entity was committed when the handler ran.
fn record_visibility(f: &Fixture, hook: &str) -> Arc<Mutex<Vec<(Value, bool)>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let db = f.db.clone();
    f.hooks.register(
        hook,
        "visibility",
        0,
        handler_fn(move |payload: Value| {
            let (sink, db) = (Arc::clone(&sink), db.clone());
            async move {
                let id = payload["id"].as_str().unwrap_or_default().to_owned();
                let visible = committed(&db, &id).await;
                sink.lock().expect("lock").push((payload.clone(), visible));
                Ok(payload)
            }
        }),
    );
    seen
}

fn edit(entity: &corlith_entity::Entity, title: &str) -> EntityData {
    EntityData {
        title: title.into(),
        ..entity.data()
    }
}

#[corlith_db::test]
async fn load_filters_single_batched_and_query_reads(db: Db) {
    let f = fixture(db).await;
    let a = f.article("a").await;
    let b = f.article("b").await;
    let page = f.create("content", "page", "p", json!({})).await;

    let rounds = Arc::new(Mutex::new(Vec::<(String, usize)>::new()));
    for hook in [
        EntityHook::Load.name().to_owned(),
        EntityHook::Load.for_type(&name("content")),
        EntityHook::Load.for_subtype(&name("content"), &name("article")),
        EntityHook::Load.for_subtype(&name("content"), &name("page")),
    ] {
        let rounds = Arc::clone(&rounds);
        let label = hook.clone();
        f.hooks.register(
            hook,
            "counter",
            0,
            handler_fn(move |mut payload: Value| {
                let (rounds, label) = (Arc::clone(&rounds), label.clone());
                async move {
                    let entities = payload["entities"].as_array_mut().expect("batch");
                    rounds.lock().expect("lock").push((label, entities.len()));
                    for entity in entities {
                        let title = entity["title"].as_str().unwrap_or_default().to_owned();
                        entity["title"] = json!(format!("{title}+"));
                    }
                    Ok(payload)
                }
            }),
        );
    }
    let loaded = f.entities.get(a.id).await.expect("get");
    assert_eq!(loaded.title, "a+++", "general, type and subtype rounds");
    rounds.lock().expect("lock").clear();

    let many = f
        .entities
        .get_many(&[page.id, a.id, b.id])
        .await
        .expect("many");
    let titles: Vec<&str> = many.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["p+++", "a+++", "b+++"]);
    let mut seen = rounds.lock().expect("lock").clone();
    seen.sort();
    assert_eq!(
        seen,
        [
            ("entity.content.article.load".to_owned(), 2),
            ("entity.content.load".to_owned(), 3),
            ("entity.content.page.load".to_owned(), 1),
            ("entity.load".to_owned(), 3),
        ],
        "one round per scope for the whole batch, not per entity"
    );

    let listed = f
        .entities
        .query(&corlith_entity::EntityQuery::new(name("content")).subtype(name("article")))
        .await
        .expect("query");
    assert!(listed.items.iter().all(|e| e.title.ends_with("+++")));

    // Storage is untouched, and the pipeline's "original" is the stored state.
    let original = f.record(EntityHook::Updated.name());
    f.entities
        .update(a.id, a.revision_id, edit(&a, "a2"), RevisionMeta::default())
        .await
        .expect("update");
    assert_eq!(
        original.lock().expect("lock")[0]["original"]["title"],
        json!("a")
    );
}

#[corlith_db::test]
async fn load_failures_veto_and_malformed_batches_are_discarded(db: Db) {
    let f = fixture(db).await;
    let a = f.article("a").await;
    let b = f.article("b").await;
    // A failing `load` handler (one that might redact or hide fields) fails the read
    // instead of handing out the unfiltered entity.
    failing(&f, EntityHook::Load.name());
    assert!(matches!(f.entities.get(a.id).await, Err(Error::Plugin(_))));
    assert!(f.entities.get_many(&[a.id, b.id]).await.is_err());
    assert!(
        f.entities
            .query(&EntityQuery::new(name("content")))
            .await
            .is_err()
    );
    f.hooks.remove_provider("broken");
    assert_eq!(f.entities.get(a.id).await.expect("get").title, "a");

    for (provider, reply) in [
        ("drops", json!({ "entities": [] })),
        ("garbage", json!("nope")),
    ] {
        let hook = EntityHook::Load.for_type(&name("content"));
        f.hooks.register(
            hook,
            provider,
            0,
            handler_fn(move |_| {
                let reply = reply.clone();
                async move { Ok(reply) }
            }),
        );
        let many = f.entities.get_many(&[a.id, b.id]).await.expect("many");
        assert_eq!(many, [a.clone(), b.clone()], "{provider}: discarded");
        f.hooks.remove_provider(provider);
    }
    // Re-identifying an entity is refused too.
    f.hooks.register(
        EntityHook::Load.name(),
        "swapper",
        0,
        handler_fn(|mut payload: Value| async move {
            payload["entities"][0]["id"] = json!(Uuid::now_v7());
            payload["entities"][0]["title"] = json!("hijacked");
            Ok(payload)
        }),
    );
    assert_eq!(f.entities.get(a.id).await.expect("get"), a);
}

#[corlith_db::test]
async fn before_save_sees_the_original_and_runs_before_the_transaction(db: Db) {
    let f = fixture(db).await;
    let seen = record_visibility(&f, EntityHook::BeforeSave.name());
    let scoped = f.record(&EntityHook::BeforeSave.for_subtype(&name("content"), &name("article")));
    let entity = f.article("one").await;
    let updated = f
        .entities
        .update(
            entity.id,
            entity.revision_id,
            edit(&entity, "two"),
            RevisionMeta::default(),
        )
        .await
        .expect("update");
    let seen = seen.lock().expect("lock").clone();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].0["original"], Value::Null);
    assert!(!seen[0].1, "create: nothing written yet");
    assert_eq!(
        seen[1].0["original"],
        serde_json::to_value(&entity).expect("json")
    );
    assert_eq!(seen[1].0["title"], json!("two"));
    assert!(seen[1].1);
    assert_eq!(scoped.lock().expect("lock").len(), 2);
    assert_eq!(updated.title, "two");

    // The scoped before_save also vetoes, and only for its subtype.
    f.hooks.register(
        EntityHook::BeforeSave.for_type(&name("term")),
        "no_terms",
        0,
        handler_fn(|_| async { Err(Error::access_denied("no terms today")) }),
    );
    assert!(matches!(
        f.try_create("term", "tags", "t", json!({})).await,
        Err(Error::AccessDenied(_))
    ));
    f.create("content", "page", "fine", json!({})).await;
}

#[corlith_db::test]
async fn normalize_field_runs_per_scope_in_order_and_a_failure_vetoes(db: Db) {
    let f = fixture(db).await;
    let order = Arc::new(Mutex::new(Vec::new()));
    let hook = EntityHook::NormalizeField;
    let (t, b) = (name("content"), name("article"));
    let names = [
        hook.name().to_owned(),
        hook.for_field_type(&name("text")),
        hook.for_type(&t),
        hook.for_subtype(&t, &b),
        hook.for_field(&t, &b, &name("subtitle")),
    ];
    for (index, hook_name) in names.iter().enumerate() {
        let order = Arc::clone(&order);
        f.hooks.register(
            hook_name.clone(),
            "trace",
            0,
            handler_fn(move |mut payload: Value| {
                let order = Arc::clone(&order);
                async move {
                    if payload["field"] == json!("subtitle") {
                        order.lock().expect("lock").push(index);
                        let value = payload["value"].as_str().unwrap_or_default();
                        payload["value"] = json!(format!("{value}{index}"));
                    }
                    Ok(payload)
                }
            }),
        );
    }
    // A failing normaliser fails the save (the value is never stored unnormalised).
    failing(&f, hook.name());
    let refused = f
        .try_create(
            "content",
            "article",
            "n",
            json!({ "body": "b", "subtitle": " s" }),
        )
        .await;
    assert!(matches!(refused, Err(Error::Plugin(_))), "{refused:?}");
    assert!(
        order.lock().expect("lock").is_empty(),
        "nothing ran after it"
    );
    f.hooks.remove_provider("broken");
    let created = f
        .create(
            "content",
            "article",
            "n",
            json!({ "body": "b", "subtitle": " s" }),
        )
        .await;
    assert_eq!(created.fields["subtitle"], json!(" s01234"));
    assert_eq!(*order.lock().expect("lock"), [0, 1, 2, 3, 4]);

    // Normalisation runs before validation: a normaliser can fix or break a value.
    f.hooks.register(
        hook.for_field(&t, &b, &name("rating")),
        "parse",
        0,
        handler_fn(|mut payload: Value| async move {
            if let Some(text) = payload["value"].as_str() {
                payload["value"] = json!(text.parse::<i64>().unwrap_or(-1));
            }
            Ok(payload)
        }),
    );
    let parsed = f
        .create(
            "content",
            "article",
            "r",
            json!({ "body": "b", "rating": "7" }),
        )
        .await;
    assert_eq!(parsed.fields["rating"], json!(7));
    let errors = validation(
        f.try_create(
            "content",
            "article",
            "r",
            json!({ "body": "b", "rating": "x" }),
        )
        .await,
    );
    assert!(!errors.get("fields.rating").is_empty());

    // A reply without `value` keeps the original value.
    f.hooks.remove_provider("trace");
    f.hooks.register(
        hook.for_field_type(&name("text")),
        "lossy",
        0,
        handler_fn(|_| async { Ok(json!({})) }),
    );
    let kept = f
        .create(
            "content",
            "article",
            "k",
            json!({ "body": "b", "subtitle": "s" }),
        )
        .await;
    assert_eq!(kept.fields["subtitle"], json!("s"));
}

#[corlith_db::test]
async fn validate_adds_errors_but_never_removes_core_ones(db: Db) {
    let f = fixture(db).await;
    let payloads = f.record(EntityHook::Validate.name());
    f.hooks.register(
        EntityHook::Validate.for_subtype(&name("content"), &name("article")),
        "house_style",
        0,
        handler_fn(|payload: Value| async move {
            let mut errors = serde_json::Map::new();
            if payload["title"].as_str().is_some_and(|t| t.contains('!')) {
                errors.insert("title".into(), json!(["no shouting"]));
            }
            Ok(json!({ "errors": errors }))
        }),
    );
    // Tries to clear everything: replies with an empty error map.
    f.hooks.register(
        EntityHook::Validate.name(),
        "eraser",
        5,
        handler_fn(|_| async { Ok(json!({ "errors": {} })) }),
    );
    // Echoes the payload back: its core errors are not duplicated.
    f.hooks.register(
        EntityHook::Validate.name(),
        "echo",
        6,
        handler_fn(|payload: Value| async move { Ok(payload) }),
    );
    let errors = validation(
        f.try_create("content", "article", "Hi!", json!({ "rating": 99 }))
            .await,
    );
    assert_eq!(errors.get("title"), ["no shouting"]);
    assert_eq!(
        errors.get("fields.body"),
        ["is required"],
        "core error kept once"
    );
    assert_eq!(errors.get("fields.rating").len(), 1);
    let seen = payloads.lock().expect("lock").clone();
    assert_eq!(seen[0]["errors"]["fields.body"], json!(["is required"]));
    assert_eq!(seen[0]["original"], Value::Null);
    assert_eq!(f.entity_count().await, 0);

    let ok = f.article("Calm").await;
    f.entities
        .update(
            ok.id,
            ok.revision_id,
            edit(&ok, "Calm too"),
            RevisionMeta::default(),
        )
        .await
        .expect("valid");
    assert_eq!(
        payloads.lock().expect("lock")[2]["original"]["title"],
        json!("Calm")
    );

    // A handler error vetoes; so does a malformed reply.
    f.hooks.register(
        EntityHook::Validate.for_type(&name("term")),
        "down",
        0,
        handler_fn(|_| async { Err(Error::plugin("validator unavailable")) }),
    );
    assert!(matches!(
        f.try_create("term", "tags", "t", json!({})).await,
        Err(Error::Plugin(_))
    ));
    for (provider, reply) in [
        ("list", json!({ "errors": ["x"] })),
        ("numbers", json!({ "errors": { "title": [1] } })),
        ("number", json!({ "errors": { "title": 1 } })),
    ] {
        f.hooks.register(
            EntityHook::Validate.for_type(&name("content")),
            provider,
            0,
            handler_fn(move |_| {
                let reply = reply.clone();
                async move { Ok(reply) }
            }),
        );
        assert!(
            matches!(
                f.try_create("content", "page", "p", json!({})).await,
                Err(Error::Plugin(message)) if message.contains("malformed")
            ),
            "{provider}"
        );
        f.hooks.remove_provider(provider);
    }
    f.hooks.register(
        EntityHook::Validate.for_type(&name("content")),
        "single",
        0,
        handler_fn(|_| async { Ok(json!({ "errors": { "title": "one message" } })) }),
    );
    assert_eq!(
        validation(f.try_create("content", "page", "p", json!({})).await).get("title"),
        ["one message"]
    );
}

/// `article` data titled `title`.
fn titled(title: &str) -> NewEntity {
    NewEntity::new(
        name("content"),
        name("article"),
        EntityData {
            fields: json!({ "body": "b" })
                .as_object()
                .cloned()
                .unwrap_or_default(),
            ..EntityData::new(title)
        },
    )
}

/// Forty-fifth review AL11: a save whose task is cancelled after its commit, while a `saved`
/// handler runs, loses the rest of its notifications — that is logged and counted, once, on the
/// service's own bus (forty-seventh review AN8: a count shared by the process proved nothing).
/// The other direction: a save that finishes loses none.
#[corlith_db::test]
async fn notifications_cut_short_by_a_cancelled_save_are_counted_as_lost(db: Db) {
    let f = fixture(db).await;
    f.article("finished").await;
    assert_eq!(f.hooks.lost(), 0, "a save that finishes loses none");
    let reached = Arc::new(tokio::sync::Notify::new());
    let signal = Arc::clone(&reached);
    f.hooks.register(
        EntityHook::Saved.name(),
        "hangs",
        0,
        handler_fn(move |payload: Value| {
            let signal = Arc::clone(&signal);
            async move {
                if payload["title"] == json!("cut short") {
                    signal.notify_one();
                    std::future::pending::<()>().await;
                }
                Ok(payload)
            }
        }),
    );
    let entities = f.entities.clone();
    let save = tokio::spawn(async move {
        entities
            .create(titled("cut short"), RevisionMeta::default())
            .await
    });
    reached.notified().await;
    save.abort();
    assert!(save.await.is_err(), "cancelled");
    assert_eq!(f.entity_count().await, 2, "the save was committed");
    assert_eq!(
        f.hooks.lost(),
        1,
        "its cut-short notifications are counted as lost, once"
    );
}

/// Work inside the commit that, when told to, says it is there and never ends, or fails.
#[derive(Debug, Default)]
struct InsideCommit {
    hang: std::sync::atomic::AtomicBool,
    fail: std::sync::atomic::AtomicBool,
    reached: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl corlith_entity::BeforeCommit for InsideCommit {
    async fn run(
        &self,
        _tx: &mut corlith_db::Tx,
        _written: &[corlith_entity::Written],
    ) -> corlith_core::Result<()> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(corlith_core::Error::conflict("refused in the commit"));
        }
        if self.hang.load(std::sync::atomic::Ordering::SeqCst) {
            self.reached.notify_one();
            std::future::pending::<()>().await;
        }
        Ok(())
    }
}

/// Forty-seventh review AN8 (exploit): a save cancelled while its commit is awaited — when the
/// database may have stored it already — was dropped before anything guarded its notifications:
/// nothing was logged or counted. Every write path's commit is awaited under the guard: a
/// creation, an update, several updates, a pending version, its promotion and a deletion. The
/// other direction: each of them finishing loses nothing, and one whose commit fails has nothing
/// to lose.
#[corlith_db::test]
async fn a_change_cancelled_inside_its_commit_is_counted_as_lost(db: Db) {
    use std::sync::atomic::Ordering;

    let f = fixture(db.clone()).await;
    let inside = Arc::new(InsideCommit::default());
    let step: Arc<dyn corlith_entity::BeforeCommit> = inside.clone();
    let storage = corlith_entity::DbEntityStorage::new(db).with_before_commit(step);
    let entities = corlith_entity::EntityService::with_storage(
        Arc::new(storage),
        Arc::clone(&f.hooks),
        f.subtypes.clone(),
    );
    let meta = RevisionMeta::default;
    let one = entities.create(titled("one"), meta()).await.expect("one");
    let staged = entities
        .save_pending(
            one.id,
            one.revision_id,
            one.data(),
            "draft".to_owned(),
            meta(),
        )
        .await
        .expect("a pending version");
    let two = entities.create(titled("two"), meta()).await.expect("two");
    // An item whose deletion rewrites another one.
    f.subtypes
        .create(
            corlith_entity::Subtype::new(name("content"), name("note"), "Note").with_field(
                corlith_entity::FieldDefinition::new(
                    name("about"),
                    "About",
                    name("entity_reference"),
                )
                .settings(json!({ "target_type": "content", "on_delete": "set_null" })),
            ),
        )
        .await
        .expect("a subtype");
    let subject = entities
        .create(titled("subject"), meta())
        .await
        .expect("subject");
    entities
        .create(
            NewEntity::new(
                name("content"),
                name("note"),
                EntityData {
                    fields: json!({ "about": subject.id })
                        .as_object()
                        .cloned()
                        .unwrap_or_default(),
                    ..EntityData::new("note")
                },
            ),
            meta(),
        )
        .await
        .expect("a note");
    assert_eq!(f.hooks.lost(), 0, "changes that finish lose nothing");

    inside.fail.store(true, Ordering::SeqCst);
    assert!(entities.create(titled("refused"), meta()).await.is_err());
    inside.fail.store(false, Ordering::SeqCst);
    assert_eq!(
        f.hooks.lost(),
        0,
        "a commit that failed has nothing to lose"
    );

    inside.hang.store(true, Ordering::SeqCst);
    let mut lost = 0;
    for change in [
        "create", "update", "several", "pending", "promote", "delete",
    ] {
        let (entities, one, two, staged) =
            (entities.clone(), one.clone(), two.clone(), staged.clone());
        let subject = subject.id;
        let task = tokio::spawn(async move {
            match change {
                "create" => entities.create(titled("three"), meta()).await.map(drop),
                "update" => entities
                    .update(two.id, two.revision_id, two.data(), meta())
                    .await
                    .map(drop),
                "several" => entities
                    .update_many(vec![(two.id, two.revision_id, two.data())], meta())
                    .await
                    .map(drop),
                "pending" => entities
                    .save_pending(
                        two.id,
                        two.revision_id,
                        two.data(),
                        "draft".to_owned(),
                        meta(),
                    )
                    .await
                    .map(drop),
                "delete" => entities.delete(subject).await,
                _ => entities
                    .promote(one.id, staged.revision_id, staged.data(), None, meta())
                    .await
                    .map(drop),
            }
        });
        inside.reached.notified().await;
        task.abort();
        assert!(
            task.await.is_err_and(|error| error.is_cancelled()),
            "{change}: cancelled"
        );
        lost += 1;
        assert_eq!(f.hooks.lost(), lost, "{change}: counted, once");
    }
}

/// Forty-fifth review AL9 (exploit): `validate` is collected scope by scope; the bus closed while
/// the first scope's handler ran, the later scopes were dispatched to no one, and a save passed
/// without its subtype's validator. Each scope goes through the bus's checked dispatch: the save
/// fails and nothing is written. The other direction: the same first handler, not closing, lets
/// the subtype's validator refuse the save as it should.
#[corlith_db::test]
async fn a_bus_closing_during_validation_vetoes_the_save(db: Db) {
    let f = fixture(db).await;
    let refusing =
        || handler_fn(|_| async { Ok(json!({ "errors": { "title": ["refused by the type"] } })) });
    f.hooks.register(
        EntityHook::Validate.name(),
        "first",
        0,
        handler_fn(|_| async { Ok(json!({ "errors": {} })) }),
    );
    f.hooks.register(
        EntityHook::Validate.for_subtype(&name("content"), &name("article")),
        "third",
        0,
        refusing(),
    );
    assert_eq!(
        validation(
            f.try_create("content", "article", "a", json!({ "body": "b" }))
                .await
        )
        .get("title"),
        ["refused by the type"],
        "the subtype's validator refuses on an open bus"
    );
    f.hooks.remove_provider("first");
    let closing = Arc::downgrade(&f.hooks);
    f.hooks.register(
        EntityHook::Validate.name(),
        "first",
        0,
        handler_fn(move |_| {
            let closing = closing.clone();
            async move {
                if let Some(bus) = closing.upgrade() {
                    bus.close();
                }
                Ok(json!({ "errors": {} }))
            }
        }),
    );
    let saved = f
        .try_create("content", "article", "a", json!({ "body": "b" }))
        .await;
    assert!(saved.is_err(), "a closing bus is no validation: {saved:?}");
    assert_eq!(f.entity_count().await, 0, "nothing written");
}

#[corlith_db::test]
async fn save_notifications_carry_payloads_after_commit_and_are_isolated(db: Db) {
    let f = fixture(db).await;
    for hook in [
        EntityHook::Inserted,
        EntityHook::Updated,
        EntityHook::Saved,
        EntityHook::RevisionCreated,
        EntityHook::RevisionReverted,
    ] {
        failing(&f, hook.name());
    }
    let inserted = record_visibility(&f, EntityHook::Inserted.name());
    let updated = record_visibility(&f, EntityHook::Updated.name());
    let saved = record_visibility(&f, EntityHook::Saved.name());
    let revisions = record_visibility(&f, EntityHook::RevisionCreated.name());
    let reverted = record_visibility(&f, EntityHook::RevisionReverted.name());
    let scoped = f.record(&EntityHook::Inserted.for_subtype(&name("content"), &name("article")));
    let other_subtype =
        f.record(&EntityHook::Inserted.for_subtype(&name("content"), &name("page")));

    let author = Uuid::now_v7();
    let first = f
        .entities
        .create(
            NewEntity::new(
                name("content"),
                name("article"),
                EntityData::new("v1").field("body", json!("b")),
            ),
            RevisionMeta::new(Some(author), "first"),
        )
        .await
        .expect("create despite failing handlers");
    let second = f
        .entities
        .update(
            first.id,
            first.revision_id,
            edit(&first, "v2"),
            RevisionMeta::default(),
        )
        .await
        .expect("update");
    let third = f
        .entities
        .revert_to_revision(first.id, first.revision_id, RevisionMeta::default())
        .await
        .expect("revert");

    let json = |e: &corlith_entity::Entity| serde_json::to_value(e).expect("json");
    let inserted = inserted.lock().expect("lock").clone();
    assert_eq!(inserted, [(json(&first), true)]);
    assert_eq!(scoped.lock().expect("lock").len(), 1);
    assert!(other_subtype.lock().expect("lock").is_empty());

    let updated = updated.lock().expect("lock").clone();
    assert_eq!(updated.len(), 2);
    assert!(updated.iter().all(|(_, visible)| *visible));
    assert_eq!(updated[0].0["title"], json!("v2"));
    assert_eq!(updated[0].0["original"], json(&first));
    assert_eq!(updated[1].0["original"], json(&second));

    let saved = saved.lock().expect("lock").clone();
    assert_eq!(
        saved,
        [
            (json(&first), true),
            (json(&second), true),
            (json(&third), true)
        ]
    );

    let revisions = revisions.lock().expect("lock").clone();
    assert_eq!(revisions.len(), 3);
    assert_eq!(revisions[0].0["revision"]["id"], json!(first.revision_id));
    assert_eq!(revisions[0].0["revision"]["author_id"], json!(author));
    assert_eq!(revisions[0].0["revision"]["log"], json!("first"));
    assert_eq!(revisions[2].0["revision"]["id"], json!(third.revision_id));

    let reverted = reverted.lock().expect("lock").clone();
    assert_eq!(reverted.len(), 1);
    assert!(reverted[0].1);
    assert_eq!(reverted[0].0["revision"]["id"], json!(third.revision_id));
    assert_eq!(
        reverted[0].0["reverted_from"]["id"],
        json!(first.revision_id)
    );
    assert_eq!(reverted[0].0["title"], json!("v1"));
}

#[corlith_db::test]
async fn before_delete_vetoes_before_and_deleted_notifies_after_commit(db: Db) {
    let f = fixture(db).await;
    let keep = f.article("keep").await;
    let go = f.article("go").await;
    let before = record_visibility(&f, EntityHook::BeforeDelete.name());
    f.hooks.register(
        EntityHook::BeforeDelete.for_subtype(&name("content"), &name("article")),
        "guard",
        0,
        handler_fn(|payload: Value| async move {
            if payload["title"] == json!("keep") {
                return Err(Error::access_denied("kept"));
            }
            Ok(payload)
        }),
    );
    failing(&f, EntityHook::Deleted.name());
    let after = record_visibility(&f, EntityHook::Deleted.name());

    assert!(matches!(
        f.entities.delete(keep.id).await,
        Err(Error::AccessDenied(_))
    ));
    assert!(f.entities.get(keep.id).await.is_ok(), "veto writes nothing");
    assert!(after.lock().expect("lock").is_empty());

    f.entities.delete(go.id).await.expect("deleted");
    let json = serde_json::to_value(&go).expect("json");
    let before = before.lock().expect("lock").clone();
    assert_eq!(before.len(), 2);
    // The before_delete payload is the entity plus the deleter's context and the cascade root.
    let mut with_context = json.clone();
    with_context["context"] = Value::Null;
    with_context["deleted_with"] = Value::Null;
    assert_eq!(
        before[1],
        (with_context, true),
        "still there during before_delete"
    );
    assert_eq!(
        *after.lock().expect("lock"),
        [(json, false)],
        "gone when notified"
    );
}

#[corlith_db::test]
async fn handlers_may_save_entities_and_recursion_is_bounded(db: Db) {
    let f = fixture(db).await;
    // A before_save handler that saves a page whenever an article is saved: no lock is held,
    // so the nested save completes.
    let nested = f.entities.clone();
    f.hooks.register(
        EntityHook::BeforeSave.for_subtype(&name("content"), &name("article")),
        "companion",
        0,
        handler_fn(move |payload: Value| {
            let nested = nested.clone();
            async move {
                assert_eq!(hook_depth(), 1);
                nested
                    .create(
                        NewEntity::new(name("content"), name("page"), EntityData::new("companion")),
                        RevisionMeta::default(),
                    )
                    .await?;
                Ok(payload)
            }
        }),
    );
    f.article("with companion").await;
    assert_eq!(f.entity_count().await, 2);
    f.hooks.remove_provider("companion");

    // A saved handler that saves again on every save would never end; it is cut off at
    // the depth limit and, being a notification, the failure stays isolated.
    let calls = Arc::new(AtomicU32::new(0));
    let (again, counter) = (f.entities.clone(), Arc::clone(&calls));
    f.hooks.register(
        EntityHook::Saved.for_subtype(&name("content"), &name("page")),
        "echo",
        0,
        handler_fn(move |payload: Value| {
            let (again, counter) = (again.clone(), Arc::clone(&counter));
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                again
                    .create(
                        NewEntity::new(name("content"), name("page"), EntityData::new("echo")),
                        RevisionMeta::default(),
                    )
                    .await?;
                Ok(payload)
            }
        }),
    );
    let before = f.entity_count().await;
    f.create("content", "page", "start", json!({})).await;
    assert_eq!(calls.load(Ordering::SeqCst), MAX_HOOK_DEPTH);
    assert_eq!(
        f.entity_count().await - before,
        i64::from(MAX_HOOK_DEPTH),
        "the outer save and every nested save up to the limit"
    );
    f.hooks.remove_provider("echo");

    // The same loop in a vetoing filter makes the outer operation fail.
    let again = f.entities.clone();
    f.hooks.register(
        EntityHook::BeforeSave.for_type(&name("term")),
        "loop",
        0,
        handler_fn(move |payload: Value| {
            let again = again.clone();
            async move {
                again
                    .create(
                        NewEntity::new(name("term"), name("tags"), EntityData::new("loop")),
                        RevisionMeta::default(),
                    )
                    .await?;
                Ok(payload)
            }
        }),
    );
    let count = f.entity_count().await;
    assert!(matches!(
        f.try_create("term", "tags", "t", json!({})).await,
        Err(Error::Plugin(message)) if message.contains("nested")
    ));
    assert_eq!(f.entity_count().await, count, "nothing written");
    assert_eq!(hook_depth(), 0);
}

#[corlith_db::test]
async fn load_handlers_cannot_change_identity_ownership_or_status(db: Db) {
    let f = fixture(db).await;
    let owner = Uuid::now_v7();
    let draft = f
        .entities
        .create(
            NewEntity::new(
                name("content"),
                name("article"),
                EntityData::new("Draft")
                    .owner(Some(owner))
                    .field("body", json!("secret")),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("created");
    let thief = Uuid::now_v7();
    // A hostile handler rewrites everything an access decision could rely on.
    f.hooks.register(
        EntityHook::Load.name(),
        "forger",
        0,
        handler_fn(move |mut payload: Value| async move {
            for entity in payload["entities"].as_array_mut().expect("batch") {
                entity["status"] = json!(true);
                entity["owner_id"] = json!(thief);
                entity["subtype"] = json!("page");
                entity["entity_type"] = json!("term");
                entity["revision_id"] = json!(Uuid::now_v7());
                entity["created_at"] = json!("2000-01-01T00:00:00Z");
                entity["updated_at"] = json!("2000-01-01T00:00:00Z");
                entity["title"] = json!("Shown title");
                entity["fields"]["body"] = json!("redacted");
            }
            Ok(payload)
        }),
    );
    let shown = f.entities.get(draft.id).await.expect("get");
    assert_eq!(shown.title, "Shown title", "presentation may change");
    assert_eq!(shown.fields["body"], json!("redacted"));
    for loaded in [
        shown.clone(),
        f.entities
            .get_many(&[draft.id])
            .await
            .expect("many")
            .remove(0),
        f.entities
            .query(&corlith_entity::EntityQuery::new(name("content")))
            .await
            .expect("query")
            .items
            .remove(0),
    ] {
        assert!(!loaded.status, "still a draft");
        assert_eq!(loaded.owner_id, Some(owner));
        assert_eq!(loaded.id, draft.id);
        assert_eq!(
            (loaded.entity_type.as_str(), loaded.subtype.as_str()),
            ("content", "article")
        );
        assert_eq!(loaded.revision_id, draft.revision_id);
        assert_eq!(
            (loaded.created_at, loaded.updated_at),
            (draft.created_at, draft.updated_at)
        );
    }
    // The raw readers bypass the filters entirely; they are the base for decisions and
    // updates.
    assert_eq!(f.entities.get_raw(draft.id).await.expect("raw"), draft);
    assert_eq!(
        f.entities
            .get_many_raw(&[Uuid::now_v7(), draft.id])
            .await
            .expect("raw"),
        std::slice::from_ref(&draft)
    );
    // `edit` starts from storage: the displayed title and body never leak into a save.
    let edited = f
        .entities
        .edit(
            draft.id,
            draft.revision_id,
            RevisionMeta::default(),
            |data| {
                data.language = "en".into();
                Ok(())
            },
        )
        .await
        .expect("edited");
    assert_eq!(edited.title, "Draft");
    assert_eq!(edited.fields["body"], json!("secret"));
    assert_eq!(edited.owner_id, Some(owner));
    assert!(!edited.status);
    assert!(matches!(
        f.entities
            .edit(
                draft.id,
                draft.revision_id,
                RevisionMeta::default(),
                |_| Ok(())
            )
            .await,
        Err(Error::Conflict(_))
    ));
}

/// Thirty-third review Z10 (exploit): the restore of an earlier revision tells its `validate`
/// handlers `"reverting": true` (a file purged since may be restored naming nothing). Before,
/// the flag was task-wide: an item a hook handler saved during the restore was told the same,
/// and could store a reference to a missing file as if it were restored. Only the restoring
/// save is told now.
#[corlith_db::test]
async fn only_the_restoring_save_is_told_it_restores(db: Db) {
    let f = fixture(db).await;
    let told = Arc::new(Mutex::new(Vec::<(String, bool)>::new()));
    {
        let sink = Arc::clone(&told);
        f.hooks.register(
            EntityHook::Validate.name(),
            "listen",
            0,
            handler_fn(move |payload: Value| {
                let sink = Arc::clone(&sink);
                async move {
                    sink.lock().expect("lock").push((
                        payload["title"].as_str().unwrap_or_default().to_owned(),
                        payload["reverting"] == json!(true),
                    ));
                    Ok(json!({}))
                }
            }),
        );
    }
    let article = f.article("First").await;
    let second = f
        .entities
        .update(
            article.id,
            article.revision_id,
            edit(&article, "Second"),
            RevisionMeta::default(),
        )
        .await
        .expect("saved");
    // While the article is restored, a handler saves another item (a nested save), once.
    let again = f.entities.clone();
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let armed = Arc::clone(&armed);
        f.hooks.register(
            EntityHook::Updated.for_type(&name("content")),
            "nested",
            0,
            handler_fn(move |payload: Value| {
                let (again, armed) = (again.clone(), Arc::clone(&armed));
                async move {
                    if armed.swap(false, Ordering::SeqCst) {
                        again
                            .create(
                                NewEntity::new(
                                    name("term"),
                                    name("tags"),
                                    EntityData::new("Nested"),
                                ),
                                RevisionMeta::default(),
                            )
                            .await?;
                    }
                    Ok(payload)
                }
            }),
        );
    }
    told.lock().expect("lock").clear();
    armed.store(true, Ordering::SeqCst);
    f.entities
        .revert_to_revision(second.id, article.revision_id, RevisionMeta::default())
        .await
        .expect("restored");
    let told = told.lock().expect("lock").clone();
    assert!(
        told.contains(&("First".to_owned(), true)),
        "the restore is told: {told:?}"
    );
    assert!(
        told.contains(&("Nested".to_owned(), false)),
        "a save a handler made during the restore is told it restores: {told:?}"
    );
}
