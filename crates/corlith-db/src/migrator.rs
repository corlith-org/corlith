//! Applies [`schema::Migration`]s, recording each step in the `migration_steps` ledger.
//!
//! | Backend | Lock | Atomicity |
//! |---|---|---|
//! | Postgres | `pg_advisory_xact_lock` inside the run's transaction | the whole run commits or rolls back |
//! | SQLite | `BEGIN IMMEDIATE` (the database write lock) | the whole run commits or rolls back |
//! | MySQL / MariaDB | `GET_LOCK` on one dedicated connection, named after the database | per step: DDL commits implicitly, so a failed run keeps the steps before the failure and the next run resumes at the first unrecorded step |
//!
//! **Interrupted DDL on MySQL / MariaDB.** A DDL statement commits on its own, before the
//! ledger row can be written, so a crash between the two would leave a step applied but
//! unrecorded. The migrator therefore records an *intent* row (`migration_intents`) in the
//! step's transaction: a DDL statement commits it (implicitly, just before it runs); a DML
//! step's intent commits, or rolls back, together with the step and its ledger row. An
//! intent left behind thus means a DDL step started and was not recorded. The next run
//! checks the schema for that step's effect (the table, column or index exists, or is gone
//! for a drop; MySQL 8 and MariaDB 10.6+ DDL is atomic, so it is all there or not at all)
//! and records the step instead of repeating it — or runs it if the effect is absent. An
//! interrupted escape-hatch step ([`Step::Raw`](crate::schema::Step::Raw)) cannot be
//! checked; the run stops with an error that names it and says what to verify.

use std::time::Duration;

use corlith_core::{Error, Result};
use sea_query::{Expr, ExprTrait, Func, Order, Query};

use crate::backend::{Backend, Dialect};
use crate::db::Kind;
use crate::error::register_unique;
use crate::exec::Conn;
use crate::progress::{MySqlConn, Progress};
use crate::schema::{self, Column, Migration, Plan, Planned, Step, Table, Type};
use crate::timestamp::Timestamp;
use crate::{Db, DbResultExt};

/// The ledger: one row per applied step.
pub const LEDGER: &str = "migration_steps";
/// MySQL / MariaDB: DDL steps started but not yet recorded (see the module docs).
pub const INTENTS: &str = "migration_intents";

const LEDGER_TABLE: Table = Table::new(LEDGER)
    .columns(&[
        Column::new("provider", Type::Text { max: Some(128) }),
        Column::new("name", Type::Text { max: Some(128) }),
        Column::new("step", Type::Int),
        Column::new("seq", Type::BigInt),
        Column::new("applied_at", Type::Timestamp),
    ])
    .primary_key(&["provider", "name", "step"]);

const INTENTS_TABLE: Table = Table::new(INTENTS)
    .columns(&[
        Column::new("provider", Type::Text { max: Some(128) }),
        Column::new("name", Type::Text { max: Some(128) }),
        Column::new("step", Type::Int),
        Column::new("started_at", Type::Timestamp),
    ])
    .primary_key(&["provider", "name", "step"]);

/// Postgres advisory-lock key ("CORLITH!").
const PG_LOCK_KEY: i64 = 0x43_4F_52_4C_49_54_48_21;
/// How long a starter waits for another one's run to finish.
const LOCK_WAIT: Duration = Duration::from_secs(60);
/// `GET_LOCK` names are server-wide, so the name includes the database: two databases on
/// one server migrate independently. 16 + 32 characters, under the 64-character limit.
const MYSQL_LOCK: &str = "SELECT GET_LOCK(CONCAT('corlith_migrate_', MD5(DATABASE())), ?)";
const MYSQL_UNLOCK: &str = "SELECT RELEASE_LOCK(CONCAT('corlith_migrate_', MD5(DATABASE())))";

impl Db {
    /// Apply every step not yet recorded, in order. Returns how many migrations this run
    /// applied (completed).
    pub async fn migrate(&self, migrations: &[Migration]) -> Result<usize> {
        self.apply(migrations).await.map(|applied| applied.len())
    }

