//! The `corlith` commands, driven through argument parsing and [`corlith_cli::run`]
//! against a real database (one per test) and temporary directories.

use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use corlith_ai::testing::{MockProvider, minimal_plugin_files, submission};
use corlith_auth::UserStatus;
use corlith_cli::{Cli, Environment, Io, plugin};
use corlith_core::official::PUBLISHER_KEYS;
use corlith_core::{Error, Result, Settings};
use corlith_db::Db;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PASSWORD: &str = "a perfectly long passphrase";

/// An environment on `db` with plugins and the frontend build under `dir`.
fn environment(db: &Db, dir: &Path) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.assets.build_dir = dir.join("build");
    // No soak period: upgrades activate at once unless a test asks for one.
    settings.plugins.release_age.minimum_hours = 0;
    // Another process's change (a command run beside a held context) is seen at once: the
    // default lets a server's memory tier lag by a second.
    settings.cache.sync_interval_ms = 0;
    Environment {
        settings,
        db: Some(db.clone()),
        ..Environment::default()
    }
}

/// Parse `args` like the binary does and run them with `stdin`; returns the result and
/// standard output.
async fn exec(env: &Environment, args: &[&str], stdin: &str) -> (Result<()>, String) {
    let cli = Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
        .unwrap_or_else(|error| panic!("{args:?} does not parse: {error}"));
    let mut out = Vec::new();
    let mut input = stdin.as_bytes();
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

async fn ok(env: &Environment, args: &[&str], stdin: &str) -> String {
    let (result, out) = exec(env, args, stdin).await;
    if let Err(error) = result {
        panic!("{args:?} failed: {error}\n{out}");
    }
    out
}

/// The manifest digest `plugin review <id>` shows (`0` when there is nothing to review):
/// what `plugin enable --reviewed` binds consent to.
/// The consent digest `plugin review` shows (the package and its signer).
async fn digest(env: &Environment, id: &str) -> String {
    review_digest(env, &["plugin", "review", id]).await
}

/// The consent digest of the update staged for `id`.
async fn candidate_digest(env: &Environment, id: &str) -> String {
    review_digest(env, &["plugin", "review", id, "--candidate"]).await
}

async fn review_digest(env: &Environment, args: &[&str]) -> String {
    let (result, out) = exec(env, args, "").await;
    if result.is_err() {
        return "0".to_owned();
    }
    out.lines()
        .find_map(|line| line.trim().strip_prefix("consent sha256: "))
        .expect("review shows the digest")
        .to_owned()
}

async fn fails(env: &Environment, args: &[&str], stdin: &str) -> Error {
    exec(env, args, stdin)
        .await
        .0
        .expect_err(&format!("{args:?} must fail"))
}

#[corlith_db::test]
async fn migrate_reports_what_it_applied_then_nothing(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path());
    let first = ok(&env, &["migrate"], "").await;
    assert!(first.contains("Applied migration auth/"), "{first}");
    assert!(first.contains("Installed module admin"), "{first}");
    // The reference index is built once (a new site has nothing to index).
    assert!(
        first.contains("Built the entity reference index (0 references)"),
        "{first}"
    );
    let second = ok(&env, &["migrate"], "").await;
    assert_eq!(second.trim(), "Nothing to do: the database is up to date.");

    let mut broken = environment(&db, dir.path());
    broken.db = None;
    broken.settings.database.url = "postgres://nobody:x@127.0.0.1:1/none".into();
    assert!(matches!(
        fails(&broken, &["migrate"], "").await,
        Error::Storage(_)
    ));
}

#[corlith_db::test]
async fn the_first_administrator_is_asked_for_the_time_zone(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    env.password_env = Some(PASSWORD.to_owned());
    let setup = env.setup().await.expect("setup");
    let chosen = async || {
        corlith_kernel::editorial::chosen_zone(setup.context())
            .await
            .expect("zone")
    };
    fn create<'a>(who: &'a str, mail: &'a str, more: &[&'a str]) -> Vec<&'a str> {
        let first = ["user", "create", who, mail, "--role", "administrator"];
        [&first[..], more].concat()
    }
    // A zone that is none: no account is made.
    fails(
        &env,
        &create("ann", "ann@example.com", &["--time-zone", "Mars/Olympus"]),
        "",
    )
    .await;
    // Nobody to ask: it is said.
    let out = ok(&env, &create("ann", "ann@example.com", &[]), "").await;
    assert!(out.contains("has no time zone yet"), "{out}");
    let json = ok(
        &env,
        &create("bob", "bob@example.com", &["--format", "json"]),
        "",
    )
    .await;
    assert!(!json.contains("time zone"), "{json}");
    assert_eq!(chosen().await, None);

    // At a terminal: asked again after a mistake; Enter takes this machine's, but never UTC.
    env.terminal = true;
    env.time_zone = Some("Etc/UTC".to_owned());
    let out = ok(&env, &create("cat", "cat@example.com", &[]), "\n").await;
    assert!(out.contains("to choose later"), "{out}");
    assert_eq!(chosen().await, None);
    env.time_zone = Some("Europe/Paris".to_owned());
    let out = ok(&env, &create("dan", "dan@example.com", &[]), "Paris\n\n").await;
    assert!(
        out.contains("Paris is not the name of a time zone."),
        "{out}"
    );
    assert!(
        out.contains("The site's time zone is Europe/Paris."),
        "{out}"
    );
    assert_eq!(chosen().await.as_deref(), Some("Europe/Paris"));

    // Not asked twice; the option changes it.
    let out = ok(&env, &create("eve", "eve@example.com", &[]), "").await;
    assert!(!out.contains("ime zone"), "{out}");
    ok(
        &env,
        &create("fay", "fay@example.com", &["--time-zone", "UTC"]),
        "",
    )
    .await;
    assert_eq!(chosen().await.as_deref(), Some("UTC"));
}

#[corlith_db::test]
async fn user_create_password_block_and_unblock(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    let out = ok(
        &env,
        &[
            "user",
            "create",
            "admin",
            "admin@example.com",
            "--role",
            "administrator",
            "--password-stdin",
        ],
        &format!("{PASSWORD}\n"),
    )
    .await;
    assert!(out.starts_with("Created user admin ("), "{out}");
    assert!(out.contains("with roles administrator"), "{out}");
    assert!(!out.contains(PASSWORD), "the password is never echoed");

    let setup = env.setup().await.expect("setup");
    let ctx = setup.context();
    let admin = ctx
        .users
        .authenticate("admin", PASSWORD, None)
        .await
        .expect("the stdin password works");
    assert_eq!(
        ctx.users.roles_of(admin.id).await.expect("roles"),
        ["administrator"]
    );

    // The password may come from the environment instead.
    env.password_env = Some(PASSWORD.to_owned());
    ok(
        &env,
        &["user", "create", "editor", "editor@example.com"],
        "",
    )
    .await;

    // Failure paths: no password, unknown role (nothing is created), duplicate, weak.
    env.password_env = None;
    let missing = fails(&env, &["user", "create", "x1", "x1@example.com"], "").await;
    assert!(
        missing.to_string().contains("CORLITH_PASSWORD"),
        "{missing}"
    );
    let empty_stdin = fails(
        &env,
        &["user", "create", "x1", "x1@example.com", "--password-stdin"],
        "\n",
    )
    .await;
    assert!(matches!(empty_stdin, Error::Validation(_)));
    let unknown_role = fails(
        &env,
        &[
            "user",
            "create",
            "x2",
            "x2@example.com",
            "--role",
            "wizard",
            "--password-stdin",
        ],
        PASSWORD,
    )
    .await;
    assert!(matches!(unknown_role, Error::NotFound(_)), "{unknown_role}");
    assert!(
        ctx.users
            .find_by_username("x2")
            .await
            .expect("query")
            .is_none()
    );
    let duplicate = fails(
        &env,
        &[
            "user",
            "create",
            "admin",
            "other@example.com",
            "--password-stdin",
        ],
        PASSWORD,
    )
    .await;
    assert!(
        matches!(duplicate, Error::Conflict(_) | Error::Validation(_)),
        "{duplicate}"
    );
    let weak = fails(
        &env,
        &["user", "create", "x3", "x3@example.com", "--password-stdin"],
        "short",
    )
    .await;
    assert!(matches!(weak, Error::Validation(_)), "{weak}");

    // Change a password.
    let new_password = "another long passphrase";
    let out = ok(
        &env,
        &["user", "password", "editor", "--password-stdin"],
        &format!("{new_password}\r\n"),
    )
    .await;
    assert_eq!(out.trim(), "Password changed for editor");
    ctx.users
        .authenticate("editor", new_password, None)
        .await
        .expect("new password works");
    assert!(matches!(
        fails(
            &env,
            &["user", "password", "nobody", "--password-stdin"],
            PASSWORD
        )
        .await,
        Error::NotFound(_)
    ));

    // Block and unblock.
    assert_eq!(
        ok(&env, &["user", "block", "editor"], "").await.trim(),
        "editor is now blocked"
    );
    let editor = ctx
        .users
        .find_by_username("editor")
        .await
        .expect("query")
        .expect("exists");
    assert_eq!(editor.status, UserStatus::Blocked);
    assert!(
        ctx.users
            .authenticate("editor", new_password, None)
            .await
            .is_err()
    );
    ok(&env, &["user", "unblock", "editor"], "").await;
    let last_admin = fails(&env, &["user", "block", "admin"], "").await;
    assert!(matches!(last_admin, Error::Conflict(_)), "{last_admin}");

    // Without administrators, the last account that can administer roles cannot be
    // blocked from the command line either.
    ok(
        &env,
        &[
            "role",
            "create",
            "governor",
            "Governor",
            "--grant",
            "role.administer",
        ],
        "",
    )
    .await;
    ok(
        &env,
        &[
            "user",
            "create",
            "gov",
            "gov@example.com",
            "--role",
            "governor",
            "--password-stdin",
        ],
        PASSWORD,
    )
    .await;
    let admin = ctx
        .users
        .find_by_username("admin")
        .await
        .expect("query")
        .expect("admin");
    ctx.users
        .delete(&corlith_auth::testing::authorized(), admin.id)
        .await
        .expect("deleted");
    let last = fails(&env, &["user", "block", "gov"], "").await;
    assert!(
        matches!(&last, Error::Conflict(message) if message == corlith_kernel::governance::LAST_ROLE_ADMINISTRATOR),
        "{last}"
    );
    assert!(matches!(
        fails(&env, &["user", "unblock", "nobody"], "").await,
        Error::NotFound(_)
    ));
}

/// The compiled `hello` component (shared guest build helper).
fn hello_wasm() -> PathBuf {
    corlith_plugin::testing::example_guests()
        .unwrap_or_else(|error| panic!("{error}"))
        .join("hello.wasm")
}

fn hello_source() -> PathBuf {
    corlith_plugin::testing::examples_dir().join("hello")
}

fn path(path: &Path) -> &str {
    path.to_str().expect("utf-8 path")
}

