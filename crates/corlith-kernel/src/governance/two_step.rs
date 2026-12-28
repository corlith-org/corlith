//! Two-step sign-in (`corlith_auth`'s authenticators and recovery codes) through the
//! authority gate.
//!
//! What proves an account's identity is authority over that account, so every change of it
//! runs under the gate's lock, in one transaction with its audit record, and moves the
//! account's credential epoch (its other sessions and its API tokens end, like after a new
//! password). The tables are [`super::AUTHORITY_TABLES`]: nothing else writes them, except
//! the auth crate's own check of a code at sign-in (the replay step, a used recovery code, a
//! used enrolment code).
//!
//! # Rules
//!
//! * **Only for oneself.** An account sets up, confirms, cancels, replaces the recovery codes
//!   of and removes its own authenticator ([`start`], [`confirm`], [`cancel`],
//!   [`replace_recovery_codes`], [`remove`]): never anyone else's, whatever its authority.
//! * **Step-up** ([`step_up`]). Starting a setup, replacing recovery codes and removing need
//!   the current password in the same request (the step-up budget, `crate::step_up`) and,
//!   while an authenticator is in force, a current code of it or a recovery code (fifteenth
//!   review F10): a session and the password are not enough to change the second factor.
//!   Confirming a setup needs the password again as well as a code of the new authenticator
//!   (F4: a copied session cookie alone confirms nothing), and the binding the browser that
//!   started it keeps.
//! * **At sign-in.** An account that must use two-step sign-in and has no authenticator sets
//!   one up between its password and its session ([`start_at_sign_in`],
//!   [`confirm_at_sign_in`]) — but only after a proof beyond the password (F2): an
//!   **enrolment code**, mailed to its confirmed address by that sign-in
//!   ([`offer_enrolment_code`]) or issued by an administrator or the operator
//!   ([`issue_enrolment_code`]). Whoever only knows the password cannot enrol an
//!   authenticator of their own.
//! * **Reset.** Removing another account's authenticator ([`reset`]) or issuing it an
//!   enrolment code needs the restricted `user.two_step.reset` (or full authority), the
//!   takeover rule of account changes (a limited actor only for accounts whose roles it
//!   covers) and, for a signed-in actor, its own step-up. The command line (lock-out
//!   recovery) needs none.
//! * **Roles.** Marking a role as requiring two-step sign-in follows the rules of changing the
//!   role ([`super::update_role_with`]), and only full authority changes the mark of a role
//!   an administrator holds (`authenticated` included, F11); marking it ends the sessions of
//!   its members who have no authenticator. While a role requires it, an account cannot
//!   remove its authenticator (only replace it).
//! * **Notices.** Every change, every recovery code used and repeated wrong second steps are
//!   mailed to the account's confirmed address (`crate::mail::MailService::two_step_changed`,
//!   F2, F8), and wrong second steps are audited `user.two_step.failed`.

use std::net::IpAddr;

use corlith_auth::{
    EnrolmentCode, EnrolmentSource, MAX_AUTHENTICATOR_FAILURES_PER_DAY, RecoveryCodes, SecondStep,
    SecondStepProof, TWO_STEP_RESET, TwoStepKey, TwoStepSetup, User,
};
use corlith_core::{Error, Message, Result, Text, msg};
use serde_json::json;
use uuid::Uuid;

use super::{
    Actor, Authority, Bearer, GovernanceLock, Plan, Source, Target, authority, guard_account,
    no_authority, refuse_nothing, said,
};
use crate::context::AppContext;

/// Audit actions.
pub const BEGIN: crate::governance::AuditAction = crate::governance::actions::TWO_STEP_BEGIN;
pub const ENROL: crate::governance::AuditAction = crate::governance::actions::TWO_STEP_ENROL;
pub const CANCEL: crate::governance::AuditAction = crate::governance::actions::TWO_STEP_CANCEL;
pub const RECOVERY_CODES: crate::governance::AuditAction =
    crate::governance::actions::TWO_STEP_RECOVERY_CODES;