    /// [`Db::migrate`], returning the migrations this run applied, in order.
    ///
    /// The whole list is validated and rendered before anything runs, and the unique keys it
    /// declares are registered for SQLite error mapping (also when nothing is pending).
    pub async fn apply(&self, migrations: &[Migration]) -> Result<Vec<Migration>> {
        if self.guard.is_some() {
            return crate::guard::Guard::refuse_ddl().map(|()| Vec::new());
        }
        let backend = self.backend();
        let plan = schema::plan(migrations, backend)?;
        for (table, columns, name) in &plan.uniques {
            register_unique(table, columns, name);
        }
        match &*self.kind {
            Kind::Postgres(pool) => {
                let mut tx = pool.begin().await.storage()?;
                sqlx::query("SELECT pg_advisory_xact_lock($1)")
                    .bind(PG_LOCK_KEY)
                    .execute(&mut *tx)
                    .await
                    .storage()?;
                let applied = run(
                    &mut Conn::Postgres(&mut tx, &mut Progress::default()),
                    backend,
                    &plan,
                )
                .await?;
                tx.commit().await.storage()?;
                Ok(applied)
            }
            Kind::Sqlite(_) => {
                let mut tx = self.begin_locked().await?;
                let crate::db::TxInner::Base(base) = &mut tx.inner else {
                    return Err(Error::internal("a pool transaction is never nested"));
                };
                let applied = run(&mut base.conn()?, backend, &plan).await?;
                tx.commit().await?;
                Ok(applied)
            }
            Kind::MySql { places, .. } => {
                // If this future is dropped half way, the connection closes, which releases the
                // lock, instead of going back to the pool holding it.
                let mut conn = MySqlConn::dedicated(places).await?;
                let (locked,): (Option<i64>,) = conn
                    .run(|conn| {
                        Box::pin(
                            sqlx::query_as(MYSQL_LOCK)
                                .bind(LOCK_WAIT.as_secs())
                                .fetch_one(conn),
                        )
                    })
                    .await?;
                if locked != Some(1) {
                    return Err(Error::storage("timed out waiting for the migration lock"));
                }
                let outcome = run(&mut Conn::MySql(&mut conn), backend, &plan).await;
                // Closing the session also releases the lock; releasing first is explicit.
                let _ = conn
                    .run(|conn| Box::pin(sqlx::query(MYSQL_UNLOCK).execute(conn)))
                    .await;
                conn.close().await;
                outcome
            }
            Kind::Scoped(_) => Err(Error::internal(
                "migrations run on the pool, not inside another transaction",
            )),
        }
    }

    /// How many of `migrations` are not completely applied yet, read without changing
    /// anything (no DDL: a role without schema privileges may call it). Registers their
    /// unique keys for error mapping, as [`apply`](Self::apply) does.
    pub async fn pending(&self, migrations: &[Migration]) -> Result<usize> {
        let plan = schema::plan(migrations, self.backend())?;
        for (table, columns, name) in &plan.uniques {
            register_unique(table, columns, name);
        }
        let recorded = self.applied_steps().await?;
        Ok(migrations
            .iter()
            .filter(|migration| {
                let done = recorded
                    .iter()
                    .filter(|(provider, name, _)| {
                        provider == migration.provider && name == migration.name
                    })
                    .count();
                done < migration.steps.len()
            })
            .count())
    }

    /// `(provider, name)` of every migration with at least one recorded step, in the order
    /// they were first applied.
    pub async fn applied(&self) -> Result<Vec<(String, String)>> {
        if !self.table_exists(LEDGER).await? {
            return Ok(Vec::new());
        }
        self.fetch_all(
            &Query::select()
                .columns(["provider", "name"])
                .from(LEDGER)
                .group_by_columns(["provider", "name"])
                .order_by_expr(Func::min(Expr::col("seq")).into(), Order::Asc)
                .to_owned(),
        )
        .await
    }

    /// `(provider, name, step)` of every recorded step, in the order applied. Steps count
    /// from 1.
    pub async fn applied_steps(&self) -> Result<Vec<(String, String, i32)>> {
        if !self.table_exists(LEDGER).await? {
            return Ok(Vec::new());
        }
        self.fetch_all(
            &Query::select()
                .columns(["provider", "name", "step"])
                .from(LEDGER)
                .order_by("seq", Order::Asc)
                .to_owned(),
        )
        .await
    }
}

type StepKey = (String, String, i32);

/// Apply `migrations` inside the open transaction `tx`, which must be the only thing at work on
/// the schema: under the migration lock on PostgreSQL, and on SQLite one that holds the write
/// lock already. Not on MySQL and MariaDB, which have no transactions for this.
pub(crate) async fn apply_within(
    tx: &mut crate::db::BaseTx,
    migrations: &[Migration],
) -> Result<Vec<Migration>> {
    let backend = tx.backend();
    let plan = schema::plan(migrations, backend)?;
    for (table, columns, name) in &plan.uniques {
        register_unique(table, columns, name);
    }
    if let crate::db::BaseTx::Postgres(tx, _) = tx {
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(PG_LOCK_KEY)
            .execute(&mut **tx)
            .await
            .storage()?;
    }
    run(&mut tx.conn()?, backend, &plan).await
}

