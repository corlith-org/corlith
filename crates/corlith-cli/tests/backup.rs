//! `corlith backup create|verify|show|sanitise` and `corlith restore`: everything a site has
//! comes back, in any of the databases; a copy without personal data has none; and nobody adds a
//! table without saying what it is to either. Archives made to do harm are tested beside the
//! format (`corlith-backup`, `hostile.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use clap::Parser;
use corlith_backup::tables::{TABLES, Table, Treat};
use corlith_backup::{Archive, Ledger, Options, Site};
use corlith_cli::{Cli, Environment, Io};
use corlith_core::settings::SecretText;
use corlith_core::{Error, Identifier, Result, Settings};
use corlith_db::schema::{Migration, Type};
use corlith_db::testing::{TestDatabase, test_database_url};
use corlith_db::transfer::{self, Cell, Row, TableShape};
use corlith_db::{Db, Timestamp};
use corlith_entity::{EntityData, NewEntity, RevisionMeta};
use corlith_kernel::governance::audit::verify_audit_chain;
use serde_json::json;
use uuid::Uuid;

const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

fn environment(db: &Db, dir: &Path) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.storage.files_dir = dir.join("files");
    settings.assets.build_dir = dir.join("build");
    settings.backup.key = Some(SecretText::new(KEY));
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
    let mut input = "correct horse battery staple\n".as_bytes();
    let mut io = Io {
        out: &mut out,
        input: &mut input,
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

async fn fails(env: &Environment, args: &[&str]) -> Error {
    exec(env, args).await.0.expect_err("must fail")
}

fn migrations() -> Vec<Migration> {
    Environment::default()
        .builder()
        .migrations()
        .expect("migrations")
}

fn shape(name: &str) -> TableShape {
    transfer::tables(&migrations())
        .expect("tables")
        .into_iter()
        .find(|shape| shape.name == name)
        .expect(name)
}

/// Every row of every table a backup carries, sorted.
async fn everything(db: &Db) -> BTreeMap<&'static str, Vec<String>> {
    let mut all = BTreeMap::new();
    let mut tx = db.begin_snapshot().await.expect("begins");
    for shape in transfer::tables(&migrations()).expect("tables") {
        if matches!(class(shape.name), Some(Table::Anew(_))) {
            continue;
        }
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let (read, mut rows) = tokio::join!(tx.stream_rows(&shape, sender), async {
            let mut rows = Vec::new();
            while let Some(batch) = receiver.recv().await {
                rows.extend(batch.iter().map(|row| format!("{row:?}")));
            }
            rows
        });
        read.expect("reads");
        rows.sort();
        all.insert(shape.name, rows);
    }
    tx.rollback().await.expect("ends");
    all
}

fn class(table: &str) -> Option<Table> {
    TABLES
        .iter()
        .find(|(name, _)| *name == table)
        .map(|(_, class)| *class)
}

async fn insert(db: &Db, table: &str, values: &[(&str, Cell)]) {
    let shape = shape(table);
    let row = row(&shape, 0, values);
    let mut tx = db.begin().await.expect("begins");
    tx.insert_rows(&shape, vec![row]).await.expect(table);
    tx.commit().await.expect("commits");
}

fn text(value: &str) -> Cell {
    Cell::Text(value.to_owned())
}

/// A value the database accepts in a column it checks.
fn checked(table: &str, column: &str, kind: usize) -> Option<Cell> {
    let one_of = |values: [&str; 2]| Some(text(values[kind]));
    match (table, column) {
        ("users", "status") => one_of(["active", "blocked"]),
        ("jobs", "state") => one_of(["pending", "succeeded"]),
        ("jobs", "attempts" | "max_attempts") => Some(Cell::Int(3)),
        ("publication_schedule", "action") => one_of(["publish", "unpublish"]),
        ("publication_schedule", "state") => one_of(["pending", "done"]),
        ("mail_suppressions", "reason") => one_of(["bounce", "manual"]),
        ("files", "status") => one_of(["temporary", "permanent"]),
        ("files", "visibility") => one_of(["public", "private"]),
        ("files", "size") => Some(Cell::BigInt(kind as i64)),
        ("file_removals", "cause") => one_of(["purge", "delete"]),
        ("path_redirects", "target_kind") => one_of(["path", "url"]),
        ("path_redirects", "status") => Some(Cell::Int([301, 308][kind])),
        ("path_follow_ups", "kind") => one_of(["follow", "evict"]),
        ("plugin_state", "id") => Some(Cell::Int(1)),
        ("plugin_state", "revision") => Some(Cell::BigInt(i64::MAX)),
        ("plugin_ledger", "seq") => Some(Cell::BigInt(kind as i64 + 1)),
        _ => None,
    }
}

/// A row with a value of its type in every column; the second kind has none where it may.
fn row(shape: &TableShape, kind: usize, values: &[(&str, Cell)]) -> Row {
    let cell = |column: &corlith_db::schema::Column| match column.ty {
        _ if kind == 1 && column.nullable => Cell::Null,
        Type::Uuid => Cell::Uuid(Uuid::new_v4()),
        Type::Text { max } => {
            let len = max.map_or(5000, |max| max as usize);
            let text = format!("{kind}é漢😀 'q' \"d\" \\ % {}", Uuid::new_v4());
            Cell::Text(text.chars().rev().cycle().take(len.min(5000)).collect())
        }
        Type::Bool => Cell::Bool(kind == 0),
        Type::Int => Cell::Int(if kind == 0 { i32::MIN + 1 } else { 7 }),
        Type::BigInt => Cell::BigInt(if kind == 0 { i64::MIN + 1 } else { i64::MAX }),
        Type::Json => Cell::Json(json!({
            "text": "é漢😀 \"d\" \\", "list": [1, -2, 1.5, true, null, {"deep": {}}], "": "",
        })),
        Type::Timestamp => {
            let text = ["1970-01-01T00:00:00.000001Z", "2038-01-19T03:14:08.999999Z"][kind];
            let at: chrono::DateTime<chrono::Utc> = text.parse().expect("a time");
            Cell::Timestamp(Timestamp::from_datetime(at).expect("in range"))
        }
    };
    shape
        .columns
        .iter()
        .map(|column| {
            let given = values.iter().find(|(name, _)| *name == column.name);
            given
                .map(|(_, cell)| cell.clone())
                .or_else(|| checked(shape.name, column.name, kind))
                .unwrap_or_else(|| cell(column))
        })
        .collect()
}

