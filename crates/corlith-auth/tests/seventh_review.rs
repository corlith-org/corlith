//! Exploit tests for the seventh security review, auth side, on every backend.

mod common;

use std::net::{IpAddr, Ipv4Addr};

use common::{Harness, PASSWORD, SelfService};
use corlith_auth::{SelfServiceConfig, SignUp, TOKEN_BUSY, TOKEN_THROTTLED, TokenPurpose, testing};
use corlith_core::Error;
use corlith_db::Db;

const IP: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7)));

fn token_error<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Validation(errors)) => errors.get("token").join(" "),
        other => panic!("expected a token error, got {other:?}"),
    }
}

async fn signed_up(h: &Harness, email: &str) -> corlith_auth::SecretToken {
    h.users
        .request_registration(SignUp::new(email), IP)
        .await
        .expect("requests");
    h.notifier
        .token_for(email, TokenPurpose::VerifyEmail)
        .expect("verification sent")
}

/// X3 exploit: one valid token, redeemed by many requests at once, must cause at most one
/// password hash (each costs ~19 MiB with the default parameters).
#[corlith_db::test]
async fn x3_concurrent_redemptions_of_one_token_hash_at_most_once(db: Db) {
    // Budgets wide open, so only the claim can bound the hashing here.
    let config = SelfServiceConfig {
        max_redemptions_per_token: 1000,
        max_redemptions_per_ip: 1000,
        ..SelfServiceConfig::default()
    };
    let h = Harness::with_self_service(db, config).await;
    let token = signed_up(&h, "burst@example.com").await;
    let before = h.users.config().hashing.stats().hashes;
    let attempts: Vec<_> = (0..32)
        .map(|n| {
            let users = h.users.clone();
            let token = token.expose().to_owned();
            // Distinct clients, so only the per-token budget and the claim bound them.
            let ip = Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, n)));
            tokio::spawn(async move {
                users
                    .prepare_verification(&token, "burster", PASSWORD, ip)
                    .await
            })
        })
        .collect();
    // Every result (and so every claim) is held until all attempts are done, as concurrent
    // requests would hold theirs.
    let mut results = Vec::new();
    for attempt in attempts {
        results.push(attempt.await.expect("joins"));
    }
    let hashes = h.users.config().hashing.stats().hashes - before;
    assert!(
        hashes <= 1,
        "X3: {hashes} password hashes for concurrent redemptions of one token"
    );
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    for result in results.into_iter().filter(Result::is_err) {
        assert_eq!(token_error(result), TOKEN_BUSY);
    }
    // Once the claim is gone the holder can try again (the token is still unused).
    h.users
        .prepare_verification(token.expose(), "burster", PASSWORD, IP)
        .await
        .expect("the claim was released");
}

/// X3 exploit: redemption attempts are budgeted per client and per token before anything is
/// looked up or hashed, bogus tokens included.
#[corlith_db::test]
async fn x3_redemption_attempts_are_budgeted_before_hashing(db: Db) {
    let config = SelfServiceConfig {
        max_redemptions_per_token: 3,
        max_redemptions_per_ip: 5,
        ..SelfServiceConfig::default()
    };
    let h = Harness::with_self_service(db, config).await;
    let token = signed_up(&h, "budget@example.com").await;
    let before = h.users.config().hashing.stats().hashes;
    // Per client: well-formed tokens that do not exist use the client's budget up.
    for _ in 0..5 {
        let unknown = format!("{}.{}", uuid::Uuid::now_v7().simple(), "ab".repeat(32));
        token_error(h.users.prepare_reset(&unknown, PASSWORD, IP).await);
    }
    assert_eq!(
        token_error(
            h.users
                .prepare_verification(token.expose(), "budget", PASSWORD, IP)
                .await
        ),
        TOKEN_THROTTLED,
        "X3: the client's redemption budget was not enforced"
    );
    // Per token, across clients (a short password fails the policy, so nothing hashes).
    for n in 0..3_u8 {
        let ip = Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, n)));
        assert!(
            h.users
                .prepare_verification(token.expose(), "budget", "short", ip)
                .await
                .is_err()
        );
    }
    let fresh_client = Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 99)));
    assert_eq!(
        token_error(
            h.users
                .prepare_verification(token.expose(), "budget", PASSWORD, fresh_client)
                .await
        ),
        TOKEN_THROTTLED,
        "X3: the token's redemption budget was not enforced"
    );
    assert_eq!(
        h.users.config().hashing.stats().hashes,
        before,
        "nothing hashed"
    );
    // The raw redemption itself (under the gate) is unaffected by the budget.
    h.users
        .verify_email(&testing::authorized(), token.expose(), "budget", PASSWORD)
        .await
        .expect("the gate's redemption");
}
