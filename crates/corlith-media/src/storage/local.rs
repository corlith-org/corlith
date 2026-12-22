//! Files on the local filesystem, under one root directory.
//!
//! * Paths come only from [`StorageKey`]s (generated ids, never user-supplied names), one
//!   path component per validated segment, so nothing can leave the root; every operation
//!   also checks where links lead, and a write checks each directory before it makes the next
//!   one below it, so nothing outside the root is created, read or removed through a link.
//! * Writes go to a temporary file in `<root>/.tmp`, are flushed to disk, then renamed into
//!   place: readers never see a partial file.
//! * On Unix files are created `0640` and directories `0750`: never executable. Put the
//!   root outside any directory a web server serves.

use std::path::{Path, PathBuf};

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
        std::fs::create_dir_all(root.join(TEMP_DIR)).map_err(io)?;
        let root = root.canonicalize().map_err(io)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, key: &StorageKey) -> PathBuf {
        key.path_below(&self.root)
    }

    /// Refuse `path` when, links resolved, it is outside the root.
    async fn check_inside(&self, path: &Path) -> std::io::Result<()> {
        if fs::canonicalize(path).await?.starts_with(&self.root) {
            Ok(())
        } else {
            Err(std::io::Error::other(
                "a storage path resolves outside the root",
            ))
        }
    }

    /// Create the parent directories of `path`, one at a time from the root: each is checked
    /// to be inside the root, links resolved, before anything is created in it.
    async fn parent_inside(&self, path: &Path) -> Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| Error::internal("a storage path has no parent"))?;
        let below = parent
            .strip_prefix(&self.root)
            .map_err(|_| Error::internal("a storage path is not below the root"))?;
        let mut at = self.root.clone();
        for segment in below.components() {
            at.push(segment);
            match fs::create_dir(&at).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(io(error)),
            }
            self.check_inside(&at).await.map_err(io)?;
        }
        restrict(parent, 0o750).await
    }
}

#[cfg(unix)]
async fn restrict(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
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
        let temp = self
            .root
            .join(TEMP_DIR)
            .join(format!("{}.part", uuid::Uuid::new_v4().simple()));
        let written = async {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
                .await
                .map_err(io)?;
            restrict(&temp, 0o640).await?;
            let size = tokio::io::copy(&mut body, &mut file).await.map_err(io)?;
            file.flush().await.map_err(io)?;
            file.sync_all().await.map_err(io)?;
            drop(file);
            fs::rename(&temp, &target).await.map_err(io)?;
            Ok::<_, Error>(size)
        }
        .await;
        match written {
            Ok(size) => {
                let meta = fs::metadata(&target).await.map_err(io)?;
                Ok(ObjectMeta {
                    size,
                    modified: modified(&meta),
                })
            }
            Err(error) => {
                let _ = fs::remove_file(&temp).await;
                Err(error)
            }
        }
    }

    async fn get(&self, key: &StorageKey, range: Option<ByteRange>) -> Result<ByteReader> {
        let path = self.path(key);
        self.check_inside(&path).await.map_err(io)?;
        let mut file = fs::File::open(path).await.map_err(io)?;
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
            if let Some(parent) = path.parent() {
                self.check_inside(parent).await?;
            }
            fs::remove_file(&path).await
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
            self.check_inside(&path).await?;
            fs::metadata(&path).await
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
        let mut entries = fs::read_dir(self.root.join(TEMP_DIR)).await.map_err(io)?;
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
            match fs::remove_file(&path).await {
                Ok(()) => swept += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io(error)),
            }
        }
        Ok(swept)
    }
}
