//! Signed URLs: HMAC-SHA-256 over a purpose, a resource and an optional expiry.
//!
//! Private files are served only through a signed, expiring URL (or a route that checks
//! access itself), and image derivatives only through URLs the site signed, so nobody can
//! ask for arbitrary derivatives to burn CPU and disk. The key is supplied by the caller
//! (derive it from the site secret); verification is constant time.
//!
//! * **Key separation.** Each purpose MACs with its own key, derived from the master key
//!   and the purpose name, so a signature made for one purpose is meaningless for another
//!   even if the resource strings coincided.
//! * **Exact bytes.** The MAC covers the resource and the expiry in their canonical
//!   spelling, and [`Signature::from_query`] accepts only that spelling (decimal expiry
//!   without sign or leading zeros, an unpadded 43-character MAC), so one signed URL has
//!   exactly one valid form.
//! * **Bounded lifetime.** An expiring signature may lie at most
//!   [`UrlSigner::max_lifetime`] in the future, when signed and again when verified, so a
//!   leaked "private" link cannot be made to last for years.

use std::fmt;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::{Error, Result, msg};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// Shortest key accepted, in bytes.
pub const MIN_KEY_BYTES: usize = 32;
/// Default [`UrlSigner::max_lifetime`]: seven days.
pub const DEFAULT_MAX_LIFETIME: Duration = Duration::from_secs(7 * 24 * 3600);
/// Length of an encoded MAC (32 bytes, URL-safe base64 without padding).
const MAC_CHARS: usize = 43;

/// What a signature covers: purpose and resource exactly, and the expiry if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// Unix seconds; `None` for a signature that does not expire.
    pub expires: Option<i64>,
    /// URL-safe base64 of the MAC.
    pub value: String,
}

impl Signature {
    /// `expires=<unix>&sig=<mac>` (or just `sig=<mac>`), ready for a query string.
    pub fn query(&self) -> String {
        match self.expires {
            Some(expires) => format!("expires={expires}&sig={}", self.value),
            None => format!("sig={}", self.value),
        }
    }

    /// Read `expires` and `sig` back from a query string; other parameters are ignored.
    /// Only the canonical spelling [`query`](Self::query) produces is accepted.
    pub fn from_query(query: &str) -> Result<Self> {
        let mut expires = None;
        let mut value = None;
        for pair in query.split('&') {
            let (name, raw) = pair.split_once('=').unwrap_or((pair, ""));
            match name {
                "expires" if expires.is_none() => expires = Some(canonical_expiry(raw)?),
                "sig" if value.is_none() => value = Some(canonical_mac(raw)?),
                "expires" | "sig" => return Err(denied()),
                _ => {}
            }
        }
        Ok(Self {
            expires,
            value: value.ok_or_else(denied)?,
        })
    }
}

/// Decimal digits, no sign, no leading zero (except `0` itself).
fn canonical_expiry(raw: &str) -> Result<i64> {
    let digits = !raw.is_empty() && raw.len() <= 19 && raw.bytes().all(|b| b.is_ascii_digit());
    if !digits || (raw.len() > 1 && raw.starts_with('0')) {
        return Err(denied());
    }
    raw.parse::<i64>().map_err(|_| denied())
}

/// Exactly an unpadded URL-safe base64 encoding of a 32-byte MAC.
fn canonical_mac(raw: &str) -> Result<String> {
    let alphabet = raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if raw.len() != MAC_CHARS || !alphabet {
        return Err(denied());
    }
    // The last character carries 4 padding bits that must be zero for the encoding to be
    // the canonical one.
    let decoded = URL_SAFE_NO_PAD.decode(raw).map_err(|_| denied())?;
    if URL_SAFE_NO_PAD.encode(&decoded) != raw {
        return Err(denied());
    }
    Ok(raw.to_owned())
}

fn denied() -> Error {
    Error::access_denied("invalid or expired signature")
}

/// Signs and verifies URLs with one master key (a separate derived key per purpose).
#[derive(Clone)]
pub struct UrlSigner {
    key: Vec<u8>,
    max_lifetime: Duration,
}

