//! An account's own address end to end: confirming it, and changing it by the link sent to the
//! new one. What must hold: the old address stays until the link is used, by the account that
//! asked, in a session; opening the link does nothing; asking needs the password and the code;
//! a taken address is answered, written and shown like a free one; and the sessions that end.
//! That no agent or token does any of it: corlith-kernel/tests/address.rs.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::*;
use corlith_auth::{Secret, UserStatus, time_step};
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, Func, Query};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::api_tokens::NewToken;
use corlith_kernel::governance::{
    self, Actor, AuditQuery, Bearer, Origin, UserChange, agents, api_tokens,
};
use corlith_kernel::{App, AppContext, plugin_personal};
use corlith_mail::testing::MemoryTransport;
use serde_json::{Value, json};
use uuid::Uuid;

const PAGE: &str = "/account/address";
const AGAIN: &str = "/account/address/link";
const LINK: &str = "/account/address/confirm";
const NEW: &str = "new@example.com";

async fn app_with_mail(db: Db) -> (App, MemoryTransport) {
    let transport = MemoryTransport::new();
    let sent = transport.clone();
    let app = app_with(db, |builder| builder.mail_transport(Arc::new(transport))).await;
    (app, sent)
}

async fn deliver(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
}

async fn post(client: &mut TestClient, path: &str, body: Value) -> TestResponse {
    client.inertia_json(Method::POST, path, &body).await
}

/// Ask to change the address to `address` with the password.
async fn ask(client: &mut TestClient, address: &str) -> TestResponse {
    let body = json!({ "email": address, "password": PASSWORD });
    post(client, PAGE, body).await
}

/// The token of the link last mailed to `address`.
fn token_to(sent: &MemoryTransport, address: &str) -> String {
    let mail = sent.last_to(address).expect("a message");
    let text = mail.text.as_deref().expect("text");
    let link = format!("http://localhost:8080{LINK}?token=");
    let start = text
        .find(&link)
        .unwrap_or_else(|| panic!("no link: {text}"))
        + link.len();
    let token = text[start..].split_whitespace().next();
    token.expect("a token").to_owned()
}

/// Use `token`; the errors of the page it comes back to, if it does.
async fn use_link(client: &mut TestClient, token: &str) -> (TestResponse, Value) {
    let response = post(client, LINK, json!({ "token": token })).await;
    let errors = match response.location() {
        Some(location) if location.starts_with(LINK) => {
            client.inertia_get(location).await.page().props["errors"].clone()
        }
        _ => Value::Null,
    };
    (response, errors)
}

async fn unusable(client: &mut TestClient, token: &str, why: &str) {
    let (_, errors) = use_link(client, token).await;
    assert_eq!(errors["token"], json!("is invalid or has expired"), "{why}");
}

async fn who(client: &mut TestClient) -> Value {
    client.inertia_get("/login").await.page().props["auth"]["user"].clone()
}

async fn email(ctx: &AppContext, id: Uuid) -> String {
    ctx.users.get(id).await.expect("the account").email
}

async fn records(ctx: &AppContext, action: &str) -> Vec<Value> {
    let query = AuditQuery {
        action: Some(action.to_owned()),
        limit: 50,
        ..AuditQuery::default()
    };
    let log = governance::audit_log(ctx, &query).await.expect("log");
    log.entries.into_iter().map(|entry| entry.summary).collect()
}

/// What an administrator does to `user`'s account on the People page.
async fn administered(ctx: &AppContext, id: Uuid, address: &str) {
    let user = ctx.users.get(id).await.expect("the account");
    let change = UserChange {
        username: user.username,
        email: address.to_owned(),
        status: user.status,
        roles: ctx.users.roles_of(id).await.expect("roles"),
        password: None,
    };
    governance::update_user(ctx, &Actor::testing_operator(), id, change, &[])
        .await
        .expect("changed");
}

