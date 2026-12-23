//! Work cut off at an await (a job that ran out of time, a visitor who went away) gives its
//! place in the pool back at once, what runs next reads its own answers, and a transaction in
//! which a statement was cut off is given up.

use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::Poll;
use std::time::{Duration, Instant};

use corlith_db::sea_query::{
    Alias, Expr, ExprTrait, InsertStatement, Order, Query, SelectStatement,
};
use corlith_db::testing::{TestDatabase, execute_raw, test_database_url};
use corlith_db::{Db, Dialect, Scope, SqlxPool};

/// `SELECT` of an expression that sea-query has no word for.
fn select(db: &Db, sql: &'static str) -> SelectStatement {
    let none = std::iter::empty::<corlith_db::sea_query::Value>();
    let expression = corlith_db::frag(db.dialect(), sql, none).expect("sql");
    Query::select().expr(expression).to_owned()
}

/// Run `work` until it has waited `waits` times, then drop it. `None` when it was cut off.
async fn cut_after<F: Future>(waits: i64, work: F) -> Option<F::Output> {
    let mut work = pin!(work);
    let mut waited = 0;
    poll_fn(|context| match work.as_mut().poll(context) {
        Poll::Ready(output) => Poll::Ready(Some(output)),
        Poll::Pending if waited == waits => Poll::Ready(None),
        Poll::Pending => {
            waited += 1;
            Poll::Pending
        }
    })
    .await
}

/// The number `n` read back from the table `numbers`, in a column called `name`: a new name is
/// a statement the connection has not prepared yet. Three parameters, so that the answer to
/// preparing it is several packets on every server.
fn number(n: i64, name: &str) -> SelectStatement {
    Query::select()
        .expr_as(Expr::col("n"), Alias::new(name))
        .from("numbers")
        .and_where(Expr::col("n").is_in([n, -1, -2]))
        .to_owned()
}

fn insert(n: i64) -> InsertStatement {
    Query::insert()
        .into_table("numbers")
        .columns(["n"])
        .values_panic([n.into()])
        .to_owned()
}

/// Those of `wanted` that are in the table, in order.
async fn present(db: &Db, wanted: impl IntoIterator<Item = i64>) -> Vec<i64> {
    let rows: Vec<(i64,)> = db
        .fetch_all(
            &Query::select()
                .column("n")
                .from("numbers")
                .and_where(Expr::col("n").is_in(wanted))
                .order_by("n", Order::Asc)
                .to_owned(),
        )
        .await
        .expect("numbers");
    rows.into_iter().map(|(n,)| n).collect()
}

/// How many bytes each long text has: a row of it does not arrive in one piece.
const LONG: usize = 150_000;
/// How many long texts there are.
const TEXTS: i64 = 3;

/// A database whose pool holds one connection, with the table [`number`] reads and a table of
/// long texts.
async fn one_connection() -> TestDatabase {
    let url = test_database_url().expect("a test database URL");
    let database = TestDatabase::create_sized(&url, 1).await.expect("database");
    let db = database.db();
    let text = match db.dialect() {
        Dialect::MySql => "MEDIUMTEXT",
        Dialect::Postgres | Dialect::Sqlite => "TEXT",
    };
    for table in [
        "CREATE TABLE numbers (n BIGINT PRIMARY KEY)".to_owned(),
        format!("CREATE TABLE texts (n BIGINT PRIMARY KEY, body {text})"),
    ] {
        execute_raw(&db, &table).await.expect("table");
    }
    let mut fill = Query::insert();
    fill.into_table("numbers").columns(["n"]);
    for n in 0..LONGEST {
        fill.values_panic([n.into()]);
    }
    db.execute(&fill).await.expect("filled");
    for n in 0..TEXTS {
        let mut fill = Query::insert();
        fill.into_table("texts")
            .columns(["n", "body"])
            .values_panic([n.into(), "text ".repeat(LONG / 5).into()]);
        db.execute(&fill).await.expect("filled");
    }
    database
}

/// More waits than any piece of work here has.
const LONGEST: i64 = 400;

/// How long the next use of a connection may wait after a cut: longer than the pool gives a
/// connection to answer as it comes back.
const PATIENCE: Duration = Duration::from_secs(20);

