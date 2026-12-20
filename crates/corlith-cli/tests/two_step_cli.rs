//! `corlith user two-step-reset`: lock-out recovery on a self-hosted site. The operator
//! removes an account's authenticator and recovery codes without a password; the change is
//! audited and ends the account's sessions.

use std::path::Path;

use clap::Parser;
use corlith_auth::{NewUser, time_step};
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Error, Result, Settings};
use corlith_db::Db;
use corlith_kernel::governance::{self, AuditQuery, audit_log};

fn environment(db: &Db, dir: &Path) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.assets.build_dir = dir.join("build");
    settings.plugins.release_age.minimum_hours = 0;
    Environment {
        settings,
        db: Some(db.clone()),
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

#[corlith_db::test]
async fn the_operator_resets_a_locked_out_accounts_second_step(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    let setup = env.setup().await.expect("setup");
    let ctx = setup.context();
    let witness = corlith_auth::testing::authorized();
    let alice = ctx
        .users
        .create(
            &witness,
            NewUser::new("alice", "alice@example.com", "correct horse battery staple"),
        )
        .await
        .expect("user");
    let key = governance::two_step::two_step_key(ctx).await.expect("key");
    let mut enrolled = false;
    for _ in 0..3 {
        let started = ctx
            .users
            .start_two_step(&witness, alice.id, &key)
            .await
            .expect("started");
        let code = format!(
            "{:06}",
            started.secret.code_at(time_step(chrono::Utc::now()) - 1)
        );
        if ctx
            .users
            .confirm_two_step(&witness, alice.id, &started.binding, &code, &key)
            .await
            .is_ok()
        {
            enrolled = true;
            break;
        }
    }
    assert!(enrolled);
    let epoch = ctx.users.credential_epoch(alice.id).await.expect("epoch");

    let (result, out) = exec(&env, &["user", "two-step-reset", "alice"]).await;
    result.expect("reset");
    assert!(out.contains("Two-step sign-in of alice was reset"), "{out}");
    let status = ctx.users.two_step_status(alice.id).await.expect("status");
    assert!(!status.enrolled());
    assert_eq!(status.recovery_codes_left, 0);
    assert!(ctx.users.credential_epoch(alice.id).await.expect("epoch") > epoch);
    let records = audit_log(
        ctx,
        &AuditQuery {
            action: Some(governance::two_step::RESET.name().to_owned()),
            limit: 5,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert_eq!(records.entries.len(), 1);
    assert_eq!(records.entries[0].source, "cli");
    assert_eq!(records.entries[0].actor_kind, "operator");

    // Again: nothing to reset, said plainly; an unknown account is not found.
    let (result, out) = exec(&env, &["user", "two-step-reset", "alice"]).await;
    result.expect("second reset");
    assert!(out.contains("alice had no two-step sign-in"), "{out}");
    let (result, _) = exec(&env, &["user", "two-step-reset", "nobody"]).await;
    assert!(matches!(result, Err(Error::NotFound(_))));
}
