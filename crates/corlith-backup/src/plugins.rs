//! The plugin directory in an archive: the packages of installed plugins, the keys revoked at
//! run time and the head of the ledger. Never the ledger's key, and not the compile cache.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use corlith_core::{Error, Identifier, Result};
use corlith_kernel::plugins::{LEDGER_HEAD_FILE, REVOCATION_FILE, mirrored_revocations};
use corlith_plugin::archive::check_segment;

use crate::archive::{Adding, Archive, ArchiveWriter, Kind, Sum, Together};
use crate::damaged;

/// An upgrade that waits for approval is kept beside the versions under this name.
const CANDIDATE: &str = ".candidate-";
/// The deepest path in a package.
const MAX_DEPTH: usize = 16;

fn failed(path: &Path) -> impl Fn(std::io::Error) -> Error + '_ {
    move |error| Error::storage(format!("{}: {error}", path.display()))
}

/// Whether `path` is one an archive may bring into the plugin directory: a file of a version of a
/// plugin, or one of the two the kernel keeps beside them.
pub(crate) fn acceptable(path: &str) -> bool {
    if path == LEDGER_HEAD_FILE || path == REVOCATION_FILE {
        return true;
    }
    let mut segments = path.split('/');
    let (Some(id), Some(version)) = (segments.next(), segments.next()) else {
        return false;
    };
    let version = version.strip_prefix(CANDIDATE).unwrap_or(version);
    let rest: Vec<_> = segments.collect();
    Identifier::new(id).is_ok()
        && check_segment(id).is_ok()
        && check_segment(version).is_ok()
        && (1..=MAX_DEPTH).contains(&rest.len())
        && rest.iter().all(|segment| check_segment(segment).is_ok())
}

/// The head of the ledger as last exported.
pub(crate) fn ledger_head(dir: &Path) -> Result<Option<Vec<u8>>> {
    let file = dir.join(LEDGER_HEAD_FILE);
    match std::fs::read(&file) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(&file)(error)),
    }
}

pub(crate) fn write(
    writer: &mut ArchiveWriter,
    dir: &Path,
    ledger_head: Option<Vec<u8>>,
) -> Result<Together> {
    let mut adding = Adding::default();
    let mut add = |writer: &mut ArchiveWriter, name: &str, mut body: &mut dyn Read| {
        writer.begin(Kind::Plugin, name)?;
        copy(&mut body, |bytes| writer.write(bytes))?;
        adding.add(name, &writer.end()?);
        Ok::<_, Error>(())
    };
    if let Some(head) = ledger_head {
        add(writer, LEDGER_HEAD_FILE, &mut head.as_slice())?;
    }
    let mut found = Vec::new();
    let revoked = dir.join(REVOCATION_FILE);
    if revoked.is_file() {
        found.push((REVOCATION_FILE.to_owned(), revoked));
    }
    for (id, plugin) in entries(dir)? {
        if Identifier::new(&id).is_ok() && is_dir(&plugin)? {
            for (version, package) in entries(&plugin)? {
                if is_dir(&package)? {
                    files_below(&format!("{id}/{version}"), &package, &mut found)?;
                }
            }
        }
    }
    for (name, path) in found {
        // Half-written packages and whatever else is hidden stay behind.
        if acceptable(&name) {
            let mut file = std::fs::File::open(&path).map_err(failed(&path))?;
            add(writer, &name, &mut file)?;
        }
    }
    Ok(adding.total())
}

/// Hand `to` everything `from` yields, a piece at a time.
pub(crate) fn copy(from: &mut dyn Read, mut to: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match from.read(&mut buffer).map_err(Error::storage)? {
            0 => return Ok(()),
            read => to(&buffer[..read])?,
        }
    }
}

/// What is in `dir`, by name; nothing when it is not there.
fn entries(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let read = match std::fs::read_dir(dir) {
        Ok(read) => read,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(failed(dir)(error)),
    };
    let mut entries = Vec::new();
    for entry in read {
        let entry = entry.map_err(failed(dir))?;
        if let Ok(name) = entry.file_name().into_string() {
            entries.push((name, entry.path()));
        }
    }
    entries.sort();
    Ok(entries)
}

/// Whether `path` is a directory, and no link to one.
fn is_dir(path: &Path) -> Result<bool> {
    let metadata = path.symlink_metadata().map_err(failed(path))?;
    Ok(metadata.is_dir())
}

