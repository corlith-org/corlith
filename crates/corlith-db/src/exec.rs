//! The one execution and trust boundary for SQL the program builds at run time.
//!
//! sqlx accepts only `&'static str` as SQL unless the text is wrapped in `AssertSqlSafe`.
//! This module is the only place in the crate that wraps anything (enforced by
//! `tests/trust_boundary.rs` and `clippy.toml`), and it only ever wraps text produced by
//! sea-query from a statement tree, DDL rendered by the schema DSL from validated
//! identifiers, or the role statements of `roles.rs` (a validated role name, catalogue
//! names quoted, the password as an escaped literal). Values always travel as bind parameters.

use sea_query::{MysqlQueryBuilder, PostgresQueryBuilder, SqliteQueryBuilder, Value};
use sea_query_sqlx::{SqlxBinder, SqlxValues};
use sqlx::mysql::MySqlRow;
use sqlx::postgres::{PgConnection, PgPool, PgRow};
use sqlx::sqlite::{SqliteConnection, SqlitePool, SqliteRow};
use sqlx::{FromRow, SqlSafeStr, SqlStr};

use corlith_core::{Error, Result};

use crate::backend::Dialect;
use crate::db::{Kind, TxInner};
use crate::progress::{MySqlConn, MySqlPlaces, Progress};
use crate::timestamp::Timestamp;
use crate::{Db, DbResultExt, Tx};

/// A sea-query statement the [`Db`] can execute: `SELECT`, `INSERT`, `UPDATE`, `DELETE`
/// or a `WITH` query.
pub trait Statement: SqlxBinder + Sync {}

impl<T: SqlxBinder + Sync> Statement for T {}

/// A row type that decodes on every backend. `#[derive(sqlx::FromRow)]` structs and tuples
/// of supported types qualify automatically.
pub trait FromAnyRow:
    for<'r> FromRow<'r, PgRow>
    + for<'r> FromRow<'r, MySqlRow>
    + for<'r> FromRow<'r, SqliteRow>
    + Send
    + Unpin
    + 'static
{
}

impl<T> FromAnyRow for T where
    T: for<'r> FromRow<'r, PgRow>
        + for<'r> FromRow<'r, MySqlRow>
        + for<'r> FromRow<'r, SqliteRow>
        + Send
        + Unpin
        + 'static
{
}

/// Mark SQL text the crate generated itself as safe to send. The only `AssertSqlSafe` in
/// the crate: callers pass sea-query output or DSL-rendered DDL, never outside text.
#[allow(clippy::disallowed_types)]
pub(crate) fn trusted(sql: String) -> SqlStr {
    sqlx::AssertSqlSafe(sql).into_sql_str()
}

/// Render `statement` for `dialect`: the SQL text and its bind values.
pub(crate) fn build(statement: &impl Statement, dialect: Dialect) -> Result<(SqlStr, SqlxValues)> {
    let (sql, values) = match dialect {
        Dialect::Postgres => statement.build_sqlx(PostgresQueryBuilder),
        Dialect::MySql => statement.build_sqlx(MysqlQueryBuilder),
        Dialect::Sqlite => statement.build_sqlx(SqliteQueryBuilder),
    };
    Ok((trusted(sql), bind_values(values, dialect)?))
}