pub const REMOVE: crate::governance::AuditAction = crate::governance::actions::TWO_STEP_REMOVE;
pub const RESET: crate::governance::AuditAction = crate::governance::actions::TWO_STEP_RESET;
pub const RECOVERY_CODE_USED: crate::governance::AuditAction =
    crate::governance::actions::TWO_STEP_RECOVERY_CODE_USED;
pub const ENROLMENT_CODE: crate::governance::AuditAction =
    crate::governance::actions::TWO_STEP_ENROLMENT_CODE;
pub const FAILED: crate::governance::AuditAction = crate::governance::actions::TWO_STEP_FAILED;
pub const ROLE_REQUIREMENT: crate::governance::AuditAction =
    crate::governance::actions::ROLE_TWO_STEP;

/// Why a change of someone else's authenticator is refused.
pub const ONLY_YOUR_OWN: &str = "Only the account itself changes its own two-step sign-in.";
/// Why removing an authenticator a role requires is refused.
pub const REQUIRED_STAYS: &str =
    "Your role requires two-step sign-in: replace the authenticator instead of removing it.";
/// The step-up field of a second-factor code.
pub const OTP_FIELD: &str = "otp";
/// What a step-up of an account with an authenticator is missing.
pub const CODE_REQUIRED: &str =
    "Enter a code from your authenticator app, or one of your recovery codes.";
/// The message of [`ONLY_YOUR_OWN`], shown in the language of the request.
/// The message of a throttled attempt (a sign-in, its second step, a step-up or confirming a
/// new authenticator): the same for every account, so it reveals nothing about which exist.
pub fn throttled(retry_after: std::time::Duration) -> Text {
    let seconds = retry_after.as_secs().max(1);
    if seconds < 60 {
        msg!("admin-login-throttled-seconds", count = seconds).into()
    } else {
        msg!(
            "admin-login-throttled-minutes",
            count = seconds.div_ceil(60)
        )
        .into()
    }
}

pub fn only_your_own() -> Message {
    msg!("kernel-governance-only-your-own")
}

/// The message of [`REQUIRED_STAYS`], shown in the language of the request.
pub fn required_stays() -> Message {
    msg!("kernel-governance-required-stays")
}

/// The message of [`CODE_REQUIRED`], shown in the language of the request.
pub fn code_required() -> Message {
    msg!("kernel-governance-code-required")
}

/// Wrong second steps after which the account is told (and again at the day's limit).
pub const NOTIFY_AFTER_FAILURES: i64 = 3;

/// Key/value namespace and key of the site's two-step key.
pub(crate) const KEY_NAMESPACE: &str = "auth";
pub(crate) const KEY_NAME: &str = "two_step_key";

/// The site's two-step key: random, made once under the gate's lock and kept in the kernel's
/// key/value store, like the API token key (`super::site_key`). A stored key that cannot be
/// read is an error, never replaced (F6).
pub async fn two_step_key(ctx: &AppContext) -> Result<TwoStepKey> {
    super::site_key(
        ctx,
        KEY_NAMESPACE,
        KEY_NAME,
        TwoStepKey::from_hex,
        TwoStepKey::generate,
        TwoStepKey::to_hex,
    )
    .await
}

/// The client address an actor's request came from, when known.
pub(super) fn client_ip(actor: &Actor) -> Option<IpAddr> {
    actor.origin().ip.as_deref().and_then(|ip| ip.parse().ok())
}

/// The account `actor` acts on when it changes its own two-step sign-in: itself, active — and
/// only for an actor that stands for its whole account (thirty-eighth review AE2): no scope
/// grants changing an account's two-step sign-in, so an actor narrowed to one never does.
pub(super) async fn own_account(g: &GovernanceLock, actor: &Actor) -> Result<User> {
    let Some(id) = actor.user_id().filter(|id| actor.is_unnarrowed_self(*id)) else {
        return Err(Error::access_denied(said(no_authority())));
    };
    let plan = Plan::current(g).await?;
    refuse_nothing(&authority(g, &plan, actor).await?)?;
    g.users.get(id).await
}

