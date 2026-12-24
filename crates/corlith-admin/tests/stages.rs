//! Review stages through the admin: the stage set pages and their permission, the content
//! form's stage control, moves and history, the review queue, the revision list, and that the
//! form cannot publish an item of a staged content type without a move.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use corlith_kernel::stages::{self, StageSet};
use serde_json::{Value, json};

fn editorial() -> Value {
    json!({
        "name": "editorial",
        "label": "Editorial review",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "in_review", "label": "In review" },
            { "name": "published", "label": "Published", "live": true },
            { "name": "retired", "label": "Retired" }
        ],
        "start": "draft",
        "moves": [
            { "name": "submit", "label": "Submit", "from": ["draft"], "to": "in_review" },
            { "name": "publish", "label": "Publish", "from": ["in_review"], "to": "published",
              "not_by_author": true },
            { "name": "retire", "label": "Retire", "from": ["published"], "to": "retired",
              "note_required": true }
        ],
        "subtypes": ["report"]
    })
}

async fn site(ctx: &AppContext) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("report"), "Report")
                .with_field(FieldDefinition::new(name("body"), "Body", name("text"))),
        )
        .await
        .expect("subtype");
    let set: StageSet = serde_json::from_value(editorial()).expect("set");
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
        "stage_move.editorial.retire",
    ]);
    role(ctx, "publisher", &publisher).await;
    user(ctx, "wanda", &["writer"]).await;
    user(ctx, "pete", &["publisher"]).await;
}

fn report(title: &str, published: bool, revision: Option<&Value>) -> Value {
    let mut body = json!({
        "title": title,
        "published": published,
        "fields": { "body": "Words" },
        "entry_form": "default",
    });
    if let Some(revision) = revision {
        body["revision_id"] = revision.clone();
    }
    body
}

#[corlith_db::test]
async fn the_content_form_cannot_publish_without_a_move_and_moves_with_one(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let mut wanda = login(&app, "wanda").await;
    // The create form offers the starting stage and the moves the writer may make.
    let form = page(
        &mut wanda,
        "/admin/content/content/new/report",
        "Admin/Content/Form",
    )
    .await;
    assert_eq!(form.props["stages"]["stage"]["name"], json!("draft"));
    let moves: Vec<&str> = form.props["stages"]["moves"]
        .as_array()
        .expect("moves")
        .iter()
        .filter_map(|mv| mv["name"].as_str())
        .collect();
    assert_eq!(moves, ["submit"]);
    // Created "published" without a move: refused.
    let refused = send(
        &mut wanda,
        Method::POST,
        "/admin/content/content/new/report",
        report("Report", true, None),
        "/admin/content/content/new/report",
    )
    .await;
    let errors = errors_after(&mut wanda, &refused, "/admin/content/content/new/report").await;
    assert!(errors.to_string().contains("move"), "{errors}");
    // Created in the starting stage, then saved with a move the writer may make.
    let created = send(
        &mut wanda,
        Method::POST,
        "/admin/content/content/new/report",
        report("Report", false, None),
        "/admin/content/content/new/report",
    )
    .await;
    assert!(
        matches!(created.status.as_u16(), 302 | 303),
        "{}",
        created.text()
    );
    let item = ctx
        .entities
        .storage()
        .query(&corlith_entity::EntityQuery::new(name("content")).title_contains("Report"))
        .await
        .expect("query")
        .items
        .pop()
        .expect("created");
    assert_eq!(item.stage.as_deref(), Some("draft"));
    let edit = format!("/admin/content/content/{}/edit", item.id);
    let form = page(&mut wanda, &edit, "Admin/Content/Form").await;
    let revision = form.props["entity"]["revision_id"].clone();
    let mut body = report("Report", true, Some(&revision));
    body["move"] = json!("submit");
    let saved = send(
        &mut wanda,
        Method::PUT,
        &format!("/admin/content/content/{}", item.id),
        body,
        &edit,
    )
    .await;
    assert!(
        matches!(saved.status.as_u16(), 302 | 303),
        "{}",
        saved.text()
    );
    let row = ctx.entities.get_raw(item.id).await.expect("row");
    assert_eq!(row.stage.as_deref(), Some("in_review"));
    assert!(!row.status, "`published` from the form is not read");
    // A move the writer may not make.
    let form = page(&mut wanda, &edit, "Admin/Content/Form").await;
    let revision = form.props["entity"]["revision_id"].clone();
    let mut body = report("Report", false, Some(&revision));
    body["move"] = json!("publish");
    let denied = send(
        &mut wanda,
        Method::PUT,
        &format!("/admin/content/content/{}", item.id),
        body,
        &edit,
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN, "{}", denied.text());
    // The publisher publishes it from the moves route; the history shows both moves.
    let mut pete = login(&app, "pete").await;
    let form = page(&mut pete, &edit, "Admin/Content/Form").await;
    let latest = form.props["stages"]["latest_revision_id"].clone();
    let moved = send(
        &mut pete,
        Method::POST,
        &format!("/admin/content/content/{}/moves", item.id),
        json!({ "move": "publish", "version": "latest", "revision_id": latest }),
        &edit,
    )
    .await;
    assert!(
        matches!(moved.status.as_u16(), 302 | 303),
        "{}",
        moved.text()
    );
    let row = ctx.entities.get_raw(item.id).await.expect("row");
    assert!(row.status);
    let form = page(&mut pete, &edit, "Admin/Content/Form").await;
    let history = form.props["stages"]["history"].as_array().expect("history");
    assert_eq!(history[0]["to"]["name"], json!("published"));
    assert_eq!(history[0]["author"], json!("pete"));
    assert_eq!(history[1]["to"]["name"], json!("in_review"));
    assert_eq!(history[1]["author"], json!("wanda"));
    // Taking it down needs the note the move requires.
    let current = form.props["entity"]["revision_id"].clone();
    let unnoted = send(
        &mut pete,
        Method::POST,
        &format!("/admin/content/content/{}/moves", item.id),
        json!({ "move": "retire", "version": "live", "revision_id": current }),
        &edit,
    )
    .await;
    let errors = errors_after(&mut pete, &unnoted, &edit).await;
    assert!(!errors["note"].is_null(), "{errors}");
    assert!(ctx.entities.get_raw(item.id).await.expect("row").status);
}