/// Adjust values before sea-query-sqlx binds them:
///
/// * its Postgres and SQLite binders `unwrap` a `u64` into `i64` (a panic above
///   `i64::MAX`), so that conversion is checked here instead;
/// * SQLite stores instants as the fixed-width [`Timestamp`] text (sqlx would write
///   variable-width RFC 3339), so every zoned datetime becomes that text;
/// * MySQL and MariaDB store instants as UTC in `DATETIME(6)`, but sqlx binds a zoned datetime
///   as a `TIMESTAMP`, which ends in 2038: later ones became NULL on MariaDB. They are bound
///   as the `DATETIME` they are stored as.
fn bind_values(values: SqlxValues, dialect: Dialect) -> Result<SqlxValues> {
    if dialect == Dialect::MySql {
        let values = values.0.0.into_iter().map(|value| match value {
            Value::ChronoDateTimeUtc(at) => Value::ChronoDateTime(at.map(|at| at.naive_utc())),
            Value::ChronoDateTimeLocal(at) => Value::ChronoDateTime(at.map(|at| at.naive_utc())),
            Value::ChronoDateTimeWithTimeZone(at) => {
                Value::ChronoDateTime(at.map(|at| at.naive_utc()))
            }
            other => other,
        });
        return Ok(SqlxValues(sea_query::Values(values.collect())));
    }
    let sqlite = dialect == Dialect::Sqlite;
    let text = |at: Option<chrono::DateTime<chrono::Utc>>| {
        at.map(Timestamp::from_datetime)
            .transpose()
            .map(|at| Value::String(at.map(|at| at.to_text())))
    };
    let values = values
        .0
        .0
        .into_iter()
        .map(|value| match value {
            Value::BigUnsigned(Some(n)) => i64::try_from(n)
                .map(|n| Value::BigInt(Some(n)))
                .map_err(|_| {
                    Error::invalid("value", "integer larger than a signed 64-bit integer")
                }),
            Value::ChronoDateTimeUtc(at) if sqlite => text(at),
            Value::ChronoDateTimeLocal(at) if sqlite => text(at.map(|at| at.to_utc())),
            Value::ChronoDateTimeWithTimeZone(at) if sqlite => text(at.map(|at| at.to_utc())),
            other => Ok(other),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(SqlxValues(sea_query::Values(values)))
}

/// One connection of any backend, or an open transaction, and what became of the last statement
/// on it.
pub(crate) enum Conn<'c> {
    Postgres(&'c mut PgConnection, &'c mut Progress),
    MySql(&'c mut MySqlConn),
    Sqlite(&'c mut SqliteConnection, &'c mut Progress),
}

/// Run one body per backend with `$exec` bound to that backend's executor: `&Pool` for a
/// pool, `&mut Connection` for a connection or transaction. The body runs to its end or leaves
/// its mark ([`Progress`]), on everything but the pools of PostgreSQL and SQLite, whose drivers
/// recover on their own and where no later statement depends on this one. On MySQL and MariaDB it
/// runs in a task of its own ([`MySqlConn::run`]), so it owns what it uses.
macro_rules! per_backend {
    ($target:expr, $exec:ident => $body:expr) => {
        match $target {
            Target::Postgres(pool) => {
                let $exec = pool;
                $body.storage()
            }
            Target::MySql(places) => {
                let mut conn = MySqlConn::acquire(places).await?;
                conn.run(move |$exec| Box::pin(async move { $body })).await
            }
            Target::Sqlite(pool) => {
                let $exec = pool;
                $body.storage()
            }
            Target::Conn(Conn::Postgres(conn, progress)) => {
                progress.begins()?;
                let $exec = &mut **conn;
                let outcome = $body;
                progress.ended(outcome)
            }
            Target::Conn(Conn::MySql(conn)) => {
                conn.run(move |$exec| Box::pin(async move { $body })).await
            }
            Target::Conn(Conn::Sqlite(conn, progress)) => {
                progress.begins()?;
                let $exec = &mut **conn;
                let outcome = $body;
                progress.ended(outcome)
            }
        }
    };
}

#[cfg(any(test, feature = "statement-count"))]
tokio::task_local! {
    /// The statements run so far by the task [`counted`] measures.
    static STATEMENTS: std::cell::Cell<u64>;
}

/// Count one statement for the task being measured, if any (a no-op otherwise). Compiled only
/// with the `statement-count` feature (tests): production builds carry no counter (twenty-third
/// review P9).
#[cfg(any(test, feature = "statement-count"))]
fn tally() {
    let _ = STATEMENTS.try_with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(not(any(test, feature = "statement-count")))]
#[inline(always)]
fn tally() {}

/// Run `work`, counting the statements it sends to the database from this task (tasks it
/// spawns are not counted): how the cost of an operation is measured (`testing::count`).
#[cfg(any(test, feature = "statement-count"))]
pub(crate) async fn counted<F: std::future::Future>(work: F) -> (F::Output, u64) {
    STATEMENTS
        .scope(std::cell::Cell::new(0), async {
            let output = work.await;
            (output, STATEMENTS.with(std::cell::Cell::get))
        })
        .await
}

/// Where a statement runs.
enum Target<'a, 'c> {
    Postgres(&'a PgPool),
    MySql(&'a MySqlPlaces),
    Sqlite(&'a SqlitePool),
    Conn(&'a mut Conn<'c>),
}

impl<'a> Target<'a, '_> {
    /// The pool of `kind`; a scope has none.
    fn pool(kind: &'a Kind) -> Result<Self> {
        match kind {
            Kind::Postgres(pool) => Ok(Self::Postgres(pool)),
            Kind::MySql { places, .. } => Ok(Self::MySql(places)),
            Kind::Sqlite(pool) => Ok(Self::Sqlite(pool)),
            Kind::Scoped(_) => Err(Error::internal("a database handle without a pool")),
        }
    }

    fn dialect(&self) -> Dialect {
        match self {
            Self::Postgres(_) | Self::Conn(Conn::Postgres(..)) => Dialect::Postgres,
            Self::MySql(_) | Self::Conn(Conn::MySql(..)) => Dialect::MySql,
            Self::Sqlite(_) | Self::Conn(Conn::Sqlite(..)) => Dialect::Sqlite,
        }
    }

    async fn execute(self, statement: &impl Statement) -> Result<u64> {
        tally();
        let (sql, values) = build(statement, self.dialect())?;
        per_backend!(self, exec => sqlx::query_with(sql, values)
            .execute(exec)
            .await
            .map(|done| done.rows_affected()))
    }

    async fn fetch_all<T: FromAnyRow>(self, statement: &impl Statement) -> Result<Vec<T>> {
        tally();
        let (sql, values) = build(statement, self.dialect())?;
        per_backend!(self, exec => sqlx::query_as_with(sql, values).fetch_all(exec).await)
    }

    async fn fetch_optional<T: FromAnyRow>(self, statement: &impl Statement) -> Result<Option<T>> {
        tally();
        let (sql, values) = build(statement, self.dialect())?;
        per_backend!(self, exec => sqlx::query_as_with(sql, values).fetch_optional(exec).await)
    }

    async fn stream(
        self,
        statement: &impl Statement,
        types: Vec<crate::schema::Type>,
        to: tokio::sync::mpsc::Sender<Vec<crate::transfer::Row>>,
    ) -> Result<()> {
        tally();
        let (sql, values) = build(statement, self.dialect())?;
        per_backend!(self, exec => crate::transfer::pump(
            sqlx::query_with(sql, values).fetch(exec), types, to).await)
    }

    async fn run_sql(self, sql: SqlStr) -> Result<()> {
        tally();
        per_backend!(self, exec => sqlx::raw_sql(sql).execute(exec).await.map(drop))
    }

    /// Whether a table of this name exists in the current database / schema.
    async fn table_exists(self, name: &str) -> Result<bool> {
        tally();
        let sql = match self.dialect() {
            Dialect::Postgres => {
                "SELECT 1 FROM information_schema.tables \
                 WHERE table_schema = current_schema() AND table_name = $1"
            }
            Dialect::MySql => {
                "SELECT 1 FROM information_schema.tables \
                 WHERE table_schema = DATABASE() AND table_name = ?"
            }
            Dialect::Sqlite => "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?",
        };
        let name = name.to_owned();
        let found: Option<(i32,)> = per_backend!(self, exec => sqlx::query_as(sql)
            .bind(name)
            .fetch_optional(exec)
            .await)?;
        Ok(found.is_some())
    }
}

/// Run `$call` with `$target` bound to the [`Target`] for `$db`: its pool, or the open
/// transaction of a scoped handle (where, on Postgres, the statement gets a savepoint).
macro_rules! on_db {
    ($db:expr, $target:ident => $call:expr) => {
        match &$db.kind {
            Kind::Scoped(shared) => {
                let mut guard = shared.enter().await?;
                let mark = guard.mark(shared).await?;
                let outcome = {
                    let mut conn = guard.conn()?;
                    let $target = Target::Conn(&mut conn);
                    $call
                };
                guard.note(&outcome);
                guard.settle(mark, outcome.is_ok()).await?;
                outcome
            }
            kind => {
                let $target = Target::pool(kind)?;
                $call
            }
        }
    };
}

/// Run `$call` with `$target` bound to the [`Target`] for transaction `$tx`.
macro_rules! on_tx {
    ($tx:expr, $target:ident => $call:expr) => {
        match &mut $tx.inner {
            TxInner::Base(base) => {
                let mut conn = base.conn()?;
                let $target = Target::Conn(&mut conn);
                $call
            }
            TxInner::Nested(nested) => {
                let mut guard = nested.enter().await?;
                let outcome = {
                    let mut conn = guard.conn()?;
                    let $target = Target::Conn(&mut conn);
                    $call
                };
                guard.note(&outcome);
                outcome
            }
        }
    };
}

/// Refuse `statement` if a guard forbids what it writes ([`Db::guarded`]).
fn check_guard(
    guard: Option<&crate::guard::Guard>,
    statement: &impl Statement,
    dialect: Dialect,
) -> Result<()> {
    match guard {
        Some(guard) => {
            let (sql, _) = build(statement, dialect)?;
            guard.check(sql.as_str())
        }
        None => Ok(()),
    }
}

impl Db {
    /// Run an `INSERT`, `UPDATE` or `DELETE`; returns the number of rows it matched.
    pub async fn execute(&self, statement: &impl Statement) -> Result<u64> {
        check_guard(self.guard.as_deref(), statement, self.dialect())?;
        on_db!(self, target => target.execute(statement).await)
    }

    /// Every row the statement returns.
    pub async fn fetch_all<T: FromAnyRow>(&self, statement: &impl Statement) -> Result<Vec<T>> {
        check_guard(self.guard.as_deref(), statement, self.dialect())?;
        on_db!(self, target => target.fetch_all(statement).await)
    }

    /// The first row, or `None`.
    pub async fn fetch_optional<T: FromAnyRow>(
        &self,
        statement: &impl Statement,
    ) -> Result<Option<T>> {
        check_guard(self.guard.as_deref(), statement, self.dialect())?;
        on_db!(self, target => target.fetch_optional(statement).await)
    }

    /// The first row; [`Error::NotFound`] when there is none.
    pub async fn fetch_one<T: FromAnyRow>(&self, statement: &impl Statement) -> Result<T> {
        required(self.fetch_optional(statement).await?)
    }

    /// Whether a table of this name exists in the current database / schema.
    pub async fn table_exists(&self, name: &str) -> Result<bool> {
        on_db!(self, target => target.table_exists(name).await)
    }

    /// Whether the database answers (`SELECT 1`): the health check.
    pub async fn ping(&self) -> Result<()> {
        on_db!(self, target => target.run_sql("SELECT 1".into_sql_str()).await)
    }
}

impl Tx {
    /// Run an `INSERT`, `UPDATE` or `DELETE`; returns the number of rows it matched.
    pub async fn execute(&mut self, statement: &impl Statement) -> Result<u64> {
        check_guard(self.guard.as_deref(), statement, self.dialect())?;
        self.check_time()?;
        let outcome = on_tx!(self, target => target.execute(statement).await);
        self.note(&outcome);
        outcome
    }

    /// Every row the statement returns.
    pub async fn fetch_all<T: FromAnyRow>(&mut self, statement: &impl Statement) -> Result<Vec<T>> {
        check_guard(self.guard.as_deref(), statement, self.dialect())?;
        self.check_time()?;
        let outcome = on_tx!(self, target => target.fetch_all(statement).await);
        self.note(&outcome);
        outcome
    }

    /// The first row, or `None`.
    pub async fn fetch_optional<T: FromAnyRow>(
        &mut self,
        statement: &impl Statement,
    ) -> Result<Option<T>> {
        check_guard(self.guard.as_deref(), statement, self.dialect())?;
        self.check_time()?;
        let outcome = on_tx!(self, target => target.fetch_optional(statement).await);
        self.note(&outcome);
        outcome
    }

    /// The rows of `statement` into `to` ([`Tx::stream_rows`](crate::Tx::stream_rows)).
    pub(crate) async fn pumped(
        &mut self,
        statement: &impl Statement,
        types: Vec<crate::schema::Type>,
        to: tokio::sync::mpsc::Sender<Vec<crate::transfer::Row>>,
    ) -> Result<()> {
        on_tx!(self, target => target.stream(statement, types, to).await)
    }

    /// The first row; [`Error::NotFound`] when there is none.
    pub async fn fetch_one<T: FromAnyRow>(&mut self, statement: &impl Statement) -> Result<T> {
        required(self.fetch_optional(statement).await?)
    }
}

fn required<T>(row: Option<T>) -> Result<T> {
    row.ok_or_else(|| Error::not_found("record"))
}

impl Conn<'_> {
    pub(crate) async fn execute(&mut self, statement: &impl Statement) -> Result<u64> {
        Target::Conn(self).execute(statement).await
    }

    pub(crate) async fn fetch_all<T: FromAnyRow>(
        &mut self,
        statement: &impl Statement,
    ) -> Result<Vec<T>> {
        Target::Conn(self).fetch_all(statement).await
    }

    pub(crate) async fn fetch_optional<T: FromAnyRow>(
        &mut self,
        statement: &impl Statement,
    ) -> Result<Option<T>> {
        Target::Conn(self).fetch_optional(statement).await
    }

    /// Run SQL text the crate rendered itself (DDL from the schema DSL).
    pub(crate) async fn run_rendered(&mut self, sql: String) -> Result<()> {
        Target::Conn(self).run_sql(trusted(sql)).await
    }

    /// Run a static statement (the escape hatch of a migration).
    pub(crate) async fn run_static(&mut self, sql: &'static str) -> Result<()> {
        Target::Conn(self).run_sql(sql.into_sql_str()).await
    }
}