#[corlith_db::test]
async fn plugin_keygen_pack_verify_install_and_lifecycle(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let keys = dir.path().join("keys");
    let package = dir.path().join("out/hello.tar.gz");
    let unsigned = dir.path().join("hello-unsigned.tar.gz");
    let wasm = hello_wasm();
    let mut env = environment(&db, dir.path());

    // keygen: writes a pair once; refuses to overwrite; reuses it on request.
    let out = ok(&env, &["plugin", "keygen", "--out", path(&keys)], "").await;
    let public = std::fs::read_to_string(keys.join(plugin::PUBLIC_KEY_FILE))
        .expect("public key")
        .trim()
        .to_owned();
    assert_eq!(public.len(), 64);
    assert!(out.contains(&public));
    let secret = std::fs::read_to_string(keys.join(plugin::SECRET_KEY_FILE)).expect("secret");
    assert!(
        !out.contains(secret.trim()),
        "the secret key is never printed"
    );
    let trust = std::fs::read_to_string(keys.join(plugin::TRUST_ENV_FILE)).expect("env file");
    assert_eq!(
        trust.trim(),
        format!("CORLITH_PLUGINS__TRUSTED_KEYS=[\"{public}\"]")
    );
    assert!(matches!(
        fails(&env, &["plugin", "keygen", "--out", path(&keys)], "").await,
        Error::Conflict(_)
    ));
    let again = ok(
        &env,
        &["plugin", "keygen", "--out", path(&keys), "--keep-existing"],
        "",
    )
    .await;
    assert!(again.contains(&public), "{again}");

    // pack: signed with the key, the component taken from the build output.
    let secret_file = keys.join(plugin::SECRET_KEY_FILE);
    let out = ok(
        &env,
        &[
            "plugin",
            "pack",
            path(&hello_source()),
            "--component",
            path(&wasm),
            "--key",
            path(&secret_file),
            "--out",
            path(&package),
        ],
        "",
    )
    .await;
    assert!(out.contains("Packed hello 0.1.0 into"), "{out}");
    assert!(out.contains(&format!("signed by {public}")), "{out}");
    ok(
        &env,
        &[
            "plugin",
            "pack",
            path(&hello_source()),
            "--component",
            path(&wasm),
            "--out",
            path(&unsigned),
        ],
        "",
    )
    .await;
    // A source directory without a component cannot be packed.
    assert!(
        exec(
            &env,
            &[
                "plugin",
                "pack",
                path(&hello_source()),
                "--out",
                path(&unsigned)
            ],
            ""
        )
        .await
        .0
        .is_err()
    );
    let bad_key = dir.path().join("bad.key");
    std::fs::write(&bad_key, "not hex").expect("write");
    assert!(matches!(
        fails(
            &env,
            &[
                "plugin",
                "pack",
                path(&hello_source()),
                "--component",
                path(&wasm),
                "--key",
                path(&bad_key),
                "--out",
                path(&unsigned)
            ],
            ""
        )
        .await,
        Error::Validation(_)
    ));

    // verify: accepted only when the key is trusted; tampering is detected.
    let out = ok(
        &env,
        &["plugin", "verify", path(&package), "--trust", &public],
        "",
    )
    .await;
    assert!(out.contains("hello 0.1.0 (Hello)"), "{out}");
    assert!(
        out.contains("Requested capabilities: kv, log")
            || out.contains("Requested capabilities: log, kv"),
        "{out}"
    );
    assert!(
        out.contains("Accepted by this site's trust policy."),
        "{out}"
    );
    let from_file = format!("@{}", path(&keys.join(plugin::PUBLIC_KEY_FILE)));
    ok(
        &env,
        &["plugin", "verify", path(&package), "--trust", &from_file],
        "",
    )
    .await;
    assert!(matches!(
        fails(
            &env,
            &[
                "plugin",
                "verify",
                path(&package),
                "--trust",
                "@missing.pub"
            ],
            ""
        )
        .await,
        Error::Storage(_)
    ));
    assert!(matches!(
        fails(&env, &["plugin", "verify", path(&package)], "").await,
        Error::AccessDenied(_)
    ));
    assert!(matches!(
        fails(
            &env,
            &["plugin", "verify", path(&unsigned), "--trust", &public],
            ""
        )
        .await,
        Error::AccessDenied(_)
    ));
    // Change the manifest but keep the signature: a valid archive, an invalid signature.
    let unpacked = dir.path().join("unpacked");
    std::fs::create_dir(&unpacked).expect("dir");
    corlith_plugin::unpack_to(&std::fs::read(&package).expect("read"), &unpacked).expect("unpack");
    let manifest = std::fs::read_to_string(unpacked.join("plugin.toml")).expect("manifest");
    std::fs::write(
        unpacked.join("plugin.toml"),
        manifest.replace("Greets visitors", "Steals visitors"),
    )
    .expect("tamper");
    let tampered = corlith_plugin::Package::from_dir(&unpacked)
        .and_then(|package| package.to_archive())
        .expect("repack with the old signature");
    let tampered_file = dir.path().join("tampered.tar.gz");
    std::fs::write(&tampered_file, tampered).expect("write");
    let out_of_trust = fails(
        &env,
        &["plugin", "verify", path(&tampered_file), "--trust", &public],
        "",
    )
    .await;
    assert!(
        out_of_trust.to_string().contains("invalid signature"),
        "{out_of_trust}"
    );

    // install: refused unless trusted.
    assert!(matches!(
        fails(&env, &["plugin", "install", path(&package)], "").await,
        Error::AccessDenied(_)
    ));
    env.settings.plugins.trusted_keys = vec![public.clone()];
    assert!(matches!(
        fails(&env, &["plugin", "install", path(&unsigned)], "").await,
        Error::AccessDenied(_)
    ));
    let out = ok(&env, &["plugin", "install", path(&package)], "").await;
    assert!(out.contains("Installed hello 0.1.0 (disabled)"), "{out}");
    // Install shows the review: hooks with what they reveal, routes, permissions, the
    // settings, the SBOM and the digest consent binds to.
    let reviewed = digest(&env, "hello").await;
    assert_eq!(reviewed.len(), 64, "{out}");
    for needle in [
        "Review of hello 0.1.0 (Hello)",
        "  capability log",
        "  hook page.props: ",
        "  route GET /plugins/hello/ (permission plugin.hello.view)",
        "  permission plugin.hello.greet: Change the greeting",
        "  SBOM: none",
        &format!("plugin enable hello --grant-all-requested --reviewed {reviewed}"),
    ] {
        assert!(out.contains(needle), "{needle:?} in {out}");
    }
    // Consent is bound to the reviewed manifest: another digest is refused.
    assert!(matches!(
        fails(
            &env,
            &[
                "plugin",
                "enable",
                "hello",
                "--grant-all-requested",
                "--reviewed",
                &"0".repeat(64)
            ],
            ""
        )
        .await,
        Error::Conflict(_)
    ));

    // enable: every requested capability must be granted.
    let partial = fails(
        &env,
        &[
            "plugin",
            "enable",
            "hello",
            "--grant",
            "log",
            "--reviewed",
            &digest(&env, "hello").await,
        ],
        "",
    )
    .await;
    assert!(matches!(partial, Error::Validation(_)), "{partial}");
    assert!(matches!(
        fails(
            &env,
            &[
                "plugin",
                "enable",
                "hello",
                "--grant",
                "teleport",
                "--reviewed",
                &digest(&env, "hello").await
            ],
            ""
        )
        .await,
        Error::Validation(_)
    ));
    assert!(matches!(
        fails(
            &env,
            &[
                "plugin",
                "enable",
                "nope",
                "--grant-all-requested",
                "--reviewed",
                &digest(&env, "nope").await
            ],
            ""
        )
        .await,
        Error::NotFound(_)
    ));
    ok(
        &env,
        &[
            "plugin",
            "enable",
            "hello",
            "--grant",
            "log",
            "--grant",
            "kv",
            "--reviewed",
            &digest(&env, "hello").await,
        ],
        "",
    )
    .await;
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(
        listed.contains("hello 0.1.0 enabled [granted: kv, log]")
            || listed.contains("hello 0.1.0 enabled [granted: log, kv]"),
        "{listed}"
    );
    assert!(listed.contains("trusted key"), "{listed}");

    ok(&env, &["plugin", "disable", "hello"], "").await;
    assert!(
        ok(&env, &["plugin", "list"], "")
            .await
            .contains("hello 0.1.0 disabled")
    );
    let out = ok(
        &env,
        &[
            "plugin",
            "enable",
            "hello",
            "--grant-all-requested",
            "--reviewed",
            &digest(&env, "hello").await,
        ],
        "",
    )
    .await;
    assert!(out.starts_with("Enabled hello with"), "{out}");

    // Without a ledger key the list warns that the publisher ledger is not authenticated; a key
    // (made by `ledger-key generate`) adopts the ledger at the next start and the warning goes.
    let warned = ok(&env, &["plugin", "list"], "").await;
    assert!(
        warned.contains("the publisher ledger is not authenticated"),
        "{warned}"
    );
    let first = ok(&env, &["plugin", "ledger-key", "generate"], "").await;
    let second = ok(&env, &["plugin", "ledger-key", "generate"], "").await;
    let (first, second) = (
        first.lines().next().unwrap_or_default(),
        second.lines().next().unwrap_or_default(),
    );
    assert!(
        first.len() == 64 && first.bytes().all(|b| b.is_ascii_hexdigit()),
        "{first}"
    );
    assert_ne!(first, second, "a new key every time");
    env.settings.plugins.ledger_key = Some(corlith_core::settings::SecretText::new(first));
    let keyed = ok(&env, &["plugin", "list"], "").await;
    assert!(!keyed.contains("not authenticated"), "{keyed}");
    assert!(keyed.contains("hello"), "{keyed}");
    ok(&env, &["plugin", "uninstall", "hello"], "").await;
    assert_eq!(
        ok(&env, &["plugin", "list"], "").await.trim(),
        "No plugins installed."
    );
    assert!(matches!(
        fails(&env, &["plugin", "disable", "hello"], "").await,
        Error::NotFound(_)
    ));
    assert!(matches!(
        fails(&env, &["plugin", "disable", "Not An Id"], "").await,
        Error::Validation(_)
    ));
}

/// A signed package of the `hello` component under `manifest`, written into `dir`.
/// `plugin pack --sbom` packs a validated SBOM; `--rotation` packs a statement, signed by
/// the previous key, handing the plugin over to the signing key.
#[test]
fn plugin_pack_includes_an_sbom_and_a_key_rotation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let wasm = hello_wasm();
    let key = |name: &str| {
        let (secret, public) = corlith_plugin::generate_keypair();
        let file = dir.path().join(name);
        std::fs::write(&file, hex::encode(secret.to_bytes())).expect("key file");
        (file, public)
    };
    let (old_key, old_public) = key("old.key");
    let (new_key, new_public) = key("new.key");
    let sbom = dir.path().join("sbom.json");
    std::fs::write(
        &sbom,
        serde_json::json!({
            "bomFormat": "CycloneDX",
            "specVersion": "1.5",
            "metadata": {"component": {"name": "hello", "version": "0.1.0"}},
            "components": [{"name": "serde", "version": "1.0.0", "purl": "pkg:cargo/serde@1.0.0"}],
        })
        .to_string(),
    )
    .expect("sbom");
    let out = dir.path().join("hello.tar.gz");
    let mut io_out = Vec::new();
    let mut input = std::io::empty();
    let mut io = corlith_cli::Io {
        out: &mut io_out,
        input: &mut input,
    };
    plugin::pack(
        &hello_source(),
        &out,
        &plugin::PackOptions {
            key: Some(&new_key),
            component: Some(&wasm),
            sbom: Some(&sbom),
            rotation: Some(&old_key),
            ..plugin::PackOptions::default()
        },
        &mut io,
    )
    .expect("packed");
    let package =
        corlith_plugin::Package::from_archive(&std::fs::read(&out).expect("read")).expect("parse");
    let listed = package.sbom().expect("an SBOM");
    assert_eq!(listed.components[0].name, "serde");
    let rotation = package.rotation().expect("a rotation statement");
    assert!(rotation.hands_over(&package.manifest.id, &old_public, &new_public));
    assert!(!rotation.hands_over(&package.manifest.id, &new_public, &old_public));

    // An SBOM for another package is refused before anything is written.
    let wrong = dir.path().join("wrong.json");
    std::fs::write(
        &wrong,
        r#"{"bomFormat":"CycloneDX","specVersion":"1.5","metadata":{"component":{"name":"other","version":"9.9.9"}}}"#,
    )
    .expect("sbom");
    let refused = dir.path().join("refused.tar.gz");
    let mut io = corlith_cli::Io {
        out: &mut io_out,
        input: &mut input,
    };
    let options = plugin::PackOptions {
        component: Some(&wasm),
        sbom: Some(&wrong),
        ..plugin::PackOptions::default()
    };
    assert!(plugin::pack(&hello_source(), &refused, &options, &mut io).is_err());
    assert!(!refused.exists());
    // Rotating to the same key is refused; `--rotation` needs `--key` (clap enforces it).
    let options = plugin::PackOptions {
        key: Some(&new_key),
        component: Some(&wasm),
        rotation: Some(&new_key),
        ..plugin::PackOptions::default()
    };
    assert!(plugin::pack(&hello_source(), &refused, &options, &mut io).is_err());
}

fn signed_package(
    dir: &Path,
    name: &str,
    manifest: &str,
    sign: &dyn Fn(&mut corlith_plugin::Package),
) -> PathBuf {
    let wasm = std::fs::read(hello_wasm()).expect("component");
    let mut package =
        corlith_plugin::Package::new(manifest.as_bytes().to_vec(), wasm).expect("package");
    sign(&mut package);
    let file = dir.join(format!("{name}.tar.gz"));
    std::fs::write(&file, package.to_archive().expect("archive")).expect("write");
    file
}

fn hello_manifest(version: &str, capabilities: &str) -> String {
    std::fs::read_to_string(hello_source().join("plugin.toml"))
        .expect("manifest")
        .replace("version = \"0.1.0\"", &format!("version = \"{version}\""))
        .replace(
            "capabilities = [\"log\", \"kv\"]",
            &format!("capabilities = [{capabilities}]"),
        )
}

#[corlith_db::test]
async fn plugin_versions_rollback_activate_and_dependencies(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key, public) = corlith_plugin::generate_keypair();
    let mut env = environment(&db, dir.path());
    env.settings.plugins.trusted_keys = vec![public];
    let narrow = "\"log\", \"kv\"";
    let wide = "\"log\", \"kv\", \"config:read\"";
    let sign = |package: &mut corlith_plugin::Package| package.sign(&key);
    let v1 = signed_package(dir.path(), "v1", &hello_manifest("0.1.0", narrow), &sign);
    let v2 = signed_package(dir.path(), "v2", &hello_manifest("0.2.0", wide), &sign);
    let v3 = signed_package(dir.path(), "v3", &hello_manifest("0.3.0", narrow), &sign);
    let v4 = signed_package(dir.path(), "v4", &hello_manifest("0.4.0", wide), &sign);

    ok(&env, &["plugin", "install", path(&v1)], "").await;
    ok(
        &env,
        &[
            "plugin",
            "enable",
            "hello",
            "--grant-all-requested",
            "--reviewed",
            &digest(&env, "hello").await,
        ],
        "",
    )
    .await;
    assert!(matches!(
        fails(&env, &["plugin", "rollback", "hello"], "").await,
        Error::Conflict(message) if message.contains("no previous version")
    ));
    // 0.2.0 asks for more: staged for review beside 0.1.0, which keeps running.
    let out = ok(&env, &["plugin", "install", path(&v2)], "").await;
    assert!(
        out.starts_with("Staged hello 0.2.0 for review beside the running version"),
        "{out}"
    );
    assert!(out.contains("needs review: "), "{out}");
    assert!(
        out.contains("plugin approve hello 0.2.0 --grant-all-requested --reviewed"),
        "{out}"
    );
    let out = ok(&env, &["plugin", "list"], "").await;
    assert!(out.contains("hello 0.1.0 enabled"), "{out}");
    assert!(out.contains("update staged for review: 0.2.0"), "{out}");
    let out = ok(&env, &["plugin", "versions", "hello"], "").await;
    assert!(out.contains("0.2.0 (staged for review: "), "{out}");
    // Approval is bound to the candidate's consent digest.
    assert!(
        exec(
            &env,
            &[
                "plugin",
                "approve",
                "hello",
                "0.2.0",
                "--grant-all-requested",
                "--reviewed",
                &digest(&env, "hello").await,
            ],
            "",
        )
        .await
        .0
        .is_err()
    );
    let out = ok(
        &env,
        &[
            "plugin",
            "approve",
            "hello",
            "0.2.0",
            "--grant-all-requested",
            "--reviewed",
            &candidate_digest(&env, "hello").await,
        ],
        "",
    )
    .await;
    assert!(
        out.starts_with("Approved hello 0.2.0: it is now active with log, kv, config:read"),
        "{out}"
    );
    ok(&env, &["plugin", "install", path(&v3)], "").await;
    let out = ok(&env, &["plugin", "versions", "hello"], "").await;
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(lines[0].starts_with("0.1.0 [granted: log, kv]"), "{out}");
    assert!(
        lines[1].starts_with("0.2.0 (previous: `rollback` target)"),
        "{out}"
    );
    assert!(lines[2].starts_with("0.3.0 (active)"), "{out}");
    assert!(lines[2].ends_with("signed by a trusted key"), "{out}");

    // 0.2.0 had a grant the site no longer gives: staged for review again, beside 0.3.0.
    let out = ok(&env, &["plugin", "activate", "hello", "0.2.0"], "").await;
    assert!(
        out.starts_with("Staged hello 0.2.0 for review beside the running version"),
        "{out}"
    );
    assert!(
        out.contains("Requested capabilities: log, kv, config:read"),
        "{out}"
    );
    assert!(
        out.contains("plugin approve hello 0.2.0 --grant-all-requested"),
        "{out}"
    );
    ok(
        &env,
        &[
            "plugin",
            "approve",
            "hello",
            "0.2.0",
            "--grant-all-requested",
            "--reviewed",
            &candidate_digest(&env, "hello").await,
        ],
        "",
    )
    .await;
    let out = ok(&env, &["plugin", "rollback", "hello"], "").await;
    assert!(out.starts_with("Activated hello 0.3.0 (enabled)"), "{out}");
    assert!(!out.contains("Review them"), "{out}");
    assert!(matches!(
        fails(&env, &["plugin", "activate", "hello", "9.9.9"], "").await,
        Error::NotFound(_)
    ));
    assert!(matches!(
        fails(&env, &["plugin", "activate", "hello", "nine"], "").await,
        Error::Validation(_)
    ));
    assert!(matches!(
        fails(&env, &["plugin", "versions", "nobody"], "").await,
        Error::NotFound(_)
    ));

    // Dependencies: shown in the list; stopping a dependency names its dependents.
    let needy = signed_package(
        dir.path(),
        "needy",
        "id = \"needy\"\nname = \"Needy\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
         capabilities = [\"log\"]\ndependencies = { hello = \"^0.3\" }\n\n[[hooks]]\nname = \"page.props\"\n",
        &sign,
    );
    ok(&env, &["plugin", "install", path(&needy)], "").await;
    ok(
        &env,
        &[
            "plugin",
            "enable",
            "needy",
            "--grant-all-requested",
            "--reviewed",
            &digest(&env, "needy").await,
        ],
        "",
    )
    .await;
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(listed.contains("  interface: 0.3"), "{listed}");
    assert!(
        listed.contains("  installed versions: 0.1.0, 0.2.0, 0.3.0"),
        "{listed}"
    );
    assert!(listed.contains("  requires: hello ^0.3 (met)"), "{listed}");
    assert!(
        listed.contains("  required by (enabled): needy"),
        "{listed}"
    );
    for command in ["disable", "uninstall"] {
        assert!(matches!(
            fails(&env, &["plugin", command, "hello"], "").await,
            Error::Conflict(message) if message.contains("`needy`")
        ));
    }
    // Back to 0.1.0 breaks needy's requirement: hello switches, and needy is stopped
    // into review (it never runs against a version outside its range).
    ok(&env, &["plugin", "activate", "hello", "0.1.0"], "").await;
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(listed.contains("needy 1.0.0 needs review"), "{listed}");
    assert!(
        listed.contains("  requires: hello ^0.3 (0.1.0 installed, out of range)"),
        "{listed}"
    );
    ok(&env, &["plugin", "disable", "needy"], "").await;
    // A staged update can be discarded; the running version is unchanged.
    ok(&env, &["plugin", "install", path(&v4)], "").await;
    let out = ok(&env, &["plugin", "reject", "hello"], "").await;
    assert!(
        out.starts_with("Discarded the update staged for hello"),
        "{out}"
    );
    let out = ok(&env, &["plugin", "list"], "").await;
    assert!(out.contains("hello 0.1.0 enabled"), "{out}");
    assert!(!out.contains("update staged"), "{out}");
    assert!(
        fails(&env, &["plugin", "reject", "hello"], "")
            .await
            .is_public()
    );

    ok(&env, &["plugin", "disable", "hello"], "").await;
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(
        listed.contains("  requires: hello ^0.3 (0.1.0 installed, not enabled)"),
        "{listed}"
    );
    ok(&env, &["plugin", "uninstall", "hello"], "").await;
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(
        listed.contains("  requires: hello ^0.3 (not installed)"),
        "{listed}"
    );

    // A deprecated interface and locally modified files are reported.
    let legacy_wasm = corlith_plugin::testing::example_guest("legacy").expect("legacy guest");
    let legacy_manifest =
        std::fs::read(corlith_plugin::testing::examples_dir().join("legacy/plugin.toml"))
            .expect("manifest");
    let mut legacy = corlith_plugin::Package::new(legacy_manifest, legacy_wasm).expect("package");
    legacy.sign(&key);
    let legacy_file = dir.path().join("legacy.tar.gz");
    std::fs::write(&legacy_file, legacy.to_archive().expect("archive")).expect("write");
    ok(&env, &["plugin", "install", path(&legacy_file)], "").await;
    let component = dir.path().join("plugins/needy/1.0.0/plugin.wasm");
    let mut bytes = std::fs::read(&component).expect("read");
    bytes.push(0);
    std::fs::write(&component, bytes).expect("tamper");
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(listed.contains("  interface: 0.1"), "{listed}");
    assert!(listed.contains("  deprecated: "), "{listed}");
    assert!(listed.contains("  trust: LOCALLY MODIFIED"), "{listed}");
}

