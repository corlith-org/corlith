//! The publisher ledger of the kernel's plugin store (review T2 / N2(d)): pins and key
//! revocations live in their own insert-only table, apart from the `plugin_state` row, so
//! deleting or resetting that row resets no pin, and a different publisher's package
//! cannot take over a plugin id after a restart. A missing ledger while plugin files or
//! plugin state exist is tampering: everything goes to review, and security-critical
//! plugins keep their denying stubs.

use std::path::Path;

use corlith_core::Identifier;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_kernel::plugins::PluginStateTable;
use corlith_kernel::{App, AppBuilder};
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Capability, Package, PluginStateStore, PluginStatus, generate_keypair};
use ed25519_dalek::SigningKey;

struct Keys {
    a: SigningKey,
    a_public: String,
    b: SigningKey,
    b_public: String,
}

fn keys() -> Keys {
    let (a, a_public) = generate_keypair();
    let (b, b_public) = generate_keypair();
    Keys {
        a,
        a_public,
        b,
        b_public,
    }
}

fn hello(version: &str, key: &SigningKey) -> Vec<u8> {
    let manifest = std::fs::read_to_string(examples_dir().join("hello/plugin.toml"))
        .expect("manifest")
        .replace("version = \"0.1.0\"", &format!("version = \"{version}\""));
    let component = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

fn hello_id() -> Identifier {
    Identifier::new("hello").expect("id")
}

async fn instance(db: Db, dir: &Path, keys: &Keys) -> App {
    let trusted = vec![keys.a_public.clone(), keys.b_public.clone()];
    AppBuilder::testing(db)
        .plugins_dir(dir)
        .plugin_watch(None)
        .settings(move |settings| settings.plugins.trusted_keys = trusted)
        .build()
        .await
        .expect("builds")
}

async fn install_enabled(app: &App, package: &[u8]) {
    let ctx = app.context();
    corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        package,
    )
    .await
    .expect("installed");
    let review = ctx.plugins.review(&hello_id()).await.expect("review");
    let granted: std::collections::BTreeSet<Capability> = ["log", "kv"]
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect();
    corlith_kernel::governance::plugins::enable(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &hello_id(),
        granted,
        &review.consent_sha256,
        &[],
    )
    .await
    .expect("enabled");
}

/// What the attacker does to the plugin state row.
#[derive(Debug, Clone, Copy)]
enum Tamper {
    Delete,
    Reset,
}

async fn tamper(db: &Db, how: Tamper) {
    match how {
        Tamper::Delete => {
            db.execute(&Query::delete().from_table("plugin_state").to_owned())
                .await
                .expect("the attacker deletes the state row");
        }
        Tamper::Reset => {
            db.execute(
                &Query::update()
                    .table("plugin_state")
                    .value("state", serde_json::json!({}))
                    .value("revision", Expr::col("revision").add(1))
                    .to_owned(),
            )
            .await
            .expect("the attacker resets the state row");
        }
    }
}

#[corlith_db::test]
async fn t2_deleting_or_resetting_the_plugin_state_never_resets_a_pin(db: Db) {
    for how in [Tamper::Delete, Tamper::Reset] {
        // One database per round would be cleaner, but the pins of the first round are
        // exactly what must survive: each round uses its own plugin directory and id.
        let keys = keys();
        let dir = tempfile::tempdir().expect("dir");
        let app = instance(db.clone(), dir.path(), &keys).await;
        install_enabled(&app, &hello("0.1.0", &keys.a)).await;
        drop(app);

        tamper(&db, how).await;

        // Restart: the ledger replays the pin, so publisher B's package for the same id
        // is a publisher change that needs review, never a fresh install.
        let app = instance(db.clone(), dir.path(), &keys).await;
        let ctx = app.context();
        let squat = corlith_kernel::governance::plugins::install(
            ctx,
            &corlith_kernel::governance::Actor::testing_operator(),
            &hello("9.0.0", &keys.b),
        )
        .await
        .expect("installs, for review");
        assert!(
            squat.publisher_change.is_some(),
            "{how:?}: the pin was reset with the state row: {squat:?}"
        );
        assert_eq!(
            squat.status,
            PluginStatus::NeedsReview,
            "{how:?}: {squat:?}"
        );
        let listed = ctx.plugins.list().await.expect("list");
        assert!(
            listed
                .iter()
                .all(|plugin| !(plugin.id == hello_id() && plugin.active)),
            "{how:?}: publisher B's package runs: {listed:?}"
        );
        drop(app);
        // Clean slate for the next round: uninstall through a fresh instance is not
        // possible without the record, so clear the state row (the ledger stays).
        tamper(&db, Tamper::Delete).await;
    }
}

#[corlith_db::test]
async fn the_ledger_table_refuses_updates_and_deletes(db: Db) {
    let keys = keys();
    let dir = tempfile::tempdir().expect("dir");
    let app = instance(db.clone(), dir.path(), &keys).await;
    install_enabled(&app, &hello("0.1.0", &keys.a)).await;
    let store = PluginStateTable::new(db.clone());
    let before = store
        .ledger()
        .await
        .expect("reads")
        .expect("the kernel keeps a separate ledger");
    assert!(!before.is_empty(), "the pin was recorded");

    let deleted = db
        .execute(&Query::delete().from_table("plugin_ledger").to_owned())
        .await;
    assert!(deleted.is_err(), "ledger rows were deleted: {deleted:?}");
    let updated = db
        .execute(
            &Query::update()
                .table("plugin_ledger")
                .value(
                    "entry",
                    serde_json::json!({"kind": "revocation", "key": "x", "reason": "y"}),
                )
                .to_owned(),
        )
        .await;
    assert!(updated.is_err(), "ledger rows were rewritten: {updated:?}");
    assert_eq!(
        store.ledger().await.expect("reads").expect("separate"),
        before,
        "the ledger is unchanged"
    );
    drop(app);
}

