//! Exploit tests for the sixth security review, mail side, on every backend.
//!
//! * **W6** — the per-recipient allowance applies whichever admission bucket blocked: with every
//!   visitor behind one client key, a real user still gets a reset mail, and what waits past the
//!   buckets is bounded (by the overflow since the seventh review's X2) however many networks
//!   ask.

mod common;

use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use argon2::Params;
use common::{config, fixture, fixture_with};
use corlith_auth::{
    AuthConfig, NewUser, PasswordHashing, RequestOutcome, SelfServiceConfig, ThrottleConfig,
    UserService,
};
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, Func, Query};
use corlith_mail::{
    AccountLinks, AccountRequests, AdmissionLimits, MailNotifier, OVERFLOW_GROUP_PER_MINUTE,
    OVERFLOW_PER_MINUTE,
};

fn auth_config() -> AuthConfig {
    AuthConfig {
        hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("cheap params"),
        throttle: ThrottleConfig::default(),
    }
}

async fn with_alice(db: &Db) {
    db.migrate(corlith_auth::SCHEMA).await.expect("auth schema");
    UserService::new(db.clone(), auth_config())
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("alice", "alice@example.com", "correct horse battery staple"),
        )
        .await
        .expect("creates alice");
}

fn requests(f: &common::Fixture, db: &Db) -> AccountRequests {
    let users = UserService::new(db.clone(), auth_config())
        .with_self_service(SelfServiceConfig::default(), Arc::new(MailNotifier::new()));
    AccountRequests::new(
        f.mailer.clone(),
        f.mint
            .module("accounts", corlith_mail::grants())
            .expect("valid"),
        corlith_mail::testing::ungated_flows(users),
        "Example",
        AccountLinks::new("https://site.example"),
    )
    .expect("registers")
}

async fn reset_link_sent_to_alice(f: &common::Fixture) -> bool {
    f.runner.run_due().await.expect("runs");
    f.transport
        .last_to("alice@example.com")
        .is_some_and(|email| {
            email
                .text
                .unwrap_or_default()
                .contains("/account/reset?token=")
        })
}

async fn queued_jobs(db: &Db) -> i64 {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from("jobs")
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

/// W6 exploit: behind a proxy nobody configured, every visitor is one client. Twenty reset
/// requests for random addresses use that client's budget up; a real user's request from
/// the same client key must still be admitted and its mail produced.
#[corlith_db::test]
async fn w6_one_shared_client_key_cannot_lock_a_real_user_out_of_resets(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    let proxy = IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0x1, 1, 0, 0, 0, 1));
    let limits = AdmissionLimits::default();
    for n in 0..limits.per_client {
        users
            .request_password_reset(&format!("random{n}@victims.example"), Some(proxy))
            .await
            .expect("answered");
    }
    let outcome = users
        .request_password_reset("alice@example.com", Some(proxy))
        .await
        .expect("answered");
    assert_eq!(
        outcome,
        RequestOutcome::Accepted,
        "W6: with one shared client key a real user's reset request was throttled"
    );
    assert!(
        reset_link_sent_to_alice(&f).await,
        "W6: the admitted request produced no reset mail"
    );
    // The allowance is one request per address and hour.
    let again = users
        .request_password_reset("alice@example.com", Some(proxy))
        .await
        .expect("answered");
    assert!(
        matches!(again, RequestOutcome::Throttled { .. }),
        "{again:?}"
    );
}

/// W6 exploit: past the ceiling, requests from 10,000 distinct /48s for 10,000 distinct
/// addresses enqueue no more than the ceiling plus the overflow.
#[corlith_db::test]
async fn w6_past_the_ceiling_admissions_are_bounded_by_the_overflow(db: Db) {
    let mut settings = config();
    settings.admission = AdmissionLimits {
        per_client: 5,
        per_network: 10,
        global: 40,
        window: Duration::from_secs(3600),
    };
    let f = fixture_with(db.clone(), settings.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    let mut accepted = 0_u32;
    for n in 0..10_000_u32 {
        let address = Ipv6Addr::new(
            0x2001,
            0xdb8,
            u16::try_from(n).expect("fits"),
            1,
            0,
            0,
            0,
            1,
        );
        let outcome = users
            .request_password_reset(
                &format!("victim{n}@victims.example"),
                Some(IpAddr::V6(address)),
            )
            .await
            .expect("answered");
        if outcome == RequestOutcome::Accepted {
            accepted += 1;
        }
    }
    // Seventh review X2, eighth review Y1: past the ceiling, account requests wait as overflow
    // jobs, at most `OVERFLOW_PER_MINUTE` admitted per minute (all of this runs within one),
    // plus `OVERFLOW_GROUP_PER_MINUTE` for each prefix group sending (ninth review Z2; every
    // address here is in the one IPv6 /32 2001:db8::/32).
    let bound = settings.admission.global + OVERFLOW_PER_MINUTE + OVERFLOW_GROUP_PER_MINUTE;
    let jobs = queued_jobs(&db).await;
    assert!(
        accepted <= bound && jobs <= i64::from(bound),
        "W6: {accepted} requests were admitted and {jobs} jobs queued past a ceiling of {} \
         with an overflow of {OVERFLOW_PER_MINUTE}",
        settings.admission.global
    );
}
