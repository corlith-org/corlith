//! Working copies and scheduled publishing at the kernel level, on every backend. Adversarial
//! cases first: a working copy read or previewed by someone else or by an anonymous visitor,
//! hidden fields smuggled into a copy, unbounded copies; a schedule run after its account
//! lost the permission or was blocked, and the same schedule run twice (also concurrently and
//! after a crash).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use corlith_auth::{NewRole, NewUser, Principal, User, UserStatus, UserUpdate};
use corlith_core::{Error, Identifier, handler_fn};
use corlith_db::Db;
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_kernel::editorial::schedule::{self, Action};
use corlith_kernel::editorial::working::{self, Draft, Subject};
use corlith_kernel::editorial::{
    self, MAX_PER_ACCOUNT, PUBLISHING_SCHEDULE, SCHEDULES, WORKING_COPIES,
};
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use serde_json::{Map, Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

/// [`app`] with the kernel's clock standing still at the present: the autosave and preview
/// budgets (token buckets timed by that clock) regain nothing however slowly the test runs.
async fn still_app(db: Db) -> App {
    AppBuilder::testing(db)
        .clock(corlith_cache::ManualClock::new(chrono::Utc::now()))
        .build()
        .await
        .expect("builds")
}

async fn role(ctx: &AppContext, name: &str, permissions: &[&str]) {
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: name.to_owned(),
            label: name.to_owned(),
            position: 0,
            is_admin: false,
        },
    )
    .await
    .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            name,
            permissions.iter().copied(),
        )
        .await
        .expect("grants");
}

async fn user(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            roles.iter().copied(),
        )
        .await
        .expect("roles");
    user
}

async fn principal(ctx: &AppContext, user: Option<&User>) -> Principal {
    ctx.access
        .principal_for(user.map(|user| user.id))
        .await
        .expect("principal")
}

/// A `story` subtype with a `body` composition and a `secret` text hidden from non-editors.
async fn stories(ctx: &AppContext) -> Subtype {
    let subtype = Subtype::new(name("content"), name("story"), "Story")
        .with_field(FieldDefinition::new(
            name("body"),
            "Body",
            name("composition"),
        ))
        .with_field(FieldDefinition::new(name("secret"), "Secret", name("text")))
        .with_field(FieldDefinition::new(
            name("count"),
            "Count",
            name("integer"),
        ));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype")
}

async fn writer(ctx: &AppContext, username: &str) -> User {
    if ctx.roles.get("writer").await.is_err() {
        role(
            ctx,
            "writer",
            &[
                "content.story.create",
                "content.story.edit_any",
                "content.view_published",
                "content.view_unpublished",
                "text.format.basic.use",
                PUBLISHING_SCHEDULE,
            ],
        )
        .await;
    }
    user(ctx, username, &["writer"]).await
}

fn fields(value: Value) -> Map<String, Value> {
    let Value::Object(map) = value else {
        panic!("fields must be an object")
    };
    map
}

async fn story(ctx: &AppContext, who: &Principal, title: &str, published: bool) -> Entity {
    ctx.entity_access
        .create(
            who,
            name("content"),
            name("story"),
            EntityEdit {
                title: title.to_owned(),
                published,
                fields: fields(json!({
                    "body": { "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": "First" }] }] },
                    "secret": "kept",
                })),
            },
        )
        .await
        .expect("story")
}

fn draft(title: &str, body: &str) -> Draft {
    Draft {
        title: title.to_owned(),
        published: false,
        fields: fields(json!({
            "body": { "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": body }] }] },
        })),
    }
}

/// `secret` hidden from everyone but administrators (field access).
fn hide_secret(ctx: &AppContext) {
    ctx.hooks.register(
        "entity.content.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            Ok(if payload["context"]["admin"] == json!(true) {
                json!({ "hidden": [] })
            } else {
                json!({ "hidden": ["secret"] })
            })
        }),
    );
}

