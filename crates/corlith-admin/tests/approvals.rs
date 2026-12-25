//! The admin's pages of the approval inbox and of undoing from the audit log: who opens them, what
//! they show to whom, that a decision takes the plan that was shown, and that an undo takes the
//! step-up. Runs on every backend.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::*;
use corlith_http::testing::TestClient;
use corlith_kernel::App;
use corlith_kernel::governance::agents::{self, Budgets, NewAgent, NewAgentToken};
use corlith_kernel::governance::approvals::APPROVALS_DECIDE;
use corlith_kernel::governance::{self, Actor, AuditQuery};
use serde_json::{Value, json};

const APPROVALS: &str = "/admin/approvals";

async fn post(client: &mut TestClient, path: &str, body: Value) -> StatusCode {
    send(client, Method::POST, path, body, APPROVALS)
        .await
        .status
}

/// The agent holding `token` asks to delete article `id`: the request's id.
async fn asks(app: &App, token: &str, id: uuid::Uuid) -> String {
    let body = json!({
        "tool": "content.delete",
        "input": { "type": "article", "id": id },
        "reason": "<script>alert(1)</script>",
    });
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/tools/approval.ask")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("request");
    let asked = TestClient::new(app.router())
        .send_without_xsrf(request)
        .await;
    assert_eq!(asked.status, StatusCode::OK, "{}", asked.text());
    let mut decider = login(app, "root").await;
    let list = page(&mut decider, APPROVALS, "Admin/Approvals/Index").await;
    list.props["requests"][0]["id"]
        .as_str()
        .expect("listed")
        .to_owned()
}

