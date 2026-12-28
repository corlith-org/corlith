//! Self-service account flows: sign-up with email verification, and password reset.
//!
//! Both start with a *request* that answers the same way whatever the address is
//! ([`RequestOutcome::Accepted`], or [`RequestOutcome::Throttled`] decided only by the
//! address as typed and the client IP), and continue only through a single-use token sent
//! to the address by an [`AccountNotifier`](crate::AccountNotifier). What differs between
//! known and unknown addresses is solely which notice the address's owner receives.
//!
//! **A sign-up asks for an address** (seventh review X1) and nothing else. The username is chosen
//! with the password on the confirmation page, by whoever holds the link: so whether a username
//! is free never depends on the state of another address, and only the inbox's owner learns
//! anything about usernames. Until then the pending account carries a placeholder username
//! ([`pending_username`]).
//!
//! **Update emails** about the product and its security are wanted or not by the same person on the
//! same page (off unless they say so), for anybody can type somebody's address into the sign-up
//! form (eighty-third review BX3); and later on the account's own page
//! ([`UserService::choose_updates`]). Nothing sends those emails yet.
//!
//! **Redeeming a link** is budgeted per client IP and per token, checked before any hashing,
//! and only one redemption of a token hashes at a time (seventh review X3); the hashing
//! itself has a bounded concurrency ([`PasswordHashing`](crate::PasswordHashing)).
//!
//! **A request that waits** (eighty-second review BW10). When its message cannot be delivered, the
//! application runs a request again, for hours if need be, with a fresh link each time. It is
//! counted against the limits the first time only: [`Requested::standing`] says what it found then,
//! and whoever runs it again passes that. A request whose account is not as it was
//! ([`Standing`]) ends there ([`RequestEffect::Ended`]): a link asked for before a password
//! changed must not come afterwards, and nothing is begun anew for an account that is gone.
//!
//! The request methods ([`UserService::start_registration`],
//! [`UserService::start_password_reset`]) and [`UserService::prune_sign_ups`] write accounts
//! and tokens, so they take the authority gate's witness: the application runs them through
//! its gate, which audits them (seventh review X8).

use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::{Error, Message, Result, Text, ValidationErrors, msg};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Timestamp, Tx};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{built, is_unique, stamp};
use crate::fair::HashClaim;
use crate::notify::{AccountNotice, AccountNotifier};
use crate::password::check_password;
use crate::throttle::{self, Admission, Limit};
use crate::token::{self, SecretToken, TokenPurpose, constant_time_eq};
#[cfg(doc)]
use crate::user::fold_identifier;
use crate::user::{
    PreparedPassword, User, UserService, UserStatus, account_key, check_email, check_username,
    fetch_user, fold, store_password, updates_choice,
};

/// Stored as the password hash of an account that has none yet (a pending sign-up). It is
/// not a valid hash, so nothing verifies against it.
const NO_PASSWORD: &str = "!";

/// The English wording of [`token_busy`]: another request is redeeming the same link right
/// now (only its holder can see this).
pub const TOKEN_BUSY: &str = "is being used by another request; try again in a moment";
/// The English wording of [`token_throttled`]: too many redemption attempts from this client
/// or with this link.
pub const TOKEN_THROTTLED: &str = "has been tried too many times; wait a while and try again";

/// The message of [`TOKEN_BUSY`], shown in the viewer's language.
pub fn token_busy() -> Message {
    msg!("auth-token-busy")
}

/// The message of [`TOKEN_THROTTLED`], shown in the viewer's language.
pub fn token_throttled() -> Message {
    msg!("auth-token-throttled")
}

/// How long a sign-in link ([`UserService::issue_sign_in`]) can be used.
pub const SIGN_IN_LINK_TTL: Duration = Duration::from_secs(10 * 60);

/// Limits and lifetimes of the self-service flows.
#[derive(Debug, Clone)]
pub struct SelfServiceConfig {
    /// How long a link that confirms an address stays valid, of a sign-up or of an account that
    /// is there already. An unconfirmed sign-up is deleted once its link has expired.
    pub verification_ttl: Duration,
    /// The longest an unconfirmed sign-up exists, however many fresh links it is sent: it is
    /// deleted this long after it was created (seventh review X4).
    pub pending_lifetime: Duration,
    /// How long a password-reset link stays valid.
    pub reset_ttl: Duration,
    /// Requests per address (as typed, lowercased) per window, for each of sign-up and reset.
    /// Bounds how many messages anyone can make the site send to one inbox. Also how often one
    /// account may ask for a link to one address: its own, or one to change to.
    pub max_requests_per_email: i64,
    /// Requests of one account per window to change its address, whatever addresses it names.
    pub max_address_requests_per_account: i64,
    /// Requests per window to change to one address, whichever accounts make them. So many
    /// messages at most does whoever reads it get by them, be it links or notices that somebody
    /// asked for the address. Above `max_requests_per_email`, so that no single account can keep
    /// others from an address. What the owner asks for the address they have is not counted.
    pub max_requests_for_address: i64,
    /// Requests per client IP per window, for each of sign-up and reset.
    pub max_requests_per_ip: i64,
    /// The sliding window both request limits count over.
    pub request_window: Duration,
    /// Redemption attempts (confirming a sign-up, resetting a password) per link per
    /// `redemption_window`, counted before any hashing.
    pub max_redemptions_per_token: i64,
    /// Redemption attempts per client IP per `redemption_window`.
    pub max_redemptions_per_ip: i64,
    pub redemption_window: Duration,
}

