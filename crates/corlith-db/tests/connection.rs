//! `Db::connect` settings, transactions and SQLite write locking, on the backend
//! `TEST_DATABASE_URL` selects.

use std::time::{Duration, Instant};

use corlith_core::Error;
use corlith_core::settings::DatabaseSettings;
use corlith_db::schema::{Column, Migration, Step, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
use corlith_db::{Backend, Db, Dialect, SQLITE_BUSY_TIMEOUT, SqlxPool};

const NOTES: Migration = Migration::new(
    "test",
    "0001_notes",
    &[Step::CreateTable(
        Table::new("notes")
            .columns(&[
                Column::new("id", Type::Int),
                Column::new("body", Type::Text { max: Some(100) }),
            ])
            .primary_key(&["id"]),
    )],
);

fn insert(id: i32) -> corlith_db::sea_query::InsertStatement {
    Query::insert()
        .into_table("notes")
        .columns(["id", "body"])
        .values_panic([id.into(), format!("note {id}").into()])
        .to_owned()
}

async fn count(db: &Db) -> i64 {
    let (n,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .from("notes")
                .to_owned(),
        )
        .await
        .expect("count");
    n
}

#[corlith_db::test]
async fn every_connection_gets_the_configured_session(db: Db) {
    // Hold several connections at once so more than one is checked.
    match db.sqlx_pool().expect("a pool") {
        SqlxPool::Postgres(pool) => {
            let mut a = pool.acquire().await.expect("a");
            let mut b = pool.acquire().await.expect("b");
            for conn in [&mut a, &mut b] {
                let (isolation,): (String,) = sqlx::query_as("SHOW transaction_isolation")
                    .fetch_one(&mut **conn)
                    .await
                    .expect("isolation");
                assert_eq!(isolation, "read committed");
            }
        }
        SqlxPool::MySql(pool) => {
            let mut a = pool.acquire().await.expect("a");
            let mut b = pool.acquire().await.expect("b");
            for conn in [&mut a, &mut b] {
                let row: (String, String, String, String) = sqlx::query_as(
                    "SELECT @@SESSION.transaction_isolation, @@SESSION.time_zone, \
                     @@SESSION.character_set_connection, @@SESSION.collation_connection",
                )
                .fetch_one(&mut **conn)
                .await
                .expect("session variables");
                assert_eq!(
                    row,
                    (
                        "READ-COMMITTED".to_owned(),
                        "+00:00".to_owned(),
                        "utf8mb4".to_owned(),
                        "utf8mb4_bin".to_owned()
                    )
                );
            }
        }
        SqlxPool::Sqlite(pool) => {
            let mut a = pool.acquire().await.expect("a");
            let mut b = pool.acquire().await.expect("b");
            for conn in [&mut a, &mut b] {
                let (journal,): (String,) = sqlx::query_as("PRAGMA journal_mode")
                    .fetch_one(&mut **conn)
                    .await
                    .expect("journal_mode");
                let (foreign_keys,): (i64,) = sqlx::query_as("PRAGMA foreign_keys")
                    .fetch_one(&mut **conn)
                    .await
                    .expect("foreign_keys");
                let (busy,): (i64,) = sqlx::query_as("PRAGMA busy_timeout")
                    .fetch_one(&mut **conn)
                    .await
                    .expect("busy_timeout");
                assert_eq!(journal, "wal");
                assert_eq!(foreign_keys, 1);
                assert_eq!(
                    u128::try_from(busy).expect("positive"),
                    SQLITE_BUSY_TIMEOUT.as_millis()
                );
            }
        }
    }
}

#[corlith_db::test]
async fn reports_its_backend_and_dialect(db: Db) {
    let url = corlith_db::testing::test_database_url().expect("a test database URL");
    let expected = match db.sqlx_pool().expect("a pool") {
        SqlxPool::MySql(pool) => {
            let (version,): (String,) = sqlx::query_as("SELECT VERSION()")
                .fetch_one(pool)
                .await
                .expect("version");
            if version.contains("MariaDB") {
                Backend::MariaDb
            } else {
                Backend::MySql
            }
        }
        _ if url.starts_with("sqlite") => Backend::Sqlite,
        _ => Backend::Postgres,
    };
    assert_eq!(db.backend(), expected, "{}", expected.name());
    assert_eq!(db.dialect(), expected.dialect());
    let tx = db.begin().await.expect("begin");
    assert_eq!((tx.backend(), tx.dialect()), (db.backend(), db.dialect()));
    tx.rollback().await.expect("rollback");
}

#[corlith_db::test]
async fn transactions_commit_roll_back_and_isolate(db: Db) {
    db.migrate(&[NOTES]).await.expect("migrates");
    assert!(db.table_exists("notes").await.expect("exists"));
    assert!(!db.table_exists("nope").await.expect("exists"));

    let mut tx = db.begin().await.expect("begin");
    assert_eq!(tx.execute(&insert(1)).await.expect("insert"), 1);
    // Uncommitted rows are invisible to other connections...
    assert_eq!(count(&db).await, 0);
    // ...and visible inside the transaction.
    let (n,): (i64,) = tx
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .from("notes")
                .to_owned(),
        )
        .await
        .expect("count in tx");
    assert_eq!(n, 1);
    tx.rollback().await.expect("rollback");
    assert_eq!(count(&db).await, 0);

    let mut tx = db.begin().await.expect("begin");
    tx.execute(&insert(2)).await.expect("insert");
    tx.commit().await.expect("commit");
    assert_eq!(count(&db).await, 1);

    // Dropping without commit rolls back.
    {
        let mut tx = db.begin_write().await.expect("begin_write");
        tx.execute(&insert(3)).await.expect("insert");
    }
    assert_eq!(count(&db).await, 1);

    let mut tx = db.begin_write().await.expect("begin_write");
    let rows: Vec<(i32, String)> = tx
        .fetch_all(
            &Query::select()
                .columns(["id", "body"])
                .from("notes")
                .to_owned(),
        )
        .await
        .expect("rows");
    assert_eq!(rows, [(2, "note 2".to_owned())]);
    let missing: Option<(i32,)> = tx
        .fetch_optional(
            &Query::select()
                .column("id")
                .from("notes")
                .and_where(Expr::col("id").eq(99))
                .to_owned(),
        )
        .await
        .expect("query");
    assert!(missing.is_none());
    let not_found = tx
        .fetch_one::<(i32,)>(
            &Query::select()
                .column("id")
                .from("notes")
                .and_where(Expr::col("id").eq(99))
                .to_owned(),
        )
        .await;
    assert!(matches!(not_found, Err(Error::NotFound(_))));
    tx.execute(&insert(4)).await.expect("insert");
    tx.commit().await.expect("commit");
    assert_eq!(count(&db).await, 2);
}