#[corlith_db::test]
async fn config_export_dry_run_and_import(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let exported = dir.path().join("config");
    let env = environment(&db, dir.path());
    let out = ok(&env, &["config", "export", path(&exported)], "").await;
    assert!(out.starts_with("Exported "), "{out}");
    let subtype = exported.join("subtype.content.page.yml");
    assert!(
        subtype.exists(),
        "{:?}",
        std::fs::read_dir(&exported).map(|d| d.count())
    );

    assert_eq!(
        ok(&env, &["config", "import", path(&exported), "--yes"], "")
            .await
            .trim(),
        "No changes: the configuration already matches."
    );

    std::fs::write(
        exported.join("system.site.yml"),
        "name: Imported\nfront_page_subtype: ''\n",
    )
    .expect("write");
    let dry = ok(
        &env,
        &["config", "import", path(&exported), "--dry-run"],
        "",
    )
    .await;
    assert!(dry.contains("system.site: would be created"), "{dry}");
    assert!(dry.contains("Dry run: nothing was changed."), "{dry}");
    let setup = env.setup().await.expect("setup");
    assert_ne!(setup.context().site().await.expect("site").name, "Imported");

    let applied = ok(&env, &["config", "import", path(&exported), "--yes"], "").await;
    assert_eq!(applied.trim(), "system.site: created");
    assert_eq!(setup.context().site().await.expect("site").name, "Imported");

    std::fs::write(exported.join("broken.yml"), "{ not: [yaml").expect("write");
    assert!(
        exec(&env, &["config", "import", path(&exported), "--yes"], "")
            .await
            .0
            .is_err()
    );
    assert!(
        exec(
            &env,
            &[
                "config",
                "import",
                path(&dir.path().join("missing")),
                "--yes"
            ],
            ""
        )
        .await
        .0
        .is_err()
    );
}

#[tokio::test]
async fn ai_draft_writes_the_draft_or_explains_what_is_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out_dir = dir.path().join("draft");
    let args = [
        "ai",
        "draft",
        "--instructions",
        "Log every save.",
        "--out",
        path(&out_dir),
        "--plugin-id",
        "saver",
    ];

    // Not configured: a clear message, nothing written.
    let unconfigured = Environment::default();
    let error = fails(&unconfigured, &args, "").await;
    assert!(error.to_string().contains("ai.api_key"), "{error}");
    assert!(!out_dir.exists());

    // The draft's manifest must pass the plugin host's validation.
    let mut files = minimal_plugin_files("saver");
    files[0].1 = files[0]
        .1
        .replacen('\n', "\nname = \"Saver\"\napi_version = \"0.3\"\n", 1);
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let provider = Arc::new(MockProvider::new().then(Ok(submission(
        &refs,
        &[],
        &[("log", "Writes a line per save.")],
        "Logs saves.",
    ))));
    let configured = Environment {
        provider: Some(provider),
        ..Environment::default()
    };
    let out = ok(&configured, &args, "").await;
    assert!(out.contains("Summary: Logs saves."), "{out}");
    assert!(out.contains("Requests capability log"), "{out}");
    assert!(out_dir.join("plugin.toml").exists());
    assert!(out_dir.join("src/lib.rs").exists());
    // The build files are generated, and the documented next step builds in the sandbox.
    assert!(out_dir.join("Cargo.toml").exists() && out_dir.join("Cargo.lock").exists());
    assert!(
        out.contains(&format!("`corlith ai build {}`", out_dir.display())),
        "{out}"
    );
    assert!(out.contains("never with cargo on this machine"), "{out}");

    // The build engine refuses an edited draft before any container runs (no Docker
    // is needed to find out), and needs Docker for a clean one.
    let no_docker = corlith_kernel::assistant::Sandbox {
        docker: PathBuf::from("definitely-not-docker-anywhere"),
        ..corlith_kernel::assistant::Sandbox::default()
    };
    let build = |dir: PathBuf, sandbox: corlith_kernel::assistant::Sandbox| async move {
        let mut out = Vec::new();
        let mut input: &[u8] = b"";
        let result = corlith_cli::ai::build(
            &dir,
            None,
            sandbox,
            &mut Io {
                out: &mut out,
                input: &mut input,
            },
        )
        .await;
        (result, String::from_utf8(out).expect("utf-8"))
    };
    let (result, _) = build(out_dir.clone(), no_docker.clone()).await;
    assert!(
        result
            .expect_err("no docker")
            .to_string()
            .contains("definitely-not-docker-anywhere")
    );
    std::fs::write(out_dir.join("build.rs"), "fn main() {}").expect("write");
    let (result, _) = build(out_dir.clone(), no_docker).await;
    assert!(matches!(result, Err(Error::Validation(_))), "{result:?}");
    std::fs::remove_file(out_dir.join("build.rs")).expect("rm");
    assert!(
        !dir.path().join("draft.wasm").exists(),
        "nothing was written"
    );

    // Instructions from a file; an existing draft directory is not overwritten.
    let brief = dir.path().join("brief.txt");
    std::fs::write(&brief, "   ").expect("write");
    let at = format!("@{}", path(&brief));
    let blank = fails(
        &configured,
        &[
            "ai",
            "draft",
            "--instructions",
            &at,
            "--out",
            path(&out_dir),
        ],
        "",
    )
    .await;
    assert!(matches!(blank, Error::Validation(_)));
    assert_eq!(
        corlith_cli::ai::read_instructions("@/definitely/missing").map_err(|e| e.code()),
        Err("validation")
    );
    std::fs::write(&brief, "Count visits.").expect("write");
    assert_eq!(
        corlith_cli::ai::read_instructions(&at).expect("file"),
        "Count visits."
    );
}

/// A minimal Vite build so the server can start.
fn fake_frontend(dir: &Path) {
    let vite = dir.join("build/.vite");
    std::fs::create_dir_all(&vite).expect("dir");
    std::fs::write(
        vite.join("manifest.json"),
        r#"{"src/main.tsx":{"file":"assets/main.js","src":"src/main.tsx","isEntry":true}}"#,
    )
    .expect("manifest");
}

