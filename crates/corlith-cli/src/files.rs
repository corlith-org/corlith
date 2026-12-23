//! **A directory of content files, read and written by the command line** (ARCHITECTURE "Content
//! files"): the only code that touches the disk for them. The kernel's tools see a map of relative
//! path → text and check every path again (`corlith_kernel::content_files::Place`).
//!
//! Reading refuses what could reach outside the directory or past its bounds before anything is
//! read: a link — a symbolic link, or on Windows a junction or any other reparse point — at any
//! depth (an entry is judged by itself, never by what it points at), any entry that is neither a
//! directory nor a regular file, a path deeper than the layout allows, more files or bytes than
//! the bounds, a file that is not UTF-8. A file is then opened and held to the entry the walk
//! found: on Unix the opened file must be that very file (device and inode) with no other name (a
//! hard link would let a file elsewhere be read through the directory); on Windows it is opened as
//! itself, never through a reparse point, and must still resolve to its place inside the
//! directory; on Unix it is opened without following a link and without waiting (a pipe or a
//! device swapped in after the walk is refused, never waited on). The bytes actually read are
//! held to the bounds, not the sizes the walk saw. Entries whose name starts with `.` (a `.git`
//! directory, an editor's swap file) are passed over, and so is everything at the top of the
//! directory but the manifest and the layout's directories (`content`, `term`, `menu`): a README,
//! a licence or documentation beside the content is never read.
//!
//! Writing mirrors an export: it refuses a link anywhere it would write (on Unix also a file with
//! a second name), writes each file to a new temporary file in its own directory and renames it
//! over its place — so a file is never written through whatever its name pointed at, and a file
//! is either the old one or the new one, never half written — and only then removes the files of
//! the layout the export no longer has (and nothing else: a file that is not one of the layout's
//! shapes, a hidden one, the directory's other contents are kept). An export cut short leaves
//! every file it had, never a directory missing some (forty-fifth review AL6).

use std::collections::BTreeMap;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use corlith_core::{Error, Result};
use corlith_kernel::content_files::{
    self, LAYOUT_DIRS, MANIFEST, MAX_DEPTH, MAX_FILE_BYTES, MAX_FILES, MAX_TOTAL_BYTES, Place,
};

/// A refusal of `path` (relative to the directory) for `why`.
fn refused(path: &str, why: &str) -> Error {
    content_files::refused(path, why.to_owned())
}

fn storage(path: &str, error: &std::io::Error) -> Error {
    Error::storage(format!("{path}: {error}"))
}