/// The claim behind `begin_write`: a deferred SQLite transaction that reads and then writes
/// fails with `SQLITE_BUSY` at once — the busy timeout does not help — when another writer
/// committed in between. `BEGIN IMMEDIATE` instead queues the second writer.
#[corlith_db::test]
async fn sqlite_writers_queue_behind_begin_write(db: Db) {
    db.migrate(&[NOTES]).await.expect("migrates");
    let read = Query::select().column("id").from("notes").to_owned();
    if db.backend() != Backend::Sqlite {
        // Elsewhere `begin_write` is an ordinary transaction.
        let mut tx = db.begin_write().await.expect("begin_write");
        tx.fetch_all::<(i32,)>(&read).await.expect("read");
        tx.execute(&insert(1)).await.expect("write");
        tx.commit().await.expect("commit");
        return;
    }

    // Deferred: read, let another writer commit, then try to write.
    let mut deferred = db.begin().await.expect("begin");
    deferred.fetch_all::<(i32,)>(&read).await.expect("read");
    let mut other = db.begin_write().await.expect("other writer");
    other.execute(&insert(1)).await.expect("other writes");
    other.commit().await.expect("other commits");
    let started = Instant::now();
    let failed = deferred.execute(&insert(2)).await;
    assert!(
        matches!(&failed, Err(Error::Storage(m)) if m.contains("database is locked") || m.contains("busy")),
        "{failed:?}"
    );
    assert!(
        started.elapsed() < SQLITE_BUSY_TIMEOUT / 2,
        "failed without waiting for the busy timeout"
    );
    deferred.rollback().await.expect("rollback");

    // Immediate: the second writer waits for the first to commit, then succeeds.
    let mut first = db.begin_write().await.expect("first writer");
    first.fetch_all::<(i32,)>(&read).await.expect("read");
    let second_db = db.clone();
    let second = tokio::spawn(async move {
        let started = Instant::now();
        let mut second = second_db.begin_write().await.expect("second writer");
        let waited = started.elapsed();
        second
            .fetch_all::<(i32,)>(&Query::select().column("id").from("notes").to_owned())
            .await
            .expect("read");
        second.execute(&insert(3)).await.expect("second writes");
        second.commit().await.expect("second commits");
        waited
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    first.execute(&insert(2)).await.expect("first writes");
    first.commit().await.expect("first commits");
    let waited = second.await.expect("second task");
    assert!(
        waited >= Duration::from_millis(250),
        "second writer queued: {waited:?}"
    );
    assert_eq!(count(&db).await, 3);
}

/// A write that misses its turn for longer than SQLite itself waits is asked for again instead of
/// failing ("database is locked", which visitors saw as a server error under load): one statement,
/// and a transaction that begins.
#[corlith_db::test]
async fn sqlite_writes_outwait_a_rush(db: Db) {
    db.migrate(&[NOTES]).await.expect("migrates");
    if db.backend() != Backend::Sqlite {
        return;
    }
    let mut busy = db.begin_write().await.expect("a long write");
    busy.execute(&insert(1)).await.expect("written");
    let (one, other) = (db.clone(), db.clone());
    let alone = tokio::spawn(async move { one.execute(&insert(2)).await });
    let begun = tokio::spawn(async move {
        let mut tx = other.begin_write().await?;
        tx.execute(&insert(3)).await?;
        tx.commit().await
    });
    // Whoever has less time than that is told in time.
    let short = std::time::Duration::from_millis(300);
    let started = Instant::now();
    let deadline = Instant::now() + short;
    let refused = corlith_core::deadline::within(deadline, async { db.execute(&insert(4)).await });
    refused.await.expect_err("no time to wait");
    assert!(started.elapsed() < SQLITE_BUSY_TIMEOUT / 2);

    tokio::time::sleep(SQLITE_BUSY_TIMEOUT + short).await;
    busy.commit().await.expect("committed");
    let written = alone.await.expect("joined").expect("the statement waited");
    assert_eq!(written, 1, "once");
    begun
        .await
        .expect("joined")
        .expect("the transaction waited");
    assert_eq!(count(&db).await, 3);
}

#[tokio::test]
async fn connect_refuses_unknown_schemes_and_bad_urls() {
    let settings = |url: &str| DatabaseSettings {
        url: url.to_owned(),
        max_connections: 1,
        ..DatabaseSettings::default()
    };
    let unknown = Db::connect(&settings("oracle://scott:tiger@db/orcl")).await;
    assert!(matches!(&unknown, Err(Error::Config(m)) if !m.contains("tiger")));
    // Failures that do not need a retry loop (a server that does not answer is covered by
    // `connect_gives_up_after_the_connect_timeout`).
    for url in [
        "postgres://nobody:x@127.0.0.1:99999/none",
        "mysql://nobody:x@127.0.0.1:99999/none",
    ] {
        let result = Db::connect(&settings(url)).await;
        assert!(matches!(result, Err(Error::Storage(_))), "{url}");
    }
    // SQLite itself says only that it cannot open the file: the folder is named, and not made.
    let missing = Db::connect(&settings("sqlite:///definitely/not/a/dir/x.db")).await;
    assert!(
        matches!(&missing, Err(Error::Config(m)) if m.contains("definitely") && m.contains("make it")),
        "{missing:?}"
    );
    assert!(!std::path::Path::new("/definitely").exists());
}

#[tokio::test]
async fn connect_opens_a_sqlite_file_and_creates_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("app.db");
    let url = format!("sqlite://{}", path.display().to_string().replace('\\', "/"));
    let db = Db::connect(&DatabaseSettings {
        url,
        max_connections: 2,
        ..DatabaseSettings::default()
    })
    .await
    .expect("connects");
    assert_eq!(db.backend(), Backend::Sqlite);
    assert_eq!(db.dialect(), Dialect::Sqlite);
    db.migrate(&[NOTES]).await.expect("migrates");
    db.close().await;
    assert!(path.exists());
}

#[tokio::test]
async fn connect_reaches_the_configured_test_server() {
    let url = corlith_db::testing::test_database_url().expect("a test database URL");
    if url.starts_with("sqlite") {
        return; // Covered by connect_opens_a_sqlite_file_and_creates_it.
    }
    let db = Db::connect(&DatabaseSettings {
        url,
        max_connections: 1,
        ..DatabaseSettings::default()
    })
    .await
    .expect("connects");
    assert!(!db.table_exists("definitely_absent").await.expect("query"));
    db.close().await;
}

/// A server that accepts connections but never answers: connecting fails after
/// `connect_timeout_secs`, not after the pool's default 30 s.
#[tokio::test]
async fn connect_gives_up_after_the_connect_timeout() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener");
    let port = listener.local_addr().expect("address").port();
    let silent = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });
    for url in [
        format!("postgres://u:p@127.0.0.1:{port}/db"),
        format!("mysql://u:p@127.0.0.1:{port}/db"),
    ] {
        let started = std::time::Instant::now();
        let result = Db::connect(&DatabaseSettings {
            url: url.clone(),
            max_connections: 1,
            connect_timeout_secs: 1,
            ..DatabaseSettings::default()
        })
        .await;
        assert!(matches!(result, Err(Error::Storage(_))), "{url}");
        let took = started.elapsed();
        assert!(took < Duration::from_secs(10), "{url} took {took:?}");
    }
    silent.abort();
}

