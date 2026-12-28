//! Two-step sign-in end to end, written exploit first: each `attack_…` test states an attack
//! and asserts it fails. Runs on every backend.
//!
//! The attacks: a pending sign-in (password right, second step not done) reaching a
//! protected page; replaying a used authenticator code; guessing codes past the throttle;
//! reusing a recovery code; a password reset skipping the second step or clearing its
//! failures; setting up or removing an authenticator without the password again; skipping
//! the setup a role requires; and using a pending sign-in or a setup from another browser.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{RecoveryCodes, Secret, time_step};
use corlith_core::settings::Registration;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{self, AuditQuery, audit_log};
use corlith_kernel::{App, AppContext};
use corlith_mail::testing::MemoryTransport;
use serde_json::{Value, json};
use uuid::Uuid;

const CODE_PAGE: &str = "/login/two-step";
const SETUP_PAGE: &str = "/login/two-step/setup";
const SECURITY: &str = "/admin/account/security";

/// The code of `secret` `offset` steps from now.
fn code(secret: &Secret, offset: i64) -> String {
    format!(
        "{:06}",
        secret.code_at(time_step(chrono::Utc::now()) + offset)
    )
}

/// Give `user` an authenticator directly (as the gate would), confirmed with the previous
/// step's code so that the current and next steps are still unused. Returns its secret and
/// recovery codes.
async fn enrol(ctx: &AppContext, user: Uuid) -> (Secret, RecoveryCodes) {
    let key = governance::two_step::two_step_key(ctx).await.expect("key");
    let witness = corlith_auth::testing::authorized();
    for _ in 0..3 {
        let setup = ctx
            .users
            .start_two_step(&witness, user, &key)
            .await
            .expect("setup started");
        // A step boundary between computing and checking the code makes it two steps old:
        // try again with a fresh one.
        if let Ok(codes) = ctx
            .users
            .confirm_two_step(
                &witness,
                user,
                &setup.binding,
                &code(&setup.secret, -1),
                &key,
            )
            .await
        {
            return (setup.secret, codes);
        }
    }
    panic!("could not enrol");
}

async fn post(client: &mut TestClient, path: &str, body: Value) -> TestResponse {
    client.inertia_json(Method::POST, path, &body).await
}

/// The password step of a sign-in.
async fn password(client: &mut TestClient, username: &str, password: &str) -> TestResponse {
    post(
        client,
        "/login",
        json!({ "identifier": username, "password": password }),
    )
    .await
}

/// The signed-in user of `client`'s session, as the shared `auth` prop says.
async fn signed_in(client: &mut TestClient) -> Value {
    client.inertia_get("/login").await.page().props["auth"]["user"].clone()
}

/// The `otp` error after a second step posted from `page`.
async fn otp_error(client: &mut TestClient, path: &str, otp: &str, page: &str) -> String {
    let response = send(client, Method::POST, path, json!({ "otp": otp }), page).await;
    let errors = errors_after(client, &response, page).await;
    errors["otp"].as_str().unwrap_or_default().to_owned()
}

async fn audited(ctx: &AppContext, action: &str) -> Vec<Value> {
    audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit")
    .entries
    .into_iter()
    .map(|entry| entry.summary)
    .collect()
}

// ---------------------------------------------------------------------------------------
// The pending sign-in.

#[corlith_db::test]
async fn attack_a_pending_sign_in_reaches_no_protected_page(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let (secret, _) = enrol(ctx, root.id).await;

    let mut client = visitor(&app).await;
    let before = client.cookie("corlith_session").map(str::to_owned);
    let response = password(&mut client, "root", PASSWORD).await;
    assert_redirect(&response, 302, CODE_PAGE);
    assert_ne!(
        client.cookie("corlith_session").map(str::to_owned),
        before,
        "the pending sign-in has a new session id"
    );

    // Signed in as nobody: every protected page asks for a login, the API sees no one.
    assert_eq!(signed_in(&mut client).await, Value::Null);
    for path in ["/admin", SECURITY, "/admin/people", "/admin/account/tokens"] {
        let response = client.inertia_get(path).await;
        assert_eq!(response.location(), Some("/login"), "{path}");
    }
    let me = client.get("/api/v1/me").await;
    assert_ne!(me.status, StatusCode::OK);
    // The security page's actions are refused as well.
    let begin = post(
        &mut client,
        "/admin/account/security/two-step",
        json!({ "password": PASSWORD }),
    )
    .await;
    assert_eq!(begin.location(), Some("/login"));

    let shown = page(&mut client, CODE_PAGE, "Auth/TwoStep").await;
    assert_props(&shown, &[]);
    let raw = client.inertia_get(CODE_PAGE).await;
    assert_eq!(raw.header("cache-control"), Some("no-store"));
    assert_eq!(raw.header("referrer-policy"), Some("no-referrer"));

    // The second step completes it, with another new session id.
    let pending_id = client.cookie("corlith_session").map(str::to_owned);
    let done = post(&mut client, CODE_PAGE, json!({ "otp": code(&secret, 0) })).await;
    // To the page the visitor was last sent away from.
    assert_redirect(&done, 302, "/admin/account/tokens");
    assert_ne!(
        client.cookie("corlith_session").map(str::to_owned),
        pending_id,
        "a new session id on completion"
    );
    assert_eq!(signed_in(&mut client).await["id"], json!(root.id));
    page(&mut client, "/admin", "Admin/Dashboard").await;
}

