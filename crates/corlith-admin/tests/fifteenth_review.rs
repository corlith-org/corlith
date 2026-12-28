//! Exploit tests for the fifteenth security review through HTTP, on every backend. Each test
//! states an attack the review describes and asserts that it fails; each failed against the
//! code the review read (`f1f3027`) and passes with its fix.

mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{RecoveryCodes, Secret, time_step};
use corlith_core::settings::Registration;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log};
use corlith_kernel::{App, AppContext};
use corlith_mail::testing::MemoryTransport;
use serde_json::{Value, json};
use uuid::Uuid;

const CODE_PAGE: &str = "/login/two-step";
const SETUP_PAGE: &str = "/login/two-step/setup";
const SECURITY: &str = "/admin/account/security";

// ---------------------------------------------------------------------------------------
// Helpers (as in `two_step.rs`).

/// The code of `secret` `offset` steps from now.
fn code(secret: &Secret, offset: i64) -> String {
    format!(
        "{:06}",
        secret.code_at(time_step(chrono::Utc::now()) + offset)
    )
}

/// A code of `secret` that is not its current one (nor its neighbours').
fn wrong(secret: &Secret) -> String {
    let taken: Vec<String> = (-1..=1).map(|offset| code(secret, offset)).collect();
    ["000000", "111111", "222222", "333333"]
        .into_iter()
        .find(|candidate| !taken.iter().any(|code| code == candidate))
        .unwrap_or("444444")
        .to_owned()
}

