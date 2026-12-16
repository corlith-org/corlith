//! Bounded, in-memory reading of untrusted `.tar.gz` archives: the one hardened archive
//! reader, shared by plugin packages ([`crate::package`]) and usable by any other importer
//! (for example configuration import) with its own [`ArchivePolicy`].
//!
//! Everything happens in memory before anything touches the filesystem, under hard caps
//! ([`ArchiveLimits`]: compressed size, entry count, per-file and total decompressed size,
//! path length and depth) and a strict path policy shared by every caller:
//!
//! * only regular files (and, if the policy allows, directories) — no links, devices, FIFOs
//!   or other special entries;
//! * no absolute paths, `..`, `.` or empty segments, backslashes, drive letters or other
//!   forbidden characters, hidden names, trailing dots or spaces, Windows-reserved device
//!   names; segments are ASCII letters, digits, `.`, `_` and `-` only;
//! * no duplicates and no path that is both a file and a directory, both compared
//!   case-insensitively (so an accepted archive can be written on any filesystem);
//! * finally the caller's `accept` rule decides which entry shapes it expects.
//!
//! GNU long-name and PAX path records are applied by the tar reader before these checks,
//! so they are held to the same rules.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use corlith_core::{Error, Result};
use flate2::read::GzDecoder;

use crate::limits::ArchiveLimits;

/// The shape of one archive entry, as offered to an [`ArchivePolicy`]'s `accept` rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
}

/// How one kind of archive is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchivePolicy {
    /// What the archive is, for error messages and as the validation field
    /// (for example `"package"` or `"archive"`).
    pub noun: &'static str,
    pub limits: ArchiveLimits,
    /// Whether directory entries are allowed at all (they never carry data; a file's
    /// parent directories are implied by its path).
    pub directories: bool,
}

impl ArchivePolicy {
    /// A policy with `limits` that accepts files and directories.
    pub fn new(noun: &'static str, limits: ArchiveLimits) -> Self {
        Self {
            noun,
            limits,
            directories: true,
        }
    }

    /// Refuse every directory entry (a flat archive of files).
    pub fn files_only(mut self) -> Self {
        self.directories = false;
        self
    }

    fn invalid(&self, message: impl Into<corlith_core::Text>) -> Error {
        Error::invalid(self.noun, message)
    }
}

/// What an accepted archive holds. Paths are normalized: relative, `/`-separated, without
/// a trailing `/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArchiveContents {
    pub files: BTreeMap<String, Vec<u8>>,
    /// Explicit directory entries (only when the policy allows them).
    pub directories: BTreeSet<String>,
}

