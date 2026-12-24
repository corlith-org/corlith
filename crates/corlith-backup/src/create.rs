//! Writing an archive of a running site.

use std::io::{BufRead, BufReader, BufWriter, Seek, Write};
use std::path::Path;

use chrono::Utc;
use corlith_core::{Error, Result};
use corlith_db::transfer::{self, TableShape};
use corlith_media::{StorageKey, StorageRegistry};
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;

use crate::archive::{
    Adding, ArchiveWriter, ColumnEntry, Kind, Manifest, MigrationName, Sum, TableEntry,
};
use crate::seal::{FORMAT, Key};
use crate::{Site, both, plugins, rows, tables};

/// The most missing files a manifest names.
const MAX_MISSING: usize = 1000;

/// A backup that was made.
#[derive(Debug, Clone)]
pub struct Created {
    pub manifest: Manifest,
    /// [`crate::Archive::digest`].
    pub digest: String,
    /// How many migrations of this release the site does not have yet.
    pub pending: usize,
}

/// Write everything of `site` to `out`, a file that must not exist, encrypted with `key`.
///
/// The site may be in use: the database is read as of one moment. The files its rows name are
/// read after that. One added later is not in the backup, and neither is its row; one deleted
/// meanwhile is counted and named in the manifest as missing. Nothing in the site is changed,
/// and its migrations are left as they are.
pub async fn create(site: &Site<'_>, out: &Path, key: Option<&Key>) -> Result<Created> {
    let applied = site.applied().await?.ok_or_else(|| {
        Error::not_found("there is no Corlith site in this database: nothing to back up")
    })?;
    let shapes = transfer::tables(&applied)?;
    let storages = corlith_kernel::media::plan(site.settings)?.storages()?;
    let mut writer = ArchiveWriter::create(out, key)?;
    let there = site.db.table_names().await?;
    // Before the database: what it vouches for must be in the ledger that is read after it.
    let ledger_head = plugins::ledger_head(&site.settings.plugins.dir)?;

    let created = Utc::now();
    let mut entries = Vec::new();
    let mut left_out = Vec::new();
    let mut spool = Spool::new()?;
    let mut tx = site.db.begin_snapshot().await?;
    for shape in &shapes {
        if !tables::carried(shape.name) {
            left_out.push(shape.name.to_owned());
            continue;
        }
        writer.begin(Kind::Table, shape.name)?;
        let (sender, receiver) = mpsc::channel(2);
        let (read, written) = both(
            tx.stream_rows(shape, sender),
            write_rows(&mut writer, shape, receiver, &mut spool),
        )
        .await;
        // What stopped the writing also stopped the reading.
        let rows = written?;
        read?;
        entries.push(entry(shape, rows, &writer.end()?));
    }
    tx.rollback().await?;

    let mut files = Adding::default();
    let mut missing = Vec::new();
    let mut missing_files = 0;
    spool
        .each(async |backend, key| {
            let name = format!("{backend}/{key}");
            match write_file(&mut writer, &storages, backend, &key, &name).await? {
                Some(sum) => files.add(&name, &sum),
                None => {
                    missing_files += 1;
                    if missing.len() < MAX_MISSING {
                        missing.push(name);
                    }
                }
            }
            Ok(())
        })
        .await?;
    let packages = plugins::write(&mut writer, &site.settings.plugins.dir, ledger_head)?;

    let known = |name: &str| {
        shapes.iter().any(|shape| shape.name == name) || tables::is_beside_the_tables(name)
    };
    let manifest = Manifest {
        format: FORMAT,
        corlith: env!("CARGO_PKG_VERSION").to_owned(),
        created,
        sanitised: false,
        database: site.db.backend().name().to_owned(),
        migrations: applied
            .iter()
            .map(|migration| MigrationName {
                provider: migration.provider.to_owned(),
                name: migration.name.to_owned(),
            })
            .collect(),
        tables: entries,
        left_out,
        unknown_tables: there.into_iter().filter(|name| !known(name)).collect(),
        files: files.total(),
        missing_files,
        missing,
        plugins: packages,
        settings: settings_of(site),
    };
    let digest = writer.finish(&manifest, out)?;
    Ok(Created {
        manifest,
        digest,
        pending: site.migrations.len() - applied.len(),
    })
}

