//! The command-line side of the fifteenth security review: an enrolment code the operator
//! issues (F2, for sites that send no mail) and the explicit replacement of a site key the
//! site refuses to replace by itself (F6).

use clap::Parser;
use corlith_auth::NewUser;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Error, Identifier, Result, Settings};
use corlith_db::Db;
use corlith_kernel::governance::{self, AuditQuery, audit_log};

fn environment(db: &Db, dir: &std::path::Path) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.assets.build_dir = dir.join("build");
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

async fn audited(ctx: &corlith_kernel::AppContext, action: &str) -> usize {
    audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit")
    .entries
    .len()
}

#[corlith_db::test]
async fn the_operator_issues_an_enrolment_code_and_replaces_an_unreadable_key(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    let setup = env.setup().await.expect("setup");
    let ctx = setup.context();
    ctx.users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("alice", "alice@example.com", "correct horse battery staple"),
        )
        .await
        .expect("user");

    let (result, out) = exec(&env, &["user", "two-step-enrolment-code", "alice"]).await;
    result.expect("issued");
    let code = out
        .split_whitespace()
        .find(|word| word.len() == 19 && word.matches('-').count() == 3)
        .unwrap_or_else(|| panic!("no code in {out}"));
    assert!(out.contains("Enrolment code of alice"), "{out}");
    assert_eq!(code.len(), 19);
    assert_eq!(
        audited(ctx, governance::two_step::ENROLMENT_CODE.name()).await,
        1
    );
    let (result, _) = exec(&env, &["user", "two-step-enrolment-code", "nobody"]).await;
    assert!(matches!(result, Err(Error::NotFound(_))));

    // A damaged key: refused until the operator replaces it, and only with --yes.
    ctx.kv
        .namespace(Identifier::new("auth").expect("namespace"))
        .set("two_step_key", &serde_json::json!("damaged"))
        .await
        .expect("damaged");
    assert!(governance::two_step::two_step_key(ctx).await.is_err());
    let (result, _) = exec(&env, &["db", "site-key-reset", "--key", "two-step"]).await;
    assert!(matches!(result, Err(Error::Validation(_))), "{result:?}");
    assert!(governance::two_step::two_step_key(ctx).await.is_err());
    let (result, out) = exec(
        &env,
        &["db", "site-key-reset", "--key", "two-step", "--yes"],
    )
    .await;
    result.expect("replaced");
    assert!(out.contains("The two-step key was replaced"), "{out}");
    governance::two_step::two_step_key(ctx)
        .await
        .expect("readable again");
    assert_eq!(audited(ctx, governance::SITE_KEY_RESET.name()).await, 1);
}
