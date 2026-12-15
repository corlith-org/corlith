//! Exploit tests for the ninth security review, auth side (Z4), on every backend.

mod common;

use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use common::{Harness, SelfService};
use corlith_auth::testing::RecordingNotifier;
use corlith_auth::{
    AuthConfig, LoginOutcome, PasswordHashing, SelfServiceConfig, ThrottleConfig, UserService,
};
use corlith_db::Db;

/// One computation takes a noticeable time (well over the bounded wait below), and only one
/// runs at once.
fn slow_and_single() -> PasswordHashing {
    PasswordHashing::with_cost(64 * 1024, 24, 1)
        .expect("valid params")
        .with_concurrency(1)
        .with_max_wait(Duration::from_millis(100))
}

/// Hold the only hashing permit, with more of the flood always queued for it (what a flood
/// of logins does to every permit).
fn occupy(hashing: &PasswordHashing) -> Vec<tokio::task::JoinHandle<()>> {
    (0..4)
        .map(|_| {
            // The flood waits as long as it takes, so it is always queued ahead of the user.
            let hashing = hashing.clone().with_max_wait(Duration::from_secs(600));
            tokio::spawn(async move {
                loop {
                    let _ = hashing.hash("a long password to hash").await;
                }
            })
        })
        .collect()
}

const NEW_PASSWORD: &str = "a brand new passphrase for bob";

/// Z4: while a login flood keeps every hashing permit busy, a user redeems their reset link
/// more often than the token's budget allows, each attempt answered "busy". Once the flood
/// stops, the link must still redeem: attempts that never hashed count against nothing.
#[corlith_db::test]
async fn z4_busy_redemptions_do_not_use_up_the_tokens_budget(db: Db) {
    let h = Harness::new(db.clone()).await;
    let bob = h.user("bob").await;
    let hashing = slow_and_single();
    let notifier = RecordingNotifier::new();
    let config = SelfServiceConfig::default();
    let budget = config.max_redemptions_per_token;
    let users = UserService::new(
        db.clone(),
        AuthConfig {
            hashing: hashing.clone(),
            throttle: ThrottleConfig::default(),
        },
    )
    .with_self_service(config, Arc::new(notifier.clone()));
    let ip = Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 7, 7, 0, 0, 0, 1)));
    users
        .request_password_reset("bob@example.com", ip)
        .await
        .expect("requested");
    let notices = notifier.notices();
    let (_, token) = notices
        .last()
        .expect("a reset notice")
        .token()
        .expect("token");
    let token = token.expose().to_owned();

    let flood = occupy(&hashing);
    tokio::time::sleep(Duration::from_millis(30)).await;
    for attempt in 0..=budget {
        let busy = users.prepare_reset(&token, NEW_PASSWORD, ip).await;
        assert!(
            matches!(&busy, Err(error) if corlith_auth::is_hashing_busy(error)),
            "attempt {attempt} while hashing is busy: {busy:?}"
        );
    }
    for task in flood {
        task.abort();
        let _ = task.await;
    }
    // The computation already running finishes on the blocking pool.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let prepared = users.prepare_reset(&token, NEW_PASSWORD, ip).await;
    assert!(
        prepared.is_ok(),
        "Z4: after {} busy answers the link no longer redeems: {prepared:?}",
        budget + 1
    );
    let prepared = prepared.expect("prepared");
    users
        .reset_password_prepared(
            &corlith_auth::testing::authorized(),
            &token,
            NEW_PASSWORD,
            prepared,
        )
        .await
        .expect("reset");
    assert!(matches!(
        users
            .authenticate_detailed("bob", NEW_PASSWORD, ip)
            .await
            .expect("answered"),
        LoginOutcome::Success { user, .. } if user.id == bob.id
    ));
}

/// Client `n` (its own /64) of the one network 2001:db8:1::/48.
fn neighbour(n: u16) -> Option<IpAddr> {
    Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, n, 0, 0, 0, 1)))
}

/// Z4: the per-IP login budget counts a /64, so one /48 has 65,536 of them. Failures from
/// many /64s of one /48 must run into a budget of the network as a whole, while another
/// network still signs in.
#[corlith_db::test]
async fn z4_one_network_cannot_use_unbounded_login_budgets(db: Db) {
    let throttle = ThrottleConfig {
        max_failures_per_identifier: 1_000,
        max_failures_per_ip: 3,
        max_failures_per_network: 12,
        ..ThrottleConfig::default()
    };
    let h = Harness::with_throttle(db, throttle).await;
    h.user("alice").await;
    let mut throttled = 0;
    for n in 0..30_u16 {
        let outcome = h
            .users
            .authenticate_detailed(
                &format!("nobody{n}"),
                "wrong password entirely",
                neighbour(n),
            )
            .await
            .expect("answered");
        if matches!(outcome, LoginOutcome::Throttled { .. }) {
            throttled += 1;
        }
    }
    assert!(
        throttled >= 30 - 12,
        "Z4: {} failed logins from one /48 were checked",
        30 - throttled
    );
    // Another network is not affected.
    let elsewhere = Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 2, 1, 0, 0, 0, 1)));
    assert!(matches!(
        h.users
            .authenticate_detailed("alice", common::PASSWORD, elsewhere)
            .await
            .expect("answered"),
        LoginOutcome::Success { .. }
    ));
    // A success from the network itself is not a failure: it is not counted against it.
    let attempts = h.count("login_attempts", None).await;
    let _ = h
        .users
        .authenticate_detailed(
            "alice",
            common::PASSWORD,
            Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 3, 1, 0, 0, 0, 1))),
        )
        .await
        .expect("answered");
    assert_eq!(h.count("login_attempts", None).await, attempts);
}
