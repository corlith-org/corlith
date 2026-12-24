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

/// Where a restore lays the plugins of the archive ready, and where it puts those it replaces.
const STAGED: &str = ".restore-";
const REPLACED: &str = ".replaced-";

/// Remove what a restore that was killed, or that could not finish, left in `dir`. What cannot be
/// removed harms nothing and stops no restore.
fn remove_left_over(dir: &Path) -> Result<()> {
    for (name, path) in entries(dir)? {
        if (name.starts_with(STAGED) || name.starts_with(REPLACED))
            && is_dir(&path)?
            && let Err(error) = std::fs::remove_dir_all(&path)
        {
            tracing::warn!(%error, path = %path.display(), "left over from an earlier restore");
        }
    }
    Ok(())
}

/// The plugins of an archive in a directory of their own inside the plugin directory, until
/// [`Self::settle`] puts them in their places. Dropped before that, they are gone.
#[derive(Debug)]
pub(crate) struct Staged {
    dir: PathBuf,
    new: tempfile::TempDir,
    /// Whether the archive may bring the head of the ledger ([`crate::Options::own_key`]).
    takes_head: bool,
}

impl Staged {
    pub fn new(dir: &Path, takes_head: bool) -> Result<Self> {
        std::fs::create_dir_all(dir).map_err(failed(dir))?;
        remove_left_over(dir)?;
        let new = tempfile::Builder::new()
            .prefix(STAGED)
            .tempdir_in(dir)
            .map_err(failed(dir))?;
        Ok(Self {
            dir: dir.to_owned(),
            new,
            takes_head,
        })
    }

    /// Write the part `archive` is at, whose name is `path`. The head of the ledger is passed over
    /// where it may not come from this archive: it is what a ledger in the database is held
    /// against, so it must not come from whoever may have written that ledger (sixty-ninth review
    /// BJ1).
    pub fn add(&self, archive: &mut Archive, path: &str) -> Result<Sum> {
        if !acceptable(path) {
            return Err(damaged(format!("{path} is no file of a plugin")));
        }
        if path == LEDGER_HEAD_FILE && !self.takes_head {
            return archive.end_part();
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
    /// revoked. What fails is returned and stops nothing else; the plugins that did not get to
    /// their places, old and new, are then kept beside them, and said where.
    pub fn settle(self) -> Vec<String> {
        let old = tempfile::Builder::new()
            .prefix(REPLACED)
            .tempdir_in(&self.dir)
            .map_err(failed(&self.dir));
        match old {
            Ok(old) => self.settle_beside(old),
            Err(error) => {
                let new = self.new.keep();
                vec![format!(
                    "{error}. The plugins of the backup are in {}",
                    new.display()
                )]
            }
        }
    }

    /// [`Self::settle`], with the plugins replaced put into `old`.
    fn settle_beside(self, old: tempfile::TempDir) -> Vec<String> {
        let new = self.new.path();
        let mut problems = Vec::new();
        for (from, to) in [(self.dir.as_path(), old.path()), (new, self.dir.as_path())] {
            let moved = installed(from).map(|plugins| {
                for (id, path) in plugins {
                    if let Err(error) = std::fs::rename(&path, to.join(id)) {
                        problems.push(failed(&path)(error).to_string());
                    }
                }
            });
            problems.extend(moved.err().map(|error| error.to_string()));
        }
        for done in [self.settle_head(), self.settle_revocations()] {
            problems.extend(done.err().map(|error| error.to_string()));
        }
        if !problems.is_empty() {
            let (old, new) = (old.keep(), self.new.keep());
            problems.push(format!(
                "until the next restore, the plugins that were replaced are in {}, and those of \
                 the backup that are not in their places in {}",
                old.display(),
                new.display()
            ));
        }
        problems
    }

    fn settle_head(&self) -> Result<()> {
        let head = self.dir.join(LEDGER_HEAD_FILE);
        if head.exists() {
            std::fs::remove_file(&head).map_err(failed(&head))?;
        }
        let new = self.new.path().join(LEDGER_HEAD_FILE);
        if new.exists() {
            std::fs::rename(&new, &head).map_err(failed(&head))?;
        }
        Ok(())
    }

    fn settle_revocations(&self) -> Result<()> {
        let revoked: BTreeSet<String> = mirrored_revocations(&self.dir)?.into_keys().collect();
        let mut lines = String::new();
        for (key, reason) in mirrored_revocations(self.new.path())? {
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

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("made");
        std::fs::write(path, text).expect("written");
    }

    /// The directories in `dir` whose names begin with `prefix`.
    fn hidden(dir: &Path, prefix: &str) -> Vec<PathBuf> {
        let mut found = entries(dir).expect("reads");
        found.retain(|(name, _)| name.starts_with(prefix));
        found.into_iter().map(|(_, path)| path).collect()
    }

    /// Sixty-ninth review BJ5: a plugin that cannot be moved stops no other one, and neither what
    /// was replaced nor what was to come is lost. The next restore clears it away.
    #[test]
    fn a_plugin_that_cannot_be_moved_costs_none() {
        let dir = tempfile::tempdir().expect("dir");
        let dir = dir.path();
        // What a restore that was killed left, and files that only look like it.
        write(&dir.join(".restore-1/events/1.0.0/a"), "left");
        write(&dir.join(".replaced-1/events/1.0.0/a"), "left");
        write(&dir.join(".replaced-file"), "a file");
        write(&dir.join("events/1.0.0/a"), "old");
        write(&dir.join("members/1.0.0/a"), "old");
        write(&dir.join(".cache/x"), "cache");
        let staged = Staged::new(dir, true).expect("stages");
        assert_eq!(hidden(dir, REPLACED), [dir.join(".replaced-file")]);
        let new = staged.new.path().to_owned();
        assert_eq!(hidden(dir, STAGED), std::slice::from_ref(&new));
        write(&new.join("events/2.0.0/a"), "new");
        write(&new.join("members/2.0.0/a"), "new");
        write(
            &new.join(REVOCATION_FILE),
            &format!("{}\told\n", "a".repeat(64)),
        );

        // Something stands where the old `events` is to go.
        let old = tempfile::Builder::new()
            .prefix(REPLACED)
            .tempdir_in(dir)
            .expect("made");
        write(&old.path().join("events/in/the/way"), "x");
        let beside = old.path().to_owned();
        let problems = staged.settle_beside(old);
        let said = problems.join("\n");
        for path in [&dir.join("events"), &beside, &new] {
            assert!(said.contains(&path.display().to_string()), "{said}");
        }
        let read = |path: PathBuf| std::fs::read_to_string(path).expect("there");
        assert_eq!(read(dir.join("events/1.0.0/a")), "old");
        assert_eq!(read(new.join("events/2.0.0/a")), "new");
        assert_eq!(read(dir.join("members/2.0.0/a")), "new");
        assert_eq!(read(beside.join("members/1.0.0/a")), "old");
        assert!(read(dir.join(REVOCATION_FILE)).contains("aaaa"));

        // The next one clears it away, and leaves nothing when all went well.
        let staged = Staged::new(dir, true).expect("stages");
        assert!(!beside.exists() && !new.exists());
        write(&staged.new.path().join("events/2.0.0/a"), "new");
        assert_eq!(staged.settle(), Vec::<String>::new());
        assert_eq!(read(dir.join("events/2.0.0/a")), "new");
        assert!(!dir.join("events/1.0.0").exists() && !dir.join("members").exists());
        assert!(hidden(dir, STAGED).is_empty());
        assert_eq!(hidden(dir, REPLACED), [dir.join(".replaced-file")]);
        assert!(dir.join(".cache/x").exists());
    }
}
