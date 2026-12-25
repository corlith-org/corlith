//! Putting an archive into a site.
//!
//! Everything about the archive and the site is checked before anything is written. Then files
//! are added beside those that are there, plugins are laid ready, and the database is written in
//! one transaction. Only when that is done does anything that was there give way.

use std::io::Read;
use std::path::PathBuf;

use bytes::Bytes;
use corlith_core::{Error, Result};
use corlith_db::schema::{Migration, Type};
use corlith_db::transfer::{self, Cell, Row, TableShape};
use corlith_db::{Dialect, Timestamp, Tx};
use corlith_kernel::plugins::{
    LEDGER_HEAD_FILE, LEDGER_KEY_FILE, LEDGER_TABLE, kept_ledger_key, replace_lost_ledger_key,
};
use corlith_media::storage::{ByteReader, Storage};
use corlith_media::{StorageKey, StorageRegistry};
use corlith_plugin::LedgerEntry;
use futures::SinkExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio_util::io::StreamReader;

use crate::archive::{Archive, ColumnEntry, Kind, Manifest, TableEntry};
use crate::verify::{Seen, types, walk};
use crate::{Site, both, damaged, lock, plugins, rows, tables};

/// The most rows, and about the most bytes, inserted at once.
const BATCH_ROWS: usize = 256;
const BATCH_BYTES: usize = 1024 * 1024;

/// What the operator asked for.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Also into a site that is in use: all it has goes.
    pub replace: bool,
    /// Keep the API tokens; otherwise all are revoked.
    pub keep_api_tokens: bool,
    /// Leave waiting jobs (mail among them) waiting; otherwise they are cancelled.
    pub keep_jobs: bool,
    /// Put every file into this storage, whichever it was in.
    pub files_to: Option<String>,
    /// Also a copy without personal data in place of a site that is in use.
    pub sanitised: bool,
    /// Also an archive that says it becomes very many times as large as it is.
    pub any_size: bool,
    /// What the operator does after a failure that needs another try, where it is not this
    /// restore again: an archive that came over a connection is gone by then. Words that go on
    /// after a colon.
    pub again: Option<String>,
}

impl Options {
    /// What the operator does after a failure that needs another try ([`Self::again`]).
    pub fn once_more(&self) -> &str {
        self.again
            .as_deref()
            .unwrap_or("run the restore again with --replace")
    }
}

/// What a restore did.
#[derive(Debug, Clone, Default)]
pub struct Restored {
    pub tables: usize,
    pub rows: u64,
    pub files: u64,
    pub plugin_files: u64,
    /// Whether there was a site before.
    pub replaced: bool,
    /// How the plugins' ledger and this server's key for it go together.
    pub ledger: Ledger,
    /// Whether the archive had a head of the ledger that was not taken ([`Archive::own_key`]).
    pub ledger_head_passed_over: bool,
    /// What could not be done after the database was written, if anything.
    pub unfinished: Vec<String>,
}

/// How the plugins' ledger of an archive goes together with the ledger key of the server it is
/// restored to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Ledger {
    /// The server has a key, or there is nothing to hold with one: opening the site decides.
    #[default]
    Settled,
    /// It was written with a key, and the server has none: the plugins are held until the key is
    /// there, unless `plugins.allow_unauthenticated_ledger` is set.
    KeyMissing,
    /// It was written without a key, the server has none, and the site's own backup vouches for
    /// it: it is as good as it was where it comes from.
    Unkeyed,
    /// The server had no key, and nothing vouches for the ledger. A server without a key would
    /// run on it as it is, so one was made in this file: the plugins are held until the operator
    /// has decided on every entry (seventieth review BK2).
    KeyMade(PathBuf),
}

/// What an archive has of plugins, as its first reading shows it.
#[derive(Debug, Default)]
struct Trust {
    /// Entries in the ledger.
    entries: bool,
    /// One of them was authenticated with a key.
    keyed: bool,
    /// The head of the ledger.
    head: bool,
    /// Files of plugins.
    packages: bool,
}