/// Give `user` an authenticator directly (as the gate would), confirmed with the previous
/// step's code so that the current and next steps are still unused.
async fn enrol(ctx: &AppContext, user: Uuid) -> (Secret, RecoveryCodes) {
    let key = governance::two_step::two_step_key(ctx).await.expect("key");
    let witness = corlith_auth::testing::authorized();
    for _ in 0..3 {
        let setup = ctx
            .users
            .start_two_step(&witness, user, &key)
            .await
            .expect("setup started");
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

async fn password(client: &mut TestClient, username: &str) -> TestResponse {
    post(
        client,
        "/login",
        json!({ "identifier": username, "password": PASSWORD }),
    )
    .await
}

async fn signed_in(client: &mut TestClient) -> Value {
    client.inertia_get("/login").await.page().props["auth"]["user"].clone()
}

async fn enrolled(ctx: &AppContext, user: Uuid) -> bool {
    ctx.users
        .two_step_status(user)
        .await
        .expect("status")
        .enrolled()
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

/// An application that delivers mail to the returned mailbox.
async fn with_mail(db: Db) -> (App, MemoryTransport) {
    let transport = MemoryTransport::new();
    let mailbox = transport.clone();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(Arc::new(transport))
            .settings(|settings| settings.accounts.registration = Registration::Closed)
    })
    .await;
    (app, mailbox)
}

/// The mail delivered since the last call (the mail jobs run first).
async fn delivered(ctx: &AppContext, mailbox: &MemoryTransport) -> Vec<corlith_mail::Email> {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
    mailbox.take()
}

/// The enrolment code in a mail's text (four hyphenated groups of four).
fn mailed_code(mail: &corlith_mail::Email) -> Option<String> {
    mail.text.as_deref()?.split_whitespace().find_map(|word| {
        let word = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        (word.len() == 19 && word.matches('-').count() == 3).then(|| word.to_owned())
    })
}

async fn mark(ctx: &AppContext, role: &str) {
    governance::update_role_with(
        ctx,
        &Actor::testing_operator(),
        role,
        corlith_auth::RoleUpdate::default(),
        Some(true),
    )
    .await
    .expect("role marked");
}

// ---------------------------------------------------------------------------------------
// F2: first-use enrolment by whoever knows the password.

/// F2: an administrator without an authenticator has a leaked password; another
/// administrator marks the administrator role. The attacker signed in first, read the setup
/// secret from `Auth/TwoStepSetup`, confirmed it and so captured the account. Now the
/// password alone shows no secret: an enrolment code mailed to the owner's confirmed address
/// comes first, and the owner (not the attacker) enrols with it.
#[corlith_db::test]
async fn attack_a_leaked_password_cannot_enrol_after_the_role_is_marked(db: Db) {
    let (app, mailbox) = with_mail(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let ada = user(ctx, "ada", &["administrator"]).await;
    mark(ctx, "administrator").await;

    let mut attacker = visitor(&app).await;
    assert_redirect(&password(&mut attacker, "ada").await, 302, SETUP_PAGE);
    let shown = page(&mut attacker, SETUP_PAGE, "Auth/TwoStepSetup").await;
    assert_eq!(
        shown.props["enrolment"],
        Value::Null,
        "F2: the password alone shows the setup secret"
    );
    assert_eq!(shown.props["stage"], json!("proof"));
    assert_eq!(shown.props["mailed"], json!(true));
    // The code went to the owner's mailbox, not to the attacker.
    let mails = delivered(ctx, &mailbox).await;
    assert_eq!(mails.len(), 1, "{mails:?}");
    assert_eq!(mails[0].to[0].address(), "ada@example.com");
    let leaked_to_owner = mailed_code(&mails[0]).expect("a code in the mail");
    assert!(
        !shown
            .props
            .values()
            .any(|value| value.to_string().contains(&leaked_to_owner))
    );
    // Guesses fail (and count against the second-step budget).
    let guess = post(
        &mut attacker,
        SETUP_PAGE,
        json!({ "otp": "ABCD-EFGH-JKLM-NPQR" }),
    )
    .await;
    assert_ne!(guess.status, StatusCode::OK, "{}", guess.text());
    assert!(!enrolled(ctx, ada.id).await);
    assert_eq!(signed_in(&mut attacker).await, Value::Null);

    // The owner signs in: the code in their mailbox is the one that counts (F18: no other one is
    // mailed, and none is made void), and the owner enrols with it.
    let mut owner = visitor(&app).await;
    assert_redirect(&password(&mut owner, "ada").await, 302, SETUP_PAGE);
    assert!(delivered(ctx, &mailbox).await.is_empty(), "no second code");
    let proved = post(&mut owner, SETUP_PAGE, json!({ "otp": leaked_to_owner })).await;
    assert_eq!(proved.status, StatusCode::OK, "{}", proved.text());
    let stale = post(&mut attacker, SETUP_PAGE, json!({ "otp": leaked_to_owner })).await;
    assert_ne!(stale.status, StatusCode::OK, "the code is used up");
    let proved = proved.page();
    assert_eq!(proved.props["stage"], json!("setup"));
    let secret = secret_of(&proved.props["enrolment"]);
    // The secret is in that one response: a reload does not show it (F4).
    let reload = page(&mut owner, SETUP_PAGE, "Auth/TwoStepSetup").await;
    assert_eq!(reload.props["enrolment"], Value::Null);
    assert_eq!(reload.props["stage"], json!("setup"));
    let done = post(&mut owner, SETUP_PAGE, json!({ "otp": code(&secret, 0) })).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    assert_eq!(done.page().component, "Auth/TwoStepCodes");
    assert!(enrolled(ctx, ada.id).await);
    assert_eq!(signed_in(&mut owner).await["id"], json!(ada.id));
    // Enrolment is mailed to the account (the notice of every two-step change).
    let mails = delivered(ctx, &mailbox).await;
    assert!(
        mails.iter().any(|mail| mail
            .text
            .as_deref()
            .is_some_and(|text| text.contains("turned on"))),
        "{mails:?}"
    );
    assert_eq!(
        audited(ctx, governance::two_step::ENROLMENT_CODE.name())
            .await
            .len(),
        1
    );
}

/// F18: whoever has the password signs in while the owner reads the mailed code or sets up the
/// authenticator. That made the owner's code void each time, and mailed another one. Now the code
/// that is under way stays, and so does the setup begun with it.
#[corlith_db::test]
async fn f18_another_sign_in_with_the_password_spoils_no_enrolment(db: Db) {
    let (app, mailbox) = with_mail(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &["administrator"]).await;
    mark(ctx, "administrator").await;

    let mut owner = visitor(&app).await;
    assert_redirect(&password(&mut owner, "ada").await, 302, SETUP_PAGE);
    let mails = delivered(ctx, &mailbox).await;
    let mailed = mailed_code(mails.last().expect("a mail")).expect("a code");

    let mut attacker = visitor(&app).await;
    assert_redirect(&password(&mut attacker, "ada").await, 302, SETUP_PAGE);
    assert!(delivered(ctx, &mailbox).await.is_empty(), "no second mail");
    let shown = page(&mut attacker, SETUP_PAGE, "Auth/TwoStepSetup").await;
    assert_eq!(shown.props["mailed"], json!(true), "it is in the mailbox");

    let proved = post(&mut owner, SETUP_PAGE, json!({ "otp": mailed })).await;
    assert_eq!(proved.status, StatusCode::OK, "{}", proved.text());
    let secret = secret_of(&proved.page().props["enrolment"]);

    // The code is used up, so the next sign-in is mailed a new one; the setup is the owner's still.
    let mut again = visitor(&app).await;
    assert_redirect(&password(&mut again, "ada").await, 302, SETUP_PAGE);
    assert_eq!(delivered(ctx, &mailbox).await.len(), 1);
    let done = post(&mut owner, SETUP_PAGE, json!({ "otp": code(&secret, 0) })).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    assert!(enrolled(ctx, ada.id).await);
}

/// F18, the other side of keeping the code: one whose mail was refused (the client asked for too
/// many) must not stay, or the owner's next sign-in would wait for a message that never comes.
#[corlith_db::test]
async fn f18_a_code_that_was_never_mailed_does_not_stay(db: Db) {
    let (app, mailbox) = with_mail(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &["administrator"]).await;
    mark(ctx, "administrator").await;
    // Every test client has one address: use up what it may have mailed.
    let mut refused = false;
    for _ in 0..200 {
        ctx.users
            .void_enrolment_codes(&corlith_auth::testing::authorized(), ada.id)
            .await
            .expect("void");
        let mut client = visitor(&app).await;
        assert_redirect(&password(&mut client, "ada").await, 302, SETUP_PAGE);
        let shown = page(&mut client, SETUP_PAGE, "Auth/TwoStepSetup").await;
        if shown.props["mailed"] == json!(false) {
            refused = true;
            break;
        }
    }
    assert!(refused, "the client's mail is limited");
    delivered(ctx, &mailbox).await;
    let source = ctx.users.enrolment_code_source(ada.id).await;
    assert_eq!(source.expect("reads"), None, "a code nobody was sent");
}

/// F18: the token of the forms changes with the session's id when the password is accepted, as it
/// does when the sign-in is complete: one planted or read before is worth nothing afterwards.
#[corlith_db::test]
async fn f18_the_pending_step_has_a_form_token_of_its_own(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    mark(ctx, "administrator").await;
    let mut client = visitor(&app).await;
    client.inertia_get("/login").await;
    let before = client.cookie("XSRF-TOKEN").expect("a token").to_owned();
    assert_redirect(&password(&mut client, "root").await, 302, SETUP_PAGE);
    let after = client.cookie("XSRF-TOKEN").expect("a token").to_owned();
    assert_ne!(after, before);
    // The browser goes on with the new one, and the old one is refused.
    let mut old = client.clone();
    old.set_cookie("XSRF-TOKEN", &before);
    let cancel = post(&mut old, "/login/two-step/cancel", json!({})).await;
    assert_eq!(cancel.status, StatusCode::FORBIDDEN, "{}", cancel.text());
    let cancel = post(&mut client, "/login/two-step/cancel", json!({})).await;
    assert_redirect(&cancel, 302, "/login");
}

/// F2 on a site that sends no mail: the sign-in asks for a code an administrator issued; an
/// issued code works once, and the password alone never reaches a secret.
#[corlith_db::test]
async fn without_mail_an_issued_enrolment_code_is_the_proof(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    mark(ctx, "administrator").await;
    let mut client = visitor(&app).await;
    assert_redirect(&password(&mut client, "root").await, 302, SETUP_PAGE);
    let shown = page(&mut client, SETUP_PAGE, "Auth/TwoStepSetup").await;
    assert_eq!(shown.props["mailed"], json!(false));
    assert_eq!(shown.props["enrolment"], Value::Null);
    let (_, issued) = governance::two_step::issue_enrolment_code(
        ctx,
        &Actor::testing_operator(),
        root.id,
        None,
        None,
    )
    .await
    .expect("issued");
    let proved = post(&mut client, SETUP_PAGE, json!({ "otp": issued.shown() })).await;
    assert_eq!(proved.status, StatusCode::OK, "{}", proved.text());
    assert!(proved.page().props["enrolment"]["secret"].is_string());
    // Used once: another sign-in cannot use it again.
    let mut other = visitor(&app).await;
    password(&mut other, "root").await;
    let again = post(&mut other, SETUP_PAGE, json!({ "otp": issued.shown() })).await;
    assert_ne!(again.status, StatusCode::OK);
    assert!(!enrolled(ctx, root.id).await);
}

// ---------------------------------------------------------------------------------------
// F4: the setup secret shown again; confirmation without the password.

/// F4: the victim starts a setup on the security page; an attacker holding a copy of the
/// session cookie read the secret from a `GET` of the page and confirmed it with no password,
/// taking the second factor and the recovery codes.
#[corlith_db::test]
async fn attack_a_copied_session_cannot_read_the_setup_secret(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let mut victim = login(&app, "root").await;
    let begun = post(
        &mut victim,
        "/admin/account/security/two-step",
        json!({ "password": PASSWORD }),
    )
    .await;
    assert_eq!(begun.status, StatusCode::OK, "{}", begun.text());
    let secret = secret_of(&begun.page().props["enrolment"]);

    let mut copy = TestClient::new(app.router());
    for name in ["corlith_session", "XSRF-TOKEN"] {
        let value = victim.cookie(name).expect("cookie").to_owned();
        copy.set_cookie(name, &value);
    }
    let shown = page(&mut copy, SECURITY, "Admin/Account/Security").await;
    assert_eq!(
        shown.props["enrolment"],
        Value::Null,
        "F4: a GET shows the setup secret again"
    );
    assert_eq!(shown.props["two_step"]["setup_in_progress"], json!(true));
    // Even with the right code (had it leaked another way), no password: refused.
    let confirmed = send(
        &mut copy,
        Method::POST,
        "/admin/account/security/two-step/confirm",
        json!({ "otp": code(&secret, 0) }),
        SECURITY,
    )
    .await;
    let errors = errors_after(&mut copy, &confirmed, SECURITY).await;
    assert!(errors["password"].is_string(), "{errors}");
    assert!(
        !enrolled(ctx, root.id).await,
        "F4: confirmed without the password"
    );
    // The owner, with the password, confirms.
    let mine = post(
        &mut victim,
        "/admin/account/security/two-step/confirm",
        json!({ "password": PASSWORD, "otp": code(&secret, 0) }),
    )
    .await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.text());
    assert!(enrolled(ctx, root.id).await);
}

// ---------------------------------------------------------------------------------------
// F5: secrets kept in the browser's history.

/// F5: the pages that carry a secret, recovery codes or a token's text ask Inertia to keep
/// them encrypted in history, and every sign-in and sign-out clears the history's key.
#[corlith_db::test]
async fn secret_pages_are_encrypted_in_history_and_cleared_at_sign_out(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    // Only signed in: `login` also confirms the account and follows that page, which would be
    // the first page after the sign-in.
    let mut client = sign_in(&app, "root").await;
    // The first page after the sign-in clears what an earlier visitor left.
    let first = client.inertia_get("/admin").await.page();
    assert!(first.clear_history, "a sign-in clears the history");
    let begun = post(
        &mut client,
        "/admin/account/security/two-step",
        json!({ "password": PASSWORD }),
    )
    .await;
    assert!(
        begun.page().encrypt_history,
        "F5: the secret is in plain history"
    );
    for path in [SECURITY, "/admin/account/tokens"] {
        let shown = client.inertia_get(path).await.page();
        assert!(shown.encrypt_history, "F5: {path}");
        assert!(!shown.clear_history, "{path}");
    }
    let out = post(&mut client, "/logout", json!({})).await;
    assert_eq!(out.status, StatusCode::FOUND, "{}", out.text());
    let after = client.inertia_get("/login").await.page();
    assert!(after.clear_history, "F5: sign-out leaves the history's key");
    assert!(!client.inertia_get("/login").await.page().clear_history);
}

// ---------------------------------------------------------------------------------------
// F8: second-step failures.

/// F8: wrong second steps after a correct password were neither audited nor told to the
/// owner, and an attacker with the password could guess authenticator codes at the window's
/// rate forever. Now each is audited, the owner is mailed at three and at the day's limit,
/// and past the limit only a recovery code signs in.
#[corlith_db::test]
async fn wrong_second_steps_are_audited_told_and_capped(db: Db) {
    let (app, mailbox) = with_mail(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let (secret, codes) = enrol(ctx, root.id).await;
    delivered(ctx, &mailbox).await;
    let attempts = |count: usize| async move {
        // Earlier failures of the day (outside this test's window of guesses).
        for _ in 0..count {
            ctx.db
                .execute(
                    &corlith_db::sea_query::Query::insert()
                        .into_table("login_attempts")
                        .columns(["id", "action", "identifier", "ip", "attempted_at"])
                        .values([
                            Uuid::now_v7().into(),
                            "two_step_day".into(),
                            format!("user:{}", root.id).into(),
                            Option::<String>::None.into(),
                            corlith_db::Timestamp::now().into(),
                        ])
                        .expect("values")
                        .to_owned(),
                )
                .await
                .expect("an earlier failure");
        }
    };
    attempts(2).await;
    let mut client = visitor(&app).await;
    password(&mut client, "root").await;
    let refused = send(
        &mut client,
        Method::POST,
        CODE_PAGE,
        json!({ "otp": wrong(&secret) }),
        CODE_PAGE,
    )
    .await;
    assert_eq!(
        errors_after(&mut client, &refused, CODE_PAGE).await["otp"],
        json!(corlith_auth::TWO_STEP_INVALID_CODE)
    );
    assert_eq!(
        audited(ctx, governance::two_step::FAILED.name()).await,
        [json!({ "failures_today": 3 })],
        "F8: a wrong second step is not audited"
    );
    let mails = delivered(ctx, &mailbox).await;
    assert!(
        mails.iter().any(|mail| mail
            .text
            .as_deref()
            .is_some_and(|text| text.contains("3 wrong two-step codes"))),
        "F8: the owner is not told: {mails:?}"
    );

    attempts(6).await;
    let refused = send(
        &mut client,
        Method::POST,
        CODE_PAGE,
        json!({ "otp": wrong(&secret) }),
        CODE_PAGE,
    )
    .await;
    errors_after(&mut client, &refused, CODE_PAGE).await;
    assert!(
        delivered(ctx, &mailbox).await.iter().any(|mail| mail
            .text
            .as_deref()
            .is_some_and(|text| text.contains("only with a recovery code"))),
        "the owner is told of the day's limit"
    );
    // Past the day's limit the right authenticator code is not even checked...
    let locked = send(
        &mut client,
        Method::POST,
        CODE_PAGE,
        json!({ "otp": code(&secret, 0) }),
        CODE_PAGE,
    )
    .await;
    assert_eq!(
        errors_after(&mut client, &locked, CODE_PAGE).await["otp"],
        json!(corlith_auth::TWO_STEP_AUTHENTICATOR_LOCKED),
        "F8: authenticator codes are still guessed past the day's limit"
    );
    assert_eq!(signed_in(&mut client).await, Value::Null);
    // ...but a recovery code still signs the owner in.
    let done = post(&mut client, CODE_PAGE, json!({ "otp": codes.shown()[0] })).await;
    assert_redirect(&done, 302, "/admin");
}

// ---------------------------------------------------------------------------------------
// F10: a session and the password change the second factor.

/// F10: with a live session and the password but no second factor, an attacker removed or
/// replaced the authenticator, made new recovery codes or an API token, and kept access.
#[corlith_db::test]
async fn attack_a_session_and_the_password_cannot_change_the_second_factor(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let (_, codes) = enrol(ctx, root.id).await;
    let mut client = visitor(&app).await;
    password(&mut client, "root").await;
    let signed = post(&mut client, CODE_PAGE, json!({ "otp": codes.shown()[0] })).await;
    assert_eq!(signed.status, StatusCode::FOUND);
    for (method, path, body) in [
        (
            Method::DELETE,
            "/admin/account/security/two-step",
            json!({ "password": PASSWORD }),
        ),
        (
            Method::POST,
            "/admin/account/security/two-step",
            json!({ "password": PASSWORD }),
        ),
        (
            Method::POST,
            "/admin/account/security/recovery-codes",
            json!({ "password": PASSWORD }),
        ),
        (
            Method::POST,
            "/admin/account/tokens",
            json!({ "name": "keep", "password": PASSWORD }),
        ),
    ] {
        let response = send(&mut client, method, path, body, SECURITY).await;
        let errors = errors_after(&mut client, &response, SECURITY).await;
        assert_eq!(
            errors["otp"],
            json!(governance::two_step::CODE_REQUIRED),
            "F10: {path} with the password alone: {errors}"
        );
    }
    assert!(enrolled(ctx, root.id).await);
    let status = ctx.users.two_step_status(root.id).await.expect("status");
    assert_eq!(
        status.recovery_codes_left, 9,
        "only the one used to sign in"
    );
    assert_eq!(
        governance::api_tokens::list(ctx, Some(root.id), 0, 10)
            .await
            .expect("tokens")
            .1,
        0
    );
    // With a recovery code as the second step, the owner makes a token.
    let made = post(
        &mut client,
        "/admin/account/tokens",
        json!({ "name": "mine", "password": PASSWORD, "otp": codes.shown()[1] }),
    )
    .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
}

// ---------------------------------------------------------------------------------------
// F11: a limited role administrator and the `authenticated` mark.

/// F11: a role administrator who is not an administrator could mark `authenticated` (ending
/// every un-enrolled administrator's session, F2's window site-wide) or unmark it.
#[corlith_db::test]
async fn attack_a_limited_actor_cannot_change_the_mark_administrators_follow(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    role(ctx, "manager", &["admin.access", "role.administer"]).await;
    role(ctx, "editor", &["admin.access"]).await;
    user(ctx, "maria", &["manager"]).await;
    // An administrator who also holds `editor`.
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            root.id,
            ["administrator", "editor"],
        )
        .await
        .expect("roles");
    let mut maria = login(&app, "maria").await;
    for (role, label, position) in [
        ("authenticated", "Authenticated user", 1),
        ("editor", "editor", 0),
    ] {
        let response = send(
            &mut maria,
            Method::PUT,
            &format!("/admin/people/roles/{role}"),
            json!({ "label": label, "position": position, "is_admin": false, "two_step_required": true }),
            "/admin/people/roles",
        )
        .await;
        assert_eq!(
            response.status,
            StatusCode::FORBIDDEN,
            "F11: {role}: {}",
            response.text()
        );
    }
    assert!(
        !ctx.users
            .two_step_required(root.id)
            .await
            .expect("required")
    );
    // A role no administrator holds stays hers to mark.
    role(ctx, "writer", &["admin.access"]).await;
    let response = send(
        &mut maria,
        Method::PUT,
        "/admin/people/roles/writer",
        json!({ "label": "writer", "position": 0, "is_admin": false, "two_step_required": true }),
        "/admin/people/roles",
    )
    .await;
    assert_redirect(&response, 303, "/admin/people/roles");
}

// ---------------------------------------------------------------------------------------
// Listings.

/// The `story` content type with a `topic` reference to the `topics` terms.
async fn stories(ctx: &AppContext) {
    corlith_kernel::terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "",
    )
    .await
    .expect("set");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            corlith_entity::Subtype::new(name("content"), name("story"), "Story").with_field(
                corlith_entity::FieldDefinition::new(
                    name("topic"),
                    "Topic",
                    name("entity_reference"),
                )
                .cardinality(corlith_entity::Cardinality::Unlimited)
                .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
            ),
        )
        .await
        .expect("subtype");
}