async fn run(conn: &mut Conn<'_>, backend: Backend, plan: &Plan) -> Result<Vec<Migration>> {
    let per_step_commit = backend.dialect() == Dialect::MySql;
    conn.run_rendered(LEDGER_TABLE.render(backend, true))
        .await?;
    let recorded: Vec<StepKey> = conn
        .fetch_all(
            &Query::select()
                .columns(["provider", "name", "step"])
                .from(LEDGER)
                .to_owned(),
        )
        .await?;
    let mut intents: Vec<StepKey> = Vec::new();
    if per_step_commit {
        conn.run_rendered(INTENTS_TABLE.render(backend, true))
            .await?;
        intents = conn
            .fetch_all(
                &Query::select()
                    .columns(["provider", "name", "step"])
                    .from(INTENTS)
                    .to_owned(),
            )
            .await?;
        // An intent whose step was recorded is a leftover of a crash after the ledger row.
        for key in intents.iter().filter(|key| recorded.contains(key)) {
            conn.execute(&delete_intent(key)).await?;
        }
    }
    let (last,): (Option<i64>,) = conn
        .fetch_optional(
            &Query::select()
                .expr(Func::max(Expr::col("seq")))
                .from(LEDGER)
                .to_owned(),
        )
        .await?
        .unwrap_or((None,));
    let mut seq = last.unwrap_or(0);

    let mut applied = Vec::new();
    for (migration, steps) in &plan.migrations {
        let mut ran = false;
        for (index, planned) in steps.iter().enumerate() {
            let number = i32::try_from(index + 1)
                .map_err(|_| Error::config("a migration has too many steps"))?;
            let key: StepKey = (
                migration.provider.to_owned(),
                migration.name.to_owned(),
                number,
            );
            if recorded.contains(&key) {
                continue;
            }
            seq += 1;
            let context = |error: Error| {
                Error::storage(format!(
                    "migration {}/{} step {number} failed: {error}",
                    migration.provider, migration.name
                ))
            };
            if !per_step_commit {
                step(conn, migration, number, planned, seq)
                    .await
                    .map_err(context)?;
                ran = true;
                continue;
            }
            if intents.contains(&key) {
                let source = migration
                    .steps
                    .get(index)
                    .ok_or_else(|| Error::internal("a planned step without its definition"))?;
                if recover(conn, &key, source).await.map_err(context)? {
                    record(conn, migration, number, seq)
                        .await
                        .map_err(context)?;
                    conn.execute(&delete_intent(&key)).await.map_err(context)?;
                    ran = true;
                    continue;
                }
            }
            conn.run_static("BEGIN").await?;
            let outcome = intended_step(conn, migration, number, planned, seq).await;
            let end = if outcome.is_ok() {
                "COMMIT"
            } else {
                "ROLLBACK"
            };
            let ended = conn.run_static(end).await;
            outcome.and(ended).map_err(context)?;
            ran = true;
        }
        if ran {
            tracing::info!(
                provider = migration.provider,
                name = migration.name,
                "applied migration"
            );
            applied.push(*migration);
        }
    }
    Ok(applied)
}

/// MySQL / MariaDB: one step with its intent row (see the module docs), inside `BEGIN`.
async fn intended_step(
    conn: &mut Conn<'_>,
    migration: &Migration,
    number: i32,
    planned: &Planned,
    seq: i64,
) -> Result<()> {
    let key: StepKey = (
        migration.provider.to_owned(),
        migration.name.to_owned(),
        number,
    );
    conn.execute(
        &Query::insert()
            .into_table(INTENTS)
            .columns(["provider", "name", "step", "started_at"])
            .values([
                migration.provider.into(),
                migration.name.into(),
                number.into(),
                Timestamp::now().into(),
            ])
            .map_err(|error| Error::internal(error.to_string()))?
            .to_owned(),
    )
    .await?;
    step(conn, migration, number, planned, seq).await?;
    conn.execute(&delete_intent(&key)).await.map(drop)
}

