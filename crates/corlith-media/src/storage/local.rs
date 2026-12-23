//! Files on the local filesystem, under one root directory.
//!
//! * Paths come only from [`StorageKey`]s (generated ids, never user-supplied names), one
//!   path component per validated segment, so no key can name a place outside the root.
//! * A link someone put in the store is not followed out of it. A write checks the root, then
//!   each directory before it makes the next one below it; `<root>/.tmp` must be a directory
//!   itself, never a link, for a write and for the sweep alike; a file is read or written only
//!   once the opened file is found to be the one its path leads to inside the root; and what a
//!   write relied on is checked again after its body was received, before the rename.
//! * What remains: the standard library opens, renames and removes by path, not below a held
//!   directory, so whoever can change the root's directories while an operation runs can still
//!   swap one for a link between the last check and the call after it. The call then lands
//!   outside the root: a directory or an empty temporary file made, a directory's mode set, a
//!   finished file moved, a file of a stored object's name (or an old `*.part`) removed, a
//!   file's size and time read. An outside file's contents are read only if the directory is
//!   swapped back and forth around the comparison too. A second name (a hard link) of an
//!   outside file is not told from a file of the store. Let no one but the server write to
//!   the root.
//! * Writes go to a temporary file in `<root>/.tmp`, are flushed to disk, then renamed into
//!   place: readers never see a partial file.
//! * On Unix files are created `0640` and the directories below the root `0750` (the root itself,
//!   when it is missing, as the process makes any): never executable. A write also sets the mode of
//!   the directory it writes to and of `<root>/.tmp`, so that those an earlier version made are
//!   closed as well; a directory above an object's own that such a version made (`files`,
//!   `renditions` and what is between) keeps its mode, and shows the names below it at most. Put
//!   the root outside any directory a web server serves.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use tokio::fs;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::{ByteRange, ByteReader, ObjectMeta, Storage};
use crate::key::StorageKey;

const TEMP_DIR: &str = ".tmp";

/// See the [module docs](self).
#[derive(Debug, Clone)]
pub struct LocalStorage {
    root: PathBuf,
    /// Whether this store has said that it cannot set the mode of its temporary directory.
    warned: Arc<AtomicBool>,
}

fn outside() -> std::io::Error {
    std::io::Error::other("a storage path resolves outside the root")
}

fn io(error: std::io::Error) -> Error {
    if error.kind() == std::io::ErrorKind::NotFound {
        Error::not_found("file")
    } else {
        Error::storage(format!("file storage: {error}"))
    }
}

impl LocalStorage {
    /// Use `root` (created if missing).
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref();
        std::fs::create_dir_all(root).map_err(io)?;
        let temp = root.join(TEMP_DIR);
        if let Err(error) = make_dir(&temp)
            && !temp.is_dir()
        {
            return Err(io(error));
        }
        let root = root.canonicalize().map_err(io)?;
        Ok(Self {
            root,
            warned: Arc::default(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Say that the mode of `temp`, the temporary directory, could not be set: once for the store,
    /// since every write would find the same (sixtieth review BA5).
    fn warn_of_mode(&self, temp: &Path, error: &Error) {
        if !self.warned.swap(true, Ordering::Relaxed) {
            tracing::warn!(%error, directory = %temp.display(), "the mode of the directory of temporary files is not 0750 and could not be set: the server should own the files directory");
        }
    }

    fn path(&self, key: &StorageKey) -> PathBuf {
        key.path_below(&self.root)
    }

    /// `path` with its links resolved, refused when that is outside the root.
    async fn inside(&self, path: &Path) -> std::io::Result<PathBuf> {
        let real = fs::canonicalize(path).await?;
        if real.starts_with(&self.root) {
            Ok(real)
        } else {
            Err(outside())
        }
    }

    /// Refuse `file`, opened at `path`, unless it is the file `path` leads to inside the root,
    /// links resolved: compared as files, so what was opened is what was checked (forty-ninth
    /// review AP2).
    async fn check_opened(&self, file: &fs::File, path: &Path) -> std::io::Result<()> {
        let opened = file.try_clone().await?.into_std().await;
        let (root, path) = (self.root.clone(), path.to_owned());
        let same = tokio::task::spawn_blocking(move || {
            let real = path.canonicalize()?;
            Ok::<_, std::io::Error>(
                real.starts_with(&root)
                    && same_file::Handle::from_file(opened)? == same_file::Handle::from_path(real)?,
            )
        })
        .await
        .map_err(std::io::Error::other)??;
        if same { Ok(()) } else { Err(outside()) }
    }

    /// The directory of temporary files, refused unless it is a directory of the root itself: a
    /// link, wherever it leads, would have writes made and old files removed there (forty-ninth
    /// review AP1).
    async fn temp_dir(&self) -> std::io::Result<PathBuf> {
        let dir = self.root.join(TEMP_DIR);
        if !fs::symlink_metadata(&dir).await?.is_dir() {
            return Err(std::io::Error::other(
                "the directory of temporary files is not a directory",
            ));
        }
        self.inside(&dir).await?;
        Ok(dir)
    }

    /// Remove the temporary file `temp` of a write that failed, if its directory is still the
    /// store's own.
    async fn discard(&self, temp: &Path) {
        if self.temp_dir().await.is_ok() {
            let _ = fs::remove_file(temp).await;
        }
    }

    /// Create the parent directories of `path`, one at a time from the root: each, the root
    /// first, is checked to be inside the root, links resolved, before anything is created in it.
    async fn parent_inside(&self, path: &Path) -> Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| Error::internal("a storage path has no parent"))?;
        let below = parent
            .strip_prefix(&self.root)
            .map_err(|_| Error::internal("a storage path is not below the root"))?;
        let mut at = self.root.clone();
        self.inside(&at).await.map_err(io)?;
        for segment in below.components() {
            at.push(segment);
            ensure_dir(at.clone()).await?;
            self.inside(&at).await.map_err(io)?;
        }
        restrict(parent, 0o750).await
    }
}

/// Make directory `path`, on Unix `0750` from the start (fifty-second review AS8).
fn make_dir(path: &Path) -> std::io::Result<()> {
    #[allow(unused_mut)] // changed on Unix only
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o750);
    builder.create(path)
}