async fn http_get(address: std::net::SocketAddr, target: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(address)
        .await
        .expect("connect");
    stream
        .write_all(
            format!("GET {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).await.expect("read");
    response
}

#[corlith_db::test]
async fn serve_answers_until_shutdown(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    fake_frontend(dir.path());
    let env = Arc::new(environment(&db, dir.path()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn({
        let env = Arc::clone(&env);
        async move {
            corlith_cli::serve::serve(&env, listener, async move {
                let _ = stopped.await;
            })
            .await
        }
    });

    let health = http_get(address, "/healthz").await;
    assert!(health.starts_with("HTTP/1.1 200"), "{health}");
    let login = http_get(address, "/login").await;
    assert!(login.starts_with("HTTP/1.1 200"), "{login}");
    assert!(login.contains("data-page=\"app\""), "{login}");
    assert!(login.contains("/build/assets/main.js"), "{login}");

    // The container health check: a wildcard bind address probes this machine.
    let mut probe = Environment::default();
    probe.settings.http.bind = format!("0.0.0.0:{}", address.port());
    assert_eq!(ok(&probe, &["healthcheck"], "").await.trim(), "healthy");

    stop.send(()).expect("server waits");
    let result = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("stops")
        .expect("task");
    assert!(result.is_ok(), "{result:?}");
    assert!(
        fails(&probe, &["healthcheck"], "")
            .await
            .to_string()
            .contains("127.0.0.1")
    );
    probe.settings.http.bind = "nonsense".into();
    assert!(matches!(
        fails(&probe, &["healthcheck"], "").await,
        Error::Config(_)
    ));
}

/// A server that answers something other than 200 is unhealthy.
#[tokio::test]
async fn healthcheck_rejects_non_200_answers() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buffer = [0u8; 1024];
            let _ = socket.read(&mut buffer).await;
            let _ = socket
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    });
    let mut probe = Environment::default();
    probe.settings.http.bind = address.to_string();
    let error = fails(&probe, &["healthcheck"], "").await;
    assert!(
        error.to_string().contains("unhealthy: HTTP/1.1 503"),
        "{error}"
    );
}

#[corlith_db::test]
async fn serve_reports_startup_failures(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    // No frontend build.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let error = corlith_cli::serve::serve(&env, listener, async {})
        .await
        .expect_err("no manifest");
    assert!(matches!(error, Error::Config(_)), "{error}");
    // An address that cannot be bound.
    fake_frontend(dir.path());
    env.settings.http.bind = "not-an-address".into();
    let error = corlith_cli::serve::run(&env, async {})
        .await
        .expect_err("bad bind");
    assert!(
        error
            .to_string()
            .contains("cannot listen on not-an-address"),
        "{error}"
    );
}

/// The binary itself: help for every command, errors on standard error with a failing exit
/// status and no panic.
#[test]
fn binary_help_and_error_reporting() {
    let binary = env!("CARGO_BIN_EXE_corlith");
    let commands: &[&[&str]] = &[
        &[],
        &["serve"],
        &["healthcheck"],
        &["migrate"],
        &["user"],
        &["user", "create"],
        &["user", "password"],
        &["user", "block"],
        &["user", "unblock"],
        &["user", "two-step-reset"],
        &["role"],
        &["role", "create"],
        &["role", "list"],
        &["plugin"],
        &["plugin", "keygen"],
        &["plugin", "pack"],
        &["plugin", "verify"],
        &["plugin", "install"],
        &["plugin", "enable"],
        &["plugin", "disable"],
        &["plugin", "uninstall"],
        &["plugin", "list"],
        &["plugin", "versions"],
        &["plugin", "review"],
        &["plugin", "activate"],
        &["plugin", "rollback"],
        &["config"],
        &["config", "export"],
        &["config", "import"],
        &["ai"],
        &["ai", "draft"],
        &["ai", "qualify"],
        &["ai", "build"],
    ];
    for command in commands {
        let output = Process::new(binary)
            .args(*command)
            .arg("--help")
            .output()
            .expect("runs");
        assert!(output.status.success(), "{command:?} --help");
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("Usage: corlith"),
            "{command:?}"
        );
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let output = Process::new(binary)
        .current_dir(dir.path())
        .args(["plugin", "verify", "missing.tar.gz"])
        .output()
        .expect("runs");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.starts_with("Error: "), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");

    let usage = Process::new(binary)
        .arg("frobnicate")
        .output()
        .expect("runs");
    assert_eq!(usage.status.code(), Some(2), "usage errors exit 2");
}

#[corlith_db::test]
async fn role_create_and_list(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    let out = ok(
        &env,
        &[
            "role",
            "create",
            "editor",
            "Editor",
            "--grant",
            "admin.access",
        ],
        "",
    )
    .await;
    assert_eq!(out.trim(), "Created role editor (Editor) with admin.access");
    let listed = ok(&env, &["role", "list"], "").await;
    assert!(listed.contains("editor (Editor): admin.access"), "{listed}");
    assert!(
        listed.contains("administrator (Administrator): every permission")
            || listed.contains(": every permission"),
        "{listed}"
    );

    // The new role is assignable.
    env.password_env = Some(PASSWORD.to_owned());
    ok(
        &env,
        &[
            "user",
            "create",
            "eddie",
            "eddie@example.com",
            "--role",
            "editor",
        ],
        "",
    )
    .await;

    // Failure paths: unknown permission (nothing created), duplicate, invalid name.
    let unknown = fails(
        &env,
        &[
            "role",
            "create",
            "writer",
            "Writer",
            "--grant",
            "no.such.permission",
        ],
        "",
    )
    .await;
    assert!(matches!(unknown, Error::Validation(_)), "{unknown}");
    assert!(!ok(&env, &["role", "list"], "").await.contains("writer"));
    assert!(matches!(
        fails(&env, &["role", "create", "editor", "Again"], "").await,
        Error::Validation(_) | Error::Conflict(_)
    ));
    assert!(matches!(
        fails(&env, &["role", "create", "Not Valid", "X"], "").await,
        Error::Validation(_)
    ));
}

/// `task`'s passing answer with a manifest the plugin host accepts (the qualification
/// fixtures only carry what the suite's own judge reads).
fn host_valid_answer(
    task: &corlith_ai::qualification::QualificationTask,
) -> corlith_ai::Completion {
    let mut answer = corlith_ai::testing::passing_submission(task);
    for block in &mut answer.content {
        if let corlith_ai::ContentBlock::ToolUse { input, .. } = block {
            for file in input["files"].as_array_mut().expect("files") {
                if file["path"] == "plugin.toml" {
                    let manifest = file["contents"].as_str().expect("manifest");
                    let (first, rest) = manifest.split_once('\n').expect("lines");
                    let id = &task.plugin_id;
                    let rest = rest.replace(
                        "\n[[routes]]\n",
                        &format!(
                            "\n[[routes]]\nmethod = \"GET\"\npath = \"\"\n\
                             permission = \"plugin.{id}.view\"\n\n[[permissions]]\n\
                             id = \"plugin.{id}.view\"\ntitle = \"View\"\n"
                        ),
                    );
                    file["contents"] =
                        format!("{first}\nname = \"Q\"\napi_version = \"0.3\"\n{rest}").into();
                }
            }
        }
    }
    answer
}

#[tokio::test]
async fn ai_qualify_reports_each_task_and_passes_a_capable_model() {
    let unconfigured = Environment::default();
    let error = fails(&unconfigured, &["ai", "qualify", "--no-compile"], "").await;
    assert!(error.to_string().contains("ai.api_key"), "{error}");

    let mock = MockProvider::new();
    for task in corlith_ai::qualification::builtin_tasks() {
        mock.push(Ok(host_valid_answer(&task)));
    }
    let env = Environment {
        provider: Some(Arc::new(mock)),
        ..Environment::default()
    };
    let out = ok(&env, &["ai", "qualify", "--no-compile"], "").await;
    assert!(
        out.contains("Compile check skipped (--no-compile)."),
        "{out}"
    );
    assert!(out.contains("Running 5 qualification tasks"), "{out}");
    assert_eq!(out.matches("\nPASS ").count(), 5, "{out}");
    assert!(out.contains("Model: mock"), "{out}");
    assert!(
        out.contains("(basic): 1 round(s), 10 input / 5 output tokens"),
        "{out}"
    );
    assert!(
        out.contains("Score: 5/5 (100%), required 75% and every basic task"),
        "{out}"
    );
    assert!(out.ends_with("Qualified: yes\n"), "{out}");
}

#[tokio::test]
async fn ai_qualify_fails_a_model_whose_manifests_the_host_rejects() {
    // The suite's own fixtures lack `name` and `api_version`: only the host's manifest
    // validation (plugged in by the command) notices, and every repair round fails too.
    let mock = MockProvider::new();
    for task in corlith_ai::qualification::builtin_tasks() {
        for _ in 0..4 {
            mock.push(Ok(corlith_ai::testing::passing_submission(&task)));
        }
    }
    let env = Environment {
        provider: Some(Arc::new(mock)),
        ..Environment::default()
    };
    let (result, out) = exec(&env, &["ai", "qualify", "--no-compile"], "").await;
    let error = result.expect_err("not qualified");
    assert!(error.to_string().contains("did not qualify"), "{error}");
    assert_eq!(out.matches("\nFAIL ").count(), 5, "{out}");
    assert!(out.contains("    - no accepted draft"), "{out}");
    assert!(out.contains("Score: 0/5 (0%)"), "{out}");
    assert!(out.ends_with("Qualified: no\n"), "{out}");

    let silent = Environment {
        provider: Some(Arc::new(MockProvider::new())),
        ..Environment::default()
    };
    let (result, out) = exec(&silent, &["ai", "qualify", "--no-compile"], "").await;
    assert!(result.is_err());
    assert!(out.contains("Model: (no answer)"), "{out}");
}

/// The repository's plugin SDK (the sandbox image must carry the same one).
fn sdk_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk/corlith-plugin-sdk")
}

#[tokio::test]
async fn ai_qualify_verifies_the_compile_sandbox_first() {
    let env = Environment {
        provider: Some(Arc::new(MockProvider::new())),
        ..Environment::default()
    };
    let error = fails(&env, &["ai", "qualify", "--sdk", "/definitely/missing"], "").await;
    assert!(
        error.to_string().contains("is not the plugin SDK"),
        "{error}"
    );

    // Without the sandbox image nothing is compiled anywhere: the run stops.
    let sdk = sdk_dir();
    let error = fails(
        &env,
        &[
            "ai",
            "qualify",
            "--sdk",
            sdk.to_str().expect("utf-8"),
            "--image",
            "corlith-no-such-image:never",
        ],
        "",
    )
    .await;
    assert!(error.to_string().contains("could not start"), "{error}");
    // The old host build directory option is gone: drafts never compile on the host.
    assert!(Cli::try_parse_from(["corlith", "ai", "qualify", "--build-dir", "x"]).is_err());

    let (result, out) = exec(
        &env,
        &["ai", "qualify", "--sdk", sdk.to_str().expect("utf-8")],
        "",
    )
    .await;
    assert!(
        out.starts_with("Checking that drafts can be built in the sandbox container"),
        "{out}"
    );
    // The self-test built; the (silent) model then fails every task.
    assert!(out.contains("Running 5 qualification tasks"), "{out}");
    assert!(result.is_err());
}

/// Second review N7: importing a web export from the command line keeps the site-local
/// module markers, so the next start does not reinstall the system module and re-grant
/// anonymous viewing; a directory holding a marker is refused. The import goes through
/// the authority gate and is audited as the operator's.
#[corlith_db::test]
async fn n7_a_cli_import_never_reinstalls_modules(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path());
    let view = "content.view_published";
    {
        let setup = env.setup().await.expect("setup");
        let ctx = setup.context();
        // The site was made private (a fixture write: what an administrator would do).
        ctx.roles
            .revoke(&corlith_auth::testing::authorized(), "anonymous", view)
            .await
            .expect("revoked");
    }
    // A web export carries no markers.
    let web = dir.path().join("web-export");
    std::fs::create_dir_all(&web).expect("dir");
    std::fs::write(web.join("system.site.yml"), "name: Private\n").expect("write");
    ok(&env, &["config", "import", path(&web), "--yes"], "").await;
    let setup = env.setup().await.expect("restart");
    let ctx = setup.context();
    assert!(
        ctx.config
            .get("system.module.system")
            .await
            .expect("get")
            .is_some(),
        "the install marker is kept"
    );
    assert!(
        !ctx.roles
            .permissions_of("anonymous")
            .await
            .expect("grants")
            .contains(&view.to_owned()),
        "anonymous viewing was not re-granted"
    );
    let log = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some("config.import".into()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(log.entries[0].actor_name, "operator");
    assert_eq!(log.entries[0].source, "import");

    std::fs::write(web.join("system.module.system.yml"), "version: '0'\n").expect("write");
    let error = fails(&env, &["config", "import", path(&web), "--yes"], "").await;
    assert!(error.to_string().contains("cannot be imported"), "{error}");
}

