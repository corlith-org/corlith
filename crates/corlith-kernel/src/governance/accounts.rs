//! The gate's operations on one account that the site's tools add to those of the parent
//! module: roles assigned or taken away one by one, sessions ended, and the one-time sign-in
//! link the operator issues. And [`rehearse`], a change of the gate's carried out and rolled back: the
//! dry run of the tools that change authority.

use std::sync::{Arc, Mutex, PoisonError};

use corlith_auth::{NewRole, SecretToken, User, UserStatus};
use corlith_core::{Error, Result, ValidationErrors, msg};
use serde_json::json;
use uuid::Uuid;

use super::credentials::Subject;
use super::{
    Actor, GovernanceLock, Plan, Target, USER_ADMINISTER, UserChange, actions, authority,
    guard_account, no_authority, require_step_up, said, update_user_locked,
};
use crate::context::AppContext;

/// The page a sign-in link opens (the administration module serves it).
pub const SIGN_IN_LINK_PATH: &str = "/sign-in-link";

/// What a user administrator must keep after a change of its own roles: what the pages of accounts
/// need to be reached and used. One constant for the page and the tools.
pub const ROLES_KEEP: [&str; 2] = [super::ADMIN_ACCESS, USER_ADMINISTER];

/// Whose e-mail addresses somebody may see ([`addresses_for`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Addresses {
    /// Every account's.
    All,
    /// One's own.
    Own(Uuid),
    Nobodys,
}

impl Addresses {
    /// `email`, the address of `account`, if it may be seen.
    pub(crate) fn of(self, account: Uuid, email: &str) -> Option<&str> {
        let seen = match self {
            Self::All => true,
            Self::Own(id) => id == account,
            Self::Nobodys => false,
        };
        seen.then_some(email)
    }

    /// Refused unless every address may be seen: a search of the accounts looks into addresses
    /// too, so its answer would tell them piece by piece.
    pub(crate) fn may_search(self) -> Result<()> {
        if self == Self::All {
            Ok(())
        } else {
            Err(Error::access_denied(said(msg!(
                "kernel-api-search-accounts-permission"
            ))))
        }
    }
}

/// Whose addresses `actor`, with `principal`'s permissions, may see: every one with
/// [`USER_ADMINISTER`] (within a token's scope) or with full authority; else a person their own.
/// An agent has none, and its owner's is not its own. **The one rule**, for the web API and the
/// tools (seventy-second review BM4: the tools showed an agent what `/users` hid from it).
pub(crate) fn addresses_for(actor: &Actor, principal: &corlith_auth::Principal) -> Addresses {
    if actor.is_unlimited() || principal.can(USER_ADMINISTER) {
        return Addresses::All;
    }
    match principal.user_id() {
        Some(id) if actor.origin.agent().is_none() => Addresses::Own(id),
        _ => Addresses::Nobodys,
    }
}

/// Assign `add` to and take `remove` from account `id`, everything else about it unchanged: its
/// roles are read under the lock, so a change made meanwhile is neither lost nor undone. The
/// rules and the record are [`super::update_user`]'s (`user.update`). The account's roles after,
/// and whether they changed (nothing is written or recorded when they do not).
pub async fn change_user_roles(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    add: &[String],
    remove: &[String],
    keep: &[&str],
) -> Result<(User, Vec<String>, bool)> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, USER_ADMINISTER).await?;
    let target = lock.users.get(id).await?;
    let held = lock.users.roles_of(id).await?;
    let mut errors = ValidationErrors::new();
    for role in remove {
        if !held.contains(role) {
            errors.add(
                "roles",
                msg!("kernel-governance-role-not-held", name = role),
            );
        }
    }
    errors.into_result()?;
    let mut roles: Vec<String> = held
        .iter()
        .filter(|role| !remove.contains(role))
        .cloned()
        .collect();
    for role in add {
        if !roles.contains(role) {
            roles.push(role.clone());
        }
    }
    if roles == held {
        // Refused all the same for an account this actor may not change.
        let plan = Plan::current(&lock).await?;
        let authority = authority(&lock, &plan, actor).await?;
        guard_account(&lock, &plan, &authority, actor, id).await?;
        return Ok((target, held, false));
    }
    let change = UserChange {
        username: target.username.clone(),
        email: target.email.clone(),
        status: target.status,
        roles: roles.clone(),
        password: None,
    };
    let user = update_user_locked(&lock, actor, &target, change, None, keep).await?;
    lock.release().await?;
    Ok((user, roles, true))
}

