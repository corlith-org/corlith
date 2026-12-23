//! Presentations and entry forms through HTTP: the public pages and the admin item view show
//! items through their render trees with the viewer's field access applied, per-viewer output
//! never reaches an anonymous visitor from the cache, a presentation change reaches cached
//! pages at once, the display admin pages, and the content form held to its entry form.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use serde_json::{Value, json};

/// `(hits, misses, bypassed)` of the page cache.
fn stats(ctx: &AppContext) -> (u64, u64, u64) {
    let stats = ctx.pages.stats();
    (stats.hits, stats.misses, stats.bypassed)
}

/// A `report` subtype (`summary`, `secret`, a reference) and an editor role that may see more.
async fn reports(ctx: &AppContext) {
    let subtype = Subtype::new(name("content"), name("report"), "Report")
        .with_field(FieldDefinition::new(name("summary"), "Summary", name("text")).required(true))
        .with_field(FieldDefinition::new(name("secret"), "Secret", name("text")))
        .with_field(FieldDefinition::new(name("note"), "Note", name("text")))
        .with_field(
            FieldDefinition::new(name("related"), "Related", name("entity_reference"))
                .settings(json!({ "target_type": "content", "on_delete": "set_null" })),
        );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
    role(
        ctx,
        "reporter",
        &[
            "admin.access",
            "content.view_published",
            "content.view_unpublished",
            "content.report.create",
            "content.report.edit_any",
        ],
    )
    .await;
}

async fn report(ctx: &AppContext, title: &str, published: bool, fields: Value) -> Entity {
    let Value::Object(fields) = fields else {
        panic!("object")
    };
    let mut data = EntityData::new(title).published(published);
    data.fields = fields;
    ctx.entities
        .create(
            NewEntity::new(name("content"), name("report"), data),
            RevisionMeta::default(),
        )
        .await
        .expect("report")
}

fn field_names(display: &Value) -> Vec<String> {
    display["items"]
        .as_array()
        .expect("items")
        .iter()
        .flat_map(|item| match item["kind"].as_str() {
            Some("section") => item["items"].as_array().cloned().unwrap_or_default(),
            _ => vec![item.clone()],
        })
        .map(|field| field["field"].as_str().expect("field").to_owned())
        .collect()
}

#[corlith_db::test]
async fn hidden_fields_reach_no_prop_of_the_public_page(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    reports(ctx).await;
    user(ctx, "edgar", &["reporter"]).await;
    // A module rule: only report editors see `secret`.
    ctx.hooks.register(
        "entity.content.report.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            let editor = payload["context"]["permissions"]
                .as_array()
                .is_some_and(|held| held.iter().any(|p| p == "content.report.edit_any"));
            Ok(json!({ "hidden": if editor { json!([]) } else { json!(["secret"]) } }))
        }),
    );
    let item = report(
        ctx,
        "Quarterly",
        true,
        json!({ "summary": "All well", "secret": "swordfish", "note": "n" }),
    )
    .await;
    let path = format!("/content/{}", item.id);
    let mut anonymous = visitor(&app).await;
    let shown = page(&mut anonymous, &path, "Site/Entity").await;
    assert_props(
        &shown,
        &[
            "subtype", "entity", "layout", "media", "display", "byline", "markup", "urls",
        ],
    );
    assert_eq!(field_names(&shown.props["display"]), ["summary", "note"]);
    let everything = serde_json::to_string(&shown.props).expect("json");
    assert!(!everything.contains("swordfish"), "{everything}");
    assert!(shown.props["entity"]["fields"].get("secret").is_none());
    // A subscriber outside the kernel decides by state the cache does not see: no caching.
    page(&mut anonymous, &path, "Site/Entity").await;
    assert_eq!(stats(ctx).0, 0, "never served from the cache");
    // The editor sees it, in the public page and in the admin item view.
    let mut editor = login(&app, "edgar").await;
    let theirs = page(&mut editor, &path, "Site/Entity").await;
    assert!(field_names(&theirs.props["display"]).contains(&"secret".to_owned()));
    let admin_view = page(
        &mut editor,
        &format!("/admin/content/content/{}", item.id),
        "Admin/Content/Show",
    )
    .await;
    assert!(field_names(&admin_view.props["display"]).contains(&"secret".to_owned()));
    assert_eq!(admin_view.props["presentation"], "full");
    assert_eq!(admin_view.props["editable"], true);
    // …and again nothing of it for the visitor.
    let again = page(&mut anonymous, &path, "Site/Entity").await;
    assert!(
        !serde_json::to_string(&again.props)
            .expect("json")
            .contains("swordfish")
    );
}