#[corlith_db::test]
async fn the_new_address_counts_once_its_link_is_used(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    let mut laptop = sign_in(&app, "ann").await;
    let mut phone = sign_in(&app, "ann").await;

    let form = page(&mut laptop, PAGE, "Auth/Address").await;
    assert_props(
        &form,
        &["email", "confirmed", "waiting", "second_step", "updates"],
    );
    assert_eq!(form.props["email"], json!("ann@example.com"));
    assert_eq!(form.props["confirmed"], json!(true));
    assert_eq!(form.props["waiting"], Value::Null);
    let raw = laptop.inertia_get(PAGE).await;
    assert_eq!(raw.header("cache-control"), Some("no-store"));
    assert_eq!(raw.header("referrer-policy"), Some("no-referrer"));

    let response = ask(&mut laptop, NEW).await;
    assert_redirect(&response, 302, PAGE);
    assert_eq!(
        flash_after(&mut laptop, &response).await,
        [corlith_admin::address::change_requested().to_string()]
    );
    assert!(sent.sent().is_empty(), "the request path sends nothing");
    deliver(ctx).await;
    let token = token_to(&sent, NEW);
    let text = sent.last_to(NEW).and_then(|mail| mail.text).expect("text");
    assert!(!text.contains("ann"), "names no account: {text}");
    assert_eq!(sent.sent().len(), 1);
    let waiting = page(&mut laptop, PAGE, "Auth/Address").await;
    assert_eq!(waiting.props["waiting"]["address"], json!(NEW));

    // Opening the link, by whoever and how often ever, changes nothing.
    for client in [&mut visitor(&app).await, &mut laptop] {
        let opened = client.inertia_get(&format!("{LINK}?token={token}")).await;
        assert_eq!(opened.status, StatusCode::OK);
        assert_eq!(opened.header("cache-control"), Some("no-store"));
        assert_eq!(opened.header("referrer-policy"), Some("no-referrer"));
        let opened = opened.page();
        assert_eq!(opened.component, "Auth/ConfirmAddress");
        assert_eq!(opened.props["token"], json!(token));
    }
    assert_eq!(email(ctx, ann.id).await, "ann@example.com");
    assert!(
        ctx.users
            .email_verified_at(ann.id)
            .await
            .expect("reads")
            .is_some()
    );

    // Without a session, and in somebody else's, it is of no use, and stays usable.
    let mut stranger = visitor(&app).await;
    let opened = stranger.inertia_get(&format!("{LINK}?token={token}")).await;
    assert_eq!(opened.page().props["signed_in"], json!(false));
    let (refused, _) = use_link(&mut stranger, &token).await;
    assert_redirect(&refused, 302, "/login");
    user(ctx, "bob", &[]).await;
    unusable(
        &mut sign_in(&app, "bob").await,
        &token,
        "of another account",
    )
    .await;

    // A code to set up an authenticator, mailed to the old address, ends with it.
    let key = governance::two_step::two_step_key(ctx).await.expect("key");
    let witness = corlith_auth::testing::authorized();
    let source = corlith_auth::EnrolmentSource::Issued;
    let code = ctx
        .users
        .issue_enrolment_code(&witness, ann.id, &key, source);
    code.await.expect("a code");

    let (done, _) = use_link(&mut laptop, &token).await;
    assert_redirect(&done, 302, PAGE);
    assert_eq!(email(ctx, ann.id).await, NEW);
    let code = ctx.users.enrolment_code_source(ann.id).await;
    assert_eq!(code.expect("reads"), None);
    // This browser stays, the other one is signed out.
    assert_eq!(who(&mut laptop).await["id"], json!(ann.id));
    assert_eq!(who(&mut phone).await, Value::Null);
    let after = page(&mut laptop, PAGE, "Auth/Address").await;
    assert_eq!(after.props["confirmed"], json!(true));
    assert_eq!(after.props["waiting"], Value::Null);
    unusable(&mut laptop, &token, "used").await;

    // The old address is told, without the new one.
    deliver(ctx).await;
    let notice = sent.last_to("ann@example.com").expect("a notice");
    let text = notice.text.as_deref().expect("text");
    assert!(!text.contains(NEW) && !text.contains("token="), "{text}");
    assert_eq!(
        records(ctx, "user.address").await,
        [json!({
            "before": { "email": "ann@example.com", "confirmed": true },
            "after": { "email": NEW, "confirmed": true },
            "ended_sign_up": null,
        })]
    );
    assert_eq!(records(ctx, "user.address_link").await.len(), 1);
}

