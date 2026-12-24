//! Operating a site from the command line, each command starting the application itself:
//! maintenance, `doctor`, single configuration values, the cache, and a deploy.

use clap::Parser;
use corlith_cli::tool::exit_status;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Result, Settings};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{EntityData, NewEntity, RevisionMeta};
use corlith_kernel::{AppContext, Setup};
use corlith_tools::exit;
use serde_json::Value;

fn environment(db: &Db, dir: &std::path::Path) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.assets.build_dir = dir.join("build");
    settings.storage.files_dir = dir.join("files");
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

async fn done(env: &Environment, args: &[&str]) -> String {
    let (result, out) = exec(env, args).await;
    result.unwrap_or_else(|error| panic!("{args:?}: {error}\n{out}"));
    out
}

async fn refused(env: &Environment, args: &[&str]) -> (u8, String) {
    let (result, _) = exec(env, args).await;
    let error = result
        .err()
        .unwrap_or_else(|| panic!("{args:?} was not refused"));
    (exit_status(&error), error.to_string())
}

/// Make the site look as before its last migration of the media module: the record of it alone is
/// removed, which is what a check goes by.
async fn forget_a_migration(db: &Db) -> String {
    let steps = db.applied_steps().await.expect("steps");
    let (provider, name, _) = steps
        .iter()
        .filter(|(provider, _, _)| provider == "media")
        .max_by(|a, b| a.1.cmp(&b.1))
        .expect("a media migration");
    db.execute(
        &Query::delete()
            .from_table("migration_steps")
            .and_where(Expr::col("provider").eq(provider.clone()))
            .and_where(Expr::col("name").eq(name.clone()))
            .to_owned(),
    )
    .await
    .expect("forgotten");
    format!("{provider}/{name}")
}

#[corlith_db::test]
async fn maintenance_is_switched_from_the_command_line(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    assert!(done(&env, &["maintenance", "status"]).await.contains("off"));
    let out = done(&env, &["maintenance", "on", "--retry-after", "90"]).await;
    assert!(
        out.contains("on since") && out.contains("90 seconds"),
        "{out}"
    );
    let out = done(&env, &["maintenance", "status", "--format", "json"]).await;
    let state: Value = serde_json::from_str(&out).expect("JSON");
    assert_eq!(
        (&state["on"], &state["retry_after"]),
        (&true.into(), &90.into())
    );
    let (status, _) = refused(&env, &["maintenance", "on", "--retry-after", "0"]).await;
    assert_eq!(status, exit::INVALID);
    assert!(done(&env, &["maintenance", "off"]).await.contains("off"));
}

/// Sixty-eighth review BI3: what is stored of maintenance and cannot be read (another version's
/// entry) is on, and the command line ends it.
#[corlith_db::test]
async fn bi3_the_command_line_ends_a_maintenance_it_cannot_read(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    done(&env, &["migrate"]).await;
    let entries = corlith_entity::KvStore::new(db.clone())
        .namespace(corlith_core::Identifier::new("kernel").expect("name"));
    let newer = serde_json::json!({ "mode": "read_only" });
    entries.set("maintenance", &newer).await.expect("stored");
    let out = done(&env, &["maintenance", "status"]).await;
    assert!(
        out.contains("is on") && out.contains("cannot be read"),
        "{out}"
    );
    let (_, out) = exec(&env, &["doctor"]).await;
    assert!(out.contains("visitors are turned away"), "{out}");
    // A deploy does not take it for its own.
    let out = done(&env, &["deploy", "--yes"]).await;
    assert!(out.contains("still in maintenance"), "{out}");
    assert_eq!(entries.get("maintenance").await.expect("read"), Some(newer));
    assert!(done(&env, &["maintenance", "off"]).await.contains("off"));
    assert_eq!(entries.get("maintenance").await.expect("read"), None);
}

/// Sixty-eighth review BI9: a module this version adds without a migration was installed by the
/// check that was to come before the deploy. It is reported, and stays not installed.
#[corlith_db::test]
async fn bi9_the_doctor_installs_no_module(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    done(&env, &["migrate"]).await;
    // As before the version that brought it.
    let config = corlith_entity::ConfigStore::new(db.clone());
    let marker = "system.module.search";
    assert!(config.get(marker).await.expect("read").is_some());
    config.delete(marker).await.expect("removed");
    let (result, out) = exec(&env, &["doctor"]).await;
    result.expect_err("a module waits");
    assert!(
        out.contains("modules: ") && out.contains("search") && out.contains("corlith deploy"),
        "{out}"
    );
    assert_eq!(config.get(marker).await.expect("read"), None);
}

