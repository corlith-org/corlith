//! The admin's page of agents: who opens it, that making one and its token takes a step-up or
//! the password, that a token is shown once and works as its agent's, and that every change goes
//! through the gate. Runs on every backend.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::{PASSWORD, app_with, role, sign_in, step_up, user};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::App;
use corlith_kernel::governance::agents;
use serde_json::{Value, json};

async fn api_app(db: corlith_db::Db) -> App {
    app_with(db, |builder| {
        builder.settings(|settings| settings.api.enabled = true)
    })
    .await
}

async fn page(client: &mut TestClient, path: &str) -> TestResponse {
    client.inertia_get(path).await
}

async fn send(client: &mut TestClient, method: Method, path: &str, body: &Value) -> TestResponse {
    common::send(client, method, path, body.clone(), "/admin/agents").await
}

#[corlith_db::test]
async fn the_page_of_agents_makes_limits_and_stops_them(db: corlith_db::Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    role(ctx, "keeper", &["admin.access", "agents.administer"]).await;
    role(ctx, "writer", &["admin.access"]).await;
    user(ctx, "kim", &["keeper"]).await;
    user(ctx, "wanda", &["writer"]).await;

    let mut other = sign_in(&app, "wanda").await;
    let refused = page(&mut other, "/admin/agents").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    let mut client = sign_in(&app, "kim").await;
    let shown = page(&mut client, "/admin/agents").await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    let props = &shown.json()["props"];
    assert_eq!(props["agents"], json!([]));
    assert_eq!(props["policy"]["setting"], "ai.data.outside");
    let both = json!(["site_assistant", "plugin_assistant"]);
    assert_eq!(props["policy"]["used_by"], both);
    assert_eq!(props["named_policies"], json!([]));
    assert!(
        props["policy"]["classes"]
            .as_array()
            .expect("classes")
            .contains(&json!({ "class": "personal_data", "allowed": false }))
    );
    assert!(
        props["policy"]["classes"]
            .as_array()
            .expect("classes")
            .contains(&json!({ "class": "configuration", "allowed": false }))
    );

    // A session alone makes none.
    let new = json!({ "name": "kims-helper", "changes_per_day": 7 });
    send(&mut client, Method::POST, "/admin/agents", &new).await;
    assert!(agents::list(ctx).await.expect("list").is_empty());
    step_up(&mut client).await;
    send(&mut client, Method::POST, "/admin/agents", &new).await;
    let made = agents::named(ctx, "kims-helper")
        .await
        .expect("read")
        .expect("made");
    assert_eq!(made.owner.as_deref(), Some("kim"), "one's own by default");
    assert_eq!(made.budgets.changes_per_day, 7);
    let path = format!("/admin/agents/{}", made.id);

    // Its token takes the password itself, also right after a step-up.
    let tokens = format!("{path}/tokens");
    let mut wanted = json!({ "name": "worker", "scopes": ["admin.access"] });
    let refused = send(&mut client, Method::POST, &tokens, &wanted).await;
    assert!(!refused.text().contains("crlt_"), "{}", refused.text());
    wanted["password"] = json!(PASSWORD);
    let created = send(&mut client, Method::POST, &tokens, &wanted).await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.text());
    assert_eq!(
        created.headers.get("cache-control").map(|v| v.as_bytes()),
        Some(&b"no-store"[..])
    );
    let created = created.json()["props"]["created"].clone();
    let token = created["token"].as_str().expect("the token").to_owned();
    let again = page(&mut client, &path).await;
    assert!(!again.text().contains(&token), "shown once");
    assert_eq!(again.json()["props"]["created"], Value::Null);

    let me = || {
        Request::builder()
            .uri("/api/v1/me")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .expect("request")
    };
    let mut program = TestClient::new(app.router());
    let known = program.send_without_xsrf(me()).await;
    assert_eq!(known.json()["agent"]["name"], "kims-helper");

    let pause = format!("{path}/pause");
    // Every answer under these addresses is kept by no cache, a redirect or a refusal too
    // (seventy-second review BM13): the routes say so, and so does the HTTP layer's default.
    let no_store = |answer: &TestResponse| {
        assert_eq!(answer.header("cache-control"), Some("no-store"));
    };
    no_store(&send(&mut client, Method::POST, &pause, &json!({})).await);
    let known = program.send_without_xsrf(me()).await;
    assert_eq!(known.status, StatusCode::FORBIDDEN);
    let resume = format!("{path}/resume");
    no_store(&send(&mut client, Method::POST, &resume, &json!({})).await);
    let budgets = json!({ "calls_per_minute": 0 });
    send(&mut client, Method::PUT, &path, &budgets).await;
    let known = program.send_without_xsrf(me()).await;
    assert_eq!(known.status, StatusCode::TOO_MANY_REQUESTS);
    // Another agent's address does not reach this one's token.
    let record = created["record"]["id"].as_str().expect("id");
    let elsewhere = format!("/admin/agents/{}/tokens/{record}", uuid::Uuid::nil());
    let missing = send(&mut client, Method::DELETE, &elsewhere, &json!({})).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    send(&mut client, Method::DELETE, &path, &json!({})).await;
    let known = program.send_without_xsrf(me()).await;
    assert_eq!(known.status, StatusCode::UNAUTHORIZED);
    assert_eq!(page(&mut client, &path).await.status, StatusCode::NOT_FOUND);
    for all in ["/admin/agents/pause-all", "/admin/agents/resume-all"] {
        no_store(&send(&mut client, Method::POST, all, &json!({})).await);
    }
}

/// Every named provider is shown with its own list and who asks it, and never with its key.
#[corlith_db::test]
async fn the_page_shows_each_model_provider_without_its_key(db: corlith_db::Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| {
            settings.ai.providers.insert(
                "local".to_owned(),
                serde_json::from_value(json!({
                    "provider": "openai_compatible",
                    "base_url": "http://127.0.0.1:9/v1",
                    "model": "m",
                    "api_key": "key-that-nobody-may-read",
                    "data": ["configuration"],
                }))
                .expect("a provider"),
            );
            settings.ai.site_assistant_provider = Some("local".to_owned());
        })
    })
    .await;
    let ctx = app.context();
    role(ctx, "keeper", &["admin.access", "agents.administer"]).await;
    user(ctx, "kim", &["keeper"]).await;
    let mut client = sign_in(&app, "kim").await;
    let shown = page(&mut client, "/admin/agents").await;
    assert!(!shown.text().contains("key-that-nobody-may-read"));
    let props = &shown.json()["props"];
    assert_eq!(props["policy"]["used_by"], json!(["plugin_assistant"]));
    let named = &props["named_policies"][0];
    assert_eq!(named["provider"], "local (openai_compatible at 127.0.0.1)");
    assert_eq!(named["setting"], "ai.providers.local.data");
    assert_eq!(named["configured"], true);
    assert_eq!(named["used_by"], json!(["site_assistant"]));
    let classes = named["classes"].as_array().expect("classes");
    let allowed = classes.iter().filter(|row| row["allowed"] == true);
    let allowed: Vec<_> = allowed.map(|row| row["class"].clone()).collect();
    assert_eq!(allowed, ["configuration"]);
}
