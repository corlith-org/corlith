//! `corlith personal export|erase`: nothing is deleted without `--yes`, and a word that is no
//! address is refused. What is found and erased is the kernel's (`tests/plugin_personal.rs`).

use std::path::Path;

use clap::Parser;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Result, Settings};
use corlith_db::Db;
use corlith_db::sea_query::Query;

fn environment(db: &Db, dir: &Path) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.assets.build_dir = dir.join("build");
    Environment {
        settings,
        db: Some(db.clone()),
        ..Environment::default()
    }
}

async fn exec(env: &Environment, args: &[&str]) -> Result<String> {
    let cli = Cli::try_parse_from(["corlith", "personal"].iter().chain(args)).expect("parses");
    let mut out = Vec::new();
    let mut input = "".as_bytes();
    let mut io = Io {
        out: &mut out,
        input: &mut input,
    };
    let operator = corlith_kernel::tools::OperatorKey::testing();
    corlith_cli::run(cli.command, env, &mut io, &operator).await?;
    Ok(String::from_utf8(out).expect("utf-8 output"))
}

#[corlith_db::test]
async fn personal_data_is_exported_and_erased_only_when_told_to(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let env = environment(&db, dir.path());
    let out = exec(&env, &["export", "ann@example.com"])
        .await
        .expect("exports");
    let found: serde_json::Value = serde_json::from_str(&out).expect("JSON");
    let nothing = corlith_kernel::plugin_personal::PersonalData::default();
    assert_eq!(found, serde_json::to_value(nothing).expect("JSON"));
    let out = exec(&env, &["erase", "ann@example.com"])
        .await
        .expect("says");
    assert!(out.contains("Nothing was deleted"), "{out}");
    let out = exec(&env, &["erase", "ann@example.com", "--yes"])
        .await
        .expect("erases");
    assert!(out.contains("Erased 0 records, 0 queued messages"), "{out}");
    assert!(exec(&env, &["export", "ann"]).await.is_err());
}

/// An erasure that leaves something says what, and fails: a script never takes it for done.
#[corlith_db::test]
async fn an_erasure_that_leaves_something_fails(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let env = environment(&db, dir.path());
    exec(&env, &["export", "ann@example.com"])
        .await
        .expect("sets up");
    // Of a collection that does not say it is about people.
    let now = corlith_db::Timestamp::saturating(chrono::Utc::now());
    let record = Query::insert()
        .into_table("plugin_records")
        .columns([
            "plugin",
            "collection",
            "id",
            "version",
            "value",
            "bytes",
            "names_files",
            "written_at",
        ])
        .values([
            "shop".into(),
            "notes".into(),
            "1".into(),
            1_i64.into(),
            r#"{"text":"ann@example.com called"}"#.into(),
            1_i64.into(),
            false.into(),
            now.into(),
        ])
        .expect("as many values")
        .to_owned();
    db.execute(&record).await.expect("written");
    let cli = Cli::try_parse_from(["corlith", "personal", "erase", "ann@example.com", "--yes"])
        .expect("parses");
    let mut out = Vec::new();
    let mut io = Io {
        out: &mut out,
        input: &mut "".as_bytes(),
    };
    let operator = corlith_kernel::tools::OperatorKey::testing();
    corlith_cli::run(cli.command, &env, &mut io, &operator)
        .await
        .expect_err("not done");
    let out = String::from_utf8(out).expect("utf-8 output");
    assert!(out.contains("Left: records `notes` of `shop`"), "{out}");
}
