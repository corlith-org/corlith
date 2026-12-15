//! Exploit tests for the fourth security review (F4: the account request path had no
//! throttle) and the mail crate's own adversarial pass, on every backend.

mod common;

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use argon2::Params;
use common::{fixture, message};
use corlith_auth::{
    AuthConfig, NewUser, PasswordHashing, RequestOutcome, SelfServiceConfig, SignUp,
    ThrottleConfig, UserService,
};
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, Func, Query};
use corlith_jobs::Retention;
use corlith_mail::{AccountLinks, AccountRequests, MailNotifier};

const TABLES: [&str; 13] = [
    "users",
    "roles",
    "user_roles",
    "role_permissions",
    "login_attempts",
    "user_tokens",
    "jobs",
    "job_producers",
    "job_schedules",
    "job_effects",
    "mail_deliveries",
    "mail_suppressions",
    "mail_rate_counters",
];

type JobShape = (String, String, String, i64);
type Snapshot = (BTreeMap<&'static str, i64>, Vec<JobShape>);

async fn snapshot(db: &Db) -> Snapshot {
    let mut counts = BTreeMap::new();
    for table in TABLES {
        let (count,): (i64,) = db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col(Asterisk)))
                    .from(table)
                    .to_owned(),
            )
            .await
            .expect("count");
        counts.insert(table, count);
    }
    let mut jobs: Vec<JobShape> = db
        .fetch_all(
            &Query::select()
                .columns(["job_type", "queue", "state", "payload_bytes"])
                .from("jobs")
                .to_owned(),
        )
        .await
        .expect("jobs");
    jobs.sort();
    (counts, jobs)
}

fn delta(before: &Snapshot, after: &Snapshot) -> Snapshot {
    let counts = after
        .0
        .iter()
        .map(|(table, count)| (*table, count - before.0[table]))
        .collect();
    let mut added = after.1.clone();
    for job in &before.1 {
        if let Some(at) = added.iter().position(|candidate| candidate == job) {
            added.remove(at);
        }
    }
    (counts, added)
}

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

async fn count_jobs(db: &Db) -> i64 {
    common::count(db, "jobs").await
}

fn v4(n: u32) -> Option<IpAddr> {
    Some(IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n)))
}

/// F4: one client asking for resets of 10,000 distinct random addresses must not write
/// 10,000 job rows, and another client must still be admitted afterwards.
#[corlith_db::test]
async fn f4_one_client_cannot_flood_the_request_queue(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    let attacker = Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)));
    let mut throttled = 0;
    for n in 0..10_000 {
        let outcome = users
            .request_password_reset(&format!("random{n}@victims.example"), attacker)
            .await
            .expect("answered");
        if matches!(outcome, RequestOutcome::Throttled { .. }) {
            throttled += 1;
        }
    }
    let rows = count_jobs(&db).await;
    assert!(
        rows <= 100,
        "one client wrote {rows} job rows ({throttled} throttled)"
    );
    let before = count_jobs(&db).await;
    let outcome = users
        .request_password_reset("alice@example.com", v4(1))
        .await
        .expect("answered");
    assert_eq!(
        outcome,
        RequestOutcome::Accepted,
        "another client is admitted"
    );
    assert_eq!(count_jobs(&db).await, before + 1);
}

/// F4: IPv6 clients are keyed by their /64, so one host rotating through its own prefix
/// is still one client.
#[corlith_db::test]
async fn f4_one_ipv6_prefix_is_one_client(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    for n in 0..300_u16 {
        let address = Ipv6Addr::new(0x2001, 0xdb8, 1, 2, n, n, 0, 1);
        users
            .request_password_reset(
                &format!("random{n}@victims.example"),
                Some(IpAddr::V6(address)),
            )
            .await
            .expect("answered");
    }
    let rows = count_jobs(&db).await;
    assert!(rows <= 100, "one /64 wrote {rows} job rows");
}

/// F4: sign-up verification mail to arbitrary addresses (here from many clients, so no
/// per-client limit stops it) cannot use up the budget that password resets need.
#[corlith_db::test]
async fn f4_verification_spam_cannot_defer_a_reset(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    for n in 0..200 {
        users
            .request_registration(
                SignUp::new(format!("spam{n}@victims.example")),
                v4(1000 + n),
            )
            .await
            .expect("answered");
    }
    f.runner.run_due().await.expect("runs the spam");
    users
        .request_password_reset("alice@example.com", v4(1))
        .await
        .expect("accepted");
    f.runner.run_due().await.expect("runs the reset");
    let reset = f.transport.last_to("alice@example.com");
    assert!(
        reset.is_some_and(|email| email
            .text
            .unwrap_or_default()
            .contains("/account/reset?token=")),
        "the reset was deferred behind verification mail ({} sent)",
        f.transport.sent().len()
    );
}