impl Default for SelfServiceConfig {
    fn default() -> Self {
        Self {
            verification_ttl: Duration::from_secs(24 * 60 * 60),
            pending_lifetime: Duration::from_secs(3 * 24 * 60 * 60),
            reset_ttl: Duration::from_secs(60 * 60),
            max_requests_per_email: 3,
            max_address_requests_per_account: 6,
            max_requests_for_address: 6,
            max_requests_per_ip: 20,
            request_window: Duration::from_secs(60 * 60),
            max_redemptions_per_token: 10,
            max_redemptions_per_ip: 30,
            redemption_window: Duration::from_secs(60 * 60),
        }
    }
}

/// Input for [`UserService::start_registration`]: the address. The username, the password and
/// whether update emails are wanted are chosen when the address is confirmed
/// ([`UserService::verify_email_prepared`]), so whoever controls the inbox — and only they —
/// chooses them; a stranger who signs up with someone else's address first can plant none.
#[derive(Debug, Clone, Default)]
pub struct SignUp {
    pub email: String,
}

impl SignUp {
    pub fn new(email: impl Into<String>) -> Self {
        Self {
            email: email.into(),
        }
    }
}

/// The response to a self-service request. Identical for known and unknown addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestOutcome {
    /// "If the address can be used, we've sent a message to it."
    Accepted,
    /// Too many requests for this address or from this IP; nothing was sent.
    Throttled { retry_after: Duration },
}

/// What a self-service request did, for the gate's audit record. Never shown to the
/// requester, whose answer is [`outcome`](Self::outcome) only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Requested {
    pub outcome: RequestOutcome,
    pub effect: RequestEffect,
    /// Unconfirmed sign-ups that were over and deleted first (sign-up requests only).
    pub pruned: u64,
    /// What to pass when this request is run again because its message was not delivered. `None`
    /// when there is no message.
    pub standing: Option<Standing>,
}

impl Requested {
    /// Nothing was done, and `outcome` is the answer.
    pub fn nothing(outcome: RequestOutcome) -> Self {
        Self {
            outcome,
            effect: RequestEffect::Nothing,
            pruned: 0,
            standing: None,
        }
    }

    /// The account of a request that waited is not as it was.
    pub(crate) fn ended() -> Self {
        Self {
            effect: RequestEffect::Ended,
            ..Self::nothing(RequestOutcome::Accepted)
        }
    }
}

/// The account a counted request is about, as it was then. A new password, another address, status
/// or role change the epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Standing {
    pub account: Uuid,
    pub credential_epoch: i64,
}

/// The authority writes a self-service request made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RequestEffect {
    /// Nothing written to accounts or tokens (throttled, an address with an account, an
    /// address without one).
    Nothing,
    /// A pending account was created and sent its confirmation link.
    SignedUp { user_id: Uuid },
    /// A fresh link of `purpose` replaced the account's earlier one.
    LinkIssued {
        user_id: Uuid,
        purpose: TokenPurpose,
    },
    /// The request had been counted earlier, and its account changed since: nothing was done.
    Ended,
}

/// The shape check of a self-service sign-up's address: [`crate::validate_email`], and the
/// address must already be in its normalized (NFKC) form, so the only other spellings of a
/// stored address are case variants of the same mailbox (seventh review X4). Errors are keyed
/// `email`; they depend on the input alone.
pub fn validate_sign_up_email(email: &str) -> ValidationErrors {
    use unicode_normalization::UnicodeNormalization;
    let mut errors = ValidationErrors::new();
    check_email(&mut errors, email);
    if errors.is_empty() && email.nfkc().collect::<String>() != email {
        errors.add("email", msg!("auth-email-not-normalized"));
    }
    errors
}

/// The username a pending sign-up carries until its link's holder chooses one: unique, and
/// shown to nobody but administrators.
pub fn pending_username(id: Uuid) -> String {
    format!("pending-{}", id.simple())
}

/// Tokens being redeemed right now in this process: only one redemption of a token hashes
/// at a time. Clones of a [`UserService`] share it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Redeeming(Arc<Mutex<HashSet<Uuid>>>);

impl Redeeming {
    fn claim(&self, id: Uuid) -> Option<TokenClaim> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(id).then(|| TokenClaim {
            redeeming: self.clone(),
            id,
        })
    }
}

/// A claim on one token's redemption, released when dropped (with the
/// [`PreparedPassword`] that carries it, after the redemption).
#[derive(Debug)]
pub(crate) struct TokenClaim {
    redeeming: Redeeming,
    id: Uuid,
}