#[corlith_db::test]
async fn a_pending_version_is_edited_while_the_published_one_stays_public(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let mut wanda = login(&app, "wanda").await;
    let mut pete = login(&app, "pete").await;
    let created = send(
        &mut wanda,
        Method::POST,
        "/admin/content/content/new/report",
        report("Live report", false, None),
        "/admin/content/content/new/report",
    )
    .await;
    assert!(
        matches!(created.status.as_u16(), 302 | 303),
        "{}",
        created.text()
    );
    let item = ctx
        .entities
        .storage()
        .query(&corlith_entity::EntityQuery::new(name("content")).title_contains("Live report"))
        .await
        .expect("query")
        .items
        .pop()
        .expect("created");
    let edit = format!("/admin/content/content/{}/edit", item.id);
    for (who, mv) in [(&mut wanda, "submit"), (&mut pete, "publish")] {
        let form = page(who, &edit, "Admin/Content/Form").await;
        let latest = form.props["stages"]["latest_revision_id"].clone();
        let moved = send(
            who,
            Method::POST,
            &format!("/admin/content/content/{}/moves", item.id),
            json!({ "move": mv, "revision_id": latest }),
            &edit,
        )
        .await;
        assert!(
            matches!(moved.status.as_u16(), 302 | 303),
            "{mv}: {}",
            moved.text()
        );
    }
    // Wanda edits the published report: the form saves a pending version.
    let form = page(&mut wanda, &edit, "Admin/Content/Form").await;
    let revision = form.props["entity"]["revision_id"].clone();
    let saved = send(
        &mut wanda,
        Method::PUT,
        &format!("/admin/content/content/{}", item.id),
        report("Rewritten report", false, Some(&revision)),
        &edit,
    )
    .await;
    assert!(
        matches!(saved.status.as_u16(), 302 | 303),
        "{}",
        saved.text()
    );
    // The public page still shows the published version.
    let mut visitor = visitor(&app).await;
    let public = visitor.inertia_get(&format!("/content/{}", item.id)).await;
    assert_eq!(public.status, StatusCode::OK, "{}", public.text());
    let shown = serde_json::Value::Object(public.page().props).to_string();
    assert!(shown.contains("Live report"), "{shown}");
    assert!(!shown.contains("Rewritten"), "{shown}");
    // The form shows the pending version and says so.
    let form = page(&mut wanda, &edit, "Admin/Content/Form").await;
    assert_eq!(form.props["entity"]["title"], json!("Rewritten report"));
    assert_eq!(
        form.props["stages"]["pending"]["stage"]["name"],
        json!("draft")
    );
    // The revision list marks the pending revision.
    let revisions = page(
        &mut wanda,
        &format!("/admin/content/content/{}/revisions", item.id),
        "Admin/Content/Revisions",
    )
    .await;
    let list = revisions.props["revisions"].as_array().expect("revisions");
    assert_eq!(list[0]["pending"], json!(true));
    assert_eq!(list[0]["stage"], json!("draft"));
    // Pete may move drafts on (submit): his queue lists the pending version.
    let queue = page(&mut pete, "/admin/review", "Admin/Stages/Queue").await;
    let listed = queue.props["items"].to_string();
    assert!(listed.contains("Rewritten report"), "{listed}");
    // The content list filters by stage.
    let list = page(
        &mut pete,
        "/admin/content/content?stage=published",
        "Admin/Content/Index",
    )
    .await;
    assert_eq!(list.props["filters"]["stage"], json!("published"));
    assert!(list.props["items"].to_string().contains("Live report"));
    assert!(
        list.props["stages"]
            .as_array()
            .expect("stages")
            .iter()
            .any(|stage| stage["name"] == json!("in_review"))
    );
    // With a full-text search too: both narrow the list, and both are shown as chosen.
    corlith_kernel::search::rebuild(ctx, None)
        .await
        .expect("indexed");
    for (stage, found) in [("published", true), ("retired", false)] {
        let list = page(
            &mut pete,
            &format!("/admin/content/content?text=report&stage={stage}"),
            "Admin/Content/Index",
        )
        .await;
        assert_eq!(list.props["filters"]["stage"], json!(stage));
        assert_eq!(
            list.props["items"].to_string().contains("Live report"),
            found,
            "{}",
            list.props["items"]
        );
    }
}

