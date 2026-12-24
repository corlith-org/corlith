//! A copy of an archive without personal data. What becomes of each column stands in
//! [`crate::tables`]; here is how it is done.

use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

use corlith_auth::PasswordHashing;
use corlith_core::{ACCOUNT_CARD, Error, Result};
use corlith_db::schema::{Migration, Type};
use corlith_db::transfer::{self, Cell, Row, TableShape};
use corlith_kernel::plugins::{LEDGER_HEAD_FILE, REVOCATION_FILE};
use uuid::Uuid;

use crate::archive::{Adding, Archive, ArchiveWriter, Kind, Manifest};
use crate::create::entry;
use crate::mail::Addresses;
use crate::plugins::copy;
use crate::seal::Key;
use crate::tables::{self, Treat};
use crate::verify::{Seen, types, walk};
use crate::{damaged, rows};

/// The most that is read of the list of revoked keys.
const MAX_REVOCATIONS: u64 = 16 * 1024 * 1024;

/// A copy that was made.
#[derive(Debug, Clone)]
pub struct Sanitised {
    pub manifest: Manifest,
    /// [`Archive::digest`] of the copy.
    pub digest: String,
    /// Tables nobody classified: emptied, whatever they hold.
    pub unclassified: Vec<String>,
}

/// Write a copy of `archive` without personal data to `out`, a file that must not exist,
/// encrypted with `key`. `migrations` are those of this release, which must know the backup's.
///
/// The head of the plugins' ledger comes into the copy only if [`Archive::own_key`] says that it
/// may be believed: the copy may be written with the site's own key, which would then vouch for
/// whatever a foreign archive says (seventieth review BK1).
pub async fn sanitise(
    archive: &mut Archive,
    migrations: &[Migration],
    out: &Path,
    key: Option<&Key>,
) -> Result<Sanitised> {
    let manifest = archive.manifest().clone();
    let shapes = shapes(&manifest, migrations)?;
    let gone = Gone::find(archive)?;
    let password = PasswordHashing::default()
        .hash(&hex::encode(rand::random::<[u8; 32]>()))
        .await?;
    let cleaner = Cleaner {
        addresses: Addresses::new(),
        password,
        gone,
    };

    let mut writer = ArchiveWriter::create(out, key)?;
    let mut entries = Vec::new();
    let mut unclassified = Vec::new();
    let (mut files, mut plugins) = (Adding::default(), Adding::default());
    let (mut buffer, mut bytes) = (Vec::new(), Vec::new());
    archive.rewind();
    while let Some((kind, name)) = archive.next_part()? {
        match kind {
            Kind::Table => {
                let (shape, types) = shapes
                    .iter()
                    .find(|(shape, _)| shape.name == name)
                    .ok_or_else(|| damaged(format!("{name} is not in the manifest")))?;
                let columns = match tables::copied(shape.name) {
                    Some(columns) => columns,
                    None => {
                        unclassified.push(name.clone());
                        None
                    }
                };
                writer.begin(Kind::Table, &name)?;
                let mut count = 0;
                while let Some(mut row) = rows::decode(archive, types, &mut buffer)? {
                    let Some(columns) = columns else { continue };
                    if !cleaner.clean(shape, columns, &mut row) {
                        continue;
                    }
                    bytes.clear();
                    rows::encode_of(shape, &row, &mut bytes)?;
                    writer.write(&bytes)?;
                    count += 1;
                }
                entries.push(entry(shape, count, &writer.end()?));
            }
            Kind::File if !cleaner.gone.kept.contains(&name) => {}
            Kind::Plugin if name == LEDGER_HEAD_FILE && !archive.own_key() => {}
            Kind::Plugin if name == REVOCATION_FILE => {
                // Each key has a reason somebody wrote.
                let mut text = String::new();
                archive
                    .by_ref()
                    .take(MAX_REVOCATIONS)
                    .read_to_string(&mut text)
                    .map_err(|error| damaged(error.to_string()))?;
                let text = cleaner.addresses.replaced(&text).unwrap_or(text);
                writer.begin(kind, &name)?;
                writer.write(text.as_bytes())?;
                plugins.add(&name, &writer.end()?);
            }
            Kind::File | Kind::Plugin => {
                writer.begin(kind, &name)?;
                copy(archive, |bytes| writer.write(bytes))?;
                let sum = writer.end()?;
                if kind == Kind::File {
                    files.add(&name, &sum);
                } else {
                    plugins.add(&name, &sum);
                }
            }
            Kind::Manifest => return Err(damaged("there is more than one manifest")),
        }
        archive.end_part()?;
    }
    let manifest = Manifest {
        sanitised: true,
        corlith: env!("CARGO_PKG_VERSION").to_owned(),
        tables: entries,
        files: files.total(),
        plugins: plugins.total(),
        // Both may name people: tables of the operator's own, and what a file is called.
        unknown_tables: Vec::new(),
        missing: Vec::new(),
        missing_files: 0,
        settings: serde_json::Value::Null,
        ..manifest
    };
    let digest = writer.finish(&manifest, out)?;
    Ok(Sanitised {
        manifest,
        digest,
        unclassified,
    })
}