async fn item(
    ctx: &AppContext,
    entity_type: &str,
    subtype: &str,
    title: &str,
    published: bool,
    fields: Value,
) -> corlith_entity::Entity {
    let mut data = corlith_entity::EntityData::new(title).published(published);
    data.fields = fields.as_object().cloned().unwrap_or_default();
    ctx.entities
        .create(
            corlith_entity::NewEntity::new(name(entity_type), name(subtype), data),
            corlith_entity::RevisionMeta::default(),
        )
        .await
        .expect("created")
}

async fn define(
    ctx: &AppContext,
    listing: Value,
) -> corlith_core::Result<corlith_listing::Listing> {
    let listing: corlith_listing::Listing = serde_json::from_value(listing).expect("a listing");
    corlith_kernel::listings::save(ctx, &Actor::testing_operator(), listing, true).await
}

fn titles(page: &corlith_http::inertia::Page) -> Vec<String> {
    page.props["results"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["title"].as_str().expect("title").to_owned())
        .collect()
}

/// F1: while an access hook decides on single items, an anonymous visitor's `?page=49` (or a
/// forged API cursor) made one request read 500 rows from the start, each through the hooks,
/// to answer an empty page. Now a request checks at most `scan_budget` rows whatever it asks
/// for: a later page starts where the one before it stopped, through a sealed continuation a
/// visitor cannot forge.
#[corlith_db::test]
async fn attack_a_deep_page_cannot_make_a_request_scan_the_listing(db: Db) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    stories(ctx).await;
    // 120 stories; the hook hides all but every tenth.
    for n in 0..120 {
        let title = if n % 10 == 0 {
            format!("Open {n:03}")
        } else {
            format!("Hidden {n:03}")
        };
        item(ctx, "content", "story", &title, true, json!({})).await;
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    ctx.hooks.register(
        "entity.content.story.access",
        "probe",
        0,
        corlith_core::handler_fn(move |payload: Value| {
            let counted = Arc::clone(&counted);
            async move {
                counted.fetch_add(1, Ordering::SeqCst);
                let hidden = payload["entity"]["title"]
                    .as_str()
                    .is_some_and(|title| title.starts_with("Hidden"));
                Ok(json!({ "allowed": !hidden }))
            }
        }),
    );
    define(
        ctx,
        json!({
            "name": "news", "label": "News", "entity_type": "content", "subtypes": ["story"],
            "page_size": 10, "sort": [{ "by": "title" }], "api": true,
            "page": { "path": "/news", "title": "News" },
        }),
    )
    .await
    .expect("saved");
    let budget = corlith_kernel::listings::scan_budget(10);
    let mut anonymous = visitor(&app).await;

    // A deep page by number is the first page, at the budget's cost.
    calls.store(0, Ordering::SeqCst);
    let deep = page(&mut anonymous, "/news?page=49", "Site/Listing").await;
    let spent = calls.load(Ordering::SeqCst);
    assert!(spent <= budget, "F1: one request made {spent} hook calls");
    assert_eq!(deep.props["results"]["page"], json!(1));

    // Walking the pages by their continuations shows every visible story once, in order,
    // and no request goes over the budget.
    let mut seen = Vec::new();
    let mut path = "/news".to_owned();
    for _ in 0..20 {
        calls.store(0, Ordering::SeqCst);
        let shown = page(&mut anonymous, &path, "Site/Listing").await;
        assert!(calls.load(Ordering::SeqCst) <= budget, "{path}");
        seen.extend(titles(&shown));
        match shown.props["results"]["next"].as_str() {
            Some(next) => path = format!("/news?after={next}"),
            None => break,
        }
    }
    let expected: Vec<String> = (0..120)
        .step_by(10)
        .map(|n| format!("Open {n:03}"))
        .collect();
    assert_eq!(seen, expected);

    // A continuation cannot be forged, changed or used for other choices; the API refuses
    // one for the cost of a decryption, with no hook call.
    for forged in [
        "l1.00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff0011",
        "c1.eyJvIjo0OSwiZiI6IiJ9",
        "nonsense",
    ] {
        calls.store(0, Ordering::SeqCst);
        let response = anonymous
            .get(&format!("/api/v1/listings/news/items?cursor={forged}"))
            .await;
        assert_eq!(
            response.status.as_u16(),
            400,
            "{forged}: {}",
            response.text()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0, "{forged}");
        let shown = page(
            &mut anonymous,
            &format!("/news?after={forged}"),
            "Site/Listing",
        )
        .await;
        assert_eq!(shown.props["results"]["page"], json!(1), "{forged}");
    }
    let first = anonymous.get("/api/v1/listings/news/items").await.json();
    let next = first["next_cursor"].as_str().expect("a cursor").to_owned();
    let second = anonymous
        .get(&format!("/api/v1/listings/news/items?cursor={next}"))
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.text());
    // Bound to its viewer: a signed-in account cannot use an anonymous visitor's.
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let borrowed = root
        .get(&format!("/api/v1/listings/news/items?cursor={next}"))
        .await;
    assert_eq!(borrowed.status.as_u16(), 400);
}