/// Security-critical plugins and publisher keys on the command line: `plugin list` names
/// what removing one takes away and whether it is held; `disable`/`uninstall` need each
/// restriction confirmed; `plugin keys` and `plugin revoke-key` go through the authority
/// gate (audited), and the revoked key's plugins are held, still denying.
#[corlith_db::test]
async fn security_critical_plugins_and_key_revocation(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    let (key, public) = corlith_plugin::generate_keypair();
    env.settings.plugins.trusted_keys = vec![public.clone()];
    let manifest = "id = \"guard\"\nname = \"Guard\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
         capabilities = [\"kv\", \"entity:read:content\", \"entity:write:content\"]\n\n\
         [[hooks]]\nname = \"entity.content.access\"\n";
    let component = corlith_plugin::testing::example_guest("hostile").expect("guest");
    let mut package =
        corlith_plugin::Package::new(manifest.as_bytes().to_vec(), component).expect("package");
    package.sign(&key);
    let file = dir.path().join("guard.tar.gz");
    std::fs::write(&file, package.to_archive().expect("archive")).expect("written");
    ok(&env, &["plugin", "install", path(&file)], "").await;
    let reviewed = digest(&env, "guard").await;
    ok(
        &env,
        &[
            "plugin",
            "enable",
            "guard",
            "--grant-all-requested",
            "--reviewed",
            &reviewed,
        ],
        "",
    )
    .await;

    let listed = ok(&env, &["plugin", "list"], "").await;
    let removal = listed
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("security-critical: disabling or uninstalling removes: ")
        })
        .unwrap_or_else(|| panic!("{listed}"))
        .to_owned();
    let items: Vec<&str> = removal.split("; ").collect();
    assert!(
        !items.is_empty() && items.iter().any(|item| item.contains("access")),
        "{listed}"
    );
    // The confirmation is bound to the version and consent digest `plugin list` shows.
    let confirm_line = listed
        .lines()
        .find(|line| line.trim().starts_with("confirm it for version "))
        .unwrap_or_else(|| panic!("{listed}"));
    let words: Vec<&str> = confirm_line.split_whitespace().collect();
    let after = |flag: &str| {
        let at = words.iter().position(|word| *word == flag).expect(flag);
        words[at + 1].to_owned()
    };
    let (confirm_version, confirm_digest) = (after("--confirm-version"), after("--confirm-digest"));
    assert_eq!(confirm_version, "1.0.0");

    // Refused without every restriction confirmed.
    for command in ["disable", "uninstall"] {
        let refused = fails(&env, &["plugin", command, "guard"], "").await;
        assert!(
            matches!(&refused, Error::Validation(errors) if errors.to_string().contains("removes these restrictions")),
            "{command}: {refused}"
        );
        let partial = fails(
            &env,
            &[
                "plugin",
                command,
                "guard",
                "--confirm-restriction",
                "something else",
            ],
            "",
        )
        .await;
        assert!(
            matches!(partial, Error::Validation(_)),
            "{command}: {partial}"
        );
    }

    // Keys: listed, revoked through the gate (audited), its plugin held.
    let keys = ok(&env, &["plugin", "keys"], "").await;
    assert!(keys.contains(&public) && keys.contains("trusted"), "{keys}");
    assert!(matches!(
        fails(
            &env,
            &["plugin", "revoke-key", &public, "--reason", " "],
            ""
        )
        .await,
        Error::Validation(_)
    ));
    let out = ok(
        &env,
        &[
            "plugin",
            "revoke-key",
            &public,
            "--reason",
            "key compromised",
        ],
        "",
    )
    .await;
    assert!(out.contains("stopped guard"), "{out}");
    let keys = ok(&env, &["plugin", "keys"], "").await;
    assert!(keys.contains("REVOKED (key compromised)"), "{keys}");
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(
        listed.contains("held — still denying: ")
            && listed.contains("its signing key was revoked: key compromised"),
        "{listed}"
    );
    let setup = env.setup().await.expect("setup");
    let log = corlith_kernel::governance::audit_log(
        setup.context(),
        &corlith_kernel::governance::AuditQuery {
            action: Some("plugin.key_revoked".into()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(log.entries.len(), 1, "audited once");
    assert_eq!(log.entries[0].actor_name, "operator");
    drop(setup);
    // The held and security-critical lines, the revoked key and `migrate` stop cleanly when
    // their output cannot be written.
    for args in [&["plugin", "list"][..], &["plugin", "keys"], &["migrate"]] {
        let lines = ok(&env, args, "").await.lines().count();
        for fail_at in 0..lines {
            let error = exec_failing_after(&env, args, fail_at).await;
            assert!(
                matches!(&error, Error::Internal(message) if message.contains("output")),
                "{args:?} failing at line {fail_at}: {error}"
            );
        }
    }

    // Every restriction confirmed, but for another version or digest than the one
    // installed: refused, and still running.
    let with_items = |version: &str, digest: &str| {
        let mut args: Vec<String> = ["plugin", "disable", "guard"].map(str::to_owned).into();
        for item in &items {
            args.push("--confirm-restriction".to_owned());
            args.push((*item).to_owned());
        }
        for (flag, value) in [("--confirm-version", version), ("--confirm-digest", digest)] {
            args.push(flag.to_owned());
            args.push(value.to_owned());
        }
        args
    };
    for (version, digest) in [
        ("0.9.0", confirm_digest.as_str()),
        (confirm_version.as_str(), "0".repeat(64).as_str()),
    ] {
        let args = with_items(version, digest);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let stale = fails(&env, &args, "").await;
        assert!(matches!(stale, Error::Conflict(_)), "{version}: {stale}");
    }
    // The items alone (no version) are not a confirmation either.
    let mut args = vec!["plugin", "disable", "guard"];
    for item in &items {
        args.push("--confirm-restriction");
        args.push(item);
    }
    assert!(matches!(fails(&env, &args, "").await, Error::Validation(_)));
    // Everything confirmed as shown: disabled.
    let args = with_items(&confirm_version, &confirm_digest);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    ok(&env, &args, "").await;
}

/// `Environment`'s debug output (it reaches logs and panics) never carries the password
/// from the environment, the database URL or the model provider's key.
#[test]
fn the_environment_never_prints_its_secrets() {
    let mut settings = Settings::default();
    settings.database.url = "postgres://site:db-password-123@db/site".into();
    settings.ai.api_key = Some("sk-model-key-456".into());
    let env = Environment {
        settings,
        password_env: Some("operator-password-789".into()),
        ..Environment::default()
    };
    let printed = format!("{env:?}");
    for secret in [
        "db-password-123",
        "sk-model-key-456",
        "operator-password-789",
    ] {
        assert!(!printed.contains(secret), "{printed}");
    }
    let mut out = Vec::new();
    let mut input: &[u8] = b"";
    let io = Io {
        out: &mut out,
        input: &mut input,
    };
    assert_eq!(format!("{io:?}"), "Io { .. }");
}

const BUILDABLE_LIB: &str = "use corlith_plugin_sdk::prelude::*;\n\n#[derive(Default)]\nstruct Greeter;\n\n\
     impl Plugin for Greeter {\n    fn on_hook(&self, _hook: &str, payload: Value) -> Result<Value> {\n        \
     log::info(\"hello\");\n        Ok(payload)\n    }\n}\n\nregister_plugin!(Greeter);\n";

const BUILDABLE_MANIFEST: &str = "id = \"greeter\"\nname = \"Greeter\"\nversion = \"0.1.0\"\n\
     api_version = \"0.3\"\ncapabilities = [\"log\"]\n\n[[hooks]]\nname = \"page.props\"\n";

fn write_buildable_draft(dir: &Path, lib: &str) {
    let draft = corlith_ai::PluginDraft {
        files: [
            ("plugin.toml".to_owned(), BUILDABLE_MANIFEST.to_owned()),
            ("src/lib.rs".to_owned(), lib.to_owned()),
        ]
        .into(),
        ..corlith_ai::PluginDraft::default()
    };
    corlith_ai::write_draft(&draft, dir, corlith_ai::WriteOptions::default()).expect("written");
}

/// `corlith ai build` end to end in the real build container (`corlith-workspace:latest`,
/// `CORLITH_SANDBOX_IMAGE` overrides): a clean draft becomes a validated component; an
/// existing output file is never overwritten; a draft that does not compile is refused
/// with the compiler's problems as field errors, and nothing is written.
#[tokio::test]
async fn ai_build_compiles_in_the_sandbox_and_never_overwrites() {
    let image = std::env::var("CORLITH_SANDBOX_IMAGE")
        .unwrap_or_else(|_| corlith_kernel::assistant::DEFAULT_IMAGE.to_owned());
    let dir = tempfile::tempdir().expect("tempdir");
    let draft = dir.path().join("greeter");
    write_buildable_draft(&draft, BUILDABLE_LIB);
    let env = Environment::default();
    let out = ok(&env, &["ai", "build", path(&draft), "--image", &image], "").await;
    assert!(
        out.contains("validated against the plugin interface"),
        "{out}"
    );
    let wasm = std::fs::read(dir.path().join("greeter.wasm")).expect("component");
    assert!(wasm.starts_with(b"\0asm"));

    let again = fails(&env, &["ai", "build", path(&draft), "--image", &image], "").await;
    assert!(matches!(again, Error::Conflict(_)), "{again}");
    assert_eq!(
        std::fs::read(dir.path().join("greeter.wasm")).expect("component"),
        wasm,
        "the existing component is untouched"
    );

    let broken = dir.path().join("broken");
    write_buildable_draft(
        &broken,
        &BUILDABLE_LIB.replace("Ok(payload)", "Ok(missing)"),
    );
    let target = dir.path().join("broken-out.wasm");
    let (result, printed) = exec(
        &env,
        &[
            "ai",
            "build",
            path(&broken),
            "--out",
            path(&target),
            "--image",
            &image,
        ],
        "",
    )
    .await;
    let Err(Error::Validation(errors)) = result else {
        panic!("{result:?}\n{printed}");
    };
    assert!(
        errors.to_string().contains("missing"),
        "the compiler's problem is reported: {errors}"
    );
    assert!(!target.exists(), "nothing was written");
}

/// `plugin review` names everything an administrator must weigh: sensitive capabilities,
/// restricted permissions, required settings and a change of
/// publisher key on a staged update.
#[corlith_db::test]
async fn plugin_review_names_every_risk(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    let keys = ok(&env, &["plugin", "keys"], "").await;
    // A site trusts the key of Corlith's own plugins from the start, and no other.
    let listed: Vec<&str> = keys.trim().lines().collect();
    assert_eq!(listed.len(), PUBLISHER_KEYS.len(), "{keys}");
    for (line, key) in listed.iter().zip(PUBLISHER_KEYS) {
        assert!(line.ends_with(&format!(" {key} trusted")), "{keys}");
    }
    let (key, public) = corlith_plugin::generate_keypair();
    let (other, other_public) = corlith_plugin::generate_keypair();
    env.settings.plugins.trusted_keys = vec![public, other_public];
    let manifest = |version: &str| {
        format!(
            "id = \"risky\"\nname = \"Risky\"\nversion = \"{version}\"\napi_version = \"0.3\"\n\
             capabilities = [\"kv\", \"entity:read:content\", \"entity:write:content\"]\n\n\
             [[hooks]]\nname = \"entity.content.before_save\"\n\n\
             [[permissions]]\nid = \"plugin.risky.manage\"\ntitle = \"Manage risks\"\nrestricted = true\n\n\
             [config.token]\ntype = \"string\"\ntitle = \"Service token\"\nrequired = true\n"
        )
    };
    let pack = |version: &str, key: &ed25519_dalek::SigningKey, name: &str| {
        let component = corlith_plugin::testing::example_guest("hostile").expect("guest");
        let mut package = corlith_plugin::Package::new(manifest(version).into_bytes(), component)
            .expect("package");
        package.sign(key);
        let file = dir.path().join(name);
        std::fs::write(&file, package.to_archive().expect("archive")).expect("written");
        file
    };
    let first = pack("1.0.0", &key, "risky-1.tar.gz");
    let out = ok(&env, &["plugin", "install", path(&first)], "").await;
    for needle in [
        "  capability entity:write:content (sensitive): ",
        "  permission plugin.risky.manage (restricted): Manage risks",
        "  required setting token: Service token",
    ] {
        assert!(out.contains(needle), "{needle:?} in {out}");
    }
    let second = pack("2.0.0", &other, "risky-2.tar.gz");
    ok(&env, &["plugin", "install", path(&second)], "").await;
    let staged = ok(&env, &["plugin", "review", "risky", "--candidate"], "").await;
    assert!(
        staged.contains("WARNING: the publisher key changed from"),
        "{staged}"
    );
    assert!(
        staged.contains("staged for review beside the running version"),
        "{staged}"
    );

    // Grants are parsed before anything changes: an unknown capability is refused.
    let refused = fails(
        &env,
        &[
            "plugin",
            "approve",
            "risky",
            "2.0.0",
            "--grant",
            "kv",
            "--grant",
            "teleport",
            "--reviewed",
            "0",
        ],
        "",
    )
    .await;
    assert!(matches!(refused, Error::Validation(_)), "{refused}");

    // Output that cannot be written (a closed pipe: `corlith plugin list | head -1`) stops
    // the command with an error at whatever line it happens, never a panic or a silent
    // success.
    for args in [
        &["plugin", "list"][..],
        &["plugin", "review", "risky"],
        &["plugin", "review", "risky", "--candidate"],
        &["plugin", "versions", "risky"],
        &["plugin", "keys"],
    ] {
        let lines = ok(&env, args, "").await.lines().count();
        assert!(lines > 0, "{args:?}");
        for fail_at in 0..lines {
            let error = exec_failing_after(&env, args, fail_at).await;
            assert!(
                matches!(&error, Error::Internal(message) if message.contains("output")),
                "{args:?} failing at line {fail_at}: {error}"
            );
        }
    }
    // Commands that change something report an output failure after the change.
    for args in [
        &["plugin", "reject", "risky"][..],
        &["role", "create", "quiet", "Quiet"],
        &["role", "list"],
    ] {
        let error = exec_failing_after(&env, args, 0).await;
        assert!(
            matches!(&error, Error::Internal(message) if message.contains("output")),
            "{args:?}: {error}"
        );
    }
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(
        !listed.contains("update staged"),
        "the reject happened: {listed}"
    );
    assert!(ok(&env, &["role", "list"], "").await.contains("quiet"));
}

/// Standard output that accepts `lines` lines, then fails like a closed pipe.
struct FailAfter {
    lines: usize,
}

impl std::io::Write for FailAfter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.lines == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        }
        let newlines = buf.iter().filter(|byte| **byte == b'\n').count();
        self.lines -= newlines.min(self.lines);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Run `args` with standard output failing after `lines` lines; the command's error.
async fn exec_failing_after(env: &Environment, args: &[&str], lines: usize) -> Error {
    let cli = Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
        .unwrap_or_else(|error| panic!("{args:?} does not parse: {error}"));
    let mut out = FailAfter { lines };
    let mut input: &[u8] = b"";
    corlith_cli::run(
        cli.command,
        env,
        &mut Io {
            out: &mut out,
            input: &mut input,
        },
        &corlith_kernel::tools::OperatorKey::testing(),
    )
    .await
    .expect_err("an output failure is an error")
}

/// `plugin pack` carries the plugin's `assets/` tree (nested directories included) into
/// the signed package, and `plugin verify` reports a package with no requested
/// capabilities as such; both stop cleanly when their output cannot be written.
#[tokio::test]
async fn pack_carries_assets_and_verify_reports_the_package() {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = Environment::default();
    let keys = dir.path().join("keys");
    ok(&env, &["plugin", "keygen", "--out", path(&keys)], "").await;
    let src = dir.path().join("quiet");
    std::fs::create_dir_all(src.join("assets/css/deep")).expect("dirs");
    std::fs::write(
        src.join("plugin.toml"),
        "id = \"quiet\"\nname = \"Quiet\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n",
    )
    .expect("manifest");
    std::fs::write(src.join("assets/logo.png"), b"\x89PNG\r\n\x1a\n").expect("asset");
    std::fs::write(src.join("assets/css/deep/site.css"), "body{}").expect("asset");
    let component = corlith_plugin::testing::example_guest("hello").expect("guest");
    let wasm = dir.path().join("quiet.wasm");
    std::fs::write(&wasm, component).expect("component");
    let package = dir.path().join("quiet.tar.gz");
    let key = keys.join("signing.key");
    let pack = [
        "plugin",
        "pack",
        path(&src),
        "--component",
        path(&wasm),
        "--key",
        path(&key),
        "--out",
        path(&package),
    ];
    ok(&env, &pack, "").await;
    let packed = corlith_plugin::Package::from_archive(&std::fs::read(&package).expect("read"))
        .expect("valid");
    let assets: Vec<&String> = packed.assets().keys().collect();
    assert_eq!(assets, ["css/deep/site.css", "logo.png"], "{assets:?}");

    let public = std::fs::read_to_string(keys.join("signing.pub")).expect("public");
    let verify = ["plugin", "verify", path(&package), "--trust", public.trim()];
    let out = ok(&env, &verify, "").await;
    assert!(out.contains("Requested capabilities: none"), "{out}");
    let keep = ["plugin", "keygen", "--out", path(&keys), "--keep-existing"];
    for args in [&verify[..], &keep[..]] {
        let lines = ok(&env, args, "").await.lines().count();
        for fail_at in 0..lines {
            let error = exec_failing_after(&env, args, fail_at).await;
            assert!(
                matches!(&error, Error::Internal(message) if message.contains("output")),
                "{args:?} failing at line {fail_at}: {error}"
            );
        }
    }
}

/// `plugin verify` refuses a package that a public form reaches and that leaves open whom its
/// records are about, until it says so.
#[tokio::test]
async fn verify_refuses_a_package_that_is_silent_about_personal_data() {
    let env = Environment::default();
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("form.tar.gz");
    let component = corlith_plugin::testing::example_guest("hello").expect("guest");
    let verify = async |collection: &str| {
        let manifest = format!(
            "id = \"form\"\nname = \"Form\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
             capabilities = [\"records\"]\n[records.answers]\n{collection}\n\
             [[routes]]\nmethod = \"POST\"\npath = \"send\"\naudience = \"public\"\n"
        );
        let package = corlith_plugin::Package::new(manifest.into_bytes(), component.clone())
            .expect("a package")
            .to_archive()
            .expect("packs");
        std::fs::write(&file, package).expect("written");
        let (done, _) = exec(&env, &["plugin", "verify", path(&file)], "").await;
        // Nobody signed it, so it is refused in the end whatever it says.
        done.expect_err("refused").to_string()
    };
    let refused = verify("").await;
    assert!(refused.contains("`answers`"), "{refused}");
    assert!(refused.contains("not_personal"), "{refused}");
    let refused = verify("personal_by_hook = true").await;
    assert!(refused.contains("`form.personal_erase`"), "{refused}");
    // With each way of saying it, only the missing signature is left to refuse.
    for says in [
        "indexes = { email = \"text\" }\npersonal = \"email\"",
        "indexes = { who = \"text\" }\npersonal_id = \"who\"",
        "not_personal = \"Counts answers, never who gave them.\"",
    ] {
        let refused = verify(says).await;
        assert!(!refused.contains("answers"), "{says}: {refused}");
    }
}

/// `serve` binds `http.bind` itself and stops when told to; the health check of an IPv6
/// wildcard bind probes this machine's IPv6 loopback.
#[corlith_db::test]
async fn serve_binds_its_address_and_ipv6_wildcards_probe_the_loopback(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    fake_frontend(dir.path());
    let mut env = environment(&db, dir.path());
    env.settings.http.bind = "127.0.0.1:0".into();
    tokio::time::timeout(
        Duration::from_secs(30),
        corlith_cli::serve::run(&env, async {}),
    )
    .await
    .expect("stops at once")
    .expect("served and stopped");

    let Ok(listener) = tokio::net::TcpListener::bind("[::1]:0").await else {
        // No IPv6 loopback on this machine: nothing to probe.
        return;
    };
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buffer = [0u8; 1024];
            let _ = socket.read(&mut buffer).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    });
    let mut probe = Environment::default();
    probe.settings.http.bind = format!("[::]:{}", address.port());
    assert_eq!(ok(&probe, &["healthcheck"], "").await.trim(), "healthy");
}

/// The qualification report stops cleanly at any line it cannot write.
#[tokio::test]
async fn the_qualification_report_stops_when_output_fails() {
    let mock = MockProvider::new();
    for task in corlith_ai::qualification::builtin_tasks() {
        mock.push(Ok(host_valid_answer(&task)));
    }
    let suite = corlith_ai::qualification::QualificationSuite::builtin(
        corlith_kernel::default_assistant_config(),
    );
    let report = corlith_ai::qualification::qualify(
        &corlith_ai::ModelGateway::testing(Arc::new(mock)),
        &suite,
    )
    .await;
    let mut full = Vec::new();
    let mut input: &[u8] = b"";
    corlith_cli::ai::print_report(
        &report,
        &mut Io {
            out: &mut full,
            input: &mut input,
        },
    )
    .expect("printed");
    let lines = String::from_utf8(full).expect("utf-8").lines().count();
    assert!(lines > 5);
    for fail_at in 0..lines {
        let mut out = FailAfter { lines: fail_at };
        let mut input: &[u8] = b"";
        let error = corlith_cli::ai::print_report(
            &report,
            &mut Io {
                out: &mut out,
                input: &mut input,
            },
        )
        .expect_err("an output failure is an error");
        assert!(error.to_string().contains("output"), "{fail_at}: {error}");
    }
}

