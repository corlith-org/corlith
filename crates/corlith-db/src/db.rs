use std::str::FromStr;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use corlith_core::boxed::Boxed;
use corlith_core::settings::DatabaseSettings;
use corlith_core::{Error, Opaque, Result};
use sqlx::mysql::{MySqlConnectOptions, MySqlConnection, MySqlPool, MySqlPoolOptions};
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions, Postgres};
use sqlx::sqlite::{
    Sqlite, SqliteConnectOptions, SqliteConnection, SqliteJournalMode, SqlitePool,
    SqlitePoolOptions,
};
use sqlx::{Connection, Executor, Transaction};

use crate::DbResultExt;
use crate::backend::{self, Backend, Dialect, MySqlFlavor, Scheme};
use crate::exec::{Conn, trusted};
use crate::progress::{MySqlConn, MySqlPlaces, Progress};
use crate::scope::{Nested, Shared};

/// How long a SQLite connection waits for the write lock before failing with `SQLITE_BUSY`.
pub const SQLITE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a write on SQLite waits in all for others: a statement of its own, and
/// [`Db::begin_write`]. SQLite's own wait ([`SQLITE_BUSY_TIMEOUT`]) is no queue: whoever asks at the
/// right moment is next, so in a rush one of them can miss its turn until its time is over. It then
/// asks again, having given its connection back in between; nothing of it was done.
pub const SQLITE_WRITE_WAIT: Duration = Duration::from_secs(15);
/// How long [`Db::begin_locked`] keeps retrying SQLite's write lock.
pub const SQLITE_LOCK_WAIT: Duration = Duration::from_secs(60);
/// How many times in all [`Db::retry_transient`] runs a transaction that keeps losing lock
/// conflicts.
pub const TRANSIENT_ATTEMPTS: u32 = 3;

/// A connection pool to any supported database. One binary serves all of them; the backend
/// is chosen by [`Db::connect`] from the URL scheme.
///
/// Statements are sea-query trees executed with [`Db::execute`], [`Db::fetch_all`],
/// [`Db::fetch_optional`] and [`Db::fetch_one`] (and the same methods on [`Tx`]). The pool
/// itself is private: SQL reaches the database only through this crate.
///
/// A `Db` can also stand for one open transaction ([`Scope::db`]): every statement and
/// every transaction begun on it then runs inside that transaction (nested transactions
/// become savepoints), so services written against `Db` compose into one atomic change.
#[derive(Debug, Clone)]
pub struct Db {
    pub(crate) kind: Opaque<Kind>,
    /// One strong count per handle: [`Db::watch`] reports when every handle is gone.
    live: Arc<()>,
    /// Tables this handle may not write ([`Db::guarded`]); kept by every handle,
    /// transaction and scope derived from it.
    pub(crate) guard: Option<Arc<crate::guard::Guard>>,
}

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    Postgres(PgPool),
    MySql {
        places: MySqlPlaces,
        flavor: MySqlFlavor,
    },
    Sqlite(SqlitePool),
    /// Statements run in one shared transaction ([`Scope`]).
    Scoped(Opaque<Shared>),
}

