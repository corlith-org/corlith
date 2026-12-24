//! Whether the last statement on a connection ran to its end.
//!
//! A future dropped at an await (a visitor who went away, a time limit, an instance stopping)
//! leaves its statement anywhere: not sent, running on the server, or with half of its answer
//! read. Two rules follow, and both read the same mark, [`Progress`]. It is set *before* a
//! statement is first polled and taken back only once the statement has ended, so nothing has to
//! run when a future is dropped, and there is no moment at which a cut goes unnoticed.
//!
//! * A transaction in which a statement was cut off is given up, on every backend: nothing knows
//!   whether that statement took effect, so nothing more runs in it and it is never committed.
//! * On MySQL and MariaDB the connection is closed, not given back ([`Held`]). sqlx's driver
//!   (0.9.1) loses its place in what the server sends: it does not note that an answer is due
//!   while it prepares a statement, and it forgets a packet's header when it is dropped before
//!   the rest of the packet has come (any large row). From then on it takes content for protocol,
//!   and no question put to such a connection has an answer to be trusted. The drivers of
//!   PostgreSQL and SQLite keep their place, and finish or roll back what was under way.
//!
//! On MySQL and MariaDB a caller that goes away does not cut its statement off to begin with: the
//! statement runs in a task of its own ([`MySqlConn`]). What is left there for the second rule is
//! a statement that outlives its time limit, a runtime that ends, and a connection that failed.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use corlith_core::{Error, Result};
use sqlx::Executor;
use sqlx::mysql::{MySql, MySqlConnection, MySqlPool};
use sqlx::pool::PoolConnection;
use tokio::sync::oneshot;
use tracing::Instrument;

use crate::DbResultExt;
use crate::db::{MYSQL_RETURN_LIMIT, given_up_limit};

/// What became of the last statement on a connection.
#[derive(Debug, Default)]
pub(crate) enum Progress {
    /// It ran to its end, successfully or not (or there was none).
    #[default]
    Ended,
    /// It is running, or was cut off: a connection nobody is using that says this was cut off.
    Running,
    /// The connection failed under it, with this error.
    Broken(String),
}

impl Progress {
    /// Why nothing more may run, once a statement did not run to its end.
    fn unfinished(&self) -> Option<&str> {
        match self {
            Self::Ended => None,
            Self::Running => Some("a statement was cut off"),
            Self::Broken(error) => Some(error),
        }
    }

    /// Fails once a statement did not run to its end.
    pub(crate) fn check(&self) -> Result<()> {
        match self.unfinished() {
            None => Ok(()),
            Some(why) => Err(Error::storage(format!(
                "the transaction is given up and nothing of it is kept: {why}"
            ))),
        }
    }

    /// A statement begins; refused after one that did not run to its end. Its future is awaited
    /// next, with nothing in between, and what it comes to handed to [`ended`](Self::ended). (Two
    /// steps, not a wrapper around the future: every statement of the program would carry the
    /// wrapper in its type, which the compiler's depth limit does not allow.)
    pub(crate) fn begins(&mut self) -> Result<()> {
        self.check()?;
        *self = Self::Running;
        Ok(())
    }

    /// The statement ran to its end, and this is what it came to.
    pub(crate) fn ended<T>(&mut self, outcome: sqlx::Result<T>) -> Result<T> {
        *self = match &outcome {
            Err(error) if is_broken(error) => Self::Broken(error.to_string()),
            _ => Self::Ended,
        };
        outcome.storage()
    }
}

/// Whether `error` says that the connection failed, not that the statement did.
fn is_broken(error: &sqlx::Error) -> bool {
    use sqlx::Error::{Io, Protocol, Tls, WorkerCrashed};
    matches!(error, Io(_) | Tls(_) | Protocol(_) | WorkerCrashed)
}

/// The pool of a MySQL/MariaDB database, and what it does with a statement nobody waits for any
/// more.
#[derive(Debug, Clone)]
pub(crate) struct MySqlPlaces {
    pub(crate) pool: MySqlPool,
    /// How long such a statement may go on before its connection is closed under it, where the
    /// server lets it wait for a lock no longer than by default.
    limit: Duration,
    /// How many connections were closed because a statement on them did not run to its end.
    closed: Arc<AtomicU64>,
}