/// The listing builder's routes (built beside two-step sign-in) see a pending sign-in as the
/// anonymous visitor it is: a listing page, its feed and its web API read list only what
/// anonymous visitors may view, and the listing admin and its preview ask for a login.
#[corlith_db::test]
async fn attack_a_pending_sign_in_reads_listings_as_an_anonymous_visitor(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let (secret, _) = enrol(ctx, root.id).await;
    ctx.entity_access
        .create_subtype(
            &governance::Actor::testing_operator(),
            corlith_entity::Subtype::new(name("content"), name("story"), "Story"),
        )
        .await
        .expect("subtype");
    for (title, published) in [("Open story", true), ("Draft story", false)] {
        ctx.entities
            .create(
                corlith_entity::NewEntity::new(
                    name("content"),
                    name("story"),
                    corlith_entity::EntityData::new(title).published(published),
                ),
                corlith_entity::RevisionMeta::default(),
            )
            .await
            .expect("story");
    }
    let listing: corlith_listing::Listing = serde_json::from_value(json!({
        "name": "news",
        "label": "News",
        "entity_type": "content",
        "subtypes": ["story"],
        "sort": [{ "by": "title" }],
        "api": true,
        "page": { "path": "/news", "title": "News", "feed": "atom" },
    }))
    .expect("a listing");
    corlith_kernel::listings::save(ctx, &governance::Actor::testing_operator(), listing, true)
        .await
        .expect("saved");

    // Signed in, the administrator sees the draft.
    let mut signed = login_with_code(&app, "root", &code(&secret, 0)).await;
    let theirs = page(&mut signed, "/news", "Site/Listing").await;
    assert!(
        serde_json::to_string(&theirs.props)
            .expect("json")
            .contains("Draft story")
    );

    let mut client = visitor(&app).await;
    let response = password(&mut client, "root", PASSWORD).await;
    assert_redirect(&response, 302, CODE_PAGE);
    let shown = page(&mut client, "/news", "Site/Listing").await;
    let everything = serde_json::to_string(&shown.props).expect("json");
    assert!(everything.contains("Open story"), "{everything}");
    assert!(
        !everything.contains("Draft story"),
        "a pending sign-in listed what only its account may view"
    );
    assert_eq!(shown.props["auth"]["user"], Value::Null);
    for path in ["/news/feed", "/api/v1/listings/news/items"] {
        let response = client.get(path).await;
        assert_eq!(response.status, StatusCode::OK, "{path}");
        assert!(!response.text().contains("Draft story"), "{path}");
    }
    for path in [
        "/admin/listings",
        "/admin/listings/new",
        "/admin/listings/news",
    ] {
        let response = client.inertia_get(path).await;
        assert_eq!(response.location(), Some("/login"), "{path}");
    }
    let preview = post(
        &mut client,
        "/admin/listings/preview",
        json!({ "name": "news", "label": "News", "entity_type": "content", "subtypes": ["story"] }),
    )
    .await;
    assert_ne!(preview.status, StatusCode::OK, "{}", preview.text());
    assert!(!preview.text().contains("Draft story"));
}

#[corlith_db::test]
async fn accounts_without_an_authenticator_sign_in_as_before(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let bob = user(ctx, "bob", &[]).await;
    let mut client = visitor(&app).await;
    let response = password(&mut client, "bob", PASSWORD).await;
    assert_redirect(&response, 302, "/");
    assert_eq!(signed_in(&mut client).await["id"], json!(bob.id));
    // Without a pending sign-in the second-step pages send you to the login page.
    for path in [CODE_PAGE, SETUP_PAGE] {
        let mut fresh = visitor(&app).await;
        let response = fresh.inertia_get(path).await;
        assert_redirect(&response, 302, "/login");
        assert_eq!(
            flash_after(&mut fresh, &response).await,
            [corlith_kernel::two_step::SIGN_IN_AGAIN]
        );
    }
}

