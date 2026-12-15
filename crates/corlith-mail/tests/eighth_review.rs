//! Exploit tests for the eighth security review, mail side (Y1, Y2, Y6), on every backend.
//! Each performs the attack and asserts that it fails; the test names carry the finding id.

mod common;

use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use argon2::Params;
use common::{Fixture, config, fixture_with};
use corlith_auth::{
    AuthConfig, NewUser, PasswordHashing, RequestOutcome, SelfServiceConfig, SignUp,
    ThrottleConfig, UserService,
};
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_mail::testing::MemoryTransport;
use corlith_mail::{
    AccountLinks, AccountRequests, AdmissionLimits, MailNotifier, MailerConfig, SendError,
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

/// A client of its own network (each `n` is another /48).
fn network(n: u16) -> Option<IpAddr> {
    Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, n, 1, 0, 0, 0, 1)))
}

/// Client `n` (its own /64) of the one network 2001:db8:1::/48.
fn neighbour(n: u16) -> Option<IpAddr> {
    Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, n, 0, 0, 0, 1)))
}

/// Small buckets, so the class's ceiling is quick to fill.
fn small() -> MailerConfig {
    let mut settings = config();
    settings.admission = AdmissionLimits {
        per_client: 5,
        per_network: 10,
        global: 40,
        window: Duration::from_secs(3600),
    };
    settings
}

