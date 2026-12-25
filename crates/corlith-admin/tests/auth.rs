//! `Auth/Login`, logout, CSRF, throttling and session termination.

mod common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_admin::login_failed;
use corlith_auth::{ThrottleConfig, UserStatus, UserUpdate};
use corlith_db::Db;
use corlith_http::testing::assert_inertia_component;
use serde_json::{Value, json};

#[corlith_db::test]
async fn login_page_renders_with_shared_props(db: Db) {
    let app = app(db).await;
    let mut client = visitor(&app).await;
    let page = page(&mut client, "/login", "Auth/Login").await;
    assert_props(&page, &["accounts", "to"]);
    assert_eq!(
        page.props["accounts"],
        json!({ "registration": false, "password_reset": false }),
        "no account links without a mail transport"
    );
    assert_eq!(page.props["site"], json!({ "name": "Corlith" }));
    assert_eq!(
        page.props["auth"],
        json!({ "user": null, "roles": ["anonymous"], "permissions": ["content.view_published", "term.view_published"], "is_admin": false })
    );
    assert_eq!(page.props["menu"], json!([]));
    assert_eq!(page.props["errors"], json!({}));

    // A full (non-Inertia) visit renders the HTML shell with the same page object.
    let html = client.get("/login").await;
    assert_eq!(html.status, StatusCode::OK);
    assert!(html.text().contains("data-page=\"app\""));
    assert_inertia_component(&html, "Auth/Login");
}

#[corlith_db::test]
async fn login_redirects_admins_to_the_dashboard_and_others_home(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    user(ctx, "reader", &[]).await;

    let mut client = visitor(&app).await;
    let before = client.cookie("corlith_session").map(str::to_owned);
    let response = client
        .inertia_json(
            Method::POST,
            "/login",
            &json!({ "identifier": "ROOT@example.com", "password": PASSWORD }),
        )
        .await;
    assert_redirect(&response, 302, "/admin");
    assert_ne!(
        client.cookie("corlith_session").map(str::to_owned),
        before,
        "session id is cycled"
    );
    let page = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(page.props["auth"]["user"]["id"], json!(root.id));
    assert_eq!(page.props["auth"]["is_admin"], json!(true));
    assert_eq!(
        page.props["auth"]["permissions"],
        json!([]),
        "empty for admins"
    );
    // Few entries at the first level: whatever else there is stands in a group, whose heading
    // is no link.
    let menu = page.props["menu"].as_array().expect("menu");
    let labels = |items: &[Value]| -> Vec<String> {
        items
            .iter()
            .map(|item| item["label"].as_str().expect("label").to_owned())
            .collect()
    };
    let shown: Vec<(String, Option<&str>, Vec<String>)> = menu
        .iter()
        .map(|item| {
            assert_ne!(item.get("group").is_some(), item.get("href").is_some());
            let below = item["children"].as_array().map_or(&[][..], Vec::as_slice);
            let label = item["label"].as_str().expect("label").to_owned();
            (label, item["group"].as_str(), labels(below))
        })
        .collect();
    let expected: [(&str, Option<&str>, &[&str]); 9] = [
        ("Dashboard", None, &[]),
        ("Assistant", None, &[]),
        ("Content", Some("content"), &["Content", "Terms", "Media"]),
        (
            "Structure",
            Some("structure"),
            &[
                "Structure",
                "URL aliases",
                "Redirects",
                "Menus",
                "Listings",
                "Review stages",
                "Text formats",
            ],
        ),
        ("Appearance", Some("appearance"), &["Themes", "Pieces"]),
        ("People", Some("people"), &["People", "Agents"]),
        (
            "Languages",
            Some("languages"),
            &["Languages", "Configuration translation", "Interface text"],
        ),
        (
            "System",
            Some("system"),
            &[
                "Search",
                "Plugins",
                "Configuration",
                "Audit log",
                "Events",
                "Imports",
                "Jobs",
                "Mail",
                "Caches",
                "Approvals",
                "Previews",
            ],
        ),
        (
            "Your account",
            Some("own"),
            &["Your card", "API tokens", "Sign-in security"],
        ),
    ];
    let expected: Vec<(String, Option<&str>, Vec<String>)> = expected
        .iter()
        .map(|(label, group, below)| {
            let below = below.iter().map(|label| (*label).to_owned()).collect();
            ((*label).to_owned(), *group, below)
        })
        .collect();
    assert_eq!(shown, expected);
    let within = |group: &str| {
        let group = menu.iter().find(|item| item["group"] == json!(group));
        group.expect("the group")["children"].clone()
    };
    assert_eq!(
        within("people")[0]["children"],
        json!([
            { "label": "Roles", "href": "/admin/people/roles" },
            { "label": "Permissions", "href": "/admin/people/permissions" },
            { "label": "Personal data", "href": "/admin/people/personal-data" },
            { "label": "Account cards", "href": "/admin/people/cards" }
        ])
    );

    let mut reader = visitor(&app).await;
    let response = reader
        .inertia_json(
            Method::POST,
            "/login",
            &json!({ "identifier": "reader", "password": PASSWORD }),
        )
        .await;
    assert_redirect(&response, 302, "/");
}

