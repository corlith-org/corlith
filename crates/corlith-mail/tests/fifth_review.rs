//! Exploit tests for the fifth security review, mail side, on every backend.
//!
//! * **V6** — the global admission ceiling of a class (password resets) cannot be used up
//!   by one network (one /48), nor by many, so as to lock every user out: a legitimate
//!   user's first request per hour is always admitted and its mail is produced.

mod common;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use argon2::Params;
use common::{config, fixture, fixture_with};
use corlith_auth::{
    AuthConfig, NewUser, PasswordHashing, RequestOutcome, SelfServiceConfig, ThrottleConfig,
    UserService,
};
use corlith_db::Db;
use corlith_mail::{AccountLinks, AccountRequests, AdmissionLimits, MailNotifier};

fn auth_config() -> AuthConfig {
    AuthConfig {
        hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("cheap params"),
        throttle: ThrottleConfig::default(),
    }
}

/// The auth schema, with `alice@example.com` registered.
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

/// V6 exploit: 200 distinct /64s inside one /48 each send their full allowance of reset
/// requests. Together they must not use up the class's global ceiling: a reset request from an
/// unrelated address for a real account is still admitted and its mail produced.
#[corlith_db::test]
async fn v6_one_network_cannot_lock_everyone_out_of_password_resets(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    let limits = AdmissionLimits::default();
    for network in 0..200_u16 {
        let address = Ipv6Addr::new(0x2001, 0xdb8, 0x1, network, 0, 0, 0, 1);
        for request in 0..limits.per_client {
            users
                .request_password_reset(
                    &format!("victim{network}x{request}@victims.example"),
                    Some(IpAddr::V6(address)),
                )
                .await
                .expect("answered");
        }
    }
    let outcome = users
        .request_password_reset(
            "alice@example.com",
            Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7))),
        )
        .await
        .expect("answered");
    assert_eq!(
        outcome,
        RequestOutcome::Accepted,
        "V6: 200 /64s of one /48 used up the global ceiling and locked a real user out of resets"
    );
    assert!(
        reset_link_sent_to_alice(&f).await,
        "V6: the admitted request produced no reset mail"
    );
}

/// V6 exploit: when the global ceiling is reached anyway (many networks), a request is not
/// refused outright: a user's first reset request per hour is admitted and mailed, and a
/// second one in the same hour is not (a strict per-recipient allowance).
#[corlith_db::test]
async fn v6_a_reached_ceiling_still_admits_each_recipients_first_request(db: Db) {
    let mut settings = config();
    settings.admission = AdmissionLimits {
        per_client: 5,
        per_network: 10,
        global: 40,
        window: Duration::from_secs(3600),
    };
    let f = fixture_with(db.clone(), settings).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    // Many unrelated networks, one request each: far past the ceiling of 40.
    for n in 0..80_u32 {
        let address = Ipv4Addr::new(
            10,
            u8::try_from(n / 250).expect("small"),
            u8::try_from(n % 250).expect("small"),
            1,
        );
        users
            .request_password_reset(
                &format!("victim{n}@victims.example"),
                Some(IpAddr::V4(address)),
            )
            .await
            .expect("answered");
    }
    // The ceiling is reached: a second request for an address already asked about this hour
    // is not admitted, from any network.
    let repeated = users
        .request_password_reset(
            "victim79@victims.example",
            Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 9))),
        )
        .await
        .expect("answered");
    assert!(
        matches!(repeated, RequestOutcome::Throttled { .. }),
        "the ceiling was not reached: {repeated:?}"
    );
    let first = users
        .request_password_reset(
            "alice@example.com",
            Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7))),
        )
        .await
        .expect("answered");
    assert_eq!(
        first,
        RequestOutcome::Accepted,
        "V6: the reached ceiling refused a recipient's first request of the hour"
    );
    assert!(reset_link_sent_to_alice(&f).await);
    let second = users
        .request_password_reset(
            "alice@example.com",
            Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 8))),
        )
        .await
        .expect("answered");
    assert!(
        matches!(second, RequestOutcome::Throttled { .. }),
        "past the ceiling a recipient has one request per hour: {second:?}"
    );
}
