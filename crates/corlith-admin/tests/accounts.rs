//! Account self-service end to end: public sign-up with email verification and password
//! reset, through the real routes, the mail crate's request path and job queue, and the
//! in-memory mail transport (the messages are read, and their links followed).
//!
//! What must hold: the pages exist only when enabled, a request is answered (and written)
//! identically whether or not the address has an account, tokens travel in the body and
//! never in a cached page or a `Referer`, token errors are one message, nothing logs the
//! person in, a reset ends every session, and the client the mail crate sees comes from
//! the proxy-aware address.

mod common;

use std::collections::BTreeMap;
use std::net::SocketAddr;

use axum::extract::ConnectInfo;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::settings::{MailSection, Registration};
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, Func, Query};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::{App, AppContext};
use corlith_mail::testing::MemoryTransport;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BASE: &str = "http://localhost:8080";
const NEW_PASSWORD: &str = "a brand new passphrase 42";

/// The tables a request-phase answer may write to.
const TABLES: [&str; 13] = [
    "users",
    "roles",
    "user_roles",
    "role_permissions",
    "login_attempts",
    "user_tokens",
    "jobs",
    "job_producers",
    "job_schedules",
    "job_effects",
    "mail_deliveries",
    "mail_suppressions",
    "mail_rate_counters",
];

type Snapshot = BTreeMap<&'static str, i64>;

async fn snapshot(ctx: &AppContext) -> Snapshot {
    let mut counts = BTreeMap::new();
    for table in TABLES {
        let (count,): (i64,) = ctx
            .db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col(Asterisk)))
                    .from(table)
                    .to_owned(),
            )
            .await
            .expect("count");
        counts.insert(table, count);
    }
    counts
}

fn delta(before: &Snapshot, after: &Snapshot) -> Snapshot {
    after
        .iter()
        .map(|(table, count)| (*table, count - before[table]))
        .collect()
}

fn mail_settings(extra: Value) -> MailSection {
    serde_json::from_value(extra).expect("mail section")
}

/// An app with the memory transport (so mail is configured) and registration open or closed.
async fn app_with_mail(db: Db, registration: Registration, mail: Value) -> (App, MemoryTransport) {
    let transport = MemoryTransport::new();
    let sent = transport.clone();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(std::sync::Arc::new(transport))
            .settings(|settings| {
                settings.accounts.registration = registration;
                settings.mail = mail_settings(mail);
            })
    })
    .await;
    (app, sent)
}

/// Run every due job (the request jobs, then the messages they send).
async fn deliver(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
}

/// The `token=` of the first link to `page` in `email`'s text.
fn token_in(email: &corlith_mail::Email, page: &str) -> String {
    let text = email.text.as_deref().expect("text body");
    let link = format!("{BASE}{page}?token=");
    let start = text
        .find(&link)
        .unwrap_or_else(|| panic!("no {page} link in {text}"));
    text[start + link.len()..]
        .split(|c: char| c.is_whitespace() || c == '&')
        .next()
        .expect("token")
        .to_owned()
}

async fn post(client: &mut TestClient, path: &str, body: Value) -> TestResponse {
    client.inertia_json(Method::POST, path, &body).await
}

/// The answer to a request, as everything a visitor can see: status, where to, the flash
/// text of the next page.
async fn answer(
    client: &mut TestClient,
    response: &TestResponse,
) -> (u16, Option<String>, Vec<String>) {
    let location = response.location().map(str::to_owned);
    let flash = flash_after(client, response).await;
    (response.status.as_u16(), location, flash)
}

// ---------------------------------------------------------------------------------------
// The pages exist only when enabled.

#[corlith_db::test]
async fn closed_registration_has_no_pages_and_no_link(db: Db) {
    let (app, _sent) = app_with_mail(db, Registration::Closed, json!({})).await;
    let mut client = visitor(&app).await;
    let unknown = client.inertia_get("/no-such-page").await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let unknown_page = unknown.page();

    for path in ["/register", "/verify", "/verify?token=abc"] {
        let response = client.inertia_get(path).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
        let page = response.page();
        assert_eq!(page.component, unknown_page.component, "{path}");
        assert_eq!(page.props["status"], unknown_page.props["status"], "{path}");
        assert_eq!(
            page.props["message"], unknown_page.props["message"],
            "{path}"
        );
    }
    for path in ["/register", "/verify"] {
        let response = post(&mut client, path, json!({ "email": "x@example.com" })).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "POST {path}");
    }
    let unknown_post = post(&mut client, "/no-such-page", json!({})).await;
    assert_eq!(unknown_post.status, StatusCode::NOT_FOUND);

    // The login page offers no sign-up, but password reset is on: mail is configured.
    let login = page(&mut client, "/login", "Auth/Login").await;
    assert_eq!(
        login.props["accounts"],
        json!({ "registration": false, "password_reset": true })
    );
}