#[corlith_db::test]
async fn an_address_an_administrator_changed_is_confirmed_by_its_owner(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    administered(ctx, ann.id, "given@example.com").await;
    let mut client = sign_in(&app, "ann").await;
    let form = page(&mut client, PAGE, "Auth/Address").await;
    assert_eq!(form.props["confirmed"], json!(false));
    let area = page(&mut client, "/account", "Site/Account").await;
    assert_eq!(
        area.props["address"],
        json!({ "href": PAGE, "email": "given@example.com", "confirmed": false })
    );

    // No password: it is the address that is there.
    let response = post(&mut client, AGAIN, json!({})).await;
    assert_redirect(&response, 302, PAGE);
    assert_eq!(
        flash_after(&mut client, &response).await,
        [corlith_admin::address::link_requested().to_string()]
    );
    deliver(ctx).await;
    let mut other = sign_in(&app, "ann").await;
    let token = token_to(&sent, "given@example.com");
    let (done, _) = use_link(&mut client, &token).await;
    assert_redirect(&done, 302, PAGE);
    assert!(
        ctx.users
            .email_verified_at(ann.id)
            .await
            .expect("reads")
            .is_some()
    );
    // Nothing else ends by it.
    assert_eq!(who(&mut other).await["id"], json!(ann.id));

    // And now a reset link reaches it.
    sent.take();
    post(
        &mut visitor(&app).await,
        "/forgot-password",
        json!({ "email": "given@example.com" }),
    )
    .await;
    deliver(ctx).await;
    let reset = sent.last_to("given@example.com").expect("a reset link");
    assert!(reset.text.expect("text").contains("/reset-password?token="));

    // There is nothing more to confirm.
    let response = send(&mut client, Method::POST, AGAIN, json!({}), PAGE).await;
    let errors = errors_after(&mut client, &response, PAGE).await;
    assert!(errors["address"].is_string(), "{errors}");
}

/// Everything asking shows and writes, and what the page says afterwards.
async fn observed(app: &App, client: &mut TestClient, address: &str) -> (Value, Value) {
    const TABLES: [&str; 6] = [
        "users",
        "user_tokens",
        "jobs",
        "login_attempts",
        "mail_deliveries",
        "mail_rate_counters",
    ];
    let ctx = app.context();
    let counted = async || {
        let mut counts = BTreeMap::new();
        for table in TABLES {
            let count = Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from(table)
                .to_owned();
            let (count,): (i64,) = ctx.db.fetch_one(&count).await.expect("counts");
            counts.insert(table, count);
        }
        counts
    };
    let before = counted().await;
    let response = ask(client, address).await;
    let after = counted().await;
    let written: BTreeMap<_, _> = after
        .iter()
        .map(|(table, count)| (*table, count - before[table]))
        .collect();
    let flash = flash_after(client, &response).await;
    let asked = json!([
        response.status.as_u16(),
        response.location(),
        flash,
        written
    ]);
    deliver(ctx).await;
    let mut shown = page(client, PAGE, "Auth/Address").await.props["waiting"].clone();
    assert!(shown["expires_at"].is_string(), "{shown}");
    assert_eq!(shown["address"], json!(address));
    shown["address"] = json!(null);
    shown["expires_at"] = json!(null);
    (asked, shown)
}

#[corlith_db::test]
async fn a_taken_address_is_answered_written_and_shown_like_a_free_one(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    user(ctx, "bobby", &[]).await;
    let mut client = sign_in(&app, "ann").await;
    // The first request makes the client's counters.
    observed(&app, &mut client, "warmup@example.com").await;
    let taken = observed(&app, &mut client, "bobby@example.com").await;
    let free = observed(&app, &mut client, "bobbz@example.com").await;
    assert_eq!(taken, free);
    // Only the mailbox differs.
    let owner = sent.last_to("bobby@example.com").expect("told");
    let text = owner.text.as_deref().expect("text");
    assert!(!text.contains("token=") && !text.contains("ann"), "{text}");
    token_to(&sent, "bobbz@example.com");
    // Nor does the audit log say it, which more people read than have the right to know.
    let links = records(ctx, "user.address_link").await;
    assert_eq!(links.len(), 3);
    assert_eq!(links[0], links[1]);
    assert_eq!(email(ctx, ann.id).await, "ann@example.com");
}

#[corlith_db::test]
async fn an_address_taken_since_the_link_was_sent_reads_like_a_bad_link(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    let mut client = sign_in(&app, "ann").await;
    ask(&mut client, NEW).await;
    deliver(ctx).await;
    user(ctx, "new", &[]).await;
    unusable(&mut client, &token_to(&sent, NEW), "taken").await;
    assert_eq!(email(ctx, ann.id).await, "ann@example.com");
}

