//! The inside of an archive: parts one after the other, a manifest as the last of them, and the
//! place where the manifest begins in the last eight bytes.
//!
//! A part is a kind (one byte), a name (`u16` length, UTF-8), its contents in frames of at most
//! 1 MiB (`u32` length, `u32` length as stored, bytes; compressed with zstd when the two
//! differ), a frame of length 0, and the length (`u64`) and SHA-256 of the contents. Numbers are
//! little-endian. The [`Manifest`] says what the parts must add up to.

use std::fmt;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::damaged;
use crate::rows::fits_in_memory;
use crate::seal::{FORMAT, Key, SealedReader, SealedWriter};

/// The most contents in one frame.
const FRAME: usize = 1024 * 1024;
/// How much a writer collects before it makes a frame.
const FRAME_WRITTEN: usize = 256 * 1024;
const MAX_NAME: usize = 1024;
const MAX_MANIFEST: u64 = 32 * 1024 * 1024;
const COMPRESSION: i32 = 3;

/// What a part is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    /// The rows of the table it is named after.
    Table = 1,
    /// An uploaded file, named `<storage>/<key>`.
    File = 2,
    /// A file of the plugin directory, named by its path there.
    Plugin = 3,
    Manifest = 4,
}

impl Kind {
    fn of(byte: u8) -> Option<Self> {
        [Self::Table, Self::File, Self::Plugin, Self::Manifest]
            .into_iter()
            .find(|kind| *kind as u8 == byte)
    }
}

/// One migration of the site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MigrationName {
    pub provider: String,
    pub name: String,
}

/// One column of a table in an archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnEntry {
    pub name: String,
    /// `uuid`, `text`, `text:<most characters>`, `bool`, `int`, `bigint`, `json` or `timestamp`.
    #[serde(rename = "type")]
    pub ty: String,
}

/// One table in an archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableEntry {
    pub name: String,
    pub columns: Vec<ColumnEntry>,
    pub rows: u64,
    pub bytes: u64,
    pub sha256: String,
}

/// Many parts of one kind: how many, how long together, and a SHA-256 over the name, length and
/// SHA-256 of each in their order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Together {
    pub count: u64,
    pub bytes: u64,
    pub sha256: String,
}

/// What an archive holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u16,
    /// The release of Corlith that wrote it.
    pub corlith: String,
    /// The moment the database is a picture of.
    pub created: DateTime<Utc>,
    /// Whether personal data was taken out.
    pub sanitised: bool,
    /// The database it was read from: `postgres`, `mysql`, `mariadb` or `sqlite`.
    pub database: String,
    /// The migrations applied to the site, in order.
    pub migrations: Vec<MigrationName>,
    /// The tables with their rows, a referenced table before those that reference it.
    pub tables: Vec<TableEntry>,
    /// Corlith's tables whose rows are not in the archive.
    pub left_out: Vec<String>,
    /// Tables in the database that are not Corlith's; nothing of them is in the archive.
    pub unknown_tables: Vec<String>,
    /// Uploaded files.
    pub files: Together,
    /// Files the database names that were not in their storage; at most a thousand are named.
    pub missing_files: u64,
    pub missing: Vec<String>,
    /// Files of installed plugins.
    pub plugins: Together,
    /// Settings of the server that help to set up another, for reading only. Never a secret.
    pub settings: serde_json::Value,
}

/// Adds up a [`Together`].
#[derive(Debug, Default)]
pub(crate) struct Adding {
    count: u64,
    bytes: u64,
    digest: Sha256,
}

impl Adding {
    pub fn add(&mut self, name: &str, sum: &Sum) {
        self.count += 1;
        self.bytes += sum.bytes;
        self.digest.update((name.len() as u64).to_le_bytes());
        self.digest.update(name.as_bytes());
        self.digest.update(sum.bytes.to_le_bytes());
        self.digest.update(sum.sha256);
    }

    pub fn total(self) -> Together {
        Together {
            count: self.count,
            bytes: self.bytes,
            sha256: hex::encode(self.digest.finalize()),
        }
    }
}

/// The length and digest of a part's contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sum {
    pub bytes: u64,
    pub sha256: [u8; 32],
}

/// Writes an archive beside where it is to be, and puts it there when it is complete.
pub(crate) struct ArchiveWriter {
    out: SealedWriter<BufWriter<tempfile::NamedTempFile>>,
    frame: Vec<u8>,
    bytes: u64,
    digest: Sha256,
}

