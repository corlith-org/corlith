//! The content editor through HTTP, on every backend: the live preview is its author's alone
//! (another account or an anonymous visitor gets nothing), never stored by a cache and never
//! indexed; autosaves need the CSRF token; field access hides a composition from every page,
//! the web API and the form; schedules are set through the form in the site's time zone.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::json_request;
use corlith_kernel::AppContext;
use corlith_kernel::editorial::PUBLISHING_SCHEDULE;
use corlith_kernel::governance::Actor;
use serde_json::{Value, json};

/// A `story` subtype with a composition `body` and a text `summary`.
async fn stories(ctx: &AppContext) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(FieldDefinition::new(
                    name("summary"),
                    "Summary",
                    name("text"),
                ))
                .with_field(FieldDefinition::new(
                    name("body"),
                    "Body",
                    name("composition"),
                )),
        )
        .await
        .expect("subtype");
}

async fn writer(ctx: &AppContext, username: &str) {
    if ctx.roles.get("writer").await.is_err() {
        role(
            ctx,
            "writer",
            &[
                "admin.access",
                "content.story.create",
                "content.story.edit_any",
                "content.view_published",
                "content.view_unpublished",
                PUBLISHING_SCHEDULE,
            ],
        )
        .await;
    }
    user(ctx, username, &["writer"]).await;
}

fn composed(text: &str) -> Value {
    json!({ "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": text }] }] })
}

async fn story(ctx: &AppContext, title: &str, published: bool) -> Entity {
    corlith_kernel::text::as_site(
        ctx.entities.create(
            NewEntity::new(
                name("content"),
                name("story"),
                EntityData::new(title)
                    .published(published)
                    .field("summary", json!("A summary"))
                    .field("body", composed("Stored text")),
            ),
            RevisionMeta::default(),
        ),
    )
    .await
    .expect("story")
}

fn autosave(item: &Entity, text: &str) -> Value {
    json!({
        "title": "Draft title",
        "published": false,
        "fields": { "body": composed(text), "summary": "Changed" },
        "revision_id": item.revision_id,
        "entry_form": "default",
    })
}

#[corlith_db::test]
async fn the_preview_is_its_authors_alone_and_never_cached_or_indexed(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    writer(ctx, "alice").await;
    writer(ctx, "bob").await;
    let item = story(ctx, "Published", true).await;
    let base = format!("/admin/content/content/{}", item.id);
    let mut alice = login(&app, "alice").await;
    let saved = alice
        .post_json(
            &format!("{base}/working-copy"),
            &autosave(&item, "Alice's secret draft"),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    assert_eq!(saved.json()["conflict"], json!(false));
    // Alice's preview: her unsaved values through the public pipeline, not stored, not indexed.
    let preview = alice.inertia_get(&format!("{base}/preview")).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.text());
    assert_eq!(preview.header("cache-control"), Some("no-store"));
    assert_eq!(preview.header("x-robots-tag"), Some("noindex, nofollow"));
    let page = preview.page();
    assert_eq!(page.component, "Site/Preview");
    assert_eq!(page.props["entity"]["title"], "Draft title");
    assert_eq!(page.props["layout"]["meta"]["noindex"], json!(true));
    let tree = page.props["display"].to_string();
    assert!(tree.contains("Alice's secret draft"), "{tree}");
    // The item itself is unchanged, and its public page shows the stored text.
    let mut visitor = visitor(&app).await;
    let public = visitor.inertia_get(&format!("/content/{}", item.id)).await;
    assert_eq!(public.status, StatusCode::OK);
    let public_page = public.text();
    assert!(public_page.contains("Stored text") && !public_page.contains("Alice's secret draft"));
    // Bob may edit the item, but has no working copy: nothing to preview.
    let mut bob = login(&app, "bob").await;
    let other = bob.inertia_get(&format!("{base}/preview")).await;
    assert_eq!(other.status, StatusCode::NOT_FOUND, "{}", other.text());
    assert!(!other.text().contains("Alice's secret draft"));
    // Anonymous visitors get nothing either.
    let anonymous = visitor.inertia_get(&format!("{base}/preview")).await;
    assert_ne!(anonymous.status, StatusCode::OK);
    assert!(!anonymous.text().contains("Alice's secret draft"));
    // The edit form offers Alice her copy to restore; Bob's does not.
    let form = page_props(&mut alice, &format!("{base}/edit")).await;
    assert_eq!(form["working_copy"]["draft"]["title"], "Draft title");
    let form = page_props(&mut bob, &format!("{base}/edit")).await;
    assert_eq!(form["working_copy"], Value::Null);
    // Saving through the form ends the working copy.
    let response = send(
        &mut alice,
        Method::PUT,
        &base,
        json!({ "title": "Saved", "published": true, "fields": { "body": composed("Final"), "summary": "S" }, "revision_id": item.revision_id, "saved_at": saved.json()["saved_at"] }),
        &format!("{base}/edit"),
    )
    .await;
    assert_eq!(response.status.as_u16(), 303, "{}", response.text());
    let gone = alice.inertia_get(&format!("{base}/preview")).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
}

async fn page_props(client: &mut corlith_http::testing::TestClient, path: &str) -> Value {
    let response = client.inertia_get(path).await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "GET {path}: {}",
        response.text()
    );
    Value::Object(response.page().props)
}