/// Create the temporary file `path`, on Unix `0640` from the start: nobody else can open it
/// before its mode is set (fifty-fifth review AV4).
async fn create_temp(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o640);
    options.open(path).await
}

/// [`make_dir`], unless there is something at `path` already.
async fn ensure_dir(path: PathBuf) -> Result<()> {
    let made = tokio::task::spawn_blocking(move || make_dir(&path))
        .await
        .map_err(std::io::Error::other)
        .and_then(|made| made);
    match made {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => Err(io(error)),
        _ => Ok(()),
    }
}

/// Give `path` this mode. One that has it is left alone (fifty-eighth review AY4). Only its owner
/// may set it, and `0750` lets only the owner write: so a process that may write to a directory of
/// another user always fails here (sixtieth review BA5). The server must own the store.
#[cfg(unix)]
async fn restrict(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let present = fs::metadata(path).await.map_err(io)?.permissions().mode();
    if present & 0o777 == mode {
        return Ok(());
    }
    fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .await
        .map_err(io)
}

#[cfg(not(unix))]
async fn restrict(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}

fn modified(meta: &std::fs::Metadata) -> Option<DateTime<Utc>> {
    meta.modified().ok().map(DateTime::<Utc>::from)
}

#[async_trait]
impl Storage for LocalStorage {
    async fn put(&self, key: &StorageKey, mut body: ByteReader) -> Result<ObjectMeta> {
        let target = self.path(key);
        self.parent_inside(&target).await?;
        // Made again when it is gone (a root restored without it): its absence is not the
        // file's (fiftieth review AQ14).
        ensure_dir(self.root.join(TEMP_DIR)).await?;
        let temp = self.temp_dir().await.map_err(io)?;
        // One an earlier version made has the mode of its process (fifty-fifth review AV4).
        // Refused where this process does not own it, which is no reason to refuse the write: the
        // file in it is closed to others from the start (fifty-eighth review AY4).
        if let Err(error) = restrict(&temp, 0o750).await {
            self.warn_of_mode(&temp, &error);
        }
        let temp = temp.join(format!("{}.part", uuid::Uuid::new_v4().simple()));
        let written = async {
            let mut file = create_temp(&temp).await.map_err(io)?;
            self.check_opened(&file, &temp).await.map_err(io)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                // Whatever the process's mask took of it when it was created.
                // Named in full: a file's mode, not a role's permissions, which only the
                // governance gate may set (`authority_writers` looks for the method).
                fs::File::set_permissions(&file, std::fs::Permissions::from_mode(0o640))
                    .await
                    .map_err(io)?;
            }
            let size = tokio::io::copy(&mut body, &mut file).await.map_err(io)?;
            file.flush().await.map_err(io)?;
            file.sync_all().await.map_err(io)?;
            let meta = file.metadata().await.map_err(io)?;
            // The body took its time: the file written must still be the one at `temp`, and the
            // object's directory still inside the root.
            self.check_opened(&file, &temp).await.map_err(io)?;
            drop(file);
            if let Some(parent) = target.parent() {
                self.inside(parent).await.map_err(io)?;
            }
            fs::rename(&temp, &target).await.map_err(io)?;
            Ok::<_, Error>(ObjectMeta {
                size,
                modified: modified(&meta),
            })
        }
        .await;
        match written {
            Ok(meta) => Ok(meta),
            Err(error) => {
                self.discard(&temp).await;
                Err(error)
            }
        }
    }

    async fn get(&self, key: &StorageKey, range: Option<ByteRange>) -> Result<ByteReader> {
        let path = self.path(key);
        // Opened first, then compared: checked the other way round, the file could be another
        // by the time it is opened.
        let mut file = fs::File::open(&path).await.map_err(io)?;
        self.check_opened(&file, &path).await.map_err(io)?;
        let Some(range) = range else {
            return Ok(Box::pin(file));
        };
        let size = file.metadata().await.map_err(io)?.len();
        if range.start > range.end || range.end > size {
            return Err(Error::invalid("range", "outside the file"));
        }
        file.seek(std::io::SeekFrom::Start(range.start))
            .await
            .map_err(io)?;
        Ok(Box::pin(file.take(range.len())))
    }

    async fn delete(&self, key: &StorageKey) -> Result<()> {
        let path = self.path(key);
        let removed = async {
            // The file's own name is removed, never what it points at: its directory decides.
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                return Err(outside());
            };
            fs::remove_file(self.inside(parent).await?.join(name)).await
        };
        match removed.await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io(error)),
        }
    }

    async fn metadata(&self, key: &StorageKey) -> Result<Option<ObjectMeta>> {
        let path = self.path(key);
        let found = async {
            // The resolved path: a link put in place of the file afterwards is not followed.
            fs::symlink_metadata(self.inside(&path).await?).await
        };
        match found.await {
            Ok(meta) if meta.is_file() => Ok(Some(ObjectMeta {
                size: meta.len(),
                modified: modified(&meta),
            })),
            Ok(_) => Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(io(error)),
        }
    }

    /// The temporary files of writes that stopped before their rename (a crash, a killed
    /// process): `<root>/.tmp/*.part` not written to for `older_than`. A write still running
    /// keeps writing to its file, and one stalled for longer than that has lost its hold anyway.
    async fn sweep_abandoned(&self, older_than: std::time::Duration) -> Result<u64> {
        let Some(before) = std::time::SystemTime::now().checked_sub(older_than) else {
            return Ok(0);
        };
        let temp = match self.temp_dir().await {
            // No such directory in a root that is there: no write left anything (AQ14).
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && fs::metadata(&self.root).await.is_ok() =>
            {
                return Ok(0);
            }
            found => found.map_err(io)?,
        };
        let mut entries = fs::read_dir(temp).await.map_err(io)?;
        let mut swept = 0;
        while let Some(entry) = entries.next_entry().await.map_err(io)? {
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "part") {
                continue;
            }
            let Ok(meta) = entry.metadata().await else {
                continue;
            };
            if !meta.is_file() || meta.modified().map_or(true, |at| at >= before) {
                continue;
            }
            self.temp_dir().await.map_err(io)?;
            match fs::remove_file(&path).await {
                Ok(()) => swept += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io(error)),
            }
        }
        Ok(swept)
    }
}