/// Whether `meta` (of an entry itself, not followed) is a link: a symbolic link, or on Windows any
/// reparse point (a junction, a mount point).
fn is_link(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        /// `FILE_ATTRIBUTE_REPARSE_POINT`.
        const REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// The directory `dir`, resolved, refused if it is a link or not a directory.
fn root_of(dir: &Path) -> Result<PathBuf> {
    let shown = dir.display().to_string();
    let meta = std::fs::symlink_metadata(dir).map_err(|error| storage(&shown, &error))?;
    if is_link(&meta) || !meta.is_dir() {
        return Err(refused(&shown, "not a directory (a link is not followed)"));
    }
    std::fs::canonicalize(dir).map_err(|error| storage(&shown, &error))
}

/// Whether an entry is passed over: its name starts with `.`.
fn hidden(name: &str) -> bool {
    name.starts_with('.')
}

/// The name of an entry as text, refused when it is not UTF-8.
fn name_of(entry: &std::fs::DirEntry, at: &str) -> Result<String> {
    entry
        .file_name()
        .into_string()
        .map_err(|_| refused(at, "a file name that is not UTF-8"))
}

/// `relative` (with `/`) below `root`.
fn below(root: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(root.to_path_buf(), |at, segment| at.join(segment))
}

/// A file the walk found: where, and what the entry was.
struct Found {
    path: String,
    meta: Metadata,
}

/// Every content file below `dir`: relative path (with `/`) → text.
pub fn read_tree(dir: &Path) -> Result<BTreeMap<String, String>> {
    let root = root_of(dir)?;
    let mut found: Vec<Found> = Vec::new();
    let mut total: u64 = 0;
    let mut stack: Vec<(PathBuf, String, usize)> = vec![(root.clone(), String::new(), 0)];
    while let Some((at, relative, depth)) = stack.pop() {
        let entries = std::fs::read_dir(&at).map_err(|error| storage(&relative, &error))?;
        for entry in entries {
            let entry = entry.map_err(|error| storage(&relative, &error))?;
            let name = name_of(&entry, &relative)?;
            if hidden(&name) {
                continue;
            }
            let path = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            // The entry itself, never what it points at.
            let meta =
                std::fs::symlink_metadata(entry.path()).map_err(|error| storage(&path, &error))?;
            if is_link(&meta) {
                return Err(refused(&path, "a link: a content directory holds no links"));
            }
            // At the top only the manifest and the layout's directories are content.
            if depth == 0
                && !(name == MANIFEST && meta.is_file()
                    || meta.is_dir() && LAYOUT_DIRS.contains(&name.as_str()))
            {
                continue;
            }
            if depth + 1 > MAX_DEPTH {
                return Err(refused(&path, "deeper than the layout allows"));
            }
            if meta.is_dir() {
                stack.push((entry.path(), path, depth + 1));
                continue;
            }
            if !meta.is_file() {
                return Err(refused(&path, "neither a file nor a directory"));
            }
            if meta.len() > MAX_FILE_BYTES as u64 {
                return Err(refused(&path, "larger than a content file may be"));
            }
            total = total.saturating_add(meta.len());
            if total > MAX_TOTAL_BYTES as u64 {
                return Err(refused(&path, "the files together are larger than allowed"));
            }
            found.push(Found { path, meta });
            if found.len() > MAX_FILES {
                return Err(refused(
                    ".",
                    "more files than a directory of content files may hold",
                ));
            }
        }
    }
    // The bound holds for what is read, not for the sizes the walk saw: a file that grew
    // since is counted as it is now.
    let mut read: usize = 0;
    let mut files = BTreeMap::new();
    for one in found {
        let text = read_one(&root, &one)?;
        read = read.saturating_add(text.len());
        if read > MAX_TOTAL_BYTES {
            return Err(refused(
                &one.path,
                "the files together are larger than allowed",
            ));
        }
        files.insert(one.path, text);
    }
    Ok(files)
}

/// Open `full` as itself: on Windows never through a reparse point (the point itself is opened,
/// and refused below); on Unix never through a symbolic link, and without waiting for a writer
/// (a pipe swapped in is opened at once, and refused below as not a regular file).
fn open_as_itself(full: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        /// `FILE_FLAG_OPEN_REPARSE_POINT`.
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(OPEN_REPARSE_POINT);
    }
    options.open(full)
}

/// Whether the opened file `opened` is the entry `walked` found, and the only name of it.
#[cfg(unix)]
fn same_file(walked: &Metadata, opened: &Metadata, _: &Path, _: &Path) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(walked.dev() == opened.dev() && walked.ino() == opened.ino() && opened.nlink() == 1)
}

/// Whether the opened file is still the entry at its place inside the directory.
#[cfg(not(unix))]
fn same_file(_: &Metadata, opened: &Metadata, full: &Path, expected: &Path) -> Result<bool> {
    let resolved =
        std::fs::canonicalize(full).map_err(|error| Error::storage(error.to_string()))?;
    Ok(!is_link(opened) && resolved == expected)
}

/// The text of the file the walk found at `found.path` below `root`: refused unless the file
/// opened is that very entry (no link swapped in, no other name), a regular file within the bound.
fn read_one(root: &Path, found: &Found) -> Result<String> {
    let path = found.path.as_str();
    let full = below(root, path);
    let file = open_as_itself(&full).map_err(|error| storage(path, &error))?;
    let opened = file.metadata().map_err(|error| storage(path, &error))?;
    if !opened.is_file() || !same_file(&found.meta, &opened, &full, &full)? {
        return Err(refused(
            path,
            "not the file found inside the directory (a link, or a file with another name elsewhere)",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| storage(path, &error))?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(refused(path, "larger than a content file may be"));
    }
    String::from_utf8(bytes).map_err(|_| refused(path, "not UTF-8 text"))
}

/// Refuse a link at `path`, if anything is there — on Unix also a file with a second name (a
/// hard link: a name of a file elsewhere).
fn no_link(path: &Path, shown: &str) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if is_link(&meta) => Err(refused(shown, "a link: nothing is written through one")),
        Ok(meta) if second_name(&meta) => Err(refused(
            shown,
            "a file with another name elsewhere (a hard link): nothing is written over one",
        )),
        _ => Ok(()),
    }
}

