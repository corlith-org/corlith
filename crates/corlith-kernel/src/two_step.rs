//! Two-step sign-in on the request path: the pending sign-in between a correct password and
//! a session, and the session side of setting up an authenticator.
//!
//! # The pending sign-in
//!
//! After a correct password, an account with an authenticator — or one that must use
//! two-step sign-in and has none — is **not** signed in. [`after_password`] replaces the
//! session id and stores only a [`PendingSignIn`]: the account, its credential epoch, what is
//! still needed and when it started. It is not a session of the account and grants nothing:
//! the session has no signed-in user, so every page resolves the anonymous principal; only
//! the second-step handlers read it. It:
//!
//! * expires after [`PENDING_LIFETIME`];
//! * is bound to the browser that started it (it lives in that browser's session only);
//! * ends with any change of the account's credentials (its epoch is checked before it is
//!   used: a password reset, a new address, status, roles or two-step change void it);
//! * is single-purpose: a pending code check cannot be used to set up an authenticator and
//!   the other way round, and it is removed when it completes, is cancelled or expires.
//!
//! An account that must set up its first authenticator proves more than its password first
//! ([`Need::Proof`], fifteenth review F2): an enrolment code mailed to its confirmed address
//! by this sign-in, or issued by an administrator. Only then is a secret made, and it is
//! shown in the one response to that proof ([`complete_proof`]), never again (F4).
//!
//! Completing it signs the account in through [`crate::sign_in`], which replaces the session
//! id again (session fixation).

use std::net::IpAddr;
use std::time::Duration;

use corlith_auth::{RecoveryCodes, SecondStep, SecondStepProof, TwoStepSetup};
use corlith_core::{Error, Message, Result, msg};
use corlith_http::session::{self, Session};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{self, Actor, Origin};

/// Session key of the pending sign-in (kernel-owned).
pub const PENDING_KEY: &str = "kernel.two_step.pending";
/// Session key of the binding of an authenticator a signed-in account is setting up.
pub const SETUP_KEY: &str = "kernel.two_step.setup";
/// How long a pending sign-in waits for its second step.
pub const PENDING_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// What a pending sign-in that is missing, expired or void is told.
pub const SIGN_IN_AGAIN: &str = "Your sign-in took too long or was not started here. Log in again.";

/// The message of [`SIGN_IN_AGAIN`], shown in the language of the request.
pub fn sign_in_again() -> Message {
    msg!("kernel-two-step-sign-in-again")
}

/// What a pending sign-in still needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// A code of the account's authenticator, or a recovery code.
    Code,
    /// An enrolment code (mailed or issued) before an authenticator is set up: the account
    /// must use one and has none.
    Proof,
    /// Confirming the authenticator being set up, with a code of it.
    Setup,
}

/// A sign-in between its password and its session (see the module documentation). Only this
/// module makes one; the gate's sign-in writers take it as the proof of the password.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingSignIn {
    user: Uuid,
    epoch: i64,
    need: Need,
    /// Unix seconds.
    started: i64,
    /// The setup's binding, for [`Need::Setup`].
    binding: Option<String>,
    /// Whether this sign-in mailed an enrolment code, for [`Need::Proof`].
    #[serde(default)]
    mailed: bool,
    #[serde(skip)]
    origin: Origin,
}

impl PendingSignIn {
    pub fn user(&self) -> Uuid {
        self.user
    }

    pub fn need(&self) -> Need {
        self.need
    }

    /// Whether this sign-in mailed the account an enrolment code ([`Need::Proof`]).
    pub fn mailed(&self) -> bool {
        self.mailed
    }

    pub(crate) fn origin(&self) -> &Origin {
        &self.origin
    }

    fn expired(&self, now: i64) -> bool {
        let lifetime = i64::try_from(PENDING_LIFETIME.as_secs()).unwrap_or(i64::MAX);
        now.saturating_sub(self.started) >= lifetime || now < self.started
    }
}