/// F4 (own pass): sign-up notices aimed at a victim's address (three strangers signing
/// up with it) cannot use up the victim's per-recipient allowance, so the victim's own
/// password reset still goes out.
#[corlith_db::test]
async fn f4_sign_up_notices_cannot_use_up_a_victims_reset_allowance(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    for n in 0..3 {
        users
            .request_registration(SignUp::new("alice@example.com"), v4(50 + n))
            .await
            .expect("answered");
        // One at a time: identical pending requests coalesce.
        f.runner.run_due().await.expect("runs");
    }
    let notices = f.transport.sent().len();
    users
        .request_password_reset("alice@example.com", v4(1))
        .await
        .expect("accepted");
    f.runner.run_due().await.expect("runs the reset");
    let sent = f.transport.sent();
    assert!(
        sent.len() > notices
            && sent
                .last()
                .and_then(|email| email.text.clone())
                .is_some_and(|text| text.contains("/account/reset?token=")),
        "the reset was deferred behind {notices} sign-up notices"
    );
}

/// F4 (guard): identical pending requests (same folded address, same purpose) are one
/// job row, whoever asks.
#[corlith_db::test]
async fn f4_identical_pending_requests_coalesce(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    for (n, address) in [
        "alice@example.com",
        "Alice@Example.com",
        "alice+x@example.com",
        "ALICE+y@EXAMPLE.COM",
    ]
    .into_iter()
    .enumerate()
    {
        users
            .request_password_reset(address, v4(u32::try_from(n).expect("small")))
            .await
            .expect("answered");
    }
    assert_eq!(count_jobs(&db).await, 1);
}

/// F4: the request path does identical database work for a known and an unknown address,
/// while the client is admitted, when it reaches its limit, and once it is throttled. Two
/// clients in the same state make the same sequence of requests, one for an address with an
/// account and one for an address without; every request's writes must match.
#[corlith_db::test]
async fn f4_admission_does_identical_work_for_known_and_unknown_addresses(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    // A third client's request creates the shared rows (the class's global counter, the
    // producer's quota row) before anything is measured.
    users
        .request_password_reset("warmup@example.com", v4(9))
        .await
        .expect("answered");
    f.runner.run_due().await.expect("runs");
    let (known_client, unknown_client) = (v4(7), v4(8));
    let mut outcomes = Vec::new();
    for round in 0..30_u32 {
        let before = snapshot(&db).await;
        let known_outcome = users
            .request_password_reset("alice@example.com", known_client)
            .await
            .expect("answered");
        let known = delta(&before, &snapshot(&db).await);
        let before = snapshot(&db).await;
        let unknown_outcome = users
            .request_password_reset("nobod@example.com", unknown_client)
            .await
            .expect("answered");
        let unknown = delta(&before, &snapshot(&db).await);
        assert_eq!(known, unknown, "round {round} differs by account existence");
        assert_eq!(known_outcome, unknown_outcome, "round {round}");
        outcomes.push(known_outcome);
        // Every other round the jobs run, so both the deduplicated and the fresh enqueue
        // are compared.
        if !round.is_multiple_of(2) {
            f.runner.run_due().await.expect("runs");
        }
    }
    assert!(outcomes.contains(&RequestOutcome::Accepted));
    assert!(
        outcomes
            .iter()
            .any(|outcome| matches!(outcome, RequestOutcome::Throttled { .. })),
        "the clients reached their limit"
    );
}

/// F4: succeeded mail jobs are kept for a short, bounded time (they are the bulk of the
/// queue's rows), not a day.
#[corlith_db::test]
async fn f4_succeeded_mail_jobs_are_pruned_within_an_hour(db: Db) {
    let f = fixture(db).await;
    for n in 0..3 {
        f.mailer
            .send(message(&format!("user{n}@example.com"), "Hello"))
            .await
            .expect("queues");
    }
    f.runner.run_due().await.expect("sends");
    assert_eq!(f.transport.sent().len(), 3);
    f.clock.advance(Duration::from_secs(3601));
    let pruned = f.jobs.prune(&Retention::default()).await.expect("prunes");
    assert_eq!(pruned, 3, "succeeded mail jobs outlived an hour");
}
