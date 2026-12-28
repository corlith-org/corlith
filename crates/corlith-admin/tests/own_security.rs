//! Sign-in security on the site (`/account/security`), for people without the administration: the
//! administration's page in a second place, with the account's sessions; and the enrolment code an
//! administrator makes on a person's page.

mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{Secret, time_step};
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{self, AuditQuery, audit_log};
use corlith_kernel::{App, AppContext};
use corlith_mail::testing::MemoryTransport;
use serde_json::{Value, json};
use uuid::Uuid;

const PAGE: &str = "/account/security";
const TWO_STEP: &str = "/account/security/two-step";
const CONFIRM: &str = "/account/security/two-step/confirm";
const CODES: &str = "/account/security/recovery-codes";
const SESSIONS: &str = "/account/security/sessions";
const SETUP_PAGE: &str = "/login/two-step/setup";

async fn post(client: &mut TestClient, path: &str, body: Value) -> TestResponse {
    client.inertia_json(Method::POST, path, &body).await
}

/// The errors of a form of the page that was refused.
async fn refused(client: &mut TestClient, path: &str, body: Value, page: &str) -> Value {
    let response = send(client, Method::POST, path, body, page).await;
    errors_after(client, &response, page).await
}

fn code(secret: &Secret, offset: i64) -> String {
    let step = time_step(chrono::Utc::now()) + offset;
    format!("{:06}", secret.code_at(step))
}

fn secret_of(enrolment: &Value) -> Secret {
    const ALPHABET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let text = enrolment["secret"].as_str().expect("secret");
    let mut bytes = Vec::new();
    let (mut buffer, mut bits) = (0_u32, 0);
    for c in text.chars() {
        let value = u32::try_from(ALPHABET.find(c).expect("base32")).expect("fits");
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push(u8::try_from((buffer >> bits) & 0xff).expect("a byte"));
        }
    }
    Secret::from_bytes(&bytes)
}

async fn summaries(ctx: &AppContext, action: &str) -> Vec<Value> {
    let query = AuditQuery {
        action: Some(action.to_owned()),
        limit: 50,
        ..AuditQuery::default()
    };
    let entries = audit_log(ctx, &query).await.expect("audit").entries;
    entries.into_iter().map(|entry| entry.summary).collect()
}

async fn enrolled(ctx: &AppContext, user: Uuid) -> bool {
    let status = ctx.users.two_step_status(user).await;
    status.expect("status").enrolled()
}

async fn with_mail(db: Db) -> (App, MemoryTransport) {
    let mailbox = MemoryTransport::new();
    let transport = Arc::new(mailbox.clone());
    let app = app_with(db, |builder| builder.mail_transport(transport)).await;
    (app, mailbox)
}

/// The texts of the mail since the last call.
async fn told(ctx: &AppContext, mailbox: &MemoryTransport) -> Vec<String> {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
    let mails = mailbox.take();
    mails.into_iter().filter_map(|mail| mail.text).collect()
}

async fn who(client: &mut TestClient) -> Value {
    client.inertia_get("/login").await.page().props["auth"]["user"].clone()
}

