//! `Admin/Structure/*` and the dynamic per-subtype permissions.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use serde_json::{Value, json};

fn event(label: &str) -> Value {
    json!({
        "entity_type": "content", "name": "event", "label": label, "description": "Things that happen",
        "fields": [
            { "name": "when", "label": "When", "description": "", "field_type": "datetime",
              "required": true, "cardinality": 1, "settings": {} },
            { "name": "tags", "label": "Tags", "description": "Keywords", "field_type": "text",
              "required": false, "cardinality": null, "settings": { "max_length": 20 } }
        ]
    })
}

#[corlith_db::test]
async fn index_and_forms(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;

    let page = page(&mut client, "/admin/structure", "Admin/Structure/Index").await;
    assert_props(&page, &["entity_types"]);
    let types = page.props["entity_types"].as_array().expect("types");
    let names: Vec<&str> = types
        .iter()
        .map(|t| t["name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        names,
        ["block", "card", "content", "media", "menu_link", "term"]
    );
    assert_keys(&types[2], &["name", "label", "subtypes"]);
    assert_eq!(types[2]["subtypes"][0]["name"], json!("article"));

    let new = page_get(&mut client, "/admin/structure/content/new").await;
    assert_props(&new, &["entity_type", "subtype", "field_types"]);
    assert_eq!(new.props["subtype"], Value::Null);
    assert_eq!(
        new.props["field_types"].as_array().expect("types").len(),
        15,
        "the twelve built-in types, the media module's file and image, and the composition module's composition"
    );
    assert_keys(&new.props["field_types"][0], &["name", "label"]);

    let edit = page_get(&mut client, "/admin/structure/content/article/edit").await;
    assert_keys(&edit.props["subtype"], &SUBTYPE_KEYS);
    assert_eq!(
        client
            .inertia_get("/admin/structure/content/nope/edit")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client.inertia_get("/admin/structure/zzz/new").await.status,
        StatusCode::NOT_FOUND
    );
}

async fn page_get(
    client: &mut corlith_http::testing::TestClient,
    path: &str,
) -> corlith_http::inertia::Page {
    page(client, path, "Admin/Structure/Form").await
}

#[corlith_db::test]
async fn create_update_delete_with_dynamic_permissions(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let ids = [
        "content.event.create",
        "content.event.edit_own",
        "content.event.edit_any",
        "content.event.delete_own",
        "content.event.delete_any",
    ];
    assert!(ids.iter().all(|id| !ctx.permissions.contains(id)));

    let response = send(
        &mut client,
        Method::POST,
        "/admin/structure/content",
        event("Event"),
        "/admin/structure/content/new",
    )
    .await;
    assert_redirect(&response, 302, "/admin/structure");
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Created Event."]
    );
    assert!(ids.iter().all(|id| ctx.permissions.contains(id)));
    assert_eq!(
        ctx.permissions
            .get("content.event.create")
            .expect("declared")
            .title,
        "Event: create new"
    );

    let edit = page(
        &mut client,
        "/admin/structure/content/event/edit",
        "Admin/Structure/Form",
    )
    .await;
    assert_eq!(
        edit.props["subtype"]["fields"][1]["cardinality"],
        Value::Null
    );
    assert_eq!(
        edit.props["subtype"]["fields"][1]["settings"],
        json!({ "max_length": 20 })
    );
    assert_eq!(edit.props["subtype"]["fields"][0]["cardinality"], json!(1));

    // Duplicate name.
    let response = send(
        &mut client,
        Method::POST,
        "/admin/structure/content",
        event("Again"),
        "/admin/structure/content/new",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/admin/structure/content/new").await;
    assert_eq!(errors, json!({ "name": "is already in use" }));

    // Update: relabel (permission titles follow) and grant one of its permissions.
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "authenticated",
            "content.event.create",
        )
        .await
        .expect("grant");
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/structure/content/event",
        event("Happening"),
        "/admin/structure/content/event/edit",
    )
    .await;
    assert_redirect(&response, 303, "/admin/structure");
    assert_eq!(
        ctx.permissions
            .get("content.event.create")
            .expect("declared")
            .title,
        "Happening: create new"
    );

    // Delete: permissions disappear and grants are revoked.
    let response = client
        .send(
            corlith_http::testing::inertia(
                Method::DELETE,
                "/admin/structure/content/event",
                client.version(),
            )
            .body(axum::body::Body::empty())
            .expect("request"),
        )
        .await;
    assert_redirect(&response, 303, "/admin/structure");
    assert!(ids.iter().all(|id| !ctx.permissions.contains(id)));
    assert!(
        !ctx.roles
            .permissions_of("authenticated")
            .await
            .expect("perms")
            .contains(&"content.event.create".to_owned())
    );
    assert!(
        ctx.permissions.contains("content.article.create"),
        "other subtypes keep theirs"
    );
}

#[corlith_db::test]
async fn validation_errors_are_keyed_by_field_index(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let referer = "/admin/structure/content/new";
    let bad = json!({
        "name": "Bad Name", "label": "", "description": "",
        "fields": [
            { "name": "Bad", "label": "x", "field_type": "text", "required": false, "cardinality": 0, "settings": {} }
        ]
    });
    let response = send(
        &mut client,
        Method::POST,
        "/admin/structure/content",
        bad,
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        keys(&errors).into_iter().collect::<Vec<_>>(),
        ["fields.0.cardinality", "fields.0.name", "name"]
    );

    // Errors from the subtype store (by field name) come back by index too.
    let store = json!({
        "name": "thing", "label": "", "description": "",
        "fields": [
            { "name": "a", "label": "A", "field_type": "text", "required": false, "cardinality": 1, "settings": {} },
            { "name": "b", "label": "", "field_type": "nope", "required": false, "cardinality": 1, "settings": {} },
            { "name": "a", "label": "A2", "field_type": "text", "required": false, "cardinality": 1, "settings": {} }
        ]
    });
    let response = send(
        &mut client,
        Method::POST,
        "/admin/structure/content",
        store,
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        keys(&errors).into_iter().collect::<Vec<_>>(),
        [
            "fields.1.field_type",
            "fields.1.label",
            "fields.2.name",
            "label"
        ]
    );

    // Changing the type of an existing field is refused, keyed by index.
    let mut changed = event("Event");
    send(
        &mut client,
        Method::POST,
        "/admin/structure/content",
        changed.clone(),
        referer,
    )
    .await;
    changed["fields"][0]["field_type"] = json!("text");
    let edit = "/admin/structure/content/event/edit";
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/structure/content/event",
        changed,
        edit,
    )
    .await;
    let errors = errors_after(&mut client, &response, edit).await;
    assert!(errors["fields.0.field_type"].is_string(), "{errors}");
}

#[corlith_db::test]
async fn subtypes_in_use_cannot_be_deleted(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    article(ctx, "Keep me", true, None).await;
    let mut client = login(&app, "root").await;
    let response = client
        .send(
            corlith_http::testing::inertia(
                Method::DELETE,
                "/admin/structure/content/article",
                client.version(),
            )
            .body(axum::body::Body::empty())
            .expect("request"),
        )
        .await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    let page = corlith_http::testing::assert_inertia_component(&response, "Error");
    assert_eq!(page.props["status"], json!(409));
    assert!(ctx.permissions.contains("content.article.create"));
}
