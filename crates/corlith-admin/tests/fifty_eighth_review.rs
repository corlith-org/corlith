//! The fifty-eighth security review: no cache, the browser's own included, stores what an account
//! was shown, and no private page is drawn before the client could look at it.

mod common;

use axum::body::Body;
use axum::http::StatusCode;
use common::*;
use corlith_db::Db;
use corlith_http::headers::{X_INERTIA_PARTIAL_COMPONENT, X_INERTIA_PARTIAL_DATA};
use corlith_http::testing::{TestResponse, inertia_get};
use corlith_kernel::ssr::testing::FakeRenderService;

/// Whether the answer forbids every cache to store it.
fn unstored(response: &TestResponse) -> bool {
    response
        .header_all("cache-control")
        .iter()
        .flat_map(|value| value.split(','))
        .any(|directive| directive.trim() == "no-store")
}

/// Pages of the site, of the administration, and errors of both.
const PAGES: [(&str, StatusCode); 8] = [
    ("/", StatusCode::OK),
    ("/search", StatusCode::OK),
    ("/login", StatusCode::OK),
    ("/no-such-page", StatusCode::NOT_FOUND),
    ("/admin", StatusCode::OK),
    ("/admin/people", StatusCode::OK),
    ("/admin/no-such-page", StatusCode::NOT_FOUND),
    ("/admin/account/security", StatusCode::OK),
];

/// AY1: whatever the site lets browsers keep pages for, and whether or not the history can be
/// encrypted, each page rendered for an account is stored nowhere, as a document, as a page object
/// and as a part of one. A visitor's pages keep the policy they had.
#[corlith_db::test]
async fn no_page_shown_to_an_account_is_stored(db: Db) {
    let mut made = false;
    for (url, max_age) in [
        ("https://site.example", 0),
        ("https://site.example", 60),
        ("http://site.example", 60),
    ] {
        let app = app_with(db.clone(), move |builder| {
            builder.settings(move |settings| {
                settings.app.base_url = url.to_owned();
                settings.cache.page_http_max_age_secs = max_age;
            })
        })
        .await;
        if !made {
            admin(app.context()).await;
            made = true;
        }
        let mut root = login(&app, "root").await;
        for (path, status) in PAGES {
            let document = root.get(path).await;
            assert_eq!(document.status, status, "{path}");
            assert!(document.text().contains("\"username\":\"root\""), "{path}");
            assert!(unstored(&document), "{url}{path}: {:?}", document.headers);
            let object = root.inertia_get(path).await;
            assert_eq!(object.status, status, "{path}");
            assert!(unstored(&object), "{url}{path}: {:?}", object.headers);
            let page = object.page();
            let request = inertia_get(path, Some(&page.version))
                .header(X_INERTIA_PARTIAL_COMPONENT, &page.component)
                .header(X_INERTIA_PARTIAL_DATA, "auth")
                .body(Body::empty())
                .expect("a request");
            let part = root.send(request).await;
            assert!(unstored(&part), "{url}{path}, a part: {:?}", part.headers);
        }
        let mut anyone = visitor(&app).await;
        let kept = if max_age == 0 {
            "no-store"
        } else {
            "private, max-age=60"
        };
        for (path, policy) in [
            ("/", kept),
            ("/no-such-page", "private, no-cache"),
            ("/login", "no-store"),
        ] {
            let document = anyone.get(path).await;
            assert_eq!(document.header("cache-control"), Some(policy), "{path}");
            let object = anyone.inertia_get(path).await;
            assert_eq!(object.header("cache-control"), Some(policy), "{path}");
        }
    }
}

/// AY1: a page rendered on the server is drawn before any script of it runs, so an account's is
/// left to the browser; a visitor's is rendered as ever.
#[corlith_db::test]
async fn no_page_shown_to_an_account_is_rendered_on_the_server(db: Db) {
    let service = FakeRenderService::start().await.expect("render service");
    let url = service.url();
    let app = app_with(db, move |builder| {
        builder.settings(move |settings| {
            settings.ssr.enabled = true;
            settings.ssr.url = url;
        })
    })
    .await;
    admin(app.context()).await;
    let mut root = login(&app, "root").await;
    let before = service.renders();
    let html = root.get("/").await.text();
    assert!(html.contains("<div id=\"app\"></div>"), "{html}");
    assert!(!html.contains("data-server-rendered"), "{html}");
    assert_eq!(service.renders(), before, "nor sent to the service");
    let html = visitor(&app).await.get("/").await.text();
    assert!(html.contains("data-server-rendered"), "{html}");
}