impl Trust {
    fn row(&mut self, shape: &TableShape, row: &Row) {
        if shape.name != LEDGER_TABLE {
            return;
        }
        self.entries = true;
        // Read as the kernel reads it: an entry only this looked upon as keyed would be held by
        // nothing.
        self.keyed |= matches!(
            shape.index_of("entry").and_then(|at| row.get(at)),
            Some(Cell::Json(entry)) if serde_json::from_value::<LedgerEntry>(entry.clone())
                .is_ok_and(|entry| entry.mac().is_some())
        );
    }

    fn plugin_file(&mut self, path: &str) {
        self.head |= path == LEDGER_HEAD_FILE;
        self.packages |= path.contains('/');
    }

    /// What becomes of the ledger. Nothing is made yet.
    fn on(&self, site: &Site<'_>, own_key: bool) -> Result<Ledger> {
        let settings = &site.settings.plugins;
        if !self.entries && !self.packages {
            return Ok(Ledger::Settled);
        }
        let vouched = own_key && self.head;
        let has_key = settings.ledger_key.is_some()
            || match kept_ledger_key(&settings.dir) {
                Ok(key) => key.is_some(),
                Err(_) if vouched => false,
                // The site would open without a key, and hold nothing.
                Err(error) => return Err(explained(error, "Nothing was changed.", &[])),
            };
        Ok(if has_key {
            Ledger::Settled
        } else if self.keyed && (vouched || !settings.allow_unauthenticated_ledger) {
            Ledger::KeyMissing
        } else if vouched {
            Ledger::Unkeyed
        } else {
            Ledger::KeyMade(settings.dir.join(LEDGER_KEY_FILE))
        })
    }
}

/// An archive may become this many times as large as it is, or this large, without being asked
/// about. Rows shrink to about a tenth, and most files hardly at all.
const MOST_TIMES: u64 = 100;
const ANY_ARCHIVE: u64 = 1024 * 1024 * 1024;

/// Refuse an archive that would fill the disk out of all proportion to its own size (sixty-ninth
/// review BJ2). What it says is compared with what it holds before anything is written, so nothing
/// larger is written either.
pub fn check_size(archive: &Archive) -> Result<()> {
    let manifest = archive.manifest();
    let tables = manifest.tables.iter().map(|table| table.bytes);
    let becomes = tables
        .chain([manifest.files.bytes, manifest.plugins.bytes])
        .fold(0, u64::saturating_add);
    let stored = archive.stored();
    if becomes <= ANY_ARCHIVE.max(stored.saturating_mul(MOST_TIMES)) {
        return Ok(());
    }
    Err(Error::conflict(format!(
        "the backup has {stored} bytes and says it becomes {becomes}: hardly a site's own. Nothing \
         was changed. Add --any-size if you know where it comes from and have the space"
    )))
}