/// Third review T11: the SQLite database and its WAL/SHM files are readable by their
/// owner only, whatever the process umask (and an existing readable file is narrowed).
#[cfg(unix)]
#[tokio::test]
async fn t11_sqlite_files_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("site.db");
    let settings = DatabaseSettings {
        url: format!("sqlite://{}", path.display()),
        ..DatabaseSettings::default()
    };
    let db = Db::connect(&settings).await.expect("connects");
    db.migrate(&[NOTES])
        .await
        .expect("writes, so the WAL exists");
    assert!(path.exists(), "the database file exists");
    let mut checked = 0;
    for suffix in ["", "-wal", "-shm"] {
        let file = dir.path().join(format!("site.db{suffix}"));
        if let Ok(metadata) = std::fs::metadata(&file) {
            checked += 1;
            assert_eq!(
                metadata.permissions().mode() & 0o077,
                0,
                "{}",
                file.display()
            );
        }
    }
    assert!(
        checked >= 2,
        "the database and its WAL were checked ({checked} files)"
    );
    db.close().await;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let db = Db::connect(&settings).await.expect("reconnects");
    let mode = std::fs::metadata(&path).expect("file").permissions().mode();
    assert_eq!(mode & 0o077, 0, "narrowed on open");
    db.close().await;
}

