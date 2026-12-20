//! Reference fields in the admin: the references page shown when a delete is refused, the
//! reference picker's search endpoint (restricted like every list), and the subtype rename
//! action.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::AppContext;
use serde_json::{Value, json};
use uuid::Uuid;

async fn delete(client: &mut TestClient, path: &str) -> TestResponse {
    let request = corlith_http::testing::inertia(Method::DELETE, path, client.version())
        .body(axum::body::Body::empty())
        .expect("request");
    client.send(request).await
}

/// A `note` subtype whose `about` field references content with `policy`.
async fn note_subtype(ctx: &AppContext, policy: &str) {
    ctx.entity_access
        .create_subtype(&corlith_kernel::governance::Actor::testing_system(), Subtype::new(name("content"), name("note"), "Note").with_field(
                FieldDefinition::new(name("about"), "About", name("entity_reference")).settings(
                    json!({ "target_type": "content", "target_subtypes": ["article"], "on_delete": policy }),
                ),
            ),
        )
        .await
        .expect("subtype");
}

async fn note(ctx: &AppContext, title: &str, owner: Uuid, target: Uuid, published: bool) -> Uuid {
    ctx.entities
        .create(
            NewEntity::new(
                name("content"),
                name("note"),
                EntityData::new(title)
                    .owner(Some(owner))
                    .published(published)
                    .field("about", json!(target)),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("note")
        .id
}

#[corlith_db::test]
async fn refused_deletes_show_what_references_the_item(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    note_subtype(ctx, "restrict").await;
    role(
        ctx,
        "editor",
        &[
            "admin.access",
            "content.article.delete_own",
            "content.note.edit_own",
        ],
    )
    .await;
    let editor = user(ctx, "editor", &["editor"]).await;
    let other = user(ctx, "other", &[]).await;
    let target = article(ctx, "Target", true, Some(&editor)).await;
    let visible = note(ctx, "Editor note", editor.id, target.id, false).await;
    note(ctx, "Secret draft", other.id, target.id, false).await;
    let mut client = login(&app, "editor").await;

    let response = delete(
        &mut client,
        &format!("/admin/content/content/{}", target.id),
    )
    .await;
    let references = format!("/admin/content/content/{}/references", target.id);
    assert_redirect(&response, 303, &references);
    let messages = flash_after(&mut client, &response).await;
    assert!(
        messages[0].starts_with("\u{201c}Target\u{201d} was not deleted"),
        "{messages:?}"
    );
    assert!(ctx.entities.get_raw(target.id).await.is_ok());

    let page = page(&mut client, &references, "Admin/Content/References").await;
    assert_props(&page, &["entity", "referrers", "hidden"]);
    assert_eq!(page.props["entity"]["title"], json!("Target"));
    // Only what the editor may view is named; the rest is counted.
    assert_eq!(
        page.props["referrers"],
        json!([{
            "id": visible, "entity_type": "content", "subtype": "note", "title": "Editor note",
            "field": "about",
            "edit_url": format!("/admin/content/content/{visible}/edit"),
        }])
    );
    assert_eq!(page.props["hidden"], json!(1));
    let text = serde_json::to_string(&page.props).expect("json");
    assert!(!text.contains("Secret draft"));

    // The page is guarded like viewing the item.
    let mut anonymous = visitor(&app).await;
    let response = anonymous.inertia_get(&references).await;
    assert_ne!(response.status, StatusCode::OK);
}

async fn search(client: &mut TestClient, query: &str) -> (StatusCode, Value) {
    let response = client.get(&format!("/admin/references?{query}")).await;
    let status = response.status;
    (
        status,
        serde_json::from_str(&response.text()).unwrap_or(Value::Null),
    )
}

fn titles(body: &Value) -> Vec<String> {
    let mut titles: Vec<String> = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["title"].as_str().expect("title").to_owned())
        .collect();
    titles.sort();
    titles
}

#[corlith_db::test]
async fn the_reference_picker_only_offers_what_may_be_seen(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "reader", &["admin.access", "content.view_published"]).await;
    let reader = user(ctx, "reader", &["reader"]).await;
    let other = user(ctx, "other", &[]).await;
    article(ctx, "Apple pie", true, Some(&other)).await;
    article(ctx, "Apple draft", false, Some(&other)).await;
    let mine = article(ctx, "Apple mine", false, Some(&reader)).await;
    let page_item = ctx
        .entities
        .create(
            NewEntity::new(
                name("content"),
                name("page"),
                EntityData::new("Apple page").published(true),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("page");
    let mut client = login(&app, "reader").await;

    let (status, body) = search(&mut client, "type=content&q=apple").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(titles(&body), ["Apple page", "Apple pie"]);
    assert_eq!(
        body["items"][0].as_object().map(|o| o.len()),
        Some(4),
        "{body}"
    );
    let (_, body) = search(&mut client, "type=content&subtypes=article&q=apple").await;
    assert_eq!(titles(&body), ["Apple pie"]);
    // Labelling known ids reveals nothing hidden.
    let (_, body) = search(
        &mut client,
        &format!("type=content&ids={},{}", mine.id, page_item.id),
    )
    .await;
    assert_eq!(titles(&body), ["Apple page"]);
    let (_, body) = search(&mut client, "type=content&ids=").await;
    assert_eq!(titles(&body), Vec::<String>::new());
    // Bad input.
    let (status, _) = search(&mut client, "type=nope&q=a").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = search(&mut client, "type=content&ids=not-a-uuid").await;
    assert_ne!(status, StatusCode::OK);
    // Visitors without admin access get nothing.
    let mut anonymous = visitor(&app).await;
    let (status, body) = search(&mut anonymous, "type=content&q=apple").await;
    assert_ne!(status, StatusCode::OK);
    assert!(body.get("items").is_none());
}

#[corlith_db::test]
async fn subtypes_are_renamed_from_the_admin(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "writer", &["admin.access", "content.article.edit_own"]).await;
    role(ctx, "builder", &["admin.access", "structure.administer"]).await;
    user(ctx, "builder", &["builder"]).await;
    let writer = user(ctx, "writer", &["writer"]).await;
    let item = article(ctx, "Kept", true, Some(&writer)).await;
    let mut client = login(&app, "root").await;
    let edit = "/admin/structure/content/article/edit";

    for (bad, message) in [
        ("page", "already exists"),
        ("Not Valid", ""),
        ("article", "the new name is the current name"),
    ] {
        let response = send(
            &mut client,
            Method::POST,
            "/admin/structure/content/article/rename",
            json!({ "new_name": bad }),
            edit,
        )
        .await;
        let errors = errors_after(&mut client, &response, edit).await;
        assert!(
            errors["new_name"]
                .as_str()
                .is_some_and(|e| e.contains(message)),
            "{bad}: {errors}"
        );
    }
    let response = send(
        &mut client,
        Method::POST,
        "/admin/structure/content/article/rename",
        json!({ "new_name": "story" }),
        edit,
    )
    .await;
    assert_redirect(&response, 302, "/admin/structure/content/story/edit");
    let messages = flash_after(&mut client, &response).await;
    assert!(
        messages[0].starts_with("Renamed Article to `story`"),
        "{messages:?}"
    );
    assert_eq!(
        ctx.roles.permissions_of("writer").await.expect("grants"),
        ["admin.access", "content.story.edit_own"]
    );
    assert_eq!(
        ctx.entities.get_raw(item.id).await.expect("item").subtype,
        name("story")
    );
    let mut writing = login(&app, "writer").await;
    page(
        &mut writing,
        &format!("/admin/content/content/{}/edit", item.id),
        "Admin/Content/Form",
    )
    .await;

    // Only structure administrators rename.
    let response = send(
        &mut writing,
        Method::POST,
        "/admin/structure/content/story/rename",
        json!({ "new_name": "tale" }),
        "/admin/structure",
    )
    .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let mut building = login(&app, "builder").await;
    let response = send(
        &mut building,
        Method::POST,
        "/admin/structure/content/missing/rename",
        json!({ "new_name": "tale" }),
        "/admin/structure",
    )
    .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

/// The field editor's `on_delete` setting round-trips through the structure form.
#[corlith_db::test]
async fn on_delete_policies_are_saved(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let response = send(
        &mut client,
        Method::POST,
        "/admin/structure/content",
        json!({
            "entity_type": "content", "name": "note", "label": "Note", "description": "",
            "fields": [{
                "name": "about", "label": "About", "description": "", "field_type": "entity_reference",
                "required": false, "cardinality": 1,
                "settings": { "target_type": "content", "target_subtypes": [], "on_delete": "cascade" },
            }],
        }),
        "/admin/structure/content/new",
    )
    .await;
    assert_redirect(&response, 302, "/admin/structure");
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("note"))
        .await
        .expect("subtype");
    assert_eq!(
        subtype.field("about").expect("field").settings["on_delete"],
        json!("cascade")
    );
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/structure/content/note",
        json!({
            "entity_type": "content", "name": "note", "label": "Note", "description": "",
            "fields": [{
                "name": "about", "label": "About", "description": "", "field_type": "entity_reference",
                "required": false, "cardinality": 1,
                "settings": { "target_type": "content", "on_delete": "explode" },
            }],
        }),
        "/admin/structure/content/note/edit",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/admin/structure/content/note/edit").await;
    assert!(!errors.as_object().expect("errors").is_empty(), "{errors}");
}
