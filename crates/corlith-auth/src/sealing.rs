//! Per-site keys and authenticated encryption under keys derived from them: the one sealing
//! mechanism of the site's secrets (two-step secrets, listing continuations).
//!
//! A [`SealingKey`] is 32 random bytes the application keeps (made once, like its other
//! per-site keys). Each purpose derives its own key from it, `HMAC-SHA-256(key, label)`, and
//! seals with AES-256-GCM under a random nonce, bound to associated data the caller names
//! (an account id, a listing and its query): a sealed value moved to another context, made
//! under another key or changed does not open.

use std::fmt;

use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use aws_lc_rs::hmac;
use corlith_core::{Error, Result};

/// Bytes of a nonce.
pub const NONCE_BYTES: usize = 12;
/// Bytes of an authentication tag.
pub const TAG_BYTES: usize = 16;

/// A per-site key: 32 random bytes. `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct SealingKey([u8; 32]);

impl fmt::Debug for SealingKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SealingKey([redacted])")
    }
}

impl SealingKey {
    /// A new random key.
    pub fn generate() -> Self {
        Self(rand::random())
    }

    /// The key stored as hex; `None` unless it is exactly 32 bytes.
    pub fn from_hex(text: &str) -> Option<Self> {
        let mut bytes = [0_u8; 32];
        hex::decode_to_slice(text.trim(), &mut bytes).ok()?;
        Some(Self(bytes))
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    /// The key for one purpose: HMAC-SHA-256(key, label).
    pub(crate) fn derive(&self, label: &[u8]) -> Vec<u8> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.0);
        hmac::sign(&key, label).as_ref().to_vec()
    }

    /// A digest of `text` under the key of `label`, in hex: the same for the same text, and nobody
    /// without the key can tell of a text they guess whether it is the one.
    pub fn digest(&self, label: &[u8], text: &[u8]) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.derive(label));
        hex::encode(hmac::sign(&key, text))
    }

    fn aead(&self, label: &[u8]) -> Result<RandomizedNonceKey> {
        RandomizedNonceKey::new(&AES_256_GCM, &self.derive(label))
            .map_err(|_| Error::internal("a sealing key could not be made"))
    }

    /// `plain` sealed under the key of `label`, bound to `aad`: nonce, ciphertext and tag.
    pub fn seal(&self, label: &[u8], aad: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
        let mut in_out = plain.to_vec();
        let nonce = self
            .aead(label)?
            .seal_in_place_append_tag(Aad::from(aad), &mut in_out)
            .map_err(|_| Error::internal("a value could not be sealed"))?;
        let mut out = nonce.as_ref().to_vec();
        out.extend_from_slice(&in_out);
        Ok(out)
    }

    /// What `sealed` holds, when it was sealed by [`seal`](Self::seal) under this key with
    /// `label` and `aad`, unchanged; `None` otherwise.
    pub fn open(&self, label: &[u8], aad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
        if sealed.len() <= NONCE_BYTES + TAG_BYTES {
            return None;
        }
        let (nonce, sealed) = sealed.split_at(NONCE_BYTES);
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let mut in_out = sealed.to_vec();
        let plain = self
            .aead(label)
            .ok()?
            .open_in_place(nonce, Aad::from(aad), &mut in_out)
            .ok()?;
        Some(plain.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_values_open_only_with_their_key_label_and_context() {
        let key = SealingKey::generate();
        let sealed = key.seal(b"purpose", b"context", b"value").expect("sealed");
        assert_eq!(
            key.open(b"purpose", b"context", &sealed).as_deref(),
            Some(&b"value"[..])
        );
        assert_eq!(key.open(b"other", b"context", &sealed), None);
        assert_eq!(key.open(b"purpose", b"elsewhere", &sealed), None);
        assert_eq!(
            SealingKey::generate().open(b"purpose", b"context", &sealed),
            None
        );
        let mut changed = sealed.clone();
        if let Some(last) = changed.last_mut() {
            *last ^= 1;
        }
        assert_eq!(key.open(b"purpose", b"context", &changed), None);
        assert_eq!(key.open(b"purpose", b"context", &sealed[..20]), None);
        assert_ne!(
            key.seal(b"purpose", b"context", b"value").expect("sealed"),
            sealed,
            "a random nonce each time"
        );
        assert_eq!(
            SealingKey::from_hex(&key.to_hex()).expect("round trip"),
            key
        );
        assert!(SealingKey::from_hex("zz").is_none());
        assert!(!format!("{key:?}").contains(&key.to_hex()));
    }

    #[test]
    fn digests_are_of_their_key_label_and_text() {
        let key = SealingKey::generate();
        let digest = key.digest(b"purpose", b"text");
        assert_eq!(digest, key.digest(b"purpose", b"text"));
        assert_eq!(digest.len(), 64);
        for other in [
            key.digest(b"other", b"text"),
            key.digest(b"purpose", b"texts"),
            SealingKey::generate().digest(b"purpose", b"text"),
        ] {
            assert_ne!(digest, other);
        }
    }
}
