//! Exploit tests for the sixteenth security review through HTTP, on every backend. Each test
//! states an attack the review describes and asserts that it fails; each failed against the
//! code the review read (`aa28ea8`) and passes with its fix (docs/AGENTS.md rule 11).

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_kernel::governance::Actor;
use corlith_kernel::stages::items::{MoveRequest, Version};
use corlith_kernel::stages::{self, StageSet};
use corlith_kernel::{AppContext, EntityEdit};
use corlith_paths::NO_LANGUAGE;
use serde_json::json;

// ---------------------------------------------------------------------------------------
// Review stages

/// `report` in an editorial set; `wanda` writes and submits, `pete` publishes.
async fn staged_site(ctx: &AppContext) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("report"), "Report")
                .with_field(FieldDefinition::new(name("body"), "Body", name("text"))),
        )
        .await
        .expect("subtype");
    let set: StageSet = serde_json::from_value(json!({
        "name": "editorial",
        "label": "Editorial review",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "in_review", "label": "In review" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "start": "draft",
        "moves": [
            { "name": "submit", "label": "Submit", "from": ["draft"], "to": "in_review" },
            { "name": "publish", "label": "Publish", "from": ["in_review"], "to": "published",
              "not_by_author": true }
        ],
        "subtypes": ["report"]
    }))
    .expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("stage set");
    let base = [
        "admin.access",
        "content.report.create",
        "content.report.edit_any",
        "content.view_published",
        "content.view_unpublished",
    ];
    let mut writer = base.to_vec();
    writer.push("stage_move.editorial.submit");
    role(ctx, "writer", &writer).await;
    let mut publisher = base.to_vec();
    publisher.extend([
        "stage_move.editorial.submit",
        "stage_move.editorial.publish",
    ]);
    role(ctx, "publisher", &publisher).await;
    user(ctx, "wanda", &["writer"]).await;
    user(ctx, "pete", &["publisher"]).await;
}

/// A report written and submitted by wanda and published by pete.
async fn published_report(ctx: &AppContext) -> Entity {
    let by = |username: &str| {
        let username = username.to_owned();
        async move {
            let user = ctx
                .users
                .find_by_username(&username)
                .await
                .expect("read")
                .expect("user");
            ctx.access
                .principal_for(Some(user.id))
                .await
                .expect("principal")
        }
    };
    let wanda = by("wanda").await;
    let pete = by("pete").await;
    let mut fields = serde_json::Map::new();
    fields.insert("body".into(), json!("Live words"));
    let draft = ctx
        .entity_access
        .create(
            &wanda,
            name("content"),
            name("report"),
            EntityEdit {
                title: "Live report".into(),
                published: false,
                fields,
            },
        )
        .await
        .expect("draft");
    let submitted = ctx
        .entity_access
        .make_move(
            &wanda,
            draft.id,
            draft.revision_id,
            Version::Latest,
            &MoveRequest::new("submit", ""),
        )
        .await
        .expect("submit");
    ctx.entity_access
        .make_move(
            &pete,
            draft.id,
            submitted.revision_id,
            Version::Latest,
            &MoveRequest::new("publish", ""),
        )
        .await
        .expect("publish")
}

/// G2: a save that wrote only a pending version applied the form's manual alias, page
/// metadata and `noindex` to the live item at once: embargoed text public without review.
#[corlith_db::test]
async fn g2_a_pending_save_changes_no_public_address_or_metadata(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    staged_site(ctx).await;
    let live = published_report(ctx).await;
    let before_alias = ctx
        .paths
        .store()
        .alias_of("content", live.id, NO_LANGUAGE)
        .await
        .expect("alias");
    let before_meta = ctx.paths.item_meta(live.id).await.expect("meta");
    let mut wanda = login(&app, "wanda").await;
    let edit = format!("/admin/content/content/{}/edit", live.id);
    let form = page(&mut wanda, &edit, "Admin/Content/Form").await;
    let revision = form.props["stages"]["latest_revision_id"].clone();
    for (key, value) in [
        (
            "path",
            json!({ "manual": true, "alias": "/acme-merger-announced" }),
        ),
        (
            "meta",
            json!({ "title": "", "description": "Acme to acquire X on 1 January",
                    "noindex": false }),
        ),
        (
            "meta",
            json!({ "title": "", "description": "", "noindex": true }),
        ),
    ] {
        let mut body = json!({
            "title": "Acme merger",
            "published": false,
            "fields": { "body": "Embargoed words" },
            "entry_form": "default",
            "revision_id": revision,
        });
        body[key] = value;
        let response = send(
            &mut wanda,
            Method::PUT,
            &format!("/admin/content/content/{}", live.id),
            body,
            &edit,
        )
        .await;
        let after = ctx
            .paths
            .store()
            .alias_of("content", live.id, NO_LANGUAGE)
            .await
            .expect("alias");
        assert_eq!(
            after.as_ref().map(|alias| alias.path.clone()),
            before_alias.as_ref().map(|alias| alias.path.clone()),
            "{key}: {}",
            response.text()
        );
        assert_eq!(
            ctx.paths.item_meta(live.id).await.expect("meta"),
            before_meta,
            "{key}"
        );
    }
    let mut anonymous = visitor(&app).await;
    let leaked = anonymous.get("/acme-merger-announced").await;
    assert_eq!(leaked.status, StatusCode::NOT_FOUND);
    let row = ctx.entities.get_raw(live.id).await.expect("row");
    assert_eq!(row.title, "Live report");
}