#[corlith_db::test]
async fn an_anonymous_cache_never_carries_what_a_signed_in_viewer_saw(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    reports(ctx).await;
    user(ctx, "edgar", &["reporter"]).await;
    let draft = report(
        ctx,
        "Embargoed draft title",
        false,
        json!({ "summary": "s" }),
    )
    .await;
    let item = report(
        ctx,
        "Linking",
        true,
        json!({ "summary": "s", "related": draft.id.to_string() }),
    )
    .await;
    let path = format!("/content/{}", item.id);
    // The editor first: they may see the draft, so its title is in their tree.
    let mut editor = login(&app, "edgar").await;
    let theirs = page(&mut editor, &path, "Site/Entity").await;
    assert!(
        serde_json::to_string(&theirs.props["display"])
            .expect("json")
            .contains("Embargoed draft title")
    );
    // Then visitors: cached for them, and never with the draft's title. The invalidations the
    // setup started on tasks of their own land first: one landing during the visitor's first
    // render keeps it out of the cache (a render overlapping an invalidation is never stored).
    ctx.pages.settle().await;
    let mut anonymous = visitor(&app).await;
    for _ in 0..2 {
        let shown = page(&mut anonymous, &path, "Site/Entity").await;
        let everything = serde_json::to_string(&shown.props).expect("json");
        assert!(
            !everything.contains("Embargoed draft title"),
            "{everything}"
        );
        assert!(!field_names(&shown.props["display"]).contains(&"related".to_owned()));
    }
    assert!(
        stats(ctx).0 >= 1,
        "the visitor's page was cached: {:?}",
        stats(ctx)
    );
    // And the editor still gets their own page after the visitor's was cached.
    let theirs = page(&mut editor, &path, "Site/Entity").await;
    assert!(
        serde_json::to_string(&theirs.props["display"])
            .expect("json")
            .contains("Embargoed draft title")
    );
}

#[corlith_db::test]
async fn a_presentation_change_reaches_cached_pages_at_once(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let item = article(ctx, "Cached", true, None).await;
    let path = format!("/content/{}", item.id);
    let mut anonymous = visitor(&app).await;
    let before = page(&mut anonymous, &path, "Site/Entity").await;
    assert_eq!(field_names(&before.props["display"]), ["body"]);
    page(&mut anonymous, &path, "Site/Entity").await;
    assert_eq!(stats(ctx).0, 1, "served from the cache");
    // The front page shows the summary presentation (by default: the body as a teaser).
    let home = page(&mut anonymous, "/", "Site/Home").await;
    assert!(home.props["displays"][item.id.to_string()].is_object());
    // An administrator hides the body from the full presentation.
    let mut root = login(&app, "root").await;
    let url = "/admin/structure/content/article/presentations/full";
    let response = send(
        &mut root,
        Method::PUT,
        url,
        json!({ "label": "Full page", "components": [], "hidden": ["body"], "sections": [] }),
        url,
    )
    .await;
    assert_redirect(&response, 303, url);
    let after = page(&mut anonymous, &path, "Site/Entity").await;
    assert!(
        field_names(&after.props["display"]).is_empty(),
        "{}",
        after.props["display"]
    );
}

#[corlith_db::test]
async fn display_admin_pages_list_edit_check_and_reset(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "writer", &["admin.access", "content.article.create"]).await;
    user(ctx, "wes", &["writer"]).await;
    let mut root = login(&app, "root").await;
    let index = page(
        &mut root,
        "/admin/structure/content/article/display",
        "Admin/Display/Index",
    )
    .await;
    assert_props(
        &index,
        &["subtype", "presentations", "entry_forms", "max_documents"],
    );
    assert_eq!(index.props["presentations"][0]["name"], "full");
    assert_eq!(index.props["presentations"][1]["name"], "summary");
    assert_eq!(index.props["entry_forms"][0]["name"], "default");
    let url = "/admin/structure/content/article/presentations/full";
    // A new site brings a presentation of its own: back to the built-in one.
    let response = send(&mut root, Method::DELETE, url, json!({}), url).await;
    assert_redirect(&response, 303, "/admin/structure/content/article/display");
    let shown = page(&mut root, url, "Admin/Display/Presentation").await;
    assert_props(
        &shown,
        &[
            "subtype",
            "document",
            "customised",
            "built_in",
            "presenters",
            "image_renditions",
        ],
    );
    assert_eq!(shown.props["customised"], false);
    assert!(
        shown.props["presenters"]["body"]
            .as_array()
            .is_some_and(|list| !list.is_empty())
    );
    // Unknown presenter, a template in the settings, a presenter for another type: refused.
    for (components, key) in [
        (
            json!([{ "field": "body", "presenter": "html" }]),
            "components.body.presenter",
        ),
        (
            json!([{ "field": "body", "presenter": "plain", "settings": { "template": "<b>" } }]),
            "components.body.settings",
        ),
        (
            json!([{ "field": "body", "presenter": "yes_no" }]),
            "components.body.presenter",
        ),
    ] {
        let response = send(
            &mut root,
            Method::PUT,
            url,
            json!({ "label": "Full", "components": components }),
            url,
        )
        .await;
        let errors = errors_after(&mut root, &response, url).await;
        assert!(errors.get(key).is_some(), "{key}: {errors}");
    }
    // Unknown properties are refused outright: back to the form, nothing stored.
    let response = send(
        &mut root,
        Method::PUT,
        url,
        json!({ "label": "Full", "template": "<b>x</b>" }),
        url,
    )
    .await;
    let errors = errors_after(&mut root, &response, url).await;
    assert!(
        errors.as_object().is_some_and(|errors| !errors.is_empty()),
        "{errors}"
    );
    assert_eq!(
        page(&mut root, url, "Admin/Display/Presentation")
            .await
            .props["customised"],
        false
    );
    // A valid change, then a reset.
    let response = send(
        &mut root,
        Method::PUT,
        url,
        json!({ "label": "Full", "components": [{ "field": "body", "presenter": "plain", "settings": { "max_chars": 50 }, "label": "beside" }] }),
        url,
    )
    .await;
    assert_redirect(&response, 303, url);
    assert_eq!(
        page(&mut root, url, "Admin/Display/Presentation")
            .await
            .props["customised"],
        true
    );
    let response = send(&mut root, Method::DELETE, url, json!({}), url).await;
    assert_redirect(&response, 303, "/admin/structure/content/article/display");
    assert_eq!(
        page(&mut root, url, "Admin/Display/Presentation")
            .await
            .props["customised"],
        false
    );
    // A new presentation by name; an unknown one is not found.
    let card = "/admin/structure/content/article/presentations/card";
    let response = send(
        &mut root,
        Method::PUT,
        card,
        json!({ "label": "Card" }),
        card,
    )
    .await;
    assert_redirect(&response, 303, card);
    let missing = root
        .inertia_get("/admin/structure/content/article/presentations/nope")
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    // Entry forms: a required field cannot be hidden.
    let form = "/admin/structure/content/article/entry-forms/default";
    page(&mut root, form, "Admin/Display/EntryForm").await;
    // Someone without structure.administer can neither see nor change any of it.
    let mut writer = login(&app, "wes").await;
    assert_eq!(writer.inertia_get(url).await.status, StatusCode::FORBIDDEN);
    let response = send(
        &mut writer,
        Method::PUT,
        url,
        json!({ "label": "Mine" }),
        url,
    )
    .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
}