/// Proof that the acting account passed [`step_up`] (made by nothing else): what
/// [`Actor::with_step_up`] takes.
#[derive(Debug, Clone, Copy)]
pub struct SteppedUp(());

/// For a change that asks for the password itself (the admin's import page, the plugin
/// changes): the gate's own proof that the acting account is present. It exempts what
/// [`super::require_step_up`] exempts and nothing else — no account, a stepped-up origin, an
/// account's authority used with no one present. A browser session passes otherwise only with
/// proof that its password was given in this request ([`Actor::with_password`]: never the
/// absence of a session, or of an authenticator; thirty-eighth review AE5), and while its
/// account has an authenticator in force, not even then: its recent step-up must also have
/// taken a code (sixteenth review G4: no privileged change on the password alone). An API
/// token, or an actor whose origin says nothing, is refused whatever a tool's definition says
/// (thirty-seventh review AD2). Errors keyed [`super::STEP_UP_FIELD`].
pub async fn require_second_factor(ctx: &AppContext, actor: &Actor) -> Result<()> {
    actor.refuse_unbound_authority()?;
    let Some(user) = actor.user_id() else {
        return Ok(());
    };
    let origin = actor.origin();
    if origin.stepped_up || origin.bearer == Bearer::Unattended {
        return Ok(());
    }
    if origin.bearer != Bearer::Session
        || !actor.use_password(ctx.clock.monotonic())
        || ctx.users.two_step_status(user).await?.enrolled()
    {
        return Err(Error::invalid(
            super::STEP_UP_FIELD,
            super::step_up_needed(),
        ));
    }
    Ok(())
}

/// What a tool call by `actor` is admitted with (forty-first review AH5): when `actor` carries a
/// password proof, the gate is asked for it **once**, here, before the call's plan
/// ([`require_second_factor`], which uses the proof up), and what comes back is the actor whose
/// copies both halves of the call are made from — a witness the plan is admitted by without
/// using it and the commit uses up ([`Actor::witnessed`]). Without a proof: `None`, the actor as
/// it is. A refusal refuses the call before its plan.
pub(crate) async fn admit_call(ctx: &AppContext, actor: &Actor) -> Result<Option<Actor>> {
    if !actor.holds_password() {
        return Ok(None);
    }
    require_second_factor(ctx, actor).await?;
    Ok(Some(actor.witnessed(ctx.clock.monotonic())))
}

/// The step-up of a signed-in `actor` before a change of credentials: its password (the
/// step-up budget) and, while its account has an authenticator in force, `otp` — a current
/// code of it or a recovery code, under the second-step budget and used up (F10). The
/// operator and the system need neither. Errors are keyed `password` and `otp`.
pub async fn step_up(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
    otp: Option<&str>,
) -> Result<SteppedUp> {
    actor.refuse_unbound_authority()?;
    super::plugins::step_up(ctx, actor, password).await?;
    let Some(user) = actor.user_id() else {
        return Ok(SteppedUp(()));
    };
    if !ctx.users.two_step_status(user).await?.enrolled() {
        return Ok(SteppedUp(()));
    }
    let Some(otp) = otp.map(str::trim).filter(|otp| !otp.is_empty()) else {
        return Err(Error::invalid(OTP_FIELD, code_required()));
    };
    let key = two_step_key(ctx).await?;
    let ip = client_ip(actor);
    match ctx.users.check_second_step(user, otp, &key, ip).await? {
        SecondStep::Verified(SecondStepProof::RecoveryCode { left }) => {
            recovery_code_used(ctx, actor, user, left).await?;
            Ok(SteppedUp(()))
        }
        SecondStep::Verified(_) => Ok(SteppedUp(())),
        SecondStep::Failed => {
            second_step_failed(ctx, actor, user).await?;
            Err(Error::invalid(
                OTP_FIELD,
                corlith_auth::two_step_invalid_code(),
            ))
        }
        SecondStep::AuthenticatorLocked => Err(Error::invalid(
            OTP_FIELD,
            corlith_auth::two_step_authenticator_locked(),
        )),
        SecondStep::Throttled { retry_after } => Err(Error::invalid(
            OTP_FIELD,
            crate::step_up::throttled(retry_after),
        )),
    }
}