/// Put what `archive` holds into `site`, whose server must not be running.
///
/// The site must be empty (no accounts, content, files or audit records) unless
/// [`Options::replace`] is set. When this fails, the error says what state the site is in: the
/// one it was in, or, on MySQL and MariaDB once the tables are being written, one with empty
/// tables to restore into again.
pub async fn restore(
    site: &Site<'_>,
    archive: &mut Archive,
    options: &Options,
) -> Result<Restored> {
    let storages = corlith_kernel::media::plan(site.settings)?.storages()?;
    let plan = Plan::new(site, archive.manifest(), &storages, options)?;
    let replaced = !is_empty(site).await?;
    if replaced && !options.replace {
        return Err(Error::conflict(
            "the site is not empty: it has accounts, content, files, plugins or records of \
             what people did. Nothing was changed. Add --replace to put the backup in place of all of it",
        ));
    }
    if replaced && archive.manifest().sanitised && !options.sanitised {
        return Err(Error::conflict(
            "the backup is a copy without personal data: accounts, secrets and files that were not \
             public are not in it. Nothing was changed. Add --sanitised to put it in place of a \
             site that is in use all the same",
        ));
    }
    if !options.any_size {
        check_size(archive)?;
    }
    let ledger = plan.check(archive)?.on(site, archive.own_key())?;

    // From here on the site is neither the old one nor the new one: nothing to make a backup of.
    let _held = match lock::for_restore(site.settings) {
        Ok(Some(held)) => Some(held),
        Ok(None) => {
            return Err(Error::conflict(
                "a scheduled backup of this site is being written, or another restore runs. \
                 Nothing was changed. Stop the server first",
            ));
        }
        Err(error) => {
            // Then no scheduled backup can hold it either.
            tracing::warn!(%error, "scheduled backups are not kept from running meanwhile");
            None
        }
    };
    let mut work = Work {
        archive,
        storages: &storages,
        options,
        added: Vec::new(),
        ledger_head_passed_over: false,
    };
    let staged = match work.files_and_plugins(&site.settings.plugins.dir).await {
        Ok(staged) => staged,
        Err(error) => {
            let left = work.take_back().await;
            return Err(explained(error, "Nothing was changed.", &left));
        }
    };
    // Before the database: at no moment, should this be killed, is the ledger there and the key
    // that holds it back not.
    if let Ledger::KeyMade(_) = ledger
        && let Err(error) = replace_lost_ledger_key(&site.settings.plugins.dir)
    {
        let left = work.take_back().await;
        return Err(explained(error, "Nothing was changed.", &left));
    }
    // Whoever is signed in now is not when the accounts are others. Not in the transaction: the
    // table is that of another library, and nobody is worse off for signing in again.
    let written = match corlith_http::session::end_all(site.db).await {
        Ok(()) => plan.fill(site, &mut work).await,
        Err(error) => Err((error, State::AsItWas)),
    };
    let rows = match written {
        Ok(rows) => rows,
        // The rows may be there, and need the files; and the ledger among them, which only the
        // key holds back (seventy-first review BL1). Too much of either harms nobody. The plugins
        // are not put in place, since the rows may as well not be there: so the server stays off,
        // and this is the one moment to say all of it (seventy-fourth review BO1).
        Err((error, State::Unknown)) => {
            let key = if let Ledger::KeyMade(file) = &ledger {
                format!(
                    " A ledger key was made for this server and stays: {}.",
                    file.display()
                )
            } else {
                String::new()
            };
            let state = format!(
                "Whether the database was written is not known: the answer to the last step is \
                 missing. The backup's files are in the storage, its plugins are NOT in \
                 place.{key} Do not start the server, and stop it if it runs, until this has \
                 ended well: {}.",
                options.once_more()
            );
            return Err(explained(error, &state, &[]));
        }
        Err((error, state)) => {
            let mut left = work.take_back().await;
            if let Ledger::KeyMade(file) = &ledger
                && std::fs::remove_file(file).is_err()
            {
                left.push(file.display().to_string());
            }
            let state = if state == State::Emptied {
                format!(
                    "The database's tables were made anew and may be empty now (MySQL and MariaDB \
                     cannot take that back): {}.",
                    options.once_more()
                )
            } else {
                "The database is as it was, but everybody is signed out.".to_owned()
            };
            return Err(explained(error, &state, &left));
        }
    };

    // From here on the site is the restored one; what fails is said, not taken back.
    let mut restored = Restored {
        tables: work.archive.manifest().tables.len(),
        rows,
        files: work.archive.manifest().files.count,
        plugin_files: work.archive.manifest().plugins.count,
        replaced,
        ledger,
        ledger_head_passed_over: work.ledger_head_passed_over,
        unfinished: Vec::new(),
    };
    if options.replace
        && let Err(error) = work.replace_files().await
    {
        restored
            .unfinished
            .push(format!("not every file was replaced: {error}"));
    }
    for problem in staged.settle() {
        restored
            .unfinished
            .push(format!("not every plugin was put in its place: {problem}"));
    }
    Ok(restored)
}

/// The state a restore that failed left the database in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    AsItWas,
    /// Its tables were made anew and may be empty.
    Emptied,
    /// The commit was sent, and no answer came that says what became of it.
    Unknown,
}

#[cfg(test)]
tokio::task_local! {
    /// Set: the answer to the commit is lost.
    pub(crate) static ANSWER_LOST: ();
}

async fn commit(tx: Tx) -> Result<()> {
    let done = tx.commit().await;
    #[cfg(test)]
    if ANSWER_LOST.try_with(|()| ()).is_ok() {
        return Err(Error::storage("the connection was lost"));
    }
    done
}

