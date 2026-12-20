//! `corlith search status|rebuild`: the index in use and its documents; a rebuild in this
//! process that indexes every searched item and is audited.

use clap::Parser;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Result, Settings};
use corlith_db::Db;
use corlith_entity::{EntityData, NewEntity, RevisionMeta};
use corlith_kernel::governance::AuditQuery;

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

#[corlith_db::test]
async fn search_status_and_rebuild_run_from_the_command_line(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    let (result, out) = exec(&env, &["search", "status"]).await;
    result.expect("status");
    assert!(out.contains("Index: "), "{out}");
    assert!(out.contains("Last rebuild: none"), "{out}");
    // An item written straight to storage (no index job ran) is indexed by a rebuild.
    let setup = env.setup().await.expect("setup");
    let ctx = setup.context();
    let content = corlith_core::Identifier::new("content").expect("name");
    let article = corlith_core::Identifier::new("article").expect("name");
    ctx.entities
        .create(
            NewEntity::new(
                content,
                article,
                EntityData::new("Garden tools").published(true),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("created");
    let (result, out) = exec(&env, &["search", "rebuild"]).await;
    result.expect("rebuild");
    assert!(out.contains("Indexed 1 item row(s)"), "{out}");
    let (result, out) = exec(&env, &["search", "status"]).await;
    result.expect("status");
    assert!(out.contains("Documents: 1"), "{out}");
    assert!(out.contains("Last rebuild: done (1 of 1 rows)"), "{out}");
    let audited = corlith_kernel::governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(corlith_kernel::search::REBUILD.name().to_owned()),
            source: None,
            search: None,
            limit: 5,
            offset: 0,
        },
    )
    .await
    .expect("audit");
    assert_eq!(audited.total, 1);
}