/// Tell the owner of account `user` about `change` (mail to its confirmed address; a failure
/// is logged, the change stands).
pub(super) async fn notify(ctx: &AppContext, actor: &Actor, user: Uuid, change: Message) {
    let account = match ctx.users.get(user).await {
        Ok(account) => account,
        Err(error) => {
            tracing::warn!(%error, "the two-step notice could not find its account");
            return;
        }
    };
    let client = client_ip(actor).map(|ip| crate::mail::client_key(Some(ip)));
    ctx.mail
        .two_step_changed(&account, change, client.as_ref())
        .await;
}

/// Tell the owners of `accounts`, whose authenticators went with the site's two-step key.
pub(super) async fn tell_key_reset(ctx: &AppContext, actor: &Actor, accounts: &[Uuid]) {
    for account in accounts {
        notify(
            ctx,
            actor,
            *account,
            msg!("kernel-two-step-change-key-reset"),
        )
        .await;
    }
}

/// Start setting up a new authenticator for the signed-in `actor` (its step-up: the password
/// and, when it has an authenticator, a code of it). Audited `user.two_step.begin`.
pub async fn start(
    ctx: &AppContext,
    actor: &Actor,
    password: &str,
    otp: Option<&str>,
) -> Result<TwoStepSetup> {
    if actor.user_id().is_none() {
        return Err(Error::access_denied(said(no_authority())));
    }
    step_up(ctx, actor, Some(password), otp).await?;
    start_locked(ctx, actor).await
}

async fn start_locked(ctx: &AppContext, actor: &Actor) -> Result<TwoStepSetup> {
    let key = two_step_key(ctx).await?;
    let lock = ctx.governance.lock().await?;
    let user = own_account(&lock, actor).await?;
    let replacing = lock.users.two_step_status(user.id).await?.enrolled();
    let setup = lock
        .users
        .start_two_step(&lock.witness(), user.id, &key)
        .await?;
    lock.record(
        actor,
        BEGIN,
        Target::user(&user),
        json!({ "replacing": replacing }),
    )
    .await?;
    lock.release().await?;
    Ok(setup)
}

/// Confirm the setup the browser holding `binding` started, with a current code of it and
/// the signed-in `actor`'s password again (F4). Audited `user.two_step.enrol`; returns the new
/// recovery codes (shown once).
pub async fn confirm(
    ctx: &AppContext,
    actor: &Actor,
    password: &str,
    binding: &str,
    code: &str,
) -> Result<RecoveryCodes> {
    if actor.user_id().is_none() {
        return Err(Error::access_denied(said(no_authority())));
    }
    super::plugins::step_up(ctx, actor, Some(password)).await?;
    // The code is checked under the second-step budget first, outside the gate's lock so a
    // wrong one is counted whatever happens next; too many void the setup (G11).
    let user = actor
        .user_id()
        .ok_or_else(|| Error::access_denied(said(no_authority())))?;
    let key = two_step_key(ctx).await?;
    match ctx
        .users
        .check_setup_code(user, binding, code, &key, client_ip(actor))
        .await?
    {
        corlith_auth::SetupCheck::Right => confirm_locked(ctx, actor, binding, code).await,
        corlith_auth::SetupCheck::Wrong { void } => {
            if void {
                cancel(ctx, actor).await?;
            }
            Err(Error::invalid(
                OTP_FIELD,
                corlith_auth::two_step_invalid_code(),
            ))
        }
        corlith_auth::SetupCheck::Throttled { retry_after } => {
            Err(Error::invalid(OTP_FIELD, throttled(retry_after)))
        }
    }
}

