//! The forty-ninth review (docs/security/reviews): turns at the database and the site's
//! connections. It asserts what should hold; without the fix of its finding it fails.

use std::time::{Duration, Instant};

use corlith_core::Identifier;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::testing::{TestDatabase, test_database_url};
use corlith_kernel::AppBuilder;
use corlith_kernel::governance::{Actor, plugins};
use corlith_plugin::Package;
use corlith_plugin::testing::example_guest;
use serde_json::json;

const MANIFEST: &str = "id = \"hostile\"\nname = \"hostile\"\nversion = \"1.0.0\"\n\
    api_version = \"0.3\"\ncapabilities = [\"kv\"]\n\n[[hooks]]\nname = \"hostile.kv_deny\"\n";

/// A call that runs out of time gives its turn back at once, but the connection it used is only
/// free when the statement it left behind has ended (on SQLite the write lock's own wait of five
/// seconds, elsewhere when the writer lets the row go; sqlx tests a connection before it takes it
/// back). So a turn has to be kept as long, or the next calls take the rest.
#[tokio::test(flavor = "multi_thread")]
async fn ap3_calls_that_time_out_leave_the_site_a_connection() {
    leave_the_site_a_connection(&["hostile"]).await;
}

/// The same from two plugins. One alone holds at most half of all turns, which leaves the site a
/// connection even if turns come back too early; two between them would take every one.
#[tokio::test(flavor = "multi_thread")]
async fn ap3_nor_do_those_of_two_plugins_together() {
    leave_the_site_a_connection(&["hostile", "second"]).await;
}

async fn leave_the_site_a_connection(ids: &[&str]) {
    let url = test_database_url().expect("a server");
    // As many as a site has by default.
    let database = TestDatabase::create_sized(&url, 10)
        .await
        .expect("a database");
    let app = AppBuilder::testing(database.db())
        .settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.database.max_connections = 10;
        })
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let wasm = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let operator = Actor::testing_operator();
    let mut attackers = Vec::new();
    for id in ids {
        let manifest = MANIFEST.replace("hostile", id);
        let package = Package::new(manifest.into(), wasm.clone())
            .expect("a package")
            .to_archive()
            .expect("packs");
        let id = Identifier::new(*id).expect("id");
        plugins::install(ctx, &operator, &package)
            .await
            .expect("installs");
        let review = ctx.plugins.review(&id).await.expect("review");
        let granted = std::collections::BTreeSet::from(["kv".parse().expect("capability")]);
        let consent = &review.consent_sha256;
        plugins::enable(ctx, &operator, None, &id, granted, consent, &[])
            .await
            .expect("enabled");
        // The row its calls write.
        ctx.plugins
            .manager()
            .call_hook(&id, &format!("{id}.kv_deny"), json!({}))
            .await
            .expect("makes the row");
        attackers.push(id);
    }

    // Somebody writes for a while: an import, a backup.
    // On SQLite one writer excludes all; elsewhere it holds the rows the calls write.
    let mut writer = database.db().begin_write().await.expect("the write lock");
    let touch = Query::update()
        .table("kv")
        .value("size", Expr::col("size"))
        .and_where(Expr::col("key").eq("deny_access"))
        .to_owned();
    assert_eq!(
        writer.execute(&touch).await.expect("locks them"),
        ids.len() as u64
    );
    let mut calls = tokio::task::JoinSet::new();
    let started = Instant::now();
    // Two calls of each class and plugin, as many as have a turn, and the same again when they timed out:
    // four faults in a class, one too few for its breaker.
    for then in [2_300, 500] {
        for class in ["anonymous", "unattributed", "authenticated", "system"] {
            for id in attackers.iter().chain(&attackers) {
                let (manager, id) = (ctx.plugins.manager(), id.clone());
                let payload = match class {
                    "unattributed" => json!({}),
                    class => json!({ "principal_class": class }),
                };
                calls.spawn(async move {
                    manager
                        .call_hook(&id, &format!("{id}.kv_deny"), payload)
                        .await
                });
            }
        }
        tokio::time::sleep(Duration::from_millis(then)).await;
    }
    eprintln!(
        "the first statements end at about 5 s; now {:?}",
        started.elapsed()
    );
    // Reading needs no write lock, only a connection.
    let asked = Instant::now();
    let read = tokio::time::timeout(Duration::from_secs(20), ctx.config.get("app.none")).await;
    let waited = asked.elapsed();
    read.expect("answered").expect("reads");
    writer.rollback().await.expect("rolled back");
    while let Some(call) = calls.join_next().await {
        eprintln!("{:?}", call.expect("joined").map_err(|e| e.to_string()));
    }
    database.drop_database().await.expect("dropped");
    assert!(
        waited < Duration::from_millis(300),
        "a read waited {waited:?} for a connection"
    );
}

