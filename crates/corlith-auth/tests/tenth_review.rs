//! Exploit tests for the tenth security review, auth side (A1), on every backend.

mod common;

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::{Harness, PASSWORD};
use corlith_auth::{
    AuthConfig, Confirmation, FairShare, LoginOutcome, PasswordHashing, ThrottleConfig, UserService,
};
use corlith_db::Db;

/// One computation takes a noticeable time (well over the bounded wait below), and two run
/// at once.
fn slow_pair() -> PasswordHashing {
    PasswordHashing::with_cost(64 * 1024, 24, 1)
        .expect("valid params")
        .with_concurrency(2)
        .with_max_wait(Duration::from_millis(300))
}

async fn service(h: &Harness, hashing: PasswordHashing) -> UserService {
    UserService::new(
        h.db.clone(),
        AuthConfig {
            hashing,
            throttle: ThrottleConfig::default(),
        },
    )
}

/// An active account whose stored hash has `users`' (slow) cost, so every check of it is slow.
async fn slow_user(users: &UserService, username: &str) -> corlith_auth::User {
    users
        .create(
            &corlith_auth::testing::authorized(),
            corlith_auth::NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("creates user")
}

fn ip(text: &str) -> Option<IpAddr> {
    Some(text.parse().expect("an address"))
}

/// Loops of `work` until the returned flag is set.
fn flood<F, Fut>(loops: usize, work: F) -> (Arc<AtomicBool>, Vec<tokio::task::JoinHandle<()>>)
where
    F: Fn() -> Fut + Send + Sync + Clone + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let stop = Arc::new(AtomicBool::new(false));
    let tasks = (0..loops)
        .map(|_| {
            let (work, stop) = (work.clone(), stop.clone());
            tokio::spawn(async move {
                while !stop.load(Ordering::Relaxed) {
                    work().await;
                }
            })
        })
        .collect();
    (stop, tasks)
}

async fn end(stop: Arc<AtomicBool>, tasks: Vec<tokio::task::JoinHandle<()>>) {
    stop.store(true, Ordering::Relaxed);
    for task in tasks {
        task.abort();
        let _ = task.await;
    }
}

/// A1: an attacker loops the *correct* password of their own account from one address, five
/// requests in flight. Each success used to clear its own throttle rows, so nothing bounded
/// how much hashing they held: every other user's login answered "busy". A client may hold
/// at most its share of hashing, whatever the outcome.
#[corlith_db::test]
async fn a1_correct_password_loop_cannot_hold_every_hashing_permit(db: Db) {
    let h = Harness::new(db.clone()).await;
    let users = service(&h, slow_pair()).await;
    slow_user(&users, "attacker").await;
    let victim = slow_user(&users, "victim").await;
    let attacker = users.clone();
    let (stop, tasks) = flood(5, move || {
        let attacker = attacker.clone();
        async move {
            let _ = attacker
                .authenticate_detailed("attacker", PASSWORD, ip("198.51.100.7"))
                .await;
        }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let outcome = users
        .authenticate_detailed("victim", PASSWORD, ip("203.0.113.9"))
        .await
        .expect("answered");
    end(stop, tasks).await;
    assert!(
        matches!(&outcome, LoginOutcome::Success { user, .. } if user.id == victim.id),
        "A1: the victim was answered {outcome:?}"
    );
}

/// A1, step-up: the same loop through the password re-confirmation of a signed-in account
/// (keyed by the account only) must not hold every permit either.
#[corlith_db::test]
async fn a1_step_up_loop_cannot_hold_every_hashing_permit(db: Db) {
    let h = Harness::new(db.clone()).await;
    let users = service(&h, slow_pair()).await;
    let attacker = slow_user(&users, "attacker").await;
    let victim = slow_user(&users, "victim").await;
    let looping = users.clone();
    let (stop, tasks) = flood(5, move || {
        let looping = looping.clone();
        async move {
            let _ = looping
                .confirm_password(attacker.id, PASSWORD, 5, Duration::from_secs(900))
                .await;
        }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let outcome = users
        .confirm_password(victim.id, PASSWORD, 5, Duration::from_secs(900))
        .await
        .expect("answered");
    end(stop, tasks).await;
    assert!(
        matches!(outcome, Confirmation::Confirmed),
        "A1: the victim's step-up was answered {outcome:?}"
    );
}

/// A1: the hashing budget of an account is a rate that a success never resets. Once a loop
/// of correct passwords has spent it, the account gives way whenever hashing is contended:
/// answered "busy" at once instead of queueing ahead of other users, who are served.
#[corlith_db::test]
async fn a1_successes_spend_a_rate_budget_that_they_do_not_reset(db: Db) {
    let h = Harness::new(db.clone()).await;
    h.user("attacker").await;
    let victim = h.user("victim").await;
    let hashing = common::cheap_hashing()
        .with_concurrency(1)
        .with_max_wait(Duration::from_secs(20))
        .with_fair_share(FairShare {
            per_account_per_minute: 3,
            ..FairShare::default()
        });
    let users = service(&h, hashing.clone()).await;
    // The budget is spent on successes, with hashing idle: nobody is refused.
    for _ in 0..5 {
        assert!(matches!(
            users
                .authenticate_detailed("attacker", PASSWORD, ip("198.51.100.7"))
                .await
                .expect("answered"),
            LoginOutcome::Success { .. }
        ));
    }
    // Contention: a slow computation holds the only permit.
    let slow = PasswordHashing::with_cost(64 * 1024, 8, 1)
        .expect("valid params")
        .hash("a long password to hash")
        .await
        .expect("hashes");
    let holder = tokio::spawn({
        let hashing = hashing.clone();
        async move { hashing.upgrade("a long password to hash", &slow).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let victim_login = tokio::spawn({
        let users = users.clone();
        async move {
            users
                .authenticate_detailed("victim", PASSWORD, ip("203.0.113.9"))
                .await
        }
    });
    let started = std::time::Instant::now();
    let outcome = users
        .authenticate_detailed("attacker", PASSWORD, ip("198.51.100.7"))
        .await
        .expect("answered");
    let waited = started.elapsed();
    assert!(
        matches!(outcome, LoginOutcome::Throttled { .. }) && waited < Duration::from_secs(5),
        "A1: an account over its budget queued for hashing ({waited:?}) and got {outcome:?}"
    );
    assert!(matches!(
        victim_login.await.expect("joins").expect("answered"),
        LoginOutcome::Success { user, .. } if user.id == victim.id
    ));
    holder.await.expect("joins").expect("hashes");
}
