//! What a visitor of a new site sees around an item, and on which clock every page shows times.

mod common;

use axum::http::Method;
use common::*;
use corlith_db::Db;
use corlith_entity::{EntityData, NewEntity, RevisionMeta};
use corlith_http::inertia::Page;
use corlith_kernel::display;
use corlith_kernel::governance::Actor;
use serde_json::{Value, json};

#[corlith_db::test]
async fn a_page_says_no_type_and_date_until_its_presentation_asks_for_them(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let mut paths = Vec::new();
    for kind in ["article", "page"] {
        let data = EntityData::new(kind)
            .published(true)
            .field("body", json!("Words"));
        let new = NewEntity::new(name("content"), name(kind), data);
        let made = ctx
            .entities
            .create(new, RevisionMeta::default())
            .await
            .expect("item");
        paths.push(format!("/content/{}", made.id));
    }
    let mut visitor = visitor(&app).await;
    let mut byline = async |path: &str| {
        let shown = page(&mut visitor, path, "Site/Entity").await;
        shown.props["byline"].clone()
    };
    assert_eq!(byline(&paths[0]).await, json!(true));
    assert_eq!(byline(&paths[1]).await, json!(false));

    let edit = "/admin/structure/content/page/presentations/full";
    let form = page(&mut root, edit, "Admin/Display/Presentation").await;
    let document = &form.props["document"];
    assert_eq!(document["byline"], json!(false));
    assert_eq!(document["components"][0]["label"], json!("none"));
    let changed = json!({
        "label": document["label"], "components": document["components"],
        "hidden": document["hidden"], "sections": document["sections"], "byline": true,
    });
    assert_redirect(
        &send(&mut root, Method::PUT, edit, changed, edit).await,
        303,
        edit,
    );
    assert_eq!(
        byline(&paths[1]).await,
        json!(true),
        "a cached page follows"
    );

    // Without a presentation of its own a type shows both, as before.
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("subtype");
    display::reset_document(
        ctx,
        &Actor::testing_operator(),
        display::Kind::Presentation,
        &subtype,
        "full",
    )
    .await
    .expect("reset");
    assert_eq!(byline(&paths[0]).await, json!(true));
}

#[corlith_db::test]
async fn every_page_is_told_the_clock_of_the_site(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut root = login(&app, "root").await;
    let mut visitor = visitor(&app).await;
    let zone = |page: &Page| page.props["site"].get("time_zone").cloned();
    assert_eq!(zone(&page(&mut visitor, "/", "Site/Home").await), None);

    // Whoever may choose it is asked; nobody else is told.
    let dashboard = page(&mut root, "/admin", "Admin/Dashboard").await;
    let settings_page = json!("/admin/config#time-zone");
    assert_eq!(dashboard.props["time_zone_settings"], settings_page);
    let config = page(&mut root, "/admin/config", "Admin/Config/Index").await;
    assert_eq!(config.props["time_zone"], json!({ "chosen": null }));
    let ctx = app.context();
    role(ctx, "keeper", &["admin.access", "config.administer"]).await;
    user(ctx, "kim", &["keeper"]).await;
    let mut kim = login(&app, "kim").await;
    let hers = page(&mut kim, "/admin/config", "Admin/Config/Index").await;
    assert_eq!(hers.props["time_zone"], Value::Null);
    let hers = page(&mut kim, "/admin", "Admin/Dashboard").await;
    assert_eq!(hers.props["time_zone_settings"], Value::Null);

    // Something planned before keeps its moment, and that is said.
    let item = article(ctx, "Later", false, None).await;
    let edit = format!("/admin/content/content/{}/edit", item.id);
    let to = format!("/admin/content/content/{}/schedule", item.id);
    let plan = |zone: &str| json!({ "publish_at": "2027-06-01T12:00", "revision_id": item.revision_id, "time_zone": zone });
    let planned = send(&mut root, Method::PUT, &to, plan("UTC"), &edit).await;
    assert_redirect(&planned, 303, &edit);
    let set = "/admin/scheduled/settings";
    let back = "/admin/config";
    for (chosen, told) in [
        ("America/Denver", true),
        ("America/Denver", false),
        ("UTC", true),
    ] {
        let settings = json!({ "time_zone": chosen });
        let saved = send(&mut root, Method::PUT, set, settings, back).await;
        assert_redirect(&saved, 303, back);
        let said = flash_after(&mut root, &saved).await.join(" ");
        assert_eq!(said.contains("keeps its moment"), told, "{said}");
        let said = Some(json!(chosen));
        assert_eq!(zone(&page(&mut visitor, "/", "Site/Home").await), said);
        let dashboard = page(&mut root, "/admin", "Admin/Dashboard").await;
        assert_eq!(zone(&dashboard), said);
        assert_eq!(dashboard.props["time_zone_settings"], Value::Null);
        let listed = page(&mut root, "/admin/scheduled", "Admin/Content/Scheduled").await;
        assert_eq!(
            listed.props["items"][0]["run_at"],
            json!("2027-06-01T12:00:00Z")
        );
    }
    // A form that was open while the zone changed is not taken for the new clock.
    let stale = send(&mut root, Method::PUT, &to, plan("America/Denver"), &edit).await;
    let errors = errors_after(&mut root, &stale, &edit).await;
    assert!(
        errors["publish_at"]
            .to_string()
            .contains("another time zone"),
        "{errors}"
    );
}