#[corlith_db::test]
async fn a_person_without_the_administration_has_the_whole_page(db: Db) {
    let (app, mailbox) = with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    let mut client = sign_in(&app, "ann").await;
    let admins = client.inertia_get("/admin/account/security").await;
    assert_eq!(admins.status, StatusCode::FORBIDDEN);

    let shown = page(&mut client, PAGE, "Auth/Security").await;
    assert_eq!(shown.props["two_step"]["enrolled"], json!(false));
    assert_eq!(shown.props["enrolment"], Value::Null);
    let raw = client.inertia_get(PAGE).await;
    assert_eq!(raw.header("cache-control"), Some("no-store"));
    assert_eq!(raw.header("referrer-policy"), Some("no-referrer"));
    assert!(raw.page().encrypt_history, "sealed in the history");

    // The password first, and a wrong one starts nothing.
    let errors = refused(&mut client, TWO_STEP, json!({ "password": "no" }), PAGE).await;
    assert!(errors["password"].is_string(), "{errors}");
    let begun = post(&mut client, TWO_STEP, json!({ "password": PASSWORD })).await;
    assert_eq!(begun.page().component, "Auth/Security");
    assert_eq!(begun.header("cache-control"), Some("no-store"));
    let secret = secret_of(&begun.page().props["enrolment"]);
    // The browser is left at the posted address, which shows no secret.
    assert_redirect(&client.inertia_get(TWO_STEP).await, 302, PAGE);
    let again = page(&mut client, PAGE, "Auth/Security").await;
    assert_eq!(again.props["enrolment"], Value::Null);
    let body = json!({ "password": PASSWORD, "otp": code(&secret, 0) });
    let on = post(&mut client, CONFIRM, body).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    let codes = on.page().props["recovery_codes"].clone();
    assert!(enrolled(ctx, ann.id).await);
    assert!(told(ctx, &mailbox).await[0].contains("turned on"));

    // From now on the password alone is not enough.
    let errors = refused(&mut client, CODES, json!({ "password": PASSWORD }), PAGE).await;
    assert!(errors["otp"].is_string(), "{errors}");
    let body = json!({ "password": PASSWORD, "otp": codes[0] });
    let renewed = post(&mut client, CODES, body).await;
    let codes = renewed.page().props["recovery_codes"].clone();
    let body = json!({ "password": PASSWORD, "otp": codes[0] });
    let off = client.inertia_json(Method::DELETE, TWO_STEP, &body).await;
    assert_redirect(&off, 303, PAGE);
    assert!(!enrolled(ctx, ann.id).await);
    assert_eq!(who(&mut client).await["id"], json!(ann.id));
}

#[corlith_db::test]
async fn a_required_authenticator_stays_and_nobody_else_enters(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "guarded", &[]).await;
    user(ctx, "ann", &["guarded"]).await;
    let mut client = sign_in(&app, "ann").await;
    let witness = corlith_auth::testing::authorized();
    let required = ctx.roles.set_two_step_required(&witness, "guarded", true);
    required.await.expect("marked");
    let body = json!({ "password": PASSWORD });
    let response = send(&mut client, Method::DELETE, TWO_STEP, body, PAGE).await;
    let errors = errors_after(&mut client, &response, PAGE).await;
    assert!(errors["otp"].is_string(), "{errors}");

    let mut stranger = visitor(&app).await;
    assert_eq!(stranger.inertia_get(PAGE).await.location(), Some("/login"));
    for path in [TWO_STEP, CONFIRM, CODES, SESSIONS] {
        let body = json!({ "password": PASSWORD, "session": "all" });
        let response = post(&mut stranger, path, body).await;
        assert_eq!(response.location(), Some("/login"), "{path}");
    }
}

/// An API token or an agent has the account's authority in part or whole, never its sign-in.
#[corlith_db::test]
async fn no_token_or_agent_reaches_the_account_security(db: Db) {
    use corlith_http::session::Session;
    use governance::{Actor, Bearer, Origin, own_sessions};

    let app = app(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &["administrator"]).await;
    let store = Arc::new(corlith_http::session::MemoryStore::default());
    let session = Session::new(None, store, None);
    for bearer in [Bearer::Token, Bearer::Unattended, Bearer::Unstated] {
        let actor = Actor::user(ann.id).from_origin(Origin::testing(bearer, true));
        let list = own_sessions::list(ctx, &session, &actor).await;
        assert!(matches!(list, Err(corlith_core::Error::AccessDenied(_))));
        let end = own_sessions::end(ctx, &session, &actor, None, PASSWORD, None).await;
        assert!(matches!(end, Err(corlith_core::Error::AccessDenied(_))));
    }
    let person = Actor::user(ann.id).from_origin(Origin::testing(Bearer::Session, false));
    let list = own_sessions::list(ctx, &session, &person).await;
    assert!(list.expect("lists").others.is_empty());
}

