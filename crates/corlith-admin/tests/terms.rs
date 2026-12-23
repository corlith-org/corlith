//! Term sets, trees and term pages through HTTP: the admin pages (sets, the tree editor's
//! save), the public term page (published items the visitor may view, counted in the query,
//! paginated, cached for visitors), and the content form's term inputs with typed new terms
//! behind the set's create permission.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use corlith_kernel::terms::PARENT_FIELD;
use serde_json::json;

/// A redirect to `location` (302 after a `POST`, 303 after a validation failure or a `PUT`).
fn assert_moved(response: &corlith_http::testing::TestResponse, location: &str) {
    assert!(
        matches!(response.status.as_u16(), 302 | 303),
        "{}: {}",
        response.status,
        response.text()
    );
    assert_eq!(response.location(), Some(location));
}

async fn term(ctx: &AppContext, title: &str, published: bool) -> Entity {
    ctx.entities
        .create(
            NewEntity::new(
                name("term"),
                name("topics"),
                EntityData::new(title).published(published),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("term")
}

/// A `story` content type filed under `topics`, edited with typed terms.
async fn stories(ctx: &AppContext) {
    let subtype = Subtype::new(name("content"), name("story"), "Story").with_field(
        FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
            .cardinality(corlith_entity::Cardinality::Unlimited)
            .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
    );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
}

async fn story(ctx: &AppContext, title: &str, published: bool, topic: &Entity) -> Entity {
    let mut data = EntityData::new(title).published(published);
    data.fields
        .insert("topic".to_owned(), json!([topic.id.to_string()]));
    ctx.entities
        .create(
            NewEntity::new(name("content"), name("story"), data),
            RevisionMeta::default(),
        )
        .await
        .expect("story")
}

#[corlith_db::test]
async fn term_sets_are_created_and_their_trees_rearranged(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let index = page(&mut root, "/admin/terms", "Admin/Terms/Index").await;
    assert_props(&index, &["term_sets", "can_administer"]);
    let response = send(
        &mut root,
        Method::POST,
        "/admin/terms",
        json!({ "name": "topics", "label": "Topics", "description": "What it is about" }),
        "/admin/terms",
    )
    .await;
    assert_moved(&response, "/admin/terms/topics");
    // A bad name is the form's error, a taken one too.
    for name in ["Bad Name", "topics"] {
        let response = send(
            &mut root,
            Method::POST,
            "/admin/terms",
            json!({ "name": name, "label": "X" }),
            "/admin/terms",
        )
        .await;
        assert_moved(&response, "/admin/terms");
        let errors = root.inertia_get("/admin/terms").await.page().props["errors"].clone();
        assert!(errors.get("name").is_some(), "{name}: {errors}");
    }
    let a = term(ctx, "Alpha", true).await;
    let b = term(ctx, "Beta", true).await;
    let tree = page(&mut root, "/admin/terms/topics", "Admin/Terms/Tree").await;
    assert_props(
        &tree,
        &[
            "term_set",
            "tree",
            "hierarchical",
            "max_depth",
            "can_create",
            "can_edit",
        ],
    );
    assert_eq!(tree.props["tree"].as_array().map(Vec::len), Some(2));
    // Beta below Alpha.
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/terms/topics",
        json!({ "tree": [
            { "id": a.id, "parent": null, "position": 0 },
            { "id": b.id, "parent": a.id, "position": 0 }
        ] }),
        "/admin/terms/topics",
    )
    .await;
    assert_redirect(&response, 303, "/admin/terms/topics");
    let saved = ctx.entities.get_raw(b.id).await.expect("b");
    assert_eq!(saved.fields[PARENT_FIELD], json!(a.id.to_string()));
    // A cycle is refused with the form's error, and changes nothing.
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/terms/topics",
        json!({ "tree": [
            { "id": a.id, "parent": b.id, "position": 0 },
            { "id": b.id, "parent": a.id, "position": 0 }
        ] }),
        "/admin/terms/topics",
    )
    .await;
    let errors = errors_after(&mut root, &response, "/admin/terms/topics").await;
    assert!(errors.get("tree").is_some(), "{errors}");
    assert!(
        ctx.entities
            .get_raw(a.id)
            .await
            .expect("a")
            .fields
            .get(PARENT_FIELD)
            .is_none()
    );
}

