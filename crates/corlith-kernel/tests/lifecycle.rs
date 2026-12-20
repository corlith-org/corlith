//! Dropped applications are freed: their context, hook bus and database pool all go,
//! however they were used. Hook handlers capture services that own the bus they are
//! registered on; the context closes the bus when its last handle goes (see
//! `corlith_kernel::AppContext`). Any handler, task or service that keeps an application
//! alive fails these tests.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use corlith_core::{HookBus, Identifier};
use corlith_db::testing::{TestDatabase, test_database_url};
use corlith_db::{Db, DbWatch};
use corlith_entity::EntityQuery;
use corlith_kernel::{AppBuilder, ContextWatch};
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Capability, Package};
use serde_json::json;

fn hello() -> Vec<u8> {
    let manifest = std::fs::read(examples_dir().join("hello/plugin.toml")).expect("manifest");
    let component = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    Package::new(manifest, component)
        .expect("package")
        .to_archive()
        .expect("archive")
}

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("name")
}

/// A module whose install fails, so the build fails after the context was made.
struct FailingInstall;

#[async_trait::async_trait]
impl corlith_kernel::Module for FailingInstall {
    fn name(&self) -> &'static str {
        "failing_install"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }
    async fn install(&self, _ctx: &corlith_kernel::AppContext) -> corlith_core::Result<()> {
        Err(corlith_core::Error::internal("install failed on purpose"))
    }
}

struct Watches {
    context: ContextWatch,
    hooks: Weak<HookBus>,
    db: DbWatch,
}

impl Watches {
    fn all_freed(&self) -> bool {
        !self.context.alive() && self.hooks.upgrade().is_none() && !self.db.alive()
    }
}

/// Aborted background tasks are dropped by the runtime shortly after; wait for that.
async fn freed(watches: &Watches) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if watches.all_freed() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    watches.all_freed()
}

fn builder(db: Db, plugins: &std::path::Path) -> AppBuilder {
    AppBuilder::testing(db)
        .plugins_dir(plugins)
        .settings(|settings| settings.plugins.allow_unsigned = true)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropped_applications_free_their_context_pool_and_hook_bus() {
    let url = test_database_url().expect("a test database URL");
    let database = TestDatabase::create(&url).await.expect("database");
    let plugins = tempfile::tempdir().expect("plugin dir");

    for round in 0..6 {
        // A pool of its own, so nothing but the application holds it.
        let db = database.reconnect().await.expect("pool");
        let app = builder(db, plugins.path()).build().await.expect("builds");
        let ctx = app.context().clone();
        if round == 0 {
            // A running plugin: its hook handlers reach the bus again through the host.
            corlith_kernel::governance::plugins::install(
                &ctx,
                &corlith_kernel::governance::Actor::testing_operator(),
                &hello(),
            )
            .await
            .expect("installed");
            let review = ctx.plugins.review(&name("hello")).await.expect("review");
            let granted: std::collections::BTreeSet<Capability> = ["log", "kv"]
                .iter()
                .map(|c| c.parse().expect("capability"))
                .collect();
            corlith_kernel::governance::plugins::enable(
                &ctx,
                &corlith_kernel::governance::Actor::testing_operator(),
                None,
                &name("hello"),
                granted,
                &review.consent_sha256,
                &[],
            )
            .await
            .expect("enabled");
        }
        assert!(
            ctx.hooks
                .providers("page.props")
                .contains(&"plugin:hello".to_owned()),
            "round {round}: the plugin runs"
        );
        // Use the application: the kernel's own entity handlers run for a principal.
        let anonymous = ctx.access.principal_for(None).await.expect("principal");
        ctx.entity_access
            .query(&anonymous, EntityQuery::new(name("content")))
            .await
            .expect("query");
        assert_eq!(
            ctx.hooks.filter("page.props", json!({})).await["hello"],
            json!("Hello, world!")
        );
        let watches = Watches {
            context: ctx.watch(),
            hooks: Arc::downgrade(&ctx.hooks),
            db: ctx.db.watch(),
        };
        // A router outlives the application: everything stays, hooks included (a closed
        // bus would veto, never let a query through unchecked).
        let router = app.router();
        drop(ctx);
        drop(app);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(watches.context.alive() && !watches.hooks.upgrade().expect("bus").is_empty());
        drop(router);
        assert!(
            freed(&watches).await,
            "round {round}: context {}, hook bus {}, pool {} still alive",
            watches.context.alive(),
            watches.hooks.upgrade().is_some(),
            watches.db.alive()
        );
    }

    // The command-line path (`setup`, no HTTP stack) frees everything too.
    let db = database.reconnect().await.expect("pool");
    let setup = builder(db, plugins.path()).setup().await.expect("setup");
    let watches = Watches {
        context: setup.context().watch(),
        hooks: Arc::downgrade(&setup.context().hooks),
        db: setup.context().db.watch(),
    };
    drop(setup);
    assert!(freed(&watches).await, "setup freed");

    // A build that fails half way — after the hooks are registered and the context exists
    // (a module's install fails) — frees what it made.
    let db = database.reconnect().await.expect("pool");
    let db_watch = db.watch();
    let failed = builder(db, plugins.path())
        .module(FailingInstall)
        .build()
        .await;
    assert!(failed.is_err());
    drop(failed);
    let deadline = Instant::now() + Duration::from_secs(5);
    while db_watch.alive() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!db_watch.alive(), "a failed build keeps nothing");

    database.drop_database().await.expect("dropped");
}
