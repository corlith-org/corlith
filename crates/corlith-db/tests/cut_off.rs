//! Work cut off at an await (a job that ran out of time, a visitor who went away) gives its
//! connection back, and what runs next reads its own answers.

use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

use corlith_db::sea_query::{Alias, Expr, ExprTrait, Query, SelectStatement};
use corlith_db::testing::{TestDatabase, execute_raw, test_database_url};
use corlith_db::{Db, Scope, SqlxPool};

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

/// A database whose pool holds one connection, with the table [`number`] reads.
async fn one_connection() -> TestDatabase {
    let url = test_database_url().expect("a test database URL");
    let database = TestDatabase::create_sized(&url, 1).await.expect("database");
    let db = database.db();
    execute_raw(&db, "CREATE TABLE numbers (n BIGINT PRIMARY KEY)")
        .await
        .expect("table");
    let mut fill = Query::insert();
    fill.into_table("numbers").columns(["n"]);
    for n in 0..LONGEST {
        fill.values_panic([n.into()]);
    }
    db.execute(&fill).await.expect("filled");
    database
}

/// More waits than any piece of work here has.
const LONGEST: i64 = 200;

/// How long the next use of a connection may wait after a cut: longer than the pool gives a
/// connection to answer as it comes back.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy)]
enum Shape {
    Pool,
    Transaction,
    Scope,
    Session,
}

/// One piece of work of each shape, with a statement its connection has not prepared yet.
async fn work(db: &Db, shape: Shape, name: &str) {
    let number = number(3, name);
    let (three,): (i64,) = match shape {
        Shape::Pool => db.fetch_one(&number).await.expect("a number"),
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
        // As the session store does: a transaction on the raw pool.
        Shape::Session => {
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

/// Whatever await work is cut off at, the pool's one connection (or one in its place) serves
/// the next statement with that statement's own answer, and the pool closes.
#[tokio::test]
async fn work_cut_off_at_any_await_gives_its_connection_back() {
    let database = one_connection().await;
    let db = database.db();
    for shape in [
        Shape::Pool,
        Shape::Transaction,
        Shape::Scope,
        Shape::Session,
    ] {
        for waits in 0.. {
            assert!(waits < LONGEST, "{shape:?} never ends");
            let done = cut_after(waits, work(&db, shape, &format!("cut_{shape:?}_{waits}")))
                .await
                .is_some();
            let next = tokio::time::timeout(
                PATIENCE,
                db.fetch_one::<(i64,)>(&number(waits, "following")),
            )
            .await;
            match next {
                Ok(Ok((n,))) if n == waits => {}
                other => panic!("{shape:?} cut off at wait {waits}, then: {other:?}"),
            }
            if done {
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
    for waits in 0.. {
        assert!(waits < LONGEST, "a transaction never begins");
        let done = cut_after(waits, db.begin()).await.is_some();
        let insert = Query::insert()
            .into_table("numbers")
            .columns(["n"])
            .values_panic([(LONGEST + waits).into()])
            .to_owned();
        tokio::time::timeout(PATIENCE, db.execute(&insert))
            .await
            .expect("the connection came back")
            .expect("inserted");
        let seen: Option<(i64,)> = other
            .fetch_optional(&number(LONGEST + waits, "seen"))
            .await
            .expect("read");
        assert!(
            seen.is_some(),
            "written after a transaction cut off at wait {waits}, and never committed"
        );
        if done {
            break;
        }
    }
    other.close().await;
    database.drop_database().await.expect("dropped");
}