/// End account `id`'s sessions: the one stored under `session`
/// ([`corlith_http::session::StoredSession::key`]), or every one — which also ends its API
/// tokens and voids a sign-in link it was given, since its credential epoch moves on. The links to
/// previews made in a session end with it ([`crate::editorial::share`]). For who
/// administers accounts, within the takeover rule; recorded as `user.sessions.end`.
pub async fn end_sessions(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    session: Option<&str>,
) -> Result<User> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    let user = whose_sessions(&lock, actor, id).await?;
    let mut target = Target::user(&user);
    match session {
        Some(key) => {
            if !corlith_http::session::end_stored(&lock.db(), id, key).await? {
                return Err(Error::not_found("session"));
            }
            target = target.about([Subject::Session(key.to_owned())]);
        }
        None => {
            lock.users.end_sessions(&lock.witness(), id).await?;
        }
    }
    lock.record(
        actor,
        actions::USER_SESSIONS_END,
        target,
        json!({ "sessions": if session.is_some() { "one" } else { "all" } }),
    )
    .await?;
    lock.release().await?;
    Ok(user)
}

/// The account `id`, if `actor` may end its sessions.
async fn whose_sessions(lock: &GovernanceLock, actor: &Actor, id: Uuid) -> Result<User> {
    lock.require(actor, USER_ADMINISTER).await?;
    let target = lock.users.get(id).await?;
    let plan = Plan::current(lock).await?;
    let authority = authority(lock, &plan, actor).await?;
    guard_account(lock, &plan, &authority, actor, id).await?;
    Ok(target)
}

/// Whether `actor` may see where account `id` is signed in: who may end those sessions
/// ([`end_sessions`]), by the same permission and takeover rule (sixty-eighth review BI8).
/// Asked in the gate, and nothing is written.
pub async fn may_see_sessions(ctx: &AppContext, actor: &Actor, id: Uuid) -> Result<()> {
    let lock = ctx.governance.lock_for_records().await?;
    let allowed = whose_sessions(&lock.0, actor, id).await;
    match allowed {
        Ok(_) => lock.let_go().await,
        Err(error) => Err(lock.abandon(error).await),
    }
}

