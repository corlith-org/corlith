//! Reading an archive from its first part to its last, and comparing all of it.

use corlith_core::Result;
use corlith_db::schema::Type;
use corlith_db::transfer::Row;

use crate::archive::{Adding, Archive, Kind, TableEntry};
use crate::{damaged, rows};

/// Something of an archive, as it comes.
pub(crate) enum Seen<'a> {
    /// A row of the table.
    Row(&'a TableEntry, &'a Row),
    /// A file, by its name.
    File(&'a str),
    /// A file of the plugin directory, by its path.
    Plugin(&'a str),
}

/// The types of a table's columns.
pub(crate) fn types(entry: &TableEntry) -> Result<Vec<Type>> {
    entry
        .columns
        .iter()
        .map(|column| rows::type_named(&column.ty))
        .collect::<Option<_>>()
        .ok_or_else(|| damaged(format!("{} has a column of no known type", entry.name)))
}

/// Read all of `archive`: every chunk is proved, every part has the length and digest its end
/// says, every row is one of its table, and all of it adds up to the manifest.
pub fn verify(archive: &mut Archive) -> Result<()> {
    walk(archive, &mut |_| Ok(()))
}

/// [`verify`], showing `see` everything that is read.
pub(crate) fn walk(
    archive: &mut Archive,
    see: &mut dyn FnMut(Seen<'_>) -> Result<()>,
) -> Result<()> {
    let manifest = archive.manifest().clone();
    let mut tables = manifest.tables.iter();
    let (mut files, mut plugins) = (Adding::default(), Adding::default());
    let mut before = Kind::Table;
    let mut buffer = Vec::new();
    archive.rewind();
    while let Some((kind, name)) = archive.next_part()? {
        if kind < before {
            return Err(damaged("the parts are not in their order"));
        }
        before = kind;
        match kind {
            Kind::Table => {
                let entry = tables
                    .next()
                    .filter(|entry| entry.name == name)
                    .ok_or_else(|| damaged(format!("the table {name} is not in the manifest")))?;
                let types = types(entry)?;
                let mut count = 0;
                while let Some(row) = rows::decode(archive, &types, &mut buffer)? {
                    count += 1;
                    see(Seen::Row(entry, &row))?;
                }
                let sum = archive.end_part()?;
                if (count, sum.bytes, hex::encode(sum.sha256))
                    != (entry.rows, entry.bytes, entry.sha256.clone())
                {
                    return Err(damaged(format!("{name} is not what the manifest says")));
                }
            }
            Kind::File => {
                see(Seen::File(&name))?;
                files.add(&name, &archive.end_part()?);
            }
            Kind::Plugin => {
                see(Seen::Plugin(&name))?;
                plugins.add(&name, &archive.end_part()?);
            }
            Kind::Manifest => return Err(damaged("there is more than one manifest")),
        }
    }
    if let Some(entry) = tables.next() {
        return Err(damaged(format!("the table {} is not there", entry.name)));
    }
    if files.total() != manifest.files || plugins.total() != manifest.plugins {
        return Err(damaged("the files are not those the manifest counts"));
    }
    archive.rewind();
    Ok(())
}
