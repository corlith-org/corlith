//! Backups of a whole site.
//!
//! One archive ([`archive`]) holds the rows of every table, the uploaded files and the installed
//! plugins, whichever database and storage they come from, and goes back into any other.
//! [`create`] writes one while the site runs, [`verify`] reads one to its end, [`restore`] puts
//! one into a site, and [`sanitise`] makes a copy of one without personal data; [`schedule`] is
//! the module with which a site makes them by itself. What each table
//! is to them stands in one list, [`tables`].
//!
//! Nothing here asks who may do this: these are the operator's commands (`corlith backup`,
//! `corlith restore`), with the server's own access to the database and the files.

use std::future::Future;

use corlith_core::settings::Settings;
use corlith_core::{Error, Result};
use corlith_db::Db;
use corlith_db::schema::Migration;

pub mod archive;
mod create;
#[cfg(test)]
mod hostile;
mod lock;
mod mail;
mod plugins;
mod restore;
mod rows;
mod sanitise;
pub mod schedule;
mod seal;
pub mod tables;
mod verify;

pub use archive::{Archive, Manifest, TableEntry, Together};
pub use create::{Created, create};
pub use restore::{Ledger, Options, Restored, check_size, restore};
pub use sanitise::{Sanitised, sanitise};
pub use seal::{FORMAT, Key};
pub use verify::verify;

/// The site a backup is made of, or put into.
#[derive(Debug, Clone, Copy)]
pub struct Site<'a> {
    pub settings: &'a Settings,
    /// The pool; to restore, that of whoever owns the schema.
    pub db: &'a Db,
    /// Every migration of this release ([`corlith_kernel::AppBuilder::migrations`]).
    pub migrations: &'a [Migration],
}

impl Site<'_> {
    /// The migrations applied to the site's database, `None` when Corlith was never set up in it.
    /// Fails when it has some this release does not know, or one that stopped half way.
    pub async fn applied(&self) -> Result<Option<Vec<Migration>>> {
        let steps = self.db.applied_steps().await?;
        if steps.is_empty() {
            return Ok(None);
        }
        let done = |migration: &Migration| {
            steps
                .iter()
                .filter(|(provider, name, _)| {
                    provider == migration.provider && name == migration.name
                })
                .count()
        };
        if let Some((provider, name, _)) = steps.iter().find(|(provider, name, _)| {
            !self
                .migrations
                .iter()
                .any(|known| known.provider == provider && known.name == name)
        }) {
            return Err(Error::conflict(format!(
                "the database has the migration {provider}/{name}, which this release of Corlith \
                 does not know: use the release the site runs"
            )));
        }
        let mut applied = Vec::new();
        for migration in self.migrations {
            match done(migration) {
                0 => {}
                count if count == migration.steps.len() => applied.push(*migration),
                _ => {
                    return Err(Error::conflict(format!(
                        "the migration {}/{} stopped half way: run corlith migrate first",
                        migration.provider, migration.name
                    )));
                }
            }
        }
        Ok(Some(applied))
    }
}

/// Whether the database of `db` is in use as a site: it has accounts, content, files, or a record
/// of something somebody did there.
pub async fn in_use(db: &Db) -> Result<bool> {
    for table in tables::TELL_OF_USE {
        if db.table_exists(table).await? && tables::has_rows(db, table).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the database of `db` holds nothing: no table, or only ones Corlith has beside those of a
/// site, without a row. Nothing else is taken for a preview.
pub async fn holds_nothing(db: &Db) -> Result<bool> {
    use corlith_db::sea_query::{Expr, Query};
    for table in db.table_names().await? {
        if !tables::is_beside_the_tables(&table) {
            return Ok(false);
        }
        let mut one = Query::select();
        one.expr(Expr::val(1_i32)).from(table).limit(1);
        let row: Option<(i32,)> = db.fetch_optional(&one).await?;
        if row.is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Take the whole site out of its database: every table of Corlith, and who is signed in. Tables
/// that are not Corlith's stay. The caller has made sure whose site it is.
pub async fn clear(site: &Site<'_>) -> Result<()> {
    let gone = site
        .db
        .begin_replacement(site.migrations, tables::UNDO, &[], &[])
        .await?;
    gone.commit().await?;
    corlith_http::session::end_all(site.db).await
}

/// Whether anybody has an account on the site in the database of `db`.
pub async fn has_account(db: &Db) -> Result<bool> {
    Ok(db.table_exists("users").await? && tables::has_rows(db, "users").await?)
}

/// What is wrong with an archive.
fn damaged(why: impl Into<String>) -> Error {
    Error::invalid("backup", why.into())
}

/// Run both to their end.
async fn both<A, B>(one: impl Future<Output = A>, other: impl Future<Output = B>) -> (A, B) {
    tokio::join!(one, other)
}