#[corlith_db::test]
async fn a_working_copy_is_its_authors_alone(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    hide_secret(ctx);
    let alice = writer(ctx, "alice").await;
    let bob = writer(ctx, "bob").await;
    let (alice, bob, anonymous) = (
        principal(ctx, Some(&alice)).await,
        principal(ctx, Some(&bob)).await,
        principal(ctx, None).await,
    );
    let item = story(ctx, &alice, "Story", false).await;
    let subject = Subject::Item {
        entity_type: name("content"),
        id: item.id,
    };
    // A hidden field smuggled into the copy is not stored; an unknown one neither.
    let mut smuggled = draft("Story", "Alice's edit");
    smuggled
        .fields
        .insert("secret".into(), json!("overwritten"));
    smuggled.fields.insert("nope".into(), json!(1));
    let saved = working::save(
        ctx,
        &alice,
        &subject,
        "default",
        Some(item.revision_id),
        None,
        smuggled,
    )
    .await
    .expect("saved");
    assert!(!saved.conflict);
    let copy = working::find(ctx, &alice, &subject)
        .await
        .expect("found")
        .expect("a copy");
    assert!(!copy.draft.fields.contains_key("secret"));
    assert!(!copy.draft.fields.contains_key("nope"));
    assert_eq!(copy.draft.title, "Story");
    // The item itself is unchanged.
    assert_eq!(
        ctx.entities.get_raw(item.id).await.expect("item").fields["body"]["parts"][0]["text"][0]["text"],
        json!("First")
    );
    // Another editor of the same item has no copy and cannot preview Alice's.
    assert!(
        working::find(ctx, &bob, &subject)
            .await
            .expect("ok")
            .is_none()
    );
    assert!(matches!(
        working::preview_item(ctx, &bob, &subject).await,
        Err(Error::NotFound(_))
    ));
    assert!(!working::discard(ctx, &bob, &subject).await.expect("ok"));
    assert!(
        working::find(ctx, &alice, &subject)
            .await
            .expect("ok")
            .is_some()
    );
    // Anonymous visitors get nothing at all.
    assert!(working::find(ctx, &anonymous, &subject).await.is_err());
    assert!(
        working::preview_item(ctx, &anonymous, &subject)
            .await
            .is_err()
    );
    assert!(
        working::save(
            ctx,
            &anonymous,
            &subject,
            "default",
            None,
            None,
            draft("x", "x")
        )
        .await
        .is_err()
    );
    // Alice's preview shows her unsaved values (never published).
    let (preview, _) = working::preview_item(ctx, &alice, &subject)
        .await
        .expect("preview");
    assert_eq!(
        preview.fields["body"]["parts"][0]["text"][0]["text"],
        json!("Alice's edit")
    );
    assert!(!preview.status);
    assert!(!ctx.entities.get_raw(item.id).await.expect("item").status);
    // Values are checked like a save's (but an incomplete draft is fine).
    let mut bad = draft("Story", "x");
    bad.fields.insert("count".into(), json!("many"));
    assert!(matches!(
        working::save(
            ctx,
            &alice,
            &subject,
            "default",
            Some(item.revision_id),
            None,
            bad
        )
        .await,
        Err(Error::Validation(_))
    ));
    let mut bad = draft("Story", "x");
    bad.fields.insert(
        "body".into(),
        json!({ "parts": [{ "kind": "html", "id": "h", "html": "<script>" }] }),
    );
    assert!(matches!(
        working::save(
            ctx,
            &alice,
            &subject,
            "default",
            Some(item.revision_id),
            None,
            bad
        )
        .await,
        Err(Error::Validation(_))
    ));
    // Discarded by its author.
    assert!(working::discard(ctx, &alice, &subject).await.expect("ok"));
    assert!(
        working::find(ctx, &alice, &subject)
            .await
            .expect("ok")
            .is_none()
    );
}

