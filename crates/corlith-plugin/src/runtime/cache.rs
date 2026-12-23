//! The persistent compile cache, wrapped so a bad entry can never run.
//!
//! wasmtime cannot load compiled code without `unsafe` except through its own on-disk
//! cache (feature `cache`), which keys entries by a hash of the component bytes, the
//! engine configuration and the wasmtime version, so an upgrade or configuration change
//! simply misses. What it does not do is check an entry's *contents*: a corrupted or
//! tampered file would be loaded as machine code. So wasmtime never sees the persistent
//! store directly:
//!
//! * The store (`<dir>/artifacts/<component sha256>/<entry sha256>`) is content-addressed,
//!   bound to the component it was compiled from, and written only by this module. An
//!   entry is used only when the caller passes a [`CachedArtifact`] vouching for it (the
//!   plugin manager keeps it in the plugin's state record, beside the digests of the
//!   installed files) and only for the component that record names.
//! * wasmtime's cache directory is a private, per-process working directory. Before each
//!   compile it is emptied; at most the one vouched-for entry is copied in, after its
//!   digest and its decompressed code have been checked.
//! * After loading, the code wasmtime actually loaded (`Component::serialize`) must equal
//!   the checked code; otherwise the component is dropped before any of it runs and the
//!   wasm is compiled afresh. This also covers an entry swapped between the check and the
//!   load, and an entry that is stale for this engine (wasmtime then compiles anew).
//! * After a fresh compile, the entry wasmtime wrote is recorded only if its decompressed
//!   contents equal the code just compiled in memory.
//!
//! Residual risk (documented): an attacker able to write the private working directory
//! *during* a compile can make wasmtime parse (not run) a forged entry. Such an attacker
//! already has the server's own file permissions.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use corlith_core::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wasmtime::component::Component;
use wasmtime::{Cache, CacheConfig, Engine};

/// Largest decompressed cache entry accepted.
const MAX_CODE_BYTES: u64 = 256 * 1024 * 1024;
const STORE_DIR: &str = "artifacts";
const WORK_DIR: &str = "work";
/// Where wasmtime keeps entries inside its cache directory.
const MODULES_DIR: &str = "modules";
/// Where what wasmtime must not find again waits to be deleted, beside [`MODULES_DIR`].
const DISCARDED_DIR: &str = "discarded";

/// A compile-cache entry, as vouched for by the caller's trusted state.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachedArtifact {
    /// Where wasmtime looks for the entry, relative to its cache directory (it encodes
    /// the wasmtime version and a hash of the component and engine configuration).
    pub key: String,
    /// SHA-256 (hex) of the entry's bytes.
    pub sha256: String,
    /// SHA-256 (hex) of the component the entry was compiled from.
    pub component_sha256: String,
}

/// Counters of what the compile cache did, for diagnostics and tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct CompileCacheStats {
    /// Components loaded from a verified cache entry.
    pub hits: u64,
    /// Components compiled from scratch.
    pub compiled: u64,
    /// Vouched-for entries that were refused (corrupt, tampered with, for another
    /// component, or loading different code than checked): each one was recompiled.
    pub rejected: u64,
}

pub(crate) struct DiskCache {
    store: PathBuf,
    work: PathBuf,
    lock: Mutex<()>,
    hits: AtomicU64,
    compiled: AtomicU64,
    rejected: AtomicU64,
}

impl std::fmt::Debug for DiskCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiskCache")
            .field("store", &self.store)
            .field("work", &self.work)
            .finish_non_exhaustive()
    }
}

impl Drop for DiskCache {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.work);
    }
}

fn storage(what: &str, error: impl std::fmt::Display) -> Error {
    Error::storage(format!("plugin compile cache: {what}: {error}"))
}

fn hex_digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn is_hex_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `modules/<compiler>/<hash>`: plain names only, so a key can never leave the directory.
fn is_valid_key(key: &str) -> bool {
    let parts: Vec<&str> = key.split('/').collect();
    key.len() <= 512
        && (2..=4).contains(&parts.len())
        && parts.first() == Some(&MODULES_DIR)
        && parts.iter().all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part.len() <= 128
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
}

