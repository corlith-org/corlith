//! Attacks of the eighty-third review on account mail that waits out an outage: what ends a
//! request that waits, what a link is worth that goes out while the account changes, an attempt
//! that is stopped half-way, what a refund gives back, and what goes into the message.

mod common;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use argon2::Params;
use async_trait::async_trait;
use chrono::DateTime;
use common::{count, payload};
use corlith_auth::{
    AddressAsk, AuthConfig, NewRole, NewUser, PasswordHashing, RequestOutcome, RoleService,
    SelfServiceConfig, SignUp, ThrottleConfig, User, UserService,
};
use corlith_core::PermissionRegistry;
use corlith_db::Db;
use corlith_jobs::testing::{InlineRunner, ManualClock};
use corlith_jobs::{JobFilter, JobInfo, JobState, Jobs, JobsConfig};
use corlith_mail::testing::MemoryTransport;
use corlith_mail::{
    AccountLinks, AccountRequests, Email, MailNotifier, Mailer, MailerConfig, SendError, Templates,
    Transport,
};

const PASSWORD: &str = "correct horse battery staple";
const MINUTE: Duration = Duration::from_secs(60);

type Step = Pin<Box<dyn Future<Output = ()> + Send>>;

/// A mail server that can be told to do something while a message is under way, to fall silent,
/// or to refuse the next message without a doubt.
#[derive(Debug, Clone, Default)]
struct Server {
    taken: MemoryTransport,
    silent: Arc<AtomicBool>,
    refuse: Arc<AtomicU32>,
    cut_off: Arc<AtomicU32>,
    meanwhile: Arc<tokio::sync::Mutex<Option<StepBox>>>,
}

struct StepBox(Step);

impl std::fmt::Debug for StepBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a step")
    }
}

impl Server {
    async fn meanwhile(&self, step: impl Future<Output = ()> + Send + 'static) {
        *self.meanwhile.lock().await = Some(StepBox(Box::pin(step)));
    }
}

#[async_trait]
impl Transport for Server {
    async fn send(&self, email: &Email) -> Result<(), SendError> {
        if self.silent.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        let step = self.meanwhile.lock().await.take();
        if let Some(StepBox(step)) = step {
            step.await;
        }
        if self.refuse.load(Ordering::SeqCst) > 0 {
            self.refuse.fetch_sub(1, Ordering::SeqCst);
            return Err(SendError::transient("451 try again later"));
        }
        if self.cut_off.load(Ordering::SeqCst) > 0 {
            self.cut_off.fetch_sub(1, Ordering::SeqCst);
            return Err(SendError::cut_off("the connection broke after the message"));
        }
        self.taken.send(email).await
    }
}

struct Site {
    db: Db,
    jobs: Jobs,
    clock: ManualClock,
    runner: InlineRunner,
    server: Server,
    mailer: Mailer,
    users: UserService,
    requests: AccountRequests,
}

async fn site(db: Db) -> Site {
    site_with(db, common::config(), JobsConfig::default(), "Example").await
}