/// How long the pool gives a connection to answer as it comes back. A cut that costs this long
/// was found out by asking the connection, not by knowing that a statement was cut off.
const ASKED: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    Pool,
    /// A statement the connection has prepared before.
    Prepared,
    Transaction,
    Scope,
    LongTexts,
    FirstLongText,
    FailsWhenPrepared,
    FailsWhenRun,
    /// A failing statement, then others, in one transaction.
    ScopeWithFailures,
    /// A transaction on the raw pool, which nothing in the db crate sees.
    RawPool,
}

/// One piece of work of each shape, with a statement its connection has not prepared yet.
async fn work(db: &Db, shape: Shape, name: &str) {
    let number = number(3, name);
    let missing = Query::select()
        .expr_as(Expr::col("n"), Alias::new(name))
        .from("no_such_table")
        .to_owned();
    let (three,): (i64,) = match shape {
        Shape::Pool | Shape::Prepared => db.fetch_one(&number).await.expect("a number"),
        Shape::Transaction => {
            let mut tx = db.begin().await.expect("transaction");
            let row = tx.fetch_one(&number).await.expect("a number");
            tx.commit().await.expect("committed");
            row
        }
        Shape::Scope => {
            let scope = Scope::begin(db).await.expect("scope");
            let row = scope.db().fetch_one(&number).await.expect("a number");
            scope.commit().await.expect("committed");
            row
        }
        Shape::LongTexts | Shape::FirstLongText => {
            let texts = Query::select()
                .column("n")
                .expr_as(Expr::col("body"), Alias::new(name))
                .from("texts")
                .and_where(Expr::col("n").lt(TEXTS))
                .order_by("n", Order::Asc)
                .to_owned();
            let rows: Vec<(i64, String)> = if shape == Shape::LongTexts {
                db.fetch_all(&texts).await.expect("texts")
            } else {
                vec![db.fetch_one(&texts).await.expect("a text")]
            };
            for (at, (n, body)) in (0..).zip(&rows) {
                assert_eq!((*n, body.len()), (at, LONG));
            }
            (3,)
        }
        Shape::FailsWhenPrepared => {
            db.fetch_all::<(i64,)>(&missing).await.expect_err("missing");
            (3,)
        }
        Shape::FailsWhenRun => {
            db.execute(&insert(3)).await.expect_err("a duplicate");
            (3,)
        }
        Shape::ScopeWithFailures => {
            let scope = Scope::begin(db).await.expect("scope");
            let inside = scope.db();
            inside.execute(&insert(3)).await.expect_err("a duplicate");
            inside
                .fetch_all::<(i64,)>(&missing)
                .await
                .expect_err("missing");
            let row = inside.fetch_one(&number).await.expect("a number");
            scope.commit().await.expect("committed");
            row
        }
        Shape::RawPool => {
            macro_rules! on {
                ($pool:expr, $sql:expr) => {{
                    let mut tx = $pool.begin().await.expect("transaction");
                    let row = sqlx::query_as(sqlx::AssertSqlSafe($sql))
                        .bind(3_i64)
                        .fetch_one(&mut *tx)
                        .await
                        .expect("a row");
                    tx.commit().await.expect("committed");
                    row
                }};
            }
            match db.sqlx_pool().expect("a pool") {
                SqlxPool::Postgres(pool) => on!(
                    pool,
                    format!("SELECT n AS {name} FROM numbers WHERE n = $1")
                ),
                SqlxPool::MySql(pool) => {
                    on!(pool, format!("SELECT n AS {name} FROM numbers WHERE n = ?"))
                }
                SqlxPool::Sqlite(pool) => {
                    on!(pool, format!("SELECT n AS {name} FROM numbers WHERE n = ?"))
                }
            }
        }
    };
    assert_eq!(three, 3);
}

