//! Two-step sign-in: authenticator apps (RFC 6238 time-based codes) and one-time recovery
//! codes, stored per account; and the roles whose members must use them.
//!
//! # Codes
//!
//! * **Authenticator codes.** RFC 6238 with the parameters every app supports: HMAC-SHA-1,
//!   six digits, 30-second steps, over a 160-bit secret (RFC 4226 §4). A code is accepted for
//!   the current step and the one before or after it (clock drift), and only for a step later
//!   than the last one accepted for the account: a code once used — or any code of an
//!   earlier step — is refused (replay). The step is moved with a compare-and-swap
//!   (`last_step < step`), so two concurrent uses of one code succeed at most once, on every
//!   backend.
//! * **Recovery codes.** [`RECOVERY_CODE_COUNT`] codes of [`RECOVERY_CODE_LEN`] characters from
//!   a 32-symbol alphabet without look-alikes (80 bits each), shown once when made. Only a
//!   keyed digest of each is stored; a code is used up by an update that succeeds only while
//!   it is unused, so it works once whatever runs concurrently.
//!
//! # Secrets at rest
//!
//! The authenticator secret is sealed with AES-256-GCM under a key derived from the site's
//! two-step key ([`TwoStepKey`], which the application keeps like its other per-site keys),
//! with the account id as associated data: a sealed secret copied to another account's row
//! does not open. It is shown once, while it is being set up, and never returned after.
//!
//! # Attempts
//!
//! Second-step codes at sign-in are throttled like passwords — per account, per client
//! address and per network — in a budget of their own (`throttle::TWO_STEP`): a correct
//! password and a password reset clear the login failures, never these.
//!
//! # Writers
//!
//! Setting up, confirming, cancelling, replacing codes and removing are authority changes
//! (they change what proves the account's identity): they take the gate's witness, move the
//! credential epoch (ending the account's sessions and API tokens, like a new password) and
//! void its outstanding links. Checking a code at sign-in writes only the replay step and the
//! used recovery code.

use std::collections::BTreeSet;
use std::fmt;
use std::net::IpAddr;
use std::time::Duration;

use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use aws_lc_rs::hmac;
use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::{Error, Result};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
use uuid::Uuid;

use crate::db::{built, stamp};
use crate::throttle::{self, ClientAdmission};
use crate::user::{UserService, UserStatus, account_key, end_credentials};
use crate::{AUTHENTICATED_ROLE, RoleService};

/// Authenticators (one row per account that has or is setting up one).
pub const METHODS_TABLE: &str = "two_step_methods";
/// Recovery codes (digests).
pub const RECOVERY_TABLE: &str = "two_step_recovery_codes";
/// Roles whose members must sign in with two steps.
pub const ROLES_TABLE: &str = "two_step_roles";

/// Seconds per time step (RFC 6238 `X`).
pub const STEP_SECONDS: i64 = 30;
/// Digits of a code.
pub const DIGITS: usize = 6;
/// Steps accepted before and after the current one.
pub const SKEW_STEPS: i64 = 1;
/// Bytes of an authenticator secret (160 bits, RFC 4226 §4).
pub const SECRET_BYTES: usize = 20;
/// Recovery codes made at a time.
pub const RECOVERY_CODE_COUNT: usize = 10;
/// Characters of a recovery code.
pub const RECOVERY_CODE_LEN: usize = 16;
/// The symbols of recovery codes: no `0`/`O`, `1`/`I`.
pub const RECOVERY_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// How long an authenticator being set up may wait for its confirming code.
pub const SETUP_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// The one message of a code that is not accepted (wrong, reused, expired, malformed).
pub const INVALID_CODE: &str = "This code is not valid.";
/// The message of a confirmation with no authenticator being set up (or another browser's).
pub const NO_SETUP: &str = "Start again: no new authenticator is being set up in this browser.";

/// The algorithm, digits and period every authenticator app supports.
const OTPAUTH_PARAMETERS: &str = "algorithm=SHA1&digits=6&period=30";
/// Labels of the keys derived from the site's two-step key.
const SEAL_LABEL: &[u8] = b"corlith-two-step-seal-v1";
const RECOVERY_LABEL: &[u8] = b"corlith-two-step-recovery-v1";
/// Prefix of a sealed secret (the format's version).
const SEALED_PREFIX: &str = "v1.";
const NONCE_BYTES: usize = 12;
const TAG_BYTES: usize = 16;