#[test]
fn every_table_and_column_is_classified() {
    let shapes = transfer::tables(&migrations()).expect("tables");
    let there: BTreeSet<&str> = shapes.iter().map(|shape| shape.name).collect();
    let listed: BTreeSet<&str> = TABLES.iter().map(|(name, _)| *name).collect();
    assert_eq!(listed.len(), TABLES.len(), "a table is listed twice");
    let missing: Vec<_> = there.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "say in crates/corlith-backup/src/tables.rs what these tables are to a backup and to a \
         copy without personal data: {missing:?}"
    );
    let gone: Vec<_> = listed.difference(&there).collect();
    assert!(gone.is_empty(), "no such tables: {gone:?}");
    for shape in &shapes {
        let Some(Table::Copied(columns)) = class(shape.name) else {
            continue;
        };
        let listed: Vec<_> = columns.iter().map(|(name, _)| *name).collect();
        let there: Vec<_> = shape.columns.iter().map(|column| column.name).collect();
        assert_eq!(
            listed, there,
            "say in crates/corlith-backup/src/tables.rs what becomes of each column of {}",
            shape.name
        );
        for (column, (name, treat)) in shape.columns.iter().zip(columns) {
            let is_text = matches!(column.ty, Type::Text { .. });
            let fits = match treat {
                Treat::Keep | Treat::Blank => true,
                Treat::Addresses => is_text || column.ty == Type::Json,
                Treat::AccountName | Treat::AccountAddress | Treat::AgentName | Treat::Password => {
                    is_text
                }
            };
            assert!(fits, "{}.{name} cannot be treated so", shape.name);
        }
    }
    for (name, class) in TABLES {
        if let Table::Anew(why) | Table::Emptied(why) | Table::Unneeded(why) = class {
            assert!(why.split_whitespace().count() >= 3, "{name}: say why");
        }
    }
}

/// Two rows in every table, with values at the edges of every type, go from the database under
/// test through SQLite back into another one of its kind, and are the same.
#[corlith_db::test]
async fn every_table_goes_from_one_database_into_another(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let migrations = migrations();
    db.apply(&migrations).await.expect("applies");
    let ids = [Uuid::new_v4(), Uuid::new_v4()];
    let key = |id: Uuid| format!("files/{}/{}", &id.simple().to_string()[..2], id.simple());
    let mut tx = db.begin().await.expect("begins");
    for shape in transfer::tables(&migrations).expect("tables") {
        // One row each, put there by its migration.
        let single = [
            "governance_lock",
            "decision_epoch",
            "path_write_lock",
            "cache_state",
        ];
        if single.contains(&shape.name) {
            continue;
        }
        let mut rows = Vec::new();
        for (kind, id) in ids.into_iter().enumerate() {
            let role = ["administrator", "authenticated"][kind];
            let mut values = vec![
                ("user_id", Cell::Uuid(id)),
                ("role", text(role)),
                ("file_id", Cell::Uuid(id)),
                ("entity_id", Cell::Uuid(id)),
                ("source_id", Cell::Uuid(id)),
                ("token_id", Cell::Uuid(id)),
                ("owner_id", Cell::Uuid(id)),
                ("agent_id", Cell::Uuid(id)),
                ("backend", text("local")),
                ("storage_key", text(&key(id))),
                ("stored", Cell::Bool(true)),
            ];
            if matches!(shape.columns[0].ty, Type::Uuid) {
                values.push(("id", Cell::Uuid(id)));
            }
            rows.push(row(&shape, kind, &values));
        }
        if shape.name == "plugin_state" {
            // It has one row.
            rows.truncate(1);
        }
        tx.insert_rows(&shape, rows).await.expect(shape.name);
    }
    tx.commit().await.expect("commits");
    let before = everything(&db).await;
    assert!(before.values().all(|rows| !rows.is_empty()));

    let place = |name: &str| dir.path().join(name);
    let files = place("first").join("files");
    let file = files.join(key(ids[0]));
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("made");
    // More than one frame and one chunk; the other file and both uploads are missing.
    let contents: Vec<u8> = (0..700_000_u32).flat_map(u32::to_le_bytes).collect();
    std::fs::write(&file, &contents).expect("written");
    let package = place("first").join("plugins/events/1.0.0/assets");
    std::fs::create_dir_all(&package).expect("made");
    std::fs::write(package.join("a.js"), "1").expect("written");
    let plugins = place("first").join("plugins");
    std::fs::write(plugins.join(".ledger-key"), "secret").expect("written");
    std::fs::write(
        plugins.join(".revoked-keys"),
        format!("{}\told\n", "a".repeat(64)),
    )
    .expect("written");

    let sqlite = TestDatabase::create("sqlite::memory:").await.expect("made");
    let same = TestDatabase::create(&test_database_url().expect("a URL"))
        .await
        .expect("made");
    let options = Options {
        keep_api_tokens: true,
        keep_jobs: true,
        ..Options::default()
    };
    let mut from = (db.clone(), place("first"));
    for (to, name) in [(sqlite.db(), "second"), (same.db(), "third")] {
        let environments = [
            environment(&from.0, &from.1),
            environment(&to, &place(name)),
        ];
        let site = |number: usize, db| Site {
            settings: &environments[number].settings,
            db,
            migrations: &migrations,
        };
        let path = dir.path().join(format!("{name}.backup"));
        let made = corlith_backup::create(&site(0, &from.0), &path, None)
            .await
            .expect("backs up");
        assert_eq!(made.manifest.files.count, 1);
        assert_eq!(made.manifest.missing_files, 3);
        assert_eq!(made.manifest.unknown_tables, Vec::<String>::new());
        let mut archive = Archive::open(&path, None, false).expect("opens");
        let done = corlith_backup::restore(&site(1, &to), &mut archive, &options)
            .await
            .expect("restores");
        assert!(!done.replaced && done.unfinished.is_empty(), "{done:?}");
        let ledger_key = place(name).join("plugins/.ledger-key");
        assert_eq!(done.ledger, Ledger::KeyMade(ledger_key.clone()));
        let after = everything(&to).await;
        for (table, rows) in &before {
            assert_eq!(rows, &after[table], "{table} in {name}");
        }
        for table in ["user_tokens", "login_attempts", "cache_entries"] {
            assert_eq!(count(&to, table).await, 0, "{table} is never in a backup");
        }
        let there = place(name);
        assert!(std::fs::read(there.join("files").join(key(ids[0]))).expect("there") == contents);
        assert!(there.join("plugins/events/1.0.0/assets/a.js").exists());
        assert!(there.join("plugins/.revoked-keys").exists());
        assert_ne!(
            std::fs::read_to_string(ledger_key).expect("there"),
            "secret",
            "never in a backup"
        );
        from = (to, there);
    }
    sqlite.drop_database().await.expect("dropped");
    drop(from);
    same.drop_database().await.expect("dropped");
}