#[corlith_db::test]
async fn attack_a_pending_sign_in_is_bound_to_its_browser(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let (secret, _) = enrol(ctx, root.id).await;

    let mut victim = visitor(&app).await;
    assert_redirect(
        &password(&mut victim, "root", PASSWORD).await,
        302,
        CODE_PAGE,
    );
    // Another browser holding a right code but not the pending sign-in gets nowhere.
    let mut other = visitor(&app).await;
    let stolen = post(&mut other, CODE_PAGE, json!({ "otp": code(&secret, 0) })).await;
    assert_redirect(&stolen, 302, "/login");
    assert_eq!(signed_in(&mut other).await, Value::Null);
    // The attempt used nothing up: the code still works in the browser that started.
    let done = post(&mut victim, CODE_PAGE, json!({ "otp": code(&secret, 0) })).await;
    assert_redirect(&done, 302, "/admin");

    // Logging out of a pending sign-in, or cancelling it, ends it.
    let mut client = visitor(&app).await;
    password(&mut client, "root", PASSWORD).await;
    let cancelled = post(&mut client, "/login/two-step/cancel", json!({})).await;
    assert_redirect(&cancelled, 302, "/login");
    let after = post(&mut client, CODE_PAGE, json!({ "otp": code(&secret, 1) })).await;
    assert_redirect(&after, 302, "/login");
    assert_eq!(signed_in(&mut client).await, Value::Null);
}

#[corlith_db::test]
async fn signing_in_as_someone_else_ends_the_current_session_first(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    enrol(ctx, root.id).await;
    user(ctx, "bob", &[]).await;
    let mut client = login(&app, "bob").await;
    // Bob's session, copied (or planted) before root's password was typed in that browser.
    let mut copy = client.clone();
    let old = client.cookie("corlith_session").map(str::to_owned);
    assert_redirect(
        &password(&mut client, "root", PASSWORD).await,
        302,
        CODE_PAGE,
    );
    // Review 46 AM3: root's pending sign-in is not under the id bob's session had.
    assert_ne!(client.cookie("corlith_session").map(str::to_owned), old);
    assert_redirect(&copy.inertia_get(CODE_PAGE).await, 302, "/login");
    assert_eq!(
        signed_in(&mut client).await,
        Value::Null,
        "bob is signed out"
    );
    // Sixty-ninth review BJ9: what bob's tab asked for before the answer came takes nothing away
    // from the sign-in that is under way.
    let late = copy.get("/").await;
    assert_eq!(late.header_all("set-cookie"), Vec::<&str>::new());
}

// ---------------------------------------------------------------------------------------
// Codes.

#[corlith_db::test]
async fn attack_a_used_code_is_never_accepted_again(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let (secret, _) = enrol(ctx, root.id).await;
    let used = code(&secret, 0);

    let mut first = visitor(&app).await;
    password(&mut first, "root", PASSWORD).await;
    assert_redirect(
        &post(&mut first, CODE_PAGE, json!({ "otp": used })).await,
        302,
        "/admin",
    );

    // Replayed in another sign-in (the attacker saw it over a shoulder): refused.
    let mut second = visitor(&app).await;
    password(&mut second, "root", PASSWORD).await;
    assert_eq!(
        otp_error(&mut second, CODE_PAGE, &used, CODE_PAGE).await,
        corlith_auth::TWO_STEP_INVALID_CODE
    );
    // So is the code of the step before it, and the confirmation step's.
    assert_eq!(
        otp_error(&mut second, CODE_PAGE, &code(&secret, -1), CODE_PAGE).await,
        corlith_auth::TWO_STEP_INVALID_CODE
    );
    assert_eq!(signed_in(&mut second).await, Value::Null);
    // A later step still works.
    assert_redirect(
        &post(&mut second, CODE_PAGE, json!({ "otp": code(&secret, 1) })).await,
        302,
        "/admin",
    );
}

#[corlith_db::test]
async fn attack_guessing_codes_stops_at_the_throttle(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let (secret, _) = enrol(ctx, root.id).await;
    let right = code(&secret, 0);
    let wrong = if right == "000000" {
        "111111"
    } else {
        "000000"
    };

    let mut client = visitor(&app).await;
    password(&mut client, "root", PASSWORD).await;
    let limit = corlith_auth::ThrottleConfig::default().max_failures_per_identifier;
    for _ in 0..limit {
        assert_eq!(
            otp_error(&mut client, CODE_PAGE, wrong, CODE_PAGE).await,
            corlith_auth::TWO_STEP_INVALID_CODE
        );
    }
    // Past the budget even the right code is not checked.
    let refused = otp_error(&mut client, CODE_PAGE, &right, CODE_PAGE).await;
    assert!(refused.starts_with("Too many attempts"), "{refused}");
    assert_eq!(signed_in(&mut client).await, Value::Null);

    // A fresh sign-in (new pending state, new browser) does not reset the account's budget.
    let mut again = visitor(&app).await;
    password(&mut again, "root", PASSWORD).await;
    let refused = otp_error(&mut again, CODE_PAGE, &right, CODE_PAGE).await;
    assert!(refused.starts_with("Too many attempts"), "{refused}");
}