/// The underlying sqlx pool, for third-party libraries built on sqlx (creating the session
/// table). Application code never runs SQL through it: statements go through [`Db`], which on
/// MySQL and MariaDB alone lets one run to its end when its caller goes away.
#[derive(Debug, Clone, Copy)]
pub enum SqlxPool<'a> {
    Postgres(&'a PgPool),
    MySql(&'a MySqlPool),
    Sqlite(&'a SqlitePool),
}

/// Reports whether any handle of a [`Db`] (any clone, transaction or scope) still exists.
/// Used by tests that prove a dropped application frees its pool.
#[derive(Debug, Clone)]
pub struct DbWatch(Weak<()>);

impl DbWatch {
    /// Whether a handle to the pool still exists.
    pub fn alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

/// An open transaction on any backend. Dropping it without [`Tx::commit`] rolls it back.
///
/// A statement in it that is cut off (its future dropped before it ended, as a time limit on it
/// does) ends the transaction: every later statement and [`Tx::commit`] fail, and all of it is
/// rolled back. So does one that failed because the time of the work was over
/// ([`corlith_core::deadline`]). Without such a time, a statement ended by a limit the operator set
/// on the server is an error like any other: whoever began the transaction decides.
#[derive(Debug)]
pub struct Tx {
    pub(crate) inner: TxInner,
    pub(crate) guard: Option<Arc<crate::guard::Guard>>,
    /// A statement failed after the time of the work was over ([`corlith_core::deadline`]).
    /// SQLite has then rolled everything back, and what came after it would stand alone: nothing
    /// more runs here, and nothing is committed.
    pub(crate) cut_off: bool,
    pub(crate) after: After,
}

/// What is done once a transaction has committed ([`Tx::after_commit`]).
#[derive(Default)]
pub(crate) struct After(Vec<Box<dyn FnOnce() + Send + Sync>>);

impl After {
    pub(crate) fn append(&mut self, mut other: Self) {
        self.0.append(&mut other.0);
    }

    pub(crate) fn run(self) {
        for work in self.0 {
            work();
        }
    }
}

impl std::fmt::Debug for After {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("After").field(&self.0.len()).finish()
    }
}

/// What a transaction that was cut off answers.
pub(crate) const CUT_OFF: &str = "the time was over: the transaction is rolled back";

/// Whether a statement ended as `outcome` because the time of the work was over
/// ([`corlith_core::deadline`]): it failed after that, or the server ended it for its time, which it
/// may do a moment before this process's clock gets there.
pub(crate) fn cut_off_by_time<T>(outcome: &Result<T>) -> bool {
    let (Err(error), Some(left)) = (outcome, corlith_core::deadline::time_left()) else {
        return false;
    };
    left.is_zero() || crate::error::is_timed_out(error)
}

#[derive(Debug)]
pub(crate) enum TxInner {
    Base(BaseTx),
    /// A savepoint inside a [`Scope`]'s transaction.
    Nested(Nested),
}

/// A real database transaction.
#[derive(Debug)]
pub(crate) enum BaseTx {
    Postgres(Transaction<'static, Postgres>, Progress),
    MySql { tx: MySqlConn, flavor: MySqlFlavor },
    Sqlite(Transaction<'static, Sqlite>, Progress),
}

/// Sets a MySQL/MariaDB session's lock wait back to the server's default ([`mysql_time`]).
/// Both kinds: for a row, and for a table whose definition another connection changes.
const MYSQL_LOCK_WAIT_DEFAULT: &str =
    "SET SESSION innodb_lock_wait_timeout = DEFAULT, lock_wait_timeout = DEFAULT";

/// Ends a transaction the last user of a MySQL/MariaDB connection left open, sent as the pool
/// hands it out, before [`mysql_time`]. This crate's own transactions never leave one
/// ([`MySqlConn`]); a library's on the raw pool ([`Db::sqlx_pool`]) can: sqlx (0.9.1) sends no
/// `ROLLBACK` for a transaction cut off while its `BEGIN` was under way, and without this the next
/// user's statements would run inside it, succeed, and never be committed. Outside a transaction
/// it does nothing. PostgreSQL and SQLite are rolled back by their drivers.
const MYSQL_END_TRANSACTION: &str = "ROLLBACK";

/// How long a MySQL/MariaDB connection given back to the pool may take to answer before it is
/// closed and its place in the pool freed. Also how long a pool that is being closed waits for a
/// statement whose caller has gone.
///
/// This is the second line. A statement of this crate runs to its end before its connection is
/// given back, and one that does not has its connection closed without being asked
/// ([`MySqlConn`]). What is left for this limit is a statement cut off on the raw pool
/// ([`Db::sqlx_pool`]), which nothing here sees, and a server that stopped answering: sqlx (0.9.1)
/// sets no limit of its own, so the place would be lost until the server
/// closes the connection (`wait_timeout`, eight hours by default). It is not a proof: after a cut
/// in the middle of a row the driver takes content for protocol, and the check relies on that
/// failing (sixty-first review BB2).
pub(crate) const MYSQL_RETURN_LIMIT: Duration = Duration::from_secs(5);

/// How long a MySQL/MariaDB statement whose caller has gone may go on before its connection is
/// closed and its place in the pool freed ([`MySqlConn`]), given how long the server lets a
/// statement wait for a row lock (`lock_wait`): ten seconds more than that, so that the wait ends
/// first and the place is counted for as long as the server has the session; a minute at least, ten
/// at most.
pub(crate) fn given_up_limit(lock_wait: Duration) -> Duration {
    lock_wait
        .saturating_add(Duration::from_secs(10))
        .clamp(Duration::from_secs(60), Duration::from_secs(600))
}

/// Run once on every new MySQL/MariaDB connection. sqlx's own connect-time `SET` already
/// covers `NAMES utf8mb4 COLLATE utf8mb4_bin` and `time_zone='+00:00'` (set explicitly in
/// [`mysql_options`]); the isolation level matches Postgres' default.
const MYSQL_SESSION: &str = "SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED";

// How long the server may work for whoever takes a connection: what [`corlith_core::deadline`]
// says, else the server's own defaults. Set on every connection as the pool hands it out, so that
// no limit, nor a bound of [`Tx::bound_lock_waits`], outlives the use it was set for, however that
// ended: committed, rolled back, or dropped half way by a cancelled task (twenty-seventh review
// T3). The one statement is also the check that the connection is alive (a failure discards it and
// another is taken), in place of the pool's own ping. Past the limit the statement fails with an
// ordinary error: a call that gave up leaves nothing at work for long (forty-ninth review AP8).

/// Milliseconds left, one at least: zero would mean no limit.
fn millis_left() -> Option<u128> {
    corlith_core::deadline::time_left().map(|left| left.as_millis().max(1))
}

/// Postgres: every statement, and within it every wait for a lock.
fn postgres_time() -> String {
    let limit = millis_left().map_or("DEFAULT".to_owned(), |millis| format!("'{millis}ms'"));
    format!("SET statement_timeout = {limit}; SET lock_timeout = {limit}")
}

/// MySQL and MariaDB: waits for a lock, in whole seconds, and beside that MariaDB every
/// statement, MySQL every `SELECT` (it has no limit for others). Each reads its own comment.
fn mysql_time() -> String {
    let Some(millis) = millis_left() else {
        return format!(
            "{MYSQL_LOCK_WAIT_DEFAULT} /*M! , max_statement_time = DEFAULT */ \
             /*!80000 , max_execution_time = DEFAULT */"
        );
    };
    format!(
        "SET SESSION innodb_lock_wait_timeout = {0}, lock_wait_timeout = {0} \
         /*M! , max_statement_time = {1}.{2:03} */ /*!80000 , max_execution_time = {millis} */",
        millis.div_ceil(1000),
        millis / 1000,
        millis % 1000,
    )
}

/// SQLite: the wait for the write lock, and every statement, which is asked now and then whether
/// it may go on.
async fn sqlite_time(conn: &mut SqliteConnection) -> std::result::Result<(), sqlx::Error> {
    /// Steps of SQLite's machine between two questions: some microseconds.
    const STEPS: i32 = 1000;
    let left = corlith_core::deadline::time_left();
    let wait = left.map_or(SQLITE_BUSY_TIMEOUT, |left| left.min(SQLITE_BUSY_TIMEOUT));
    let wait = format!("PRAGMA busy_timeout = {}", wait.as_millis().max(1));
    conn.execute(trusted(wait)).await?;
    let mut handle = conn.lock_handle().await?;
    match left.map(|left| Instant::now() + left) {
        Some(deadline) => handle.set_progress_handler(STEPS, move || Instant::now() < deadline),
        None => handle.remove_progress_handler(),
    }
    Ok(())
}

impl Db {
    fn new(kind: Kind) -> Self {
        Self {
            kind: Opaque::new(kind),
            live: Arc::new(()),
            guard: None,
        }
    }

    pub(crate) fn scoped(&self, shared: Opaque<Shared>) -> Self {
        Self {
            kind: Opaque::new(Kind::Scoped(shared)),
            live: Arc::clone(&self.live),
            guard: self.guard.clone(),
        }
    }

    /// Open a pool for `settings.url`: `postgres://`, `mysql://` / `mariadb://` or `sqlite:`.
    ///
    /// * **SQLite:** WAL journal, [`SQLITE_BUSY_TIMEOUT`], `foreign_keys=ON`; the file is
    ///   created if missing.
    /// * **MySQL / MariaDB:** `utf8mb4` with binary collation, session time zone `+00:00`,
    ///   `READ COMMITTED`. The flavour is detected; releases below MySQL 8.4 or MariaDB
    ///   10.11 are refused.
    /// * **Postgres:** releases below 15 are refused.
    ///
    /// Opening a connection (also later, from the pool) gives up after
    /// `settings.connect_timeout_secs`.
    pub async fn connect(settings: &DatabaseSettings) -> Result<Self> {
        let url = settings.url.as_str();
        let pool = PoolConfig {
            max: settings.max_connections,
            timeout: Duration::from_secs(settings.connect_timeout_secs.max(1)),
        };
        match backend::scheme(url)? {
            Scheme::Postgres => {
                Self::connect_postgres(PgConnectOptions::from_str(url).storage()?, pool).await
            }
            Scheme::MySql => {
                Self::connect_mysql(MySqlConnectOptions::from_str(url).storage()?, pool).await
            }
            Scheme::Sqlite => {
                Self::connect_sqlite(SqliteConnectOptions::from_str(url).storage()?, pool).await
            }
        }
    }

    /// [`Self::connect`] for whoever only looks: an SQLite file is opened read-only and must be
    /// there. It keeps its journal mode, its rights and its bytes, and no file appears beside it.
    /// Only where one that was left open has its `-wal` already may SQLite add the `-shm` it reads
    /// that by. A database server decides by the user's rights.
    pub async fn connect_to_look(settings: &DatabaseSettings) -> Result<Self> {
        let url = settings.url.as_str();
        if !matches!(backend::scheme(url)?, Scheme::Sqlite) {
            return Self::connect(settings).await;
        }
        let options = SqliteConnectOptions::from_str(url).storage()?;
        // What was not written into the file yet stands beside it, and has to be read as well.
        // Without that nothing is missing in the file, and SQLite needs no file of its own.
        let beside = |suffix: &str| {
            let mut name = options.get_filename().as_os_str().to_owned();
            name.push(suffix);
            std::path::Path::new(&name).exists()
        };
        let whole = !beside("-wal") && !beside("-journal");
        let options = options
            .read_only(true)
            .create_if_missing(false)
            .immutable(whole)
            .busy_timeout(SQLITE_BUSY_TIMEOUT);
        let pool = SqlitePoolOptions::new()
            .max_connections(settings.max_connections)
            .acquire_timeout(Duration::from_secs(settings.connect_timeout_secs.max(1)))
            .connect_with(options)
            .await
            .storage()?;
        Ok(Self::new(Kind::Sqlite(pool)))
    }

    pub(crate) async fn connect_postgres(
        options: PgConnectOptions,
        pool: PoolConfig,
    ) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(pool.max)
            .acquire_timeout(pool.timeout)
            .test_before_acquire(false)
            .after_connect(|conn, _| {
                Box::pin(async move {
                    let set = sqlx::raw_sql(trusted(postgres_time())).execute(conn).await;
                    set.map(drop)
                })
            })
            .before_acquire(|conn, _| {
                Box::pin(async move {
                    let set = sqlx::raw_sql(trusted(postgres_time())).execute(conn).await;
                    set.map(|_| true)
                })
            })
            .connect_with(options)
            .await
            .storage()?;
        let (version,): (String,) = sqlx::query_as("SHOW server_version_num")
            .fetch_one(&pool)
            .await
            .storage()?;
        backend::check_postgres(&version)?;
        Ok(Self::new(Kind::Postgres(pool)))
    }

    pub(crate) async fn connect_mysql(
        options: MySqlConnectOptions,
        pool: PoolConfig,
    ) -> Result<Self> {
        let pool = MySqlPoolOptions::new()
            .max_connections(pool.max)
            .acquire_timeout(pool.timeout)
            .after_connect(|conn, _| {
                Box::pin(async move {
                    conn.execute(MYSQL_SESSION).await?;
                    conn.execute(trusted(mysql_time())).await.map(drop)
                })
            })
            .after_release(|conn, _| Box::pin(answers(conn)))
            // What the last user may have left, undone as each connection is handed out. This
            // is also the check that the connection is alive (a failure discards it and another
            // is taken), in place of the pool's own ping.
            .test_before_acquire(false)
            .before_acquire(|conn, _| {
                Box::pin(async move {
                    // Both in one round trip.
                    let undo = format!("{MYSQL_END_TRANSACTION}; {}", mysql_time());
                    conn.execute(trusted(undo)).await.map(|_| true)
                })
            })
            .connect_with(mysql_options(options))
            .await
            .storage()?;
        let (version, lock_wait): (String, i64) =
            sqlx::query_as("SELECT VERSION(), CAST(@@GLOBAL.innodb_lock_wait_timeout AS SIGNED)")
                .fetch_one(&pool)
                .await
                .storage()?;
        let flavor = backend::mysql_flavor(&version)?;
        let limit = given_up_limit(Duration::from_secs(lock_wait.unsigned_abs()));
        let places = MySqlPlaces::new(pool, limit);
        Ok(Self::new(Kind::MySql { places, flavor }))
    }

    pub(crate) async fn connect_sqlite(
        options: SqliteConnectOptions,
        pool: PoolConfig,
    ) -> Result<Self> {
        let path = options.get_filename();
        if !path.as_os_str().is_empty() && path != std::path::Path::new(":memory:") {
            has_folder(path)?;
            owner_only(path)?;
        }
        let pool = SqlitePoolOptions::new()
            .max_connections(pool.max)
            .acquire_timeout(pool.timeout)
            .test_before_acquire(false)
            .after_connect(|conn, _| Box::pin(sqlite_time(conn)))
            .before_acquire(|conn, _| {
                Box::pin(async move { sqlite_time(conn).await.map(|()| true) })
            })
            .connect_with(sqlite_options(options))
            .await
            .storage()?;
        Ok(Self::new(Kind::Sqlite(pool)))
    }

    pub fn backend(&self) -> Backend {
        match &*self.kind {
            Kind::Postgres(_) => Backend::Postgres,
            Kind::MySql {
                flavor: MySqlFlavor::MySql,
                ..
            } => Backend::MySql,
            Kind::MySql {
                flavor: MySqlFlavor::MariaDb,
                ..
            } => Backend::MariaDb,
            Kind::Sqlite(_) => Backend::Sqlite,
            Kind::Scoped(shared) => shared.backend(),
        }
    }

    pub fn dialect(&self) -> Dialect {
        self.backend().dialect()
    }

    /// The sqlx pool, for libraries built on sqlx (see [`SqlxPool`]); `None` for a
    /// [`Scope`]'s handle, which has no pool of its own, and for a [guarded](Self::guarded)
    /// handle (raw SQL on its pool would bypass the guard).
    pub fn sqlx_pool(&self) -> Option<SqlxPool<'_>> {
        if self.guard.is_some() {
            return None;
        }
        self.pool()
    }

    /// The pool behind this handle, guarded or not (for this crate's own execution).
    pub(crate) fn pool(&self) -> Option<SqlxPool<'_>> {
        match &*self.kind {
            Kind::Postgres(pool) => Some(SqlxPool::Postgres(pool)),
            Kind::MySql { places, .. } => Some(SqlxPool::MySql(&places.pool)),
            Kind::Sqlite(pool) => Some(SqlxPool::Sqlite(pool)),
            Kind::Scoped(_) => None,
        }
    }

    /// A handle to the same pool (or scope) that refuses to write `tables`: an `INSERT`,
    /// `UPDATE`, `DELETE`, `REPLACE` or `TRUNCATE` naming one of them fails with
    /// [`Error::AccessDenied`], on the handle and on every transaction and [`Scope`] begun
    /// from it; its raw pool is not handed out ([`Self::sqlx_pool`] is `None`) and it
    /// applies no migrations. Guards only add up: no handle derived from a guarded one
    /// writes what it guards. (A defence in depth for code that is handed a database
    /// handle, not a sandbox: whoever can open their own connection is not bound by it.)
    #[must_use]
    pub fn guarded(&self, tables: &[&'static str]) -> Self {
        let mut guard = self.guard.as_deref().cloned().unwrap_or_default();
        guard.add(tables);
        Self {
            kind: self.kind.clone(),
            live: Arc::clone(&self.live),
            guard: Some(Arc::new(guard)),
        }
    }

    /// Whether this handle refuses to write some tables ([`Self::guarded`]).
    pub fn is_guarded(&self) -> bool {
        self.guard.is_some()
    }

    /// Whether this handle runs in a [`Scope`]'s transaction.
    pub fn is_scoped(&self) -> bool {
        matches!(*self.kind, Kind::Scoped(_))
    }

    /// Watch for every handle of this pool being dropped.
    pub fn watch(&self) -> DbWatch {
        DbWatch(Arc::downgrade(&self.live))
    }

    /// Start a transaction for reads, or for writes that do not read first. On a scoped
    /// handle this is a savepoint in the scope's transaction.
    ///
    /// Boxed ([`corlith_core::boxed`]).
    pub fn begin(&self) -> Boxed<'_, Result<Tx>> {
        Box::pin(self.begin_now())
    }

    async fn begin_now(&self) -> Result<Tx> {
        let inner = match &*self.kind {
            Kind::Postgres(pool) => TxInner::Base(BaseTx::Postgres(
                pool.begin().await.storage()?,
                Progress::default(),
            )),
            Kind::MySql { places, flavor } => TxInner::Base(BaseTx::MySql {
                tx: MySqlConn::begin(places).await?,
                flavor: *flavor,
            }),
            Kind::Sqlite(pool) => TxInner::Base(BaseTx::Sqlite(
                pool.begin().await.storage()?,
                Progress::default(),
            )),
            Kind::Scoped(shared) => TxInner::Nested(Nested::begin(shared).await?),
        };
        Ok(Tx {
            inner,
            guard: self.guard.clone(),
            cut_off: false,
            after: After::default(),
        })
    }

    /// Start a transaction that will write. On SQLite this is `BEGIN IMMEDIATE`: it takes the
    /// write lock up front (waiting up to [`SQLITE_WRITE_WAIT`]), so a read followed by a
    /// write cannot fail half way with `SQLITE_BUSY`. Elsewhere it is [`Db::begin`].
    ///
    /// Boxed ([`corlith_core::boxed`]).
    pub fn begin_write(&self) -> Boxed<'_, Result<Tx>> {
        self.begin_locked_within(SQLITE_WRITE_WAIT)
    }

    /// [`Db::begin_write`] for long-held exclusive work (migrations, site-wide locks): on
    /// SQLite, `BEGIN IMMEDIATE` is retried while another writer holds the lock, up to
    /// [`SQLITE_LOCK_WAIT`]; elsewhere it is [`Db::begin`].
    pub async fn begin_locked(&self) -> Result<Tx> {
        self.begin_locked_within(SQLITE_LOCK_WAIT).await
    }

    /// [`Db::begin_locked`], retrying SQLite's write lock for `limit` only (one try at least,
    /// which itself waits up to [`SQLITE_BUSY_TIMEOUT`]); elsewhere it is [`Db::begin`].
    ///
    /// Boxed ([`corlith_core::boxed`]).
    pub fn begin_locked_within(&self, limit: Duration) -> Boxed<'_, Result<Tx>> {
        Box::pin(self.begin_locked_within_now(limit))
    }

    async fn begin_locked_within_now(&self, limit: Duration) -> Result<Tx> {
        let Kind::Sqlite(pool) = &*self.kind else {
            return self.begin_now().await;
        };
        let patience = Patience::new(limit);
        loop {
            match pool.begin_with("BEGIN IMMEDIATE").await {
                Ok(tx) => {
                    return Ok(Tx {
                        inner: TxInner::Base(BaseTx::Sqlite(tx, Progress::default())),
                        guard: self.guard.clone(),
                        cut_off: false,
                        after: After::default(),
                    });
                }
                Err(error) => {
                    let error = crate::map_error(error);
                    if !patience.goes_on(&error).await {
                        return Err(error);
                    }
                }
            }
        }
    }

    /// Run `transaction` — which must begin, and commit, its own transaction on this handle and
    /// do nothing outside it, so that running it again is safe — again when it fails with a
    /// deadlock or serialization failure ([`crate::is_transient`]), up to
    /// [`TRANSIENT_ATTEMPTS`] times in all (thirty-third review Z5). On a scoped handle it runs
    /// once: the scope's own transaction has failed with it.
    pub async fn retry_transient<T, F, Fut>(&self, transaction: F) -> Result<T>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        retry_transient(!self.is_scoped(), transaction).await
    }

    /// How many connections of this pool were closed because a statement on them did not run to
    /// its end: it went on for too long after its caller had gone, or the connection failed under
    /// it. Always 0 on PostgreSQL and SQLite, whose drivers see to it, and on a scoped handle.
    pub fn closed_connections(&self) -> u64 {
        match &*self.kind {
            Kind::MySql { places, .. } => places.closed(),
            Kind::Postgres(_) | Kind::Sqlite(_) | Kind::Scoped(_) => 0,
        }
    }

    /// Close every connection, waiting for checked-out ones to come back. Does nothing on
    /// a scoped handle.
    pub async fn close(&self) {
        match &*self.kind {
            Kind::Postgres(pool) => pool.close().await,
            Kind::MySql { places, .. } => places.pool.close().await,
            Kind::Sqlite(pool) => pool.close().await,
            Kind::Scoped(_) => {}
        }
    }
}