/// What came since the first public release (0.2.0 of 2026-12-23) and was public before the rest.
const SECOND: [&str; 3] = ["0003_agents", "0009_revision_agent", "0011_imports"];
/// What came with the approval inbox.
const INBOX: [&str; 2] = ["0010_revision_approval", "0012_approvals"];
/// What another line of work brought beside them.
const BESIDE: [&str; 2] = ["0017_short_links", "0018_site_rules"];

/// A site as the first public release left it takes what came since, from lines of work that were
/// brought together afterwards, and ends as a new site does.
#[corlith_db::test]
async fn a_site_of_the_first_release_is_brought_up_to_date(db: Db) {
    brought_up_to_date(db, &[&SECOND[..], &INBOX, &BESIDE].concat()).await;
}

/// The same of a site that has the agents and imports.
#[corlith_db::test]
async fn a_site_with_agents_is_brought_up_to_date(db: Db) {
    brought_up_to_date(db, &[INBOX, BESIDE].concat()).await;
}

/// The same of a site that has the approval inbox.
#[corlith_db::test]
async fn a_site_with_the_approval_inbox_is_brought_up_to_date(db: Db) {
    brought_up_to_date(db, &BESIDE).await;
}

/// Bring the empty database `db` to the state before the migrations `since`, and from there up to
/// date.
async fn brought_up_to_date(db: Db, since: &[&str]) {
    let all = migrations();
    let (new, then): (Vec<Migration>, Vec<Migration>) = all
        .iter()
        .copied()
        .partition(|migration| since.contains(&migration.name));
    assert_eq!(new.len(), since.len(), "{new:?}");
    db.apply(&then).await.expect("the earlier version");
    // An older revision has neither an agent nor an approval.
    let tables = transfer::tables(&then).expect("tables");
    let id = Uuid::new_v4();
    let mut tx = db.begin().await.expect("begins");
    for (name, key) in [("entities", "id"), ("entity_revisions", "entity_id")] {
        let shape = tables.iter().find(|shape| shape.name == name).expect(name);
        let mut kept = row(shape, 0, &[(key, Cell::Uuid(id))]);
        for column in ["actor_agent", "actor_approval"] {
            if let Some(at) = shape.index_of(column) {
                kept[at] = Cell::Null;
            }
        }
        tx.insert_rows(shape, vec![kept]).await.expect(name);
    }
    tx.commit().await.expect("commits");

    let applied = db.apply(&all).await.expect("applies");
    assert_eq!(applied.len(), since.len(), "{applied:?}");
    assert!(db.apply(&all).await.expect("again").is_empty());
    for column in ["actor_agent", "actor_approval"] {
        assert_eq!(
            only(&db, "entity_revisions", column).await,
            Cell::Null,
            "{column}"
        );
    }
    let there = everything(&db).await;
    for table in [
        "agents",
        "import_runs",
        "approval_requests",
        "plugin_short_links",
        "plugin_site_rules",
    ] {
        assert!(there[table].is_empty(), "{table}");
    }
}

/// A small site with people in it.
struct Lived {
    article: Uuid,
    public: Uuid,
}