#[corlith_db::test]
async fn attack_a_recovery_code_works_once(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let (_, codes) = enrol(ctx, root.id).await;
    let shown = codes.shown();
    assert_eq!(shown.len(), corlith_auth::RECOVERY_CODE_COUNT);

    let mut client = visitor(&app).await;
    password(&mut client, "root", PASSWORD).await;
    // Typed loosely: lower case, spaces instead of hyphens.
    let typed = shown[0].to_lowercase().replace('-', " ");
    let done = post(&mut client, CODE_PAGE, json!({ "otp": typed })).await;
    assert_redirect(&done, 302, "/admin");
    let flash = flash_after(&mut client, &done).await;
    assert!(flash.iter().any(|m| m.contains("9 left")), "{flash:?}");
    assert_eq!(
        audited(ctx, governance::two_step::RECOVERY_CODE_USED.name()).await,
        [json!({ "left": 9 })]
    );

    let mut again = visitor(&app).await;
    password(&mut again, "root", PASSWORD).await;
    assert_eq!(
        otp_error(&mut again, CODE_PAGE, &shown[0], CODE_PAGE).await,
        corlith_auth::TWO_STEP_INVALID_CODE
    );
    assert_eq!(signed_in(&mut again).await, Value::Null);
    assert_eq!(
        ctx.users
            .two_step_status(root.id)
            .await
            .expect("status")
            .recovery_codes_left,
        9
    );
}

// ---------------------------------------------------------------------------------------
// Password reset.

#[corlith_db::test]
async fn attack_a_password_reset_skips_no_second_step(db: Db) {
    let transport = MemoryTransport::new();
    let sent = transport.clone();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(std::sync::Arc::new(transport))
            .settings(|settings| settings.accounts.registration = Registration::Closed)
    })
    .await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let (secret, _) = enrol(ctx, root.id).await;
    let right = code(&secret, 0);
    let wrong = if right == "000000" {
        "111111"
    } else {
        "000000"
    };

    // A pending sign-in from before the reset, and a used-up second-step budget.
    let mut before = visitor(&app).await;
    password(&mut before, "root", PASSWORD).await;
    let limit = corlith_auth::ThrottleConfig::default().max_failures_per_identifier;
    for _ in 0..limit {
        otp_error(&mut before, CODE_PAGE, wrong, CODE_PAGE).await;
    }

    // The attacker controls the mailbox and resets the password.
    let mut attacker = visitor(&app).await;
    post(
        &mut attacker,
        "/forgot-password",
        json!({ "email": "root@example.com" }),
    )
    .await;
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
    let mail = sent.take().pop().expect("a reset link");
    let text = mail.text.expect("text");
    let token = text
        .split("token=")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .expect("token")
        .to_owned();
    let new_password = "a brand new passphrase 42";
    let reset = post(
        &mut attacker,
        "/reset-password",
        json!({ "token": token, "password": new_password, "password_confirmation": new_password }),
    )
    .await;
    assert_redirect(&reset, 302, "/login");

    // The new password leads to the second step, not to a session.
    let response = password(&mut attacker, "root", new_password).await;
    assert_redirect(&response, 302, CODE_PAGE);
    assert_eq!(signed_in(&mut attacker).await, Value::Null);
    // The reset cleared the login failures, not the second step's.
    let refused = otp_error(&mut attacker, CODE_PAGE, &right, CODE_PAGE).await;
    assert!(refused.starts_with("Too many attempts"), "{refused}");
    // The pending sign-in from before the reset is void (the credential epoch moved).
    let stale = post(&mut before, CODE_PAGE, json!({ "otp": right })).await;
    assert_redirect(&stale, 302, "/login");
    // The authenticator is still in force.
    assert!(
        ctx.users
            .two_step_status(root.id)
            .await
            .expect("status")
            .enrolled()
    );
}

// ---------------------------------------------------------------------------------------
// The account's own security page.

/// The security page's forms are answered by the page itself, so the browser stays at the
/// address it posted to: a refused code goes back there (found by `frontend/e2e/two-step.spec.ts`,
/// which met a 405), and so does a reload. Each such address leads to the security page, which
/// shows the error and that a setup is in progress — never its secret again (fifteenth review
/// F4: the secret is in the response to the start alone).
#[corlith_db::test]
async fn the_way_back_from_a_refused_code_is_the_security_page(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    begin(&mut client).await;
    let posted = "/admin/account/security/two-step";
    let response = send(
        &mut client,
        Method::POST,
        "/admin/account/security/two-step/confirm",
        json!({ "password": PASSWORD, "otp": "000000" }),
        posted,
    )
    .await;
    assert_redirect(&response, 303, posted);
    for path in [
        posted,
        "/admin/account/security/two-step/confirm",
        "/admin/account/security/recovery-codes",
    ] {
        let back = client.inertia_get(path).await;
        assert_redirect(&back, 302, SECURITY);
    }
    let shown = page(&mut client, SECURITY, "Admin/Account/Security").await;
    assert_eq!(
        shown.props["errors"]["otp"],
        json!("This code is not valid.")
    );
    assert_eq!(
        shown.props["enrolment"],
        Value::Null,
        "F4: the secret is not shown again"
    );
    assert_eq!(shown.props["two_step"]["setup_in_progress"], json!(true));
}