/// F7: a listing's save checked only its exact page path, outside the paths' write lock, and
/// alias, redirect and generated-alias writers never asked about listings: a listing that took
/// an address parameter or a feed silently answered the aliases and redirects below it
/// (listings resolve first), and later ones kept landing there. Now its paths are claimed
/// under the lock and every writer counts the claims.
#[corlith_db::test]
async fn attack_a_listing_cannot_take_over_the_paths_below_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    corlith_kernel::paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "story",
        "blog/{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    let post = item(ctx, "content", "story", "Post", true, json!({})).await;
    assert_eq!(
        ctx.paths
            .alias_of("content", post.id)
            .await
            .expect("alias")
            .as_deref(),
        Some("/blog/post")
    );
    let listing = |path: &str, extra: Value| {
        let mut listing = json!({
            "name": "blog", "label": "Blog", "entity_type": "content", "subtypes": ["story"],
            "page": { "path": path, "title": "Blog" },
        });
        if let (Value::Object(target), Value::Object(extra)) = (&mut listing, extra) {
            target.extend(extra);
        }
        listing
    };
    // A parameter would answer `/blog/post`: refused.
    let refused = define(
        ctx,
        listing("/blog", json!({ "parameter": { "kind": "author" } })),
    )
    .await;
    let message = format!("{refused:?}");
    assert!(
        message.contains("address of an item"),
        "F7: a parameter took over /blog/post: {message}"
    );
    // A feed at `/blog/feed` over a redirect there: refused.
    corlith_kernel::paths::save_redirect(
        ctx,
        &Actor::testing_operator(),
        None,
        "/news/feed",
        "/",
        301,
    )
    .await
    .expect("redirect");
    let mut news = listing(
        "/news",
        json!({ "page": { "path": "/news", "title": "News", "feed": "atom" } }),
    );
    news["name"] = json!("news");
    let refused = define(ctx, news.clone()).await;
    assert!(
        format!("{refused:?}").contains("source of a redirect"),
        "F7: a feed took over a redirect: {refused:?}"
    );
    // Without the redirect it is saved; now the other writers refuse its paths.
    let redirect = ctx
        .paths
        .store()
        .redirect_at(corlith_paths::NO_LANGUAGE, "/news/feed")
        .await
        .expect("read")
        .expect("redirect");
    corlith_kernel::paths::delete_redirect(ctx, &Actor::testing_operator(), redirect.id)
        .await
        .expect("deleted");
    let mut topics = listing("/topics", json!({ "parameter": { "kind": "author" } }));
    topics["name"] = json!("topics");
    define(ctx, news).await.expect("news saved");
    define(ctx, topics).await.expect("topics saved");
    for source in ["/news", "/news/feed", "/topics/anything"] {
        let saved = corlith_kernel::paths::save_redirect(
            ctx,
            &Actor::testing_operator(),
            None,
            source,
            "/",
            301,
        )
        .await;
        assert!(saved.is_err(), "F7: a redirect at {source} was stored");
    }
    // A generated alias steps aside: `/topics/x` is a listing's.
    corlith_kernel::paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "story",
        "topics/{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    let x = item(ctx, "content", "story", "X", true, json!({})).await;
    let alias = ctx.paths.alias_of("content", x.id).await.expect("alias");
    assert_ne!(
        alias.as_deref(),
        Some("/topics/x"),
        "F7: a generated alias landed under a listing"
    );
    // A nested listing under one that takes a parameter: refused.
    let nested = define(
        ctx,
        json!({
            "name": "sports", "label": "Sports", "entity_type": "content", "subtypes": ["story"],
            "page": { "path": "/topics/sports", "title": "Sports" },
        }),
    )
    .await;
    assert!(
        format!("{nested:?}").contains("another listing"),
        "F7: {nested:?}"
    );
    // Deleting a listing frees its paths.
    corlith_kernel::listings::delete(ctx, &Actor::testing_operator(), "topics")
        .await
        .expect("deleted");
    corlith_kernel::paths::save_redirect(
        ctx,
        &Actor::testing_operator(),
        None,
        "/topics/anything",
        "/",
        301,
    )
    .await
    .expect("free again");
}