#[corlith_db::test]
async fn without_a_mail_transport_no_account_page_exists(db: Db) {
    // The default (development) transport only logs: nothing is sent, so nothing is offered.
    let app = app(db).await;
    let mut client = visitor(&app).await;
    for path in [
        "/register",
        "/verify",
        "/forgot-password",
        "/reset-password",
    ] {
        assert_eq!(
            client.inertia_get(path).await.status,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    let login = page(&mut client, "/login", "Auth/Login").await;
    assert_eq!(
        login.props["accounts"],
        json!({ "registration": false, "password_reset": false })
    );
}

#[corlith_db::test]
async fn password_reset_can_be_turned_off(db: Db) {
    let transport = MemoryTransport::new();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(std::sync::Arc::new(transport))
            .settings(|settings| settings.accounts.password_reset = false)
    })
    .await;
    let mut client = visitor(&app).await;
    assert_eq!(
        client.inertia_get("/forgot-password").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client.inertia_get("/reset-password?token=x").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post(
            &mut client,
            "/forgot-password",
            json!({ "email": "a@example.com" })
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
}

#[corlith_db::test]
async fn open_registration_without_a_way_to_send_mail_does_not_start(db: Db) {
    let error = corlith_kernel::AppBuilder::testing(db)
        .module(corlith_admin::AdminModule)
        .settings(|settings| settings.accounts.registration = Registration::Open)
        .build()
        .await
        .expect_err("refused");
    assert!(
        error.to_string().contains("accounts.registration"),
        "{error}"
    );
}

// ---------------------------------------------------------------------------------------
// Sign-up with email verification.

#[corlith_db::test]
async fn sign_up_verify_and_log_in(db: Db) {
    let (app, sent) = app_with_mail(db, Registration::Open, json!({})).await;
    let ctx = app.context();
    let mut client = visitor(&app).await;

    let login = page(&mut client, "/login", "Auth/Login").await;
    assert_eq!(login.props["accounts"]["registration"], json!(true));
    let form = page(&mut client, "/register", "Auth/Register").await;
    assert_props(&form, &["to"]);

    // The request (an address only: the username is chosen on the link's page): one message,
    // whatever happens next; nothing is sent on the request path.
    let response = post(
        &mut client,
        "/register",
        json!({ "email": "carol@example.com" }),
    )
    .await;
    assert_redirect(&response, 302, "/login");
    assert_eq!(
        flash_after(&mut client, &response).await,
        [corlith_admin::account::registration_requested().to_string()]
    );
    assert!(sent.sent().is_empty(), "the request path sends nothing");
    deliver(ctx).await;
    let mails = sent.sent();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].to[0].address(), "carol@example.com");
    let token = token_in(&mails[0], "/verify");

    // The account exists but cannot log in yet.
    let pending = ctx
        .users
        .find_by_email("carol@example.com")
        .await
        .expect("reads")
        .expect("exists");
    assert_eq!(pending.status, corlith_auth::UserStatus::Pending);
    assert!(
        !ctx.users
            .updates_opt_in(pending.id)
            .await
            .expect("reads the choice"),
        "nobody has asked for update emails yet"
    );
    let attempt = post(
        &mut client,
        "/login",
        json!({ "identifier": "carol@example.com", "password": NEW_PASSWORD }),
    )
    .await;
    assert_eq!(
        errors_after(&mut client, &attempt, "/").await["identifier"],
        json!(corlith_admin::login_failed())
    );

    // The link's page: the token fills the form; the page is never cached and sends no Referer.
    let verify = client.inertia_get(&format!("/verify?token={token}")).await;
    assert_eq!(verify.status, StatusCode::OK);
    assert_eq!(verify.page().component, "Auth/Verify");
    assert_eq!(verify.page().props["token"], json!(token));
    assert_eq!(verify.header("cache-control"), Some("no-store"));
    assert_eq!(verify.header("referrer-policy"), Some("no-referrer"));
    let html = client.get(&format!("/verify?token={token}")).await;
    assert_eq!(html.header("cache-control"), Some("no-store"));
    assert_eq!(html.header("referrer-policy"), Some("no-referrer"));
    // Anything that is not token-shaped is never echoed.
    let odd = client.inertia_get("/verify?token=%3Cscript%3E").await;
    assert_eq!(odd.page().props["token"], json!(""));
    // The form without a link, and other pages, keep the ordinary policy.
    let register = client.get("/register").await;
    assert_eq!(
        register.header("referrer-policy"),
        Some("strict-origin-when-cross-origin")
    );

    // A password that does not match, and one the policy refuses, change nothing: the same
    // page again, with the token, and the link still works.
    let body = |password: &str, again: &str| json!({ "token": token, "username": "carol", "password": password, "password_confirmation": again });
    let mismatch = post(&mut client, "/verify", body(NEW_PASSWORD, "something else")).await;
    assert_redirect(&mismatch, 302, &format!("/verify?token={token}"));
    assert_eq!(mismatch.header("referrer-policy"), Some("no-referrer"));
    let errors = client
        .inertia_get(mismatch.location().expect("location"))
        .await
        .page()
        .props["errors"]
        .clone();
    assert_eq!(
        errors["password_confirmation"],
        json!(corlith_admin::account::mismatch())
    );
    let weak = post(&mut client, "/verify", body("short", "short")).await;
    let errors = client
        .inertia_get(weak.location().expect("location"))
        .await
        .page()
        .props["errors"]
        .clone();
    assert!(errors["password"].is_string(), "{errors}");
    assert!(
        errors.get("token").is_none(),
        "a weak password is not a token problem"
    );

    // A taken username is the holder's to see, and changes nothing either.
    user(ctx, "taken", &[]).await;
    let taken = post(
        &mut client,
        "/verify",
        json!({ "token": token, "username": "taken", "password": NEW_PASSWORD, "password_confirmation": NEW_PASSWORD }),
    )
    .await;
    let errors = client
        .inertia_get(taken.location().expect("location"))
        .await
        .page()
        .props["errors"]
        .clone();
    assert_eq!(errors["username"], json!("is already taken"), "{errors}");

    // Success: sent to the login page, not logged in.
    let done = post(&mut client, "/verify", body(NEW_PASSWORD, NEW_PASSWORD)).await;
    assert_redirect(&done, 302, "/login");
    assert_eq!(
        flash_after(&mut client, &done).await,
        [corlith_admin::account::verified().to_string()]
    );
    let me = client.inertia_get("/login").await.page();
    assert_eq!(
        me.props["auth"]["user"],
        Value::Null,
        "verifying does not log in"
    );
    let user = ctx.users.get(pending.id).await.expect("exists");
    assert!(user.is_active());
    assert_eq!(
        user.username, "carol",
        "the username chosen on the link's page"
    );
    let logged_in = post(
        &mut client,
        "/login",
        json!({ "identifier": "carol", "password": NEW_PASSWORD }),
    )
    .await;
    assert_eq!(logged_in.status, StatusCode::FOUND);
    // Audited as the token holder, without the token.
    let audit = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some("user.verify_email".to_owned()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(audit.entries.len(), 1);
    assert!(!format!("{:?}", audit.entries).contains(&token));

    // The link is single use: the same generic error as for a token that never existed.
    let again = post(&mut client, "/verify", body(NEW_PASSWORD, NEW_PASSWORD)).await;
    let used = client
        .inertia_get(again.location().expect("location"))
        .await
        .page()
        .props["errors"]
        .clone();
    let nonsense = post(
        &mut client,
        "/verify",
        json!({ "token": "0190b1c2-3d4e-7f50-8a6b-7c8d9e0f1a2b.00", "password": NEW_PASSWORD, "password_confirmation": NEW_PASSWORD }),
    )
    .await;
    let unknown = client
        .inertia_get(nonsense.location().expect("location"))
        .await
        .page()
        .props["errors"]
        .clone();
    let garbage = post(
        &mut client,
        "/verify",
        json!({ "token": "garbage", "password": NEW_PASSWORD, "password_confirmation": NEW_PASSWORD }),
    )
    .await;
    let malformed = client
        .inertia_get(garbage.location().expect("location"))
        .await
        .page()
        .props["errors"]
        .clone();
    assert_eq!(used, unknown);
    assert_eq!(used, malformed);
    assert_eq!(used["token"], json!("is invalid or has expired"));
    assert!(
        garbage.location() == Some("/verify"),
        "a malformed token is not put into a URL"
    );
}

/// Update emails are asked for on the page the link leads to, whatever anybody sends with the
/// address before (eighty-third review BX3).
#[corlith_db::test]
async fn the_links_holder_asks_for_update_emails_and_nobody_before(db: Db) {
    let (app, sent) = app_with_mail(db, Registration::Open, json!({})).await;
    let ctx = app.context();
    let mut client = visitor(&app).await;
    for (name, said, wanted) in [
        ("optin", Some(true), true),
        ("optout", Some(false), false),
        ("silent", None, false),
    ] {
        let email = format!("{name}@example.com");
        // What the form sent when it had the box, ticked: ignored.
        let form = json!({ "email": email, "updates_opt_in": true });
        let response = post(&mut client, "/register", form).await;
        assert_redirect(&response, 302, "/login");
        deliver(ctx).await;
        let account = ctx.users.find_by_email(&email).await;
        let account = account.expect("reads").expect("exists").id;
        let stored = ctx.users.updates_choice(account).await.expect("reads");
        assert_eq!(stored, (false, None), "{name}: before the link is used");

        let mail = sent.last_to(&email).expect("a confirmation");
        let mut chosen = json!({
            "token": token_in(&mail, "/verify"), "username": name,
            "password": NEW_PASSWORD, "password_confirmation": NEW_PASSWORD,
        });
        if let Some(said) = said {
            chosen["updates_opt_in"] = json!(said);
        }
        let response = post(&mut client, "/verify", chosen).await;
        assert_redirect(&response, 302, "/login");
        let (stored, since) = ctx.users.updates_choice(account).await.expect("reads");
        assert_eq!((stored, since.is_some()), (wanted, wanted), "{name}");
    }
}

#[corlith_db::test]
async fn sign_up_goes_on_to_no_other_site(db: Db) {
    let (app, sent) = app_with_mail(db, Registration::Open, json!({})).await;
    let ctx = app.context();
    let mut client = visitor(&app).await;
    let elsewhere = [
        "///evil.example/",
        "https://evil.example/",
        "//evil.example/",
        "/\\evil.example/",
        "/\t/evil.example/",
        "javascript:alert(1)",
    ];
    for (count, to) in elsewhere.into_iter().enumerate() {
        let asked = post(
            &mut client,
            "/register",
            json!({ "email": format!("dana{count}@example.com"), "to": to }),
        )
        .await;
        assert_redirect(&asked, 302, "/login");
        deliver(ctx).await;
        let mails = sent.sent();
        assert_eq!(mails.len(), count + 1, "{to}");
        let text = mails[count].text.as_deref().expect("text body");
        assert!(!text.contains("evil") && !text.contains("to="), "{text}");
    }
    // Nor does the browser that asked go there: its session has none of them.
    user(ctx, "erin", &[]).await;
    let body = json!({ "identifier": "erin", "password": PASSWORD });
    let logged_in = post(&mut client, "/login", body).await;
    assert_redirect(&logged_in, 302, "/");
    let register = client
        .inertia_get("/register?to=https%3A%2F%2Fevil.example%2F")
        .await;
    assert_eq!(register.page().props["to"], json!(null));
}

#[corlith_db::test]
async fn sign_up_keeps_the_page_to_go_on_to(db: Db) {
    let (app, sent) = app_with_mail(db, Registration::Open, json!({})).await;
    let ctx = app.context();
    let mut client = visitor(&app).await;
    let onward = "/oauth/authorize?client_id=corlith-hosting";
    let encoded = "%2Foauth%2Fauthorize%3Fclient_id%3Dcorlith-hosting";

    let register = client.inertia_get(&format!("/register?to={encoded}")).await;
    assert_eq!(register.page().props["to"], json!(onward));

    let asked = post(
        &mut client,
        "/register",
        json!({ "email": "dana@example.com", "to": onward }),
    )
    .await;
    assert_redirect(&asked, 302, &format!("/login?to={encoded}"));
    deliver(ctx).await;
    let mails = sent.sent();
    assert_eq!(mails.len(), 1);
    let text = mails[0].text.as_deref().expect("text body");
    // The page is this browser's, not the message's (eighty-fourth review BY4).
    assert!(
        text.contains("/verify?token=") && !text.contains("to="),
        "{text}"
    );
    let token = token_in(&mails[0], "/verify");

    let done = post(
        &mut client,
        "/verify",
        json!({
            "token": token,
            "username": "dana",
            "password": NEW_PASSWORD,
            "password_confirmation": NEW_PASSWORD,
        }),
    )
    .await;
    assert_redirect(&done, 302, "/login");

    let logged_in = post(
        &mut client,
        "/login",
        json!({ "identifier": "dana", "password": NEW_PASSWORD }),
    )
    .await;
    assert_eq!(logged_in.status.as_u16(), 409, "{}", logged_in.text());
    assert_eq!(logged_in.header("x-inertia-location"), Some(onward));
}

#[corlith_db::test]
async fn every_post_is_csrf_protected(db: Db) {
    let (app, sent) = app_with_mail(db, Registration::Open, json!({})).await;
    let ctx = app.context();
    user(ctx, "alice", &[]).await;
    let mut client = visitor(&app).await;
    for (path, body) in [
        ("/register", json!({ "email": "x1@example.com" })),
        (
            "/verify",
            json!({ "token": "t", "password": "p", "password_confirmation": "p" }),
        ),
        ("/forgot-password", json!({ "email": "alice@example.com" })),
        (
            "/reset-password",
            json!({ "token": "t", "password": "p", "password_confirmation": "p" }),
        ),
    ] {
        let request = corlith_http::testing::inertia(Method::POST, path, client.version())
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .expect("request");
        let response = client.send_without_xsrf(request).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "POST {path}");
    }
    deliver(ctx).await;
    assert!(sent.sent().is_empty());
}

