//! Whole tables out of a database and into another, whatever either is: what a backup is made
//! with (`corlith-backup`).
//!
//! * [`tables`] is the schema a list of migrations leaves, as data: every table with its
//!   columns, a referenced table before the tables that reference it.
//! * [`Db::begin_snapshot`] reads every table as of one moment; [`Tx::stream_rows`] reads one
//!   without ever holding more than a few batches of it.
//! * [`Db::begin_replacement`] takes away the tables a site has, makes those of a list of
//!   migrations, empty, and returns the transaction to fill them in ([`Tx::insert_rows`]).
//!
//! A value travels as a [`Cell`], which is the same for every backend. Names of tables and
//! columns come from the schema DSL only, never from what is being restored.

use corlith_core::{Error, Result};
use futures::{Stream, TryStreamExt};
use sea_query::{Expr, Query, Value};
use sqlx::mysql::MySqlRow;
use sqlx::postgres::PgRow;
use sqlx::sqlite::SqliteRow;
use sqlx::types::Json;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::backend::{Backend, Dialect};
use crate::db::{BaseTx, Kind, TxInner};
use crate::progress::Progress;
use crate::schema::{Column, Migration, Step, Type};
use crate::timestamp::Timestamp;
use crate::{Db, DbResultExt, INTENTS, LEDGER, SqlxPool, Tx};

/// One table as a list of migrations leaves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableShape {
    pub name: &'static str,
    pub columns: Vec<Column>,
    /// The names of the columns of its primary key.
    pub key: &'static [&'static str],
}

impl TableShape {
    /// The place of the column `name`.
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|column| column.name == name)
    }
}

/// The tables `migrations` leave, checked as [`Db::migrate`] checks them. A table comes after
/// every table it references (a foreign key can only name a table that is there already).
pub fn tables(migrations: &[Migration]) -> Result<Vec<TableShape>> {
    crate::schema::plan(migrations, Backend::Sqlite)?;
    let mut shapes: Vec<TableShape> = Vec::new();
    for step in migrations.iter().flat_map(|migration| migration.steps) {
        match step {
            Step::CreateTable(table) => shapes.push(TableShape {
                name: table.name,
                columns: table.columns.to_vec(),
                key: table.primary_key,
            }),
            Step::DropTable(name) => shapes.retain(|shape| shape.name != *name),
            Step::AddColumn { table, column } => {
                if let Some(shape) = shapes.iter_mut().find(|shape| shape.name == *table) {
                    shape.columns.push(*column);
                }
            }
            Step::CreateIndex(_) | Step::DropIndex { .. } | Step::Raw { .. } => {}
        }
    }
    Ok(shapes)
}

/// One value of a row, the same on every backend.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Uuid(Uuid),
    Text(String),
    Bool(bool),
    Int(i32),
    BigInt(i64),
    Json(serde_json::Value),
    Timestamp(Timestamp),
}

impl Cell {
    /// Whether this value may stand in a column of type `ty` (`NULL` aside).
    pub fn is_of(&self, ty: Type) -> bool {
        matches!(
            (self, ty),
            (Self::Uuid(_), Type::Uuid)
                | (Self::Text(_), Type::Text { .. })
                | (Self::Bool(_), Type::Bool)
                | (Self::Int(_), Type::Int)
                | (Self::BigInt(_), Type::BigInt)
                | (Self::Json(_), Type::Json)
                | (Self::Timestamp(_), Type::Timestamp)
        )
    }

    /// About how many bytes it takes.
    pub fn weight(&self) -> usize {
        fn json(value: &serde_json::Value) -> usize {
            match value {
                serde_json::Value::String(text) => text.len() + 8,
                serde_json::Value::Array(values) => values.iter().map(json).sum::<usize>() + 8,
                serde_json::Value::Object(members) => members
                    .iter()
                    .map(|(name, value)| name.len() + 8 + json(value))
                    .sum(),
                _ => 8,
            }
        }
        match self {
            Self::Text(text) => text.len() + 8,
            Self::Json(value) => json(value),
            _ => 16,
        }
    }

    fn bound(self, ty: Type) -> Value {
        match self {
            Self::Uuid(id) => id.into(),
            Self::Text(text) => text.into(),
            Self::Bool(on) => on.into(),
            Self::Int(number) => number.into(),
            Self::BigInt(number) => number.into(),
            Self::Json(value) => value.into(),
            Self::Timestamp(at) => at.into(),
            Self::Null => match ty {
                Type::Uuid => Value::Uuid(None),
                Type::Text { .. } => Value::String(None),
                Type::Bool => Value::Bool(None),
                Type::Int => Value::Int(None),
                Type::BigInt => Value::BigInt(None),
                Type::Json => Value::Json(None),
                Type::Timestamp => Value::ChronoDateTimeUtc(None),
            },
        }
    }
}

/// One row, a value for each column of its table.
pub type Row = Vec<Cell>;