impl fmt::Debug for ArchiveWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArchiveWriter").finish_non_exhaustive()
    }
}

impl ArchiveWriter {
    /// Begin an archive that will be `path`, which must not exist.
    pub fn create(path: &Path, key: Option<&Key>) -> Result<Self> {
        if path.symlink_metadata().is_ok() {
            return Err(exists(path));
        }
        let dir = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        // Readable by its owner only, and gone again unless it is completed.
        let file = tempfile::Builder::new()
            .prefix(".corlith-backup-")
            .tempfile_in(dir)
            .map_err(|error| Error::storage(format!("{}: {error}", dir.display())))?;
        Ok(Self {
            out: SealedWriter::new(BufWriter::new(file), key)?,
            frame: Vec::with_capacity(FRAME_WRITTEN),
            bytes: 0,
            digest: Sha256::new(),
        })
    }

    pub fn begin(&mut self, kind: Kind, name: &str) -> Result<()> {
        let len = u16::try_from(name.len())
            .ok()
            .filter(|len| usize::from(*len) <= MAX_NAME)
            .ok_or_else(|| Error::internal(format!("a part's name is too long: {name}")))?;
        self.bytes = 0;
        self.digest = Sha256::new();
        self.put(&[kind as u8])?;
        self.put(&len.to_le_bytes())?;
        self.put(name.as_bytes())
    }

    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.out.write_all(bytes).map_err(Error::storage)
    }

    pub fn write(&mut self, mut bytes: &[u8]) -> Result<()> {
        while !bytes.is_empty() {
            let taken = bytes.len().min(FRAME_WRITTEN - self.frame.len());
            self.frame.extend_from_slice(&bytes[..taken]);
            bytes = &bytes[taken..];
            if self.frame.len() == FRAME_WRITTEN {
                self.put_frame()?;
            }
        }
        Ok(())
    }

    fn put_frame(&mut self) -> Result<()> {
        let frame = std::mem::take(&mut self.frame);
        self.bytes += frame.len() as u64;
        self.digest.update(&frame);
        let small = zstd::bulk::compress(&frame, COMPRESSION).map_err(Error::storage)?;
        let stored = if small.len() < frame.len() {
            &small
        } else {
            &frame
        };
        for len in [frame.len(), stored.len()] {
            let len = u32::try_from(len).map_err(Error::internal)?;
            self.put(&len.to_le_bytes())?;
        }
        self.put(stored)?;
        self.frame = frame;
        self.frame.clear();
        Ok(())
    }

    pub fn end(&mut self) -> Result<Sum> {
        if !self.frame.is_empty() {
            self.put_frame()?;
        }
        let sum = Sum {
            bytes: self.bytes,
            sha256: self.digest.finalize_reset().into(),
        };
        self.put(&0_u32.to_le_bytes())?;
        self.put(&sum.bytes.to_le_bytes())?;
        self.put(&sum.sha256)?;
        Ok(sum)
    }

    /// Write `manifest`, and put the archive at `path`. Returns the digest of the manifest,
    /// which stands for everything in the archive.
    pub fn finish(mut self, manifest: &Manifest, path: &Path) -> Result<String> {
        let at = self.out.position();
        let text = serde_json::to_vec(manifest).map_err(Error::internal)?;
        self.begin(Kind::Manifest, "")?;
        self.write(&text)?;
        let sum = self.end()?;
        self.put(&at.to_le_bytes())?;
        let file = self
            .out
            .finish()?
            .into_inner()
            .map_err(|error| Error::storage(error.error()))?;
        file.as_file().sync_all().map_err(Error::storage)?;
        file.persist_noclobber(path).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                exists(path)
            } else {
                Error::storage(format!("{}: {}", path.display(), error.error))
            }
        })?;
        Ok(hex::encode(sum.sha256))
    }
}

fn exists(path: &Path) -> Error {
    Error::conflict(format!(
        "{} exists already; a backup never replaces a file",
        path.display()
    ))
}

/// An archive being read. Its parts come in their order; each is read to its end, where its
/// length and digest are compared.
pub struct Archive {
    input: SealedReader<File>,
    /// [`Self::own_key`].
    own: bool,
    manifest: Manifest,
    digest: String,
    /// Where the manifest begins: the end of the other parts.
    end: u64,
    frame: Vec<u8>,
    at: usize,
    open: bool,
    bytes: u64,
    running: Sha256,
    sum: Option<Sum>,
}

