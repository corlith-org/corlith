//! The one execution and trust boundary for SQL the program builds at run time.
//!
//! sqlx accepts only `&'static str` as SQL unless the text is wrapped in `AssertSqlSafe`.
//! This module is the only place in the crate that wraps anything (enforced by
//! `tests/trust_boundary.rs` and `clippy.toml`), and it only ever wraps text produced by
//! sea-query from a statement tree, DDL rendered by the schema DSL from validated
//! identifiers, or the role statements of `roles.rs` (a validated role name, catalogue
//! names quoted, the password as an escaped literal). Values always travel as bind parameters.
//!
//! A statement and the type its rows become are seen only at the edge: [`render`] and [`Rows`].
//! What lies between, with three drivers, pools, transactions and savepoints, is compiled once, in
//! this crate, and not again for every kind of row in every crate that reads one. So a statement is
//! built, and held against the handle's guard, before its deadline is looked at and before a
//! savepoint is opened for it: one that cannot be built or is forbidden has reached no server, and
//! neither opens a savepoint nor marks its scope as cut off.

use std::sync::{Arc, Mutex, PoisonError};

use futures::TryStreamExt;
use futures::stream::BoxStream;
use sea_query::{MysqlQueryBuilder, PostgresQueryBuilder, SqliteQueryBuilder, Value};
use sea_query_sqlx::{SqlxBinder, SqlxValues};
use sqlx::mysql::MySqlRow;
use sqlx::postgres::{PgConnection, PgPool, PgRow};
use sqlx::sqlite::{SqliteConnection, SqlitePool, SqliteRow};
use sqlx::{FromRow, SqlSafeStr, SqlStr};

use corlith_core::boxed::Boxed;
use corlith_core::{Error, Result};

use crate::backend::Dialect;
use crate::db::{Kind, Patience, SQLITE_WRITE_WAIT, TxInner};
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

/// A statement as it is sent: more than once where SQLite refused it as busy.
#[derive(Clone)]
struct Rendered {
    sql: SqlStr,
    values: SqlxValues,
}

/// `statement` as it is sent, refused if a guard forbids what it writes ([`Db::guarded`]).
fn render(
    guard: Option<&crate::guard::Guard>,
    statement: &impl Statement,
    dialect: Dialect,
) -> Result<Rendered> {
    let (sql, values) = build(statement, dialect)?;
    if let Some(guard) = guard {
        guard.check(sql.as_str())?;
    }
    Ok(Rendered { sql, values })
}

/// A row as a driver hands it out.
enum AnyRow<'r> {
    Postgres(&'r PgRow),
    MySql(&'r MySqlRow),
    Sqlite(&'r SqliteRow),
}

impl<'r> From<&'r PgRow> for AnyRow<'r> {
    fn from(row: &'r PgRow) -> Self {
        Self::Postgres(row)
    }
}

impl<'r> From<&'r MySqlRow> for AnyRow<'r> {
    fn from(row: &'r MySqlRow) -> Self {
        Self::MySql(row)
    }
}

impl<'r> From<&'r SqliteRow> for AnyRow<'r> {
    fn from(row: &'r SqliteRow) -> Self {
        Self::Sqlite(row)
    }
}

/// Takes the rows of a statement one after the other, each as it comes.
trait Take: Send + Sync {
    /// The statement begins, maybe once more: what came before does not count.
    fn begin(&self);
    fn row(&self, row: AnyRow<'_>) -> sqlx::Result<()>;
}

type Reader = Arc<dyn Take>;

/// The rows a statement returned, decoded. Shared with the [`Reader`] that fills it, which on
/// MySQL and MariaDB goes to another task ([`MySqlConn`]) and so owns what it uses.
struct Rows<T>(Arc<Mutex<Vec<T>>>);

impl<T: FromAnyRow> Take for Mutex<Vec<T>> {
    fn begin(&self) {
        self.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    fn row(&self, row: AnyRow<'_>) -> sqlx::Result<()> {
        let row = match row {
            AnyRow::Postgres(row) => T::from_row(row),
            AnyRow::MySql(row) => T::from_row(row),
            AnyRow::Sqlite(row) => T::from_row(row),
        }?;
        self.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(row);
        Ok(())
    }
}

impl<T: FromAnyRow> Rows<T> {
    fn new() -> (Self, Reader) {
        let rows = Arc::new(Mutex::new(Vec::new()));
        let read: Reader = Arc::<Mutex<Vec<T>>>::clone(&rows);
        (Self(rows), read)
    }

