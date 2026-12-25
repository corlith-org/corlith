//! What keeps a scheduled backup and a restore of one server apart: a file in the directory of the
//! site's files that either holds while it works. The system lets go of it when its holder ends,
//! however that happens.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::PathBuf;

use corlith_core::settings::Settings;
use corlith_core::{Error, Result};

/// No stored file is called so: their names begin with a letter or a digit.
const NAME: &str = ".corlith-backup.lock";

/// The lock, until it is dropped.
#[derive(Debug)]
pub struct Held {
    _file: File,
    /// The file, if it goes with the lock.
    made: Option<PathBuf>,
}

impl Drop for Held {
    fn drop(&mut self) {
        // One that stays does no harm.
        if let Some(path) = &self.made {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// For a scheduled backup; `None` when somebody else holds it. The file stays.
pub fn for_backup(settings: &Settings) -> Result<Option<Held>> {
    take(settings, false)
}

/// For a restore, which leaves nothing behind that was not there. A backup that opened the file
/// just before it went holds a lock on nothing: its record, which the restore took away, stops it.
pub fn for_restore(settings: &Settings) -> Result<Option<Held>> {
    take(settings, true)
}

fn take(settings: &Settings, tidy: bool) -> Result<Option<Held>> {
    let dir = &settings.storage.files_dir;
    let path = dir.join(NAME);
    let failed = |error: std::io::Error| Error::storage(format!("{}: {error}", path.display()));
    std::fs::create_dir_all(dir).map_err(failed)?;
    let there = path.exists();
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(failed)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Held {
            _file: file,
            made: (tidy && !there).then(|| path.clone()),
        })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(failed(error)),
    }
}