#[corlith_db::test]
async fn asking_to_change_needs_the_password_and_the_code(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    let mut client = login(&app, "ann").await;
    let refused = async |client: &mut TestClient, body: Value, field: &str| {
        let response = send(client, Method::POST, PAGE, body.clone(), PAGE).await;
        let errors = errors_after(client, &response, PAGE).await;
        assert!(errors[field].is_string(), "{body}: {errors}");
    };
    // Also in a session that confirmed itself a moment ago: the password goes with the request.
    refused(&mut client, json!({ "email": NEW }), "password").await;
    let wrong = json!({ "email": NEW, "password": "not the password" });
    refused(&mut client, wrong, "password").await;
    let shape = json!({ "email": "nope", "password": PASSWORD });
    refused(&mut client, shape, "email").await;
    let same = json!({ "email": "ann@example.com", "password": PASSWORD });
    refused(&mut client, same, "email").await;

    let secret = enrol(ctx, ann.id).await;
    let mut client = visitor(&app).await;
    let credentials = json!({ "identifier": "ann", "password": PASSWORD });
    post(&mut client, "/login", credentials).await;
    let code = |offset| {
        let step = time_step(chrono::Utc::now()) + offset;
        format!("{:06}", secret.code_at(step))
    };
    post(&mut client, "/login/two-step", json!({ "otp": code(0) })).await;
    let form = page(&mut client, PAGE, "Auth/Address").await;
    assert_eq!(form.props["second_step"], json!(true));
    let body = json!({ "email": NEW, "password": PASSWORD });
    refused(&mut client, body, "otp").await;
    let body = json!({ "email": NEW, "password": PASSWORD, "otp": "000000" });
    refused(&mut client, body, "otp").await;
    deliver(ctx).await;
    assert!(sent.last_to(NEW).is_none());

    let body = json!({ "email": NEW, "password": PASSWORD, "otp": code(1) });
    assert_redirect(&post(&mut client, PAGE, body).await, 302, PAGE);
    deliver(ctx).await;
    token_to(&sent, NEW);
}

/// Give `user` an authenticator, confirmed with the previous step's code.
async fn enrol(ctx: &AppContext, user: Uuid) -> Secret {
    let key = governance::two_step::two_step_key(ctx).await.expect("key");
    let witness = corlith_auth::testing::authorized();
    for _ in 0..3 {
        let setup = ctx.users.start_two_step(&witness, user, &key).await;
        let setup = setup.expect("started");
        let step = time_step(chrono::Utc::now()) - 1;
        let code = format!("{:06}", setup.secret.code_at(step));
        // A step may end between the two.
        if let Ok(_codes) = ctx
            .users
            .confirm_two_step(&witness, user, &setup.binding, &code, &key)
            .await
        {
            return setup.secret;
        }
    }
    panic!("could not enrol");
}

#[corlith_db::test]
async fn a_link_ends_when_the_account_changes(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    let operator = Actor::testing_operator();

    let mut client = sign_in(&app, "ann").await;
    ask(&mut client, NEW).await;
    deliver(ctx).await;
    let token = token_to(&sent, NEW);
    administered(ctx, ann.id, "given@example.com").await;
    let mut client = sign_in(&app, "ann").await;
    unusable(&mut client, &token, "the address changed").await;

    // Asked for, and the account is blocked before the job runs, then unblocked.
    ask(&mut client, NEW).await;
    sent.take();
    for status in [UserStatus::Blocked, UserStatus::Active] {
        governance::set_user_status(ctx, &operator, ann.id, status)
            .await
            .expect("changed");
    }
    deliver(ctx).await;
    assert!(sent.last_to(NEW).is_none(), "asked before the change");
    assert_eq!(email(ctx, ann.id).await, "given@example.com");
}