async fn live(env: &Environment, db: &Db, dir: &Path) -> Lived {
    ok(
        env,
        &[
            "user",
            "create",
            "ann",
            "ann@people.example",
            "--role",
            "administrator",
            "--password-stdin",
        ],
    )
    .await;
    let setup = env.setup().await.expect("opens");
    let ctx = setup.context();
    let name = |name: &str| Identifier::new(name).expect("a name");
    let data = EntityData {
        title: "Write to ann@people.example".to_owned(),
        status: true,
        ..EntityData::default()
    };
    let article = ctx
        .entities
        .create(
            NewEntity::new(name("content"), name("article"), data),
            RevisionMeta::new(None, "asked by bob@people.example"),
        )
        .await
        .expect("created")
        .id;
    let ann: (Uuid,) = db
        .fetch_one(
            &corlith_db::sea_query::Query::select()
                .column("id")
                .from("users")
                .to_owned(),
        )
        .await
        .expect("ann");
    let agent = [
        ("id", Cell::Uuid(Uuid::new_v4())),
        ("name", text("bobby-helper")),
        ("owner_id", Cell::Uuid(ann.0)),
        ("calls_per_minute", Cell::BigInt(1)),
        ("changes_per_day", Cell::BigInt(1)),
        ("tokens_per_day", Cell::BigInt(1)),
        ("created_by", Cell::Uuid(ann.0)),
    ];
    insert(db, "agents", &agent).await;
    let [public, private] = [("public", true), ("private", false)].map(|(name, public)| {
        let id = Uuid::new_v4();
        (id, name, public)
    });
    for (id, name, _) in [public, private] {
        let key = format!("files/aa/{}", id.simple());
        let path = dir.join("files").join(&key);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("made");
        std::fs::write(&path, format!("contents of a {name} file")).expect("written");
        let values = [
            ("id", Cell::Uuid(id)),
            ("backend", text("local")),
            ("storage_key", text(&key)),
            ("filename", text(&format!("{name}-of-ann.txt"))),
            ("mime", text("text/plain")),
            ("visibility", text(name)),
            ("status", text("permanent")),
            ("owner_id", Cell::Uuid(ann.0)),
            ("size", Cell::BigInt(26)),
        ];
        insert(db, "files", &values).await;
        let values = [
            ("file_id", Cell::Uuid(id)),
            ("entity_id", Cell::Uuid(article)),
            ("entity_type", text("content")),
            ("field_name", text("pictures")),
            ("introduced_by", Cell::Null),
        ];
        insert(db, "file_references", &values).await;
    }
    let values = [
        ("user_id", Cell::Uuid(ann.0)),
        ("name", text("script of ann")),
        ("scopes", Cell::Null),
        ("revoked_at", Cell::Null),
        ("revoked_by", Cell::Null),
        ("parent_id", Cell::Null),
    ];
    insert(db, "api_tokens", &values).await;
    let values = [
        ("account_id", Cell::Uuid(ann.0)),
        ("agent_id", Cell::Null),
        ("tool", text("content.delete")),
        ("state", text("waiting")),
        ("ended_at", Cell::Null),
        ("decided_by", Cell::Null),
        ("note", Cell::Null),
        ("logged", Cell::Bool(false)),
    ];
    insert(db, "approval_requests", &values).await;
    let values = [
        ("state", text("pending")),
        ("queue", text("nobody")),
        ("job_type", text("nobody.job")),
        ("finished_at", Cell::Null),
        ("payload", Cell::Json(json!({"to": "bob@people.example"}))),
        ("sensitive", Cell::Bool(true)),
    ];
    insert(db, "jobs", &values).await;
    let values = [
        ("plugin", text("members")),
        ("value", text("{\"name\":\"Bob of the members\"}")),
    ];
    insert(db, "plugin_records", &values).await;
    for (name, data) in [
        (
            "contact.page",
            json!({"text": "Write to bob@people.example"}),
        ),
        ("plugin.members.password", json!("hunter2")),
    ] {
        let values = [("name", text(name)), ("data", Cell::Json(data))];
        insert(db, "config", &values).await;
    }
    for (kind, value) in [
        ("gate", "[{\"name\":\"inside\"}]"),
        ("gate_link_keys", "{\"inside\":\"hunter2\"}"),
    ] {
        let values = [
            ("plugin", text("members")),
            ("kind", text(kind)),
            ("value", text(value)),
        ];
        insert(db, "plugin_site_rules", &values).await;
    }
    let values = [
        ("plugin", text("links")),
        ("path", text("/ann")),
        ("target", text("mailto:ann@people.example")),
    ];
    insert(db, "plugin_short_links", &values).await;
    let kv = ctx.kv.namespace(name("plugin_members"));
    kv.set("secret", &json!("hunter2")).await.expect("set");
    Lived {
        article,
        public: public.0,
    }
}

fn path(path: &Path) -> &str {
    path.to_str().expect("a path in UTF-8")
}

async fn count(db: &Db, table: &str) -> usize {
    let shape = shape(table);
    let mut tx = db.begin_snapshot().await.expect("begins");
    let (sender, mut receiver) = tokio::sync::mpsc::channel(8);
    tx.stream_rows(&shape, sender).await.expect("reads");
    receiver.recv().await.map_or(0, |rows| rows.len())
}

/// One column of the only row of a table.
async fn only(db: &Db, table: &str, column: &str) -> Cell {
    let shape = shape(table);
    let mut tx = db.begin_snapshot().await.expect("begins");
    let (sender, mut receiver) = tokio::sync::mpsc::channel(8);
    tx.stream_rows(&shape, sender).await.expect("reads");
    let rows = receiver.recv().await.expect("a row");
    assert_eq!(rows.len(), 1, "{table}");
    rows[0][shape.index_of(column).expect(column)].clone()
}