fn delete_intent((provider, name, step): &StepKey) -> sea_query::DeleteStatement {
    Query::delete()
        .from_table(INTENTS)
        .and_where(Expr::col("provider").eq(provider.as_str()))
        .and_where(Expr::col("name").eq(name.as_str()))
        .and_where(Expr::col("step").eq(*step))
        .to_owned()
}

/// Whether an interrupted DDL step (an intent without a ledger row) already took effect.
/// `Ok(false)` means it did not, and it is run again.
async fn recover(conn: &mut Conn<'_>, key: &StepKey, step: &Step) -> Result<bool> {
    let present = match step {
        Step::CreateTable(table) => mysql_has_table(conn, table.name).await?,
        Step::DropTable(name) => !mysql_has_table(conn, name).await?,
        Step::AddColumn { table, column } => {
            exists(
                conn,
                Query::select()
                    .expr(Expr::val(1))
                    .from(("information_schema", "columns"))
                    .and_where(Expr::col("table_schema").eq(Func::cust("DATABASE")))
                    .and_where(Expr::col("table_name").eq(*table))
                    .and_where(Expr::col("column_name").eq(column.name))
                    .to_owned(),
            )
            .await?
        }
        Step::CreateIndex(index) => mysql_has_index(conn, index.table, index.name).await?,
        Step::DropIndex { table, name } => !mysql_has_index(conn, table, name).await?,
        Step::Raw { .. } => {
            return Err(Error::storage(format!(
                "step {step_no} of migration {provider}/{name} was interrupted (a row for it \
                 remains in `{INTENTS}`) and is raw SQL, which cannot be checked \
                 automatically. Check whether its statement took effect; if it did, add \
                 ({provider}, {name}, {step_no}) to `{LEDGER}`; then delete the row from \
                 `{INTENTS}` and run the migrations again",
                provider = key.0,
                name = key.1,
                step_no = key.2,
            )));
        }
    };
    if present {
        tracing::warn!(
            provider = key.0,
            name = key.1,
            step = key.2,
            "an interrupted migration step had taken effect; recording it"
        );
    } else {
        conn.execute(&delete_intent(key)).await?;
    }
    Ok(present)
}

async fn mysql_has_table(conn: &mut Conn<'_>, table: &str) -> Result<bool> {
    exists(
        conn,
        Query::select()
            .expr(Expr::val(1))
            .from(("information_schema", "tables"))
            .and_where(Expr::col("table_schema").eq(Func::cust("DATABASE")))
            .and_where(Expr::col("table_name").eq(table))
            .to_owned(),
    )
    .await
}

async fn mysql_has_index(conn: &mut Conn<'_>, table: &str, index: &str) -> Result<bool> {
    exists(
        conn,
        Query::select()
            .expr(Expr::val(1))
            .from(("information_schema", "statistics"))
            .and_where(Expr::col("table_schema").eq(Func::cust("DATABASE")))
            .and_where(Expr::col("table_name").eq(table))
            .and_where(Expr::col("index_name").eq(index))
            .limit(1)
            .to_owned(),
    )
    .await
}

async fn exists(conn: &mut Conn<'_>, query: sea_query::SelectStatement) -> Result<bool> {
    let row: Option<(i64,)> = conn.fetch_optional(&query).await?;
    Ok(row.is_some())
}

/// Run one step and record it.
async fn step(
    conn: &mut Conn<'_>,
    migration: &Migration,
    number: i32,
    planned: &Planned,
    seq: i64,
) -> Result<()> {
    match planned {
        Planned::Rendered(sql) => conn.run_rendered(sql.clone()).await?,
        Planned::Static(sql) => conn.run_static(sql).await?,
        Planned::Skip => {}
    }
    record(conn, migration, number, seq).await
}

async fn record(conn: &mut Conn<'_>, migration: &Migration, number: i32, seq: i64) -> Result<()> {
    conn.execute(
        &Query::insert()
            .into_table(LEDGER)
            .columns(["provider", "name", "step", "seq", "applied_at"])
            .values([
                migration.provider.into(),
                migration.name.into(),
                number.into(),
                seq.into(),
                Timestamp::now().into(),
            ])
            .map_err(|error| Error::internal(error.to_string()))?
            .to_owned(),
    )
    .await
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ledger_renders_on_every_backend() {
        for backend in Backend::ALL {
            for table in [LEDGER_TABLE, INTENTS_TABLE] {
                let sql = table.render(backend, true);
                assert!(sql.starts_with("CREATE TABLE IF NOT EXISTS"), "{sql}");
            }
        }
    }
}
