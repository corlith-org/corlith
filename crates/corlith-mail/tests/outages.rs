//! Account requests while the mail server cannot be reached (eighty-second review BW10): a request
//! counts once however often its message is tried, goes out once when the server is back, and
//! ends when what it was for is gone.

mod common;

use std::sync::Arc;
use std::time::Duration;

use argon2::Params;
use common::{Fixture, count, fixture_with, payload};
use corlith_auth::{
    AddressAsk, AuthConfig, NewUser, PasswordHashing, RequestOutcome, SelfServiceConfig, SignUp,
    ThrottleConfig, User, UserService, UserStatus, UserUpdate,
};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_jobs::{JobFilter, JobInfo, JobState, Retention};
use corlith_mail::{AccountLinks, AccountRequests, MailNotifier, MailerConfig, SendError};

const PASSWORD: &str = "correct horse battery staple";
const MINUTE: Duration = Duration::from_secs(60);

struct Site {
    f: Fixture,
    users: UserService,
    requests: AccountRequests,
}

async fn site(db: Db) -> Site {
    site_with(db, common::config()).await
}

async fn site_with(db: Db, config: MailerConfig) -> Site {
    let f = fixture_with(db.clone(), config).await;
    db.migrate(corlith_auth::SCHEMA).await.expect("auth schema");
    let auth = AuthConfig {
        hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("cheap params"),
        throttle: ThrottleConfig::default(),
    };
    let users = UserService::new(db, auth)
        .with_self_service(SelfServiceConfig::default(), Arc::new(MailNotifier::new()));
    let requests = AccountRequests::new(
        f.mailer.clone(),
        f.mint
            .module("accounts", corlith_mail::grants())
            .expect("valid"),
        corlith_mail::testing::ungated_flows(users.clone()),
        "Example",
        AccountLinks::new("https://site.example"),
    )
    .expect("registers");
    Site { f, users, requests }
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

    async fn signs_up(&self, email: &str) {
        let asked = self
            .requests
            .request_registration(SignUp::new(email), None)
            .await;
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

    /// The mail server answers nothing from now on, while the workers go on.
    async fn down(&self, time: Duration) {
        for _ in 0..10_000 {
            let down = SendError::transient("connection refused");
            self.f.transport.fail_next(down);
        }
        self.pass(time).await;
    }

    async fn outage(&self, time: Duration) {
        self.down(time).await;
        self.f.transport.recover();
    }

    async fn changes(&self, user: &User, update: UserUpdate) {
        let witness = corlith_auth::testing::authorized();
        let changed = self.users.update(&witness, user.id, update).await;
        changed.expect("changed");
    }

    /// The one job there is ended without a message, and says why.
    async fn ended_in_vain(&self) {
        self.pass(MINUTE * 20).await;
        assert_eq!(self.f.transport.sent().len(), 0);
        let job = self.only_job().await;
        assert_eq!(job.state, JobState::Cancelled);
        let why = job.last_error.expect("a reason");
        assert!(why.contains("changed while the message waited"), "{why}");
        assert_eq!(payload(&self.f.db, job.id).await, None);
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

    /// The token of the one message there is, to `address`.
    fn only_link(&self, address: &str) -> String {
        let sent = self.f.transport.sent();
        assert_eq!(sent.len(), 1, "exactly one message");
        let mail = self.f.transport.last_to(address).expect("to them");
        link_in(&mail.text.expect("text"))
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

/// How many requests were counted against the hourly limits of the flows.
async fn counted(db: &Db) -> i64 {
    count(db, "login_attempts").await
}

#[corlith_db::test]
async fn a_reset_asked_for_in_an_outage_arrives_once_and_works(db: Db) {
    let site = site(db.clone()).await;
    site.user("ann").await;
    site.asks_for_a_reset("ann@example.com").await;
    site.outage(MINUTE * 120).await;
    assert_eq!(counted(&db).await, 1, "one request, however often tried");
    site.pass(MINUTE * 15).await;
    let token = site.only_link("ann@example.com");
    assert_eq!(site.only_job().await.state, JobState::Succeeded);
    let witness = corlith_auth::testing::authorized();
    let reset = site
        .users
        .reset_password(&witness, &token, "another long enough phrase");
    reset.await.expect("the link works");
    // Nothing more comes.
    site.pass(MINUTE * 240).await;
    assert_eq!(site.f.transport.sent().len(), 1);
}

#[corlith_db::test]
async fn a_sign_up_in_an_outage_arrives_once_and_works(db: Db) {
    let site = site(db.clone()).await;
    site.signs_up("new@example.com").await;
    site.outage(MINUTE * 120).await;
    assert_eq!(counted(&db).await, 1);
    site.pass(MINUTE * 15).await;
    let token = site.only_link("new@example.com");
    let witness = corlith_auth::testing::authorized();
    let verified = site
        .users
        .verify_email(&witness, &token, "newcomer", PASSWORD);
    verified.await.expect("the link works");
}

/// The page to go on to is on the link of whichever attempt succeeds.
#[corlith_db::test]
async fn a_sign_up_that_waits_keeps_the_page_to_go_on_to(db: Db) {
    let site = site(db).await;
    let onward = Some("/offers?plan=a&b".to_owned());
    let asked = site
        .requests
        .request_registration_keeping(SignUp::new("new@example.com"), None, onward)
        .await;
    assert_eq!(asked.expect("answered"), RequestOutcome::Accepted);
    site.outage(MINUTE * 120).await;
    site.pass(MINUTE * 15).await;
    let sent = site.f.transport.sent();
    assert_eq!(sent.len(), 1);
    let text = sent[0].text.as_deref().expect("text");
    assert!(text.contains("&to=%2Foffers%3Fplan%3Da%26b"), "{text}");
}

#[corlith_db::test]
async fn an_address_asked_for_in_an_outage_is_confirmed_by_one_message(db: Db) {
    let site = site(db.clone()).await;
    let ann = site.user("ann").await;
    site.asks_for_an_address(&ann, "later@example.com").await;
    site.outage(MINUTE * 120).await;
    // By the account and the address, by the account, by the address: each once.
    assert_eq!(counted(&db).await, 3);
    site.pass(MINUTE * 15).await;
    let token = site.only_link("later@example.com");
    let witness = corlith_auth::testing::authorized();
    let confirmed = site.users.confirm_address(&witness, ann.id, &token).await;
    let confirmed = confirmed.expect("the link works");
    assert_eq!(confirmed.user.email, "later@example.com");
}

/// The fourth request of an hour is not carried out, and its job says so.
#[corlith_db::test]
async fn a_request_past_the_limit_does_not_read_as_done(db: Db) {
    let site = site(db.clone()).await;
    site.user("ann").await;
    for _ in 0..4 {
        site.asks_for_a_reset("ann@example.com").await;
        site.pass(MINUTE).await;
    }
    assert_eq!(site.f.transport.sent().len(), 3);
    let jobs = site.jobs().await;
    let ends = |state| jobs.iter().filter(|job| job.state == state).count();
    assert_eq!(
        (ends(JobState::Succeeded), ends(JobState::Cancelled)),
        (3, 1)
    );
    let refused = jobs.iter().find(|job| job.state == JobState::Cancelled);
    let why = refused.and_then(|job| job.last_error.clone());
    assert!(why.is_some_and(|why| why.contains("too many requests")));

    // Such a job goes as early as a finished one, so that a flood leaves nothing for long; a
    // message somebody cancelled stays, for it can be tried again.
    let to_bob = common::message("bob@example.com", "Hello");
    site.f.mailer.send(to_bob).await.expect("queued");
    let queued = site.jobs().await;
    let queued = queued.iter().find(|job| job.state == JobState::Pending);
    let queued = queued.expect("waits").id;
    site.f.jobs.cancel(queued).await.expect("cancelled");
    site.pass(MINUTE * 61).await;
    let pruned = site.f.jobs.prune(&Retention::default()).await;
    assert_eq!(pruned.expect("prunes"), 4);
    assert_eq!(site.only_job().await.id, queued);
}

/// Whatever makes the link pointless ends the request that waits.
#[corlith_db::test]
async fn a_reset_that_waits_ends_with_what_it_was_for(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    let witness = corlith_auth::testing::authorized();
    site.asks_for_a_reset("ann@example.com").await;
    site.outage(MINUTE * 30).await;
    let changed = site
        .users
        .set_password(&witness, ann.id, "a quite different phrase");
    changed.await.expect("changed");
    site.ended_in_vain().await;
}

#[corlith_db::test]
async fn a_reset_that_waits_ends_when_the_address_is_another(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    site.asks_for_a_reset("ann@example.com").await;
    site.outage(MINUTE * 30).await;
    let email = Some("ann@example.net".to_owned());
    let update = UserUpdate {
        email,
        ..UserUpdate::default()
    };
    site.changes(&ann, update).await;
    site.ended_in_vain().await;
}

/// The address is another account's now: that one asked for nothing.
#[corlith_db::test]
async fn a_reset_that_waits_does_not_go_over_to_another_account(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    let bob = site.user("bob").await;
    site.asks_for_a_reset("ann@example.com").await;
    site.outage(MINUTE * 30).await;
    for (user, email) in [(&ann, "ann@example.net"), (&bob, "ann@example.com")] {
        let update = UserUpdate {
            email: Some(email.to_owned()),
            ..UserUpdate::default()
        };
        site.changes(user, update).await;
    }
    site.ended_in_vain().await;
}

#[corlith_db::test]
async fn a_reset_that_waits_ends_with_a_blocked_account(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    site.asks_for_a_reset("ann@example.com").await;
    site.outage(MINUTE * 30).await;
    let update = UserUpdate {
        status: Some(UserStatus::Blocked),
        ..UserUpdate::default()
    };
    site.changes(&ann, update).await;
    site.ended_in_vain().await;
}

/// The account asked for another address since: only that one gets a link.
#[corlith_db::test]
async fn an_address_that_waits_gives_way_to_a_later_one(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    site.asks_for_an_address(&ann, "first@example.com").await;
    site.down(MINUTE * 30).await;
    site.asks_for_an_address(&ann, "second@example.com").await;
    site.outage(MINUTE * 5).await;
    site.pass(MINUTE * 20).await;
    let token = site.only_link("second@example.com");
    let witness = corlith_auth::testing::authorized();
    let confirmed = site.users.confirm_address(&witness, ann.id, &token).await;
    assert_eq!(
        confirmed.expect("the link works").user.email,
        "second@example.com"
    );
    let jobs = site.jobs().await;
    let ends = |state| jobs.iter().filter(|job| job.state == state).count();
    assert_eq!(
        (ends(JobState::Succeeded), ends(JobState::Cancelled)),
        (1, 1)
    );
}

#[corlith_db::test]
async fn an_address_that_waits_ends_with_the_password(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    site.asks_for_an_address(&ann, "later@example.com").await;
    site.outage(MINUTE * 30).await;
    let witness = corlith_auth::testing::authorized();
    let changed = site
        .users
        .set_password(&witness, ann.id, "a quite different phrase");
    changed.await.expect("changed");
    site.ended_in_vain().await;
}

/// An administrator removed the sign-up and made the account: that one asked for nothing.
#[corlith_db::test]
async fn a_sign_up_that_waits_ends_when_the_address_is_taken(db: Db) {
    let site = site(db).await;
    site.signs_up("ann@example.com").await;
    site.outage(MINUTE * 30).await;
    let signed_up = site.users.find_by_email("ann@example.com").await;
    let signed_up = signed_up.expect("reads").expect("waits").id;
    let witness = corlith_auth::testing::authorized();
    let deleted = site.users.delete(&witness, signed_up).await;
    deleted.expect("deleted");
    site.user("ann").await;
    site.ended_in_vain().await;
}

/// A sign-up that an earlier version queued, with the choice about update emails its form had then:
/// it is carried out, and the choice is ignored (eighty-third review BX3).
#[corlith_db::test]
async fn a_choice_about_updates_queued_by_an_earlier_version_is_ignored(db: Db) {
    let site = site(db.clone()).await;
    site.signs_up("news@example.com").await;
    let job = site.only_job().await.id;
    let stored = payload(&db, job).await.expect("it waits");
    let mut stored: serde_json::Value = serde_json::from_str(&stored).expect("json");
    assert!(stored["kind"].get("updates_opt_in").is_none(), "{stored}");
    stored["kind"]["updates_opt_in"] = true.into();
    let older = Query::update()
        .table("jobs")
        .value("payload", stored)
        .and_where(Expr::col("id").eq(job))
        .to_owned();
    assert_eq!(db.execute(&older).await.expect("written"), 1);
    site.outage(MINUTE * 30).await;
    site.pass(MINUTE * 20).await;
    let token = site.only_link("news@example.com");
    let witness = corlith_auth::testing::authorized();
    let verified = site.users.verify_email(&witness, &token, "news", PASSWORD);
    let account = verified.await.expect("the link works").id;
    assert!(!site.users.updates_opt_in(account).await.expect("reads"));
}

/// Asking again while one waits is the same request: one message in the end.
#[corlith_db::test]
async fn asking_again_in_an_outage_joins_the_request_that_waits(db: Db) {
    let site = site(db.clone()).await;
    site.user("ann").await;
    site.asks_for_a_reset("ann@example.com").await;
    site.down(MINUTE * 30).await;
    site.asks_for_a_reset("ann@example.com").await;
    site.outage(MINUTE * 30).await;
    site.pass(MINUTE * 20).await;
    site.only_link("ann@example.com");
    assert_eq!(counted(&db).await, 1);
}

/// What waits holds the account and its epoch, never the token the message was to bring, and
/// after three hours it is given up.
#[corlith_db::test]
async fn a_request_waits_without_a_token_and_not_for_ever(db: Db) {
    let site = site(db.clone()).await;
    let ann = site.user("ann").await;
    site.asks_for_a_reset("ann@example.com").await;
    site.down(MINUTE * 170).await;
    let job = site.only_job().await;
    assert_eq!(job.state, JobState::Pending, "{job:?}");
    let stored = payload(&db, job.id).await.expect("it waits");
    let stored: serde_json::Value = serde_json::from_str(&stored).expect("json");
    let epoch = site.users.credential_epoch(ann.id).await.expect("epoch");
    assert_eq!(
        stored["waiting"],
        serde_json::json!({
            "standing": { "account": ann.id, "credential_epoch": epoch },
            "cut_off": 0,
        })
    );
    site.pass(MINUTE * 30).await;
    let job = site.only_job().await;
    assert_eq!(job.state, JobState::Dead);
    site.f.transport.recover();
    site.pass(MINUTE * 60).await;
    assert_eq!(site.f.transport.sent().len(), 0);
}

/// Each send that broke off may have arrived: three at most.
#[corlith_db::test]
async fn a_message_cut_off_half_way_is_sent_three_times_at_most(db: Db) {
    let site = site(db).await;
    site.user("ann").await;
    for _ in 0..100 {
        let broken = SendError::cut_off("the connection broke");
        site.f.transport.fail_next(broken);
    }
    site.asks_for_a_reset("ann@example.com").await;
    site.pass(MINUTE * 240).await;
    assert_eq!(site.f.transport.tried(), 3);
    let job = site.only_job().await;
    assert_eq!(job.state, JobState::Dead);
    let why = job.last_error.expect("a reason");
    assert!(why.contains("may have sent the message"), "{why}");
}

/// A server that swallows connections looks like one that broke off. From the second attempt on
/// it is asked first, so an outage is no reason to give up.
#[corlith_db::test]
async fn a_server_that_does_not_answer_is_not_given_a_message(db: Db) {
    let site = site(db).await;
    site.user("ann").await;
    site.f
        .transport
        .fail_next(SendError::cut_off("no answer in time"));
    site.f.transport.set_unreachable(true);
    site.asks_for_a_reset("ann@example.com").await;
    site.pass(MINUTE * 120).await;
    assert_eq!(site.f.transport.tried(), 1);
    site.f.transport.set_unreachable(false);
    site.pass(MINUTE * 15).await;
    site.only_link("ann@example.com");
}

/// What the server certainly did not take is not counted as received: neither the message that
/// waits nor the next one is held up by the hourly allowance of its address.
#[corlith_db::test]
async fn failed_sends_use_up_nothing_of_an_inbox(db: Db) {
    let config = MailerConfig {
        per_recipient_per_hour: 2,
        ..common::config()
    };
    let site = site_with(db, config).await;
    site.user("ann").await;
    site.asks_for_a_reset("ann@example.com").await;
    // Six attempts within twenty minutes.
    site.outage(MINUTE * 11).await;
    site.pass(MINUTE * 11).await;
    site.only_link("ann@example.com");
    assert_eq!(site.only_job().await.state, JobState::Succeeded);
}