/// Whether `meta` (of a file) is of a file that has another name too.
#[cfg(unix)]
fn second_name(meta: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.is_file() && meta.nlink() > 1
}

/// Windows has no stable way to count a file's names; a file is written by renaming a new one
/// over its name, which replaces that name alone, so another name keeps the file it had.
#[cfg(not(unix))]
fn second_name(_: &Metadata) -> bool {
    false
}

/// Write `text` as the file at `full` (`path` relative to the directory): into a new temporary
/// file beside it (hidden, so a read passes over one left by a crash), flushed to the disk, then
/// renamed over `full` — never written through what `full` names.
fn write_one(full: &Path, path: &str, text: &str) -> Result<()> {
    let parent = full
        .parent()
        .ok_or_else(|| Error::internal("a content file has a directory"))?;
    let name = full
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::internal("a content file has a name"))?;
    let temporary = parent.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temporary, full));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(storage(path, &error));
    }
    Ok(())
}

/// How old a temporary file must be before an export takes it for one left by a crash: longer
/// than any export writes one file, so another export at work beside this one keeps its own.
const LEFT_BEHIND: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Whether the entry `path` (relative; its name `name`), last written at `meta`'s time, is a
/// temporary file of [`write_one`] a crash left: `.<a file of the layout>.<32 hexadecimal
/// digits>.tmp` beside that file's place, older than [`LEFT_BEHIND`]. It holds an item's text and
/// nothing else would ever remove it (forty-seventh review AN14).
fn left_behind(path: &str, name: &str, meta: &Metadata) -> bool {
    let written_for = name
        .strip_prefix('.')
        .and_then(|name| name.strip_suffix(".tmp"))
        .and_then(|name| name.rsplit_once('.'))
        .filter(|(_, id)| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(|(file, _)| format!("{}{file}", path.strip_suffix(name).unwrap_or_default()));
    written_for.is_some_and(|file| Place::of(&file).is_ok())
        && meta
            .modified()
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > LEFT_BEHIND)
}

/// The layout's files below `root` that `keep` does not have and the temporary files a crash left
/// beside them (what an export removes last), every directory of the layout checked for links on
/// the way.
fn stale_files(root: &Path, keep: &BTreeMap<String, String>) -> Result<Vec<PathBuf>> {
    let mut stale = Vec::new();
    // The manifest's own, at the top.
    for entry in std::fs::read_dir(root).map_err(|error| storage(".", &error))? {
        let entry = entry.map_err(|error| storage(".", &error))?;
        let name = entry.file_name();
        let meta = std::fs::symlink_metadata(entry.path()).map_err(|error| storage(".", &error))?;
        if let Some(name) = name.to_str()
            && !is_link(&meta)
            && meta.is_file()
            && left_behind(name, name, &meta)
        {
            stale.push(entry.path());
        }
    }
    for top in ["content", "term", "menu"] {
        let at = root.join(top);
        no_link(&at, top)?;
        if !at.is_dir() {
            continue;
        }
        let mut stack = vec![(at, top.to_owned())];
        while let Some((at, relative)) = stack.pop() {
            for entry in std::fs::read_dir(&at).map_err(|error| storage(&relative, &error))? {
                let entry = entry.map_err(|error| storage(&relative, &error))?;
                let name = name_of(&entry, &relative)?;
                let path = format!("{relative}/{name}");
                let meta = std::fs::symlink_metadata(entry.path())
                    .map_err(|error| storage(&path, &error))?;
                if is_link(&meta) {
                    return Err(refused(&path, "a link: nothing is written through one"));
                }
                if meta.is_dir() && !hidden(&name) {
                    stack.push((entry.path(), path));
                } else if meta.is_file()
                    && ((Place::of(&path).is_ok() && !keep.contains_key(&path))
                        || left_behind(&path, &name, &meta))
                {
                    stale.push(entry.path());
                }
            }
        }
    }
    Ok(stale)
}

