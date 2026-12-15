//! The SMTP transport against a real server: the compose `mail` service (Mailpit) with
//! STARTTLS (test certificate in `tests/tls`, signed by `tests/tls/ca.pem`), password
//! login, and recipients outside example.com/example.test refused with a 5xx reply.
//! Messages are read back through Mailpit's HTTP API.
//!
//! Start it with `docker compose up -d --wait mail`, then run
//! `cargo test -p corlith-mail --test smtp -- --include-ignored`. The ports can be changed
//! with `MAIL_TEST_SMTP_PORT` (default 10259) and `MAIL_TEST_API` (default
//! `http://127.0.0.1:18259`).

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use corlith_db::Db;
use corlith_mail::{
    AccountLinks, Attachment, Email, FailureKind, MailNotifier, MailSettings, Mailbox,
    SmtpTransport, TlsMode, Transport, TransportKind,
};
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use uuid::Uuid;

const NEEDS_MAILPIT: &str = "needs the compose mail service: docker compose up -d --wait mail";

fn smtp_port() -> u16 {
    std::env::var("MAIL_TEST_SMTP_PORT")
        .ok()
        .and_then(|port| port.parse().ok())
        .unwrap_or(10259)
}

fn api() -> String {
    std::env::var("MAIL_TEST_API").unwrap_or_else(|_| "http://127.0.0.1:18259".to_owned())
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("tls")
        .join(name)
}

/// STARTTLS with login, trusting the test CA.
fn settings() -> MailSettings {
    MailSettings {
        transport: TransportKind::Smtp,
        host: "127.0.0.1".into(),
        port: Some(smtp_port()),
        username: Some("corlith".into()),
        password: Some("corlith-mail-test".into()),
        tls: TlsMode::StartTls,
        ca_file: Some(fixture("ca.pem")),
        timeout_secs: 10,
        from: "Corlith Test <site@example.com>".into(),
        ..MailSettings::default()
    }
}

fn transport(settings: &MailSettings) -> SmtpTransport {
    settings.validate(false).expect("valid settings");
    SmtpTransport::new(settings).expect("transport")
}

fn mailbox(text: &str) -> Mailbox {
    Mailbox::parse(text).expect("valid")
}

/// A message with a unique subject, to find it again.
fn message(tag: &str) -> Email {
    Email::builder(mailbox("Corlith Test <site@example.com>"))
        .to(mailbox("Alice Example <alice@example.com>"))
        .subject(format!("{tag} {}", Uuid::now_v7().simple()))
        .text("Plain body")
        .build()
        .expect("valid")
}

/// Mailpit's search for an exact subject.
fn search_url(subject: &str) -> String {
    let query = format!("subject:\"{subject}\"");
    let encoded: String = query
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("{}/api/v1/search?query={encoded}", api())
}