/// Begin a setup on the security page; the enrolment the page shows.
async fn begin(client: &mut TestClient) -> Value {
    let response = post(
        client,
        "/admin/account/security/two-step",
        json!({ "password": PASSWORD }),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(response.header("cache-control"), Some("no-store"));
    response.page().props["enrolment"].clone()
}

fn secret_of(enrolment: &Value) -> Secret {
    let text = enrolment["secret"].as_str().expect("secret");
    Secret::from_bytes(&base32_decode(text))
}

fn base32_decode(text: &str) -> Vec<u8> {
    const ALPHABET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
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
    bytes
}

#[corlith_db::test]
async fn the_security_page_sets_up_replaces_and_removes_an_authenticator(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let mut client = login(&app, "root").await;
    let mut other_session = login(&app, "root").await;

    let shown = page(&mut client, SECURITY, "Admin/Account/Security").await;
    assert_props(
        &shown,
        &[
            "two_step",
            "enrolment",
            "recovery_codes",
            "address",
            "sessions",
            "preview_links",
        ],
    );
    assert_eq!(shown.props["two_step"]["enrolled"], json!(false));
    assert_eq!(shown.props["enrolment"], Value::Null);

    let enrolment = begin(&mut client).await;
    assert_keys(&enrolment, &["secret", "uri", "account", "issuer", "qr"]);
    assert!(
        enrolment["uri"]
            .as_str()
            .expect("uri")
            .starts_with("otpauth://totp/")
    );
    assert!(enrolment["qr"]["size"].as_u64().expect("size") >= 21);
    // Never shown again, not even to this browser (fifteenth review F4): it knows a setup
    // is in progress.
    let again = client.inertia_get(SECURITY).await.page();
    assert_eq!(again.props["enrolment"], Value::Null);
    assert_eq!(again.props["two_step"]["setup_in_progress"], json!(true));
    let secret = secret_of(&enrolment);
    let refused = send(
        &mut client,
        Method::POST,
        "/admin/account/security/two-step/confirm",
        json!({ "password": PASSWORD, "otp": "123" }),
        SECURITY,
    )
    .await;
    assert_eq!(
        errors_after(&mut client, &refused, SECURITY).await["otp"],
        json!(corlith_auth::TWO_STEP_INVALID_CODE)
    );

    let confirmed = post(
        &mut client,
        "/admin/account/security/two-step/confirm",
        json!({ "password": PASSWORD, "otp": code(&secret, 0) }),
    )
    .await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    let codes = confirmed.page().props["recovery_codes"].clone();
    assert_eq!(codes.as_array().expect("codes").len(), 10);
    // This browser stays signed in; the account's other session ended.
    assert_eq!(signed_in(&mut client).await["id"], json!(root.id));
    assert_eq!(signed_in(&mut other_session).await, Value::Null);
    // Never shown again.
    let after = client.inertia_get(SECURITY).await.page();
    assert_eq!(after.props["enrolment"], Value::Null);
    assert_eq!(after.props["recovery_codes"], Value::Null);
    assert_eq!(after.props["two_step"]["enrolled"], json!(true));
    assert_eq!(after.props["two_step"]["recovery_codes_left"], json!(10));
    assert!(
        !Value::Object(after.props.clone())
            .to_string()
            .contains(enrolment["secret"].as_str().expect("secret"))
    );

    // New recovery codes replace the old ones (the step-up now includes a second-step code,
    // fifteenth review F10: the next step's, the confirmation used this one).
    let replaced = post(
        &mut client,
        "/admin/account/security/recovery-codes",
        json!({ "password": PASSWORD, "otp": code(&secret, 1) }),
    )
    .await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.text());
    let new_codes = replaced.page().props["recovery_codes"].clone();
    assert_ne!(new_codes, codes);

    // Removal (with a recovery code as the second step): two-step sign-in is off, this
    // browser stays signed in.
    let recovery = new_codes[0].as_str().expect("a code").to_owned();
    let removed = send(
        &mut client,
        Method::DELETE,
        "/admin/account/security/two-step",
        json!({ "password": PASSWORD, "otp": recovery }),
        SECURITY,
    )
    .await;
    assert_redirect(&removed, 303, SECURITY);
    assert_eq!(signed_in(&mut client).await["id"], json!(root.id));
    assert!(
        !ctx.users
            .two_step_status(root.id)
            .await
            .expect("status")
            .enrolled()
    );
    for action in [
        "user.two_step.begin",
        "user.two_step.enrol",
        "user.two_step.recovery_codes",
        "user.two_step.remove",
    ] {
        assert_eq!(audited(ctx, action).await.len(), 1, "{action}");
    }
}

