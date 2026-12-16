//! API tokens: their text, their keyed digest and what a token may do.
//!
//! **Text.** `crlt_<prefix>_<secret>`: `prefix` is 12 hex digits (6 random bytes) that
//! identify the token in lists, logs and audit records and select its stored row; `secret`
//! is 64 hex digits (32 random bytes). The token is shown once, when it is made.
//!
//! **Storage.** Only `HMAC-SHA256(key, "corlith-api-token-v1\0" ‖ prefix ‖ "\0" ‖ secret)` is
//! stored, under a per-site key ([`TokenKey`]); presented tokens are compared with it in
//! constant time. The secret carries 256 bits, so the digest cannot be searched; the key
//! makes a digest useless to anyone who has the table but not the key.
//!
//! **Authority.** A token acts as its owner, narrowed: [`effective_principal`] gives the
//! permissions the owner holds **now** (resolved on every request, so a role change or a
//! blocked account takes effect at once), cut down to the token's scope when it has one, and
//! never the administrator flag — a token's principal holds explicit permissions only.

use std::collections::BTreeSet;
use std::fmt;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_auth::Principal;
use corlith_core::{ValidationErrors, msg};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// What every token starts with.
pub const TOKEN_PREFIX: &str = "crlt_";
/// Hex digits of the public prefix.
pub const PREFIX_DIGITS: usize = 12;
/// Bytes of the secret.
pub const SECRET_BYTES: usize = 32;
/// Bytes of the site's digest key.
pub const KEY_BYTES: usize = 32;
/// Lifetime of a token when none is asked for.
pub const DEFAULT_LIFETIME_DAYS: i64 = 90;
/// Longest lifetime a token may have.
pub const MAX_LIFETIME_DAYS: i64 = 365;
/// Most permissions a scope may list.
pub const MAX_SCOPES: usize = 100;
/// Longest token name, in characters.
pub const MAX_NAME_CHARS: usize = 80;
/// Tokens one account may hold that are neither revoked nor expired.
pub const MAX_ACTIVE_PER_ACCOUNT: u64 = 50;

/// The token text as handed out once. `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenText(String);

impl TokenText {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for TokenText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TokenText([redacted])")
    }
}

/// A presented token, split.
#[derive(Clone, PartialEq, Eq)]
pub struct Presented {
    /// The 12 hex digits after `crlt_`.
    pub prefix: String,
    secret: [u8; SECRET_BYTES],
}

impl fmt::Debug for Presented {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Presented")
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

/// `crlt_<prefix>`: how a token is named where its secret must not appear.
pub fn display_prefix(prefix: &str) -> String {
    format!("{TOKEN_PREFIX}{prefix}")
}

/// A new token: its public prefix and its text.
pub fn generate() -> (String, TokenText, [u8; SECRET_BYTES]) {
    let id: [u8; PREFIX_DIGITS / 2] = rand::random();
    let secret: [u8; SECRET_BYTES] = rand::random();
    let prefix = hex::encode(id);
    let text = TokenText(format!("{TOKEN_PREFIX}{prefix}_{}", hex::encode(secret)));
    (prefix, text, secret)
}

/// Split a presented token; `None` for anything that is not exactly the shape [`generate`]
/// makes (lower-case hex only).
pub fn parse(text: &str) -> Option<Presented> {
    let rest = text.strip_prefix(TOKEN_PREFIX)?;
    let (prefix, secret) = rest.split_once('_')?;
    let lower_hex = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    if prefix.len() != PREFIX_DIGITS
        || secret.len() != SECRET_BYTES * 2
        || !lower_hex(prefix)
        || !lower_hex(secret)
    {
        return None;
    }
    let mut bytes = [0_u8; SECRET_BYTES];
    hex::decode_to_slice(secret, &mut bytes).ok()?;
    Some(Presented {
        prefix: prefix.to_owned(),
        secret: bytes,
    })
}

/// The site's digest key. `Debug` never shows it.
#[derive(Clone)]
pub struct TokenKey([u8; KEY_BYTES]);

impl fmt::Debug for TokenKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TokenKey([redacted])")
    }
}

