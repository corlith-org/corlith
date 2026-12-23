//! The `#[corlith_db::test]` harness itself: a fresh database per test, dropped afterwards
//! even when the test panics.

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};

use corlith_db::testing::{TestDatabase, explain, run, skipped, test_database_url};
use corlith_db::{Db, SqlxPool};

/// Where the test database lives: its name on a server, or its file for SQLite.
async fn location(db: &Db) -> String {
    match db.sqlx_pool().expect("a pool") {
        SqlxPool::Postgres(pool) => {
            sqlx::query_as::<_, (String,)>("SELECT current_database()")
                .fetch_one(pool)
                .await
                .expect("name")
                .0
        }
        SqlxPool::MySql(pool) => {
            sqlx::query_as::<_, (String,)>("SELECT DATABASE()")
                .fetch_one(pool)
                .await
                .expect("name")
                .0
        }
        SqlxPool::Sqlite(pool) => {
            sqlx::query_as::<_, (i64, String, String)>("PRAGMA database_list")
                .fetch_one(pool)
                .await
                .expect("file")
                .2
        }
    }
}

/// Whether the database a test used still exists.
async fn still_exists(location: &str) -> bool {
    let url = test_database_url().expect("a test database URL");
    if url.starts_with("sqlite") {
        return std::path::Path::new(location).exists();
    }
    let server = TestDatabase::create(&url).await.expect("a probe database");
    let db = server.db();
    let found = match db.sqlx_pool().expect("a pool") {
        SqlxPool::Postgres(pool) => sqlx::query("SELECT 1 FROM pg_database WHERE datname = $1")
            .bind(location)
            .fetch_optional(pool)
            .await
            .expect("query")
            .is_some(),
        SqlxPool::MySql(pool) => {
            sqlx::query("SELECT 1 FROM information_schema.schemata WHERE schema_name = ?")
                .bind(location)
                .fetch_optional(pool)
                .await
                .expect("query")
                .is_some()
        }
        SqlxPool::Sqlite(_) => unreachable!("handled above"),
    };
    server.drop_database().await.expect("drop the probe");
    found
}

#[test]
fn each_test_gets_a_fresh_database_that_is_dropped_even_after_a_panic() {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    for _ in 0..2 {
        let seen = seen.clone();
        run("fresh", move |db| async move {
            let name = location(&db).await;
            assert!(!db.table_exists("leftover").await.expect("query"), "empty");
            let create = match db.sqlx_pool().expect("a pool") {
                SqlxPool::Postgres(pool) => sqlx::query("CREATE TABLE leftover (id INT)")
                    .execute(pool)
                    .await
                    .map(drop),
                SqlxPool::MySql(pool) => sqlx::query("CREATE TABLE leftover (id INT)")
                    .execute(pool)
                    .await
                    .map(drop),
                SqlxPool::Sqlite(pool) => sqlx::query("CREATE TABLE leftover (id INT)")
                    .execute(pool)
                    .await
                    .map(drop),
            };
            create.expect("create");
            seen.lock().expect("lock").push(name);
        })
        .expect("harness");
    }

    let panicked_in = Arc::new(Mutex::new(String::new()));
    let recorded = panicked_in.clone();
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        run("panics", move |db| async move {
            *recorded.lock().expect("lock") = location(&db).await;
            panic!("the test body failed");
        })
    }));
    let payload = outcome.expect_err("the panic is re-raised");
    assert_eq!(
        payload.downcast_ref::<&str>().copied(),
        Some("the test body failed")
    );

    let mut names = seen.lock().expect("lock").clone();
    names.push(panicked_in.lock().expect("lock").clone());
    assert_eq!(names.len(), 3);
    assert!(names.iter().all(|name| !name.is_empty()));
    assert!(names[0] != names[1], "a fresh database per test");
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    for name in names {
        assert!(!runtime.block_on(still_exists(&name)), "{name} was dropped");
    }
}

#[tokio::test]
async fn unknown_url_schemes_are_refused() {
    let error = TestDatabase::create("oracle://x")
        .await
        .expect_err("refused");
    assert!(matches!(error, corlith_core::Error::Config(_)));
}