/// `error`, with what it left behind.
fn explained(error: Error, state: &str, left: &[String]) -> Error {
    let mut text = format!("{error}. {state}");
    if !left.is_empty() {
        text.push_str(&format!(
            " These files were added and could not be removed: {}",
            left.join(", ")
        ));
    }
    match error {
        Error::Storage(_) => Error::storage(text),
        Error::Internal(_) => Error::internal(text),
        _ => Error::conflict(text),
    }
}

/// Whether nothing would be lost if everything in `site` went. Fails when what is there is not
/// this release's to take away.
async fn is_empty(site: &Site<'_>) -> Result<bool> {
    if site.applied().await?.is_none() {
        // No ledger of migrations: a table of one of our names is somebody else's.
        let there = site.db.table_names().await?;
        let ours = transfer::tables(site.migrations)?;
        if let Some(shape) = ours
            .iter()
            .find(|shape| there.iter().any(|n| n == shape.name))
        {
            return Err(Error::conflict(format!(
                "the database has a table {} that is not Corlith's: restore into a database of \
                 its own. Nothing was changed",
                shape.name
            )));
        }
    }
    if crate::in_use(site.db).await? {
        return Ok(false);
    }
    Ok(!plugins::any(&site.settings.plugins.dir)?)
}

/// What of an archive goes where, by this release's schema: never by names from the archive.
struct Plan<'a> {
    migrations: Vec<Migration>,
    shapes: Vec<TableShape>,
    storages: &'a StorageRegistry,
    options: &'a Options,
    dialect: Dialect,
}

impl<'a> Plan<'a> {
    fn new(
        site: &Site<'_>,
        manifest: &Manifest,
        storages: &'a StorageRegistry,
        options: &'a Options,
    ) -> Result<Self> {
        if let Some(name) = &options.files_to {
            storages.get(name)?;
        }
        let known = |provider: &str, name: &str| {
            site.migrations
                .iter()
                .any(|known| known.provider == provider && known.name == name)
        };
        if let Some(unknown) = manifest
            .migrations
            .iter()
            .find(|migration| !known(&migration.provider, &migration.name))
        {
            return Err(Error::conflict(format!(
                "the backup was made by Corlith {} and has the migration {}/{}, which this \
                 release does not know: use that release or a later one. Nothing was changed",
                manifest.corlith, unknown.provider, unknown.name
            )));
        }
        // In the order of this release, whatever the archive's is.
        let migrations: Vec<Migration> = site
            .migrations
            .iter()
            .filter(|migration| {
                manifest
                    .migrations
                    .iter()
                    .any(|one| one.provider == migration.provider && one.name == migration.name)
            })
            .copied()
            .collect();
        let shapes = transfer::tables(&migrations)
            .map_err(|_| damaged("the backup's migrations do not belong together"))?;
        let plan = Self {
            migrations,
            shapes,
            storages,
            options,
            dialect: site.db.dialect(),
        };
        plan.fits(manifest)?;
        Ok(plan)
    }

    fn shape(&self, name: &str) -> Result<&TableShape> {
        self.shapes
            .iter()
            .find(|shape| shape.name == name)
            .ok_or_else(|| damaged(format!("{name} is no table of the backup's own release")))
    }

    /// Whether the archive has exactly the tables, with exactly the columns, that its migrations
    /// make.
    fn fits(&self, manifest: &Manifest) -> Result<()> {
        for (place, entry) in manifest.tables.iter().enumerate() {
            let shape = self.shape(&entry.name)?;
            if manifest.tables[..place]
                .iter()
                .any(|e| e.name == entry.name)
            {
                return Err(damaged(format!("the table {} is there twice", entry.name)));
            }
            let same = |(entry, column): (&ColumnEntry, &corlith_db::schema::Column)| {
                entry.name == column.name && entry.ty == rows::type_name(column.ty)
            };
            if entry.columns.len() != shape.columns.len()
                || !entry.columns.iter().zip(&shape.columns).all(same)
            {
                return Err(damaged(format!(
                    "{} has other columns than this release gives it",
                    entry.name
                )));
            }
        }
        for shape in &self.shapes {
            let there = manifest.tables.iter().any(|entry| entry.name == shape.name)
                || manifest.left_out.iter().any(|name| name == shape.name);
            if !there {
                return Err(damaged(format!("the table {} is missing", shape.name)));
            }
        }
        Ok(())
    }