/// Where a correct password leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterPassword {
    /// No second step: signed in.
    SignedIn,
    /// Pending: a code is needed (`/login/two-step`).
    Code,
    /// Pending: an enrolment code, then an authenticator, before the first session
    /// (`/login/two-step/setup`).
    Setup,
}

fn session_error(error: impl std::fmt::Display) -> Error {
    Error::internal(format!("session: {error}"))
}

fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The origin recorded for a pending sign-in's changes.
fn origin_of(session: &Session, ip: Option<IpAddr>) -> Origin {
    Origin::of_session(session, ip.map(|ip| ip.to_string()), false, None)
}

/// Continue a sign-in whose password was correct for `user` (credential epoch `epoch`): sign
/// in when no second step is needed, else leave a pending sign-in in `session` (a new id, no
/// signed-in user) and say what it needs.
pub async fn after_password(
    ctx: &AppContext,
    session: &Session,
    user: Uuid,
    epoch: i64,
    ip: Option<IpAddr>,
) -> Result<AfterPassword> {
    let enrolled = ctx.users.two_step_status(user).await?.enrolled();
    let need = if enrolled {
        Need::Code
    } else if ctx.users.two_step_required(user).await? {
        Need::Proof
    } else {
        crate::sign_in(session, user, epoch).await?;
        return Ok(AfterPassword::SignedIn);
    };
    // Nobody stays signed in on this session meanwhile (another account's, or this one's), and
    // the pending sign-in is stored under an id made now, never one known while someone was
    // signed in or before this password was accepted.
    if session::current_user_id(session).await?.is_some() {
        session::start_over(session).await?;
    } else {
        session::change_id(session).await?;
    }
    let mut pending = PendingSignIn {
        user,
        epoch,
        need,
        started: unix_now(),
        binding: None,
        mailed: false,
        origin: origin_of(session, ip),
    };
    if need == Need::Proof {
        pending.mailed = governance::two_step::offer_enrolment_code(ctx, &pending).await?;
    }
    store(session, &pending).await?;
    Ok(match need {
        Need::Code => AfterPassword::Code,
        Need::Proof | Need::Setup => AfterPassword::Setup,
    })
}

/// Sign in on `session` the account whose one-time link `token` is (`corlith user sign-in-link`),
/// using the link up: anything wrong with it is one error on `token`. The link stands for every
/// step of the sign-in, so it is refused for an account with two-step sign-in unless the operator
/// issued it for recovery ([`governance::accounts::issue_sign_in_link`]). It is no step-up: a
/// change that asks for the password still asks for it.
pub async fn sign_in_with_link(
    ctx: &AppContext,
    session: &Session,
    token: &str,
    ip: Option<IpAddr>,
) -> Result<corlith_auth::User> {
    let (user, epoch) = governance::accounts::redeem_sign_in_link(ctx, token, ip).await?;
    if session::current_user_id(session).await?.is_some() {
        session::start_over(session).await?;
    }
    forget(session).await?;
    crate::sign_in(session, user.id, epoch).await?;
    Ok(user)
}

async fn store(session: &Session, pending: &PendingSignIn) -> Result<()> {
    session
        .insert(PENDING_KEY, pending)
        .await
        .map_err(session_error)
}

/// Forget the pending sign-in, if any.
pub async fn forget(session: &Session) -> Result<()> {
    session
        .remove::<PendingSignIn>(PENDING_KEY)
        .await
        .map(drop)
        .map_err(session_error)
}

/// The pending sign-in of `session` that needs `need`, while it is valid: not expired, its
/// account still active with the same credential epoch. Anything else is forgotten and
/// answered with [`SIGN_IN_AGAIN`].
pub async fn pending(
    ctx: &AppContext,
    session: &Session,
    need: Need,
    ip: Option<IpAddr>,
) -> Result<PendingSignIn> {
    let stored: Option<PendingSignIn> = session.get(PENDING_KEY).await.map_err(session_error)?;
    let valid = match stored {
        Some(pending) if pending.need == need && !pending.expired(unix_now()) => {
            let principal = ctx
                .access
                .principal_for_session(Some(pending.user), pending.epoch)
                .await?;
            principal.is_authenticated().then_some(pending)
        }
        _ => None,
    };
    match valid {
        Some(mut pending) => {
            pending.origin = origin_of(session, ip);
            Ok(pending)
        }
        None => {
            forget(session).await?;
            Err(Error::invalid("otp", sign_in_again()))
        }
    }
}