// ---------------------------------------------------------------------------------------
// Identical answers, identical writes.

/// Everything a request-phase answer shows and writes.
async fn observe(
    client: &mut TestClient,
    ctx: &AppContext,
    path: &str,
    body: Value,
) -> ((u16, Option<String>, Vec<String>), Snapshot) {
    let before = snapshot(ctx).await;
    let response = post(client, path, body).await;
    let after = snapshot(ctx).await;
    (answer(client, &response).await, delta(&before, &after))
}

#[corlith_db::test]
async fn reset_requests_answer_and_write_the_same_for_known_and_unknown_addresses(db: Db) {
    let (app, sent) = app_with_mail(db, Registration::Closed, json!({})).await;
    let ctx = app.context();
    user(ctx, "alice", &[]).await;
    let mut client = visitor(&app).await;
    // The first request of a client creates its admission counters: that depends on the
    // client, not the address.
    observe(
        &mut client,
        ctx,
        "/forgot-password",
        json!({ "email": "warmup@example.com" }),
    )
    .await;

    let known = observe(
        &mut client,
        ctx,
        "/forgot-password",
        json!({ "email": "alice@example.com" }),
    )
    .await;
    let unknown = observe(
        &mut client,
        ctx,
        "/forgot-password",
        json!({ "email": "malice@example.com" }),
    )
    .await;
    assert_eq!(known, unknown, "the same answer and the same writes");
    assert_eq!(
        known.0.2,
        [corlith_admin::account::reset_requested().to_string()]
    );
    assert!(known.1["jobs"] > 0, "the request was queued: {known:?}");
    assert_eq!(
        known.1["user_tokens"], 0,
        "no token is made on the request path"
    );
    assert_eq!(known.1["users"], 0);

    // Only the account's owner gets mail.
    deliver(ctx).await;
    assert_eq!(sent.sent().len(), 1);
    assert_eq!(sent.sent()[0].to[0].address(), "alice@example.com");
    assert!(sent.last_to("malice@example.com").is_none());
    assert!(sent.last_to("warmup@example.com").is_none());
}

