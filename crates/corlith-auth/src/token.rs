//! Single-use account tokens (email verification, password reset, confirming an address).
//!
//! A token is `<id>.<secret>`: the id (a UUID, 32 hex digits) selects the stored row, the
//! secret (32 random bytes, 64 hex digits) proves possession. Only the SHA-256 of the
//! secret is stored, so a leaked database does not yield usable tokens, and the stored and
//! presented digests are compared in constant time. A fast hash is enough here: the secret
//! carries 256 bits of entropy, so there is nothing to brute-force.

use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const SECRET_LEN: usize = 32;

/// What a token may be redeemed for. Each user holds at most one live token per purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenPurpose {
    /// Completes a self-registration ([`UserService::verify_email`](crate::UserService::verify_email)).
    VerifyEmail,
    /// Sets a new password ([`UserService::reset_password`](crate::UserService::reset_password)).
    PasswordReset,
    /// Confirms the address of an account that is there already
    /// ([`UserService::confirm_address`](crate::UserService::confirm_address)).
    ConfirmAddress,
    /// Signs in once ([`UserService::redeem_sign_in`](crate::UserService::redeem_sign_in)).
    SignIn,
    /// As [`SignIn`](Self::SignIn), issued to recover an account that uses two-step sign-in:
    /// the second step is not asked for.
    SignInRecovery,
}

impl TokenPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VerifyEmail => "verify_email",
            Self::PasswordReset => "password_reset",
            Self::ConfirmAddress => "confirm_address",
            Self::SignIn => "sign_in",
            Self::SignInRecovery => "sign_in_recovery",
        }
    }
}

/// A token as handed to its recipient. `Debug` redacts it so it never lands in logs by
/// accident; [`expose`](Self::expose) gives the text to put in a link.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretToken(String);

impl SecretToken {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretToken([redacted])")
    }
}

/// A freshly generated token and what to store for it.
pub(crate) struct Issued {
    pub id: Uuid,
    pub digest: String,
    pub token: SecretToken,
}

pub(crate) fn generate() -> Issued {
    let id = Uuid::now_v7();
    let secret: [u8; SECRET_LEN] = rand::random();
    Issued {
        id,
        digest: digest(&secret),
        token: SecretToken(format!("{}.{}", id.simple(), hex::encode(secret))),
    }
}

/// Split a presented token into its id and the digest of its secret. `None` for anything
/// that is not exactly the shape [`generate`] produces.
pub(crate) fn parse(token: &str) -> Option<(Uuid, String)> {
    let (id, secret) = token.trim().split_once('.')?;
    if id.len() != 32 || secret.len() != SECRET_LEN * 2 {
        return None;
    }
    let id = Uuid::try_parse(id).ok()?;
    let secret = hex::decode(secret).ok()?;
    Some((id, digest(&secret)))
}

fn digest(secret: &[u8]) -> String {
    hex::encode(Sha256::digest(secret))
}

/// Compare without stopping at the first difference.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tokens_parse_back_to_their_digest() {
        let issued = generate();
        let (id, digest) = parse(issued.token.expose()).expect("parses");
        assert_eq!(id, issued.id);
        assert_eq!(digest, issued.digest);
        assert_eq!(digest.len(), 64);
        // The stored digest is not the secret.
        assert!(!issued.token.expose().contains(&issued.digest));
        assert_ne!(generate().token, issued.token);
        assert!(parse(&format!(" {} ", issued.token.expose())).is_some());
    }

    #[test]
    fn rejects_malformed_tokens() {
        let good = generate().token.expose().to_owned();
        let (id, secret) = good.split_once('.').expect("dot");
        for bad in [
            String::new(),
            "no-dot".to_owned(),
            id.to_owned(),
            format!("{id}.{}", &secret[1..]),
            format!("{}.{secret}", &id[1..]),
            format!("{}.{secret}", "z".repeat(32)),
            format!("{id}.{}", "z".repeat(64)),
        ] {
            assert!(parse(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn compares_in_constant_time_shape() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn debug_redacts_and_purposes_have_names() {
        let issued = generate();
        let debug = format!("{:?}", issued.token);
        assert!(!debug.contains(issued.token.expose()), "{debug}");
        assert_eq!(TokenPurpose::VerifyEmail.as_str(), "verify_email");
        assert_eq!(TokenPurpose::PasswordReset.as_str(), "password_reset");
        assert_eq!(TokenPurpose::ConfirmAddress.as_str(), "confirm_address");
        assert_eq!(
            serde_json::to_string(&TokenPurpose::PasswordReset).expect("serializes"),
            "\"password_reset\""
        );
    }
}
