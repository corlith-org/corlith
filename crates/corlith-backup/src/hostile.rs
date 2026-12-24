//! Archives somebody else wrote: whole and well-formed on the outside, wrong on the inside.
//! Each is refused before anything is written, or leaves nothing behind.

use std::path::{Path, PathBuf};

use corlith_core::settings::Settings;
use corlith_core::{Error, Result};
use corlith_db::Db;
use corlith_db::schema::Migration;
use corlith_db::transfer::{self, Cell, Row, TableShape};
use uuid::Uuid;

use crate::archive::{Adding, Archive, ArchiveWriter, Kind, Manifest, MigrationName};
use crate::create::entry;
use crate::{Options, Site, create, restore, rows, tables, verify};

struct Fixture {
    dir: tempfile::TempDir,
    settings: Settings,
    migrations: Vec<Migration>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a directory");
        let mut settings = Settings::default();
        settings.storage.files_dir = dir.path().join("files");
        settings.plugins.dir = dir.path().join("plugins");
        let migrations = corlith_kernel::App::builder(settings.clone())
            .migrations()
            .expect("migrations");
        Self {
            dir,
            settings,
            migrations,
        }
    }

    fn site<'a>(&'a self, db: &'a Db) -> Site<'a> {
        Site {
            settings: &self.settings,
            db,
            migrations: &self.migrations,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn shape(&self, name: &str) -> TableShape {
        transfer::tables(&self.migrations)
            .expect("tables")
            .into_iter()
            .find(|shape| shape.name == name)
            .expect(name)
    }

    /// What is in the files and plugins directories.
    fn left(&self) -> Vec<String> {
        fn below(dir: &Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    below(&entry.path(), found);
                } else {
                    found.push(entry.path().display().to_string());
                }
            }
        }
        let mut found = Vec::new();
        below(&self.settings.storage.files_dir, &mut found);
        below(&self.settings.plugins.dir, &mut found);
        found
    }
}

/// An archive being made up.
#[derive(Clone)]
struct Forged {
    manifest: Manifest,
    tables: Vec<(TableShape, Vec<Row>)>,
    files: Vec<(String, Vec<u8>)>,
    plugins: Vec<(String, Vec<u8>)>,
}

impl Forged {
    fn rows(&mut self, table: &str) -> &mut Vec<Row> {
        let found = self
            .tables
            .iter_mut()
            .find(|(shape, _)| shape.name == table);
        &mut found.expect("the table").1
    }

    /// Write it, with digests and sums that are right for what it holds.
    fn write(&self, path: &Path) {
        let _ = std::fs::remove_file(path);
        let mut writer = ArchiveWriter::create(path, None).expect("starts");
        let mut manifest = self.manifest.clone();
        manifest.tables.clear();
        for (shape, rows) in &self.tables {
            writer.begin(Kind::Table, shape.name).expect("begins");
            for row in rows {
                let mut bytes = Vec::new();
                assert!(rows::encode(row, &mut bytes));
                writer.write(&bytes).expect("writes");
            }
            let sum = writer.end().expect("ends");
            manifest.tables.push(entry(shape, rows.len() as u64, &sum));
        }
        let mut both = [(Kind::File, &self.files), (Kind::Plugin, &self.plugins)]
            .into_iter()
            .map(|(kind, parts)| {
                let mut adding = Adding::default();
                for (name, bytes) in parts {
                    writer.begin(kind, name).expect("begins");
                    writer.write(bytes).expect("writes");
                    adding.add(name, &writer.end().expect("ends"));
                }
                adding.total()
            })
            .collect::<Vec<_>>();
        manifest.plugins = both.pop().expect("two");
        manifest.files = both.pop().expect("two");
        writer.finish(&manifest, path).expect("finishes");
    }
}

/// The archive of a site that was set up and holds nothing.
async fn empty(fixture: &Fixture, db: &Db) -> Forged {
    db.apply(&fixture.migrations).await.expect("applies");
    let path = fixture.path("empty");
    let made = create(&fixture.site(db), &path, None).await.expect("made");
    Forged {
        tables: made
            .manifest
            .tables
            .iter()
            .map(|entry| (fixture.shape(&entry.name), Vec::new()))
            .collect(),
        manifest: made.manifest,
        files: Vec::new(),
        plugins: Vec::new(),
    }
}

