//! The web API with the session cookie (writes need the site's CSRF token and origin), and
//! the admin's API token page: making a token needs the password again, shows the token once,
//! is audited, and revoking stops it at once. Runs on every backend.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::{PASSWORD, app_with, assert_keys, login, page, role, send, user};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::App;
use corlith_kernel::governance::{AuditQuery, audit_log};
use serde_json::{Value, json};

async fn api_app(db: corlith_db::Db) -> App {
    app_with(db, |builder| {
        builder.settings(|settings| settings.api.enabled = true)
    })
    .await
}

fn code(response: &TestResponse) -> String {
    response.json()["error"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn api_request(method: Method, path: &str, body: Option<&Value>) -> axum::http::request::Builder {
    let builder = Request::builder().method(method).uri(path);
    match body {
        Some(_) => builder.header("content-type", "application/json"),
        None => builder,
    }
}

fn json_body(value: Option<&Value>) -> Body {
    value.map_or_else(Body::empty, |value| Body::from(value.to_string()))
}

#[corlith_db::test]
async fn cookie_writes_need_the_sites_csrf_token_and_origin(db: corlith_db::Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "writer",
        &[
            "admin.access",
            "content.view_published",
            "content.article.create",
        ],
    )
    .await;
    user(ctx, "wanda", &["writer"]).await;
    let mut client = login(&app, "wanda").await;
    let item = json!({ "title": "From the browser" });
    let path = "/api/v1/types/article/items";

    // Reads with the cookie need nothing more.
    let me = client
        .send(
            api_request(Method::GET, "/api/v1/me", None)
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.text());
    assert_eq!(me.json()["credential"]["kind"], "session");

    // A write without the token: refused, nothing created.
    let forged = client
        .send_without_xsrf(
            api_request(Method::POST, path, Some(&item))
                .body(json_body(Some(&item)))
                .expect("request"),
        )
        .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN, "{}", forged.text());
    assert_eq!(code(&forged), "csrf_failed");
    // With a wrong token: refused.
    let wrong = client
        .send_without_xsrf(
            api_request(Method::POST, path, Some(&item))
                .header("x-xsrf-token", "not-the-token")
                .body(json_body(Some(&item)))
                .expect("request"),
        )
        .await;
    assert_eq!(code(&wrong), "csrf_failed");
    // With the token but from another origin: refused.
    let cross = client
        .send(
            api_request(Method::POST, path, Some(&item))
                .header("origin", "https://evil.example")
                .body(json_body(Some(&item)))
                .expect("request"),
        )
        .await;
    assert_eq!(code(&cross), "csrf_failed");
    let list = client
        .send(
            api_request(Method::GET, path, None)
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(
        list.json()["total"],
        0,
        "nothing was created: {}",
        list.text()
    );
    // With the token from the site itself: created.
    let created = client
        .send(
            api_request(Method::POST, path, Some(&item))
                .body(json_body(Some(&item)))
                .expect("request"),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    // CORS never lets another origin use the cookie: no credentials header, ever.
    assert!(created.header("access-control-allow-credentials").is_none());
}

#[corlith_db::test]
async fn a_bearer_token_ignores_the_session(db: corlith_db::Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "reader",
        &["admin.access", "content.view_published", "api.tokens.own"],
    )
    .await;
    user(ctx, "rita", &["reader"]).await;
    let mut client = login(&app, "rita").await;
    let response = client
        .send(
            api_request(Method::GET, "/api/v1/me", None)
                .header("authorization", "Bearer crlt_000000000000_0000")
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(
        response.status,
        StatusCode::UNAUTHORIZED,
        "{}",
        response.text()
    );
}

/// The token text in the page that made it.
fn created_token(response: &TestResponse) -> String {
    let page = response.page();
    page.props["created"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("no token in {:?}", page.props))
        .to_owned()
}

#[corlith_db::test]
async fn the_token_page_needs_the_password_shows_the_token_once_and_revokes(db: corlith_db::Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "writer",
        &["admin.access", "content.view_published", "api.tokens.own"],
    )
    .await;
    user(ctx, "wanda", &["writer"]).await;
    let mut client = login(&app, "wanda").await;
    let index = page(&mut client, "/admin/account/tokens", "Admin/Account/Tokens").await;
    assert_eq!(index.props["tokens"], json!([]));
    assert_eq!(index.props["can_create"], true);
    assert_eq!(index.props["api_enabled"], true);
    assert_eq!(index.props["created"], Value::Null);
    let scopes: Vec<&str> = index.props["scopes"]
        .as_array()
        .expect("scopes")
        .iter()
        .filter_map(|scope| scope["id"].as_str())
        .collect();
    assert!(scopes.contains(&"content.view_published"));
    assert!(
        !scopes.contains(&"content.view_unpublished"),
        "only what she holds"
    );
    // Each named as on the permissions page: key, title and declared title (H6).
    assert_keys(
        &index.props["scopes"][0],
        &["id", "title", "declared_title"],
    );

    // Without the password, or with a wrong one: no token.
    for password in ["", "wrong password"] {
        let response = send(
            &mut client,
            Method::POST,
            "/admin/account/tokens",
            json!({ "name": "CI", "password": password }),
            "/admin/account/tokens",
        )
        .await;
        assert_eq!(response.status.as_u16(), 303, "{}", response.text());
    }
    let made = send(
        &mut client,
        Method::POST,
        "/admin/account/tokens",
        json!({
            "name": "CI",
            "password": PASSWORD,
            "expires_in_days": 7,
            "scopes": ["content.view_published"],
        }),
        "/admin/account/tokens",
    )
    .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    assert_eq!(made.header("cache-control"), Some("no-store"));
    let token = created_token(&made);
    assert!(token.starts_with("crlt_"));
    // Shown once: the page afterwards lists it without its text.
    let again = page(&mut client, "/admin/account/tokens", "Admin/Account/Tokens").await;
    let listed = serde_json::to_string(&again.props).expect("json");
    assert!(!listed.contains(&token));
    assert_eq!(again.props["tokens"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        again.props["tokens"][0]["scopes"],
        json!(["content.view_published"])
    );
    let id = again.props["tokens"][0]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    // It works against the API, with the scope.
    let mut api = TestClient::new(app.router());
    let me = api
        .send(
            Request::get("/api/v1/me")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.text());
    assert_eq!(me.json()["permissions"], json!(["content.view_published"]));

    // Revoked from the page: refused at once.
    let revoked = send(
        &mut client,
        Method::DELETE,
        &format!("/admin/account/tokens/{id}"),
        json!({}),
        "/admin/account/tokens",
    )
    .await;
    assert_eq!(revoked.status.as_u16(), 303, "{}", revoked.text());
    let me = api
        .send(
            Request::get("/api/v1/me")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);

    // Audited, without the secret.
    let records = audit_log(
        ctx,
        &AuditQuery {
            action: Some("api.token.".into()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert_eq!(records.entries.len(), 2);
    assert!(
        records
            .entries
            .iter()
            .all(|entry| entry.ip.is_some() || entry.session.is_some())
    );
    assert!(
        !serde_json::to_string(&records.entries)
            .expect("json")
            .contains(&token)
    );
}

#[corlith_db::test]
async fn the_token_page_refuses_without_the_permission_and_others_tokens(db: corlith_db::Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    role(ctx, "plain", &["admin.access"]).await;
    role(ctx, "writer", &["admin.access", "api.tokens.own"]).await;
    user(ctx, "pat", &["plain"]).await;
    user(ctx, "wanda", &["writer"]).await;
    let mut pat = login(&app, "pat").await;
    let index = page(&mut pat, "/admin/account/tokens", "Admin/Account/Tokens").await;
    assert_eq!(index.props["can_create"], false);
    let refused = send(
        &mut pat,
        Method::POST,
        "/admin/account/tokens",
        json!({ "name": "x", "password": PASSWORD }),
        "/admin/account/tokens",
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
    // Wanda's token cannot be revoked from Pat's page: it does not exist there.
    let mut wanda = login(&app, "wanda").await;
    let made = send(
        &mut wanda,
        Method::POST,
        "/admin/account/tokens",
        json!({ "name": "mine", "password": PASSWORD }),
        "/admin/account/tokens",
    )
    .await;
    let id = made.page().props["created"]["record"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let foreign = send(
        &mut pat,
        Method::DELETE,
        &format!("/admin/account/tokens/{id}"),
        json!({}),
        "/admin/account/tokens",
    )
    .await;
    assert_eq!(foreign.status, StatusCode::NOT_FOUND, "{}", foreign.text());
}
