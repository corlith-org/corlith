//! Eighty-fourth review, part 1: two account requests for one address at the same moment, and a
//! sign-up queued with a page to go on to.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use argon2::Params;
use async_trait::async_trait;
use chrono::DateTime;
use corlith_auth::{
    AuthConfig, NewUser, PasswordHashing, RequestOutcome, SelfServiceConfig, SignUp,
    ThrottleConfig, User, UserService,
};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_jobs::testing::{InlineRunner, ManualClock};
use corlith_jobs::{JobFilter, JobInfo, Jobs, JobsConfig};
use corlith_mail::testing::MemoryTransport;
use corlith_mail::{
    AccountLinks, AccountRequests, Email, MailNotifier, Mailer, SendError, Templates, Transport,
};

/// A mail server that refuses every message while it is told to.
#[derive(Debug, Clone, Default)]
struct Server {
    taken: MemoryTransport,
    away: Arc<AtomicBool>,
}

#[async_trait]
impl Transport for Server {
    async fn send(&self, email: &Email) -> Result<(), SendError> {
        if self.away.load(Ordering::SeqCst) {
            return Err(SendError::transient("451 try again later"));
        }
        self.taken.send(email).await
    }
}

const PASSWORD: &str = "correct horse battery staple";
const MINUTE: Duration = Duration::from_secs(60);

struct Site {
    jobs: Jobs,
    clock: ManualClock,
    runner: InlineRunner,
    server: Server,
    users: UserService,
    requests: AccountRequests,
}

async fn site(db: Db) -> Site {
    common::migrate(&db).await;
    db.migrate(corlith_auth::SCHEMA).await.expect("auth schema");
    let clock =
        ManualClock::starting_at(DateTime::from_timestamp(1_800_000_000, 0).expect("valid"));
    let mut jobs_config = JobsConfig::default();
    jobs_config.backoff.jitter = false;
    let (jobs, mint) = Jobs::builder(db.clone())
        .config(jobs_config)
        .manual_time(clock.shared())
        .build();
    let producer = mint
        .module("mail", corlith_mail::grants())
        .expect("valid producer");
    let server = Server::default();
    let mailer = Mailer::new(
        jobs.clone(),
        producer,
        Arc::new(server.clone()),
        Templates::with_defaults(),
        common::config(),
    )
    .expect("mailer");
    let auth = AuthConfig {
        hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("cheap params"),
        throttle: ThrottleConfig::default(),
    };
    let users = UserService::new(db.clone(), auth)
        .with_self_service(SelfServiceConfig::default(), Arc::new(MailNotifier::new()));
    let requests = AccountRequests::new(
        mailer,
        mint.module("accounts", corlith_mail::grants())
            .expect("valid"),
        corlith_mail::testing::ungated_flows(users.clone()),
        "Example",
        AccountLinks::new("https://site.example"),
    )
    .expect("registers");
    Site {
        runner: InlineRunner::new(jobs.clone()),
        jobs,
        clock,
        server,
        users,
        requests,
    }
}

impl Site {
    async fn user(&self, name: &str) -> User {
        let account = NewUser::new(name, format!("{name}@example.com"), PASSWORD);
        let witness = corlith_auth::testing::authorized();
        self.users.create(&witness, account).await.expect("created")
    }

    async fn asks_for_a_reset(&self, email: &str) {
        let asked = self.requests.request_password_reset(email, None).await;
        assert_eq!(asked.expect("answered"), RequestOutcome::Accepted);
    }

    async fn pass(&self, time: Duration) {
        let mut left = time;
        while !left.is_zero() {
            self.runner.run_due().await.expect("runs");
            let step = left.min(MINUTE);
            self.clock.advance(step);
            left -= step;
        }
        self.runner.run_due().await.expect("runs");
    }

    /// What is due, run by three workers at once.
    async fn together(&self) {
        let runs = (0..3).map(|_| {
            let runner = InlineRunner::new(self.jobs.clone());
            tokio::spawn(async move { runner.run_due().await.map(drop) })
        });
        for run in runs.collect::<Vec<_>>() {
            run.await.expect("ends").expect("runs");
        }
    }