fn row(shape: &TableShape, values: &[(&str, Cell)]) -> Row {
    use corlith_db::schema::Type;
    shape
        .columns
        .iter()
        .map(|column| {
            let given = values.iter().find(|(name, _)| *name == column.name);
            given.map_or_else(
                || match column.ty {
                    _ if column.nullable => Cell::Null,
                    Type::Uuid => Cell::Uuid(Uuid::new_v4()),
                    Type::Text { .. } => Cell::Text("x".to_owned()),
                    Type::Bool => Cell::Bool(true),
                    Type::Int => Cell::Int(1),
                    Type::BigInt => Cell::BigInt(1),
                    Type::Json => Cell::Json(serde_json::json!({})),
                    Type::Timestamp => Cell::Timestamp(corlith_db::Timestamp::now()),
                },
                |(_, cell)| cell.clone(),
            )
        })
        .collect()
}

async fn put_back(fixture: &Fixture, db: &Db, forged: &Forged) -> Result<crate::Restored> {
    let path = fixture.path("forged");
    forged.write(&path);
    let mut archive = Archive::open(&path, None, false)?;
    restore(&fixture.site(db), &mut archive, &Options::default()).await
}

fn text(value: &str) -> Cell {
    Cell::Text(value.to_owned())
}

#[corlith_db::test]
async fn an_archive_with_impossible_contents_is_refused_before_anything_is_written(db: Db) {
    let fixture = Fixture::new();
    let good = empty(&fixture, &db).await;
    let config = fixture.shape("config");
    let files = fixture.shape("files");
    let file = |key: &str, backend: &str| {
        let values = [("storage_key", text(key)), ("backend", text(backend))];
        row(&files, &values)
    };
    let mut wrong: Vec<(&str, Forged)> = Vec::new();
    let mut with = |why, change: &dyn Fn(&mut Forged)| {
        let mut forged = good.clone();
        change(&mut forged);
        wrong.push((why, forged));
    };
    with("a table of no release", &|f| {
        f.tables[0].0.name = "elsewhere"
    });
    with("a table is missing", &|f| drop(f.tables.remove(0)));
    with("a table is there twice", &|f| {
        let again = f.tables[0].clone();
        f.tables.push(again);
    });
    with("a column is missing", &|f| {
        f.tables[0].0.columns.truncate(1);
    });
    with("a column has another type", &|f| {
        f.tables[0].0.columns[0].ty = corlith_db::schema::Type::Json;
    });
    with("a migration of a later release", &|f| {
        f.manifest.migrations.push(MigrationName {
            provider: "system".to_owned(),
            name: "9999_later".to_owned(),
        });
    });
    with("migrations that do not belong together", &|f| {
        drop(f.manifest.migrations.remove(0));
    });
    with("a text longer than its column", &|f| {
        f.rows("config")
            .push(row(&config, &[("name", text(&"n".repeat(256)))]));
    });
    with("no value where there must be one", &|f| {
        f.rows("config").push(row(&config, &[("name", Cell::Null)]));
    });
    with("a file's row that points out of the storage", &|f| {
        f.rows("files").push(file("../../secret", "local"));
    });
    with("a storage that is not configured", &|f| {
        f.rows("files").push(file("files/aa/one", "s3"));
    });
    for name in [
        "local/../one",
        "local/a//b",
        "one",
        "/etc/passwd",
        "s3/files/aa/one",
    ] {
        with(name, &|f| f.files.push((name.to_owned(), b"x".to_vec())));
    }
    for name in [
        "../x",
        "events/1.0.0/../../x",
        ".ledger-key",
        "events/1.0.0/a\\b",
    ] {
        with(name, &|f| f.plugins.push((name.to_owned(), b"x".to_vec())));
    }
    for (why, forged) in &wrong {
        let error = put_back(&fixture, &db, forged).await.expect_err(why);
        assert!(
            !matches!(error, Error::Storage(_) | Error::Internal(_)),
            "{why}: {error}"
        );
        assert_eq!(fixture.left(), Vec::<String>::new(), "{why}");
    }
    let applied = db.applied().await.expect("ledger").len();
    assert_eq!(
        applied,
        fixture.migrations.len(),
        "the database was left alone"
    );
    put_back(&fixture, &db, &good).await.expect("the good one");
}

