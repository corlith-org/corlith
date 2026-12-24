//! Dashboard, configuration, assistant and the public site, plus the `page.props` hook.

mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_ai::testing::{MockProvider, placeholder_config, submission, text_reply};
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_kernel::HOOK_PAGE_PROPS;
use serde_json::{Value, json};

#[corlith_db::test]
async fn dashboard(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    article(ctx, "One", true, Some(&root)).await;
    article(ctx, "Two", false, None).await;
    let mut client = login(&app, "root").await;
    let page = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_props(
        &page,
        &[
            "stats",
            "recent",
            "warnings",
            "time_zone_settings",
            "first_steps",
            "cards",
            "plugin_news",
        ],
    );
    assert_eq!(page.props["warnings"], json!([]));
    // Not a site `corlith setup` made.
    assert_eq!(page.props["first_steps"], json!([]));
    assert_eq!(
        page.props["stats"],
        json!({ "content": 2, "users": 1, "plugins": 0 })
    );
    let recent = page.props["recent"].as_array().expect("recent");
    assert_eq!(recent.len(), 2);
    assert_keys(&recent[0], &SUMMARY_KEYS);
    assert_eq!(recent[0]["title"], json!("Two"));
}

#[corlith_db::test]
async fn configuration(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let page = page(&mut client, "/admin/config", "Admin/Config/Index").await;
    assert_props(
        &page,
        &[
            "site_settings",
            "home_item",
            "home_listings",
            "time_zone",
            "export_available",
            "import_preview",
            "max_archive_bytes",
        ],
    );
    assert_eq!(
        page.props["site_settings"],
        json!({ "name": "Corlith", "front_page_subtype": "", "visitor_account_links": true, "home_page": "" })
    );
    assert_eq!(page.props["export_available"], json!(true));

    let referer = "/admin/config";
    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "name": " ", "front_page_subtype": "nope" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        keys(&errors).into_iter().collect::<Vec<_>>(),
        ["front_page_subtype", "name"]
    );
    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "name": "Bad", "front_page_subtype": "Not Valid" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        errors,
        json!({ "front_page_subtype": "is not a content subtype" })
    );

    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "name": " My Site ", "front_page_subtype": "page" }),
        referer,
    )
    .await;
    assert_redirect(&response, 303, referer);
    let next = client.follow(&response, true).await.page();
    assert_eq!(
        next.props["site_settings"],
        json!({ "name": "My Site", "front_page_subtype": "page", "visitor_account_links": true, "home_page": "" })
    );
    assert_eq!(ctx.site().await.expect("site").front_page_subtype, "page");
}

#[corlith_db::test]
async fn site_pages_and_front_page_subtype(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let story = article(ctx, "Story", true, Some(&root)).await;
    let mut client = visitor(&app).await;

    let home = page(&mut client, "/", "Site/Home").await;
    assert_props(
        &home,
        &["items", "urls", "layout", "displays", "markup", "media"],
    );
    assert_keys(&home.props["items"], &PAGINATED_KEYS);
    assert_eq!(home.props["items"]["limit"], json!(10));
    let item = &home.props["items"]["items"][0];
    assert_keys(item, &ENTITY_KEYS);
    // Public pages never name an author by username (account cards: only a public card's
    // byline, and the site shows none by default).
    assert_eq!(item["owner"], Value::Null);
    assert_eq!(item["fields"], json!({ "body": "Body text" }));

    let entity = page(
        &mut client,
        &format!("/content/{}", story.id),
        "Site/Entity",
    )
    .await;
    assert_props(
        &entity,
        &[
            "subtype", "entity", "layout", "media", "display", "byline", "markup", "urls",
        ],
    );
    assert_keys(&entity.props["subtype"], &SUBTYPE_KEYS);
    assert_keys(&entity.props["entity"], &ENTITY_KEYS);
    assert_eq!(
        client
            .inertia_get(&format!("/content/{}", uuid::Uuid::now_v7()))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    ctx.save_site(corlith_kernel::SiteConfig {
        name: "S".into(),
        front_page_subtype: "page".into(),
        visitor_account_links: true,
        home_page: String::new(),
    })
    .await
    .expect("saved");
    let home = page(&mut client, "/?offset=0", "Site/Home").await;
    assert_eq!(home.props["items"]["total"], json!(0));

    // Without the view permission, nothing is listed and nothing can be opened.
    ctx.roles
        .revoke(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "content.view_published",
        )
        .await
        .expect("revoke");
    ctx.save_site(corlith_kernel::SiteConfig {
        name: "S".into(),
        front_page_subtype: String::new(),
        visitor_account_links: true,
        home_page: String::new(),
    })
    .await
    .expect("saved");
    let home = page(&mut client, "/", "Site/Home").await;
    assert_eq!(home.props["items"]["items"], json!([]));
    assert_eq!(
        client
            .inertia_get(&format!("/content/{}", story.id))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[corlith_db::test]
async fn page_props_hook_extends_shared_props_and_failures_do_not_break_pages(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.hooks.register(
        HOOK_PAGE_PROPS,
        "test",
        0,
        handler_fn(|mut props: Value| async move {
            props["banner"] = json!("Maintenance tonight");
            props["auth"] = json!({ "is_admin": true });
            Ok(props)
        }),
    );
    ctx.hooks.register(
        HOOK_PAGE_PROPS,
        "broken",
        1,
        handler_fn(|_| async { Err(corlith_core::Error::plugin("boom")) }),
    );
    ctx.hooks.register(
        HOOK_PAGE_PROPS,
        "weird",
        2,
        handler_fn(|_| async { Ok(json!("not an object")) }),
    );
    let mut client = visitor(&app).await;
    let page = page(&mut client, "/login", "Auth/Login").await;
    assert_eq!(
        page.props["auth"]["is_admin"],
        json!(false),
        "core props cannot be replaced"
    );
    // The last handler returned garbage, so only the core props survive...
    assert!(page.props.get("banner").is_none());

    ctx.hooks.remove_provider("weird");
    let page = common::page(&mut client, "/login", "Auth/Login").await;
    assert_eq!(page.props["banner"], json!("Maintenance tonight"));
    assert_eq!(page.props["auth"]["is_admin"], json!(false));
}

#[corlith_db::test]
async fn assistant_unconfigured(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let page = page(&mut client, "/admin/assistant", "Admin/Assistant").await;
    assert_props(&page, &["configured", "draft"]);
    assert_eq!(page.props["configured"], json!(false));
    assert_eq!(page.props["draft"], Value::Null);
    let referer = "/admin/assistant";
    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "instructions": "Make a plugin", "plugin_id": "" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert!(
        errors["instructions"]
            .as_str()
            .expect("message")
            .contains("not configured")
    );
}

#[corlith_db::test]
async fn assistant_drafts_with_the_injected_provider(db: Db) {
    let files = plugin_files("greeter");
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let provider = Arc::new(
        MockProvider::new()
            .then(Ok(text_reply("thinking out loud")))
            .then(Ok(submission(
                &files,
                &[],
                &[("log", "Write greetings to the log")],
                "A greeter",
            ))),
    );
    let app = app_with(db, |builder| {
        builder
            .model_provider(provider.clone())
            .assistant_config(placeholder_config())
    })
    .await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let page = page(&mut client, "/admin/assistant", "Admin/Assistant").await;
    assert_eq!(page.props["configured"], json!(true));

    let referer = "/admin/assistant";
    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "instructions": "  ", "plugin_id": "" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert!(errors["instructions"].is_string());
    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "instructions": "x", "plugin_id": "Bad Id" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(errors, json!({ "plugin_id": "must be a key" }));

    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "instructions": "Greet visitors", "plugin_id": "greeter" }),
        referer,
    )
    .await;
    assert_eq!(response.status, StatusCode::OK);
    let page = corlith_http::testing::assert_inertia_component(&response, "Admin/Assistant");
    let draft = &page.props["draft"];
    assert_keys(
        draft,
        &[
            "summary",
            "requested_capabilities",
            "dependencies",
            "capability_changes",
            "warnings",
            "files",
        ],
    );
    assert_eq!(draft["summary"], json!("A greeter"));
    assert_eq!(
        draft["requested_capabilities"],
        json!([{ "capability": "log", "reason": "Write greetings to the log" }])
    );
    assert_eq!(draft["warnings"], json!([]));
    assert_keys(&draft["files"][0], &["path", "content"]);
    assert_eq!(draft["files"].as_array().expect("files").len(), 2);
    assert_eq!(provider.remaining(), 0);
}

