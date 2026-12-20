//! Exploit tests for the seventh security review, account side of the kernel, on every backend:
//! the self-service writes go through the authority gate and are audited (X8), pending sign-ups
//! cannot be given roles (X4) and are pruned on a schedule whether or not sign-up is open
//! (X10), and a mistyped mail password is never echoed (X11).

use std::sync::Arc;

use corlith_auth::{SignUp, UserStatus};
use corlith_core::settings::{MailSection, Registration};
use corlith_core::{Error, Settings};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{self, Actor, AuditQuery, UserChange};
use corlith_kernel::{AppBuilder, AppContext, mail};
use corlith_mail::testing::MemoryTransport;
use serde_json::json;

async fn open_site(db: Db) -> corlith_kernel::App {
    AppBuilder::testing(db)
        .mail_transport(Arc::new(MemoryTransport::new()))
        .settings(|settings| settings.accounts.registration = Registration::Open)
        .build()
        .await
        .expect("builds")
}

async fn run_jobs(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
}

async fn audited(ctx: &AppContext, action: &str) -> usize {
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
    .len()
}

/// X8 exploit: a sign-up, a fresh link for it and a reset link are written by the mail worker's
/// jobs through the authority gate, each with an audit record; an address that leads nowhere
/// writes (and records) nothing.
#[corlith_db::test]
async fn x8_self_service_writes_are_audited_by_the_gate(db: Db) {
    let app = open_site(db).await;
    let ctx = app.context();
    let requests = ctx.mail.requests().expect("sign-up is open");
    requests
        .request_registration(SignUp::new("newbie@example.com"), None)
        .await
        .expect("answered");
    run_jobs(ctx).await;
    assert_eq!(
        audited(ctx, "user.sign_up").await,
        1,
        "X8: a self-made account appeared without an audit record"
    );
    let pending = ctx
        .users
        .find_by_email("newbie@example.com")
        .await
        .expect("reads")
        .expect("pending");
    assert_eq!(pending.status, UserStatus::Pending);
    requests
        .request_registration(SignUp::new("newbie@example.com"), None)
        .await
        .expect("answered");
    run_jobs(ctx).await;
    assert_eq!(audited(ctx, "user.verification_link").await, 1);

    ctx.users
        .create(
            &corlith_auth::testing::authorized(),
            corlith_auth::NewUser::new(
                "alice",
                "alice@example.com",
                "correct horse battery staple",
            ),
        )
        .await
        .expect("alice");
    requests
        .request_password_reset("alice@example.com", None)
        .await
        .expect("answered");
    requests
        .request_password_reset("nobody@example.com", None)
        .await
        .expect("answered");
    run_jobs(ctx).await;
    assert_eq!(audited(ctx, "user.reset_link").await, 1);
    // The audit chain still verifies with the new records in it.
    assert!(
        governance::verify_audit_chain(ctx)
            .await
            .expect("verifies")
            .intact
    );
}

/// X4 exploit: an administrator cannot give a pending sign-up roles (a stranger who knows the
/// address could otherwise ask for its link to be sent again, and whoever confirms it would
/// hold them).
#[corlith_db::test]
async fn x4_a_pending_sign_up_gets_no_roles(db: Db) {
    let app = open_site(db).await;
    let ctx = app.context();
    ctx.mail
        .requests()
        .expect("open")
        .request_registration(SignUp::new("newbie@example.com"), None)
        .await
        .expect("answered");
    run_jobs(ctx).await;
    let pending = ctx
        .users
        .find_by_email("newbie@example.com")
        .await
        .expect("reads")
        .expect("pending");
    let editor = governance::create_role(
        ctx,
        &Actor::testing_system(),
        corlith_auth::NewRole {
            name: "editor".to_owned(),
            label: "Editor".to_owned(),
            position: 0,
            is_admin: false,
        },
    )
    .await
    .expect("role");
    let change = UserChange {
        username: pending.username.clone(),
        email: pending.email.clone(),
        status: UserStatus::Pending,
        roles: vec![editor.name.clone()],
        password: None,
    };
    let error = governance::update_user(ctx, &Actor::testing_system(), pending.id, change, &[])
        .await
        .expect_err("X4: a pending sign-up was given roles");
    let Error::Validation(errors) = error else {
        panic!("expected a validation error, got {error:?}");
    };
    assert_eq!(errors.get("roles"), [governance::PENDING_NO_ROLES]);
    assert!(
        ctx.users
            .roles_of(pending.id)
            .await
            .expect("reads")
            .is_empty()
    );
}

/// X10 exploit: once sign-up is closed, the request path no longer prunes anything, so the
/// scheduled prune must remove sign-ups that are over (through the gate, audited).
#[corlith_db::test]
async fn x10_pending_sign_ups_are_pruned_after_sign_up_closes(db: Db) {
    let open = open_site(db.clone()).await;
    let ctx = open.context();
    ctx.mail
        .requests()
        .expect("open")
        .request_registration(SignUp::new("lingering@example.com"), None)
        .await
        .expect("answered");
    run_jobs(ctx).await;
    drop(open);

    let closed = AppBuilder::testing(db.clone())
        .mail_transport(Arc::new(MemoryTransport::new()))
        .build()
        .await
        .expect("builds");
    let ctx = closed.context();
    assert!(!ctx.mail.registration_open());
    let past =
        corlith_db::Timestamp::from_datetime(chrono::Utc::now() - chrono::TimeDelta::days(30))
            .expect("in range");
    db.execute(
        &Query::update()
            .table("users")
            .value("created_at", past)
            .and_where(Expr::col("email").eq("lingering@example.com"))
            .to_owned(),
    )
    .await
    .expect("ages");
    // The schedule's job, as the worker runs it.
    let pruned = governance::prune_sign_ups(ctx).await.expect("prunes");
    assert_eq!(
        pruned, 1,
        "X10: a pending sign-up outlived a closed sign-up"
    );
    assert!(
        ctx.users
            .find_by_email("lingering@example.com")
            .await
            .expect("reads")
            .is_none()
    );
    assert_eq!(audited(ctx, "user.sign_ups_pruned").await, 1);
    assert!(
        corlith_kernel::jobs::SCHEDULES
            .iter()
            .any(|(name, _, _)| *name == "kernel.mail_prune"),
        "the prune runs on a schedule"
    );
}

/// X11 exploit: a mail password of the wrong type (a number) must not be quoted in the
/// start-up error, nor any other value serde would quote.
#[test]
fn x11_a_mistyped_mail_password_is_never_echoed() {
    for mail in [
        json!({ "transport": "smtp", "host": "h", "password": 917_364_528_u64 }),
        json!({ "transport": "smtp", "host": "h", "password": ["s3cr3t-in-a-list"] }),
        json!({ "transport": "smtp", "host": "h", "port": "s3cr3t-in-the-port" }),
    ] {
        let settings = Settings {
            mail: serde_json::from_value::<MailSection>(mail).expect("section"),
            ..Settings::default()
        };
        let error = mail::mail_settings(&settings).expect_err("refused");
        let message = error.to_string();
        for secret in ["917364528", "s3cr3t"] {
            assert!(
                !message.contains(secret),
                "X11: the start-up error echoes a value: {message}"
            );
        }
        assert!(message.contains("mail"), "{message}");
    }
}