async fn confirm_locked(
    ctx: &AppContext,
    actor: &Actor,
    binding: &str,
    code: &str,
) -> Result<RecoveryCodes> {
    let key = two_step_key(ctx).await?;
    let lock = ctx.governance.lock().await?;
    let user = own_account(&lock, actor).await?;
    let replaced = lock.users.two_step_status(user.id).await?.enrolled();
    let codes = lock
        .users
        .confirm_two_step(&lock.witness(), user.id, binding, code, &key)
        .await?;
    lock.record(
        actor,
        ENROL,
        Target::user(&user),
        json!({ "replaced": replaced }),
    )
    .await?;
    lock.release().await?;
    let change = if replaced {
        msg!("kernel-two-step-change-replaced")
    } else {
        msg!("kernel-two-step-change-turned-on")
    };
    notify(ctx, actor, user.id, change).await;
    Ok(codes)
}

/// Drop the setup in progress (the authenticator in force stays). Audited.
pub async fn cancel(ctx: &AppContext, actor: &Actor) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    let user = own_account(&lock, actor).await?;
    lock.users
        .cancel_two_step_setup(&lock.witness(), user.id)
        .await?;
    lock.record(actor, CANCEL, Target::user(&user), json!({}))
        .await?;
    lock.release().await
}

/// New recovery codes for the signed-in `actor` (its step-up); the old ones stop. Audited
/// `user.two_step.recovery_codes`.
pub async fn replace_recovery_codes(
    ctx: &AppContext,
    actor: &Actor,
    password: &str,
    otp: Option<&str>,
) -> Result<RecoveryCodes> {
    if actor.user_id().is_none() {
        return Err(Error::access_denied(said(no_authority())));
    }
    step_up(ctx, actor, Some(password), otp).await?;
    let key = two_step_key(ctx).await?;
    let lock = ctx.governance.lock().await?;
    let user = own_account(&lock, actor).await?;
    let codes = lock
        .users
        .replace_recovery_codes(&lock.witness(), user.id, &key)
        .await?;
    lock.record(actor, RECOVERY_CODES, Target::user(&user), json!({}))
        .await?;
    lock.release().await?;
    notify(
        ctx,
        actor,
        user.id,
        msg!("kernel-two-step-change-new-codes"),
    )
    .await;
    Ok(codes)
}

/// Remove the signed-in `actor`'s authenticator and recovery codes (its step-up). Refused
/// while a role requires two-step sign-in of the account ([`REQUIRED_STAYS`]: it replaces
/// it instead, F2). Audited `user.two_step.remove`. Returns whether it had one.
pub async fn remove(
    ctx: &AppContext,
    actor: &Actor,
    password: &str,
    otp: Option<&str>,
) -> Result<bool> {
    let Some(id) = actor.user_id() else {
        return Err(Error::access_denied(said(no_authority())));
    };
    // Refused before the step-up spends anything.
    if ctx.users.two_step_required(id).await? {
        return Err(Error::invalid(OTP_FIELD, required_stays()));
    }
    step_up(ctx, actor, Some(password), otp).await?;
    let lock = ctx.governance.lock().await?;
    let user = own_account(&lock, actor).await?;
    if lock.users.two_step_required(user.id).await? {
        return Err(Error::invalid(OTP_FIELD, required_stays()));
    }
    let had = lock.users.remove_two_step(&lock.witness(), user.id).await?;
    lock.record(actor, REMOVE, Target::user(&user), json!({ "had": had }))
        .await?;
    lock.release().await?;
    if had {
        notify(
            ctx,
            actor,
            user.id,
            msg!("kernel-two-step-change-turned-off"),
        )
        .await;
    }
    Ok(had)
}