// ---------------------------------------------------------------------------------------
// Two-step and step-up

/// A client signed in as `username` that has not confirmed it is that account since: what a
/// stolen session cookie gives.
async fn session_only(
    app: &corlith_kernel::App,
    username: &str,
) -> corlith_http::testing::TestClient {
    let mut client = visitor(app).await;
    let response = client
        .inertia_json(
            Method::POST,
            "/login",
            &json!({ "identifier": username, "password": PASSWORD }),
        )
        .await;
    assert_eq!(response.status, StatusCode::FOUND);
    client
}

/// G4: a session alone created a lasting administrator (its own password and mailbox), with
/// neither the password nor a code of the account whose session it was.
#[corlith_db::test]
async fn g4_attack_a_session_alone_cannot_create_a_lasting_administrator(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut stolen = session_only(&app, "root").await;
    let body = json!({
        "username": "mallory",
        "email": "mallory@example.net",
        "status": "active",
        "roles": ["administrator"],
        "password": "a long and different passphrase",
    });
    let refused = send(
        &mut stolen,
        Method::POST,
        "/admin/people",
        body.clone(),
        "/admin/people/new",
    )
    .await;
    assert_ne!(refused.status.as_u16(), 302, "{}", refused.text());
    assert!(
        ctx.users
            .find_by_username("mallory")
            .await
            .expect("read")
            .is_none(),
        "no account was created"
    );
    // Nor are the account's roles or grants changed, nor an API token made.
    let refused = send(
        &mut stolen,
        Method::PUT,
        "/admin/people/permissions",
        json!({ "grants": { "authenticated": ["admin.access"] } }),
        "/admin/people/permissions",
    )
    .await;
    assert_ne!(refused.status.as_u16(), 302, "{}", refused.text());
    // The account confirming it is itself (its password) lets the change through.
    let confirmed = step_up(&mut stolen).await;
    assert_eq!(confirmed.status.as_u16(), 302, "{}", confirmed.text());
    let created = send(
        &mut stolen,
        Method::POST,
        "/admin/people",
        body,
        "/admin/people/new",
    )
    .await;
    assert_eq!(created.status.as_u16(), 302, "{}", created.text());
}

/// G4's step-up, as a person meets it: back on the page that asked, told that it passed and
/// that the change is still to be made (the dialog closing alone says neither).
#[corlith_db::test]
async fn a_passed_step_up_returns_to_its_page_and_asks_for_the_change_again(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut client = session_only(&app, "root").await;
    let confirmed = send(
        &mut client,
        Method::POST,
        "/admin/account/step-up",
        json!({ "password": PASSWORD }),
        "/admin/people/new",
    )
    .await;
    assert!(
        confirmed.status.is_redirection()
            && confirmed
                .location()
                .is_some_and(|to| to.ends_with("/admin/people/new")),
        "{:?} {:?}",
        confirmed.status,
        confirmed.location()
    );
    assert_eq!(
        flash_after(&mut client, &confirmed).await,
        ["Confirmed. Now make the change again; for ten minutes you will not be asked."]
    );
}

/// The dialog keeps the page behind it (Inertia `preserveState`): the page a passed step-up
/// returns to has the version the browser holds — its assets and the admin's catalogue — so
/// the visit is not turned into a full page load (a 409); nor does an ordinary admin save
/// change it. Only a change of the catalogue itself (an override) does.
#[corlith_db::test]
async fn the_step_up_and_admin_saves_keep_the_pages_version(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut client = session_only(&app, "root").await;
    let full = client.inertia_get("/admin/people/new").await.page().version;
    assert!(
        full.contains(corlith_http::inertia::CATALOGUE_VERSION_SEPARATOR),
        "the version names the catalogue: {full}"
    );
    client.set_version(Some(&full));
    let confirmed = send(
        &mut client,
        Method::POST,
        "/admin/account/step-up",
        json!({ "password": PASSWORD }),
        "/admin/people/new",
    )
    .await;
    assert!(
        confirmed
            .location()
            .is_some_and(|to| to.ends_with("/admin/people/new")),
        "{:?}",
        confirmed.location()
    );
    client.set_version(Some(&full));
    let back = client.follow(&confirmed, true).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.text());
    assert_eq!(back.page().version, full);
    // An ordinary save of the admin, and the page after it.
    client.set_version(Some(&full));
    let saved = send(
        &mut client,
        Method::PUT,
        "/admin/config",
        json!({ "name": "Renamed", "front_page_subtype": "" }),
        "/admin/config",
    )
    .await;
    assert!(saved.status.is_redirection(), "{}", saved.text());
    client.set_version(Some(&full));
    let after = client.follow(&saved, true).await;
    assert_eq!(after.status, StatusCode::OK, "{}", after.text());
    assert_eq!(after.page().version, full);
}