    /// Read the whole archive, and refuse whatever could not be written.
    fn check(&self, archive: &mut Archive) -> Result<Trust> {
        let encrypted = archive.encrypted();
        let mut trust = Trust::default();
        walk(archive, &mut |seen| match seen {
            Seen::Row(entry, row) => {
                let shape = self.shape(&entry.name)?;
                trust.row(shape, row);
                self.check_row(shape, row)
            }
            Seen::File(name) => self.place(name).map(drop),
            Seen::Plugin(path) if plugins::acceptable(path) => {
                trust.plugin_file(path);
                Ok(())
            }
            Seen::Plugin(path) => Err(damaged(format!("{path} is no file of a plugin"))),
        })
        .map_err(|error| {
            let state = if encrypted {
                "Nothing was changed."
            } else {
                "Nothing was changed. The backup is not encrypted, so anybody may have written it."
            };
            explained(error, state, &[])
        })?;
        Ok(trust)
    }

    fn check_row(&self, shape: &TableShape, row: &Row) -> Result<()> {
        for (cell, column) in row.iter().zip(&shape.columns) {
            let wrong = |why: &str| {
                Err(damaged(format!(
                    "a row of {}: {} {why}",
                    shape.name, column.name
                )))
            };
            let nul = self.dialect == Dialect::Postgres;
            match cell {
                Cell::Null if !column.nullable => return wrong("has no value"),
                Cell::Text(text) => {
                    if let Type::Text { max: Some(max) } = column.ty
                        && text.chars().count() > max as usize
                    {
                        return wrong("is too long");
                    }
                    if nul && text.contains('\0') {
                        return wrong("has a character PostgreSQL cannot keep (U+0000)");
                    }
                }
                Cell::Json(value) if nul && has_nul(value) => {
                    return wrong("has a character PostgreSQL cannot keep (U+0000)");
                }
                _ => {}
            }
        }
        if let Some((backend, _)) = tables::stored_object(shape, row)
            .map_err(|_| damaged(format!("a row of {} names an impossible file", shape.name)))?
        {
            self.storage(&backend)?;
        }
        Ok(())
    }

    fn storage(&self, backend: &str) -> Result<()> {
        if self.options.files_to.is_none() && self.storages.get(backend).is_err() {
            return Err(Error::conflict(format!(
                "the backup has files in the storage `{backend}`, which is not configured here: \
                 configure it, or give --files-to with the storage to put them in"
            )));
        }
        Ok(())
    }

    fn place(&self, name: &str) -> Result<StorageKey> {
        let (backend, key) = split(name)?;
        self.storage(backend)?;
        Ok(key)
    }

    /// Write the database. The error comes with the state it left it in.
    async fn fill(
        &self,
        site: &Site<'_>,
        work: &mut Work<'_>,
    ) -> std::result::Result<u64, (Error, State)> {
        let carried: Vec<TableShape> = self
            .shapes
            .iter()
            .filter(|shape| {
                tables::carried(shape.name)
                    && work
                        .archive
                        .manifest()
                        .tables
                        .iter()
                        .any(|entry| entry.name == shape.name)
            })
            .cloned()
            .collect();
        let failed = if site.db.replaces_atomically() {
            State::AsItWas
        } else {
            State::Emptied
        };
        let mut tx = site
            .db
            .begin_replacement(site.migrations, tables::UNDO, &self.migrations, &carried)
            .await
            .map_err(|error| (error, failed))?;
        let mut rows = 0;
        work.archive.rewind();
        loop {
            let filled = self.fill_next(work, &carried, &mut tx).await;
            match filled {
                Ok(Some(count)) => rows += count,
                Ok(None) => break,
                Err(error) => {
                    // What failed is the news; a transaction that is not committed is undone.
                    let _ = tx.rollback().await;
                    return Err((error, failed));
                }
            }
        }
        commit(tx).await.map_err(|error| (error, State::Unknown))?;
        Ok(rows)
    }

