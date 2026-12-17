//! Storage keys: where an object lives inside a storage backend.
//!
//! Keys are generated here, never taken from user input: originals live under
//! `files/<2 hex>/<file id>`, derivatives under `renditions/<rendition>/<digest>/<file id>.<ext>`.
//! [`StorageKey::parse`] accepts only that alphabet (`[a-z0-9_-]` segments with at most
//! one inner dot, no empty, `.` or `..` segment, no leading slash, at most
//! [`MAX_SEGMENTS`] segments and [`MAX_KEY_BYTES`] bytes), so a key read back from the
//! database cannot address anything outside a backend's root either.

use std::fmt;
use std::path::{Path, PathBuf};

use corlith_core::{Error, Identifier, Result, msg};
use uuid::Uuid;

/// Longest key, in bytes (the `files.storage_key` column holds 512 characters).
pub const MAX_KEY_BYTES: usize = 512;
/// Most path segments in a key.
pub const MAX_SEGMENTS: usize = 8;
const MAX_SEGMENT_BYTES: usize = 128;

/// A validated storage key. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StorageKey(String);

impl StorageKey {
    /// Validate a key (e.g. one read back from the database).
    pub fn parse(value: &str) -> Result<Self> {
        let invalid = || Error::invalid("storage_key", msg!("media-key-invalid"));
        if value.is_empty() || value.len() > MAX_KEY_BYTES {
            return Err(invalid());
        }
        let segments: Vec<&str> = value.split('/').collect();
        if segments.len() > MAX_SEGMENTS || !segments.iter().all(|s| segment_ok(s)) {
            return Err(invalid());
        }
        Ok(Self(value.to_owned()))
    }

    /// Where the original of file `id` is stored.
    pub fn original(id: Uuid) -> Self {
        let id = id.simple().to_string();
        Self(format!("files/{}/{id}", &id[..2]))
    }

    /// Where the derivative of file `id` for `rendition` (whose definition hashes to
    /// `digest`, hex) is stored.
    pub fn derivative(
        rendition: &Identifier,
        digest: &str,
        id: Uuid,
        extension: &str,
    ) -> Result<Self> {
        Self::parse(&format!(
            "renditions/{rendition}/{digest}/{}.{extension}",
            id.simple()
        ))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The key as a path below `root`: one component per segment, so it can never leave
    /// `root` (no segment is empty, `.`, `..`, absolute or carries a separator).
    pub fn path_below(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        for segment in self.0.split('/') {
            path.push(segment);
        }
        path
    }
}

fn segment_ok(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    let dots = bytes.iter().filter(|b| **b == b'.').count();
    !segment.is_empty()
        && segment.len() <= MAX_SEGMENT_BYTES
        && bytes.iter().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.')
        })
        && dots <= 1
        && !segment.starts_with('.')
        && !segment.ends_with('.')
}

impl fmt::Display for StorageKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Component;

    use proptest::prelude::*;

    use super::*;

    #[test]
    fn generated_keys_are_valid() {
        let id = Uuid::now_v7();
        let original = StorageKey::original(id);
        assert!(original.as_str().starts_with("files/"));
        assert_eq!(
            StorageKey::parse(original.as_str()).ok(),
            Some(original.clone())
        );
        assert_eq!(original.to_string(), original.as_str());
        let rendition = Identifier::new("thumbnail").expect("valid");
        let derivative = StorageKey::derivative(&rendition, "0a1b2c", id, "webp").expect("valid");
        assert!(derivative.as_str().ends_with(".webp"));
        assert!(StorageKey::derivative(&rendition, "../x", id, "webp").is_err());
    }

    #[test]
    fn hostile_keys_are_refused() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../b",
            "a/./b",
            "a//b",
            "a/",
            "a\\b",
            "C:/x",
            "a/b\0c",
            ".hidden",
            "a/..",
            "x.",
            "a.b.c",
            "UPPER",
            "a b",
            "%2e%2e",
            "a/b/c/d/e/f/g/h/i",
        ] {
            assert!(StorageKey::parse(bad).is_err(), "{bad:?}");
        }
        assert!(StorageKey::parse(&"a".repeat(129)).is_err());
        assert!(StorageKey::parse(&format!("{}/x", "a/".repeat(300))).is_err());
    }

    proptest! {
        /// Whatever string is offered, an accepted key's path stays strictly below the
        /// root and contains only normal components.
        #[test]
        fn accepted_keys_never_escape_the_root(raw in "[a-z0-9_./\\\\:-]{0,40}|\\PC{0,40}") {
            let root = Path::new("/srv/files");
            if let Ok(key) = StorageKey::parse(&raw) {
                let path = key.path_below(root);
                prop_assert!(path.starts_with(root));
                prop_assert!(path != root);
                let below = path.strip_prefix(root).expect("below the root");
                prop_assert!(below.components().all(|c| matches!(c, Component::Normal(_))));
            }
        }

        #[test]
        fn originals_round_trip(bytes in any::<u128>()) {
            let key = StorageKey::original(Uuid::from_u128(bytes));
            prop_assert_eq!(StorageKey::parse(key.as_str()).ok(), Some(key));
        }
    }
}