/// The server's number for the pool's one connection, once that has come back and rests: work
/// begun then waits for nothing but its own statements. `None` where nothing is closed after a
/// cut.
async fn resting(db: &Db) -> Option<i64> {
    let id = if db.dialect() == Dialect::MySql {
        let id = select(db, "CAST(CONNECTION_ID() AS SIGNED)");
        let (id,): (i64,) = db.fetch_one(&id).await.expect("the connection's number");
        Some(id)
    } else {
        db.ping().await.expect("a connection");
        None
    };
    let rests = || match db.sqlx_pool().expect("a pool") {
        SqlxPool::Postgres(pool) => pool.num_idle() == 1,
        SqlxPool::MySql(pool) => pool.num_idle() == 1,
        SqlxPool::Sqlite(pool) => pool.num_idle() == 1,
    };
    tokio::time::timeout(PATIENCE, async {
        while !rests() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("the connection comes back");
    id
}

/// Whatever await work is cut off at, the pool's one place serves the next statement with that
/// statement's own answer, and the pool closes. On MySQL and MariaDB the connection a statement
/// was cut off on is closed, at once and without asking it anything (sixty-first review BB1, BB2).
#[tokio::test]
async fn work_cut_off_at_any_await_gives_its_connection_back() {
    let database = one_connection().await;
    let db = database.db();
    for shape in [
        Shape::Pool,
        Shape::Prepared,
        Shape::Transaction,
        Shape::Scope,
        Shape::LongTexts,
        Shape::FirstLongText,
        Shape::FailsWhenPrepared,
        Shape::FailsWhenRun,
        Shape::ScopeWithFailures,
        Shape::RawPool,
    ] {
        let mut longest = Duration::ZERO;
        for waits in 0.. {
            assert!(waits < LONGEST, "{shape:?} never ends");
            let mut name = format!("cut_{shape:?}_{waits}");
            if shape == Shape::Prepared {
                "prepared".clone_into(&mut name);
                work(&db, shape, &name).await;
            }
            let before = resting(&db).await;
            let done = cut_after(waits, work(&db, shape, &name)).await.is_some();
            let cut = Instant::now();
            let next = tokio::time::timeout(
                PATIENCE,
                db.fetch_one::<(i64,)>(&number(waits, "following")),
            )
            .await;
            let took = cut.elapsed();
            longest = longest.max(took);
            match next {
                Ok(Ok((n,))) if n == waits => {}
                other => panic!("{shape:?} cut off at wait {waits}, then: {other:?}"),
            }
            // Only asking finds out about the raw pool.
            if shape != Shape::RawPool {
                assert!(
                    took < ASKED,
                    "{shape:?} cut off at wait {waits} held its place for {took:?}"
                );
                let after = resting(&db).await;
                assert_eq!(
                    before == after,
                    done || before.is_none(),
                    "{shape:?} cut off at wait {waits}: {before:?}, then {after:?}"
                );
            }
            if done {
                println!("{shape:?}: {waits} cuts, a place held for {longest:?} at most");
                break;
            }
        }
    }
    tokio::time::timeout(PATIENCE, database.drop_database())
        .await
        .expect("the pool closes")
        .expect("dropped");
}

/// A transaction cut off while it begins does not stay open on the pooled connection: what the
/// next user of that connection writes is committed, and seen by others.
#[tokio::test]
async fn what_follows_a_transaction_cut_off_as_it_begins_is_committed() {
    let database = one_connection().await;
    let db = database.db();
    let other = database.reconnect().await.expect("a second pool");
    // Through the db crate, and on the raw pool, where only the hand-out can end it.
    for raw in [false, true] {
        for waits in 0.. {
            assert!(waits < LONGEST, "a transaction never begins");
            let begun = async {
                match db.sqlx_pool().expect("a pool") {
                    _ if !raw => drop(db.begin().await.expect("begun")),
                    SqlxPool::Postgres(pool) => drop(pool.begin().await.expect("begun")),
                    SqlxPool::MySql(pool) => drop(pool.begin().await.expect("begun")),
                    SqlxPool::Sqlite(pool) => drop(pool.begin().await.expect("begun")),
                }
            };
            let done = cut_after(waits, begun).await.is_some();
            let n = LONGEST * (1 + i64::from(raw)) + waits;
            tokio::time::timeout(PATIENCE, db.execute(&insert(n)))
                .await
                .expect("the connection came back")
                .expect("inserted");
            assert_eq!(
                present(&other, [n]).await,
                [n],
                "written after a transaction cut off at wait {waits}, and never committed"
            );
            if done {
                break;
            }
        }
    }
    other.close().await;
    database.drop_database().await.expect("dropped");
}

/// How a transaction that writes ends.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Commit,
    Rollback,
    /// A scope's commit, after a savepoint rolled back and one released.
    Savepoints,
}

/// Wherever a transaction that writes is cut off, its `COMMIT`, its `ROLLBACK` and its savepoints
/// included, others see all of it or nothing, and what follows on the connection is committed.
#[tokio::test]
async fn a_transaction_cut_off_at_any_await_is_whole_or_absent() {
    let database = one_connection().await;
    let db = database.db();
    let other = database.reconnect().await.expect("a second pool");
    let mut free = LONGEST;
    for end in [End::Commit, End::Rollback, End::Savepoints] {
        for waits in 0.. {
            assert!(waits < LONGEST, "{end:?} never ends");
            let [first, second, third, next] = [free, free + 1, free + 2, free + 3];
            free += 4;
            resting(&db).await;
            let done = cut_after(waits, async {
                if end == End::Savepoints {
                    let scope = Scope::begin(&db).await.expect("scope");
                    let inside = scope.db();
                    inside.execute(&insert(first)).await.expect("written");
                    let mut undone = inside.begin().await.expect("savepoint");
                    undone.execute(&insert(third)).await.expect("written");
                    undone.rollback().await.expect("undone");
                    let mut kept = inside.begin().await.expect("savepoint");
                    kept.execute(&insert(second)).await.expect("written");
                    kept.commit().await.expect("kept");
                    scope.commit().await.expect("committed");
                } else {
                    let mut tx = db.begin().await.expect("transaction");
                    tx.execute(&insert(first)).await.expect("written");
                    tx.execute(&insert(second)).await.expect("written");
                    if end == End::Commit {
                        tx.commit().await.expect("committed");
                    } else {
                        tx.rollback().await.expect("rolled back");
                    }
                }
            })
            .await
            .is_some();
            tokio::time::timeout(PATIENCE, db.execute(&insert(next)))
                .await
                .expect("the connection came back")
                .expect("inserted");
            let seen = present(&other, [first, second, third]).await;
            let whole = seen == [first, second];
            assert!(
                if end == End::Rollback {
                    seen.is_empty()
                } else {
                    whole || (seen.is_empty() && !done)
                },
                "{end:?} cut off at wait {waits} left {seen:?} of {first}, {second}, {third}"
            );
            assert_eq!(present(&other, [next]).await, [next], "{end:?} at {waits}");
            if done {
                break;
            }
        }
    }
    other.close().await;
    database.drop_database().await.expect("dropped");
}

/// A bound on lock waits, cut off as it is set or later, binds nobody after.
#[tokio::test]
async fn a_bounded_scope_cut_off_at_any_await_leaves_no_bound() {
    let database = one_connection().await;
    let db = database.db();
    let setting = match db.dialect() {
        Dialect::MySql => "CAST(@@SESSION.innodb_lock_wait_timeout AS CHAR)",
        Dialect::Postgres => "current_setting('lock_timeout')",
        Dialect::Sqlite => "'none'",
    };
    let setting = select(&db, setting);
    let (usual,): (String,) = db.fetch_one(&setting).await.expect("the setting");
    for waits in 0.. {
        assert!(waits < LONGEST, "a bounded scope never ends");
        let done = cut_after(waits, async {
            let scope = Scope::begin_within(&db, Some(Duration::from_secs(3)))
                .await
                .expect("scope");
            scope.db().fetch_one::<(i64,)>(&number(3, "bounded")).await
        })
        .await
        .is_some();
        let (now,): (String,) = tokio::time::timeout(PATIENCE, db.fetch_one(&setting))
            .await
            .expect("the connection came back")
            .expect("the setting");
        assert_eq!(now, usual, "cut off at wait {waits}");
        if done {
            break;
        }
    }
    database.drop_database().await.expect("dropped");
}

/// A pool closes straight after a cut, wherever that was.
#[tokio::test]
async fn a_pool_closes_straight_after_a_cut() {
    let database = one_connection().await;
    for waits in 0.. {
        assert!(waits < LONGEST, "the work never ends");
        let db = database.reconnect().await.expect("a pool");
        resting(&db).await;
        let done = cut_after(waits, work(&db, Shape::Transaction, "closing"))
            .await
            .is_some();
        tokio::time::timeout(ASKED, db.close())
            .await
            .unwrap_or_else(|_| panic!("cut off at wait {waits}: the pool did not close"));
        if done {
            break;
        }
    }
    database.drop_database().await.expect("dropped");
}

/// What is written in, and through what.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Within {
    Tx,
    Scope,
    /// A savepoint of a scope.
    Nested,
}