/// G12: a session ended elsewhere (the password changed, so the credential epoch moved) left
/// the browser's encrypted history readable: its next page must clear the history's key.
#[corlith_db::test]
async fn g12_secret_pages_are_cleared_when_the_session_ends_elsewhere(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    // Only signed in: `login` also confirms the account and shows a page, which would use up
    // the sign-in's clearing before this test looks.
    let mut client = sign_in(&app, "root").await;
    // The sign-in's own clearing is used up by the first page.
    assert!(client.inertia_get("/admin").await.page().clear_history);
    assert!(!client.inertia_get("/admin").await.page().clear_history);
    corlith_kernel::governance::update_user(
        ctx,
        &Actor::testing_operator(),
        root.id,
        corlith_kernel::governance::UserChange {
            username: "root".into(),
            email: "root@example.com".into(),
            status: corlith_auth::UserStatus::Active,
            roles: vec!["administrator".into()],
            password: Some("an entirely new passphrase here".into()),
        },
        &[],
    )
    .await
    .expect("password changed elsewhere");
    let ended = client.inertia_get("/admin").await;
    let page = if ended.status == StatusCode::OK {
        ended.page()
    } else {
        client.inertia_get("/login").await.page()
    };
    assert!(page.clear_history, "the session ended elsewhere");
}

// ---------------------------------------------------------------------------------------
// Search

/// G7: one search made up to about a thousand view decisions (500 rows per type), each running
/// the access hooks; with a plugin access module, anonymous searches could spend its whole
/// anonymous budget and every anonymous page view then failed closed.
#[corlith_db::test]
async fn g7_one_search_makes_bounded_access_decisions_and_never_starves_page_views(db: Db) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use corlith_core::handler_fn;
    use corlith_entity::{EntityData, NewEntity, RevisionMeta};
    use corlith_kernel::search;

    // The share is a token bucket timed by the kernel's clock, which stands still here.
    let clock = corlith_cache::ManualClock::new(chrono::Utc::now());
    let app = app_with(db, move |builder| builder.clock(clock)).await;
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story").with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("text"),
            )),
        )
        .await
        .expect("subtype");
    let mut last = None;
    for index in 0..400 {
        let data = EntityData::new(format!("Garden {index}"))
            .published(true)
            .field("body", json!("Spades and rakes."));
        last = Some(
            ctx.entities
                .create(
                    NewEntity::new(name("content"), name("story"), data),
                    RevisionMeta::default(),
                )
                .await
                .expect("created"),
        );
    }
    let orchid = ctx
        .entities
        .create(
            NewEntity::new(
                name("content"),
                name("story"),
                EntityData::new("Orchid").published(true),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("created");
    corlith_jobs::testing::InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("indexed");
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    ctx.hooks.register(
        "entity.content.story.access",
        "probe",
        0,
        handler_fn(move |_payload: serde_json::Value| {
            counted.fetch_add(1, Ordering::SeqCst);
            async move { Ok(json!({ "allowed": true })) }
        }),
    );
    let mut anonymous = visitor(&app).await;
    let found = anonymous.inertia_get("/search?q=garden").await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.text());
    let made = calls.load(Ordering::SeqCst);
    assert!(
        made <= search::MAX_SCANNED && search::MAX_SCANNED <= 300,
        "one search made {made} access decisions"
    );
    // Anonymous searches spend at most their share; past it they answer 429, and an anonymous
    // page view is still decided (and shown). With the clock standing still nothing is
    // regained: one client's part of the share (`HOOKED_SEARCHES_PER_CLIENT`, the search above
    // included) is spent exactly, far short of its own budget (`SEARCHES_PER_MINUTE`), so the
    // refusal is the share's.
    let mut refused = None;
    for attempt in 0..search::SEARCHES_PER_MINUTE - 1 {
        let response = anonymous
            .inertia_get(&format!("/search?q=orchid&page={attempt}"))
            .await;
        if response.status == StatusCode::TOO_MANY_REQUESTS {
            refused = Some(attempt);
            break;
        }
    }
    assert_eq!(
        refused,
        Some(search::HOOKED_SEARCHES_PER_CLIENT - 1),
        "anonymous searches are not held to their share"
    );
    let item = last.expect("an item");
    let view = anonymous.get(&format!("/content/{}", item.id)).await;
    assert_ne!(view.status, StatusCode::NOT_FOUND);
    let _ = orchid;
}