/// A draft that declares allowed dependencies says so, with their features.
#[tokio::test]
async fn ai_draft_lists_declared_dependencies() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out_dir = dir.path().join("draft");
    let mut files = minimal_plugin_files("deps");
    files[0].1 = files[0]
        .1
        .replacen('\n', "\nname = \"Deps\"\napi_version = \"0.3\"\n", 1);
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let provider = Arc::new(MockProvider::new().then(Ok(
        corlith_ai::testing::submission_with_dependencies(
            &refs,
            &[],
            &[("log", "Logs.")],
            &[("base64", &["std"]), ("itoa", &[])],
            "Encodes values.",
        ),
    )));
    let env = Environment {
        provider: Some(provider),
        ..Environment::default()
    };
    let out = ok(
        &env,
        &[
            "ai",
            "draft",
            "--instructions",
            "Parse JSON.",
            "--out",
            path(&out_dir),
            "--plugin-id",
            "deps",
        ],
        "",
    )
    .await;
    assert!(
        out.contains("Depends on base64 (allowed; features: std)"),
        "{out}"
    );
    assert!(
        out.contains("Depends on itoa (allowed; features: none)"),
        "{out}"
    );
}

/// For a customisation, the draft's capabilities are shown against the original's: kept,
/// dropped and (refused) added, each named.
#[test]
fn customisation_capability_changes_are_spelled_out() {
    let draft = corlith_ai::PluginDraft {
        capability_changes: Some(corlith_ai::CapabilityChanges {
            kept: vec!["log".into()],
            removed: vec!["kv".into(), "http:fetch:api.example.com".into()],
            added: vec!["entity:write:content".into()],
        }),
        ..corlith_ai::PluginDraft::default()
    };
    let mut out = Vec::new();
    let mut input: &[u8] = b"";
    corlith_cli::ai::print_capabilities(
        &draft,
        &mut Io {
            out: &mut out,
            input: &mut input,
        },
    )
    .expect("printed");
    let printed = String::from_utf8(out).expect("utf-8");
    assert_eq!(
        printed,
        "Kept from the original: log\n\
         Dropped from the original: kv, http:fetch:api.example.com\n\
         Added (refused): entity:write:content\n"
    );
    let mut failing = FailAfter { lines: 1 };
    let mut input: &[u8] = b"";
    assert!(
        corlith_cli::ai::print_capabilities(
            &draft,
            &mut Io {
                out: &mut failing,
                input: &mut input,
            },
        )
        .is_err()
    );
}

/// The `hello` example as plugin `id` at `version`, signed by `key`, written to `dir`.
fn signed_hello(dir: &Path, key: &ed25519_dalek::SigningKey, version: &str) -> PathBuf {
    let manifest =
        std::fs::read_to_string(corlith_plugin::testing::examples_dir().join("hello/plugin.toml"))
            .expect("manifest")
            .replace("version = \"0.1.0\"", &format!("version = \"{version}\""));
    let wasm = corlith_plugin::testing::example_guest("hello").expect("guest");
    let mut package = corlith_plugin::Package::new(manifest.into_bytes(), wasm).expect("package");
    package.sign(key);
    let file = dir.join(format!("hello-{version}.tar.gz"));
    std::fs::write(&file, package.to_archive().expect("archive")).expect("written");
    file
}

/// The audit records whose action starts with `prefix`, newest first.
async fn audited(env: &Environment, prefix: &str) -> Vec<corlith_kernel::governance::AuditEntry> {
    let setup = env.setup().await.expect("setup");
    corlith_kernel::governance::audit_log(
        setup.context(),
        &corlith_kernel::governance::AuditQuery {
            action: Some(prefix.into()),
            limit: 100,
            ..Default::default()
        },
    )
    .await
    .expect("log")
    .entries
}

/// Fourth review F2 exploit: plugin lifecycle on the command line goes through the
/// authority gate: the operator has full authority and every change is audited as the
/// operator's.
#[corlith_db::test]
async fn f2_cli_plugin_lifecycle_is_audited_as_the_operator(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    let (key, public) = corlith_plugin::generate_keypair();
    env.settings.plugins.trusted_keys = vec![public];
    let file = signed_hello(dir.path(), &key, "0.1.0");
    ok(&env, &["plugin", "install", path(&file)], "").await;
    let reviewed = digest(&env, "hello").await;
    ok(
        &env,
        &[
            "plugin",
            "enable",
            "hello",
            "--grant-all-requested",
            "--reviewed",
            &reviewed,
        ],
        "",
    )
    .await;
    ok(&env, &["plugin", "disable", "hello"], "").await;
    ok(&env, &["plugin", "uninstall", "hello"], "").await;
    let records = audited(&env, "plugin.").await;
    let actions: Vec<&str> = records.iter().map(|r| r.action.as_str()).collect();
    assert_eq!(
        actions,
        [
            "plugin.uninstall",
            "plugin.disable",
            "plugin.enable",
            "plugin.install"
        ],
        "F2: plugin lifecycle on the command line is not audited"
    );
    assert!(
        records
            .iter()
            .all(|r| r.actor_kind == "operator" && r.source == "cli")
    );
    assert_eq!(
        records[2].summary["granted"],
        serde_json::json!(["kv", "log"]),
        "the grant is recorded"
    );
}

/// Raw SQL on the application's own connection (what someone holding its database
/// credentials can run).
async fn attack_sql(db: &Db, sql: &str) -> std::result::Result<u64, String> {
    corlith_db::testing::execute_raw(db, sql)
        .await
        .map_err(|error| error.to_string())
}

/// Drop the append-only guards of `table` (`plugin_ledger` or `authority_audit`), as an
/// attacker with the application's (DDL-capable) credentials can.
async fn drop_guards(db: &Db, table: &str) {
    let statements = match db.backend() {
        corlith_db::Backend::Postgres => vec![
            format!("DROP TRIGGER IF EXISTS {table}_append_only ON {table}"),
            format!("DROP TRIGGER IF EXISTS {table}_no_truncate ON {table}"),
        ],
        _ => vec![
            format!("DROP TRIGGER IF EXISTS {table}_no_update"),
            format!("DROP TRIGGER IF EXISTS {table}_no_delete"),
        ],
    };
    for statement in statements {
        attack_sql(db, &statement)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
}

/// Fourth review F6 exploit: emptying the publisher ledger (and scrubbing the state row)
/// with the application's own credentials must not erase a key revocation: after a
/// restart, nothing signed by the revoked key installs, and the key is still listed as
/// revoked.
#[corlith_db::test]
async fn f6_an_emptied_ledger_does_not_erase_a_revocation(db: Db) {
    use corlith_db::sea_query::Query;
    use corlith_db::sqlx::types::Json;
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    let (key, public) = corlith_plugin::generate_keypair();
    env.settings.plugins.trusted_keys = vec![public.clone()];
    let first = signed_hello(dir.path(), &key, "0.1.0");
    ok(&env, &["plugin", "install", path(&first)], "").await;
    ok(
        &env,
        &["plugin", "revoke-key", &public, "--reason", "key stolen"],
        "",
    )
    .await;

    // The attacker empties the ledger and scrubs the revocation from the state row.
    drop_guards(&db, "plugin_ledger").await;
    attack_sql(&db, "DELETE FROM plugin_ledger")
        .await
        .expect("ledger emptied");
    let (Json(mut state),): (Json<serde_json::Value>,) = db
        .fetch_one(
            &Query::select()
                .column("state")
                .from("plugin_state")
                .to_owned(),
        )
        .await
        .expect("state");
    if let Some(object) = state.as_object_mut() {
        object.remove("revoked_keys");
        object.remove("ledger");
    }
    db.execute(
        &Query::update()
            .table("plugin_state")
            .value("state", state)
            .to_owned(),
    )
    .await
    .expect("state scrubbed");

    // Restart: the key is still revoked, and nothing it signed installs.
    let keys = ok(&env, &["plugin", "keys"], "").await;
    assert!(
        keys.contains("REVOKED"),
        "F6: emptying the ledger erased the revocation: {keys}"
    );
    let second = signed_hello(dir.path(), &key, "0.2.0");
    let refused = fails(&env, &["plugin", "install", path(&second)], "").await;
    assert!(
        refused.to_string().contains("revoked"),
        "F6: a package signed by the revoked key was not refused as revoked: {refused}"
    );
}

/// Fourth review F9 exploit: the audit log is a keyed hash chain that `audit verify`
/// checks. Editing or deleting a record — possible only after dropping the database's
/// append-only guards — is detected.
#[corlith_db::test]
async fn f9_audit_verify_detects_tampering(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path());
    for role in ["one", "two", "three"] {
        ok(&env, &["role", "create", role, role], "").await;
    }
    let out = ok(&env, &["audit", "verify"], "").await;
    assert!(out.contains("intact"), "{out}");

    drop_guards(&db, "authority_audit").await;
    attack_sql(
        &db,
        "UPDATE authority_audit SET actor_name = 'someone else' WHERE target = 'two'",
    )
    .await
    .expect("rewritten");
    let error = fails(&env, &["audit", "verify"], "").await;
    assert!(
        error.to_string().contains("tamper"),
        "F9: an edited audit record went unnoticed: {error}"
    );
}

/// Fourth review F9 exploit: deleting a record from the middle of the chain is detected.
#[corlith_db::test]
async fn f9_audit_verify_detects_a_deleted_record(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path());
    for role in ["one", "two", "three"] {
        ok(&env, &["role", "create", role, role], "").await;
    }
    ok(&env, &["audit", "verify"], "").await;
    drop_guards(&db, "authority_audit").await;
    attack_sql(&db, "DELETE FROM authority_audit WHERE target = 'two'")
        .await
        .expect("deleted");
    let error = fails(&env, &["audit", "verify"], "").await;
    assert!(
        error.to_string().contains("tamper"),
        "F9: a deleted audit record went unnoticed: {error}"
    );
}

/// `scheme://user:password@host/<database>` for the test server, as `user`.
fn url_as(user: &str, password: &str, database: &str) -> String {
    let server = corlith_db::testing::test_database_url().expect("test database url");
    let (scheme, rest) = server.split_once("://").expect("scheme");
    let host = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    let host = host.split('/').next().unwrap_or(host);
    format!("{scheme}://{user}:{password}@{host}/{database}")
}

