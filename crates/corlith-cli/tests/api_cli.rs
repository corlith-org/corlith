//! `corlith api token create|list|revoke`, driven through argument parsing and
//! [`corlith_cli::run`] against a real database: the token is printed once, listed without
//! its secret, revoked by prefix, and both changes are audited as the command-line operator.

use std::path::Path;

use clap::Parser;
use corlith_auth::NewUser;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Result, Settings};
use corlith_db::Db;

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

async fn ok(env: &Environment, args: &[&str]) -> String {
    let (result, out) = exec(env, args).await;
    if let Err(error) = result {
        panic!("{args:?} failed: {error}\n{out}");
    }
    out
}

#[test]
fn the_commands_parse() {
    for args in [
        ["api", "token", "create", "--user", "a", "--name", "n"].as_slice(),
        &[
            "api",
            "token",
            "create",
            "--user",
            "a",
            "--name",
            "n",
            "--scope",
            "x.y",
            "--scope",
            "z",
            "--expires-in-days",
            "7",
        ],
        &["api", "token", "list"],
        &["api", "token", "list", "--user", "a"],
        &["api", "token", "revoke", "crlt_0123456789ab"],
    ] {
        Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
            .unwrap_or_else(|error| panic!("{args:?}: {error}"));
    }
    assert!(Cli::try_parse_from(["corlith", "api", "token", "create", "--name", "n"]).is_err());
}

#[corlith_db::test]
async fn tokens_are_made_listed_and_revoked_from_the_command_line(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    {
        let setup = env.setup().await.expect("setup");
        setup
            .context()
            .users
            .create(
                &corlith_auth::testing::authorized(),
                NewUser::new("alice", "alice@example.com", "correct horse battery staple"),
            )
            .await
            .expect("user");
    }
    let made = ok(
        &env,
        &[
            "api",
            "token",
            "create",
            "--user",
            "alice",
            "--name",
            "deploy",
            "--scope",
            "content.view_published",
        ],
    )
    .await;
    let token = made
        .lines()
        .find(|line| line.starts_with("crlt_"))
        .expect("the token is printed")
        .to_owned();
    let prefix = token.rsplit_once('_').expect("shape").0.to_owned();
    let listed = ok(&env, &["api", "token", "list", "--user", "alice"]).await;
    assert!(listed.contains(&prefix), "{listed}");
    assert!(listed.contains("active") && listed.contains("content.view_published"));
    assert!(!listed.contains(&token), "the secret is never listed");
    let (refused, _) = exec(
        &env,
        &["api", "token", "create", "--user", "nobody", "--name", "x"],
    )
    .await;
    assert!(refused.is_err());
    let (bad_scope, _) = exec(
        &env,
        &[
            "api", "token", "create", "--user", "alice", "--name", "x", "--scope", "made.up",
        ],
    )
    .await;
    assert!(bad_scope.is_err());
    let revoked = ok(&env, &["api", "token", "revoke", &prefix]).await;
    assert!(revoked.contains("Revoked"), "{revoked}");
    let listed = ok(&env, &["api", "token", "list"]).await;
    assert!(listed.contains("revoked"), "{listed}");
    let setup = env.setup().await.expect("setup");
    let records = corlith_kernel::governance::audit_log(
        setup.context(),
        &corlith_kernel::governance::AuditQuery {
            action: Some("api.token.".into()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("audit")
    .entries;
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|entry| entry.source == "cli"));
}
