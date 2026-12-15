//! Read a draft back from disk for the build command (security review T3).
//!
//! A draft directory on disk may have been edited since `write_draft` wrote it, so it is
//! read like any other untrusted input: links are refused (never followed), only regular
//! UTF-8 files are read, sizes are bounded, and the result goes through the same
//! [`crate::policy`] as a fresh draft. `Cargo.toml` and `Cargo.lock` are not inputs: the
//! declared dependencies are recovered from `Cargo.toml` and both files are generated again;
//! a directory whose files differ from the generated ones is refused, so what is built is
//! always exactly what Corlith generated.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use corlith_core::{Error, Result};

use crate::draft::PluginDraft;
use crate::paths::MAX_DEPTH;
use crate::policy::{DependencyRequest, SDK_CRATE, build_tree};

/// Most files read from a draft directory.
pub const MAX_READ_FILES: usize = 256;
/// Largest file read, in bytes.
pub const MAX_READ_FILE_BYTES: u64 = 1024 * 1024;
/// Most bytes read in total.
pub const MAX_READ_TOTAL_BYTES: u64 = 8 * 1024 * 1024;
/// Top-level directories that are never read nor built (local build output, version
/// control).
const SKIPPED: &[&str] = &["target", ".git"];

/// Read the draft in `dir`: its files (without `Cargo.toml` and `Cargo.lock`) and the
/// dependencies its `Cargo.toml` declares. Fails with [`Error::Validation`] when anything in
/// the directory is not part of a valid draft, or when `Cargo.toml` or `Cargo.lock` differ
/// from what Corlith generates for it.
pub fn read_draft_dir(dir: &Path) -> Result<PluginDraft> {
    let meta = fs::symlink_metadata(dir).map_err(|error| read_error(dir, &error))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(Error::invalid(
            "dir",
            format!("{} is not a plain directory", dir.display()),
        ));
    }
    let mut files = BTreeMap::new();
    let mut total = 0;
    collect(dir, "", 0, &mut files, &mut total)?;
    let manifest = files.remove("Cargo.toml");
    let lock = files.remove("Cargo.lock");
    let dependencies = match &manifest {
        Some(text) => declared_dependencies(text)?,
        None => Vec::new(),
    };
    let draft = PluginDraft {
        files,
        dependencies,
        ..PluginDraft::default()
    };
    let tree = build_tree(&draft)?;
    for (name, on_disk) in [("Cargo.toml", manifest), ("Cargo.lock", lock)] {
        let on_disk = on_disk.map(|text| text.replace("\r\n", "\n"));
        if on_disk.as_deref() != tree.files.get(name).map(String::as_str) {
            return Err(Error::invalid(
                format!("files.{name}"),
                format!(
                    "{name} is missing or differs from the one Corlith generates for this \
                     draft; it is never hand-edited (declare dependencies in the draft and \
                     write it again with `corlith ai draft`, or restore the generated file)"
                ),
            ));
        }
    }
    Ok(draft)
}

fn read_error(path: &Path, error: &io::Error) -> Error {
    Error::invalid("dir", format!("cannot read {}: {error}", path.display()))
}

fn collect(
    dir: &Path,
    prefix: &str,
    depth: usize,
    files: &mut BTreeMap<String, String>,
    total: &mut u64,
) -> Result<()> {
    if depth >= MAX_DEPTH {
        return Err(Error::invalid(
            "dir",
            format!("{prefix} is nested deeper than {MAX_DEPTH} levels"),
        ));
    }
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir)
        .map_err(|error| read_error(dir, &error))?
        .collect::<io::Result<_>>()
        .map_err(|error| read_error(dir, &error))?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| {
            Error::invalid("dir", format!("{prefix}{name:?} is not a UTF-8 file name"))
        })?;
        let path = format!("{prefix}{name}");
        if depth == 0 && SKIPPED.contains(&name) {
            continue;
        }
        // `symlink_metadata` does not follow links; on Windows directory junctions count
        // as links too.
        let meta = fs::symlink_metadata(entry.path())
            .map_err(|error| read_error(&entry.path(), &error))?;
        let kind = meta.file_type();
        if kind.is_symlink() {
            return Err(Error::invalid(
                format!("files.{path}"),
                "is a link; a draft contains only plain files and directories",
            ));
        }
        if kind.is_dir() {
            collect(&entry.path(), &format!("{path}/"), depth + 1, files, total)?;
            continue;
        }
        if !kind.is_file() {
            return Err(Error::invalid(
                format!("files.{path}"),
                "is not a plain file",
            ));
        }
        if files.len() >= MAX_READ_FILES {
            return Err(Error::invalid(
                "dir",
                format!("the draft has more than {MAX_READ_FILES} files"),
            ));
        }
        *total += meta.len();
        if meta.len() > MAX_READ_FILE_BYTES || *total > MAX_READ_TOTAL_BYTES {
            return Err(Error::invalid(
                format!("files.{path}"),
                format!(
                    "is too large (limits: {MAX_READ_FILE_BYTES} bytes per file, \
                     {MAX_READ_TOTAL_BYTES} in total)"
                ),
            ));
        }
        let contents = fs::read_to_string(entry.path())
            .map_err(|error| Error::invalid(format!("files.{path}"), error.to_string()))?;
        files.insert(path, contents);
    }
    Ok(())
}