/// A killed test process leaves its database behind; the sweep drops leftovers over an hour
/// old (and old-style names) that nobody is connected to, and keeps recent or connected ones.
#[tokio::test]
// The test creates databases with generated names, as a killed run would leave them.
#[allow(clippy::disallowed_types)]
async fn the_sweep_drops_old_unconnected_leftovers_only() {
    let url = test_database_url().expect("a test database URL");
    if url.starts_with("sqlite") {
        // SQLite leftovers are directories in the temporary directory.
        let old = std::env::temp_dir().join("corlith_test_sweep_probe");
        std::fs::create_dir_all(&old).expect("dir");
        let dropped = corlith_db::testing::sweep(&url).await.expect("sweep");
        // Just created: not over an hour old, so kept.
        assert!(!dropped.contains(&"corlith_test_sweep_probe".to_owned()));
        assert!(old.exists());
        std::fs::remove_dir_all(&old).expect("cleanup");
        return;
    }
    let uuid = uuid::Uuid::new_v4().simple().to_string();
    let stale = format!("corlith_test_1000_{uuid}");
    let fresh = format!(
        "corlith_test_{}_{uuid}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_secs()
    );
    let probe = TestDatabase::create(&url)
        .await
        .expect("an admin connection");
    let db = probe.db();
    for name in [&stale, &fresh] {
        // Generated names: hex digits, digits and underscores only.
        match db.sqlx_pool().expect("a pool") {
            SqlxPool::Postgres(pool) => {
                sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE \"{name}\"")))
                    .execute(pool)
                    .await
                    .expect("create");
            }
            SqlxPool::MySql(pool) => {
                sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE `{name}`")))
                    .execute(pool)
                    .await
                    .expect("create");
            }
            SqlxPool::Sqlite(_) => unreachable!("handled above"),
        }
    }
    let dropped = corlith_db::testing::sweep(&url).await.expect("sweep");
    assert!(dropped.contains(&stale), "{dropped:?}");
    assert!(!dropped.contains(&fresh), "recent ones are kept");
    assert!(!still_exists(&stale).await);
    assert!(still_exists(&fresh).await);
    // The probe's own database is recent and connected: never swept.
    assert!(!dropped.contains(&location(&db).await));
    match db.sqlx_pool().expect("a pool") {
        SqlxPool::Postgres(pool) => {
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP DATABASE \"{fresh}\"")))
                .execute(pool)
                .await
                .expect("drop");
        }
        SqlxPool::MySql(pool) => {
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP DATABASE `{fresh}`")))
                .execute(pool)
                .await
                .expect("drop");
        }
        SqlxPool::Sqlite(_) => unreachable!("handled above"),
    }
    probe.drop_database().await.expect("dropped");
}

/// Says that it is skipped, when the next test runs it.
#[test]
fn says_that_it_is_skipped_when_asked() {
    if std::env::var_os("CORLITH_SAYS_SKIPPED").is_some() {
        skipped("says_that_it_is_skipped_when_asked", "nothing to check");
    }
}

/// Fifty-fifth review AV1: a run that checked nothing passes, and says so without `--nocapture`.
#[test]
fn a_skipped_test_is_seen_in_the_output_of_a_run_that_passes() {
    let run = std::process::Command::new(std::env::current_exe().expect("this test program"))
        .args(["--exact", "says_that_it_is_skipped_when_asked"])
        .env("CORLITH_SAYS_SKIPPED", "1")
        .output()
        .expect("runs");
    assert!(run.status.success());
    let shown = String::from_utf8_lossy(&run.stderr);
    assert!(
        shown.contains("skipped: says_that_it_is_skipped_when_asked: nothing to check\n"),
        "{shown}"
    );
}

/// Fifty-fifth review AV1: a plan is asked for without running the statement, and names how the
/// table is read.
#[corlith_db::test]
async fn a_statement_is_explained(db: Db) {
    let made = corlith_db::testing::execute_raw(&db, "CREATE TABLE planned (id INT PRIMARY KEY)");
    made.await.expect("created");
    let statement = corlith_db::sea_query::Query::select()
        .column("id")
        .from("planned")
        // Not one key: MySQL looks that up while it plans, and finding no row names no table.
        .and_where(corlith_db::sea_query::ExprTrait::gt(
            corlith_db::sea_query::Expr::col("id"),
            7,
        ))
        .to_owned();
    let plan = explain(&db, &statement).await.expect("a plan");
    let guarded = db.guarded(&["planned"]);
    assert!(explain(&guarded, &statement).await.is_err(), "guarded");
    let says = plan.iter().flat_map(|row| row.values());
    assert!(
        says.into_iter().any(|text| text.contains("planned")),
        "{plan:?}"
    );
}