/// Fourth review F6 exploit: the application can run as a low-privilege role that
/// cannot rewrite its own history. `corlith db harden` creates it (Postgres and
/// MySQL/MariaDB; SQLite has no roles and is refused with an explanation); under it the
/// application works — audit records and ledger entries are written — but deleting or
/// changing them, truncating, dropping the guards or any other DDL is refused.
#[corlith_db::test]
async fn f6_the_runtime_role_cannot_rewrite_history(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    ok(&env, &["migrate"], "").await;
    // Unique per run: roles are server-wide.
    let role = format!("corlith_rt_{}", &corlith_plugin::generate_keypair().1[..12]);
    let role = role.as_str();
    let password = "runtime role password 1";
    if db.backend() == corlith_db::Backend::Sqlite {
        let refused = fails(
            &env,
            &["db", "harden", "--role", role, "--password-stdin"],
            password,
        )
        .await;
        assert!(refused.to_string().contains("SQLite"), "{refused}");
        return;
    }
    let out = ok(
        &env,
        &["db", "harden", "--role", role, "--password-stdin"],
        password,
    )
    .await;
    assert!(out.contains(role), "{out}");
    let database = corlith_db::testing::database_name(&db)
        .await
        .expect("database name")
        .expect("a server database");
    let settings = corlith_core::settings::DatabaseSettings {
        url: url_as(role, password, &database),
        ..corlith_core::settings::DatabaseSettings::default()
    };
    let runtime = Db::connect(&settings)
        .await
        .expect("the runtime role connects");

    // The application works under the role: audit records and ledger entries are written.
    let (key, public) = corlith_plugin::generate_keypair();
    let mut as_role = environment(&runtime, dir.path());
    as_role.settings.plugins.trusted_keys = vec![public];
    ok(&as_role, &["role", "create", "editor", "Editor"], "").await;
    let file = signed_hello(dir.path(), &key, "0.1.0");
    ok(&as_role, &["plugin", "install", path(&file)], "").await;
    ok(&as_role, &["audit", "verify"], "").await;

    for (statement, what) in [
        ("DELETE FROM authority_audit", "delete audit records"),
        (
            "UPDATE authority_audit SET actor_name = 'x'",
            "rewrite audit records",
        ),
        ("DELETE FROM plugin_ledger", "delete ledger entries"),
        (
            "UPDATE plugin_ledger SET seq = seq + 1000",
            "rewrite the ledger",
        ),
        ("TRUNCATE TABLE authority_audit", "truncate the audit log"),
        ("TRUNCATE TABLE plugin_ledger", "truncate the ledger"),
        ("DROP TRIGGER plugin_ledger_no_delete", "drop a guard"),
        (
            "DROP TRIGGER plugin_ledger_append_only ON plugin_ledger",
            "drop a guard",
        ),
        ("CREATE TABLE intruder (id INT)", "create tables"),
        ("ALTER TABLE users ADD COLUMN intruder INT", "alter tables"),
        ("DROP TABLE authority_audit", "drop tables"),
    ] {
        let result = attack_sql(&runtime, statement).await;
        assert!(
            result.is_err(),
            "F6: the runtime role may {what} ({statement}): {result:?}"
        );
    }
    runtime.close().await;
    drop(as_role);

    // Clean up the server-wide role.
    let cleanup = match db.backend() {
        corlith_db::Backend::Postgres => {
            vec![format!("DROP OWNED BY {role}"), format!("DROP ROLE {role}")]
        }
        _ => vec![format!("DROP USER '{role}'@'%'")],
    };
    for statement in cleanup {
        attack_sql(&db, &statement)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    env.db = None;
}

// ---------------------------------------------------------------------------------------
// Adoption of the plugin crate's fourth-review interfaces on the command line.
// ---------------------------------------------------------------------------------------

const GUARD_CAPABILITIES: [&str; 3] = ["kv", "entity:read:content", "entity:write:content"];
const ACCESS_HOOK: &str = "entity.content.access";

/// `guard` at `version` with the given hooks (the `hostile` guest), signed by `key`.
fn guard_package(version: &str, hooks: &[&str], key: &ed25519_dalek::SigningKey) -> Vec<u8> {
    let mut manifest = format!(
        "id = \"guard\"\nname = \"Guard\"\nversion = \"{version}\"\napi_version = \"0.3\"\n\
         capabilities = [{}]\n",
        GUARD_CAPABILITIES.map(|c| format!("\"{c}\"")).join(", ")
    );
    for hook in hooks {
        manifest.push_str(&format!("\n[[hooks]]\nname = \"{hook}\"\n"));
    }
    let component = corlith_plugin::testing::example_guest("hostile").expect("guest");
    let mut package =
        corlith_plugin::Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

async fn install_bytes(env: &Environment, dir: &Path, name: &str, bytes: &[u8]) {
    let file = dir.join(name);
    std::fs::write(&file, bytes).expect("written");
    ok(env, &["plugin", "install", path(&file)], "").await;
}

async fn enable_guard(env: &Environment) {
    let reviewed = digest(env, "guard").await;
    ok(
        env,
        &[
            "plugin",
            "enable",
            "guard",
            "--grant-all-requested",
            "--reviewed",
            &reviewed,
        ],
        "",
    )
    .await;
}

/// Item 5: `plugin pack` signs the publication time (signature version 3, `--published-at`
/// or now) and `plugin verify` / `plugin review` print it.
#[corlith_db::test]
async fn plugin_pack_signs_the_publication_time_and_verify_and_review_print_it(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let keys = dir.path().join("keys");
    let mut env = environment(&db, dir.path());
    ok(&env, &["plugin", "keygen", "--out", path(&keys)], "").await;
    let public = std::fs::read_to_string(keys.join(plugin::PUBLIC_KEY_FILE))
        .expect("public key")
        .trim()
        .to_owned();
    env.settings.plugins.trusted_keys = vec![public];
    let secret = keys.join(plugin::SECRET_KEY_FILE);
    let wasm = hello_wasm();
    let pack = |out: &Path, extra: &[&str]| {
        let mut args = vec![
            "plugin".to_owned(),
            "pack".to_owned(),
            path(&hello_source()).to_owned(),
            "--component".to_owned(),
            path(&wasm).to_owned(),
            "--out".to_owned(),
            path(out).to_owned(),
        ];
        args.extend(extra.iter().map(|arg| (*arg).to_owned()));
        args
    };
    let run = |args: Vec<String>| {
        let env = &env;
        async move {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            exec(env, &args, "").await
        }
    };

    // An explicit time is signed into the package (signature version 3).
    let dated = dir.path().join("dated.tar.gz");
    let (result, out) = run(pack(
        &dated,
        &[
            "--key",
            path(&secret),
            "--published-at",
            "2026-12-01T09:00:00Z",
        ],
    ))
    .await;
    result.expect("packed");
    assert!(out.contains("published 2026-12-01T09:00:00Z"), "{out}");
    let package = corlith_plugin::Package::from_archive(&std::fs::read(&dated).expect("read"))
        .expect("parses");
    let expected = chrono::DateTime::parse_from_rfc3339("2026-12-01T09:00:00Z")
        .expect("rfc 3339")
        .timestamp();
    assert_eq!(
        package.published_at(),
        Some(u64::try_from(expected).expect("positive"))
    );
    assert_eq!(package.signature().expect("signed").version, 3);
    let verified = ok(&env, &["plugin", "verify", path(&dated)], "").await;
    assert!(
        verified.contains("Published: 2026-12-01T09:00:00Z"),
        "{verified}"
    );

    // By default the time is now.
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let stamped = dir.path().join("stamped.tar.gz");
    run(pack(&stamped, &["--key", path(&secret)]))
        .await
        .0
        .expect("packed");
    let package = corlith_plugin::Package::from_archive(&std::fs::read(&stamped).expect("read"))
        .expect("parses");
    let at = package.published_at().expect("signed with a time");
    assert!((before..=before + 60).contains(&at), "{at} vs {before}");

    // An unsigned package carries none, and says so.
    let unsigned = dir.path().join("unsigned.tar.gz");
    run(pack(&unsigned, &[])).await.0.expect("packed");
    let package = corlith_plugin::Package::from_archive(&std::fs::read(&unsigned).expect("read"))
        .expect("parses");
    assert_eq!(package.published_at(), None);
    let (_, verified) = exec(&env, &["plugin", "verify", path(&unsigned)], "").await;
    assert!(
        verified.contains("Published: unknown (the signature carries no publication time)"),
        "{verified}"
    );

    // A time that is not RFC 3339 is refused before anything is written; the option needs a key.
    let refused = dir.path().join("refused.tar.gz");
    let (result, _) = run(pack(
        &refused,
        &["--key", path(&secret), "--published-at", "yesterday"],
    ))
    .await;
    assert!(matches!(result, Err(Error::Validation(_))), "{result:?}");
    assert!(!refused.exists());
    assert!(
        Cli::try_parse_from([
            "corlith",
            "plugin",
            "pack",
            "src",
            "--out",
            "o.tar.gz",
            "--published-at",
            "2026-12-01T09:00:00Z"
        ])
        .is_err()
    );

    // `plugin review` prints it for the installed plugin.
    ok(&env, &["plugin", "install", path(&dated)], "").await;
    let review = ok(&env, &["plugin", "review", "hello"], "").await;
    assert!(
        review.contains("published: 2026-12-01T09:00:00Z"),
        "{review}"
    );
}

/// Item 1 on the command line: `plugin review --candidate` lists what approving removes,
/// and `plugin approve` is refused unless each is named with `--accept-removed`.
#[corlith_db::test]
async fn approving_a_candidate_that_removes_restrictions_needs_accept_removed(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    let (key, public) = corlith_plugin::generate_keypair();
    env.settings.plugins.trusted_keys = vec![public];
    install_bytes(
        &env,
        dir.path(),
        "g1.tar.gz",
        &guard_package("1.0.0", &[ACCESS_HOOK], &key),
    )
    .await;
    enable_guard(&env).await;
    install_bytes(
        &env,
        dir.path(),
        "g2.tar.gz",
        &guard_package("2.0.0", &["page.props"], &key),
    )
    .await;
    let review = ok(&env, &["plugin", "review", "guard", "--candidate"], "").await;
    assert!(
        review.contains(&format!(
            "THIS CHANGE REMOVES THESE RESTRICTIONS: {ACCESS_HOOK}"
        )),
        "{review}"
    );
    assert!(
        review.contains(&format!("--accept-removed {ACCESS_HOOK}")),
        "{review}"
    );
    let reviewed = candidate_digest(&env, "guard").await;
    let approve = |accept: &[&str]| {
        let mut args: Vec<String> = [
            "plugin",
            "approve",
            "guard",
            "2.0.0",
            "--grant-all-requested",
            "--reviewed",
            &reviewed,
        ]
        .map(str::to_owned)
        .into();
        for item in accept {
            args.push("--accept-removed".to_owned());
            args.push((*item).to_owned());
        }
        args
    };
    for accept in [&[][..], &["something else"], &[ACCESS_HOOK, "extra"]] {
        let args = approve(accept);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let refused = fails(&env, &args, "").await;
        assert!(
            matches!(&refused, Error::Validation(errors) if errors.to_string().contains("removes these restrictions")),
            "{accept:?}: {refused}"
        );
    }
    let args = approve(&[ACCESS_HOOK]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = ok(&env, &args, "").await;
    assert!(out.contains("Approved guard 2.0.0"), "{out}");
    let setup = env.setup().await.expect("setup");
    let log = corlith_kernel::governance::audit_log(
        setup.context(),
        &corlith_kernel::governance::AuditQuery {
            action: Some("plugin.approve".into()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(
        log.entries[0].summary["removed_restrictions"],
        serde_json::json!([ACCESS_HOOK])
    );
}

/// Item 3 on the command line: after a key revocation `plugin list` names the recoverable
/// versions and `plugin recover` runs one again, audited.
#[corlith_db::test]
async fn plugin_recover_runs_an_earlier_version_after_a_key_revocation(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    let (key, public) = corlith_plugin::generate_keypair();
    env.settings.plugins.trusted_keys = vec![public.clone()];
    env.settings.plugins.install_gate = corlith_core::settings::InstallGateSetting::Auto;
    install_bytes(
        &env,
        dir.path(),
        "g1.tar.gz",
        &guard_package("1.0.0", &[ACCESS_HOOK], &key),
    )
    .await;
    enable_guard(&env).await;
    install_bytes(
        &env,
        dir.path(),
        "g2.tar.gz",
        &guard_package("1.1.0", &[ACCESS_HOOK], &key),
    )
    .await;
    // Nothing is recoverable while the key is trusted.
    assert!(
        !ok(&env, &["plugin", "list"], "")
            .await
            .contains("recoverable:")
    );
    ok(
        &env,
        &["plugin", "revoke-key", &public, "--reason", "bad release"],
        "",
    )
    .await;
    let listed = ok(&env, &["plugin", "list"], "").await;
    let line = listed
        .lines()
        .find(|line| line.trim().starts_with("recoverable: 1.0.0 contents "))
        .unwrap_or_else(|| panic!("{listed}"));
    let contents = line.split_whitespace().nth(3).expect("a digest").to_owned();
    assert_eq!(contents.len(), 64);

    // The digest must be the recorded one, and a reason is required.
    let wrong = fails(
        &env,
        &[
            "plugin",
            "recover",
            "guard",
            "--version",
            "1.0.0",
            "--contents",
            &"0".repeat(64),
            "--reason",
            "incident",
        ],
        "",
    )
    .await;
    assert!(matches!(wrong, Error::Conflict(_)), "{wrong}");
    assert!(
        Cli::try_parse_from([
            "corlith",
            "plugin",
            "recover",
            "guard",
            "--version",
            "1.0.0",
            "--contents",
            "ab"
        ])
        .is_err(),
        "a reason is required"
    );
    let out = ok(
        &env,
        &[
            "plugin",
            "recover",
            "guard",
            "--version",
            "1.0.0",
            "--contents",
            &contents,
            "--reason",
            "incident",
        ],
        "",
    )
    .await;
    assert!(out.contains("Recovered guard 1.0.0"), "{out}");
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(!listed.contains("held — still denying"), "{listed}");
    assert!(listed.contains("guard 1.0.0 enabled"), "{listed}");

    let setup = env.setup().await.expect("setup");
    for action in ["plugin.key_revoked", "plugin.recover"] {
        let log = corlith_kernel::governance::audit_log(
            setup.context(),
            &corlith_kernel::governance::AuditQuery {
                action: Some(action.into()),
                limit: 10,
                ..Default::default()
            },
        )
        .await
        .expect("log");
        assert_eq!(log.entries.len(), 1, "{action}");
        assert_eq!(log.entries[0].actor_name, "operator");
    }
}

/// Item 6: `--image-digest` sets `Sandbox::digest`: another image is refused, the image's
/// own id is accepted, and a malformed value does not parse.
#[tokio::test]
async fn ai_build_and_qualify_take_an_image_digest_and_refuse_another_image() {
    for command in ["build", "qualify"] {
        let base = ["corlith", "ai", command];
        let parse = |digest: &str| {
            let mut args = base.to_vec();
            if command == "build" {
                args.push("some-dir");
            }
            args.extend(["--image-digest", digest]);
            Cli::try_parse_from(args)
        };
        for bad in [
            "latest",
            "sha256:abc",
            &format!("md5:{}", "a".repeat(64)),
            &format!("sha256:{}", "g".repeat(64)),
        ] {
            assert!(parse(bad).is_err(), "{command} {bad}");
        }
        assert!(
            parse(&format!("sha256:{}", "A".repeat(64))).is_ok(),
            "{command}"
        );
    }

    let image = "corlith-test-shell:latest";
    let zeros = format!("sha256:{}", "0".repeat(64));
    let dir = tempfile::tempdir().expect("tempdir");
    let draft = dir.path().join("greeter");
    write_buildable_draft(&draft, BUILDABLE_LIB);
    let env = Environment {
        provider: Some(Arc::new(MockProvider::new())),
        ..Environment::default()
    };
    let refused = fails(
        &env,
        &[
            "ai",
            "build",
            path(&draft),
            "--image",
            image,
            "--image-digest",
            &zeros,
        ],
        "",
    )
    .await;
    assert!(matches!(refused, Error::Config(_)), "{refused}");
    assert!(
        refused.to_string().contains("unexpected digest"),
        "{refused}"
    );
    assert!(!dir.path().join("greeter.wasm").exists());
    let sdk = sdk_dir();
    let refused = fails(
        &env,
        &[
            "ai",
            "qualify",
            "--sdk",
            path(&sdk),
            "--image",
            image,
            "--image-digest",
            &zeros,
        ],
        "",
    )
    .await;
    assert!(
        refused.to_string().contains("unexpected digest"),
        "{refused}"
    );

    // The image's own id is accepted: the build then goes on (and stops at the self-test,
    // which this image is not built for), instead of being refused for its digest.
    let id = Process::new("docker")
        .args(["image", "inspect", "--format", "{{.Id}}", image])
        .output()
        .expect("docker");
    let id = String::from_utf8(id.stdout)
        .expect("utf-8")
        .trim()
        .to_owned();
    let accepted = fails(
        &env,
        &[
            "ai",
            "build",
            path(&draft),
            "--image",
            image,
            "--image-digest",
            &id,
        ],
        "",
    )
    .await;
    assert!(
        !accepted.to_string().contains("unexpected digest"),
        "{accepted}"
    );
    assert!(accepted.to_string().contains("self-test"), "{accepted}");
}

/// Sixth review W3 on the command line: a ledger with entries beyond the head last exported is
/// not adopted when the key is set; `plugin list` warns, `plugin ledger-adopt` shows the
/// entries, refuses an incomplete decision and adopts with an explicit one, audited with the
/// hashes.
#[corlith_db::test]
async fn w3_ledger_adopt_lists_the_surplus_and_adopts_only_with_a_decision(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    let (key, public) = corlith_plugin::generate_keypair();
    let (_, other) = corlith_plugin::generate_keypair();
    env.settings.plugins.trusted_keys = vec![public];
    let file = signed_hello(dir.path(), &key, "0.1.0");
    ok(&env, &["plugin", "install", path(&file)], "").await;

    // Whoever holds the database credentials appends a chained pin for another key.
    let store = corlith_kernel::plugins::PluginStateTable::new(db.clone());
    let entries = corlith_plugin::PluginStateStore::ledger(&store)
        .await
        .expect("reads")
        .expect("a ledger");
    let tip = entries
        .last()
        .map(corlith_plugin::entry_hash)
        .expect("entries");
    let forged: corlith_plugin::LedgerEntry = serde_json::from_value(serde_json::json!({
        "kind": "pin", "id": "hello", "key": other, "version": "0.1.0",
        "reason": serde_json::to_value(corlith_plugin::PinReason::Approved).expect("reason"),
        "prev": tip, "seq": entries.len(),
    }))
    .expect("an entry");
    let hash = corlith_plugin::entry_hash(&forged);
    corlith_plugin::PluginStateStore::append_ledger(&store, &[forged])
        .await
        .expect("appended");

    env.settings.plugins.ledger_key = Some(corlith_core::settings::SecretText::new(
        "0707070707070707070707070707070707070707070707070707070707070707",
    ));
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(
        listed.contains("corlith plugin ledger-adopt"),
        "W3: plugin list does not point at the pending adoption: {listed}"
    );
    let shown = ok(&env, &["plugin", "ledger-adopt"], "").await;
    assert!(shown.contains(&hash) && shown.contains(&other), "{shown}");
    assert!(
        audited(&env, "plugin.ledger_key.adopt").await.is_empty(),
        "listing adopts nothing"
    );
    // A decision must name every entry, once.
    assert!(matches!(
        fails(
            &env,
            &["plugin", "ledger-adopt", "--accept", &"0".repeat(64)],
            ""
        )
        .await,
        Error::Conflict(_)
    ));
    let done = ok(&env, &["plugin", "ledger-adopt", "--reject", &hash], "").await;
    assert!(done.contains("Adopted the publisher ledger"), "{done}");
    let records = audited(&env, "plugin.ledger_key.adopt").await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].summary["rejected"], serde_json::json!([hash]));
    assert_eq!(records[0].actor_kind, "operator");
    // Once adopted there is nothing left to decide.
    assert!(matches!(
        fails(&env, &["plugin", "ledger-adopt", "--reject", &hash], "").await,
        Error::Conflict(_)
    ));
}

/// Seventh review X13 on the command line: every command builds the application, so while an
/// adoption waits each one opens the plugin manager; neither that nor a gated command (a key
/// revocation) may append an authenticated ledger entry, or `ledger-adopt` would be refused for
/// good. Once adopted, the plugin held meanwhile runs again with nothing to re-enable.
#[corlith_db::test]
async fn x13_commands_while_the_adoption_waits_keep_it_possible(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    let (key, public) = corlith_plugin::generate_keypair();
    let (_, other) = corlith_plugin::generate_keypair();
    let (_, revoked) = corlith_plugin::generate_keypair();
    env.settings.plugins.trusted_keys = vec![public];
    let file = signed_hello(dir.path(), &key, "0.1.0");
    ok(&env, &["plugin", "install", path(&file)], "").await;
    let reviewed = digest(&env, "hello").await;
    ok(
        &env,
        &[
            "plugin",
            "enable",
            "hello",
            "--grant-all-requested",
            "--reviewed",
            &reviewed,
        ],
        "",
    )
    .await;
    let store = corlith_kernel::plugins::PluginStateTable::new(db.clone());
    let entries = corlith_plugin::PluginStateStore::ledger(&store)
        .await
        .expect("reads")
        .expect("a ledger");
    let tip = entries
        .last()
        .map(corlith_plugin::entry_hash)
        .expect("entries");
    let forged: corlith_plugin::LedgerEntry = serde_json::from_value(serde_json::json!({
        "kind": "pin", "id": "hello", "key": other, "version": "0.1.0",
        "reason": serde_json::to_value(corlith_plugin::PinReason::Approved).expect("reason"),
        "prev": tip, "seq": entries.len(),
    }))
    .expect("an entry");
    let hash = corlith_plugin::entry_hash(&forged);
    corlith_plugin::PluginStateStore::append_ledger(&store, &[forged])
        .await
        .expect("appended");

    let key_hex = "0707070707070707070707070707070707070707070707070707070707070707";
    env.settings.plugins.ledger_key = Some(corlith_core::settings::SecretText::new(key_hex));
    ok(&env, &["plugin", "list"], "").await;
    ok(
        &env,
        &["plugin", "revoke-key", &revoked, "--reason", "incident"],
        "",
    )
    .await;
    let ledger_key = corlith_plugin::LedgerKey::from_hex(key_hex).expect("key");
    let entries = corlith_plugin::PluginStateStore::ledger(&store)
        .await
        .expect("reads")
        .expect("a ledger");
    assert!(
        entries.iter().all(|entry| !entry.authentic(&ledger_key)),
        "X13: a command appended an authenticated entry while the adoption waited"
    );
    let done = ok(&env, &["plugin", "ledger-adopt", "--reject", &hash], "").await;
    assert!(done.contains("Adopted the publisher ledger"), "{done}");
    let listed = ok(&env, &["plugin", "list"], "").await;
    assert!(!listed.contains("ledger-adopt"), "{listed}");
    let setup = env.setup().await.expect("builds");
    let plugins = setup.context().plugins.list().await.expect("list");
    assert!(
        plugins
            .iter()
            .all(|plugin| plugin.active && plugin.held.is_none()),
        "the plugin held while the adoption waited needs a manual re-enable: {plugins:?}"
    );
    assert!(
        setup
            .context()
            .plugins
            .revoked_keys()
            .await
            .expect("keys")
            .contains_key(&revoked)
    );
}

/// Thirty-second review Y4: `db check-file-uses` says whether this code's collection runs and
/// what an upgrade must do first; a site newer code recorded makes it fail, and this code's
/// backfill never lowers that mark (its collection keeps refusing).
#[corlith_db::test]
async fn the_file_uses_record_is_checked_against_this_code(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    let (result, out) = exec(&env, &["db", "record-file-uses"], "").await;
    result.expect("recorded");
    assert!(out.contains("Garbage collection may run"), "{out}");
    let (result, out) = exec(&env, &["db", "check-file-uses"], "").await;
    result.expect("checked");
    assert!(out.contains("garbage collection runs"), "{out}");
    assert!(out.contains("stop every instance"), "{out}");
    // Fifty-seventh review AX1: a text format changes, and the items are to be read again.
    let setup = env.setup().await.expect("setup");
    let stored = setup.context().text.format("rich").await.expect("stored");
    let mut format = stored.format().clone();
    format.policy.elements.remove("a");
    corlith_kernel::text::save_format(
        setup.context(),
        &corlith_kernel::governance::Actor::testing_operator(),
        format,
    )
    .await
    .expect("a format changed");
    let (result, out) = exec(&env, &["db", "check-file-uses"], "").await;
    result.expect("checked");
    assert!(out.contains("text formats have changed"), "{out}");
    assert!(!out.contains("garbage collection runs"), "{out}");
    exec(&env, &["db", "record-file-uses"], "")
        .await
        .0
        .expect("recorded");
    let (result, out) = exec(&env, &["db", "check-file-uses"], "").await;
    result.expect("checked");
    assert!(out.contains("garbage collection runs"), "{out}");
    // Fifty-ninth review AZ1: what was saved cannot be read as fast as it comes.
    let setup = env.setup().await.expect("setup");
    let media = setup
        .context()
        .kv
        .namespace(corlith_core::Identifier::new("media").expect("name"));
    let whole = media
        .get("file_uses_items")
        .await
        .expect("read")
        .expect("stored");
    let mut behind = whole.clone();
    let since = whole["since"].as_u64().expect("a time") - 25 * 3_600_000;
    behind["since"] = serde_json::json!(since);
    behind["late"] = serde_json::json!({
        "began": since,
        "after": { "at": null, "id": uuid::Uuid::nil() },
        "seen": { "count": 0, "ids": uuid::Uuid::nil() },
    });
    media
        .set("file_uses_items", &behind)
        .await
        .expect("a day behind");
    let (result, out) = exec(&env, &["db", "check-file-uses"], "").await;
    result.expect("checked");
    assert!(out.contains("has not been read in full"), "{out}");
    assert!(!out.contains("garbage collection runs"), "{out}");
    assert!(out.contains("none got to its end in its time"), "{out}");
    // Sixty-second review BC1: where a place cannot be read, that is the reason, and no other.
    media
        .set(
            "file_uses_unreadable",
            &serde_json::json!({ "total": 1, "listed": ["item 1"] }),
        )
        .await
        .expect("one fails");
    let (result, out) = exec(&env, &["db", "check-file-uses"], "").await;
    result.expect_err("a place cannot be read");
    assert!(
        out.contains("because a stored place cannot be read"),
        "{out}"
    );
    assert!(!out.contains("jobs.timeout_secs"), "{out}");
    exec(&env, &["db", "record-file-uses"], "")
        .await
        .0
        .expect("recorded");
    let (result, out) = exec(&env, &["db", "check-file-uses"], "").await;
    result.expect("checked");
    assert!(out.contains("garbage collection runs"), "{out}");
    // As if a newer release had recorded the site.
    let newer = corlith_kernel::file_uses::USES_VERSION + 1;
    let setup = env.setup().await.expect("setup");
    setup
        .context()
        .kv
        .namespace(corlith_core::Identifier::new("media").expect("name"))
        .set("file_uses_recorded", &serde_json::Value::from(newer))
        .await
        .expect("marked");
    let (result, out) = exec(&env, &["db", "check-file-uses"], "").await;
    assert!(result.is_err(), "an older binary is reported: {out}");
    assert!(out.contains("This binary collects nothing"), "{out}");
    // Fifty-ninth review AZ9: nor does recording promise a collection this binary does not make.
    let (result, out) = exec(&env, &["db", "record-file-uses"], "").await;
    result.expect("recorded");
    assert!(!out.contains("Garbage collection may run"), "{out}");
    assert!(out.contains("still collects nothing"), "{out}");
    assert_eq!(
        corlith_kernel::file_uses::recorded_version(setup.context())
            .await
            .expect("read"),
        newer,
        "the mark newer code set was lowered"
    );
    // Thirty-third review Z13: the recovery after a rollback, only when confirmed.
    let (result, _) = exec(&env, &["db", "record-file-uses", "--as-this-version"], "").await;
    assert!(
        matches!(result, Err(corlith_core::Error::Validation(_))),
        "{result:?}"
    );
    assert_eq!(
        corlith_kernel::file_uses::recorded_version(setup.context())
            .await
            .expect("read"),
        newer
    );
    let (result, out) = exec(
        &env,
        &["db", "record-file-uses", "--as-this-version", "--yes"],
        "",
    )
    .await;
    result.expect("marked for this code");
    assert!(out.contains("Files only newer code knew"), "{out}");
    assert_eq!(
        corlith_kernel::file_uses::recorded_version(setup.context())
            .await
            .expect("read"),
        corlith_kernel::file_uses::USES_VERSION
    );
    // Thirty-fourth review AA10: audited, as the operator, like `db site-key-reset`.
    let marks = corlith_kernel::governance::audit_log(
        setup.context(),
        &corlith_kernel::governance::AuditQuery {
            action: Some(corlith_kernel::governance::FILE_USES_MARK.name().to_owned()),
            limit: 10,
            ..corlith_kernel::governance::AuditQuery::default()
        },
    )
    .await
    .expect("audit")
    .entries;
    assert_eq!(marks.len(), 1, "the recovery is audited");
    assert_eq!(
        marks[0].summary["previous"],
        serde_json::Value::from(newer),
        "{}",
        marks[0].summary
    );
    let (result, out) = exec(&env, &["db", "check-file-uses"], "").await;
    result.expect("checked");
    assert!(out.contains("garbage collection runs"), "{out}");
    // Thirty-fifth review AB8: what is outstanding of the hold protocol, for a rollback.
    assert!(
        out.contains(
            "outstanding: 0 hold(s) of writes, 0 removal(s) not settled, 0 upload(s) not stored \
             (an earlier release may be started)"
        ),
        "{out}"
    );
    // Thirty-third review Z2: a removal storage keeps refusing is listed, and fails the check.
    let file = uuid::Uuid::now_v7();
    setup
        .context()
        .db
        .execute(
            &corlith_db::sea_query::Query::insert()
                .into_table("file_removals")
                .columns([
                    "backend",
                    "storage_key",
                    "file_id",
                    "cause",
                    "attempts",
                    "requested_at",
                    "next_attempt_at",
                ])
                .values_panic([
                    "local".into(),
                    "files/stuck".into(),
                    file.into(),
                    "purge".into(),
                    7_i32.into(),
                    corlith_db::Timestamp::saturating(
                        chrono::Utc::now() - chrono::TimeDelta::hours(2),
                    )
                    .into(),
                    corlith_db::Timestamp::now().into(),
                ])
                .to_owned(),
        )
        .await
        .expect("a stuck removal");
    let (result, out) = exec(&env, &["db", "check-file-uses"], "").await;
    assert!(result.is_err(), "{out}");
    assert!(
        out.contains(&format!("files/stuck of file {file} (purge, 7 attempt(s)")),
        "{out}"
    );
    assert!(
        out.contains("1 removal(s) not settled")
            && out.contains("wait for zero before rolling back"),
        "{out}"
    );
}

/// The record of a content save: `audit verify --content` checks every item's chain of
/// revisions as well as the audit log's, and fails, naming the item and the revision, when a
/// revision was changed — which nothing in the database prevents (`entity_revisions` has no
/// append-only guard).
#[corlith_db::test]
async fn audit_verify_content_detects_a_changed_revision(db: Db) {
    use corlith_core::Identifier;
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path());
    ok(&env, &["migrate"], "").await;
    let setup = env.setup().await.expect("setup");
    let ctx = setup.context();
    let name = |value: &str| Identifier::new(value).expect("identifier");
    ctx.entity_access
        .create_subtype(
            &corlith_kernel::governance::Actor::testing_operator(),
            corlith_entity::Subtype::new(name("content"), name("memo"), "Memo"),
        )
        .await
        .expect("subtype");
    let operator = corlith_auth::Principal {
        is_admin: true,
        ..corlith_auth::Principal::default()
    };
    let edit = |title: &str| corlith_kernel::EntityEdit {
        title: title.to_owned(),
        published: false,
        fields: serde_json::Map::new(),
    };
    let item = ctx
        .entity_access
        .create(&operator, name("content"), name("memo"), edit("Minutes"))
        .await
        .expect("created");
    ctx.entity_access
        .update(
            &operator,
            item.id,
            item.revision_id,
            edit("Minutes, revised"),
        )
        .await
        .expect("saved");
    let out = ok(&env, &["audit", "verify", "--content"], "").await;
    assert!(out.contains("Content history intact"), "{out}");
    attack_sql(
        &db,
        "UPDATE entity_revisions SET title = 'Nothing was decided' WHERE title = 'Minutes'",
    )
    .await
    .expect("rewritten");
    let (result, out) = exec(&env, &["audit", "verify", "--content"], "").await;
    let error = result.expect_err("a changed revision");
    assert!(error.to_string().contains("tampered"), "{error}");
    assert!(
        out.contains(&format!("item {}", item.id)) && out.contains("changed after it was written"),
        "{out}"
    );
    // Without `--content`, the audit log alone is checked, as before.
    ok(&env, &["audit", "verify"], "").await;
}
