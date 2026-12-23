//! The ledger key a new site makes for itself: kept outside the database, used by every start,
//! and never made for a site whose ledger was written without one.

use std::path::Path;

use corlith_core::Environment;
use corlith_core::settings::SecretText;
use corlith_db::Db;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::plugins::{LEDGER_HEAD_FILE, LEDGER_KEY_FILE};
use corlith_kernel::{App, AppBuilder};
use corlith_plugin::Package;
use corlith_plugin::testing::example_guest;

const OTHER_KEY: &str = "0707070707070707070707070707070707070707070707070707070707070707";

fn package(key: &ed25519_dalek::SigningKey) -> Vec<u8> {
    let manifest = "id = \"tenancy\"\nname = \"tenancy\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
         capabilities = [\"entity:read:content\", \"entity:write:content\"]\n\n\
         [[hooks]]\nname = \"entity.content.access\"\n";
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.as_bytes().to_vec(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

struct Start<'a> {
    db: &'a Db,
    dir: &'a Path,
    trusted: &'a str,
}

impl Start<'_> {
    /// As the server starts: in production, keeping its key.
    async fn server(&self) -> corlith_core::Result<App> {
        self.with(true, true, None).await
    }

    async fn with(
        &self,
        production: bool,
        keeps: bool,
        key: Option<&'static str>,
    ) -> corlith_core::Result<App> {
        let trusted = self.trusted.to_owned();
        // The database's file would lie above the plugins: a folder of the site's own.
        let database = format!("sqlite://{}/corlith.db", self.dir.display());
        let builder = AppBuilder::testing(self.db.clone())
            .plugins_dir(self.dir)
            .settings(move |settings| {
                settings.plugins.trusted_keys = vec![trusted];
                settings.plugins.ledger_key = key.map(SecretText::new);
                settings.database.url = database;
                if production {
                    settings.app.environment = Environment::Production;
                    settings.app.base_url = "https://site.example".to_owned();
                    settings.http.bind = "0.0.0.0:8080".to_owned();
                    settings.http.behind_proxy = Some(false);
                }
            });
        let builder = if keeps {
            builder.keep_ledger_key()
        } else {
            builder
        };
        builder.build().await
    }
}

async fn install(app: &App, key: &ed25519_dalek::SigningKey) -> corlith_core::Result<()> {
    governance::plugins::install(app.context(), &Actor::testing_operator(), &package(key))
        .await
        .map(drop)
}

/// The documented install: production, no key in the settings. The first plugin installs, the
/// ledger is authenticated, and the next start uses the same key.
#[corlith_db::test]
async fn a_new_site_makes_its_key_and_keeps_it(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let start = Start {
        db: &db,
        dir: dir.path(),
        trusted: &public,
    };
    let app = start.server().await.expect("starts");
    let file = dir.path().join(LEDGER_KEY_FILE);
    let made = std::fs::read_to_string(&file).expect("the key");
    assert_eq!(made.trim().len(), 64);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file)
            .expect("the file")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "for the server's account only");
    }
    assert!(app.context().plugins.ledger_authenticated());
    install(&app, &key)
        .await
        .expect("the first plugin installs");
    drop(app);

    let again = start.server().await.expect("starts again");
    assert_eq!(std::fs::read_to_string(&file).expect("the key"), made);
    assert!(again.context().plugins.ledger_authenticated());
    assert_eq!(again.context().plugins.ledger_problem(), None);
    drop(again);

    // Without it the site starts and holds its plugins, and no new one is made over a ledger that
    // is there. Nothing is recorded meanwhile.
    std::fs::remove_file(&file).expect("removed");
    for production in [true, false] {
        let lost = start.with(production, true, None).await.expect("starts");
        let ctx = lost.context();
        assert!(!file.exists());
        assert!(ctx.plugins.ledger_key_missing());
        assert!(!ctx.plugins.ledger_authenticated());
        assert_eq!(ctx.plugins.ledger_problem(), None, "it is said once");
        assert!(
            ctx.warnings
                .has(corlith_kernel::warnings::LEDGER_KEY_MISSING)
        );
        let again = install(&lost, &key).await.expect_err("refused");
        assert!(!again.to_string().is_empty());
    }

    // Put back from the backup, everything is as it was.
    std::fs::write(&file, &made).expect("restored");
    let back = start.server().await.expect("starts");
    assert!(back.context().plugins.ledger_authenticated());
    assert_eq!(back.context().plugins.ledger_problem(), None);
    assert!(!back.context().plugins.ledger_key_missing());
}