#[corlith_db::test]
async fn a_person_sees_and_ends_their_own_sessions(db: Db) {
    let mailbox = MemoryTransport::new();
    let transport = Arc::new(mailbox.clone());
    let app = app_with(db, |builder| {
        builder.mail_transport(transport).database_sessions()
    })
    .await;
    let ctx = app.context();
    user(ctx, "ann", &[]).await;
    user(ctx, "bob", &[]).await;
    let mut here = sign_in(&app, "ann").await;
    let mut there = sign_in(&app, "ann").await;
    let mut third = sign_in(&app, "ann").await;
    let mut bob = sign_in(&app, "bob").await;

    let others = |page: &corlith_http::inertia::Page| -> Vec<String> {
        assert_eq!(page.props["sessions"]["complete"], json!(true));
        assert!(page.props["sessions"]["here"]["signed_in_at"].is_string());
        let others = page.props["sessions"]["others"].as_array().expect("a list");
        others
            .iter()
            .map(|other| {
                assert_keys(other, &["key", "signed_in_at", "expires_at"]);
                other["key"].as_str().expect("a key").to_owned()
            })
            .collect()
    };
    let from_there = others(&page(&mut there, PAGE, "Auth/Security").await);
    let from_here = others(&page(&mut here, PAGE, "Auth/Security").await);
    let from_third = others(&page(&mut third, PAGE, "Auth/Security").await);
    let bobs = others(&page(&mut bob, PAGE, "Auth/Security").await);
    assert_eq!((from_here.len(), from_third.len(), bobs.len()), (2, 2, 0));
    let find = |all: &[String], not: &[String]| {
        let one = all.iter().find(|key| !not.contains(key));
        one.expect("one").clone()
    };
    let (key_there, key_here) = (find(&from_here, &from_there), find(&from_there, &from_here));
    // What the page shows signs nobody in.
    let mut thief = visitor(&app).await;
    thief.set_cookie("corlith_session", &key_there);
    assert_eq!(who(&mut thief).await, Value::Null);

    // Neither without the password, nor somebody else's, nor the one in use.
    let body = json!({ "session": key_there, "password": "wrong" });
    let errors = refused(&mut here, SESSIONS, body, PAGE).await;
    assert!(errors["password"].is_string(), "{errors}");
    for (client, key) in [(&mut bob, &key_there), (&mut here, &key_here)] {
        let body = json!({ "session": key, "password": PASSWORD });
        let errors = refused(client, SESSIONS, body, PAGE).await;
        assert!(errors["session"].is_string(), "{errors}");
    }
    assert!(!who(&mut there).await.is_null());
    assert!(summaries(ctx, "user.sessions.end").await.is_empty());

    let body = json!({ "session": key_there, "password": PASSWORD });
    let ended = post(&mut here, SESSIONS, body).await;
    assert_redirect(&ended, 302, PAGE);
    assert!(who(&mut there).await.is_null(), "ended");
    assert!(!who(&mut third).await.is_null());
    assert!(!who(&mut here).await.is_null());
    let mail = told(ctx, &mailbox).await;
    assert!(mail[0].contains("was signed out"), "{mail:?}");

    let mut fourth = sign_in(&app, "ann").await;
    let body = json!({ "session": "all", "password": PASSWORD });
    let ended = post(&mut here, SESSIONS, body).await;
    assert_redirect(&ended, 302, PAGE);
    for client in [&mut third, &mut fourth] {
        assert!(who(client).await.is_null(), "ended");
    }
    assert!(!who(&mut here).await.is_null(), "this browser stays");
    assert!(!who(&mut bob).await.is_null(), "and so does everybody else");
    let left = page(&mut here, PAGE, "Auth/Security").await;
    assert!(others(&left).is_empty());
    let mail = told(ctx, &mailbox).await;
    assert!(mail[0].contains("signed out everywhere"), "{mail:?}");
    let mut audited = summaries(ctx, "user.sessions.end").await;
    audited.sort_by_key(ToString::to_string);
    let expected = [json!({ "sessions": "all" }), json!({ "sessions": "one" })];
    assert_eq!(audited, expected);
}

#[corlith_db::test]
async fn ending_sessions_asks_for_the_authenticators_code_too(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    let mut client = sign_in(&app, "ann").await;
    let begun = post(&mut client, TWO_STEP, json!({ "password": PASSWORD })).await;
    let secret = secret_of(&begun.page().props["enrolment"]);
    let body = json!({ "password": PASSWORD, "otp": code(&secret, 0) });
    post(&mut client, CONFIRM, body).await;
    assert!(enrolled(ctx, ann.id).await);
    let body = json!({ "session": "all", "password": PASSWORD });
    let errors = refused(&mut client, SESSIONS, body, PAGE).await;
    assert!(errors["otp"].is_string(), "{errors}");
    assert!(summaries(ctx, "user.sessions.end").await.is_empty());
}