/// Who may act on another account's two-step sign-in ([`reset`], [`issue_enrolment_code`]):
/// checked before the step-up (and again under the lock), so the step-up budget is not spent
/// by someone refused anyway.
async fn may_act_for_others(ctx: &AppContext, actor: &Actor) -> Result<()> {
    if actor.is_powerless() {
        return Err(Error::access_denied(said(no_authority())));
    }
    match super::authority_now(ctx, actor).await? {
        Authority::Nothing => Err(Error::access_denied(said(no_authority()))),
        Authority::Limited(held) if !held.contains(TWO_STEP_RESET) => Err(Error::access_denied(
            said(super::needs_permission(TWO_STEP_RESET)),
        )),
        _ => Ok(()),
    }
}

/// Under the lock: account `target`, when `actor` may act on its two-step sign-in.
async fn other_account(g: &GovernanceLock, actor: &Actor, target: Uuid) -> Result<User> {
    let account = g.users.get(target).await?;
    let plan = Plan::current(g).await?;
    let authority = g.require(actor, TWO_STEP_RESET).await?;
    guard_account(g, &plan, &authority, actor, account.id).await?;
    Ok(account)
}

/// Remove the authenticator and recovery codes of account `target` for someone else
/// (`user.two_step.reset` or full authority, the takeover rule, and a signed-in actor's own
/// step-up; the command line needs none). Audited `user.two_step.reset`. Returns the
/// account and whether it had one.
pub async fn reset(
    ctx: &AppContext,
    actor: &Actor,
    target: Uuid,
    password: Option<&str>,
    otp: Option<&str>,
) -> Result<(User, bool)> {
    may_act_for_others(ctx, actor).await?;
    step_up(ctx, actor, password, otp).await?;
    let lock = ctx.governance.lock().await?;
    let account = other_account(&lock, actor, target).await?;
    let had = lock
        .users
        .remove_two_step(&lock.witness(), account.id)
        .await?;
    lock.record(actor, RESET, Target::user(&account), json!({ "had": had }))
        .await?;
    lock.release().await?;
    if had {
        notify(ctx, actor, account.id, msg!("kernel-two-step-change-reset")).await;
    }
    Ok((account, had))
}

/// Issue account `target` an enrolment code for someone else (the rules of [`reset`]): what
/// the account proves, besides its password, before it sets up its first authenticator at
/// sign-in when it has no confirmed address or the site sends no mail. Shown once to the
/// issuer, who hands it over; valid for a day, used once. Audited
/// `user.two_step.enrolment_code`.
pub async fn issue_enrolment_code(
    ctx: &AppContext,
    actor: &Actor,
    target: Uuid,
    password: Option<&str>,
    otp: Option<&str>,
) -> Result<(User, EnrolmentCode)> {
    may_act_for_others(ctx, actor).await?;
    step_up(ctx, actor, password, otp).await?;
    let key = two_step_key(ctx).await?;
    let lock = ctx.governance.lock().await?;
    let account = other_account(&lock, actor, target).await?;
    let code = lock
        .users
        .issue_enrolment_code(&lock.witness(), account.id, &key, EnrolmentSource::Issued)
        .await?;
    lock.record(
        actor,
        ENROLMENT_CODE,
        Target::user(&account),
        json!({ "source": EnrolmentSource::Issued.as_str() }),
    )
    .await?;
    lock.release().await?;
    // The owner learns of it, for the code and the password together set up an authenticator.
    notify(
        ctx,
        actor,
        account.id,
        msg!("kernel-two-step-change-code-issued"),
    )
    .await;
    Ok((account, code))
}

/// The actor of a change made between a sign-in's password and its session: the account
/// itself, through the self-service flow.
fn signing_in(pending: &crate::two_step::PendingSignIn) -> Actor {
    Actor::user(pending.user())
        .via(Source::SelfService)
        .from_origin(pending.origin().clone())
}