/// Sixty-eighth review BI10: files no site imports are refused before maintenance goes on, a
/// migration is applied or a deploy is recorded.
#[corlith_db::test]
async fn bi10_files_no_site_imports_stop_a_deploy_before_it_begins(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    done(&env, &["migrate"]).await;
    let waiting = forget_a_migration(&db).await;
    let before = db.applied_steps().await.expect("steps");
    for (at, file, text) in [
        (0, "no.such_document.yml", "a: 1\n"),
        (1, "system.module.search.yml", "version: 1\n"),
        (2, "Not a name.yml", "a: 1\n"),
        (3, "system.site.yml", "name: [\n"),
    ] {
        let config = dir.path().join(format!("config{at}"));
        std::fs::create_dir(&config).expect("dir");
        std::fs::write(config.join(file), text).expect("written");
        let config = config.display().to_string();
        let (status, error) = refused(&env, &["deploy", &config, "--yes"]).await;
        assert_eq!(status, exit::INVALID, "{file}: {error}");
        assert!(!error.contains("the deploy stopped"), "{file}: {error}");
        assert_eq!(
            db.applied_steps().await.expect("steps"),
            before,
            "{file}: {waiting} waits still"
        );
        let entries = corlith_entity::KvStore::new(db.clone())
            .namespace(corlith_core::Identifier::new("kernel").expect("name"));
        for key in ["maintenance", "deploy"] {
            assert_eq!(entries.get(key).await.expect("read"), None, "{file}: {key}");
        }
    }
}

/// Healthy, then with migrations waiting: said, with the exit status, and not applied (nor is a
/// module installed: `bi9_the_doctor_installs_no_module`).
#[corlith_db::test]
async fn the_doctor_reports_and_applies_no_migration(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    // A new database: everything waits, and looking does not make a site of it.
    let (result, out) = exec(&env, &["doctor"]).await;
    assert_eq!(exit_status(&result.expect_err("a problem")), exit::FAILURE);
    assert!(
        out.contains("migrations:") && out.contains("pending"),
        "{out}"
    );
    assert!(db.applied_steps().await.expect("steps").is_empty());

    done(&env, &["migrate"]).await;
    let out = done(&env, &["doctor"]).await;
    for check in [
        "database",
        "migrations",
        "deploy",
        "maintenance",
        "plugins",
        "storage",
        "mail",
        "cache",
        "search",
        "jobs",
    ] {
        assert!(out.contains(&format!("{check}: ")), "{check}: {out}");
    }
    // Mail is not set up here: a warning, which counts only when asked to.
    let (result, out) = exec(&env, &["doctor", "--strict", "--format", "json"]).await;
    result.expect_err("a warning, strictly");
    let report: Value = serde_json::from_str(&out).expect("JSON");
    assert_eq!(report["healthy"], false);
    assert!(
        report["checks"]
            .as_array()
            .expect("checks")
            .iter()
            .any(|check| check["check"] == "mail" && check["outcome"] == "warning"),
        "{report}"
    );

    let name = forget_a_migration(&db).await;
    let applied = db.applied_steps().await.expect("steps");
    let (result, out) = exec(&env, &["doctor"]).await;
    result.expect_err("a migration waits");
    assert!(
        out.contains(&name) && out.contains("corlith deploy"),
        "{out}"
    );
    assert_eq!(db.applied_steps().await.expect("steps"), applied);
}

/// The doctor finds a storage that cannot be used, and says the rest all the same.
#[corlith_db::test]
async fn the_doctor_reports_a_failed_deploy(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    done(&env, &["migrate"]).await;
    let config = dir.path().join("config");
    std::fs::create_dir(&config).expect("dir");
    // Only the site's own checks find it: a deploy refuses the name of a file before it begins.
    std::fs::write(config.join("system.site.yml"), "name: [1]\n").expect("written");
    let config = config.display().to_string();
    let (result, _) = exec(&env, &["deploy", &config, "--yes"]).await;
    let error = result.expect_err("a refused import");
    assert_eq!(exit_status(&error), exit::INVALID, "{error}");
    assert!(
        error.to_string().contains("maintenance stays on"),
        "{error}"
    );
    let (result, out) = exec(&env, &["doctor"]).await;
    result.expect_err("a failed deploy");
    assert!(out.contains("stopped at the step"), "{out}");
    assert!(out.contains("visitors are turned away"), "{out}");
    assert!(out.contains("search: "), "{out}");
}

