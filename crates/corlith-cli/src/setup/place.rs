//! What setup keeps on the server's disk: the code, which setup is under way, the settings file,
//! and that the site is set up. Every file is written whole or not at all, and readable by the
//! server's account only (mode 0600; on Windows what the folder allows).

use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use corlith_core::{Error, Result, msg};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// The code that proves who runs the server.
pub const CODE_FILE: &str = ".setup-code";
/// Which setup is under way.
const RUN_FILE: &str = ".setup-run";
/// The site is set up: setup never opens again.
pub const DONE_FILE: &str = ".set-up";

/// Where they lie.
#[derive(Debug, Clone)]
pub struct Place {
    /// The settings file, there or not.
    pub settings: PathBuf,
    /// The plugin directory, which has what the kernel keeps outside the database.
    pub dir: PathBuf,
}

/// The setup under way.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Run {
    /// A random id. The database it began has the same one.
    run: String,
    /// The new `plugins.ledger_key`: the same one when the setup goes on after a stop, since the
    /// database is vouched for with it from the first migration on.
    #[serde(default)]
    ledger_key: Option<String>,
    /// The digest of the settings file it wrote.
    #[serde(default)]
    wrote: Option<String>,
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn read(file: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(file) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::storage(format!("{}: {error}", file.display()))),
    }
}

/// A folder and why nothing can be written there, for whoever sets the site up.
fn unwritable(folder: &Path, error: &std::io::Error) -> Error {
    tracing::error!(folder = %folder.display(), %error, "setup cannot write here");
    let folder = folder.display().to_string();
    Error::invalid("form", msg!("first-run-unwritable", folder = folder))
}

/// The folder of `file`.
pub fn folder_of(file: &Path) -> &Path {
    match file.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    }
}

/// Whether a file can be made in `folder`, which is made first. It leaves none.
pub fn can_write(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)
        .and_then(|()| tempfile::tempfile_in(folder))
        .map(drop)
        .map_err(|error| unwritable(folder, &error))
}

/// Write `bytes` as `file`, in the place of one that is there only if `over`.
fn write(file: &Path, bytes: &[u8], over: bool) -> Result<()> {
    let folder = folder_of(file);
    let put = || -> std::io::Result<()> {
        std::fs::create_dir_all(folder)?;
        // Made with mode 0600.
        let mut new = tempfile::Builder::new()
            .prefix(".setup-")
            .tempfile_in(folder)?;
        new.write_all(bytes)?;
        new.as_file().sync_all()?;
        if over {
            new.persist(file)?;
        } else {
            new.persist_noclobber(file)?;
        }
        Ok(())
    };
    put().map_err(|error| {
        if error.kind() == ErrorKind::AlreadyExists {
            already_there(file)
        } else {
            unwritable(folder, &error)
        }
    })
}

fn already_there(file: &Path) -> Error {
    let file = file.display().to_string();
    Error::invalid("form", msg!("first-run-settings-there", file = file))
}

fn remove(file: &Path) {
    match std::fs::remove_file(file) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            tracing::warn!(file = %file.display(), %error, "could not remove a file of the setup");
        }
    }
}

impl Place {
    /// Whether the site is recorded as set up. A record that cannot be looked for counts as one.
    pub fn is_done(&self) -> bool {
        match std::fs::symlink_metadata(self.dir.join(DONE_FILE)) {
            Ok(_) => true,
            Err(error) => error.kind() != ErrorKind::NotFound,
        }
    }

    /// Record that the site is set up, and take away what only setup needed.
    pub fn set_done(&self) -> Result<()> {
        let done = self.dir.join(DONE_FILE);
        if !self.is_done() {
            let text = "This site is set up. While this file is here, `corlith setup` does not \
                        open again.\n";
            write(&done, text.as_bytes(), true)?;
        }
        remove(&self.dir.join(RUN_FILE));
        self.forget_code();
        Ok(())
    }

    /// Keep `code` for whoever can read the server's files.
    pub fn write_code(&self, code: &str) -> Result<PathBuf> {
        let file = self.dir.join(CODE_FILE);
        write(&file, format!("{code}\n").as_bytes(), true)?;
        Ok(file)
    }

    pub fn forget_code(&self) {
        remove(&self.dir.join(CODE_FILE));
    }

    fn stored(&self) -> Result<Option<Run>> {
        let file = self.dir.join(RUN_FILE);
        read(&file)?
            .map(|bytes| {
                serde_json::from_slice(&bytes)
                    .map_err(|error| Error::storage(format!("{}: {error}", file.display())))
            })
            .transpose()
    }

    fn store(&self, run: &Run) -> Result<()> {
        let bytes = serde_json::to_vec(run).map_err(Error::internal)?;
        write(&self.dir.join(RUN_FILE), &bytes, true)
    }

    /// The id of the setup under way, if there is one.
    pub fn run(&self) -> Result<Option<String>> {
        Ok(self.stored()?.map(|run| run.run))
    }

    /// The ledger key of the setup under way.
    pub fn ledger_key(&self) -> Result<Option<String>> {
        Ok(self.stored()?.and_then(|run| run.ledger_key))
    }

    /// The id of the setup under way: this one's from here on, with its `ledger_key`.
    pub fn begin(&self, ledger_key: Option<&str>) -> Result<String> {
        if let Some(run) = self.stored()? {
            return Ok(run.run);
        }
        let run = Run {
            run: uuid::Uuid::new_v4().simple().to_string(),
            ledger_key: ledger_key.map(str::to_owned),
            wrote: None,
        };
        self.store(&run)?;
        Ok(run.run)
    }

    /// Whether a settings file is there that the setup under way did not write. It is never
    /// changed.
    pub fn has_others_settings(&self) -> Result<bool> {
        if std::fs::symlink_metadata(&self.settings).is_err() {
            return Ok(false);
        }
        let there = read(&self.settings)?.map(|bytes| digest(&bytes));
        let wrote = self.stored()?.and_then(|run| run.wrote);
        Ok(there.is_none() || there != wrote)
    }

    /// Whether everything setup writes can be written, before anything is.
    pub fn try_out(&self) -> Result<()> {
        if self.has_others_settings()? {
            return Err(already_there(&self.settings));
        }
        can_write(&self.dir)?;
        can_write(folder_of(&self.settings))
    }

    /// Write the settings file: `text`, or nothing when there is nothing to say. In the place of
    /// one that is there only if this same setup wrote that.
    pub fn write_settings(&self, text: &str) -> Result<()> {
        let there = std::fs::symlink_metadata(&self.settings).is_ok();
        if self.has_others_settings()? {
            return Err(already_there(&self.settings));
        }
        if text.is_empty() {
            return Ok(());
        }
        let Some(mut run) = self.stored()? else {
            return Err(Error::internal("no setup is under way"));
        };
        // Noted first: a file nobody noted would count as somebody else's.
        run.wrote = Some(digest(text.as_bytes()));
        if there {
            // The one from before goes first, so that none is ever there that is not noted.
            remove(&self.settings);
        }
        self.store(&run)?;
        write(&self.settings, text.as_bytes(), false)
    }
}