/// Decompress an entry, refusing anything that inflates beyond [`MAX_CODE_BYTES`].
fn decompress(bytes: &[u8]) -> Option<Vec<u8>> {
    decompress_at_most(bytes, MAX_CODE_BYTES)
}

fn decompress_at_most(bytes: &[u8], limit: u64) -> Option<Vec<u8>> {
    let decoder = zstd::stream::read::Decoder::new(bytes).ok()?;
    let mut code = Vec::new();
    decoder.take(limit + 1).read_to_end(&mut code).ok()?;
    (code.len() as u64 <= limit).then_some(code)
}

fn loaded_code_digest(component: &Component) -> Option<[u8; 32]> {
    component
        .serialize()
        .ok()
        .map(|code| Sha256::digest(&code).into())
}

/// Why a vouched-for entry was not staged.
enum Unstaged {
    /// Not in the store (never written here, or pruned): an ordinary miss.
    Absent,
    /// Present but wrong, or the record itself is malformed or for another component.
    Refused(String),
}

/// Rename the directory `from`. Windows refuses that while a file in it is open, as wasmtime's own
/// thread has one for a moment; it is asked again for up to a second.
fn move_aside(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut left = if cfg!(windows) { 200 } else { 0 };
    loop {
        match std::fs::rename(from, to) {
            Err(error) if left > 0 && error.kind() == std::io::ErrorKind::PermissionDenied => {
                left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            outcome => return outcome,
        }
    }
}

impl DiskCache {
    /// Open (creating) the cache under `dir`, returning it and the wasmtime cache that
    /// must be installed in the engine configuration.
    pub(crate) fn open(dir: &Path) -> Result<(Self, Cache)> {
        let store = dir.join(STORE_DIR);
        std::fs::create_dir_all(&store).map_err(|error| storage("create store", error))?;
        let suffix: u64 = rand::random();
        let work = dir
            .join(WORK_DIR)
            .join(format!("{}-{suffix:016x}", std::process::id()));
        std::fs::create_dir_all(&work).map_err(|error| storage("create work dir", error))?;
        let mut config = CacheConfig::new();
        config.with_directory(&work);
        let cache = Cache::new(config).map_err(|error| storage("start wasmtime cache", error))?;
        Ok((
            Self {
                store,
                work,
                lock: Mutex::new(()),
                hits: AtomicU64::new(0),
                compiled: AtomicU64::new(0),
                rejected: AtomicU64::new(0),
            },
            cache,
        ))
    }

    pub(crate) fn stats(&self) -> CompileCacheStats {
        CompileCacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            compiled: self.compiled.load(Ordering::Relaxed),
            rejected: self.rejected.load(Ordering::Relaxed),
        }
    }

    /// Compile `wasm`, loading it from the store if `trusted` names a valid entry for it,
    /// and return the entry to vouch for from now on (if one could be recorded).
    pub(crate) fn compile(
        &self,
        engine: &Engine,
        wasm: &[u8],
        trusted: Option<&CachedArtifact>,
        compile_error: fn(wasmtime::Error) -> Error,
    ) -> Result<(Component, Option<CachedArtifact>)> {
        let _serialized = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let component_sha256 = hex_digest(wasm);
        if let Some(trusted) = trusted {
            match self.stage(trusted, &component_sha256) {
                Ok(expected) => {
                    let component = Component::new(engine, wasm).map_err(compile_error)?;
                    if loaded_code_digest(&component) == Some(expected) {
                        self.hits.fetch_add(1, Ordering::Relaxed);
                        return Ok((component, Some(trusted.clone())));
                    }
                    // Stale for this engine (wasmtime missed and compiled anew) or swapped
                    // after the check; either way this code is not the code we checked.
                    drop(component);
                    self.refuse(trusted, "the loaded code differs from the checked entry");
                }
                Err(Unstaged::Absent) => {}
                Err(Unstaged::Refused(why)) => self.refuse(trusted, &why),
            }
        }
        self.clear_work()?;
        let component = Component::new(engine, wasm).map_err(compile_error)?;
        self.compiled.fetch_add(1, Ordering::Relaxed);
        let artifact = self.record(&component, component_sha256);
        Ok((component, artifact))
    }

    /// Forget a store entry (when no record vouches for it any more).
    pub(crate) fn remove(&self, artifact: &CachedArtifact) {
        if is_hex_digest(&artifact.sha256) && is_hex_digest(&artifact.component_sha256) {
            let dir = self.store.join(&artifact.component_sha256);
            let _ = std::fs::remove_file(dir.join(&artifact.sha256));
            // Only succeeds once the directory is empty.
            let _ = std::fs::remove_dir(dir);
        }
    }

    fn refuse(&self, artifact: &CachedArtifact, why: &str) {
        self.rejected.fetch_add(1, Ordering::Relaxed);
        tracing::warn!(
            key = %artifact.key,
            sha256 = %artifact.sha256,
            reason = why,
            "plugin compile cache entry not used; recompiling"
        );
        self.remove(artifact);
    }

    /// Empty the directory wasmtime reads entries from. It is moved aside in one step and deleted
    /// there: wasmtime's own thread writes statistics beside an entry some time after a compile,
    /// and a file it adds while a directory is deleted makes that fail ("Directory not empty").
    fn clear_work(&self) -> Result<()> {
        let discarded = self.work.join(DISCARDED_DIR);
        std::fs::create_dir_all(&discarded).map_err(|error| storage("clear work dir", error))?;
        let suffix: u64 = rand::random();
        let aside = discarded.join(format!("{suffix:016x}"));
        match move_aside(&self.work.join(MODULES_DIR), &aside) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            // Fail closed: an entry that cannot be removed could be loaded unchecked.
            Err(error) => return Err(storage("clear work dir", error)),
        }
        // Nothing reads what is there: what cannot be deleted now is the next time.
        let _ = std::fs::remove_dir_all(discarded);
        Ok(())
    }

    /// Empty the working directory and copy the vouched-for entry into it, returning the
    /// SHA-256 of the code it contains.
    fn stage(
        &self,
        trusted: &CachedArtifact,
        component_sha256: &str,
    ) -> std::result::Result<[u8; 32], Unstaged> {
        if !is_valid_key(&trusted.key)
            || !is_hex_digest(&trusted.sha256)
            || !is_hex_digest(&trusted.component_sha256)
        {
            return Err(Unstaged::Refused("malformed record".to_owned()));
        }
        if trusted.component_sha256 != component_sha256 {
            return Err(Unstaged::Refused(
                "the record is for a different component".to_owned(),
            ));
        }
        self.clear_work()
            .map_err(|error| Unstaged::Refused(error.to_string()))?;
        let path = self.store.join(component_sha256).join(&trusted.sha256);
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(Unstaged::Absent);
            }
            Err(error) => return Err(Unstaged::Refused(error.to_string())),
        };
        if hex_digest(&bytes) != trusted.sha256 {
            return Err(Unstaged::Refused("digest mismatch".to_owned()));
        }
        let code = decompress(&bytes).ok_or_else(|| Unstaged::Refused("corrupt".to_owned()))?;
        let target = self.work.join(&trusted.key);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| Unstaged::Refused(error.to_string()))?;
        }
        std::fs::write(&target, &bytes).map_err(|error| Unstaged::Refused(error.to_string()))?;
        Ok(Sha256::digest(&code).into())
    }

    /// Record the entry wasmtime just wrote for `component`, if it holds exactly its code.
    fn record(&self, component: &Component, component_sha256: String) -> Option<CachedArtifact> {
        let code = component.serialize().ok()?;
        let written = self.written_entries();
        let [(key, path)] = written.as_slice() else {
            tracing::debug!(
                entries = written.len(),
                "no single compile cache entry to record"
            );
            return None;
        };
        let bytes = std::fs::read(path).ok()?;
        if decompress(&bytes).as_deref() != Some(code.as_slice()) {
            tracing::warn!(%key, "compile cache entry does not match the compiled code; not recorded");
            return None;
        }
        let sha256 = hex_digest(&bytes);
        let dir = self.store.join(&component_sha256);
        let stored = dir.join(&sha256);
        if !stored.is_file() {
            let suffix: u64 = rand::random();
            let temporary = dir.join(format!(".tmp-{suffix:016x}"));
            let written = std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&temporary, &bytes))
                .and_then(|()| std::fs::rename(&temporary, &stored));
            if let Err(error) = written {
                let _ = std::fs::remove_file(&temporary);
                tracing::warn!(%error, "could not store compile cache entry");
                return None;
            }
        }
        Some(CachedArtifact {
            key: key.clone(),
            sha256,
            component_sha256,
        })
    }

    /// Entry files in the working directory as `(key, path)` (wasmtime's statistics and
    /// temporary files contain a `.` and are skipped).
    fn written_entries(&self) -> Vec<(String, PathBuf)> {
        let mut entries = Vec::new();
        let mut stack = vec![(self.work.join(MODULES_DIR), MODULES_DIR.to_owned())];
        while let Some((dir, prefix)) = stack.pop() {
            let Ok(listing) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in listing.flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                let key = format!("{prefix}/{name}");
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => stack.push((entry.path(), key)),
                    Ok(kind) if kind.is_file() && !name.contains('.') && is_valid_key(&key) => {
                        entries.push((key, entry.path()));
                    }
                    _ => {}
                }
            }
        }
        entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_digests_are_strictly_shaped() {
        for good in [
            "modules/wasmtime-51.0.1/AbC-_09",
            "modules/x",
            "modules/a/b/c",
        ] {
            assert!(is_valid_key(good), "{good}");
        }
        for bad in [
            "",
            "modules",
            "modules/",
            "modules/../x",
            "modules/./x",
            "modules/.hidden",
            "other/x",
            "/modules/x",
            "modules\\x",
            "modules/a/b/c/d",
            "modules/x:y",
            "modules//x",
        ] {
            assert!(!is_valid_key(bad), "{bad:?}");
        }
        assert!(is_hex_digest(&"a".repeat(64)));
        assert!(!is_hex_digest(&"A".repeat(64)));
        assert!(!is_hex_digest(&"a".repeat(63)));
        assert!(!is_hex_digest(&format!("{}/", "a".repeat(63))));
    }

    /// wasmtime's cache has a thread of its own that writes statistics beside an entry some time
    /// after a compile: also while the directory is emptied for the next.
    #[test]
    fn the_work_directory_is_emptied_while_wasmtime_writes_into_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (disk, _cache) = DiskCache::open(dir.path()).expect("opens");
        let entries = disk.work.join(MODULES_DIR).join("wasmtime");
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            for writer in 0..4 {
                let (entries, stop) = (&entries, &stop);
                scope.spawn(move || {
                    for n in 0u64..200_000 {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        // As wasmtime does: into the directory if it is there.
                        let _ = std::fs::write(entries.join(format!("{writer}-{n}.stats")), "x");
                        // Without a moment in which none is open Windows never lets go.
                        if cfg!(windows) {
                            std::thread::sleep(std::time::Duration::from_millis(1));
                        }
                    }
                });
            }
            let mut failed = Vec::new();
            for _ in 0..200 {
                // A compile makes both.
                let made = std::fs::create_dir_all(&entries)
                    .and_then(|()| std::fs::write(entries.join("entry"), "code"));
                failed.extend(made.map_err(|error| storage("make", error)).err());
                failed.extend(disk.clear_work().err());
                if entries.join("entry").exists() {
                    failed.push(Error::internal("an entry is left"));
                }
            }
            stop.store(true, Ordering::Relaxed);
            assert!(
                failed.is_empty(),
                "{} of 200: {:?}",
                failed.len(),
                failed.first()
            );
        });
        // What was moved aside does not pile up.
        disk.clear_work().expect("clears");
        assert!(!disk.work.join(DISCARDED_DIR).exists());
    }

    #[test]
    fn an_entry_swapped_after_the_check_is_caught_before_it_runs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (disk, cache) = DiskCache::open(dir.path()).expect("opens");
        let mut config = wasmtime::Config::new();
        config.wasm_component_model(true).cache(Some(cache));
        let engine = Engine::new(&config).expect("engine");
        let fail = |error: wasmtime::Error| Error::internal(error.to_string());
        let hello = crate::testing::example_guest("hello").expect("hello");
        let hostile = crate::testing::example_guest("hostile").expect("hostile");
        let (_, hello_entry) = disk.compile(&engine, &hello, None, fail).expect("compiles");
        let (_, hostile_entry) = disk
            .compile(&engine, &hostile, None, fail)
            .expect("compiles");
        let (hello_entry, hostile_entry) = (
            hello_entry.expect("recorded"),
            hostile_entry.expect("recorded"),
        );
        let stored = |entry: &CachedArtifact| {
            std::fs::read(disk.store.join(&entry.component_sha256).join(&entry.sha256))
                .expect("stored entry")
        };

        // Check and stage hello's entry, then swap in hostile's (itself valid) entry before
        // wasmtime reads it.
        let Ok(expected) = disk.stage(&hello_entry, &hello_entry.component_sha256) else {
            panic!("hello's entry stages");
        };
        let swapped = stored(&hostile_entry);
        std::fs::write(disk.work.join(&hello_entry.key), &swapped).expect("swap");
        let component = Component::new(&engine, &hello).expect("wasmtime loads the swap");
        // wasmtime really loaded the swapped code: the post-load check is what stops it.
        let hostile_code: [u8; 32] = Sha256::digest(decompress(&swapped).expect("zstd")).into();
        assert_eq!(loaded_code_digest(&component), Some(hostile_code));
        assert_ne!(loaded_code_digest(&component), Some(expected));
        drop(component);

        // Records pairing hello with another component's entry are refused or miss; both
        // end in a fresh compile of hello.
        let hello_code: [u8; 32] =
            Sha256::digest(decompress(&stored(&hello_entry)).expect("zstd")).into();
        for (forged, rejected) in [
            // Claims to be hostile's entry: not for this component.
            (hostile_entry.clone(), 1),
            // Claims hello, names hostile's entry: not in hello's part of the store.
            (
                CachedArtifact {
                    key: hello_entry.key.clone(),
                    sha256: hostile_entry.sha256.clone(),
                    component_sha256: hello_entry.component_sha256.clone(),
                },
                0,
            ),
        ] {
            let before = disk.stats();
            let (component, recorded) = disk
                .compile(&engine, &hello, Some(&forged), fail)
                .expect("recompiles");
            assert_eq!(disk.stats().rejected - before.rejected, rejected);
            assert_eq!(disk.stats().compiled - before.compiled, 1);
            assert_eq!(recorded.as_ref(), Some(&hello_entry));
            assert_eq!(loaded_code_digest(&component), Some(hello_code));
        }
        // Removing an entry with a malformed digest touches nothing; a real one goes.
        disk.remove(&CachedArtifact {
            key: "modules/x".into(),
            sha256: "../../plugins.json".into(),
            component_sha256: hello_entry.component_sha256.clone(),
        });
        disk.remove(&hostile_entry);
        assert!(!disk.store.join(&hostile_entry.component_sha256).exists());
        drop(disk);
    }

    #[test]
    fn decompression_is_bounded() {
        let small = zstd::encode_all(&b"code"[..], 1).expect("encodes");
        assert_eq!(decompress(&small).as_deref(), Some(&b"code"[..]));
        assert!(decompress(b"not zstd").is_none());
        // A bomb: far more than the ceiling from a few bytes; reading stops at the limit.
        let bomb = zstd::encode_all(std::io::repeat(0).take(64 * 1024 * 1024), 1).expect("encodes");
        assert!(bomb.len() < 64 * 1024, "{}", bomb.len());
        assert!(decompress_at_most(&bomb, 1024 * 1024).is_none());
        assert!(decompress_at_most(&small, 4).is_some());
        assert!(decompress_at_most(&small, 3).is_none());
    }
}