#[corlith_db::test]
async fn a_site_is_backed_up_and_put_back_by_the_operator(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let [one, two] = ["one", "two"].map(|name| dir.path().join(name));
    let env = environment(&db, &one);
    let lived = live(&env, &db, &one).await;
    let file: PathBuf = dir.path().join("site.backup");
    let file = path(&file);

    let out = ok(&env, &["backup", "create", file]).await;
    assert!(out.contains(", encrypted") && !out.contains("NOT"), "{out}");
    let error = fails(&env, &["backup", "create", file]).await;
    assert!(error.to_string().contains("exists already"), "{error}");
    let bytes = std::fs::read(file).expect("reads");
    assert!(!bytes.windows(14).any(|part| part == b"people.example"));

    // These need no site.
    let nowhere = Environment {
        settings: env.settings.clone(),
        ..Environment::default()
    };
    ok(&nowhere, &["backup", "verify", file]).await;
    let shown = ok(&nowhere, &["backup", "show", file, "--json"]).await;
    let manifest: serde_json::Value = serde_json::from_str(&shown).expect("JSON");
    assert_eq!(manifest["files"]["count"], 2);
    assert_eq!(manifest["database"], db.backend().name());
    assert!(!shown.contains(KEY));
    let wrong = dir.path().join("wrong.key");
    std::fs::write(&wrong, "f".repeat(64)).expect("written");
    let error = fails(
        &nowhere,
        &["backup", "verify", file, "--key-file", path(&wrong)],
    )
    .await;
    assert!(error.to_string().contains("does not open"), "{error}");
    let damaged = dir.path().join("damaged.backup");
    let mut other = bytes.clone();
    let middle = other.len() / 2;
    other[middle] ^= 1;
    std::fs::write(&damaged, other).expect("written");
    fails(&nowhere, &["backup", "verify", path(&damaged)]).await;

    // Into another database, which a server was started on once.
    let target = TestDatabase::create(&test_database_url().expect("a URL"))
        .await
        .expect("made");
    let there = environment(&target.db(), &two);
    ok(&there, &["migrate"]).await;
    fails(&there, &["restore", path(&damaged)]).await;
    fails(&there, &["restore", file, "--key-file", path(&wrong)]).await;
    let out = ok(&there, &["restore", file]).await;
    assert!(out.contains("API tokens are revoked"), "{out}");
    let setup = there.setup().await.expect("opens");
    let ctx = setup.context();
    let article = ctx.entities.get_raw(lived.article).await.expect("there");
    assert_eq!(article.data().title, "Write to ann@people.example");
    let public = format!("files/aa/{}", lived.public.simple());
    assert_eq!(
        std::fs::read(two.join("files").join(public)).expect("there"),
        b"contents of a public file"
    );
    let target_db = target.db();
    assert_ne!(
        only(&target_db, "api_tokens", "revoked_at").await,
        Cell::Null
    );
    // A request that waited then may have been refused since (seventy-fifth review BP8).
    assert_eq!(
        only(&target_db, "approval_requests", "state").await,
        Cell::Text("ended".to_owned())
    );
    let log = everything(&target_db).await;
    assert!(
        log["jobs"]
            .iter()
            .any(|job| job.contains("nobody.job") && job.contains("cancelled"))
    );
    assert!(
        !log["jobs"].iter().any(|job| job.contains("bob@")),
        "its payload"
    );
    // The first is written after the moment the backup is of.
    let source = everything(&db).await;
    assert!(
        source["authority_audit"]
            .iter()
            .any(|row| row.contains("backup.create"))
    );
    assert!(
        log["authority_audit"]
            .iter()
            .any(|row| row.contains("user.create"))
    );
    assert!(
        log["authority_audit"]
            .iter()
            .any(|row| row.contains("backup.restore"))
    );
    let chain = verify_audit_chain(ctx).await.expect("reads");
    assert!(chain.intact, "{:?}", chain.problem);
    drop(setup);

    // Not over a site that is in use, unless told to. What the backup is, is said before.
    let (refused, out) = exec(&there, &["restore", file]).await;
    let error = refused.expect_err("in use");
    assert!(error.to_string().contains("--replace"), "{error}");
    let created: chrono::DateTime<chrono::Utc> =
        serde_json::from_value(manifest["created"].clone()).expect("a time");
    let taken = created.format("taken %Y-%m-%d %H:%M:%S UTC").to_string();
    let release = format!("Corlith {}, ", env!("CARGO_PKG_VERSION"));
    assert!(out.contains(&taken) && out.contains(&release), "{out}");
    assert!(!out.contains("Restored"), "{out}");
    insert(
        &target_db,
        "config",
        &[
            ("name", text("theme.later")),
            ("data", Cell::Json(json!({}))),
        ],
    )
    .await;
    // Sixty-ninth review BJ5: when what comes after the database fails, the way out is said.
    let revoked = two.join("plugins/.revoked-keys");
    std::fs::create_dir_all(&revoked).expect("something in the way");
    let (failed, out) = exec(&there, &["restore", file, "--replace"]).await;
    failed.expect_err("not finished");
    let said = out.split_once("NOT finished: ").expect("said").1;
    assert!(said.contains("restore again with --replace"), "{out}");
    std::fs::remove_dir(&revoked).expect("removed");

    let out = ok(&there, &["restore", file, "--replace", "--keep-api-tokens"]).await;
    assert!(
        out.contains(&format!("Restored the backup {taken}")),
        "{out}"
    );
    let log = everything(&target_db).await;
    assert!(!log["config"].iter().any(|row| row.contains("theme.later")));
    assert_eq!(
        only(&target_db, "api_tokens", "revoked_at").await,
        Cell::Null
    );
    let setup = there.setup().await.expect("opens");
    let chain = verify_audit_chain(setup.context()).await.expect("reads");
    assert!(chain.intact, "{:?}", chain.problem);
    drop((setup, target_db, there));
    target.drop_database().await.expect("dropped");
}