    /// Insert the rows of the next table; `None` when there is none.
    async fn fill_next(
        &self,
        work: &mut Work<'_>,
        carried: &[TableShape],
        tx: &mut Tx,
    ) -> Result<Option<u64>> {
        let archive = &mut *work.archive;
        let Some((Kind::Table, name)) = archive.next_part()? else {
            return Ok(None);
        };
        let Some(shape) = carried.iter().find(|shape| shape.name == name) else {
            // A table later releases no longer carry.
            archive.end_part()?;
            return Ok(Some(0));
        };
        let entry: TableEntry = archive
            .manifest()
            .tables
            .iter()
            .find(|entry| entry.name == name)
            .cloned()
            .ok_or_else(|| damaged("a table is not in the manifest"))?;
        let types = types(&entry)?;
        let change = Change::new(shape, self.options);
        let (mut batch, mut weight, mut count) = (Vec::new(), 0, 0);
        let mut buffer = Vec::new();
        while let Some(mut row) = rows::decode(archive, &types, &mut buffer)? {
            change.apply(&mut row);
            weight += buffer.len();
            count += 1;
            batch.push(row);
            if batch.len() >= BATCH_ROWS || weight >= BATCH_BYTES {
                tx.insert_rows(shape, std::mem::take(&mut batch)).await?;
                weight = 0;
            }
        }
        tx.insert_rows(shape, batch).await?;
        archive.end_part()?;
        Ok(Some(count))
    }
}

fn has_nul(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(text) => text.contains('\0'),
        serde_json::Value::Array(values) => values.iter().any(has_nul),
        serde_json::Value::Object(members) => members
            .iter()
            .any(|(name, value)| name.contains('\0') || has_nul(value)),
        _ => false,
    }
}

/// `<storage>/<key>`.
fn split(name: &str) -> Result<(&str, StorageKey)> {
    let impossible = || damaged(format!("{name} is no place of a file"));
    let (backend, key) = name.split_once('/').ok_or_else(impossible)?;
    Ok((backend, StorageKey::parse(key).map_err(|_| impossible())?))
}

/// What changes in the rows of one table on their way in.
struct Change {
    /// The columns to set where the first of the pair is as it says.
    storage: Option<(usize, String)>,
    revoked_at: Option<usize>,
    job: Option<tables::JobColumns>,
    request: Option<tables::RequestColumns>,
    now: Timestamp,
}

impl Change {
    fn new(shape: &TableShape, options: &Options) -> Self {
        let storage = options
            .files_to
            .clone()
            .filter(|_| tables::names_objects(shape.name))
            .and_then(|name| Some((shape.index_of("backend")?, name)));
        Self {
            storage,
            revoked_at: tables::token_revoked_at(shape).filter(|_| !options.keep_api_tokens),
            job: tables::JobColumns::of(shape).filter(|_| !options.keep_jobs),
            request: tables::RequestColumns::of(shape),
            now: Timestamp::now(),
        }
    }

    fn apply(&self, row: &mut Row) {
        if let Some((at, name)) = &self.storage {
            row[*at] = Cell::Text(name.clone());
        }
        if let Some(at) = self.revoked_at
            && row[at] == Cell::Null
        {
            row[at] = Cell::Timestamp(self.now);
        }
        if let Some(job) = &self.job {
            job.cancel(row, self.now);
        }
        if let Some(request) = &self.request {
            request.end(row, self.now);
        }
    }
}

/// The files and plugins of an archive on their way.
struct Work<'a> {
    archive: &'a mut Archive,
    storages: &'a StorageRegistry,
    options: &'a Options,
    /// For each file of the archive, in order, whether this restore added it.
    added: Vec<bool>,
    ledger_head_passed_over: bool,
}

