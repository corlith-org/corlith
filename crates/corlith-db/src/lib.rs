//! Database access for the framework: Postgres, MySQL/MariaDB and SQLite.
//!
//! * [`Db`] is a pool to any of them, chosen by [`Db::connect`] from the URL scheme;
//!   [`Tx`] is a transaction on it, and [`Scope`] shares one transaction with every
//!   service built on a `Db`. Statements are sea-query trees, executed with
//!   `execute` / `fetch_all` / `fetch_optional` / `fetch_one`. The `exec` module is the one
//!   place that turns built SQL into something sqlx will run.
//! * [`json`] is the per-dialect JSON layer (element tests, key removal, sort keys).
//! * [`frag`] / [`frag_with`], [`upsert`] and [`insert_ignore`] cover what sea-query renders differently
//!   per dialect. [`Timestamp`] is a column instant that stores and orders identically on
//!   every backend.
//! * [`map_error`] / [`DbResultExt::storage`] convert driver failures into framework
//!   errors, the one place that mapping is written.
//! * [`schema`] is the dialect-neutral DDL; [`Db::migrate`] applies [`schema::Migration`]s.
//! * [`transfer`] reads whole tables as of one moment and fills others with them, on any backend.
//! * `#[corlith_db::test]` ([`test`]) runs a test against a fresh database on the backend
//!   `TEST_DATABASE_URL` selects; [`testing`] is its support code.
//!
//! No other crate runs SQL directly: the workspace's `clippy.toml` bans `sqlx::query*`,
//! `sqlx::raw_sql`, `AssertSqlSafe` and custom sea-query expressions outside this crate,
//! and `tests/trust_boundary.rs` checks the sources.
//!
//! Queries use the runtime (non-macro) `sqlx` API, so building never needs a database.

// Lets `#[corlith_db::test]` expansions resolve inside this crate's own unit tests.
extern crate self as corlith_db;

mod added_column;
mod backend;
mod db;
mod error;
mod exec;
mod guard;
pub mod json;
mod migrator;
mod progress;
mod roles;
pub mod schema;
mod scope;
mod sql;
pub mod testing;
mod timestamp;
pub mod transfer;

pub use corlith_db_macros::test;
pub use sea_query;
pub use sqlx;

pub use crate::added_column::AddedColumn;
pub use crate::backend::{Backend, Dialect, MySqlFlavor};
pub use crate::db::{
    Db, DbWatch, SQLITE_BUSY_TIMEOUT, SQLITE_LOCK_WAIT, SQLITE_WRITE_WAIT, SqlxPool,
    TRANSIENT_ATTEMPTS, Tx, retry_transient,
};
pub use crate::error::{
    DbResultExt, is_refused_text, is_transient, map_error, register_unique, unique_violation,
};
pub use crate::exec::{FromAnyRow, Statement};
pub use crate::migrator::{INTENTS, LEDGER};
pub use crate::roles::{RuntimeRole, SQLITE_HAS_NO_ROLES};
pub use crate::scope::Scope;
pub use crate::sql::{
    IN_LIST_MAX, database_clock, frag, frag_with, in_chunks, insert_ignore, upsert,
};
pub use crate::timestamp::Timestamp;
