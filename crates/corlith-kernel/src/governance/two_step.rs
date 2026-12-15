//! Two-step sign-in (`corlith_auth`'s authenticators and recovery codes) through the
//! authority gate.
//!
//! What proves an account's identity is authority over that account, so every change of it
//! runs under the gate's lock, in one transaction with its audit record, and moves the
//! account's credential epoch (its other sessions and its API tokens end, like after a new
//! password). The tables are [`super::AUTHORITY_TABLES`]: nothing else writes them, except
//! the auth crate's own check of a code at sign-in (the replay step and a used recovery code).
//!
//! # Rules
//!
//! * **Only for oneself.** An account sets up, confirms, cancels, replaces the recovery codes
//!   of and removes its own authenticator ([`start`], [`confirm`], [`cancel`],
//!   [`replace_recovery_codes`], [`remove`]): never anyone else's, whatever its authority.
//! * **Step-up.** Starting a setup, replacing recovery codes and removing need the current
//!   password in the same request (the step-up budget, `crate::step_up`); a confirmation needs
//!   the binding the browser that started the setup keeps, so it is that browser's.
//! * **At sign-in.** An account that must use two-step sign-in and has no authenticator sets
//!   one up between its password and its session ([`start_at_sign_in`],
//!   [`confirm_at_sign_in`]): the password it has just given is the step-up, proved by the
//!   pending sign-in (`crate::two_step::PendingSignIn`), which only the kernel makes.
//! * **Reset.** Removing another account's authenticator ([`reset`]) needs the restricted
//!   `user.two_step.reset` (or full authority), the takeover rule of account changes (a
//!   limited actor only for accounts whose roles it covers) and, for a signed-in actor, its
//!   own password again. The command line (lock-out recovery) needs none.
//! * **Roles.** Marking a role as requiring two-step sign-in follows the rules of changing the
//!   role ([`super::update_role_with`]); marking it ends the sessions of its members who
//!   have no authenticator.

use corlith_auth::{RecoveryCodes, TWO_STEP_RESET, TwoStepKey, TwoStepSetup, User};
use corlith_core::{Error, Result};
use serde_json::json;
use uuid::Uuid;

use super::{
    Actor, Authority, GovernanceLock, NO_AUTHORITY, Plan, Source, Target, authority, guard_account,
    refuse_nothing,
};
use crate::context::AppContext;

/// Audit actions.
pub const BEGIN: &str = "user.two_step.begin";
pub const ENROL: &str = "user.two_step.enrol";
pub const CANCEL: &str = "user.two_step.cancel";
pub const RECOVERY_CODES: &str = "user.two_step.recovery_codes";
pub const REMOVE: &str = "user.two_step.remove";
pub const RESET: &str = "user.two_step.reset";
pub const RECOVERY_CODE_USED: &str = "user.two_step.recovery_code_used";
pub const ROLE_REQUIREMENT: &str = "role.two_step";

/// Why a change of someone else's authenticator is refused.
pub const ONLY_YOUR_OWN: &str = "Only the account itself changes its own two-step sign-in.";

/// Key/value namespace and key of the site's two-step key.
const KEY_NAMESPACE: &str = "auth";
const KEY_NAME: &str = "two_step_key";

/// The site's two-step key: random, made once under the gate's lock and kept in the kernel's
/// key/value store, like the API token key (`super::site_key`).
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

/// The account `actor` acts on when it changes its own two-step sign-in: itself, active.
async fn own_account(g: &GovernanceLock, actor: &Actor) -> Result<User> {
    let Some(id) = actor.user_id() else {
        return Err(Error::access_denied(NO_AUTHORITY));
    };
    let plan = Plan::current(g).await?;
    refuse_nothing(&authority(g, &plan, actor).await?)?;
    g.users.get(id).await
}