/// Sixty-ninth review BJ2: an archive that says it becomes enormous is not even read through
/// unless the operator says so, and one that says too little is found out before anything is
/// written.
#[corlith_db::test]
async fn an_archive_out_of_all_proportion_is_asked_about(db: Db) {
    let fixture = Fixture::new();
    let good = empty(&fixture, &db).await;
    let path = fixture.path("forged");
    let claims: [&dyn Fn(&mut Manifest); 3] = [
        &|manifest| manifest.files.bytes = 1 << 40,
        &|manifest| manifest.plugins.bytes = u64::MAX,
        &|manifest| manifest.tables[0].bytes = 1 << 40,
    ];
    for claim in claims {
        let _ = std::fs::remove_file(&path);
        let mut manifest = good.manifest.clone();
        claim(&mut manifest);
        let mut writer = ArchiveWriter::create(&path, None).expect("starts");
        for (shape, _) in &good.tables {
            writer.begin(Kind::Table, shape.name).expect("begins");
            writer.end().expect("ends");
        }
        writer.finish(&manifest, &path).expect("finishes");
        for any_size in [false, true] {
            let mut archive = Archive::open(&path, None, false).expect("opens");
            let options = Options {
                any_size,
                ..Options::default()
            };
            let done = restore(&fixture.site(&db), &mut archive, &options).await;
            let error = done.expect_err("it is not what it says").to_string();
            assert_eq!(error.contains("--any-size"), !any_size, "{error}");
            assert_eq!(fixture.left(), Vec::<String>::new());
        }
    }
}

/// What only the database finds out: two rows with one key. Files are there by then.
#[corlith_db::test]
async fn a_restore_that_fails_half_way_leaves_nothing(db: Db) {
    let fixture = Fixture::new();
    let good = empty(&fixture, &db).await;
    let config = fixture.shape("config");
    let mut before = good.clone();
    before
        .rows("config")
        .push(row(&config, &[("name", text("before"))]));
    put_back(&fixture, &db, &before).await.expect("restores");

    let mut twice = good.clone();
    let double = row(&config, &[("name", text("after"))]);
    twice.rows("config").extend([double.clone(), double]);
    twice
        .files
        .push(("local/files/aa/one".to_owned(), b"one".to_vec()));
    twice
        .plugins
        .push(("events/1.0.0/plugin.toml".to_owned(), b"x".to_vec()));
    let error = put_back(&fixture, &db, &twice).await.expect_err("fails");
    assert_eq!(fixture.left(), Vec::<String>::new());
    let there = tables::has_rows(&db, "config").await.expect("reads");
    if db.replaces_atomically() {
        assert!(there, "the database is as it was");
        assert!(error.to_string().contains("as it was"), "{error}");
    } else {
        assert!(!there);
        assert!(
            error.to_string().contains("run the restore again"),
            "{error}"
        );
    }

    let mut once = twice.clone();
    once.rows("config").pop();
    let done = put_back(&fixture, &db, &once).await.expect("the next one");
    assert_eq!((done.files, done.plugin_files), (1, 1));
    // And the key that holds the plugins of somebody else's archive (seventieth review BK2), of
    // which the restore that failed left nothing either.
    let key = fixture.settings.plugins.dir.join(".ledger-key");
    assert_eq!(done.ledger, crate::Ledger::KeyMade(key));
    assert_eq!(fixture.left().len(), 3);

    // One that cannot be read is not replaced, and the site would open without any.
    std::fs::write(fixture.path("plugins/.ledger-key"), "no key").expect("written");
    let error = put_back(&fixture, &db, &once).await;
    assert!(error.expect_err("in use").to_string().contains("--replace"));
    let mut archive = Archive::open(&fixture.path("forged"), None, false).expect("opens");
    let options = Options {
        replace: true,
        ..Options::default()
    };
    let done = restore(&fixture.site(&db), &mut archive, &options).await;
    let error = done.expect_err("no key").to_string();
    assert!(error.contains("no ledger key") && error.contains("Nothing was changed"));
}