/// The lock-wait bound of the connection's session as the server reports it (`None` on SQLite,
/// which has none).
/// The server's id of the connection `select` runs on (its session).
fn session_id(dialect: Dialect) -> corlith_db::sea_query::SelectStatement {
    let sql = match dialect {
        Dialect::Postgres => "CAST(pg_backend_pid() AS BIGINT)",
        _ => "CAST(CONNECTION_ID() AS SIGNED)",
    };
    Query::select()
        .expr(
            corlith_db::frag(
                dialect,
                sql,
                std::iter::empty::<corlith_db::sea_query::Value>(),
            )
            .expect("sql"),
        )
        .to_owned()
}

async fn lock_wait_setting(db: &Db) -> Option<String> {
    let sql = match db.dialect() {
        Dialect::Postgres => "current_setting('lock_timeout')",
        Dialect::MySql => "CAST(@@SESSION.innodb_lock_wait_timeout AS CHAR)",
        Dialect::Sqlite => return None,
    };
    let (value,): (String,) = db
        .fetch_one(
            &Query::select()
                .expr(
                    corlith_db::frag(
                        db.dialect(),
                        sql,
                        std::iter::empty::<corlith_db::sea_query::Value>(),
                    )
                    .expect("sql"),
                )
                .to_owned(),
        )
        .await
        .expect("read");
    Some(value)
}

/// [`lock_wait_setting`] inside `tx`.
async fn lock_wait_in(tx: &mut corlith_db::Tx) -> String {
    let sql = match tx.dialect() {
        Dialect::Postgres => "current_setting('lock_timeout')",
        _ => "CAST(@@SESSION.innodb_lock_wait_timeout AS CHAR)",
    };
    let (value,): (String,) = tx
        .fetch_one(
            &Query::select()
                .expr(
                    corlith_db::frag(
                        tx.dialect(),
                        sql,
                        std::iter::empty::<corlith_db::sea_query::Value>(),
                    )
                    .expect("sql"),
                )
                .to_owned(),
        )
        .await
        .expect("read");
    value
}

