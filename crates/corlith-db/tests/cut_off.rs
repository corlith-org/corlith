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
/// was found out by asking the connection: the driver had lost its place in what the server sends.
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
/// begun then waits for nothing but its own statements. `None` on PostgreSQL and SQLite.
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
/// statement's own answer, and the pool closes. On MySQL and MariaDB no connection is closed for
/// it (sixty-fourth review BE1), because the cut does not reach the driver, which would lose its
/// place (sixty-first review BB1, BB2): the statement runs to its end in a task of its own.
///
/// What it relies on there (sixty-fourth review BE5): the first waits of each piece of work are
/// the pool's, as it hands the connection out; one cut off then is dropped by the pool, and the
/// next has another number. After them each statement is one wait, `BEGIN`, `COMMIT` and
/// savepoints included, and a cut at any of these must close nothing. No wait here tells whether
/// a cut `BEGIN` left its transaction open: the next hand-out ends it, and until then it holds no
/// lock. That what follows one is committed is shown by
/// `what_follows_a_transaction_cut_off_as_it_begins_is_committed`, on the raw pool too, where the
/// hand-out alone does it.
#[tokio::test]
async fn work_cut_off_at_any_await_gives_its_connection_back() {
    let database = one_connection().await;
    let db = database.db();
    // Cuts that left the connection in place. Over all shapes: how many waits the pool takes to
    // hand it out differs from run to run, so one short piece of work may have none.
    let mut kept = 0;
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
                kept += usize::from(!done && before == after);
                assert!(!done || before == after, "{shape:?}: another connection");
                assert_eq!(
                    db.closed_connections(),
                    0,
                    "{shape:?} cut off at wait {waits}: {before:?}, then {after:?}"
                );
            }
            if done {
                println!("{shape:?}: {waits} cuts, a place held for {longest:?} at most");
                break;
            }
        }
    }
    assert!(
        kept > 0 || db.dialect() != Dialect::MySql,
        "every cut cost a connection"
    );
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

/// How many sessions the server has on the database, those of `other` left out.
async fn sessions(other: &Db) -> i64 {
    let (all,): (i64,) = other
        .fetch_one(&select(
            other,
            "(SELECT COUNT(*) FROM information_schema.processlist WHERE db = DATABASE())",
        ))
        .await
        .expect("sessions");
    let Some(SqlxPool::MySql(pool)) = other.sqlx_pool() else {
        panic!("a MySQL pool");
    };
    all - i64::from(pool.size())
}

/// Sixty-fourth review BE1: statements given up while they wait for a lock go on at the server,
/// on the pool and in transactions alike. Each keeps its place in the pool until it has ended, so
/// the server never has more sessions than the pool has places. Once the lock is free the same
/// connections serve again. (With one place the first round alone waits for the lock; the others
/// wait for the place it keeps.)
#[tokio::test]
async fn statements_given_up_while_they_wait_stay_within_the_pool() {
    let url = test_database_url().expect("a test database URL");
    for places in [1, 2] {
        let database = TestDatabase::create_sized(&url, places)
            .await
            .expect("database");
        let db = database.db();
        if db.dialect() != Dialect::MySql {
            corlith_db::testing::skipped(
                "statements_given_up_while_they_wait_stay_within_the_pool",
                "the driver itself keeps the place of a statement that was cut off",
            );
            database.drop_database().await.expect("dropped");
            return;
        }
        execute_raw(&db, "CREATE TABLE numbers (n BIGINT PRIMARY KEY)")
            .await
            .expect("table");
        let other = database.reconnect().await.expect("a second pool");
        let mut holder = other.begin().await.expect("transaction");
        holder.execute(&insert(1)).await.expect("written");
        for round in 0..5 {
            let work = async {
                if round % 2 == 0 {
                    db.execute(&insert(1)).await.map(drop)
                } else {
                    let mut tx = db.begin().await?;
                    tx.execute(&insert(1)).await?;
                    tx.commit().await
                }
            };
            let cut = tokio::time::timeout(Duration::from_millis(300), work).await;
            assert!(cut.is_err(), "round {round} did not wait: {cut:?}");
            let now = sessions(&other).await;
            assert!(
                now <= i64::from(places),
                "round {round}: {now} sessions of a pool of {places}"
            );
        }
        holder.rollback().await.expect("let go");
        tokio::time::timeout(PATIENCE, db.execute(&insert(2)))
            .await
            .expect("a place is free again")
            .expect("written");
        assert_eq!(db.closed_connections(), 0);
        assert!(sessions(&other).await <= i64::from(places));
        other.close().await;
        database.drop_database().await.expect("dropped");
    }
}

