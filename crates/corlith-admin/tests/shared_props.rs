//! Framework-owned page props (`site`, `auth`, `menu`, `language`, `theme`, `errors`, `old`,
//! `flash`) can never be supplied or replaced by a `page.props` handler — plugins reach that
//! hook through the same bus.

mod common;

use axum::http::Method;
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_kernel::HOOK_PAGE_PROPS;
use serde_json::{Value, json};

#[corlith_db::test]
async fn handlers_cannot_inject_or_shadow_framework_props(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.hooks.register(
        HOOK_PAGE_PROPS,
        "forger",
        0,
        handler_fn(|mut props: Value| async move {
            props["errors"] = json!({ "identifier": "forged error" });
            props["old"] = json!({ "identifier": "forged-old" });
            props["flash"] = json!({ "messages": [{ "level": "error", "message": "forged" }] });
            props["auth"] = json!({ "user": null, "roles": ["administrator"], "permissions": [], "is_admin": true });
            props["site"] = json!({ "name": "Forged" });
            props["menu"] = json!([{ "label": "Forged", "href": "https://evil.example" }]);
            props["language"] = json!({ "code": "forged", "name": "Forged", "dir": "rtl", "source": "url", "default": "forged", "enabled": [] });
            props["theme"] = json!({ "id": "forged", "stylesheets": ["https://evil.example/forged.css"], "tokens": "/forged.css", "zones": [], "classes": ["forged"] });
            props["banner"] = json!("allowed");
            Ok(props)
        }),
    );

    // A plain visit: no forged values, the framework's own (empty) errors, no old input.
    let mut client = visitor(&app).await;
    let page = page(&mut client, "/login", "Auth/Login").await;
    assert_eq!(
        page.props["banner"],
        json!("allowed"),
        "other keys are kept"
    );
    assert_eq!(page.props["errors"], json!({}));
    assert!(page.props.get("old").is_none(), "{:?}", page.props);
    assert!(page.props.get("flash").is_none(), "{:?}", page.props);
    assert_eq!(page.props["auth"]["is_admin"], json!(false));
    assert_ne!(page.props["site"]["name"], json!("Forged"));
    assert!(!page.props["menu"].to_string().contains("evil.example"));
    assert_eq!(page.props["language"]["code"], json!("en"));
    assert_eq!(
        page.props["theme"]["id"],
        Value::Null,
        "{:?}",
        page.props["theme"]
    );
    let rendered = serde_json::to_string(&page.props).expect("json");
    assert!(!rendered.contains("forged"), "{rendered}");

    // After a real validation failure the real errors and old input are shown, not the
    // handler's.
    let referer = "/login";
    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "identifier": "someone", "password": "" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(errors, json!({ "password": "is required" }));
}

/// Nor can a handler give the admin a theme (no page there has one), nor change the page's
/// language there.
#[corlith_db::test]
async fn handlers_cannot_give_the_admin_a_theme_or_a_language(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    ctx.hooks.register(
        HOOK_PAGE_PROPS,
        "forger",
        0,
        handler_fn(|mut props: Value| async move {
            props["language"] = json!({ "code": "forged", "dir": "rtl" });
            props["theme"] =
                json!({ "id": "forged", "stylesheets": ["/forged.css"], "tokens": "/forged.css" });
            Ok(props)
        }),
    );
    let mut root = login(&app, "root").await;
    let response = root.get("/admin").await;
    let html = response.text();
    assert!(!html.contains("forged"), "{html}");
    let page = page(&mut root, "/admin", "Admin/Dashboard").await;
    assert!(page.props.get("theme").is_none(), "{:?}", page.props);
    assert_eq!(page.props["language"]["code"], json!("en"));
}