/// Every file below `dir`; links are not followed.
fn files_below(name: &str, dir: &Path, found: &mut Vec<(String, PathBuf)>) -> Result<()> {
    for (entry, path) in entries(dir)? {
        let name = format!("{name}/{entry}");
        let metadata = path.symlink_metadata().map_err(failed(&path))?;
        if metadata.is_dir() {
            files_below(&name, &path, found)?;
        } else if metadata.is_file() {
            found.push((name, path));
        }
    }
    Ok(())
}

/// Installed plugins that are in `dir`.
fn installed(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut plugins = entries(dir)?;
    plugins.retain(|(name, _)| Identifier::new(name).is_ok());
    Ok(plugins)
}

/// Whether plugins are installed in `dir`.
pub(crate) fn any(dir: &Path) -> Result<bool> {
    Ok(!installed(dir)?.is_empty())
}

/// The plugins of an archive in a directory of their own inside the plugin directory, until
/// [`Self::settle`] puts them in their places. Dropped before that, they are gone.
#[derive(Debug)]
pub(crate) struct Staged {
    dir: PathBuf,
    new: tempfile::TempDir,
}

impl Staged {
    pub fn new(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).map_err(failed(dir))?;
        let new = tempfile::Builder::new()
            .prefix(".restore-")
            .tempdir_in(dir)
            .map_err(failed(dir))?;
        Ok(Self {
            dir: dir.to_owned(),
            new,
        })
    }

    /// Write the part `archive` is at, whose name is `path`.
    pub fn add(&self, archive: &mut Archive, path: &str) -> Result<Sum> {
        if !acceptable(path) {
            return Err(damaged(format!("{path} is no file of a plugin")));
        }
        let target = path
            .split('/')
            .fold(self.new.path().to_owned(), |to, segment| to.join(segment));
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(failed(parent))?;
        }
        let mut file = std::fs::File::create_new(&target).map_err(failed(&target))?;
        copy(archive, |bytes| {
            file.write_all(bytes).map_err(failed(&target))
        })?;
        file.sync_all().map_err(failed(&target))?;
        archive.end_part()
    }

    /// Put the plugins in place of those that are there. A key revoked here or there stays
    /// revoked.
    pub fn settle(self) -> Result<()> {
        let old = tempfile::Builder::new()
            .prefix(".replaced-")
            .tempdir_in(&self.dir)
            .map_err(failed(&self.dir))?;
        let new = self.new.path();
        for (id, path) in installed(&self.dir)? {
            std::fs::rename(&path, old.path().join(id)).map_err(failed(&path))?;
        }
        for (id, path) in installed(new)? {
            std::fs::rename(&path, self.dir.join(id)).map_err(failed(&path))?;
        }
        let head = self.dir.join(LEDGER_HEAD_FILE);
        if head.exists() {
            std::fs::remove_file(&head).map_err(failed(&head))?;
        }
        let new_head = new.join(LEDGER_HEAD_FILE);
        if new_head.exists() {
            std::fs::rename(&new_head, &head).map_err(failed(&head))?;
        }
        let revoked: BTreeSet<String> = mirrored_revocations(&self.dir)?.into_keys().collect();
        let mut lines = String::new();
        for (key, reason) in mirrored_revocations(new)? {
            if !revoked.contains(&key) {
                lines.push_str(&format!("{key}\t{reason}\n"));
            }
        }
        if !lines.is_empty() {
            let path = self.dir.join(REVOCATION_FILE);
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(failed(&path))?;
            file.write_all(lines.as_bytes())
                .and_then(|()| file.sync_all())
                .map_err(failed(&path))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_of_plugins_come_into_the_directory() {
        for good in [
            "events/1.2.3/plugin.wasm",
            "events/1.2.3/assets/icons/one.svg",
            "events/.candidate-1.3.0-00ff00ff00ff00ff/plugin.toml",
            ".ledger-head",
            ".revoked-keys",
        ] {
            assert!(acceptable(good), "{good}");
        }
        for bad in [
            "",
            "events",
            "events/1.2.3",
            "events/1.2.3/",
            "events/../../etc/passwd",
            "events/1.2.3/../../../x",
            "../events/1.2.3/x",
            "/events/1.2.3/x",
            "C:/events/1.2.3/x",
            "events/1.2.3/a\\b",
            "events/1.2.3/nul.txt",
            "events/1.2.3/.hidden",
            "events/.staging-1/x",
            ".ledger-key",
            ".cache/x/y",
            ".cache/x",
        ] {
            assert!(!acceptable(bad), "{bad}");
        }
    }
}