/// Pool sizing and connect timeout.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PoolConfig {
    pub max: u32,
    pub timeout: Duration,
}

impl PoolConfig {
    pub(crate) fn sized(max: u32) -> Self {
        Self {
            max,
            timeout: Duration::from_secs(30),
        }
    }
}

impl BaseTx {
    pub(crate) fn backend(&self) -> Backend {
        match self {
            Self::Postgres(..) => Backend::Postgres,
            Self::MySql {
                flavor: MySqlFlavor::MySql,
                ..
            } => Backend::MySql,
            Self::MySql {
                flavor: MySqlFlavor::MariaDb,
                ..
            } => Backend::MariaDb,
            Self::Sqlite(..) => Backend::Sqlite,
        }
    }

    /// Fails once a statement in this transaction did not run to its end: nothing more runs in it.
    fn check(&self) -> Result<()> {
        match self {
            Self::Postgres(_, progress) | Self::Sqlite(_, progress) => progress.check(),
            Self::MySql { tx, .. } => tx.check(),
        }
    }

    /// Commit; a transaction with a statement that did not run to its end is dropped instead,
    /// which rolls it back, and the reason returned.
    ///
    /// Boxed ([`corlith_core::boxed`]).
    pub(crate) fn commit(self) -> Boxed<'static, Result<()>> {
        Box::pin(self.commit_now())
    }

    async fn commit_now(self) -> Result<()> {
        self.check()?;
        match self {
            Self::Postgres(tx, _) => tx.commit().await.storage(),
            Self::MySql { tx, .. } => tx.commit().await,
            Self::Sqlite(tx, _) => tx.commit().await.storage(),
        }
    }

    /// Roll back. After a statement that did not run to its end dropping the transaction does it,
    /// and is not waited for: the server may still be busy with that statement.
    ///
    /// Boxed ([`corlith_core::boxed`]).
    pub(crate) fn rollback(self) -> Boxed<'static, Result<()>> {
        Box::pin(self.rollback_now())
    }

    async fn rollback_now(self) -> Result<()> {
        if self.check().is_err() {
            return Ok(());
        }
        match self {
            Self::Postgres(tx, _) => tx.rollback().await.storage(),
            Self::MySql { tx, .. } => tx.rollback().await,
            Self::Sqlite(tx, _) => tx.rollback().await.storage(),
        }
    }

    /// Bound every later lock wait of this transaction by `limit`, or (`None`) set it back to
    /// the server's default (see [`Tx::bound_lock_waits`]).
    pub(crate) async fn bound(&mut self, limit: Option<Duration>) -> Result<()> {
        if let (Self::MySql { tx, .. }, Some(limit)) = (&mut *self, limit) {
            tx.may_wait(limit);
        }
        let sql = match (&*self, limit) {
            // Transaction-local: it ends with the transaction.
            (Self::Postgres(..), Some(limit)) => {
                format!("SET LOCAL lock_timeout = '{}ms'", limit.as_millis().max(1))
            }
            (Self::Postgres(..), None) => "SET LOCAL lock_timeout = DEFAULT".to_owned(),
            // The session's: set back as the pool hands the connection out again.
            (Self::MySql { .. }, Some(limit)) => format!(
                "SET SESSION innodb_lock_wait_timeout = {0}, lock_wait_timeout = {0}",
                limit.as_millis().div_ceil(1000).max(1)
            ),
            (Self::MySql { .. }, None) => MYSQL_LOCK_WAIT_DEFAULT.to_owned(),
            // A writer waits for SQLite's one write lock up to the busy timeout.
            (Self::Sqlite(..), _) => return Ok(()),
        };
        self.conn()?.run_rendered(sql).await
    }

    pub(crate) fn conn(&mut self) -> Result<Conn<'_>> {
        Ok(match self {
            Self::Postgres(tx, progress) => Conn::Postgres(tx, progress),
            Self::MySql { tx, .. } => Conn::MySql(tx),
            Self::Sqlite(tx, progress) => Conn::Sqlite(tx, progress),
        })
    }
}

