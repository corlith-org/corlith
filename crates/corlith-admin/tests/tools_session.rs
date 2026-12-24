//! The tool fronts called with the session cookie (thirty-seventh review, tests the review
//! listed as missing): the web API's tool route and the agent interface take a signed-in
//! session like the rest of the web API — a write needs the site's CSRF token —, a session
//! never passes the step-up there (the web API never takes one), and a session's call through
//! the agent interface is recorded with the `agent` source and the session's digest.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::App;
use corlith_kernel::governance::{self, AuditQuery, STEP_UP_FIELD};
use serde_json::{Value, json};

use common::{admin, app_with, login};

async fn api_app(db: corlith_db::Db) -> App {
    app_with(db, |builder| {
        builder.settings(|settings| {
            settings.api.enabled = true;
            settings.cache.sync_interval_ms = 0;
        })
    })
    .await
}

fn post(path: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("request")
}

fn code(response: &TestResponse) -> String {
    response.json()["error"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

async fn rpc(client: &mut TestClient, method: &str, params: Value) -> TestResponse {
    client
        .send(post(
            "/api/v1/agent",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
        ))
        .await
}

async fn completed(app: &App, action: &str) -> Vec<governance::AuditEntry> {
    governance::audit_log(
        app.context(),
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 100,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
    .into_iter()
    .filter(|entry| entry.summary["phase"] == "completed")
    .collect()
}

/// Exploit (sixty-eighth review BI1): `user.show` told everyone who may see the list of accounts
/// which of them have no second step, which the pages of accounts show only to who administers
/// them. The tool is held here to what the pages show the same person.
#[corlith_db::test]
async fn bi1_the_tool_shows_of_an_account_what_the_pages_show(db: corlith_db::Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    for (name, more) in [("viewer", None), ("manager", Some("user.administer"))] {
        let mut grants = vec!["admin.access", "user.view"];
        grants.extend(more);
        common::role(ctx, name, &grants).await;
        common::user(ctx, name, &[name]).await;
    }
    ctx.roles
        .set_two_step_required(&corlith_auth::testing::authorized(), "administrator", true)
        .await
        .expect("role marked");
    for (name, administers) in [("viewer", false), ("manager", true)] {
        let mut client = login(&app, name).await;
        let list = client.inertia_get("/admin/people").await.page();
        let row = list.props["users"]["items"]
            .as_array()
            .expect("accounts")
            .iter()
            .find(|row| row["username"] == "root")
            .expect("root")
            .clone();
        let form = client
            .inertia_get(&format!("/admin/people/{}/edit", root.id))
            .await;
        assert_eq!(form.status == StatusCode::OK, administers, "{name}");
        let page = if administers {
            form.page().props["user"].clone()
        } else {
            row
        };
        let shown = client
            .send(post(
                "/api/v1/tools/user.show",
                &json!({ "username": "root" }),
            ))
            .await;
        assert_eq!(shown.status, StatusCode::OK, "{name}: {}", shown.text());
        let shown = shown.json();
        assert_eq!(shown["roles"], page["roles"], "{name}");
        assert_eq!(shown["two_step"], page["two_step_enrolled"], "{name}");
        for fact in ["two_step", "two_step_required", "email_confirmed"] {
            assert_eq!(shown[fact].is_boolean(), administers, "{name}: {fact}");
        }
        assert_eq!(
            shown["email_confirmed_at"].is_string(),
            administers,
            "{name}"
        );
        if administers {
            assert_eq!(shown["two_step_required"], true);
        }
    }
}

/// A session's writes to the tool routes need the site's CSRF token, on both fronts; nothing
/// runs without it.
#[corlith_db::test]
async fn a_sessions_tool_calls_need_the_csrf_token(db: corlith_db::Db) {
    let app = api_app(db).await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    for (path, body) in [
        ("/api/v1/tools/cache.clear", json!({})),
        (
            "/api/v1/agent",
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "cache.clear" } }),
        ),
    ] {
        let forged = client.send_without_xsrf(post(path, &body)).await;
        assert_eq!(
            forged.status,
            StatusCode::FORBIDDEN,
            "{path}: {}",
            forged.text()
        );
        assert_eq!(code(&forged), "csrf_failed", "{path}");
        let cross = client
            .send({
                let mut request = post(path, &body);
                request.headers_mut().insert(
                    "origin",
                    "https://evil.example".parse().expect("header value"),
                );
                request
            })
            .await;
        assert_eq!(code(&cross), "csrf_failed", "{path}");
    }
    assert!(
        completed(&app, "cache.clear").await.is_empty(),
        "nothing ran"
    );
    // With the token, the web API's tool runs.
    let ran = client
        .send(post("/api/v1/tools/cache.clear", &json!({})))
        .await;
    assert_eq!(ran.status, StatusCode::OK, "{}", ran.text());
    assert_eq!(ran.json()["cleared"], true);
}

/// A session — even one that has just confirmed it is its account — never passes the step-up on
/// the web API (its origin is never stepped up there), so it changes no authority; the agent
/// interface does not even offer such a tool. An administrator's session is refused exactly as
/// a token is.
#[corlith_db::test]
async fn a_session_never_changes_authority_through_the_tool_fronts(db: corlith_db::Db) {
    let app = api_app(db).await;
    admin(app.context()).await;
    common::user(app.context(), "someone", &[]).await;
    let mut client = login(&app, "root").await;
    let before = governance::audit_log(
        app.context(),
        &AuditQuery {
            limit: 1,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .total;
    let blocked = client
        .send(post(
            "/api/v1/tools/user.block",
            &json!({ "username": "someone" }),
        ))
        .await;
    assert_eq!(
        blocked.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        blocked.text()
    );
    assert!(
        blocked.json()["error"]["fields"]
            .get(STEP_UP_FIELD)
            .is_some(),
        "{}",
        blocked.text()
    );
    let listed = client
        .send(
            Request::builder()
                .uri("/api/v1/tools")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .json();
    for tool in listed["tools"].as_array().expect("tools") {
        assert_eq!(
            tool["callable"],
            tool["authority"] == false,
            "{}: callable by an administrator's session exactly when it changes no authority",
            tool["name"]
        );
    }
    let agent = rpc(
        &mut client,
        "tools/call",
        json!({ "name": "user.block", "arguments": { "username": "someone" } }),
    )
    .await;
    let refused = corlith_tools::agent::data_of(&agent.json()["result"]).expect("data");
    assert_eq!(refused["error"]["code"], "not_found", "{refused}");
    let someone = app
        .context()
        .users
        .find_by_username("someone")
        .await
        .expect("read")
        .expect("someone");
    assert!(someone.is_active(), "nobody was blocked");
    let after = governance::audit_log(
        app.context(),
        &AuditQuery {
            limit: 1,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .total;
    assert_eq!(after, before, "nothing was recorded");
}

/// A session's call through the agent interface is recorded as the agent front's, with the
/// session's digest and no token.
#[corlith_db::test]
async fn a_sessions_agent_call_is_recorded_as_the_agent_front(db: corlith_db::Db) {
    let app = api_app(db).await;
    let root = admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let answer = rpc(&mut client, "tools/call", json!({ "name": "cache.clear" })).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    assert_eq!(
        answer.json()["result"]["isError"],
        false,
        "{}",
        answer.text()
    );
    let records = completed(&app, "cache.clear").await;
    assert_eq!(records.len(), 1, "{records:?}");
    let record = &records[0];
    assert_eq!(record.source, "agent");
    assert_eq!(record.actor_id, Some(root.id.to_string()));
    assert!(record.session.is_some(), "the session's digest");
    assert_eq!(record.token, None);
}
