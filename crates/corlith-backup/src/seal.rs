//! The outside of an archive: a header, then the contents in chunks of 64 KiB, each with 16
//! bytes that prove it.
//!
//! With a key a chunk is encrypted with AES-256-GCM. The encryption key is made for the one
//! archive (`HMAC-SHA-256(key, header)`, and the header holds 32 random bytes), so a nonce made
//! of the chunk's number never repeats. The nonce also says whether the chunk is the last one:
//! chunks left out, swapped, taken from another archive or cut off at the end do not open.
//! Without a key the 16 bytes are the beginning of a SHA-256 over the same things. That finds
//! damage; it does not stop anybody from writing an archive of their own.
//!
//! Chunks have one size, so any place in the contents is found without reading what is before.

use std::fmt;
use std::io::{self, Read, Seek, SeekFrom, Write};

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::hmac;
use corlith_core::{Error, Result};
use sha2::{Digest, Sha256};

use crate::damaged;

const MAGIC: &[u8; 16] = b"corlith-backup\r\n";
/// The version of the format this release writes, and the only one it reads.
pub const FORMAT: u16 = 1;
const HEADER: usize = 64;
const CHUNK: usize = 64 * 1024;
const TAG: usize = 16;
const ENCRYPTED: u8 = 1;

/// The secret backups are encrypted with. `Debug` never shows it.
#[derive(Clone)]
pub struct Key(Vec<u8>);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key([redacted])")
    }
}

impl Key {
    /// A key written as at least 64 hexadecimal digits.
    pub fn from_hex(text: &str) -> Result<Self> {
        let bytes = hex::decode(text.trim()).ok().filter(|key| key.len() >= 32);
        bytes.map(Self).ok_or_else(|| {
            Error::config(
                "a backup key is at least 64 hexadecimal digits (openssl rand -hex 32 makes one)",
            )
        })
    }
}

/// How the chunks of one archive are proved, and with a key hidden.
struct Seal {
    header: [u8; HEADER],
    key: Option<LessSafeKey>,
}

impl Seal {
    fn new(header: [u8; HEADER], key: Option<&Key>) -> Result<Self> {
        let key = key
            .map(|key| {
                let secret = hmac::Key::new(hmac::HMAC_SHA256, &key.0);
                UnboundKey::new(&AES_256_GCM, hmac::sign(&secret, &header).as_ref())
                    .map(LessSafeKey::new)
                    .map_err(|_| Error::internal("a backup's key could not be made"))
            })
            .transpose()?;
        Ok(Self { header, key })
    }

    fn nonce(index: u64, last: bool) -> [u8; 12] {
        let mut nonce = [0; 12];
        nonce[0] = u8::from(last);
        nonce[4..].copy_from_slice(&index.to_be_bytes());
        nonce
    }

    fn digest(&self, nonce: [u8; 12], data: &[u8]) -> [u8; TAG] {
        let digest = Sha256::new()
            .chain_update(self.header)
            .chain_update(nonce)
            .chain_update(data)
            .finalize();
        let mut tag = [0; TAG];
        tag.copy_from_slice(&digest[..TAG]);
        tag
    }

    fn close(&self, index: u64, last: bool, chunk: &mut Vec<u8>) -> io::Result<()> {
        let nonce = Self::nonce(index, last);
        match &self.key {
            Some(key) => key
                .seal_in_place_append_tag(
                    Nonce::assume_unique_for_key(nonce),
                    Aad::from(self.header),
                    chunk,
                )
                .map_err(|_| io::Error::other("a chunk of the backup could not be encrypted")),
            None => {
                let tag = self.digest(nonce, chunk);
                chunk.extend_from_slice(&tag);
                Ok(())
            }
        }
    }

    /// Whether `chunk` is the one that was closed as `index`; its tag is taken off.
    fn open(&self, index: u64, last: bool, chunk: &mut Vec<u8>) -> bool {
        let Some(len) = chunk.len().checked_sub(TAG) else {
            return false;
        };
        let nonce = Self::nonce(index, last);
        let good = match &self.key {
            Some(key) => key
                .open_in_place(
                    Nonce::assume_unique_for_key(nonce),
                    Aad::from(self.header),
                    chunk,
                )
                .is_ok(),
            None => self.digest(nonce, &chunk[..len]) == chunk[len..],
        };
        chunk.truncate(len);
        good
    }
}

/// Writes contents as sealed chunks. Nothing it wrote is an archive before [`Self::finish`].
pub(crate) struct SealedWriter<W: Write> {
    out: W,
    seal: Seal,
    index: u64,
    chunk: Vec<u8>,
}

impl<W: Write> SealedWriter<W> {
    pub fn new(mut out: W, key: Option<&Key>) -> Result<Self> {
        let mut header = [0; HEADER];
        header[..16].copy_from_slice(MAGIC);
        header[16..18].copy_from_slice(&FORMAT.to_le_bytes());
        header[18] = if key.is_some() { ENCRYPTED } else { 0 };
        header[32..].copy_from_slice(&rand::random::<[u8; 32]>());
        out.write_all(&header).map_err(Error::storage)?;
        Ok(Self {
            out,
            seal: Seal::new(header, key)?,
            index: 0,
            chunk: Vec::with_capacity(CHUNK + TAG),
        })
    }