impl Tx {
    pub fn backend(&self) -> Backend {
        match &self.inner {
            TxInner::Base(base) => base.backend(),
            TxInner::Nested(nested) => nested.backend(),
        }
    }

    pub fn dialect(&self) -> Dialect {
        self.backend().dialect()
    }

    /// Whether anything may still run here.
    pub(crate) fn check_time(&self) -> Result<()> {
        if self.cut_off {
            return Err(Error::storage(CUT_OFF));
        }
        Ok(())
    }

    /// Note how a statement ended.
    pub(crate) fn note<T>(&mut self, outcome: &Result<T>) {
        self.cut_off |= cut_off_by_time(outcome);
    }

    pub async fn commit(self) -> Result<()> {
        // Dropped, and so rolled back, if it was cut off.
        self.check_time()?;
        match self.inner {
            TxInner::Base(base) => {
                base.commit().await?;
                self.after.run();
                Ok(())
            }
            TxInner::Nested(nested) => nested.release(self.after).await,
        }
    }

    /// Do `work` once what this transaction wrote can be read by others: after its commit, and
    /// after that of the [`Scope`](crate::Scope) it is a savepoint of. Never when it is rolled
    /// back; when only an enclosing savepoint is, it is still done, so `work` tells others to look
    /// (it wakes who reads what was written) and decides nothing. A process that ends right after
    /// the commit does not do it. It must not wait.
    pub fn after_commit(&mut self, work: impl FnOnce() + Send + Sync + 'static) {
        self.after.0.push(Box::new(work));
    }