/// Saving an item takes no turn, since it may run other plugins' hooks, and its statements are not
/// told how long the call has. Calls of one plugin that time out while somebody else writes leave
/// the site a connection all the same.
#[tokio::test(flavor = "multi_thread")]
async fn ap11_saves_that_time_out_leave_the_site_a_connection() {
    let url = test_database_url().expect("a server");
    let database = TestDatabase::create_sized(&url, 10)
        .await
        .expect("a database");
    let app = AppBuilder::testing(database.db())
        .settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.database.max_connections = 10;
        })
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let capability = "entity:write:content";
    let manifest = MANIFEST
        .replace("[\"kv\"]", &format!("[\"{capability}\"]"))
        .replace("kv_deny", "entity_save");
    let wasm = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let package = Package::new(manifest.into(), wasm)
        .expect("a package")
        .to_archive()
        .expect("packs");
    let operator = Actor::testing_operator();
    let id = Identifier::new("hostile").expect("id");
    plugins::install(ctx, &operator, &package)
        .await
        .expect("installs");
    let review = ctx.plugins.review(&id).await.expect("review");
    let granted = std::collections::BTreeSet::from([capability.parse().expect("capability")]);
    let consent = &review.consent_sha256;
    plugins::enable(ctx, &operator, None, &id, granted, consent, &[])
        .await
        .expect("enabled");
    let entity = json!({ "subtype": "article", "title": "One", "status": true });
    let save = |class: &str| {
        let (manager, id) = (ctx.plugins.manager(), id.clone());
        let payload = json!({ "principal_class": class, "entity": entity });
        async move {
            let hook = "hostile.entity_save";
            manager.call_hook(&id, hook, payload).await
        }
    };
    save("system").await.expect("saves when nobody writes");

    let mut writer = database.db().begin_write().await.expect("the write lock");
    // Where writers do not wait for each other: the row that every save changes.
    let mut every_save = Query::update();
    every_save
        .table("decision_epoch")
        .value("epoch", Expr::col("epoch").add(1))
        .and_where(Expr::col("id").eq(1));
    writer.execute(&every_save).await.expect("locked");
    let mut calls = tokio::task::JoinSet::new();
    // Four at once in each of three classes: one too few for a breaker.
    for class in ["anonymous", "authenticated", "system"] {
        for _ in 0..4 {
            calls.spawn(save(class));
        }
    }
    tokio::time::sleep(Duration::from_millis(2_300)).await;
    let asked = Instant::now();
    let read = tokio::time::timeout(Duration::from_secs(20), ctx.config.get("app.none")).await;
    let waited = asked.elapsed();
    read.expect("answered").expect("reads");
    while let Some(call) = calls.join_next().await {
        let ended = call.expect("joined").map_err(|error| error.to_string());
        assert!(ended.is_err(), "none could save");
    }
    writer.rollback().await.expect("rolled back");
    let stored: Vec<(String,)> = database
        .db()
        .fetch_all(&Query::select().column("title").from("entities").to_owned())
        .await
        .expect("reads");
    let ones = stored.iter().filter(|(title,)| title == "One").count();
    assert_eq!(ones, 1, "a save that was cut off left something");
    database.drop_database().await.expect("dropped");
    assert!(
        waited < Duration::from_millis(300),
        "a read waited {waited:?} for a connection"
    );
}