/// Twenty-seventh review, S2 containment and T3: a transaction's bound on its lock waits does
/// not outlive it on the pooled connection — whether it commits, rolls back or is dropped half
/// way (a cancelled task) — on PostgreSQL (`SET LOCAL`) and MySQL/MariaDB (the session's value,
/// set back as the pool hands the connection out). The pool holds one connection, so each next
/// use is the same connection. A scope bounded the way the gate is (`Scope::begin_within`)
/// leaves nothing either.
#[tokio::test]
async fn a_bound_on_lock_waits_ends_with_its_transaction() {
    let url = corlith_db::testing::test_database_url().expect("a test database URL");
    if url.starts_with("sqlite") {
        return; // No lock-wait setting: a writer waits up to the busy timeout.
    }
    let db = Db::connect(&DatabaseSettings {
        url,
        max_connections: 1,
        ..DatabaseSettings::default()
    })
    .await
    .expect("connects");
    let default = lock_wait_setting(&db).await.expect("a setting");
    let bound = Duration::from_millis(3000);
    for ending in ["commit", "rollback", "drop"] {
        let mut tx = db.begin().await.expect("transaction");
        tx.bound_lock_waits(bound).await.expect("bounded");
        assert_ne!(lock_wait_in(&mut tx).await, default, "{ending}: bounded");
        match ending {
            "commit" => tx.commit().await.expect("committed"),
            "rollback" => tx.rollback().await.expect("rolled back"),
            _ => drop(tx),
        }
        assert_eq!(
            lock_wait_setting(&db).await.expect("a setting"),
            default,
            "the bound outlived a transaction ended by {ending}"
        );
    }
    for commit in [true, false] {
        let scope = corlith_db::Scope::begin_within(&db, Some(bound))
            .await
            .expect("scope");
        if commit {
            scope.commit().await.expect("committed");
        } else {
            drop(scope);
        }
        assert_eq!(
            lock_wait_setting(&db).await.expect("a setting"),
            default,
            "the bound outlived a scope (committed: {commit})"
        );
    }
    db.close().await;
}

/// Twenty-eighth review, missing test 6: a bounded transaction whose task is aborted while its
/// statement waits for a row lock another connection holds (cancelled mid-statement) leaves no
/// bound for the next use of the pool. It is the same server session, checked. On PostgreSQL the
/// abandoned transaction's rollback undoes `SET LOCAL` and a plain `SET` alike, so there the test
/// shows the outcome, not which of the two the code uses.
#[tokio::test]
async fn a_bounded_transaction_cancelled_mid_statement_leaves_no_bound() {
    let url = corlith_db::testing::test_database_url().expect("a test database URL");
    if url.starts_with("sqlite") {
        return; // No lock-wait setting, and no row lock to wait for.
    }
    let db = Db::connect(&DatabaseSettings {
        url: url.clone(),
        max_connections: 1,
        ..DatabaseSettings::default()
    })
    .await
    .expect("connects");
    let other = Db::connect(&DatabaseSettings {
        url,
        ..DatabaseSettings::default()
    })
    .await
    .expect("connects");
    let table = format!("cancel_probe_{}", uuid::Uuid::now_v7().simple());
    corlith_db::testing::execute_raw(
        &other,
        &format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY, v INTEGER NOT NULL)"),
    )
    .await
    .expect("created");
    corlith_db::testing::execute_raw(
        &other,
        &format!("INSERT INTO {table} (id, v) VALUES (1, 0)"),
    )
    .await
    .expect("inserted");
    let default = lock_wait_setting(&db).await.expect("a setting");
    let touch = Query::update()
        .table(&*Box::leak(table.clone().into_boxed_str()))
        .value("v", 1)
        .and_where(Expr::col("id").eq(1))
        .to_owned();
    let mut holder = other.begin().await.expect("transaction");
    holder.execute(&touch).await.expect("row locked");
    let (session, bounded_on) = tokio::sync::oneshot::channel();
    let waiting = {
        let db = db.clone();
        let touch = touch.clone();
        tokio::spawn(async move {
            let mut tx = db.begin().await.expect("transaction");
            tx.bound_lock_waits(Duration::from_secs(3))
                .await
                .expect("bounded");
            let (id,): (i64,) = tx.fetch_one(&session_id(tx.dialect())).await.expect("id");
            session.send(id).expect("sent");
            tx.execute(&touch).await
        })
    };
    let bounded_on = bounded_on.await.expect("the bounded session");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !waiting.is_finished(),
        "the statement waits for the row lock"
    );
    waiting.abort();
    assert!(waiting.await.is_err_and(|error| error.is_cancelled()));
    holder.rollback().await.expect("let go");
    // The pool's one connection is handed out again — the same server session, not a new one
    // (thirtieth review: so what is checked below is the end of the abandoned transaction and, on
    // MySQL and MariaDB, the pool's reset). There the statement ran to its end first, in a task of
    // its own (sixty-fourth review BE1).
    let (after,): (i64,) = tokio::time::timeout(
        Duration::from_secs(20),
        db.fetch_one(&session_id(db.dialect())),
    )
    .await
    .expect("the pool's connection came back")
    .expect("id");
    assert_eq!(after, bounded_on, "another session than the cancelled one");
    let next = tokio::time::timeout(Duration::from_secs(20), lock_wait_setting(&db))
        .await
        .expect("the pool's connection came back");
    assert_eq!(
        next.expect("a setting"),
        default,
        "the bound outlived a transaction cancelled mid-statement"
    );
    corlith_db::testing::execute_raw(&other, &format!("DROP TABLE {table}"))
        .await
        .expect("dropped");
    db.close().await;
    other.close().await;
}