    pub async fn rollback(self) -> Result<()> {
        match self.inner {
            TxInner::Base(base) => base.rollback().await,
            TxInner::Nested(nested) => nested.rollback().await,
        }
    }

    /// Bound, on the database server, how long each later statement of this transaction waits
    /// for a lock another transaction holds: past `limit` the statement fails with an ordinary
    /// error, and the caller rolls back — rather than cancelling the work mid-statement, which
    /// would leave the statement queued on the server and the transaction open until the
    /// connection is next used (twenty-sixth review S2).
    ///
    /// * PostgreSQL: `lock_timeout`, for this transaction only (`SET LOCAL`).
    /// * MySQL/MariaDB: the session's `innodb_lock_wait_timeout`, and `lock_wait_timeout` for a
    ///   table whose definition is being changed (whole seconds, one at least), set back to the server's default by the pool as it next hands the connection out —
    ///   whether the transaction committed, rolled back or was dropped half way (twenty-seventh
    ///   review T3).
    /// * SQLite: nothing to do — a writer waits for the one write lock up to
    ///   [`SQLITE_BUSY_TIMEOUT`] (and [`Db::begin_locked_within`] bounds taking it).
    ///
    /// Only on a transaction of its own, not on a savepoint of a [`crate::Scope`].
    pub async fn bound_lock_waits(&mut self, limit: Duration) -> Result<()> {
        match &mut self.inner {
            TxInner::Base(base) => base.bound(Some(limit)).await,
            TxInner::Nested(_) => Err(Error::internal(
                "lock waits are bounded on a transaction of its own, not on a savepoint",
            )),
        }
    }

