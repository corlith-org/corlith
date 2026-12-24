//! `corlith scaffold`: what it writes passes the checks, installs and imports; and nothing that is
//! there is written over.

use std::path::Path;

use clap::Parser;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Result, Settings};
use corlith_db::Db;
use corlith_plugin::{Package, generate_keypair};

fn environment(db: &Db, dir: &Path, trusted: &str) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.assets.build_dir = dir.join("build");
    settings.plugins.release_age.minimum_hours = 0;
    settings.plugins.trusted_keys = vec![trusted.to_owned()];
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
    let mut io = Io {
        out: &mut out,
        input: &mut "".as_bytes(),
    };
    let operator = corlith_kernel::tools::OperatorKey::testing();
    let result = corlith_cli::run(cli.command, env, &mut io, &operator).await;
    (result, String::from_utf8(out).expect("utf-8 output"))
}

async fn ok(env: &Environment, args: &[&str]) -> String {
    let (result, out) = exec(env, args).await;
    if let Err(error) = result {
        panic!("{args:?} failed: {error}\n{out}");
    }
    out
}

fn text(path: &Path) -> &str {
    path.to_str().expect("a utf-8 path")
}

#[corlith_db::test]
async fn a_theme_and_a_content_type_are_begun_and_used(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = generate_keypair();
    let env = environment(&db, dir.path(), &public);

    let theme = dir.path().join("themes/quiet");
    let label = "Quiet \"night\" é";
    let new = [
        "scaffold",
        "theme",
        "quiet",
        "--label",
        label,
        "--out",
        text(&theme),
    ];
    let said = ok(&env, &new).await;
    assert!(
        said.contains("quiet 1.0.0: the theme passes every check"),
        "{said}"
    );
    let manifest = std::fs::read_to_string(theme.join("plugin.toml")).expect("reads");
    assert!(!manifest.to_lowercase().contains("harbour"), "{manifest}");
    ok(&env, &["theme", "check", text(&theme)]).await;
    let mut package = Package::from_dir(&theme).expect("reads");
    assert_eq!(package.manifest.name, label);
    package.sign(&key);
    let file = dir.path().join("quiet.tar.gz");
    std::fs::write(&file, package.to_archive().expect("archive")).expect("writes");
    ok(&env, &["plugin", "install", text(&file)]).await;
    let digest = {
        let setup = env.setup().await.expect("setup");
        let id = corlith_core::Identifier::new("quiet").expect("an id");
        let review = setup.context().plugins.review(&id).await.expect("reviews");
        review.consent_sha256
    };
    ok(
        &env,
        &[
            "plugin",
            "enable",
            "quiet",
            "--grant-all-requested",
            "--reviewed",
            &digest,
        ],
    )
    .await;
    ok(&env, &["theme", "use", "quiet"]).await;
    assert!(ok(&env, &["theme", "list"]).await.contains("* quiet 1.0.0"));

    let config = dir.path().join("config");
    let new_type = [
        "scaffold",
        "content-type",
        "press_release",
        "--out",
        text(&config),
    ];
    ok(&env, &new_type).await;
    let import = [
        "config",
        "import",
        text(&config),
        "--only",
        "subtype.content.press_release",
        "--yes",
    ];
    let said = ok(&env, &import).await;
    assert!(
        said.contains("subtype.content.press_release: created"),
        "{said}"
    );
    let said = ok(&env, &["content", "describe", "--type", "press_release"]).await;
    assert!(
        said.contains("Press release") && said.contains("summary"),
        "{said}"
    );
    ok(
        &env,
        &["content", "sample", "press_release", "--count", "1"],
    )
    .await;

    // Nothing is written over: not a file, not a directory.
    let document = config.join("subtype.content.press_release.yml");
    std::fs::write(&document, "mine").expect("writes");
    std::fs::write(theme.join("plugin.toml"), "mine").expect("writes");
    let plugin = dir.path().join("reading_list");
    let new_plugin = ["scaffold", "plugin", "reading_list", "--out", text(&plugin)];
    ok(&env, &new_plugin).await;
    std::fs::write(plugin.join("src/lib.rs"), "mine").expect("writes");
    for args in [&new[..], &new_type, &new_plugin] {
        exec(&env, args).await.0.expect_err("is there");
    }
    for file in [
        document,
        theme.join("plugin.toml"),
        plugin.join("src/lib.rs"),
    ] {
        assert_eq!(
            std::fs::read_to_string(&file).expect("reads"),
            "mine",
            "{file:?}"
        );
    }
    assert!(plugin.join("Cargo.toml").exists());
}
