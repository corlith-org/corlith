//! A one-time sign-in link (`corlith user sign-in-link`), from the gate that makes it to the
//! session it opens, through the real pages: opening the page uses nothing up, the button does,
//! once; the link is refused for an account with two-step sign-in unless it was made for
//! recovery; every link that cannot be used gives one answer; and it stands for no step-up.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{UserStatus, UserUpdate};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, Query};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::AppContext;
use corlith_kernel::governance::accounts::issue_sign_in_link;
use corlith_kernel::governance::{self, Actor, AuditQuery};
use serde_json::{Value, json};
use uuid::Uuid;

const PAGE: &str = "/sign-in-link";

async fn link(ctx: &AppContext, user: Uuid, recovery: bool) -> corlith_core::Result<String> {
    issue_sign_in_link(ctx, &Actor::testing_operator(), user, recovery)
        .await
        .map(|link| link.token.expose().to_owned())
}

async fn use_up(client: &mut TestClient, token: &str) -> TestResponse {
    client
        .inertia_json(Method::POST, PAGE, &json!({ "token": token }))
        .await
}

async fn who(client: &mut TestClient) -> Value {
    client.inertia_get("/login").await.page().props["auth"]["user"].clone()
}

async fn records(ctx: &AppContext, action: &str) -> Vec<Value> {
    governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
    .into_iter()
    .map(|entry| entry.summary)
    .collect()
}

/// `token` is refused with the one answer, and nobody is signed in.
async fn refused(app: &corlith_kernel::App, token: &str, why: &str) {
    let mut client = visitor(app).await;
    let response = use_up(&mut client, token).await;
    assert_eq!(response.status, StatusCode::FOUND, "{why}");
    let errors = client
        .inertia_get(response.location().expect("the page again"))
        .await
        .page()
        .props["errors"]
        .clone();
    assert_eq!(
        errors["token"],
        json!("is invalid or has expired"),
        "{why}: {errors}"
    );
    assert_eq!(who(&mut client).await, Value::Null, "{why}");
}

#[corlith_db::test]
async fn a_link_signs_in_once(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let token = link(ctx, root.id, false).await.expect("made");

    let mut client = visitor(&app).await;
    let response = client.inertia_get(&format!("{PAGE}?token={token}")).await;
    assert_eq!(response.status, StatusCode::OK);
    for (header, value) in [
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
    ] {
        let sent = response.headers[header].to_str().expect("text");
        assert!(sent.contains(value), "{header}: {sent}");
    }
    let page = response.page();
    assert_eq!(page.component, "Auth/SignInLink");
    assert_eq!(page.props["token"], json!(token));
    assert_eq!(
        who(&mut client).await,
        Value::Null,
        "opening it does nothing"
    );

    let response = use_up(&mut client, &token).await;
    assert_redirect(&response, 302, "/admin");
    assert_eq!(who(&mut client).await["username"], json!(root.username));
    assert_eq!(
        records(ctx, "user.sign_in_link.used").await,
        [json!({ "recovery": false })]
    );
    refused(&app, &token, "used").await;

    // It was no password: a change that asks for the step-up asks still.
    let response = client
        .inertia_json(
            Method::POST,
            "/admin/people/roles",
            &json!({ "name": "made", "label": "Made", "permissions": [] }),
        )
        .await;
    assert!(ctx.roles.get("made").await.is_err(), "{}", response.text());
}

/// Sixty-ninth review BJ9: opened in a browser where somebody else is signed in, the link ends
/// that session, and what a tab of theirs asked for before the answer came does not take the new
/// one away.
#[corlith_db::test]
async fn a_link_used_where_somebody_is_signed_in_replaces_their_session(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    user(ctx, "bob", &[]).await;
    let mut client = login(&app, "bob").await;
    let mut under_way = client.clone();
    let token = link(ctx, root.id, false).await.expect("made");
    let response = use_up(&mut client, &token).await;
    assert_redirect(&response, 302, "/admin");
    let late = under_way.get("/").await;
    assert_eq!(late.header_all("set-cookie"), Vec::<&str>::new());
    assert_eq!(who(&mut under_way).await, Value::Null, "bob is signed out");
    assert_eq!(who(&mut client).await["username"], json!(root.username));
}