impl Drop for TokenClaim {
    fn drop(&mut self) {
        self.redeeming
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

/// A token row, as looked up for redemption.
#[derive(sqlx::FromRow)]
struct TokenRow {
    user_id: Uuid,
    purpose: String,
    token_hash: String,
    expires_at: Timestamp,
    address: Option<String>,
    credential_epoch: Option<i64>,
}

/// A token found by [`found_token`]: it is whole, of the purpose asked for and not over.
pub(crate) struct FoundToken {
    pub id: Uuid,
    pub user: User,
    /// What it is bound to besides ([`Bound`]).
    pub address: Option<String>,
    pub credential_epoch: Option<i64>,
}

/// What a link that confirms an address is bound to besides its account.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bound<'a> {
    pub address: &'a str,
    pub credential_epoch: i64,
}

impl UserService {
    /// Start a self-registration (raw: the authority gate runs it). A shape error in the
    /// address is reported (it depends on the input alone); everything else answers
    /// [`RequestOutcome::Accepted`] and differs only in the notice sent to the address:
    ///
    /// * a new address: a pending account is created (it cannot log in) and a
    ///   [`AccountNotice::VerifyEmail`] link is sent;
    /// * the address of a pending sign-up, in any spelling ([`fold_identifier`]): a fresh link
    ///   replaces the earlier one and goes to the *stored* address (never to the spelling just
    ///   typed); nothing else changes, so a stranger can neither rename nor take it over;
    /// * the address of an existing account: [`AccountNotice::AlreadyRegistered`].
    ///
    /// Requests are limited per address and per client IP
    /// ([`SelfServiceConfig::max_requests_per_email`]). Sign-ups that are over are pruned
    /// first. With `earlier`, the request was counted already and is run again (see the module
    /// documentation).
    pub async fn start_registration(
        &self,
        gate: &crate::Authorized,
        sign_up: SignUp,
        client_ip: Option<IpAddr>,
        earlier: Option<&Standing>,
    ) -> Result<Requested> {
        gate.admitted_by(self.mint.as_ref())?;
        let notifier = self.notifier()?;
        let email = sign_up.email.trim();
        validate_sign_up_email(email).into_result()?;

        let now = Utc::now();
        let limit = self.request_limit(throttle::REGISTRATION);
        if earlier.is_none()
            && let Some(outcome) = self.admit_request(&limit, email, client_ip, now).await?
        {
            return Ok(Requested::nothing(outcome));
        }
        let pruned = self.prune_pending(now).await?;

        let existing = self.holder_of(email).await?;
        let found = existing.as_ref().map(|(_, _, standing)| *standing);
        if earlier.is_some() && earlier != found.as_ref() {
            return Ok(Requested {
                pruned,
                ..Requested::ended()
            });
        }
        let existing = existing.map(|(email, status, standing)| (standing.account, email, status));
        let (notice, effect) = match existing {
            // A pending sign-up, in any spelling: a fresh link, to the stored address.
            Some((user_id, stored, status)) if status == UserStatus::Pending.as_str() => (
                Some(self.verification_notice(user_id, &stored, now).await?),
                RequestEffect::LinkIssued {
                    user_id,
                    purpose: TokenPurpose::VerifyEmail,
                },
            ),
            Some((user_id, stored, _)) => (
                Some(AccountNotice::AlreadyRegistered {
                    user_id,
                    email: stored,
                }),
                RequestEffect::Nothing,
            ),
            None => match self.insert_pending(email, now).await {
                Ok(user_id) => (
                    Some(self.verification_notice(user_id, email, now).await?),
                    RequestEffect::SignedUp { user_id },
                ),
                // A concurrent request for the same address won; it sends the link.
                Err(error) if is_unique(&error, "users_email_key") => {
                    (None, RequestEffect::Nothing)
                }
                Err(error) => return Err(error),
            },
        };
        // An account that has just been made has its first epoch.
        let made = match effect {
            RequestEffect::SignedUp { user_id } => Some(Standing {
                account: user_id,
                credential_epoch: 0,
            }),
            _ => None,
        };
        let standing = notice.as_ref().and(found.or(made));
        if let Some(notice) = notice {
            deliver(notifier.as_ref(), notice).await;
        }
        Ok(Requested {
            outcome: RequestOutcome::Accepted,
            effect,
            pruned,
            standing,
        })
    }