/// A pool that closes does not wait for a lock that a statement given up is waiting for.
#[tokio::test]
async fn a_pool_closes_while_a_statement_given_up_waits() {
    let database = one_connection().await;
    let db = database.db();
    if db.dialect() == Dialect::MySql {
        let other = database.reconnect().await.expect("a second pool");
        let mut holder = other.begin().await.expect("transaction");
        holder.execute(&insert(LONGEST)).await.expect("written");
        tokio::time::timeout(Duration::from_millis(500), db.execute(&insert(LONGEST)))
            .await
            .expect_err("it waits for the lock");
        tokio::time::timeout(PATIENCE, db.close())
            .await
            .expect("the pool closes");
        assert_eq!(db.closed_connections(), 1);
        holder.rollback().await.expect("let go");
        other.close().await;
    }
    database.drop_database().await.expect("dropped");
}

/// A migration cut off anywhere leaves nobody waiting for the migration lock, which belongs to
/// the session: its connection is never given back.
#[tokio::test]
async fn a_migration_cut_off_leaves_no_lock() {
    use corlith_db::schema::{Column, Migration, Step, Table, Type};
    const MIGRATION: Migration = Migration::new(
        "test",
        "0001_cut",
        &[Step::CreateTable(
            Table::new("cut")
                .columns(&[Column::new("id", Type::Int)])
                .primary_key(&["id"]),
        )],
    );
    let database = one_connection().await;
    let db = database.db();
    let other = database.reconnect().await.expect("a second pool");
    for waits in 0.. {
        assert!(waits < LONGEST, "the migration never ends");
        resting(&db).await;
        let done = cut_after(waits, db.migrate(&[MIGRATION])).await.is_some();
        tokio::time::timeout(PATIENCE, other.migrate(&[MIGRATION]))
            .await
            .unwrap_or_else(|_| panic!("cut off at wait {waits}: the lock is held"))
            .expect("migrates");
        if done {
            break;
        }
    }
    other.close().await;
    database.drop_database().await.expect("dropped");
}

/// Sixty-fourth review BE2: a transaction dropped as the last act of a runtime, or a statement
/// given up there while it waits, has nobody left to roll it back or to wait for it. Its
/// connection is closed: its locks are free at once and its place is not lost.
#[test]
fn a_transaction_that_ends_with_its_runtime_is_closed() {
    let lasting = tokio::runtime::Runtime::new().expect("a runtime");
    let database = lasting.block_on(one_connection());
    let db = database.db();
    let other = lasting.block_on(database.reconnect()).expect("a pool");
    let size = || match db.sqlx_pool().expect("a pool") {
        SqlxPool::Postgres(pool) => pool.size(),
        SqlxPool::MySql(pool) => pool.size(),
        SqlxPool::Sqlite(pool) => pool.size(),
    };
    let mut free = LONGEST;
    for threads in [0, 2] {
        for waiting in [false, true] {
            if waiting && db.dialect() != Dialect::MySql {
                continue;
            }
            let [key, held] = [free, free + 1];
            free += 2;
            let at = format!("{threads} threads, waiting: {waiting}");
            let _ = lasting.block_on(resting(&db));
            let mut holder = None;
            if waiting {
                holder = Some(lasting.block_on(async {
                    let mut tx = other.begin().await.expect("transaction");
                    tx.execute(&insert(held)).await.expect("written");
                    tx
                }));
            }
            let ending = if threads == 0 {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
            } else {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(threads)
                    .enable_all()
                    .build()
            }
            .expect("a runtime");
            ending.block_on(async {
                let mut tx = db.begin_write().await.expect("transaction");
                tx.execute(&insert(key)).await.expect("written");
                if waiting {
                    tokio::time::timeout(Duration::from_millis(300), tx.execute(&insert(held)))
                        .await
                        .expect_err("it waits for the lock");
                }
                drop(tx);
            });
            drop(ending);
            lasting.block_on(async {
                if let Some(holder) = holder {
                    holder.rollback().await.expect("let go");
                }
                // The same key: it waits for whoever wrote it and has not ended.
                tokio::time::timeout(PATIENCE, other.execute(&insert(key)))
                    .await
                    .unwrap_or_else(|_| panic!("{at}: still locked"))
                    .expect("written");
                // On two threads the rollback may have run before the runtime ended.
                if threads == 0 {
                    assert_eq!(size(), 0, "{at}: the connection was given back");
                }
                tokio::time::timeout(PATIENCE, db.ping())
                    .await
                    .unwrap_or_else(|_| panic!("{at}: the place is lost"))
                    .expect("answers");
            });
        }
    }
    lasting.block_on(async {
        other.close().await;
        database.drop_database().await.expect("dropped");
    });
}