impl fmt::Debug for Archive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Archive")
            .field("digest", &self.digest)
            .finish_non_exhaustive()
    }
}

impl Archive {
    /// Open the archive at `path` and read its manifest. The rest is not looked at yet
    /// ([`crate::verify`]). `plain`: also one that is not encrypted although there is a key.
    pub fn open(path: &Path, key: Option<&Key>, plain: bool) -> Result<Self> {
        Self::read_from(file_at(path)?, key, plain, false)
    }

    /// [`Self::open`] with the key `named`, or without one with `own`, the backup key of the site
    /// that asks. Where the site's own opens the archive too, that is the one it is read with, so
    /// [`Self::own_key`] is said of the very file that is read from then on: it is opened once,
    /// and every chunk of it is proved by that key (seventieth review BK1).
    pub fn open_for_site(
        path: &Path,
        own: Option<&Key>,
        named: Option<&Key>,
        plain: bool,
    ) -> Result<Self> {
        let file = file_at(path)?;
        let opens = own.is_some_and(|own| {
            SealedReader::open(&file, Some(own), false).is_ok_and(|reader| reader.encrypted())
        });
        if !opens {
            return Self::read_from(file, named.or(own), plain, false);
        }
        if named.is_some() {
            // Whoever names a wrong key is told so.
            SealedReader::open(&file, named, plain)?;
        }
        Self::read_from(file, own, plain, true)
    }

    fn read_from(file: File, key: Option<&Key>, plain: bool, own: bool) -> Result<Self> {
        let input = SealedReader::open(file, key, plain)?;
        let mut archive = Self {
            end: input.len(),
            input,
            own,
            manifest: Manifest {
                format: FORMAT,
                corlith: String::new(),
                created: DateTime::UNIX_EPOCH,
                sanitised: false,
                database: String::new(),
                migrations: Vec::new(),
                tables: Vec::new(),
                left_out: Vec::new(),
                unknown_tables: Vec::new(),
                files: Together::default(),
                missing_files: 0,
                missing: Vec::new(),
                plugins: Together::default(),
                settings: serde_json::Value::Null,
            },
            digest: String::new(),
            frame: Vec::new(),
            at: 0,
            open: false,
            bytes: 0,
            running: Sha256::new(),
            sum: None,
        };
        let footer = archive
            .end
            .checked_sub(8)
            .ok_or_else(|| damaged("the backup has no manifest"))?;
        archive.input.go_to(footer);
        let start = u64::from_le_bytes(archive.fixed()?);
        if start >= footer {
            return Err(damaged("the backup has no manifest"));
        }
        archive.input.go_to(start);
        archive.end = footer;
        match archive.next_part()? {
            Some((Kind::Manifest, _)) => {}
            _ => return Err(damaged("the backup has no manifest")),
        }
        let mut text = Vec::new();
        archive
            .by_ref()
            .take(MAX_MANIFEST + 1)
            .read_to_end(&mut text)
            .map_err(|error| damaged(error.to_string()))?;
        if text.len() as u64 > MAX_MANIFEST {
            return Err(damaged("the manifest is too long"));
        }
        let sum = archive.end_part()?;
        if archive.input.position() != footer {
            return Err(damaged("something stands behind the manifest"));
        }
        if !fits_in_memory(&text) {
            return Err(damaged("the manifest holds too much"));
        }
        archive.manifest = serde_json::from_slice(&text)
            .map_err(|error| damaged(format!("the manifest cannot be read: {error}")))?;
        if archive.manifest.format != FORMAT {
            return Err(damaged("the manifest is one of another format"));
        }
        archive.digest = hex::encode(sum.sha256);
        archive.end = start;
        archive.rewind();
        Ok(archive)
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The digest of the manifest, which stands for everything in the archive.
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// How many bytes its parts take.
    pub(crate) fn stored(&self) -> u64 {
        self.end
    }

    pub fn encrypted(&self) -> bool {
        self.input.encrypted()
    }

    /// Whether the site's own backup key opened it ([`Self::open_for_site`]), so that nobody
    /// without that key wrote it. Only then does the head of the plugins' ledger come from it,
    /// into a site or into a copy: the head vouches for a ledger that anybody else could have
    /// written together with it.
    pub fn own_key(&self) -> bool {
        self.own
    }

    /// Begin again at the first part.
    pub(crate) fn rewind(&mut self) {
        self.go_back(0);
    }

    /// Where the next part begins, for [`Self::go_back`].
    pub(crate) fn here(&self) -> u64 {
        self.input.position()
    }

    /// Go to the part that begins at `at`.
    pub(crate) fn go_back(&mut self, at: u64) {
        self.input.go_to(at);
        self.open = false;
    }

    /// End the part being read, if there is one.
    pub(crate) fn end_open(&mut self) -> Result<()> {
        if self.open {
            self.end_part()?;
        }
        Ok(())
    }

    fn fixed<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        self.input
            .read_exact(&mut bytes)
            .map_err(|error| damaged(error.to_string()))?;
        Ok(bytes)
    }