#[corlith_db::test]
async fn a_newer_revision_is_reported_as_a_conflict(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice = writer(ctx, "alice").await;
    let bob = writer(ctx, "bob").await;
    let (alice, bob) = (
        principal(ctx, Some(&alice)).await,
        principal(ctx, Some(&bob)).await,
    );
    let item = story(ctx, &alice, "Story", false).await;
    let subject = Subject::Item {
        entity_type: name("content"),
        id: item.id,
    };
    working::save(
        ctx,
        &alice,
        &subject,
        "default",
        Some(item.revision_id),
        None,
        draft("A", "a"),
    )
    .await
    .expect("saved");
    // Bob saves the item meanwhile.
    ctx.entity_access
        .update(
            &bob,
            item.id,
            item.revision_id,
            EntityEdit {
                title: "Bob's".into(),
                published: false,
                fields: item.fields.clone(),
            },
        )
        .await
        .expect("bob saves");
    let copy = working::find(ctx, &alice, &subject)
        .await
        .expect("ok")
        .expect("copy");
    assert!(copy.conflict, "the copy predates Bob's revision");
    let saved = working::save(
        ctx,
        &alice,
        &subject,
        "default",
        Some(item.revision_id),
        Some(copy.updated_at),
        draft("A", "b"),
    )
    .await
    .expect("saved");
    assert!(saved.conflict);
    // Saving the old revision through the form is refused as stale (no silent overwrite).
    assert!(matches!(
        ctx.entity_access
            .update(
                &alice,
                item.id,
                item.revision_id,
                EntityEdit {
                    title: "A".into(),
                    published: false,
                    fields: item.fields.clone()
                }
            )
            .await,
        Err(Error::Conflict(_))
    ));
}

#[corlith_db::test]
async fn working_copies_are_bounded_per_account_and_pruned(db: Db) {
    let app = still_app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice = writer(ctx, "alice").await;
    let alice = principal(ctx, Some(&alice)).await;
    let mut items = Vec::new();
    for index in 0..(MAX_PER_ACCOUNT + 2) {
        let item = story(ctx, &alice, &format!("S{index}"), false).await;
        let subject = Subject::Item {
            entity_type: name("content"),
            id: item.id,
        };
        working::save(
            ctx,
            &alice,
            &subject,
            "default",
            Some(item.revision_id),
            None,
            draft("x", "y"),
        )
        .await
        .expect("saved");
        items.push(item);
    }
    let (count,): (i64,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(Expr::col("id").count())
                .from(WORKING_COPIES)
                .to_owned(),
        )
        .await
        .expect("count");
    assert_eq!(count, MAX_PER_ACCOUNT);
    // The oldest went.
    let first = Subject::Item {
        entity_type: name("content"),
        id: items[0].id,
    };
    assert!(
        working::find(ctx, &alice, &first)
            .await
            .expect("ok")
            .is_none()
    );
    // Pruning: copies of deleted items, and copies older than the retention.
    let last = items.last().expect("items");
    ctx.entities.delete(last.id).await.expect("deleted");
    let old = items[5].id;
    ctx.db
        .execute(
            &Query::update()
                .table(WORKING_COPIES)
                .value(
                    "updated_at",
                    Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::days(60)),
                )
                .and_where(Expr::col("entity_id").eq(old))
                .to_owned(),
        )
        .await
        .expect("aged");
    let pruned = working::prune(ctx).await.expect("pruned");
    assert_eq!(pruned, 2);
    // Autosaves are rate-limited per account: a burst, then one a second.
    let item = &items[10];
    let subject = Subject::Item {
        entity_type: name("content"),
        id: item.id,
    };
    let mut throttled = false;
    let mut seen = working::last_saved(ctx, &alice, &subject)
        .await
        .expect("ok");
    for _ in 0..10 {
        match working::save(
            ctx,
            &alice,
            &subject,
            "default",
            Some(item.revision_id),
            seen,
            draft("x", "z"),
        )
        .await
        {
            Ok(saved) => seen = Some(saved.saved_at),
            Err(Error::Validation(errors)) => {
                assert!(!errors.get("working_copy").is_empty());
                throttled = true;
                break;
            }
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert!(throttled, "a burst of autosaves is limited");
}

/// Make every pending schedule due (its time a minute ago, by the database clock).
async fn make_due(ctx: &AppContext) {
    ctx.db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value(
                    "run_at",
                    Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::minutes(5)),
                )
                .and_where(Expr::col("state").eq("pending"))
                .to_owned(),
        )
        .await
        .expect("due");
}

