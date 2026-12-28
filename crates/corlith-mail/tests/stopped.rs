//! Account requests and messages whose attempt was stopped half-way (eighty-third review BX1): by
//! a shutdown, by a lease that ran out, by a crash; and requests asked for again while one waits
//! (BX2).

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use argon2::Params;
use async_trait::async_trait;
use common::{Fixture, count, fixture_using, message, payload};
use corlith_auth::{
    AddressAsk, AuthConfig, NewUser, PasswordHashing, RequestOutcome, Requested, SelfServiceConfig,
    SignUp, Standing, ThrottleConfig, User, UserService,
};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_jobs::testing::InlineRunner;
use corlith_jobs::{JobFilter, JobInfo, JobState, QueueConfig, Worker, WorkerConfig};
use corlith_mail::testing::MemoryTransport;
use corlith_mail::{
    AccountFlows, AccountLinks, AccountRequests, Email, MailNotifier, MailerConfig, QUEUE,
    RESET_QUEUE, RequestKind, SendError, Transport,
};
use tokio::sync::Notify;

const PASSWORD: &str = "correct horse battery staple";
const MINUTE: Duration = Duration::from_secs(60);
/// More than any step with the server may take, and the slack after it.
const SETTLED: Duration = Duration::from_secs(66);

/// What the server does with the next steps.
#[derive(Debug, Clone, Default)]
struct Server {
    taken: MemoryTransport,
    /// It says nothing to a message, or to whoever asks whether it is there.
    silent: Arc<AtomicBool>,
    mute: Arc<AtomicBool>,
    /// It takes the message and then says nothing.
    swallows: Arc<AtomicBool>,
    /// Steps it was silent to.
    begun: Arc<AtomicU32>,
    step: Arc<Notify>,
    /// Lets the steps it is silent to end, as answered.
    answer: Arc<Notify>,
}

impl Server {
    async fn wait(&self) {
        let answer = self.answer.notified();
        self.begun.fetch_add(1, Ordering::SeqCst);
        self.step.notify_one();
        answer.await;
    }
}

#[async_trait]
impl Transport for Server {
    async fn send(&self, email: &Email) -> Result<(), SendError> {
        if self.swallows.load(Ordering::SeqCst) {
            self.taken.send(email).await?;
            self.wait().await;
            return Ok(());
        }
        if self.silent.load(Ordering::SeqCst) {
            self.wait().await;
        }
        self.taken.send(email).await
    }

    async fn reach(&self) -> Result<(), SendError> {
        if self.mute.load(Ordering::SeqCst) {
            self.wait().await;
        }
        self.taken.reach().await
    }
}

/// The flows of an application whose database is slow or fails at a moment of the test's choosing.
struct Flows {
    inner: Arc<dyn AccountFlows>,
    /// The next reset fails before it has looked.
    fails: AtomicBool,
    /// The next reset looks at the account and then takes until `go`.
    halts: AtomicBool,
    looked: Notify,
    go: Notify,
}

#[async_trait]
impl AccountFlows for Flows {
    async fn request_password_reset(
        &self,
        email: &str,
        earlier: Option<&Standing>,
    ) -> corlith_core::Result<Requested> {
        if self.fails.swap(false, Ordering::SeqCst) {
            return Err(corlith_core::Error::internal("the database went away"));
        }
        let found = self.inner.request_password_reset(email, earlier).await;
        if self.halts.swap(false, Ordering::SeqCst) {
            self.looked.notify_one();
            self.go.notified().await;
        }
        found
    }

    async fn request_registration(
        &self,
        sign_up: SignUp,
        earlier: Option<&Standing>,
    ) -> corlith_core::Result<Requested> {
        self.inner.request_registration(sign_up, earlier).await
    }

    async fn request_address(
        &self,
        ask: AddressAsk,
        earlier: Option<&Standing>,
    ) -> corlith_core::Result<Requested> {
        self.inner.request_address(ask, earlier).await
    }

    async fn stands(&self, kind: &RequestKind, earlier: &Standing) -> corlith_core::Result<bool> {
        self.inner.stands(kind, earlier).await
    }

    async fn digest(&self, text: &str) -> corlith_core::Result<String> {
        self.inner.digest(text).await
    }
}

struct Site {
    f: Fixture,
    server: Server,
    flows: Arc<Flows>,
    users: UserService,
    requests: AccountRequests,
}

