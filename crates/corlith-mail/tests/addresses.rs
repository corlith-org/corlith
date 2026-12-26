//! What a signed-in account needs to confirm the address it has is its own (eighty-second review
//! BW1): no visitor and no other account uses it up, on the way in or on the way out.

mod common;

use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use argon2::Params;
use common::{Fixture, config, fixture_with};
use corlith_auth::{
    AddressAsk, AuthConfig, NewUser, PasswordHashing, RequestOutcome, SelfServiceConfig, SignUp,
    ThrottleConfig, User, UserService,
};
use corlith_db::Db;
use corlith_mail::{AccountLinks, AccountRequests, AdmissionLimits, MailNotifier};

struct Site {
    f: Fixture,
    users: UserService,
    requests: AccountRequests,
}

/// Small budgets, so that they are quick to use up.
async fn site(db: Db) -> Site {
    let mut settings = config();
    settings.verification_per_minute = 5;
    settings.admission = AdmissionLimits {
        per_client: 5,
        per_network: 10,
        global: 40,
        window: Duration::from_secs(3600),
    };
    let f = fixture_with(db.clone(), settings).await;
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
        let password = "correct horse battery staple";
        let account = NewUser::new(name, format!("{name}@example.com"), password);
        let witness = corlith_auth::testing::authorized();
        self.users.create(&witness, account).await.expect("created")
    }

    async fn ask(&self, user: &User, address: &str) -> RequestOutcome {
        let ask = AddressAsk {
            account: user.id,
            credential_epoch: self.users.credential_epoch(user.id).await.expect("epoch"),
            address: address.to_owned(),
        };
        let asked = self.requests.request_address(ask, &user.email).await;
        asked.expect("answered")
    }

    async fn run(&self) {
        self.f.runner.run_due().await.expect("runs");
    }

    /// Whether `user` asks for a link to the address it has and gets it at once.
    async fn confirms(&self, user: &User) -> bool {
        self.f.transport.take();
        let asked = self.ask(user, &user.email).await;
        self.run().await;
        let mail = self.f.transport.last_to(&user.email);
        let link = mail.and_then(|mail| mail.text).unwrap_or_default();
        asked == RequestOutcome::Accepted && link.contains("/account/address/confirm?token=")
    }
}

/// Visitors have used up every budget of sign-up mail: their networks', the site's, the overflow
/// past them, the one for this address, its mailbox's and the minute's.
#[corlith_db::test]
async fn attack_visitors_keep_no_account_from_confirming_its_address(db: Db) {
    let site = site(db).await;
    let alice = site.user("alice").await;
    let from = |n: u16| Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, n, 1, 0, 0, 0, 1)));
    let sign_up = async |address: String, n: u16| {
        let asked = site
            .requests
            .request_registration(SignUp::new(address), from(n));
        asked.await.expect("answered") == RequestOutcome::Accepted
    };
    // One mailbox, whatever stands behind the plus sign.
    for n in 0..4 {
        assert!(sign_up(format!("alice+{n}@example.com"), n).await);
    }
    site.run().await;
    for n in 0..50 {
        sign_up(format!("filler{n}@example.com"), 100 + n).await;
    }
    assert!(sign_up("alice@example.com".to_owned(), 1).await);
    for n in 50..130 {
        sign_up(format!("filler{n}@example.com"), 100 + n).await;
    }
    assert!(!sign_up("alice@example.com".to_owned(), 100).await);
    site.run().await;
    assert!(site.confirms(&alice).await);
}

/// Nor do other accounts, by what they ask for themselves.
#[corlith_db::test]
async fn attack_other_accounts_keep_no_account_from_confirming_its_address(db: Db) {
    let site = site(db).await;
    let alice = site.user("alice").await;
    for n in 0..4 {
        let other = site.user(&format!("other{n}")).await;
        for tag in ["", "+a", "+b"] {
            let address = format!("alice{tag}@example.com");
            assert_eq!(site.ask(&other, &address).await, RequestOutcome::Accepted);
        }
        site.run().await;
    }
    let told = site.f.transport.sent();
    assert_eq!(told.len(), 3, "a mailbox gets so many an hour, and no more");
    assert!(site.confirms(&alice).await);
}

/// One account fills no more of the queue than its own share, and only its own.
#[corlith_db::test]
async fn an_account_is_counted_by_itself(db: Db) {
    let site = site(db).await;
    let alice = site.user("alice").await;
    let bob = site.user("bob").await;
    let mut asked = Vec::new();
    for n in 0..6 {
        let outcome = site.ask(&bob, &format!("new{n}@example.com")).await;
        asked.push(outcome == RequestOutcome::Accepted);
    }
    assert_eq!(asked, [true, true, true, true, true, false]);
    let outcome = site.ask(&alice, "new0@example.com").await;
    assert_eq!(outcome, RequestOutcome::Accepted);
}