#[corlith_db::test]
async fn stage_sets_are_defined_by_their_administrators_only(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let mut wanda = login(&app, "wanda").await;
    let denied = wanda.inertia_get("/admin/stages").await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    let mut set = editorial();
    set["name"] = json!("other");
    set["subtypes"] = json!([]);
    let denied = send(
        &mut wanda,
        Method::POST,
        "/admin/stages",
        set.clone(),
        "/admin",
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN, "{}", denied.text());
    // An administrator lists, creates, changes and deletes them.
    let root = admin(ctx).await;
    let mut root = login(&app, &root.username).await;
    let index = page(&mut root, "/admin/stages", "Admin/Stages/Index").await;
    assert_eq!(index.props["sets"][0]["name"], json!("editorial"));
    let created = send(
        &mut root,
        Method::POST,
        "/admin/stages",
        set.clone(),
        "/admin/stages/new",
    )
    .await;
    assert!(
        matches!(created.status.as_u16(), 302 | 303),
        "{}",
        created.text()
    );
    let form = page(&mut root, "/admin/stages/other", "Admin/Stages/Form").await;
    assert_eq!(form.props["set"]["label"], json!("Editorial review"));
    let types = form.props["content_types"].as_array().expect("types");
    assert!(
        types
            .iter()
            .any(|t| t["name"] == json!("report") && t["set"] == json!("editorial"))
    );
    // A content type another set covers is refused.
    set["subtypes"] = json!(["report"]);
    let refused = send(
        &mut root,
        Method::PUT,
        "/admin/stages/other",
        set.clone(),
        "/admin/stages/other",
    )
    .await;
    let errors = errors_after(&mut root, &refused, "/admin/stages/other").await;
    assert!(!errors["subtypes"].is_null(), "{errors}");
    let deleted = send(
        &mut root,
        Method::DELETE,
        "/admin/stages/other",
        json!({}),
        "/admin/stages",
    )
    .await;
    assert!(
        matches!(deleted.status.as_u16(), 302 | 303),
        "{}",
        deleted.text()
    );
    assert!(ctx.stages.get("other").await.expect("sets").is_none());
}

/// Found by the browser spec: a reviewer who opened the form and saved it with a move, changing
/// nothing, was refused under the own-work rule — the form sends an empty value for a field
/// the item has none of, which the save stores as no value, but the rule counted as a change.
#[corlith_db::test]
async fn a_form_save_that_changes_nothing_is_not_own_work(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let mut wanda = login(&app, "wanda").await;
    let mut empty = report("Quiet report", false, None);
    empty["fields"] = json!({ "body": "" });
    let created = send(
        &mut wanda,
        Method::POST,
        "/admin/content/content/new/report",
        empty,
        "/admin/content/content/new/report",
    )
    .await;
    assert!(
        matches!(created.status.as_u16(), 302 | 303),
        "{}",
        created.text()
    );
    let item = ctx
        .entities
        .storage()
        .query(&corlith_entity::EntityQuery::new(name("content")).title_contains("Quiet report"))
        .await
        .expect("query")
        .items
        .pop()
        .expect("created");
    let edit = format!("/admin/content/content/{}/edit", item.id);
    for (who, mv) in [
        (&mut wanda, "submit"),
        (&mut login(&app, "pete").await, "publish"),
    ] {
        let form = page(who, &edit, "Admin/Content/Form").await;
        let mut body = report(
            "Quiet report",
            false,
            Some(&form.props["entity"]["revision_id"]),
        );
        body["fields"] = json!({ "body": "" });
        body["move"] = json!(mv);
        let saved = send(
            who,
            Method::PUT,
            &format!("/admin/content/content/{}", item.id),
            body,
            &edit,
        )
        .await;
        assert!(
            matches!(saved.status.as_u16(), 302 | 303),
            "{mv}: {} {}",
            saved.status,
            saved.text()
        );
    }
    assert!(ctx.entities.get_raw(item.id).await.expect("row").status);
}
