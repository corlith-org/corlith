mod common;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use argon2::Params;
use common::{Harness, PASSWORD, SelfService, config};
use corlith_auth::{
    AuthConfig, LoginOutcome, PasswordHashing, SignUp, ThrottleConfig, UserService, UserStatus,
    UserUpdate,
};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};

const IP: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)));
const OTHER_IP: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2)));

fn unlimited() -> ThrottleConfig {
    ThrottleConfig {
        max_failures_per_identifier: 1_000,
        max_failures_per_ip: 1_000,
        ..ThrottleConfig::default()
    }
}

/// Failed logins counted against identifiers and addresses (the per-network rows, ninth
/// review Z4, are another `action` of the same table).
async fn failures(h: &Harness) -> i64 {
    h.count("login_attempts", Some(("action", "login"))).await
}

#[corlith_db::test]
async fn accepts_username_or_email_case_insensitively(db: Db) {
    let h = Harness::new(db).await;
    let bob = h.user("Bob").await;
    for identifier in ["Bob", "bob", " BOB ", "bob@example.com", "BOB@Example.COM"] {
        let user = h
            .users
            .authenticate(identifier, PASSWORD, IP)
            .await
            .expect("logs in");
        assert_eq!(user.id, bob.id);
        assert!(user.last_login_at.is_some());
    }
    let stored = h.users.get(bob.id).await.expect("gets");
    assert!(stored.last_login_at.is_some());
    assert_eq!(stored.updated_at, bob.updated_at, "login is not an edit");
}

