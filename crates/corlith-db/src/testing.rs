//! Support for `#[corlith_db::test]`: a fresh database per test on the backend that
//! `TEST_DATABASE_URL` selects.
//!
//! | `TEST_DATABASE_URL` | Per test |
//! |---|---|
//! | `postgres://user:pass@host:port/db` | `CREATE DATABASE corlith_test_<uuid>` on that server |
//! | `mysql://root:pass@host:port/db` (MySQL or MariaDB) | `CREATE DATABASE corlith_test_<uuid>` on that server |
//! | `sqlite:` | a database file in a fresh temporary directory |
//!
//! When `TEST_DATABASE_URL` is unset, `DATABASE_URL` is used (the compose Postgres, set by
//! `.cargo/config.toml`). The URL's user must be allowed to create and drop databases.
//! The database is dropped after the test, also when the test panics.
//!
//! A killed test process cannot drop its database, so the first test of every process
//! sweeps leftovers ([`sweep`]): databases (or SQLite directories) named `corlith_test_*`
//! that are over an hour old and that nobody is connected to. Names carry their creation
//! time (`corlith_test_<unix seconds>_<uuid>`); older-style names without one are swept
//! when nobody is connected.

use std::collections::BTreeMap;
use std::future::Future;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use corlith_core::{Error, Result};
use sqlx::mysql::{MySqlConnectOptions, MySqlConnection};
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Column, ConnectOptions, Connection, Row};
use tempfile::TempDir;

use crate::backend::{self, Scheme};
use crate::db::PoolConfig;
use crate::exec::trusted;
use crate::{Db, DbResultExt};

/// Connections per test pool.
const POOL_SIZE: u32 = 5;
/// Prefix of every test database (and SQLite test directory).
const PREFIX: &str = "corlith_test_";
/// Leftovers younger than this are never swept: a test may still be setting them up.
const SWEEP_AGE: Duration = Duration::from_secs(60 * 60);

/// The URL the harness reads: `TEST_DATABASE_URL`, else `DATABASE_URL`.
pub fn test_database_url() -> Result<String> {
    std::env::var("TEST_DATABASE_URL")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .map_err(|_| Error::config("set TEST_DATABASE_URL (or DATABASE_URL) to run database tests"))
}

/// A throwaway database and a pool connected to it.
#[derive(Debug)]
pub struct TestDatabase {
    db: Db,
    cleanup: Cleanup,
}

#[derive(Debug)]
enum Cleanup {
    Postgres {
        server: PgConnectOptions,
        name: String,
    },
    MySql {
        server: MySqlConnectOptions,
        name: String,
    },
    Sqlite(TempDir),
}

impl TestDatabase {
    /// Create a database on the server `url` names (any database in the URL is only used
    /// to connect for `CREATE DATABASE`).
    pub async fn create(url: &str) -> Result<Self> {
        Self::create_sized(url, POOL_SIZE).await
    }

    /// [`create`](Self::create) with a pool of at most `connections` connections.
    pub async fn create_sized(url: &str, connections: u32) -> Result<Self> {
        let pool = PoolConfig::sized(connections);
        let name = format!(
            "{PREFIX}{}_{}",
            unix_now().as_secs(),
            uuid::Uuid::new_v4().simple()
        );
        match backend::scheme(url)? {
            Scheme::Postgres => {
                let server = PgConnectOptions::from_str(url).storage()?;
                let mut admin = server.connect().await.storage()?;
                admin_sql(&mut admin, format!("CREATE DATABASE \"{name}\"")).await?;
                let _ = admin.close().await;
                let db = Db::connect_postgres(server.clone().database(&name), pool).await?;
                Ok(Self {
                    db,
                    cleanup: Cleanup::Postgres { server, name },
                })
            }
            Scheme::MySql => {
                let server = MySqlConnectOptions::from_str(url).storage()?;
                let mut admin = server.connect().await.storage()?;
                admin_sql_mysql(&mut admin, format!("CREATE DATABASE `{name}`")).await?;
                let _ = admin.close().await;
                let db = Db::connect_mysql(server.clone().database(&name), pool).await?;
                Ok(Self {
                    db,
                    cleanup: Cleanup::MySql { server, name },
                })
            }
            Scheme::Sqlite => {
                let dir = tempfile::Builder::new()
                    .prefix(PREFIX)
                    .tempdir()
                    .map_err(Error::storage)?;
                let options = SqliteConnectOptions::new().filename(dir.path().join("test.db"));
                let db = Db::connect_sqlite(options, pool).await?;
                Ok(Self {
                    db,
                    cleanup: Cleanup::Sqlite(dir),
                })
            }
        }
    }