#[cfg(test)]
mod warning_tests {
    use super::*;

    /// What is logged, as text.
    #[derive(Clone, Default)]
    struct Log(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("not poisoned").extend(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Sixtieth review BA5, sixty-third BD5: once for a store, whichever handle of it writes.
    #[test]
    fn a_store_warns_once_about_its_temporary_directory() {
        let log = Log::default();
        let written = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || written.clone())
            .finish();
        let warnings = || {
            let bytes = log.0.lock().expect("not poisoned").clone();
            let text = String::from_utf8(bytes).expect("text");
            text.matches("the server should own the files directory")
                .count()
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let store = LocalStorage::new(dir.path()).expect("a store");
        let error = Error::storage("refused");
        tracing::subscriber::with_default(subscriber, || {
            store.warn_of_mode(dir.path(), &error);
            assert_eq!(warnings(), 1);
            store.clone().warn_of_mode(dir.path(), &error);
            store.warn_of_mode(dir.path(), &error);
            assert_eq!(warnings(), 1);
            let other = LocalStorage::new(dir.path()).expect("a store");
            other.warn_of_mode(dir.path(), &error);
            assert_eq!(warnings(), 2);
        });
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// Fifty-fifth review AV4: before anything sets its mode.
    #[tokio::test]
    async fn a_temporary_file_is_closed_to_others_from_the_start() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("x.part");
        let file = create_temp(&path).await.expect("created");
        let mode = file.metadata().await.expect("stat").permissions().mode();
        assert_eq!(mode & 0o137, 0, "{mode:o}");
    }

    /// Fifty-eighth review AY4: a mode that is right is not set again, which only the directory's
    /// owner may do. Setting it would change the time of its last change of state.
    #[tokio::test]
    async fn a_mode_that_is_right_is_left_alone() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let changed = || {
            let meta = std::fs::metadata(dir.path()).expect("stat");
            (meta.mode() & 0o777, meta.ctime(), meta.ctime_nsec())
        };
        restrict(dir.path(), 0o750).await.expect("set");
        let before = changed();
        assert_eq!(before.0, 0o750);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        restrict(dir.path(), 0o750).await.expect("nothing to set");
        assert_eq!(changed(), before);
    }
}