/// The proof a sign-in that must set up an authenticator is asked for (F2): an enrolment code the
/// account already has, or one mailed now to its confirmed address (audited
/// `user.two_step.enrolment_code`). Returns whether a code is in the account's mailbox; without
/// one the page tells the account to ask an administrator.
///
/// A mailed code that may still be used stays (F18): this sign-in proved a password and nothing
/// else, so it must not make the code void that the owner may be about to enter. A code whose
/// message was refused is taken back at once, or the next sign-in would wait for it.
pub async fn offer_enrolment_code(
    ctx: &AppContext,
    pending: &crate::two_step::PendingSignIn,
) -> Result<bool> {
    let user = ctx.users.get(pending.user()).await?;
    if !ctx.mail.is_configured() || !ctx.mail.may_notify(&user).await? {
        return Ok(false);
    }
    if let Some(source) = ctx.users.enrolment_code_source(user.id).await? {
        return Ok(source == EnrolmentSource::Mail);
    }
    let actor = signing_in(pending);
    let key = two_step_key(ctx).await?;
    let lock = ctx.governance.lock().await?;
    // Another sign-in may have been quicker.
    if let Some(source) = lock.users.enrolment_code_source(user.id).await? {
        lock.release().await?;
        return Ok(source == EnrolmentSource::Mail);
    }
    let code = lock
        .users
        .issue_enrolment_code(&lock.witness(), user.id, &key, EnrolmentSource::Mail)
        .await?;
    lock.record(
        &actor,
        ENROLMENT_CODE,
        Target::user(&user),
        json!({ "source": EnrolmentSource::Mail.as_str() }),
    )
    .await?;
    lock.release().await?;
    let expires = chrono::Utc::now()
        + chrono::TimeDelta::from_std(EnrolmentSource::Mail.lifetime()).unwrap_or_default();
    let client = crate::mail::client_key(client_ip(&actor));
    let sent = ctx
        .mail
        .two_step_enrolment(
            &user,
            &code.shown(),
            &expires.format("%Y-%m-%d %H:%M UTC").to_string(),
            &client,
        )
        .await;
    if !matches!(sent, Ok(true)) {
        take_back_enrolment_code(ctx, &actor, &user).await?;
    }
    sent
}

/// Make the mailed code of `user` void, whose message was not sent. One an administrator issued
/// meanwhile stays.
async fn take_back_enrolment_code(ctx: &AppContext, actor: &Actor, user: &User) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    if lock.users.enrolment_code_source(user.id).await? == Some(EnrolmentSource::Mail) {
        lock.users
            .void_enrolment_codes(&lock.witness(), user.id)
            .await?;
        lock.record(
            actor,
            ENROLMENT_CODE,
            Target::user(user),
            json!({ "source": EnrolmentSource::Mail.as_str(), "sent": false }),
        )
        .await?;
    }
    lock.release().await
}

/// Start the setup an account that must use two-step sign-in needs before its first session,
/// once its pending sign-in has proved its password and its enrolment code. Audited
/// `user.two_step.begin`.
pub async fn start_at_sign_in(
    ctx: &AppContext,
    pending: &crate::two_step::PendingSignIn,
) -> Result<TwoStepSetup> {
    start_locked(ctx, &signing_in(pending)).await
}

/// Confirm that setup (the pending sign-in's binding and a code of the new authenticator).
pub async fn confirm_at_sign_in(
    ctx: &AppContext,
    pending: &crate::two_step::PendingSignIn,
    binding: &str,
    code: &str,
) -> Result<RecoveryCodes> {
    confirm_locked(ctx, &signing_in(pending), binding, code).await
}

/// Record that the pending sign-in's account used a recovery code (`left` remain).
pub async fn record_recovery_code_used(
    ctx: &AppContext,
    pending: &crate::two_step::PendingSignIn,
    left: u32,
) -> Result<()> {
    recovery_code_used(ctx, &signing_in(pending), pending.user(), left).await
}