/// Twenty-eighth review, missing test 4: a scope's bound on lock waits is set on the transaction
/// itself — refused while a savepoint is open (whose rollback could undo it), and taken again
/// once it is closed — and `None` sets it back to the server's default inside the transaction.
#[tokio::test]
async fn a_scopes_bound_on_lock_waits_is_set_on_the_transaction_and_set_back() {
    let url = corlith_db::testing::test_database_url().expect("a test database URL");
    let sqlite = url.starts_with("sqlite");
    let db = Db::connect(&DatabaseSettings {
        url,
        max_connections: 1,
        ..DatabaseSettings::default()
    })
    .await
    .expect("connects");
    let default = lock_wait_setting(&db).await;
    let bound = Duration::from_millis(3000);
    let scope = corlith_db::Scope::begin(&db).await.expect("scope");
    let handle = scope.db();
    let savepoint = handle.begin().await.expect("a savepoint");
    assert!(
        scope.bound_lock_waits(Some(bound)).await.is_err(),
        "bounded inside a savepoint"
    );
    assert!(
        scope.bound_lock_waits(None).await.is_err(),
        "set back inside a savepoint"
    );
    savepoint.commit().await.expect("released");
    scope.bound_lock_waits(Some(bound)).await.expect("bounded");
    if !sqlite {
        assert_ne!(lock_wait_setting(&handle).await, default, "bounded");
    }
    scope.bound_lock_waits(None).await.expect("set back");
    assert_eq!(
        lock_wait_setting(&handle).await,
        default,
        "None did not set the bound back to the default"
    );
    scope.commit().await.expect("committed");
    db.close().await;
}