#[corlith_db::test]
async fn attack_setting_up_or_removing_without_the_password(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let mut client = login(&app, "root").await;

    // A stolen session, no password: nothing starts.
    for password in ["", "not the password"] {
        let response = send(
            &mut client,
            Method::POST,
            "/admin/account/security/two-step",
            json!({ "password": password }),
            SECURITY,
        )
        .await;
        let errors = errors_after(&mut client, &response, SECURITY).await;
        assert!(errors["password"].is_string(), "{errors}");
    }
    assert_eq!(
        client.inertia_get(SECURITY).await.page().props["enrolment"],
        Value::Null
    );
    assert!(audited(ctx, "user.two_step.begin").await.is_empty());

    // Enrolled: removing or replacing the codes without the password changes nothing.
    let (_, codes) = enrol(ctx, root.id).await;
    let mut client = login_with_code(&app, "root", &codes.shown()[0]).await;
    for (method, path) in [
        (Method::DELETE, "/admin/account/security/two-step"),
        (Method::POST, "/admin/account/security/recovery-codes"),
    ] {
        let response = send(
            &mut client,
            method,
            path,
            json!({ "password": "wrong" }),
            SECURITY,
        )
        .await;
        let errors = errors_after(&mut client, &response, SECURITY).await;
        assert!(errors["password"].is_string(), "{path}: {errors}");
    }
    let status = ctx.users.two_step_status(root.id).await.expect("status");
    assert!(status.enrolled());
    assert_eq!(
        status.recovery_codes_left, 9,
        "only the one used to sign in"
    );
}

/// A signed-in client of an enrolled account, with `recovery` as the second step.
async fn login_with_code(app: &App, username: &str, recovery: &str) -> TestClient {
    let mut client = visitor(app).await;
    assert_redirect(
        &password(&mut client, username, PASSWORD).await,
        302,
        CODE_PAGE,
    );
    let done = post(&mut client, CODE_PAGE, json!({ "otp": recovery })).await;
    assert_eq!(done.status, StatusCode::FOUND, "{}", done.text());
    client
}

#[corlith_db::test]
async fn attack_confirming_a_setup_from_another_browser(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let mut owner = login(&app, "root").await;
    let mut thief = login(&app, "root").await;
    let enrolment = begin(&mut owner).await;
    let secret = secret_of(&enrolment);
    // Another session of the same account neither sees the setup nor confirms it, even with
    // a right code.
    assert_eq!(
        thief.inertia_get(SECURITY).await.page().props["enrolment"],
        Value::Null
    );
    assert_eq!(
        otp_error(
            &mut thief,
            "/admin/account/security/two-step/confirm",
            &code(&secret, 0),
            SECURITY
        )
        .await,
        corlith_auth::TWO_STEP_NO_SETUP
    );
    assert!(
        !ctx.users
            .two_step_status(root.id)
            .await
            .expect("status")
            .enrolled()
    );
    // A cancelled setup cannot be confirmed either.
    let cancelled = post(
        &mut owner,
        "/admin/account/security/two-step/cancel",
        json!({}),
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::FOUND);
    assert_eq!(
        otp_error(
            &mut owner,
            "/admin/account/security/two-step/confirm",
            &code(&secret, 0),
            SECURITY
        )
        .await,
        corlith_auth::TWO_STEP_NO_SETUP
    );
}

// ---------------------------------------------------------------------------------------
// Roles that require two-step sign-in.

async fn require_for(ctx: &AppContext, role: &str) {
    governance::update_role_with(
        ctx,
        &governance::Actor::testing_operator(),
        role,
        corlith_auth::RoleUpdate::default(),
        Some(true),
    )
    .await
    .expect("role marked");
}