    /// Wrap this transaction in a [`Scope`], so services written against [`Db`] can run in
    /// it. `db` is the pool it was begun on.
    pub fn into_scope(self, db: &Db) -> Result<crate::Scope> {
        self.check_time()?;
        match self.inner {
            TxInner::Base(base) => Ok(crate::Scope::new(db, base, self.after)),
            TxInner::Nested(_) => Err(Error::internal(
                "a scope cannot be opened inside another scope's transaction",
            )),
        }
    }
}

/// How long something that begins on SQLite, and has done nothing yet, asks for the write lock again.
pub(crate) struct Patience(Instant);

impl Patience {
    /// For `limit`, and no longer than the work around it has.
    pub(crate) fn new(limit: Duration) -> Self {
        let left = corlith_core::deadline::time_left();
        Self(Instant::now() + left.map_or(limit, |left| left.min(limit)))
    }

    /// Whether to try again after `error`, once a moment has passed in which others get the
    /// connection.
    pub(crate) async fn goes_on(&self, error: &Error) -> bool {
        if !crate::error::is_locked(error) || Instant::now() >= self.0 {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        true
    }
}

/// Say which folder of the SQLite database file `path` is missing: SQLite says only that it cannot
/// open the file. It is not made: a wrong path would become a new, empty site.
fn has_folder(path: &std::path::Path) -> Result<()> {
    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() && !folder.exists() => folder,
        _ => return Ok(()),
    };
    let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    Err(Error::config(format!(
        "the folder {} of the SQLite database is not there: make it, or name another file in \
         database.url",
        folder.display()
    )))
}