    async fn all_jobs(&self) -> Vec<JobInfo> {
        let listed = self.jobs.list(&JobFilter::default()).await;
        listed.expect("lists")
    }

    fn sent(&self) -> Vec<Email> {
        self.server.taken.sent()
    }
}

fn token_of(mail: &Email) -> String {
    let text = mail.text.as_deref().expect("text");
    let (_, token) = text.split_once("?token=").expect("a link");
    token
        .chars()
        .take_while(|c| c.is_ascii_hexdigit() || *c == '.')
        .collect()
}

/// A reset waits in an outage; the password is set by somebody else; the person asks again. The
/// earlier job's next attempt and the new job run at the same moment, on three workers, and take
/// one key: one message goes out, its link works, and no job is left.
#[corlith_db::test]
async fn two_resets_for_one_address_run_together_and_one_message_goes_out(db: Db) {
    for round in 0..4 {
        let site = site(db.clone()).await;
        let name = format!("ann{round}");
        let email = format!("{name}@example.com");
        let ann = site.user(&name).await;
        site.server.away.store(true, Ordering::SeqCst);
        site.asks_for_a_reset(&email).await;
        site.pass(MINUTE * 30).await;
        assert_eq!(site.sent().len(), 0);
        let witness = corlith_auth::testing::authorized();
        let changed = site
            .users
            .set_password(&witness, ann.id, "a quite different phrase");
        changed.await.expect("changed");
        site.asks_for_a_reset(&email).await;
        site.server.away.store(false, Ordering::SeqCst);
        // Both are due: the earlier one's next attempt, and the new one.
        site.clock.advance(MINUTE * 16);
        for _ in 0..6 {
            site.together().await;
            site.clock.advance(Duration::from_secs(2));
        }
        site.pass(MINUTE * 240).await;
        let jobs = site.all_jobs().await;
        let states: Vec<String> = jobs
            .iter()
            .map(|job| {
                format!(
                    "{} ({:?}, {} attempts)",
                    job.state, job.last_error, job.attempts
                )
            })
            .collect();
        let sent = site.sent();
        assert_eq!(sent.len(), 1, "round {round}, jobs: {states:?}");
        assert!(jobs.iter().all(|job| job.state.is_final()), "{states:?}");
        let token = token_of(&sent[0]);
        let used = site
            .users
            .reset_password(&witness, &token, "the owner's own new phrase");
        used.await.expect("the link works");
    }
}

/// A sign-up that the version before queued with a page to go on to, and whoever typed the address
/// chose it: the request is carried out, the owner's link works, and neither the message nor the
/// request says anything of the page. The same while the mail server is away, when the request is
/// written again.
#[corlith_db::test]
async fn by4_a_sign_up_queued_with_a_page_is_sent_without_it(db: Db) {
    let site = site(db.clone()).await;
    let asked = site
        .requests
        .request_registration(SignUp::new("victim@example.com"), None)
        .await;
    assert_eq!(asked.expect("answered"), RequestOutcome::Accepted);
    let id = site.all_jobs().await[0].id;
    let stored = common::payload(&db, id).await.expect("it waits");
    let mut stored: serde_json::Value = serde_json::from_str(&stored).expect("json");
    stored["onward"] = "/a-page-the-stranger-chose".into();
    let older = Query::update()
        .table("jobs")
        .value("payload", stored)
        .and_where(Expr::col("id").eq(id))
        .to_owned();
    db.execute(&older).await.expect("as before");
    site.server.away.store(true, Ordering::SeqCst);
    site.pass(MINUTE * 10).await;
    let kept = common::payload(&db, id).await.expect("it waits");
    assert!(
        kept.contains("waiting") && !kept.contains("stranger"),
        "{kept}"
    );
    site.server.away.store(false, Ordering::SeqCst);
    site.pass(MINUTE * 60).await;
    let sent = site.sent();
    assert_eq!(sent.len(), 1);
    let text = sent[0].text.as_deref().expect("text");
    assert!(!text.contains("stranger"), "{text}");
    let witness = corlith_auth::testing::authorized();
    let token = token_of(&sent[0]);
    let used = site
        .users
        .verify_email(&witness, &token, "newcomer", PASSWORD);
    used.await.expect("the link works");
}