#[corlith_db::test]
async fn an_empty_ledger_beside_plugin_state_is_tampering(db: Db) {
    let keys = keys();
    let dir = tempfile::tempdir().expect("dir");
    let app = instance(db.clone(), dir.path(), &keys).await;
    install_enabled(&app, &hello("0.1.0", &keys.a)).await;
    let state = PluginStateTable::new(db.clone())
        .peek()
        .await
        .expect("state");
    drop(app);

    // The same plugin files and state on a database whose ledger is empty (restored
    // without it, or the table recreated).
    let fresh = corlith_db::testing::TestDatabase::create(
        &corlith_db::testing::test_database_url().expect("url"),
    )
    .await
    .expect("a second database");
    let other = fresh.db();
    let seeded = instance(other.clone(), dir.path(), &keys).await;
    drop(seeded);
    let store = PluginStateTable::new(other.clone());
    store.load().await.expect("load");
    let mut stripped = state.clone();
    stripped.publishers.clear();
    stripped.revoked_keys.clear();
    store.save(&stripped).await.expect("saves");

    let app = instance(other.clone(), dir.path(), &keys).await;
    let listed = app.context().plugins.list().await.expect("list");
    let hello = listed
        .iter()
        .find(|plugin| plugin.id == hello_id())
        .expect("listed");
    assert!(!hello.active, "a plugin without a ledger ran: {hello:?}");
    assert_eq!(hello.status, PluginStatus::NeedsReview, "{hello:?}");
    assert!(
        hello
            .review_reasons
            .iter()
            // Caught by the anchored ledger head (outside the database) or by the empty ledger.
            .any(|reason| reason.contains("tamper")),
        "{hello:?}"
    );
    drop(app);
    fresh.drop_database().await.expect("drops");
}

/// Rust sources under `dir`, recursively.
fn sources(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("source dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            sources(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// Tripwire: the only statements that name the ledger table are the store's read
/// (`from(LEDGER_TABLE)`), its insert (`into_table(LEDGER_TABLE)`) and the schema. No
/// update, delete, truncate or drop of it exists anywhere in the workspace sources.
#[test]
fn only_inserts_reach_the_ledger() {
    let root =
        std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).expect("root");
    let mut files = Vec::new();
    for dir in ["crates", "xtask/src"] {
        sources(&root.join(dir), &mut files);
    }
    let mut uses = Vec::new();
    for file in &files {
        if file.components().any(|part| part.as_os_str() == "tests") {
            continue;
        }
        let source = std::fs::read_to_string(file).expect("source");
        for (number, line) in source.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            let kernel = file
                .components()
                .any(|part| part.as_os_str() == "corlith-kernel");
            if (kernel && code.contains("LEDGER_TABLE"))
                || code.to_ascii_lowercase().contains("plugin_ledger")
            {
                uses.push((file.clone(), number + 1, code.trim().to_owned()));
            }
        }
    }
    let allowed = |code: &str| {
        code.starts_with("pub const LEDGER_TABLE: &str = \"plugin_ledger\";")
            || code.contains(".from(LEDGER_TABLE)")
            || code.contains(".into_table(LEDGER_TABLE)")
            || code.contains("Table::new(crate::plugins::LEDGER_TABLE)")
            || code == "Step::CreateTable(PLUGIN_LEDGER),"
            // Named, never written: the guarded handle's and the runtime role's lists.
            || code == "crate::plugins::LEDGER_TABLE,"
            // Named, never written: the classification of every stored column by whether it
            // can name a file (`file_uses::PLACES`).
            || code.starts_with("(\"plugin_ledger\", \"entry\", Place::NotAUse(")
            || code.starts_with("pub const APPEND_ONLY: &[&str] =")
            // The schema's own guards: the triggers that refuse updates and deletes.
            || (code.contains("plugin_ledger")
                && (code.contains("CREATE TRIGGER")
                    || code.contains("CREATE FUNCTION")
                    || code.contains("append-only")
                    || code.contains("ON plugin_ledger")
                    || code.contains("\"0003_plugin_ledger\"")
                    || code.contains("plugin_ledger_seq_positive")
                    || code.contains("plugin_ledger_append_only()")))
    };
    // A restore puts the whole ledger back, in tables it has just made: the one other writer. It
    // goes by the list of all tables, where the ledger stands once.
    let restored = |file: &Path, code: &str| {
        file.ends_with("corlith-backup/src/tables.rs") && code == "\"plugin_ledger\","
    };
    let classified = uses.iter().filter(|(file, _, code)| restored(file, code));
    assert_eq!(classified.count(), 1, "{uses:#?}");
    let unexpected: Vec<_> = uses
        .iter()
        .filter(|(file, _, code)| !allowed(code) && !restored(file, code))
        .collect();
    assert!(
        unexpected.is_empty(),
        "statements other than the store's read and insert name the ledger: {unexpected:#?}"
    );
    assert!(
        uses.iter()
            .any(|(_, _, code)| code.contains(".into_table(LEDGER_TABLE)")),
        "the insert was not found: {uses:#?}"
    );
    for (_, _, code) in uses
        .iter()
        .filter(|(_, _, code)| !code.contains("CREATE TRIGGER"))
    {
        let upper = code.to_ascii_uppercase();
        for verb in [
            "UPDATE PLUGIN_LEDGER",
            "DELETE FROM PLUGIN_LEDGER",
            "TRUNCATE",
            "DROP TABLE",
        ] {
            assert!(!upper.contains(verb), "{code}");
        }
    }
}