/// F12: a listing's address parameter was put unencoded into the internal address, so a
/// segment such as `%3C` made it unparseable: a 500 and an internal error in the log.
#[corlith_db::test]
async fn a_listing_segment_that_is_no_address_is_not_found(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    define(
        ctx,
        json!({
            "name": "people", "label": "People", "entity_type": "content", "subtypes": ["story"],
            "parameter": { "kind": "author" },
            "page": { "path": "/people", "title": "People" },
        }),
    )
    .await
    .expect("saved");
    let mut anonymous = visitor(&app).await;
    for path in ["/people/%3C", "/people/%60", "/people/%23top"] {
        let response = anonymous.get(path).await;
        assert_eq!(
            response.status,
            StatusCode::NOT_FOUND,
            "F12: {path}: {}",
            response.text()
        );
    }
    // An encoded `?` is first sent to its canonical spelling; it never becomes a query of the
    // internal address, nor an error.
    let response = anonymous.get("/people/%3Fx%3Dy").await;
    assert!(
        matches!(response.status.as_u16(), 301 | 404),
        "F12: {}",
        response.status
    );
}

/// F13: a visitor filter on a reference took any id, so `?topic=<a hidden term's id>` listed
/// the visible items that name it — an association the rendered pages hide. Now a hidden
/// item's id matches nothing, as an unknown id does.
#[corlith_db::test]
async fn attack_a_reference_filter_cannot_confirm_a_hidden_items_links(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    stories(ctx).await;
    let open = item(ctx, "term", "topics", "Open", true, json!({})).await;
    let secret = item(ctx, "term", "topics", "Secret merger", false, json!({})).await;
    item(
        ctx,
        "content",
        "story",
        "Quarterly report",
        true,
        json!({ "topic": [secret.id.to_string(), open.id.to_string()] }),
    )
    .await;
    item(ctx, "content", "story", "Other", true, json!({})).await;
    define(
        ctx,
        json!({
            "name": "news", "label": "News", "entity_type": "content", "subtypes": ["story"],
            "sort": [{ "by": "title" }], "api": true,
            "visitor_filters": [
                { "key": "topic", "label": "Topic", "on": "field", "field": "topic", "op": "eq" },
                { "key": "topics", "label": "Topics", "on": "field", "field": "topic", "op": "in" },
            ],
            "page": { "path": "/news", "title": "News" },
        }),
    )
    .await
    .expect("saved");
    let mut anonymous = visitor(&app).await;
    let unknown = titles(
        &page(
            &mut anonymous,
            &format!("/news?topic={}", Uuid::now_v7()),
            "Site/Listing",
        )
        .await,
    );
    assert!(unknown.is_empty());
    let hidden = titles(
        &page(
            &mut anonymous,
            &format!("/news?topic={}", secret.id),
            "Site/Listing",
        )
        .await,
    );
    assert_eq!(
        hidden, unknown,
        "F13: a hidden term's id lists what names it"
    );
    let both = titles(
        &page(
            &mut anonymous,
            &format!("/news?topics={},{}", secret.id, Uuid::now_v7()),
            "Site/Listing",
        )
        .await,
    );
    assert!(both.is_empty(), "F13: {both:?}");
    let api = anonymous
        .get(&format!("/api/v1/listings/news/items?topic={}", secret.id))
        .await
        .json();
    assert_eq!(api["items"], json!([]), "F13 through the API");
    // A visible term still filters.
    let visible = titles(
        &page(
            &mut anonymous,
            &format!("/news?topic={}", open.id),
            "Site/Listing",
        )
        .await,
    );
    assert_eq!(visible, ["Quarterly report"]);
    // An editor who may see the term gets its items.
    role(
        ctx,
        "editor",
        &[
            "admin.access",
            "term.view_unpublished",
            "content.view_published",
        ],
    )
    .await;
    user(ctx, "eddie", &["editor"]).await;
    let mut ed = login(&app, "eddie").await;
    let theirs = titles(
        &page(
            &mut ed,
            &format!("/news?topic={}", secret.id),
            "Site/Listing",
        )
        .await,
    );
    assert_eq!(theirs, ["Quarterly report"]);
}