    /// How many bytes of contents were written.
    pub fn position(&self) -> u64 {
        self.index * CHUNK as u64 + self.chunk.len() as u64
    }

    fn flush_chunk(&mut self, last: bool) -> io::Result<()> {
        self.seal.close(self.index, last, &mut self.chunk)?;
        self.out.write_all(&self.chunk)?;
        self.chunk.clear();
        self.index += 1;
        Ok(())
    }

    /// Close the last chunk and give back what was written to.
    pub fn finish(mut self) -> Result<W> {
        self.flush_chunk(true).map_err(Error::storage)?;
        Ok(self.out)
    }
}

impl<W: Write> Write for SealedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // A full chunk waits for the next byte: only then is it known not to be the last.
        if self.chunk.len() == CHUNK && !bytes.is_empty() {
            self.flush_chunk(false)?;
        }
        let taken = bytes.len().min(CHUNK - self.chunk.len());
        self.chunk.extend_from_slice(&bytes[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Reads the contents of an archive, each chunk only after it is proved.
pub(crate) struct SealedReader<R> {
    input: R,
    seal: Seal,
    chunks: u64,
    len: u64,
    at: u64,
    /// The chunk in `chunk`, if any.
    held: Option<u64>,
    chunk: Vec<u8>,
}

impl<R: Read + Seek> SealedReader<R> {
    /// Open the archive in `input`. `key` is used when the archive says it is encrypted; one
    /// that is not is refused while there is a key, unless `plain` allows it: whoever can change
    /// an encrypted backup could otherwise put one of their own in its place.
    pub fn open(mut input: R, key: Option<&Key>, plain: bool) -> Result<Self> {
        let size = input.seek(SeekFrom::End(0)).map_err(Error::storage)?;
        input.rewind().map_err(Error::storage)?;
        let mut header = [0; HEADER];
        if size < HEADER as u64 {
            return Err(damaged("the file is no Corlith backup"));
        }
        input.read_exact(&mut header).map_err(Error::storage)?;
        if &header[..16] != MAGIC {
            return Err(damaged("the file is no Corlith backup"));
        }
        let format = u16::from_le_bytes([header[16], header[17]]);
        if format != FORMAT {
            return Err(damaged(format!(
                "the backup has format {format}, and this release of Corlith reads format {FORMAT}"
            )));
        }
        let encrypted = match header[18] {
            0 => false,
            ENCRYPTED => true,
            _ => return Err(damaged("the backup's header is damaged")),
        };
        let key = match (encrypted, key) {
            (true, None) => {
                return Err(Error::config(
                    "the backup is encrypted: set backup.key (CORLITH_BACKUP__KEY) or give \
                     --key-file with the key it was made with",
                ));
            }
            (false, Some(_)) if !plain => {
                return Err(Error::conflict(
                    "the backup is not encrypted although a backup key is set, so nothing proves \
                     who made it. Add --unencrypted if you know where it comes from",
                ));
            }
            (true, key) => key,
            (false, _) => None,
        };
        let sealed = (CHUNK + TAG) as u64;
        let body = size - HEADER as u64;
        let chunks = body.div_ceil(sealed);
        let mut reader = Self {
            input,
            seal: Seal::new(header, key)?,
            chunks,
            len: body.saturating_sub(chunks * TAG as u64),
            at: 0,
            held: None,
            chunk: Vec::new(),
        };
        let Some(last) = chunks.checked_sub(1) else {
            return Err(damaged("the backup ends too early"));
        };
        // The last chunk first: a file cut off, and a wrong key, show at once.
        reader.load(last).map_err(|_| {
            damaged(if encrypted {
                "the backup does not open: the key is another one than it was made with, or the \
                 file is damaged or incomplete"
            } else {
                "the backup is damaged or incomplete"
            })
        })?;
        Ok(reader)
    }

    pub fn encrypted(&self) -> bool {
        self.seal.key.is_some()
    }

    /// How many bytes of contents there are.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn position(&self) -> u64 {
        self.at
    }

    /// Read on from `at`.
    pub fn go_to(&mut self, at: u64) {
        self.at = at;
    }

    fn load(&mut self, index: u64) -> io::Result<()> {
        if self.held == Some(index) {
            return Ok(());
        }
        self.held = None;
        let sealed = (CHUNK + TAG) as u64;
        self.input
            .seek(SeekFrom::Start(HEADER as u64 + index * sealed))?;
        self.chunk.clear();
        (&mut self.input)
            .take(sealed)
            .read_to_end(&mut self.chunk)?;
        if !self
            .seal
            .open(index, index + 1 == self.chunks, &mut self.chunk)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("chunk {} of the backup is damaged", index + 1),
            ));
        }
        self.held = Some(index);
        Ok(())
    }
}