/// The tables of the archive as this release knows them, and the types of their columns.
fn shapes(manifest: &Manifest, migrations: &[Migration]) -> Result<Vec<(TableShape, Vec<Type>)>> {
    let applied: Vec<Migration> = migrations
        .iter()
        .filter(|migration| {
            manifest
                .migrations
                .iter()
                .any(|one| one.provider == migration.provider && one.name == migration.name)
        })
        .copied()
        .collect();
    let known = transfer::tables(&applied)?;
    manifest
        .tables
        .iter()
        .map(|entry| {
            let shape = known
                .iter()
                .find(|shape| shape.name == entry.name)
                .filter(|shape| {
                    shape.columns.len() == entry.columns.len()
                        && shape
                            .columns
                            .iter()
                            .zip(&entry.columns)
                            .all(|(ours, theirs)| {
                                ours.name == theirs.name && rows::type_name(ours.ty) == theirs.ty
                            })
                })
                .ok_or_else(|| {
                    Error::conflict(format!(
                        "this release does not know the table {} as the backup has it: use the \
                         release that made the backup ({}) or a later one",
                        entry.name, manifest.corlith
                    ))
                })?;
            Ok((shape.clone(), types(entry)?))
        })
        .collect()
}

/// What does not come into the copy at all.
struct Gone {
    /// Account cards, and files that are not public or that no content uses. Every row naming
    /// one of them goes with it.
    ids: HashSet<Uuid>,
    /// The files whose bytes are copied, by the names of their parts.
    kept: HashSet<String>,
}

impl Gone {
    /// Read `archive` to its end, checking all of it.
    fn find(archive: &mut Archive) -> Result<Self> {
        let mut cards = HashSet::new();
        let mut files = Vec::new();
        let mut used = HashSet::new();
        walk(archive, &mut |seen| {
            let Seen::Row(entry, row) = seen else {
                return Ok(());
            };
            let cell = |name: &str| {
                let at = entry
                    .columns
                    .iter()
                    .position(|column| column.name == name)?;
                row.get(at)
            };
            let id = |name: &str| match cell(name) {
                Some(Cell::Uuid(id)) => Some(*id),
                _ => None,
            };
            let is = |name: &str, value: &str| matches!(cell(name), Some(Cell::Text(text)) if text == value);
            match entry.name.as_str() {
                "entities" if is("entity_type", ACCOUNT_CARD) => cards.extend(id("id")),
                "files" => {
                    let public = is("visibility", "public") && is("status", "permanent");
                    if let (Some(id), Some(Cell::Text(backend)), Some(Cell::Text(key))) =
                        (id("id"), cell("backend"), cell("storage_key"))
                    {
                        files.push((id, public.then(|| format!("{backend}/{key}"))));
                    }
                }
                "file_references" => {
                    // By content or by the site's configuration (a logo), not by a package.
                    let by_site = matches!(
                        cell("entity_type"),
                        Some(Cell::Text(holder)) if !holder.starts_with('~') || holder == "~config"
                    );
                    if by_site && !is("entity_type", ACCOUNT_CARD) {
                        used.extend(id("file_id"));
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
        let mut gone = Self {
            ids: cards,
            kept: HashSet::new(),
        };
        for (id, name) in files {
            match name.filter(|_| used.contains(&id)) {
                Some(name) => {
                    gone.kept.insert(name);
                }
                None => {
                    gone.ids.insert(id);
                }
            }
        }
        Ok(gone)
    }
}

struct Cleaner {
    addresses: Addresses,
    /// The hash of a password nobody was told.
    password: String,
    gone: Gone,
}

impl Cleaner {
    /// Clean `row`; false when it does not come into the copy.
    fn clean(&self, shape: &TableShape, columns: &[(&str, Treat)], row: &mut Row) -> bool {
        let named = |cell: &Cell| matches!(cell, Cell::Uuid(id) if self.gone.ids.contains(id));
        if row.iter().any(named) || !tables::kept_row(shape, row) {
            return false;
        }
        let id = match row.first() {
            Some(Cell::Uuid(id)) => *id,
            _ => Uuid::nil(),
        };
        for (cell, column) in row.iter_mut().zip(&shape.columns) {
            let treat = columns.iter().find(|(name, _)| *name == column.name);
            match treat.map_or(Treat::Blank, |(_, treat)| *treat) {
                Treat::Keep => {}
                Treat::Addresses => self.addresses.replace(cell),
                Treat::Blank => *cell = blank(column.ty, column.nullable),
                Treat::AccountName => *cell = Cell::Text(format!("user-{}", id.simple())),
                Treat::AgentName => *cell = Cell::Text(format!("agent-{}", id.simple())),
                Treat::AccountAddress => {
                    *cell = Cell::Text(format!("user-{}@example.invalid", id.simple()));
                }
                Treat::Password => *cell = Cell::Text(self.password.clone()),
            }
            // Another address may be longer than the one it stands for.
            if let (Cell::Text(text), Type::Text { max: Some(max) }) = (&mut *cell, column.ty)
                && let Some((end, _)) = text.char_indices().nth(max as usize)
            {
                text.truncate(end);
            }
        }
        true
    }
}

/// No value, as far as the column can be without one.
fn blank(ty: Type, nullable: bool) -> Cell {
    if nullable {
        return Cell::Null;
    }
    match ty {
        Type::Uuid => Cell::Uuid(Uuid::nil()),
        Type::Text { .. } => Cell::Text(String::new()),
        Type::Bool => Cell::Bool(false),
        Type::Int => Cell::Int(0),
        Type::BigInt => Cell::BigInt(0),
        Type::Json => Cell::Json(serde_json::Value::Object(serde_json::Map::new())),
        Type::Timestamp => Cell::Timestamp(corlith_db::Timestamp::saturating(
            chrono::DateTime::UNIX_EPOCH,
        )),
    }
}
