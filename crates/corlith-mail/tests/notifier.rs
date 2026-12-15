//! Account requests with the real auth flows, on every backend: every request queues one
//! job; the job runs the flow and sends the notice at once, so its token appears only in
//! the sent body.

mod common;

use std::sync::Arc;

use argon2::Params;
use common::{fixture, payload};
use corlith_auth::{
    AuthConfig, NewUser, PasswordHashing, SelfServiceConfig, SignUp, ThrottleConfig, UserService,
};
use corlith_db::Db;
use corlith_jobs::JobFilter;
use corlith_mail::{AccountLinks, AccountRequests, MailNotifier};

async fn users(db: &Db) -> UserService {
    db.migrate(corlith_auth::SCHEMA).await.expect("auth schema");
    let config = AuthConfig {
        hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("cheap params"),
        throttle: ThrottleConfig::default(),
    };
    UserService::new(db.clone(), config)
        .with_self_service(SelfServiceConfig::default(), Arc::new(MailNotifier::new()))
}

fn token_in(text: &str) -> Option<String> {
    let (_, rest) = text.split_once("?token=")?;
    Some(
        rest.chars()
            .take_while(|c| c.is_ascii_hexdigit() || *c == '.')
            .collect(),
    )
}

#[corlith_db::test]
async fn account_notices_become_queued_mail(db: Db) {
    let f = fixture(db.clone()).await;
    let users = users(&db).await;
    let requests = AccountRequests::new(
        f.mailer.clone(),
        f.mint
            .module("accounts", corlith_mail::grants())
            .expect("valid"),
        corlith_mail::testing::ungated_flows(users.clone()),
        "Example",
        AccountLinks::new("https://site.example/"),
    )
    .expect("registers");
    assert!(format!("{requests:?}").contains("Example"));
    users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("alice", "alice@example.com", "correct horse battery staple"),
        )
        .await
        .expect("creates alice");

    // A new sign-up, a sign-up with a registered address, a reset for a known address and
    // one for an unknown address.
    requests
        .request_registration(SignUp::new("newbie@example.com"), None)
        .await
        .expect("accepted");
    requests
        .request_registration(SignUp::new("alice@example.com"), None)
        .await
        .expect("accepted");
    requests
        .request_password_reset("alice@example.com", None)
        .await
        .expect("accepted");
    requests
        .request_password_reset("nobody@example.com", None)
        .await
        .expect("accepted");

    // Every request returned with one job queued, the unknown address's too.
    assert!(f.transport.sent().is_empty());
    let queued = f.jobs.list(&JobFilter::default()).await.expect("lists");
    assert_eq!(queued.len(), 4, "one job per request");
    let ids: Vec<_> = queued.iter().map(|job| job.id).collect();
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 4);
    assert_eq!(
        f.transport.sent().len(),
        3,
        "the unknown address gets nothing"
    );
    assert!(f.transport.last_to("nobody@example.com").is_none());

    let verify = f
        .transport
        .last_to("newbie@example.com")
        .expect("verification");
    let body = verify.text.clone().expect("text body");
    assert!(
        body.contains("https://site.example/account/verify?token="),
        "{body}"
    );
    let token = token_in(&body).expect("token in the link");
    assert_eq!(token.len(), 97, "<id>.<secret>");
    assert!(
        verify
            .html
            .as_deref()
            .is_some_and(|html| html.contains(&token))
    );
    assert!(!verify.subject.contains(&token));
    assert_eq!(verify.subject, "Confirm your email address for Example");
    // The token really works; its holder chooses the username.
    users
        .verify_email(
            &corlith_auth::testing::authorized(),
            &token,
            "newbie",
            "another correct horse battery",
        )
        .await
        .expect("verifies");

    let reset = f.transport.last_to("alice@example.com").expect("reset");
    let reset_body = reset.text.clone().expect("text body");
    assert!(reset_body.contains("https://site.example/account/reset?token="));
    assert!(!reset.subject.contains("token"));
    let already = f
        .transport
        .sent()
        .into_iter()
        .find(|m| m.subject.starts_with("Sign-up attempt"))
        .expect("already registered");
    assert!(
        already
            .text
            .as_deref()
            .is_some_and(|t| t.contains("https://site.example/login"))
    );

    // No token survives in the queue or in what administrators see.
    for id in ids {
        assert_eq!(payload(&f.db, id).await, None, "erased once sent");
    }
    let listed = f.jobs.list(&JobFilter::default()).await.expect("lists");
    assert!(!format!("{listed:?}").contains(&token));
}