/// The Mailpit summary of the message with this subject, waiting up to 10 s for it.
async fn find(subject: &str) -> Option<Value> {
    let client = reqwest::Client::new();
    for _ in 0..100 {
        let found: Value = client
            .get(search_url(subject))
            .send()
            .await
            .expect("Mailpit API reachable")
            .json()
            .await
            .expect("JSON");
        if let Some(message) = found["messages"].as_array().and_then(|m| m.first()) {
            return Some(message.clone());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

async fn detail(id: &str, part: &str) -> Value {
    reqwest::get(format!("{}/api/v1/message/{id}{part}", api()))
        .await
        .expect("Mailpit API reachable")
        .json()
        .await
        .expect("JSON")
}

/// Nothing with this subject arrived (checked after a short wait).
async fn absent(subject: &str) -> bool {
    tokio::time::sleep(Duration::from_millis(500)).await;
    let found: Value = reqwest::Client::new()
        .get(search_url(subject))
        .send()
        .await
        .expect("Mailpit API reachable")
        .json()
        .await
        .expect("JSON");
    found["messages"].as_array().is_none_or(Vec::is_empty)
}

fn addresses(list: &Value) -> Vec<String> {
    list.as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item["Address"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
#[ignore = "needs the compose mail service: docker compose up -d --wait mail"]
async fn starttls_with_login_delivers_every_part() {
    let _ = NEEDS_MAILPIT;
    let email = Email::builder(mailbox("Corlith Test <site@example.com>"))
        .to(mailbox("Alice Example <alice@example.com>"))
        .cc(mailbox("bob@example.com"))
        .bcc(mailbox("audit@example.test"))
        .reply_to(mailbox("help@example.com"))
        .subject(format!("Every part ünïcode {}", Uuid::now_v7().simple()))
        .text("Plain body with a link: https://example.com/a?b=c")
        .html("<p>HTML <b>body</b></p>")
        .header("X-Corlith-Test", "starttls")
        .attach(Attachment {
            filename: "notes.txt".into(),
            content_type: "text/plain".into(),
            data: b"attached text".to_vec(),
        })
        .build()
        .expect("valid");
    transport(&settings()).send(&email).await.expect("sends");
    let summary = find(&email.subject).await.expect("arrives");
    let id = summary["ID"].as_str().expect("id");
    let message = detail(id, "").await;
    assert_eq!(message["Subject"], email.subject);
    assert_eq!(message["From"]["Address"], "site@example.com");
    assert_eq!(message["From"]["Name"], "Corlith Test");
    assert_eq!(addresses(&message["To"]), ["alice@example.com"]);
    assert_eq!(addresses(&message["Cc"]), ["bob@example.com"]);
    assert_eq!(
        addresses(&message["Bcc"]),
        ["audit@example.test"],
        "envelope only"
    );
    assert_eq!(addresses(&message["ReplyTo"]), ["help@example.com"]);
    assert_eq!(
        message["Text"].as_str().map(str::trim),
        Some("Plain body with a link: https://example.com/a?b=c")
    );
    assert!(
        message["HTML"]
            .as_str()
            .is_some_and(|h| h.contains("<b>body</b>"))
    );
    assert_eq!(message["Attachments"][0]["FileName"], "notes.txt");
    assert_eq!(
        format!("<{}>", message["MessageID"].as_str().expect("id")),
        email.message_id
    );
    let headers = detail(id, "/headers").await;
    assert_eq!(headers["X-Corlith-Test"][0], "starttls");
    // (Mailpit lists envelope-only recipients as a `Bcc` header in its stored copy, so the
    // absence of a `Bcc` line is checked on the formatted message in the unit tests.)
    assert!(
        headers["Received"][0]
            .as_str()
            .is_some_and(|r| r.contains("ESMTPSA") || r.contains("TLS") || r.contains("ESMTPS")),
        "the server saw an encrypted, authenticated session: {headers}"
    );
}

/// TLS from the first byte: a relay in this test terminates TLS (with the test
/// certificate) and forwards to Mailpit.
#[tokio::test]
#[ignore = "needs the compose mail service: docker compose up -d --wait mail"]
async fn implicit_tls_delivers() {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(fixture("server.pem"))
        .expect("reads")
        .collect::<Result<_, _>>()
        .expect("parses");
    let key = PrivateKeyDer::from_pem_file(fixture("server.key")).expect("key");
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .expect("config");
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("binds");
    let port = listener.local_addr().expect("address").port();
    let relay = tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else {
                    return;
                };
                let Ok(mut upstream) = TcpStream::connect(("127.0.0.1", smtp_port())).await else {
                    return;
                };
                let _ = tokio::io::copy_bidirectional(&mut tls, &mut upstream).await;
            });
        }
    });
    let implicit = MailSettings {
        tls: TlsMode::Implicit,
        port: Some(port),
        ..settings()
    };
    let email = message("Implicit TLS");
    transport(&implicit).send(&email).await.expect("sends");
    assert!(find(&email.subject).await.is_some());
    // STARTTLS settings against the implicit-TLS port fail rather than fall back.
    let mismatched = MailSettings {
        tls: TlsMode::StartTls,
        port: Some(port),
        timeout_secs: 3,
        ..settings()
    };
    let other = message("Mismatched TLS");
    assert!(transport(&mismatched).send(&other).await.is_err());
    relay.abort();
}

#[tokio::test]
#[ignore = "needs the compose mail service: docker compose up -d --wait mail"]
async fn a_wrong_password_is_a_permanent_failure() {
    let wrong = MailSettings {
        password: Some("not-the-password".into()),
        ..settings()
    };
    let email = message("Wrong password");
    let error = transport(&wrong).send(&email).await.expect_err("refused");
    assert_eq!(error.kind, FailureKind::Permanent, "{error}");
    assert!(absent(&email.subject).await);
}