#[corlith_db::test]
async fn a_sanitised_copy_has_no_personal_data(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let [one, two] = ["one", "two"].map(|name| dir.path().join(name));
    let env = environment(&db, &one);
    let lived = live(&env, &db, &one).await;
    ok(&env, &["jobs", "pause", "packages"]).await;
    let [full, copy] = ["full", "copy"].map(|name| dir.path().join(name));
    let (full, copy) = (path(&full), path(&copy));
    ok(&env, &["backup", "create", full]).await;
    let out = ok(&env, &["backup", "sanitise", full, "--out", copy]).await;
    assert!(out.contains("without personal data") && out.contains("not encrypted"));
    assert!(!out.contains("does not know what it holds"), "{out}");
    let log = everything(&db).await;
    assert!(
        log["authority_audit"]
            .iter()
            .any(|row| row.contains("backup.sanitise"))
    );

    let target = TestDatabase::create(&test_database_url().expect("a URL"))
        .await
        .expect("made");
    let target_db = target.db();
    let there = environment(&target_db, &two);
    fails(&there, &["restore", copy]).await;
    let out = ok(&there, &["restore", copy, "--unencrypted"]).await;
    assert!(
        out.contains("Restored the copy without personal data taken"),
        "{out}"
    );
    let after = everything(&target_db).await;
    for (table, rows) in &after {
        for row in rows {
            for word in [
                "people.example",
                "\"ann\"",
                "of ann",
                "bobby-helper",
                "Bob",
                "hunter2",
                "private",
            ] {
                // The names of the permissions have this one word (sixty-ninth review BJ8).
                let named =
                    word == "private" && (*table == "role_permissions" || *table == "config");
                assert!(named || !row.contains(word), "{table} has {word}: {row}");
            }
        }
    }
    let config = |word: &str| after["config"].iter().any(|row| row.contains(word));
    assert!(config("contact.page") && config("@example.invalid"));
    assert!(!config("plugin.members"));
    for table in ["plugin_records", "api_tokens", "two_step_methods"] {
        assert!(after[table].is_empty(), "{table}");
    }
    // Eighty-second review BW8: what was paused is still.
    assert_eq!(
        only(&target_db, "job_queues", "queue").await,
        text("packages")
    );
    assert_ne!(
        only(&target_db, "job_queues", "paused_at").await,
        Cell::Null
    );
    // What a package closed stays closed, without what its private links are signed with.
    assert_eq!(after["plugin_site_rules"].len(), 1);
    assert!(after["plugin_site_rules"][0].contains("inside"));
    assert_eq!(after["plugin_short_links"].len(), 1);
    let setup = there.setup().await.expect("opens");
    let article = setup.context().entities.get_raw(lived.article).await;
    let title = article.expect("there").data().title.clone();
    assert!(title.starts_with("Write to person-") && title.ends_with("@example.invalid"));
    assert_eq!(after["users"].len(), 1);
    assert_eq!(after["user_roles"].len(), 1);
    // Seventy-second review BM7: an agent's name is what its owner called it.
    let agent = |db| async move {
        match (
            only(db, "agents", "id").await,
            only(db, "agents", "name").await,
        ) {
            (Cell::Uuid(id), Cell::Text(name)) => (id, name),
            other => panic!("no agent: {other:?}"),
        }
    };
    let (id, name) = agent(&db).await;
    assert_eq!(name, "bobby-helper");
    assert_eq!(
        agent(&target_db).await,
        (id, format!("agent-{}", id.simple()))
    );
    let files = std::fs::read_dir(two.join("files/files/aa")).expect("there");
    let names: Vec<_> = files.map(|file| file.expect("there").file_name()).collect();
    assert_eq!(names, [lived.public.simple().to_string().as_str()]);
    let chain = verify_audit_chain(setup.context()).await.expect("reads");
    assert!(chain.intact, "{:?}", chain.problem);
    drop(setup);

    // Sixty-ninth review BJ3: not in place of a site in use by mistake.
    let again = ["restore", copy, "--unencrypted", "--replace"];
    let before = everything(&target_db).await;
    let (refused, out) = exec(&there, &again).await;
    let error = refused.expect_err("a copy").to_string();
    assert!(error.contains("--sanitised"), "{error}");
    assert!(out.contains(", without personal data"), "{out}");
    assert_eq!(everything(&target_db).await, before);
    let again = [&again[..], &["--sanitised"]].concat();
    ok(&there, &again).await;
    drop((target_db, there));
    target.drop_database().await.expect("dropped");
}

/// Sixty-ninth review BJ1: a server's ledger key takes over a ledger written without one only as
/// far as something outside the database vouches for it. A backup vouches for itself only where
/// the site's own key opened it; otherwise the operator decides.
#[corlith_db::test]
async fn a_backup_does_not_vouch_for_its_own_ledger(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let place = |name: &str| dir.path().join(name);
    // A site without a ledger key: its plugins are not beside its files, so it makes none.
    let mut from = environment(&db, &place("one"));
    from.settings.plugins.dir = place("plugins");
    let revoked = "ab".repeat(32);
    ok(
        &from,
        &["plugin", "revoke-key", &revoked, "--reason", "old"],
    )
    .await;
    assert!(place("plugins/.ledger-head").exists());
    assert!(!place("plugins/.ledger-key").exists());
    let [own, foreign, plain] = ["own", "foreign", "plain"].map(&place);
    let [own_key, foreign_key] = ["own.key", "foreign.key"].map(&place);
    std::fs::write(&own_key, KEY).expect("written");
    std::fs::write(&foreign_key, "f".repeat(64)).expect("written");
    let (own, foreign, plain) = (path(&own), path(&foreign), path(&plain));
    let (own_key, foreign_key) = (path(&own_key), path(&foreign_key));
    ok(&from, &["backup", "create", own]).await;
    ok(
        &from,
        &["backup", "create", foreign, "--key-file", foreign_key],
    )
    .await;
    from.settings.backup.key = None;
    ok(&from, &["backup", "create", plain]).await;

    let target = TestDatabase::create(&test_database_url().expect("a URL"))
        .await
        .expect("made");
    let target_db = target.db();
    let mut there = environment(&target_db, &place("two"));
    there.settings.plugins.ledger_key = Some(SecretText::new("07".repeat(32)));
    // Seventieth review BK1: copies encrypted with the site's own key, of an archive that key did
    // not open and of one that it did.
    let [plain_copy, own_copy] = ["plain.copy", "own.copy"].map(&place);
    let (plain_copy, own_copy) = (path(&plain_copy), path(&own_copy));
    let copy = ["--out-key-file", own_key, "--out"];
    let sanitise = ["backup", "sanitise", plain, "--unencrypted"];
    ok(&there, &[&sanitise[..], &copy, &[plain_copy]].concat()).await;
    let sanitise = ["backup", "sanitise", own];
    ok(&there, &[&sanitise[..], &copy, &[own_copy]].concat()).await;

    // Whether the ledger is vouched for, and whether a head was passed over.
    let restored: [(&[&str], bool, bool); 7] = [
        (&[plain, "--unencrypted"], false, true),
        (&[foreign, "--key-file", foreign_key], false, true),
        // A site that moves to another server with its own backup.
        (&[own], true, false),
        (&[own, "--key-file", own_key], true, false),
        (&[plain_copy, "--sanitised"], false, false),
        (&[own_copy, "--sanitised"], true, false),
        // The server has a head of its own by now, of another ledger.
        (&[plain, "--unencrypted"], false, true),
    ];
    for (args, vouched, passed_over) in restored {
        let args = [&["restore", "--replace"], args].concat();
        let out = ok(&there, &args).await;
        assert_eq!(!out.contains("plugin ledger-adopt"), vouched, "{out}");
        assert_eq!(out.contains(".ledger-head was not"), passed_over, "{out}");
        let setup = there.setup().await.expect("opens");
        let manager = setup.context().plugins.manager();
        assert_eq!(!manager.ledger_adoption_pending(), vouched, "{args:?}");
        assert_eq!(place("two/plugins/.ledger-head").exists(), vouched);
    }
    // The way out the command names.
    adopt(&there, &target_db).await;
    let setup = there.setup().await.expect("opens");
    assert!(!setup.context().plugins.manager().ledger_adoption_pending());
    drop((setup, target_db, there));
    target.drop_database().await.expect("dropped");
}