/// Sixty-first review BB4: a caller that gives up one statement of a transaction (a time limit on
/// it) and goes on cannot: every later statement and the commit fail and say why, and nothing of
/// the transaction is kept, not even the statement given up, which may have reached the server.
#[tokio::test]
async fn a_transaction_with_a_statement_cut_off_is_given_up() {
    let database = one_connection().await;
    let db = database.db();
    let other = database.reconnect().await.expect("a second pool");
    let says_why = |error: corlith_core::Error, at: &str| {
        assert!(error.to_string().contains("cut off"), "{at}: {error}");
    };
    let mut free = LONGEST;
    for within in [Within::Tx, Within::Scope, Within::Nested] {
        for waits in 0.. {
            assert!(waits < LONGEST, "{within:?}: the statement never ends");
            let at = format!("{within:?}, cut off at wait {waits}");
            let [first, second, third, next] = [free, free + 1, free + 2, free + 3];
            free += 4;
            let done = if within == Within::Tx {
                let mut tx = db.begin_write().await.expect("transaction");
                tx.execute(&insert(first)).await.expect("written");
                let done = cut_after(waits, tx.execute(&insert(second)))
                    .await
                    .is_some();
                if !done {
                    let later = tx.execute(&insert(third)).await;
                    says_why(later.expect_err(&at), &at);
                    let later = tx.fetch_all::<(i64,)>(&number(3, "later")).await;
                    says_why(later.expect_err(&at), &at);
                    says_why(tx.commit().await.expect_err(&at), &at);
                }
                done
            } else {
                let scope = Scope::begin(&db).await.expect("scope");
                let inside = scope.db();
                inside.execute(&insert(first)).await.expect("written");
                let done = if within == Within::Scope {
                    cut_after(waits, inside.execute(&insert(second)))
                        .await
                        .is_some()
                } else {
                    let mut nested = inside.begin().await.expect("savepoint");
                    let done = cut_after(waits, nested.execute(&insert(second)))
                        .await
                        .is_some();
                    if !done {
                        let later = nested.execute(&insert(third)).await;
                        says_why(later.expect_err(&at), &at);
                        says_why(nested.commit().await.expect_err(&at), &at);
                    }
                    done
                };
                if !done {
                    let later = inside.execute(&insert(third)).await;
                    says_why(later.expect_err(&at), &at);
                    let later = inside.fetch_all::<(i64,)>(&number(3, "later")).await;
                    says_why(later.expect_err(&at), &at);
                    says_why(inside.begin().await.expect_err(&at), &at);
                    says_why(scope.commit().await.expect_err(&at), &at);
                    assert!(inside.ping().await.is_err(), "{at}: the scope has ended");
                }
                done
            };
            tokio::time::timeout(PATIENCE, db.execute(&insert(next)))
                .await
                .expect("the connection came back")
                .expect("inserted");
            assert_eq!(
                present(&other, [first, second, third, next]).await,
                [next],
                "{at}"
            );
            if done {
                break;
            }
        }
    }
    other.close().await;
    database.drop_database().await.expect("dropped");
}