/// The site's two-step key: 32 random bytes, kept by the application (made once, like its
/// other per-site keys). Keys for sealing secrets and for recovery-code digests are derived
/// from it, one per purpose. `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct TwoStepKey([u8; 32]);

impl fmt::Debug for TwoStepKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TwoStepKey([redacted])")
    }
}

impl TwoStepKey {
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
    fn derive(&self, label: &[u8]) -> Vec<u8> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.0);
        hmac::sign(&key, label).as_ref().to_vec()
    }

    fn sealing(&self) -> Result<RandomizedNonceKey> {
        RandomizedNonceKey::new(&AES_256_GCM, &self.derive(SEAL_LABEL))
            .map_err(|_| Error::internal("the two-step sealing key could not be made"))
    }

    /// `secret` sealed for account `user`: `v1.` and the hex of nonce, ciphertext and tag.
    pub fn seal(&self, user: Uuid, secret: &Secret) -> Result<String> {
        let mut in_out = secret.0.clone();
        let nonce = self
            .sealing()?
            .seal_in_place_append_tag(Aad::from(associated(user)), &mut in_out)
            .map_err(|_| Error::internal("a two-step secret could not be sealed"))?;
        Ok(format!(
            "{SEALED_PREFIX}{}{}",
            hex::encode(nonce.as_ref()),
            hex::encode(&in_out)
        ))
    }

    /// The secret `sealed` holds for account `user`; an error when it was sealed under
    /// another key, for another account, or changed.
    pub fn open(&self, user: Uuid, sealed: &str) -> Result<Secret> {
        let unreadable = || Error::internal("a stored two-step secret cannot be read");
        let bytes = sealed
            .strip_prefix(SEALED_PREFIX)
            .and_then(|text| hex::decode(text).ok())
            .filter(|bytes| bytes.len() > NONCE_BYTES + TAG_BYTES)
            .ok_or_else(unreadable)?;
        let (nonce, sealed) = bytes.split_at(NONCE_BYTES);
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| unreadable())?;
        let mut in_out = sealed.to_vec();
        let plain = self
            .sealing()?
            .open_in_place(nonce, Aad::from(associated(user)), &mut in_out)
            .map_err(|_| unreadable())?;
        Ok(Secret(plain.to_vec()))
    }

    /// The stored digest of recovery code `code` (normalised) of account `user`.
    pub fn recovery_digest(&self, user: Uuid, code: &str) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.derive(RECOVERY_LABEL));
        let mut context = hmac::Context::with_key(&key);
        context.update(b"corlith-recovery-code-v1\0");
        context.update(user.as_bytes());
        context.update(b"\0");
        context.update(code.as_bytes());
        hex::encode(context.sign().as_ref())
    }
}

/// What a sealed secret is bound to.
fn associated(user: Uuid) -> Vec<u8> {
    let mut aad = b"corlith-two-step-v1\0".to_vec();
    aad.extend_from_slice(user.as_bytes());
    aad
}

/// An authenticator secret. `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Vec<u8>);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

impl Secret {
    /// A new random secret of [`SECRET_BYTES`].
    pub fn generate() -> Self {
        let bytes: [u8; SECRET_BYTES] = rand::random();
        Self(bytes.to_vec())
    }

    /// A secret of these bytes (tests and RFC vectors).
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(bytes.to_vec())
    }

    /// RFC 4648 base32 without padding: what a person types into an app.
    pub fn base32(&self) -> String {
        base32(&self.0)
    }

    /// The `otpauth://totp/…` address authenticator apps read (usually from a QR code).
    pub fn otpauth_uri(&self, issuer: &str, account: &str) -> String {
        let issuer = percent_encode(issuer);
        format!(
            "otpauth://totp/{issuer}:{}?secret={}&issuer={issuer}&{OTPAUTH_PARAMETERS}",
            percent_encode(account),
            self.base32()
        )
    }

    /// The code of time step `step` (RFC 6238 with HMAC-SHA-1, RFC 4226 §5.3 truncation).
    pub fn code_at(&self, step: i64) -> u32 {
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &self.0);
        let mac = hmac::sign(&key, &step.to_be_bytes());
        let mac = mac.as_ref();
        let offset = usize::from(mac.last().copied().unwrap_or(0) & 0x0f);
        let mut word = [0_u8; 4];
        for (index, byte) in word.iter_mut().enumerate() {
            *byte = mac.get(offset + index).copied().unwrap_or(0);
        }
        (u32::from_be_bytes(word) & 0x7fff_ffff) % 1_000_000
    }

    /// The latest step within [`SKEW_STEPS`] of `now` whose code is `code` (exactly six
    /// ASCII digits), if any.
    pub fn matching_step(&self, code: &str, now: DateTime<Utc>) -> Option<i64> {
        let typed = parse_code(code)?;
        let current = time_step(now);
        let mut matched = None;
        // Every candidate is computed, whichever matches.
        for step in current - SKEW_STEPS..=current + SKEW_STEPS {
            if self.code_at(step) == typed {
                matched = Some(step);
            }
        }
        matched
    }
}