/// The plugins of a site whose key is gone deny in their place, and run again as they were once
/// it is back: nobody has to review anything.
#[corlith_db::test]
async fn plugins_are_held_while_the_key_is_lost_and_run_again_after(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let start = Start {
        db: &db,
        dir: dir.path(),
        trusted: &public,
    };
    let state = async |app: &App| {
        let list = app.context().plugins.list().await.expect("lists");
        (list[0].active, list[0].held.is_some(), list[0].status)
    };
    let app = start.server().await.expect("starts");
    install(&app, &key).await.expect("installs");
    let list = app.context().plugins.list().await.expect("lists");
    let granted = list[0].manifest.capabilities.iter().cloned().collect();
    let (id, consent) = (list[0].id.clone(), list[0].consent_sha256.clone());
    let operator = Actor::testing_operator();
    governance::plugins::enable(app.context(), &operator, None, &id, granted, &consent, &[])
        .await
        .expect("enables");
    let before = state(&app).await;
    assert!(before.0 && !before.1);
    drop(app);

    let file = dir.path().join(LEDGER_KEY_FILE);
    let made = std::fs::read_to_string(&file).expect("the key");
    for damaged in [None, Some("half a k")] {
        match damaged {
            Some(text) => std::fs::write(&file, text).expect("written"),
            None => std::fs::remove_file(&file).expect("removed"),
        }
        let lost = start.server().await.expect("starts");
        let (active, held, _) = state(&lost).await;
        assert!(!active && held, "{damaged:?}");
    }
    std::fs::write(&file, &made).expect("restored");
    let back = start.server().await.expect("starts");
    assert_eq!(state(&back).await, before);
    drop(back);

    // Without a copy: a new one by hand. It vouches for nothing the old one had vouched for, so the
    // plugins stay held until somebody has decided on every entry (LK1).
    std::fs::remove_file(&file).expect("removed");
    corlith_kernel::plugins::replace_lost_ledger_key(dir.path()).expect("made");
    let new = start.server().await.expect("starts");
    let ctx = new.context();
    assert!(!ctx.plugins.ledger_key_missing());
    let (active, held, _) = state(&new).await;
    assert!(!active && held);
    let entries = governance::plugins::ledger_adoption_surplus(ctx)
        .await
        .expect("entries");
    assert!(!entries.is_empty());
    let decision = corlith_plugin::AdoptionDecision {
        accept: entries.into_iter().map(|e| e.entry_sha256).collect(),
        reject: Vec::new(),
    };
    governance::plugins::adopt_ledger(ctx, &operator, &decision)
        .await
        .expect("adopted");
    drop(new);
    let again = start.server().await.expect("starts");
    assert!(again.context().plugins.ledger_authenticated());
    assert_eq!(state(&again).await, before);
}

/// Where nothing says that the plugin directory lasts, the operator is told what to set.
#[corlith_db::test]
async fn no_key_is_made_where_the_folder_may_not_last(db: Db) {
    let (dir, elsewhere) = (
        tempfile::tempdir().expect("dir"),
        tempfile::tempdir().expect("dir"),
    );
    let (key, public) = corlith_plugin::generate_keypair();
    let plugins = dir.path().to_owned();
    let database = format!("sqlite://{}/corlith.db", elsewhere.path().display());
    let app = AppBuilder::testing(db)
        .plugins_dir(&plugins)
        .settings(move |settings| {
            settings.plugins.trusted_keys = vec![public];
            settings.database.url = database;
            settings.app.environment = Environment::Production;
            settings.app.base_url = "https://site.example".to_owned();
            settings.http.bind = "0.0.0.0:8080".to_owned();
            settings.http.behind_proxy = Some(false);
        })
        .keep_ledger_key()
        .build()
        .await
        .expect("starts");
    assert!(!plugins.join(LEDGER_KEY_FILE).exists());
    assert!(governance::plugins::wants_a_ledger_key(app.context()));
    let error = install(&app, &key).await.expect_err("refused").to_string();
    assert!(error.contains("plugins.ledger_key"), "{error}");
}

/// Whoever could write to the database before there was a key may have written to the ledger:
/// making a key then would vouch for it.
#[corlith_db::test]
async fn a_site_with_a_ledger_gets_no_key_by_itself(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let start = Start {
        db: &db,
        dir: dir.path(),
        trusted: &public,
    };
    let first = start.with(false, false, None).await.expect("development");
    install(&first, &key).await.expect("installed");
    drop(first);
    let refused = start.server().await;
    let error = refused.expect_err("production refuses as before");
    assert!(error.to_string().contains("plugins.ledger_key"), "{error}");
    assert!(!dir.path().join(LEDGER_KEY_FILE).exists());
    let quiet = start.with(false, true, None).await.expect("development");
    assert!(!quiet.context().plugins.ledger_authenticated());
    assert_eq!(quiet.context().plugins.ledger_problem(), None);
    assert!(!dir.path().join(LEDGER_KEY_FILE).exists());
}

/// A ledger emptied in the database leaves its exported head behind: no new site.
#[corlith_db::test]
async fn an_exported_head_is_no_new_site(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (_, public) = corlith_plugin::generate_keypair();
    std::fs::write(
        dir.path().join(LEDGER_HEAD_FILE),
        "{\"entries\":1,\"digest\":\"00\"}",
    )
    .expect("written");
    let start = Start {
        db: &db,
        dir: dir.path(),
        trusted: &public,
    };
    let _ = start.with(false, true, None).await;
    assert!(!dir.path().join(LEDGER_KEY_FILE).exists());
}

/// A damaged file stays as it is and counts as lost; a key in the settings needs no file.
#[corlith_db::test]
async fn a_damaged_key_is_never_replaced(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (_, public) = corlith_plugin::generate_keypair();
    let file = dir.path().join(LEDGER_KEY_FILE);
    let start = Start {
        db: &db,
        dir: dir.path(),
        trusted: &public,
    };
    let own = start
        .with(true, true, Some(OTHER_KEY))
        .await
        .expect("starts");
    assert!(own.context().plugins.ledger_authenticated());
    assert!(!file.exists());
    drop(own);
    std::fs::write(&file, "half a k").expect("written");
    let app = start.server().await.expect("starts");
    assert!(!app.context().plugins.ledger_authenticated());
    assert_eq!(std::fs::read_to_string(&file).expect("there"), "half a k");
}