/// Read a gzip-compressed tar archive under `policy`. `accept` is called for every entry
/// that passed the shared path policy, with its normalized path; it returns why an entry
/// is not expected, which refuses the whole archive.
pub fn read_tar_gz(
    bytes: &[u8],
    policy: &ArchivePolicy,
    accept: impl Fn(&str, EntryKind) -> std::result::Result<(), String>,
) -> Result<ArchiveContents> {
    let limits = &policy.limits;
    if bytes.len() > limits.max_compressed_bytes {
        return Err(policy.invalid(format!(
            "{} exceeds {} bytes",
            policy.noun, limits.max_compressed_bytes
        )));
    }
    let read_error = |error: std::io::Error| {
        policy.invalid(format!(
            "unreadable {} (corrupt, truncated or over the size limit): {error}",
            policy.noun
        ))
    };
    // Bound the decompressed tar stream: file data plus generous header overhead.
    let overhead = (limits.max_entries as u64 + 4) * 3 * 512;
    let stream = GzDecoder::new(bytes).take(limits.max_total_bytes.saturating_add(overhead));
    let mut archive = tar::Archive::new(stream);
    let mut contents = ArchiveContents::default();
    let mut count = 0usize;
    let mut total = 0u64;
    let mut seen = BTreeSet::new();
    for entry in archive.entries().map_err(read_error)? {
        let mut entry = entry.map_err(read_error)?;
        count += 1;
        if count > limits.max_entries {
            return Err(policy.invalid(format!(
                "{} has more than {} entries",
                policy.noun, limits.max_entries
            )));
        }
        let raw_path = entry.path_bytes().into_owned();
        let path = std::str::from_utf8(&raw_path)
            .map_err(|_| policy.invalid("entry path is not UTF-8"))?
            .to_owned();
        let header_kind = entry.header().entry_type();
        let kind = if header_kind.is_file() {
            EntryKind::File
        } else if header_kind.is_dir() && policy.directories {
            EntryKind::Directory
        } else {
            let allowed = if policy.directories {
                "only regular files and directories are allowed"
            } else {
                "only regular files are allowed"
            };
            return Err(policy.invalid(format!(
                "`{}`: {allowed} (no links, devices or special entries)",
                printable(&path)
            )));
        };
        let path = check_path(&path, kind, limits).map_err(|why| {
            policy.invalid(format!("unsafe entry path `{}`: {why}", printable(&path)))
        })?;
        accept(&path, kind).map_err(|why| policy.invalid(format!("`{path}`: {why}")))?;
        if !seen.insert(path.to_ascii_lowercase()) {
            return Err(policy.invalid(format!("duplicate entry `{path}`")));
        }
        if kind == EntryKind::Directory {
            contents.directories.insert(path);
            continue;
        }
        let size = entry.header().size().map_err(read_error)?;
        if size > limits.max_file_bytes {
            return Err(policy.invalid(format!("`{path}` exceeds {} bytes", limits.max_file_bytes)));
        }
        total = total.saturating_add(size);
        if total > limits.max_total_bytes {
            return Err(policy.invalid(format!(
                "{} contents exceed {} bytes",
                policy.noun, limits.max_total_bytes
            )));
        }
        let mut data = Vec::with_capacity(usize::try_from(size.min(1 << 20)).unwrap_or(0));
        (&mut entry)
            .take(size.saturating_add(1))
            .read_to_end(&mut data)
            .map_err(read_error)?;
        if data.len() as u64 != size {
            return Err(policy.invalid(format!("`{path}` is truncated")));
        }
        contents.files.insert(path, data);
    }
    check_no_file_is_a_directory(contents.files.keys().map(String::as_str))
        .map_err(|why| policy.invalid(why))?;
    Ok(contents)
}

/// Refuse a set of file paths in which one file is an ancestor directory of another
/// (`a` and `a/b`), compared case-insensitively like duplicates: such a set could never be
/// written to disk.
pub fn check_no_file_is_a_directory<'a>(
    paths: impl IntoIterator<Item = &'a str>,
) -> std::result::Result<(), String> {
    let files: BTreeSet<String> = paths
        .into_iter()
        .map(|path| path.to_ascii_lowercase())
        .collect();
    for path in &files {
        let mut ancestor = path.as_str();
        while let Some((parent, _)) = ancestor.rsplit_once('/') {
            if files.contains(parent) {
                return Err(format!("`{parent}` is both a file and a directory"));
            }
            ancestor = parent;
        }
    }
    Ok(())
}

/// Check an entry path against the shared path policy and return it normalized
/// (directories without their trailing `/`). The error says why it is unsafe.
pub fn check_path(
    path: &str,
    kind: EntryKind,
    limits: &ArchiveLimits,
) -> std::result::Result<String, &'static str> {
    let trimmed = if kind == EntryKind::Directory {
        path.strip_suffix('/').unwrap_or(path)
    } else {
        path
    };
    if trimmed.is_empty() || path.len() > limits.max_path_bytes {
        return Err("empty or too long");
    }
    if trimmed.starts_with('/') {
        return Err("absolute paths are not allowed");
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err("contains a forbidden character");
    }
    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments.len() > limits.max_depth {
        return Err("nested too deeply");
    }
    for segment in segments {
        check_segment(segment)?;
    }
    Ok(trimmed.to_owned())
}

/// One path segment: not `..`, `.` or empty, not hidden, no trailing dot or space, only
/// ASCII letters, digits, `.`, `_` and `-`, and not a Windows device name.
pub fn check_segment(segment: &str) -> std::result::Result<(), &'static str> {
    if segment == ".." {
        return Err("`..` is not allowed");
    }
    if segment.is_empty() || segment == "." {
        return Err("empty or `.` segment");
    }
    if segment.starts_with('.') || segment.ends_with('.') || segment.ends_with(' ') {
        return Err("hidden names and trailing dots are not allowed");
    }
    if !segment
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err("names may only contain ASCII letters, digits, `.`, `_` and `-`");
    }
    if is_windows_reserved(segment) {
        return Err("reserved device name");
    }
    Ok(())
}