impl MySqlPlaces {
    pub(crate) fn new(pool: MySqlPool, limit: Duration) -> Self {
        Self {
            pool,
            limit,
            closed: Arc::default(),
        }
    }

    pub(crate) fn closed(&self) -> u64 {
        self.closed.load(Ordering::Relaxed)
    }
}

/// One statement on a connection, or a few.
type Work<'c, T> = Pin<Box<dyn Future<Output = sqlx::Result<T>> + Send + 'c>>;

/// The statement `sql`, as work.
fn command(
    sql: &'static str,
) -> impl for<'c> FnOnce(&'c mut MySqlConnection) -> Work<'c, ()> + Send + 'static {
    move |conn| Box::pin(async move { conn.execute(sql).await.map(drop) })
}

/// A MySQL/MariaDB connection taken from the pool, for one statement or one transaction.
///
/// Each statement runs in a task of its own, which owns the connection meanwhile, and the caller
/// waits for that task. A caller that goes away so cuts nothing off: the statement runs to its
/// end, and only then is the transaction rolled back and the connection given back. The place in
/// the pool is held for as long as the server works, so the server never has more sessions of this
/// pool than the pool has places (sixty-fourth review BE1). A statement nobody waits for is given
/// [`Held::limit`]; past it the connection is closed, so that no place is lost for good.
#[derive(Debug)]
pub(crate) struct MySqlConn {
    /// `None` while a statement runs, and for good once its caller stopped waiting for it.
    held: Option<Held>,
}

impl MySqlConn {
    pub(crate) async fn acquire(places: &MySqlPlaces) -> Result<Self> {
        // Boxed, as sqlx does for a statement on a pool: the wait for a connection is a deep type,
        // and part of that of everything that runs a statement. Not in the task: who goes away
        // while waiting for a place leaves nothing to be done.
        let conn: Pin<Box<dyn Future<Output = _> + Send>> = Box::pin(places.pool.acquire());
        // As the pool hands the connection out it lets its statements wait for that long.
        let time = corlith_core::deadline::time_left();
        let mut held = Self {
            held: Some(Held {
                conn: Some(conn.await.storage()?),
                progress: Progress::Ended,
                open: false,
                reusable: true,
                limit: places.limit,
                places: places.clone(),
            }),
        };
        if let Some(time) = time {
            held.may_wait(time);
        }
        Ok(held)
    }

    /// The server lets a statement on this connection wait for a lock for `wait`, which may be
    /// longer than its default: one that is given up outlasts that too.
    pub(crate) fn may_wait(&mut self, wait: Duration) {
        if let Some(held) = &mut self.held {
            held.limit = held.limit.max(given_up_limit(wait));
        }
    }

    /// Take a connection that is closed after its use, however that ends, and never given back:
    /// for what belongs to the session, such as a named lock. It keeps its place until then.
    pub(crate) async fn dedicated(places: &MySqlPlaces) -> Result<Self> {
        let mut conn = Self::acquire(places).await?;
        if let Some(held) = &mut conn.held {
            held.reusable = false;
        }
        Ok(conn)
    }

    /// Take a connection and begin a transaction on it.
    pub(crate) async fn begin(places: &MySqlPlaces) -> Result<Self> {
        let mut conn = Self::acquire(places).await?;
        conn.opened(true);
        conn.run(command("BEGIN")).await?;
        Ok(conn)
    }

    /// Take a connection and begin a transaction on it that only reads, as of this moment.
    pub(crate) async fn begin_snapshot(places: &MySqlPlaces) -> Result<Self> {
        let mut conn = Self::acquire(places).await?;
        // Of the next transaction only.
        conn.run(command("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ"))
            .await?;
        conn.opened(true);
        conn.run(command(
            "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY",
        ))
        .await?;
        Ok(conn)
    }

    pub(crate) async fn commit(mut self) -> Result<()> {
        self.run(command("COMMIT")).await?;
        self.opened(false);
        Ok(())
    }

    pub(crate) async fn rollback(mut self) -> Result<()> {
        self.run(command("ROLLBACK")).await?;
        self.opened(false);
        Ok(())
    }