/// Start setting up a new authenticator for the signed-in `actor` (its password again).
/// Audited `user.two_step.begin`.
pub async fn start(ctx: &AppContext, actor: &Actor, password: &str) -> Result<TwoStepSetup> {
    if actor.user_id().is_none() {
        return Err(Error::access_denied(NO_AUTHORITY));
    }
    super::plugins::step_up(ctx, actor, Some(password)).await?;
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

/// Confirm the setup the browser holding `binding` started, with a current code of it.
/// Audited `user.two_step.enrol`; returns the new recovery codes (shown once).
pub async fn confirm(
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

/// New recovery codes for the signed-in `actor` (its password again); the old ones stop.
/// Audited `user.two_step.recovery_codes`.
pub async fn replace_recovery_codes(
    ctx: &AppContext,
    actor: &Actor,
    password: &str,
) -> Result<RecoveryCodes> {
    if actor.user_id().is_none() {
        return Err(Error::access_denied(NO_AUTHORITY));
    }
    super::plugins::step_up(ctx, actor, Some(password)).await?;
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
    Ok(codes)
}

/// Remove the signed-in `actor`'s authenticator and recovery codes (its password again).
/// Audited `user.two_step.remove`. Returns whether it had one.
pub async fn remove(ctx: &AppContext, actor: &Actor, password: &str) -> Result<bool> {
    if actor.user_id().is_none() {
        return Err(Error::access_denied(NO_AUTHORITY));
    }
    super::plugins::step_up(ctx, actor, Some(password)).await?;
    let lock = ctx.governance.lock().await?;
    let user = own_account(&lock, actor).await?;
    let had = lock.users.remove_two_step(&lock.witness(), user.id).await?;
    lock.record(actor, REMOVE, Target::user(&user), json!({ "had": had }))
        .await?;
    lock.release().await?;
    Ok(had)
}

/// Remove the authenticator and recovery codes of account `target` for someone else
/// (`user.two_step.reset` or full authority, the takeover rule, and a signed-in actor's own
/// password again; the command line needs none). Audited `user.two_step.reset`. Returns the
/// account and whether it had one.
pub async fn reset(
    ctx: &AppContext,
    actor: &Actor,
    target: Uuid,
    password: Option<&str>,
) -> Result<(User, bool)> {
    if actor.is_powerless() {
        return Err(Error::access_denied(NO_AUTHORITY));
    }
    // Who may is checked before the password is (and again under the lock), so the step-up
    // budget is not spent by someone refused anyway.
    match super::authority_now(ctx, actor).await? {
        Authority::Nothing => return Err(Error::access_denied(NO_AUTHORITY)),
        Authority::Limited(held) if !held.contains(TWO_STEP_RESET) => {
            return Err(Error::access_denied(format!(
                "This change needs the `{TWO_STEP_RESET}` permission."
            )));
        }
        _ => {}
    }
    super::plugins::step_up(ctx, actor, password).await?;
    let lock = ctx.governance.lock().await?;
    let account = lock.users.get(target).await?;
    let plan = Plan::current(&lock).await?;
    let authority = lock.require(actor, TWO_STEP_RESET).await?;
    guard_account(&lock, &plan, &authority, actor, account.id).await?;
    let had = lock
        .users
        .remove_two_step(&lock.witness(), account.id)
        .await?;
    lock.record(actor, RESET, Target::user(&account), json!({ "had": had }))
        .await?;
    lock.release().await?;
    Ok((account, had))
}

/// The actor of a change made between a sign-in's password and its session: the account
/// itself, through the self-service flow.
fn signing_in(pending: &crate::two_step::PendingSignIn) -> Actor {
    Actor::user(pending.user())
        .via(Source::SelfService)
        .from_origin(pending.origin().clone())
}

/// Start the setup an account that must use two-step sign-in needs before its first session
/// (the password it has just given is the step-up). Audited `user.two_step.begin`.
pub async fn start_at_sign_in(
    ctx: &AppContext,
    pending: &crate::two_step::PendingSignIn,
) -> Result<TwoStepSetup> {
    start_locked(ctx, &signing_in(pending)).await
}

/// Confirm that setup ([`confirm`] for the pending sign-in's account).
pub async fn confirm_at_sign_in(
    ctx: &AppContext,
    pending: &crate::two_step::PendingSignIn,
    binding: &str,
    code: &str,
) -> Result<RecoveryCodes> {
    confirm(ctx, &signing_in(pending), binding, code).await
}

/// Record that a sign-in of `pending`'s account used a recovery code (`left` remain).
pub async fn record_recovery_code_used(
    ctx: &AppContext,
    pending: &crate::two_step::PendingSignIn,
    left: u32,
) -> Result<()> {
    let actor = signing_in(pending);
    let lock = ctx.governance.lock().await?;
    let user = lock.users.get(pending.user()).await?;
    lock.record(
        &actor,
        RECOVERY_CODE_USED,
        Target::user(&user),
        json!({ "left": left }),
    )
    .await?;
    lock.release().await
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
        ] {
            assert!(action.starts_with("user.two_step."), "{action}");
        }
        assert!(ROLE_REQUIREMENT.starts_with("role."));
        let _ = Authority::Full;
    }
}
