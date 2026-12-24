//! The low-privilege runtime role ([`Db::harden_runtime_role`]): what the application
//! signs in as once its schema is in place, run by the schema owner.
//!
//! | | Postgres | MySQL / MariaDB | SQLite |
//! |---|---|---|---|
//! | read and write application tables | yes | yes | — |
//! | change or delete rows of the append-only tables | no (`UPDATE`/`DELETE` revoked) | no (only `SELECT`, `INSERT` granted) | — |
//! | `TRUNCATE` | no (revoked) | no (needs `DROP`, never granted) | — |
//! | DDL: create, alter or drop tables, drop triggers | no (owns nothing, no `CREATE` on the schema) | no (no `CREATE`, `ALTER`, `DROP`, `TRIGGER`) | — |
//!
//! SQLite has no roles: whoever can open the file can do anything to it. There the
//! append-only triggers and the audit chain are what remains.
//!
//! The statements are rendered here from a validated role name, quoted table names read
//! from the catalogue and an escaped password literal: no outside text reaches the server
//! unquoted.

use crate::backend::Dialect;
use crate::db::Kind;
use crate::exec::trusted;
use crate::{Db, DbResultExt};
use corlith_core::{Error, Result};

/// What [`Db::harden_runtime_role`] sets up.
#[derive(Debug, Clone, Copy)]
pub struct RuntimeRole<'a> {
    /// A plain identifier (`corlith_core::settings::valid_role_name`).
    pub name: &'a str,
    /// Create the role (or set its password) with this password; `None` only grants
    /// (after a migration added tables).
    pub password: Option<&'a str>,
    /// Tables the role may read and insert into but never change, delete or truncate.
    pub append_only: &'a [&'a str],
}

/// Why SQLite cannot have a runtime role.
pub const SQLITE_HAS_NO_ROLES: &str = "SQLite has no database roles: whoever can open the \
     database file can change anything in it. A hardened runtime role needs Postgres or \
     MySQL/MariaDB; on SQLite the append-only triggers and the audit chain remain.";

fn quote_pg(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn quote_mysql(identifier: &str) -> String {
    format!("`{}`", identifier.replace('`', "``"))
}

fn literal_pg(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn literal_mysql(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "''"))
}

fn check(role: &RuntimeRole<'_>) -> Result<()> {
    if !corlith_core::settings::valid_role_name(role.name) {
        return Err(Error::invalid(
            "role",
            "1 to 32 lowercase letters, digits or underscores, starting with a letter",
        ));
    }
    if role
        .password
        .is_some_and(|password| password.is_empty() || password.contains('\0'))
    {
        return Err(Error::invalid(
            "password",
            "a non-empty password is required",
        ));
    }
    Ok(())
}

impl Db {
    /// Create (or update) the runtime role and grant it exactly what the application needs
    /// (see the module documentation). Run on the schema owner's connection after the
    /// migrations. Returns the statements run, the password elided.
    pub async fn harden_runtime_role(&self, role: &RuntimeRole<'_>) -> Result<Vec<String>> {
        check(role)?;
        if self.guard.is_some() {
            return crate::guard::Guard::refuse_ddl().map(|()| Vec::new());
        }
        let statements = match self.dialect() {
            Dialect::Sqlite => return Err(Error::config(SQLITE_HAS_NO_ROLES)),
            Dialect::Postgres => self.postgres_statements(role).await?,
            Dialect::MySql => self.mysql_statements(role).await?,
        };
        let mut shown = Vec::with_capacity(statements.len());
        for (statement, display) in statements {
            self.run_admin(statement).await?;
            shown.push(display);
        }
        Ok(shown)
    }