#[corlith_db::test]
async fn an_erasure_takes_the_address_that_waits(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    let mut client = sign_in(&app, "ann").await;
    ask(&mut client, NEW).await;
    deliver(ctx).await;
    let token = token_to(&sent, NEW);
    // One more request, not run yet.
    ask(&mut client, "later@example.com").await;
    let operator = Actor::testing_operator();
    let found = plugin_personal::export(ctx, &operator, "ann@example.com")
        .await
        .expect("exports");
    assert_eq!(found.addresses.len(), 1);
    assert_eq!(found.addresses[0].address, NEW);
    let erased = plugin_personal::erase(ctx, &operator, "ann@example.com")
        .await
        .expect("erases");
    assert_eq!((erased.addresses, erased.jobs), (1, 1), "{erased:?}");
    unusable(&mut client, &token, "erased").await;
    sent.take();
    deliver(ctx).await;
    assert!(sent.last_to("later@example.com").is_none());
    assert_eq!(email(ctx, ann.id).await, "ann@example.com");
}

/// The audit log is the site's and an erasure leaves it: what a change by the account itself says
/// there is kept like what one by an administrator says.
#[corlith_db::test]
async fn an_erasure_leaves_both_kinds_of_change_in_the_audit_log(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    administered(ctx, ann.id, "given@example.com").await;
    let mut client = sign_in(&app, "ann").await;
    ask(&mut client, NEW).await;
    deliver(ctx).await;
    use_link(&mut client, &token_to(&sent, NEW)).await;
    assert_eq!(email(ctx, ann.id).await, NEW);
    let changes = async || {
        [
            records(ctx, "user.update").await,
            records(ctx, "user.address").await,
        ]
    };
    let before = changes().await;
    for change in &before {
        let named =
            change[0]["before"]["email"].is_string() && change[0]["after"]["email"].is_string();
        assert!(named, "{change:?}");
    }
    plugin_personal::erase(ctx, &Actor::testing_operator(), NEW)
        .await
        .expect("erases");
    assert_eq!(changes().await, before);
}

/// Eighty-second review BW1, by the pages: another account asks for the address over and over, and
/// its owner still confirms it, and has a reset link then.
#[corlith_db::test]
async fn attack_another_account_keeps_nobody_from_confirming_nor_from_a_reset(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    user(ctx, "bobby", &[]).await;
    administered(ctx, ann.id, "ann.lee@example.com").await;
    deliver(ctx).await;
    sent.take();
    let mut bob = sign_in(&app, "bobby").await;
    for _ in 0..4 {
        ask(&mut bob, "Ann.Lee@example.com").await;
        deliver(ctx).await;
    }
    assert_eq!(sent.take().len(), 3, "she is told, a few times");
    let mut hers = sign_in(&app, "ann").await;
    post(&mut hers, AGAIN, json!({})).await;
    deliver(ctx).await;
    let token = token_to(&sent, "ann.lee@example.com");
    let (done, _) = use_link(&mut hers, &token).await;
    assert_redirect(&done, 302, PAGE);
    sent.take();
    let forgot = json!({ "email": "ann.lee@example.com" });
    post(&mut visitor(&app).await, "/forgot-password", forgot).await;
    deliver(ctx).await;
    let reset = sent.last_to("ann.lee@example.com").expect("a reset link");
    assert!(reset.text.expect("text").contains("/reset-password?token="));
}

/// The page is for a person in a session: a token of the account, its own or an agent's, reads
/// neither its address there nor the one that waits.
#[corlith_db::test]
async fn a_token_does_not_read_what_waits(db: Db) {
    let transport = Arc::new(MemoryTransport::new());
    let app = app_with(db, |builder| {
        builder
            .mail_transport(transport)
            .settings(|settings| settings.api.enabled = true)
    })
    .await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let mut client = sign_in(&app, "root").await;
    ask(&mut client, NEW).await;
    deliver(ctx).await;
    let shown = client.inertia_get(PAGE).await.text();
    assert!(shown.contains(NEW));
    for token in tokens(ctx, root.id).await {
        let known = Request::get("/api/v1/me")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .expect("request");
        let mut program = TestClient::new(app.router());
        assert_eq!(
            program.send_without_xsrf(known).await.status,
            StatusCode::OK
        );
        let request = Request::get(PAGE)
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .expect("request");
        let answer = program.send_without_xsrf(request).await;
        assert_ne!(answer.status, StatusCode::OK);
        assert!(!answer.text().contains(NEW));
    }
}

