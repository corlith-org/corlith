//! Exploit tests for the seventh security review, mail side, on every backend.

mod common;

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use argon2::Params;
use common::{Fixture, config, fixture, fixture_with, message};
use corlith_auth::{
    AuthConfig, NewUser, PasswordHashing, RequestOutcome, SelfServiceConfig, SignUp,
    ThrottleConfig, UserService,
};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_mail::{
    AccountLinks, AccountRequests, AdmissionLimits, MailNotifier, OVERFLOW_PER_MINUTE,
    OVERFLOW_SHARE_PER_MINUTE,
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

fn requests(f: &Fixture, db: &Db) -> AccountRequests {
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

fn client(n: u16) -> Option<IpAddr> {
    Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, n, 1, 0, 0, 0, 1)))
}

/// What the attacker's own inbox shows, with the token and the attacker's address blanked.
fn shape(f: &Fixture, to: &str) -> Option<String> {
    f.transport.last_to(to).map(|email| {
        let text = email.text.unwrap_or_default().replace(to, "ATTACKER");
        let text = match text.split_once("?token=") {
            Some((before, _)) => format!("{before}?token=…"),
            None => text,
        };
        format!("{} | {}", email.subject, text)
    })
}

/// Jobs not finished yet (what the queue holds).
async fn unfinished_jobs(db: &Db) -> i64 {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from("jobs")
                .and_where(Expr::col("state").is_in(["pending", "running"]))
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

const COUNTED: [&str; 6] = [
    "users",
    "user_tokens",
    "login_attempts",
    "jobs",
    "mail_deliveries",
    "mail_rate_counters",
];

async fn counts(db: &Db) -> BTreeMap<&'static str, i64> {
    let mut counts = BTreeMap::new();
    for table in COUNTED {
        counts.insert(table, common::count(db, table).await);
    }
    counts
}

/// X1 exploit: the two-step probe (sign up the victim's address, then the attacker's own
/// address, reading the attacker's inbox) must show the attacker the same thing, and make the
/// same writes for the attacker's own request, whether or not the victim's address has an
/// account. No username is asked for at sign-up, so no username can carry the difference.
#[corlith_db::test]
async fn x1_a_sign_up_probe_cannot_tell_whether_an_address_has_an_account(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    let mut seen = Vec::new();
    for (n, victim) in ["alice@example.com", "nobody@example.com"]
        .into_iter()
        .enumerate()
    {
        let n = u16::try_from(n).expect("small");
        let attacker = format!("attacker{n}@evil.example");
        users
            .request_registration(SignUp::new(victim), client(10 + n))
            .await
            .expect("answered");
        f.runner.run_due().await.expect("runs");
        let before = counts(&db).await;
        let outcome = users
            .request_registration(SignUp::new(attacker.clone()), client(20 + n))
            .await
            .expect("answered");
        f.runner.run_due().await.expect("runs");
        let after = counts(&db).await;
        let delta: BTreeMap<_, _> = after
            .iter()
            .map(|(table, count)| (*table, count - before[table]))
            .collect();
        seen.push((outcome, shape(&f, &attacker), delta));
    }
    assert_eq!(
        seen[0], seen[1],
        "X1: the attacker's own sign-up differs between a registered and an unregistered victim"
    );
    // And a username was never part of it: the request path refuses nothing but the address's
    // shape (a compatibility form included, seventh review X4).
    assert!(matches!(
        users
            .request_registration(SignUp::new("\u{FF41}lice@example.com"), client(30))
            .await,
        Err(Error::Validation(_))
    ));
}

/// X2 exploit (extends W6): behind one shared client key, `per_client` requests for random
/// addresses and then more than the whole overflow; a real user's request must not be locked
/// out for the window. While the client's share of the overflow is used up it is told to retry
/// within a minute (eighth review Y1: the overflow counts admissions per minute, not waiting
/// jobs), and when it does it is admitted and produces its mail.
#[corlith_db::test]
async fn x2_one_client_cannot_lock_out_resets_for_the_window(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    let proxy = client(1);
    let limits = AdmissionLimits::default();
    for n in 0..limits.per_client + OVERFLOW_PER_MINUTE + 1 {
        users
            .request_password_reset(&format!("random{n}@victims.example"), proxy)
            .await
            .expect("answered");
    }
    // The client's share is used up (no worker ran): the wait is short, never the window.
    let wait = match users
        .request_password_reset("alice@example.com", proxy)
        .await
        .expect("answered")
    {
        RequestOutcome::Throttled { retry_after } => {
            assert!(
                retry_after <= Duration::from_secs(60),
                "X2: a real user was told to wait {retry_after:?}"
            );
            retry_after
        }
        RequestOutcome::Accepted => Duration::ZERO,
    };
    // The worker runs, and the user retries when told to, whatever the flood asked for.
    f.runner.run_due().await.expect("runs");
    f.clock.advance(wait);
    let outcome = users
        .request_password_reset("alice@example.com", proxy)
        .await
        .expect("answered");
    assert_eq!(
        outcome,
        RequestOutcome::Accepted,
        "X2: after one client's flood a real user's reset request was throttled"
    );
    f.runner.run_due().await.expect("runs");
    assert!(
        f.transport
            .last_to("alice@example.com")
            .is_some_and(|email| email.text.unwrap_or_default().contains("?token=")),
        "X2: the admitted request produced no reset mail"
    );
}