/// The most rows, and about the most bytes, in one batch of [`Tx::stream_rows`].
const BATCH_ROWS: usize = 256;
const BATCH_BYTES: usize = 1024 * 1024;
/// The most values bound in one statement: SQLite takes 32,766.
const MAX_BOUND: usize = 30_000;

/// A driver's row, read by the types of the schema.
pub(crate) trait CellRow: Send + Unpin {
    fn cell(&self, index: usize, ty: Type) -> sqlx::Result<Cell>;
}

macro_rules! cell_row {
    ($($row:ty),*) => {$(
        impl CellRow for $row {
            fn cell(&self, index: usize, ty: Type) -> sqlx::Result<Cell> {
                use sqlx::Row as _;
                let cell = match ty {
                    Type::Uuid => self.try_get::<Option<Uuid>, _>(index)?.map(Cell::Uuid),
                    Type::Text { .. } => self.try_get::<Option<String>, _>(index)?.map(Cell::Text),
                    Type::Bool => self.try_get::<Option<bool>, _>(index)?.map(Cell::Bool),
                    Type::Int => self.try_get::<Option<i32>, _>(index)?.map(Cell::Int),
                    Type::BigInt => self.try_get::<Option<i64>, _>(index)?.map(Cell::BigInt),
                    Type::Json => self
                        .try_get::<Option<Json<serde_json::Value>>, _>(index)?
                        .map(|Json(value)| Cell::Json(value)),
                    Type::Timestamp => self
                        .try_get::<Option<Timestamp>, _>(index)?
                        .map(Cell::Timestamp),
                };
                Ok(cell.unwrap_or(Cell::Null))
            }
        }
    )*};
}

cell_row!(PgRow, MySqlRow, SqliteRow);

/// Read `rows` to their end into `to`, in batches. Whoever stops taking them ends the
/// connection's use with an error: rows are still on their way on it.
pub(crate) async fn pump<R: CellRow>(
    mut rows: impl Stream<Item = sqlx::Result<R>> + Unpin + Send,
    types: Vec<Type>,
    to: mpsc::Sender<Vec<Row>>,
) -> sqlx::Result<()> {
    let gone = || sqlx::Error::Protocol("the rows are no longer read".to_owned());
    let (mut batch, mut bytes) = (Vec::new(), 0);
    while let Some(row) = rows.try_next().await? {
        let cells = types
            .iter()
            .enumerate()
            .map(|(index, ty)| row.cell(index, *ty))
            .collect::<sqlx::Result<Row>>()?;
        bytes += cells.iter().map(Cell::weight).sum::<usize>();
        batch.push(cells);
        if batch.len() >= BATCH_ROWS || bytes >= BATCH_BYTES {
            bytes = 0;
            to.send(std::mem::take(&mut batch))
                .await
                .map_err(|_| gone())?;
        }
    }
    if !batch.is_empty() {
        to.send(batch).await.map_err(|_| gone())?;
    }
    Ok(())
}