#[corlith_db::test]
async fn term_pages_count_only_visible_items_and_are_cached_for_visitors(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    corlith_kernel::terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "",
    )
    .await
    .expect("set");
    stories(ctx).await;
    let rust = term(ctx, "Rust", true).await;
    let hidden = term(ctx, "Unannounced", false).await;
    for n in 0..25 {
        story(ctx, &format!("Story {n:02}"), true, &rust).await;
    }
    story(ctx, "Draft about Rust", false, &rust).await;
    story(ctx, "Draft about the secret", true, &hidden).await;
    let mut anonymous = visitor(&app).await;
    let path = format!("/term/{}", rust.id);
    let first = page(&mut anonymous, &path, "Site/Term").await;
    assert_props(
        &first,
        &[
            "term_set", "term", "display", "children", "items", "displays", "media", "markup",
            "urls", "layout",
        ],
    );
    assert_eq!(
        first.props["items"]["total"],
        json!(25),
        "the draft is not counted"
    );
    assert_eq!(
        first.props["items"]["items"].as_array().map(Vec::len),
        Some(20)
    );
    let everything = serde_json::to_string(&first.props).expect("json");
    assert!(!everything.contains("Draft about Rust"));
    // The second page, and an offset past the end is the last page.
    let second = page(&mut anonymous, &format!("{path}?offset=20"), "Site/Term").await;
    assert_eq!(
        second.props["items"]["items"].as_array().map(Vec::len),
        Some(5)
    );
    let past = page(&mut anonymous, &format!("{path}?offset=900"), "Site/Term").await;
    assert_eq!(past.props["items"]["offset"], json!(20));
    // Served again from the cache — once the invalidations the setup started on tasks of their
    // own have landed: one landing during a render keeps that render out of the cache.
    ctx.pages.settle().await;
    page(&mut anonymous, &path, "Site/Term").await;
    let before = ctx.pages.stats().hits;
    page(&mut anonymous, &path, "Site/Term").await;
    assert!(ctx.pages.stats().hits > before);
    // An unpublished term's page is not found for visitors, whatever is filed under it.
    let response = anonymous.inertia_get(&format!("/term/{}", hidden.id)).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    // A content item is not a term page, and a term is not a content page.
    let response = anonymous
        .inertia_get(&format!("/content/{}", rust.id))
        .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[corlith_db::test]
async fn typed_new_terms_in_the_content_form_need_the_sets_create_permission(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    corlith_kernel::terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "",
    )
    .await
    .expect("set");
    stories(ctx).await;
    // The default form edits `topic` by typed names, adding new ones.
    let mut root = login(&app, "root").await;
    let url = "/admin/structure/content/story/entry-forms/default";
    let response = send(
        &mut root,
        Method::PUT,
        url,
        json!({ "label": "Default", "components": [{ "field": "topic", "input": "term_autocomplete", "settings": { "create_new": true } }] }),
        url,
    )
    .await;
    assert_redirect(&response, 303, url);
    role(
        ctx,
        "writer",
        &[
            "admin.access",
            "content.story.create",
            "term.view_published",
        ],
    )
    .await;
    role(
        ctx,
        "curator",
        &[
            "admin.access",
            "content.story.create",
            "term.view_published",
            "term.topics.create",
        ],
    )
    .await;
    user(ctx, "wes", &["writer"]).await;
    user(ctx, "cat", &["curator"]).await;
    let create = "/admin/content/content/new/story";
    let body = |title: &str| json!({ "title": title, "published": true, "fields": { "topic": [{ "new": "Gardening" }] } });
    // The writer may not add terms: the form says so, and nothing is created.
    let mut writer = login(&app, "wes").await;
    let form = page(&mut writer, create, "Admin/Content/Form").await;
    assert_eq!(form.props["terms"]["topic"]["can_create"], false);
    let response = send(
        &mut writer,
        Method::POST,
        create,
        body("By the writer"),
        create,
    )
    .await;
    assert_moved(&response, create);
    let errors = writer.inertia_get(create).await.page().props["errors"].clone();
    assert!(errors.get("fields.topic").is_some(), "{errors}");
    // The curator may.
    let mut curator = login(&app, "cat").await;
    let form = page(&mut curator, create, "Admin/Content/Form").await;
    assert_eq!(form.props["terms"]["topic"]["can_create"], true);
    let response = send(
        &mut curator,
        Method::POST,
        create,
        body("By the curator"),
        create,
    )
    .await;
    assert_moved(&response, "/admin/content/content");
    let tree = corlith_kernel::terms::tree(
        ctx,
        &ctx.access.principal_for(None).await.expect("anonymous"),
        &name("topics"),
    )
    .await
    .expect("tree");
    let titles: Vec<&str> = tree.iter().map(|node| node.title.as_str()).collect();
    assert_eq!(titles, ["Gardening"]);
}