/// What a second step came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeOutcome {
    /// Signed in; `Some(left)` when a recovery code was used.
    SignedIn {
        recovery_codes_left: Option<u32>,
    },
    Failed,
    /// An authenticator code refused unchecked for the rest of the day (F8): a recovery code
    /// still works.
    Locked,
    Throttled(Duration),
}

/// Check `otp` for the pending sign-in of `session` and, when it is right, sign the account in
/// (a new session id). A pending sign-in that is missing or void is an error on `otp`
/// ([`SIGN_IN_AGAIN`]).
pub async fn complete_with_code(
    ctx: &AppContext,
    session: &Session,
    otp: &str,
    ip: Option<IpAddr>,
) -> Result<CodeOutcome> {
    let pending = pending(ctx, session, Need::Code, ip).await?;
    let key = governance::two_step::two_step_key(ctx).await?;
    match ctx
        .users
        .check_second_step(pending.user, otp, &key, ip)
        .await?
    {
        SecondStep::Verified(proof) => {
            forget(session).await?;
            crate::sign_in(session, pending.user, pending.epoch).await?;
            let left = match proof {
                SecondStepProof::RecoveryCode { left } => {
                    governance::two_step::record_recovery_code_used(ctx, &pending, left).await?;
                    Some(left)
                }
                SecondStepProof::Authenticator | SecondStepProof::EnrolmentCode => None,
            };
            Ok(CodeOutcome::SignedIn {
                recovery_codes_left: left,
            })
        }
        SecondStep::Failed => {
            governance::two_step::pending_failed(ctx, &pending).await?;
            Ok(CodeOutcome::Failed)
        }
        SecondStep::AuthenticatorLocked => Ok(CodeOutcome::Locked),
        SecondStep::Throttled { retry_after } => Ok(CodeOutcome::Throttled(retry_after)),
    }
}

/// What an enrolment code came to.
#[derive(Debug, Clone)]
pub enum ProofOutcome {
    /// Proved: the authenticator to set up, its secret shown in this one response.
    Setup(TwoStepSetup),
    Failed,
    Throttled(Duration),
}

/// Check enrolment code `otp` for the pending sign-in of `session` ([`Need::Proof`]) and,
/// when it is right, start the authenticator's setup: the pending sign-in then needs its
/// confirmation ([`Need::Setup`]).
pub async fn complete_proof(
    ctx: &AppContext,
    session: &Session,
    otp: &str,
    ip: Option<IpAddr>,
) -> Result<ProofOutcome> {
    let mut pending = pending(ctx, session, Need::Proof, ip).await?;
    let key = governance::two_step::two_step_key(ctx).await?;
    match ctx
        .users
        .check_enrolment_code(pending.user, otp, &key, ip)
        .await?
    {
        SecondStep::Verified(_) => {
            let setup = governance::two_step::start_at_sign_in(ctx, &pending).await?;
            pending.need = Need::Setup;
            pending.binding = Some(setup.binding.clone());
            store(session, &pending).await?;
            Ok(ProofOutcome::Setup(setup))
        }
        SecondStep::Failed | SecondStep::AuthenticatorLocked => {
            governance::two_step::pending_failed(ctx, &pending).await?;
            Ok(ProofOutcome::Failed)
        }
        SecondStep::Throttled { retry_after } => Ok(ProofOutcome::Throttled(retry_after)),
    }
}

/// The pending sign-in of `session` that is past its password and still needs something
/// before it can set up an authenticator or confirm one ([`Need::Proof`] or [`Need::Setup`]).
pub async fn pending_enrolment(
    ctx: &AppContext,
    session: &Session,
    ip: Option<IpAddr>,
) -> Result<PendingSignIn> {
    let stored: Option<PendingSignIn> = session.get(PENDING_KEY).await.map_err(session_error)?;
    let need = match stored.map(|pending| pending.need) {
        Some(Need::Setup) => Need::Setup,
        _ => Need::Proof,
    };
    pending(ctx, session, need, ip).await
}