/// A statement the server ends by the time of its work ([`corlith_core::deadline`]) has run to its
/// end like any other that failed: its connection is good and stays. The transaction is given up
/// either way, whether its caller was told by the server or went away before.
#[tokio::test]
async fn a_statement_ended_by_the_server_costs_no_connection() {
    let database = one_connection().await;
    let db = database.db();
    if db.dialect() == Dialect::MySql {
        let other = database.reconnect().await.expect("a second pool");
        let mut holder = other.begin().await.expect("transaction");
        holder.execute(&insert(LONGEST)).await.expect("written");
        let before = resting(&db).await;
        for goes_away in [false, true] {
            let deadline = Instant::now() + Duration::from_millis(900);
            corlith_core::deadline::within(deadline, async {
                let mut tx = db.begin().await.expect("transaction");
                tx.execute(&insert(LONGEST + 1)).await.expect("written");
                let waiting = insert(LONGEST);
                let waits = tx.execute(&waiting);
                if goes_away {
                    tokio::time::timeout(Duration::from_millis(200), waits)
                        .await
                        .expect_err("it waits for the lock");
                } else {
                    waits.await.expect_err("the server ends it");
                }
                let later = tx.execute(&insert(LONGEST + 2)).await;
                later.expect_err("nothing more runs in it");
                tx.commit().await.expect_err("nor is it committed");
            })
            .await;
            let after = tokio::time::timeout(PATIENCE, resting(&db))
                .await
                .expect("the connection came back");
            assert_eq!(after, before, "goes away: {goes_away}");
            assert_eq!(db.closed_connections(), 0, "goes away: {goes_away}");
            let kept = present(&other, [LONGEST + 1, LONGEST + 2]).await;
            assert!(kept.is_empty(), "{kept:?}");
        }
        holder.rollback().await.expect("let go");
        other.close().await;
    }
    database.drop_database().await.expect("dropped");
}

/// Sixty-ninth review BJ10: a statement that takes longer than the time of its work is ended by
/// the database itself, each in its own way (PostgreSQL's `statement_timeout`, MariaDB's
/// `max_statement_time`, MySQL's `max_execution_time`, SQLite's question whether to go on), and
/// what the driver then says is recognised as that. The transaction or scope around it is given up.
#[tokio::test]
async fn a_statement_that_outlasts_its_time_is_ended_and_ends_the_transaction() {
    let database = one_connection().await;
    let db = database.db();
    let other = database.reconnect().await.expect("a second pool");
    // Twenty-five thousand million sums.
    let slow = select(
        &db,
        "(SELECT COUNT(*) FROM numbers a, numbers b, numbers c, numbers d \
          WHERE a.n + b.n + c.n + d.n < 0)",
    );
    let ended = |outcome: corlith_core::Result<(i64,)>| {
        let error = outcome.expect_err("it is ended").to_string();
        // SQLite has no server with a clock of its own: this process's says that the time is over.
        let by_the_server = error.contains("the server ended the statement for its time");
        assert_eq!(by_the_server, db.dialect() != Dialect::Sqlite, "{error}");
    };
    let given_up = |error: corlith_core::Error| {
        assert!(error.to_string().contains("the time was over"), "{error}");
    };
    let [first, second] = [LONGEST, LONGEST + 1];
    for scoped in [false, true] {
        let deadline = Instant::now() + Duration::from_millis(1500);
        let work = corlith_core::deadline::within(deadline, async {
            if scoped {
                let scope = Scope::begin(&db).await.expect("scope");
                let inside = scope.db();
                inside.execute(&insert(first)).await.expect("written");
                ended(inside.fetch_one(&slow).await);
                given_up(inside.execute(&insert(second)).await.expect_err("later"));
                given_up(scope.commit().await.expect_err("commit"));
            } else {
                let mut tx = db.begin().await.expect("transaction");
                tx.execute(&insert(first)).await.expect("written");
                ended(tx.fetch_one(&slow).await);
                given_up(tx.execute(&insert(second)).await.expect_err("later"));
                given_up(tx.commit().await.expect_err("commit"));
            }
        });
        tokio::time::timeout(PATIENCE, work)
            .await
            .expect("the statement was ended");
        let kept = present(&other, [first, second]).await;
        assert!(kept.is_empty(), "scoped: {scoped}: {kept:?}");
        db.ping().await.expect("the connection is good");
    }
    other.close().await;
    database.drop_database().await.expect("dropped");
}