/// Seventy-first review BL1: the commit was sent, and its answer is lost. The rows are there, so
/// the files and the key that holds the ledger among them stay. The plugins of the backup are not
/// put in place, and the message says that, names the key and says what to do, as it is done where
/// the restore was begun (seventy-fourth review BO1).
#[corlith_db::test]
async fn a_restore_whose_commit_got_no_answer_keeps_files_and_key_and_says_the_rest(db: Db) {
    let fixture = Fixture::new();
    let mut forged = empty(&fixture, &db).await;
    let config = fixture.shape("config");
    forged
        .rows("config")
        .push(row(&config, &[("name", text("after"))]));
    forged
        .files
        .push(("local/files/aa/one".to_owned(), b"one".to_vec()));
    forged
        .plugins
        .push(("events/1.0.0/plugin.toml".to_owned(), b"x".to_vec()));
    let lost = crate::restore::ANSWER_LOST
        .scope((), put_back(&fixture, &db, &forged))
        .await;
    let error = lost.expect_err("no answer").to_string();
    let key = fixture.settings.plugins.dir.join(".ledger-key");
    let plugin = fixture.settings.plugins.dir.join("events");
    for part in [
        "is not known",
        "its plugins are NOT in place",
        &key.display().to_string(),
        "Do not start the server",
        "run the restore again with --replace",
    ] {
        assert!(error.contains(part), "{part}: {error}");
    }
    assert!(tables::has_rows(&db, "config").await.expect("reads"));
    assert!(key.exists() && !plugin.exists(), "{:?}", fixture.left());
    assert_eq!(fixture.left().len(), 2, "{:?}", fixture.left());

    // Where there is no archive left to restore again, it says what there is; and it names no key,
    // for this time none was made.
    let mut archive = Archive::open(&fixture.path("forged"), None, false).expect("opens");
    let mut options = Options {
        replace: true,
        again: Some("run the sync again".to_owned()),
        ..Options::default()
    };
    let site = fixture.site(&db);
    let lost = crate::restore::ANSWER_LOST
        .scope((), restore(&site, &mut archive, &options))
        .await;
    let error = lost.expect_err("no answer").to_string();
    assert!(error.contains(": run the sync again."), "{error}");
    assert!(
        !error.contains("restore again") && !error.contains("ledger key"),
        "{error}"
    );

    // As the first said: again, over what may be there.
    let mut archive = Archive::open(&fixture.path("forged"), None, false).expect("opens");
    options.again = None;
    let done = restore(&site, &mut archive, &options).await;
    assert_eq!(done.expect("restores").ledger, crate::Ledger::Settled);
    assert!(plugin.exists());
    assert_eq!(fixture.left().len(), 3, "{:?}", fixture.left());
}

/// The manifest is held against what is there, also when every digest is right.
#[corlith_db::test]
async fn a_manifest_that_says_something_else_is_found(db: Db) {
    let fixture = Fixture::new();
    let mut forged = empty(&fixture, &db).await;
    forged
        .files
        .push(("local/files/aa/one".to_owned(), b"one".to_vec()));
    let path = fixture.path("forged");
    forged.write(&path);
    let mut archive = Archive::open(&path, None, false).expect("opens");
    verify(&mut archive).expect("whole");
    let right = archive.manifest().clone();

    let mut wrong = vec![right.clone(); 4];
    wrong[0].tables[0].rows = 7;
    wrong[1].tables.pop();
    wrong[2].files.count = 0;
    wrong[3].tables[0].sha256 = "0".repeat(64);
    for (number, manifest) in wrong.iter().enumerate() {
        // The same parts under another manifest.
        let mut writer = {
            std::fs::remove_file(&path).expect("removed");
            ArchiveWriter::create(&path, None).expect("starts")
        };
        for (shape, _) in &forged.tables {
            writer.begin(Kind::Table, shape.name).expect("begins");
            writer.end().expect("ends");
        }
        for (name, bytes) in &forged.files {
            writer.begin(Kind::File, name).expect("begins");
            writer.write(bytes).expect("writes");
            writer.end().expect("ends");
        }
        writer.finish(manifest, &path).expect("finishes");
        let mut archive = Archive::open(&path, None, false).expect("opens");
        assert!(verify(&mut archive).is_err(), "change {number}");
    }
}