async fn started(env: &Environment) -> Setup {
    env.setup().await.expect("setup")
}

#[corlith_db::test]
async fn one_configuration_value_is_read_compared_and_changed(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    done(
        &env,
        &["config", "set", "system.site", "name: My site", "--yes"],
    )
    .await;
    let name = ["config", "get", "system.site", "--key", "name"];
    assert_eq!(done(&env, &name).await.trim(), "My site");
    let files = dir.path().join("config").display().to_string();
    done(&env, &["config", "export", &files]).await;
    assert!(
        done(&env, &["config", "status", &files])
            .await
            .contains("Nothing differs")
    );

    // Not confirmed, and as a dry run, it changes nothing.
    let set = ["config", "set", "system.site", "Other", "--key", "name"];
    let (status, _) = refused(&env, &[&set[..], &["--no-input"]].concat()).await;
    assert_eq!(status, exit::UNCONFIRMED);
    let out = done(&env, &[&set[..], &["--dry-run"]].concat()).await;
    assert!(out.contains("system.site: would be updated"), "{out}");
    assert_eq!(done(&env, &name).await.trim(), "My site");
    done(&env, &[&set[..], &["--yes"]].concat()).await;
    assert_eq!(done(&env, &name).await.trim(), "Other");

    let out = done(&env, &["config", "status", &files]).await;
    assert_eq!(out.trim(), "system.site: changed");
    let out = done(&env, &["config", "diff", &files]).await;
    assert!(
        out.contains("name: \"Other\" on the site, \"My site\" in the files"),
        "{out}"
    );

    // The checks of an import: a value that does not fit, an unknown document, and a type that
    // content is of.
    for (args, status) in [
        (
            vec!["config", "set", "system.site", "[1]", "--key", "name"],
            exit::INVALID,
        ),
        (vec!["config", "set", "no.such", "1"], exit::INVALID),
        (
            vec!["config", "set", "system.module.admin", "{}"],
            exit::INVALID,
        ),
        (vec!["config", "delete", "listing.none"], exit::NOT_FOUND),
        (
            vec!["config", "delete", "system.site", "--key", "nothing"],
            exit::NOT_FOUND,
        ),
        (
            vec!["config", "get", "system.module.admin"],
            exit::NOT_FOUND,
        ),
    ] {
        let mut args = args;
        if args[1] != "get" {
            args.push("--yes");
        }
        let (found, error) = refused(&env, &args).await;
        assert_eq!(found, status, "{args:?}: {error}");
    }
    let setup = started(&env).await;
    article(setup.context(), "Garden tools").await;
    let (result, _) = exec(
        &env,
        &["config", "delete", "subtype.content.article", "--yes"],
    )
    .await;
    result.expect_err("content is of this type");
    done(&env, &["config", "delete", "system.site", "--yes"]).await;
    let (status, _) = refused(&env, &["config", "get", "system.site"]).await;
    assert_eq!(status, exit::NOT_FOUND);
}

/// A secret is shown, compared and set by none of these commands.
#[corlith_db::test]
async fn a_secret_stays_one(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    let setup = started(&env).await;
    let ctx = setup.context();
    // What the site marks as secret, as it does a plugin's secret setting.
    ctx.config
        .set(
            "system.site",
            &serde_json::json!({ "name": "hidden words" }),
        )
        .await
        .expect("stored");
    ctx.config.mark_secret("system.site");
    let operator =
        corlith_kernel::tools::Invoker::operator(&corlith_kernel::tools::OperatorKey::testing());
    let run = |name: &'static str, input: Value| {
        let operator = operator.clone();
        async move {
            corlith_kernel::tools::run(
                ctx,
                &operator,
                name,
                input,
                corlith_kernel::tools::Flags {
                    confirmed: true,
                    dry_run: false,
                },
            )
            .await
        }
    };
    let got = run("config.get", serde_json::json!({ "name": "system.site" }))
        .await
        .expect("read");
    let files = serde_json::json!({ "system.site": { "name": "hidden words" } });
    let differs = run("config.diff", serde_json::json!({ "documents": files }))
        .await
        .expect("compared");
    for ran in [&got, &differs] {
        assert!(!ran.output.to_string().contains("hidden"), "{}", ran.output);
        assert!(!ran.text.concat().contains("hidden"), "{:?}", ran.text);
    }
    let secret = differs.output["differences"]
        .as_array()
        .expect("differences")
        .iter()
        .find(|document| document["name"] == "system.site")
        .expect("named")
        .clone();
    assert_eq!(
        secret["difference"], "secret",
        "whether it is the same is not said"
    );
    for input in [
        serde_json::json!({ "name": "system.site", "value": { "name": "x" } }),
        serde_json::json!({ "name": "system.site", "value": "x", "key": "name" }),
    ] {
        let error = run("config.set", input).await.expect_err("refused");
        assert!(error.to_string().contains("secret"), "{error}");
    }
    run(
        "config.delete",
        serde_json::json!({ "name": "system.site", "key": "name" }),
    )
    .await
    .expect_err("refused");
}