/// `corlith plugin ledger-adopt`, with every entry accepted.
async fn adopt(env: &Environment, db: &Db) {
    let store = corlith_kernel::plugins::PluginStateTable::new(db.clone());
    let entries = corlith_plugin::PluginStateStore::ledger(&store)
        .await
        .expect("reads")
        .expect("a ledger");
    let mut adopt = vec!["plugin", "ledger-adopt"];
    let hashes: Vec<String> = entries.iter().map(corlith_plugin::entry_hash).collect();
    for hash in &hashes {
        adopt.extend(["--accept", hash]);
    }
    ok(env, &adopt).await;
}

/// Whether the plugin `hello` runs, at a start of the site as the server makes it.
async fn hello_runs(env: &Environment) -> bool {
    let setup = env.setup().await.expect("opens");
    let plugins = setup.context().plugins.list().await.expect("list");
    assert_eq!(plugins.len(), 1);
    plugins[0].active
}

/// Install and enable the example `hello`, signed by `key`.
async fn install_hello(env: &Environment, dir: &Path, key: &ed25519_dalek::SigningKey) {
    let manifest = corlith_plugin::testing::examples_dir().join("hello/plugin.toml");
    let manifest = std::fs::read(manifest).expect("manifest");
    let wasm = corlith_plugin::testing::example_guest("hello").expect("guest");
    let mut package = corlith_plugin::Package::new(manifest, wasm).expect("package");
    package.sign(key);
    let file = dir.join("hello.tar.gz");
    std::fs::write(&file, package.to_archive().expect("archive")).expect("written");
    ok(env, &["plugin", "install", path(&file)]).await;
    let review = ok(env, &["plugin", "review", "hello"]).await;
    let digest = review
        .lines()
        .find_map(|line| line.trim().strip_prefix("consent sha256: "))
        .expect("the digest");
    let enable = ["plugin", "enable", "hello", "--grant-all-requested"];
    ok(env, &[&enable[..], &["--reviewed", digest]].concat()).await;
}

/// Seventieth review BK2: a server that was never started has no ledger key, and without one
/// nothing holds the plugins of an archive that nothing vouches for. The restore makes the key;
/// what it says is what is so, in development and in production. A site that moves with its own
/// encrypted backup needs no decision, whether it had a ledger key or not.
#[corlith_db::test]
async fn a_server_without_a_ledger_key_holds_what_nothing_vouches_for(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let place = |name: &str| dir.path().join(name);
    let (key, public) = corlith_plugin::generate_keypair();
    let mut from = environment(&db, &place("from"));
    from.settings.plugins.trusted_keys = vec![public.clone()];
    install_hello(&from, dir.path(), &key).await;
    assert!(hello_runs(&from).await);
    assert!(!place("from/plugins/.ledger-key").exists());
    let [own, plain] = ["own", "plain"].map(&place);
    ok(&from, &["backup", "create", path(&own)]).await;
    from.settings.backup.key = None;
    ok(&from, &["backup", "create", path(&plain)]).await;
    let foreign_key = place("foreign.key");
    std::fs::write(&foreign_key, "f".repeat(64)).expect("written");

    for production in [false, true] {
        let name = |name: &str| place(&format!("{name}-{production}"));
        // A new machine: settings, and a server that was never started.
        let server = async |name: &Path| {
            let target = TestDatabase::create(&test_database_url().expect("a URL"))
                .await
                .expect("made");
            let mut env = environment(&target.db(), name);
            env.keep_ledger_key = true;
            env.settings.plugins.trusted_keys = vec![public.clone()];
            if production {
                env.settings.app.environment = corlith_core::settings::Environment::Production;
                env.settings.app.base_url = "https://site.example".to_owned();
                env.settings.http.behind_proxy = Some(false);
            }
            (target, env)
        };
        let key_file = |name: &Path| name.join("plugins/.ledger-key");

        // Somebody else's, written without a ledger key.
        let one = name("one");
        let (first, there) = server(&one).await;
        let out = ok(&there, &["restore", path(&plain), "--unencrypted"]).await;
        assert!(out.contains("Made a ledger key"), "{out}");
        assert!(out.contains("Plugins are HELD"), "{out}");
        assert!(out.contains("plugin ledger-adopt"), "{out}");
        assert!(!out.contains("put the old site's key"), "{out}");
        for _ in 0..2 {
            assert!(!hello_runs(&there).await, "held at every start");
        }
        adopt(&there, &first.db()).await;
        assert!(hello_runs(&there).await);

        // The same site now has a key, and moves on to the next machine with its own backup.
        let [keyed, keyed_foreign] = ["keyed", "keyed-foreign"].map(name);
        ok(&there, &["backup", "create", path(&keyed)]).await;
        let create = ["backup", "create", path(&keyed_foreign)];
        let with_key = ["--key-file", path(&foreign_key)];
        ok(&there, &[&create[..], &with_key].concat()).await;
        // Whoever restores hears of the key each time: the one that made it may have been killed
        // before it said so (seventy-first review BL2).
        let out = ok(&there, &["restore", path(&keyed), "--replace"]).await;
        assert!(!out.contains("Made a ledger key"), "{out}");
        assert!(out.contains("This server's ledger key"), "{out}");
        let two = name("two");
        let (second, there) = server(&two).await;
        let out = ok(&there, &["restore", path(&keyed)]).await;
        assert!(out.contains("put the old site's key"), "{out}");
        assert!(!out.contains("ledger-adopt"), "{out}");
        assert!(!key_file(&two).exists());
        assert!(!hello_runs(&there).await, "held until the key is there");
        std::fs::copy(key_file(&one), key_file(&two)).expect("copied");
        assert!(hello_runs(&there).await);

        // Somebody else's with a key, where plugins may run without one.
        let three = name("three");
        let (third, mut there) = server(&three).await;
        there.settings.plugins.allow_unauthenticated_ledger = true;
        let restore = ["restore", path(&keyed_foreign)];
        let out = ok(&there, &[&restore[..], &with_key].concat()).await;
        assert!(out.contains("Made a ledger key"), "{out}");
        assert!(out.contains("plugin ledger-adopt"), "{out}");
        assert!(!hello_runs(&there).await);

        // The site's own, written without a key: the backup's head vouches for it.
        let four = name("four");
        let (fourth, mut there) = server(&four).await;
        let (done, out) = exec(&there, &["restore", path(&own)]).await;
        assert!(!out.contains("Made a ledger key"), "{out}");
        assert!(out.contains("In production plugins do not run"), "{out}");
        assert!(!key_file(&four).exists());
        if production {
            let error = done.expect_err("no key").to_string();
            assert!(error.contains("plugins.ledger_key is not set"), "{error}");
            there.settings.plugins.ledger_key = Some(SecretText::new("07".repeat(32)));
        } else {
            done.expect("restored");
        }
        assert!(hello_runs(&there).await, "nothing to decide");

        drop(there);
        for target in [first, second, third, fourth] {
            target.drop_database().await.expect("dropped");
        }
    }
}