async fn state_of(ctx: &AppContext, id: Uuid) -> (String, Option<String>) {
    ctx.db
        .fetch_one(
            &Query::select()
                .columns(["state", "outcome"])
                .from(SCHEDULES)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await
        .expect("schedule")
}

/// The revision of item `id` as its scheduler sees it now (a schedule binds to it).
async fn seen(ctx: &AppContext, id: Uuid) -> Option<Uuid> {
    Some(ctx.entities.get_raw(id).await.expect("item").revision_id)
}

fn soon() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() + chrono::TimeDelta::hours(1)
}

#[corlith_db::test]
async fn a_schedule_runs_once_as_its_account_with_the_normal_hooks(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice_user = writer(ctx, "alice").await;
    let alice = principal(ctx, Some(&alice_user)).await;
    let item = story(ctx, &alice, "Story", false).await;
    let saves = Arc::new(AtomicUsize::new(0));
    {
        let saves = Arc::clone(&saves);
        ctx.hooks.register(
            "entity.content.story.saved",
            "probe",
            0,
            handler_fn(move |_payload: Value| {
                let saves = Arc::clone(&saves);
                async move {
                    saves.fetch_add(1, Ordering::SeqCst);
                    Ok(Value::Null)
                }
            }),
        );
    }
    // Times in the past are refused; scheduling needs the permission.
    assert!(matches!(
        schedule::set(
            ctx,
            &alice,
            &Actor::principal(&alice),
            &name("content"),
            item.id,
            Action::Publish,
            Some(chrono::Utc::now() - chrono::TimeDelta::hours(1)),
            seen(ctx, item.id).await,
        )
        .await,
        Err(Error::Validation(_))
    ));
    role(
        ctx,
        "plain_editor",
        &["content.story.edit_any", "content.view_unpublished"],
    )
    .await;
    let carol = user(ctx, "carol", &["plain_editor"]).await;
    let carol = principal(ctx, Some(&carol)).await;
    assert!(matches!(
        schedule::set(
            ctx,
            &carol,
            &Actor::principal(&carol),
            &name("content"),
            item.id,
            Action::Publish,
            Some(soon()),
            seen(ctx, item.id).await,
        )
        .await,
        Err(Error::AccessDenied(_))
    ));
    let scheduled = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Publish,
        Some(soon()),
        seen(ctx, item.id).await,
    )
    .await
    .expect("set")
    .expect("a schedule");
    // Two runs that both saw the row due (a stale read on each of two instances): the
    // compare-and-swap gives it to exactly one.
    {
        let probe = story(ctx, &alice, "Probe", false).await;
        let raced = schedule::set(
            ctx,
            &alice,
            &Actor::principal(&alice),
            &name("content"),
            probe.id,
            Action::Publish,
            Some(soon()),
            seen(ctx, probe.id).await,
        )
        .await
        .expect("set")
        .expect("a schedule");
        ctx.db
            .execute(
                &Query::update()
                    .table(SCHEDULES)
                    .value(
                        "run_at",
                        Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::minutes(5)),
                    )
                    .and_where(Expr::col("id").eq(raced.id))
                    .to_owned(),
            )
            .await
            .expect("due");
        let at = chrono::Utc::now();
        let first = schedule::claim(ctx, raced.id, at).await.expect("claim");
        let second = schedule::claim(ctx, raced.id, at).await.expect("claim");
        assert!(first.is_some() && second.is_none(), "claimed twice");
        // Hand it back so the rest of the test sees one pending schedule only.
        schedule::set(
            ctx,
            &alice,
            &Actor::principal(&alice),
            &name("content"),
            probe.id,
            Action::Publish,
            None,
            None,
        )
        .await
        .expect("cleared");
        ctx.db
            .execute(
                &Query::update()
                    .table(SCHEDULES)
                    .value("state", "cancelled")
                    .and_where(Expr::col("id").eq(raced.id))
                    .to_owned(),
            )
            .await
            .expect("cancelled");
    }
    // Only the scheduled change counts from here.
    saves.store(0, Ordering::SeqCst);
    // Not due yet: nothing happens.
    assert_eq!(schedule::run_due(ctx).await.expect("run"), 0);
    make_due(ctx).await;
    // Two runs at once (two instances): the item is saved once.
    let (a, b) = tokio::join!(schedule::run_due(ctx), schedule::run_due(ctx));
    assert_eq!(a.expect("run") + b.expect("run"), 1);
    assert_eq!(saves.load(Ordering::SeqCst), 1);
    let published = ctx.entities.get_raw(item.id).await.expect("item");
    assert!(published.status);
    assert_eq!(state_of(ctx, scheduled.id).await.0, "done");
    // And again later: nothing more.
    assert_eq!(schedule::run_due(ctx).await.expect("run"), 0);
    assert_eq!(saves.load(Ordering::SeqCst), 1);
    // The revision is the account's own.
    let revisions = ctx.entities.revisions(item.id).await.expect("revisions");
    assert!(
        revisions
            .iter()
            .any(|revision| revision.author_id == Some(alice_user.id))
    );
    // Audited.
    let page = audit_log(
        ctx,
        &AuditQuery {
            limit: 200,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    let actions: Vec<&str> = page
        .entries
        .iter()
        .map(|entry| entry.action.as_str())
        .collect();
    assert!(
        actions.contains(&schedule::SCHEDULE_SET.name()),
        "{actions:?}"
    );
    assert!(
        actions.contains(&schedule::SCHEDULE_RUN.name()),
        "{actions:?}"
    );
}

#[corlith_db::test]
async fn a_schedule_whose_account_lost_its_rights_does_nothing(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice_user = writer(ctx, "alice").await;
    let bob_user = writer(ctx, "bob").await;
    let alice = principal(ctx, Some(&alice_user)).await;
    let bob = principal(ctx, Some(&bob_user)).await;
    let first = story(ctx, &alice, "First", false).await;
    let second = story(ctx, &alice, "Second", true).await;
    let one = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        first.id,
        Action::Publish,
        Some(soon()),
        seen(ctx, first.id).await,
    )
    .await
    .expect("set")
    .expect("schedule");
    let two = schedule::set(
        ctx,
        &bob,
        &Actor::principal(&bob),
        &name("content"),
        second.id,
        Action::Unpublish,
        Some(soon()),
        seen(ctx, second.id).await,
    )
    .await
    .expect("set")
    .expect("schedule");
    // Alice loses the scheduling permission; Bob is blocked.
    role(
        ctx,
        "editor_only",
        &["content.story.edit_any", "content.view_unpublished"],
    )
    .await;
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            alice_user.id,
            ["editor_only"],
        )
        .await
        .expect("roles");
    ctx.users
        .update(
            &corlith_auth::testing::authorized(),
            bob_user.id,
            UserUpdate {
                username: None,
                email: None,
                status: Some(UserStatus::Blocked),
            },
        )
        .await
        .expect("blocked");
    make_due(ctx).await;
    assert_eq!(schedule::run_due(ctx).await.expect("run"), 2);
    assert!(!ctx.entities.get_raw(first.id).await.expect("item").status);
    assert!(ctx.entities.get_raw(second.id).await.expect("item").status);
    let (state, outcome) = state_of(ctx, one.id).await;
    assert_eq!(state, "skipped");
    assert!(outcome.unwrap_or_default().contains("schedule publishing"));
    let (state, outcome) = state_of(ctx, two.id).await;
    assert_eq!(state, "skipped");
    assert!(outcome.unwrap_or_default().contains("blocked"));
    let page = audit_log(
        ctx,
        &AuditQuery {
            limit: 200,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert_eq!(
        page.entries
            .iter()
            .filter(|entry| entry.action == schedule::SCHEDULE_SKIP.name())
            .count(),
        2
    );
}

#[corlith_db::test]
async fn a_schedule_left_running_by_a_crash_is_taken_over_once(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice = writer(ctx, "alice").await;
    let alice = principal(ctx, Some(&alice)).await;
    let item = story(ctx, &alice, "Story", true).await;
    let scheduled = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Unpublish,
        Some(soon()),
        seen(ctx, item.id).await,
    )
    .await
    .expect("set")
    .expect("schedule");
    make_due(ctx).await;
    // A process claimed it and died: its claim is still valid, so nobody takes it.
    ctx.db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value("state", "running")
                .value(
                    "claimed_until",
                    Timestamp::saturating(chrono::Utc::now() + chrono::TimeDelta::minutes(4)),
                )
                .and_where(Expr::col("id").eq(scheduled.id))
                .to_owned(),
        )
        .await
        .expect("claimed");
    assert_eq!(schedule::run_due(ctx).await.expect("run"), 0);
    assert!(ctx.entities.get_raw(item.id).await.expect("item").status);
    // Its claim runs out: the next run takes it over and finishes it.
    ctx.db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value(
                    "claimed_until",
                    Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::minutes(1)),
                )
                .and_where(Expr::col("id").eq(scheduled.id))
                .to_owned(),
        )
        .await
        .expect("expired");
    assert_eq!(schedule::run_due(ctx).await.expect("run"), 1);
    assert!(!ctx.entities.get_raw(item.id).await.expect("item").status);
    assert_eq!(state_of(ctx, scheduled.id).await.0, "done");
    // Setting a new time replaces the pending one; clearing cancels it.
    let again = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Publish,
        Some(soon()),
        seen(ctx, item.id).await,
    )
    .await
    .expect("set")
    .expect("schedule");
    schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Publish,
        Some(soon() + chrono::TimeDelta::hours(1)),
        seen(ctx, item.id).await,
    )
    .await
    .expect("replaced");
    assert_eq!(state_of(ctx, again.id).await.0, "cancelled");
    assert_eq!(
        schedule::pending_for(ctx, item.id)
            .await
            .expect("pending")
            .len(),
        1
    );
    schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Publish,
        None,
        None,
    )
    .await
    .expect("cleared");
    assert!(
        schedule::pending_for(ctx, item.id)
            .await
            .expect("pending")
            .is_empty()
    );
}

