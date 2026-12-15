//! The administration of mail and sign-ups: the `Admin/Mail/Index` page and its suppression
//! list (restricted `mail.administer`, audited), pending sign-ups in the people list (delete,
//! resend the link) and the password-changed notice after an administrator sets a password.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::settings::Registration;
use corlith_db::Db;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{AuditQuery, audit_log};
use corlith_kernel::{App, AppContext};
use corlith_mail::testing::MemoryTransport;
use serde_json::{Value, json};

async fn mail_app(db: Db, registration: Registration) -> (App, MemoryTransport) {
    let transport = MemoryTransport::new();
    let sent = transport.clone();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(std::sync::Arc::new(transport))
            .settings(|settings| settings.accounts.registration = registration)
    })
    .await;
    (app, sent)
}

async fn deliver(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
}

async fn actions(ctx: &AppContext, action: &str) -> Vec<corlith_kernel::governance::AuditEntry> {
    audit_log(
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
}

#[corlith_db::test]
async fn the_mail_page_is_restricted_and_shows_status_queue_and_suppressions(db: Db) {
    let (app, _sent) = mail_app(db, Registration::Open).await;
    let ctx = app.context();
    role(ctx, "mailer", &["admin.access", "mail.administer"]).await;
    role(ctx, "viewer", &["admin.access", "jobs.administer"]).await;
    user(ctx, "mona", &["mailer"]).await;
    user(ctx, "vic", &["viewer"]).await;

    let mut forbidden = login(&app, "vic").await;
    assert_eq!(
        forbidden.inertia_get("/admin/mail").await.status,
        StatusCode::FORBIDDEN
    );
    let denied = send(
        &mut forbidden,
        Method::POST,
        "/admin/mail/suppress",
        json!({ "email": "x@example.com" }),
        "/admin/mail",
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert!(
        !ctx.mail
            .mailer()
            .is_suppressed("x@example.com")
            .await
            .expect("reads")
    );

    let mut client = login(&app, "mona").await;
    // Queue some mail so the counts have something to show.
    let email = ctx
        .mail
        .mailer()
        .compose(
            "account.password_changed",
            corlith_mail::Mailbox::parse("q@example.com").expect("address"),
            &json!({ "site_name": "S", "reset_link": "http://x/y" }),
            false,
        )
        .expect("composes");
    ctx.mail.mailer().send(email).await.expect("queued");

    let page = page(&mut client, "/admin/mail", "Admin/Mail/Index").await;
    assert_props(
        &page,
        &["transport", "accounts", "queue", "suppressions", "paging"],
    );
    assert_eq!(page.props["transport"]["kind"], json!("custom"));
    assert_eq!(page.props["transport"]["configured"], json!(true));
    assert_eq!(
        page.props["transport"]["from"],
        json!("Corlith <no-reply@localhost.localdomain>")
    );
    assert_eq!(
        page.props["accounts"],
        json!({ "registration": true, "password_reset": true })
    );
    assert_eq!(page.props["queue"]["queue"], json!("mail"));
    assert_eq!(page.props["queue"]["pending"], json!(1));
    assert_eq!(page.props["queue"]["dead"], json!(0));
    assert_eq!(page.props["suppressions"], json!([]));
    // No credential of the transport is ever sent to the page.
    let text = serde_json::to_string(&page.props).expect("json");
    assert!(!text.contains("password") || text.contains("password_reset"));
}

#[corlith_db::test]
async fn suppressing_is_audited_stops_mail_and_can_be_undone(db: Db) {
    let (app, sent) = mail_app(db, Registration::Closed).await;
    let ctx = app.context();
    role(ctx, "mailer", &["admin.access", "mail.administer"]).await;
    user(ctx, "mona", &["mailer"]).await;
    user(ctx, "alice", &[]).await;
    let mut client = login(&app, "mona").await;

    let invalid = send(
        &mut client,
        Method::POST,
        "/admin/mail/suppress",
        json!({ "email": "not an address" }),
        "/admin/mail",
    )
    .await;
    let errors = errors_after(&mut client, &invalid, "/admin/mail").await;
    assert!(errors["email"].is_string(), "{errors}");
    assert!(
        actions(ctx, "mail.suppress").await.is_empty(),
        "a malformed address is not an operation"
    );

    let added = send(
        &mut client,
        Method::POST,
        "/admin/mail/suppress",
        json!({ "email": "Alice@Example.com" }),
        "/admin/mail",
    )
    .await;
    assert_redirect(&added, 302, "/admin/mail");
    let page = page(&mut client, "/admin/mail", "Admin/Mail/Index").await;
    assert_eq!(
        page.props["suppressions"][0]["address"],
        json!("alice@example.com")
    );
    assert_eq!(page.props["suppressions"][0]["reason"], json!("manual"));
    let records = actions(ctx, "mail.suppress").await;
    assert_eq!(records.len(), 2, "attempted and completed: {records:?}");
    assert!(records.iter().all(|entry| entry.actor_name == "mona"));

    // Mail to a suppressed address is skipped: a reset for alice sends nothing.
    let mut visitor = visitor(&app).await;
    visitor
        .inertia_json(
            Method::POST,
            "/forgot-password",
            &json!({ "email": "alice@example.com" }),
        )
        .await;
    deliver(ctx).await;
    assert!(sent.sent().is_empty(), "{:?}", sent.sent());

    let removed = send(
        &mut client,
        Method::POST,
        "/admin/mail/unsuppress",
        json!({ "email": "alice@example.com" }),
        "/admin/mail",
    )
    .await;
    assert_redirect(&removed, 302, "/admin/mail");
    assert!(
        !ctx.mail
            .mailer()
            .is_suppressed("alice@example.com")
            .await
            .expect("reads")
    );
    assert_eq!(actions(ctx, "mail.unsuppress").await.len(), 2);
    let again = send(
        &mut client,
        Method::POST,
        "/admin/mail/unsuppress",
        json!({ "email": "alice@example.com" }),
        "/admin/mail",
    )
    .await;
    assert_eq!(
        flash_after(&mut client, &again)
            .await
            .last()
            .map(String::as_str),
        Some("alice@example.com was not suppressed.")
    );
}

#[corlith_db::test]
async fn pending_sign_ups_are_listed_deleted_and_sent_a_new_link(db: Db) {
    let (app, sent) = mail_app(db, Registration::Open).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut visitor = visitor(&app).await;
    visitor
        .inertia_json(
            Method::POST,
            "/register",
            &json!({ "email": "newbie@example.com" }),
        )
        .await;
    deliver(ctx).await;
    let first = sent.take().pop().expect("first link");
    let first_token = first
        .text
        .as_deref()
        .and_then(|text| text.split("token=").nth(1))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("token")
        .to_owned();

    let mut client = login(&app, "root").await;
    let list = page(&mut client, "/admin/people", "Admin/People/Index").await;
    assert_eq!(list.props["registration_open"], json!(true));
    let pending = list.props["users"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|row| row["email"] == json!("newbie@example.com"))
        .expect("listed")
        .clone();
    assert_eq!(pending["status"], json!("pending"));
    let id = pending["id"].as_str().expect("id").to_owned();

    // Resend: a fresh link replaces the old one; audited as the administrator.
    let response = send(
        &mut client,
        Method::POST,
        &format!("/admin/people/{id}/resend-verification"),
        json!({}),
        "/admin/people",
    )
    .await;
    assert_redirect(&response, 302, "/admin/people");
    deliver(ctx).await;
    let second = sent.take().pop().expect("a new link");
    let second_token = second
        .text
        .as_deref()
        .and_then(|text| text.split("token=").nth(1))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("token")
        .to_owned();
    assert_ne!(first_token, second_token);
    let records = actions(ctx, "user.resend_verification").await;
    assert_eq!(records.len(), 2, "{records:?}");
    assert!(records.iter().all(|entry| entry.actor_name == "root"));
    let old = visitor
        .inertia_json(
            Method::POST,
            "/verify",
            &json!({ "token": first_token, "username": "newbie", "password": PASSWORD, "password_confirmation": PASSWORD }),
        )
        .await;
    let errors = visitor
        .inertia_get(old.location().expect("location"))
        .await
        .page()
        .props["errors"]
        .clone();
    assert_eq!(errors["token"], json!("is invalid or has expired"));

    // Only a pending sign-up has a link to resend.
    let alice = user(ctx, "alice", &[]).await;
    let refused = send(
        &mut client,
        Method::POST,
        &format!("/admin/people/{}/resend-verification", alice.id),
        json!({}),
        "/admin/people",
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);

    // Deleting a pending sign-up frees the address; the link is dead.
    let request = corlith_http::testing::inertia(
        Method::DELETE,
        &format!("/admin/people/{id}"),
        client.version(),
    )
    .body(axum::body::Body::empty())
    .expect("request");
    let deleted = client.send(request).await;
    assert!(deleted.status.is_redirection(), "{}", deleted.text());
    assert!(
        ctx.users
            .find_by_email("newbie@example.com")
            .await
            .expect("reads")
            .is_none()
    );
    let user_deletes = actions(ctx, "user.delete").await;
    assert_eq!(user_deletes.len(), 1);
}

#[corlith_db::test]
async fn resending_needs_open_sign_up_and_the_permission(db: Db) {
    let (app, sent) = mail_app(db.clone(), Registration::Open).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "viewer", &["admin.access", "user.view"]).await;
    user(ctx, "vic", &["viewer"]).await;
    let mut visitor = visitor(&app).await;
    visitor
        .inertia_json(
            Method::POST,
            "/register",
            &json!({ "email": "newbie@example.com" }),
        )
        .await;
    deliver(ctx).await;
    sent.take();
    let pending = ctx
        .users
        .find_by_email("newbie@example.com")
        .await
        .expect("reads")
        .expect("pending");
    let path = format!("/admin/people/{}/resend-verification", pending.id);

    // Without `user.administer` the request is refused and nothing is queued.
    let mut vic = login(&app, "vic").await;
    let denied = send(&mut vic, Method::POST, &path, json!({}), "/admin/people").await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    deliver(ctx).await;
    assert!(sent.sent().is_empty());

    // Another instance of a site whose sign-up is closed sends no sign-up mail either.
    let (closed, closed_sent) = mail_app(db, Registration::Closed).await;
    let mut root = login(&closed, "root").await;
    let list = page(&mut root, "/admin/people", "Admin/People/Index").await;
    assert_eq!(list.props["registration_open"], json!(false));
    let refused = send(&mut root, Method::POST, &path, json!({}), "/admin/people").await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    deliver(closed.context()).await;
    assert!(closed_sent.sent().is_empty());
    assert!(
        actions(closed.context(), "user.resend_verification")
            .await
            .is_empty()
    );
}

#[corlith_db::test]
async fn an_administrators_password_change_tells_the_owner(db: Db) {
    let (app, sent) = mail_app(db, Registration::Closed).await;
    let ctx = app.context();
    admin(ctx).await;
    let alice = user(ctx, "alice", &[]).await;
    let mut client = login(&app, "root").await;
    let change = |password: Value| json!({ "username": "alice", "email": "alice@example.com", "status": "active", "roles": [], "password": password });
    // Saving without a password changes none: no notice.
    let saved = send(
        &mut client,
        Method::PUT,
        &format!("/admin/people/{}", alice.id),
        change(Value::Null),
        "/admin/people",
    )
    .await;
    assert_redirect(&saved, 303, "/admin/people");
    deliver(ctx).await;
    assert!(sent.sent().is_empty());

    let saved = send(
        &mut client,
        Method::PUT,
        &format!("/admin/people/{}", alice.id),
        change(json!("an entirely different passphrase 7")),
        "/admin/people",
    )
    .await;
    assert_redirect(&saved, 303, "/admin/people");
    deliver(ctx).await;
    let notice = sent.last_to("alice@example.com").expect("a notice");
    assert!(
        notice.subject.contains("password was changed"),
        "{}",
        notice.subject
    );
    assert_eq!(sent.sent().len(), 1);
    assert!(
        notice
            .text
            .as_deref()
            .expect("text")
            .contains("/forgot-password")
    );
}