#[corlith_db::test]
async fn login_returns_to_the_intended_page(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut client = visitor(&app).await;
    let response = client.inertia_get("/admin/people").await;
    assert_redirect(&response, 302, "/login");
    let response = client
        .inertia_json(
            Method::POST,
            "/login",
            &json!({ "identifier": "root", "password": PASSWORD }),
        )
        .await;
    assert_redirect(&response, 302, "/admin/people");
}

#[corlith_db::test]
async fn failures_are_uniform_and_validation_round_trips(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let blocked = user(ctx, "blocked", &[]).await;
    ctx.users
        .update(
            &corlith_auth::testing::authorized(),
            blocked.id,
            UserUpdate {
                status: Some(UserStatus::Blocked),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("blocks");
    user(ctx, "alice", &[]).await;

    let mut client = visitor(&app).await;
    for (identifier, password) in [
        ("alice", "wrong password here"),
        ("nobody", PASSWORD),
        ("blocked", PASSWORD),
    ] {
        let response = send(
            &mut client,
            Method::POST,
            "/login",
            json!({ "identifier": identifier, "password": password }),
            "/login",
        )
        .await;
        let errors = errors_after(&mut client, &response, "/login").await;
        assert_eq!(
            errors,
            json!({ "identifier": login_failed() }),
            "{identifier}"
        );
    }

    let response = send(
        &mut client,
        Method::POST,
        "/login",
        json!({ "identifier": " ", "password": "" }),
        "/login",
    )
    .await;
    assert_redirect(&response, 303, "/login");
    let page = client.inertia_get("/login").await.page();
    assert_eq!(
        page.props["errors"],
        json!({ "identifier": "is required", "password": "is required" })
    );
    assert_eq!(
        page.props["old"],
        json!({ "identifier": " " }),
        "the password is never echoed"
    );

    // A body that is not JSON is a form-level validation error.
    let request = corlith_http::testing::inertia(Method::POST, "/login", client.version())
        .header("content-type", "text/plain")
        .header("referer", "http://localhost:8080/login")
        .body(axum::body::Body::from("x"))
        .expect("request");
    let response = client.send(request).await;
    let errors = errors_after(&mut client, &response, "/login").await;
    assert!(
        errors["form"]
            .as_str()
            .expect("form error")
            .contains("Content-Type")
    );
}

#[corlith_db::test]
async fn login_is_throttled(db: Db) {
    let app = app_with(db, |builder| {
        builder.throttle(ThrottleConfig {
            max_failures_per_identifier: 2,
            max_failures_per_ip: 100,
            window: Duration::from_secs(600),
            ..ThrottleConfig::default()
        })
    })
    .await;
    user(app.context(), "alice", &[]).await;
    let mut client = visitor(&app).await;
    for _ in 0..2 {
        client
            .inertia_json(
                Method::POST,
                "/login",
                &json!({ "identifier": "alice", "password": "wrong password!!" }),
            )
            .await;
    }
    // The right password is now refused, with the lockout message (not the password one).
    let response = send(
        &mut client,
        Method::POST,
        "/login",
        json!({ "identifier": "alice", "password": PASSWORD }),
        "/login",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/login").await;
    let message = errors["identifier"].as_str().expect("message").to_owned();
    assert!(
        message.starts_with("Too many attempts. Try again in ") && message.ends_with("minutes."),
        "{message}"
    );
    assert_ne!(message, login_failed().as_str());

    // An unknown identifier is throttled the same way, with the same response.
    for _ in 0..2 {
        client
            .inertia_json(
                Method::POST,
                "/login",
                &json!({ "identifier": "nobody", "password": "wrong password!!" }),
            )
            .await;
    }
    let response = send(
        &mut client,
        Method::POST,
        "/login",
        json!({ "identifier": "nobody", "password": "wrong password!!" }),
        "/login",
    )
    .await;
    let unknown = errors_after(&mut client, &response, "/login").await;
    assert_eq!(unknown, json!({ "identifier": message }));
}

#[corlith_db::test]
async fn a_password_change_ends_the_users_other_sessions(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let editor = user(ctx, "editor", &["administrator"]).await;
    admin(ctx).await;
    let mut laptop = login(&app, "editor").await;
    let mut phone = login(&app, "editor").await;
    page(&mut laptop, "/admin", "Admin/Dashboard").await;
    page(&mut phone, "/admin", "Admin/Dashboard").await;

    ctx.users
        .set_password(
            &corlith_auth::testing::authorized(),
            editor.id,
            "a brand new long passphrase",
        )
        .await
        .expect("password changed");
    assert_redirect(&laptop.inertia_get("/admin").await, 302, "/login");
    assert_redirect(&phone.inertia_get("/admin").await, 302, "/login");
    // Signing in again with the new password works (a fresh session under the new epoch).
    let mut again = visitor(&app).await;
    let response = again
        .inertia_json(
            Method::POST,
            "/login",
            &json!({ "identifier": "editor", "password": "a brand new long passphrase" }),
        )
        .await;
    assert_eq!(response.status, StatusCode::FOUND);
    page(&mut again, "/admin", "Admin/Dashboard").await;

    // `end_sessions` ends it too.
    ctx.users
        .end_sessions(&corlith_auth::testing::authorized(), editor.id)
        .await
        .expect("ended");
    assert_redirect(&again.inertia_get("/admin").await, 302, "/login");
}

#[corlith_db::test]
async fn logout_ends_the_session(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    page(&mut client, "/admin", "Admin/Dashboard").await;
    let response = client
        .inertia_json(Method::POST, "/logout", &json!({}))
        .await;
    assert_redirect(&response, 302, "/");
    assert_redirect(&client.inertia_get("/admin").await, 302, "/login");
}

#[corlith_db::test]
async fn csrf_failures_render_the_error_page(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let request = corlith_http::testing::inertia(Method::PUT, "/admin/config", client.version())
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({ "name": "Hacked", "front_page_subtype": "" }).to_string(),
        ))
        .expect("request");
    let response = client.send_without_xsrf(request).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let page = assert_inertia_component(&response, "Error");
    assert_eq!(page.props["status"], json!(403));
    assert_eq!(app.context().site().await.expect("site").name, "Corlith");
}

#[corlith_db::test]
async fn blocking_a_user_ends_their_session_immediately(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let editor = user(ctx, "editor", &["administrator"]).await;
    admin(ctx).await;
    let mut client = login(&app, "editor").await;
    page(&mut client, "/admin", "Admin/Dashboard").await;

    ctx.users
        .update(
            &corlith_auth::testing::authorized(),
            editor.id,
            UserUpdate {
                status: Some(UserStatus::Blocked),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("blocks");
    assert_redirect(&client.inertia_get("/admin").await, 302, "/login");
    // The session was ended, so unblocking does not revive it.
    ctx.users
        .update(
            &corlith_auth::testing::authorized(),
            editor.id,
            UserUpdate {
                status: Some(UserStatus::Active),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("unblocks");
    assert_redirect(&client.inertia_get("/admin").await, 302, "/login");
}

#[corlith_db::test]
async fn unknown_routes_render_the_error_page(db: Db) {
    let app = app(db).await;
    let mut client = visitor(&app).await;
    let response = client.inertia_get("/no/such/page").await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    let page = assert_inertia_component(&response, "Error");
    assert_eq!(page.props["status"], json!(404));
    assert_eq!(page.props["message"], json!("page not found"));
    for path in [
        "/content/not-a-uuid",
        "/admin/content/Nope",
        "/admin/content/nope",
    ] {
        let response = client.inertia_get(path).await;
        assert!(
            response.status == StatusCode::NOT_FOUND || response.status == StatusCode::FOUND,
            "{path}: {}",
            response.status
        );
    }
}

/// A login attempt arriving from socket `peer`, optionally with an `X-Forwarded-For`.
async fn attempt_from(
    client: &mut corlith_http::testing::TestClient,
    peer: &str,
    forwarded: Option<&str>,
    identifier: &str,
    password: &str,
) -> corlith_http::testing::TestResponse {
    let mut builder = corlith_http::testing::inertia(Method::POST, "/login", client.version())
        .header("content-type", "application/json")
        .header("referer", "http://localhost:8080/login");
    if let Some(forwarded) = forwarded {
        builder = builder.header("x-forwarded-for", forwarded);
    }
    let mut request = builder
        .body(axum::body::Body::from(
            json!({ "identifier": identifier, "password": password }).to_string(),
        ))
        .expect("request");
    let peer: std::net::SocketAddr = peer.parse().expect("peer");
    request
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(peer));
    client.send(request).await
}

fn throttle_per_address(max: i64) -> ThrottleConfig {
    ThrottleConfig {
        max_failures_per_identifier: 100,
        max_failures_per_ip: max,
        window: Duration::from_secs(600),
        ..ThrottleConfig::default()
    }
}

async fn is_throttled(
    client: &mut corlith_http::testing::TestClient,
    response: &corlith_http::testing::TestResponse,
) -> bool {
    let errors = errors_after(client, response, "/login").await;
    errors["identifier"]
        .as_str()
        .is_some_and(|message| message.starts_with("Too many attempts"))
}

#[corlith_db::test]
async fn behind_a_trusted_proxy_each_client_has_its_own_budget(db: Db) {
    let app = app_with(db, |builder| {
        builder
            .throttle(throttle_per_address(3))
            .settings(|settings| settings.http.trusted_proxies = vec!["10.0.0.0/24".into()])
    })
    .await;
    user(app.context(), "alice", &[]).await;
    const PROXY: &str = "10.0.0.1:40000";

    // One client behind the proxy exhausts its budget...
    let mut attacker = visitor(&app).await;
    for index in 0..3 {
        let response = attempt_from(
            &mut attacker,
            PROXY,
            Some("198.51.100.66"),
            &format!("nobody{index}"),
            "wrong password!!",
        )
        .await;
        assert!(!is_throttled(&mut attacker, &response).await);
    }
    let response = attempt_from(
        &mut attacker,
        PROXY,
        Some("198.51.100.66"),
        "nobody9",
        "wrong!!!!!!",
    )
    .await;
    assert!(is_throttled(&mut attacker, &response).await);
    // ...and forging an earlier hop does not escape it: the proxy appended the real one.
    let response = attempt_from(
        &mut attacker,
        PROXY,
        Some("203.0.113.1, 198.51.100.66"),
        "nobody9",
        "wrong!!!!!!",
    )
    .await;
    assert!(is_throttled(&mut attacker, &response).await);

    // ...but another client behind the same proxy is unaffected.
    let mut alice = visitor(&app).await;
    let response = attempt_from(&mut alice, PROXY, Some("198.51.100.77"), "alice", PASSWORD).await;
    assert_eq!(response.location(), Some("/"), "alice signs in");
}

#[corlith_db::test]
async fn forwarded_for_is_ignored_unless_the_peer_is_a_trusted_proxy(db: Db) {
    let app = app_with(db, |builder| builder.throttle(throttle_per_address(3))).await;
    let mut attacker = visitor(&app).await;
    for index in 0..3 {
        let forged = format!("192.0.2.{index}");
        attempt_from(
            &mut attacker,
            "10.0.0.1:1",
            Some(&forged),
            "nobody",
            "wrong!!!!!!",
        )
        .await;
    }
    // Rotating the header changes nothing: the socket address is the client.
    let response = attempt_from(
        &mut attacker,
        "10.0.0.1:1",
        Some("192.0.2.99"),
        "nobody",
        "wrong!!!!!!",
    )
    .await;
    assert!(is_throttled(&mut attacker, &response).await);
}