/// Write `files` (relative path → text, every path one of the layout's) below `dir`, creating it
/// if needed, and remove the layout's files that `files` does not have: the directory then mirrors
/// the export. Nothing else in it is touched, and nothing is written through a link. Returns how
/// many files were written.
pub fn write_tree(dir: &Path, files: &BTreeMap<String, String>) -> Result<usize> {
    for path in files.keys() {
        Place::of(path)?;
    }
    if std::fs::symlink_metadata(dir).is_err() {
        std::fs::create_dir_all(dir)
            .map_err(|error| storage(&dir.display().to_string(), &error))?;
    }
    let root = root_of(dir)?;
    // Every place to be written, and every directory on the way, checked for links before
    // anything is changed.
    let stale = stale_files(&root, files)?;
    no_link(&root.join(MANIFEST), MANIFEST)?;
    for path in files.keys() {
        let mut shown = String::new();
        for segment in path.split('/') {
            shown = if shown.is_empty() {
                segment.to_owned()
            } else {
                format!("{shown}/{segment}")
            };
            no_link(&below(&root, &shown), &shown)?;
        }
    }
    for (path, text) in files {
        let full = below(&root, path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|error| storage(path, &error))?;
        }
        write_one(&full, path, text)?;
    }
    // Last: an export cut short leaves every file it had.
    for path in stale {
        std::fs::remove_file(&path)
            .map_err(|error| storage(&path.display().to_string(), &error))?;
    }
    Ok(files.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(dir: &Path, files: &[(&str, &str)]) {
        for (path, text) in files {
            let full = dir.join(path);
            std::fs::create_dir_all(full.parent().expect("a parent")).expect("dirs");
            std::fs::write(full, text).expect("written");
        }
    }

    /// A directory reads back as it was written, hidden entries passed over, and writing again
    /// removes the layout's files the export no longer has — and nothing else.
    #[test]
    fn a_tree_reads_back_and_a_write_mirrors_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = BTreeMap::from([
            (MANIFEST.to_owned(), "format: 1\n".to_owned()),
            ("content/article/about.md".to_owned(), "---\n".to_owned()),
            ("menu/main.yml".to_owned(), "menu: main\n".to_owned()),
        ]);
        assert_eq!(write_tree(dir.path(), &files).expect("written"), 3);
        tree(
            dir.path(),
            &[(".git/HEAD", "x"), ("content/article/.swp", "x")],
        );
        assert_eq!(read_tree(dir.path()).expect("read"), files);
        tree(dir.path(), &[("notes.txt", "mine")]);
        let fewer = BTreeMap::from([(MANIFEST.to_owned(), "format: 1\n".to_owned())]);
        write_tree(dir.path(), &fewer).expect("written");
        assert!(!dir.path().join("content/article/about.md").exists());
        assert!(!dir.path().join("menu/main.yml").exists());
        assert!(
            dir.path().join("notes.txt").exists(),
            "not the layout's: kept"
        );
        assert!(dir.path().join(".git/HEAD").exists());
        // A path outside the layout is never written.
        let bad = BTreeMap::from([("../escape.md".to_owned(), String::new())]);
        assert!(write_tree(dir.path(), &bad).is_err());
        assert!(
            !dir.path()
                .parent()
                .expect("parent")
                .join("escape.md")
                .exists()
        );
    }

    /// Forty-seventh review AN14: a temporary file a crash left — an item's text under a hidden
    /// name no read shows and no export removed — goes with the next export, in every directory of
    /// the layout and at the top. The other direction: one written just now (another export's), and
    /// hidden files that only look like one, stay.
    #[test]
    fn a_temporary_file_left_by_a_crash_goes_with_the_next_export() {
        let dir = tempfile::tempdir().expect("tempdir");
        let id = "0123456789abcdef0123456789abcdef";
        let left = [
            format!(".{MANIFEST}.{id}.tmp"),
            format!("content/article/.about.md.{id}.tmp"),
            format!("menu/.main.yml.{id}.tmp"),
        ];
        let young = format!("content/article/.new.md.{id}.tmp");
        let others = [
            format!(".env.{id}.tmp"),
            "content/article/.about.md.swp".to_owned(),
            "content/article/.about.md.1.tmp".to_owned(),
        ];
        let old = std::time::SystemTime::now() - 2 * LEFT_BEHIND;
        for path in left.iter().chain(&others).chain([&young]) {
            tree(dir.path(), &[(path, "words")]);
            if *path != young {
                OpenOptions::new()
                    .write(true)
                    .open(dir.path().join(path))
                    .and_then(|file| file.set_modified(old))
                    .expect("aged");
            }
        }
        let files = BTreeMap::from([(MANIFEST.to_owned(), "format: 1\n".to_owned())]);
        write_tree(dir.path(), &files).expect("written");
        for path in &left {
            assert!(!dir.path().join(path).exists(), "{path} was left behind");
        }
        for path in others.iter().chain([&young]) {
            assert!(dir.path().join(path).exists(), "{path} stays");
        }
    }

    /// Forty-fifth review AL13: what lies beside the content at the top of the directory — a
    /// README, a licence, a documentation directory however deep — is never read.
    #[test]
    fn what_lies_beside_the_content_is_not_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        tree(
            dir.path(),
            &[
                (MANIFEST, "format: 1\n"),
                ("content/article/a.md", "---\n"),
                ("README.md", "# About this content"),
                ("docs/deep/er/than/the/layout.md", "notes"),
            ],
        );
        std::fs::write(dir.path().join("LICENSE"), [0xff, 0xfe]).expect("not text");
        let read = read_tree(dir.path()).expect("read");
        let paths: Vec<&str> = read.keys().map(String::as_str).collect();
        assert_eq!(paths, ["content/article/a.md", MANIFEST]);
    }

    /// Forty-fifth review AL6 (exploit): a file of the layout that is a second name of a file
    /// elsewhere is never written through — refused on Unix; on any platform the file elsewhere
    /// keeps what it held — and no temporary file is left behind.
    #[test]
    fn a_write_never_goes_through_a_second_name() {
        let outside = tempfile::tempdir().expect("tempdir");
        std::fs::write(outside.path().join("secret"), "secret").expect("secret");
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("content/article")).expect("dirs");
        std::fs::hard_link(
            outside.path().join("secret"),
            dir.path().join("content/article/x.md"),
        )
        .expect("a hard link");
        let files = BTreeMap::from([("content/article/x.md".to_owned(), "new".to_owned())]);
        let written = write_tree(dir.path(), &files);
        if cfg!(unix) {
            assert!(written.is_err(), "refused");
        } else {
            written.expect("renamed over its name");
            assert_eq!(
                std::fs::read_to_string(dir.path().join("content/article/x.md")).expect("read"),
                "new"
            );
        }
        assert_eq!(
            std::fs::read_to_string(outside.path().join("secret")).expect("kept"),
            "secret"
        );
        let left: Vec<String> = std::fs::read_dir(dir.path().join("content/article"))
            .expect("listed")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert!(
            left.iter().all(|name| !name.ends_with(".tmp")),
            "no temporary file left: {left:?}"
        );
    }

    /// Forty-fifth review AL6: a write that fails part way removes nothing: the stale files are
    /// removed only after every file is written.
    #[test]
    fn a_write_cut_short_removes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = BTreeMap::from([
            (MANIFEST.to_owned(), "format: 1\n".to_owned()),
            ("content/article/old.md".to_owned(), "---\n".to_owned()),
        ]);
        write_tree(dir.path(), &first).expect("written");
        // A directory where a file is to go: its write fails.
        std::fs::create_dir_all(dir.path().join("content/article/new.md/x")).expect("in the way");
        let second = BTreeMap::from([
            (MANIFEST.to_owned(), "format: 1\n".to_owned()),
            ("content/article/new.md".to_owned(), "---\n".to_owned()),
        ]);
        assert!(write_tree(dir.path(), &second).is_err());
        assert!(
            dir.path().join("content/article/old.md").exists(),
            "the stale file stays until every file is written"
        );
    }

    /// Exploit: the bounds hold before anything is read — too deep, too large, too many, not
    /// UTF-8.
    #[test]
    fn a_tree_past_its_bounds_is_refused() {
        let deep = tempfile::tempdir().expect("tempdir");
        tree(deep.path(), &[("content/article/x/y.md", "x")]);
        assert!(read_tree(deep.path()).is_err());
        let large = tempfile::tempdir().expect("tempdir");
        let big = "a".repeat(MAX_FILE_BYTES + 1);
        tree(large.path(), &[("content/article/x.md", &big)]);
        assert!(read_tree(large.path()).is_err());
        let binary = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(binary.path().join("content/article")).expect("dirs");
        std::fs::write(binary.path().join("content/article/x.md"), [0xff, 0xfe]).expect("bytes");
        assert!(read_tree(binary.path()).is_err());
        let many = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(many.path().join("content/article")).expect("dirs");
        for at in 0..=MAX_FILES {
            std::fs::write(many.path().join(format!("content/article/k{at}.md")), "")
                .expect("file");
        }
        assert!(read_tree(many.path()).is_err());
    }

    /// Exploit: a link — to a file outside, to a directory outside, or the directory itself — is
    /// refused on reading and on writing, and nothing outside is read or changed; so is a second
    /// name (a hard link) of a file outside.
    #[cfg(unix)]
    #[test]
    fn a_link_is_refused_on_reading_and_writing() {
        use std::os::unix::fs::symlink;
        let outside = tempfile::tempdir().expect("tempdir");
        std::fs::write(outside.path().join("secret"), "secret").expect("secret");
        let file_link = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(file_link.path().join("content/article")).expect("dirs");
        symlink(
            outside.path().join("secret"),
            file_link.path().join("content/article/x.md"),
        )
        .expect("link");
        assert!(read_tree(file_link.path()).is_err());
        let files = BTreeMap::from([("content/article/x.md".to_owned(), "new".to_owned())]);
        assert!(write_tree(file_link.path(), &files).is_err());
        assert_eq!(
            std::fs::read_to_string(outside.path().join("secret")).expect("kept"),
            "secret"
        );
        let dir_link = tempfile::tempdir().expect("tempdir");
        symlink(outside.path(), dir_link.path().join("content")).expect("link");
        assert!(read_tree(dir_link.path()).is_err());
        assert!(write_tree(dir_link.path(), &files).is_err());
        assert!(!outside.path().join("article").exists());
        let root_link = tempfile::tempdir().expect("tempdir");
        let linked = root_link.path().join("linked");
        symlink(outside.path(), &linked).expect("link");
        assert!(read_tree(&linked).is_err());
        assert!(write_tree(&linked, &files).is_err());
        let hard = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(hard.path().join("content/article")).expect("dirs");
        std::fs::hard_link(
            outside.path().join("secret"),
            hard.path().join("content/article/x.md"),
        )
        .expect("a hard link");
        assert!(read_tree(hard.path()).is_err(), "a second name is refused");
    }

    /// Exploit (Windows): a symbolic link to a file and a junction to a directory are refused on
    /// reading and writing, and nothing outside is read or changed.
    #[cfg(windows)]
    #[test]
    fn a_link_is_refused_on_reading_and_writing() {
        use std::os::windows::fs::symlink_file;
        let outside = tempfile::tempdir().expect("tempdir");
        std::fs::write(outside.path().join("secret"), "secret").expect("secret");
        let files = BTreeMap::from([("content/article/x.md".to_owned(), "new".to_owned())]);
        // A junction needs no privilege (`mklink /J`); a symbolic link may.
        let junction = tempfile::tempdir().expect("tempdir");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(junction.path().join("content"))
            .arg(outside.path())
            .output()
            .is_ok_and(|output| output.status.success());
        assert!(made, "a junction is made without privilege");
        std::fs::create_dir_all(outside.path().join("article")).expect("dirs");
        std::fs::write(outside.path().join("article/x.md"), "---\n").expect("a file outside");
        assert!(read_tree(junction.path()).is_err(), "a junction is refused");
        assert!(write_tree(junction.path(), &files).is_err());
        assert_eq!(
            std::fs::read_to_string(outside.path().join("article/x.md")).expect("kept"),
            "---\n"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("content/article")).expect("dirs");
        if symlink_file(
            outside.path().join("secret"),
            dir.path().join("content/article/x.md"),
        )
        .is_ok()
        {
            assert!(read_tree(dir.path()).is_err());
            assert!(write_tree(dir.path(), &files).is_err());
            assert_eq!(
                std::fs::read_to_string(outside.path().join("secret")).expect("kept"),
                "secret"
            );
        }
    }
}