/// Make the SQLite database file readable by its owner only (third review T11): create it
/// with mode `0600` if it does not exist (SQLite gives its `-wal` and `-shm` files the
/// database file's mode), and narrow an existing file and its `-wal`/`-shm` files that
/// others could read. The database holds password hashes and sessions. Elsewhere than
/// Unix this does nothing: file access there follows the directory's ACL.
fn owner_only(path: &std::path::Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        if !path.exists() {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
            {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    return Err(Error::storage(format!("{}: {error}", path.display())));
                }
            }
        }
        let mut companions = vec![path.to_path_buf()];
        for suffix in ["-wal", "-shm"] {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            companions.push(std::path::PathBuf::from(name));
        }
        for file in companions {
            if let Ok(metadata) = std::fs::metadata(&file)
                && metadata.permissions().mode() & 0o077 != 0
            {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
                    .map_err(|error| Error::storage(format!("{}: {error}", file.display())))?;
            }
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Whether a connection given back to the pool answers within [`MYSQL_RETURN_LIMIT`]; an error
/// makes the pool close it.
async fn answers(conn: &mut MySqlConnection) -> std::result::Result<bool, sqlx::Error> {
    match tokio::time::timeout(MYSQL_RETURN_LIMIT, conn.ping()).await {
        Ok(outcome) => outcome.map(|()| true),
        Err(_) => Err(sqlx::Error::Io(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "a connection given back did not answer in time, and is closed",
        ))),
    }
}

/// The connection settings every MySQL/MariaDB session gets, whatever the URL says.
fn mysql_options(options: MySqlConnectOptions) -> MySqlConnectOptions {
    options
        .charset("utf8mb4")
        .collation("utf8mb4_bin")
        .timezone(Some("+00:00".to_owned()))
}

/// The connection settings every SQLite connection gets, whatever the URL says.
pub(crate) fn sqlite_options(options: SqliteConnectOptions) -> SqliteConnectOptions {
    options
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(SQLITE_BUSY_TIMEOUT)
        .foreign_keys(true)
        // Delete triggers also fire for rows `INSERT OR REPLACE` removes (the append-only
        // guards of the audit log and the publisher ledger rely on it).
        .pragma("recursive_triggers", "ON")
        .create_if_missing(true)
}