/// Forty-ninth review AP8: a statement ends with the time of the work it is for
/// ([`corlith_core::deadline`]), whether it computes or waits for a lock another connection holds,
/// though nobody waits for it any more; and whoever has the connection next has no such limit.
#[tokio::test]
async fn a_statement_ends_with_the_time_of_its_work() {
    const LIMIT: Duration = Duration::from_millis(1000);
    /// Well beyond the limit in whole seconds, and well below every server's own.
    const SOON: Duration = Duration::from_secs(4);
    let url = corlith_db::testing::test_database_url().expect("a test database URL");
    let dir = tempfile::tempdir().expect("a directory");
    let url = if url.starts_with("sqlite") {
        format!("sqlite://{}/time.db", dir.path().display())
    } else {
        url
    };
    let connect = || async {
        Db::connect(&DatabaseSettings {
            url: url.clone(),
            max_connections: 1,
            ..DatabaseSettings::default()
        })
        .await
        .expect("connects")
    };
    let (db, other) = (connect().await, connect().await);
    let table = format!("time_probe_{}", uuid::Uuid::now_v7().simple());
    let raw = async |sql: String| corlith_db::testing::execute_raw(&other, &sql).await;
    raw(format!(
        "CREATE TABLE {table} (id INTEGER PRIMARY KEY, v INTEGER NOT NULL)"
    ))
    .await
    .expect("created");
    let rows: Vec<String> = (0..1000).map(|id| format!("({id}, 0)")).collect();
    raw(format!(
        "INSERT INTO {table} (id, v) VALUES {}",
        rows.join(",")
    ))
    .await
    .expect("inserted");
    let session = lock_wait_setting(&db).await;

    // A thousand million rows to look at.
    let long = format!(
        "(SELECT COUNT(*) FROM {table} a, {table} b, {table} c WHERE a.v + b.v + c.v > a.id - 5000)"
    );
    let long = Query::select()
        .expr(
            corlith_db::frag(
                db.dialect(),
                Box::leak(long.into_boxed_str()),
                std::iter::empty::<corlith_db::sea_query::Value>(),
            )
            .expect("sql"),
        )
        .to_owned();
    let started = Instant::now();
    let answer = corlith_core::deadline::within(started + LIMIT, db.fetch_one::<(i64,)>(&long));
    assert!(answer.await.is_err(), "the query went on to its end");
    assert!(started.elapsed() < SOON, "{:?}", started.elapsed());

    // A lock another holds, waited for by a call that then gives up.
    let touch = Query::update()
        .table(&*Box::leak(table.clone().into_boxed_str()))
        .value("v", 1)
        .and_where(Expr::col("id").eq(1))
        .to_owned();
    let mut holder = other.begin_write().await.expect("transaction");
    holder.execute(&touch).await.expect("locked");
    let started = Instant::now();
    let gives_up = corlith_core::deadline::within(started + LIMIT, db.execute(&touch));
    let gave_up = tokio::time::timeout(LIMIT / 2, gives_up).await;
    assert!(gave_up.is_err(), "it waits for the lock");
    // The only connection of the pool: free when that statement has ended.
    let next = tokio::time::timeout(Duration::from_secs(20), lock_wait_setting(&db))
        .await
        .expect("the connection came back");
    assert_eq!(next, session, "the limit outlived its work");
    let first = Query::select()
        .column("v")
        .from(&*Box::leak(table.clone().into_boxed_str()))
        .and_where(Expr::col("id").eq(1))
        .to_owned();
    let (v,): (i32,) = db.fetch_one(&first).await.expect("the connection works");
    assert_eq!(v, 0, "what gave up wrote nothing");
    assert!(started.elapsed() < SOON, "{:?}", started.elapsed());
    holder.rollback().await.expect("let go");

    // Without a limit again: what takes longer than the last one had is done.
    let mut tx = db.begin_write().await.expect("transaction");
    tokio::time::sleep(LIMIT).await;
    tx.execute(&touch).await.expect("written");
    tx.commit().await.expect("committed");
    raw(format!("DROP TABLE {table}")).await.expect("dropped");
    db.close().await;
    other.close().await;
}

/// Forty-ninth review AP11: a transaction whose statement was cut off leaves nothing, also what a
/// caller that did not heed the failure does in it afterwards. (SQLite rolls such a transaction
/// back by itself, and each later statement would be kept.)
#[corlith_db::test]
async fn a_transaction_that_was_cut_off_leaves_nothing(db: Db) {
    db.migrate(&[NOTES]).await.expect("migrates");
    let sqlite = db.dialect() == Dialect::Sqlite;
    let deadline = Instant::now() + Duration::from_millis(700);
    let work = corlith_core::deadline::within(deadline, async {
        let mut tx = db.begin_write().await.expect("transaction");
        for id in 0..300 {
            tx.execute(&insert(id)).await.expect("inserted");
        }
        // Writes a row for each of 27 million: cut off everywhere but on MySQL, which has no
        // limit for writes; there it waits until the time is over and fails by its own fault.
        if tx.backend().dialect() == Dialect::MySql {
            tokio::time::sleep(Duration::from_millis(800)).await;
            tx.execute(&insert(1)).await.expect_err("there already");
        } else {
            let id = Expr::col(("a", "id"))
                .mul(90_000)
                .add(Expr::col(("b", "id")).mul(300))
                .add(Expr::col(("c", "id")))
                .add(1000);
            let many = Query::insert()
                .into_table("notes")
                .columns(["id", "body"])
                .select_from(
                    Query::select()
                        .expr(id)
                        .expr(Expr::col(("b", "body")))
                        .from_as("notes", "a")
                        .from_as("notes", "b")
                        .from_as("notes", "c")
                        .to_owned(),
                )
                .expect("two columns")
                .to_owned();
            tx.execute(&many).await.expect_err("cut off");
        }
        let after = tx.execute(&insert(5000)).await;
        after.expect_err("nothing runs in it any more");
        tx.commit().await.expect_err("nor is it committed");
    });
    work.await;
    assert_eq!(count(&db).await, 0, "sqlite: {sqlite}");
    db.execute(&insert(1)).await.expect("the connection works");
}

/// The same for work in a [`corlith_db::Scope`], whose handles are given to services that know of
/// no transaction (forty-ninth review, fourth part).
#[corlith_db::test]
async fn a_scope_that_was_cut_off_leaves_nothing(db: Db) {
    cut_off_in_a_scope(db, false).await;
}

