//! Materialize a draft on disk.
//!
//! What is written is [`build_tree`]: the draft's files, checked by
//! [`crate::policy::verify_draft`] (so no caller can skip the checks), plus the generated
//! `Cargo.toml` and `Cargo.lock`. A draft that fails any check is refused before anything
//! touches the disk.
//!
//! The draft is written into a fresh staging directory next to the target and then renamed
//! into place, so a failure part-way leaves no partial tree, and an existing target is only
//! replaced as a whole (never written into), so links planted inside it are never followed.
//! As defence in depth every file's parent directory is resolved and must stay inside the
//! staging directory ([`ensure_within`]), which catches a link (a symbolic link, or on
//! Windows a directory junction) planted in the staging directory while it is written.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};

use corlith_core::{Error, Result};

use crate::draft::PluginDraft;
use crate::policy::build_tree;

/// How [`write_draft`] treats an existing target.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WriteOptions {
    /// Replace an existing, non-empty target directory. Off by default.
    pub overwrite: bool,
}

/// Write `draft` so that `dir` contains exactly its files.
///
/// The draft is verified with the same policy the draft checks use (an invalid draft is an
/// [`Error::Validation`] and nothing is written). `dir` must not be a symbolic link; an
/// existing non-empty `dir` is refused unless `options.overwrite` is set.
pub fn write_draft(draft: &PluginDraft, dir: &Path, options: WriteOptions) -> Result<()> {
    write_draft_with(draft, dir, options, None)
}

/// [`write_draft`] without blocking the async runtime: the file system work runs on the
/// blocking thread pool.
pub async fn write_draft_async(
    draft: &PluginDraft,
    dir: impl Into<PathBuf>,
    options: WriteOptions,
) -> Result<()> {
    let draft = draft.clone();
    let dir = dir.into();
    tokio::task::spawn_blocking(move || write_draft(&draft, &dir, options))
        .await
        .map_err(|error| Error::internal(format!("the draft writer stopped: {error}")))?
}

/// [`write_draft`] with an optional injected failure after `fail_after` files.
fn write_draft_with(
    draft: &PluginDraft,
    dir: &Path,
    options: WriteOptions,
    fail_after: Option<usize>,
) -> Result<()> {
    let tree = build_tree(draft)?;

    let name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::invalid("dir", "must end in a plain directory name"))?;
    let parent = match dir.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let exists = match fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(Error::conflict(format!(
                "{} is a symbolic link; refusing to write through it",
                dir.display()
            )));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(Error::conflict(format!(
                "{} exists and is not a directory",
                dir.display()
            )));
        }
        Ok(_) => {
            let empty = fs::read_dir(dir).map_err(io_error)?.next().is_none();
            if !empty && !options.overwrite {
                return Err(Error::conflict(format!(
                    "{} already exists; choose another directory or allow overwriting",
                    dir.display()
                )));
            }
            true
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(io_error(error)),
    };

    fs::create_dir_all(&parent).map_err(io_error)?;
    let staging = parent.join(format!(".{name}.draft-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir(&staging).map_err(io_error)?;
    if let Err(error) = write_tree(&tree.files, &staging, fail_after) {
        let _ = fs::remove_dir_all(&staging);
        return Err(io_error(error));
    }
    swap_into_place(&staging, dir, &parent, name, exists).map_err(io_error)
}

/// Write every file under `root`, which this call created and therefore controls.
/// `fail_after` injects a failure after that many files (tests only pass `Some`).
fn write_tree(
    files: &BTreeMap<String, String>,
    root: &Path,
    fail_after: Option<usize>,
) -> io::Result<()> {
    let root = root.canonicalize()?;
    for (index, (path, contents)) in files.iter().enumerate() {
        if fail_after == Some(index) {
            return Err(io::Error::other("injected failure"));
        }
        let target = root.join(path);
        let parent = target.parent().unwrap_or(&root);
        fs::create_dir_all(parent)?;
        ensure_within(&root, &parent.canonicalize()?, path)?;
        // `create_new` fails on any existing entry, including a link at the final component.
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
    }
    Ok(())
}

/// Refuse `resolved` (a canonical path) unless it is `root` (canonical) or below it,
/// comparing whole components. The containment rule on its own, so it is testable without
/// creating links.
fn ensure_within(root: &Path, resolved: &Path, path: &str) -> io::Result<()> {
    let inside = resolved.starts_with(root)
        && !resolved
            .components()
            .any(|component| matches!(component, Component::ParentDir));
    if inside {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{path} would resolve outside the target directory"),
        ))
    }
}

fn swap_into_place(
    staging: &Path,
    dir: &Path,
    parent: &Path,
    name: &str,
    exists: bool,
) -> io::Result<()> {
    if !exists {
        return fs::rename(staging, dir).inspect_err(|_| {
            let _ = fs::remove_dir_all(staging);
        });
    }
    let backup = parent.join(format!(".{name}.old-{}", uuid::Uuid::new_v4().simple()));
    if let Err(error) = fs::rename(dir, &backup) {
        let _ = fs::remove_dir_all(staging);
        return Err(error);
    }
    if let Err(error) = fs::rename(staging, dir) {
        let _ = fs::rename(&backup, dir);
        let _ = fs::remove_dir_all(staging);
        return Err(error);
    }
    // `remove_dir_all` does not follow symbolic links inside the old tree.
    if let Err(error) = fs::remove_dir_all(&backup) {
        tracing::warn!(backup = %backup.display(), %error, "could not remove the replaced plugin directory");
    }
    Ok(())
}