/// [`Db::retry_transient`] for code that holds no [`Db`] (an entity storage behind its trait):
/// with `enabled` false, `transaction` runs once.
pub async fn retry_transient<T, F, Fut>(enabled: bool, mut transaction: F) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let mut attempt = 1;
    loop {
        match transaction().await {
            Err(error)
                if enabled && attempt < TRANSIENT_ATTEMPTS && crate::is_transient(&error) =>
            {
                tracing::debug!(attempt, %error, "a transaction lost a lock conflict; running it again");
                tokio::time::sleep(Duration::from_millis(20 * u64::from(attempt))).await;
                attempt += 1;
            }
            outcome => return outcome,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(folder: &std::path::Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
        let entries = std::fs::read_dir(folder).expect("the folder");
        let mut files: Vec<_> = entries
            .map(|entry| {
                let entry = entry.expect("an entry");
                // The one SQLite locks cannot be read while somebody has it open (Windows).
                (
                    entry.file_name(),
                    std::fs::read(entry.path()).unwrap_or_default(),
                )
            })
            .collect();
        files.sort();
        files
    }

    /// Seventy-third review BN6: of another program's database nothing changes, neither its journal
    /// mode nor what lies beside it, and what is only in its log yet is seen.
    #[tokio::test]
    async fn looking_changes_nothing_of_an_sqlite_file() {
        for mode in ["DELETE", "WAL"] {
            let dir = tempfile::tempdir().expect("a folder");
            let file = dir.path().join("theirs.db");
            let url = format!("sqlite://{}", file.display().to_string().replace('\\', "/"));
            let settings = DatabaseSettings {
                url: url.clone(),
                ..DatabaseSettings::default()
            };
            Db::connect_to_look(&settings)
                .await
                .expect_err("nothing is made");
            assert!(files(dir.path()).is_empty());

            let theirs = SqliteConnectOptions::from_str(&url).expect("a URL");
            let theirs = theirs.create_if_missing(true);
            let mut conn = sqlx::ConnectOptions::connect(&theirs).await.expect("opens");
            for statement in [
                &format!("PRAGMA journal_mode = {mode}"),
                "CREATE TABLE a (id INT)",
            ] {
                let statement = trusted(statement.to_owned());
                conn.execute(statement).await.expect("theirs");
            }
            let look = async || {
                let before = files(dir.path());
                let db = Db::connect_to_look(&settings).await.expect("opens");
                assert_eq!(db.table_names().await.expect("reads"), ["a"], "{mode}");
                let write = sqlx::query(trusted("CREATE TABLE b (id INT)".to_owned()));
                let Some(SqlxPool::Sqlite(pool)) = db.sqlx_pool() else {
                    panic!("an SQLite pool");
                };
                write.execute(pool).await.expect_err("read-only");
                pool.close().await;
                let names = |files: &[(std::ffi::OsString, Vec<u8>)]| {
                    files
                        .iter()
                        .map(|(name, _)| name.clone())
                        .collect::<Vec<_>>()
                };
                let after = files(dir.path());
                assert_eq!(names(&after), names(&before), "{mode}");
                assert_eq!(after.first(), before.first(), "{mode}: the file itself");
            };
            look().await;
            sqlx::Connection::close(conn).await.expect("closes");
            assert_eq!(files(dir.path()).len(), 1, "{mode}");
            look().await;
        }
    }

    #[tokio::test]
    async fn a_missing_folder_is_named() {
        let dir = tempfile::tempdir().expect("a folder");
        let folder = dir.path().join("storage");
        let file = folder.join("site.db").display().to_string();
        let settings = DatabaseSettings {
            url: format!("sqlite://{}", file.replace('\\', "/")),
            ..DatabaseSettings::default()
        };
        let error = Db::connect(&settings).await.expect_err("no folder");
        let Error::Config(said) = error else {
            panic!("{error}");
        };
        assert!(
            said.contains("storage") && said.contains("is not there"),
            "{said}"
        );
        assert!(!folder.exists(), "nor is it made");
    }

    /// Only "busy" is waited on: any other failure is answered at once.
    #[tokio::test]
    async fn only_a_busy_database_is_asked_again() {
        let patience = Patience::new(Duration::from_secs(1));
        assert!(!patience.goes_on(&Error::storage("another failure")).await);
        assert!(!patience.goes_on(&crate::error::timed_out_for_tests()).await);
    }

    /// The server's clock may end a statement a moment before this process's has: the work around it
    /// is given up all the same. Without a time for the work nothing is.
    #[tokio::test]
    async fn a_statement_the_server_ended_for_its_time_is_cut_off() {
        let ended: Result<()> = Err(crate::error::timed_out_for_tests());
        let other: Result<()> = Err(Error::storage("another failure"));
        assert!(!cut_off_by_time(&ended), "nothing is timed");
        let (later, now) = (Instant::now() + Duration::from_secs(60), Instant::now());
        corlith_core::deadline::within(later, async {
            assert!(cut_off_by_time(&ended));
            assert!(!cut_off_by_time(&other) && !cut_off_by_time(&Ok(())));
        })
        .await;
        corlith_core::deadline::within(now, async {
            assert!(cut_off_by_time(&other) && !cut_off_by_time(&Ok(())));
        })
        .await;
    }

    /// Longer than a lock wait, so that this ends first, but never without an end.
    #[test]
    fn a_statement_given_up_may_outlast_a_lock_wait() {
        let limits = [1, 50, 120, 1_073_741_824, u64::MAX]
            .map(|wait| given_up_limit(Duration::from_secs(wait)));
        assert_eq!(limits, [60, 60, 130, 600, 600].map(Duration::from_secs));
    }
}