/// Confirm the pending sign-in's setup with `otp` and sign the account in (a new session id,
/// under the epoch the confirmation moved to). Returns the recovery codes, shown once.
pub async fn complete_setup(
    ctx: &AppContext,
    session: &Session,
    otp: &str,
    ip: Option<IpAddr>,
) -> Result<RecoveryCodes> {
    let pending = pending(ctx, session, Need::Setup, ip).await?;
    let binding = pending.binding.clone().unwrap_or_default();
    let codes = governance::two_step::confirm_at_sign_in(ctx, &pending, &binding, otp).await?;
    forget(session).await?;
    let epoch = ctx.users.credential_epoch(pending.user).await?;
    crate::sign_in(session, pending.user, epoch).await?;
    Ok(codes)
}

// ---------------------------------------------------------------------------------------
// A signed-in account's own changes (the account security page).

/// What the browser that started a setup keeps.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SetupMark {
    user: Uuid,
    binding: String,
}

/// Start setting up an authenticator for the signed-in `actor` (its step-up: the password
/// and, when it has an authenticator, `otp`), and keep the setup's binding in this browser's
/// session only. The secret is in the returned setup, for the one response that shows it.
pub async fn begin(
    ctx: &AppContext,
    session: &Session,
    actor: &Actor,
    password: &str,
    otp: Option<&str>,
) -> Result<TwoStepSetup> {
    let setup = governance::two_step::start(ctx, actor, password, otp).await?;
    let user = actor
        .user_id()
        .ok_or_else(|| Error::access_denied(governance::said(governance::no_authority())))?;
    session
        .insert(
            SETUP_KEY,
            SetupMark {
                user,
                binding: setup.binding.clone(),
            },
        )
        .await
        .map_err(session_error)?;
    Ok(setup)
}

/// The binding of the setup this browser started for `user`, if any.
async fn setup_binding(session: &Session, user: Uuid) -> Result<Option<String>> {
    let mark: Option<SetupMark> = session.get(SETUP_KEY).await.map_err(session_error)?;
    Ok(mark
        .filter(|mark| mark.user == user)
        .map(|mark| mark.binding))
}

/// Whether this browser started a setup for `user` that may still be confirmed. Its secret
/// is never shown again (F4): it was in the response to the start alone.
pub async fn setup_in_progress(ctx: &AppContext, session: &Session, user: Uuid) -> Result<bool> {
    let Some(binding) = setup_binding(session, user).await? else {
        return Ok(false);
    };
    let key = governance::two_step::two_step_key(ctx).await?;
    Ok(ctx
        .users
        .two_step_setup(user, &binding, &key)
        .await?
        .is_some())
}

/// Confirm this browser's setup with `otp` and the password again (F4); this browser stays
/// signed in (a new session id, the account's new epoch), its other sessions end. Returns the
/// recovery codes.
pub async fn confirm(
    ctx: &AppContext,
    session: &Session,
    actor: &Actor,
    password: &str,
    otp: &str,
) -> Result<RecoveryCodes> {
    let user = actor
        .user_id()
        .ok_or_else(|| Error::access_denied(governance::said(governance::no_authority())))?;
    let binding = setup_binding(session, user)
        .await?
        .ok_or_else(|| Error::invalid("otp", corlith_auth::two_step_no_setup()))?;
    let codes = governance::two_step::confirm(ctx, actor, password, &binding, otp).await?;
    drop_mark(session).await?;
    stay_signed_in(ctx, session, user).await?;
    Ok(codes)
}

/// Drop this browser's setup.
pub async fn cancel(ctx: &AppContext, session: &Session, actor: &Actor) -> Result<()> {
    governance::two_step::cancel(ctx, actor).await?;
    drop_mark(session).await
}