/// The `visitor_account_links` setting: on unless turned off; off, the server tells public
/// pages to draw no account link for a visitor, also for pages already cached. It hides
/// links only.
#[corlith_db::test]
async fn visitor_account_links_can_be_turned_off(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = visitor(&app).await;
    let mut root = login(&app, "root").await;
    let shown = json!({ "name": "Corlith" });
    let hidden = json!({ "name": "Corlith", "account_links": false });

    // By default nothing is said, and the page is cached.
    assert_eq!(
        page(&mut client, "/", "Site/Home").await.props["site"],
        shown
    );
    let hits = ctx.pages.stats().hits;
    assert_eq!(
        page(&mut client, "/", "Site/Home").await.props["site"],
        shown
    );
    assert!(ctx.pages.stats().hits > hits, "the front page is cached");

    for links in [false, true] {
        let response = send(
            &mut root,
            Method::PUT,
            "/admin/config",
            json!({ "name": "Corlith", "front_page_subtype": "", "visitor_account_links": links }),
            "/admin/config",
        )
        .await;
        assert_redirect(&response, 303, "/admin/config");
        let expected = if links { &shown } else { &hidden };
        // The first request after the change, then one answered from the cache.
        let hits = ctx.pages.stats().hits;
        for _ in 0..2 {
            let home = client.inertia_get("/").await.page();
            assert_eq!(&home.props["site"], expected);
            assert_eq!(home.props["auth"]["user"], Value::Null);
        }
        assert!(ctx.pages.stats().hits > hits, "the front page is cached");
        if !links {
            let html = client.get("/").await.text();
            assert!(!html.contains("/login"), "{html}");
            // Signed-in people keep what their own links are drawn from.
            let home = root.inertia_get("/").await.page();
            assert_eq!(home.props["auth"]["user"]["username"], "root");
            // Only links are hidden: the sign-in page answers as before.
            let sign_in = client.inertia_get("/login").await;
            assert_eq!(sign_in.page().component, "Auth/Login");
        }
    }
}

/// Configuration made before the setting existed still imports, and shows the links.
#[test]
fn site_documents_without_visitor_account_links_are_accepted() {
    use corlith_entity::ConfigSchema as _;
    let problems = |data: Value| corlith_kernel::SiteSchema.validate("system.site", &data, None);
    let old = json!({ "name": "Site", "front_page_subtype": "" });
    assert!(problems(old.clone()).is_empty());
    let read: corlith_kernel::SiteConfig = serde_json::from_value(old).expect("reads");
    assert!(read.visitor_account_links);
    assert!(problems(json!({ "name": "Site", "visitor_account_links": false })).is_empty());
    assert!(!problems(json!({ "name": "Site", "visitor_account_links": "no" })).is_empty());
}