impl Work<'_> {
    fn storage(&self, name: &str) -> Result<(&dyn Storage, StorageKey)> {
        let (backend, key) = split(name)?;
        let backend = self.options.files_to.as_deref().unwrap_or(backend);
        Ok((self.storages.get(backend)?.as_ref(), key))
    }

    /// Add the files that are not there, and lay the plugins ready in `dir`.
    async fn files_and_plugins(&mut self, dir: &std::path::Path) -> Result<plugins::Staged> {
        let staged = plugins::Staged::new(dir, self.archive.own_key())?;
        self.archive.rewind();
        while let Some((kind, name)) = self.archive.next_part()? {
            match kind {
                Kind::File => {
                    let storages = self.storages;
                    let (backend, key) = split(&name)?;
                    let backend = self.options.files_to.as_deref().unwrap_or(backend);
                    let storage = storages.get(backend)?;
                    let there = storage.exists(&key).await?;
                    if there && !self.options.replace {
                        let sha256 = digest_of(storage.as_ref(), &key).await?;
                        if self.archive.end_part()?.sha256 != sha256 {
                            return Err(Error::conflict(format!(
                                "the storage has another file at {name}"
                            )));
                        }
                    } else if there {
                        self.archive.end_part()?;
                    } else {
                        put(self.archive, storage.as_ref(), &key).await?;
                    }
                    self.added.push(!there);
                }
                Kind::Plugin => {
                    self.ledger_head_passed_over |=
                        name == LEDGER_HEAD_FILE && !self.archive.own_key();
                    staged.add(self.archive, &name)?;
                }
                Kind::Table | Kind::Manifest => {
                    self.archive.end_part()?;
                }
            }
        }
        Ok(staged)
    }

    /// Remove the files this restore added, and name those that could not be.
    async fn take_back(&mut self) -> Vec<String> {
        let mut left = Vec::new();
        let added = std::mem::take(&mut self.added);
        let mut added = added.into_iter();
        self.archive.rewind();
        // The archive was read to its end before: what fails here is the storage.
        while let Ok(Some((kind, name))) = self
            .archive
            .end_open()
            .and_then(|()| self.archive.next_part())
        {
            if kind != Kind::File {
                continue;
            }
            let Some(added) = added.next() else { break };
            if !added {
                continue;
            }
            let removed = match self.storage(&name) {
                Ok((storage, key)) => storage.delete(&key).await,
                Err(error) => Err(error),
            };
            if removed.is_err() {
                left.push(name);
            }
        }
        left
    }

    /// Replace the files that were there with other contents.
    async fn replace_files(&mut self) -> Result<()> {
        let mut added = std::mem::take(&mut self.added).into_iter();
        self.archive.rewind();
        loop {
            let at = self.archive.here();
            let Some((kind, name)) = self.archive.next_part()? else {
                return Ok(());
            };
            let sum = self.archive.end_part()?;
            if kind != Kind::File || added.next() == Some(true) {
                continue;
            }
            let (backend, key) = split(&name)?;
            let backend = self.options.files_to.as_deref().unwrap_or(backend);
            let storage = self.storages.get(backend)?;
            if digest_of(storage.as_ref(), &key).await? != sum.sha256 {
                self.archive.go_back(at);
                self.archive.next_part()?;
                put(self.archive, storage.as_ref(), &key).await?;
            }
        }
    }
}

/// The SHA-256 of what is stored at `key`.
async fn digest_of(storage: &dyn Storage, key: &StorageKey) -> Result<[u8; 32]> {
    let mut body = storage.get(key, None).await?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match body.read(&mut buffer).await.map_err(Error::storage)? {
            0 => return Ok(digest.finalize().into()),
            read => digest.update(&buffer[..read]),
        }
    }
}

/// Store the part `archive` is at under `key`. The storage gets an error instead of an end when
/// the part is not what it should be, and keeps nothing.
async fn put(archive: &mut Archive, storage: &dyn Storage, key: &StorageKey) -> Result<()> {
    let (mut sender, receiver) = futures::channel::mpsc::channel::<std::io::Result<Bytes>>(2);
    let body: ByteReader = Box::pin(StreamReader::new(receiver));
    let source = &mut *archive;
    let feed = async move {
        loop {
            let mut buffer = vec![0; 64 * 1024];
            let (piece, last) = match source.read(&mut buffer) {
                Ok(0) => return,
                Ok(read) => {
                    buffer.truncate(read);
                    (Ok(Bytes::from(buffer)), false)
                }
                Err(error) => (Err(error), true),
            };
            // A storage that stopped listening says why itself.
            if sender.send(piece).await.is_err() || last {
                return;
            }
        }
    };
    let ((), stored) = both(feed, storage.put(key, body)).await;
    stored?;
    archive.end_part().map(drop)
}