/// An API token of account `id`, and one of an agent of it.
async fn tokens(ctx: &AppContext, id: Uuid) -> [String; 2] {
    let person = Actor::user(id).from_origin(Origin::testing(Bearer::Session, true));
    let scopes = || vec!["admin.access".to_owned()];
    let own = NewToken {
        owner: id,
        name: "own".to_owned(),
        scopes: Some(scopes()),
        expires_in_days: None,
    };
    let own = api_tokens::create(ctx, &person, own).await.expect("made");
    let helper = agents::NewAgent {
        name: "helper".to_owned(),
        owner: id,
        budgets: agents::Budgets::default(),
    };
    let helper = agents::create(ctx, &person, helper).await.expect("made");
    let token = agents::NewAgentToken {
        name: "worker".to_owned(),
        scopes: scopes(),
        expires_in_days: None,
    };
    let of_agent = agents::create_token(ctx, &person, helper.id, token).await;
    [own, of_agent.expect("made")].map(|made| made.token.expose().to_owned())
}

/// Eighty-second review BW5: the list of jobs leaves the key out as the page of one job does.
#[corlith_db::test]
async fn the_jobs_pages_show_no_key_of_a_request(db: Db) {
    let (app, _) = app_with_mail(db).await;
    admin(app.context()).await;
    user(app.context(), "ann", &[]).await;
    ask(&mut sign_in(&app, "ann").await, NEW).await;
    let mut root = sign_in(&app, "root").await;
    let list = page(&mut root, "/admin/jobs?state=pending", "Admin/Jobs/Index").await;
    let jobs = list.props["jobs"]["items"].as_array().expect("jobs");
    let request = jobs
        .iter()
        .find(|job| job["job_type"] == json!("mail.account_request"))
        .expect("the request");
    let path = format!("/admin/jobs/{}", request["id"].as_str().expect("id"));
    let one = page(&mut root, &path, "Admin/Jobs/Show").await;
    for job in jobs.iter().chain([&one.props["job"]]) {
        assert!(
            job["id"].is_string() && job.get("unique_key").is_none(),
            "{job}"
        );
    }
}

/// An account asks for update emails and withdraws that, for itself alone, and only while its
/// address is confirmed (eighty-third review BX3).
#[corlith_db::test]
async fn an_account_asks_for_update_emails_and_withdraws_that(db: Db) {
    let (app, _) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    let bob = user(ctx, "bob", &[]).await;
    let mut client = sign_in(&app, "ann").await;
    let updates = corlith_admin::address::UPDATES;
    let shown = page(&mut client, PAGE, "Auth/Address").await.props["updates"].clone();
    assert_eq!(shown, json!({ "wanted": false, "since": null }));

    let response = post(&mut client, updates, json!({ "updates_opt_in": true })).await;
    assert_redirect(&response, 302, PAGE);
    assert_eq!(response.header("cache-control"), Some("no-store"));
    assert_eq!(
        flash_after(&mut client, &response).await,
        [corlith_admin::address::updates_saved(true).to_string()]
    );
    let shown = page(&mut client, PAGE, "Auth/Address").await.props["updates"].clone();
    assert_eq!(shown["wanted"], json!(true));
    assert!(shown["since"].is_string(), "{shown}");
    assert!(!ctx.users.updates_opt_in(bob.id).await.expect("reads"));

    // With an address nobody confirmed it can withdraw, and not ask again.
    administered(ctx, ann.id, "elsewhere@example.com").await;
    let mut client = sign_in(&app, "ann").await;
    let response = post(&mut client, updates, json!({ "updates_opt_in": false })).await;
    assert_redirect(&response, 302, PAGE);
    let stored = ctx.users.updates_choice(ann.id).await.expect("reads");
    assert_eq!(stored, (false, None));
    post(&mut client, updates, json!({ "updates_opt_in": true })).await;
    assert!(!ctx.users.updates_opt_in(ann.id).await.expect("reads"));

    // Nobody without a session.
    let mut stranger = visitor(&app).await;
    let response = post(&mut stranger, updates, json!({ "updates_opt_in": true })).await;
    assert_redirect(&response, 302, "/login");
}

#[corlith_db::test]
async fn a_site_that_sends_no_mail_has_no_such_page(db: Db) {
    let app = app(db).await;
    user(app.context(), "ann", &[]).await;
    let mut client = sign_in(&app, "ann").await;
    for path in [PAGE, LINK] {
        let response = client.inertia_get(path).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    }
    for path in [PAGE, AGAIN, LINK] {
        let response = post(&mut client, path, json!({})).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "POST {path}");
    }
    let area = page(&mut client, "/account", "Site/Account").await;
    assert_eq!(area.props["address"], Value::Null);
}