#[corlith_db::test]
async fn a_link_that_cannot_be_used_says_so_alike(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    admin(ctx).await;
    let ada = user(ctx, "ada", &[]).await;

    refused(&app, "", "none").await;
    refused(&app, "not a token", "malformed").await;
    let first = link(ctx, ada.id, false).await.expect("made");
    let second = link(ctx, ada.id, false).await.expect("made");
    refused(&app, &first, "replaced by a newer one").await;
    let (id, _) = second.split_once('.').expect("two parts");
    refused(&app, &format!("{id}.{}", "0".repeat(64)), "wrong secret").await;

    // The test's own handle: the site's may not write a token.
    db.execute(
        &Query::update()
            .table("user_tokens")
            .value(
                "expires_at",
                chrono::Utc::now() - chrono::Duration::seconds(1),
            )
            .and_where(corlith_db::sea_query::ExprTrait::eq(
                Expr::col("user_id"),
                ada.id,
            ))
            .to_owned(),
    )
    .await
    .expect("run out");
    refused(&app, &second, "run out").await;

    let blocked = link(ctx, ada.id, false).await.expect("made");
    ctx.users
        .update(
            &corlith_auth::testing::authorized(),
            ada.id,
            UserUpdate {
                status: Some(UserStatus::Blocked),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("blocked");
    refused(&app, &blocked, "blocked").await;
    let ran = link(ctx, ada.id, false).await;
    assert!(ran.is_err(), "none is made for a blocked account: {ran:?}");
    assert!(records(ctx, "user.sign_in_link.used").await.is_empty());
}

/// Sixty-eighth review BI5 and BI11: an address changed by an administrator is not confirmed and
/// nothing can confirm it, which is no reason to refuse a link the operator hands over; and the
/// sign-in it is used for is the account's last one.
#[corlith_db::test]
async fn bi5_an_account_whose_address_was_changed_gets_a_link(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let ada = user(ctx, "ada", &[]).await;
    ctx.users
        .update(
            &corlith_auth::testing::authorized(),
            ada.id,
            UserUpdate {
                email: Some("ada.new@example.com".to_owned()),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("changed");
    let confirmed = ctx.users.email_verified_at(ada.id).await.expect("read");
    assert_eq!(confirmed, None);
    let token = link(ctx, ada.id, false).await.expect("made");
    let signed_in = async || ctx.users.get(ada.id).await.expect("ada").last_login_at;
    assert_eq!(signed_in().await, None, "making it is no sign-in");
    let mut client = visitor(&app).await;
    use_up(&mut client, &token).await;
    assert_eq!(who(&mut client).await["username"], json!("ada"));
    assert!(signed_in().await.is_some(), "BI11");
}

/// Sixty-eighth review BI6: a recovery link is one session. It takes no authenticator away, and
/// the next sign-in with the password asks for the second step again.
#[corlith_db::test]
async fn bi6_a_recovery_link_leaves_the_second_step_as_it_is(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    enrol(ctx, root.id).await;
    let token = link(ctx, root.id, true).await.expect("for recovery");
    let mut client = visitor(&app).await;
    use_up(&mut client, &token).await;
    assert_eq!(who(&mut client).await["username"], json!("root"));
    let status = ctx.users.two_step_status(root.id).await.expect("status");
    assert!(status.enrolled());
    let mut next = sign_in(&app, "root").await;
    assert_eq!(who(&mut next).await, Value::Null, "the second step waits");
}

/// Exploit: a link stands for every step of the sign-in, so for an account with an authenticator
/// it would pass the second step over. It is refused, when it is made and when it is used (an
/// authenticator set up in between), unless the operator says it is for recovery, which both
/// records say.
#[corlith_db::test]
async fn two_step_sign_in_is_passed_over_for_recovery_only(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let ada = user(ctx, "ada", &[]).await;
    let early = link(ctx, ada.id, false).await.expect("made before");
    enrol(ctx, ada.id).await;
    refused(&app, &early, "an authenticator since").await;

    let ran = link(ctx, ada.id, false).await;
    assert!(matches!(ran, Err(Error::Conflict(_))), "{ran:?}");
    // A role that has come to require it since, looked at again when the link is used.
    role(ctx, "editor", &["admin.access"]).await;
    let bob = user(ctx, "bob", &["editor"]).await;
    let early = link(ctx, bob.id, false).await.expect("made before");
    ctx.roles
        .set_two_step_required(&corlith_auth::testing::authorized(), "editor", true)
        .await
        .expect("role marked");
    refused(&app, &early, "a role requires it since").await;
    let ran = link(ctx, bob.id, false).await;
    assert!(matches!(ran, Err(Error::Conflict(_))), "{ran:?}");
    let token = link(ctx, ada.id, true).await.expect("for recovery");
    let mut client = visitor(&app).await;
    let response = use_up(&mut client, &token).await;
    assert_redirect(&response, 302, "/");
    assert_eq!(who(&mut client).await["username"], json!("ada"));
    assert_eq!(
        records(ctx, "user.sign_in_link.used").await,
        [json!({ "recovery": true })]
    );
    assert!(
        records(ctx, "user.sign_in_link")
            .await
            .iter()
            .any(|summary| summary["recovery"] == true)
    );
}

/// Give `user` an authenticator directly, as the gate would.
async fn enrol(ctx: &AppContext, user: Uuid) {
    let key = governance::two_step::two_step_key(ctx).await.expect("key");
    let witness = corlith_auth::testing::authorized();
    for _ in 0..3 {
        let setup = ctx
            .users
            .start_two_step(&witness, user, &key)
            .await
            .expect("setup started");
        let step = corlith_auth::time_step(chrono::Utc::now()) - 1;
        let code = format!("{:06}", setup.secret.code_at(step));
        if ctx
            .users
            .confirm_two_step(&witness, user, &setup.binding, &code, &key)
            .await
            .is_ok()
        {
            return;
        }
    }
    panic!("could not enrol");
}