#[corlith_db::test]
async fn autosaves_need_the_csrf_token_and_a_valid_new_item_preview_works(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    writer(ctx, "alice").await;
    let mut alice = login(&app, "alice").await;
    let url = "/admin/content/content/new/story/working-copy";
    let draft = json!({ "title": "New one", "fields": { "body": composed("Brand new") } });
    let refused = alice
        .send_without_xsrf(json_request(Method::POST, url, &draft))
        .await;
    assert!(refused.status.is_client_error(), "{}", refused.status);
    // Markup smuggled into a draft is refused like on a save.
    let bad = alice
        .post_json(
            url,
            &json!({ "fields": { "body": { "parts": [{ "kind": "html", "id": "x", "html": "<script>" }] } } }),
        )
        .await;
    assert_eq!(
        bad.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        bad.text()
    );
    let ok = alice.post_json(url, &draft).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text());
    let preview = alice
        .inertia_get("/admin/content/content/new/story/preview")
        .await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.text());
    assert!(
        preview.page().props["display"]
            .to_string()
            .contains("Brand new")
    );
    let discarded = alice
        .post_json(
            "/admin/content/content/new/story/working-copy/discard",
            &json!({ "saved_at": ok.json()["saved_at"] }),
        )
        .await;
    assert_eq!(discarded.json()["discarded"], json!(true));
}

#[corlith_db::test]
async fn field_access_hides_a_composition_from_pages_the_api_and_the_form(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.api.enabled = true)
    })
    .await;
    let ctx = app.context();
    stories(ctx).await;
    writer(ctx, "alice").await;
    ctx.hooks.register(
        "entity.content.story.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            Ok(if payload["principal_class"] == json!("administrator") {
                json!({})
            } else {
                json!({ "hidden": ["body"] })
            })
        }),
    );
    let item = story(ctx, "Public", true).await;
    // The public page.
    let mut visitor = visitor(&app).await;
    let public = visitor.inertia_get(&format!("/content/{}", item.id)).await;
    assert_eq!(public.status, StatusCode::OK);
    assert!(!public.text().contains("Stored text"));
    assert!(
        public.page().props["entity"]["fields"]
            .get("body")
            .is_none()
    );
    // The web API.
    let api = visitor
        .send(
            corlith_http::testing::get(&format!("/api/v1/types/story/items/{}", item.id))
                .body(axum::body::Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(api.status, StatusCode::OK, "{}", api.text());
    assert!(api.json()["fields"].get("body").is_none(), "{}", api.text());
    // The edit form: not offered, not described to the composer, not shown.
    let mut alice = login(&app, "alice").await;
    let form = page_props(
        &mut alice,
        &format!("/admin/content/content/{}/edit", item.id),
    )
    .await;
    let offered: Vec<&str> = form["entry_form"]["components"]
        .as_array()
        .expect("components")
        .iter()
        .filter_map(|component| component["field"].as_str())
        .collect();
    assert!(!offered.contains(&"body"));
    assert!(form["composition"].get("body").is_none());
    assert!(!form.to_string().contains("Stored text"));
    // An autosave cannot carry it either.
    let saved = alice
        .post_json(
            &format!("/admin/content/content/{}/working-copy", item.id),
            &autosave(&item, "planted"),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    let form = page_props(
        &mut alice,
        &format!("/admin/content/content/{}/edit", item.id),
    )
    .await;
    assert!(
        form["working_copy"]["draft"]["fields"]
            .get("body")
            .is_none()
    );
}

#[corlith_db::test]
async fn schedules_are_set_in_the_site_zone_and_listed(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    writer(ctx, "alice").await;
    role(
        ctx,
        "plain",
        &[
            "admin.access",
            "content.story.edit_any",
            "content.view_unpublished",
        ],
    )
    .await;
    user(ctx, "carol", &["plain"]).await;
    corlith_kernel::editorial::save_settings(
        ctx,
        &Actor::testing_operator(),
        corlith_kernel::editorial::Settings {
            time_zone: "Europe/Berlin".into(),
        },
    )
    .await
    .expect("zone");
    let item = story(ctx, "Later", false).await;
    let base = format!("/admin/content/content/{}", item.id);
    let mut alice = login(&app, "alice").await;
    let response = send(
        &mut alice,
        Method::PUT,
        &format!("{base}/schedule"),
        json!({ "publish_at": "2027-06-01T12:00", "unpublish_at": "", "revision_id": item.revision_id }),
        &format!("{base}/edit"),
    )
    .await;
    assert_redirect(&response, 303, &format!("{base}/edit"));
    let pending = corlith_kernel::editorial::schedule::pending_for(ctx, item.id)
        .await
        .expect("pending");
    assert_eq!(pending.len(), 1);
    // Noon in Berlin's summer is 10:00 UTC.
    assert_eq!(pending[0].run_at.to_rfc3339(), "2027-06-01T10:00:00+00:00");
    let form = page_props(&mut alice, &format!("{base}/edit")).await;
    assert_eq!(form["schedule"]["publish"]["local"], "2027-06-01T12:00");
    assert_eq!(form["schedule"]["time_zone"], "Europe/Berlin");
    let listed = page_props(&mut alice, "/admin/scheduled").await;
    assert_eq!(listed["items"][0]["title"], "Later");
    assert_eq!(listed["items"][0]["local"], "2027-06-01T12:00");
    // A time in the past, or one that does not exist, is refused.
    let past = send(
        &mut alice,
        Method::PUT,
        &format!("{base}/schedule"),
        json!({ "publish_at": "2001-01-01T00:00", "revision_id": item.revision_id }),
        &format!("{base}/edit"),
    )
    .await;
    let errors = errors_after(&mut alice, &past, &format!("{base}/edit")).await;
    assert!(errors.get("publish_at").is_some(), "{errors}");
    // Without the scheduling permission: refused.
    let mut carol = login(&app, "carol").await;
    let refused = send(
        &mut carol,
        Method::PUT,
        &format!("{base}/schedule"),
        json!({ "publish_at": "2027-06-01T12:00", "revision_id": item.revision_id }),
        &format!("{base}/edit"),
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
}
