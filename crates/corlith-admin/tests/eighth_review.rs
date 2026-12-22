//! The seventh review's X9 remainder through the whole application (eighth review list): a
//! default `Cache-Control` for every response that carries session-dependent content, while
//! the page cache still serves anonymous cacheable pages with their own policy.

mod common;

use axum::http::StatusCode;
use common::*;
use corlith_db::Db;
use corlith_http::testing::TestClient;

#[corlith_db::test]
async fn x9_responses_default_to_no_store_and_the_page_cache_still_serves_anonymous_pages(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| {
            settings.cache.page_ttl_secs = 300;
            settings.cache.page_http_max_age_secs = 60;
        })
    })
    .await;
    let ctx = app.context();
    article(ctx, "Hello", true, None).await;

    // A visitor without cookies is given none by a public page, whose policy is private all
    // the same.
    let bare = TestClient::new(app.router()).inertia_get("/").await;
    assert_eq!(bare.status, StatusCode::OK);
    assert!(bare.header_all("set-cookie").is_empty());
    assert_eq!(bare.header("cache-control"), Some("private, max-age=60"));

    // One who has opened a form has a session, whose cookie each page renews. The cacheable
    // page keeps its private policy (never shared, so the cookie is never handed on).
    let mut fresh = visitor(&app).await;
    let first = fresh.inertia_get("/").await;
    assert_eq!(first.status, StatusCode::OK);
    assert!(
        !first.header_all("set-cookie").is_empty(),
        "a page renews the session's cookie"
    );
    assert_eq!(first.header("cache-control"), Some("private, max-age=60"));
    let before = ctx.pages.stats();
    let second = fresh.inertia_get("/").await;
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(second.header("cache-control"), Some("private, max-age=60"));
    assert_eq!(
        ctx.pages.stats().hits,
        before.hits + 1,
        "the page cache no longer serves an anonymous page"
    );

    // Dynamic answers nobody gave a policy are not stored: a redirect of an anonymous visitor
    // away from the admin, and a 404.
    let redirect = fresh.get("/admin").await;
    assert!(redirect.status.is_redirection(), "{:?}", redirect.status);
    assert_eq!(
        redirect.header("cache-control"),
        Some("no-store"),
        "X9: a dynamic redirect carries no Cache-Control"
    );
    let missing = fresh.get("/no-such-page-here").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let control = missing.header("cache-control").expect("a policy");
    assert!(
        control.contains("no-store") || control.contains("private"),
        "X9: {control}"
    );
}