impl<R: Read + Seek> Read for SealedReader<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.len || into.is_empty() {
            return Ok(0);
        }
        self.load(self.at / CHUNK as u64)?;
        let from = usize::try_from(self.at % CHUNK as u64).map_err(io::Error::other)?;
        let there = self.chunk.get(from..).unwrap_or_default();
        let taken = there.len().min(into.len());
        into[..taken].copy_from_slice(&there[..taken]);
        self.at += taken as u64;
        Ok(taken)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const LONG: usize = 3 * CHUNK + 100;

    fn contents(len: usize) -> Vec<u8> {
        (0..len).map(|at| (at / 7 % 251) as u8).collect()
    }

    fn key(digit: char) -> Key {
        Key::from_hex(&digit.to_string().repeat(64)).expect("a key")
    }

    fn sealed(contents: &[u8], key: Option<&Key>) -> Vec<u8> {
        let mut writer = SealedWriter::new(Vec::new(), key).expect("starts");
        writer.write_all(contents).expect("writes");
        assert_eq!(writer.position(), contents.len() as u64);
        writer.finish().expect("finishes")
    }

    fn opened(sealed: Vec<u8>, key: Option<&Key>) -> Result<Vec<u8>> {
        let mut reader = SealedReader::open(Cursor::new(sealed), key, false)?;
        let mut all = Vec::new();
        reader.read_to_end(&mut all).map_err(Error::storage)?;
        Ok(all)
    }

    #[test]
    fn contents_of_any_length_come_back() {
        for key in [None, Some(key('a'))] {
            for len in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, LONG] {
                let contents = contents(len);
                let sealed = sealed(&contents, key.as_ref());
                assert_eq!(opened(sealed, key.as_ref()).expect("opens"), contents);
            }
        }
        let shown = sealed(&contents(200), Some(&key('a')));
        assert!(!shown.windows(20).any(|part| part == &contents(20)[..]));
    }

    #[test]
    fn any_place_is_read_without_what_is_before() {
        let contents = contents(LONG);
        let sealed = sealed(&contents, Some(&key('a')));
        let mut reader =
            SealedReader::open(Cursor::new(sealed), Some(&key('a')), false).expect("opens");
        assert_eq!(reader.len(), LONG as u64);
        for at in [LONG - 5, CHUNK - 2, 0] {
            reader.go_to(at as u64);
            let mut five = [0; 5];
            reader.read_exact(&mut five).expect("reads");
            assert_eq!(five, contents[at..at + 5]);
        }
    }

    /// Every change of the file is found: cut off (also exactly between two chunks), chunks
    /// swapped or left out, any byte changed, chunks of another archive under the same key.
    #[test]
    fn a_changed_archive_does_not_open() {
        for key in [None, Some(key('a'))] {
            let contents = contents(LONG);
            let good = sealed(&contents, key.as_ref());
            let other = sealed(&contents, key.as_ref());
            let place = |chunk: usize| HEADER + chunk * (CHUNK + TAG);
            let mut changed = Vec::new();
            for end in [good.len() - 1, place(3), place(2), place(1), HEADER, 10, 0] {
                changed.push(good[..end].to_vec());
            }
            let mut swapped = good.clone();
            let (first, second) = swapped[HEADER..].split_at_mut(CHUNK + TAG);
            first.swap_with_slice(&mut second[..CHUNK + TAG]);
            changed.push(swapped);
            let mut shorter = good[..place(1)].to_vec();
            shorter.extend_from_slice(&good[place(2)..]);
            changed.push(shorter);
            let mut longer = good.clone();
            longer.push(0);
            changed.push(longer);
            let mut mixed = good.clone();
            mixed[place(1)..place(2)].copy_from_slice(&other[place(1)..place(2)]);
            changed.push(mixed);
            // The magic, the version, the flag, what is reserved, the salt, contents, a tag.
            for at in [0, 16, 18, 25, 40, place(0), place(2) - 1, good.len() - 1] {
                let mut flipped = good.clone();
                flipped[at] ^= 1;
                changed.push(flipped);
            }
            for (number, archive) in changed.into_iter().enumerate() {
                assert!(
                    opened(archive, key.as_ref()).is_err(),
                    "change {number} (encrypted: {}) was not found",
                    key.is_some()
                );
            }
        }
    }

    #[test]
    fn an_archive_opens_only_with_its_key() {
        let good = sealed(b"contents", Some(&key('a')));
        assert!(opened(good.clone(), Some(&key('b'))).is_err());
        assert!(opened(good, None).is_err());
        let plain = sealed(b"contents", None);
        assert!(
            opened(plain.clone(), Some(&key('a'))).is_err(),
            "with a key set, an archive without one is somebody else's"
        );
        assert!(SealedReader::open(Cursor::new(plain), Some(&key('a')), true).is_ok());
        assert!(!format!("{:?}", key('a')).contains("aa"));
        assert!(Key::from_hex("abc").is_err() && Key::from_hex(&"a".repeat(62)).is_err());
    }
}
