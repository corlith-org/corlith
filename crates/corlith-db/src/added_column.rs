//! A column of ours in a table another library creates. Such a table is in no migration, since its
//! creator writes `CREATE TABLE IF NOT EXISTS` and knows nothing of the ledger, so whether the
//! column is there is asked of the database.

use corlith_core::Result;
use sea_query::{Expr, ExprTrait, Func, Query};

use crate::Db;
use crate::backend::Dialect;
use crate::db::TxInner;
use crate::schema::{Column, quote};

/// An indexed column to add to a table somebody else created.
#[derive(Debug, Clone, Copy)]
pub struct AddedColumn {
    /// The table's schema on PostgreSQL; `None` for the current one. The other backends have no
    /// such thing.
    pub schema: Option<&'static str>,
    pub table: &'static str,
    /// Nullable: the rows that are there hold nothing in it.
    pub column: Column,
    /// The name of its index, and the columns after it there.
    pub index: &'static str,
    pub then: &'static [&'static str],
}

impl Db {
    /// Add `added` and its index unless the column is there. May be called again, and by several
    /// processes at once.
    pub async fn ensure_column(&self, added: &AddedColumn) -> Result<()> {
        if self.has_column(added).await? {
            return Ok(());
        }
        match self.add_column(added).await {
            Ok(()) => Ok(()),
            // Another process was quicker.
            Err(error) => match self.has_column(added).await {
                Ok(true) => Ok(()),
                _ => Err(error),
            },
        }
    }

    async fn has_column(&self, added: &AddedColumn) -> Result<bool> {
        let mut asked = Query::select();
        asked.expr(Expr::val(1));
        match self.dialect() {
            Dialect::Sqlite => asked
                .from_function(Func::cust("pragma_table_info").arg(added.table), "added")
                .and_where(Expr::col("name").eq(added.column.name)),
            dialect => {
                let schema = match (dialect, added.schema) {
                    (Dialect::MySql, _) => Expr::from(Func::cust("DATABASE")),
                    (_, Some(schema)) => Expr::val(schema),
                    (_, None) => Expr::from(Func::cust("current_schema")),
                };
                asked
                    .from(("information_schema", "columns"))
                    .and_where(Expr::col("table_schema").eq(schema))
                    .and_where(Expr::col("table_name").eq(added.table))
                    .and_where(Expr::col("column_name").eq(added.column.name))
            }
        };
        let found: Option<(i32,)> = self.fetch_optional(&asked).await?;
        Ok(found.is_some())
    }

    /// The column and its index together, so that whoever finds the one has the other: one
    /// statement on MySQL and MariaDB, one transaction elsewhere.
    async fn add_column(&self, added: &AddedColumn) -> Result<()> {
        let statements = statements(added, self.backend());
        let mut tx = self.begin_write().await?;
        for sql in statements {
            match &mut tx.inner {
                TxInner::Base(base) => base.conn()?.run_rendered(sql).await?,
                TxInner::Nested(_) => {
                    return Err(corlith_core::Error::internal(
                        "a table is changed on the pool, not in a transaction",
                    ));
                }
            }
        }
        tx.commit().await
    }
}

fn statements(added: &AddedColumn, backend: crate::Backend) -> Vec<String> {
    let dialect = backend.dialect();
    let q = |name: &str| quote(dialect, name);
    let table = match (dialect, added.schema) {
        (Dialect::Postgres, Some(schema)) => format!("{}.{}", q(schema), q(added.table)),
        _ => q(added.table),
    };
    let column = added.column.render(backend);
    let keys: Vec<String> = std::iter::once(added.column.name)
        .chain(added.then.iter().copied())
        .map(q)
        .collect();
    let (index, keys) = (q(added.index), keys.join(", "));
    match dialect {
        Dialect::MySql => vec![format!(
            "ALTER TABLE {table} ADD COLUMN {column}, ADD INDEX {index} ({keys})"
        )],
        Dialect::Postgres | Dialect::Sqlite => vec![
            format!("ALTER TABLE {table} ADD COLUMN {column}"),
            format!("CREATE INDEX {index} ON {table} ({keys})"),
        ],
    }
}