    async fn postgres_statements(&self, role: &RuntimeRole<'_>) -> Result<Vec<(String, String)>> {
        let Kind::Postgres(pool) = &*self.kind else {
            return Err(Error::internal("not a Postgres pool"));
        };
        let (database, schema): (String, String) =
            sqlx::query_as("SELECT current_database(), current_schema()")
                .fetch_one(pool)
                .await
                .storage()?;
        let exists: Option<(i32,)> = sqlx::query_as("SELECT 1 FROM pg_roles WHERE rolname = $1")
            .bind(role.name)
            .fetch_optional(pool)
            .await
            .storage()?;
        let schemas: Vec<(String,)> = sqlx::query_as(
            "SELECT nspname FROM pg_namespace WHERE nspname = $1 OR nspname = 'tower_sessions'",
        )
        .bind(&schema)
        .fetch_all(pool)
        .await
        .storage()?;
        let name = quote_pg(role.name);
        let mut statements = Vec::new();
        if let Some(password) = role.password {
            let verb = if exists.is_some() {
                format!("ALTER ROLE {name} WITH LOGIN PASSWORD")
            } else {
                format!("CREATE ROLE {name} WITH LOGIN NOINHERIT PASSWORD")
            };
            statements.push((
                format!("{verb} {}", literal_pg(password)),
                format!("{verb} '…'"),
            ));
        }
        let mut plain = vec![format!(
            "GRANT CONNECT ON DATABASE {} TO {name}",
            quote_pg(&database)
        )];
        for (schema,) in &schemas {
            let schema = quote_pg(schema);
            plain.push(format!("REVOKE CREATE ON SCHEMA {schema} FROM {name}"));
            plain.push(format!("GRANT USAGE ON SCHEMA {schema} TO {name}"));
            plain.push(format!(
                "GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA {schema} TO {name}"
            ));
            plain.push(format!(
                "GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA {schema} TO {name}"
            ));
        }
        for table in role.append_only {
            plain.push(format!(
                "REVOKE UPDATE, DELETE, TRUNCATE ON {} FROM {name}",
                quote_pg(table)
            ));
        }
        statements.extend(plain.into_iter().map(|sql| (sql.clone(), sql)));
        Ok(statements)
    }

    async fn mysql_statements(&self, role: &RuntimeRole<'_>) -> Result<Vec<(String, String)>> {
        let Kind::MySql { places, .. } = &*self.kind else {
            return Err(Error::internal("not a MySQL pool"));
        };
        let pool = &places.pool;
        let (database,): (Option<String>,) = sqlx::query_as("SELECT DATABASE()")
            .fetch_one(pool)
            .await
            .storage()?;
        let database = database
            .ok_or_else(|| Error::config("the database URL must name a database to harden"))?;
        let tables: Vec<(String,)> = sqlx::query_as(
            "SELECT CAST(table_name AS CHAR) FROM information_schema.tables \
             WHERE table_schema = DATABASE() AND table_type = 'BASE TABLE' ORDER BY table_name",
        )
        .fetch_all(pool)
        .await
        .storage()?;
        let account = format!("{}@'%'", literal_mysql(role.name));
        let mut statements = Vec::new();
        if let Some(password) = role.password {
            for verb in ["CREATE USER IF NOT EXISTS", "ALTER USER"] {
                statements.push((
                    format!("{verb} {account} IDENTIFIED BY {}", literal_mysql(password)),
                    format!("{verb} {account} IDENTIFIED BY '…'"),
                ));
            }
        }
        for (table,) in &tables {
            let privileges = if role.append_only.contains(&table.as_str()) {
                "SELECT, INSERT"
            } else {
                "SELECT, INSERT, UPDATE, DELETE"
            };
            let sql = format!(
                "GRANT {privileges} ON {}.{} TO {account}",
                quote_mysql(&database),
                quote_mysql(table)
            );
            statements.push((sql.clone(), sql));
        }
        Ok(statements)
    }

    /// Run one statement rendered by this module (role management is not expressible as a
    /// sea-query tree).
    pub(crate) async fn run_admin(&self, sql: String) -> Result<()> {
        match &*self.kind {
            Kind::Postgres(pool) => sqlx::raw_sql(trusted(sql))
                .execute(pool)
                .await
                .map(drop)
                .storage(),
            Kind::MySql { places, .. } => sqlx::raw_sql(trusted(sql))
                .execute(&places.pool)
                .await
                .map(drop)
                .storage(),
            Kind::Sqlite(_) => Err(Error::config(SQLITE_HAS_NO_ROLES)),
            Kind::Scoped(_) => Err(Error::internal(
                "roles are managed on the pool, not in a transaction",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_and_literals_are_quoted() {
        assert_eq!(quote_pg("a\"b"), "\"a\"\"b\"");
        assert_eq!(quote_mysql("a`b"), "`a``b`");
        assert_eq!(literal_pg("it's"), "'it''s'");
        assert_eq!(literal_mysql("a\\'b"), "'a\\\\''b'");
        let bad = |name, password| {
            check(&RuntimeRole {
                name,
                password,
                append_only: &[],
            })
        };
        assert!(bad("Robert'); DROP", None).is_err());
        assert!(bad("ok_role", Some("")).is_err());
        assert!(bad("ok_role", Some("a\0b")).is_err());
        assert!(bad("ok_role", Some("fine")).is_ok());
    }
}