    fn taken(self) -> Vec<T> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// How many rows of a statement are wanted.
#[derive(Clone, Copy)]
enum Wanted {
    All,
    First,
}

/// Hand every row to `read`.
async fn feed<R>(mut rows: BoxStream<'_, sqlx::Result<R>>, read: Reader) -> sqlx::Result<()>
where
    for<'r> AnyRow<'r>: From<&'r R>,
{
    while let Some(row) = rows.try_next().await? {
        read.row(AnyRow::from(&row))?;
    }
    Ok(())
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

    async fn execute(self, Rendered { sql, values }: Rendered) -> Result<u64> {
        tally();
        per_backend!(self, exec => sqlx::query_with(sql, values)
            .execute(exec)
            .await
            .map(|done| done.rows_affected()))
    }

    async fn read(
        self,
        Rendered { sql, values }: Rendered,
        wanted: Wanted,
        read: Reader,
    ) -> Result<()> {
        read.begin();
        tally();
        match wanted {
            Wanted::All => per_backend!(self, exec => feed(
                sqlx::query_with(sql, values).fetch(exec), read).await),
            Wanted::First => per_backend!(self, exec => sqlx::query_with(sql, values)
                .fetch_optional(exec)
                .await
                .and_then(|row| row.map_or(Ok(()), |row| read.row(AnyRow::from(&row))))),
        }
    }

    async fn stream(
        self,
        Rendered { sql, values }: Rendered,
        types: Vec<crate::schema::Type>,
        to: tokio::sync::mpsc::Sender<Vec<crate::transfer::Row>>,
    ) -> Result<()> {
        tally();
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
        match &*$db.kind {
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
                // One statement is a transaction of its own: refused as busy, it did nothing.
                let patience = Patience::new(SQLITE_WRITE_WAIT);
                loop {
                    let $target = Target::pool(kind)?;
                    match $call {
                        Ok(done) => break Ok(done),
                        Err(error) => {
                            if !patience.goes_on(&error).await {
                                break Err(error);
                            }
                        }
                    }
                }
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

impl Db {
    fn rendered(&self, statement: &impl Statement) -> Result<Rendered> {
        render(self.guard.as_deref(), statement, self.dialect())
    }

    /// Boxed ([`corlith_core::boxed`]): every statement of the program goes through here.
    fn write(&self, statement: Rendered) -> Boxed<'_, Result<u64>> {
        Box::pin(async move { on_db!(self, target => target.execute(statement.clone()).await) })
    }

    /// Boxed, as [`write`](Self::write).
    fn read(&self, statement: Rendered, wanted: Wanted, read: Reader) -> Boxed<'_, Result<()>> {
        Box::pin(async move {
            {
                on_db!(self, target => target.read(statement.clone(), wanted, Arc::clone(&read)).await)
            }
        })
    }

    /// Run an `INSERT`, `UPDATE` or `DELETE`; returns the number of rows it matched.
    pub async fn execute(&self, statement: &impl Statement) -> Result<u64> {
        self.write(self.rendered(statement)?).await
    }

    /// Every row the statement returns.
    pub async fn fetch_all<T: FromAnyRow>(&self, statement: &impl Statement) -> Result<Vec<T>> {
        let (rows, read) = Rows::new();
        self.read(self.rendered(statement)?, Wanted::All, read)
            .await?;
        Ok(rows.taken())
    }

    /// The first row, or `None`.
    pub async fn fetch_optional<T: FromAnyRow>(
        &self,
        statement: &impl Statement,
    ) -> Result<Option<T>> {
        let (rows, read) = Rows::new();
        self.read(self.rendered(statement)?, Wanted::First, read)
            .await?;
        Ok(rows.taken().pop())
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
    fn rendered(&self, statement: &impl Statement) -> Result<Rendered> {
        render(self.guard.as_deref(), statement, self.dialect())
    }

    /// Boxed ([`corlith_core::boxed`]).
    fn write(&mut self, statement: Rendered) -> Boxed<'_, Result<u64>> {
        Box::pin(async move {
            self.check_time()?;
            let outcome = on_tx!(self, target => target.execute(statement).await);
            self.note(&outcome);
            outcome
        })
    }

    /// Boxed ([`corlith_core::boxed`]).
    fn read(&mut self, statement: Rendered, wanted: Wanted, read: Reader) -> Boxed<'_, Result<()>> {
        Box::pin(async move {
            self.check_time()?;
            let outcome = on_tx!(self, target => target.read(statement, wanted, read).await);
            self.note(&outcome);
            outcome
        })
    }

    /// Run an `INSERT`, `UPDATE` or `DELETE`; returns the number of rows it matched.
    pub async fn execute(&mut self, statement: &impl Statement) -> Result<u64> {
        let statement = self.rendered(statement)?;
        self.write(statement).await
    }

    /// Every row the statement returns.
    pub async fn fetch_all<T: FromAnyRow>(&mut self, statement: &impl Statement) -> Result<Vec<T>> {
        let (rows, read) = Rows::new();
        let statement = self.rendered(statement)?;
        self.read(statement, Wanted::All, read).await?;
        Ok(rows.taken())
    }

    /// The first row, or `None`.
    pub async fn fetch_optional<T: FromAnyRow>(
        &mut self,
        statement: &impl Statement,
    ) -> Result<Option<T>> {
        let (rows, read) = Rows::new();
        let statement = self.rendered(statement)?;
        self.read(statement, Wanted::First, read).await?;
        Ok(rows.taken().pop())
    }

    /// The rows of `statement` into `to` ([`Tx::stream_rows`](crate::Tx::stream_rows)).
    pub(crate) async fn pumped(
        &mut self,
        statement: &impl Statement,
        types: Vec<crate::schema::Type>,
        to: tokio::sync::mpsc::Sender<Vec<crate::transfer::Row>>,
    ) -> Result<()> {
        let statement = render(None, statement, self.dialect())?;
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
    fn dialect(&self) -> Dialect {
        match self {
            Self::Postgres(..) => Dialect::Postgres,
            Self::MySql(..) => Dialect::MySql,
            Self::Sqlite(..) => Dialect::Sqlite,
        }
    }

    pub(crate) async fn execute(&mut self, statement: &impl Statement) -> Result<u64> {
        let statement = render(None, statement, self.dialect())?;
        Target::Conn(self).execute(statement).await
    }

    pub(crate) async fn fetch_all<T: FromAnyRow>(
        &mut self,
        statement: &impl Statement,
    ) -> Result<Vec<T>> {
        let (rows, read) = Rows::new();
        let statement = render(None, statement, self.dialect())?;
        Target::Conn(self)
            .read(statement, Wanted::All, read)
            .await?;
        Ok(rows.taken())
    }

    pub(crate) async fn fetch_optional<T: FromAnyRow>(
        &mut self,
        statement: &impl Statement,
    ) -> Result<Option<T>> {
        let (rows, read) = Rows::new();
        let statement = render(None, statement, self.dialect())?;
        Target::Conn(self)
            .read(statement, Wanted::First, read)
            .await?;
        Ok(rows.taken().pop())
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