/// The class's ceiling filled by eight networks (as the review's attack does first), so
/// every later request of `kind` is routed past the buckets.
async fn fill_ceiling(users: &AccountRequests, kind: Kind) {
    for n in 0..40_u16 {
        let outcome = kind
            .ask(
                users,
                &format!("filler{n}@fillers.example"),
                network(100 + n / 5),
            )
            .await;
        assert_eq!(outcome, RequestOutcome::Accepted, "filler {n}");
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Reset,
    SignUp,
}

impl Kind {
    async fn ask(self, users: &AccountRequests, email: &str, ip: Option<IpAddr>) -> RequestOutcome {
        match self {
            Self::Reset => users.request_password_reset(email, ip).await,
            Self::SignUp => users.request_registration(SignUp::new(email), ip).await,
        }
        .expect("answered")
    }
}

/// Y1, attack 1: past the buckets, sign-up requests for fresh addresses at a domain whose
/// relay answers with a transient failure, so each job retries (and, before the fix, held its
/// overflow place for minutes). Kept up for more than a minute from one network, it must not
/// get another network's first request refused.
#[corlith_db::test]
async fn y1_retrying_overflow_jobs_do_not_lock_out_other_networks(db: Db) {
    let transport = MemoryTransport::new();
    let f = common::fixture_using(
        db.clone(),
        small(),
        Arc::new(transport.clone()),
        transport.clone(),
    )
    .await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    fill_ceiling(&users, Kind::SignUp).await;
    // Every send fails transiently from now on: each attacker job retries.
    for _ in 0..10_000 {
        transport.fail_next(SendError::transient("451 try again later"));
    }
    let mut asked = 0_u32;
    for round in 0..8_u32 {
        for _ in 0..60 {
            Kind::SignUp
                .ask(
                    &users,
                    &format!("slow{asked}@slow.example"),
                    neighbour(1 + u16::try_from(asked % 50).expect("small")),
                )
                .await;
            asked += 1;
        }
        f.runner.run_due().await.expect("runs");
        f.clock.advance(Duration::from_secs(10));
        // The flood continues; a user from another network asks meanwhile.
        if round == 7 {
            for kind in [Kind::SignUp, Kind::Reset] {
                let outcome = kind.ask(&users, "newcomer@example.com", network(900)).await;
                assert_eq!(
                    outcome,
                    RequestOutcome::Accepted,
                    "Y1: retrying overflow jobs from one network locked out another network's \
                     request after {asked} attacker requests"
                );
            }
        }
    }
    assert!(
        waiting(&db, "mail.sign_up_overflow").await > 0,
        "the attacker's jobs are still retrying"
    );
}

/// Y1, attack 2: past the buckets, a reset flood from many clients of one network that goes on
/// *between* worker runs (the gate serialises the jobs, so the worker never catches up). A real
/// user of another network, asking in the middle of it, must be admitted at once.
#[corlith_db::test]
async fn y1_a_flood_between_worker_runs_does_not_lock_out_other_networks(db: Db) {
    let f = fixture_with(db.clone(), small()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    fill_ceiling(&users, Kind::Reset).await;
    let mut asked = 0_u32;
    for round in 0..4_u32 {
        for _ in 0..120 {
            Kind::Reset
                .ask(
                    &users,
                    &format!("random{asked}@victims.example"),
                    neighbour(u16::try_from(asked % 200).expect("small")),
                )
                .await;
            asked += 1;
        }
        let outcome = Kind::Reset
            .ask(
                &users,
                "alice@example.com",
                network(700 + u16::try_from(round).expect("small")),
            )
            .await;
        assert_eq!(
            outcome,
            RequestOutcome::Accepted,
            "Y1: a flood from one network between worker runs locked out a reset from another \
             (round {round})"
        );
        f.runner.run_due().await.expect("runs");
        f.clock.advance(Duration::from_secs(3600));
        fill_ceiling(&users, Kind::Reset).await;
    }
}

/// Y2: whether a request past the buckets is refused must not depend on how far the worker
/// got with earlier overflow jobs (which takes longer for an address with an account): the
/// same probe after the same admissions gets the same answer whether the earlier jobs are
/// still waiting or have run.
#[corlith_db::test]
async fn y2_the_overflow_answer_does_not_depend_on_unfinished_jobs(db: Db) {
    let f = fixture_with(db.clone(), small()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    fill_ceiling(&users, Kind::Reset).await;
    // As many overflow admissions as the earlier bound let wait (50), each from its own
    // network, alice among them.
    for n in 0..50_u16 {
        let email = if n == 0 {
            "alice@example.com".to_owned()
        } else {
            format!("throwaway{n}@victims.example")
        };
        Kind::Reset.ask(&users, &email, network(200 + n)).await;
    }
    let waiting_probe = Kind::Reset
        .ask(&users, "probe1@victims.example", network(400))
        .await;
    f.runner.run_due().await.expect("runs");
    assert_eq!(
        waiting(&db, "mail.reset_overflow").await,
        0,
        "the worker ran them"
    );
    let drained_probe = Kind::Reset
        .ask(&users, "probe2@victims.example", network(401))
        .await;
    assert_eq!(
        waiting_probe, drained_probe,
        "Y2: the overflow's answer shows whether earlier jobs (the victim's) are still running"
    );
}

/// Y6: with an admission window longer than a day, pruning the mail tables on the kernel's
/// daily retention must not reset a client's admission count in the middle of its window.
#[corlith_db::test]
async fn y6_pruning_keeps_admission_counts_of_long_windows(db: Db) {
    let mut settings = config();
    settings.admission = AdmissionLimits {
        window: Duration::from_secs(2 * 24 * 3600),
        ..AdmissionLimits::default()
    };
    let f = fixture_with(db.clone(), settings).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    Kind::Reset
        .ask(&users, "alice@example.com", network(1))
        .await;
    let before = admission_rows(&db).await;
    assert!(before > 0, "the request was counted");
    // The window has not ended, whatever its start; the kernel prunes with a day's retention.
    f.clock.advance(Duration::from_secs(3600));
    let day = Duration::from_secs(24 * 3600);
    f.mailer.prune(day, 30 * day).await.expect("prunes");
    assert_eq!(
        admission_rows(&db).await,
        before,
        "Y6: pruning deleted the admission counts of a window that has not ended"
    );
}

/// Y1, the worker lane: a password reset (admitted within the buckets or past them) waits on
/// its own queue, so slow sign-up or module mail never holds the workers that send it.
#[corlith_db::test]
async fn y1_resets_have_their_own_worker_lane(db: Db) {
    let f = fixture_with(db.clone(), small()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    Kind::Reset
        .ask(&users, "alice@example.com", network(1))
        .await;
    Kind::SignUp
        .ask(&users, "someone@example.com", network(1))
        .await;
    fill_ceiling(&users, Kind::Reset).await;
    Kind::Reset.ask(&users, "bob@example.com", network(2)).await;
    let rows: Vec<(String, String)> = db
        .fetch_all(
            &Query::select()
                .columns(["job_type", "queue"])
                .from("jobs")
                .to_owned(),
        )
        .await
        .expect("jobs");
    // 42 resets (alice, 40 fillers, bob past the ceiling) and one sign-up.
    assert_eq!(rows.len(), 43, "{rows:?}");
    let own_lane: Vec<&(String, String)> = rows
        .iter()
        .filter(|(_, queue)| queue != corlith_mail::QUEUE)
        .collect();
    assert_eq!(
        own_lane.len(),
        42,
        "Y1: resets share the mail lane with sign-ups and module mail: {rows:?}"
    );
    assert!(
        own_lane
            .iter()
            .any(|(job_type, _)| job_type == "mail.reset_overflow"),
        "Y1: an overflow reset shares the mail lane: {rows:?}"
    );
    let lanes: std::collections::BTreeSet<&str> =
        own_lane.iter().map(|(_, queue)| queue.as_str()).collect();
    assert_eq!(lanes.len(), 1, "one lane for resets: {lanes:?}");
}

/// Unfinished jobs of `job_type`.
async fn waiting(db: &Db, job_type: &str) -> i64 {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from("jobs")
                .and_where(Expr::col("job_type").eq(job_type))
                .and_where(Expr::col("state").is_in(["pending", "running"]))
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

/// Admission counter rows (`a:` buckets).
async fn admission_rows(db: &Db) -> i64 {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from("mail_rate_counters")
                .and_where(Expr::col("bucket").like("a:%"))
                .to_owned(),
        )
        .await
        .expect("count");
    count
}