impl TokenKey {
    /// A new random key.
    pub fn generate() -> Self {
        Self(rand::random())
    }

    /// The key stored as hex; `None` unless it is exactly [`KEY_BYTES`] bytes.
    pub fn from_hex(text: &str) -> Option<Self> {
        let mut bytes = [0_u8; KEY_BYTES];
        hex::decode_to_slice(text.trim(), &mut bytes).ok()?;
        Some(Self(bytes))
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    fn mac(&self, prefix: &str, secret: &[u8]) -> Vec<u8> {
        // A 32-byte key always makes a MAC; a failure would only refuse every token.
        let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(&self.0) else {
            return Vec::new();
        };
        mac.update(b"corlith-api-token-v1\0");
        mac.update(prefix.as_bytes());
        mac.update(b"\0");
        mac.update(secret);
        mac.finalize().into_bytes().to_vec()
    }

    /// The digest stored for the token with `prefix` and `secret` (hex).
    pub fn digest(&self, prefix: &str, secret: &[u8; SECRET_BYTES]) -> String {
        hex::encode(self.mac(prefix, secret))
    }

    /// Whether `presented` is the token whose stored digest is `stored`: compared in
    /// constant time.
    pub fn verify(&self, presented: &Presented, stored: &str) -> bool {
        let expected = self.mac(&presented.prefix, &presented.secret);
        let Ok(stored) = hex::decode(stored) else {
            return false;
        };
        !expected.is_empty() && constant_time_eq(&expected, &stored)
    }
}

/// Compare without stopping at the first difference (the length is not secret).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// The token's name, trimmed: 1–[`MAX_NAME_CHARS`] characters, no control characters.
pub fn check_name(name: &str) -> corlith_core::Result<String> {
    let name = name.trim();
    let mut errors = ValidationErrors::new();
    if name.is_empty() {
        errors.add("name", msg!("api-token-name-required"));
    } else if name.chars().count() > MAX_NAME_CHARS {
        errors.add(
            "name",
            msg!("api-token-name-too-long", max = MAX_NAME_CHARS),
        );
    } else if name.chars().any(char::is_control) {
        errors.add("name", msg!("api-token-name-control"));
    }
    errors.into_result().map(|()| name.to_owned())
}

/// When a token made at `now` for `days` days expires: [`DEFAULT_LIFETIME_DAYS`] when none
/// is given, 1–[`MAX_LIFETIME_DAYS`] otherwise. Tokens always expire.
pub fn expiry(now: DateTime<Utc>, days: Option<i64>) -> corlith_core::Result<DateTime<Utc>> {
    let days = days.unwrap_or(DEFAULT_LIFETIME_DAYS);
    if !(1..=MAX_LIFETIME_DAYS).contains(&days) {
        let mut errors = ValidationErrors::new();
        errors.add(
            "expires_in_days",
            msg!("api-token-lifetime", max = MAX_LIFETIME_DAYS),
        );
        return Err(errors.into());
    }
    Ok(now + TimeDelta::days(days))
}

/// A requested scope, checked: each entry a declared permission (`declared`) the owner
/// holds now (`owner_holds`), at most [`MAX_SCOPES`], without repeats; sorted. An empty
/// request is refused: a token that may do nothing is a mistake (omit the scope for "what
/// the owner may do").
pub fn check_scopes(
    requested: &[String],
    declared: impl Fn(&str) -> bool,
    owner_holds: impl Fn(&str) -> bool,
) -> corlith_core::Result<Vec<String>> {
    let mut errors = ValidationErrors::new();
    let scopes: BTreeSet<String> = requested
        .iter()
        .map(|scope| scope.trim().to_owned())
        .filter(|scope| !scope.is_empty())
        .collect();
    if scopes.is_empty() {
        errors.add("scopes", msg!("api-token-scopes-empty"));
    }
    if scopes.len() > MAX_SCOPES {
        errors.add("scopes", msg!("api-token-scopes-count", max = MAX_SCOPES));
    }
    for scope in &scopes {
        if !declared(scope) {
            errors.add(
                "scopes",
                msg!("api-token-scope-unknown", scope = scope.as_str()),
            );
        } else if !owner_holds(scope) {
            errors.add(
                "scopes",
                msg!("api-token-scope-not-held", scope = scope.as_str()),
            );
        }
    }
    errors.into_result().map(|()| scopes.into_iter().collect())
}

/// What a request made with a token may do: the owner's principal **as resolved now**
/// (`owner`; anonymous when the account is blocked, deleted or not confirmed — then `None`),
/// with every permission the owner holds (all `declared` permissions for an administrator),
/// cut down to `scopes` when the token has a scope, and without the administrator flag. A
/// scope entry the owner no longer holds grants nothing.
pub fn effective_principal(
    owner: &Principal,
    scopes: Option<&[String]>,
    declared: &[String],
) -> Option<Principal> {
    owner.user.as_ref()?;
    let held: BTreeSet<String> = if owner.is_admin {
        declared.iter().cloned().collect()
    } else {
        owner.permissions.clone()
    };
    let permissions = match scopes {
        None => held,
        Some(scopes) => scopes
            .iter()
            .filter(|scope| held.contains(*scope))
            .cloned()
            .collect(),
    };
    Some(Principal {
        user: owner.user.clone(),
        roles: owner.roles.clone(),
        permissions,
        is_admin: false,
    })
}

#[cfg(test)]
mod tests {
    use corlith_auth::UserSummary;
    use proptest::prelude::*;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn tokens_parse_and_verify_against_their_digest_only() {
        let key = TokenKey::generate();
        let (prefix, text, secret) = generate();
        assert_eq!(prefix.len(), PREFIX_DIGITS);
        assert!(text.expose().starts_with(&display_prefix(&prefix)));
        let stored = key.digest(&prefix, &secret);
        let presented = parse(text.expose()).expect("parses");
        assert_eq!(presented.prefix, prefix);
        assert!(key.verify(&presented, &stored));
        // Another key, another token, a damaged digest: refused.
        assert!(!TokenKey::generate().verify(&presented, &stored));
        let (_, other, _) = generate();
        assert!(!key.verify(&parse(other.expose()).expect("parses"), &stored));
        assert!(!key.verify(&presented, &stored[2..]));
        assert!(!key.verify(&presented, "zz"));
        // The digest is bound to the prefix too.
        let moved = Presented {
            prefix: "000000000000".into(),
            secret,
        };
        assert!(!key.verify(&moved, &stored));
        // Nothing secret in debug output.
        assert!(!format!("{text:?} {presented:?} {key:?}").contains(&hex::encode(secret)));
        let round = TokenKey::from_hex(&key.to_hex()).expect("hex");
        assert!(round.verify(&presented, &stored));
        assert!(TokenKey::from_hex("abcd").is_none());
    }