/// What [`issue_sign_in_link`] made.
#[derive(Debug, Clone)]
pub struct SignInLink {
    pub user: User,
    pub token: SecretToken,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

/// Issue a link that signs account `id` in once, as the operator (the command line) and nobody
/// else: whoever holds it is that account. An account that uses two-step sign-in, or must, gets
/// one only for `recovery`, which the record says; the link is never recorded.
pub async fn issue_sign_in_link(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    recovery: bool,
) -> Result<SignInLink> {
    require_step_up(actor)?;
    if !actor.is_operator() {
        return Err(Error::access_denied(said(no_authority())));
    }
    let lock = ctx.governance.lock().await?;
    let user = lock.users.get(id).await?;
    let (token, expires_at) = lock
        .users
        .issue_sign_in(&lock.witness(), id, recovery)
        .await?;
    lock.record(
        actor,
        actions::USER_SIGN_IN_LINK,
        Target::user(&user),
        json!({ "recovery": recovery, "expires_at": expires_at }),
    )
    .await?;
    lock.release().await?;
    Ok(SignInLink {
        user,
        token,
        expires_at,
    })
}

/// Use up sign-in link `token`: its account and the account's credential epoch, for
/// [`crate::two_step::sign_in_with_link`] alone to sign in. Recorded as the link's holder.
pub(crate) async fn redeem_sign_in_link(
    ctx: &AppContext,
    token: &str,
    client_ip: Option<std::net::IpAddr>,
) -> Result<(User, i64)> {
    // The budgets and a link that cannot be used come before the lock, as `reset_password`.
    ctx.users.admit_sign_in(token, client_ip).await?;
    let lock = ctx.governance.lock().await?;
    let (user, epoch, recovery) = lock.users.redeem_sign_in(&lock.witness(), token).await?;
    lock.record(
        &Actor::token_holder(),
        actions::USER_SIGN_IN_LINK_USED,
        Target::user(&user),
        json!({ "recovery": recovery }),
    )
    .await?;
    lock.release().await?;
    Ok((user, epoch))
}

tokio::task_local! {
    /// Set while a change is rehearsed: whether it reached its commit (and was rolled back).
    static REHEARSAL: Arc<Mutex<bool>>;
}

/// Whether the change being made is a rehearsal.
pub(super) fn rehearsing() -> bool {
    REHEARSAL.try_with(|_| ()).is_ok()
}

/// Note that the rehearsed change reached its commit: the error its release answers with, after
/// the rollback.
pub(super) fn rehearsed() -> Error {
    let _ = REHEARSAL.try_with(|reached| {
        *reached.lock().unwrap_or_else(PoisonError::into_inner) = true;
    });
    Error::internal("a rehearsed change is rolled back")
}

/// A change of authority a dry run can make and take back: each is the call of the gate's
/// function that a tool's commit makes.
pub(crate) enum Change<'a> {
    CreateUser(&'a UserChange),
    Status(Uuid, UserStatus),
    DeleteUser(Uuid),
    Roles {
        id: Uuid,
        add: &'a [String],
        remove: &'a [String],
    },
    EndSessions(Uuid, Option<&'a str>),
    SignInLink {
        id: Uuid,
        recovery: bool,
    },
    CreateRole(&'a NewRole, &'a [String]),
    DeleteRole(&'a str),
    Grants {
        role: &'a str,
        add: &'a [String],
        remove: &'a [String],
        confirmed: bool,
    },
    Wording {
        language: &'a str,
        texts: &'a std::collections::BTreeMap<String, String>,
        replace: bool,
    },
    Agent(&'a super::agents::AgentChange),
    /// A recorded change of grants or of an account's status taken back.
    Undo(&'a super::undo::How),
}

/// Carry out `change` as `actor` and roll it back where it would commit
/// ([`super::GovernanceLock::release`]): every check, every constraint of the database and every
/// write of the real change, and none of it kept. Its refusal is the real one's. Each change
/// makes all it writes in one lock; what its gate function does after the commit (a notice
/// mailed, drafts discarded, caches forgotten) does not run, since its release fails.
pub(crate) async fn rehearse(ctx: &AppContext, actor: &Actor, change: Change<'_>) -> Result<()> {
    let reached = Arc::new(Mutex::new(false));
    let work: crate::boxed::Boxed<'_, _> = Box::pin(carry_out(ctx, actor, change));
    let done = REHEARSAL.scope(Arc::clone(&reached), work).await;
    if *reached.lock().unwrap_or_else(PoisonError::into_inner) {
        return Ok(());
    }
    // Refused, or it found nothing to change and so nothing to commit.
    done
}

async fn carry_out(ctx: &AppContext, actor: &Actor, change: Change<'_>) -> Result<()> {
    match change {
        Change::CreateUser(change) => super::create_user(ctx, actor, change.clone())
            .await
            .map(drop),
        Change::Status(id, status) => super::set_user_status(ctx, actor, id, status)
            .await
            .map(drop),
        Change::DeleteUser(id) => super::delete_user(ctx, actor, id).await.map(drop),
        Change::Roles { id, add, remove } => {
            change_user_roles(ctx, actor, id, add, remove, &ROLES_KEEP)
                .await
                .map(drop)
        }
        Change::EndSessions(id, session) => end_sessions(ctx, actor, id, session).await.map(drop),
        Change::SignInLink { id, recovery } => {
            issue_sign_in_link(ctx, actor, id, recovery).await.map(drop)
        }
        Change::CreateRole(new, grants) => {
            super::create_role_with_grants(ctx, actor, new.clone(), grants.to_vec(), false)
                .await
                .map(drop)
        }
        Change::DeleteRole(name) => super::delete_role(ctx, actor, name, &super::GRANTS_KEEP)
            .await
            .map(drop),
        Change::Grants {
            role,
            add,
            remove,
            confirmed,
        } => super::change_grants(ctx, actor, role, add, remove, confirmed)
            .await
            .map(drop),
        Change::Wording {
            language,
            texts,
            replace,
        } => crate::language::exchange::import(ctx, actor, language, texts, replace)
            .await
            .map(drop),
        Change::Agent(change) => super::agents::change(ctx, actor, change).await.map(drop),
        Change::Undo(how) => super::undo::carry_out(ctx, actor, how).await,
    }
}