#[corlith_db::test]
async fn attack_skipping_the_setup_a_role_requires(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "editor", &["admin.access"]).await;
    let ed = user(ctx, "edna", &["editor"]).await;
    // A session from before the role was marked ends when it is marked.
    let mut old = login(&app, "edna").await;
    require_for(ctx, "editor").await;
    assert_eq!(signed_in(&mut old).await, Value::Null);
    assert!(ctx.users.two_step_required(ed.id).await.expect("required"));

    let mut client = visitor(&app).await;
    assert_redirect(
        &password(&mut client, "edna", PASSWORD).await,
        302,
        SETUP_PAGE,
    );
    // Nothing is reachable before the setup.
    assert_eq!(signed_in(&mut client).await, Value::Null);
    assert_eq!(
        client.inertia_get("/admin").await.location(),
        Some("/login")
    );
    // The pending setup is single-purpose: it is no pending code check.
    let wrong_door = post(&mut client, CODE_PAGE, json!({ "otp": "123456" })).await;
    assert_redirect(&wrong_door, 302, "/login");
    assert_eq!(signed_in(&mut client).await, Value::Null);

    // The password alone shows no secret: an enrolment code comes first (fifteenth review F2;
    // this site sends no mail, so the operator issues one).
    let mut client = visitor(&app).await;
    password(&mut client, "edna", PASSWORD).await;
    let setup = page(&mut client, SETUP_PAGE, "Auth/TwoStepSetup").await;
    assert_props(&setup, &["enrolment", "stage", "mailed"]);
    assert_eq!(setup.props["enrolment"], Value::Null);
    assert_eq!(setup.props["stage"], json!("proof"));
    let (_, issued) = governance::two_step::issue_enrolment_code(
        ctx,
        &governance::Actor::testing_operator(),
        ed.id,
        None,
        None,
    )
    .await
    .expect("issued");
    let proved = post(&mut client, SETUP_PAGE, json!({ "otp": issued.shown() })).await;
    assert_eq!(proved.status, StatusCode::OK, "{}", proved.text());
    let proved = proved.page();
    assert_eq!(proved.props["stage"], json!("setup"));
    let secret = secret_of(&proved.props["enrolment"]);
    assert_eq!(
        otp_error(&mut client, SETUP_PAGE, "000000x", SETUP_PAGE).await,
        corlith_auth::TWO_STEP_INVALID_CODE
    );
    let done = post(&mut client, SETUP_PAGE, json!({ "otp": code(&secret, 0) })).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    let codes_page = done.page();
    assert_eq!(codes_page.component, "Auth/TwoStepCodes");
    assert_eq!(codes_page.props["continue_url"], json!("/admin"));
    assert_eq!(
        codes_page.props["recovery_codes"]
            .as_array()
            .expect("codes")
            .len(),
        10
    );
    assert_eq!(signed_in(&mut client).await["id"], json!(ed.id));
    assert!(
        ctx.users
            .two_step_status(ed.id)
            .await
            .expect("status")
            .enrolled()
    );

    // Next time: the second step.
    let mut next = visitor(&app).await;
    assert_redirect(&password(&mut next, "edna", PASSWORD).await, 302, CODE_PAGE);

    // Removing it while the role requires it is refused (fifteenth review F2: it used to
    // sign the account out and send it back to a setup its password alone could start).
    let recovery = codes_page.props["recovery_codes"][0]
        .as_str()
        .expect("a code")
        .to_owned();
    let mut client = login_with_code(&app, "edna", &recovery).await;
    let second = codes_page.props["recovery_codes"][1]
        .as_str()
        .expect("a code")
        .to_owned();
    let removed = send(
        &mut client,
        Method::DELETE,
        "/admin/account/security/two-step",
        json!({ "password": PASSWORD, "otp": second }),
        SECURITY,
    )
    .await;
    let errors = errors_after(&mut client, &removed, SECURITY).await;
    assert_eq!(
        errors["otp"],
        json!(governance::two_step::REQUIRED_STAYS),
        "{errors}"
    );
    assert_eq!(signed_in(&mut client).await["id"], json!(ed.id));
    assert!(
        ctx.users
            .two_step_status(ed.id)
            .await
            .expect("status")
            .enrolled()
    );
}

#[corlith_db::test]
async fn role_requirements_follow_the_role_rules(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    role(ctx, "editor", &["admin.access"]).await;
    let mut client = login(&app, "root").await;
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/people/roles/editor",
        json!({ "label": "Editor", "position": 0, "is_admin": false, "two_step_required": true }),
        "/admin/people/roles/editor/edit",
    )
    .await;
    assert_redirect(&response, 303, "/admin/people/roles");
    let roles = page(&mut client, "/admin/people/roles", "Admin/People/Roles").await;
    let editor = roles.props["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .find(|row| row["name"] == "editor")
        .expect("editor")
        .clone();
    assert_eq!(editor["two_step_required"], json!(true));
    assert_eq!(
        audited(ctx, governance::two_step::ROLE_REQUIREMENT.name())
            .await
            .len(),
        1
    );
    // The anonymous role cannot be marked.
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/people/roles/anonymous",
        json!({ "label": "Anonymous user", "position": 0, "is_admin": false, "two_step_required": true }),
        "/admin/people/roles/anonymous/edit",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/admin/people/roles/anonymous/edit").await;
    assert!(errors["two_step_required"].is_string(), "{errors}");
    // A role administrator who is not an administrator cannot unmark the administrator role.
    require_for(ctx, "administrator").await;
    role(ctx, "manager", &["admin.access", "role.administer"]).await;
    user(ctx, "maria", &["manager"]).await;
    let mut maria = login(&app, "maria").await;
    let response = send(
        &mut maria,
        Method::PUT,
        "/admin/people/roles/administrator",
        json!({ "label": "Administrator", "position": 2, "is_admin": true, "two_step_required": false }),
        "/admin/people/roles",
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::FORBIDDEN,
        "{}",
        response.text()
    );
    assert!(
        ctx.users
            .two_step_required(root.id)
            .await
            .expect("required")
    );
}

// ---------------------------------------------------------------------------------------
// Resets by someone else.