fn io_error(error: io::Error) -> Error {
    Error::storage(format!("cannot write the plugin draft: {error}"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn draft() -> PluginDraft {
        PluginDraft {
            files: [("plugin.toml", "id = \"x\""), ("src/lib.rs", "// x")]
                .map(|(p, c)| (p.to_owned(), c.to_owned()))
                .into(),
            ..PluginDraft::default()
        }
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("readable")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_failure_part_way_leaves_nothing_behind() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("out");
        let error = write_draft_with(&draft(), &dir, WriteOptions::default(), Some(1))
            .expect_err("injected");
        assert!(error.to_string().contains("injected failure"), "{error}");
        assert!(
            entries(temp.path()).is_empty(),
            "no target and no staging left"
        );

        // When replacing, the original survives a failed write untouched.
        fs::create_dir(&dir).expect("mkdir");
        fs::write(dir.join("keep.rs"), "old").expect("write");
        let overwrite = WriteOptions { overwrite: true };
        assert!(write_draft_with(&draft(), &dir, overwrite, Some(1)).is_err());
        assert_eq!(entries(temp.path()), ["out"]);
        assert_eq!(entries(&dir), ["keep.rs"]);
    }

    #[test]
    fn existing_files_in_staging_are_never_overwritten() {
        let temp = tempfile::tempdir().expect("tempdir");
        fs::write(temp.path().join("plugin.toml"), "planted").expect("write");
        let error = write_tree(&draft().files, temp.path(), None).expect_err("create_new");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read_to_string(temp.path().join("plugin.toml")).expect("read"),
            "planted"
        );
    }

    #[test]
    fn containment_compares_whole_components() {
        let root = Path::new("/srv/plugins/.x.draft");
        assert!(ensure_within(root, root, "a.rs").is_ok());
        assert!(ensure_within(root, &root.join("src"), "src/a.rs").is_ok());
        for outside in [
            Path::new("/srv/plugins"),
            Path::new("/srv/plugins/.x.draft-evil"),
            Path::new("/etc"),
            &root.join("..").join("y"),
        ] {
            let error = ensure_within(root, outside, "src/a.rs").expect_err("outside");
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            assert!(error.to_string().contains("src/a.rs"));
        }
    }

    /// A directory link: a symbolic link where allowed, else (Windows without the symlink
    /// privilege) a directory junction, which any user may create.
    pub(crate) fn link_dir(target: &Path, link: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link)
        }
        #[cfg(windows)]
        {
            if std::os::windows::fs::symlink_dir(target, link).is_ok() {
                return Ok(());
            }
            let status = std::process::Command::new("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .status()?;
            if status.success() {
                Ok(())
            } else {
                Err(io::Error::other("mklink /J failed"))
            }
        }
    }

    #[test]
    fn a_link_planted_in_staging_is_refused_and_nothing_escapes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let staging = temp.path().join("staging");
        let outside = temp.path().join("outside");
        fs::create_dir(&staging).expect("mkdir");
        fs::create_dir(&outside).expect("mkdir");
        link_dir(&outside, &staging.join("src")).expect("a directory link can be created");
        let error = write_tree(&draft().files, &staging, None).expect_err("escape refused");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        assert!(error.to_string().contains("src/lib.rs"), "{error}");
        assert!(
            entries(&outside).is_empty(),
            "nothing written through the link"
        );
    }

    #[tokio::test]
    async fn async_writer_runs_off_the_runtime() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("out");
        write_draft_async(&draft(), &dir, WriteOptions::default())
            .await
            .expect("written");
        assert_eq!(
            entries(&dir),
            ["Cargo.lock", "Cargo.toml", "plugin.toml", "src"]
        );
        let error = write_draft_async(&draft(), dir, WriteOptions::default())
            .await
            .expect_err("exists");
        assert!(matches!(error, Error::Conflict(_)));
    }

    #[test]
    fn swap_failure_restores_the_original() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("out");
        fs::create_dir(&dir).expect("mkdir");
        fs::write(dir.join("keep.rs"), "old").expect("write");
        let missing_staging = temp.path().join("no-such-staging");
        assert!(swap_into_place(&missing_staging, &dir, temp.path(), "out", true).is_err());
        assert_eq!(
            fs::read_to_string(dir.join("keep.rs")).expect("restored"),
            "old"
        );
        assert_eq!(entries(temp.path()), ["out"]);
        assert!(
            swap_into_place(
                &missing_staging,
                &dir.join("new"),
                temp.path(),
                "new",
                false
            )
            .is_err()
        );
        let not_there = temp.path().join("missing");
        assert!(
            swap_into_place(&missing_staging, &not_there, temp.path(), "missing", true).is_err()
        );
    }
}