async fn site(db: Db) -> Site {
    site_with(db, common::config()).await
}

async fn site_with(db: Db, config: MailerConfig) -> Site {
    let server = Server::default();
    let transport = Arc::new(server.clone());
    let f = fixture_using(db, config, transport, server.taken.clone()).await;
    f.db.migrate(corlith_auth::SCHEMA)
        .await
        .expect("auth schema");
    let auth = AuthConfig {
        hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("cheap params"),
        throttle: ThrottleConfig::default(),
    };
    let users = UserService::new(f.db.clone(), auth)
        .with_self_service(SelfServiceConfig::default(), Arc::new(MailNotifier::new()));
    let flows = Arc::new(Flows {
        inner: corlith_mail::testing::ungated_flows(users.clone()),
        fails: AtomicBool::new(false),
        halts: AtomicBool::new(false),
        looked: Notify::new(),
        go: Notify::new(),
    });
    let accounts = f.mint.module("accounts", corlith_mail::grants());
    let requests = AccountRequests::new(
        f.mailer.clone(),
        accounts.expect("valid"),
        Arc::clone(&flows) as Arc<dyn AccountFlows>,
        "Example",
        AccountLinks::new("https://site.example"),
    )
    .expect("registers");
    Site {
        f,
        server,
        flows,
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

    /// A worker takes up what is due, and is shut down while the server says nothing.
    async fn shut_down_half_way(&self) {
        let config = WorkerConfig {
            queues: vec![QueueConfig::new(QUEUE, 1), QueueConfig::new(RESET_QUEUE, 1)],
            shutdown_grace: Duration::ZERO,
            ..WorkerConfig::default()
        };
        let worker = Worker::start(self.f.jobs.clone(), config).expect("starts");
        self.server.step.notified().await;
        assert_eq!(worker.shutdown().await.released, 1);
    }

    /// An attempt begins and its server says nothing, until its lease has run out and the job is
    /// free for the next one. The attempt goes on all the same.
    async fn loses_its_lease(&self) -> tokio::task::JoinHandle<()> {
        let runner = InlineRunner::new(self.f.jobs.clone());
        let attempt = tokio::spawn(async move {
            runner.run_due().await.expect("runs");
        });
        self.server.step.notified().await;
        self.f.clock.advance(SETTLED);
        assert_eq!(self.f.runner.recover().await.expect("recovers"), 1);
        attempt
    }

    async fn pass(&self, time: Duration) {
        let mut left = time;
        while !left.is_zero() {
            self.f.runner.run_due().await.expect("runs");
            let step = left.min(MINUTE);
            self.f.clock.advance(step);
            left -= step;
        }
        self.f.runner.run_due().await.expect("runs");
    }

    async fn jobs(&self) -> Vec<JobInfo> {
        let listed = self.f.jobs.list(&JobFilter::default()).await;
        listed.expect("lists")
    }

    async fn only_job(&self) -> JobInfo {
        let mut jobs = self.jobs().await;
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        jobs.pop().expect("one")
    }

    async fn waiting(&self) -> serde_json::Value {
        let stored = payload(&self.f.db, self.only_job().await.id).await;
        let stored = stored.expect("a payload");
        let stored: serde_json::Value = serde_json::from_str(&stored).expect("json");
        stored["waiting"].clone()
    }

    fn sent(&self) -> usize {
        self.server.taken.sent().len()
    }
}

/// Counted once, and tried again: the person gets the link.
#[corlith_db::test]
async fn a_request_stopped_by_a_shutdown_is_tried_again(db: Db) {
    let site = site(db.clone()).await;
    let ann = site.user("ann").await;
    site.server.silent.store(true, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    site.shut_down_half_way().await;
    let waiting = site.waiting().await;
    assert_eq!(waiting["standing"]["account"], serde_json::json!(ann.id));
    assert_eq!(waiting["cut_off"], 0, "nobody has looked yet");
    site.server.silent.store(false, Ordering::SeqCst);

    // The send that was stopped might still be going on, as far as the next attempt knows.
    let report = site.f.runner.run_due().await.expect("runs");
    assert_eq!((report.deferred, site.sent()), (1, 0), "{report:?}");
    site.f.clock.advance(SETTLED);
    assert_eq!(site.f.runner.run_due().await.expect("runs").succeeded, 1);
    assert_eq!(site.sent(), 1);
    assert_eq!(count(&db, "login_attempts").await, 1, "counted once");
}

/// Each of them may have sent it: three, and no more.
#[corlith_db::test]
async fn a_request_stopped_three_times_ends_and_says_what_may_have_been(db: Db) {
    // It is not the allowance of the inbox that ends it.
    let config = MailerConfig {
        per_recipient_per_hour: 100,
        ..common::config()
    };
    let site = site_with(db, config).await;
    site.user("ann").await;
    site.server.silent.store(true, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    for stopped in 0..3 {
        assert_eq!(site.server.begun.load(Ordering::SeqCst), stopped);
        site.shut_down_half_way().await;
        site.f.clock.advance(SETTLED);
    }
    assert_eq!(site.waiting().await["cut_off"], 2);
    site.server.silent.store(false, Ordering::SeqCst);
    site.pass(MINUTE * 240).await;
    let job = site.only_job().await;
    assert_eq!((job.state, site.sent()), (JobState::Dead, 0));
    let why = job.last_error.expect("a reason");
    assert!(why.contains("may have sent the message"), "{why}");
}

/// The attempt that finds what a stopped one left fails itself before it sends: the send that was
/// stopped is counted all the same.
#[corlith_db::test]
async fn a_stopped_send_stays_counted_when_the_next_attempt_fails(db: Db) {
    let site = site(db).await;
    site.user("ann").await;
    site.server.silent.store(true, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    site.shut_down_half_way().await;
    site.f.clock.advance(SETTLED);
    site.flows.fails.store(true, Ordering::SeqCst);
    assert_eq!(site.f.runner.run_due().await.expect("runs").retried, 1);
    assert_eq!(site.waiting().await["cut_off"], 1);
}

/// An attempt stopped while it asked whether the server is there has sent nothing.
#[corlith_db::test]
async fn a_stop_before_the_message_was_handed_over_counts_for_nothing(db: Db) {
    let site = site(db).await;
    site.user("ann").await;
    let refused = SendError::transient("451 try again later");
    site.server.taken.fail_next(refused);
    site.asks_for_a_reset("ann@example.com").await;
    site.f.runner.run_due().await.expect("runs");
    site.server.mute.store(true, Ordering::SeqCst);
    for _ in 0..5 {
        site.f.clock.advance(MINUTE);
        site.shut_down_half_way().await;
        assert_eq!(site.waiting().await["cut_off"], 0);
    }
    site.server.mute.store(false, Ordering::SeqCst);
    site.pass(MINUTE).await;
    assert_eq!(site.sent(), 1);
}

/// The lease ran out and another attempt has sent the message. The first one, whose send comes to
/// nothing, changes nothing of that; and what it left does not make the job read as done before.
#[corlith_db::test]
async fn a_request_whose_attempt_lost_its_lease_is_sent_by_the_next(db: Db) {
    let site = site(db).await;
    site.user("ann").await;
    site.server.silent.store(true, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    let first = site.loses_its_lease().await;
    site.server.silent.store(false, Ordering::SeqCst);
    site.server
        .taken
        .fail_next(SendError::transient("451 try again later"));
    site.f.runner.run_due().await.expect("runs");
    assert_eq!(site.waiting().await["cut_off"], 1);
    site.server
        .taken
        .fail_next(SendError::cut_off("the connection broke"));
    site.server.answer.notify_waiters();
    first.await.expect("ended");
    assert_eq!(site.waiting().await["cut_off"], 1, "the first says no more");
    site.pass(MINUTE * 10).await;
    assert_eq!(
        (site.only_job().await.state, site.sent()),
        (JobState::Succeeded, 1)
    );
}

/// The message went out and is recorded; only the end of the job is not. It is not sent again.
#[corlith_db::test]
async fn a_request_that_was_sent_before_its_lease_was_lost_is_done(db: Db) {
    let site = site(db).await;
    site.user("ann").await;
    site.server.swallows.store(true, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    let first = site.loses_its_lease().await;
    site.server.answer.notify_waiters();
    first.await.expect("ended");
    assert_eq!(site.only_job().await.state, JobState::Succeeded);
    assert_eq!(site.sent(), 1);
}

/// A message of a module is no other: what its stopped attempt left does not read as sent.
#[corlith_db::test]
async fn a_message_stopped_half_way_is_sent_again(db: Db) {
    let site = site(db).await;
    let mail = message("bob@example.com", "Hello");
    site.server.silent.store(true, Ordering::SeqCst);
    site.f.mailer.send(mail.clone()).await.expect("queued");
    site.shut_down_half_way().await;
    site.server.silent.store(false, Ordering::SeqCst);
    assert_eq!(site.f.runner.run_due().await.expect("runs").deferred, 1);
    site.f.clock.advance(SETTLED);
    assert_eq!(site.f.runner.run_due().await.expect("runs").succeeded, 1);
    let sent = site.server.taken.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].message_id, mail.message_id);
}

/// An older version claimed the whole request and wrote nothing down: its send counts.
#[corlith_db::test]
async fn what_an_attempt_of_an_older_version_left_counts(db: Db) {
    let site = site(db.clone()).await;
    site.user("ann").await;
    site.server.silent.store(true, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    site.shut_down_half_way().await;
    let job = site.only_job().await.id;
    let older = serde_json::json!({
        "kind": { "kind": "password_reset", "email": "ann@example.com" }, "client_ip": null
    });
    let older = Query::update()
        .table("jobs")
        .value("payload", older)
        .and_where(Expr::col("id").eq(job))
        .to_owned();
    db.execute(&older).await.expect("written");
    site.server.silent.store(false, Ordering::SeqCst);
    site.f.clock.advance(SETTLED);
    let refused = SendError::transient("451 try again later");
    site.server.taken.fail_next(refused);
    site.f.runner.run_due().await.expect("runs");
    assert_eq!(site.waiting().await["cut_off"], 1);
    site.pass(MINUTE).await;
    assert_eq!(site.sent(), 1);
}

/// Neither step with the server takes so long that an attempt has no time for both, whatever the
/// settings say.
#[corlith_db::test]
async fn both_steps_with_the_server_fit_into_an_attempt(db: Db) {
    #[derive(Debug)]
    struct Patient(Server);
    #[async_trait]
    impl Transport for Patient {
        async fn send(&self, email: &Email) -> Result<(), SendError> {
            self.0.send(email).await
        }
        fn patience(&self) -> Duration {
            Duration::from_secs(3600)
        }
    }
    common::migrate(&db).await;
    let server = Server::default();
    server.silent.store(true, Ordering::SeqCst);
    let config = corlith_jobs::JobsConfig {
        timeout: Duration::from_millis(1500),
        ..corlith_jobs::JobsConfig::default()
    };
    let (jobs, mint) = corlith_jobs::Jobs::builder(db).config(config).build();
    let mailer = corlith_mail::Mailer::new(
        jobs.clone(),
        mint.module("mail", corlith_mail::grants()).expect("valid"),
        Arc::new(Patient(server)),
        corlith_mail::Templates::with_defaults(),
        common::config(),
    )
    .expect("mailer");
    let mail = message("bob@example.com", "Hello");
    mailer.send(mail).await.expect("queued");
    let report = InlineRunner::new(jobs.clone()).run_due().await;
    let report = report.expect("runs");
    assert_eq!((report.timed_out, report.retried), (0, 1), "{report:?}");
    let job = jobs.list(&JobFilter::default()).await.expect("lists");
    let why = job[0].last_error.clone().expect("a reason");
    assert!(why.contains("did not complete within 0.5s"), "{why}");
}

/// Asked for again in an outage, over and over, the same request stays one: one message, counted
/// once, its tries where they were. So it is while its message is under way.
#[corlith_db::test]
async fn asking_again_and_again_costs_the_request_that_waits_nothing(db: Db) {
    let site = site(db.clone()).await;
    site.user("ann").await;
    for _ in 0..3 {
        let refused = SendError::transient("451 try again later");
        site.server.taken.fail_next(refused);
    }
    site.asks_for_a_reset("ann@example.com").await;
    site.pass(MINUTE * 2).await;
    let first = site.only_job().await;
    assert_eq!((first.state, first.attempts), (JobState::Pending, 3));
    for _ in 0..10 {
        site.asks_for_a_reset("Ann@example.com").await;
        site.f.runner.run_due().await.expect("runs");
    }
    let jobs = site.jobs().await;
    let waits: Vec<_> = jobs
        .iter()
        .filter(|job| job.state == JobState::Pending)
        .collect();
    assert_eq!(waits.len(), 1);
    assert_eq!((waits[0].id, waits[0].attempts), (first.id, 3));
    assert_eq!(count(&db, "login_attempts").await, 1);

    // The next attempt is under way when it is asked for once more.
    site.server.silent.store(true, Ordering::SeqCst);
    site.f.clock.advance(MINUTE * 5);
    let jobs = site.f.jobs.clone();
    let under_way = tokio::spawn(async move { InlineRunner::new(jobs).run_due().await });
    site.server.step.notified().await;
    site.asks_for_a_reset("ann@example.com").await;
    site.server.silent.store(false, Ordering::SeqCst);
    assert_eq!(site.f.runner.run_due().await.expect("runs").cancelled, 1);
    site.server.answer.notify_waiters();
    under_way.await.expect("ended").expect("runs");
    site.pass(MINUTE * 60).await;
    assert_eq!(site.sent(), 1);
    assert_eq!(count(&db, "login_attempts").await, 1);
}

/// Asked for after a change, while the first request has looked at the account before that change
/// and has not written down yet what it found: the second waits until it has, and is carried out.
#[corlith_db::test]
async fn asking_after_a_change_that_a_running_request_did_not_see(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    site.flows.halts.store(true, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    let jobs = site.f.jobs.clone();
    let first = tokio::spawn(async move { InlineRunner::new(jobs).run_due().await });
    site.flows.looked.notified().await;
    let witness = corlith_auth::testing::authorized();
    let changed = site
        .users
        .set_password(&witness, ann.id, "a quite different phrase");
    changed.await.expect("changed");
    site.asks_for_a_reset("ann@example.com").await;
    let second = site.f.runner.run_due().await.expect("runs");
    assert_eq!((second.deferred, second.cancelled), (1, 0), "{second:?}");
    let refused = SendError::transient("451 try again later");
    site.server.taken.fail_next(refused);
    site.flows.go.notify_one();
    first.await.expect("ended").expect("runs");
    site.pass(MINUTE * 5).await;
    assert_eq!(site.sent(), 1);
    let mut states: Vec<_> = site.jobs().await.iter().map(|job| job.state).collect();
    states.sort_by_key(|state| state.as_str());
    assert_eq!(states, [JobState::Cancelled, JobState::Succeeded]);
}

/// A request made after a change is counted like any other: past the limit it brings nothing, and
/// the one it took the place of does not come back.
#[corlith_db::test]
async fn a_request_after_a_change_is_counted_as_its_own(db: Db) {
    let site = site(db.clone()).await;
    let ann = site.user("ann").await;
    let witness = corlith_auth::testing::authorized();
    for n in 0..5 {
        for _ in 0..4 {
            let refused = SendError::transient("451 try again later");
            site.server.taken.fail_next(refused);
        }
        site.asks_for_a_reset("ann@example.com").await;
        site.pass(MINUTE).await;
        let next = format!("a quite different phrase {n}");
        let changed = site.users.set_password(&witness, ann.id, &next);
        changed.await.expect("changed");
    }
    assert_eq!(
        count(&db, "login_attempts").await,
        3,
        "three within the hour"
    );
    site.server.taken.recover();
    site.pass(MINUTE * 30).await;
    assert_eq!(site.sent(), 0, "each is over since the last change");
    assert!(
        site.jobs()
            .await
            .iter()
            .all(|job| job.state == JobState::Cancelled)
    );
}

/// The same with a sign-up: the one that waited is deleted, and the address signs up again.
#[corlith_db::test]
async fn a_sign_up_asked_for_after_its_account_was_deleted_is_carried_out(db: Db) {
    let site = site(db).await;
    let signs_up = || async {
        let sign_up = SignUp::new("new@example.com");
        let asked = site.requests.request_registration(sign_up, None).await;
        assert_eq!(asked.expect("answered"), RequestOutcome::Accepted);
    };
    for _ in 0..4 {
        let refused = SendError::transient("451 try again later");
        site.server.taken.fail_next(refused);
    }
    signs_up().await;
    site.pass(MINUTE).await;
    let pending = site.users.find_by_email("new@example.com").await;
    let pending = pending.expect("reads").expect("waits").id;
    let witness = corlith_auth::testing::authorized();
    let deleted = site.users.delete(&witness, pending).await;
    deleted.expect("deleted");
    signs_up().await;
    site.server.taken.recover();
    site.pass(MINUTE * 60).await;
    assert_eq!(site.sent(), 1);
}