    /// The next part, `None` after the last one. The one before must have been ended.
    pub(crate) fn next_part(&mut self) -> Result<Option<(Kind, String)>> {
        if self.open {
            return Err(Error::internal(
                "a part of the backup was not read to its end",
            ));
        }
        if self.input.position() >= self.end {
            return if self.input.position() == self.end {
                Ok(None)
            } else {
                Err(damaged("a part runs into the manifest"))
            };
        }
        let [kind] = self.fixed()?;
        let kind = Kind::of(kind).ok_or_else(|| damaged("a part is of no known kind"))?;
        let len = usize::from(u16::from_le_bytes(self.fixed()?));
        if len > MAX_NAME {
            return Err(damaged("a part's name is too long"));
        }
        let mut name = vec![0; len];
        self.input
            .read_exact(&mut name)
            .map_err(|error| damaged(error.to_string()))?;
        let name = String::from_utf8(name).map_err(|_| damaged("a part's name is not readable"))?;
        self.frame.clear();
        self.at = 0;
        self.bytes = 0;
        self.running = Sha256::new();
        self.sum = None;
        self.open = true;
        Ok(Some((kind, name)))
    }

    /// Get the next frame, or compare what the part's end says.
    fn next_frame(&mut self) -> Result<()> {
        let len = u32::from_le_bytes(self.fixed()?) as usize;
        self.at = 0;
        self.frame.clear();
        if len == 0 {
            let bytes = u64::from_le_bytes(self.fixed()?);
            let sha256: [u8; 32] = self.fixed()?;
            if bytes != self.bytes || sha256 != <[u8; 32]>::from(self.running.finalize_reset()) {
                return Err(damaged("a part is not what its end says"));
            }
            self.sum = Some(Sum { bytes, sha256 });
            return Ok(());
        }
        let stored = u32::from_le_bytes(self.fixed()?) as usize;
        if len > FRAME || stored > len || stored == 0 {
            return Err(damaged("a frame has an impossible length"));
        }
        let mut bytes = vec![0; stored];
        self.input
            .read_exact(&mut bytes)
            .map_err(|error| damaged(error.to_string()))?;
        if stored < len {
            // Never more than `len` bytes, whatever the compressed ones would become.
            bytes = zstd::bulk::decompress(&bytes, len)
                .map_err(|_| damaged("a frame cannot be decompressed"))?;
            if bytes.len() != len {
                return Err(damaged("a frame has another length than it says"));
            }
        }
        self.running.update(&bytes);
        self.bytes += len as u64;
        self.frame = bytes;
        Ok(())
    }

    /// Read what is left of the part and return its length and digest, compared.
    pub(crate) fn end_part(&mut self) -> Result<Sum> {
        loop {
            if let Some(sum) = self.sum {
                self.open = false;
                return Ok(sum);
            }
            self.next_frame()?;
        }
    }
}

fn file_at(path: &Path) -> Result<File> {
    File::open(path).map_err(|error| Error::storage(format!("{}: {error}", path.display())))
}

/// The contents of the part [`Archive::next_part`] returned.
impl Read for Archive {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        if into.is_empty() {
            return Ok(0);
        }
        while self.at == self.frame.len() {
            if self.sum.is_some() {
                return Ok(0);
            }
            self.next_frame()
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        }
        let there = &self.frame[self.at..];
        let taken = there.len().min(into.len());
        into[..taken].copy_from_slice(&there[..taken]);
        self.at += taken;
        Ok(taken)
    }
}