#[corlith_db::test]
async fn the_site_time_zone_is_configuration_changed_through_the_gate(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice = writer(ctx, "alice").await;
    let settings = editorial::settings(ctx).await.expect("settings");
    assert_eq!(settings.time_zone, "UTC");
    // Without `publishing.administer`: refused.
    assert!(
        editorial::save_settings(
            ctx,
            &Actor::unattended(alice.id),
            editorial::Settings {
                time_zone: "Europe/Berlin".into()
            }
        )
        .await
        .is_err()
    );
    assert!(
        editorial::save_settings(
            ctx,
            &Actor::testing_operator(),
            editorial::Settings {
                time_zone: "Not/AZone".into()
            }
        )
        .await
        .is_err()
    );
    editorial::save_settings(
        ctx,
        &Actor::testing_operator(),
        editorial::Settings {
            time_zone: "Europe/Berlin".into(),
        },
    )
    .await
    .expect("saved");
    assert_eq!(
        editorial::settings(ctx).await.expect("settings").time_zone,
        "Europe/Berlin"
    );
    let page = audit_log(
        ctx,
        &AuditQuery {
            limit: 200,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert!(
        page.entries
            .iter()
            .any(|entry| entry.action == editorial::SETTINGS_UPDATE.name())
    );
}

/// Twenty-ninth review V1, through the run (thirtieth review): a scheduled change whose save
/// fails is recorded — in the schedule and in its audit record, which every holder of
/// `audit.view` reads — with one of the run's fixed texts, never the error's own, which may
/// carry a value of the item. Thirtieth review W6: what the error said is kept in an
/// `audit.failure_detail` record on the item, which only administrators read.
#[corlith_db::test]
async fn a_failed_run_records_a_fixed_text_only(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice_user = writer(ctx, "alice").await;
    let alice = principal(ctx, Some(&alice_user)).await;
    let item = story(ctx, &alice, "Story", false).await;
    let scheduled = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Publish,
        Some(soon()),
        seen(ctx, item.id).await,
    )
    .await
    .expect("set")
    .expect("a schedule");
    // The save the run makes fails, with an error naming what the item holds.
    ctx.hooks.register(
        "entity.content.story.before_save",
        "failing",
        0,
        handler_fn(|_payload: Value| async move {
            Err::<Value, _>(Error::internal("storage: /embargoed-merger"))
        }),
    );
    make_due(ctx).await;
    assert_eq!(schedule::run_due(ctx).await.expect("ran"), 1);
    assert_eq!(
        state_of(ctx, scheduled.id).await,
        ("failed".to_owned(), Some("the save failed".to_owned()))
    );
    let records = audit_log(
        ctx,
        &AuditQuery {
            limit: 2,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("read")
    .entries;
    let [detail, record] = records.as_slice() else {
        panic!("two records: {records:?}");
    };
    assert_eq!(record.action, "content.schedule.skip");
    assert_eq!(record.summary["outcome"], json!("the save failed"));
    assert!(
        !record.summary.to_string().contains("embargoed"),
        "V1: {}",
        record.summary
    );
    // Only administrators read the detail.
    assert_eq!(detail.action, "audit.failure_detail");
    assert!(
        detail.summary["text"]
            .as_str()
            .is_some_and(|text| text.contains("/embargoed-merger"))
    );
    let auditor = Principal::anonymous(["audit.view"]);
    let read = governance::audit_log_for(
        ctx,
        &auditor,
        &AuditQuery {
            limit: 2,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("read")
    .entries;
    assert!(
        read[0].redacted && read[0].summary == Value::Null,
        "{:?}",
        read[0]
    );
    assert!(
        !serde_json::to_string(&read)
            .expect("json")
            .contains("embargoed")
    );
}

/// Twelfth review C12: the soonest rows were read and only then filtered by what the reader
/// may view, so enough schedules of hidden items emptied their list.
#[corlith_db::test]
async fn hidden_schedules_do_not_push_viewable_ones_out_of_the_list(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let account = writer(ctx, "ada").await;
    let author = principal(ctx, Some(&account)).await;
    let shown = story(ctx, &author, "Shown", true).await;
    let anonymous = principal(ctx, None).await;
    let insert = async |entity: Uuid, hours: i64| {
        let at = Timestamp::saturating(chrono::Utc::now() + chrono::TimeDelta::hours(hours));
        let now = Timestamp::now();
        ctx.db
            .execute(
                &Query::insert()
                    .into_table(SCHEDULES)
                    .columns([
                        "id",
                        "entity_id",
                        "entity_type",
                        "action",
                        "run_at",
                        "scheduled_by",
                        "state",
                        "created_at",
                    ])
                    .values([
                        Uuid::now_v7().into(),
                        entity.into(),
                        "content".into(),
                        "unpublish".into(),
                        at.into(),
                        account.id.into(),
                        "pending".into(),
                        now.into(),
                    ])
                    .expect("values")
                    .to_owned(),
            )
            .await
            .expect("inserted");
    };
    for _ in 0..corlith_kernel::editorial::schedule::LIST_LIMIT {
        insert(Uuid::now_v7(), 1).await;
    }
    insert(shown.id, 2).await;
    let list = corlith_kernel::editorial::schedule::pending_list(ctx, &anonymous)
        .await
        .expect("listed");
    let titles: Vec<&str> = list.iter().map(|(_, title)| title.as_str()).collect();
    assert_eq!(titles, ["Shown"]);
}