/// The manifest's entry of a table with `rows` rows.
pub(crate) fn entry(shape: &TableShape, rows: u64, sum: &Sum) -> TableEntry {
    TableEntry {
        name: shape.name.to_owned(),
        columns: shape
            .columns
            .iter()
            .map(|column| ColumnEntry {
                name: column.name.to_owned(),
                ty: rows::type_name(column.ty),
            })
            .collect(),
        rows,
        bytes: sum.bytes,
        sha256: hex::encode(sum.sha256),
    }
}

async fn write_rows(
    writer: &mut ArchiveWriter,
    shape: &TableShape,
    mut batches: mpsc::Receiver<Vec<transfer::Row>>,
    spool: &mut Spool,
) -> Result<u64> {
    let mut count = 0;
    let mut bytes = Vec::new();
    while let Some(batch) = batches.recv().await {
        for row in batch {
            if let Some((backend, key)) = tables::stored_object(shape, &row)? {
                spool.add(&backend, &key)?;
            }
            bytes.clear();
            if !rows::encode(&row, &mut bytes) {
                return Err(Error::storage(format!(
                    "a row of {} is too long, or holds too many values, for a backup",
                    shape.name
                )));
            }
            writer.write(&bytes)?;
            count += 1;
        }
    }
    Ok(count)
}

/// Write the object `key` of the storage `backend`; `None` when there is none.
async fn write_file(
    writer: &mut ArchiveWriter,
    storages: &StorageRegistry,
    backend: &str,
    key: &StorageKey,
    name: &str,
) -> Result<Option<Sum>> {
    // A storage taken out of the settings: its files are out of reach for the site too.
    let Ok(storage) = storages.get(backend) else {
        return Ok(None);
    };
    let mut body = match storage.get(key, None).await {
        Ok(body) => body,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    writer.begin(Kind::File, name)?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = body
            .read(&mut buffer)
            .await
            .map_err(|error| Error::storage(format!("{name}: {error}")))?;
        if read == 0 {
            return writer.end().map(Some);
        }
        writer.write(&buffer[..read])?;
    }
}

/// The settings worth knowing when another server is set up. Each is named here: none is a
/// secret, and an address with a password in it (of the database, say) is not among them.
fn settings_of(site: &Site<'_>) -> serde_json::Value {
    let settings = site.settings;
    let media = settings.media.to_value();
    serde_json::json!({
        "app.name": settings.app.name,
        "app.base_url": settings.app.base_url,
        "app.environment": settings.app.environment,
        "storage.files_dir": settings.storage.files_dir,
        "media.public_backend": media.get("public_backend"),
        "media.private_backend": media.get("private_backend"),
        "plugins.dir": settings.plugins.dir,
        "plugins.trusted_keys": settings.plugins.trusted_keys,
        "plugins.revoked_keys": settings.plugins.revoked_keys,
        "plugins.ledger_key is set": settings.plugins.ledger_key.is_some(),
    })
}

/// The files to read, kept in a file themselves: there may be more than memory should hold.
struct Spool(BufWriter<std::fs::File>);

impl Spool {
    fn new() -> Result<Self> {
        tempfile::tempfile()
            .map(|file| Self(BufWriter::new(file)))
            .map_err(Error::storage)
    }

    /// Neither a storage's name nor a key has a space or a line break in it.
    fn add(&mut self, backend: &str, key: &StorageKey) -> Result<()> {
        writeln!(self.0, "{backend} {}", key.as_str()).map_err(Error::storage)
    }

    async fn each(self, mut with: impl AsyncFnMut(&str, StorageKey) -> Result<()>) -> Result<()> {
        let mut file = self
            .0
            .into_inner()
            .map_err(|error| Error::storage(error.error()))?;
        file.rewind().map_err(Error::storage)?;
        for line in BufReader::new(file).lines() {
            let line = line.map_err(Error::storage)?;
            if let Some((backend, key)) = line.split_once(' ') {
                with(backend, StorageKey::parse(key)?).await?;
            }
        }
        Ok(())
    }
}