#[corlith_db::test]
async fn an_administrator_makes_an_enrolment_code_on_the_persons_page(db: Db) {
    let (app, mailbox) = with_mail(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let support = [
        "admin.access",
        "user.administer",
        "user.view",
        corlith_auth::TWO_STEP_RESET,
    ];
    role(ctx, "support", &support).await;
    role(ctx, "clerk", &support[..3]).await;
    role(ctx, "guarded", &[]).await;
    user(ctx, "sam", &["support"]).await;
    user(ctx, "cleo", &["clerk"]).await;
    let bob = user(ctx, "bob", &["guarded"]).await;
    let zoe = user(ctx, "zoe", &[]).await;
    let path = |id: Uuid| format!("/admin/people/{id}/two-step/enrolment-code");
    let form = |id: Uuid| format!("/admin/people/{id}/edit");
    let mut sam = login(&app, "sam").await;
    let mut cleo = login(&app, "cleo").await;
    let witness = corlith_auth::testing::authorized();
    for role in ["guarded", "administrator"] {
        let marked = ctx.roles.set_two_step_required(&witness, role, true);
        marked.await.expect("marked");
    }

    let shown = page(&mut sam, &form(bob.id), "Admin/People/Form").await;
    assert_eq!(shown.props["user"]["two_step_required"], json!(true));
    assert_eq!(shown.props["enrolment_code"], Value::Null);
    assert_eq!(shown.props["second_step"], json!(false));

    // Not without the permission, not for a higher account, not where there is no use for it,
    // not without the password.
    let right = json!({ "password": PASSWORD });
    for id in [bob.id, zoe.id] {
        let response = post(&mut cleo, &path(id), right.clone()).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN);
    }
    let response = post(&mut sam, &path(root.id), right.clone()).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN, "the takeover rule");
    for (who, body) in [
        (zoe.id, right.clone()),
        (bob.id, json!({ "password": "x" })),
    ] {
        let errors = refused(&mut sam, &path(who), body, &form(who)).await;
        assert!(errors["password"].is_string(), "{errors}");
    }
    for id in [root.id, bob.id, zoe.id] {
        let source = ctx.users.enrolment_code_source(id).await;
        assert_eq!(source.expect("reads"), None);
    }
    assert!(
        summaries(ctx, "user.two_step.enrolment_code")
            .await
            .is_empty()
    );

    let made = post(&mut sam, &path(bob.id), right).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    assert_eq!(made.header("cache-control"), Some("no-store"));
    assert_eq!(made.header("referrer-policy"), Some("no-referrer"));
    let made = made.page();
    assert_eq!(made.component, "Admin/People/Form");
    assert!(made.encrypt_history);
    let issued = made.props["enrolment_code"].as_str().expect("a code");
    let audited = summaries(ctx, "user.two_step.enrolment_code").await;
    assert_eq!(audited, [json!({ "source": "issued" })]);
    let mail = told(ctx, &mailbox).await;
    assert_eq!(mail.len(), 1, "{mail:?}");
    assert!(mail[0].contains("made an enrolment code"), "{mail:?}");
    assert!(!mail[0].contains(issued), "the owner is told, not given it");

    // Once: neither a reload nor the form shows it again.
    assert_redirect(&sam.inertia_get(&path(bob.id)).await, 302, &form(bob.id));
    let shown = page(&mut sam, &form(bob.id), "Admin/People/Form").await;
    assert_eq!(shown.props["enrolment_code"], Value::Null);

    // It opens the setup at bob's sign-in, once.
    let sign_in = json!({ "identifier": "bob", "password": PASSWORD });
    let mut client = visitor(&app).await;
    let response = post(&mut client, "/login", sign_in).await;
    assert_redirect(&response, 302, SETUP_PAGE);
    assert!(told(ctx, &mailbox).await.is_empty(), "none is mailed");
    let proved = post(&mut client, SETUP_PAGE, json!({ "otp": issued })).await;
    assert_eq!(proved.status, StatusCode::OK, "{}", proved.text());
    let secret = secret_of(&proved.page().props["enrolment"]);
    let body = json!({ "otp": code(&secret, 0) });
    assert_eq!(
        post(&mut client, SETUP_PAGE, body).await.status,
        StatusCode::OK
    );
    assert!(enrolled(ctx, bob.id).await);
}