/// Beginning a savepoint, ending one and committing are statements too: a scope in which one of
/// them was cut off is given up like any other.
#[tokio::test]
async fn a_scope_whose_savepoint_was_cut_off_is_given_up() {
    let database = one_connection().await;
    let db = database.db();
    let other = database.reconnect().await.expect("a second pool");
    let mut free = LONGEST;
    for step in ["begin", "commit", "rollback", "after one was dropped"] {
        for waits in 0.. {
            assert!(waits < LONGEST, "{step} never ends");
            let at = format!("{step}, cut off at wait {waits}");
            let [first, second] = [free, free + 1];
            free += 2;
            let scope = Scope::begin(&db).await.expect("scope");
            let inside = scope.db();
            inside.execute(&insert(first)).await.expect("written");
            let done = if step == "begin" {
                cut_after(waits, inside.begin()).await.is_some()
            } else {
                let mut nested = inside.begin().await.expect("savepoint");
                nested.execute(&insert(second)).await.expect("written");
                match step {
                    "commit" => cut_after(waits, nested.commit()).await.is_some(),
                    "rollback" => cut_after(waits, nested.rollback()).await.is_some(),
                    _ => {
                        drop(nested);
                        cut_after(waits, inside.ping()).await.is_some()
                    }
                }
            };
            if done {
                scope.commit().await.expect("committed");
                let kept = present(&other, [first, second]).await;
                assert_eq!(kept.contains(&second), step == "commit", "{at}: {kept:?}");
                assert!(kept.contains(&first), "{at}: {kept:?}");
                break;
            }
            let error = scope.commit().await.expect_err(&at);
            assert!(error.to_string().contains("cut off"), "{at}: {error}");
            db.ping().await.expect("the connection came back");
            assert!(present(&other, [first, second]).await.is_empty(), "{at}");
        }
    }
    other.close().await;
    database.drop_database().await.expect("dropped");
}