async fn article(ctx: &AppContext, title: &str) {
    let name = |name: &str| corlith_core::Identifier::new(name).expect("name");
    ctx.entities
        .create(
            NewEntity::new(
                name("content"),
                name("article"),
                EntityData::new(title).published(true),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("created");
}

async fn pages_cached(env: &Environment) -> u64 {
    let out = done(env, &["cache", "bins", "--format", "json"]).await;
    let bins: Value = serde_json::from_str(&out).expect("JSON");
    bins["bins"]
        .as_array()
        .expect("bins")
        .iter()
        .filter(|bin| bin["bin"] == "pages" && bin["tier"] == "database")
        .filter_map(|bin| bin["entries"].as_u64())
        .sum()
}

#[corlith_db::test]
async fn the_cache_is_warmed_measured_and_invalidated(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    article(started(&env).await.context(), "Garden tools").await;
    assert_eq!(
        done(&env, &["cache", "warm"]).await.trim(),
        "Warmed 2 pages."
    );
    // Two entries a page: what it varies by, and the page.
    assert_eq!(pages_cached(&env).await, 4);
    let out = done(
        &env,
        &["cache", "invalidate", "--tag", "config:system.site"],
    )
    .await;
    assert_eq!(out.trim(), "Invalidated config:system.site.");
    let (status, _) = refused(&env, &["cache", "invalidate", "--tag", "two words"]).await;
    assert_eq!(status, exit::INVALID);
}

/// A deploy from the command line: refused before anything changes without its confirmation;
/// then maintenance on before the pending migration, the files imported, and off again.
#[corlith_db::test]
async fn a_site_is_deployed(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    done(
        &env,
        &["config", "set", "system.site", "name: One", "--yes"],
    )
    .await;
    let files = dir.path().join("config").display().to_string();
    done(&env, &["config", "export", &files]).await;
    done(
        &env,
        &["config", "set", "system.site", "name: Two", "--yes"],
    )
    .await;

    for args in [
        vec!["deploy", &files, "--no-input"],
        vec!["deploy", &files, "--dry-run"],
    ] {
        refused(&env, &args).await;
    }
    let out = done(&env, &["deploy", "status"]).await;
    assert!(out.contains("No deploy yet"), "{out}");
    assert!(out.contains("media.record_file_uses_"), "{out}");

    let out = done(&env, &["deploy", &files, "--yes"]).await;
    let steps: Vec<&str> = out
        .lines()
        .filter_map(|line| line.split_once(": ").map(|(step, _)| step))
        .collect();
    assert_eq!(
        steps,
        [
            "maintenance on",
            "migrations",
            "configuration",
            "one-time steps",
            "caches",
            "maintenance off"
        ],
        "{out}"
    );
    assert!(out.contains("1 updated"), "{out}");
    let name = done(&env, &["config", "get", "system.site", "--key", "name"]).await;
    assert_eq!(name.trim(), "One");
    assert!(done(&env, &["maintenance", "status"]).await.contains("off"));
    assert!(done(&env, &["deploy", "status"]).await.contains("is done"));
    assert!(
        pages_cached(&env).await >= 1,
        "warmed pages outlive the end"
    );

    let (status, _) = refused(&env, &["deploy", "mark", "no.such"]).await;
    assert_eq!(status, exit::NOT_FOUND);
}

/// A database with nothing in it is deployed too: the gate's own tables come first.
#[corlith_db::test]
async fn a_new_site_is_deployed(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    let out = done(&env, &["deploy", "--yes", "--keep-maintenance"]).await;
    assert!(out.contains("only after the migrations"), "{out}");
    assert!(out.contains("still in maintenance"), "{out}");
    assert!(
        done(&env, &["maintenance", "status"])
            .await
            .contains("a deploy")
    );
}