/// Sixty-ninth review BJ4: whoever made an archive chose the names in it, and none of them
/// reaches the terminal with a control character, in what is printed or in an error.
#[corlith_db::test]
async fn names_in_a_backup_cannot_steer_the_terminal(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let env = environment(&db, &dir.path().join("one"));
    ok(&env, &["migrate"]).await;
    let quote = match db.dialect() {
        corlith_db::Dialect::MySql => '`',
        _ => '"',
    };
    let table = format!("CREATE TABLE {quote}x\u{1b}[2J\u{9b}2J{quote} (id INT)");
    corlith_db::testing::execute_raw(&db, &table)
        .await
        .expect("made");
    let file = dir.path().join("site.backup");
    let file = path(&file);
    let clean = |text: &str| !text.chars().any(|c| c.is_control() && c != '\n');
    for args in [
        &["backup", "create", file][..],
        &["backup", "show", file],
        &["backup", "verify", file],
        &["backup", "show", file, "--json"],
    ] {
        let out = ok(&env, args).await;
        assert!(clean(&out) && out.contains("[2J"), "{args:?}: {out:?}");
        if args.contains(&"--json") {
            let manifest: serde_json::Value = serde_json::from_str(&out).expect("JSON");
            assert_eq!(manifest["unknown_tables"], json!(["x\u{1b}[2J\u{9b}2J"]));
        }
    }
    // Errors go the same way: this one names a file.
    let missing = ["backup", "verify", "no\u{1b}[2J\u{9b}2J.backup"];
    let error = fails(&env, &missing).await.to_string();
    assert!(clean(&error) && error.contains("[2J"), "{error:?}");
}

/// The records of scheduled backups, as text and as JSON; nothing a record holds reaches the
/// terminal as a control character.
#[corlith_db::test]
async fn the_scheduled_backups_are_listed(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let env = environment(&db, dir.path());
    let out = ok(&env, &["backup", "list"]).await;
    assert!(out.contains("No scheduled backup is on record."), "{out}");
    assert_eq!(ok(&env, &["backup", "list", "--json"]).await.trim(), "[]");
    let at = corlith_db::Timestamp::now();
    db.execute(
        &corlith_db::sea_query::Query::insert()
            .into_table("scheduled_backups")
            .columns([
                "id",
                "job_id",
                "place",
                "name",
                "state",
                "contents",
                "encrypted",
                "bytes",
                "started_at",
                "seen_at",
                "ended_at",
                "cleared",
                "error",
                "asked",
            ])
            .values([
                Uuid::now_v7().into(),
                Uuid::now_v7().into(),
                "dir:/srv/\u{1b}]0;backups".into(),
                "one".into(),
                "failed".into(),
                "whole".into(),
                false.into(),
                1234_i64.into(),
                at.into(),
                at.into(),
                at.into(),
                true.into(),
                "the disk is \u{1b}[2J full\u{9b}".into(),
                true.into(),
            ])
            .expect("a row")
            .to_owned(),
    )
    .await
    .expect("written");
    let out = ok(&env, &["backup", "list"]).await;
    for told in [
        "failed",
        "1234 bytes",
        "not encrypted",
        "asked for",
        "dir:/srv/",
        "the disk is",
    ] {
        assert!(out.contains(told), "{told}: {out}");
    }
    let steers = |out: &str| out.chars().any(|c| c.is_control() && c != '\n');
    assert!(!steers(&out), "{out:?}");
    let json = ok(&env, &["backup", "list", "--json"]).await;
    assert!(!steers(&json), "{json:?}");
    let listed: serde_json::Value = serde_json::from_str(&json).expect("JSON");
    assert_eq!(listed[0]["state"], "failed");
    assert_eq!(listed[0]["bytes"], 1234);
}