    /// A handle to the pool (cheap to clone).
    pub fn db(&self) -> Db {
        self.db.clone()
    }

    /// A second, independent pool to the same database (its own handles, so
    /// [`Db::watch`] on it is not kept alive by this harness).
    pub async fn reconnect(&self) -> Result<Db> {
        let pool = PoolConfig::sized(POOL_SIZE);
        match &self.cleanup {
            Cleanup::Postgres { server, name } => {
                Db::connect_postgres(server.clone().database(name), pool).await
            }
            Cleanup::MySql { server, name } => {
                Db::connect_mysql(server.clone().database(name), pool).await
            }
            Cleanup::Sqlite(dir) => {
                Db::connect_sqlite(
                    SqliteConnectOptions::new().filename(dir.path().join("test.db")),
                    pool,
                )
                .await
            }
        }
    }

    /// Close the pool and drop the database.
    pub async fn drop_database(self) -> Result<()> {
        self.db.close().await;
        match self.cleanup {
            Cleanup::Postgres { server, name } => {
                let mut admin = server.connect().await.storage()?;
                admin_sql(
                    &mut admin,
                    format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"),
                )
                .await?;
                let _ = admin.close().await;
            }
            Cleanup::MySql { server, name } => {
                let mut admin = server.connect().await.storage()?;
                admin_sql_mysql(&mut admin, format!("DROP DATABASE IF EXISTS `{name}`")).await?;
                let _ = admin.close().await;
            }
            Cleanup::Sqlite(dir) => {
                // A pool dropped (not closed) elsewhere in the test closes its connections in
                // the background; on Windows its open files block the removal until then.
                let path = dir.keep();
                let mut attempt = 0;
                loop {
                    match std::fs::remove_dir_all(&path) {
                        Ok(()) => break,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                        Err(error) if attempt >= 100 => return Err(Error::storage(error)),
                        Err(_) => {
                            attempt += 1;
                            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// The generated names are `corlith_test_` plus hex digits, so they need no escaping.
async fn admin_sql(conn: &mut PgConnection, sql: String) -> Result<()> {
    sqlx::raw_sql(trusted(sql))
        .execute(conn)
        .await
        .storage()
        .map(drop)
}

async fn admin_sql_mysql(conn: &mut MySqlConnection, sql: String) -> Result<()> {
    sqlx::raw_sql(trusted(sql))
        .execute(conn)
        .await
        .storage()
        .map(drop)
}

fn unix_now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// Whether a leftover named `name` is old enough to sweep: a timestamped name older than
/// [`SWEEP_AGE`], or an older-style name without a timestamp. `None` for names this
/// harness does not create (they are never touched).
fn sweepable(name: &str, now: Duration) -> Option<bool> {
    let rest = name.strip_prefix(PREFIX)?;
    if !rest
        .bytes()
        .all(|b| b.is_ascii_hexdigit() || b == b'_' || b.is_ascii_digit())
    {
        return None;
    }
    match rest.split_once('_') {
        Some((secs, uuid)) if uuid.len() == 32 => {
            let created = Duration::from_secs(secs.parse().ok()?);
            Some(now.saturating_sub(created) > SWEEP_AGE)
        }
        None if rest.len() == 32 => Some(true),
        _ => None,
    }
}

/// Drop leftover test databases on the server `url` names (see the module docs). Returns
/// the names dropped. Databases with open connections are kept.
pub async fn sweep(url: &str) -> Result<Vec<String>> {
    let now = unix_now();
    let mut dropped = Vec::new();
    match backend::scheme(url)? {
        Scheme::Postgres => {
            let mut admin = PgConnectOptions::from_str(url)
                .storage()?
                .connect()
                .await
                .storage()?;
            let names: Vec<(String,)> = sqlx::query_as(
                "SELECT datname FROM pg_database WHERE datname LIKE 'corlith_test_%'",
            )
            .fetch_all(&mut admin)
            .await
            .storage()?;
            for (name,) in names {
                if sweepable(&name, now) != Some(true) {
                    continue;
                }
                let (connected,): (i64,) =
                    sqlx::query_as("SELECT count(*) FROM pg_stat_activity WHERE datname = $1")
                        .bind(&name)
                        .fetch_one(&mut admin)
                        .await
                        .storage()?;
                // Without FORCE: a session that connects meanwhile makes this fail, harmlessly.
                if connected == 0
                    && admin_sql(&mut admin, format!("DROP DATABASE IF EXISTS \"{name}\""))
                        .await
                        .is_ok()
                {
                    dropped.push(name);
                }
            }
            let _ = admin.close().await;
        }
        Scheme::MySql => {
            let mut admin = MySqlConnectOptions::from_str(url)
                .storage()?
                .connect()
                .await
                .storage()?;
            let names: Vec<(String,)> = sqlx::query_as(
                "SELECT CAST(schema_name AS CHAR) FROM information_schema.schemata \
                 WHERE schema_name LIKE 'corlith\\_test\\_%'",
            )
            .fetch_all(&mut admin)
            .await
            .storage()?;
            for (name,) in names {
                if sweepable(&name, now) != Some(true) {
                    continue;
                }
                let (connected,): (i64,) = sqlx::query_as(
                    "SELECT count(*) FROM information_schema.processlist WHERE db = ?",
                )
                .bind(&name)
                .fetch_one(&mut admin)
                .await
                .storage()?;
                if connected == 0
                    && admin_sql_mysql(&mut admin, format!("DROP DATABASE IF EXISTS `{name}`"))
                        .await
                        .is_ok()
                {
                    dropped.push(name);
                }
            }
            let _ = admin.close().await;
        }
        Scheme::Sqlite => {
            let entries = std::fs::read_dir(std::env::temp_dir()).map_err(Error::storage)?;
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let old = entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|at| SystemTime::now().duration_since(at).ok())
                    .is_some_and(|age| age > SWEEP_AGE);
                if name.starts_with(PREFIX)
                    && old
                    && entry.path().is_dir()
                    && std::fs::remove_dir_all(entry.path()).is_ok()
                {
                    dropped.push(name);
                }
            }
        }
    }
    Ok(dropped)
}

/// Run `sql` as is on `db`'s pool (tests that play an attacker holding the
/// application's database credentials: dropping guards, rewriting rows). Refused on a
/// guarded handle or a scope.
pub async fn execute_raw(db: &Db, sql: &str) -> Result<u64> {
    if db.is_guarded() {
        return Err(Error::access_denied("a guarded handle runs no raw SQL"));
    }
    let sql = crate::exec::trusted(sql.to_owned());
    match db.pool() {
        Some(crate::SqlxPool::Postgres(pool)) => sqlx::raw_sql(sql)
            .execute(pool)
            .await
            .map(|d| d.rows_affected()),
        Some(crate::SqlxPool::MySql(pool)) => sqlx::raw_sql(sql)
            .execute(pool)
            .await
            .map(|d| d.rows_affected()),
        Some(crate::SqlxPool::Sqlite(pool)) => sqlx::raw_sql(sql)
            .execute(pool)
            .await
            .map(|d| d.rows_affected()),
        None => return Err(Error::internal("raw SQL runs on a pool, not in a scope")),
    }
    .storage()
}

/// What each row of a plan says, by column: the columns that hold text, named in lower case, with
/// `NULL` as an empty one, so that a column that is missing could not be read (fifty-eighth review
/// AY6). Servers disagree on whether such a column is text or bytes, and on the case of its name.
macro_rules! text_columns {
    ($rows:expr) => {
        $rows
            .iter()
            .map(|row| {
                row.columns()
                    .iter()
                    .filter_map(|column| {
                        let at = column.ordinal();
                        let text = row
                            .try_get::<Option<String>, _>(at)
                            .or_else(|_| {
                                row.try_get::<Option<Vec<u8>>, _>(at).map(|bytes| {
                                    bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                                })
                            })
                            .ok()?;
                        Some((column.name().to_lowercase(), text.unwrap_or_default()))
                    })
                    .collect()
            })
            .collect()
    };
}

/// The plan the database makes for `statement`, without running it: one map for each row of its
/// `EXPLAIN` (on SQLite `EXPLAIN QUERY PLAN`), from the column's name in lower case to its text.
/// Numbers are left out; `NULL` is an empty text. Refused on a guarded handle or a scope, like
/// [`execute_raw`].
pub async fn explain(
    db: &Db,
    statement: &sea_query::SelectStatement,
) -> Result<Vec<BTreeMap<String, String>>> {
    if db.is_guarded() {
        return Err(Error::access_denied("a guarded handle explains nothing"));
    }
    let (sql, values) = crate::exec::build(statement, db.dialect())?;
    let explain = |verb: &str| trusted(format!("{verb} {}", sql.as_str()));
    Ok(match db.pool() {
        Some(crate::SqlxPool::Postgres(pool)) => {
            let rows = sqlx::query_with(explain("EXPLAIN"), values).fetch_all(pool);
            text_columns!(rows.await.storage()?)
        }
        Some(crate::SqlxPool::MySql(pool)) => {
            let rows = sqlx::query_with(explain("EXPLAIN"), values).fetch_all(pool);
            text_columns!(rows.await.storage()?)
        }
        Some(crate::SqlxPool::Sqlite(pool)) => {
            let rows = sqlx::query_with(explain("EXPLAIN QUERY PLAN"), values).fetch_all(pool);
            text_columns!(rows.await.storage()?)
        }
        None => return Err(Error::internal("a plan is asked of a pool, not of a scope")),
    })
}

/// Say that `test` checks nothing on this database, and `why`. A test that returns early counts
/// as passed, and what it prints is shown only when it fails: this goes to standard error
/// itself, past the capture, so that a passing run shows it.
pub fn skipped(test: &str, why: &str) {
    use std::io::Write;
    let _ = std::io::stderr().write_all(format!("\nskipped: {test}: {why}\n").as_bytes());
}

/// The name of the database `db` is connected to (Postgres, MySQL/MariaDB; `None` on
/// SQLite).
pub async fn database_name(db: &Db) -> Result<Option<String>> {
    Ok(match db.pool() {
        Some(crate::SqlxPool::Postgres(pool)) => Some(
            sqlx::query_scalar("SELECT current_database()")
                .fetch_one(pool)
                .await
                .storage()?,
        ),
        Some(crate::SqlxPool::MySql(pool)) => sqlx::query_scalar("SELECT DATABASE()")
            .fetch_one(pool)
            .await
            .storage()?,
        _ => None,
    })
}

/// Whether this process has swept leftovers already.
static SWEPT: AtomicBool = AtomicBool::new(false);

/// Run one database test: create the database, run `test` on a Tokio runtime, drop the
/// database, then re-raise the test's panic if it had one. Setup and teardown failures are
/// returned. This is what `#[corlith_db::test]` expands to.
///
/// The test runs on a thread of its own with a [`TEST_STACK_BYTES`] stack: whole-application
/// tests poll deeply nested futures, which in unoptimised builds can exceed the default
/// test-thread stack.
pub fn run<F, Fut>(name: &str, test: F) -> Result<()>
where
    F: FnOnce(Db) -> Fut + Send,
    Fut: Future<Output = ()> + 'static,
{
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name(name.to_owned())
            .stack_size(TEST_STACK_BYTES)
            .spawn_scoped(scope, || run_here(name, test))
            .map_err(Error::internal)?;
        match worker.join() {
            Ok(outcome) => outcome,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

/// Stack size of the thread a database test runs on (see [`run`]).
pub const TEST_STACK_BYTES: usize = 16 * 1024 * 1024;

fn run_here<F, Fut>(name: &str, test: F) -> Result<()>
where
    F: FnOnce(Db) -> Fut,
    Fut: Future<Output = ()> + 'static,
{
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Error::internal)?;
    runtime.block_on(async {
        let url = test_database_url()?;
        if !SWEPT.swap(true, Ordering::SeqCst)
            && let Err(error) = sweep(&url).await
        {
            eprintln!("sweeping leftover test databases failed: {error}");
        }
        let database = TestDatabase::create(&url).await.map_err(|error| {
            Error::storage(format!("{name}: creating the test database: {error}"))
        })?;
        // A local task: the body need not be `Send`, and its panic is caught as a
        // `JoinError` so the database is dropped before the panic is re-raised.
        let local = tokio::task::LocalSet::new();
        let task = local.spawn_local(test(database.db()));
        let outcome = local.run_until(task).await;
        let dropped = database.drop_database().await;
        match outcome {
            Ok(()) => dropped,
            // The test's own failure matters more than a failed cleanup.
            Err(error) if error.is_panic() => {
                if let Err(cleanup) = dropped {
                    eprintln!("{name}: dropping the test database failed: {cleanup}");
                }
                std::panic::resume_unwind(error.into_panic())
            }
            Err(error) => Err(Error::internal(format!("{name}: {error}"))),
        }
    })
}

/// Run `work` and count the statements it sends to the database from this task (tasks it
/// spawns are not counted): a test measures what an operation costs with it. Only with the
/// `statement-count` feature, which no production build enables.
#[cfg(any(test, feature = "statement-count"))]
pub async fn count<F: Future>(work: F) -> (F::Output, u64) {
    crate::exec::counted(work).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fifty-fifth review AV1: a plan's column is read whether the server calls it text or bytes,
    /// and however it writes its name.
    #[tokio::test]
    async fn a_plan_is_read_whatever_the_type_of_its_columns() {
        let database = TestDatabase::create("sqlite:").await.expect("a database");
        let db = database.db();
        let Some(crate::SqlxPool::Sqlite(pool)) = db.pool() else {
            panic!("a pool of SQLite");
        };
        let rows = sqlx::query(
            "SELECT 1 AS id, x'5052494D415259' AS \"KEY\", 'Using where' AS \"Extra\", NULL AS ref",
        )
        .fetch_all(pool)
        .await
        .expect("a row");
        let read: Vec<BTreeMap<String, String>> = text_columns!(rows);
        // The number is left out, as a column that cannot be read is; `NULL` is not (fifty-eighth
        // review AY6).
        let expected = [("key", "PRIMARY"), ("extra", "Using where"), ("ref", "")];
        assert_eq!(
            read,
            [BTreeMap::from(
                expected.map(|(name, text)| (name.to_owned(), text.to_owned()))
            )]
        );
        database.drop_database().await.expect("dropped");
    }

    #[test]
    fn only_old_or_untimed_test_names_are_swept() {
        let now = Duration::from_secs(1_000_000);
        let uuid = "0123456789abcdef0123456789abcdef";
        assert_eq!(sweepable(&format!("corlith_test_{uuid}"), now), Some(true));
        assert_eq!(
            sweepable(&format!("corlith_test_10_{uuid}"), now),
            Some(true)
        );
        assert_eq!(
            sweepable(&format!("corlith_test_{}_{uuid}", 1_000_000 - 60), now),
            Some(false)
        );
        for other in [
            "corlith",
            "corlith_test_",
            "corlith_test_x",
            "app_test_1_ab",
            "corlith_test_1_abc",
        ] {
            assert_eq!(sweepable(other, now), None, "{other}");
        }
        assert_eq!(sweepable(&format!("corlith_test_{uuid}; DROP"), now), None);
    }
}