async fn site_with(db: Db, config: MailerConfig, mut jobs_config: JobsConfig, name: &str) -> Site {
    common::migrate(&db).await;
    db.migrate(corlith_auth::SCHEMA).await.expect("auth schema");
    let clock =
        ManualClock::starting_at(DateTime::from_timestamp(1_800_000_000, 0).expect("valid"));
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
        config,
    )
    .expect("mailer");
    let auth = AuthConfig {
        hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("cheap params"),
        throttle: ThrottleConfig::default(),
    };
    let users = UserService::new(db.clone(), auth)
        .with_self_service(SelfServiceConfig::default(), Arc::new(MailNotifier::new()));
    let requests = AccountRequests::new(
        mailer.clone(),
        mint.module("accounts", corlith_mail::grants())
            .expect("valid"),
        corlith_mail::testing::ungated_flows(users.clone()),
        name,
        AccountLinks::new("https://site.example"),
    )
    .expect("registers");
    Site {
        runner: InlineRunner::new(jobs.clone()),
        db,
        jobs,
        clock,
        server,
        mailer,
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

    async fn asks_for_an_address(&self, user: &User, address: &str) {
        let ask = AddressAsk {
            account: user.id,
            credential_epoch: self.users.credential_epoch(user.id).await.expect("epoch"),
            address: address.to_owned(),
        };
        let asked = self.requests.request_address(ask, &user.email).await;
        assert_eq!(asked.expect("answered"), RequestOutcome::Accepted);
    }

    /// The server refuses every message for `time`, then takes them again.
    async fn outage(&self, time: Duration) {
        self.server.refuse.store(100_000, Ordering::SeqCst);
        self.pass(time).await;
        self.server.refuse.store(0, Ordering::SeqCst);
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

    async fn all_jobs(&self) -> Vec<JobInfo> {
        let listed = self.jobs.list(&JobFilter::default()).await;
        listed.expect("lists")
    }

    async fn only_job(&self) -> JobInfo {
        let mut jobs = self.all_jobs().await;
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        jobs.pop().expect("one")
    }

    fn sent(&self) -> Vec<Email> {
        self.server.taken.sent()
    }

    fn sent_to(&self, address: &str) -> usize {
        let sent = self.sent();
        let to = |mail: &&Email| mail.to.iter().any(|to| to.to_string().contains(address));
        sent.iter().filter(to).count()
    }
}

/// The token of the link in `text`.
fn link_in(text: &str) -> String {
    let (_, token) = text.split_once("?token=").expect("a link");
    token
        .chars()
        .take_while(|c| c.is_ascii_hexdigit() || *c == '.')
        .collect()
}

fn token_of(mail: &Email) -> String {
    link_in(mail.text.as_deref().expect("text"))
}

async fn role(db: &Db, name: &str) {
    let registry = Arc::new(PermissionRegistry::new());
    let roles = RoleService::new(db.clone(), registry);
    let new = NewRole {
        name: name.into(),
        label: name.into(),
        position: 5,
        is_admin: false,
    };
    let witness = corlith_auth::testing::authorized();
    roles.create(&witness, new).await.expect("a role");
}

// ---------------------------------------------------------------------------------------------
// What ends a request that waits
// ---------------------------------------------------------------------------------------------

/// "A new password, another address, status or role change the epoch": the role is the one the
/// batch's own tests leave out.
#[corlith_db::test]
async fn a_reset_that_waits_ends_with_a_change_of_roles(db: Db) {
    let site = site(db.clone()).await;
    let ann = site.user("ann").await;
    role(&db, "editor").await;
    site.asks_for_a_reset("ann@example.com").await;
    site.outage(MINUTE * 30).await;
    let witness = corlith_auth::testing::authorized();
    let assigned = site.users.assign_roles(&witness, ann.id, ["editor"]).await;
    assigned.expect("assigned");
    site.pass(MINUTE * 20).await;
    assert_eq!(site.sent().len(), 0, "no link after the roles changed");
    let job = site.only_job().await;
    assert_eq!(job.state, JobState::Cancelled, "{job:?}");
    assert_eq!(payload(&site.db, job.id).await, None);
}

/// A request somebody cancelled sends nothing when the server is back, keeps no payload and
/// cannot be tried again by hand.
#[corlith_db::test]
async fn a_request_cancelled_while_it_waits_is_gone_for_good(db: Db) {
    let site = site(db).await;
    site.user("ann").await;
    site.asks_for_a_reset("ann@example.com").await;
    site.server.refuse.store(100_000, Ordering::SeqCst);
    site.pass(MINUTE * 30).await;
    let job = site.only_job().await;
    assert_eq!(job.state, JobState::Pending);
    site.jobs.cancel(job.id).await.expect("cancelled");
    site.server.refuse.store(0, Ordering::SeqCst);
    site.pass(MINUTE * 240).await;
    assert_eq!(site.sent().len(), 0);
    let job = site.only_job().await;
    assert_eq!(job.state, JobState::Cancelled);
    assert_eq!(
        payload(&site.db, job.id).await,
        None,
        "nothing of it is kept"
    );
    assert!(!job.can_retry());
    assert!(site.jobs.retry(job.id).await.is_err());
    // Nor is one that waited three hours in vain.
    site.asks_for_a_reset("ann@example.com").await;
    site.server.refuse.store(100_000, Ordering::SeqCst);
    site.pass(MINUTE * 200).await;
    let dead = site.all_jobs().await;
    let dead = dead.iter().find(|job| job.state == JobState::Dead);
    let dead = dead.expect("given up");
    assert_eq!(payload(&site.db, dead.id).await, None);
    assert!(site.jobs.retry(dead.id).await.is_err());
}

// ---------------------------------------------------------------------------------------------
// Between the check and the send
// ---------------------------------------------------------------------------------------------

/// The password changes while the message with the link is under way: the link that arrives
/// afterwards opens nothing.
#[corlith_db::test]
async fn a_link_under_way_while_the_password_changes_is_dead(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    let users = site.users.clone();
    site.server
        .meanwhile(async move {
            let witness = corlith_auth::testing::authorized();
            let changed = users.set_password(&witness, ann.id, "a quite different phrase");
            changed.await.expect("changed");
        })
        .await;
    site.asks_for_a_reset("ann@example.com").await;
    site.pass(MINUTE).await;
    let sent = site.sent();
    assert_eq!(sent.len(), 1, "it was under way already");
    let witness = corlith_auth::testing::authorized();
    let token = token_of(&sent[0]);
    let used = site
        .users
        .reset_password(&witness, &token, "the attacker's own phrase");
    assert!(used.await.is_err(), "a link from before the change works");
}

/// The same for a change of roles, and for a link to confirm an address.
#[corlith_db::test]
async fn a_link_under_way_while_the_roles_change_is_dead(db: Db) {
    let site = site(db.clone()).await;
    let ann = site.user("ann").await;
    role(&db, "editor").await;
    let users = site.users.clone();
    site.server
        .meanwhile(async move {
            let witness = corlith_auth::testing::authorized();
            let assigned = users.assign_roles(&witness, ann.id, ["editor"]).await;
            assigned.expect("assigned");
        })
        .await;
    site.asks_for_a_reset("ann@example.com").await;
    site.pass(MINUTE).await;
    let witness = corlith_auth::testing::authorized();
    let reset = site.sent().pop().expect("under way already");
    let token = token_of(&reset);
    let used = site
        .users
        .reset_password(&witness, &token, "the attacker's own phrase");
    assert!(
        used.await.is_err(),
        "a reset link from before the change works"
    );

    let users = site.users.clone();
    site.server
        .meanwhile(async move {
            let witness = corlith_auth::testing::authorized();
            let assigned = users.assign_roles(&witness, ann.id, Vec::<String>::new());
            assigned.await.expect("taken away");
        })
        .await;
    site.asks_for_an_address(&ann, "later@example.com").await;
    site.pass(MINUTE).await;
    let link = site.server.taken.last_to("later@example.com");
    let link = link.expect("under way already");
    let token = token_of(&link);
    let used = site.users.confirm_address(&witness, ann.id, &token);
    assert!(
        used.await.is_err(),
        "an address link from before the change works"
    );
}

/// An administrator ends the account's sessions (it may be in other hands) while a reset link is
/// under way. What the request that waits does and what the link does are told apart here: the
/// first ends, the second is as it always was.
#[corlith_db::test]
async fn a_reset_link_under_way_while_sessions_are_ended(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    let users = site.users.clone();
    site.server
        .meanwhile(async move {
            let witness = corlith_auth::testing::authorized();
            users.end_sessions(&witness, ann.id).await.expect("ended");
        })
        .await;
    site.asks_for_a_reset("ann@example.com").await;
    site.pass(MINUTE).await;
    let witness = corlith_auth::testing::authorized();
    let reset = site.sent().pop().expect("under way already");
    let token = token_of(&reset);
    let used = site
        .users
        .reset_password(&witness, &token, "another long enough phrase");
    // Not new, and no finding: `end_sessions` keeps reset links. Written down so that a change
    // of it is seen.
    assert!(used.await.is_ok(), "ending sessions now voids reset links");
}

// ---------------------------------------------------------------------------------------------
// BX1: an attempt that is stopped half-way
// ---------------------------------------------------------------------------------------------

/// The server takes the connection and says nothing, for longer than an attempt may take (or the
/// site is restarted while the message is under way). The attempt is stopped with its claim, and
/// the next one takes the request for carried out.
#[corlith_db::test]
async fn bx1_an_attempt_stopped_half_way_does_not_read_as_done(db: Db) {
    let config = JobsConfig {
        timeout: Duration::from_secs(1),
        ..JobsConfig::default()
    };
    let site = site_with(db, common::config(), config, "Example").await;
    site.user("ann").await;
    site.server.silent.store(true, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    site.runner.run_due().await.expect("runs");
    let job = site.only_job().await;
    assert_eq!(job.state, JobState::Pending, "to be tried again: {job:?}");
    // The server is back.
    site.server.silent.store(false, Ordering::SeqCst);
    site.pass(MINUTE * 240).await;
    let job = site.only_job().await;
    let sent = site.sent().len();
    assert!(
        sent == 1 || job.state != JobState::Succeeded,
        "{sent} messages, and the job is {} after {} attempts: {:?}",
        job.state,
        job.attempts,
        job.last_error
    );
}

// ---------------------------------------------------------------------------------------------
// BX2: the address asked for last
// ---------------------------------------------------------------------------------------------

/// Ann asks for a first address, then for a second, then thinks better of it and asks for the
/// first again, all while the mail server is away. The address she asked for last gets the link.
#[corlith_db::test]
async fn bx2_the_address_asked_for_last_gets_the_link(db: Db) {
    let site = site(db.clone()).await;
    let ann = site.user("ann").await;
    site.server.refuse.store(100_000, Ordering::SeqCst);
    site.asks_for_an_address(&ann, "first@example.com").await;
    // Half an hour into the outage the request is tried every quarter of an hour.
    site.pass(MINUTE * 30).await;
    site.asks_for_an_address(&ann, "second@example.com").await;
    site.pass(MINUTE * 2).await;
    site.asks_for_an_address(&ann, "first@example.com").await;
    site.pass(MINUTE * 2).await;
    site.server.refuse.store(0, Ordering::SeqCst);
    site.pass(MINUTE * 240).await;
    let to = |address| site.sent_to(address);
    let states: Vec<String> = site
        .all_jobs()
        .await
        .iter()
        .map(|job| format!("{} ({:?})", job.state, job.last_error))
        .collect();
    assert_eq!(
        (to("first@example.com"), to("second@example.com")),
        (1, 0),
        "jobs: {states:?}"
    );
}

/// The same cause with a reset. An administrator sets a new password for Ann while her request
/// waits; she does not know it, so she asks for a reset again. That request, made after the
/// change, is answered like any other and must bring her a link.
#[corlith_db::test]
async fn bx2_a_reset_asked_for_after_the_change_is_not_dropped_with_the_one_before(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    site.server.refuse.store(100_000, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    site.pass(MINUTE * 30).await;
    let witness = corlith_auth::testing::authorized();
    let changed = site
        .users
        .set_password(&witness, ann.id, "a quite different phrase");
    changed.await.expect("changed");
    site.asks_for_a_reset("ann@example.com").await;
    site.server.refuse.store(0, Ordering::SeqCst);
    site.pass(MINUTE * 240).await;
    let states: Vec<String> = site
        .all_jobs()
        .await
        .iter()
        .map(|job| format!("{} ({:?})", job.state, job.last_error))
        .collect();
    assert_eq!(site.sent_to("ann@example.com"), 1, "jobs: {states:?}");
    let token = token_of(&site.sent()[0]);
    let reset = site
        .users
        .reset_password(&witness, &token, "another long enough phrase");
    reset.await.expect("the link works");
}

// ---------------------------------------------------------------------------------------------
// Refunds
// ---------------------------------------------------------------------------------------------

/// Whatever fails in between, an inbox gets no more than its allowance within the hour.
#[corlith_db::test]
async fn failed_sends_give_an_inbox_no_more_than_its_allowance(db: Db) {
    let config = MailerConfig {
        per_recipient_per_hour: 2,
        max_attempts: 10,
        ..common::config()
    };
    let site = site_with(db, config, JobsConfig::default(), "Example").await;
    // Twelve messages within fifty minutes; every other attempt is refused.
    for n in 0..12 {
        let mail = common::message("bob@example.com", &format!("Number {n}"));
        site.mailer.send(mail).await.expect("queued");
        site.server.refuse.store(1, Ordering::SeqCst);
        site.pass(MINUTE * 4).await;
    }
    assert_eq!(site.sent_to("bob@example.com"), 2);
    // The next hour has its own two.
    site.server.refuse.store(0, Ordering::SeqCst);
    site.pass(MINUTE * 60).await;
    assert_eq!(site.sent_to("bob@example.com"), 4);
}

/// A message is counted in the last second of an hour and refused in the first of the next, when
/// the inbox has had the new hour's allowance already. What is given back is the old hour's, not
/// a third message of the new one.
#[corlith_db::test]
async fn a_refund_is_of_the_hour_that_was_charged(db: Db) {
    let config = MailerConfig {
        per_recipient_per_hour: 2,
        max_attempts: 10,
        ..common::config()
    };
    let site = site_with(db, config, JobsConfig::default(), "Example").await;
    // The clock starts on the hour.
    site.clock.advance(Duration::from_secs(3599));
    let first = common::message("bob@example.com", "The first");
    site.mailer.send(first).await.expect("queued");
    let (clock, mailer) = (site.clock.clone(), site.mailer.clone());
    let (inner, refuse) = (
        InlineRunner::new(site.jobs.clone()),
        site.server.refuse.clone(),
    );
    site.server
        .meanwhile(async move {
            clock.advance(Duration::from_secs(2));
            for n in 0..2 {
                let mail = common::message("bob@example.com", &format!("New hour {n}"));
                mailer.send(mail).await.expect("queued");
            }
            inner.run_due().await.expect("runs");
            // And the message under way is refused.
            refuse.store(1, Ordering::SeqCst);
        })
        .await;
    site.runner.run_due().await.expect("runs");
    assert_eq!(site.sent_to("bob@example.com"), 2, "the new hour's two");
    let more = common::message("bob@example.com", "One too many");
    site.mailer.send(more).await.expect("queued");
    site.pass(MINUTE * 50).await;
    assert_eq!(
        site.sent_to("bob@example.com"),
        2,
        "a third within the hour"
    );
}

/// A send that broke off may have arrived, so it stays counted: two of them use up an allowance
/// of two, and the third try waits for the next hour. (No test of the batch fails when such a
/// send is given back like one that was refused.)
#[corlith_db::test]
async fn a_send_that_was_cut_off_stays_counted(db: Db) {
    let config = MailerConfig {
        per_recipient_per_hour: 2,
        ..common::config()
    };
    let site = site_with(db, config, JobsConfig::default(), "Example").await;
    site.user("ann").await;
    site.server.cut_off.store(2, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    site.pass(MINUTE * 30).await;
    assert_eq!(site.sent().len(), 0, "a third within the hour");
    site.pass(MINUTE * 45).await;
    assert_eq!(site.sent_to("ann@example.com"), 1, "in the next hour");
}

// ---------------------------------------------------------------------------------------------
// What is shown and kept
// ---------------------------------------------------------------------------------------------

/// What the job pages, the tools and the hooks are given of a request that waits (`JobInfo`)
/// names neither the address nor the account, and the payload that is kept holds no token.
#[corlith_db::test]
async fn what_is_told_of_a_request_that_waits_names_nobody(db: Db) {
    let site = site(db.clone()).await;
    let ann = site.user("ann").await;
    site.asks_for_a_reset("ann@example.com").await;
    site.asks_for_a_reset("nobody@example.com").await;
    site.server.refuse.store(100_000, Ordering::SeqCst);
    site.pass(MINUTE * 40).await;
    let jobs = site.all_jobs().await;
    assert_eq!(jobs.len(), 2);
    for job in &jobs {
        let told = serde_json::to_string(job).expect("serializes");
        assert!(!told.contains("example.com"), "{told}");
        assert!(!told.contains(&ann.id.to_string()), "{told}");
        assert!(!told.contains("unique_key"), "{told}");
        let attempts = site.jobs.attempts(job.id).await.expect("attempts");
        let told = serde_json::to_string(&attempts).expect("serializes");
        assert!(!told.contains("example.com") && !told.contains(&ann.id.to_string()));
        if let Some(kept) = payload(&db, job.id).await {
            assert!(!kept.contains("token"), "{kept}");
        }
    }
    // Info, not a finding: which of the two has an account is seen by the state alone.
    let waits = jobs.iter().filter(|job| job.state == JobState::Pending);
    assert_eq!(waits.count(), 1);
    assert_eq!(count(&db, "login_attempts").await, 2);
}

/// A reset, a sign-up and another account's wish for the address, all for one inbox in an outage:
/// what the inbox gets when the server is back.
#[corlith_db::test]
async fn several_kinds_for_one_inbox_after_an_outage(db: Db) {
    let config = MailerConfig {
        per_recipient_per_hour: 1,
        ..common::config()
    };
    let site = site_with(db, config, JobsConfig::default(), "Example").await;
    site.user("ann").await;
    let bob = site.user("bob").await;
    site.server.refuse.store(100_000, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    let asked = site
        .requests
        .request_registration(SignUp::new("ann@example.com"), None)
        .await;
    assert_eq!(asked.expect("answered"), RequestOutcome::Accepted);
    site.asks_for_an_address(&bob, "ann@example.com").await;
    site.pass(MINUTE * 30).await;
    assert_eq!(site.sent().len(), 0);
    site.server.refuse.store(0, Ordering::SeqCst);
    site.pass(MINUTE * 20).await;
    // Info: the allowance of an inbox is one for each class of mail, not one together.
    assert_eq!(site.sent_to("ann@example.com"), 3);
}

// ---------------------------------------------------------------------------------------------
// What goes into the message
// ---------------------------------------------------------------------------------------------

/// A site name written to break out of the message: markup, template syntax, a second header.
#[corlith_db::test]
async fn a_hostile_site_name_stays_text_in_account_mail(db: Db) {
    let name = "Shop\"><a href=\"https://evil.example/\">sign in here</a><script>x</script> \
                {{ link }} {% for a in b %}{% endfor %} </td></tr>";
    let site = site_with(db, common::config(), JobsConfig::default(), name).await;
    let ann = site.user("ann").await;
    site.asks_for_a_reset("ann@example.com").await;
    let asked = site
        .requests
        .request_registration(SignUp::new("new@example.com"), None)
        .await;
    assert_eq!(asked.expect("answered"), RequestOutcome::Accepted);
    site.asks_for_an_address(&ann, "later@example.com").await;
    site.pass(MINUTE).await;
    let sent = site.sent();
    assert_eq!(sent.len(), 3);
    for mail in sent {
        let html = mail.html.expect("html");
        assert!(!html.contains("<a href=\"https://evil.example"), "{html}");
        assert!(!html.contains("<script"), "{html}");
        assert!(html.contains("{{ link }}"), "the name is not a template");
        let links = html.matches("?token=").count();
        assert_eq!(links, 1, "one link, the site's own: {html}");
        assert!(html.contains("href=\"https:&#x2f;&#x2f;site.example&#x2f;"));
        assert!(!mail.subject.contains(['\r', '\n']));
        let text = mail.text.expect("text");
        assert_eq!(text.matches("?token=").count(), 1, "{text}");
    }
}

/// Eighty-second review BW9: every spelling of an address that the mailer takes counts against
/// the same inbox.
#[test]
fn spellings_the_mailer_takes_count_as_one_inbox() {
    let plain = common::mailbox("victim@example.com").canonical();
    let mut apart = Vec::new();
    for spelling in [
        "victim+a@example.com",
        "Victim+x+y@EXAMPLE.com",
        "\"victim\"@example.com",
        "\"victim+a\"@example.com",
        "victim@example.com.",
    ] {
        if let Ok(mailbox) = corlith_mail::Mailbox::parse(spelling)
            && mailbox.canonical() != plain
        {
            apart.push((spelling, mailbox.canonical()));
        }
    }
    assert_eq!(apart, []);
    // The quoted spellings, which the limits of the auth flows count apart, are no address here.
    for quoted in ["\"victim\"@example.com", "\"victim+a\"@example.com"] {
        assert!(corlith_mail::Mailbox::parse(quoted).is_err(), "{quoted}");
    }
}