/// X2 exploit, the second attack: many networks fill the global ceiling, then one client
/// floods past it. A real user from yet another network is still admitted once the worker has
/// run, and the queue never holds more than the ceiling plus the overflow.
#[corlith_db::test]
async fn x2_a_filled_ceiling_and_a_flood_cannot_lock_out_resets(db: Db) {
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
    for n in 0..40_u16 {
        users
            .request_password_reset(&format!("filler{n}@victims.example"), client(100 + n / 5))
            .await
            .expect("answered");
    }
    let mut most_waiting = 0;
    for n in 0..3 * OVERFLOW_PER_MINUTE {
        users
            .request_password_reset(&format!("drain{n}@victims.example"), client(1))
            .await
            .expect("answered");
        most_waiting = Ord::max(most_waiting, unfinished_jobs(&db).await);
    }
    // One client adds no more than its share of the overflow (eighth review Y1).
    assert!(
        most_waiting <= i64::from(settings.admission.global + OVERFLOW_SHARE_PER_MINUTE),
        "X2/W6: {most_waiting} jobs waited past a ceiling of {} and one client's share of the \
         overflow, {OVERFLOW_SHARE_PER_MINUTE}",
        settings.admission.global
    );
    f.runner.run_due().await.expect("runs");
    assert_eq!(
        users
            .request_password_reset("alice@example.com", client(999))
            .await
            .expect("answered"),
        RequestOutcome::Accepted,
        "X2: a real user was locked out after the ceiling was filled and the overflow flooded"
    );
}

/// X4 exploit (b): a stranger signs up a case variant of the owner's address first; the
/// owner's own sign-up must still get a confirmation link to the mailbox.
#[corlith_db::test]
async fn x4_a_case_variant_cannot_block_the_owners_sign_up(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    users
        .request_registration(SignUp::new("Victim@Example.com"), client(1))
        .await
        .expect("answered");
    f.runner.run_due().await.expect("runs");
    f.transport.take();
    users
        .request_registration(SignUp::new("victim@example.com"), client(2))
        .await
        .expect("answered");
    f.runner.run_due().await.expect("runs");
    let sent = f.transport.take();
    assert!(
        sent.iter()
            .any(|email| email.text.clone().unwrap_or_default().contains("?token=")),
        "X4: the owner's sign-up sent no link ({} messages)",
        sent.len()
    );
}

/// X10: the request handlers hold the account requests weakly, so the jobs system (which the
/// mailer, and so the requests themselves, hold) never keeps them alive: once the last handle
/// is dropped, a request job finds them gone instead of running.
#[corlith_db::test]
async fn x10_account_requests_are_freed_when_dropped(db: Db) {
    let f = fixture(db.clone()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    users
        .request_password_reset("alice@example.com", client(1))
        .await
        .expect("answered");
    drop(users);
    let report = f.runner.run_due().await.expect("runs");
    assert_eq!(
        report.succeeded, 0,
        "X10: a dropped AccountRequests still ran a job (the jobs system keeps it alive)"
    );
    assert!(f.transport.sent().is_empty());
}

/// X10: the mailer's own tables are pruned: rate counters and delivery records past their
/// retention go, recent ones stay.
#[corlith_db::test]
async fn x10_rate_counters_and_deliveries_are_pruned(db: Db) {
    let f = fixture(db.clone()).await;
    f.mailer
        .send(message("someone@example.com", "Hello"))
        .await
        .expect("queues");
    f.runner.run_due().await.expect("sends");
    assert!(common::count(&db, "mail_rate_counters").await > 0);
    assert_eq!(common::count(&db, "mail_deliveries").await, 1);
    let day = Duration::from_secs(24 * 3600);
    assert_eq!(
        f.mailer.prune(day, 7 * day).await.expect("prunes"),
        0,
        "recent rows stay"
    );
    f.clock.advance(8 * day);
    assert!(f.mailer.prune(day, 7 * day).await.expect("prunes") > 0);
    assert_eq!(common::count(&db, "mail_rate_counters").await, 0);
    assert_eq!(common::count(&db, "mail_deliveries").await, 0);
}