#[tokio::test]
#[ignore = "needs the compose mail service: docker compose up -d --wait mail"]
async fn an_untrusted_certificate_is_refused() {
    // Without the test CA the server's certificate does not verify; nothing is sent in
    // the clear instead.
    let untrusted = MailSettings {
        ca_file: None,
        ..settings()
    };
    let email = message("Untrusted certificate");
    let error = transport(&untrusted)
        .send(&email)
        .await
        .expect_err("refused");
    assert_eq!(error.kind, FailureKind::Transient, "{error}");
    assert!(absent(&email.subject).await);
    // The certificate names 127.0.0.1 and localhost, nothing else.
    let other_name = MailSettings {
        host: "127.0.0.2".into(),
        ..settings()
    };
    let error = transport(&other_name).send(&email).await;
    assert!(error.is_err());
}

#[tokio::test]
#[ignore = "needs the compose mail service: docker compose up -d --wait mail"]
async fn refused_recipients_and_missing_login_are_permanent() {
    let email = Email::builder(mailbox("site@example.com"))
        .to(mailbox("someone@refused.invalid"))
        .subject(format!("Refused {}", Uuid::now_v7().simple()))
        .text("x")
        .build()
        .expect("valid");
    let error = transport(&settings())
        .send(&email)
        .await
        .expect_err("refused");
    assert_eq!(error.kind, FailureKind::Permanent, "{error}");
    // Plaintext without login: this server requires authentication.
    let anonymous = MailSettings {
        tls: TlsMode::None,
        username: None,
        password: None,
        ..settings()
    };
    let email = message("Anonymous");
    let error = transport(&anonymous)
        .send(&email)
        .await
        .expect_err("refused");
    assert_eq!(error.kind, FailureKind::Permanent, "{error}");
    assert!(absent(&email.subject).await);
    // Nothing listening: transient.
    let closed = MailSettings {
        port: Some(1),
        timeout_secs: 3,
        ..settings()
    };
    let error = transport(&closed)
        .send(&message("Closed"))
        .await
        .expect_err("fails");
    assert_eq!(error.kind, FailureKind::Transient);
    assert!(format!("{:?}", transport(&settings())).contains("127.0.0.1"));
}

/// The whole path: a password reset request queues a job; the job issues the token and
/// sends through SMTP.
#[corlith_db::test]
#[ignore = "needs the compose mail service: docker compose up -d --wait mail"]
async fn account_mail_arrives_through_the_queue(db: Db) {
    let smtp: Arc<dyn Transport> = Arc::new(transport(&settings()));
    let f = common::fixture_using(
        db.clone(),
        common::config(),
        smtp,
        corlith_mail::testing::MemoryTransport::new(),
    )
    .await;
    db.migrate(corlith_auth::SCHEMA).await.expect("auth schema");
    let site = format!("Site {}", Uuid::now_v7().simple());
    let notifier = MailNotifier::new();
    let config = corlith_auth::AuthConfig {
        hashing: corlith_auth::PasswordHashing::with_cost(argon2::Params::MIN_M_COST, 1, 1)
            .expect("cheap params"),
        throttle: corlith_auth::ThrottleConfig::default(),
    };
    let users = corlith_auth::UserService::new(db.clone(), config).with_self_service(
        corlith_auth::SelfServiceConfig::default(),
        Arc::new(notifier),
    );
    users
        .create(
            &corlith_auth::testing::authorized(),
            corlith_auth::NewUser::new(
                "carol",
                "carol@example.com",
                "correct horse battery staple",
            ),
        )
        .await
        .expect("creates");
    let requests = corlith_mail::AccountRequests::new(
        f.mailer.clone(),
        f.mint
            .module("accounts", corlith_mail::grants())
            .expect("valid"),
        corlith_mail::testing::ungated_flows(users),
        site.clone(),
        AccountLinks::new("https://site.example"),
    )
    .expect("registers");
    requests
        .request_password_reset("carol@example.com", None)
        .await
        .expect("accepted");
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 1);
    let subject = format!("Reset your {site} password");
    let summary = find(&subject).await.expect("arrives");
    let message = detail(summary["ID"].as_str().expect("id"), "").await;
    let text = message["Text"].as_str().expect("text");
    assert!(
        text.contains("https://site.example/account/reset?token="),
        "{text}"
    );
    assert!(!subject.contains("token"));
    assert_eq!(addresses(&message["To"]), ["carol@example.com"]);
}