#[corlith_db::test]
async fn resets_need_the_restricted_permission_the_takeover_rule_and_the_password(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    role(
        ctx,
        "support",
        &["admin.access", "user.administer", "user.view"],
    )
    .await;
    let sam = user(ctx, "sam", &["support"]).await;
    let bob = user(ctx, "bob", &[]).await;
    enrol(ctx, bob.id).await;
    enrol(ctx, root.id).await;
    let reset_path = |id: Uuid| format!("/admin/people/{id}/two-step/reset");

    // Without `user.two_step.reset`: refused.
    let mut support = login(&app, "sam").await;
    let edit = page(
        &mut support,
        &format!("/admin/people/{}/edit", bob.id),
        "Admin/People/Form",
    )
    .await;
    assert_eq!(edit.props["can_reset_two_step"], json!(false));
    assert_eq!(edit.props["user"]["two_step_enrolled"], json!(true));
    let refused = post(
        &mut support,
        &reset_path(bob.id),
        json!({ "password": PASSWORD }),
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    // With it (granted by an administrator): bob, yes; the administrator, no (takeover).
    governance::grant(
        ctx,
        &governance::Actor::testing_operator(),
        "support",
        corlith_auth::TWO_STEP_RESET,
        false,
    )
    .await
    .expect("granted");
    let mut support = login(&app, "sam").await;
    let wrong = send(
        &mut support,
        Method::POST,
        &reset_path(bob.id),
        json!({ "password": "wrong" }),
        &format!("/admin/people/{}/edit", bob.id),
    )
    .await;
    let errors = errors_after(
        &mut support,
        &wrong,
        &format!("/admin/people/{}/edit", bob.id),
    )
    .await;
    assert!(errors["password"].is_string(), "{errors}");
    assert!(
        ctx.users
            .two_step_status(bob.id)
            .await
            .expect("status")
            .enrolled()
    );
    let admin_reset = post(
        &mut support,
        &reset_path(root.id),
        json!({ "password": PASSWORD }),
    )
    .await;
    assert_eq!(admin_reset.status, StatusCode::FORBIDDEN);
    assert!(
        ctx.users
            .two_step_status(root.id)
            .await
            .expect("status")
            .enrolled()
    );

    let mut bob_session = login(&app, "root").await; // (an unrelated session stays)
    let done = post(
        &mut support,
        &reset_path(bob.id),
        json!({ "password": PASSWORD }),
    )
    .await;
    assert_redirect(&done, 302, &format!("/admin/people/{}/edit", bob.id));
    assert!(
        !ctx.users
            .two_step_status(bob.id)
            .await
            .expect("status")
            .enrolled()
    );
    let records = audit_log(
        ctx,
        &AuditQuery {
            action: Some(governance::two_step::RESET.name().to_owned()),
            limit: 5,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert_eq!(records.entries.len(), 1);
    assert_eq!(records.entries[0].actor_id, Some(sam.id.to_string()));
    let _ = signed_in(&mut bob_session).await;
    // Bob signs in with his password alone now.
    let mut client = visitor(&app).await;
    assert_redirect(&password(&mut client, "bob", PASSWORD).await, 302, "/");
}

/// The addresses told, of those mailed since the last call, that say `words`.
async fn told(ctx: &AppContext, sent: &MemoryTransport, words: &str) -> Vec<String> {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
    let mut told: Vec<String> = sent
        .take()
        .into_iter()
        .filter(|mail| mail.text.as_deref().unwrap_or_default().contains(words))
        .map(|mail| mail.to[0].address().to_owned())
        .collect();
    told.sort();
    told
}

/// Sixteenth review G30: whoever loses an authenticator to somebody else is told, whether their
/// account alone is reset or the site's two-step key.
#[corlith_db::test]
async fn g30_the_reset_of_two_step_sign_in_is_told(db: Db) {
    let transport = MemoryTransport::new();
    let sent = transport.clone();
    let app = app_with(db, |builder| {
        builder.mail_transport(std::sync::Arc::new(transport))
    })
    .await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let bob = user(ctx, "bob", &[]).await;
    let carol = user(ctx, "carol", &[]).await;
    let operator = governance::Actor::testing_operator();
    let account = "An administrator reset the two-step sign-in";
    let key = "two-step key was replaced";

    enrol(ctx, bob.id).await;
    for reset in [bob.id, carol.id] {
        governance::two_step::reset(ctx, &operator, reset, None, None)
            .await
            .expect("reset");
    }
    assert_eq!(
        told(ctx, &sent, account).await,
        ["bob@example.com"],
        "only who had an authenticator"
    );

    enrol(ctx, root.id).await;
    enrol(ctx, bob.id).await;
    governance::reset_site_key(ctx, &operator, governance::SiteKeyName::TwoStep)
        .await
        .expect("replaced");
    assert_eq!(
        told(ctx, &sent, key).await,
        ["bob@example.com", "root@example.com"]
    );

    // Another key takes nobody's authenticator, and a copy of a site tells nobody.
    enrol(ctx, bob.id).await;
    governance::reset_site_key(ctx, &operator, governance::SiteKeyName::ApiToken)
        .await
        .expect("replaced");
    governance::forget_site_keys(ctx, &operator)
        .await
        .expect("forgotten");
    assert!(told(ctx, &sent, key).await.is_empty());
}
