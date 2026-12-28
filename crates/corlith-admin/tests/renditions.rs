//! The image renditions page and the typed settings the display pages are sent.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_kernel::governance::Actor;
use corlith_kernel::media::{MEDIA_ADMINISTER, MEDIA_UPLOAD};
use serde_json::{Value, json};

#[corlith_db::test]
async fn renditions_are_managed_by_who_administers_media(db: Db) {
    let app = common::app(db).await;
    let ctx = app.context();
    role(ctx, "librarian", &["admin.access", MEDIA_ADMINISTER]).await;
    role(ctx, "uploader", &["admin.access", MEDIA_UPLOAD]).await;
    user(ctx, "librarian", &["librarian"]).await;
    user(ctx, "uploader", &["uploader"]).await;

    let card = json!({
        "name": "card",
        "label": "Card",
        "operations": [{ "op": "scale_and_crop", "width": 30, "height": 20 }],
        "format": "webp",
        "quality": 70,
    });
    let mut uploader = login(&app, "uploader").await;
    for path in [
        "/admin/media/renditions",
        "/admin/media/new-rendition",
        "/admin/media/renditions/medium",
    ] {
        let refused = uploader.inertia_get(path).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{path}");
    }
    for (method, path) in [
        (Method::POST, "/admin/media/renditions"),
        (Method::PUT, "/admin/media/renditions/medium"),
        (Method::DELETE, "/admin/media/renditions/medium"),
    ] {
        let refused = send(&mut uploader, method, path, card.clone(), path).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{path}");
    }

    let mut librarian = login(&app, "librarian").await;
    let made = send(
        &mut librarian,
        Method::POST,
        "/admin/media/renditions",
        card.clone(),
        "/admin/media/new-rendition",
    )
    .await;
    assert_redirect(&made, 302, "/admin/media/renditions");
    let list = page(
        &mut librarian,
        "/admin/media/renditions",
        "Admin/Media/Renditions",
    )
    .await;
    let names: Vec<&str> = list.props["renditions"]
        .as_array()
        .expect("list")
        .iter()
        .filter_map(|row| row["name"].as_str())
        .collect();
    assert_eq!(names, ["medium", "large", "card"]);
    assert_eq!(list.props["fixed"], false);
    assert_eq!(list.props["can_add"], true);
    assert_eq!(list.props["sample_file"], Value::Null);
    let form = page(
        &mut librarian,
        "/admin/media/renditions/card",
        "Admin/Media/Rendition",
    )
    .await;
    assert_eq!(form.props["rendition"]["quality"], 70);
    assert_eq!(form.props["max_operations"], 8);

    // What the server does not take is refused at the field it is about.
    let wide = json!({ "label": "", "operations": [{ "op": "resize", "width": 5000, "height": 1 }], "format": null, "quality": 70 });
    let edit = "/admin/media/renditions/card";
    let refused = send(&mut librarian, Method::PUT, edit, wide, edit).await;
    let errors = errors_after(&mut librarian, &refused, edit).await;
    assert!(errors.get("operations.0").is_some(), "{errors}");

    // Where a presentation names one, the page says so and the delete is refused.
    let subtype = Subtype::new(name("content"), name("album"), "Album")
        .with_field(FieldDefinition::new(name("cover"), "Cover", name("image")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let saved = send(
        &mut root,
        Method::PUT,
        "/admin/structure/content/album/presentations/full",
        json!({
            "label": "Full",
            "components": [{ "field": "cover", "presenter": "image", "settings": { "rendition": "card" }, "label": "none" }],
        }),
        "/admin/structure/content/album/presentations/full",
    )
    .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.text());
    let list = page(
        &mut root,
        "/admin/media/renditions",
        "Admin/Media/Renditions",
    )
    .await;
    let used = &list.props["renditions"][2]["used"][0];
    assert_eq!(used["subtype"], "album");
    assert_eq!(
        used["url"],
        "/admin/structure/content/album/presentations/full"
    );
    let list = page(
        &mut librarian,
        "/admin/media/renditions",
        "Admin/Media/Renditions",
    )
    .await;
    assert_eq!(list.props["renditions"][2]["used"][0]["url"], Value::Null);
    let index = "/admin/media/renditions";
    let refused = send(&mut librarian, Method::DELETE, edit, json!({}), index).await;
    let errors = errors_after(&mut librarian, &refused, index).await;
    assert!(errors.get("rendition").is_some(), "{errors}");
    let medium = "/admin/media/renditions/medium";
    let gone = send(&mut librarian, Method::DELETE, medium, json!({}), index).await;
    assert_redirect(&gone, 303, "/admin/media/renditions");

    // The display pages are sent what each presenter says about its settings.
    let display = page(
        &mut root,
        "/admin/structure/content/album/presentations/full",
        "Admin/Display/Presentation",
    )
    .await;
    assert_eq!(display.props["image_renditions"], json!(["large", "card"]));
    let image = display.props["presenters"]["cover"]
        .as_array()
        .expect("choices")
        .iter()
        .find(|choice| choice["name"] == "image")
        .expect("offered")
        .clone();
    assert_eq!(image["settings"][0]["kind"], "image_rendition");
    assert_eq!(image["settings"][0]["name"], "rendition");
}