/// F14: a configuration import checked the listings in the archive only, so a structure-only
/// importer could remove a field a stored listing uses; the listing then broke at runtime.
#[corlith_db::test]
async fn an_import_is_checked_against_the_listings_it_keeps(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    define(
        ctx,
        json!({
            "name": "news", "label": "News", "entity_type": "content", "subtypes": ["story"],
            "criteria": { "items": [{ "kind": "condition", "on": "field", "field": "topic", "op": "is_not_null" }] },
            "page": { "path": "/news", "title": "News" },
        }),
    )
    .await
    .expect("saved");
    role(ctx, "builder", &["admin.access", "structure.administer"]).await;
    let builder = user(ctx, "bea", &["builder"]).await;
    let mut subtype = ctx
        .config
        .get("subtype.content.story")
        .await
        .expect("read")
        .expect("the subtype");
    subtype["fields"] = json!([]);
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(
        dir.path().join("subtype.content.story.yml"),
        subtype.to_string(),
    )
    .expect("written");
    let documents =
        corlith_kernel::config_transfer::Documents::from_dir(dir.path()).expect("documents");
    let imported =
        governance::import_config(ctx, &Actor::unattended(builder.id), documents, false).await;
    let message = format!("{imported:?}");
    assert!(
        imported.is_err() && message.contains("listing.news"),
        "F14: the import removed a field a stored listing uses: {message}"
    );
}

