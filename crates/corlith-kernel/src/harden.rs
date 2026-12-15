//! The hardened runtime role (fourth review F6; `corlith db harden`).
//!
//! On Postgres and MySQL/MariaDB the application can run as a role that has no DDL at
//! all and cannot change, delete or truncate the audit log or the publisher ledger, while
//! the schema owner (`database.owner_url`) runs the migrations and grants the role its
//! privileges again after each run ([`corlith_db::Db::harden_runtime_role`] lists exactly
//! what each backend grants). Under it the append-only triggers of those tables cannot be
//! dropped. SQLite has no roles and no equivalent: whoever can open the database file can
//! change anything in it; there the triggers and the audit chain remain.

use corlith_core::Result;
use corlith_db::{Db, RuntimeRole};

/// Tables the runtime role may read and insert into but never change or delete.
pub const APPEND_ONLY: &[&str] = &[crate::governance::AUDIT_TABLE, crate::plugins::LEDGER_TABLE];

/// Create the runtime role `name` (or set its password) on the schema owner's connection
/// `owner` and grant it the runtime privileges. Returns the statements run (password
/// elided).
pub async fn create_runtime_role(owner: &Db, name: &str, password: &str) -> Result<Vec<String>> {
    owner
        .harden_runtime_role(&RuntimeRole {
            name,
            password: Some(password),
            append_only: APPEND_ONLY,
        })
        .await
}