/// Audit (`user.two_step.recovery_code_used`) and tell the account that one of its recovery
/// codes was used, by `actor`'s request.
async fn recovery_code_used(ctx: &AppContext, actor: &Actor, user: Uuid, left: u32) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    let account = lock.users.get(user).await?;
    lock.record(
        actor,
        RECOVERY_CODE_USED,
        Target::user(&account),
        json!({ "left": left }),
    )
    .await?;
    lock.release().await?;
    notify(
        ctx,
        actor,
        user,
        msg!("kernel-two-step-change-code-used", left = left),
    )
    .await;
    Ok(())
}

/// Record a wrong second step of account `user` by `actor`'s request (F8): audited
/// `user.two_step.failed` with the day's count; the account is told at
/// [`NOTIFY_AFTER_FAILURES`] and again when its authenticator's codes stop being checked
/// for the day ([`MAX_AUTHENTICATOR_FAILURES_PER_DAY`]).
pub async fn second_step_failed(ctx: &AppContext, actor: &Actor, user: Uuid) -> Result<()> {
    let failures = ctx.users.second_step_failures_today(user).await?;
    let lock = ctx.governance.lock().await?;
    let account = lock.users.get(user).await?;
    lock.record(
        actor,
        FAILED,
        Target::user(&account),
        json!({ "failures_today": failures }),
    )
    .await?;
    lock.release().await?;
    let change = if failures == NOTIFY_AFTER_FAILURES {
        msg!("kernel-two-step-change-wrong-codes", failures = failures)
    } else if failures == MAX_AUTHENTICATOR_FAILURES_PER_DAY {
        msg!(
            "kernel-two-step-change-wrong-codes-locked",
            failures = failures
        )
    } else {
        return Ok(());
    };
    notify(ctx, actor, user, change).await;
    Ok(())
}

/// Record a wrong second step of the pending sign-in's account ([`second_step_failed`]).
pub async fn pending_failed(
    ctx: &AppContext,
    pending: &crate::two_step::PendingSignIn,
) -> Result<()> {
    second_step_failed(ctx, &signing_in(pending), pending.user()).await
}

/// Under the caller's lock: mark `role` as requiring two-step sign-in, or not, audited; a
/// newly marked role's members without an authenticator have their sessions ended. The
/// caller has checked that `actor` may change the role.
pub(super) async fn set_role_requirement(
    g: &GovernanceLock,
    actor: &Actor,
    role: &str,
    required: bool,
) -> Result<()> {
    let before = g.roles.two_step_roles().await?.contains(role);
    if before == required {
        return Ok(());
    }
    g.roles
        .set_two_step_required(&g.witness(), role, required)
        .await?;
    let ended = if required {
        g.users
            .end_sessions_without_two_step(&g.witness(), role)
            .await?
    } else {
        0
    };
    g.record(
        actor,
        ROLE_REQUIREMENT,
        Target::role(role),
        json!({ "required": required, "sessions_ended": ended }),
    )
    .await
}

/// Whether setting `role`'s mark to `required` changes it.
pub(super) async fn mark_changes(g: &GovernanceLock, role: &str, required: bool) -> Result<bool> {
    Ok(g.roles.two_step_roles().await?.contains(role) != required)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_actions_are_in_their_families() {
        for action in [
            BEGIN,
            ENROL,
            CANCEL,
            RECOVERY_CODES,
            REMOVE,
            RESET,
            RECOVERY_CODE_USED,
            ENROLMENT_CODE,
            FAILED,
        ] {
            assert!(action.name().starts_with("user.two_step."), "{action}");
        }
        assert!(ROLE_REQUIREMENT.name().starts_with("role."));
        let _ = Authority::Full;
        const { assert!(NOTIFY_AFTER_FAILURES < MAX_AUTHENTICATOR_FAILURES_PER_DAY) };
    }
}
