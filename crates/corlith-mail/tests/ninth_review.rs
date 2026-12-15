//! Exploit tests for the ninth security review, mail side (Z2), on every backend. Each
//! performs the attack and asserts that it fails; the test names carry the finding id.

mod common;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use argon2::Params;
use async_trait::async_trait;
use common::{Fixture, config, fixture_using, fixture_with};
use corlith_auth::{
    AuthConfig, NewUser, PasswordHashing, RequestOutcome, SelfServiceConfig, ThrottleConfig,
    UserService,
};
use corlith_db::Db;
use corlith_mail::testing::MemoryTransport;
use corlith_mail::{
    AccountLinks, AccountRequests, AdmissionLimits, Email, MailNotifier, MailerConfig, SendError,
    Transport,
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

/// Attacker network `n`: its own /48, all of them inside one provider's /32
/// (2001:db8::/32), as a tunnel broker's are.
fn attacker(n: u16) -> Option<IpAddr> {
    Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, n, 1, 0, 0, 0, 1)))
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

/// Z2: the attacker fills the class's ceiling, so every reset is routed past the buckets; then
/// six networks send ten reset requests each at the start of every minute (fresh addresses
/// with no account), which fills the fixed overflow of 60 a minute. A user asking once from a
/// network of their own (another provider) must be admitted, every minute the flood goes on,
/// over IPv6 and IPv4 alike.
#[corlith_db::test]
async fn z2_six_networks_cannot_fill_the_overflow_for_everyone_else(db: Db) {
    let f = fixture_with(db.clone(), small()).await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    for n in 0..40_u16 {
        let outcome = users
            .request_password_reset(&format!("filler{n}@fillers.example"), attacker(100 + n / 5))
            .await
            .expect("answered");
        assert_eq!(outcome, RequestOutcome::Accepted, "filler {n}");
    }
    let mut asked = 0_u32;
    for minute in 0..3_u16 {
        for network in 0..6_u16 {
            for _ in 0..10 {
                users
                    .request_password_reset(
                        &format!("random{asked}@victims.example"),
                        attacker(300 + network),
                    )
                    .await
                    .expect("answered");
                asked += 1;
            }
        }
        // The attacker's own provider has its places past the full overflow too, and uses
        // them up: requests from it are refused for the rest of the minute.
        for _ in 0..2 {
            users
                .request_password_reset(&format!("random{asked}@victims.example"), attacker(399))
                .await
                .expect("answered");
            asked += 1;
        }
        let more = users
            .request_password_reset(&format!("random{asked}@victims.example"), attacker(398))
            .await
            .expect("answered");
        asked += 1;
        assert!(
            matches!(more, RequestOutcome::Throttled { .. }),
            "the overflow and the attacker's group are full: {more:?}"
        );
        let victims = [
            (
                format!("user{minute}@example.org"),
                Some(IpAddr::V6(Ipv6Addr::new(
                    0x2a00, 0x1450, minute, 1, 0, 0, 0, 1,
                ))),
            ),
            (
                if minute == 0 {
                    "alice@example.com".to_owned()
                } else {
                    format!("v4user{minute}@example.org")
                },
                Some(IpAddr::V4(Ipv4Addr::new(
                    198,
                    51,
                    100 + u8::try_from(minute).expect("small"),
                    7,
                ))),
            ),
        ];
        for (email, ip) in &victims {
            let outcome = users
                .request_password_reset(email, *ip)
                .await
                .expect("answered");
            assert_eq!(
                outcome,
                RequestOutcome::Accepted,
                "Z2: six networks filled the overflow and a user of another network ({email}) \
                 was refused in minute {minute}"
            );
        }
        f.runner.run_due().await.expect("runs");
        f.clock.advance(Duration::from_secs(60));
    }
}

/// A relay that never answers.
#[derive(Debug)]
struct Stalled;

#[async_trait]
impl Transport for Stalled {
    async fn send(&self, _email: &Email) -> Result<(), SendError> {
        std::future::pending::<()>().await;
        Ok(())
    }
}

/// Z2, the lane: a relay that holds a transaction open (a recipient check that never ends)
/// holds the reset lane at most `RESET_SEND_DEADLINE`, not `mail.timeout_secs`: the job gives
/// up and is retried later, freeing the lane.
#[corlith_db::test]
async fn z2_a_stalled_relay_holds_the_reset_lane_only_briefly(db: Db) {
    let f = fixture_using(
        db.clone(),
        config(),
        Arc::new(Stalled),
        MemoryTransport::new(),
    )
    .await;
    with_alice(&db).await;
    let users = requests(&f, &db);
    let outcome = users
        .request_password_reset("alice@example.com", attacker(1))
        .await
        .expect("answered");
    assert_eq!(outcome, RequestOutcome::Accepted);
    let started = Instant::now();
    let _ = tokio::time::timeout(Duration::from_secs(60), f.runner.run_due())
        .await
        .expect("Z2: a stalled relay held the reset lane past the deadline");
    let took = started.elapsed();
    assert!(
        took < corlith_mail::RESET_SEND_DEADLINE + Duration::from_secs(10),
        "Z2: the reset job held its lane for {took:?}"
    );
}