async fn drop_mark(session: &Session) -> Result<()> {
    session
        .remove::<SetupMark>(SETUP_KEY)
        .await
        .map(drop)
        .map_err(session_error)
}

/// New recovery codes (the step-up); this browser stays signed in.
pub async fn replace_recovery_codes(
    ctx: &AppContext,
    session: &Session,
    actor: &Actor,
    password: &str,
    otp: Option<&str>,
) -> Result<RecoveryCodes> {
    let codes = governance::two_step::replace_recovery_codes(ctx, actor, password, otp).await?;
    if let Some(user) = actor.user_id() {
        stay_signed_in(ctx, session, user).await?;
    }
    Ok(codes)
}

/// Remove the signed-in `actor`'s authenticator (the step-up; refused while a role requires
/// one); this browser stays signed in.
pub async fn remove(
    ctx: &AppContext,
    session: &Session,
    actor: &Actor,
    password: &str,
    otp: Option<&str>,
) -> Result<()> {
    governance::two_step::remove(ctx, actor, password, otp).await?;
    drop_mark(session).await?;
    let user = actor
        .user_id()
        .ok_or_else(|| Error::access_denied(governance::said(governance::no_authority())))?;
    stay_signed_in(ctx, session, user).await
}

/// Re-sign this browser after a change that moved the account's epoch (which ended every
/// session of the account, this one included). Not when the person signed out in another request
/// meanwhile: that stands (forty-eighth review AO1).
pub(crate) async fn stay_signed_in(ctx: &AppContext, session: &Session, user: Uuid) -> Result<()> {
    if !session::end_replaced(session).await? {
        session.clear().await;
        return Ok(());
    }
    let epoch = ctx.users.credential_epoch(user).await?;
    crate::sign_in(session, user, epoch).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seventieth review BK5: between ending the session and signing in anew, the old one is
    /// already remembered as replaced, so a request that comes in that moment takes no cookie
    /// away. Here the second part fails (there is no such account), which stops the time there.
    #[corlith_db::test]
    async fn staying_signed_in_remembers_the_session_before_the_new_one(db: corlith_db::Db) {
        use corlith_db::sea_query::{Query, TableRef};
        use tower_sessions::SessionStore;

        let app = crate::AppBuilder::testing(db.clone())
            .build()
            .await
            .expect("builds");
        let store = session::store_for(&db).await.expect("store");
        let session = Session::new(None, std::sync::Arc::new(store.clone()), None);
        let user = Uuid::now_v7();
        session::login(&session, user).await.expect("signed in");
        session.save().await.expect("saved");
        let old = session.id().expect("an id");
        assert!(store.load(&old).await.expect("loads").is_some());

        stay_signed_in(app.context(), &session, user)
            .await
            .expect_err("no such account");
        assert!(store.load(&old).await.expect("loads").is_none());
        let table: TableRef = match db.backend() {
            corlith_db::Backend::Postgres => ("tower_sessions", "session").into(),
            _ => session::SESSION_TABLE.into(),
        };
        let left: Vec<(String,)> = db
            .fetch_all(&Query::select().column("id").from(table).to_owned())
            .await
            .expect("reads");
        assert_eq!(left.len(), 1, "what is remembered of it");
        assert_ne!(left[0].0, session::stored_id(&old).to_string());
    }

    #[test]
    fn pending_sign_ins_expire_and_never_come_from_the_future() {
        let pending = PendingSignIn {
            user: Uuid::now_v7(),
            epoch: 0,
            need: Need::Code,
            started: 1_000,
            binding: None,
            mailed: false,
            origin: Origin::default(),
        };
        let lifetime = i64::try_from(PENDING_LIFETIME.as_secs()).expect("fits");
        assert!(!pending.expired(1_000));
        assert!(!pending.expired(1_000 + lifetime - 1));
        assert!(pending.expired(1_000 + lifetime));
        assert!(pending.expired(999), "a start in the future");
        assert_eq!(pending.need(), Need::Code);
        let json = serde_json::to_value(&pending).expect("serializes");
        assert!(json.get("origin").is_none(), "{json}");
        assert_eq!(json["need"], "code");
    }
}