/// The time step of `now`.
pub fn time_step(now: DateTime<Utc>) -> i64 {
    now.timestamp().div_euclid(STEP_SECONDS)
}

/// Six ASCII digits as a number.
fn parse_code(code: &str) -> Option<u32> {
    (code.len() == DIGITS && code.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| code.parse().ok())
        .flatten()
}

/// RFC 4648 base32 (upper case, no padding).
fn base32(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(ALPHABET[((buffer >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(ALPHABET[((buffer << (5 - bits)) & 31) as usize]));
    }
    out
}

/// Percent-encoding of everything but RFC 3986 unreserved characters.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// New recovery codes, shown once. `Debug` never shows them.
#[derive(Clone, PartialEq, Eq)]
pub struct RecoveryCodes(Vec<String>);

impl fmt::Debug for RecoveryCodes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RecoveryCodes([{} redacted])", self.0.len())
    }
}

impl RecoveryCodes {
    fn generate() -> Self {
        Self(
            (0..RECOVERY_CODE_COUNT)
                .map(|_| {
                    let bytes: [u8; RECOVERY_CODE_LEN] = rand::random();
                    // 256 is a multiple of 32: no symbol is more likely than another.
                    bytes
                        .iter()
                        .map(|byte| char::from(RECOVERY_ALPHABET[usize::from(byte % 32)]))
                        .collect()
                })
                .collect(),
        )
    }

    /// The codes as shown: four groups of four, joined by hyphens.
    pub fn shown(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|code| {
                code.as_bytes()
                    .chunks(4)
                    .map(|group| String::from_utf8_lossy(group).into_owned())
                    .collect::<Vec<_>>()
                    .join("-")
            })
            .collect()
    }
}

/// A recovery code as typed, normalised (separators and spaces dropped, upper case), if it
/// has the shape of one.
pub fn normalise_recovery_code(typed: &str) -> Option<String> {
    let code: String = typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (code.len() == RECOVERY_CODE_LEN && code.bytes().all(|byte| RECOVERY_ALPHABET.contains(&byte)))
        .then_some(code)
}

/// An account's two-step sign-in, as pages show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwoStepStatus {
    /// When the authenticator in force was confirmed; `None` without one.
    pub enrolled_at: Option<DateTime<Utc>>,
    /// Recovery codes not used yet.
    pub recovery_codes_left: u32,
}

impl TwoStepStatus {
    pub fn enrolled(&self) -> bool {
        self.enrolled_at.is_some()
    }
}

/// An authenticator being set up: its secret (to show) and its binding — a digest of what is
/// stored for it, which the browser that started it keeps and the confirmation must name, so
/// no other session of the account confirms it.
#[derive(Debug, Clone)]
pub struct TwoStepSetup {
    pub secret: Secret,
    pub binding: String,
}

/// How a second step was proved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondStepProof {
    /// A current code of the authenticator.
    Authenticator,
    /// A recovery code, now used up; this many are left.
    RecoveryCode { left: u32 },
}

/// The outcome of [`UserService::check_second_step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondStep {
    Verified(SecondStepProof),
    /// Wrong, reused, malformed, or the account has no authenticator: not told apart.
    Failed,
    /// Too many recent failures for the account, the client address or its network; the
    /// code was not checked.
    Throttled {
        retry_after: Duration,
    },
}

/// The binding of a pending secret as stored.
fn binding_of(sealed: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(sealed.as_bytes())[..16])
}

type MethodRow = (
    Option<String>,
    Option<Timestamp>,
    i64,
    Option<String>,
    Option<Timestamp>,
);