/// F9: changing an unpublished translation's alias left an automatic redirect in its
/// language's slot, answered with a 301 to anyone who could see the original — confirming
/// the embargoed slug. Now a slot redirect answers only who may view that translation, and a
/// translation never published gets no alias (so leaves no redirect) at all (F20).
#[corlith_db::test]
async fn attack_a_slot_redirect_cannot_confirm_a_hidden_translations_slug(db: Db) {
    use corlith_kernel::EntityEdit;
    use corlith_kernel::language::{self, Direction, Language, LanguageSettings, translation};
    let app = app(db).await;
    let ctx = app.context();
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
    stories(ctx).await;
    corlith_kernel::paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "story",
        "{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    let root_user = admin(ctx).await;
    let root = ctx
        .access
        .principal_for(Some(root_user.id))
        .await
        .expect("principal");
    let edit = |title: &str, published: bool| EntityEdit {
        title: title.to_owned(),
        published,
        fields: serde_json::Map::new(),
    };
    let x = ctx
        .entity_access
        .create(&root, name("content"), name("story"), edit("About X", true))
        .await
        .expect("story");
    let fr = translation::add(ctx, &root, x.id, "fr", None, edit("Fusion secrete", false))
        .await
        .expect("translated");
    assert_eq!(
        ctx.paths
            .alias_of_in("content", x.id, "fr")
            .await
            .expect("alias"),
        None,
        "F20: a translation never published has an alias from its embargoed title"
    );
    // Published once and retitled (its old slug left as a redirect in its slot), then
    // unpublished: the old slug's redirect stays hidden. (A hidden translation's alias no longer
    // follows its title at all — twentieth review L2 — so it is retitled while published.)
    let stored = ctx.entities.get_raw(fr.id).await.expect("stored");
    translation::save(
        ctx,
        &root,
        fr.id,
        stored.revision_id,
        edit("Fusion secrete", true),
        false,
    )
    .await
    .expect("published");
    let stored = ctx.entities.get_raw(fr.id).await.expect("stored");
    translation::save(
        ctx,
        &root,
        fr.id,
        stored.revision_id,
        edit("Autre titre", true),
        false,
    )
    .await
    .expect("retitled");
    let stored = ctx.entities.get_raw(fr.id).await.expect("stored");
    translation::save(
        ctx,
        &root,
        fr.id,
        stored.revision_id,
        edit("Autre titre", false),
        false,
    )
    .await
    .expect("unpublished");
    assert_eq!(
        ctx.paths
            .alias_of_in("content", x.id, "fr")
            .await
            .expect("alias")
            .as_deref(),
        Some("/autre-titre")
    );
    let mut visitor = visitor(&app).await;
    let old = visitor.get("/fr/fusion-secrete").await;
    assert_eq!(
        old.status,
        StatusCode::NOT_FOUND,
        "F9: the old slug of a hidden translation answers {} {:?}",
        old.status,
        old.header("location")
    );
    assert_eq!(old.header("location"), None);
    // Published again, the old slug redirects for everyone.
    let stored = ctx.entities.get_raw(fr.id).await.expect("stored");
    translation::save(
        ctx,
        &root,
        fr.id,
        stored.revision_id,
        edit("Autre titre", true),
        false,
    )
    .await
    .expect("published");
    let moved = visitor.get("/fr/fusion-secrete").await;
    assert_eq!(
        moved.status,
        StatusCode::MOVED_PERMANENTLY,
        "{}",
        moved.text()
    );
}