#[corlith_db::test]
async fn a_request_is_read_and_decided_in_the_admin(db: corlith_db::Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.api.enabled = true)
    })
    .await;
    let ctx = app.context();
    let root = admin(ctx).await;
    role(ctx, "decider", &["admin.access", APPROVALS_DECIDE]).await;
    role(ctx, "writer", &["admin.access"]).await;
    user(ctx, "dan", &["decider"]).await;
    user(ctx, "wanda", &["writer"]).await;
    let mut wanda = sign_in(&app, "wanda").await;
    for path in [
        APPROVALS,
        "/admin/approvals/00000000-0000-0000-0000-000000000000",
    ] {
        let refused = wanda.inertia_get(path).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{path}");
    }

    // Turning requests on takes an administrator and the step-up.
    let mut dan = login(&app, "dan").await;
    assert_eq!(
        post(&mut dan, "/admin/approvals/enable", json!({})).await,
        StatusCode::FORBIDDEN
    );
    let on = |list: &corlith_http::inertia::Page| list.props["enabled"] == json!(true);
    let mut client = sign_in(&app, "root").await;
    post(&mut client, "/admin/approvals/enable", json!({})).await;
    let list = page(&mut client, APPROVALS, "Admin/Approvals/Index").await;
    assert!(!on(&list), "a session alone turns nothing on");
    step_up(&mut client).await;
    post(&mut client, "/admin/approvals/enable", json!({})).await;
    let list = page(&mut client, APPROVALS, "Admin/Approvals/Index").await;
    assert!(on(&list));

    let agent = agents::create(
        ctx,
        &Actor::testing_operator(),
        NewAgent {
            name: "helper".to_owned(),
            owner: root.id,
            budgets: Budgets::default(),
        },
    )
    .await
    .expect("agent");
    let scopes = [
        "admin.access",
        "content.view_published",
        "content.view_unpublished",
        "content.article.edit_any",
        "content.article.delete_any",
    ];
    let token = agents::create_token(
        ctx,
        &Actor::testing_operator(),
        agent.id,
        NewAgentToken {
            name: "worker".to_owned(),
            scopes: scopes.iter().map(|scope| (*scope).to_owned()).collect(),
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned();
    let doomed = article(ctx, "Doomed", false, None).await;
    let id = asks(&app, &token, doomed.id).await;
    let path = format!("{APPROVALS}/{id}");

    // Who could not delete it is told that it waits, and nothing of what it says.
    let hidden = dan.inertia_get(&path).await;
    assert_eq!(hidden.status, StatusCode::OK, "{}", hidden.text());
    assert!(!hidden.text().contains("Doomed") && !hidden.text().contains("alert"));
    assert_eq!(hidden.json()["props"]["readable"], json!(false));

    let shown = client.inertia_get(&path).await;
    assert_eq!(
        shown.headers.get("cache-control").map(|v| v.as_bytes()),
        Some(&b"no-store"[..])
    );
    let props = shown.json()["props"].clone();
    assert_eq!(props["request"]["agent"], "helper");
    assert_eq!(props["reason"], "<script>alert(1)</script>", "as text");
    // The site's own words stand apart from the asker's.
    let site = props["about"].to_string();
    assert!(site.contains("Doomed") && !site.contains("alert"), "{site}");
    assert_eq!(props["about"]["target"], json!(doomed.id));
    assert_eq!(props["changed"], json!(false));
    let approve = format!("{path}/approve");
    // Without the plan that was shown nothing runs.
    post(&mut client, &approve, json!({})).await;
    assert!(ctx.entities.get_raw(doomed.id).await.is_ok());
    post(&mut client, &approve, json!({ "plan": props["plan"] })).await;
    assert!(ctx.entities.get_raw(doomed.id).await.is_err(), "deleted");
    let shown = page(&mut client, &path, "Admin/Approvals/Show").await;
    assert_eq!(shown.props["request"]["state"], "done");
    assert_eq!(shown.props["request"]["decided_by"], "root");

    let kept = article(ctx, "Kept", false, None).await;
    let id = asks(&app, &token, kept.id).await;
    let path = format!("{APPROVALS}/{id}");
    post(
        &mut client,
        &format!("{path}/refuse"),
        json!({ "note": "No" }),
    )
    .await;
    let shown = page(&mut client, &path, "Admin/Approvals/Show").await;
    assert_eq!(shown.props["request"]["state"], "refused");
    assert_eq!(shown.props["note"], "No");
    // Who may not read the request reads no note on it either.
    let hidden = page(&mut dan, &path, "Admin/Approvals/Show").await;
    assert_eq!(hidden.props["note"], json!(null));
    assert!(ctx.entities.get_raw(kept.id).await.is_ok());
}

#[corlith_db::test]
async fn a_recorded_change_is_undone_from_its_page(db: corlith_db::Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "helper", &["admin.access"]).await;
    user(ctx, "wanda", &["helper"]).await;
    governance::change_grants(
        ctx,
        &Actor::testing_operator(),
        "helper",
        &["user.administer".to_owned()],
        &[],
        true,
    )
    .await
    .expect("granted");
    let query = AuditQuery {
        action: Some("role.grants".to_owned()),
        limit: 1,
        ..AuditQuery::default()
    };
    let record = governance::audit_log(ctx, &query)
        .await
        .expect("log")
        .entries[0]
        .id;
    let path = format!("/admin/audit/{record}");
    let mut wanda = sign_in(&app, "wanda").await;
    let refused = wanda.inertia_get(&path).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    let holds = async || {
        ctx.roles
            .permissions_of("helper")
            .await
            .expect("grants")
            .contains(&"user.administer".to_owned())
    };
    let mut client = sign_in(&app, "root").await;
    let shown = page(&mut client, &path, "Admin/Audit/Show").await;
    assert_eq!(shown.props["undo"]["ready"], json!(true));
    assert_eq!(shown.props["undo"]["then"], json!(["admin.access"]));
    let undo = format!("{path}/undo");
    send(&mut client, Method::POST, &undo, json!({}), &path).await;
    assert!(holds().await, "a session alone undoes nothing");
    step_up(&mut client).await;
    send(&mut client, Method::POST, &undo, json!({}), &path).await;
    assert!(!holds().await, "undone");
    let shown = page(&mut client, &path, "Admin/Audit/Show").await;
    assert_eq!(shown.props["undo"]["ready"], json!(false), "once");
    assert_eq!(shown.props["undo"]["possible"], json!(true));
}

/// One's own mail about requests: on until the account says otherwise, its own alone, and only of
/// whoever decides.
#[corlith_db::test]
async fn an_account_says_whether_it_is_mailed_about_requests(db: corlith_db::Db) {
    let app = app_with(db, |builder| builder).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "decider", &["admin.access", APPROVALS_DECIDE]).await;
    role(ctx, "writer", &["admin.access"]).await;
    let dan = user(ctx, "dan", &["decider"]).await;
    user(ctx, "wanda", &["writer"]).await;
    let notices = "/admin/approvals/notices";

    let mut wanda = sign_in(&app, "wanda").await;
    let refused = send(
        &mut wanda,
        Method::PUT,
        notices,
        json!({ "wanted": false }),
        APPROVALS,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    let mut client = login(&app, "dan").await;
    let list = page(&mut client, APPROVALS, "Admin/Approvals/Index").await;
    assert_eq!(list.props["mail_me"], json!(true));
    send(
        &mut client,
        Method::PUT,
        notices,
        json!({ "wanted": false }),
        APPROVALS,
    )
    .await;
    let list = page(&mut client, APPROVALS, "Admin/Approvals/Index").await;
    assert_eq!(list.props["mail_me"], json!(false));
    let wanted = corlith_kernel::governance::approval_notices::wanted(ctx, dan.id).await;
    assert!(!wanted.expect("read"));
}