/// Whether `segment` names a Windows device (`con`, `nul.txt`, `COM1`…).
pub fn is_windows_reserved(segment: &str) -> bool {
    let stem = segment
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        stem.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
    ) || ((stem.starts_with("com") || stem.starts_with("lpt"))
        && stem.len() == 4
        && stem[3..].chars().all(|c| c.is_ascii_digit()))
}

/// Escape a path for an error message (no raw control characters in logs).
pub(crate) fn printable(path: &str) -> String {
    path.chars()
        .take(120)
        .flat_map(char::escape_debug)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::*;

    /// `(path, kind, data)` entries as raw tar headers, bypassing `tar::Builder`'s checks.
    fn craft(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, kind, data) in entries {
            let mut header = tar::Header::new_gnu();
            let gnu = header.as_gnu_mut().expect("gnu header");
            gnu.name[..path.len()].copy_from_slice(path.as_bytes());
            header.set_entry_type(*kind);
            header.set_mode(0o644);
            header.set_size(data.len() as u64);
            header.set_cksum();
            builder.append(&header, *data).expect("append");
        }
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder
            .write_all(&builder.into_inner().expect("tar"))
            .expect("gzip");
        encoder.finish().expect("gzip")
    }

    /// The configuration-import shape: a flat archive of `<name>.yml` files.
    fn flat() -> ArchivePolicy {
        ArchivePolicy::new(
            "archive",
            ArchiveLimits {
                max_compressed_bytes: 64 * 1024,
                max_entries: 4,
                max_file_bytes: 64,
                max_total_bytes: 100,
                max_path_bytes: 40,
                max_depth: 1,
            },
        )
        .files_only()
    }

    fn yml_only(path: &str, _: EntryKind) -> std::result::Result<(), String> {
        if path.ends_with(".yml") {
            Ok(())
        } else {
            Err("only `.yml` files are expected".to_owned())
        }
    }

    const FILE: tar::EntryType = tar::EntryType::Regular;

    #[test]
    fn a_policy_parameterises_the_shared_reader() {
        let ok = read_tar_gz(
            &craft(&[("a.yml", FILE, b"1"), ("b.c.yml", FILE, b"2")]),
            &flat(),
            yml_only,
        )
        .expect("accepted");
        assert_eq!(ok.files.len(), 2);
        assert!(ok.directories.is_empty());

        for (entries, needle) in [
            (vec![("a.txt", FILE, &b"1"[..])], "only `.yml` files"),
            (vec![("dir/a.yml", FILE, b"1")], "nested too deeply"),
            (
                vec![("dir/", tar::EntryType::Directory, b"")],
                "only regular files are allowed",
            ),
            (
                vec![("a.yml", tar::EntryType::Symlink, b"")],
                "only regular files are allowed",
            ),
            (
                vec![("A.yml", FILE, b"1"), ("a.yml", FILE, b"2")],
                "duplicate",
            ),
            (vec![("../a.yml", FILE, b"1")], "nested too deeply"),
            (vec![("big.yml", FILE, &[b'x'; 65])], "exceeds 64"),
            (
                vec![("a.yml", FILE, &[b'x'; 60]), ("b.yml", FILE, &[b'x'; 60])],
                "archive contents exceed 100",
            ),
            (
                vec![
                    ("a.yml", FILE, b""),
                    ("b.yml", FILE, b""),
                    ("c.yml", FILE, b""),
                    ("d.yml", FILE, b""),
                    ("e.yml", FILE, b""),
                ],
                "more than 4 entries",
            ),
        ] {
            let error = read_tar_gz(&craft(&entries), &flat(), yml_only)
                .expect_err("refused")
                .to_string();
            assert!(error.contains(needle), "{error} lacks {needle:?}");
            assert!(error.contains("archive"), "{error}");
        }
        let error = read_tar_gz(&[0; 64 * 1024 + 1], &flat(), yml_only).expect_err("too big");
        assert!(error.to_string().contains("archive exceeds"), "{error}");
        assert!(read_tar_gz(b"not gzip", &flat(), yml_only).is_err());
    }

    #[test]
    fn directories_are_recorded_when_allowed() {
        let policy = ArchivePolicy::new("archive", ArchiveLimits::default());
        let contents = read_tar_gz(
            &craft(&[
                ("docs/", tar::EntryType::Directory, b""),
                ("docs/a.md", FILE, b"#"),
            ]),
            &policy,
            |_, _| Ok(()),
        )
        .expect("accepted");
        assert_eq!(contents.directories, BTreeSet::from(["docs".to_owned()]));
        assert_eq!(contents.files["docs/a.md"], b"#");
        let error = read_tar_gz(
            &craft(&[("a", FILE, b"1"), ("A/b", FILE, b"2")]),
            &policy,
            |_, _| Ok(()),
        )
        .expect_err("conflict");
        assert!(error.to_string().contains("both a file and a directory"));
    }

    #[test]
    fn segments_and_paths() {
        let limits = ArchiveLimits::default();
        assert_eq!(
            check_path("a/b/", EntryKind::Directory, &limits),
            Ok("a/b".to_owned())
        );
        assert!(check_path("a/b/", EntryKind::File, &limits).is_err());
        for bad in [
            "", "/a", "a\\b", "C:/a", "a/../b", "a/./b", ".x", "x.", "nul", "é",
        ] {
            assert!(
                check_path(bad, EntryKind::File, &limits).is_err(),
                "{bad:?}"
            );
        }
        assert!(check_segment("logo.min.png").is_ok());
        assert_eq!(printable("a\nb"), "a\\nb");
    }

    /// Property tests on the shared core, independent of any one caller's policy.
    mod properties {
        use proptest::prelude::*;

        use super::*;

        fn segment() -> impl Strategy<Value = String> {
            prop_oneof![
                4 => "[a-zA-Z0-9_-]{1,6}(\\.[a-z]{1,3})?",
                1 => Just("..".to_owned()),
                1 => Just(".".to_owned()),
                1 => Just(String::new()),
                1 => Just("C:".to_owned()),
                1 => Just("aux".to_owned()),
                1 => Just(".git".to_owned()),
                1 => Just("a\\b".to_owned()),
                1 => Just("x\u{7}".to_owned()),
            ]
        }

        fn kind() -> impl Strategy<Value = tar::EntryType> {
            prop_oneof![
                6 => Just(tar::EntryType::Regular),
                2 => Just(tar::EntryType::Directory),
                1 => Just(tar::EntryType::Symlink),
                1 => Just(tar::EntryType::Link),
                1 => Just(tar::EntryType::Fifo),
            ]
        }

        fn entry() -> impl Strategy<Value = (String, tar::EntryType, Vec<u8>)> {
            (
                prop_oneof![Just(""), Just("/"), Just("../")],
                prop::collection::vec(segment(), 1..4),
                kind(),
                prop::collection::vec(any::<u8>(), 0..80),
            )
                .prop_map(|(prefix, segments, kind, data)| {
                    (format!("{prefix}{}", segments.join("/")), kind, data)
                })
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(300))]

            /// Whatever the archive holds, an accepted one satisfies every limit and every
            /// path rule, for any policy.
            #[test]
            fn accepted_archives_always_satisfy_the_policy(
                entries in prop::collection::vec(entry(), 0..7),
                directories in any::<bool>(),
                max_depth in 1usize..4,
            ) {
                let policy = ArchivePolicy {
                    noun: "archive",
                    limits: ArchiveLimits {
                        max_compressed_bytes: 64 * 1024,
                        max_entries: 5,
                        max_file_bytes: 60,
                        max_total_bytes: 150,
                        max_path_bytes: 30,
                        max_depth,
                    },
                    directories,
                };
                let raws: Vec<(&str, tar::EntryType, &[u8])> = entries
                    .iter()
                    .filter(|(path, ..)| !path.is_empty() && path.len() <= 100)
                    .map(|(path, kind, data)| (path.as_str(), *kind, data.as_slice()))
                    .collect();
                let Ok(contents) = read_tar_gz(&craft(&raws), &policy, |_, _| Ok(())) else {
                    return Ok(());
                };
                prop_assert!(contents.files.len() + contents.directories.len() <= 5);
                prop_assert!(directories || contents.directories.is_empty());
                let total: usize = contents.files.values().map(Vec::len).sum();
                prop_assert!(total <= 150);
                let mut lower = BTreeSet::new();
                for path in contents.files.keys().chain(&contents.directories) {
                    prop_assert!(path.len() <= 30 && path.split('/').count() <= max_depth);
                    for segment in path.split('/') {
                        prop_assert!(check_segment(segment).is_ok(), "{path}");
                    }
                    prop_assert!(lower.insert(path.to_ascii_lowercase()), "{path} twice");
                }
                for data in contents.files.values() {
                    prop_assert!(data.len() <= 60);
                }
                prop_assert!(
                    check_no_file_is_a_directory(contents.files.keys().map(String::as_str)).is_ok()
                );
            }
        }
    }
}