#[corlith_db::test]
async fn sign_up_requests_answer_and_write_the_same_for_taken_and_free_addresses(db: Db) {
    let (app, sent) = app_with_mail(db, Registration::Open, json!({})).await;
    let ctx = app.context();
    user(ctx, "alice", &[]).await;
    let mut client = visitor(&app).await;
    observe(
        &mut client,
        ctx,
        "/register",
        json!({ "email": "warmup@example.com" }),
    )
    .await;
    // Same lengths, so the payloads are the same size too.
    let taken = observe(
        &mut client,
        ctx,
        "/register",
        json!({ "email": "alice@example.com" }),
    )
    .await;
    let free = observe(
        &mut client,
        ctx,
        "/register",
        json!({ "email": "alicf@example.com" }),
    )
    .await;
    assert_eq!(taken, free);
    assert_eq!(
        taken.0.2,
        [corlith_admin::account::registration_requested().to_string()]
    );

    deliver(ctx).await;
    // The existing account's owner is told, the free address gets a link: what differs is
    // only in the inbox.
    let owner = sent.last_to("alice@example.com").expect("notice");
    assert!(
        owner
            .text
            .as_deref()
            .expect("text")
            .contains("/forgot-password")
    );
    assert!(!owner.text.as_deref().expect("text").contains("token="));
    let newcomer = sent.last_to("alicf@example.com").expect("link");
    assert!(
        newcomer
            .text
            .as_deref()
            .expect("text")
            .contains("/verify?token=")
    );
}