impl fmt::Debug for UrlSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UrlSigner")
            .field("max_lifetime", &self.max_lifetime)
            .finish_non_exhaustive()
    }
}

impl UrlSigner {
    /// A signer with `key` (at least [`MIN_KEY_BYTES`] bytes of secret material) and the
    /// default maximum lifetime ([`DEFAULT_MAX_LIFETIME`]).
    pub fn new(key: &[u8]) -> Result<Self> {
        if key.len() < MIN_KEY_BYTES {
            return Err(Error::config(format!(
                "the URL signing key must be at least {MIN_KEY_BYTES} bytes"
            )));
        }
        Ok(Self {
            key: key.to_vec(),
            max_lifetime: DEFAULT_MAX_LIFETIME,
        })
    }

    /// The furthest ahead an expiring signature may lie (at least one second).
    pub fn with_max_lifetime(mut self, lifetime: Duration) -> Self {
        self.max_lifetime = lifetime.max(Duration::from_secs(1));
        self
    }

    pub fn max_lifetime(&self) -> Duration {
        self.max_lifetime
    }

    /// The key for `purpose`: HMAC(master, label ‖ purpose).
    fn purpose_key(&self, purpose: &str) -> Result<Vec<u8>> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).map_err(Error::internal)?;
        mac.update(b"corlith-url-key-v2\0");
        mac.update(purpose.as_bytes());
        Ok(mac.finalize().into_bytes().to_vec())
    }

    fn mac(&self, purpose: &str, resource: &str, expires: Option<i64>) -> Result<Hmac<Sha256>> {
        if purpose.contains('\0') || resource.contains('\0') {
            return Err(Error::invalid("resource", msg!("media-signing-nul")));
        }
        let key = self.purpose_key(purpose)?;
        let mut mac = Hmac::<Sha256>::new_from_slice(&key).map_err(Error::internal)?;
        mac.update(b"corlith-url-v2\0");
        mac.update(resource.as_bytes());
        mac.update(b"\0");
        match expires {
            Some(at) => mac.update(at.to_string().as_bytes()),
            None => mac.update(b"-"),
        }
        Ok(mac)
    }

    fn latest(&self, now: DateTime<Utc>) -> i64 {
        let lifetime = TimeDelta::from_std(self.max_lifetime).unwrap_or(TimeDelta::MAX);
        now.checked_add_signed(lifetime)
            .map_or(i64::MAX, |at| at.timestamp())
    }

    /// Sign `resource` for `purpose`, valid until `expires` (or forever). An expiry more
    /// than [`max_lifetime`](Self::max_lifetime) after `now` is refused.
    pub fn sign_at(
        &self,
        purpose: &str,
        resource: &str,
        expires: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> Result<Signature> {
        let expires = expires.map(|at| at.timestamp());
        if let Some(at) = expires
            && (at > self.latest(now) || at < 0)
        {
            return Err(Error::invalid(
                "expires",
                msg!(
                    "media-signing-lifetime",
                    seconds = self.max_lifetime.as_secs()
                ),
            ));
        }
        let mac = self.mac(purpose, resource, expires)?;
        Ok(Signature {
            expires,
            value: URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()),
        })
    }

    /// [`sign_at`](Self::sign_at) with the system clock.
    pub fn sign(
        &self,
        purpose: &str,
        resource: &str,
        expires: Option<DateTime<Utc>>,
    ) -> Result<Signature> {
        self.sign_at(purpose, resource, expires, Utc::now())
    }

    /// Check a signature: the MAC must match (constant time), and an expiry must be in
    /// the future but not further than [`max_lifetime`](Self::max_lifetime). Any failure
    /// is the same `AccessDenied`.
    pub fn verify(
        &self,
        purpose: &str,
        resource: &str,
        signature: &Signature,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let provided = URL_SAFE_NO_PAD
            .decode(signature.value.as_bytes())
            .map_err(|_| denied())?;
        self.mac(purpose, resource, signature.expires)
            .map_err(|_| denied())?
            .verify_slice(&provided)
            .map_err(|_| denied())?;
        match signature.expires {
            Some(at) if at <= now.timestamp() || at > self.latest(now) => Err(denied()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use proptest::prelude::*;

    use super::*;

    fn signer() -> UrlSigner {
        UrlSigner::new(&[7; 32]).expect("long enough")
    }

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_900_000_000, 0).expect("valid")
    }

    #[test]
    fn signs_and_verifies_with_expiry() {
        let signer = signer();
        assert!(format!("{signer:?}").contains("UrlSigner"));
        assert!(!format!("{signer:?}").contains('7'));
        let sig = signer
            .sign_at(
                "file",
                "/files/abc",
                Some(now() + TimeDelta::seconds(60)),
                now(),
            )
            .expect("signed");
        assert!(signer.verify("file", "/files/abc", &sig, now()).is_ok());
        let parsed = Signature::from_query(&format!("x=1&{}", sig.query())).expect("parsed");
        assert_eq!(parsed, sig);
        // Expired at exactly the expiry.
        let later = now() + TimeDelta::seconds(60);
        assert!(signer.verify("file", "/files/abc", &sig, later).is_err());
        // Another purpose, resource or key.
        assert!(
            signer
                .verify("rendition", "/files/abc", &sig, now())
                .is_err()
        );
        assert!(signer.verify("file", "/files/abd", &sig, now()).is_err());
        let other = UrlSigner::new(&[8; 32]).expect("long enough");
        assert!(other.verify("file", "/files/abc", &sig, now()).is_err());
        // Moving the expiry invalidates the MAC.
        let extended = Signature {
            expires: sig.expires.map(|at| at + 3600),
            ..sig.clone()
        };
        assert!(
            signer
                .verify("file", "/files/abc", &extended, now())
                .is_err()
        );
        // Dropping it too.
        let forever = Signature {
            expires: None,
            ..sig
        };
        assert!(
            signer
                .verify("file", "/files/abc", &forever, now())
                .is_err()
        );
    }

    #[test]
    fn permanent_signatures_and_bad_input() {
        let signer = signer();
        let sig = signer.sign("rendition", "thumb/1", None).expect("signed");
        assert_eq!(sig.query(), format!("sig={}", sig.value));
        assert!(signer.verify("rendition", "thumb/1", &sig, now()).is_ok());
        assert!(UrlSigner::new(&[1; 31]).is_err());
        assert!(signer.sign("a\0b", "r", None).is_err());
        assert!(signer.verify("a\0b", "r", &sig, now()).is_err());
        for query in [
            "",
            "sig",
            "expires=1",
            "expires=x&sig=a",
            "sig=a&sig=b",
            "expires=1&expires=2&sig=a",
        ] {
            assert!(Signature::from_query(query).is_err(), "{query}");
        }
        let garbage = Signature {
            expires: None,
            value: "!!!".to_owned(),
        };
        assert!(
            signer
                .verify("rendition", "thumb/1", &garbage, now())
                .is_err()
        );
    }

    #[test]
    fn purposes_use_separate_keys_and_lifetimes_are_bounded() {
        let signer = signer();
        // The same resource under two purposes: different MACs, neither verifies as the
        // other.
        let a = signer.sign_at("file", "x", None, now()).expect("signed");
        let b = signer
            .sign_at("image_rendition", "x", None, now())
            .expect("signed");
        assert_ne!(a.value, b.value);
        assert!(signer.verify("image_rendition", "x", &a, now()).is_err());
        // At most the maximum lifetime ahead, when signing and when verifying.
        let short = signer.clone().with_max_lifetime(Duration::from_secs(60));
        assert_eq!(short.max_lifetime(), Duration::from_secs(60));
        assert!(format!("{short:?}").contains("max_lifetime"));
        let ok = Some(now() + TimeDelta::seconds(60));
        let long = Some(now() + TimeDelta::seconds(61));
        assert!(short.sign_at("file", "x", ok, now()).is_ok());
        assert!(short.sign_at("file", "x", long, now()).is_err());
        let before_epoch = Some(DateTime::UNIX_EPOCH - TimeDelta::seconds(1));
        assert!(short.sign_at("file", "x", before_epoch, now()).is_err());
        let signed_long = signer.sign_at("file", "x", long, now()).expect("signed");
        assert!(signer.verify("file", "x", &signed_long, now()).is_ok());
        assert!(short.verify("file", "x", &signed_long, now()).is_err());
        // At least one second; the system-clock variant signs too.
        assert_eq!(
            signer
                .clone()
                .with_max_lifetime(Duration::ZERO)
                .max_lifetime(),
            Duration::from_secs(1)
        );
        let soon = Some(Utc::now() + TimeDelta::seconds(10));
        assert!(signer.sign("file", "x", soon).is_ok());
    }

    #[test]
    fn only_the_canonical_query_is_accepted() {
        let signer = signer();
        let expires = Some(now() + TimeDelta::seconds(5));
        let sig = signer.sign_at("file", "x", expires, now()).expect("signed");
        assert_eq!(Signature::from_query(&sig.query()).expect("parsed"), sig);
        let zero = Signature::from_query(&format!("expires=0&sig={}", sig.value)).expect("parsed");
        assert_eq!(zero.expires, Some(0));
        // Another spelling of the same MAC: a padding bit of the last character set.
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut bytes = sig.value.clone().into_bytes();
        let last = bytes.len() - 1;
        let index = ALPHABET
            .iter()
            .position(|c| *c == bytes[last])
            .expect("base64");
        bytes[last] = ALPHABET[index ^ 1];
        let respelled = String::from_utf8(bytes).expect("ascii");
        for query in [
            format!("sig={respelled}"),
            format!("expires=+5&sig={}", sig.value),
            format!("expires=05&sig={}", sig.value),
            format!("expires=-5&sig={}", sig.value),
            format!("expires=&sig={}", sig.value),
            format!("expires=99999999999999999999&sig={}", sig.value),
            format!("sig={}=", sig.value),
            format!("sig={}A", sig.value),
            format!("sig={}", &sig.value[1..]),
            format!("sig={}", "+".repeat(MAC_CHARS)),
            "sig".to_owned(),
        ] {
            assert!(Signature::from_query(&query).is_err(), "{query}");
        }
    }

    proptest! {
        /// Changing any byte of the resource or signature, or the expiry, is rejected.
        #[test]
        fn any_mutation_is_rejected(
            resource in "[ -~]{1,64}",
            flip in any::<usize>(),
            bit in 0u8..8,
            shift in 1i64..1_000_000,
        ) {
            let signer = signer();
            let expires = Some(now() + TimeDelta::days(1));
            let sig = signer.sign_at("file", &resource, expires, now()).expect("signed");
            prop_assert!(signer.verify("file", &resource, &sig, now()).is_ok());

            let mut mac = URL_SAFE_NO_PAD.decode(&sig.value).expect("base64");
            let i = flip % mac.len();
            mac[i] ^= 1 << bit;
            let tampered = Signature { value: URL_SAFE_NO_PAD.encode(&mac), ..sig.clone() };
            prop_assert!(signer.verify("file", &resource, &tampered, now()).is_err());

            let mut bytes = resource.clone().into_bytes();
            let j = flip % bytes.len();
            bytes[j] = if bytes[j] == b'~' { b' ' } else { bytes[j] + 1 };
            let other = String::from_utf8(bytes).expect("ascii");
            prop_assert!(signer.verify("file", &other, &sig, now()).is_err());

            let moved = Signature { expires: sig.expires.map(|at| at + shift), ..sig.clone() };
            prop_assert!(signer.verify("file", &resource, &moved, now()).is_err());

            let truncated = Signature { value: sig.value[..sig.value.len() - 1].to_owned(), ..sig };
            prop_assert!(signer.verify("file", &resource, &truncated, now()).is_err());
        }
    }
}