/// The dependencies a generated `Cargo.toml` declares (the SDK excluded). Only names and
/// features are taken; the manifest is then generated again and must be identical.
fn declared_dependencies(manifest: &str) -> Result<Vec<DependencyRequest>> {
    let table: toml::Table = manifest
        .parse()
        .map_err(|_| Error::invalid("files.Cargo.toml", "is not valid TOML"))?;
    let Some(dependencies) = table.get("dependencies").and_then(toml::Value::as_table) else {
        return Ok(Vec::new());
    };
    Ok(dependencies
        .iter()
        .filter(|(name, _)| name.as_str() != SDK_CRATE)
        .map(|(name, spec)| DependencyRequest {
            name: name.clone(),
            features: spec
                .get("features")
                .and_then(toml::Value::as_array)
                .map(|features| {
                    features
                        .iter()
                        .filter_map(|feature| feature.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::{WriteOptions, write_draft};

    fn draft() -> PluginDraft {
        PluginDraft {
            files: [
                ("plugin.toml", "id = \"hello\"\n"),
                ("src/lib.rs", "pub fn f() {}\n"),
                ("assets/a.css", "a {}"),
            ]
            .map(|(path, contents)| (path.to_owned(), contents.to_owned()))
            .into(),
            dependencies: vec![DependencyRequest {
                name: "hex".into(),
                features: vec!["std".into()],
            }],
            ..PluginDraft::default()
        }
    }

    #[test]
    fn a_written_draft_reads_back_identically() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("hello");
        write_draft(&draft(), &dir, WriteOptions::default()).expect("written");
        fs::create_dir_all(dir.join("target/debug")).expect("mkdir");
        fs::write(dir.join("target/debug/x"), [0xff, 0xfe]).expect("ignored");
        let read = read_draft_dir(&dir).expect("read");
        assert_eq!(read.dependencies, draft().dependencies);
        assert_eq!(
            build_tree(&read).expect("tree"),
            build_tree(&draft()).expect("tree")
        );
        // Line endings changed by a checkout are not an edit.
        let lock = fs::read_to_string(dir.join("Cargo.lock")).expect("lock");
        fs::write(dir.join("Cargo.lock"), lock.replace('\n', "\r\n")).expect("write");
        assert!(read_draft_dir(&dir).is_ok());
    }

    #[test]
    fn edited_or_hostile_directories_are_refused() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("hello");
        write_draft(&draft(), &dir, WriteOptions::default()).expect("written");
        let manifest = fs::read_to_string(dir.join("Cargo.toml")).expect("read");

        let edits: Vec<(&str, String)> = vec![
            (
                "Cargo.toml",
                manifest.replace("[workspace]", "[workspace]\n[patch.crates-io]"),
            ),
            (
                "Cargo.toml",
                manifest.replace("hex = {", "serde = { version = \"1\" }\nhex = {"),
            ),
            ("Cargo.toml", manifest.replace("\"std\"", "\"serde\"")),
            ("Cargo.toml", "[".to_owned()),
            ("Cargo.lock", "version = 4\n".to_owned()),
            ("Build.rs", "fn main() {}".to_owned()),
            (".cargo/config.toml", "[build]".to_owned()),
            (
                "src/evil.rs",
                "const P: &str = include_str!(\"/etc/passwd\");".to_owned(),
            ),
        ];
        for (path, contents) in edits {
            let copy = temp.path().join("copy");
            let _ = fs::remove_dir_all(&copy);
            write_draft(&draft(), &copy, WriteOptions::default()).expect("written");
            let target = copy.join(path);
            fs::create_dir_all(target.parent().expect("parent")).expect("mkdir");
            fs::write(&target, contents).expect("write");
            let error = read_draft_dir(&copy).expect_err(path);
            assert!(matches!(error, Error::Validation(_)), "{path}: {error}");
        }
        let copy = temp.path().join("copy");
        fs::remove_file(copy.join("Cargo.lock")).expect("rm");
        assert!(read_draft_dir(&copy).is_err(), "a missing lockfile");

        // Without any Cargo files a draft declares nothing, but the lockfile is still
        // required.
        let bare = temp.path().join("bare");
        write_draft(&draft(), &bare, WriteOptions::default()).expect("written");
        fs::remove_file(bare.join("Cargo.toml")).expect("rm");
        assert!(read_draft_dir(&bare).is_err());

        assert!(read_draft_dir(&temp.path().join("missing")).is_err());
        let file = temp.path().join("file");
        fs::write(&file, "").expect("write");
        assert!(read_draft_dir(&file).is_err());

        let binary = temp.path().join("binary");
        write_draft(&draft(), &binary, WriteOptions::default()).expect("written");
        fs::write(binary.join("assets/b.txt"), [0xff, 0xfe]).expect("write");
        assert!(read_draft_dir(&binary).is_err(), "not UTF-8");

        let big = temp.path().join("big");
        write_draft(&draft(), &big, WriteOptions::default()).expect("written");
        fs::write(
            big.join("assets/b.txt"),
            "x".repeat(MAX_READ_FILE_BYTES as usize + 1),
        )
        .expect("write");
        assert!(read_draft_dir(&big).is_err(), "too large");

        let deep = temp.path().join("deep");
        write_draft(&draft(), &deep, WriteOptions::default()).expect("written");
        let nested = deep.join(["a"; MAX_DEPTH + 1].join("/"));
        fs::create_dir_all(&nested).expect("mkdir");
        assert!(read_draft_dir(&deep).is_err(), "too deep");
    }

    #[test]
    fn links_are_never_followed() {
        let temp = tempfile::tempdir().expect("tempdir");
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).expect("mkdir");
        fs::write(outside.join("secret.rs"), "pub fn s() {}").expect("write");
        let dir = temp.path().join("hello");
        write_draft(&draft(), &dir, WriteOptions::default()).expect("written");
        crate::write::tests::link_dir(&outside, &dir.join("src").join("linked")).expect("link");
        let error = read_draft_dir(&dir).expect_err("link");
        assert!(error.to_string().contains("is a link"), "{error}");
        assert!(read_draft_dir(&dir.join("src").join("linked")).is_err());
    }
}