#[corlith_db::test]
async fn shape_errors_are_reported_and_queue_nothing(db: Db) {
    let (app, sent) = app_with_mail(db, Registration::Open, json!({})).await;
    let ctx = app.context();
    let mut client = visitor(&app).await;
    let before = snapshot(ctx).await;
    // Only the address is asked for; a username sent along is ignored.
    let response = post(
        &mut client,
        "/register",
        json!({ "username": "x y", "email": "nope" }),
    )
    .await;
    let errors = errors_after(&mut client, &response, "/").await;
    assert!(
        errors["email"].is_string() && errors.get("username").is_none(),
        "{errors}"
    );
    let response = post(&mut client, "/forgot-password", json!({ "email": "alice" })).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(delta(&before, &snapshot(ctx).await)["jobs"], 0);
    deliver(ctx).await;
    assert!(sent.sent().is_empty());
}

// ---------------------------------------------------------------------------------------
// Password reset.

#[corlith_db::test]
async fn a_reset_ends_every_session_and_tells_the_owner(db: Db) {
    let (app, sent) = app_with_mail(db, Registration::Closed, json!({})).await;
    let ctx = app.context();
    let alice = user(ctx, "alice", &[]).await;
    // Two sessions of the same user, in two "browsers".
    let mut laptop = login(&app, "alice").await;
    let mut phone = login(&app, "alice").await;
    for client in [&mut laptop, &mut phone] {
        let shared = client.inertia_get("/login").await.page();
        assert_eq!(shared.props["auth"]["user"]["id"], json!(alice.id));
    }

    let mut visitor = visitor(&app).await;
    let login_page = page(&mut visitor, "/login", "Auth/Login").await;
    assert_eq!(login_page.props["accounts"]["password_reset"], json!(true));
    page(&mut visitor, "/forgot-password", "Auth/ForgotPassword").await;
    let requested = post(
        &mut visitor,
        "/forgot-password",
        json!({ "email": "ALICE@example.com" }),
    )
    .await;
    assert_redirect(&requested, 302, "/login");
    deliver(ctx).await;
    let mails = sent.take();
    assert_eq!(mails.len(), 1);
    let token = token_in(&mails[0], "/reset-password");

    let form = visitor
        .inertia_get(&format!("/reset-password?token={token}"))
        .await;
    assert_eq!(form.page().component, "Auth/ResetPassword");
    assert_eq!(form.header("cache-control"), Some("no-store"));
    assert_eq!(form.header("referrer-policy"), Some("no-referrer"));

    let done = post(
        &mut visitor,
        "/reset-password",
        json!({ "token": token, "password": NEW_PASSWORD, "password_confirmation": NEW_PASSWORD }),
    )
    .await;
    assert_redirect(&done, 302, "/login");
    assert_eq!(
        flash_after(&mut visitor, &done).await,
        [corlith_admin::account::password_changed().to_string()]
    );
    assert_eq!(
        visitor.inertia_get("/login").await.page().props["auth"]["user"],
        Value::Null,
        "a reset does not log in"
    );

    // Both sessions are over; the old password is refused, the new one works.
    for client in [&mut laptop, &mut phone] {
        let response = client.inertia_get("/admin").await;
        assert_ne!(response.status, StatusCode::OK);
        let shared = client.inertia_get("/login").await.page();
        assert_eq!(shared.props["auth"]["user"], Value::Null);
    }
    let old = post(
        &mut visitor,
        "/login",
        json!({ "identifier": "alice", "password": PASSWORD }),
    )
    .await;
    assert_eq!(old.status, StatusCode::SEE_OTHER);
    let new = post(
        &mut visitor,
        "/login",
        json!({ "identifier": "alice", "password": NEW_PASSWORD }),
    )
    .await;
    assert_eq!(new.status, StatusCode::FOUND);

    // The owner is told about the change.
    deliver(ctx).await;
    let notice = sent
        .last_to("alice@example.com")
        .expect("password-changed notice");
    assert!(
        notice.subject.contains("password was changed"),
        "{}",
        notice.subject
    );
    assert!(!notice.text.as_deref().expect("text").contains("token="));

    // The link works once; every unusable token reads the same.
    let again = post(
        &mut visitor,
        "/reset-password",
        json!({ "token": token, "password": NEW_PASSWORD, "password_confirmation": NEW_PASSWORD }),
    )
    .await;
    let used = visitor
        .inertia_get(again.location().expect("location"))
        .await
        .page()
        .props["errors"]
        .clone();
    let unknown = post(
        &mut visitor,
        "/reset-password",
        json!({ "token": "0190b1c2-3d4e-7f50-8a6b-7c8d9e0f1a2b.00", "password": NEW_PASSWORD, "password_confirmation": NEW_PASSWORD }),
    )
    .await;
    let unknown = visitor
        .inertia_get(unknown.location().expect("location"))
        .await
        .page()
        .props["errors"]
        .clone();
    assert_eq!(used, unknown);
    assert_eq!(used["token"], json!("is invalid or has expired"));
    // The reset was audited as the token holder.
    let audit = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some("user.password_reset".to_owned()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(audit.entries.len(), 1);
}

#[corlith_db::test]
async fn a_blocked_or_unconfirmed_account_gets_no_reset_link(db: Db) {
    let (app, sent) = app_with_mail(db, Registration::Open, json!({})).await;
    let ctx = app.context();
    let bob = user(ctx, "bob", &[]).await;
    corlith_kernel::governance::set_user_status(
        ctx,
        &corlith_kernel::governance::Actor::testing_system(),
        bob.id,
        corlith_auth::UserStatus::Blocked,
    )
    .await
    .expect("blocked");
    let mut client = visitor(&app).await;
    post(
        &mut client,
        "/register",
        json!({ "email": "dana@example.com" }),
    )
    .await;
    deliver(ctx).await;
    sent.take();
    for address in ["bob@example.com", "dana@example.com"] {
        let response = post(&mut client, "/forgot-password", json!({ "email": address })).await;
        assert_redirect(&response, 302, "/login");
    }
    deliver(ctx).await;
    assert!(sent.sent().is_empty(), "{:?}", sent.sent());
}

// ---------------------------------------------------------------------------------------
// The client the mail crate sees.

fn from_peer(
    path: &str,
    peer: &str,
    forwarded: Option<&str>,
    body: &Value,
    client: &TestClient,
) -> axum::http::Request<axum::body::Body> {
    let mut builder = corlith_http::testing::inertia(Method::POST, path, client.version())
        .header("content-type", "application/json");
    if let Some(forwarded) = forwarded {
        builder = builder.header("x-forwarded-for", forwarded);
    }
    let mut request = builder
        .body(axum::body::Body::from(body.to_string()))
        .expect("request");
    let peer: SocketAddr = format!("{peer}:4000").parse().expect("address");
    request.extensions_mut().insert(ConnectInfo(peer));
    request
}

#[corlith_db::test]
async fn the_client_key_is_the_proxy_aware_address_never_a_raw_header(db: Db) {
    // One charged request per client and window: a client's bucket exists exactly for the
    // address the kernel resolved, and for no address that only a header named.
    let transport = MemoryTransport::new();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(std::sync::Arc::new(transport))
            .settings(|settings| {
                settings.http.trusted_proxies = vec!["10.0.0.0/16".to_owned()];
                settings.mail = mail_settings(json!({
                    "admission_per_client": 1,
                    "admission_per_network": 100,
                    "admission_global": 400,
                }));
            })
    })
    .await;
    let ctx = app.context();
    let mut client = visitor(&app).await;
    let ask = |peer: &'static str, forwarded: Option<&'static str>, email: &'static str| {
        from_peer(
            "/forgot-password",
            peer,
            forwarded,
            &json!({ "email": email }),
            &client,
        )
    };
    let requests = [
        // Behind the trusted proxy the client is the forwarded address.
        ask("10.0.0.9", Some("203.0.113.7"), "a1@example.com"),
        ask("10.0.0.9", Some("203.0.113.8"), "a2@example.com"),
        // A peer that is not a trusted proxy is the client; what it claims is ignored.
        ask("198.51.100.1", Some("192.0.2.1"), "b1@example.com"),
        ask("198.51.100.1", Some("192.0.2.2"), "b2@example.com"),
        // No header at all.
        ask("198.51.100.77", None, "c1@example.com"),
    ];
    for request in requests {
        let response = client.send(request).await;
        assert_eq!(response.status, StatusCode::FOUND);
        flash_after(&mut client, &response).await;
    }
    let buckets: Vec<String> = ctx
        .db
        .fetch_all::<(String,)>(
            &Query::select()
                .column("bucket")
                .from("mail_rate_counters")
                .to_owned(),
        )
        .await
        .expect("buckets")
        .into_iter()
        .map(|(bucket,)| bucket)
        .collect();
    let charged = |key: &str| {
        let digest = hex::encode(Sha256::digest(key.as_bytes()));
        buckets
            .iter()
            .any(|bucket| bucket.ends_with(&format!(":{digest}")))
    };
    for resolved in [
        "4:203.0.113.7",
        "4:203.0.113.8",
        "4:198.51.100.1",
        "4:198.51.100.77",
    ] {
        assert!(charged(resolved), "{resolved} was a client: {buckets:?}");
    }
    for never in ["4:10.0.0.9", "4:192.0.2.1", "4:192.0.2.2", "unknown"] {
        assert!(!charged(never), "{never} was never a client: {buckets:?}");
    }

    // Past its limit a client is answered the same way, with the wait, and nothing is queued:
    // the second request for one address is the one the per-address allowance refuses.
    let again = |email: &'static str| {
        from_peer(
            "/forgot-password",
            "10.0.0.9",
            Some("203.0.113.7"),
            &json!({ "email": email }),
            &client,
        )
    };
    let (first, second) = (again("d1@example.com"), again("d1@example.com"));
    let admitted = client.send(first).await;
    let admitted = flash_after(&mut client, &admitted).await;
    assert_eq!(
        admitted,
        [corlith_admin::account::reset_requested().to_string()]
    );
    let before = snapshot(ctx).await;
    let refused = client.send(second).await;
    assert_eq!(refused.status, StatusCode::FOUND);
    let refused = flash_after(&mut client, &refused).await;
    assert!(
        refused[0].starts_with(&*corlith_admin::account::reset_requested()),
        "{refused:?}"
    );
    assert!(refused[0].contains("wait about"), "{refused:?}");
    assert_eq!(delta(&before, &snapshot(ctx).await)["jobs"], 0);
}