    /// Close the connection and wait until it is.
    pub(crate) async fn close(mut self) {
        if let Some(mut held) = self.held.take()
            && let Some(conn) = held.conn.take()
        {
            let _ = conn.close().await;
        }
    }

    /// Fails once a statement did not run to its end, as far as the caller knows.
    pub(crate) fn check(&self) -> Result<()> {
        match &self.held {
            Some(held) => held.progress.check(),
            None => Progress::Running.check(),
        }
    }

    /// Run `work` in a task of its own, and wait for it. The wait is boxed: its type would be part
    /// of that of everything that runs a statement, which the compiler's depth limit does not allow.
    pub(crate) fn run<'a, T, W>(
        &'a mut self,
        work: W,
    ) -> Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>
    where
        T: Send + 'static,
        W: for<'c> FnOnce(&'c mut MySqlConnection) -> Work<'c, T> + Send + 'static,
    {
        Box::pin(self.waited(work))
    }

    async fn waited<T, W>(&mut self, work: W) -> Result<T>
    where
        T: Send + 'static,
        W: for<'c> FnOnce(&'c mut MySqlConnection) -> Work<'c, T> + Send + 'static,
    {
        self.check()?;
        let Some(mut held) = self.held.take() else {
            return Err(Error::internal("a connection that was given back"));
        };
        let (mut answer, answered) = oneshot::channel();
        let task = async move {
            if let Some(outcome) = held.finish(work, answer.closed()).await {
                // Nobody there to take it: the connection is dropped here, with what that brings.
                drop(answer.send((held, outcome)));
            }
        };
        tokio::spawn(task.in_current_span());
        let (held, outcome) = answered
            .await
            .map_err(|_| Error::storage("a statement ended without an answer"))?;
        self.held = Some(held);
        outcome
    }

    fn opened(&mut self, open: bool) {
        if let Some(held) = &mut self.held {
            held.open = open;
        }
    }
}

/// The connection of a [`MySqlConn`]. Dropped, it goes back to the pool, after a `ROLLBACK` if its
/// transaction is still open; but a connection whose last statement did not run to its end is
/// closed, never used again.
///
/// This and not sqlx's `Transaction`, which keeps its connection to itself: nobody else can say
/// that it is to be closed.
#[derive(Debug)]
struct Held {
    /// `None` only while it is being dropped.
    conn: Option<PoolConnection<MySql>>,
    progress: Progress,
    /// Whether the server may have a transaction open on it.
    open: bool,
    /// Whether it may go back to the pool.
    reusable: bool,
    /// How long a statement may go on once nobody waits for it: [`MySqlPlaces::limit`] or more.
    limit: Duration,
    places: MySqlPlaces,
}