/// Giving up the wait for a scope that another statement is using cuts nothing off.
#[tokio::test]
async fn a_statement_given_up_before_its_turn_harms_no_scope() {
    let database = one_connection().await;
    let db = database.db();
    for n in (LONGEST..).step_by(2) {
        let scope = Scope::begin(&db).await.expect("scope");
        let inside = scope.db();
        let [running, waiting] = [insert(n), insert(n + 1)];
        let mut running = pin!(inside.execute(&running));
        let started = poll_fn(|context| Poll::Ready(running.as_mut().poll(context))).await;
        if started.is_ready() {
            // SQLite had the answer before anyone waited for it: once more.
            continue;
        }
        assert!(cut_after(0, inside.execute(&waiting)).await.is_none());
        running.await.expect("written");
        scope.commit().await.expect("committed");
        assert_eq!(present(&db, [n, n + 1]).await, [n]);
        break;
    }
    database.drop_database().await.expect("dropped");
}

/// How a transaction ends that is not committed.
#[derive(Debug, Clone, Copy)]
enum Left {
    Dropped,
    DroppedAfterACut,
    RolledBackAfterACut,
    ScopeRolledBackAfterACut,
}

/// A transaction that is dropped or given up lets go of its locks at once, not when the pool next
/// uses its connection.
#[tokio::test]
async fn a_transaction_left_open_lets_go_of_its_locks() {
    let database = one_connection().await;
    let db = database.db();
    let other = database.reconnect().await.expect("a second pool");
    let lefts = [
        Left::Dropped,
        Left::DroppedAfterACut,
        Left::RolledBackAfterACut,
        Left::ScopeRolledBackAfterACut,
    ];
    for (n, left) in (LONGEST..).zip(lefts) {
        let read = number(3, "read");
        if matches!(left, Left::ScopeRolledBackAfterACut) {
            let scope = Scope::begin(&db).await.expect("scope");
            let inside = scope.db();
            inside.execute(&insert(n)).await.expect("written");
            // SQLite may answer before anyone waits: then nothing was cut off, and it is asked again.
            while cut_after(0, inside.fetch_all::<(i64,)>(&read))
                .await
                .is_some()
            {}
            scope.rollback().await.expect("rolled back");
        } else {
            let mut tx = db.begin_write().await.expect("transaction");
            tx.execute(&insert(n)).await.expect("written");
            if !matches!(left, Left::Dropped) {
                while cut_after(0, tx.fetch_all::<(i64,)>(&read)).await.is_some() {}
            }
            if matches!(left, Left::RolledBackAfterACut) {
                tx.rollback().await.expect("rolled back");
            } else {
                drop(tx);
            }
        }
        // The same key: it waits for whoever wrote it and has not ended.
        tokio::time::timeout(PATIENCE, other.execute(&insert(n)))
            .await
            .unwrap_or_else(|_| panic!("{left:?}: still locked"))
            .expect("written");
    }
    other.close().await;
    database.drop_database().await.expect("dropped");
}