// ---------------------------------------------------------------------------------------
// Seventh review X9: nothing of the account routes is ever stored by a cache.

/// X9 exploit: every page, redirect and error of the sign-in, sign-up and reset routes carries
/// `Cache-Control: no-store`, so a shared cache configured to keep everything cannot keep one
/// (or the session cookie with it).
#[corlith_db::test]
async fn x9_no_account_response_is_ever_stored(db: Db) {
    let (app, _sent) = app_with_mail(db.clone(), Registration::Open, json!({})).await;
    let mut client = visitor(&app).await;
    for path in [
        "/login",
        "/register",
        "/verify",
        "/forgot-password",
        "/reset-password",
    ] {
        let html = client.get(path).await;
        assert_eq!(html.status, StatusCode::OK, "GET {path}");
        assert_eq!(
            html.header("cache-control"),
            Some("no-store"),
            "X9: GET {path}"
        );
        let inertia = client.inertia_get(path).await;
        assert_eq!(
            inertia.header("cache-control"),
            Some("no-store"),
            "X9: Inertia GET {path}"
        );
    }
    for (path, body) in [
        (
            "/login",
            json!({ "identifier": "nobody", "password": "wrong password!" }),
        ),
        ("/register", json!({ "email": "someone@example.com" })),
        ("/register", json!({ "email": "not an address" })),
        (
            "/verify",
            json!({ "token": "garbage", "username": "x", "password": "p", "password_confirmation": "p" }),
        ),
        (
            "/forgot-password",
            json!({ "email": "someone@example.com" }),
        ),
        (
            "/reset-password",
            json!({ "token": "garbage", "password": "p", "password_confirmation": "p" }),
        ),
        ("/logout", json!({})),
    ] {
        let response = post(&mut client, path, body).await;
        assert_eq!(
            response.header("cache-control"),
            Some("no-store"),
            "X9: POST {path} answered {}",
            response.status
        );
    }
    // A closed site's sign-up routes answer 404, never stored either.
    let (closed, _sent) = app_with_mail(db, Registration::Closed, json!({})).await;
    let mut client = visitor(&closed).await;
    let missing = client.get("/register").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.header("cache-control"), Some("no-store"));
}