/// And where the statement ran in a transaction a service had begun of its own, which it undid.
#[corlith_db::test]
async fn a_scope_cut_off_in_a_transaction_within_leaves_nothing(db: Db) {
    cut_off_in_a_scope(db, true).await;
}

async fn cut_off_in_a_scope(db: Db, within: bool) {
    if db.backend() == corlith_db::Backend::MySql {
        return; // No limit for writes there; MariaDB has one.
    }
    db.migrate(&[NOTES]).await.expect("migrates");
    let deadline = Instant::now() + Duration::from_millis(700);
    let work = corlith_core::deadline::within(deadline, async {
        let scope = corlith_db::Scope::begin(&db).await.expect("scope");
        for id in 0..300 {
            scope.db().execute(&insert(id)).await.expect("inserted");
        }
        let id = Expr::col(("a", "id"))
            .mul(90_000)
            .add(Expr::col(("b", "id")).mul(300))
            .add(Expr::col(("c", "id")))
            .add(1000);
        let mut select = Query::select();
        select
            .expr(id)
            .expr(Expr::col(("b", "body")))
            .from_as("notes", "a")
            .from_as("notes", "b")
            .from_as("notes", "c");
        let mut many = Query::insert();
        many.into_table("notes")
            .columns(["id", "body"])
            .select_from(select)
            .expect("two columns");
        if within {
            let mut tx = scope.db().begin().await.expect("a savepoint");
            tx.execute(&many).await.expect_err("cut off");
            drop(tx);
        } else {
            scope.db().execute(&many).await.expect_err("cut off");
        }
        // A caller that does not heed it.
        let after = scope.db().execute(&insert(5000)).await;
        let committed = scope.commit().await;
        after.expect_err("nothing runs in it any more");
        committed.expect_err("nor is it committed");
    });
    work.await;
    let (left,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Expr::col("id").count())
                .from("notes")
                .to_owned(),
        )
        .await
        .expect("counts");
    assert_eq!(left, 0, "something of it was kept");
}

/// The same for a transaction begun on a scope's handle: a savepoint in it. Whoever began it may
/// have heeded the failure; the scope around it is given up all the same.
#[corlith_db::test]
async fn a_scope_is_given_up_with_a_transaction_in_it_that_was_cut_off(db: Db) {
    db.migrate(&[NOTES]).await.expect("migrates");
    let scope = corlith_db::Scope::begin(&db).await.expect("scope");
    scope.db().execute(&insert(1)).await.expect("inserted");
    // Its time is over as it begins: any statement that fails counts as cut off.
    let over = Instant::now();
    corlith_core::deadline::within(over, async {
        let mut tx = scope.db().begin().await.expect("savepoint");
        tx.execute(&insert(1)).await.expect_err("there is one");
        tx.rollback().await.expect_err("the scope is given up");
    })
    .await;
    let after = scope.db().execute(&insert(2)).await;
    after.expect_err("nothing runs in it any more");
    scope.commit().await.expect_err("nor is it committed");
    let (left,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Expr::col("id").count())
                .from("notes")
                .to_owned(),
        )
        .await
        .expect("counts");
    assert_eq!(left, 0, "something of it was kept");
}

/// Eighty-fourth review CA2: on MySQL and MariaDB the bound holds for a table whose definition
/// another connection is changing too, for which the server has a setting of its own (a year,
/// unless told otherwise); and no longer than the transaction.
#[corlith_db::test]
async fn a_bound_on_lock_waits_holds_for_a_table_being_changed(db: Db) {
    if db.dialect() != Dialect::MySql {
        return;
    }
    let setting = Query::select()
        .expr(
            corlith_db::frag(
                Dialect::MySql,
                "CAST(@@SESSION.lock_wait_timeout AS CHAR)",
                std::iter::empty::<corlith_db::sea_query::Value>(),
            )
            .expect("sql"),
        )
        .to_owned();
    let (usual,): (String,) = db.fetch_one(&setting).await.expect("read");
    let scope = corlith_db::Scope::begin_within(&db, Some(std::time::Duration::from_secs(3)))
        .await
        .expect("scope");
    let (bound,): (String,) = scope.db().fetch_one(&setting).await.expect("read");
    assert_eq!(bound, "3");
    scope.bound_lock_waits(None).await.expect("unbound");
    let (unbound,): (String,) = scope.db().fetch_one(&setting).await.expect("read");
    assert_eq!(unbound, usual);
    scope.commit().await.expect("commits");
}