impl UserService {
    /// The account's two-step sign-in (no secret).
    pub async fn two_step_status(&self, id: Uuid) -> Result<TwoStepStatus> {
        let enrolled: Option<(Option<Timestamp>,)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .column("enrolled_at")
                    .from(METHODS_TABLE)
                    .and_where(Expr::col("user_id").eq(id))
                    .to_owned(),
            )
            .await?;
        let (left,): (i64,) = self
            .db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col("id")))
                    .from(RECOVERY_TABLE)
                    .and_where(Expr::col("user_id").eq(id))
                    .and_where(Expr::col("used_at").is_null())
                    .to_owned(),
            )
            .await?;
        Ok(TwoStepStatus {
            enrolled_at: enrolled.and_then(|(at,)| at).map(|at| at.as_datetime()),
            recovery_codes_left: u32::try_from(left).unwrap_or(0),
        })
    }

    /// Whether the account must sign in with two steps: one of its roles (or the implicit
    /// `authenticated` role) is marked ([`RoleService::set_two_step_required`]).
    pub async fn two_step_required(&self, id: Uuid) -> Result<bool> {
        let (marked,): (i64,) = self
            .db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col("role")))
                    .from(ROLES_TABLE)
                    .and_where(
                        Expr::col("role")
                            .eq(AUTHENTICATED_ROLE)
                            .or(Expr::col("role").in_subquery(
                                Query::select()
                                    .column("role")
                                    .from("user_roles")
                                    .and_where(Expr::col("user_id").eq(id))
                                    .to_owned(),
                            )),
                    )
                    .to_owned(),
            )
            .await?;
        Ok(marked > 0)
    }

    /// Start setting up a new authenticator for active account `id`: a fresh secret, sealed
    /// and stored beside the one in force (if any), which stays in force until the new one
    /// is confirmed ([`confirm_two_step`](Self::confirm_two_step)). Starting again replaces
    /// an earlier unconfirmed one. Raw: the gate's witness.
    pub async fn start_two_step(
        &self,
        gate: &crate::Authorized,
        id: Uuid,
        key: &TwoStepKey,
    ) -> Result<TwoStepSetup> {
        gate.admitted_by(self.mint.as_ref())?;
        let user = self.get(id).await?;
        if user.status != UserStatus::Active {
            return Err(Error::conflict(
                "only an active account sets up an authenticator",
            ));
        }
        let secret = Secret::generate();
        let sealed = key.seal(id, &secret)?;
        let now = Timestamp::now();
        let mut tx = self.db.begin_write().await?;
        let updated = tx
            .execute(
                &Query::update()
                    .table(METHODS_TABLE)
                    .value("pending_secret", sealed.as_str())
                    .value("pending_at", now)
                    .and_where(Expr::col("user_id").eq(id))
                    .to_owned(),
            )
            .await?;
        if updated == 0 {
            tx.execute(
                &Query::insert()
                    .into_table(METHODS_TABLE)
                    .columns(["user_id", "pending_secret", "pending_at"])
                    .values([id.into(), sealed.as_str().into(), now.into()])
                    .map_err(built)?
                    .to_owned(),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(TwoStepSetup {
            binding: binding_of(&sealed),
            secret,
        })
    }

    /// The authenticator being set up for `id` under `binding`, while it may still be
    /// confirmed ([`SETUP_LIFETIME`]).
    pub async fn two_step_setup(
        &self,
        id: Uuid,
        binding: &str,
        key: &TwoStepKey,
    ) -> Result<Option<TwoStepSetup>> {
        let row: Option<MethodRow> = self.method_row(id).await?;
        let Some((_, _, _, Some(sealed), Some(at))) = row else {
            return Ok(None);
        };
        if binding_of(&sealed) != binding || expired(at.as_datetime(), Utc::now()) {
            return Ok(None);
        }
        Ok(Some(TwoStepSetup {
            secret: key.open(id, &sealed)?,
            binding: binding.to_owned(),
        }))
    }

    async fn method_row(&self, id: Uuid) -> Result<Option<MethodRow>> {
        self.db
            .fetch_optional(
                &Query::select()
                    .columns([
                        "secret",
                        "enrolled_at",
                        "last_step",
                        "pending_secret",
                        "pending_at",
                    ])
                    .from(METHODS_TABLE)
                    .and_where(Expr::col("user_id").eq(id))
                    .to_owned(),
            )
            .await
    }

    /// Confirm the authenticator being set up under `binding` with a current code of it: it
    /// replaces any authenticator in force, the account gets [`RECOVERY_CODE_COUNT`] new
    /// recovery codes (the old ones are void), and its credential epoch moves (its sessions,
    /// API tokens and links end). A wrong code, or no such setup, changes nothing and is an
    /// error on `otp`. Raw: the gate's witness.
    pub async fn confirm_two_step(
        &self,
        gate: &crate::Authorized,
        id: Uuid,
        binding: &str,
        code: &str,
        key: &TwoStepKey,
    ) -> Result<RecoveryCodes> {
        gate.admitted_by(self.mint.as_ref())?;
        let now = Utc::now();
        let mut tx = self.db.begin_write().await?;
        let row: Option<(Option<String>, Option<Timestamp>)> = tx
            .fetch_optional(
                &Query::select()
                    .columns(["pending_secret", "pending_at"])
                    .from(METHODS_TABLE)
                    .and_where(Expr::col("user_id").eq(id))
                    .to_owned(),
            )
            .await?;
        let sealed = match row {
            Some((Some(sealed), Some(at)))
                if binding_of(&sealed) == binding && !expired(at.as_datetime(), now) =>
            {
                sealed
            }
            _ => return Err(Error::invalid("otp", NO_SETUP)),
        };
        let secret = key.open(id, &sealed)?;
        let step = secret
            .matching_step(code.trim(), now)
            .ok_or_else(|| Error::invalid("otp", INVALID_CODE))?;
        tx.execute(
            &Query::update()
                .table(METHODS_TABLE)
                .value("secret", sealed.as_str())
                .value("enrolled_at", stamp(now))
                .value("last_step", step)
                .value("pending_secret", Option::<String>::None)
                .value("pending_at", Option::<Timestamp>::None)
                .and_where(Expr::col("user_id").eq(id))
                .to_owned(),
        )
        .await?;
        let codes = replace_codes(&mut tx, id, key, now).await?;
        end_credentials(&mut tx, id).await?;
        tx.commit().await?;
        Ok(codes)
    }

    /// Drop the authenticator being set up (the one in force, if any, stays). Raw.
    pub async fn cancel_two_step_setup(&self, gate: &crate::Authorized, id: Uuid) -> Result<()> {
        gate.admitted_by(self.mint.as_ref())?;
        let mut tx = self.db.begin_write().await?;
        tx.execute(
            &Query::update()
                .table(METHODS_TABLE)
                .value("pending_secret", Option::<String>::None)
                .value("pending_at", Option::<Timestamp>::None)
                .and_where(Expr::col("user_id").eq(id))
                .to_owned(),
        )
        .await?;
        // A row that only held the setup goes with it.
        tx.execute(
            &Query::delete()
                .from_table(METHODS_TABLE)
                .and_where(Expr::col("user_id").eq(id))
                .and_where(Expr::col("secret").is_null())
                .to_owned(),
        )
        .await?;
        tx.commit().await
    }

    /// New recovery codes for an account with an authenticator; the old ones are void and the
    /// credential epoch moves. Raw.
    pub async fn replace_recovery_codes(
        &self,
        gate: &crate::Authorized,
        id: Uuid,
        key: &TwoStepKey,
    ) -> Result<RecoveryCodes> {
        gate.admitted_by(self.mint.as_ref())?;
        let mut tx = self.db.begin_write().await?;
        let enrolled: Option<(Option<Timestamp>,)> = tx
            .fetch_optional(
                &Query::select()
                    .column("enrolled_at")
                    .from(METHODS_TABLE)
                    .and_where(Expr::col("user_id").eq(id))
                    .to_owned(),
            )
            .await?;
        if !matches!(enrolled, Some((Some(_),))) {
            return Err(Error::conflict(
                "recovery codes are made only for an account with an authenticator",
            ));
        }
        let codes = replace_codes(&mut tx, id, key, Utc::now()).await?;
        end_credentials(&mut tx, id).await?;
        tx.commit().await?;
        Ok(codes)
    }

    /// Remove the account's authenticator (in force and being set up) and its recovery codes;
    /// the credential epoch moves. Returns whether it had an authenticator. Raw.
    pub async fn remove_two_step(&self, gate: &crate::Authorized, id: Uuid) -> Result<bool> {
        gate.admitted_by(self.mint.as_ref())?;
        let mut tx = self.db.begin_write().await?;
        let had: Option<(Option<Timestamp>,)> = tx
            .fetch_optional(
                &Query::select()
                    .column("enrolled_at")
                    .from(METHODS_TABLE)
                    .and_where(Expr::col("user_id").eq(id))
                    .to_owned(),
            )
            .await?;
        for table in [METHODS_TABLE, RECOVERY_TABLE] {
            tx.execute(
                &Query::delete()
                    .from_table(table)
                    .and_where(Expr::col("user_id").eq(id))
                    .to_owned(),
            )
            .await?;
        }
        end_credentials(&mut tx, id).await?;
        tx.commit().await?;
        Ok(matches!(had, Some((Some(_),))))
    }

    /// End the sessions (move the credential epoch) of the active members of `role` who have
    /// no authenticator in force — every such account for `authenticated` —, when the role is
    /// newly marked as requiring two-step sign-in: their next sign-in sets one up. Raw.
    pub async fn end_sessions_without_two_step(
        &self,
        gate: &crate::Authorized,
        role: &str,
    ) -> Result<u64> {
        gate.admitted_by(self.mint.as_ref())?;
        let mut statement = Query::update();
        statement
            .table("users")
            .value("credential_epoch", Expr::col("credential_epoch").add(1))
            .and_where(
                Expr::col("id").not_in_subquery(
                    Query::select()
                        .column("user_id")
                        .from(METHODS_TABLE)
                        .and_where(Expr::col("enrolled_at").is_not_null())
                        .to_owned(),
                ),
            );
        if role != AUTHENTICATED_ROLE {
            statement.and_where(
                Expr::col("id").in_subquery(
                    Query::select()
                        .column("user_id")
                        .from("user_roles")
                        .and_where(Expr::col("role").eq(role))
                        .to_owned(),
                ),
            );
        }
        self.db.execute(&statement).await
    }

    /// Check the second step of a sign-in of account `id` that passed its password: `input`
    /// is a current authenticator code or an unused recovery code (see the module
    /// documentation). Throttled per account, client address and network like passwords, in
    /// a budget of its own; a success clears the account's second-step failures.
    pub async fn check_second_step(
        &self,
        id: Uuid,
        input: &str,
        key: &TwoStepKey,
        client_ip: Option<IpAddr>,
    ) -> Result<SecondStep> {
        let account = account_key(id);
        let limit = self.credential_limit(throttle::TWO_STEP);
        let network_limit = self.network_limit(throttle::TWO_STEP_NETWORK);
        let now = Utc::now();
        let attempt = match throttle::admit_client(
            &self.db,
            &limit,
            &network_limit,
            &account,
            client_ip,
            now,
        )
        .await?
        {
            ClientAdmission::Admitted(attempt) => attempt,
            ClientAdmission::Throttled(retry_after) => {
                return Ok(SecondStep::Throttled { retry_after });
            }
        };
        match self.redeem_code(id, input, key, now).await? {
            Some(proof) => {
                attempt
                    .succeeded(&self.db, throttle::TWO_STEP, &account)
                    .await?;
                Ok(SecondStep::Verified(proof))
            }
            None => {
                attempt
                    .failed(&self.db, &limit, &network_limit, now)
                    .await?;
                Ok(SecondStep::Failed)
            }
        }
    }

    /// Use `input` as a second step of `id`: an authenticator code for a step later than the
    /// last one used, or an unused recovery code. `None` when it is neither.
    async fn redeem_code(
        &self,
        id: Uuid,
        input: &str,
        key: &TwoStepKey,
        now: DateTime<Utc>,
    ) -> Result<Option<SecondStepProof>> {
        let compact: String = input
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .collect();
        let Some((Some(sealed), Some(_), last_step, ..)) = self.method_row(id).await? else {
            return Ok(None);
        };
        if parse_code(&compact).is_some() {
            let Some(step) = key.open(id, &sealed)?.matching_step(&compact, now) else {
                return Ok(None);
            };
            if step <= last_step {
                return Ok(None);
            }
            // Compare-and-swap: of two concurrent uses of one code, one moves the step.
            let moved = self
                .db
                .execute(
                    &Query::update()
                        .table(METHODS_TABLE)
                        .value("last_step", step)
                        .and_where(Expr::col("user_id").eq(id))
                        .and_where(Expr::col("last_step").lt(step))
                        .and_where(Expr::col("enrolled_at").is_not_null())
                        .to_owned(),
                )
                .await?;
            return Ok((moved == 1).then_some(SecondStepProof::Authenticator));
        }
        let Some(code) = normalise_recovery_code(&compact) else {
            return Ok(None);
        };
        let used = self
            .db
            .execute(
                &Query::update()
                    .table(RECOVERY_TABLE)
                    .value("used_at", stamp(now))
                    .and_where(Expr::col("user_id").eq(id))
                    .and_where(Expr::col("digest").eq(key.recovery_digest(id, &code)))
                    .and_where(Expr::col("used_at").is_null())
                    .to_owned(),
            )
            .await?;
        if used != 1 {
            return Ok(None);
        }
        let left = self.two_step_status(id).await?.recovery_codes_left;
        Ok(Some(SecondStepProof::RecoveryCode { left }))
    }
}

/// Whether a setup started at `at` is past [`SETUP_LIFETIME`] at `now`.
fn expired(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    TimeDelta::from_std(SETUP_LIFETIME)
        .ok()
        .and_then(|lifetime| at.checked_add_signed(lifetime))
        .is_none_or(|end| end <= now)
}

/// Replace the account's recovery codes inside `tx`.
async fn replace_codes(
    tx: &mut corlith_db::Tx,
    id: Uuid,
    key: &TwoStepKey,
    now: DateTime<Utc>,
) -> Result<RecoveryCodes> {
    tx.execute(
        &Query::delete()
            .from_table(RECOVERY_TABLE)
            .and_where(Expr::col("user_id").eq(id))
            .to_owned(),
    )
    .await?;
    let codes = RecoveryCodes::generate();
    let mut insert = Query::insert();
    insert
        .into_table(RECOVERY_TABLE)
        .columns(["id", "user_id", "digest", "created_at"]);
    for code in &codes.0 {
        insert
            .values([
                Uuid::now_v7().into(),
                id.into(),
                key.recovery_digest(id, code).into(),
                stamp(now).into(),
            ])
            .map_err(built)?;
    }
    tx.execute(&insert).await?;
    Ok(codes)
}

impl RoleService {
    /// Mark `role` as requiring two-step sign-in of its members, or not. `anonymous` cannot be
    /// marked (nobody signs in as it). Raw: the gate's witness; the gate ends the sessions of
    /// members without an authenticator when a role is newly marked.
    pub async fn set_two_step_required(
        &self,
        gate: &crate::Authorized,
        role: &str,
        required: bool,
    ) -> Result<()> {
        gate.admitted_by(self.mint.as_ref())?;
        self.get(role).await?;
        if required && role == crate::ANONYMOUS_ROLE {
            return Err(Error::invalid(
                "two_step_required",
                "visitors who are not signed in cannot be asked for two-step sign-in",
            ));
        }
        let mut statement = Query::delete();
        statement
            .from_table(ROLES_TABLE)
            .and_where(Expr::col("role").eq(role));
        self.db.execute(&statement).await?;
        if required {
            self.db
                .execute(
                    &Query::insert()
                        .into_table(ROLES_TABLE)
                        .columns(["role"])
                        .values([role.into()])
                        .map_err(built)?
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    /// The roles marked as requiring two-step sign-in.
    pub async fn two_step_roles(&self) -> Result<BTreeSet<String>> {
        let rows: Vec<(String,)> = self
            .db
            .fetch_all(&Query::select().column("role").from(ROLES_TABLE).to_owned())
            .await?;
        Ok(rows.into_iter().map(|(role,)| role).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The RFC 6238 appendix B secret for SHA-1.
    fn rfc_secret() -> Secret {
        Secret::from_bytes(b"12345678901234567890")
    }

    fn at(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, 0).expect("a time")
    }

    #[test]
    fn codes_match_the_rfc_6238_vectors() {
        // RFC 6238 appendix B (SHA-1), last six of the eight digits.
        for (time, code) in [
            (59, 94_287_082_u32),
            (1_111_111_109, 7_081_804),
            (1_111_111_111, 14_050_471),
            (1_234_567_890, 89_005_924),
            (2_000_000_000, 69_279_037),
            (20_000_000_000, 65_353_130),
        ] {
            assert_eq!(
                rfc_secret().code_at(time_step(at(time))),
                code % 1_000_000,
                "{time}"
            );
        }
        // RFC 4226 appendix D: counter 0 and 1.
        assert_eq!(rfc_secret().code_at(0), 755_224);
        assert_eq!(rfc_secret().code_at(1), 287_082);
    }

    #[test]
    fn codes_are_accepted_one_step_either_side_only() {
        let secret = rfc_secret();
        let now = at(1_111_111_111);
        let step = time_step(now);
        let code = |step: i64| format!("{:06}", secret.code_at(step));
        for offset in -1..=1 {
            assert_eq!(
                secret.matching_step(&code(step + offset), now),
                Some(step + offset)
            );
        }
        for offset in [-3, -2, 2, 3] {
            assert_eq!(secret.matching_step(&code(step + offset), now), None);
        }
        for malformed in ["", "12345", "1234567", "12a456", " 123456", "１２３４５６"] {
            assert_eq!(secret.matching_step(malformed, now), None, "{malformed}");
        }
    }

    #[test]
    fn base32_and_the_otpauth_address() {
        // RFC 4648 §10.
        for (plain, encoded) in [
            ("", ""),
            ("f", "MY"),
            ("fo", "MZXQ"),
            ("foo", "MZXW6"),
            ("foob", "MZXW6YQ"),
            ("fooba", "MZXW6YTB"),
            ("foobar", "MZXW6YTBOI"),
        ] {
            assert_eq!(base32(plain.as_bytes()), encoded);
        }
        let uri = rfc_secret().otpauth_uri("My Site", "ada@example.com");
        assert_eq!(
            uri,
            "otpauth://totp/My%20Site:ada%40example.com?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ\
             &issuer=My%20Site&algorithm=SHA1&digits=6&period=30"
        );
        assert_eq!(Secret::generate().base32().len(), 32);
        assert_eq!(format!("{:?}", rfc_secret()), "Secret([redacted])");
    }

    #[test]
    fn sealed_secrets_open_only_for_their_account_and_key() {
        let key = TwoStepKey::generate();
        let (ada, bob) = (Uuid::now_v7(), Uuid::now_v7());
        let secret = Secret::generate();
        let sealed = key.seal(ada, &secret).expect("sealed");
        assert!(sealed.starts_with("v1.") && sealed.len() <= 160, "{sealed}");
        assert!(!sealed.contains(&hex::encode(&secret.0)));
        assert_eq!(key.open(ada, &sealed).expect("opens"), secret);
        assert_ne!(
            key.seal(ada, &secret).expect("sealed"),
            sealed,
            "fresh nonce"
        );
        assert!(key.open(bob, &sealed).is_err(), "another account");
        assert!(
            TwoStepKey::generate().open(ada, &sealed).is_err(),
            "another key"
        );
        let mut tampered = sealed.clone().into_bytes();
        let last = tampered.len() - 1;
        tampered[last] = if tampered[last] == b'0' { b'1' } else { b'0' };
        let tampered = String::from_utf8(tampered).expect("hex");
        assert!(key.open(ada, &tampered).is_err(), "changed");
        for broken in ["", "v1.", "v2.00", "v1.zz", "v1.0011"] {
            assert!(key.open(ada, broken).is_err(), "{broken}");
        }
        assert_eq!(
            TwoStepKey::from_hex(&key.to_hex()).expect("round trip"),
            key
        );
        assert!(TwoStepKey::from_hex("00").is_none());
        assert_eq!(format!("{key:?}"), "TwoStepKey([redacted])");
    }

    #[test]
    fn recovery_codes_have_their_shape_and_digests_are_keyed() {
        let codes = RecoveryCodes::generate();
        let shown = codes.shown();
        assert_eq!(shown.len(), RECOVERY_CODE_COUNT);
        assert_eq!(
            shown.iter().collect::<BTreeSet<_>>().len(),
            RECOVERY_CODE_COUNT
        );
        for code in &shown {
            assert_eq!(code.len(), RECOVERY_CODE_LEN + 3, "{code}");
            assert_eq!(
                normalise_recovery_code(code).as_deref(),
                Some(code.replace('-', "").as_str())
            );
            assert_eq!(
                normalise_recovery_code(&code.to_lowercase().replace('-', " ")),
                normalise_recovery_code(code)
            );
        }
        for bad in [
            "",
            "ABCD-EFGH",
            "ABCD-EFGH-JKLM-NPQ0",
            "ABCD-EFGH-JKLM-NPQRS",
        ] {
            assert_eq!(normalise_recovery_code(bad), None, "{bad}");
        }
        assert!(!format!("{codes:?}").contains(&codes.0[0]));
        let (key, user) = (TwoStepKey::generate(), Uuid::now_v7());
        let digest = key.recovery_digest(user, "AAAA");
        assert_eq!(digest.len(), 64);
        assert_ne!(digest, key.recovery_digest(Uuid::now_v7(), "AAAA"));
        assert_ne!(digest, TwoStepKey::generate().recovery_digest(user, "AAAA"));
    }

    #[test]
    fn setups_expire() {
        let now = at(1_000_000);
        assert!(!expired(now, now));
        let lifetime = i64::try_from(SETUP_LIFETIME.as_secs()).expect("fits");
        assert!(!expired(at(1_000_000 - lifetime + 1), now));
        assert!(expired(at(1_000_000 - lifetime), now));
        assert_eq!(binding_of("x").len(), 32);
        assert_ne!(binding_of("x"), binding_of("y"));
    }
}
