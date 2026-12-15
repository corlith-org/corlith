//! Exploit tests for the eighth security review, auth side (Y7, Y8), on every backend.

mod common;

use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

use common::{Harness, PASSWORD, SelfService};
use corlith_auth::{
    AuthConfig, LoginOutcome, NewUser, PasswordHashing, ThrottleConfig, UserService, UserUpdate,
    validate_username,
};
use corlith_core::Error;
use corlith_db::Db;

/// One computation takes a noticeable time (well over the bounded wait below), and only one
/// runs at once.
fn slow_and_single() -> PasswordHashing {
    PasswordHashing::with_cost(64 * 1024, 24, 1)
        .expect("valid params")
        .with_concurrency(1)
        .with_max_wait(Duration::from_millis(100))
}

/// Hold the only hashing permit for a while (what a flood of logins does to every permit).
fn occupy(hashing: &PasswordHashing) -> tokio::task::JoinHandle<()> {
    let hashing = hashing.clone();
    tokio::spawn(async move {
        for _ in 0..4 {
            let _ = hashing.hash("a long password to hash").await;
        }
    })
}

/// Y7: while every hashing permit is taken, a password check waits a short, bounded time and
/// then answers "busy", instead of queueing behind the flood without limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn y7_hashing_waits_a_bounded_time_then_answers_busy() {
    let hashing = slow_and_single();
    let stored = PasswordHashing::with_cost(8, 1, 1)
        .expect("cheap")
        .hash("correct horse battery")
        .await
        .expect("hashes");
    let flood = occupy(&hashing);
    tokio::time::sleep(Duration::from_millis(30)).await;
    let started = Instant::now();
    let checked = hashing.verify("correct horse battery", &stored).await;
    let waited = started.elapsed();
    assert!(
        matches!(&checked, Err(error) if corlith_auth::is_hashing_busy(error)),
        "Y7: a password check queued behind the flood instead of answering busy: {checked:?} \
         after {waited:?}"
    );
    assert!(waited < Duration::from_secs(2), "it waited {waited:?}");
    flood.abort();
}

/// Y7, through sign-in: while hashing is busy, a login is answered "throttled, retry shortly"
/// for an account and for an unknown name alike (no difference to learn), and the attempt is
/// not counted against anyone's failure budget.
#[corlith_db::test]
async fn y7_logins_while_hashing_is_busy_are_answered_alike_and_not_counted(db: Db) {
    let h = Harness::new(db.clone()).await;
    h.user("alice").await;
    let hashing = slow_and_single();
    let users = UserService::new(
        db.clone(),
        AuthConfig {
            hashing: hashing.clone(),
            throttle: ThrottleConfig::default(),
        },
    );
    let ip = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 9)));
    let attempts = h.count("login_attempts", None).await;
    let flood = occupy(&hashing);
    tokio::time::sleep(Duration::from_millis(30)).await;
    let known = users
        .authenticate_detailed("alice", "wrong password entirely", ip)
        .await
        .expect("answered");
    let unknown = users
        .authenticate_detailed("nobody-here", "wrong password entirely", ip)
        .await
        .expect("answered");
    flood.abort();
    assert!(
        matches!(known, LoginOutcome::Throttled { .. }),
        "Y7: a login queued behind the flood: {known:?}"
    );
    assert_eq!(
        known, unknown,
        "Y7: busy answers differ by account existence"
    );
    assert_eq!(
        h.count("login_attempts", None).await,
        attempts,
        "an attempt that was never checked counted as a failure"
    );
}

/// Y8: the placeholder shape of unconfirmed sign-ups (`pending-<hex>`) is reserved: no account
/// can be created, renamed or confirmed with it, so none can pass for an unconfirmed sign-up.
#[corlith_db::test]
async fn y8_the_pending_placeholder_shape_is_reserved(db: Db) {
    let h = Harness::new(db).await;
    let taken = "pending-0190aabbccddeeff0011223344556677";
    assert!(
        !validate_username(taken).is_empty(),
        "Y8: the placeholder shape passes the username check"
    );
    assert!(!validate_username("Pending-x1").is_empty(), "any case");
    let created = h
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(taken, "pretender@example.com", PASSWORD),
        )
        .await;
    assert!(
        matches!(created, Err(Error::Validation(_))),
        "Y8: an administrator created an account with a placeholder name: {created:?}"
    );
    let bob = h.user("bob").await;
    let renamed = h
        .users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            UserUpdate {
                username: Some("PENDING-feed".to_owned()),
                ..UserUpdate::default()
            },
        )
        .await;
    assert!(
        matches!(renamed, Err(Error::Validation(_))),
        "Y8: an account was renamed to a placeholder name: {renamed:?}"
    );
    // Names that merely contain the word stay allowed.
    assert!(validate_username("pending_review").is_empty());
    assert!(validate_username("not-pending-x").is_empty());
    // A real unconfirmed sign-up keeps its placeholder through an administrator's edit.
    h.users
        .request_registration(
            corlith_auth::SignUp::new("newcomer@example.com"),
            Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 10))),
        )
        .await
        .expect("requests");
    let pending = h
        .users
        .find_by_email("newcomer@example.com")
        .await
        .expect("looks up")
        .expect("pending account");
    assert!(pending.username.starts_with("pending-"));
    h.users
        .update(
            &corlith_auth::testing::authorized(),
            pending.id,
            UserUpdate {
                username: Some(pending.username.clone()),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("an unchanged placeholder is kept");
}
