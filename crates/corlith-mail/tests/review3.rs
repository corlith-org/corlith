//! Exploit tests for the third security review (T12) and the mail crate's own adversarial
//! pass, on every backend.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use argon2::Params;
use common::{fixture, fixture_with, mailbox, message};
use corlith_auth::{
    AuthConfig, NewUser, PasswordHashing, SelfServiceConfig, SignUp, ThrottleConfig, UserService,
};
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, Func, Query};
use corlith_db::sqlx::types::Json;
use corlith_mail::{
    AccountLinks, AccountRequests, Email, MailNotifier, Mailbox, MailerConfig, SuppressionReason,
};
use serde_json::Value;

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

/// A job's shape: type, queue, state and payload size.
type JobShape = (String, String, String, i64);
/// Row counts per table, and job shapes.
type Snapshot = (BTreeMap<&'static str, i64>, Vec<JobShape>);

/// Row counts of every table, and the shape of every job.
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

/// What one request changed: per-table row deltas and the jobs it added.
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

/// The self-service request path the kernel serves: `AccountRequests` over a user service
/// whose notifier only hands notices to the request jobs.
fn requests(f: &common::Fixture, db: &Db) -> AccountRequests {
    let users = UserService::new(db.clone(), base_config())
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

async fn users(db: &Db) -> UserService {
    db.migrate(corlith_auth::SCHEMA).await.expect("auth schema");
    let config = AuthConfig {
        hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("cheap params"),
        throttle: ThrottleConfig::default(),
    };
    let users = UserService::new(db.clone(), config);
    users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("alice", "alice@example.com", "correct horse battery staple"),
        )
        .await
        .expect("creates alice");
    users
}

/// T12: the request path of a password reset does the same database work whether or not
/// the address has an account, so neither timing nor anything else on the request path
/// tells them apart. (Both addresses have the same length.)
#[corlith_db::test]
async fn t12_reset_requests_write_the_same_for_known_and_unknown_addresses(db: Db) {
    let f = fixture(db.clone()).await;
    let _ = users(&db).await;
    let users = requests(&f, &db);
    // The first request from a client creates its admission counters (fourth review, F4):
    // that depends on the client, not the address, so it is done before measuring.
    users
        .request_password_reset("warmup@example.com", None)
        .await
        .expect("accepted");
    let before = snapshot(&db).await;
    users
        .request_password_reset("alice@example.com", None)
        .await
        .expect("accepted");
    let known = delta(&before, &snapshot(&db).await);
    let before = snapshot(&db).await;
    users
        .request_password_reset("nobod@example.com", None)
        .await
        .expect("accepted");
    let unknown = delta(&before, &snapshot(&db).await);
    assert_eq!(
        known, unknown,
        "the request path differs by account existence"
    );
    // The jobs decide: only the account receives a link.
    f.runner.run_due().await.expect("runs");
    let sent: Vec<String> = f
        .transport
        .sent()
        .iter()
        .flat_map(|email| email.recipients().map(|m| m.address().to_owned()))
        .collect();
    assert_eq!(sent, ["alice@example.com"]);
}

/// T12: the same for a sign-up with a registered address and with a new one.
#[corlith_db::test]
async fn t12_sign_ups_write_the_same_for_known_and_unknown_addresses(db: Db) {
    let f = fixture(db.clone()).await;
    let _ = users(&db).await;
    let users = requests(&f, &db);
    // As above: the client's first request creates its admission counters.
    users
        .request_registration(SignUp::new("warmup@example.com"), None)
        .await
        .expect("accepted");
    let before = snapshot(&db).await;
    users
        .request_registration(SignUp::new("alice@example.com"), None)
        .await
        .expect("accepted");
    let known = delta(&before, &snapshot(&db).await);
    let before = snapshot(&db).await;
    users
        .request_registration(SignUp::new("nobod@example.com"), None)
        .await
        .expect("accepted");
    let unknown = delta(&before, &snapshot(&db).await);
    assert_eq!(
        known, unknown,
        "the request path differs by account existence"
    );
}

fn base_config() -> AuthConfig {
    AuthConfig {
        hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("cheap params"),
        throttle: ThrottleConfig::default(),
    }
}

/// Own pass: a reset token is never stored in a job payload (where a database reader, a
/// backup or a dead-letter record would hold a working credential).
#[corlith_db::test]
async fn own_no_token_is_ever_stored_in_a_job_payload(db: Db) {
    let f = fixture(db.clone()).await;
    let _ = users(&db).await;
    let users = requests(&f, &db);
    users
        .request_password_reset("alice@example.com", None)
        .await
        .expect("accepted");
    let payloads: Vec<(Option<Json<Value>>,)> = db
        .fetch_all(&Query::select().column("payload").from("jobs").to_owned())
        .await
        .expect("payloads");
    for (payload,) in payloads {
        let text = payload.map(|json| json.0.to_string()).unwrap_or_default();
        assert!(!text.contains("token="), "a token is stored: {text}");
    }
    f.runner.run_due().await.expect("runs");
    let sent = f.transport.last_to("alice@example.com").expect("sent");
    assert!(sent.text.expect("body").contains("/account/reset?token="));
    // The message was rendered and sent inside the request job, never queued as a payload.
    let types: Vec<(String,)> = db
        .fetch_all(&Query::select().column("job_type").from("jobs").to_owned())
        .await
        .expect("types");
    assert!(
        types
            .iter()
            .all(|(job_type,)| job_type == "mail.account_request"),
        "{types:?}"
    );
}

/// Own pass: sub-addresses and case variants of one mailbox share its rate-limit bucket,
/// so a flood cannot rotate `+tags` past the per-recipient limit.
#[corlith_db::test]
async fn own_subaddresses_share_a_rate_limit_bucket(db: Db) {
    let f = fixture_with(
        db,
        MailerConfig {
            per_recipient_per_hour: 3,
            ..common::config()
        },
    )
    .await;
    for to in [
        "victim+1@example.com",
        "Victim+2@Example.com",
        "VICTIM@example.com",
        "victim+x@EXAMPLE.COM",
    ] {
        f.mailer.send(message(to, to)).await.expect("queues");
    }
    let report = f.runner.run_due().await.expect("runs");
    assert_eq!(f.transport.sent().len(), 3, "{report:?}");
}

/// Own pass: suppressing an address suppresses its sub-addresses and case variants.
#[corlith_db::test]
async fn own_suppression_covers_subaddresses(db: Db) {
    let f = fixture(db).await;
    f.mailer
        .suppress("victim@example.com", SuppressionReason::Complaint)
        .await
        .expect("suppresses");
    assert!(
        f.mailer
            .is_suppressed("Victim+news@Example.com")
            .await
            .expect("checks")
    );
    f.mailer
        .send(message("victim+news@example.com", "Promo"))
        .await
        .expect("queues");
    f.runner.run_due().await.expect("runs");
    assert!(f.transport.sent().is_empty(), "suppressed");
}

/// Own pass: the global limit counts recipients, so Bcc lists cannot multiply it.
#[corlith_db::test]
async fn own_the_global_limit_counts_recipients(db: Db) {
    let f = fixture_with(
        db,
        MailerConfig {
            global_per_minute: 5,
            ..common::config()
        },
    )
    .await;
    for n in 0..3 {
        let email: Email = Email::builder(mailbox("Example Site <site@example.com>"))
            .to(mailbox(&format!("a{n}@example.com")))
            .bcc(mailbox(&format!("b{n}@example.com")))
            .subject(format!("Batch {n}"))
            .text("x")
            .build()
            .expect("valid");
        f.mailer.send(email).await.expect("queues");
    }
    f.runner.run_due().await.expect("runs");
    assert_eq!(
        f.transport.sent().len(),
        2,
        "6 recipients exceed 5 per minute"
    );
}

/// Own pass: display names and subjects cannot carry RFC 2047 encoded words (decoded only
/// for display, so they can show a different address) or bidirectional controls (which
/// reorder what is displayed).
#[test]
fn own_names_and_subjects_refuse_encoded_words_and_bidi_controls() {
    for name in [
        "=?utf-8?q?security=40bank=2Eexample?=",
        "Support \u{202e}moc.knab\u{202c}",
        "Admin\u{2066}",
        "zero\u{200b}width",
    ] {
        assert!(
            Mailbox::new(Some(name), "x@evil.test").is_err(),
            "{name:?} accepted"
        );
    }
    for subject in ["=?utf-8?b?SGk=?=", "Invoice \u{202e}fdp.exe"] {
        let built = Email::builder(mailbox("site@example.com"))
            .to(mailbox("a@example.com"))
            .subject(subject)
            .text("x")
            .build();
        assert!(built.is_err(), "{subject:?} accepted");
    }
}

/// Guard (passes before and after): when the server does not offer STARTTLS, a
/// `start_tls` transport fails without sending the credentials or the message in clear
/// text (no downgrade).
#[tokio::test]
async fn guard_no_credentials_or_mail_without_starttls() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("binds");
    let port = listener.local_addr().expect("address").port();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accepts");
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        let mut seen = Vec::new();
        write
            .write_all(b"220 plain.test ESMTP\r\n")
            .await
            .expect("greets");
        while let Ok(Some(line)) = lines.next_line().await {
            let reply: &[u8] = if line.to_ascii_uppercase().starts_with("EHLO") {
                b"250-plain.test\r\n250 AUTH PLAIN LOGIN\r\n"
            } else if line.to_ascii_uppercase().starts_with("QUIT") {
                seen.push(line);
                break;
            } else {
                b"250 ok\r\n"
            };
            seen.push(line);
            if write.write_all(reply).await.is_err() {
                break;
            }
        }
        seen
    });
    let settings = corlith_mail::MailSettings {
        transport: corlith_mail::TransportKind::Smtp,
        host: "127.0.0.1".into(),
        port: Some(port),
        tls: corlith_mail::TlsMode::StartTls,
        username: Some("user".into()),
        password: Some("hunter2-secret".into()),
        timeout_secs: 5,
        ..corlith_mail::MailSettings::default()
    };
    let transport = corlith_mail::SmtpTransport::new(&settings).expect("builds");
    let result =
        corlith_mail::Transport::send(&transport, &message("a@example.com", "Secret body")).await;
    assert!(result.is_err(), "sent without TLS");
    drop(transport);
    let seen = tokio::time::timeout(std::time::Duration::from_secs(10), server)
        .await
        .map(|joined| joined.expect("server ran"))
        .unwrap_or_default();
    let text = seen.join("\n").to_ascii_uppercase();
    assert!(!text.contains("AUTH"), "{text}");
    assert!(!text.contains("MAIL FROM"), "{text}");
}

/// Own pass: a send the server refused for good released its claim, so an administrator's
/// retry of the dead job does send it (the claim only blocks sends that may have happened).
#[corlith_db::test]
async fn own_a_refused_message_is_sent_on_an_administrators_retry(db: Db) {
    let f = fixture(db).await;
    f.transport
        .fail_next(corlith_mail::SendError::permanent("550 mailbox full"));
    let id = f
        .mailer
        .send(message("alice@example.com", "Refused once"))
        .await
        .expect("queues")
        .id;
    assert_eq!(f.runner.run_due().await.expect("runs").dead, 1);
    f.jobs.retry(id).await.expect("retries");
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 1);
    assert_eq!(f.transport.sent().len(), 1);
}