impl Held {
    /// Run `work` to its end; `None` if it was still running [`Held::limit`] after its
    /// caller had `gone` (or [`MYSQL_RETURN_LIMIT`] after the pool began to close, if that is
    /// sooner). The mark then stays, and the connection is closed.
    async fn finish<T, W>(&mut self, work: W, gone: impl Future<Output = ()>) -> Option<Result<T>>
    where
        W: for<'c> FnOnce(&'c mut MySqlConnection) -> Work<'c, T>,
    {
        let Some(conn) = &mut self.conn else {
            return Some(Err(Error::internal("a connection that was given back")));
        };
        if let Err(refused) = self.progress.begins() {
            return Some(Err(refused));
        }
        let places = &self.places;
        let out_of_time = async {
            gone.await;
            let closing = async {
                places.pool.close_event().await;
                tokio::time::sleep(MYSQL_RETURN_LIMIT).await;
            };
            // Either ends the wait.
            let _ = tokio::time::timeout(self.limit, closing).await;
        };
        let outcome = tokio::select! {
            biased;
            outcome = work(conn) => outcome,
            () = out_of_time => return None,
        };
        Some(self.progress.ended(outcome))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let Some(mut conn) = self.conn.take() else {
            return;
        };
        if let Some(why) = self.progress.unfinished() {
            self.places.closed.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                why,
                "closing a database connection instead of giving it back"
            );
            conn.close_on_drop();
        } else if !self.reusable {
            conn.close_on_drop();
        } else if self.open
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            // A runtime that is coming to its end drops the task without running it. The
            // connection is then closed, not given back with its transaction open: sqlx takes a
            // connection out of the pool before it spawns the task that would give it back.
            let mut held = Self {
                conn: Some(conn),
                progress: Progress::Ended,
                open: false,
                reusable: true,
                limit: self.limit,
                places: self.places.clone(),
            };
            runtime.spawn(async move {
                // Nobody waits for it: its time runs from now.
                let ended = held
                    .finish(command("ROLLBACK"), std::future::ready(()))
                    .await;
                if let Some(Err(error)) = ended {
                    tracing::warn!(%error, "rolling back a dropped transaction failed");
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use sqlx::mysql::MySqlConnectOptions;

    use super::*;
    use crate::db::{Kind, PoolConfig};
    use crate::testing::{TestDatabase, execute_raw, test_database_url};
    use crate::{Db, SqlxPool};
    use corlith_core::Opaque;

    #[test]
    fn only_a_statement_that_ran_to_its_end_lets_another_run() {
        let mut progress = Progress::default();
        progress.begins().expect("the first");
        progress.ended(Ok(())).expect("ran");
        progress.begins().expect("after one that succeeded");
        let failed = progress.ended(Err::<(), _>(sqlx::Error::RowNotFound));
        failed.expect_err("failed");
        progress.begins().expect("after one that failed");

        // Cut off: `ended` is never reached.
        let refused = progress.begins().expect_err("refused").to_string();
        assert!(refused.contains("cut off"), "{refused}");
        progress.check().expect_err("still refused");

        let mut broken = Progress::default();
        broken.begins().expect("the first");
        let failed = broken.ended(Err::<(), _>(sqlx::Error::Protocol("odd".into())));
        failed.expect_err("failed");
        let refused = broken.begins().expect_err("refused").to_string();
        assert!(refused.contains("odd"), "{refused}");
    }

    /// A test database behind a forwarder that can stop, with a pool of one connection through it
    /// whose statements are given `limit` once nobody waits for them. `None` on other databases.
    struct Behind {
        database: TestDatabase,
        db: Db,
        /// Says `true` to stop forwarding, with every connection left open until this is dropped.
        stop: tokio::sync::watch::Sender<bool>,
    }

    async fn behind(limit: Duration) -> Option<Behind> {
        let url = test_database_url().expect("a test database URL");
        let database = TestDatabase::create(&url).await.expect("database");
        let name = match database.db().sqlx_pool().expect("a pool") {
            SqlxPool::MySql(pool) => pool.connect_options().get_database().map(str::to_owned),
            _ => {
                database.drop_database().await.expect("dropped");
                return None;
            }
        }
        .expect("a database name");
        let options = MySqlConnectOptions::from_str(&url).expect("options");
        let server = (options.get_host().to_owned(), options.get_port());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let port = listener.local_addr().expect("address").port();
        let (stop, stopped) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            while let Ok((mut near, _)) = listener.accept().await {
                let (server, mut stopped) = (server.clone(), stopped.clone());
                let mut stopped_again = stopped.clone();
                tokio::spawn(async move {
                    let mut far = tokio::net::TcpStream::connect(server).await.expect("far");
                    // Without anyone who could say so it never stops.
                    let stops = async {
                        if stopped.wait_for(|stopped| *stopped).await.is_err() {
                            std::future::pending::<()>().await;
                        }
                    };
                    let stopped = tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut near, &mut far) => false,
                        () = stops => true,
                    };
                    if stopped {
                        // Both ends stay open, and hear nothing, until the test lets go.
                        while stopped_again.changed().await.is_ok() {}
                    }
                });
            }
        });
        let options = options.host("127.0.0.1").port(port).database(&name);
        let mut db = Db::connect_mysql(options, PoolConfig::sized(1))
            .await
            .expect("connects");
        let Kind::MySql { places, flavor } = &*db.kind else {
            panic!("a MySQL pool");
        };
        let (mut places, flavor) = (places.clone(), *flavor);
        places.limit = limit;
        db.kind = Opaque::new(Kind::MySql { places, flavor });
        execute_raw(&db, "CREATE TABLE numbers (n BIGINT PRIMARY KEY)")
            .await
            .expect("table");
        Some(Behind { database, db, stop })
    }

    fn insert(n: i64) -> sea_query::InsertStatement {
        sea_query::Query::insert()
            .into_table("numbers")
            .columns(["n"])
            .values_panic([n.into()])
            .to_owned()
    }

    async fn size_falls_to_zero(db: &Db) {
        let Some(SqlxPool::MySql(pool)) = db.sqlx_pool() else {
            panic!("a MySQL pool");
        };
        while pool.size() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Longer than the limit the tests set, shorter than any other that could end the wait.
    const SOON: Duration = Duration::from_secs(4);

    /// A statement given up that goes on for longer than its limit costs its connection, not its
    /// place: that is free while the statement still waits, and the connection is not used again.
    #[tokio::test]
    async fn a_statement_given_up_holds_its_place_no_longer_than_its_limit() {
        let Some(Behind { database, db, .. }) = behind(Duration::from_secs(1)).await else {
            return;
        };
        let other = database.db();
        let mut holder = other.begin().await.expect("transaction");
        holder.execute(&insert(1)).await.expect("written");
        tokio::time::timeout(Duration::from_millis(300), db.execute(&insert(1)))
            .await
            .expect_err("it waits for the lock");
        assert_eq!(db.closed_connections(), 0, "its time is not over");
        tokio::time::timeout(SOON, db.ping())
            .await
            .expect("the place is free")
            .expect("answers");
        assert_eq!(db.closed_connections(), 1);
        holder.rollback().await.expect("let go");
        db.close().await;
        database.drop_database().await.expect("dropped");
    }

    /// Work that says how long it may take, and a transaction that bounds its lock waits, can have
    /// the server wait for longer than its default: a statement given up there outlasts that too.
    #[tokio::test]
    async fn a_statement_given_up_outlasts_the_longest_wait_it_was_allowed() {
        let Some(Behind { database, db, .. }) = behind(Duration::from_secs(1)).await else {
            return;
        };
        let Kind::MySql { places, .. } = &*db.kind else {
            panic!("a MySQL pool");
        };
        let limit = |conn: &MySqlConn| conn.held.as_ref().expect("held").limit.as_secs();
        let long = std::time::Instant::now() + Duration::from_secs(300);
        let conn = corlith_core::deadline::within(long, MySqlConn::acquire(places)).await;
        // A little of the time has passed.
        let allowed = limit(&conn.expect("a connection"));
        assert!((300..=310).contains(&allowed), "{allowed}");
        let mut conn = MySqlConn::acquire(places).await.expect("a connection");
        assert_eq!(limit(&conn), 1, "the limit of other work");
        conn.may_wait(Duration::from_secs(120));
        assert_eq!(limit(&conn), 130);
        drop(conn);
        let mut tx = db.begin().await.expect("transaction");
        tx.bound_lock_waits(Duration::from_secs(120))
            .await
            .expect("bounded");
        let crate::db::TxInner::Base(crate::db::BaseTx::MySql { tx: conn, .. }) = &tx.inner else {
            panic!("a MySQL transaction");
        };
        assert_eq!(limit(conn), 130);
        tx.rollback().await.expect("rolled back");
        db.close().await;
        database.drop_database().await.expect("dropped");
    }

    /// Sixty-fourth review BE3: the `ROLLBACK` of a transaction that was dropped has a limit too.
    /// On a server that stopped answering it never ends, and its place would be lost.
    #[tokio::test]
    async fn a_dropped_transaction_gives_up_on_a_server_that_does_not_answer() {
        let Some(Behind { database, db, stop }) = behind(Duration::from_secs(1)).await else {
            return;
        };
        let mut tx = db.begin().await.expect("transaction");
        tx.execute(&insert(1)).await.expect("written");
        stop.send(true).expect("the forwarder listens");
        drop(tx);
        tokio::time::timeout(SOON, size_falls_to_zero(&db))
            .await
            .expect("the place is free");
        assert_eq!(db.closed_connections(), 1);
        // The server still has the transaction, whose locks would keep the database.
        drop(stop);
        database.drop_database().await.expect("dropped");
    }
}