#[corlith_db::test]
async fn failures_are_indistinguishable(db: Db) {
    let h = Harness::with_throttle(db, unlimited()).await;
    h.user("alice").await;
    let blocked = h.user("mallory").await;
    h.users
        .update(
            &corlith_auth::testing::authorized(),
            blocked.id,
            UserUpdate {
                status: Some(UserStatus::Blocked),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("blocks");

    let unknown = h.users.authenticate("nobody", PASSWORD, IP).await;
    let wrong = h.users.authenticate("alice", "wrong password!", IP).await;
    // A blocked account fails even with the right password.
    let blocked = h.users.authenticate("mallory", PASSWORD, IP).await;
    let outcomes: Vec<String> = [unknown, wrong, blocked]
        .into_iter()
        .map(|outcome| {
            let error = outcome.expect_err("must fail");
            assert!(matches!(error, Error::Unauthenticated));
            format!("{}|{}|{}", error, error.code(), error.status())
        })
        .collect();
    assert!(outcomes.iter().all(|o| o == &outcomes[0]), "{outcomes:?}");
    // All three count towards throttling alike.
    assert_eq!(failures(&h).await, 3);
}

#[corlith_db::test]
async fn locks_out_an_identifier_and_success_resets_it(db: Db) {
    let throttle = ThrottleConfig {
        max_failures_per_identifier: 3,
        max_failures_per_ip: 1_000,
        ..ThrottleConfig::default()
    };
    let h = Harness::with_throttle(db, throttle).await;
    h.user("alice").await;
    h.user("bob").await;

    // Two failures, then success clears the count.
    for _ in 0..2 {
        assert!(
            h.users
                .authenticate("alice", "nope nope nope", IP)
                .await
                .is_err()
        );
    }
    h.users
        .authenticate("alice", PASSWORD, IP)
        .await
        .expect("still allowed");
    assert_eq!(failures(&h).await, 0);

    // Three failures lock the identifier, even for the right password, from any IP...
    for _ in 0..3 {
        assert!(
            h.users
                .authenticate("alice", "nope nope nope", IP)
                .await
                .is_err()
        );
    }
    assert!(matches!(
        h.users.authenticate("alice", PASSWORD, OTHER_IP).await,
        Err(Error::Unauthenticated)
    ));
    // ...without recording further attempts (the lockout does not extend itself)...
    assert_eq!(failures(&h).await, 3);
    // ...case-insensitively...
    assert!(h.users.authenticate("ALICE", PASSWORD, IP).await.is_err());
    // ...but other accounts are unaffected.
    h.users
        .authenticate("bob", PASSWORD, IP)
        .await
        .expect("bob is fine");

    // Unknown identifiers lock out the same way (no enumeration through throttling).
    for _ in 0..3 {
        assert!(h.users.authenticate("ghost", PASSWORD, IP).await.is_err());
    }
    assert_eq!(
        h.count("login_attempts", Some(("identifier", "ghost")))
            .await,
        3
    );

    // Once the failures age out of the window, the account works again.
    h.age_attempts(960).await;
    h.users
        .authenticate("alice", PASSWORD, IP)
        .await
        .expect("lockout expired");
}

#[corlith_db::test]
async fn limits_failures_per_ip(db: Db) {
    let throttle = ThrottleConfig {
        max_failures_per_identifier: 1_000,
        max_failures_per_ip: 3,
        ..ThrottleConfig::default()
    };
    let h = Harness::with_throttle(db, throttle).await;
    h.user("alice").await;
    for name in ["a1", "a2", "a3"] {
        assert!(h.users.authenticate(name, PASSWORD, IP).await.is_err());
    }
    assert!(matches!(
        h.users.authenticate("alice", PASSWORD, IP).await,
        Err(Error::Unauthenticated)
    ));
    h.users
        .authenticate("alice", PASSWORD, OTHER_IP)
        .await
        .expect("other IPs are unaffected");
    // Without a known IP only the identifier limit applies.
    h.users
        .authenticate("alice", PASSWORD, None)
        .await
        .expect("no IP, no IP limit");
}

#[corlith_db::test]
async fn prunes_attempts_older_than_the_window(db: Db) {
    let h = Harness::with_throttle(db, unlimited()).await;
    assert!(h.users.authenticate("old", PASSWORD, IP).await.is_err());
    h.age_attempts(3600).await;
    assert!(h.users.authenticate("new", PASSWORD, IP).await.is_err());
    let identifiers: Vec<(String,)> =
        h.db.fetch_all(
            &Query::select()
                .column("identifier")
                .from("login_attempts")
                .and_where(Expr::col("action").eq("login"))
                .to_owned(),
        )
        .await
        .expect("lists");
    assert_eq!(identifiers, [("new".to_owned(),)]);
}

#[corlith_db::test]
async fn rehashes_outdated_hashes_on_login(db: Db) {
    let h = Harness::new(db.clone()).await;
    let bob = h.user("bob").await;
    let old_hash = h.stored_hash(&bob).await;
    assert!(old_hash.contains("m=8,t=1,p=1"), "{old_hash}");

    let stronger = UserService::new(
        db,
        AuthConfig {
            hashing: PasswordHashing::with_cost(Params::MIN_M_COST * 4, 2, 1).expect("valid"),
            ..config(ThrottleConfig::default())
        },
    );
    assert!(stronger.config().hashing.needs_rehash(&old_hash));

    // A failed login does not touch the hash.
    assert!(
        stronger
            .authenticate("bob", "wrong password", IP)
            .await
            .is_err()
    );
    assert_eq!(h.stored_hash(&bob).await, old_hash);

    stronger
        .authenticate("bob", PASSWORD, IP)
        .await
        .expect("logs in");
    let new_hash = h.stored_hash(&bob).await;
    assert_ne!(new_hash, old_hash);
    assert!(new_hash.contains("m=32,t=2,p=1"), "{new_hash}");
    assert!(!stronger.config().hashing.needs_rehash(&new_hash));

    // Logging in again keeps the now-current hash.
    stronger
        .authenticate("bob", PASSWORD, IP)
        .await
        .expect("logs in");
    assert_eq!(h.stored_hash(&bob).await, new_hash);
    // And the old, weaker configuration can still verify it (parameters live in the hash).
    h.users
        .authenticate("bob", PASSWORD, IP)
        .await
        .expect("verifies with the hash's own parameters");
}

#[corlith_db::test]
async fn throttle_window_is_configurable(db: Db) {
    let throttle = ThrottleConfig {
        max_failures_per_identifier: 1,
        max_failures_per_ip: 1_000,
        window: Duration::from_secs(60),
        ..ThrottleConfig::default()
    };
    let h = Harness::with_throttle(db, throttle).await;
    h.user("alice").await;
    assert!(
        h.users
            .authenticate("alice", "nope nope nope", IP)
            .await
            .is_err()
    );
    assert!(h.users.authenticate("alice", PASSWORD, IP).await.is_err());
    h.age_attempts(61).await;
    h.users
        .authenticate("alice", PASSWORD, IP)
        .await
        .expect("window passed");
}

fn limited(per_identifier: i64, per_ip: i64) -> ThrottleConfig {
    ThrottleConfig {
        max_failures_per_identifier: per_identifier,
        max_failures_per_ip: per_ip,
        ..ThrottleConfig::default()
    }
}

async fn detailed(h: &Harness, identifier: &str, password: &str) -> LoginOutcome {
    h.users
        .authenticate_detailed(identifier, password, IP)
        .await
        .expect("no storage error")
}

#[corlith_db::test]
async fn counts_failures_per_account_whichever_identifier_is_typed(db: Db) {
    let h = Harness::with_throttle(db, limited(4, 1_000)).await;
    h.user("alice").await;
    // Alternating username and email must not double the allowance.
    for identifier in ["alice", "alice@example.com", "ALICE", " Alice@Example.com "] {
        assert_eq!(
            detailed(&h, identifier, "wrong password!").await,
            LoginOutcome::Failed
        );
    }
    for identifier in ["alice", "alice@example.com"] {
        assert!(matches!(
            detailed(&h, identifier, PASSWORD).await,
            LoginOutcome::Throttled { .. }
        ));
    }
    assert_eq!(failures(&h).await, 4);

    // Identifiers that match nobody are normalised (trimmed, lowercased) into one bucket.
    for identifier in ["Ghost", " ghost", "GHOST ", "ghost"] {
        assert_eq!(
            detailed(&h, identifier, PASSWORD).await,
            LoginOutcome::Failed
        );
    }
    assert!(matches!(
        detailed(&h, "gHoSt", PASSWORD).await,
        LoginOutcome::Throttled { .. }
    ));
}

#[corlith_db::test]
async fn the_identifier_limit_holds_under_concurrent_attempts(db: Db) {
    let h = Harness::with_throttle(db, limited(3, 1_000)).await;
    h.user("alice").await;
    let mut attempts = tokio::task::JoinSet::new();
    for i in 0..24 {
        let users = h.users.clone();
        let identifier = if i % 2 == 0 {
            "alice"
        } else {
            "alice@example.com"
        };
        attempts.spawn(async move {
            users
                .authenticate_detailed(identifier, "wrong password!", IP)
                .await
                .expect("no storage error")
        });
    }
    let mut failed = 0;
    while let Some(outcome) = attempts.join_next().await {
        match outcome.expect("task completes") {
            LoginOutcome::Failed => failed += 1,
            LoginOutcome::Throttled { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    // At most the limit ever reached the password check, and only those were recorded.
    let stats = h.hashing_stats();
    assert!(failed <= 3, "{failed} attempts were checked");
    assert_eq!(stats.verifications, failed);
    assert_eq!(failures(&h).await, i64::try_from(failed).expect("small"));
    // Concurrency may refuse more than necessary (never fewer): whatever allowance is
    // left is exactly the limit minus what was checked, after which even the right
    // password is refused.
    let mut checked = failed;
    loop {
        match detailed(&h, "alice", "wrong password!").await {
            LoginOutcome::Failed => checked += 1,
            LoginOutcome::Throttled { .. } => break,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(checked, 3);
    assert!(matches!(
        detailed(&h, "alice", PASSWORD).await,
        LoginOutcome::Throttled { .. }
    ));
}

#[corlith_db::test]
async fn the_ip_limit_holds_under_concurrent_attempts(db: Db) {
    let h = Harness::with_throttle(db, limited(1_000, 4)).await;
    let mut attempts = tokio::task::JoinSet::new();
    for i in 0..20 {
        let users = h.users.clone();
        attempts.spawn(async move {
            users
                .authenticate_detailed(&format!("nobody{i}"), PASSWORD, IP)
                .await
                .expect("no storage error")
        });
    }
    let mut failed = 0u64;
    while let Some(outcome) = attempts.join_next().await {
        if outcome.expect("task completes") == LoginOutcome::Failed {
            failed += 1;
        }
    }
    assert!(failed <= 4, "{failed} attempts were checked");
    assert_eq!(h.hashing_stats().dummy_verifications, failed);
}

#[corlith_db::test]
async fn throttling_is_reported_with_a_retry_delay_without_revealing_accounts(db: Db) {
    let throttle = ThrottleConfig {
        window: Duration::from_secs(600),
        ..limited(2, 1_000)
    };
    let h = Harness::with_throttle(db, throttle).await;
    let alice = h.user("alice").await;

    let LoginOutcome::Success {
        user,
        credential_epoch,
    } = detailed(&h, "alice", PASSWORD).await
    else {
        panic!("expected success");
    };
    assert_eq!(user.id, alice.id);
    assert_eq!(
        credential_epoch,
        h.users.credential_epoch(alice.id).await.expect("epoch")
    );

    // A known and an unknown identifier go through exactly the same sequence.
    for identifier in ["alice", "nobody"] {
        for _ in 0..2 {
            assert_eq!(
                detailed(&h, identifier, "wrong password!").await,
                LoginOutcome::Failed
            );
        }
        let LoginOutcome::Throttled { retry_after } = detailed(&h, identifier, PASSWORD).await
        else {
            panic!("expected throttling for {identifier}");
        };
        assert!(
            retry_after > Duration::from_secs(590) && retry_after <= Duration::from_secs(600),
            "{retry_after:?}"
        );
        assert_eq!(retry_after.subsec_nanos(), 0, "whole seconds");
        // The plain API keeps its uniform error.
        assert!(matches!(
            h.users.authenticate(identifier, PASSWORD, IP).await,
            Err(Error::Unauthenticated)
        ));
    }

    // The delay counts down from the failure that has to age out.
    h.age_attempts(500).await;
    let LoginOutcome::Throttled { retry_after } = detailed(&h, "alice", PASSWORD).await else {
        panic!("still throttled");
    };
    assert!(retry_after <= Duration::from_secs(100), "{retry_after:?}");
}

#[corlith_db::test]
async fn per_ip_throttling_reports_the_ip_delay(db: Db) {
    let throttle = ThrottleConfig {
        window: Duration::from_secs(300),
        ..limited(1_000, 2)
    };
    let h = Harness::with_throttle(db, throttle).await;
    h.user("alice").await;
    for name in ["x1", "x2"] {
        assert_eq!(detailed(&h, name, PASSWORD).await, LoginOutcome::Failed);
    }
    let LoginOutcome::Throttled { retry_after } = detailed(&h, "alice", PASSWORD).await else {
        panic!("ip throttled");
    };
    assert!(retry_after > Duration::from_secs(290), "{retry_after:?}");
}

#[corlith_db::test]
async fn every_failure_costs_exactly_one_argon2_computation(db: Db) {
    let h = Harness::with_throttle(db, unlimited()).await;
    h.user("alice").await;
    let blocked = h.user("mallory").await;
    h.users
        .update(
            &corlith_auth::testing::authorized(),
            blocked.id,
            UserUpdate {
                status: Some(UserStatus::Blocked),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("blocks");
    h.users
        .request_registration(SignUp::new("pending@example.com"), IP)
        .await
        .expect("requests");

    let cases = [
        // (identifier, password, real verification?)
        ("nobody", PASSWORD, false),
        ("alice", "wrong password!", true),
        ("mallory", PASSWORD, true),
        // A pending sign-up has no password yet: a dummy computation stands in.
        ("pending@example.com", PASSWORD, false),
    ];
    for (identifier, password, real) in cases {
        let before = h.hashing_stats();
        assert_eq!(
            detailed(&h, identifier, password).await,
            LoginOutcome::Failed
        );
        let after = h.hashing_stats();
        let verifications = after.verifications - before.verifications;
        let dummies = after.dummy_verifications - before.dummy_verifications;
        assert_eq!(verifications + dummies, 1, "{identifier}");
        assert_eq!(verifications == 1, real, "{identifier}");
        assert_eq!(after.hashes, before.hashes, "{identifier}");
    }
}

#[corlith_db::test]
async fn unverified_accounts_cannot_log_in(db: Db) {
    let h = Harness::with_throttle(db, unlimited()).await;
    h.users
        .request_registration(SignUp::new("newbie@example.com"), IP)
        .await
        .expect("requests");
    let pending = h
        .users
        .find_by_email("newbie@example.com")
        .await
        .expect("finds")
        .expect("pending account exists");
    // Even with a password set administratively, an unconfirmed account stays out.
    h.users
        .set_password(&corlith_auth::testing::authorized(), pending.id, PASSWORD)
        .await
        .expect("sets");
    assert_eq!(
        detailed(&h, "newbie@example.com", PASSWORD).await,
        LoginOutcome::Failed
    );
    assert_eq!(
        h.users.email_verified_at(pending.id).await.expect("ok"),
        None
    );
}

#[corlith_db::test]
async fn never_rehashes_down_to_weaker_settings(db: Db) {
    let h = Harness::new(db.clone()).await;
    let strong = UserService::new(
        db.clone(),
        AuthConfig {
            hashing: PasswordHashing::with_cost(Params::MIN_M_COST * 4, 2, 1).expect("valid"),
            ..config(ThrottleConfig::default())
        },
    );
    let bob = strong
        .create(
            &corlith_auth::testing::authorized(),
            corlith_auth::NewUser::new("bob", "bob@example.com", PASSWORD),
        )
        .await
        .expect("creates");
    let strong_hash = h.stored_hash(&bob).await;
    assert!(strong_hash.contains("m=32,t=2,p=1"), "{strong_hash}");

    // The harness hashes weaker (m=8,t=1): logging in through it keeps the stronger hash.
    h.users
        .authenticate("bob", PASSWORD, IP)
        .await
        .expect("logs in");
    assert_eq!(h.stored_hash(&bob).await, strong_hash);
    assert_eq!(h.hashing_stats().hashes, 0);

    // Weaker in one cost only: upgraded, keeping the stronger value of each cost.
    let mixed = UserService::new(
        db,
        AuthConfig {
            hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 3, 1).expect("valid"),
            ..config(ThrottleConfig::default())
        },
    );
    mixed
        .authenticate("bob", PASSWORD, IP)
        .await
        .expect("logs in");
    let upgraded = h.stored_hash(&bob).await;
    assert!(upgraded.contains("m=32,t=3,p=1"), "{upgraded}");
    assert!(!mixed.config().hashing.needs_rehash(&upgraded));
    assert!(!strong.config().hashing.needs_rehash(&upgraded));
}

#[corlith_db::test]
async fn ipv6_clients_cannot_rotate_addresses_within_their_64(db: Db) {
    let h = Harness::with_throttle(db, limited(1_000, 3)).await;
    h.user("alice").await;
    let in_64 = |host: u16| {
        Some(IpAddr::V6(Ipv6Addr::new(
            0x2001, 0xdb8, 1, 2, host, 0, 0, 1,
        )))
    };
    for host in 1..=3 {
        assert_eq!(
            h.users
                .authenticate_detailed(&format!("nobody{host}"), PASSWORD, in_64(host))
                .await
                .expect("ok"),
            LoginOutcome::Failed
        );
    }
    // A fresh address in the same /64 shares the bucket...
    assert!(matches!(
        h.users
            .authenticate_detailed("alice", PASSWORD, in_64(99))
            .await
            .expect("ok"),
        LoginOutcome::Throttled { .. }
    ));
    // ...another /64 does not, and an IPv4-mapped address counts as its IPv4 address.
    let other_64 = Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 3, 0, 0, 0, 1)));
    h.users
        .authenticate("alice", PASSWORD, other_64)
        .await
        .expect("another network is unaffected");
    for name in ["m1", "m2", "m3"] {
        assert!(h.users.authenticate(name, PASSWORD, IP).await.is_err());
    }
    let mapped = Some(IpAddr::V6(Ipv4Addr::new(192, 0, 2, 1).to_ipv6_mapped()));
    assert!(matches!(
        h.users
            .authenticate_detailed("alice", PASSWORD, mapped)
            .await
            .expect("ok"),
        LoginOutcome::Throttled { .. }
    ));
}