    #[test]
    fn malformed_tokens_do_not_parse() {
        let (_, text, _) = generate();
        let good = text.expose();
        for bad in [
            String::new(),
            good.to_uppercase(),
            good.replacen("crlt_", "crlx_", 1),
            format!("{good}0"),
            good[..good.len() - 1].to_owned(),
            good.replacen('_', "-", 2),
            format!(" {good}"),
            "crlt_0123456789ab_".to_owned(),
            format!("crlt_0123456789a_{}", "0".repeat(65)),
        ] {
            assert!(parse(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn names_lifetimes_and_scopes() {
        assert_eq!(check_name("  CI deploy ").expect("valid"), "CI deploy");
        assert!(check_name("").is_err());
        assert!(check_name("a\u{7}b").is_err());
        assert!(check_name(&"x".repeat(MAX_NAME_CHARS + 1)).is_err());
        let now = Utc::now();
        assert_eq!(
            expiry(now, None).expect("default"),
            now + TimeDelta::days(DEFAULT_LIFETIME_DAYS)
        );
        for bad in [0, -1, MAX_LIFETIME_DAYS + 1] {
            assert!(expiry(now, Some(bad)).is_err(), "{bad}");
        }
        let declared = |p: &str| matches!(p, "a.view" | "a.edit" | "secret.thing");
        let holds = |p: &str| matches!(p, "a.view" | "a.edit");
        assert_eq!(
            check_scopes(&[" a.view ".into(), "a.view".into()], declared, holds).expect("valid"),
            vec!["a.view".to_owned()]
        );
        assert!(check_scopes(&["secret.thing".into()], declared, holds).is_err());
        assert!(check_scopes(&["made.up".into()], declared, holds).is_err());
        assert!(check_scopes(&[], declared, holds).is_err());
        assert!(check_scopes(&["  ".into()], declared, holds).is_err());
    }

    fn owner(permissions: &[&str], is_admin: bool) -> Principal {
        Principal {
            user: Some(UserSummary {
                id: Uuid::now_v7(),
                username: "owner".into(),
                email: "owner@example.com".into(),
            }),
            roles: BTreeSet::from(["authenticated".to_owned()]),
            permissions: permissions.iter().map(|p| (*p).to_owned()).collect(),
            is_admin,
        }
    }

    #[test]
    fn a_token_never_exceeds_its_owner_nor_carries_the_admin_flag() {
        let declared: Vec<String> = ["a", "b", "c", "d"].map(str::to_owned).to_vec();
        // An account that no longer signs in yields nothing.
        assert!(effective_principal(&Principal::default(), None, &declared).is_none());
        let editor = owner(&["a", "b"], false);
        let unscoped = effective_principal(&editor, None, &declared).expect("active");
        assert_eq!(unscoped.permissions, editor.permissions);
        assert!(!unscoped.is_admin);
        let scoped = effective_principal(&editor, Some(&["b".into(), "c".into()]), &declared)
            .expect("active");
        assert_eq!(scoped.permissions, BTreeSet::from(["b".to_owned()]));
        assert!(
            !scoped.can("c"),
            "a scope entry the owner lacks grants nothing"
        );
        let admin = owner(&[], true);
        let admin_token = effective_principal(&admin, None, &declared).expect("active");
        assert!(!admin_token.is_admin);
        assert!(admin_token.can("d"));
        assert!(
            !admin_token.can("not.declared"),
            "no wildcard through the admin flag"
        );
        let narrowed = effective_principal(&admin, Some(&["a".into()]), &declared).expect("active");
        assert_eq!(narrowed.permissions, BTreeSet::from(["a".to_owned()]));
    }

    proptest! {
        /// For every owner and scope: the token's permissions are a subset of the owner's
        /// and of the scope, and the token is never an administrator.
        #[test]
        fn scope_escape_is_impossible(
            held in proptest::collection::btree_set("[a-f]", 0..6),
            scope in proptest::option::of(proptest::collection::vec("[a-h]", 0..8)),
            is_admin in any::<bool>(),
        ) {
            let declared: Vec<String> = ["a", "b", "c", "d", "e", "f"].map(str::to_owned).to_vec();
            let held: Vec<&str> = held.iter().map(String::as_str).collect();
            let owner = owner(&held, is_admin);
            let principal = effective_principal(&owner, scope.as_deref(), &declared).expect("active");
            prop_assert!(!principal.is_admin);
            for permission in &principal.permissions {
                prop_assert!(owner.can(permission));
                prop_assert!(declared.contains(permission));
                if let Some(scope) = &scope {
                    prop_assert!(scope.contains(permission));
                }
            }
        }
    }
}
