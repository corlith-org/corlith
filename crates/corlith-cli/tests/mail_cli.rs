//! `corlith mail test|suppress|unsuppress|suppressions`, driven through argument parsing and
//! [`corlith_cli::run`] against a real database: a test message goes straight through the
//! configured transport (its failure is reported), the suppression list is managed, and each
//! change is audited as the command-line operator.

use std::path::Path;
use std::sync::Arc;

use clap::Parser;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Result, Settings};
use corlith_db::Db;
use corlith_mail::testing::MemoryTransport;
use corlith_mail::{FailureKind, SendError};

fn environment(db: &Db, dir: &Path, transport: Option<&MemoryTransport>) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.assets.build_dir = dir.join("build");
    settings.plugins.release_age.minimum_hours = 0;
    Environment {
        settings,
        db: Some(db.clone()),
        mail_transport: transport.map(|t| Arc::new(t.clone()) as Arc<dyn corlith_mail::Transport>),
        ..Environment::default()
    }
}

async fn exec(env: &Environment, args: &[&str]) -> (Result<()>, String) {
    let cli = Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
        .unwrap_or_else(|error| panic!("{args:?} does not parse: {error}"));
    let mut out = Vec::new();
    let mut input = "".as_bytes();
    let result = corlith_cli::run(
        cli.command,
        env,
        &mut Io {
            out: &mut out,
            input: &mut input,
        },
        &corlith_kernel::tools::OperatorKey::testing(),
    )
    .await;
    (result, String::from_utf8(out).expect("utf-8 output"))
}

async fn ok(env: &Environment, args: &[&str]) -> String {
    let (result, out) = exec(env, args).await;
    if let Err(error) = result {
        panic!("{args:?} failed: {error}\n{out}");
    }
    out
}

async fn audited(env: &Environment, family: &str) -> Vec<corlith_kernel::governance::AuditEntry> {
    let setup = env.setup().await.expect("setup");
    corlith_kernel::governance::audit_log(
        setup.context(),
        &corlith_kernel::governance::AuditQuery {
            action: Some(family.into()),
            limit: 50,
            ..Default::default()
        },
    )
    .await
    .expect("log")
    .entries
}

#[test]
fn the_commands_parse_and_refuse_nonsense() {
    for args in [
        ["mail", "test", "a@example.com"].as_slice(),
        &["mail", "suppress", "a@example.com"],
        &["mail", "unsuppress", "a@example.com"],
        &["mail", "suppressions"],
        &["mail", "suppressions", "--limit", "5"],
    ] {
        Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
            .unwrap_or_else(|error| panic!("{args:?}: {error}"));
    }
    for args in [
        ["mail"].as_slice(),
        &["mail", "test"],
        &["mail", "suppressions", "--limit", "x"],
    ] {
        assert!(
            Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied())).is_err(),
            "{args:?}"
        );
    }
}

#[corlith_db::test]
async fn a_test_message_goes_straight_through_the_transport(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let transport = MemoryTransport::new();
    let env = environment(&db, dir.path(), Some(&transport));
    let out = ok(&env, &["mail", "test", "Ops@Example.com"]).await;
    assert!(out.contains("accepted"), "{out}");
    let sent = transport.sent();
    assert_eq!(sent.len(), 1, "sent at once, not queued");
    assert_eq!(sent[0].to[0].address(), "Ops@Example.com");
    assert!(sent[0].subject.contains("mail test"));
    assert_eq!(
        audited(&env, "mail.test").await.len(),
        2,
        "attempted and completed"
    );

    // A refusal by the server is reported, and recorded as failed.
    transport.fail_next(SendError {
        kind: FailureKind::Permanent,
        message: "550 no such mailbox".to_owned(),
    });
    let (result, _) = exec(&env, &["mail", "test", "ops@example.com"]).await;
    let error = result.expect_err("fails").to_string();
    assert!(error.contains("sending failed"), "{error}");
    let records = audited(&env, "mail.test").await;
    assert!(
        records
            .iter()
            .any(|entry| entry.summary["phase"] == "failed"),
        "{records:?}"
    );

    let (result, _) = exec(&env, &["mail", "test", "not an address"]).await;
    assert!(result.is_err());
    assert_eq!(transport.sent().len(), 1);
}

#[corlith_db::test]
async fn the_log_transport_says_it_only_logged(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path(), None);
    let out = ok(&env, &["mail", "test", "ops@example.com"]).await;
    assert!(out.contains("only logged"), "{out}");
}

#[corlith_db::test]
async fn suppressing_lists_and_unsuppressing_are_audited(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path(), Some(&MemoryTransport::new()));
    assert_eq!(
        ok(&env, &["mail", "suppressions"]).await.trim(),
        "No suppressed addresses."
    );
    ok(&env, &["mail", "suppress", "Bounced@Example.com"]).await;
    let listed = ok(&env, &["mail", "suppressions"]).await;
    assert!(
        listed.contains("bounced@example.com") && listed.contains("manual"),
        "{listed}"
    );
    assert_eq!(audited(&env, "mail.suppress").await.len(), 2);
    assert!(
        audited(&env, "mail.suppress")
            .await
            .iter()
            .all(|entry| entry.actor_kind == "operator")
    );
    assert!(
        ok(&env, &["mail", "unsuppress", "bounced@example.com"])
            .await
            .contains("allowed again")
    );
    assert!(
        ok(&env, &["mail", "unsuppress", "bounced@example.com"])
            .await
            .contains("was not suppressed")
    );
    assert_eq!(
        ok(&env, &["mail", "suppressions"]).await.trim(),
        "No suppressed addresses."
    );
    assert_eq!(audited(&env, "mail.unsuppress").await.len(), 4);
    let (result, _) = exec(&env, &["mail", "suppress", "nope"]).await;
    assert!(result.is_err());
}

/// Notes for whom it is asked to send.
#[derive(Debug, Default)]
struct ForWhom(std::sync::Mutex<Vec<Option<&'static str>>>);

#[async_trait::async_trait]
impl corlith_mail::Transport for ForWhom {
    async fn send(&self, _: &corlith_mail::Email) -> std::result::Result<(), SendError> {
        let class = corlith_core::hooks::acting_class();
        self.0.lock().expect("not poisoned").push(class);
        Ok(())
    }
}

/// What a command does, and the hooks it fires, is the system's work, not nobody's.
#[corlith_db::test]
async fn a_command_acts_as_the_system(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let transport = Arc::new(ForWhom::default());
    let mut env = environment(&db, dir.path(), None);
    env.mail_transport = Some(transport.clone());
    ok(&env, &["mail", "test", "ops@example.com"]).await;
    assert_eq!(*transport.0.lock().expect("not poisoned"), [Some("system")]);
}