    /// The account whose address is `email`: that address as stored, its status and standing.
    async fn holder_of(&self, email: &str) -> Result<Option<(String, String, Standing)>> {
        let found: Option<(Uuid, String, String, i64)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["id", "email", "status", "credential_epoch"])
                    .from("users")
                    .and_where(Expr::col("email_folded").eq(fold(email)))
                    .to_owned(),
            )
            .await?;
        Ok(found.map(|(account, email, status, credential_epoch)| {
            let standing = Standing {
                account,
                credential_epoch,
            };
            (email, status, standing)
        }))
    }

    /// Whether a sign-up with `email` that found `earlier` when it was counted would be carried out
    /// if it were run again ([`start_registration`](Self::start_registration)). A read.
    pub async fn registration_stands(&self, email: &str, earlier: &Standing) -> Result<bool> {
        let found = self.holder_of(email.trim()).await?;
        Ok(found.is_some_and(|(_, _, standing)| standing == *earlier))
    }

    /// Finish a self-registration: confirm the address, choose the username and set the
    /// password. The account can log in afterwards. Any unusable token gives the same `token`
    /// field error, checked first; then a malformed or taken username, or a password that
    /// fails the policy, is reported and leaves the token usable. The account wants no update
    /// emails, whatever a pending account of an earlier version says.
    pub async fn verify_email(
        &self,
        gate: &crate::Authorized,
        token: &str,
        username: &str,
        password: &str,
    ) -> Result<User> {
        self.verify_email_with(gate, token, username, password, false, None)
            .await
    }

    /// [`verify_email`](Self::verify_email) with the password hashed ahead
    /// ([`prepare_verification`](Self::prepare_verification)), and with whether the link's holder
    /// wants update emails.
    pub async fn verify_email_prepared(
        &self,
        gate: &crate::Authorized,
        token: &str,
        username: &str,
        password: &str,
        updates_opt_in: bool,
        prepared: PreparedPassword,
    ) -> Result<User> {
        let prepared = Some(prepared);
        self.verify_email_with(gate, token, username, password, updates_opt_in, prepared)
            .await
    }

    /// Check that `token` could finish a registration with `username` and `password`, and
    /// hash the password, without consuming anything or taking any lock: the work to do
    /// before the authority gate's lock. Each step comes before the costly one:
    ///
    /// 1. the attempt is counted against the client's and the token's redemption budgets
    ///    ([`SelfServiceConfig::max_redemptions_per_ip`]), whether or not the token exists
    ///    (one that is not shaped like a token is refused at once);
    /// 2. the token must be redeemable (the same error as at redemption);
    /// 3. the username and the password must pass their checks, and the username be free;
    /// 4. the token is claimed in this process: a concurrent redemption of it is refused
    ///    ([`TOKEN_BUSY`]) instead of hashing too;
    /// 5. the password is hashed (with bounded concurrency).
    ///
    /// The claim travels with the returned [`PreparedPassword`] and ends when it is dropped.
    pub async fn prepare_verification(
        &self,
        token: &str,
        username: &str,
        password: &str,
        client_ip: Option<IpAddr>,
    ) -> Result<PreparedPassword> {
        let attempt = self.admit_redemption(token, client_ip).await?;
        let (token_id, user) = self.peek_token(token, TokenPurpose::VerifyEmail).await?;
        if user.status != UserStatus::Pending {
            return Err(invalid_token());
        }
        let username = username.trim();
        check_chosen(&user, username, password)?;
        self.check_username_free(&user, username).await?;
        let claim = HashClaim::new()
            .client(client_ip)
            .account(account_key(user.id));
        self.claim_and_hash(token_id, password, attempt, &claim)
            .await
    }

    /// As [`prepare_verification`](Self::prepare_verification), for a password reset (the
    /// account must be active).
    pub async fn prepare_reset(
        &self,
        token: &str,
        password: &str,
        client_ip: Option<IpAddr>,
    ) -> Result<PreparedPassword> {
        let attempt = self.admit_redemption(token, client_ip).await?;
        let (token_id, user) = self.peek_token(token, TokenPurpose::PasswordReset).await?;
        if !user.is_active() {
            return Err(invalid_token());
        }
        check_new_password(&user, password)?;
        let claim = HashClaim::new()
            .client(client_ip)
            .account(account_key(user.id));
        self.claim_and_hash(token_id, password, attempt, &claim)
            .await
    }

    /// Count a redemption attempt (by the token as presented, and by the client) before
    /// anything else; refused past either budget. A token that is not even shaped like one
    /// is refused at once, with nothing looked up or recorded. Returns the attempt, which a
    /// redemption that never hashed forgets ([`claim_and_hash`](Self::claim_and_hash)).
    pub(crate) async fn admit_redemption(
        &self,
        token: &str,
        client_ip: Option<IpAddr>,
    ) -> Result<Uuid> {
        let (token_id, _) = token::parse(token).ok_or_else(invalid_token)?;
        let config = &self.self_service;
        let limit = Limit {
            action: throttle::REDEMPTION,
            max_per_key: config.max_redemptions_per_token,
            max_per_ip: config.max_redemptions_per_ip,
            window: config.redemption_window,
        };
        let key = format!("token:{}", token_id.simple());
        let ip = client_ip.map(throttle::ip_bucket);
        let now = Utc::now();
        let admission = throttle::admit(&self.db, &limit, &key, ip.as_deref(), now).await?;
        throttle::prune(&self.db, &limit, now).await?;
        match admission {
            Admission::Admitted(attempt) => Ok(attempt),
            Admission::Throttled(_) => {
                tracing::warn!(ip = ?ip, "token redemption throttled");
                Err(Error::invalid("token", token_throttled()))
            }
        }
    }

    /// Whether `username` is free for the pending account `user` (an early check: the
    /// redemption's own update is what holds under concurrency).
    async fn check_username_free(&self, user: &User, username: &str) -> Result<()> {
        let taken: Option<(Uuid,)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .column("id")
                    .from("users")
                    .and_where(Expr::col("username_folded").eq(fold(username)))
                    .and_where(Expr::col("id").ne(user.id))
                    .to_owned(),
            )
            .await?;
        match taken {
            Some(_) => Err(username_taken()),
            None => Ok(()),
        }
    }

    /// Claim the token in this process and hash `password`. When no hashing permit came free
    /// in time (eighth review Y7), nothing was checked: the redemption `attempt` is forgotten,
    /// so a flood that keeps hashing busy cannot use up the token's or the client's budget
    /// (ninth review Z4), and the answer is the same "busy, retry" as a login's.
    async fn claim_and_hash(
        &self,
        token_id: Uuid,
        password: &str,
        attempt: Uuid,
        hashing_claim: &HashClaim,
    ) -> Result<PreparedPassword> {
        let claim = self
            .redeeming
            .claim(token_id)
            .ok_or_else(|| Error::invalid("token", token_busy()))?;
        let hash = match self.config.hashing.hash_as(hashing_claim, password).await {
            Err(error) if crate::password::is_hashing_busy(&error) => {
                throttle::forget(&self.db, attempt).await?;
                tracing::warn!("token redemption answered busy: password hashing is saturated");
                return Err(error);
            }
            hash => hash?,
        };
        Ok(PreparedPassword::claimed(hash, claim))
    }

    /// The token id and user of a redeemable `token` of `purpose` (read only).
    async fn peek_token(&self, token: &str, purpose: TokenPurpose) -> Result<(Uuid, User)> {
        let mut tx = self.db.begin().await?;
        let found = redeemable(&mut tx, token, purpose, Timestamp::now()).await;
        tx.rollback().await?;
        found
    }

    async fn verify_email_with(
        &self,
        gate: &crate::Authorized,
        token: &str,
        username: &str,
        password: &str,
        updates_opt_in: bool,
        prepared: Option<PreparedPassword>,
    ) -> Result<User> {
        gate.admitted_by(self.mint.as_ref())?;
        let now = Timestamp::now();
        // A write transaction from the start: on SQLite it holds the write lock, so
        // concurrent redemptions run one after the other and only the first finds the row.
        let mut tx = self.db.begin_write().await?;
        let (token_id, user) = redeemable(&mut tx, token, TokenPurpose::VerifyEmail, now).await?;
        // Only a pending sign-up is confirmed (any status change deletes its tokens).
        if user.status != UserStatus::Pending {
            return Err(invalid_token());
        }
        let username = username.trim();
        check_chosen(&user, username, password)?;
        // The claim (if any) is held until this redemption is over.
        let (hash, _claim) = match prepared {
            Some(prepared) => prepared.into_parts(),
            None => (
                self.config
                    .hashing
                    .hash_as(&HashClaim::new().account(account_key(user.id)), password)
                    .await?,
                None,
            ),
        };
        let renamed = tx
            .execute(
                &Query::update()
                    .table("users")
                    .value("username", username)
                    .value("username_folded", fold(username))
                    .and_where(Expr::col("id").eq(user.id))
                    .to_owned(),
            )
            .await;
        match renamed {
            Ok(_) => {}
            Err(error) if is_unique(&error, "users_username_key") => {
                return Err(username_taken());
            }
            Err(error) => return Err(error),
        }
        consume(&mut tx, token_id).await?;
        store_password(&mut tx, user.id, &hash, now).await?;
        tx.execute(
            &Query::update()
                .table("users")
                .value("email_verified_at", now)
                .value("status", UserStatus::Active.as_str())
                .values(updates_choice(updates_opt_in, now))
                .and_where(Expr::col("id").eq(user.id))
                .and_where(Expr::col("status").eq(UserStatus::Pending.as_str()))
                .to_owned(),
        )
        .await?;
        let user = fetch_user(&mut tx, user.id).await?;
        tx.commit().await?;
        Ok(user)
    }

    /// Start a password reset (raw: the authority gate runs it). A shape error in `email` is
    /// reported; otherwise the answer is [`RequestOutcome::Accepted`] (or throttled, per
    /// address and IP) whether or not the address belongs to an account. Only an active,
    /// confirmed account receives a [`AccountNotice::PasswordReset`] link, which replaces any
    /// earlier one. With `earlier`, the request was counted already and is run again (see the
    /// module documentation).
    pub async fn start_password_reset(
        &self,
        gate: &crate::Authorized,
        email: &str,
        client_ip: Option<IpAddr>,
        earlier: Option<&Standing>,
    ) -> Result<Requested> {
        gate.admitted_by(self.mint.as_ref())?;
        let notifier = self.notifier()?;
        let email = email.trim();
        let mut errors = ValidationErrors::new();
        check_email(&mut errors, email);
        errors.into_result()?;

        let now = Utc::now();
        let limit = self.request_limit(throttle::PASSWORD_RESET);
        if earlier.is_none()
            && let Some(outcome) = self.admit_request(&limit, email, client_ip, now).await?
        {
            return Ok(Requested::nothing(outcome));
        }
        let account = self.can_reset(email).await?;
        let standing = account.as_ref().map(|(_, standing)| *standing);
        if earlier.is_some() && earlier != standing.as_ref() {
            return Ok(Requested::ended());
        }
        let mut effect = RequestEffect::Nothing;
        if let Some((stored_email, Standing { account, .. })) = account {
            let user_id = account;
            let expires_at = expiry(now, self.self_service.reset_ttl);
            let token = self
                .issue_token(user_id, TokenPurpose::PasswordReset, now, expires_at, None)
                .await?;
            let notice = AccountNotice::PasswordReset {
                user_id,
                email: stored_email,
                token,
                expires_at,
            };
            deliver(notifier.as_ref(), notice).await;
            effect = RequestEffect::LinkIssued {
                user_id,
                purpose: TokenPurpose::PasswordReset,
            };
        }
        Ok(Requested {
            outcome: RequestOutcome::Accepted,
            effect,
            pruned: 0,
            standing,
        })
    }

    /// The account a reset for `email` would send a link to: its address as stored, and standing.
    async fn can_reset(&self, email: &str) -> Result<Option<(String, Standing)>> {
        let account: Option<(Uuid, String, String, Option<Timestamp>, i64)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .columns([
                        "id",
                        "email",
                        "status",
                        "email_verified_at",
                        "credential_epoch",
                    ])
                    .from("users")
                    .and_where(Expr::col("email_folded").eq(fold(email)))
                    .to_owned(),
            )
            .await?;
        Ok(account.and_then(|(id, email, status, confirmed, epoch)| {
            let standing = Standing {
                account: id,
                credential_epoch: epoch,
            };
            (confirmed.is_some() && status == UserStatus::Active.as_str())
                .then_some((email, standing))
        }))
    }

    /// Whether a reset for `email` that found `earlier` when it was counted would be carried out if
    /// it were run again ([`start_password_reset`](Self::start_password_reset)). A read.
    pub async fn password_reset_stands(&self, email: &str, earlier: &Standing) -> Result<bool> {
        let found = self.can_reset(email.trim()).await?;
        Ok(found.is_some_and(|(_, standing)| standing == *earlier))
    }

    /// Finish a password reset: set the new password, void every outstanding reset token,
    /// bump the credential epoch (ending existing sessions) and clear the account's login
    /// failures, so a reset is also the way out of a lockout. Errors as for
    /// [`verify_email`](Self::verify_email); a blocked account cannot be reset.
    pub async fn reset_password(
        &self,
        gate: &crate::Authorized,
        token: &str,
        password: &str,
    ) -> Result<User> {
        self.reset_password_with(gate, token, password, None).await
    }

    /// [`reset_password`](Self::reset_password) with the password hashed ahead
    /// ([`prepare_reset`](Self::prepare_reset)).
    pub async fn reset_password_prepared(
        &self,
        gate: &crate::Authorized,
        token: &str,
        password: &str,
        prepared: PreparedPassword,
    ) -> Result<User> {
        self.reset_password_with(gate, token, password, Some(prepared))
            .await
    }

    async fn reset_password_with(
        &self,
        gate: &crate::Authorized,
        token: &str,
        password: &str,
        prepared: Option<PreparedPassword>,
    ) -> Result<User> {
        gate.admitted_by(self.mint.as_ref())?;
        let now = Timestamp::now();
        // See `verify_email` for why this is a write transaction from the start.
        let mut tx = self.db.begin_write().await?;
        let (token_id, user) = redeemable(&mut tx, token, TokenPurpose::PasswordReset, now).await?;
        if !user.is_active() {
            return Err(invalid_token());
        }
        check_new_password(&user, password)?;
        let (hash, _claim) = match prepared {
            Some(prepared) => prepared.into_parts(),
            None => (
                self.config
                    .hashing
                    .hash_as(&HashClaim::new().account(account_key(user.id)), password)
                    .await?,
                None,
            ),
        };
        consume(&mut tx, token_id).await?;
        store_password(&mut tx, user.id, &hash, now).await?;
        let user = fetch_user(&mut tx, user.id).await?;
        tx.commit().await?;
        throttle::clear(&self.db, throttle::LOGIN, &account_key(user.id)).await?;
        Ok(user)
    }

    /// Issue a link that signs account `id` in once (raw: the authority gate runs it), good for
    /// [`SIGN_IN_LINK_TTL`], replacing any earlier one of either kind. Only for an active account;
    /// whether its address is confirmed says nothing here, since the operator hands the link over
    /// (sixty-eighth review BI5). An account that uses two-step sign-in, or must, gets one only
    /// for `recovery`: the link then stands for the second step as well.
    pub async fn issue_sign_in(
        &self,
        gate: &crate::Authorized,
        id: Uuid,
        recovery: bool,
    ) -> Result<(SecretToken, DateTime<Utc>)> {
        gate.admitted_by(self.mint.as_ref())?;
        let user = self.get(id).await?;
        if !user.is_active() {
            return Err(Error::conflict(
                Text::from(msg!("auth-sign-in-link-inactive")).current(),
            ));
        }
        if !recovery && self.uses_two_step(id).await? {
            return Err(Error::conflict(
                Text::from(msg!("auth-sign-in-link-two-step")).current(),
            ));
        }
        let (purpose, other) = if recovery {
            (TokenPurpose::SignInRecovery, TokenPurpose::SignIn)
        } else {
            (TokenPurpose::SignIn, TokenPurpose::SignInRecovery)
        };
        self.db
            .execute(
                &Query::delete()
                    .from_table("user_tokens")
                    .and_where(Expr::col("user_id").eq(id))
                    .and_where(Expr::col("purpose").eq(other.as_str()))
                    .to_owned(),
            )
            .await?;
        let now = Utc::now();
        let expires_at = expiry(now, SIGN_IN_LINK_TTL);
        let token = self.issue_token(id, purpose, now, expires_at, None).await?;
        Ok((token, expires_at))
    }

    /// Whether the account has an authenticator, or a role of it requires one.
    async fn uses_two_step(&self, id: Uuid) -> Result<bool> {
        Ok(self.two_step_status(id).await?.enrolled() || self.two_step_required(id).await?)
    }

    /// Whether sign-in link `token` could be redeemed now, within the redemption budgets (per
    /// link and per client): asked before the gate's lock is taken, so a flood of bogus links
    /// never queues for it.
    pub async fn admit_sign_in(&self, token: &str, client_ip: Option<IpAddr>) -> Result<()> {
        self.admit_redemption(token, client_ip).await?;
        match self.peek_token(token, TokenPurpose::SignIn).await {
            Err(Error::Validation(_)) => self
                .peek_token(token, TokenPurpose::SignInRecovery)
                .await
                .map(drop),
            other => other.map(drop),
        }
    }

    /// Use up sign-in link `token` (raw: the authority gate runs it): its account, the account's
    /// credential epoch, and whether it was issued for recovery. The account is looked at again
    /// now: one no longer active, or — unless the link was issued for recovery — one that uses
    /// two-step sign-in since, is refused like a link that never was. A link that is used is a
    /// sign-in: the account's last one is now.
    pub async fn redeem_sign_in(
        &self,
        gate: &crate::Authorized,
        token: &str,
    ) -> Result<(User, i64, bool)> {
        gate.admitted_by(self.mint.as_ref())?;
        let now = Timestamp::now();
        let mut tx = self.db.begin_write().await?;
        let (found, recovery) = match redeemable(&mut tx, token, TokenPurpose::SignIn, now).await {
            Err(Error::Validation(_)) => (
                redeemable(&mut tx, token, TokenPurpose::SignInRecovery, now).await?,
                true,
            ),
            found => (found?, false),
        };
        let (token_id, user) = found;
        consume(&mut tx, token_id).await?;
        tx.commit().await?;
        if !user.is_active() || (!recovery && self.uses_two_step(user.id).await?) {
            return Err(invalid_token());
        }
        self.signed_in(user.id, now).await?;
        let epoch = self.credential_epoch(user.id).await?;
        Ok((self.get(user.id).await?, epoch, recovery))
    }

    /// Delete the unconfirmed sign-ups that are over ([`SelfServiceConfig::pending_lifetime`]
    /// after they were created, or once their link has expired), releasing their addresses.
    /// Raw: the gate runs it on a schedule, whether or not sign-up is still open. Returns how
    /// many were deleted.
    pub async fn prune_sign_ups(&self, gate: &crate::Authorized) -> Result<u64> {
        gate.admitted_by(self.mint.as_ref())?;
        self.prune_pending(Utc::now()).await
    }

    pub(crate) fn notifier(&self) -> Result<std::sync::Arc<dyn AccountNotifier>> {
        self.notifier.clone().ok_or_else(|| {
            Error::config("self-service account flows need a notifier (`with_self_service`)")
        })
    }

    pub(crate) fn request_limit(&self, action: &'static str) -> Limit {
        Limit {
            action,
            max_per_key: self.self_service.max_requests_per_email,
            max_per_ip: self.self_service.max_requests_per_ip,
            window: self.self_service.request_window,
        }
    }

    /// `Some(throttled)` when over the limit; requests are counted whether or not they
    /// lead anywhere, keyed by the address as typed so the count says nothing either.
    pub(crate) async fn admit_request(
        &self,
        limit: &Limit,
        email: &str,
        client_ip: Option<IpAddr>,
        now: DateTime<Utc>,
    ) -> Result<Option<RequestOutcome>> {
        let ip = client_ip.map(throttle::ip_bucket);
        // Folded like every other comparison of addresses, so variants share one budget.
        let key = fold(email);
        let admission = throttle::admit(&self.db, limit, &key, ip.as_deref(), now).await?;
        throttle::prune(&self.db, limit, now).await?;
        Ok(match admission {
            Admission::Admitted(_) => None,
            Admission::Throttled(retry_after) => {
                tracing::warn!(action = limit.action, ip = ?ip, "self-service request throttled");
                Some(RequestOutcome::Throttled { retry_after })
            }
        })
    }

    /// Delete unconfirmed sign-ups past their lifetime, and those whose link has expired.
    /// Recent ones are kept even without a live token, so a sign-up is never removed between
    /// creating the account and issuing its first token. Their tokens go with them.
    async fn prune_pending(&self, now: DateTime<Utc>) -> Result<u64> {
        let live_token = Query::select()
            .expr(Expr::val(1))
            .from_as("user_tokens", "t")
            .and_where(Expr::col(("t", "user_id")).equals(("users", "id")))
            .and_where(Expr::col(("t", "expires_at")).gt(stamp(now)))
            .to_owned();
        let link_expired = Expr::col("created_at")
            .lte(stamp(throttle::cutoff(
                now,
                self.self_service.verification_ttl,
            )))
            .and(Expr::exists(live_token).not());
        let lifetime_over = Expr::col("created_at").lte(stamp(throttle::cutoff(
            now,
            self.self_service.pending_lifetime,
        )));
        self.db
            .execute(
                &Query::delete()
                    .from_table("users")
                    .and_where(Expr::col("status").eq(UserStatus::Pending.as_str()))
                    .cond_where(link_expired.or(lifetime_over))
                    .to_owned(),
            )
            .await
    }

    async fn insert_pending(&self, email: &str, now: DateTime<Utc>) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let username = pending_username(id);
        let now = stamp(now);
        self.db
            .execute(
                &Query::insert()
                    .into_table("users")
                    .columns([
                        "id",
                        "username",
                        "username_folded",
                        "email",
                        "email_folded",
                        "password_hash",
                        "status",
                        "created_at",
                        "updated_at",
                    ])
                    .values([
                        id.into(),
                        username.as_str().into(),
                        fold(&username).into(),
                        email.into(),
                        fold(email).into(),
                        NO_PASSWORD.into(),
                        UserStatus::Pending.as_str().into(),
                        now.into(),
                        now.into(),
                    ])
                    .map_err(built)?
                    .to_owned(),
            )
            .await?;
        Ok(id)
    }

    async fn verification_notice(
        &self,
        user_id: Uuid,
        email: &str,
        now: DateTime<Utc>,
    ) -> Result<AccountNotice> {
        let expires_at = expiry(now, self.self_service.verification_ttl);
        let token = self
            .issue_token(user_id, TokenPurpose::VerifyEmail, now, expires_at, None)
            .await?;
        Ok(AccountNotice::VerifyEmail {
            user_id,
            email: email.to_owned(),
            token,
            expires_at,
        })
    }

    /// Issue a token, replacing the user's previous one for the same purpose.
    pub(crate) async fn issue_token(
        &self,
        user_id: Uuid,
        purpose: TokenPurpose,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
        bound: Option<Bound<'_>>,
    ) -> Result<SecretToken> {
        let issued = token::generate();
        let mut tx = self.db.begin_write().await?;
        // A no-op update locks the user row (on SQLite the write transaction already holds
        // the database lock), serialising concurrent issues so the replace below cannot
        // trip the one-token-per-purpose constraint.
        tx.execute(
            &Query::update()
                .table("users")
                .value("credential_epoch", Expr::col("credential_epoch"))
                .and_where(Expr::col("id").eq(user_id))
                .to_owned(),
        )
        .await?;
        tx.execute(
            &Query::delete()
                .from_table("user_tokens")
                .cond_where(
                    Expr::col("user_id")
                        .eq(user_id)
                        .and(Expr::col("purpose").eq(purpose.as_str()))
                        .or(Expr::col("expires_at").lte(stamp(now))),
                )
                .to_owned(),
        )
        .await?;
        tx.execute(
            &Query::insert()
                .into_table("user_tokens")
                .columns([
                    "id",
                    "user_id",
                    "purpose",
                    "token_hash",
                    "created_at",
                    "expires_at",
                    "address",
                    "address_folded",
                    "credential_epoch",
                ])
                .values([
                    issued.id.into(),
                    user_id.into(),
                    purpose.as_str().into(),
                    issued.digest.as_str().into(),
                    stamp(now).into(),
                    stamp(expires_at).into(),
                    bound.map(|bound| bound.address.to_owned()).into(),
                    bound.map(|bound| fold(bound.address)).into(),
                    bound.map(|bound| bound.credential_epoch).into(),
                ])
                .map_err(built)?
                .to_owned(),
        )
        .await?;
        tx.commit().await?;
        Ok(issued.token)
    }
}

