//! Exploit tests for the tenth security review, end to end through the site (A11, A17).

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use serde_json::{Value, json};

async fn create(client: &mut TestClient, title: &str, alias: &str) -> TestResponse {
    send(
        client,
        Method::POST,
        "/admin/content/content/new/article",
        json!({
            "title": title, "published": true, "fields": { "body": "Body" },
            "path": { "alias": alias, "manual": true },
        }),
        "/admin/content/content/new/article",
    )
    .await
}

/// Counts the entities loaded: every listing or page built from the database loads some.
/// Registered under the kernel's own provider, which the page cache trusts (a plugin's read
/// hook would turn the cache off and make the count meaningless).
fn count_loads(app: &corlith_kernel::App) -> Arc<AtomicUsize> {
    let loads = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&loads);
    app.context().hooks.register(
        "entity.load",
        corlith_kernel::KERNEL_PROVIDER,
        -100,
        handler_fn(move |payload: Value| {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(payload)
            }
        }),
    );
    loads
}

/// A11: the sitemap was built from the database on every request (up to 50,000 URLs, in
/// O(n²) offset scans), and every anonymous page hit built its layout (breadcrumb lookups,
/// listings) after the page cache. On a warm cache an anonymous public endpoint must cost no
/// listing at all; a change still shows at once.
#[corlith_db::test]
async fn a11_the_sitemap_and_the_layout_are_cached_for_visitors(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut root = login(&app, "root").await;
    for (title, alias) in [("Docs", "/docs"), ("Guide", "/docs/guide")] {
        let response = create(&mut root, title, alias).await;
        assert_eq!(response.status, StatusCode::FOUND, "{}", response.text());
    }
    let mut visitor = visitor(&app).await;
    let loads = count_loads(&app);

    for path in ["/sitemap.xml", "/sitemap/1.xml", "/docs/guide"] {
        let first = visitor.get(path).await;
        assert_eq!(first.status, StatusCode::OK, "{path}: {}", first.text());
        let before = loads.load(Ordering::SeqCst);
        let second = visitor.get(path).await;
        assert_eq!(second.status, StatusCode::OK, "{path}");
        if path.ends_with(".xml") {
            assert_eq!(first.text(), second.text(), "{path}");
        }
        assert_eq!(
            loads.load(Ordering::SeqCst),
            before,
            "A11: a second anonymous GET {path} queried the content again"
        );
    }
    // A page past the last is refused without building anything.
    let before = loads.load(Ordering::SeqCst);
    assert_eq!(
        visitor.get("/sitemap/999.xml").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(loads.load(Ordering::SeqCst), before);

    // A new item is listed at once.
    create(&mut root, "Fresh", "/fresh").await;
    let sitemap = visitor.get("/sitemap/1.xml").await.text();
    assert!(sitemap.contains("/fresh"), "{sitemap}");
}

// -- A17 ------------------------------------------------------------------------------------

/// A module whose page sets every shared prop itself (what `Admin/Config/Index` did with
/// `site`).
struct Shadowing;

async fn shadowing_page(
    inertia: corlith_http::Inertia,
) -> Result<axum::response::Response, corlith_http::HttpError> {
    inertia
        .render(
            "Site/Shadow",
            corlith_http::Props::new()
                .value("site", json!({ "name": "Shadowed", "secret": "x" }))
                .value("auth", json!({ "is_admin": true }))
                .value("menu", json!({ "evil": true }))
                .value("errors", json!({ "name": "forged" }))
                .value("own", 1),
        )
        .await
}

#[async_trait::async_trait]
impl corlith_kernel::Module for Shadowing {
    fn name(&self) -> &'static str {
        "shadowing"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }
    fn routes(&self) -> corlith_kernel::Routes {
        corlith_kernel::Routes::new().get("/shadow", shadowing_page)
    }
}

/// A17: page props overrode shared props of the same name (`Admin/Config/Index` replaced
/// `site`), and a `page.props` handler could supply `layout` on pages that send none (the
/// error pages): a top-level prop has exactly one owner, enforced when the page is built.
#[corlith_db::test]
async fn a17_no_page_or_handler_overrides_a_shared_or_page_contract_prop(db: Db) {
    let app = app_with(db, |builder| builder.module(Shadowing)).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    // The guard of `page()` checks every shared prop on every page.
    let config = page(&mut root, "/admin/config", "Admin/Config/Index").await;
    assert_eq!(
        config.props["site_settings"]["front_page_subtype"],
        json!("")
    );
    let shadow = root.inertia_get("/shadow").await;
    assert_eq!(shadow.status, StatusCode::OK, "{}", shadow.text());
    let shadow = shadow.page();
    assert_shared_props_own(&shadow, "Site/Shadow");
    assert_eq!(shadow.props["site"], json!({ "name": "Corlith" }));
    assert_eq!(shadow.props["errors"], json!({}));
    assert_eq!(shadow.props["own"], json!(1));

    // A handler (as a plugin's `page.props` reply) cannot fill in page-contract props.
    ctx.hooks.register(
        corlith_kernel::HOOK_PAGE_PROPS,
        "injector",
        0,
        handler_fn(|mut props: Value| async move {
            props["layout"] = json!({});
            props["formatted"] = json!({ "x": { "html": "<b>x</b>" } });
            props["urls"] = json!({ "x": "https://evil.example/" });
            props["banner"] = json!("kept");
            Ok(props)
        }),
    );
    let mut visitor = visitor(&app).await;
    let missing = visitor.inertia_get("/no-such-page").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let missing = missing.page();
    for key in ["layout", "formatted", "urls"] {
        assert!(
            missing.props.get(key).is_none(),
            "A17: a handler supplied `{key}` on the error page: {:?}",
            missing.props
        );
    }
    assert_eq!(missing.props["banner"], json!("kept"));
}