impl Db {
    /// Begin a transaction that only reads, and sees every table as of one moment, whatever is
    /// written meanwhile. Not on a scoped handle.
    pub async fn begin_snapshot(&self) -> Result<Tx> {
        let base = match &*self.kind {
            Kind::Postgres(pool) => BaseTx::Postgres(
                pool.begin_with("BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                    .await
                    .storage()?,
                Progress::default(),
            ),
            Kind::MySql { places, flavor } => BaseTx::MySql {
                tx: crate::progress::MySqlConn::begin_snapshot(places).await?,
                flavor: *flavor,
            },
            Kind::Sqlite(pool) => {
                BaseTx::Sqlite(pool.begin().await.storage()?, Progress::default())
            }
            Kind::Scoped(_) => {
                return Err(Error::internal(
                    "a snapshot is read on the pool, not inside another transaction",
                ));
            }
        };
        let mut tx = Tx {
            inner: TxInner::Base(base),
            guard: self.guard.clone(),
            cut_off: false,
            after: crate::db::After::default(),
        };
        // On PostgreSQL and SQLite the moment is that of the first statement that reads.
        let _: Option<(i32,)> = tx
            .fetch_optional(
                &Query::select()
                    .expr(Expr::val(1_i32))
                    .from(LEDGER)
                    .limit(1)
                    .to_owned(),
            )
            .await?;
        Ok(tx)
    }

    /// The names of the tables in the current database or schema, in order. What a backend keeps
    /// beside them (SQLite's parts of a full-text table) is among them.
    pub async fn table_names(&self) -> Result<Vec<String>> {
        let rows: Vec<(String,)> = match self.pool() {
            Some(SqlxPool::Postgres(pool)) => sqlx::query_as(
                "SELECT table_name::text FROM information_schema.tables \
                 WHERE table_schema = current_schema() AND table_type = 'BASE TABLE' ORDER BY 1",
            )
            .fetch_all(pool)
            .await
            .storage()?,
            Some(SqlxPool::MySql(pool)) => sqlx::query_as(
                "SELECT CAST(table_name AS CHAR) FROM information_schema.tables \
                 WHERE table_schema = DATABASE() AND table_type = 'BASE TABLE' ORDER BY 1",
            )
            .fetch_all(pool)
            .await
            .storage()?,
            Some(SqlxPool::Sqlite(pool)) => sqlx::query_as(
                "SELECT name FROM sqlite_master \
                 WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY 1",
            )
            .fetch_all(pool)
            .await
            .storage()?,
            None => return Err(Error::internal("tables are listed on the pool")),
        };
        Ok(rows.into_iter().map(|(name,)| name).collect())
    }

    /// Whether [`Self::begin_replacement`] takes tables away and makes new ones inside the
    /// transaction it returns, so that nothing has changed until that commits. MySQL and MariaDB
    /// commit every such statement by itself.
    pub fn replaces_atomically(&self) -> bool {
        self.dialect() != Dialect::MySql
    }

    /// Take away every table `known` leaves (and what `undo` drops: what escape-hatch steps made
    /// beside them), apply `migrations` anew, empty the tables `fill` names of the rows
    /// migrations put there, and return the transaction to fill them in.
    ///
    /// On PostgreSQL and SQLite all of it is in that transaction ([`Self::replaces_atomically`]).
    /// On MySQL and MariaDB the tables are new and empty from here on, whatever becomes of the
    /// transaction; if this fails, some of the old ones may be gone.
    pub async fn begin_replacement(
        &self,
        known: &[Migration],
        undo: &[Step],
        migrations: &[Migration],
        fill: &[TableShape],
    ) -> Result<Tx> {
        if self.guard.is_some() {
            crate::guard::Guard::refuse_ddl()?;
        }
        let there = self.table_names().await?;
        let dialect = self.dialect();
        crate::schema::plan(known, self.backend())?;
        // Also what a later migration drops: this database may not have got that far.
        let mut names: Vec<&str> = Vec::new();
        for step in known.iter().flat_map(|migration| migration.steps) {
            if let Step::CreateTable(table) = step
                && !names.contains(&table.name)
            {
                names.push(table.name);
            }
        }
        // What references a table goes before it.
        names.reverse();
        names.extend([LEDGER, INTENTS]);
        let mut statements = crate::schema::raw_statements(undo, dialect);
        let (before, after): (Vec<_>, Vec<_>) = statements
            .drain(..)
            .partition(|sql| sql.starts_with("DROP TABLE"));
        let mut drops: Vec<String> = before.into_iter().map(str::to_owned).collect();
        drops.extend(
            names
                .iter()
                .filter(|name| there.iter().any(|one| one == *name))
                .map(|name| format!("DROP TABLE {}", crate::schema::quote(dialect, name))),
        );
        drops.extend(after.into_iter().map(str::to_owned));

        let mut tx = if self.replaces_atomically() {
            let mut tx = self.begin_locked().await?;
            let TxInner::Base(base) = &mut tx.inner else {
                return Err(Error::internal("a pool transaction is never nested"));
            };
            for sql in drops {
                base.conn()?.run_rendered(sql).await?;
            }
            crate::migrator::apply_within(base, migrations).await?;
            tx
        } else {
            for sql in drops {
                self.run_admin(sql).await?;
            }
            self.apply(migrations).await?;
            self.begin().await?
        };
        for shape in fill.iter().rev() {
            tx.execute(&Query::delete().from_table(shape.name).to_owned())
                .await?;
        }
        Ok(tx)
    }
}

impl Tx {
    /// Read every row of `table` into `to`, in batches of bounded size. The caller takes them
    /// from the other end at the same time; when it stops, this transaction is over.
    pub async fn stream_rows(
        &mut self,
        table: &TableShape,
        to: mpsc::Sender<Vec<Row>>,
    ) -> Result<()> {
        let types = table.columns.iter().map(|column| column.ty).collect();
        let statement = Query::select()
            .columns(table.columns.iter().map(|column| column.name))
            .from(table.name)
            .to_owned();
        self.check_time()?;
        let outcome = self.pumped(&statement, types, to).await;
        self.note(&outcome);
        outcome
    }

    /// Insert `rows` into `table`.
    pub async fn insert_rows(&mut self, table: &TableShape, rows: Vec<Row>) -> Result<()> {
        let most = (MAX_BOUND / table.columns.len().max(1)).max(1);
        let mut rows = rows.into_iter().peekable();
        while rows.peek().is_some() {
            let mut insert = Query::insert()
                .into_table(table.name)
                .columns(table.columns.iter().map(|column| column.name))
                .to_owned();
            for row in rows.by_ref().take(most) {
                if row.len() != table.columns.len() {
                    return Err(Error::internal("a row without a value for every column"));
                }
                insert
                    .values(
                        row.into_iter()
                            .zip(&table.columns)
                            .map(|(cell, column)| Expr::val(cell.bound(column.ty))),
                    )
                    .map_err(|error| Error::internal(error.to_string()))?;
            }
            self.execute(&insert).await?;
        }
        Ok(())
    }
}