/// The id and user of a presented token, as [`found_token`].
async fn redeemable(
    tx: &mut Tx,
    token: &str,
    purpose: TokenPurpose,
    now: Timestamp,
) -> Result<(Uuid, User)> {
    let found = found_token(tx, token, purpose, now).await?;
    Ok((found.id, found.user))
}

/// Look up a presented token and its user without consuming it. Every way of failing
/// gives the same error.
pub(crate) async fn found_token(
    tx: &mut Tx,
    token: &str,
    purpose: TokenPurpose,
    now: Timestamp,
) -> Result<FoundToken> {
    let (id, digest) = token::parse(token).ok_or_else(invalid_token)?;
    let row: Option<TokenRow> = tx
        .fetch_optional(
            &Query::select()
                .columns([
                    "user_id",
                    "purpose",
                    "token_hash",
                    "expires_at",
                    "address",
                    "credential_epoch",
                ])
                .from("user_tokens")
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    let row = row.ok_or_else(invalid_token)?;
    let matches = constant_time_eq(row.token_hash.as_bytes(), digest.as_bytes());
    if !matches || row.purpose != purpose.as_str() || row.expires_at <= now {
        return Err(invalid_token());
    }
    Ok(FoundToken {
        id,
        user: fetch_user(tx, row.user_id).await?,
        address: row.address,
        credential_epoch: row.credential_epoch,
    })
}

/// Delete the token; only one of several concurrent redemptions sees it go (the others
/// wait for its row lock, or on SQLite for the write lock, and then delete nothing).
pub(crate) async fn consume(tx: &mut Tx, token_id: Uuid) -> Result<()> {
    let deleted = tx
        .execute(
            &Query::delete()
                .from_table("user_tokens")
                .and_where(Expr::col("id").eq(token_id))
                .to_owned(),
        )
        .await?;
    if deleted == 1 {
        Ok(())
    } else {
        Err(invalid_token())
    }
}

fn check_new_password(user: &User, password: &str) -> Result<()> {
    let mut errors = ValidationErrors::new();
    check_password(&mut errors, password, &user.username, &user.email);
    errors.into_result()
}

/// The username and password chosen when a sign-up is confirmed: shape and policy (the
/// password is checked against the chosen username, not the placeholder).
fn check_chosen(user: &User, username: &str, password: &str) -> Result<()> {
    let mut errors = ValidationErrors::new();
    check_username(&mut errors, username);
    check_password(&mut errors, password, username, &user.email);
    errors.into_result()
}

fn username_taken() -> Error {
    Error::invalid("username", msg!("auth-already-taken"))
}

pub(crate) fn invalid_token() -> Error {
    Error::invalid("token", msg!("auth-token-invalid"))
}

/// `now + ttl` as it will be stored (so the notice states the stored expiry), saturating
/// at the end of the storable range.
pub(crate) fn expiry(now: DateTime<Utc>, ttl: Duration) -> DateTime<Utc> {
    let at = TimeDelta::from_std(ttl)
        .ok()
        .and_then(|ttl| now.checked_add_signed(ttl))
        .unwrap_or(DateTime::<Utc>::MAX_UTC);
    stamp(at).as_datetime()
}

/// Hand a notice to the notifier. A failure is logged, never returned: only some
/// requests notify, so an error would tell known addresses from unknown ones.
pub(crate) async fn deliver(notifier: &dyn AccountNotifier, notice: AccountNotice) {
    if let Err(error) = notifier.notify(notice).await {
        tracing::error!(%error, "account notice could not be delivered");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user::validate_username;

    #[test]
    fn defaults_and_expiry() {
        let config = SelfServiceConfig::default();
        assert_eq!(config.reset_ttl, Duration::from_secs(3600));
        assert_eq!(config.max_requests_per_email, 3);
        assert_eq!(config.pending_lifetime, Duration::from_secs(3 * 24 * 3600));
        let now = Timestamp::now().as_datetime();
        assert_eq!(
            expiry(now, Duration::from_secs(60)),
            now + TimeDelta::seconds(60)
        );
        // "Never" is the last storable instant on every backend.
        assert_eq!(
            expiry(now, Duration::MAX),
            Timestamp::saturating(DateTime::<Utc>::MAX_UTC).as_datetime()
        );
        assert_eq!(SignUp::new("b").email, "b");
        let error = invalid_token();
        assert!(
            matches!(error, Error::Validation(ref e) if e.get("token") == ["is invalid or has expired"])
        );
    }

    #[test]
    fn sign_up_addresses_and_placeholders() {
        // The placeholder shape is reserved: no chosen name can take it (eighth review Y8).
        assert!(!validate_username(&pending_username(Uuid::now_v7())).is_empty());
        assert!(validate_sign_up_email("kevin@example.com").is_empty());
        assert_eq!(
            validate_sign_up_email("\u{212A}evin@example.com").get("email"),
            [
                "must be written in its plain form (no full-width letters, ligatures or similar characters)"
            ]
        );
        assert_eq!(
            validate_sign_up_email("not an address").get("email"),
            ["must be a valid email address"]
        );
    }

    #[test]
    fn a_token_is_claimed_once_at_a_time() {
        let redeeming = Redeeming::default();
        let id = Uuid::now_v7();
        let claim = redeeming.claim(id).expect("free");
        assert!(redeeming.claim(id).is_none(), "claimed twice");
        assert!(redeeming.claim(Uuid::now_v7()).is_some(), "other tokens");
        drop(claim);
        assert!(redeeming.claim(id).is_some(), "released");
    }
}