#[corlith_db::test]
async fn the_content_form_is_held_to_its_entry_form(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    reports(ctx).await;
    // `quick` offers the summary and the note (made required), not the secret.
    let mut root = login(&app, "root").await;
    let url = "/admin/structure/content/report/entry-forms/quick";
    let response = send(
        &mut root,
        Method::PUT,
        url,
        json!({
            "label": "Quick",
            "components": [
                { "field": "summary", "input": "text_line", "settings": { "placeholder": "In one line" } },
                { "field": "note", "input": "text_line", "required": true, "help": "Say why" }
            ],
            "hidden": ["secret", "related"]
        }),
        url,
    )
    .await;
    assert_redirect(&response, 303, url);
    // A required field cannot be hidden.
    let response = send(
        &mut root,
        Method::PUT,
        url,
        json!({ "label": "Quick", "hidden": ["summary"] }),
        url,
    )
    .await;
    let errors = errors_after(&mut root, &response, url).await;
    assert!(errors.get("hidden.summary").is_some(), "{errors}");

    let item = report(
        ctx,
        "Existing",
        true,
        json!({ "summary": "S", "secret": "kept", "note": "old" }),
    )
    .await;
    let edit = format!("/admin/content/content/{}/edit?form=quick", item.id);
    let form = page(&mut root, &edit, "Admin/Content/Form").await;
    assert_eq!(form.props["entry_form"]["name"], "quick");
    let offered: Vec<&str> = form.props["entry_form"]["components"]
        .as_array()
        .expect("components")
        .iter()
        .map(|c| c["field"].as_str().expect("field"))
        .collect();
    assert_eq!(offered, ["summary", "note"]);
    assert_eq!(form.props["entry_form"]["components"][1]["required"], true);
    assert_eq!(form.props["entry_form"]["components"][0]["placeholder"], "");
    // Saved through the form: the secret it does not offer keeps its value whatever is sent.
    let target = format!("/admin/content/content/{}", item.id);
    let response = send(
        &mut root,
        Method::PUT,
        &target,
        json!({
            "title": "Existing",
            "published": true,
            "revision_id": item.revision_id,
            "entry_form": "quick",
            "fields": { "summary": "S2", "note": "new", "secret": "overwritten" }
        }),
        &edit,
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::SEE_OTHER,
        "{}",
        response.text()
    );
    let saved = ctx.entities.get_raw(item.id).await.expect("saved");
    assert_eq!(saved.fields["secret"], "kept");
    assert_eq!(saved.fields["summary"], "S2");
    // The note the form requires must be given.
    let response = send(
        &mut root,
        Method::PUT,
        &target,
        json!({
            "title": "Existing",
            "published": true,
            "revision_id": saved.revision_id,
            "entry_form": "quick",
            "fields": { "summary": "S3", "note": "" }
        }),
        &edit,
    )
    .await;
    let errors = errors_after(&mut root, &response, &edit).await;
    assert!(errors.get("fields.note").is_some(), "{errors}");
    // An unknown entry form is not found.
    let response = send(
        &mut root,
        Method::PUT,
        &target,
        json!({ "title": "X", "published": true, "revision_id": saved.revision_id, "entry_form": "ghost", "fields": {} }),
        &edit,
    )
    .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}
