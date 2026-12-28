//! **The authority gate.** Every change of authority passes through this module: accounts
//! (creating, changing, blocking, deleting), their credentials (password, email address,
//! verification), role assignment, roles themselves, permission grants and the writes
//! that move or retire grants with content structure or plugins. Whoever asks — an
//! administrator in the admin interface, the command line, a configuration import, the
//! installer, the self-service account flows or a plugin — is named by a typed [`Actor`],
//! and the rules below are checked and the change written **in one transaction under one
//! site-wide lock**, together with an [audit record](AuditEntry) of the change.
//!
//! # Rules
//!
//! *An actor confers, removes or takes over only what it fully holds.*
//!
//! * **Authority of the actor.** The command line ([`Actor::operator`]) and the installer
//!   ([`Actor::system`]) have full authority (every change they make is audited), as has a
//!   signed-in administrator. Any other signed-in, active user is *limited* to the
//!   permissions they hold. A plugin ([`Actor::plugin`]) has no authority at all — no
//!   capability lets a plugin change authority — and neither has an anonymous visitor, a
//!   blocked account or a self-service token holder outside its own flow. An actor without
//!   authority is refused ([`NO_AUTHORITY`]).
//! * **"Covers".** A limited actor *covers* a role when the role is not an administrator
//!   role and every permission it confers is declared, held by the actor and not
//!   restricted.
//! * **Taking over an account.** A limited actor may change the username, email address,
//!   password, status or existence of another account only if it covers every role that
//!   account holds ([`ACCOUNT_BEYOND_ACTOR`]; administrators' accounts:
//!   [`ADMIN_ACCOUNT`]). This closes resetting the password or address of an account that
//!   holds a restricted power (and its variants: address change followed by a reset,
//!   blocking, deleting and re-creating). Changing one's own account is not a takeover;
//!   the role rules still apply to it. The implicit `authenticated` role is not counted:
//!   every account, the actor's included, holds it.
//! * **Assigning roles.** A limited actor may add or remove (on creation too) only roles it
//!   covers ([`ROLE_BEYOND_ACTOR`]); administrator roles are assigned and removed only by
//!   administrators ([`ADMIN_ROLES_ONLY_BY_ADMINS`]).
//! * **Roles.** A limited actor may create non-administrator roles (they start empty),
//!   and may change or delete only roles it covers ([`ROLE_CHANGE_BEYOND_ACTOR`]). Only
//!   administrators change whether a role is an administrator role ([`ADMIN_FLAG`]) or
//!   delete an administrator role ([`ADMIN_ROLE_DELETE`]).
//! * **Grants.** A limited actor may grant or revoke only permissions it holds
//!   ([`NOT_HELD`], [`REVOKE_NOT_HELD`]) and that are not restricted
//!   ([`RESTRICTED_BY_ADMINS`], [`REVOKE_RESTRICTED_BY_ADMINS`]): restricted permissions
//!   are granted and revoked only with full authority. Restricted permissions are never
//!   granted to `anonymous` ([`grant_refusal`]) and to `authenticated` (every signed-in
//!   user) only with explicit confirmation ([`needs_confirmation`]). Grants of permissions
//!   no longer declared confer nothing and may always be revoked.
//! * **The site is kept.** The site never goes from having an active administrator to
//!   having none ([`LAST_ADMIN`]), nor from having an active account that can administer
//!   roles to having none ([`LAST_ROLE_ADMINISTRATOR`]); nobody blocks or deletes their own
//!   account ([`SELF_BLOCK`]), removes their own administrator access ([`SELF_DEMOTE`]) or
//!   — for a limited actor — the access to the page they are using ([`SELF_LOCKOUT`],
//!   the permissions passed as `keep`).
//! * **Credentials follow the account.** A new email address, a new status, a change of
//!   roles or a new password ends every session of the account and voids its outstanding
//!   tokens, and a new address must be confirmed again — in the same transaction (the
//!   auth crate's writers do this, see `corlith_auth::UserService::update`).
//!
//! * **Plugins are authority too** ([`plugins`]). Installing, staging, approving, rejecting,
//!   enabling (with the granted capabilities), disabling, uninstalling, activating or
//!   rolling back a plugin, changing its settings and revoking a publisher key are
//!   authority changes: the same lock, the same transaction, an audit record each. A
//!   granted capability confers authority, so a limited actor grants only capabilities
//!   whose permissions it holds ([`plugins::capability_permissions`]); enabling and
//!   approving need the password re-entered; revoking a key needs full authority.
//! * **Content structure.** Creating, changing, renaming and deleting a subtype (a
//!   subtype declares permissions) run under the lock and are audited
//!   ([`crate::EntityAccess::create_subtype`] and its siblings).
//!
//! # Writers
//!
//! The functions of this module are **the** writers of users, roles, user-role
//! assignments, permission grants, plugin trust and authority-bearing configuration
//! ([`WRITERS`]); `tests/authority_writers.rs` parses the workspace sources and fails when
//! any other code writes those tables, calls the auth crate's raw mutators or the plugin
//! manager's lifecycle, or handles a witness. The raw layer needs a witness
//! ([`corlith_auth::Authorized`]) from the gate's own mint, made when the application is
//! built and owned by the gate; modules get a guarded database handle that cannot write
//! the authority tables ([`AUTHORITY_TABLES`]). Native modules are compiled in and trusted:
//! this is defence in depth, not a sandbox (`docs/ARCHITECTURE.md`, "Trust").
//!
//! # Concurrency and atomicity
//!
//! Every entry point runs under one site-wide lock ([`Governance::lock`]), on every
//! backend: a process-local mutex (one process never ties up more than one connection
//! waiting) and one database transaction (a [`Scope`]) that first updates the single
//! `governance_lock` row — on Postgres and MySQL/MariaDB that row lock serializes every
//! process until the transaction ends; on SQLite the transaction is `BEGIN IMMEDIATE`. The
//! checks read fresh state *after* the lock is taken, and every read and write — the
//! audit record included — runs in that transaction on its one connection: it commits as
//! a whole or not at all.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::boxed::Boxed;
use corlith_auth::{
    ANONYMOUS_ROLE, AUTHENTICATED_ROLE, AccessService, Authorized, GateMint, NewRole, NewUser,
    Role, RoleService, RoleUpdate, User, UserService, UserStatus, UserUpdate,
};
use corlith_core::{
    Error, Identifier, Message, Permission, PermissionRegistry, Result, Text, ValidationErrors, msg,
};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Db, Scope};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::context::AppContext;
use credentials::{Concerned, Subject};

pub mod accounts;
pub mod address;
pub mod agents;
pub mod api_tokens;
pub mod approval_notices;
pub mod approvals;
pub mod audit;
pub mod browse;
pub(crate) mod credentials;
pub mod first_run;
pub(crate) mod loans;
pub mod operations;
pub mod own_sessions;
pub mod plugins;
#[cfg(test)]
mod step_up_coverage;
pub mod two_step;
pub mod undo;

pub use audit::{
    AUDIT_TABLE, AuditAction, AuditEntry, AuditPage, AuditQuery, ChainReport, Readers, actions,
    audit_entry_for, audit_log, audit_log_for, verify_audit_chain,
};
pub use plugins::{
    Maintenance, PublisherKey, REVOKE_KEY_ADMIN_ONLY, maintain, publisher_keys, recover_version,
    revoke_publisher_key,
};

/// Why a restricted permission cannot be granted to `anonymous`.
pub const ANONYMOUS_RESTRICTED: &str =
    "Restricted permissions cannot be granted to visitors who are not signed in.";
/// What granting a restricted permission to `authenticated` needs.
pub const AUTHENTICATED_RESTRICTED: &str = "Granting a restricted permission to every signed-in user \
     needs confirmation.";
pub const LAST_ADMIN: &str = "The site must keep at least one active administrator.";
pub const SELF_BLOCK: &str = "You cannot block your own account.";
pub const SELF_DELETE: &str = "You cannot delete your own account.";
pub const SELF_DEMOTE: &str = "You cannot remove your own administrator access.";
pub const SELF_LOCKOUT: &str = "You cannot remove your own access to this page.";
pub const ADMIN_FLAG: &str =
    "Only administrators can change whether a role is an administrator role.";
pub const LAST_ROLE_ADMINISTRATOR: &str =
    "The site must keep at least one active account that can administer roles.";
pub const ADMIN_ROLES_ONLY_BY_ADMINS: &str =
    "Only administrators can assign or remove administrator roles.";
/// Why a non-administrator may not assign or remove a role.
pub const ROLE_BEYOND_ACTOR: &str = "You can only assign or remove roles whose permissions you \
     hold yourself and that carry no restricted permission.";
pub const ADMIN_ACCOUNT: &str = "Only administrators can change an administrator's account.";
/// Why a non-administrator may not change another account (finding T1).
pub const ACCOUNT_BEYOND_ACTOR: &str = "You can only change accounts whose roles you could \
     assign yourself: every permission they confer held by you, none of them restricted.";
pub const ADMIN_ROLE_DELETE: &str = "Only administrators can delete an administrator role.";
/// Why a non-administrator may not change or delete a role.
pub const ROLE_CHANGE_BEYOND_ACTOR: &str = "You can only change or delete roles whose \
     permissions you hold yourself and that carry no restricted permission.";
/// The refusal of a limited actor's change of the address or password of an account that must
/// set up two-step sign-in and has not (sixteenth review G10).
pub const ENROLMENT_CREDENTIALS: &str = "This account must still set up two-step sign-in: \
                                         changing its address or password needs the \
                                         `user.two_step.reset` permission.";
/// Why a limited actor may not change the two-step requirement of a role an administrator
/// holds (fifteenth review F11), nor delete such a role (sixteenth review G9).
pub const ADMIN_TWO_STEP_MARK: &str = "Only administrators can change whether a role an \
     administrator holds (the authenticated role included) requires two-step sign-in.";
pub const NOT_HELD: &str = "You can only grant permissions you hold yourself.";
pub const RESTRICTED_BY_ADMINS: &str = "Only administrators can grant restricted permissions.";
pub const REVOKE_NOT_HELD: &str = "You can only revoke permissions you hold yourself.";
pub const REVOKE_RESTRICTED_BY_ADMINS: &str =
    "Only administrators can revoke restricted permissions.";
/// Why an actor without authority (a plugin, a visitor, a blocked account) is refused.
pub const NO_AUTHORITY: &str = "This actor cannot change accounts, roles or permissions.";
pub const PENDING_ONLY_BY_SIGN_UP: &str =
    "Only a self-registration is pending; choose active or blocked.";
/// Why a pending sign-up cannot be given roles (seventh review X4).
pub const PENDING_NO_ROLES: &str = "A pending sign-up gets roles only once its address is \
     confirmed (or you make it active): until then anyone who knows the address can ask for a \
     fresh confirmation link.";

/// The message of [`ANONYMOUS_RESTRICTED`], shown in the language of the request.
pub fn anonymous_restricted() -> Message {
    msg!("kernel-governance-anonymous-restricted")
}

/// The message of [`AUTHENTICATED_RESTRICTED`], shown in the language of the request.
pub fn authenticated_restricted() -> Message {
    msg!("kernel-governance-authenticated-restricted")
}

/// The message of [`LAST_ADMIN`], shown in the language of the request.
pub fn last_admin() -> Message {
    msg!("kernel-governance-last-admin")
}

/// The message of [`SELF_BLOCK`], shown in the language of the request.
pub fn self_block() -> Message {
    msg!("kernel-governance-self-block")
}

/// The message of [`SELF_DELETE`], shown in the language of the request.
pub fn self_delete() -> Message {
    msg!("kernel-governance-self-delete")
}

/// The message of [`SELF_DEMOTE`], shown in the language of the request.
pub fn self_demote() -> Message {
    msg!("kernel-governance-self-demote")
}

/// The message of [`SELF_LOCKOUT`], shown in the language of the request.
pub fn self_lockout() -> Message {
    msg!("kernel-governance-self-lockout")
}

/// The message of [`ADMIN_FLAG`], shown in the language of the request.
pub fn admin_flag() -> Message {
    msg!("kernel-governance-admin-flag")
}

/// The message of [`LAST_ROLE_ADMINISTRATOR`], shown in the language of the request.
pub fn last_role_administrator() -> Message {
    msg!("kernel-governance-last-role-administrator")
}

/// The message of [`ADMIN_ROLES_ONLY_BY_ADMINS`], shown in the language of the request.
pub fn admin_roles_only_by_admins() -> Message {
    msg!("kernel-governance-admin-roles-only-by-admins")
}

/// The message of [`ROLE_BEYOND_ACTOR`], shown in the language of the request.
pub fn role_beyond_actor() -> Message {
    msg!("kernel-governance-role-beyond-actor")
}

/// The message of [`ADMIN_ACCOUNT`], shown in the language of the request.
pub fn admin_account() -> Message {
    msg!("kernel-governance-admin-account")
}

/// The message of [`ACCOUNT_BEYOND_ACTOR`], shown in the language of the request.
pub fn account_beyond_actor() -> Message {
    msg!("kernel-governance-account-beyond-actor")
}

/// The message of [`ADMIN_ROLE_DELETE`], shown in the language of the request.
pub fn admin_role_delete() -> Message {
    msg!("kernel-governance-admin-role-delete")
}

/// The message of [`ROLE_CHANGE_BEYOND_ACTOR`], shown in the language of the request.
pub fn role_change_beyond_actor() -> Message {
    msg!("kernel-governance-role-change-beyond-actor")
}

/// The message of [`ADMIN_TWO_STEP_MARK`], shown in the language of the request.
pub fn admin_two_step_mark() -> Message {
    msg!("kernel-governance-admin-two-step-mark")
}

/// The message of [`ENROLMENT_CREDENTIALS`], shown in the language of the request.
pub fn enrolment_credentials() -> Message {
    msg!("kernel-governance-enrolment-credentials")
}

/// The message of [`STEP_UP_NEEDED`], shown in the language of the request.
pub fn step_up_needed() -> Message {
    msg!("kernel-governance-step-up-needed")
}

/// The message of [`NOT_HELD`], shown in the language of the request.
pub fn not_held() -> Message {
    msg!("kernel-governance-not-held")
}

/// The message of [`RESTRICTED_BY_ADMINS`], shown in the language of the request.
pub fn restricted_by_admins() -> Message {
    msg!("kernel-governance-restricted-by-admins")
}

/// The message of [`REVOKE_NOT_HELD`], shown in the language of the request.
pub fn revoke_not_held() -> Message {
    msg!("kernel-governance-revoke-not-held")
}

/// The message of [`REVOKE_RESTRICTED_BY_ADMINS`], shown in the language of the request.
pub fn revoke_restricted_by_admins() -> Message {
    msg!("kernel-governance-revoke-restricted-by-admins")
}

/// The message of [`NO_AUTHORITY`], shown in the language of the request.
pub fn no_authority() -> Message {
    msg!("kernel-governance-no-authority")
}

/// The message of [`PENDING_ONLY_BY_SIGN_UP`], shown in the language of the request.
pub fn pending_only_by_sign_up() -> Message {
    msg!("kernel-governance-pending-only-by-sign-up")
}

/// The message of [`PENDING_NO_ROLES`], shown in the language of the request.
pub fn pending_no_roles() -> Message {
    msg!("kernel-governance-pending-no-roles")
}

/// The message of [`needs_permission`]: this change needs `permission`.
pub(crate) fn needs_permission(permission: &str) -> Message {
    msg!(
        "kernel-governance-needs-permission",
        permission = permission
    )
}

/// "`name`: reason" (a role's or permission's identifier, and why it is refused).
pub(crate) fn named_reason(name: &str, reason: Message) -> Message {
    msg!(
        "kernel-governance-named-reason",
        name = name,
        reason = said(reason)
    )
}

/// "title: reason" (a permission's title, and why it is refused).
fn titled_reason(title: &str, reason: Message) -> Message {
    msg!(
        "kernel-governance-titled-reason",
        title = title,
        reason = said(reason)
    )
}

/// "`id` is not a declared permission".
fn not_declared(id: &str) -> Message {
    msg!("kernel-governance-not-declared", id = id)
}

/// `message` in the language of the request this task serves, as the text the framework's
/// errors carry.
pub(crate) fn said(message: Message) -> String {
    Text::from(message).current()
}

/// Who can administer roles (declared by `corlith-auth`); see the rules.
pub const ROLE_ADMINISTER: &str = "role.administer";
/// Active users read per query when checking [`LAST_ROLE_ADMINISTRATOR`].
const USER_BATCH: i64 = 500;

/// The registered writers of authority: the only functions allowed to write `users`,
/// `roles`, `user_roles`, `role_permissions`, the audit log, plugin trust and
/// authority-bearing configuration, or to call the auth crate's raw mutators and the plugin
/// manager's lifecycle. `tests/authority_writers.rs` enforces it over the workspace sources.
pub const WRITERS: &[&str] = &[
    "governance::create_user",
    "governance::first_run::{begin, create_administrator} (the first administrator of a new site)",
    "governance::update_user",
    "governance::accounts::change_user_roles (GovernanceLock: update_user_locked)",
    "governance::accounts::end_sessions",
    "governance::accounts::issue_sign_in_link, governance::accounts::redeem_sign_in_link (one-time sign-in links: credentials)",
    "governance::set_user_status",
    "governance::set_password",
    "governance::delete_user",
    "governance::create_role",
    "governance::create_role_with_grants",
    "governance::update_role",
    "governance::delete_role",
    "governance::save_grants",
    "governance::grant",
    "governance::revoke_forbidden_grants",
    "governance::verify_email",
    "governance::reset_password",
    "governance::start_registration (background: the mail worker's sign-up job)",
    "governance::start_password_reset (background: the mail worker's reset job)",
    "governance::prune_sign_ups (background: the scheduled mail prune)",
    "governance::import_config",
    "governance::write_site",
    "governance::plugins::install",
    "governance::plugins::enable",
    "governance::plugins::approve",
    "governance::plugins::reject",
    "governance::plugins::disable",
    "governance::plugins::uninstall",
    "governance::plugins::activate",
    "governance::plugins::rollback",
    "governance::plugins::save_settings",
    "governance::plugins::revoke_publisher_key",
    "governance::plugins::recover_version",
    "governance::plugins::maintain (background: probation and soak)",
    "governance::plugins::restore_revocations (startup)",
    "governance::plugins::adopt_ledger_key_at_startup (startup)",
    "EntityAccess::create_subtype",
    "EntityAccess::update_subtype",
    "EntityAccess::delete_subtype (GovernanceLock::revoke_retired)",
    "subtype_rename::rename_subtype (GovernanceLock::move_grants)",
    "text::save_format",
    "text::install_formats (installation)",
    "paths::save_pattern, paths::save_settings (configuration: audit records)",
    "paths::create_menu, paths::save_menu, paths::delete_menu (configuration: audit records)",
    "paths::install_menus (installation)",
    "paths::set_alias, paths::delete_alias, paths::enqueue_regenerate (audit records)",
    "paths::save_redirect, paths::delete_redirect, paths::prune_redirects (audit records)",
    "governance::api_tokens::create, governance::api_tokens::revoke (API tokens: credentials)",
    "governance::agents::{create, create_token, set_budgets, pause, resume, delete, pause_all, resume_all} (agents, and their tokens: credentials)",
    "governance::approvals::{ask, approve, refuse, enable, disable, sweep, follow_askers} (what tokens asked a person for)",
    "governance::undo::undo (a recorded change taken back, through the function that made it)",
    "governance::two_step::{start, confirm, cancel, replace_recovery_codes, remove, reset, issue_enrolment_code, offer_enrolment_code, start_at_sign_in, confirm_at_sign_in} (two-step sign-in: credentials)",
    "governance::own_sessions::{list, end} (a person's own sessions)",
    "governance::reset_site_key (the operator: a site key that cannot be read)",
    "governance::operations::{maintenance_on, maintenance_off, begin_deploy, end_deploy, step_done, step_undone} (maintenance mode and deploys: audit records)",
    "governance::operations::start_backup (a backup asked for: audit record)",
    "governance::operations::{pause_queue, resume_queue} (the job queues: audit records)",
    "governance::update_role_with (two-step requirement of a role)",
    "corlith_backup::restore (the operator, on the schema owner's connection while no server runs: every table at once)",
    "editorial::save_settings (configuration: audit records)",
    "language::save_settings (configuration: audit records)",
    "editorial::schedule::set, editorial::schedule::run_due (scheduled publishing: audit records)",
    "editorial::share::{save_settings, make, withdraw, withdraw_own, open, follow_makers} (links that share a preview: configuration, audit records)",
];

/// The tables only the authority gate writes. Modules are handed a database handle that
/// refuses to write them ([`corlith_db::Db::guarded`]): `AppContext::db`.
pub const AUTHORITY_TABLES: &[&str] = &[
    "users",
    "roles",
    "user_roles",
    corlith_auth::ROLE_LOANS_TABLE,
    "role_permissions",
    "user_tokens",
    api_tokens::TOKENS_TABLE,
    agents::AGENTS_TABLE,
    approvals::REQUESTS_TABLE,
    corlith_auth::TWO_STEP_METHODS_TABLE,
    corlith_auth::TWO_STEP_RECOVERY_TABLE,
    corlith_auth::TWO_STEP_ROLES_TABLE,
    audit::AUDIT_TABLE,
    crate::plugins::LEDGER_TABLE,
    crate::plugins::STATE_TABLE,
];

/// Who administers plugins (declared by the admin module).
pub const PLUGIN_ADMINISTER: &str = "plugin.administer";
/// The permission that administers background jobs (declared by the admin module).
pub const JOBS_ADMINISTER: &str = "jobs.administer";
/// The permission that administers the cache (declared by the admin module).
pub const CACHE_ADMINISTER: &str = "cache.administer";

/// The permission that administers outbound mail (declared by the admin module).
pub const MAIL_ADMINISTER: &str = "mail.administer";
/// The permission that administers accounts (declared by `corlith-auth`).
pub const USER_ADMINISTER: &str = "user.administer";
/// Audit actions of mail administration (family `mail.`) and of a resent sign-up link.
pub const MAIL_SUPPRESS: crate::governance::AuditAction = actions::MAIL_SUPPRESS;
pub const MAIL_UNSUPPRESS: crate::governance::AuditAction = actions::MAIL_UNSUPPRESS;
pub const MAIL_TEST: crate::governance::AuditAction = actions::MAIL_TEST;
pub const MAIL_SENDER_ADD: crate::governance::AuditAction = actions::MAIL_SENDER_ADD;
pub const MAIL_SENDER_CONFIRM: crate::governance::AuditAction = actions::MAIL_SENDER_CONFIRM;
pub const MAIL_SENDER_REMOVE: crate::governance::AuditAction = actions::MAIL_SENDER_REMOVE;
pub const USER_RESEND_VERIFICATION: crate::governance::AuditAction =
    actions::USER_RESEND_VERIFICATION;

/// Audit actions of the operations pages (the families of the audit page's filter).
pub const JOB_RETRY: crate::governance::AuditAction = actions::JOB_RETRY;
pub const JOB_CANCEL: crate::governance::AuditAction = actions::JOB_CANCEL;
pub const JOB_PURGE: crate::governance::AuditAction = actions::JOB_PURGE;
pub const CACHE_CLEAR: crate::governance::AuditAction = actions::CACHE_CLEAR;
pub(crate) const PERSONAL_EXPORT: crate::governance::AuditAction = actions::PERSONAL_EXPORT;
pub(crate) const PERSONAL_ERASE: crate::governance::AuditAction = actions::PERSONAL_ERASE;

/// Store the (validated) site settings under the gate's lock: the write moves the decision
/// epoch and the cache entries built from the document are invalidated in the same
/// transaction ([`AppContext::save_site`](crate::AppContext::save_site)).
pub(crate) async fn write_site(ctx: &AppContext, site: &crate::SiteConfig) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    ctx.config
        .on(lock.db())
        .set_as(crate::SITE_CONFIG, site)
        .await?;
    lock.release().await
}

/// A per-site key kept as hex under `name` in the kernel's key/value namespace `namespace`:
/// random, made once under the gate's lock (so two instances starting at once agree). The
/// one scheme of the site's keys (API token digests, two-step secrets, listing
/// continuations).
///
/// A key is made only when **nothing** is stored under its name. A stored value that does not
/// parse is never replaced (fifteenth review F6): what it protects (sealed secrets, token
/// digests) would silently stop opening. It is a loud error instead, until an operator replaces
/// it explicitly and audited ([`reset_site_key`], `corlith db site-key-reset`).
pub(crate) async fn site_key<K>(
    ctx: &AppContext,
    namespace: &str,
    name: &str,
    parse: fn(&str) -> Option<K>,
    generate: fn() -> K,
    to_hex: fn(&K) -> String,
) -> Result<K> {
    let key = (namespace, name);
    site_key_in(&ctx.kv, &ctx.governance, key, parse, generate, to_hex).await
}

/// [`site_key`] for what is built before there is a context: the key (namespace, name) of `kv`.
pub(crate) async fn site_key_in<K>(
    kv: &corlith_entity::KvStore,
    governance: &Governance,
    (namespace, name): (&str, &str),
    parse: fn(&str) -> Option<K>,
    generate: fn() -> K,
    to_hex: fn(&K) -> String,
) -> Result<K> {
    let namespace = Identifier::new(namespace)?;
    let unreadable = || {
        tracing::error!(
            key = %format!("{namespace}/{name}"),
            "a stored site key cannot be read; it is not replaced"
        );
        Error::config(unreadable_key(namespace.as_str(), name))
    };
    match kv.namespace(namespace.clone()).get(name).await? {
        Some(Value::String(text)) => return parse(&text).ok_or_else(unreadable),
        Some(_) => return Err(unreadable()),
        None => {}
    }
    let lock = governance.lock().await?;
    let stored = kv.on(lock.db()).namespace(namespace.clone());
    let key = match stored.get(name).await? {
        Some(Value::String(text)) => parse(&text).ok_or_else(unreadable)?,
        Some(_) => return Err(unreadable()),
        None => {
            let key = generate();
            stored.set(name, &Value::String(to_hex(&key))).await?;
            key
        }
    };
    lock.release().await?;
    Ok(key)
}

/// The operator's message of a site key that is stored but cannot be read.
pub fn unreadable_key(namespace: &str, name: &str) -> String {
    format!(
        "the site key `{namespace}/{name}` is stored but cannot be read (a damaged restore or a \
         manual change?); it is not replaced, because everything it protects would stop \
         working. Restore it from a backup, or replace it with `corlith db site-key-reset` \
         (see the operations guide)"
    )
}

/// The site keys an operator may replace ([`reset_site_key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteKeyName {
    /// The two-step key: every authenticator, recovery code and enrolment code is removed.
    TwoStep,
    /// The API token key: every API token stops working (they are revoked).
    ApiToken,
    /// The key of listing continuations: links to later pages a visitor holds stop working
    /// (they lead to the first page).
    ListingContinuation,
    /// The key of plugins' secret settings: every one of them is removed and must be entered
    /// again.
    PluginSecrets,
}

impl SiteKeyName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TwoStep => "two-step",
            Self::ApiToken => "api-token",
            Self::ListingContinuation => "listing-continuation",
            Self::PluginSecrets => "plugin-secrets",
        }
    }
}

/// Audit action of [`reset_site_key`].
pub const SITE_KEY_RESET: crate::governance::AuditAction = actions::SITE_KEY_RESET;
/// [`crate::file_uses::mark_recorded_for_this_code`]: the recovery after a rollback.
pub const FILE_USES_MARK: crate::governance::AuditAction = actions::FILE_USES_MARK;

/// Replace site key `which` with a new random one, as the operator (the command line), and
/// remove what the old key protected (it can no longer be read): every authenticator for the
/// two-step key, every API token for the token key. Audited [`SITE_KEY_RESET`]. Those whose
/// authenticator went are told by mail. Returns how many accounts or tokens were affected.
pub async fn reset_site_key(ctx: &AppContext, actor: &Actor, which: SiteKeyName) -> Result<u64> {
    let (affected, enrolled) = replace_site_key(ctx, actor, which).await?;
    two_step::tell_key_reset(ctx, actor, &enrolled).await;
    Ok(affected)
}

/// [`reset_site_key`] without a word to anybody: also how many, and whose authenticators went.
async fn replace_site_key(
    ctx: &AppContext,
    actor: &Actor,
    which: SiteKeyName,
) -> Result<(u64, Vec<Uuid>)> {
    require_step_up(actor)?;
    if !actor.is_operator() {
        return Err(Error::access_denied(said(no_authority())));
    }
    let lock = ctx.governance.lock().await?;
    let (namespace, name, hex) = match which {
        SiteKeyName::TwoStep => (
            two_step::KEY_NAMESPACE,
            two_step::KEY_NAME,
            corlith_auth::TwoStepKey::generate().to_hex(),
        ),
        SiteKeyName::ApiToken => (
            api_tokens::KEY_NAMESPACE,
            api_tokens::KEY_NAME,
            corlith_api::token::TokenKey::generate().to_hex(),
        ),
        SiteKeyName::ListingContinuation => (
            crate::listings::KEY_NAMESPACE,
            crate::listings::KEY_NAME,
            corlith_auth::SealingKey::generate().to_hex(),
        ),
        SiteKeyName::PluginSecrets => (
            crate::plugin_secrets::KEY_NAMESPACE,
            crate::plugin_secrets::KEY_NAME,
            corlith_auth::SealingKey::generate().to_hex(),
        ),
    };
    let enrolled = match which {
        SiteKeyName::TwoStep => lock.users.two_step_accounts().await?,
        _ => Vec::new(),
    };
    let affected = match which {
        SiteKeyName::TwoStep => lock.users.remove_all_two_step(&lock.witness()).await?,
        SiteKeyName::ApiToken => api_tokens::revoke_all(&lock).await?,
        SiteKeyName::ListingContinuation => 0,
        SiteKeyName::PluginSecrets => {
            let config = ctx.config.on(lock.db());
            let mut removed = 0;
            for (name, value) in config.list("plugin").await? {
                if crate::plugin_secrets::is_sealed(&value) {
                    config.delete(&name).await?;
                    removed += 1;
                }
            }
            removed
        }
    };
    ctx.kv
        .on(lock.db())
        .namespace(Identifier::new(namespace)?)
        .set(name, &Value::String(hex))
        .await?;
    lock.record(
        actor,
        SITE_KEY_RESET,
        Target::of("site_key", which.as_str()),
        json!({ "key": which.as_str(), "affected": affected }),
    )
    .await?;
    lock.release().await?;
    Ok((affected, enrolled))
}

/// Take every key the site keeps for itself out of its database, with all that the old ones
/// protect, so that the next start makes new ones: a site restored from another one's backup, as
/// a preview is, signs and seals nothing the other site would believe. The operator's; audited.
pub async fn forget_site_keys(ctx: &AppContext, actor: &Actor) -> Result<()> {
    require_step_up(actor)?;
    if !actor.is_operator() {
        return Err(Error::access_denied(said(no_authority())));
    }
    for which in [
        SiteKeyName::TwoStep,
        SiteKeyName::ApiToken,
        SiteKeyName::ListingContinuation,
        SiteKeyName::PluginSecrets,
    ] {
        // The site these accounts are told of is the one this one is a copy of.
        replace_site_key(ctx, actor, which).await?;
    }
    let lock = ctx.governance.lock().await?;
    let store = ctx.kv.on(lock.db());
    for (namespace, only) in crate::state::SITE_KEYS {
        let namespace = Identifier::new(*namespace)?;
        match only {
            Some(name) => {
                store.namespace(namespace).delete(name).await?;
            }
            None => {
                store.delete_namespace(&namespace).await?;
            }
        }
    }
    lock.record(
        actor,
        SITE_KEY_RESET,
        Target::of("site_key", "every"),
        json!({ "key": "every" }),
    )
    .await?;
    lock.release().await
}

/// Take the mark of a preview off the database of `ctx`, which from now on is this site's own: no
/// preview is deleted with it ([`crate::preview`]). Which preview it was; a conflict when the
/// database is none's. The operator's; audited.
pub async fn adopt_preview(ctx: &AppContext, actor: &Actor) -> Result<Uuid> {
    require_step_up(actor)?;
    crate::preview::operator_only(actor)?;
    let lock = ctx.governance.lock().await?;
    let Some(preview) = crate::preview::marked_in(&lock.db()).await? else {
        return Err(Error::conflict("this site's database is not a preview's"));
    };
    crate::preview::unmark_in(&lock.db()).await?;
    let target = Target::of("preview", preview.to_string());
    lock.record(actor, actions::PREVIEW_ADOPT, target, json!({}))
        .await?;
    lock.release().await?;
    Ok(preview)
}

/// Hash `password` before the gate's lock is taken (fifth review V5), for an actor that could
/// use it: one without authority, or a password that fails the policy, gets `None` and the
/// change reports its error under the lock as before (the hash is then made there, if at all).
async fn prepare_password(
    ctx: &AppContext,
    actor: &Actor,
    password: &str,
    username: &str,
    email: &str,
) -> Option<corlith_auth::PreparedPassword> {
    if password.is_empty() || actor.is_powerless() {
        return None;
    }
    if !matches!(
        authority_now(ctx, actor).await,
        Ok(Authority::Full | Authority::Limited(_))
    ) {
        return None;
    }
    corlith_auth::validate_password(password, username, email)
        .into_result()
        .ok()?;
    ctx.users.prepare_password(password).await.ok()
}

/// Run the job operation `operation` as `actor`, audited as `action` on the job `target`
/// (fifth review V11). The audit record of the attempt is written **first**, in its own gate
/// transaction, with `permission` checked under the lock (an actor without it is refused and
/// nothing runs); then the operation runs (it commits on its own: the gate's transaction must
/// not wait for another connection to the same database); then the result is recorded
/// (`outcome` summarises a success; a failure is recorded as such). So an operation that
/// happened always has a record, whatever happens to the actor's permission or the process
/// meanwhile. The records carry `phase`: `attempted`, then `completed` or `failed`.
pub async fn run_job_action<T, F, Fut>(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    target: &str,
    intent: Value,
    operation: F,
    outcome: impl FnOnce(&T) -> Value,
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    run_action(
        ctx,
        actor,
        JOBS_ADMINISTER,
        action,
        Target::job(target),
        intent,
        operation,
        outcome,
    )
    .await
}

/// What [`run_action`] checks under the gate's lock — that `actor` holds `permission` — read
/// now, without the lock and without recording anything: for a tool's dry run, which must
/// refuse what the operation would refuse and change nothing (ARCHITECTURE "Tools").
pub async fn require_now(ctx: &AppContext, actor: &Actor, permission: &str) -> Result<()> {
    if actor.is_powerless() {
        return Err(Error::access_denied(said(no_authority())));
    }
    match authority_now(ctx, actor).await? {
        Authority::Nothing => Err(Error::access_denied(said(no_authority()))),
        Authority::Limited(held) if !held.contains(permission) => {
            Err(Error::access_denied(said(needs_permission(permission))))
        }
        _ => Ok(()),
    }
}

/// [`run_job_action`] for the cache.
pub async fn run_cache_action<T, F, Fut>(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    target: &str,
    intent: Value,
    operation: F,
    outcome: impl FnOnce(&T) -> Value,
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    run_action(
        ctx,
        actor,
        CACHE_ADMINISTER,
        action,
        Target::cache(target),
        intent,
        operation,
        outcome,
    )
    .await
}

/// [`run_job_action`] for outbound mail: audited as `action` on the address `target`,
/// gated by `mail.administer`.
pub async fn run_mail_action<T, F, Fut>(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    target: &str,
    intent: Value,
    operation: F,
    outcome: impl FnOnce(&T) -> Value,
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    run_action(
        ctx,
        actor,
        MAIL_ADMINISTER,
        action,
        Target::mail(target),
        intent,
        operation,
        outcome,
    )
    .await
}

/// [`run_job_action`] for an operation on one account that is not an authority change (a
/// resent sign-up link): audited as `action` on `user`, gated by `user.administer`.
pub async fn run_user_action<T, F, Fut>(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    user: &User,
    intent: Value,
    operation: F,
    outcome: impl FnOnce(&T) -> Value,
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    run_action(
        ctx,
        actor,
        USER_ADMINISTER,
        action,
        Target::user(user),
        intent,
        operation,
        outcome,
    )
    .await
}

/// A change to someone else's account that is not authority itself (its account card,
/// `crate::cards`), held to the rules of people changes: the acting session's step-up
/// ([`require_step_up`]), `user.administer`, and the takeover rule (a limited actor changes
/// only accounts whose every role it covers). Checked under the lock and audited as `action`
/// on `account`, before ("attempted") and after ("completed" or "failed") `operation`, which
/// runs outside the lock (an entity write cannot join the gate's transaction). The checks
/// run again under the lock after it: if the authority changed meanwhile (the actor lost
/// `user.administer`, or the account gained a role the actor does not cover), the record
/// says so (`authority_changed`) and the caller gets the refusal, though the change was
/// written (eighteenth review J8).
pub async fn run_account_action<T, F, Fut>(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    account: Uuid,
    intent: Value,
    operation: F,
    outcome: impl FnOnce(&T) -> Value,
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    let target = lock.users.get(account).await?;
    lock.require(actor, USER_ADMINISTER).await?;
    let plan = Plan::current(&lock).await?;
    let authority = authority(&lock, &plan, actor).await?;
    guard_account(&lock, &plan, &authority, actor, target.id).await?;
    lock.record(
        actor,
        action,
        Target::user(&target),
        phased("attempted", &intent, None),
    )
    .await?;
    lock.release().await?;
    let done = operation().await;
    let lock = ctx.governance.lock().await?;
    let still = async {
        let target = lock.users.get(account).await?;
        lock.require(actor, USER_ADMINISTER).await?;
        let plan = Plan::current(&lock).await?;
        let now = self::authority(&lock, &plan, actor).await?;
        guard_account(&lock, &plan, &now, actor, target.id).await
    }
    .await;
    let (done, summary) = match (done, still) {
        (Ok(value), Err(refused)) => {
            let mut outcome = outcome(&value);
            if let Value::Object(map) = &mut outcome {
                map.insert("authority_changed".to_owned(), Value::Bool(true));
            }
            (Err(refused), phased("completed", &intent, Some(outcome)))
        }
        (Err(error), _) => {
            record_failure(&lock, actor, action, Target::user(&target), &intent, &error).await?;
            lock.release().await?;
            return Err(error);
        }
        (Ok(value), Ok(())) => {
            let summary = phased("completed", &intent, Some(outcome(&value)));
            (Ok(value), summary)
        }
    };
    lock.record(actor, action, Target::user(&target), summary)
        .await?;
    lock.release().await?;
    done
}

/// [`run_job_action`] for files and media (`crate::media`): audited as `action` on the file
/// `target`, gated by `permission` (`media.upload` or `media.administer`) under the lock.
#[allow(clippy::too_many_arguments)]
pub async fn run_media_action<T, F, Fut>(
    ctx: &AppContext,
    actor: &Actor,
    permission: &str,
    action: AuditAction,
    target: &str,
    intent: Value,
    operation: F,
    outcome: impl FnOnce(&T) -> Value,
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    run_action(
        ctx,
        actor,
        permission,
        action,
        Target::file(target),
        intent,
        operation,
        outcome,
    )
    .await
}

/// [`run_job_action`] for what plugins keep about a person ([`crate::plugin_records`]): audited
/// as `action`, without whose it is, behind the session's step-up and `user.administer`.
pub(crate) async fn run_personal_action<T, F, Fut>(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    intent: Value,
    operation: F,
    outcome: impl FnOnce(&T) -> Value,
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    require_step_up(actor)?;
    run_action(
        ctx,
        actor,
        USER_ADMINISTER,
        action,
        Target::of("personal_data", "records"),
        intent,
        operation,
        outcome,
    )
    .await
}

/// Record `action` on the whole site ([`crate::backup::record`]), as `actor`.
pub(crate) async fn record_backup(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    detail: Value,
) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    lock.record(actor, action, Target::of("backup", "site"), detail)
        .await?;
    lock.release().await
}

/// Record a backup the site made by itself ([`crate::backup::schedule`]), as the site. It is no
/// authority change, so no cached page is forgotten for it.
pub(crate) async fn record_scheduled_backup(ctx: &AppContext, detail: Value) -> Result<()> {
    let lock = ctx.governance.lock_for_records().await?;
    let site = Target::of("backup", "site");
    match lock
        .record(&Actor::system(), actions::BACKUP_CREATE, site, detail)
        .await
    {
        Ok(()) => lock.release().await,
        Err(error) => Err(lock.abandon(error).await),
    }
}

/// Record a phase of bringing changes from preview `preview` to this site, as `actor`, the
/// operator.
pub(crate) async fn record_promotion(
    ctx: &AppContext,
    actor: &Actor,
    preview: Uuid,
    detail: Value,
) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    let target = Target::of("preview", preview.to_string());
    lock.record(actor, actions::PREVIEW_PROMOTE, target, detail)
        .await?;
    lock.release().await
}

/// Record one later stage of a file's audited operation, phase `phase` (the completion of an
/// erasure, once its stored objects are confirmed gone: thirty-third review Z2), as `actor`.
/// No permission is asked: the operation was gated and audited when it was asked for.
pub(crate) async fn record_media_phase(
    ctx: &AppContext,
    actor: &Actor,
    action: AuditAction,
    target: &str,
    phase: &str,
    detail: Value,
) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    lock.record(
        actor,
        action,
        Target::file(target),
        phased(phase, &detail, None),
    )
    .await?;
    lock.release().await
}

#[allow(clippy::too_many_arguments)]
async fn run_action<T, F, Fut>(
    ctx: &AppContext,
    actor: &Actor,
    permission: &str,
    action: AuditAction,
    target: Target,
    intent: Value,
    operation: F,
    outcome: impl FnOnce(&T) -> Value,
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let lock = ctx.governance.lock().await?;
    lock.require(actor, permission).await?;
    lock.record(
        actor,
        action,
        target.clone(),
        phased("attempted", &intent, None),
    )
    .await?;
    lock.release().await?;
    // On the heap: this function's own depth is not added to the work's.
    let done = Box::pin(operation()).await;
    // The operation has happened (or failed): its result is recorded without asking for the
    // permission again, which would leave the record out for an actor who lost it meanwhile.
    let lock = ctx.governance.lock().await?;
    match &done {
        Ok(value) => {
            lock.record(
                actor,
                action,
                target,
                phased("completed", &intent, Some(outcome(value))),
            )
            .await?;
        }
        Err(error) => record_failure(&lock, actor, action, target, &intent, error).await?,
    }
    lock.release().await?;
    done
}

/// What a failed operation's record says of `error`: its kind (`not_found`, `validation`, …),
/// never its text, which may carry a value — an address, a field's text, a server's reply —
/// that the action's readers are not shown elsewhere (twenty-ninth review V1). The text is
/// logged (an ordinary refusal at `debug`, anything else at `warn`).
fn failure(error: &Error) -> Value {
    if matches!(error, Error::Validation(_) | Error::NotFound(_)) {
        tracing::debug!(%error, "an audited operation was refused");
    } else {
        tracing::warn!(%error, "an audited operation failed");
    }
    json!({ "error": error.code() })
}

/// Longest error text a [`FAILURE_DETAIL`](audit::actions::FAILURE_DETAIL) record keeps, in
/// characters.
const FAILURE_DETAIL_CHARS: usize = 1000;
/// `audit.failure_detail` records one actor may write per minute in one process (a token
/// bucket: this many at once, refilled over a minute).
pub const FAILURE_DETAILS_PER_MINUTE: u32 = 10;

/// The `audit.failure_detail` records each actor may still write ([`FAILURE_DETAILS_PER_MINUTE`]),
/// timed by the kernel's clock.
#[derive(Debug)]
pub(crate) struct FailureDetails {
    buckets: corlith_api::limits::Buckets<String>,
    clock: Arc<dyn corlith_cache::Clock>,
}

impl FailureDetails {
    fn new(clock: Arc<dyn corlith_cache::Clock>) -> Self {
        Self {
            buckets: corlith_api::limits::Buckets::per_minute(FAILURE_DETAILS_PER_MINUTE),
            clock,
        }
    }

    fn admit(&self, actor: &Actor) -> bool {
        let key = format!("{:?}", actor.kind);
        self.buckets.admit(&key, self.clock.monotonic()).is_ok()
    }
}

/// Record that `action` on `target` failed with `error`: its record names the error's kind
/// ([`failure`]); what an error that is not a refusal said goes to a second record on the same
/// target, `audit.failure_detail`, which only administrators read (thirtieth review W6) — inside
/// the hash chain, for an investigation that cannot rely on process logs, and hidden from the
/// action's own readers, who see that it exists, never its target or text. A refusal writes no
/// detail, the text is redacted, and an actor writes at most [`FAILURE_DETAILS_PER_MINUTE`]
/// (thirty-first review X4; [`failure_detail`]).
async fn record_failure(
    lock: &GovernanceLock,
    actor: &Actor,
    action: AuditAction,
    target: Target,
    intent: &Value,
    error: &Error,
) -> Result<()> {
    lock.record(
        actor,
        action,
        target.clone(),
        phased("failed", intent, Some(failure(error))),
    )
    .await?;
    let Some(detail) = failure_detail(action, error) else {
        return Ok(());
    };
    if !lock.details.admit(actor) {
        tracing::warn!(%error, action = action.name(), "too many failure details from one actor; this one is logged only");
        return Ok(());
    }
    lock.record(actor, audit::actions::FAILURE_DETAIL, target, detail)
        .await
}

/// Whether `error` is a refusal — the operation was asked for what it does not allow, or for
/// what does not exist: its text is the asker's own input or a fixed reason, and the failed
/// record already classifies it, so it gets no `audit.failure_detail` (thirty-first review X4).
pub(crate) fn is_refusal(error: &Error) -> bool {
    matches!(
        error,
        Error::Validation(_)
            | Error::NotFound(_)
            | Error::AccessDenied(_)
            | Error::Unauthenticated
            | Error::Conflict(_)
            | Error::RateLimited { .. }
    )
}

/// The summary of an `audit.failure_detail` record of `action` failing with `error`, or `None`
/// for a refusal ([`is_refusal`]): the action, the error's kind, where its text comes from
/// (`origin`: `plugin` for a package's own words; `unverified` for any other kind, whose text
/// may quote a package, a database value or another system — both hostile until shown
/// otherwise) and the text itself, passed through [`detail_text`].
pub(crate) fn failure_detail(action: AuditAction, error: &Error) -> Option<Value> {
    if is_refusal(error) {
        return None;
    }
    // Thirty-second review Y7: every other kind can carry a package's words too (a manifest
    // quoted in a configuration error, a package's path in a storage error, a hook's reply
    // wrapped in an internal one), so none is vouched for as the server's own.
    let origin = match error {
        Error::Plugin(_) => "plugin",
        _ => "unverified",
    };
    Some(json!({
        "action": action.name(),
        "error": error.code(),
        "origin": origin,
        "text": detail_text(&error.to_string()),
    }))
}

/// Error text made fit for the append-only audit log (thirty-first review X4): the operational
/// events' redaction ([`crate::events::redact`]: control and invisible characters, credentials
/// in URLs and connection strings, named secrets, bearer and basic credentials, long opaque
/// values such as signatures, tokens and key material), then cut to
/// [`FAILURE_DETAIL_CHARS`] characters. The one function every detail goes through.
pub fn detail_text(text: &str) -> String {
    personal_data_hidden(&crate::events::redact(text))
        .chars()
        .take(FAILURE_DETAIL_CHARS)
        .collect()
}

/// `text` without the personal data a database error quotes (thirty-second review Y7): the
/// value of a PostgreSQL key in `Key (column)=(value)`, the entry of a MySQL or MariaDB
/// `Duplicate entry 'value'`, and any e-mail address. The column, the constraint and the
/// error's kind stay.
fn personal_data_hidden(text: &str) -> String {
    // `Failing row contains (…)` (PostgreSQL's detail of a check or not-null violation: the
    // whole row, names and addresses included; thirty-third review Z13), then
    // `Key (email)=(ada@example.org)`: each value, up to the parenthesis that closes it.
    let text = parenthesised_hidden(text, "Failing row contains (");
    quoted_entries_hidden(&parenthesised_hidden(&text, ")=("))
}

/// `text` with what follows each `marker` (which ends with an opening parenthesis), up to the
/// parenthesis that closes it, replaced by `[redacted]`.
fn parenthesised_hidden(text: &str, marker: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(marker) {
        let (head, tail) = rest.split_at(at + marker.len());
        out.push_str(head);
        let mut depth = 1_usize;
        let end = tail
            .char_indices()
            .find(|(_, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .map_or(tail.len(), |(index, _)| index);
        out.push_str("[redacted]");
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// `out` without MySQL's quoted duplicate entries and without e-mail addresses (the rest of
/// [`personal_data_hidden`]).
fn quoted_entries_hidden(out: &str) -> String {
    let mut hidden = String::with_capacity(out.len());
    let mut rest = out;
    // `Duplicate entry 'ada@example.org' for key`: the quoted entry.
    while let Some(at) = rest.to_ascii_lowercase().find("duplicate entry '") {
        let (head, tail) = rest.split_at(at + "duplicate entry '".len());
        hidden.push_str(head);
        let end = tail
            .find("' for key")
            .or_else(|| tail.find('\''))
            .unwrap_or(tail.len());
        hidden.push_str("[redacted]");
        rest = &tail[end..];
    }
    hidden.push_str(rest);
    hidden
        .split(' ')
        .map(|word| {
            let address =
                word.trim_matches(|c: char| !(c.is_alphanumeric() || "@._-+".contains(c)));
            match address.split_once('@') {
                Some((local, domain))
                    if !local.is_empty() && domain.contains('.') && !domain.starts_with('.') =>
                {
                    word.replace(address, "[redacted]")
                }
                _ => word.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// An audit summary: `intent` (and `result`, when there is one) as one object with `phase`.
fn phased(phase: &str, intent: &Value, result: Option<Value>) -> Value {
    let mut summary = serde_json::Map::new();
    summary.insert("phase".to_owned(), json!(phase));
    for part in [Some(intent), result.as_ref()].into_iter().flatten() {
        match part {
            Value::Object(fields) => {
                for (key, value) in fields {
                    summary.insert(key.clone(), value.clone());
                }
            }
            other => {
                summary.insert("detail".to_owned(), other.clone());
            }
        }
    }
    Value::Object(summary)
}

/// Who administers content structure (declared by the admin module).
pub const STRUCTURE_ADMINISTER: &str = "structure.administer";

/// Why `permission` can never be granted to `role`, if it cannot: a restricted permission to
/// `anonymous`, and a permission only trusted roles may hold
/// ([`crate::media::TRUSTED_ROLES_ONLY`]: uploading files) to `anonymous` or `authenticated`.
pub fn grant_refusal(role: &str, permission: &Permission) -> Option<Message> {
    if role == ANONYMOUS_ROLE && permission.restricted {
        return Some(anonymous_restricted());
    }
    let broad = role == ANONYMOUS_ROLE || role == AUTHENTICATED_ROLE;
    (broad && crate::media::TRUSTED_ROLES_ONLY.contains(&permission.id.as_str()))
        .then(|| msg!("kernel-governance-trusted-roles-only"))
}

/// Whether granting `permission` to `role` needs explicit confirmation.
pub fn needs_confirmation(role: &str, permission: &Permission) -> bool {
    role == AUTHENTICATED_ROLE && permission.restricted
}

/// Roles that can be assigned explicitly (not `anonymous` / `authenticated`).
pub fn assignable(roles: &[Role]) -> impl Iterator<Item = &Role> {
    roles
        .iter()
        .filter(|role| role.name != ANONYMOUS_ROLE && role.name != AUTHENTICATED_ROLE)
}

/// Where a change came from, as the audit log records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    /// The admin interface.
    Admin,
    /// The command line.
    Cli,
    /// A configuration import (admin or command line).
    Import,
    /// The installer and startup repairs.
    System,
    /// The self-service account flows (sign-up, confirmation, reset).
    SelfService,
    /// A plugin host call.
    Plugin,
    /// The web API (`/api/v1/…`).
    Api,
    /// The agent interface (`/api/v1/agent`): a tool called by an agent.
    Agent,
    /// Work no request carried, for an account: a task spawned from a request, an event handled
    /// after the change that caused it (thirty-ninth review AF5). The record says no request's
    /// actor was known.
    Unattended,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Cli => "cli",
            Self::Import => "import",
            Self::System => "system",
            Self::SelfService => "self-service",
            Self::Plugin => "plugin",
            Self::Api => "api",
            Self::Agent => "agent",
            Self::Unattended => "unattended",
        }
    }

    /// Every source, for filters.
    /// The source named `name` ([`as_str`](Self::as_str)), if there is one.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.as_str() == name)
    }

    pub const ALL: [Self; 9] = [
        Self::Admin,
        Self::Cli,
        Self::Import,
        Self::System,
        Self::SelfService,
        Self::Plugin,
        Self::Api,
        Self::Agent,
        Self::Unattended,
    ];
}

/// Who is acting (see the module's rules).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ActorKind {
    /// A signed-in user; their authority is read under the lock.
    User(Uuid),
    /// A visitor who is not signed in.
    Anonymous,
    /// The command line: full authority, audited.
    Operator,
    /// The installer and startup repairs: full authority, audited.
    System,
    /// A plugin: never any authority.
    Plugin(Identifier),
    /// Whoever holds a self-service token (or asks for one): no authority beyond the flow.
    TokenHolder,
}

/// How the account acting for a change is present (seventeenth review H3). Stated by whoever
/// builds the actor; an actor that states nothing is held to a session's rule, so a request path
/// that forgets its origin is refused rather than exempt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Bearer {
    /// Not stated: treated as a session that has not stepped up ([`require_step_up`] refuses).
    #[default]
    Unstated,
    /// A signed-in browser session.
    Session,
    /// An API token: it can never step up, so it makes no privileged change.
    Token,
    /// No one is present and nothing can be stolen: a job, a schedule, or code given an
    /// account's authority to act with ([`Actor::unattended`]). Never a request path.
    Unattended,
}

/// Where a request-path change came from, as the audit log records it.
///
/// How the account is present ([`bearer`](Self::bearer)) and whether it stepped up are not
/// fields anyone may state (fortieth review AG3): a session's origin is made from the session
/// itself ([`of_session`](Self::of_session)), where the request's session is read; a token's from
/// the token found ([`of_token`](Self::of_token)); an unattended one only by
/// [`Actor::unattended`]; a step-up only from its proof ([`Actor::with_step_up`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origin {
    /// The client address (behind the trusted proxies), when known.
    pub ip: Option<String>,
    /// A short digest of the session id (never the id itself: it is a credential).
    pub session: Option<String>,
    /// The session's account confirmed it is itself (password, and a code while it has an
    /// authenticator) within [`crate::principal::STEP_UP_WINDOW`], or this request did
    /// ([`Actor::with_step_up`]). Privileged changes through a session need it
    /// ([`require_step_up`]; sixteenth review G4).
    stepped_up: bool,
    /// How the acting account is present.
    bearer: Bearer,
    /// The API token the request was made with, by its id — never its secret — so two
    /// tokens of one account are told apart in the audit log (thirty-seventh review AD6).
    pub token: Option<Uuid>,
    /// The agent that token was made for ([`agents`]): the acting account is its owner's, and
    /// the agent is who acts. Stated only with its token ([`of_agent`](Self::of_agent)).
    agent: Option<Uuid>,
    /// The credential epoch the session was signed in under, for what is to end with it
    /// ([`credentials`]).
    epoch: Option<i64>,
    /// The key that session is stored under, for what is to end with that one session.
    stored_session: Option<String>,
}

impl Origin {
    /// The digest of `session_id` recorded for it: the first 16 hex digits of its SHA-256.
    pub fn session_digest(session_id: &str) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(&Sha256::digest(session_id.as_bytes())[..8])
    }

    /// The origin of a request made through browser session `session` from `ip`: its digest,
    /// and whether its account stepped up within the window (read from the session by the
    /// caller), like the credential epoch it was signed in under, `None` while nobody is. The one
    /// way to state [`Bearer::Session`].
    pub(crate) fn of_session(
        session: &corlith_http::session::Session,
        ip: Option<String>,
        stepped_up: bool,
        epoch: Option<i64>,
    ) -> Self {
        Self {
            ip,
            session: session.id().map(|id| Self::session_digest(&id.to_string())),
            stepped_up,
            bearer: Bearer::Session,
            token: None,
            agent: None,
            // Of a session with nobody in it nothing ends.
            stored_session: epoch.and_then(|_| corlith_http::session::stored_key(session)),
            epoch,
        }
    }

    /// The origin of a request made with API token `token` from `ip` (it never steps up).
    pub(crate) fn of_token(ip: Option<String>, token: Uuid) -> Self {
        Self {
            ip,
            session: None,
            stepped_up: false,
            bearer: Bearer::Token,
            token: Some(token),
            agent: None,
            epoch: None,
            stored_session: None,
        }
    }

    /// The origin of a request from `ip` made with `token`, which was made for `agent`.
    pub(crate) fn of_agent(ip: Option<String>, token: Uuid, agent: Uuid) -> Self {
        Self {
            agent: Some(agent),
            ..Self::of_token(ip, token)
        }
    }

    /// The agent acting, if one is.
    pub fn agent(&self) -> Option<Uuid> {
        self.agent
    }

    /// The origin of a request from `ip` that carries neither a session nor a token: it states
    /// nothing, and is held to a session's rule that has not stepped up.
    pub(crate) fn unstated(ip: Option<String>) -> Self {
        Self {
            ip,
            ..Self::default()
        }
    }

    /// How the acting account is present.
    pub fn bearer(&self) -> Bearer {
        self.bearer
    }

    /// Whether the session's account stepped up within the window, or this request did.
    pub fn stepped_up(&self) -> bool {
        self.stepped_up
    }

    /// The same origin, from client address `ip`.
    #[must_use]
    pub fn with_ip(mut self, ip: impl Into<String>) -> Self {
        self.ip = Some(ip.into());
        self
    }

    /// The same origin, naming session digest `session`.
    #[must_use]
    pub fn with_session(mut self, session: impl Into<String>) -> Self {
        self.session = Some(session.into());
        self
    }

    /// The same origin, naming API token `token`.
    #[must_use]
    pub fn with_token(mut self, token: Uuid) -> Self {
        self.token = Some(token);
        self
    }

    /// The same origin, naming `agent` (`testing` feature only).
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn testing_agent(mut self, agent: Uuid) -> Self {
        self.agent = Some(agent);
        self
    }

    /// The origin of a session signed in under credential epoch `epoch` (`testing` feature only).
    #[cfg(feature = "testing")]
    pub fn testing_session(epoch: i64) -> Self {
        Self {
            bearer: Bearer::Session,
            epoch: Some(epoch),
            ..Self::default()
        }
    }

    /// The same origin, of the session stored under `key` (`testing` feature only).
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn testing_stored_session(mut self, key: impl Into<String>) -> Self {
        self.stored_session = Some(key.into());
        self
    }

    /// An origin stating `bearer`, stepped up or not (`testing` feature only): tests that
    /// stand for each kind of caller.
    #[cfg(feature = "testing")]
    pub fn testing(bearer: Bearer, stepped_up: bool) -> Self {
        Self {
            stepped_up,
            bearer,
            ..Self::default()
        }
    }
}

/// The typed actor every gate entry point requires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    kind: ActorKind,
    source: Source,
    origin: Origin,
    /// The front a change came through when [`source`](Self::source) names the kind of change
    /// instead ([`Source::Import`]): both are recorded (thirty-seventh review AD6).
    front: Option<Source>,
    /// The most this actor may do, whatever its account holds: the permissions of the request
    /// it acts for (a token's scope). Every authority the gate reads for it — under the lock
    /// and outside it — is narrowed to this ([`within`](Self::within); thirty-seventh review
    /// AD1), so no read or write through the gate can reach past the request's scope.
    ceiling: Option<Arc<BTreeSet<String>>>,
    /// What this actor is bound to do ([`bound_to`](Self::bound_to)): a tool's body that does
    /// not declare it changes authority, or that only reads.
    bound: Bound,
    /// The proof that the acting account gave its password in this request, to the gate or to
    /// the page that called it ([`with_password`](Self::with_password)): what a session's change
    /// of credentials needs when it has not stepped up (thirty-eighth review AE5). Only the proof
    /// [`crate::step_up::confirm_password`] makes, for this actor's own account; shared by the
    /// actor's copies and used up by the gate that accepts it (thirty-ninth review AF4).
    password: PasswordSlot,
    /// The witness of one tool call that a password proof admitted ([`Actor::witnessed`];
    /// forty-first review AH5): what the gate accepts in place of the proof for that call's
    /// plan — which only looks — and its commit, which uses it up.
    witness: CallWitness,
    /// The tool this actor acts for, when it is a tool's half ([`for_tool`](Self::for_tool)):
    /// recorded on the revisions it makes.
    tool: Option<&'static str>,
    /// The approval request whose one call this actor makes ([`for_approval`](Self::for_approval)):
    /// named by every audit record and revision of that call.
    approval: Option<Uuid>,
    /// The run of a plan the site assistant drew up whose step this actor carries out
    /// ([`for_assistant_plan`](Self::for_assistant_plan)): named by every audit record of it.
    assistant_plan: Option<Uuid>,
}

/// The witness that a password proof admitted one tool call ([`Actor::witnessed`]): shared by
/// the copies the call's two halves are made from; used once the commit used it; good until the
/// moment of the kernel's monotonic clock it holds — the proof's lifetime from when the call was
/// admitted (forty-second review AI5), never longer.
#[derive(Clone, Default)]
struct CallWitness(Option<Arc<Witness>>);

#[derive(Debug)]
struct Witness {
    used: std::sync::atomic::AtomicBool,
    until: std::time::Duration,
}

impl PartialEq for CallWitness {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            _ => false,
        }
    }
}

impl Eq for CallWitness {}

impl fmt::Debug for CallWitness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_some() {
            "witnessed"
        } else {
            "none"
        })
    }
}

/// Where an actor keeps the proof of its password ([`Actor::with_password`]): one slot shared by
/// the actor's copies, so the proof, used up by the gate that accepts it, is used once.
#[derive(Clone, Default)]
struct PasswordSlot(Option<Arc<std::sync::Mutex<Option<crate::step_up::PasswordConfirmed>>>>);

impl PasswordSlot {
    /// Whether a proof is in the slot, unused (nothing is taken).
    fn holds(&self) -> bool {
        self.0.as_ref().is_some_and(|slot| {
            slot.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_some()
        })
    }

    /// The proof, taken out: `None` if there was none or it was used.
    fn take(&self) -> Option<crate::step_up::PasswordConfirmed> {
        self.0.as_ref().and_then(|slot| {
            slot.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        })
    }
}

impl PartialEq for PasswordSlot {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            _ => false,
        }
    }
}

impl Eq for PasswordSlot {}

impl fmt::Debug for PasswordSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_some() { "given" } else { "none" })
    }
}

/// What an actor may not do because of what it acts for (a tool's definition): checked by the
/// gate itself, so a definition that understates its body is refused rather than believed
/// (thirty-seventh review AD8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Bound {
    /// It may not change authority: every step-up gate refuses it.
    no_authority: bool,
    /// It may not write: the gate records nothing for it, so no change through the gate commits.
    read_only: bool,
}

impl Actor {
    /// A signed-in user acting through the admin interface. Its origin is unstated until
    /// [`from_origin`](Self::from_origin) gives it one, and [`require_step_up`] treats it as a
    /// session that has not stepped up: a request path uses `Principal::actor`, and code with no
    /// one present says so with [`unattended`](Self::unattended).
    pub fn user(id: Uuid) -> Self {
        Self {
            kind: ActorKind::User(id),
            source: Source::Admin,
            origin: Origin::default(),
            front: None,
            ceiling: None,
            bound: Bound::default(),
            password: PasswordSlot::default(),
            witness: CallWitness::default(),
            tool: None,
            approval: None,
            assistant_plan: None,
        }
    }

    /// Account `id`'s authority used by code with no one present: a job, a schedule, a fixture.
    /// It needs no step-up (there is no session to steal) and must never be built on a request
    /// path, whose actor is the request's principal with its origin (`Principal::actor`).
    pub fn unattended(id: Uuid) -> Self {
        Self::user(id).from_origin(Origin {
            bearer: Bearer::Unattended,
            ..Origin::default()
        })
    }

    /// The actor of a request: `principal` as the request resolved it, from `origin`, recorded
    /// as coming through `source`. **The one constructor of a request's actor** (thirty-eighth
    /// review AE6): a token's — the web API's caller, a tool's invoker — carries its token's id
    /// in `origin` and is narrowed to the token's scope ([`within`](Self::within): the
    /// principal's permissions, which the API resolved within the scope), so every change it
    /// makes is recorded with the token and none reaches past the scope. A session's actor is
    /// its account's.
    pub fn for_request(
        principal: &corlith_auth::Principal,
        origin: Origin,
        source: Source,
    ) -> Self {
        let token = origin.bearer() == Bearer::Token;
        let actor = Self::principal(principal).via(source).from_origin(origin);
        if token {
            actor.within(&principal.permissions)
        } else {
            actor
        }
    }

    /// Account `id`'s actor for work no request carries — a task spawned from one, an event
    /// handled after the change that caused it — when no actor was handed to it (thirty-ninth
    /// review AF5): recorded with the source [`Source::Unattended`], so the audit log shows that
    /// no request's actor was known; held to `permissions` (what the principal it acts for
    /// holds: a token's scope included); and bound never to change authority, so every step-up
    /// gate refuses it. It records what happened; it is never the account's whole authority.
    pub(crate) fn detached(id: Uuid, permissions: &BTreeSet<String>) -> Self {
        Self::unattended(id)
            .via(Source::Unattended)
            .within(permissions)
            .bound_to(false, true)
    }

    /// `principal`, whom no request carries, asked only what it may see: bound to reading here
    /// where it is made, so that the gate and every content write refuse it whatever it is
    /// handed to.
    pub(crate) fn only_reading(principal: &corlith_auth::Principal) -> Self {
        Self::for_request(principal, Origin::unstated(None), Source::Unattended)
            .bound_to(false, false)
    }

    /// The request's principal, with no origin (anonymous visitors have no authority). A request
    /// path uses [`for_request`](Self::for_request); this is for code acting for a principal
    /// outside one, and for the gate's own tests.
    pub fn principal(principal: &corlith_auth::Principal) -> Self {
        match principal.user_id() {
            Some(id) => Self::user(id),
            None => Self {
                kind: ActorKind::Anonymous,
                source: Source::Admin,
                origin: Origin::default(),
                front: None,
                ceiling: None,
                bound: Bound::default(),
                password: PasswordSlot::default(),
                witness: CallWitness::default(),
                tool: None,
                approval: None,
                assistant_plan: None,
            },
        }
    }

    /// The command-line operator: full authority, audited. Only the holder of the process's
    /// operator key makes one (thirty-eighth review AE9): the `corlith` binary, which claims it
    /// first thing, or a host embedding the kernel, which must claim it itself before anything
    /// else in the process can (ARCHITECTURE "Tools").
    pub fn operator(_key: &crate::tools::OperatorKey) -> Self {
        Self::operator_unchecked()
    }

    /// The operator, for tests (`testing` feature only).
    #[cfg(feature = "testing")]
    pub fn testing_operator() -> Self {
        Self::operator_unchecked()
    }

    fn operator_unchecked() -> Self {
        Self {
            kind: ActorKind::Operator,
            source: Source::Cli,
            origin: Origin::default(),
            front: None,
            ceiling: None,
            bound: Bound::default(),
            password: PasswordSlot::default(),
            witness: CallWitness::default(),
            tool: None,
            approval: None,
            assistant_plan: None,
        }
    }

    /// The system, for tests (`testing` feature only).
    #[cfg(feature = "testing")]
    pub fn testing_system() -> Self {
        Self::system()
    }

    /// The installer and startup repairs: full authority, audited. Private to the kernel
    /// (thirty-eighth review AE4): code outside it — a tool body included — cannot act as the
    /// system.
    pub(crate) fn system() -> Self {
        Self {
            kind: ActorKind::System,
            source: Source::System,
            origin: Origin::default(),
            front: None,
            ceiling: None,
            bound: Bound::default(),
            password: PasswordSlot::default(),
            witness: CallWitness::default(),
            tool: None,
            approval: None,
            assistant_plan: None,
        }
    }

    /// A plugin. Plugins never have authority over accounts, roles or permissions.
    pub fn plugin(id: Identifier) -> Self {
        Self {
            kind: ActorKind::Plugin(id),
            source: Source::Plugin,
            origin: Origin::default(),
            front: None,
            ceiling: None,
            bound: Bound::default(),
            password: PasswordSlot::default(),
            witness: CallWitness::default(),
            tool: None,
            approval: None,
            assistant_plan: None,
        }
    }

    /// Whoever uses a self-service flow.
    pub fn token_holder() -> Self {
        Self {
            kind: ActorKind::TokenHolder,
            source: Source::SelfService,
            origin: Origin::default(),
            front: None,
            ceiling: None,
            bound: Bound::default(),
            password: PasswordSlot::default(),
            witness: CallWitness::default(),
            tool: None,
            approval: None,
            assistant_plan: None,
        }
    }

    /// The same actor, recorded as acting from `origin` (a request's client and session).
    #[must_use]
    pub fn from_origin(mut self, origin: Origin) -> Self {
        self.origin = origin;
        self
    }

    /// Where this actor's request came from.
    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// The same actor, having passed its step-up in this request (`proof` is made only by
    /// [`two_step::step_up`]).
    #[must_use]
    pub fn with_step_up(mut self, _proof: two_step::SteppedUp) -> Self {
        self.origin.stepped_up = true;
        self
    }

    /// The same actor, its account having given its password in this request (`proof` is made
    /// only by [`crate::step_up::confirm_password`] when the password is right): what tells the
    /// gate that the page calling it took the password just now (thirty-eighth review AE5).
    /// Refused for a proof of another account's password (thirty-ninth review AF4): a session
    /// shows the gate only its own account's password.
    /// Refused too for an actor narrowed to less than its account (forty-first review AH5): a
    /// token's scope is never given its owner's password, whoever calls this.
    pub fn with_password(mut self, proof: crate::step_up::PasswordConfirmed) -> Result<Self> {
        if self.is_narrowed() || self.user_id() != Some(proof.account()) {
            return Err(Error::invalid(STEP_UP_FIELD, step_up_needed()));
        }
        self.password = PasswordSlot(Some(Arc::new(std::sync::Mutex::new(Some(proof)))));
        Ok(self)
    }

    /// Whether this actor carries a password proof not yet used (nothing is taken).
    pub(crate) fn holds_password(&self) -> bool {
        self.password.holds()
    }

    /// The same actor as the witness of one tool call that its password proof admitted
    /// (forty-first review AH5; made only by [`two_step::admit_call`], once the gate accepted
    /// the proof): no proof of its own any more, and a witness the call's two halves share. The
    /// plan's actor (bound to reading) is admitted by it without using it; the commit's uses it
    /// up, so nothing after the call — a second commit, another copy — is admitted by it.
    fn witnessed(&self, now: std::time::Duration) -> Self {
        Self {
            password: PasswordSlot::default(),
            witness: CallWitness(Some(Arc::new(Witness {
                used: std::sync::atomic::AtomicBool::new(false),
                until: now.saturating_add(crate::step_up::PROOF_LIFETIME),
            }))),
            ..self.clone()
        }
    }

    /// Whether the acting account gave its password in this request
    /// ([`with_password`](Self::with_password)), its proof still good at `now` (a reading of the
    /// kernel's monotonic clock). The proof is used up: asked again, the answer is no. Within a
    /// tool call the proof admitted ([`witnessed`](Self::witnessed)), the call's witness answers:
    /// yes for its plan while unused, yes once for its commit.
    pub(crate) fn use_password(&self, now: std::time::Duration) -> bool {
        use std::sync::atomic::Ordering;
        if let Some(witness) = &self.witness.0 {
            if now > witness.until {
                return false;
            }
            return if self.bound.read_only {
                !witness.used.load(Ordering::SeqCst)
            } else {
                !witness.used.swap(true, Ordering::SeqCst)
            };
        }
        self.password
            .take()
            .is_some_and(|proof| self.user_id() == Some(proof.account()) && proof.fresh_at(now))
    }

    /// Whether this actor stands for the whole of account `account`: it is that account's, and
    /// no ceiling narrows it (thirty-eighth review AE2). **Every rule that exempts or trusts
    /// "self" asks this** — an actor narrowed to a token's scope holds less than its account,
    /// so it is never treated as its owner: it does not pass the takeover rule's self
    /// exemption, change its owner's credentials or two-step settings, or mint a credential
    /// wider than itself. Rules that refuse a change to oneself (blocking, deleting or
    /// demoting oneself) ask [`user_id`](Self::user_id) instead, so a narrowed actor meets them
    /// too.
    pub fn is_unnarrowed_self(&self, account: Uuid) -> bool {
        self.ceiling.is_none() && self.origin.agent.is_none() && self.user_id() == Some(account)
    }

    /// Whether a ceiling narrows this actor ([`within`](Self::within)).
    pub(crate) fn is_narrowed(&self) -> bool {
        self.ceiling.is_some()
    }

    /// `principal` — this actor's account as the access service resolves it — held to what this
    /// actor may do: for a narrowed actor, its permissions within the ceiling and never the
    /// administrator flag (a token's principal never carries it), so a check of what the actor
    /// may see is made against its scope, not its owner's whole view (thirty-ninth review AF7).
    pub(crate) fn narrowed_principal(
        &self,
        mut principal: corlith_auth::Principal,
    ) -> corlith_auth::Principal {
        if let Some(ceiling) = &self.ceiling {
            let held = if principal.is_admin {
                ceiling.as_ref().clone()
            } else {
                principal
                    .permissions
                    .intersection(ceiling)
                    .cloned()
                    .collect()
            };
            principal.permissions = held;
            principal.is_admin = false;
        }
        principal
    }

    /// Whether the actor has no authority at all whatever it holds (a plugin, a visitor, a
    /// token holder).
    pub(crate) fn is_powerless(&self) -> bool {
        matches!(
            self.kind,
            ActorKind::Anonymous | ActorKind::Plugin(_) | ActorKind::TokenHolder
        )
    }

    /// The same actor, recorded as acting through `source` (e.g. [`Source::Import`]). Made an
    /// import, it keeps the front it came through as well ([`front`](Self::front)).
    #[must_use]
    pub fn via(mut self, source: Source) -> Self {
        if source == Source::Import && self.source != Source::Import {
            self.front = Some(self.source);
        }
        self.source = source;
        self
    }

    /// The front a change of this actor came through, when its source names the kind of
    /// change ([`Source::Import`]).
    pub fn front(&self) -> Option<Source> {
        self.front
    }

    /// The same actor, never able to do more than `permissions` — whatever its account holds,
    /// now or when the gate reads it under its lock (thirty-seventh review AD1). Narrowed again
    /// it keeps what both allow.
    #[must_use]
    pub fn within(mut self, permissions: &BTreeSet<String>) -> Self {
        let ceiling = match self.ceiling.take() {
            Some(held) => held.intersection(permissions).cloned().collect(),
            None => permissions.clone(),
        };
        self.ceiling = Some(Arc::new(ceiling));
        self
    }

    /// The same actor, bound to what it acts for: unable to change authority unless
    /// `changes_authority`, unable to write anything through the gate unless `writes`
    /// (thirty-seventh review AD8: a tool's body is bound to its definition). Bound again it
    /// keeps both restrictions.
    #[must_use]
    pub fn bound_to(mut self, changes_authority: bool, writes: bool) -> Self {
        self.bound.no_authority |= !changes_authority;
        self.bound.read_only |= !writes;
        self
    }

    /// The same actor, acting for tool `name` (the executor's binding: `tools::Invoker::bound`):
    /// what a revision it makes records as its tool.
    #[must_use]
    pub fn for_tool(mut self, name: &'static str) -> Self {
        self.tool = Some(name);
        self
    }

    /// The same actor, making the one call that request `id` of the approval inbox asked for:
    /// what the call records names the request, so that who asked and what was done stay tied
    /// when the request itself is long deleted (seventy-fifth review BP7).
    #[must_use]
    pub(crate) fn for_approval(mut self, id: Uuid) -> Self {
        self.approval = Some(id);
        self
    }

    /// The same actor, carrying out the steps of plan run `id` of the site assistant
    /// ([`crate::site_assistant`]): the person acts, with their own rights, and what is recorded
    /// says beside them that a model drew the plan up.
    #[must_use]
    pub(crate) fn for_assistant_plan(mut self, id: Uuid) -> Self {
        self.assistant_plan = Some(id);
        self
    }

    /// The site assistant's plan this actor carries out, if it does.
    pub(crate) fn assistant_plan(&self) -> Option<Uuid> {
        self.assistant_plan
    }

    /// The approval request this actor's call was asked for in, if it was.
    pub(crate) fn approval(&self) -> Option<Uuid> {
        self.approval
    }

    /// Who this actor is, as a revision records it (forty-first review, content tools,
    /// condition 1): its kind — an operator, the system or a plugin has no account, so the
    /// account alone records "nobody" —, its API token, the front it came through, its source
    /// and the tool it acts for. Made from the actor alone, never from a save's input.
    pub fn attribution(&self) -> corlith_entity::Attribution {
        let kind = match self.kind {
            _ if self.origin.agent.is_some() => "agent",
            ActorKind::User(_) if self.origin.bearer == Bearer::Unattended => "unattended",
            ActorKind::User(_) => "account",
            ActorKind::Anonymous => "visitor",
            ActorKind::Operator => "operator",
            ActorKind::System => "system",
            ActorKind::Plugin(_) => "plugin",
            ActorKind::TokenHolder => "self_service",
        };
        let front = |source: Source| match source {
            Source::Cli => Some("cli"),
            Source::Api => Some("api"),
            Source::Agent => Some("agent"),
            Source::Admin => Some("admin"),
            _ => None,
        };
        corlith_entity::Attribution {
            kind: kind.to_owned(),
            agent: self.origin.agent,
            token: self.origin.token,
            front: self
                .front
                .and_then(front)
                .or_else(|| front(self.source))
                .map(str::to_owned),
            source: self.source.as_str().to_owned(),
            tool: self.tool.map(str::to_owned),
            approval: self.approval,
        }
    }

    /// `authority` narrowed to this actor's [`ceiling`](Self::within).
    fn narrowed(&self, authority: Authority) -> Authority {
        match (&self.ceiling, authority) {
            (None, authority) | (Some(_), authority @ Authority::Nothing) => authority,
            (Some(ceiling), Authority::Full) => Authority::Limited(ceiling.as_ref().clone()),
            (Some(ceiling), Authority::Limited(held)) => {
                Authority::Limited(held.intersection(ceiling).cloned().collect())
            }
        }
    }

    /// Refuse an actor bound not to change authority (a tool that does not declare it): the
    /// first thing every step-up gate checks, before any exemption.
    pub(crate) fn refuse_unbound_authority(&self) -> Result<()> {
        if self.bound.no_authority {
            Err(Error::access_denied(said(msg!(
                "kernel-governance-not-an-authority-tool"
            ))))
        } else {
            Ok(())
        }
    }

    /// Refuse a write by an actor bound to read only.
    pub(crate) fn refuse_read_only(&self) -> Result<()> {
        if self.bound.read_only {
            Err(Error::access_denied(said(msg!(
                "kernel-governance-read-only-tool"
            ))))
        } else {
            Ok(())
        }
    }

    pub fn source(&self) -> Source {
        self.source
    }

    /// The signed-in user acting, if any.
    pub fn user_id(&self) -> Option<Uuid> {
        match self.kind {
            ActorKind::User(id) => Some(id),
            _ => None,
        }
    }

    /// The same actor, to record with only (forty-first review AH6, forty-second review AI6): its
    /// origin without the step-up, no password proof and no tool call's witness, and bound never
    /// to change authority — so a copy handed to a service that records cannot pass a step-up
    /// gate in the request's place, whoever it is: an operator, the system or an unattended
    /// account (exempt from the step-up by what they are) are refused by every gate first.
    fn for_record(&self) -> Self {
        let mut recorded = self.clone();
        recorded.origin.stepped_up = false;
        recorded.password = PasswordSlot::default();
        recorded.witness = CallWitness::default();
        recorded.bound.no_authority = true;
        recorded
    }

    /// Whether this is the command-line operator.
    pub fn is_operator(&self) -> bool {
        self.kind == ActorKind::Operator
    }

    /// Whether this actor has full authority without reading anything (operator, system).
    pub fn is_unlimited(&self) -> bool {
        matches!(self.kind, ActorKind::Operator | ActorKind::System)
    }
}

/// Who made a change, as written down with it for a record made later (forty-second review
/// AI3: the content records wait in the change's own transaction and reach the audit log after
/// it): the columns an audit record names of its actor, and nothing it could act with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Recorded {
    /// `user`, `anonymous`, `operator`, `system`, `plugin` or `token`.
    pub kind: String,
    /// The account's or the plugin's id.
    #[serde(default)]
    pub id: Option<String>,
    /// An account's authority with no one present.
    #[serde(default)]
    pub unattended: bool,
    pub source: String,
    #[serde(default)]
    pub front: Option<String>,
    #[serde(default)]
    pub token: Option<Uuid>,
    /// The agent that acted, with the account above as its owner's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Uuid>,
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    /// The approval request the change was asked for in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Uuid>,
    /// The site assistant's plan the change was a step of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_plan: Option<Uuid>,
}

impl Recorded {
    /// A change no code said who made (no recorder in scope): recorded as the system's, from
    /// work no request carried (`unattended`), so the audit log says so.
    pub(crate) fn unknown() -> Self {
        Actor::system().via(Source::Unattended).recorded()
    }

    /// Who an entity's revision says made it ([`Actor::attribution`] as stored, with its
    /// account): what a record of that revision names.
    pub(crate) fn of_revision(
        attribution: &corlith_entity::Attribution,
        account: Option<Uuid>,
    ) -> Self {
        let (kind, id) = match (attribution.kind.as_str(), account) {
            ("account" | "agent" | "unattended", Some(account)) => {
                ("user", Some(account.to_string()))
            }
            ("operator", _) => ("operator", None),
            ("plugin", _) => ("plugin", None),
            ("visitor", _) => ("anonymous", None),
            ("self_service", _) => ("token", None),
            _ => ("system", None),
        };
        Self {
            kind: kind.to_owned(),
            id,
            unattended: attribution.kind == "unattended",
            source: attribution.source.clone(),
            front: attribution
                .front
                .clone()
                .filter(|front| Some(front.as_str()) != Some(attribution.source.as_str())),
            token: attribution.token,
            agent: attribution.agent,
            ip: None,
            session: None,
            approval: attribution.approval,
            // A revision names the plan in its log.
            assistant_plan: None,
        }
    }
}

impl Actor {
    /// This actor as a record made later names it ([`Recorded`]).
    pub(crate) fn recorded(&self) -> Recorded {
        let (kind, id) = match &self.kind {
            ActorKind::User(id) => ("user", Some(id.to_string())),
            ActorKind::Anonymous => ("anonymous", None),
            ActorKind::Operator => ("operator", None),
            ActorKind::System => ("system", None),
            ActorKind::Plugin(id) => ("plugin", Some(id.to_string())),
            ActorKind::TokenHolder => ("token", None),
        };
        Recorded {
            kind: kind.to_owned(),
            id,
            unattended: self.origin.bearer == Bearer::Unattended,
            source: self.source.as_str().to_owned(),
            front: self.front.map(|front| front.as_str().to_owned()),
            token: self.origin.token,
            agent: self.origin.agent,
            ip: self.origin.ip.clone(),
            session: self.origin.session.clone(),
            approval: self.approval,
            assistant_plan: self.assistant_plan,
        }
    }

    /// The actor `recorded` names, to write its record with and nothing else: bound never to
    /// change authority, its origin without a step-up.
    pub(crate) fn from_recorded(recorded: &Recorded) -> Self {
        let kind = match recorded.kind.as_str() {
            "user" => recorded
                .id
                .as_deref()
                .and_then(|id| Uuid::try_parse(id).ok())
                .map_or(ActorKind::System, ActorKind::User),
            "anonymous" => ActorKind::Anonymous,
            "operator" => ActorKind::Operator,
            // A plugin is named only by its own id: a revision's attribution carries none, so a
            // plugin's publication is recorded as the system's, through the source `plugin` —
            // never as a made-up plugin a real one could be called (forty-third review AJ17).
            "plugin" => recorded
                .id
                .as_deref()
                .and_then(|id| Identifier::new(id).ok())
                .map_or(ActorKind::System, ActorKind::Plugin),
            "token" => ActorKind::TokenHolder,
            _ => ActorKind::System,
        };
        let source = Source::named(&recorded.source).unwrap_or(Source::System);
        let mut actor = Self {
            kind,
            source,
            origin: Origin {
                ip: recorded.ip.clone(),
                session: recorded.session.clone(),
                stepped_up: false,
                bearer: if recorded.unattended {
                    Bearer::Unattended
                } else {
                    Bearer::Unstated
                },
                token: recorded.token,
                agent: recorded.agent,
                epoch: None,
                stored_session: None,
            },
            front: recorded.front.as_deref().and_then(Source::named),
            ceiling: None,
            bound: Bound::default(),
            password: PasswordSlot::default(),
            witness: CallWitness::default(),
            tool: None,
            approval: recorded.approval,
            assistant_plan: recorded.assistant_plan,
        };
        actor.bound.no_authority = true;
        actor
    }
}

tokio::task_local! {
    /// The actor of the request this task serves, and the principal that request resolved
    /// ([`acting_for_request`]).
    static REQUEST_ACTOR: (Actor, corlith_auth::Principal);
}

/// Run `future` — a request's handling, or a tool's half — with `actor` as the actor of the
/// request whose credential resolved `principal` (thirty-eighth review AE6): what
/// [`request_actor`] gives a service that records a change of that principal without being
/// handed an actor.
pub(crate) async fn acting_for_request<F: std::future::Future>(
    actor: Actor,
    principal: &corlith_auth::Principal,
    future: F,
) -> F::Output {
    REQUEST_ACTOR
        .scope((actor, principal.clone()), future)
        .await
}

/// Run `future` as a request of `principal` at the admin interface would, for tests outside the
/// crate (the `testing` feature only): what it saves, that person made.
#[cfg(feature = "testing")]
pub async fn in_a_request_for_tests<F: std::future::Future>(
    principal: &corlith_auth::Principal,
    future: F,
) -> F::Output {
    acting_for_request(Actor::principal(principal), principal, future).await
}

/// The actor **to record** a change `principal` makes with: the actor of the request — or of the
/// tool half — in progress when `principal` is what that request's credential resolved (its
/// origin, its token, its ceiling and, in a tool, its binding to the tool's definition: the
/// executor runs each half in a scope of its bound actor; thirty-ninth review AF5). Matched on
/// the account **and** the credential (forty-first review AH6): the scope's principal must be
/// this one — a token's narrowed principal is not its owner's session's — and a principal with no
/// account matches nothing, so a visitor's change inside the operator's scope (no account either)
/// is never recorded as the operator's. What is handed out records and does not act: the
/// request's step-up, its password proof and a tool call's witness stay with the request's own
/// gate calls ([`Actor::for_record`]). Outside a matching scope — a spawned task, a job, a
/// deferred event — there is **no** fallback to the account's whole authority: an account's
/// change is recorded as [`Actor::detached`] (source `unattended`, held to the principal's
/// permissions, no authority). A visitor who is not signed in is no one, in any scope.
pub(crate) fn request_actor(principal: &corlith_auth::Principal) -> Actor {
    let scoped = principal.user_id().and_then(|id| {
        REQUEST_ACTOR
            .try_with(|(actor, resolved)| {
                (actor.user_id() == Some(id) && resolved == principal).then(|| actor.for_record())
            })
            .ok()
            .flatten()
    });
    match (scoped, principal.user_id()) {
        (Some(actor), _) => actor,
        (None, Some(id)) => Actor::detached(id, &principal.permissions),
        (None, None) => Actor::principal(principal),
    }
}

tokio::task_local! {
    /// Who makes the saves in progress, as the code that holds its actor said
    /// ([`authoring`]), and the principal the saves are made for.
    static AUTHOR: (Actor, corlith_auth::Principal);
}

/// Run `future` — a call of the save pipeline — with `actor` as **the author of the saves it
/// makes for `principal`**: what a revision records of who made it ([`author_of`]). The code that
/// holds the actor hands it over at the call (a tool's write handle hands its bound actor;
/// forty-first review AH6 and the content tools' design: the save pipeline is given who acts,
/// it does not look it up). The operator has no account, so the request's scope
/// ([`request_actor`]), which matches no principal without one, cannot name it.
pub(crate) async fn authoring<F: std::future::Future>(
    actor: &Actor,
    principal: &corlith_auth::Principal,
    future: F,
) -> F::Output {
    AUTHOR
        .scope((actor.for_record(), principal.clone()), future)
        .await
}

/// Who makes the saves in progress, as the code that holds its actor handed it over
/// ([`authoring`]), as a record made later names it: what a change's record names when the
/// change itself carries no actor (an entity transaction's before-commit step).
pub(crate) fn current_author() -> Option<Recorded> {
    AUTHOR.try_with(|(actor, _)| actor.recorded()).ok()
}

/// Who makes a save for `principal`: the author handed over for it ([`authoring`]) when it is
/// for this very principal, else the actor of the request it is part of ([`request_actor`]).
/// Only ever recorded: it holds no step-up, proof or witness.
pub(crate) fn author_of(principal: &corlith_auth::Principal) -> Actor {
    AUTHOR
        .try_with(|(actor, made_for)| (made_for == principal).then(|| actor.clone()))
        .ok()
        .flatten()
        .unwrap_or_else(|| request_actor(principal))
}

impl fmt::Display for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            ActorKind::User(id) => write!(f, "user {id}"),
            ActorKind::Anonymous => f.write_str("anonymous visitor"),
            ActorKind::Operator => f.write_str("command-line operator"),
            ActorKind::System => f.write_str("system"),
            ActorKind::Plugin(id) => write!(f, "plugin {id}"),
            ActorKind::TokenHolder => f.write_str("self-service"),
        }
    }
}

/// The error key of a change that needs the acting account's step-up first.
pub const STEP_UP_FIELD: &str = "step_up";
/// The answer to a privileged change through a session that has not confirmed it is its
/// account recently.
pub const STEP_UP_NEEDED: &str = "Confirm it is you (your password, and a code from your \
                                  authenticator app if you use one) to make this change.";

/// Refuse a privileged change made by an account unless it confirmed it is itself recently: a
/// session alone — a stolen one — creates or deletes no account, changes no account's
/// credentials or roles, confers no authority, runs no new plugin code and rewords nothing the
/// interface says (sixteenth review G4, seventeenth review H3). The command line, the installer
/// and plugins are no account. An account's authority used with no one present is exempt only
/// when stated ([`Actor::unattended`]): an actor whose origin is unstated is refused like a
/// session, and an API token (which cannot step up) is refused. Errors keyed [`STEP_UP_FIELD`].
pub fn require_step_up(actor: &Actor) -> Result<()> {
    actor.refuse_unbound_authority()?;
    let exempt = actor.user_id().is_none()
        || actor.origin.stepped_up
        || actor.origin.bearer == Bearer::Unattended;
    if exempt {
        Ok(())
    } else {
        Err(Error::invalid(STEP_UP_FIELD, step_up_needed()))
    }
}

/// What an actor may do, read under the lock (or, for reads such as an export, now).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Authority {
    Full,
    /// The permissions held (the implicit `authenticated` role included).
    Limited(BTreeSet<String>),
    Nothing,
}

impl Authority {
    /// Whether this authority includes `permission`.
    pub fn holds(&self, permission: &str) -> bool {
        match self {
            Self::Full => true,
            Self::Limited(held) => held.contains(permission),
            Self::Nothing => false,
        }
    }
}

/// The site-wide lock for authority changes. Owns the services it rebinds to the lock's
/// transaction.
#[derive(Debug, Clone)]
pub struct Governance {
    db: Db,
    users: UserService,
    roles: RoleService,
    access: AccessService,
    permissions: Arc<PermissionRegistry>,
    /// The witness mint of the raw layer: made when the application is built, owned here
    /// and never handed out (the user and role services admit only its witnesses).
    mint: Arc<GateMint>,
    local: Arc<tokio::sync::Mutex<()>>,
    committed: Arc<std::sync::OnceLock<CommitHook>>,
    /// Run in every change's transaction with the audit actions it recorded.
    changed: Arc<std::sync::Mutex<Vec<ChangeHook>>>,
    /// Run in the transaction of every change that may take something from somebody.
    taken: Arc<std::sync::OnceLock<TakenHook>>,
    /// The application's cache, invalidated inside every change's transaction.
    cache: Arc<std::sync::OnceLock<corlith_cache::Cache>>,
    /// What this process recorded of self-service requests this hour (eighth review Y9).
    self_service: Arc<std::sync::Mutex<SelfServiceAudit>>,
    /// Re-declares the permissions that stored configuration defines, in the lock's
    /// transaction, every time the lock is taken (ninth review Z6).
    declarations: Arc<std::sync::OnceLock<DeclareHook>>,
    /// How many `audit.failure_detail` records each actor may still write
    /// ([`FAILURE_DETAILS_PER_MINUTE`]; thirty-first review X4).
    details: Arc<FailureDetails>,
    /// The kernel's clock: whose hours the self-service records are counted in.
    clock: Arc<dyn corlith_cache::Clock>,
}

/// What [`Governance::on_lock_declare`] runs: re-declare permissions from the configuration
/// the given (locked) database handle reads.
pub type Declare = Arc<
    dyn Fn(Db) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>>
        + Send
        + Sync,
>;

/// A [`Declare`] callback, shown in debug output by its presence only.
#[derive(Clone)]
struct DeclareHook(Declare);

impl fmt::Debug for DeclareHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeclareHook")
    }
}

/// The self-service request records of one process and hour: how many were written one by one
/// per action, and how many were only counted past [`SELF_SERVICE_AUDIT_PER_HOUR`] (recorded
/// as one summary row when the hour is over, or by the hourly prune, whichever comes first).
/// Per process, and kept in memory: N instances write N times the cap, and the counts of a
/// process that stops before recording them are lost (the pending accounts themselves stay
/// in the accounts table, and their pruning is audited with its count).
#[derive(Debug, Default)]
struct SelfServiceAudit {
    hour: i64,
    written: BTreeMap<&'static str, u64>,
    /// Records written one by one this hour per action and active account (ninth review Z8).
    per_account: BTreeMap<(&'static str, Uuid), u64>,
    counted: BTreeMap<&'static str, u64>,
    /// Up to [`SELF_SERVICE_SUMMARY_IDS`] account ids per action among those only counted.
    samples: BTreeMap<&'static str, Vec<Uuid>>,
}

/// Counts of self-service records not written one by one, by action, the hour they began and
/// some of the accounts they were about.
type Uncounted = (
    i64,
    BTreeMap<&'static str, u64>,
    BTreeMap<&'static str, Vec<Uuid>>,
);

impl SelfServiceAudit {
    /// Count one record of `action` about `user` at `hour`: whether to write it one by one,
    /// and an earlier hour's counts to record first. A record about an *active* account is
    /// written one by one up to [`SELF_SERVICE_AUDIT_PER_ACCOUNT`] per account, action and
    /// hour, whatever else was asked (ninth review Z8: a flood about other addresses cannot
    /// hide a real account's reset link); the per-action cap
    /// [`SELF_SERVICE_AUDIT_PER_HOUR`] applies to the rest (sign-ups and links of accounts
    /// not active yet, which anyone can create).
    fn count(
        &mut self,
        action: &'static str,
        user: Uuid,
        active: bool,
        hour: i64,
    ) -> (bool, Option<Uncounted>) {
        let earlier = if self.hour == hour {
            None
        } else {
            let earlier = self.take();
            self.written.clear();
            self.per_account.clear();
            self.hour = hour;
            earlier
        };
        let (written, cap) = if active {
            (
                self.per_account.entry((action, user)).or_default(),
                SELF_SERVICE_AUDIT_PER_ACCOUNT,
            )
        } else {
            (
                self.written.entry(action).or_default(),
                SELF_SERVICE_AUDIT_PER_HOUR,
            )
        };
        let one_by_one = *written < cap;
        if one_by_one {
            *written += 1;
        }
        if !one_by_one {
            *self.counted.entry(action).or_default() += 1;
            let samples = self.samples.entry(action).or_default();
            if samples.len() < SELF_SERVICE_SUMMARY_IDS && !samples.contains(&user) {
                samples.push(user);
            }
        }
        (one_by_one, earlier)
    }

    /// The counts not recorded yet, if any (they are recorded now).
    fn take(&mut self) -> Option<Uncounted> {
        let counted = std::mem::take(&mut self.counted);
        let samples = std::mem::take(&mut self.samples);
        (!counted.is_empty()).then_some((self.hour, counted, samples))
    }
}

/// A [`Committed`] callback, shown in debug output by its presence only.
#[derive(Clone)]
struct CommitHook(Committed);

impl fmt::Debug for CommitHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CommitHook")
    }
}

/// Called after every committed authority change (the application forgets cached access
/// decisions there, so none outlives a revocation).
pub type Committed = Arc<dyn Fn() + Send + Sync>;

/// Run in a change's own transaction, as [`GovernanceLock::release`] commits it, with the
/// audit actions the change recorded and a handle in that transaction: what follows from a
/// kind of change is recorded with it — nothing is lost to a crash or a failure after the
/// commit (twenty-third review P6). Registered by the kernel only ([`Governance::on_change`]
/// is not public: no module or plugin adds one), before the gate is first used. It runs while
/// the gate is held, so it must only write through the handle it is given. Each of its lock
/// waits is bounded by [`CHANGE_HOOK_LIMIT`] on the database server — a wait past it fails the
/// statement with an ordinary error, the change is rolled back and nothing is left running
/// (twenty-seventh review T2) — and failing fails the change, which may be a revocation; so a
/// callback only *records* what is to follow, with writes that cannot wait on or be refused by
/// anything else (no quota, no shared row, no unique key: twenty-fourth review Q1); the work
/// itself is carried out after the commit (the paths module's follow-ups). The callbacks
/// together are bounded by [`CHANGE_HOOKS_DEADLINE`], looked at between two of them (none is
/// cancelled mid-statement); nothing bounds one statement that is slow without waiting for a
/// lock: a callback is a few plain inserts (twenty-eighth review U5).
pub type Changed = Arc<
    dyn Fn(
            Db,
            Vec<String>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>>
        + Send
        + Sync,
>;

/// How long each lock wait of the [`Changed`] callbacks may last, on the database server.
pub const CHANGE_HOOK_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// How long the [`Changed`] callbacks of one change may take together before the change fails:
/// looked at between two callbacks, never by cancelling one mid-statement (twenty-eighth review
/// U5). A single slow statement is bounded only in its lock waits ([`CHANGE_HOOK_LIMIT`]).
pub const CHANGE_HOOKS_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);

/// [`CHANGE_HOOKS_DEADLINE`], or in a test the deadline its task set
/// ([`tests::HOOKS_DEADLINE`]): what [`GovernanceLock::release`] holds the hooks to.
fn change_hooks_deadline() -> std::time::Duration {
    #[cfg(test)]
    if let Ok(deadline) = tests::HOOKS_DEADLINE.try_with(|deadline| *deadline) {
        return deadline;
    }
    CHANGE_HOOKS_DEADLINE
}

/// Run `hooks` in order on `db` (the change's transaction) with the change's `actions`. Once
/// they have taken `deadline` together, the next is not begun and the change fails (it is
/// rolled back by the caller): the gate is not held by an ever longer list of callbacks.
async fn run_change_hooks(
    hooks: &[ChangeHook],
    db: &Db,
    actions: &[String],
    deadline: std::time::Duration,
) -> Result<()> {
    let started = std::time::Instant::now();
    for ChangeHook(hook) in hooks {
        if started.elapsed() >= deadline {
            return Err(Error::internal(
                "what follows this change took too long to record; the change was not made",
            ));
        }
        hook(db.clone(), actions.to_vec()).await?;
    }
    Ok(())
}

/// A [`Changed`] callback, shown in debug output by its presence only.
#[derive(Clone)]
struct ChangeHook(Changed);

impl fmt::Debug for ChangeHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ChangeHook")
    }
}

/// Run in the transaction of a change that may take from somebody what they act with, or a
/// permission, after the [`Changed`] callbacks: with a handle in that transaction and whom it is
/// about ([`credentials::TAKES`]). Unlike those it reads and deletes what others may hold, so **it
/// cannot refuse the change** (eighty-fourth review CA2): it returns nothing, and does its work
/// [`apart`], so that what failed is undone alone. Each of its lock waits is bounded by
/// [`TAKEN_LIMIT`] on the database server, and it looks at the same limit for the whole between its
/// statements, for the gate is held meanwhile.
pub(crate) type Taken = Arc<
    dyn Fn(Db, Concerned) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

/// How long the [`Taken`] callback may hold the gate, and each of its lock waits last.
pub(crate) const TAKEN_LIMIT: Duration = Duration::from_secs(2);

/// The [`Taken`] callback, shown in debug output by its presence only.
#[derive(Clone)]
struct TakenHook(Taken);

impl fmt::Debug for TakenHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TakenHook")
    }
}

/// Run `work`, whose statements are on `db`, a handle in an open transaction, all of it or none:
/// behind a savepoint, to which a failure goes back. The transaction itself goes on.
pub(crate) async fn apart<T>(
    db: &Db,
    work: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let savepoint = db.begin_write().await?;
    match work.await {
        Ok(done) => savepoint.commit().await.map(|()| done),
        Err(error) => Err(rolled_back(savepoint.rollback().await, error)),
    }
}

/// Held while a change is checked and applied. Its services run in the lock's
/// transaction and are private to this module (the gate is the only writer);
/// [`release`](Self::release) commits, dropping it rolls everything back.
#[derive(Debug)]
pub struct GovernanceLock {
    users: UserService,
    roles: RoleService,
    access: AccessService,
    permissions: Arc<PermissionRegistry>,
    mint: Arc<GateMint>,
    scope: Scope,
    committed: Option<CommitHook>,
    changed: Vec<ChangeHook>,
    taken: Option<TakenHook>,
    /// Whose credentials this change may have ended or made less, for the [`Taken`] callback.
    concerned: std::sync::Mutex<Concerned>,
    /// The audit actions recorded under this lock, for [`Changed`] callbacks.
    pub(crate) actions: std::sync::Mutex<Vec<String>>,
    cache: Option<corlith_cache::Cache>,
    /// The bound on the transaction's lock waits it was taken with ([`Governance::lock_within`]).
    limit: Option<Duration>,
    /// The gate's [`Governance::admit_failure_detail`] budget.
    details: Arc<FailureDetails>,
    _local: tokio::sync::OwnedMutexGuard<()>,
}

impl GovernanceLock {
    /// A witness for one raw change made under this lock.
    pub(crate) fn witness(&self) -> Authorized {
        self.mint.witness()
    }

    /// A database handle in the lock's transaction, for the kernel's own services that
    /// must join it (content structure, configuration, plugin state). Not public: raw
    /// SQL in the gate's transaction would need no witness.
    pub(crate) fn db(&self) -> Db {
        self.scope.db()
    }

    /// This change may take from `subject` what it acts with, though no record says so.
    pub(crate) fn concerns(&self, subject: Subject) {
        self.concerned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .subjects
            .insert(subject);
    }

    /// Commit the change and release the lock.
    pub async fn release(self) -> Result<()> {
        self.commit(true).await
    }

    /// Commit, and when `authority` (anything but [`RecordLock`]) forget every cached
    /// authority-dependent entry and move the decision epoch.
    ///
    /// Boxed ([`corlith_core::boxed`]).
    fn commit(self, authority: bool) -> Boxed<'static, Result<()>> {
        Box::pin(self.commit_now(authority))
    }

    async fn commit_now(self, authority: bool) -> Result<()> {
        let Self {
            users,
            roles,
            access,
            scope,
            committed,
            changed,
            taken,
            concerned,
            actions,
            cache,
            limit,
            _local,
            ..
        } = self;
        drop((users, roles, access));
        let actions = actions
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let concerned = concerned
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Everything before the commit, rolled back explicitly when it fails (twenty-sixth
        // review S2): never left to whenever the connection is next used. Nothing here is
        // cancelled by a timer: a statement cancelled while it waits would keep waiting on the
        // server, and the rollback after it with it (twenty-seventh review T2).
        let prepared = Box::pin(async {
            if !actions.is_empty() && !changed.is_empty() {
                // The callbacks' lock waits bounded on the server, then the transaction's own
                // bound (none, or the one it was taken with) restored for what follows.
                let bound = limit.map_or(CHANGE_HOOK_LIMIT, |own| own.min(CHANGE_HOOK_LIMIT));
                scope.bound_lock_waits(Some(bound)).await?;
                run_change_hooks(&changed, &scope.db(), &actions, change_hooks_deadline()).await?;
                scope.bound_lock_waits(limit).await?;
                #[cfg(test)]
                tests::after_change_hooks(&scope.db()).await;
            }
            if !concerned.is_empty()
                && let Some(TakenHook(taken)) = &taken
            {
                let bound = limit.map_or(TAKEN_LIMIT, |own| own.min(TAKEN_LIMIT));
                scope.bound_lock_waits(Some(bound)).await?;
                taken(scope.db(), concerned).await;
                scope.bound_lock_waits(limit).await?;
            }
            if !authority {
                return Ok(());
            }
            if let Some(cache) = &cache {
                // Last in the transaction (it holds the cache's sequence lock until the end):
                // every cached entry that depends on authority is invalid from the instant this
                // change is visible, on every instance, even if this process dies right after
                // the commit.
                let mut tx = scope.db().begin_write().await?;
                cache
                    .invalidate_in(&mut tx, &[crate::pages::authority_tag()?])
                    .await?;
                tx.commit().await?;
            }
            // The decision epoch moves as the very last write: its row is held only until the
            // commit that follows, and entity transactions (which move it the same way, last)
            // can never be waiting for something this transaction holds (fifth review V5).
            scope
                .db()
                .execute(&crate::plugins::decision_epoch_bump())
                .await?;
            Ok::<_, Error>(())
        })
        .await;
        if let Err(error) = prepared {
            return Err(rolled_back(scope.rollback().await, error));
        }
        // The one place a change commits: a rehearsed one ([`accounts::rehearse`]) never does.
        if accounts::rehearsing() {
            scope.rollback().await?;
            return Err(accounts::rehearsed());
        }
        scope.commit().await?;
        if !authority {
            drop(_local);
            return Ok(());
        }
        if let Some(cache) = &cache {
            // After the commit: this process's memory tier forgets at once (the recorded
            // invalidation reaches the other instances' within `cache.sync_interval_ms`).
            crate::pages::authority_changed(cache).await;
        }
        if let Some(CommitHook(committed)) = committed {
            committed();
        }
        drop(_local);
        Ok(())
    }

    /// Refuse `actor` unless it has full authority or holds `permission` (read under the
    /// lock).
    pub(crate) async fn require(&self, actor: &Actor, permission: &str) -> Result<Authority> {
        if actor.is_powerless() {
            return Err(Error::access_denied(said(no_authority())));
        }
        let plan = Plan::current(self).await?;
        let authority = authority(self, &plan, actor).await?;
        match &authority {
            Authority::Nothing => Err(Error::access_denied(said(no_authority()))),
            Authority::Limited(held) if !held.contains(permission) => {
                Err(Error::access_denied(said(needs_permission(permission))))
            }
            _ => Ok(authority),
        }
    }

    /// Move every role's grant of each `old` permission to its `new` one (a subtype
    /// rename: the same authority under a new name). Audited per role.
    pub(crate) async fn move_grants(
        &self,
        actor: &Actor,
        moves: &[(String, String)],
        reason: &str,
    ) -> Result<()> {
        let plan = Plan::current(self).await?;
        refuse_nothing(&authority(self, &plan, actor).await?)?;
        for (role, grants) in &plan.grants {
            let mut moved = Vec::new();
            for (old, new) in moves {
                if grants.contains(old) {
                    self.roles.grant(&self.witness(), role, new).await?;
                    self.roles.revoke(&self.witness(), role, old).await?;
                    moved.push(json!({ "from": old, "to": new }));
                }
            }
            if !moved.is_empty() {
                self.record(
                    actor,
                    actions::ROLE_GRANTS_MOVE,
                    Target::role(role),
                    json!({ "moved": moved, "reason": reason }),
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Revoke every role's grants of `retired` permissions (their subtype or plugin is
    /// gone, so they confer nothing any more). Audited per role.
    pub(crate) async fn revoke_retired(
        &self,
        actor: &Actor,
        retired: impl Fn(&str) -> bool,
        reason: &str,
    ) -> Result<()> {
        let plan = Plan::current(self).await?;
        refuse_nothing(&authority(self, &plan, actor).await?)?;
        for (role, grants) in &plan.grants {
            let revoked: Vec<&String> = grants.iter().filter(|p| retired(p)).collect();
            for permission in &revoked {
                self.roles.revoke(&self.witness(), role, permission).await?;
            }
            if !revoked.is_empty() {
                self.record(
                    actor,
                    actions::ROLE_GRANTS_RETIRE,
                    Target::role(role),
                    json!({ "revoked": revoked, "reason": reason }),
                )
                .await?;
            }
        }
        Ok(())
    }
}

/// The gate held only to write audit records of what changes no authority
/// ([`Governance::lock_for_records`]). It offers no authority service and no database handle:
/// in the lock's transaction it reads (a select), removes carried-out follow-ups of address
/// writes, writes the key/value store ([`RecordLock::kv`]: the state of maintenance mode and of
/// deploys, and the entries open to the operator, on which no permission and no cached page
/// depends), the requests that wait for a person ([`approvals`]: a request is no right to
/// anything), and writes audit records — nothing else, so nothing made through it can be an
/// authority change that would need the caches forgotten (twenty-fifth review R4).
#[derive(Debug)]
pub(crate) struct RecordLock(GovernanceLock);

impl RecordLock {
    /// Read in the lock's transaction.
    pub(crate) async fn fetch_all<T: corlith_db::FromAnyRow>(
        &self,
        select: &corlith_db::sea_query::SelectStatement,
    ) -> Result<Vec<T>> {
        self.0.db().fetch_all(select).await
    }

    /// The key/value store `kv` in the lock's transaction, for the state no permission and no
    /// cached page depends on: the gate's own [`operations`] and the entries the operator may
    /// write by hand ([`crate::state`]).
    pub(crate) fn kv(&self, kv: &corlith_entity::KvStore) -> corlith_entity::KvStore {
        kv.on(self.0.db())
    }

    /// A part of the lock's transaction, for what is to be written with the records or not at
    /// all: a job, queued in it.
    pub(crate) async fn begin_write(&self) -> Result<corlith_db::Tx> {
        self.0.db().begin_write().await
    }

    /// Remove the follow-ups `ids` of address writes, carried out, in the lock's transaction.
    pub(crate) async fn remove_follow_ups(&self, ids: Vec<Uuid>) -> Result<()> {
        self.0
            .db()
            .execute(&crate::paths::remove_follow_ups(ids))
            .await
            .map(drop)
    }

    /// What `actor` acts with now, as far as `account` is its account: the epoch its session was
    /// signed in under, or without one the account's own. `None`: there is no such account.
    pub(crate) async fn credential(
        &self,
        actor: &Actor,
        account: Uuid,
    ) -> Result<Option<credentials::Credential>> {
        let epoch = match actor.origin().epoch {
            Some(epoch) => epoch,
            None => match self.0.users.credential_epoch(account).await {
                Ok(epoch) => epoch,
                Err(Error::NotFound(_)) => return Ok(None),
                Err(error) => return Err(error),
            },
        };
        Ok(Some(credentials::Credential {
            account,
            epoch,
            token: actor.origin().token,
            session: actor.origin().stored_session.clone(),
        }))
    }

    /// Whether `credential` stands and gives `permission` as things are in the lock's
    /// transaction ([`credentials::holder`]): no change of an authority comes between this and
    /// what is written under the lock.
    pub(crate) async fn stands(
        &self,
        kv: &corlith_entity::KvStore,
        credential: credentials::Credential,
        permission: &str,
    ) -> Result<bool> {
        let (db, permissions) = (self.0.db(), &self.0.permissions);
        let holder = credentials::holder(&db, permissions, kv, credential, permission);
        Ok(holder.await?.is_some())
    }

    /// Write an audit record in the lock's transaction, chained to the record before it.
    pub(crate) async fn record(
        &self,
        actor: &Actor,
        action: AuditAction,
        target: Target,
        summary: Value,
    ) -> Result<()> {
        self.0.record(actor, action, target, summary).await
    }

    /// Remove the content records `ids`, carried into the audit log, in the lock's transaction
    /// (forty-second review AI3).
    pub(crate) async fn remove_content_records(&self, ids: Vec<Uuid>) -> Result<()> {
        self.0
            .db()
            .execute(
                &corlith_db::sea_query::Query::delete()
                    .from_table(crate::revisions::RECORDS_TABLE)
                    .and_where(corlith_db::sea_query::Expr::col("id").is_in(ids))
                    .to_owned(),
            )
            .await
            .map(drop)
    }

    /// Commit the records and release the lock.
    pub(crate) async fn release(self) -> Result<()> {
        self.0.commit(false).await
    }

    /// `error`, after rolling everything back and releasing the lock now (not when the
    /// connection is next used).
    pub(crate) async fn abandon(self, error: Error) -> Error {
        let GovernanceLock { scope, _local, .. } = self.0;
        let rollback = scope.rollback().await;
        drop(_local);
        rolled_back(rollback, error)
    }

    /// Release the lock after a question that wrote nothing: not even the lock's own row changes.
    pub(crate) async fn let_go(self) -> Result<()> {
        let GovernanceLock { scope, _local, .. } = self.0;
        scope.rollback().await
    }
}

impl Governance {
    /// The gate over `db` (an unguarded handle). `mint` is the one the user and role
    /// services are bound to ([`corlith_auth::UserService::bound_to`]); the gate owns it.
    /// `clock` is the kernel's ([`crate::AppContext::clock`]): the gate's budgets follow it.
    pub fn new(
        db: Db,
        users: UserService,
        roles: RoleService,
        access: AccessService,
        permissions: Arc<PermissionRegistry>,
        mint: GateMint,
        clock: Arc<dyn corlith_cache::Clock>,
    ) -> Self {
        Self {
            db,
            users,
            roles,
            access,
            permissions,
            mint: Arc::new(mint),
            local: Arc::new(tokio::sync::Mutex::new(())),
            committed: Arc::new(std::sync::OnceLock::new()),
            changed: Arc::default(),
            taken: Arc::default(),
            cache: Arc::new(std::sync::OnceLock::new()),
            self_service: Arc::default(),
            declarations: Arc::new(std::sync::OnceLock::new()),
            details: Arc::new(FailureDetails::new(Arc::clone(&clock))),
            clock,
        }
    }

    /// Whether `actor` may write one more `audit.failure_detail` record now (per process;
    /// thirty-first review X4): the table cannot be pruned, so no one grows it at will by
    /// repeating a failing operation. Past the limit the failure is still recorded (its kind),
    /// and its text is logged only.
    pub(crate) fn admit_failure_detail(&self, actor: &Actor) -> bool {
        self.details.admit(actor)
    }

    /// Run `declare` in every lock's transaction, before anything is checked (set once): the
    /// permissions that stored configuration defines (text formats) are then those of the
    /// shared configuration, not of whichever instance last changed it (ninth review Z6).
    pub(crate) fn on_lock_declare(&self, declare: Declare) {
        let _ = self.declarations.set(DeclareHook(declare));
    }

    /// Invalidate `cache` inside every change's transaction from now on (set once).
    pub fn attach_cache(&self, cache: corlith_cache::Cache) {
        let _ = self.cache.set(cache);
    }

    /// Run `committed` after every committed change from now on (set once).
    pub fn on_commit(&self, committed: Committed) {
        let _ = self.committed.set(CommitHook(committed));
    }

    /// Run `changed` in every change that recorded an audit entry, from now on (see
    /// [`Changed`]; the kernel's own only).
    pub(crate) fn on_change(&self, changed: Changed) {
        self.changed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(ChangeHook(changed));
    }

    /// Run `taken` in every change that may take something from somebody, from now on (set once;
    /// see [`Taken`]).
    pub(crate) fn on_taken(&self, taken: Taken) {
        let _ = self.taken.set(TakenHook(taken));
    }

    /// Wait until no change of this process holds the gate (one that was being made when this
    /// was called has committed or rolled back). Takes nothing in the database.
    pub(crate) async fn idle(&self) {
        drop(self.local.lock().await);
    }

    /// Hold this process's gate mutex — what a change of this process holds while it is made —
    /// without taking anything in the database (tests of what waits for the gate).
    #[cfg(test)]
    pub(crate) async fn hold_local(&self) -> tokio::sync::OwnedMutexGuard<()> {
        Arc::clone(&self.local).lock_owned().await
    }

    /// Which gate this is, among those of the process's applications (tests of what waits for
    /// it).
    #[cfg(test)]
    pub(crate) fn gate_id(&self) -> usize {
        Arc::as_ptr(&self.local) as usize
    }

    /// The gate for writing audit records of what is no authority change (twenty-fourth review
    /// Q2): serialised with every change, so the records stay one chain, but its release
    /// neither forgets cached authority decisions nor moves the decision epoch.
    pub(crate) async fn lock_for_records(&self) -> Result<RecordLock> {
        Ok(RecordLock(self.lock().await?))
    }

    /// [`Self::lock_for_records`], giving up when the gate is not free within about `limit`
    /// ([`Self::lock_within`]).
    pub(crate) async fn lock_for_records_within(&self, limit: Duration) -> Result<RecordLock> {
        Ok(RecordLock(self.lock_within(limit).await?))
    }

    /// Wait for the lock; the services are rebound to its transaction.
    pub async fn lock(&self) -> Result<GovernanceLock> {
        self.take(None).await
    }

    /// [`Self::lock`] for work that may be put off (what follows address writes and authority
    /// changes): every wait — for this process's own changes, for SQLite's write lock, for the
    /// gate's row held by another instance and for any other lock while the gate is held — is
    /// bounded by `limit` on the database server ([`corlith_db::Tx::bound_lock_waits`]), and a
    /// wait past it is an ordinary error after an explicit rollback. Nothing is cancelled half
    /// way: no statement stays queued for a row lock and no transaction stays open on a
    /// connection nobody uses, holding back the changes after it — a revocation among them
    /// (twenty-sixth review S2).
    pub(crate) async fn lock_within(&self, limit: Duration) -> Result<GovernanceLock> {
        self.take(Some(limit)).await
    }

    /// Boxed ([`corlith_core::boxed`]).
    fn take(&self, limit: Option<Duration>) -> Boxed<'_, Result<GovernanceLock>> {
        Box::pin(self.take_now(limit))
    }

    async fn take_now(&self, limit: Option<Duration>) -> Result<GovernanceLock> {
        let local = match limit {
            // Waiting for this process's own mutex holds nothing: giving up on it is safe.
            Some(limit) => tokio::time::timeout(limit, Arc::clone(&self.local).lock_owned())
                .await
                .map_err(|_| {
                    Error::internal("the authority gate stayed held by this process's changes")
                })?,
            None => Arc::clone(&self.local).lock_owned().await,
        };
        let scope = Scope::begin_within(&self.db, limit).await?;
        let db = scope.db();
        let taken = async {
            let locked = db
                .execute(
                    &Query::update()
                        .table("governance_lock")
                        .value("changes", Expr::col("changes").add(1))
                        .and_where(Expr::col("id").eq(1))
                        .to_owned(),
                )
                .await?;
            if locked != 1 {
                return Err(Error::internal("the governance lock row is missing"));
            }
            if let Some(DeclareHook(declare)) = self.declarations.get() {
                declare(db.clone()).await?;
            }
            Ok(())
        }
        .await;
        if let Err(error) = taken {
            return Err(rolled_back(scope.rollback().await, error));
        }
        Ok(GovernanceLock {
            users: self.users.on(db.clone()),
            roles: self.roles.on(db.clone()),
            access: self.access.on(db),
            permissions: Arc::clone(&self.permissions),
            mint: Arc::clone(&self.mint),
            scope,
            committed: self.committed.get().cloned(),
            changed: self
                .changed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
            taken: self.taken.get().cloned(),
            concerned: std::sync::Mutex::default(),
            actions: std::sync::Mutex::default(),
            cache: self.cache.get().cloned(),
            limit,
            details: Arc::clone(&self.details),
            _local: local,
        })
    }
}

/// `error`, after an explicit rollback (`rollback`'s outcome: a failure to roll back is logged,
/// `error` is what is returned).
fn rolled_back(rollback: Result<()>, error: Error) -> Error {
    if let Err(rollback) = rollback {
        tracing::warn!(%rollback, %error, "rolling back after a failure failed");
    }
    error
}

fn truncate(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// What an audit record is about.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    kind: &'static str,
    name: String,
    /// Whose credentials a change of it may end ([`Target::about`]).
    about: Vec<Subject>,
}

impl Target {
    fn user(user: &User) -> Self {
        Self {
            kind: "user",
            name: format!("{} ({})", user.username, user.id),
            about: vec![Subject::Account(user.id)],
        }
    }

    /// The same target, naming `subjects`, and nothing else, as whom a change of it is about: what
    /// somebody may act with. Ending one session of an account is not about its others. It is not
    /// recorded.
    #[must_use]
    pub(crate) fn about(mut self, subjects: impl IntoIterator<Item = Subject>) -> Self {
        self.about = subjects.into_iter().collect();
        self
    }

    pub(crate) fn role(name: &str) -> Self {
        Self {
            kind: "role",
            name: name.to_owned(),
            about: Vec::new(),
        }
    }

    pub(crate) fn config(name: &str) -> Self {
        Self {
            kind: "config",
            name: name.to_owned(),
            about: Vec::new(),
        }
    }

    pub(crate) fn job(id: &str) -> Self {
        Self {
            kind: "job",
            name: id.to_owned(),
            about: Vec::new(),
        }
    }

    pub(crate) fn cache(name: &str) -> Self {
        Self {
            kind: "cache",
            name: name.to_owned(),
            about: Vec::new(),
        }
    }

    pub(crate) fn mail(address: &str) -> Self {
        Self {
            kind: "mail",
            name: address.to_owned(),
            about: Vec::new(),
        }
    }

    pub(crate) fn plugin(id: &str) -> Self {
        Self {
            kind: "plugin",
            name: id.to_owned(),
            about: Vec::new(),
        }
    }

    pub(crate) fn file(id: &str) -> Self {
        Self {
            kind: "file",
            name: id.to_owned(),
            about: Vec::new(),
        }
    }

    pub(crate) fn key(fingerprint: String) -> Self {
        Self {
            kind: "key",
            name: fingerprint,
            about: Vec::new(),
        }
    }

    pub(crate) fn subtype(entity_type: &str, name: &str) -> Self {
        Self {
            kind: "subtype",
            name: format!("{entity_type}.{name}"),
            about: Vec::new(),
        }
    }

    /// A target of another kind (`alias`, `redirect`): what the kernel's own modules record.
    pub(crate) fn of(kind: &'static str, name: impl Into<String>) -> Self {
        Self {
            kind,
            name: name.into(),
            about: Vec::new(),
        }
    }
}

/// Roles and grants as they would be after a change, for checking invariants.
#[derive(Clone)]
struct Plan {
    roles: Vec<Role>,
    grants: BTreeMap<String, BTreeSet<String>>,
    /// Users whose roles or status change: id → (status, roles).
    users: BTreeMap<Uuid, (UserStatus, Vec<String>)>,
    deleted_user: Option<Uuid>,
}

impl Plan {
    fn current(g: &GovernanceLock) -> Boxed<'_, Result<Self>> {
        Box::pin(Self::current_now(g))
    }

    async fn current_now(g: &GovernanceLock) -> Result<Self> {
        let matrix = g.roles.matrix().await?;
        Ok(Self {
            roles: matrix.roles,
            grants: matrix.grants,
            users: BTreeMap::new(),
            deleted_user: None,
        })
    }

    fn is_admin_role(&self, name: &str) -> bool {
        self.roles
            .iter()
            .any(|role| role.name == name && role.is_admin)
    }

    /// `(active, roles)` of a user under this plan.
    async fn user(&self, g: &GovernanceLock, id: Uuid) -> Result<Option<(bool, Vec<String>)>> {
        if self.deleted_user == Some(id) {
            return Ok(None);
        }
        if let Some((status, roles)) = self.users.get(&id) {
            return Ok(Some((*status == UserStatus::Active, roles.clone())));
        }
        let user = match g.users.get(id).await {
            Ok(user) => user,
            Err(Error::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        Ok(Some((
            user.status == UserStatus::Active,
            g.users.roles_of(id).await?,
        )))
    }

    async fn is_active_admin(&self, g: &GovernanceLock, id: Uuid) -> Result<bool> {
        Ok(match self.user(g, id).await? {
            Some((active, roles)) => active && roles.iter().any(|role| self.is_admin_role(role)),
            None => false,
        })
    }

    /// Active administrators after the change.
    async fn admins(&self, g: &GovernanceLock) -> Result<usize> {
        let mut candidates: BTreeSet<Uuid> =
            g.users.active_admin_ids().await?.into_iter().collect();
        candidates.extend(self.users.keys().copied());
        let mut count = 0;
        for id in candidates {
            if self.is_active_admin(g, id).await? {
                count += 1;
            }
        }
        Ok(count)
    }

    /// Whether a user with `roles` (and `authenticated`) can administer roles.
    fn can_administer_roles(&self, roles: &[String]) -> bool {
        roles
            .iter()
            .map(String::as_str)
            .chain([AUTHENTICATED_ROLE])
            .any(|role| {
                self.is_admin_role(role)
                    || self
                        .grants
                        .get(role)
                        .is_some_and(|grants| grants.contains(ROLE_ADMINISTER))
            })
    }

    /// Whether at least one active account can administer roles under this plan.
    async fn has_role_administrator(&self, g: &GovernanceLock) -> Result<bool> {
        for (id, (status, roles)) in &self.users {
            if self.deleted_user != Some(*id)
                && *status == UserStatus::Active
                && self.can_administer_roles(roles)
            {
                return Ok(true);
            }
        }
        let mut offset = 0;
        loop {
            let page = g
                .users
                .list(&corlith_auth::UserQuery {
                    status: Some(UserStatus::Active),
                    limit: USER_BATCH,
                    offset,
                    ..corlith_auth::UserQuery::default()
                })
                .await?;
            let ids: Vec<Uuid> = page
                .users
                .iter()
                .map(|user| user.id)
                .filter(|id| self.deleted_user != Some(*id) && !self.users.contains_key(id))
                .collect();
            let roles = g.users.roles_of_many(&ids).await?;
            if ids
                .iter()
                .any(|id| self.can_administer_roles(roles.get(id).map_or(&[][..], Vec::as_slice)))
            {
                return Ok(true);
            }
            let read = i64::try_from(page.users.len()).unwrap_or(i64::MAX);
            offset += read;
            if read < USER_BATCH || offset >= page.total {
                return Ok(false);
            }
        }
    }

    /// Refuse when the change would leave the site without an active account that can
    /// administer roles, if it has one now (`before`).
    async fn keeps_role_administration(
        &self,
        g: &GovernanceLock,
        before: &Plan,
        field: Option<&str>,
    ) -> Result<()> {
        if self.has_role_administrator(g).await? || !before.has_role_administrator(g).await? {
            return Ok(());
        }
        Err(match field {
            Some(field) => Error::invalid(field, last_role_administrator()),
            None => Error::conflict(said(last_role_administrator())),
        })
    }

    /// Both site-keeping invariants.
    async fn keeps_the_site(
        &self,
        g: &GovernanceLock,
        before: &Plan,
        field: Option<&str>,
    ) -> Result<()> {
        self.keeps_an_admin(g, field).await?;
        self.keeps_role_administration(g, before, field).await
    }

    /// `(is_admin, permissions)` of an active `actor` under this plan; `None` when the
    /// account is missing or not active.
    async fn actor(
        &self,
        g: &GovernanceLock,
        actor: Uuid,
    ) -> Result<Option<(bool, BTreeSet<String>)>> {
        let Some((active, mut roles)) = self.user(g, actor).await? else {
            return Ok(None);
        };
        if !active {
            return Ok(None);
        }
        roles.push(AUTHENTICATED_ROLE.to_owned());
        let is_admin = roles.iter().any(|role| self.is_admin_role(role));
        let permissions = roles
            .iter()
            .filter_map(|role| self.grants.get(role))
            .flatten()
            .cloned()
            .collect();
        Ok(Some((is_admin, permissions)))
    }

    /// Whether `actor` (a user) keeps every permission in `keep` under this plan, or is an
    /// administrator.
    async fn keeps(&self, g: &GovernanceLock, actor: Uuid, keep: &[&str]) -> Result<bool> {
        Ok(match self.actor(g, actor).await? {
            Some((true, _)) => true,
            Some((false, permissions)) => keep.iter().all(|p| permissions.contains(*p)),
            None => keep.is_empty(),
        })
    }

    /// Refuse when the change would leave the site without an active administrator it has
    /// now. `field` is the key of the validation error, or `None` for a conflict.
    async fn keeps_an_admin(&self, g: &GovernanceLock, field: Option<&str>) -> Result<()> {
        if g.users.active_admin_ids().await?.is_empty() || self.admins(g).await? > 0 {
            return Ok(());
        }
        Err(match field {
            Some(field) => Error::invalid(field, last_admin()),
            None => Error::conflict(said(last_admin())),
        })
    }
}

/// The authority of `actor`, read under the lock (see the module's rules), narrowed to its
/// ceiling ([`Actor::within`]).
async fn authority(g: &GovernanceLock, plan: &Plan, actor: &Actor) -> Result<Authority> {
    Ok(actor.narrowed(match &actor.kind {
        ActorKind::Operator | ActorKind::System => Authority::Full,
        ActorKind::User(id) => match plan.actor(g, *id).await? {
            Some((true, _)) => Authority::Full,
            Some((false, held)) => Authority::Limited(held),
            None => Authority::Nothing,
        },
        ActorKind::Anonymous | ActorKind::Plugin(_) | ActorKind::TokenHolder => Authority::Nothing,
    }))
}

/// Whether `actor`'s account is an administrator's in `plan`, whatever ceiling narrows the actor
/// (the self-demotion checks ask this: thirty-eighth review AE2).
async fn account_is_admin(g: &GovernanceLock, plan: &Plan, actor: &Actor) -> Result<bool> {
    Ok(match actor.user_id() {
        Some(id) => plan.actor(g, id).await?.is_some_and(|(admin, _)| admin),
        None => false,
    })
}

fn refuse_nothing(authority: &Authority) -> Result<()> {
    match authority {
        Authority::Nothing => Err(Error::access_denied(said(no_authority()))),
        Authority::Full | Authority::Limited(_) => Ok(()),
    }
}

/// Why a limited actor holding `held` does not cover `role`, if it does not: an
/// administrator role, or a permission it confers that is undeclared, not held or
/// restricted.
fn beyond(g: &GovernanceLock, plan: &Plan, held: &BTreeSet<String>, role: &str) -> Option<Message> {
    if plan.is_admin_role(role) {
        return Some(admin_roles_only_by_admins());
    }
    let exceeds = plan.grants.get(role).is_some_and(|grants| {
        grants.iter().any(|permission| {
            !held.contains(permission)
                || g.permissions
                    .get(permission)
                    .is_none_or(|declared| declared.restricted)
        })
    });
    exceeds.then(role_beyond_actor)
}

/// Whether an administrator holds `role`: an administrator role, `authenticated` (every
/// account holds it), or a role some member of an administrator role also has.
async fn administrator_holds(g: &GovernanceLock, plan: &Plan, role: &Role) -> Result<bool> {
    if role.is_admin || role.name == AUTHENTICATED_ROLE {
        return Ok(true);
    }
    let admin_roles: Vec<String> = plan
        .roles
        .iter()
        .filter(|planned| planned.is_admin)
        .map(|planned| planned.name.clone())
        .collect();
    if admin_roles.is_empty() {
        return Ok(false);
    }
    let (count,): (i64,) = g
        .db()
        .fetch_one(
            &Query::select()
                .expr(corlith_db::sea_query::Func::count(Expr::col("user_id")))
                .from("user_roles")
                .and_where(Expr::col("role").eq(role.name.as_str()))
                .and_where(
                    Expr::col("user_id").in_subquery(
                        Query::select()
                            .column("user_id")
                            .from("user_roles")
                            .and_where(Expr::col("role").is_in(admin_roles))
                            .to_owned(),
                    ),
                )
                .to_owned(),
        )
        .await?;
    Ok(count > 0)
}

/// The takeover rule: a limited actor may change another account only if it covers every
/// role that account holds. Changing one's own account is not a takeover, for an actor that
/// stands for its whole account ([`Actor::is_unnarrowed_self`]).
async fn guard_account(
    g: &GovernanceLock,
    plan: &Plan,
    authority: &Authority,
    actor: &Actor,
    target: Uuid,
) -> Result<()> {
    refuse_nothing(authority)?;
    let Authority::Limited(held) = authority else {
        return Ok(());
    };
    // One's own account is not a takeover — unless a ceiling narrows the actor below its
    // account (thirty-eighth review AE2): then it is guarded like any other.
    if actor.is_unnarrowed_self(target) {
        return Ok(());
    }
    let lent = g.users.loans_of(target).await?;
    let lent = lent.into_iter().map(|loan| loan.role);
    for role in g.users.roles_of(target).await?.into_iter().chain(lent) {
        match beyond(g, plan, held, &role) {
            Some(reason) if reason == admin_roles_only_by_admins() => {
                return Err(Error::access_denied(said(admin_account())));
            }
            Some(_) => return Err(Error::access_denied(said(account_beyond_actor()))),
            None => {}
        }
    }
    Ok(())
}

/// Refuse role changes (added or removed roles, `changed`) a limited actor may not make.
fn check_role_changes<'a>(
    g: &GovernanceLock,
    plan: &Plan,
    authority: &Authority,
    changed: impl IntoIterator<Item = &'a String>,
    errors: &mut ValidationErrors,
) {
    let Authority::Limited(held) = authority else {
        return;
    };
    for role in changed {
        match beyond(g, plan, held, role) {
            Some(reason) if reason == admin_roles_only_by_admins() => {
                errors.add("roles", reason);
            }
            Some(reason) => {
                errors.add("roles", named_reason(role, reason));
            }
            None => {}
        }
    }
}

/// A user's account and role assignment, as an administration form submits it.
#[derive(Debug, Clone)]
pub struct UserChange {
    pub username: String,
    pub email: String,
    pub status: UserStatus,
    pub roles: Vec<String>,
    /// A new password; `None` keeps the current one.
    pub password: Option<String>,
}

fn check_assignable(roles: &[Role], requested: &[String], errors: &mut ValidationErrors) {
    for name in requested {
        if !assignable(roles).any(|role| &role.name == name) {
            errors.add(
                "roles",
                msg!("kernel-governance-cannot-assign", name = name),
            );
        }
    }
}

/// The audit summary of an account.
fn account_summary(user: &User, roles: &[String]) -> Value {
    json!({
        "username": user.username,
        "email": user.email,
        "status": user.status,
        "roles": roles,
    })
}

/// Create an account with `change.roles`, all checked first; the account and its roles
/// are written in one transaction.
pub async fn create_user(ctx: &AppContext, actor: &Actor, change: UserChange) -> Result<User> {
    require_step_up(actor)?;
    let prepared = match &change.password {
        Some(password) => {
            prepare_password(ctx, actor, password, &change.username, &change.email).await
        }
        None => None,
    };
    let lock = ctx.governance.lock().await?;
    let user = create_user_locked(&lock, actor, change, prepared).await?;
    lock.release().await?;
    Ok(user)
}

/// [`create_user`] in the transaction of `g`: every check, the account, its roles and the record.
async fn create_user_locked(
    g: &GovernanceLock,
    actor: &Actor,
    change: UserChange,
    prepared: Option<corlith_auth::PreparedPassword>,
) -> Result<User> {
    let plan = Plan::current(g).await?;
    let authority = authority(g, &plan, actor).await?;
    refuse_nothing(&authority)?;
    let mut errors = ValidationErrors::new();
    check_assignable(&plan.roles, &change.roles, &mut errors);
    check_role_changes(g, &plan, &authority, &change.roles, &mut errors);
    if change.status == UserStatus::Pending {
        errors.add("status", pending_only_by_sign_up());
    }
    errors.into_result()?;
    let mut new = NewUser::new(
        change.username,
        change.email,
        change.password.unwrap_or_default(),
    );
    new.status = change.status;
    let user = match prepared {
        Some(prepared) => g.users.create_prepared(&g.witness(), new, prepared).await?,
        None => g.users.create(&g.witness(), new).await?,
    };
    g.users
        .assign_roles(&g.witness(), user.id, change.roles.clone())
        .await?;
    g.record(
        actor,
        actions::USER_CREATE,
        Target::user(&user),
        json!({ "after": account_summary(&user, &change.roles) }),
    )
    .await?;
    Ok(user)
}

/// Change an account. A limited actor editing their own account must still hold every
/// permission in `keep` afterwards. Validation errors are keyed `status`, `roles`,
/// `password` and the account fields.
pub async fn update_user(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    change: UserChange,
    keep: &[&str],
) -> Result<User> {
    require_step_up(actor)?;
    let prepared = match change
        .password
        .as_deref()
        .filter(|password| !password.is_empty())
    {
        Some(password) => {
            prepare_password(ctx, actor, password, &change.username, &change.email).await
        }
        None => None,
    };
    let lock = ctx.governance.lock().await?;
    let target = lock.users.get(id).await?;
    let password_changed = change
        .password
        .as_deref()
        .is_some_and(|password| !password.is_empty());
    // Read before the change, which takes the confirmation away. Whoever confirmed the address is
    // told also when the account is blocked: it may be unblocked with the new one (BR5).
    let known_there = lock.users.email_verified_at(id).await?.is_some();
    let user = update_user_locked(&lock, actor, &target, change, prepared, keep).await?;
    lock.release().await?;
    if known_there && !corlith_auth::same_address(&user.email, &target.email) {
        ctx.mail.address_changed(&target).await;
    }
    if password_changed {
        // After the change is committed: a failure to queue the notice never undoes it.
        ctx.mail.password_changed(&user, None).await;
    }
    if user.status == UserStatus::Blocked {
        discard_working_copies(ctx, user.id).await;
    }
    if user.status != target.status {
        crate::cards::account_status_changed(ctx, user.id).await;
    }
    Ok(user)
}

/// [`update_user`] within its lock, for account `target` as read under it: checked, written and
/// recorded, not yet committed.
async fn update_user_locked(
    g: &GovernanceLock,
    actor: &Actor,
    target: &User,
    change: UserChange,
    prepared: Option<corlith_auth::PreparedPassword>,
    keep: &[&str],
) -> Result<User> {
    let before = Plan::current(g).await?;
    let mut plan = before.clone();
    let authority = authority(g, &before, actor).await?;
    let is_self = actor.user_id() == Some(target.id);
    // An administrator's account — narrowed or not — does not demote itself (thirty-eighth
    // review AE2: asked of the account, not of the actor's narrowed authority). Asked first
    // (thirty-ninth review AF7), so a change that would demote its own account is refused as
    // that, whatever else would refuse it.
    if is_self
        && account_is_admin(g, &before, actor).await?
        && !change.roles.iter().any(|role| before.is_admin_role(role))
    {
        return Err(Error::invalid("roles", self_demote()));
    }
    guard_account(g, &before, &authority, actor, target.id).await?;
    let mut errors = ValidationErrors::new();
    check_assignable(&plan.roles, &change.roles, &mut errors);
    let current_roles = g.users.roles_of(target.id).await?;
    let current: BTreeSet<String> = current_roles.iter().cloned().collect();
    let requested: BTreeSet<String> = change.roles.iter().cloned().collect();
    check_role_changes(
        g,
        &before,
        &authority,
        current.symmetric_difference(&requested),
        &mut errors,
    );
    if change.status == UserStatus::Pending && target.status != UserStatus::Pending {
        errors.add("status", pending_only_by_sign_up());
    }
    if change.status == UserStatus::Pending && !requested.is_empty() {
        errors.add("roles", pending_no_roles());
    }
    if is_self && change.status == UserStatus::Blocked {
        errors.add("status", self_block());
    }
    plan.users
        .insert(target.id, (change.status, change.roles.clone()));
    // (Blocking yourself is already refused above.)
    if let Some(actor) = actor.user_id()
        && is_self
        && change.status == UserStatus::Active
        && !plan.keeps(g, actor, keep).await?
    {
        errors.add("roles", self_lockout());
    }
    // An account that must set up two-step sign-in and has not: its address and password are
    // what its enrolment code goes to and what it signs in with, so whoever changes them for
    // it could enrol in its place — the same authority as issuing it a code
    // (`user.two_step.reset`; sixteenth review G10).
    let email_changes = !corlith_auth::same_address(&target.email, &change.email);
    let password_changes = change
        .password
        .as_deref()
        .is_some_and(|password| !password.is_empty());
    if !actor.is_unnarrowed_self(target.id)
        && (email_changes || password_changes)
        && matches!(&authority, Authority::Limited(held) if !held.contains(corlith_auth::TWO_STEP_RESET))
        && g.users.two_step_required(target.id).await?
        && !g.users.two_step_status(target.id).await?.enrolled()
    {
        let field = if email_changes { "email" } else { "password" };
        errors.add(field, enrolment_credentials());
    }
    errors.into_result()?;
    plan.keeps_the_site(g, &before, Some("roles")).await?;

    let password = change.password.filter(|password| !password.is_empty());
    if let Some(password) = &password {
        // Checked before anything is written so a weak password changes nothing.
        corlith_auth::validate_password(password, &change.username, &change.email).into_result()?;
    }
    let user = g
        .users
        .update(
            &g.witness(),
            target.id,
            UserUpdate {
                username: Some(change.username),
                email: Some(change.email),
                status: Some(change.status),
            },
        )
        .await?;
    g.users
        .assign_roles(&g.witness(), user.id, change.roles.clone())
        .await?;
    if email_changes {
        g.users.void_enrolment_codes(&g.witness(), user.id).await?;
    }
    if let Some(password) = &password {
        match prepared {
            Some(prepared) => {
                g.users
                    .set_password_prepared(&g.witness(), user.id, password, prepared)
                    .await?;
            }
            None => {
                g.users
                    .set_password(&g.witness(), user.id, password)
                    .await?;
            }
        }
    }
    g.record(
        actor,
        actions::USER_UPDATE,
        Target::user(&user),
        json!({
            "before": account_summary(target, &current_roles),
            "after": account_summary(&user, &change.roles),
            "password_changed": password.is_some(),
        }),
    )
    .await?;
    Ok(user)
}

/// Block or unblock an account (no form fields).
pub async fn set_user_status(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    status: UserStatus,
) -> Result<User> {
    change_user_status(ctx, actor, id, status, None).await
}

/// [`set_user_status`], only while the account's status is `from` when one is given (an undo).
async fn change_user_status(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    status: UserStatus,
    from: Option<UserStatus>,
) -> Result<User> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    let g = &lock;
    let target = g.users.get(id).await?;
    let before = Plan::current(g).await?;
    let authority = authority(g, &before, actor).await?;
    guard_account(g, &before, &authority, actor, target.id).await?;
    if from.is_some_and(|from| from != target.status) {
        return Err(undo::changed_since());
    }
    if actor.user_id() == Some(target.id) && status == UserStatus::Blocked {
        return Err(Error::conflict(said(self_block())));
    }
    if status == UserStatus::Pending {
        return Err(Error::invalid("status", pending_only_by_sign_up()));
    }
    let mut plan = before.clone();
    plan.users
        .insert(target.id, (status, g.users.roles_of(target.id).await?));
    plan.keeps_the_site(g, &before, None).await?;
    let user = g
        .users
        .update(
            &g.witness(),
            target.id,
            UserUpdate {
                status: Some(status),
                ..UserUpdate::default()
            },
        )
        .await?;
    g.record(
        actor,
        actions::USER_STATUS,
        Target::user(&user),
        json!({ "before": target.status, "after": user.status }),
    )
    .await?;
    lock.release().await?;
    // A blocked account keeps no unsaved drafts (twelfth review C9).
    if user.status == UserStatus::Blocked {
        discard_working_copies(ctx, user.id).await;
    }
    crate::cards::account_status_changed(ctx, user.id).await;
    Ok(user)
}

/// Delete the working copies of account `id` (blocked or deleted); a failure is logged, and the
/// hourly prune removes what is left of a deleted account's.
async fn discard_working_copies(ctx: &AppContext, id: Uuid) {
    if let Err(error) = crate::editorial::working::discard_account(ctx, id).await {
        tracing::warn!(account = %id, %error, "the working copies of an account could not be deleted");
    }
}

/// Replace an account's password (checked against the policy). Ends its sessions and
/// voids its tokens.
pub async fn set_password(ctx: &AppContext, actor: &Actor, id: Uuid, password: &str) -> Result<()> {
    require_step_up(actor)?;
    let prepared = match ctx.users.get(id).await {
        Ok(account) => {
            prepare_password(ctx, actor, password, &account.username, &account.email).await
        }
        Err(_) => None,
    };
    let lock = ctx.governance.lock().await?;
    let g = &lock;
    let target = g.users.get(id).await?;
    let plan = Plan::current(g).await?;
    let authority = authority(g, &plan, actor).await?;
    guard_account(g, &plan, &authority, actor, target.id).await?;
    match prepared {
        Some(prepared) => {
            g.users
                .set_password_prepared(&g.witness(), target.id, password, prepared)
                .await?;
        }
        None => {
            g.users
                .set_password(&g.witness(), target.id, password)
                .await?;
        }
    }
    g.record(
        actor,
        actions::USER_PASSWORD,
        Target::user(&target),
        json!({ "password_changed": true }),
    )
    .await?;
    lock.release().await?;
    ctx.mail.password_changed(&target, None).await;
    Ok(())
}

/// Delete an account; returns it as it was.
pub async fn delete_user(ctx: &AppContext, actor: &Actor, id: Uuid) -> Result<User> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    let g = &lock;
    let target = g.users.get(id).await?;
    let before = Plan::current(g).await?;
    let authority = authority(g, &before, actor).await?;
    guard_account(g, &before, &authority, actor, target.id).await?;
    if actor.user_id() == Some(target.id) {
        return Err(Error::conflict(said(self_delete())));
    }
    let roles = g.users.roles_of(target.id).await?;
    let agents = agents::owner_deleted(g, target.id).await?;
    let mut plan = before.clone();
    plan.deleted_user = Some(target.id);
    if plan.admins(g).await? == 0 && !g.users.active_admin_ids().await?.is_empty() {
        return Err(Error::conflict(said(msg!(
            "kernel-governance-last-admin-delete"
        ))));
    }
    plan.keeps_role_administration(g, &before, None).await?;
    g.users.delete(&g.witness(), target.id).await?;
    crate::state::forget_account(&ctx.kv.on(g.db()), target.id).await?;
    // The account's card is nobody's from this commit (eighteenth review J7); its row is
    // deleted after it.
    let card = crate::cards::unlink(&g.db(), target.id).await?;
    g.record(
        actor,
        actions::USER_DELETE,
        Target::user(&target),
        json!({ "before": account_summary(&target, &roles), "agents": agents }),
    )
    .await?;
    lock.release().await?;
    discard_working_copies(ctx, target.id).await;
    crate::cards::account_deleted(ctx, card).await;
    Ok(target)
}

/// Check and apply grant changes inside the lock (see [`save_grants`]).
async fn apply_grants(
    g: &GovernanceLock,
    actor: &Actor,
    grants: BTreeMap<String, Vec<String>>,
    confirmed: bool,
    keep: &[&str],
) -> Result<()> {
    let before = Plan::current(g).await?;
    let authority = authority(g, &before, actor).await?;
    refuse_nothing(&authority)?;
    let mut plan = before.clone();
    let mut errors = ValidationErrors::new();
    let mut changes = Vec::new();
    let mut unconfirmed = Vec::new();
    for (name, granted) in grants {
        let key = format!("grants.{name}");
        let Some(role) = plan.roles.iter().find(|role| role.name == name) else {
            errors.add(key, msg!("kernel-governance-not-a-role"));
            continue;
        };
        if role.is_admin {
            continue;
        }
        let current = plan.grants.get(&name).cloned().unwrap_or_default();
        let wanted: BTreeSet<String> = granted.iter().cloned().collect();
        for id in &granted {
            match g.permissions.get(id) {
                None => {
                    errors.add(key.clone(), not_declared(id));
                }
                Some(permission) => {
                    let new = !current.contains(id);
                    if let Some(reason) = grant_refusal(&name, &permission) {
                        errors.add(key.clone(), titled_reason(&permission.title, reason));
                    } else if let Authority::Limited(held) = &authority
                        && new
                    {
                        if permission.restricted {
                            errors.add(
                                key.clone(),
                                titled_reason(&permission.title, restricted_by_admins()),
                            );
                        } else if !held.contains(id) {
                            errors.add(key.clone(), titled_reason(&permission.title, not_held()));
                        }
                    } else if needs_confirmation(&name, &permission) && new {
                        unconfirmed.push(permission.title.clone());
                    }
                }
            }
        }
        // Revocations: a limited actor may take away only what it could give.
        if let Authority::Limited(held) = &authority {
            for id in current.difference(&wanted) {
                // A permission this instance has not declared may be one another instance
                // declared just now (a stage move, a language's translate permission): it is
                // held to the same rule, never skipped (sixteenth review G8).
                let Some(permission) = g.permissions.get(id) else {
                    if !held.contains(id) {
                        errors.add(
                            key.clone(),
                            titled_reason(&format!("`{id}`"), revoke_not_held()),
                        );
                    }
                    continue;
                };
                if permission.restricted {
                    errors.add(
                        key.clone(),
                        titled_reason(&permission.title, revoke_restricted_by_admins()),
                    );
                } else if !held.contains(id) {
                    errors.add(
                        key.clone(),
                        titled_reason(&permission.title, revoke_not_held()),
                    );
                }
            }
        }
        plan.grants.insert(name.clone(), wanted.clone());
        if wanted != current {
            changes.push((name, current, wanted));
        }
    }
    if !confirmed && !unconfirmed.is_empty() {
        errors.add(
            "confirm_restricted",
            msg!(
                "kernel-governance-reason-list",
                reason = said(authenticated_restricted()),
                list = unconfirmed.join(", ")
            ),
        );
    }
    if let Some(actor) = actor.user_id()
        && !plan.keeps(g, actor, keep).await?
    {
        errors.add("grants", self_lockout());
    }
    errors.into_result()?;
    plan.keeps_role_administration(g, &before, Some("grants"))
        .await?;
    for (role, current, wanted) in changes {
        g.roles
            .set_permissions(&g.witness(), &role, wanted.iter().cloned())
            .await?;
        g.record(
            actor,
            actions::ROLE_GRANTS,
            Target::role(&role),
            json!({
                "granted": wanted.difference(&current).collect::<Vec<_>>(),
                "revoked": current.difference(&wanted).collect::<Vec<_>>(),
            }),
        )
        .await?;
    }
    Ok(())
}

/// Replace the grants of the named roles. Admin roles hold everything implicitly and are
/// skipped. A restricted permission newly granted to `authenticated` needs `confirmed`.
/// A limited actor must still hold every permission in `keep` afterwards. Errors are
/// keyed `grants.<role>`, `grants` and `confirm_restricted`.
pub async fn save_grants(
    ctx: &AppContext,
    actor: &Actor,
    grants: BTreeMap<String, Vec<String>>,
    confirmed: bool,
    keep: &[&str],
) -> Result<()> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    apply_grants(&lock, actor, grants, confirmed, keep).await?;
    lock.release().await
}

/// Grant one permission to `role`, under the same rules as [`save_grants`]
/// (`confirmed` for [`needs_confirmation`]). Errors are keyed `permissions`.
pub async fn grant(
    ctx: &AppContext,
    actor: &Actor,
    role: &str,
    permission: &str,
    confirmed: bool,
) -> Result<()> {
    require_step_up(actor)?;
    let declared = ctx
        .permissions
        .get(permission)
        .ok_or_else(|| Error::invalid("permissions", not_declared(permission)))?;
    if let Some(reason) = grant_refusal(role, &declared) {
        return Err(Error::invalid(
            "permissions",
            named_reason(permission, reason),
        ));
    }
    if needs_confirmation(role, &declared) && !confirmed {
        return Err(Error::invalid(
            "permissions",
            named_reason(permission, authenticated_restricted()),
        ));
    }
    let lock = ctx.governance.lock().await?;
    let mut granted: BTreeSet<String> =
        lock.roles.permissions_of(role).await?.into_iter().collect();
    if granted.insert(permission.to_owned()) {
        apply_grants(
            &lock,
            actor,
            BTreeMap::from([(role.to_owned(), granted.into_iter().collect())]),
            confirmed,
            &[],
        )
        .await
        .map_err(|error| match error {
            Error::Validation(errors) => {
                let messages: Vec<String> = errors
                    .iter()
                    .flat_map(|(_, messages)| messages.iter().map(corlith_core::Text::current))
                    .collect();
                Error::invalid("permissions", messages.join("; "))
            }
            other => other,
        })?;
    }
    lock.release().await
}

/// What a role administrator must keep after a change of grants: what the permission page
/// needs to be reached (`admin.access`) and used (`role.administer`). One constant for the page
/// and the tools ([`change_grants`]; forty-first review AH3).
pub const GRANTS_KEEP: [&str; 2] = [ADMIN_ACCESS, ROLE_ADMINISTER];
/// Who may reach the administration pages (declared by `corlith-auth`).
const ADMIN_ACCESS: &str = "admin.access";

/// Change role `role`'s grants as `actor`: grant `add` and revoke `remove` — **the permission
/// page's rules, whole** (forty-first review AH3): the step-up; the actor's authority read first,
/// and an actor that may not administer roles refused before anything about the role is
/// answered; what the actor may grant or revoke, restricted permissions, the confirmation for
/// `authenticated` and role administration kept ([`apply_grants`], as [`save_grants`] applies
/// them); and the self-lock-out rule with the page's own [`GRANTS_KEEP`]. An administrator role
/// holds every permission and keeps no grants: a change of its grants is refused, never reported
/// as made (AH1). Under the lock, with its record (`role.grants`). Returns the role's grants as
/// stored after it, and whether they changed (nothing is recorded when they did not).
pub async fn change_grants(
    ctx: &AppContext,
    actor: &Actor,
    role: &str,
    add: &[String],
    remove: &[String],
    confirmed: bool,
) -> Result<(Vec<String>, bool)> {
    change_grants_held(ctx, actor, role, add, remove, confirmed, false).await
}

/// [`change_grants`]; when `exact` (an undo), only while the role holds everything in `remove` and
/// nothing in `add`.
async fn change_grants_held(
    ctx: &AppContext,
    actor: &Actor,
    role: &str,
    add: &[String],
    remove: &[String],
    confirmed: bool,
    exact: bool,
) -> Result<(Vec<String>, bool)> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    let plan = Plan::current(&lock).await?;
    match authority(&lock, &plan, actor).await? {
        Authority::Full => {}
        Authority::Limited(held) if held.contains(ROLE_ADMINISTER) => {}
        Authority::Limited(_) | Authority::Nothing => {
            return Err(Error::access_denied(said(no_authority())));
        }
    }
    if lock.roles.get(role).await?.is_admin {
        return Err(Error::invalid(
            "role",
            msg!("kernel-governance-admin-role-grants"),
        ));
    }
    let current: BTreeSet<String> = lock.roles.permissions_of(role).await?.into_iter().collect();
    if exact && !undo::holds_since(&current, add, remove) {
        return Err(undo::changed_since());
    }
    let mut wanted = current.clone();
    wanted.extend(add.iter().cloned());
    for permission in remove {
        wanted.remove(permission);
    }
    if wanted != current {
        apply_grants(
            &lock,
            actor,
            BTreeMap::from([(role.to_owned(), wanted.into_iter().collect())]),
            confirmed,
            &GRANTS_KEEP,
        )
        .await?;
    }
    // What is stored, read back: the answer is what was written, never what was asked.
    let after: BTreeSet<String> = lock.roles.permissions_of(role).await?.into_iter().collect();
    lock.release().await?;
    let changed = after != current;
    Ok((after.into_iter().collect(), changed))
}

/// Revoke from `anonymous` and `authenticated` what [`grant_refusal`] refuses them
/// (granted before the rule existed, or declared restricted later). Returns the revoked
/// permission ids.
pub async fn revoke_forbidden_grants(ctx: &AppContext, actor: &Actor) -> Result<Vec<String>> {
    let lock = ctx.governance.lock().await?;
    let plan = Plan::current(&lock).await?;
    if !matches!(authority(&lock, &plan, actor).await?, Authority::Full) {
        return Err(Error::access_denied(said(no_authority())));
    }
    let revoked = revoke_forbidden_locked(&lock, actor).await?;
    lock.release().await?;
    Ok(revoked)
}

/// [`revoke_forbidden_grants`] inside a lock the caller holds (and whose change made them
/// forbidden: ninth review Z6, a format made restricted loses its forbidden grants in the
/// same transaction, on whichever instance changed it). Checks no authority.
pub(crate) async fn revoke_forbidden_locked(
    g: &GovernanceLock,
    actor: &Actor,
) -> Result<Vec<String>> {
    let mut revoked = Vec::new();
    for role in [ANONYMOUS_ROLE, AUTHENTICATED_ROLE] {
        let mut from_role = Vec::new();
        for id in g.roles.permissions_of(role).await? {
            if let Some(permission) = g.permissions.get(&id)
                && grant_refusal(role, &permission).is_some()
            {
                g.roles.revoke(&g.witness(), role, &id).await?;
                from_role.push(id);
            }
        }
        if !from_role.is_empty() {
            g.record(
                actor,
                actions::ROLE_GRANTS_FORBIDDEN,
                Target::role(role),
                json!({ "revoked": from_role }),
            )
            .await?;
        }
        revoked.extend(from_role);
    }
    Ok(revoked)
}

/// Create a role inside the lock.
async fn create_role_locked(g: &GovernanceLock, actor: &Actor, new: NewRole) -> Result<Role> {
    let plan = Plan::current(g).await?;
    let authority = authority(g, &plan, actor).await?;
    refuse_nothing(&authority)?;
    if new.is_admin && !matches!(authority, Authority::Full) {
        return Err(Error::invalid("is_admin", admin_flag()));
    }
    let role = g.roles.create(&g.witness(), new).await?;
    g.record(
        actor,
        actions::ROLE_CREATE,
        Target::role(&role.name),
        json!({ "after": role }),
    )
    .await?;
    Ok(role)
}

/// Create a role. Only full authority creates an administrator role.
pub async fn create_role(ctx: &AppContext, actor: &Actor, new: NewRole) -> Result<Role> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    let role = create_role_locked(&lock, actor, new).await?;
    lock.release().await?;
    Ok(role)
}

/// Create a role holding `grants`, atomically: if a grant is refused, no role is created.
pub async fn create_role_with_grants(
    ctx: &AppContext,
    actor: &Actor,
    new: NewRole,
    grants: Vec<String>,
    confirmed: bool,
) -> Result<Role> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    let role = create_role_locked(&lock, actor, new).await?;
    apply_grants(
        &lock,
        actor,
        BTreeMap::from([(role.name.clone(), grants)]),
        confirmed,
        &[],
    )
    .await?;
    lock.release().await?;
    Ok(role)
}

/// Change a role's label, position or administrator flag. Errors are keyed `label`,
/// `position` and `is_admin`.
pub async fn update_role(
    ctx: &AppContext,
    actor: &Actor,
    name: &str,
    update: RoleUpdate,
) -> Result<Role> {
    require_step_up(actor)?;
    update_role_with(ctx, actor, name, update, None).await
}

/// [`update_role`], also marking the role as requiring two-step sign-in or not
/// (`two_step_required`, `None` leaves it), in the same transaction and under the same rules
/// (only administrators change it on an administrator role). Errors are also keyed
/// `two_step_required`.
pub async fn update_role_with(
    ctx: &AppContext,
    actor: &Actor,
    name: &str,
    update: RoleUpdate,
    two_step_required: Option<bool>,
) -> Result<Role> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    let g = &lock;
    let role = g.roles.get(name).await?;
    let before = Plan::current(g).await?;
    let authority = authority(g, &before, actor).await?;
    refuse_nothing(&authority)?;
    let flag_changes = update
        .is_admin
        .is_some_and(|is_admin| is_admin != role.is_admin);
    if let Authority::Limited(held) = &authority {
        if flag_changes {
            return Err(Error::invalid("is_admin", admin_flag()));
        }
        if beyond(g, &before, held, name).is_some() {
            return Err(Error::access_denied(said(role_change_beyond_actor())));
        }
        // The two-step requirement of a role an administrator holds governs administrators:
        // marking it ends their sessions, unmarking it stops asking them (F11).
        if let Some(required) = two_step_required
            && two_step::mark_changes(g, name, required).await?
            && administrator_holds(g, &before, &role).await?
        {
            return Err(Error::access_denied(said(admin_two_step_mark())));
        }
    }
    if let Some(is_admin) = update.is_admin
        && flag_changes
    {
        let mut plan = before.clone();
        for planned in &mut plan.roles {
            if planned.name == name {
                planned.is_admin = is_admin;
            }
        }
        if let Some(actor) = actor.user_id()
            && !role.locked
            && !plan.actor(g, actor).await?.is_some_and(|(admin, _)| admin)
        {
            return Err(Error::invalid("is_admin", self_demote()));
        }
        if !role.locked {
            plan.keeps_the_site(g, &before, Some("is_admin")).await?;
        }
    }
    let updated = g.roles.update(&g.witness(), name, update).await?;
    g.record(
        actor,
        actions::ROLE_UPDATE,
        Target::role(name),
        json!({ "before": role, "after": updated }),
    )
    .await?;
    if let Some(required) = two_step_required {
        two_step::set_role_requirement(g, actor, name, required).await?;
    }
    lock.release().await?;
    Ok(updated)
}

/// Delete a role, its grants and assignments. Built-in roles cannot be deleted.
/// `keep` as for [`save_grants`].
pub async fn delete_role(
    ctx: &AppContext,
    actor: &Actor,
    name: &str,
    keep: &[&str],
) -> Result<Role> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock().await?;
    let g = &lock;
    let role = g.roles.get(name).await?;
    if role.locked {
        return Err(Error::conflict(said(msg!(
            "kernel-governance-role-built-in",
            name = name
        ))));
    }
    let before = Plan::current(g).await?;
    let authority = authority(g, &before, actor).await?;
    refuse_nothing(&authority)?;
    let mut plan = before.clone();
    plan.roles.retain(|planned| planned.name != name);
    plan.grants.remove(name);
    // An administrator's account — narrowed or not — does not demote itself, asked of the
    // account (thirty-eighth review AE2) and first (thirty-ninth review AF7): deleting the
    // administrator role it holds is refused as that, before the rules of a limited actor.
    if let Some(account) = actor.user_id() {
        let was_admin = account_is_admin(g, &before, actor).await?;
        let is_admin = plan
            .actor(g, account)
            .await?
            .is_some_and(|(admin, _)| admin);
        if was_admin && !is_admin {
            return Err(Error::conflict(said(self_demote())));
        }
    }
    if let Authority::Limited(held) = &authority {
        match beyond(g, &before, held, name) {
            Some(reason) if reason == admin_roles_only_by_admins() => {
                return Err(Error::access_denied(said(admin_role_delete())));
            }
            Some(_) => return Err(Error::access_denied(said(role_change_beyond_actor()))),
            None => {}
        }
        // Deleting a role takes its two-step mark with it: for a role an administrator holds,
        // that is the unmark only full authority makes (F11; sixteenth review G9).
        if two_step::mark_changes(g, name, false).await?
            && administrator_holds(g, &before, &role).await?
        {
            return Err(Error::access_denied(said(admin_two_step_mark())));
        }
    }
    if let Some(actor) = actor.user_id()
        && !plan.keeps(g, actor, keep).await?
    {
        return Err(Error::conflict(said(self_lockout())));
    }
    plan.keeps_the_site(g, &before, None).await?;
    let grants = before.grants.get(name).cloned().unwrap_or_default();
    g.roles.delete(&g.witness(), name).await?;
    g.record(
        actor,
        actions::ROLE_DELETE,
        Target::role(name),
        json!({ "before": role, "grants": grants }),
    )
    .await?;
    lock.release().await?;
    Ok(role)
}

/// Start a sign-up ([`UserService::start_registration`]) through the gate, from the mail
/// worker's request job (seventh review X8): it creates a pending account or issues a fresh
/// confirmation link, each audited (`user.sign_up`, `user.verification_link`) as the
/// self-service actor. The notice goes to the application's notifier, after the change is
/// committed only. `earlier` is what the request found when it was counted, if it is run again
/// because its message was not delivered: then it is not recorded once more.
pub async fn start_registration(
    governance: &Governance,
    sign_up: corlith_auth::SignUp,
    earlier: Option<&corlith_auth::Standing>,
) -> Result<corlith_auth::Requested> {
    let lock = governance.lock().await?;
    let requested = lock
        .users
        .start_registration(&lock.witness(), sign_up, None, earlier)
        .await?;
    record_request(governance, &lock, &requested, earlier).await?;
    record_pruned(&lock, requested.pruned).await?;
    lock.release().await?;
    Ok(requested)
}

/// Start a password reset ([`UserService::start_password_reset`]) through the gate, from the
/// mail worker's request job: a reset link issued to an account is audited
/// (`user.reset_link`). `earlier` as in [`start_registration`].
pub async fn start_password_reset(
    governance: &Governance,
    email: &str,
    earlier: Option<&corlith_auth::Standing>,
) -> Result<corlith_auth::Requested> {
    let lock = governance.lock().await?;
    let requested = lock
        .users
        .start_password_reset(&lock.witness(), email, None, earlier)
        .await?;
    record_request(governance, &lock, &requested, earlier).await?;
    lock.release().await?;
    Ok(requested)
}

/// How many records of one self-service request action (`user.sign_up`,
/// `user.verification_link`, `user.reset_link`) one process writes one by one per hour
/// (eighth review Y9): the rest are counted and recorded together as one
/// `user.self_service_summary` row, so a flood of requests within the admission buckets does
/// not grow the hash-chained audit by a row per request.
pub const SELF_SERVICE_AUDIT_PER_HOUR: u64 = 100;

/// How many records of one self-service action about one *active* account one process writes
/// one by one per hour, beside the per-action cap (ninth review Z8). The auth flow sends an
/// address at most a few links an hour, so this is never reached by a real user's requests.
pub const SELF_SERVICE_AUDIT_PER_ACCOUNT: u64 = 10;

/// How many account ids a `user.self_service_summary` record names per action.
pub const SELF_SERVICE_SUMMARY_IDS: usize = 20;

/// The audit record of what a self-service request wrote (nothing for no write): one by one
/// up to [`SELF_SERVICE_AUDIT_PER_HOUR`] per action and hour, then counted (eighth review Y9). Once
/// for a request: one that is run again (`earlier`) replaces a link that reached nobody.
async fn record_request(
    governance: &Governance,
    lock: &GovernanceLock,
    requested: &corlith_auth::Requested,
    earlier: Option<&corlith_auth::Standing>,
) -> Result<()> {
    use corlith_auth::{RequestEffect, TokenPurpose};
    if earlier.is_some() {
        return Ok(());
    }
    let (user_id, action) = match requested.effect {
        RequestEffect::SignedUp { user_id } => (user_id, actions::USER_SIGN_UP),
        RequestEffect::LinkIssued {
            user_id,
            purpose: TokenPurpose::VerifyEmail,
        } => (user_id, actions::USER_VERIFICATION_LINK),
        RequestEffect::LinkIssued {
            user_id,
            purpose: TokenPurpose::ConfirmAddress,
        } => (user_id, actions::USER_ADDRESS_LINK),
        RequestEffect::LinkIssued { user_id, .. } => (user_id, actions::USER_RESET_LINK),
        _ => return Ok(()),
    };
    let hour = governance.clock.now().timestamp().div_euclid(3600);
    let user = lock.users.get(user_id).await?;
    let (one_by_one, earlier) = governance
        .self_service
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .count(action.name(), user.id, user.is_active(), hour);
    if let Some(earlier) = earlier {
        record_uncounted(lock, earlier).await?;
    }
    if !one_by_one {
        return Ok(());
    }
    lock.record(
        &Actor::token_holder(),
        action,
        Target::user(&user),
        json!({ "status": user.status }),
    )
    .await
}

/// Delete the unconfirmed sign-ups that are over ([`UserService::prune_sign_ups`]), and mailed
/// links that are ([`UserService::prune_links`]), through the
/// gate, on the mail module's schedule whether or not sign-up is open (seventh review X10).
/// Audited as the system when anything was deleted (`user.sign_ups_pruned`).
pub async fn prune_sign_ups(ctx: &AppContext) -> Result<u64> {
    let lock = ctx.governance.lock().await?;
    let pruned = lock.users.prune_sign_ups(&lock.witness()).await?;
    // Links whose time is over, with the addresses that waited for them.
    let links = lock.users.prune_links(&lock.witness()).await?;
    record_pruned(&lock, pruned).await?;
    // The self-service requests only counted so far (eighth review Y9).
    let uncounted = ctx
        .governance
        .self_service
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if pruned == 0 && links == 0 && uncounted.is_none() {
        // Nothing to commit: a commit would forget every cached page of the site.
        drop(lock);
        return Ok(0);
    }
    if let Some(uncounted) = uncounted {
        record_uncounted(&lock, uncounted).await?;
    }
    lock.release().await?;
    Ok(pruned)
}

/// One `user.self_service_summary` record: how many self-service request records of each
/// action were counted instead of written one by one, since `hour` began (eighth review Y9).
async fn record_uncounted(
    lock: &GovernanceLock,
    (hour, counted, samples): Uncounted,
) -> Result<()> {
    let since = chrono::DateTime::from_timestamp(hour.saturating_mul(3600), 0)
        .map(|at| at.to_rfc3339())
        .unwrap_or_default();
    lock.record(
        &Actor::system(),
        actions::USER_SELF_SERVICE_SUMMARY,
        Target::config("accounts"),
        json!({
            "since": since,
            "per_hour_one_by_one": SELF_SERVICE_AUDIT_PER_HOUR,
            "per_account_one_by_one": SELF_SERVICE_AUDIT_PER_ACCOUNT,
            "counted": counted,
            // Some of the accounts concerned, to start an investigation from.
            "accounts": samples,
        }),
    )
    .await
}

/// The audit record of deleted sign-ups that were over (nothing when none were).
async fn record_pruned(lock: &GovernanceLock, pruned: u64) -> Result<()> {
    if pruned == 0 {
        return Ok(());
    }
    lock.record(
        &Actor::system(),
        actions::USER_SIGN_UPS_PRUNED,
        Target::config("accounts"),
        json!({ "deleted": pruned }),
    )
    .await
}

/// Finish a sign-up ([`UserService::verify_email`]) through the gate: the token proves
/// the address; the account becomes active with the username and password its holder
/// chose, and wants update emails if they say so here (`updates_opt_in`). Audited. `client_ip` is
/// the requester's, for the redemption budget.
pub async fn verify_email(
    ctx: &AppContext,
    token: &str,
    username: &str,
    password: &str,
    updates_opt_in: bool,
    client_ip: Option<std::net::IpAddr>,
) -> Result<User> {
    let actor = Actor::token_holder();
    // Everything that does not need the lock comes first: the redemption budgets, a token
    // that cannot be redeemed (so a flood of bogus ones never takes, or queues for, the gate),
    // the claim that lets only one redemption of a token hash, and the hashing itself (fifth
    // review V5, seventh review X3).
    let prepared = ctx
        .users
        .prepare_verification(token, username, password, client_ip)
        .await?;
    let lock = ctx.governance.lock().await?;
    let witness = lock.witness();
    let user = lock
        .users
        .verify_email_prepared(
            &witness,
            token,
            username,
            password,
            updates_opt_in,
            prepared,
        )
        .await?;
    lock.record(
        &actor,
        actions::USER_VERIFY_EMAIL,
        Target::user(&user),
        json!({ "status": user.status }),
    )
    .await?;
    lock.release().await?;
    Ok(user)
}

/// Finish a password reset ([`UserService::reset_password`]) through the gate. Audited.
pub async fn reset_password(
    ctx: &AppContext,
    token: &str,
    password: &str,
    client_ip: Option<std::net::IpAddr>,
) -> Result<User> {
    let actor = Actor::token_holder();
    // As `verify_email`: budgets, bogus tokens, the claim and the hash, before the lock.
    let prepared = ctx.users.prepare_reset(token, password, client_ip).await?;
    let lock = ctx.governance.lock().await?;
    let user = lock
        .users
        .reset_password_prepared(&lock.witness(), token, password, prepared)
        .await?;
    lock.record(
        &actor,
        actions::USER_PASSWORD_RESET,
        Target::user(&user),
        json!({ "password_changed": true }),
    )
    .await?;
    lock.release().await?;
    Ok(user)
}

/// The authority of `actor` now, outside the lock (for reads such as an export), narrowed to
/// its ceiling ([`Actor::within`]).
pub async fn authority_now(ctx: &AppContext, actor: &Actor) -> Result<Authority> {
    Ok(actor.narrowed(match &actor.kind {
        ActorKind::Operator | ActorKind::System => Authority::Full,
        ActorKind::User(id) => {
            let principal = ctx.access.principal_for(Some(*id)).await?;
            if !principal.is_authenticated() {
                Authority::Nothing
            } else if principal.is_admin {
                Authority::Full
            } else {
                Authority::Limited(principal.permissions)
            }
        }
        ActorKind::Anonymous | ActorKind::Plugin(_) | ActorKind::TokenHolder => Authority::Nothing,
    }))
}

/// What an import decided before anything is written: what is stored, what will be before the
/// secrets sent redacted are restored (what every check reads), and exactly what the store
/// should hold after it (`documents` with those secrets restored, and every stored document the
/// actor does not administer).
struct CheckedImport {
    stored: BTreeMap<String, Value>,
    after: BTreeMap<String, Value>,
    target: BTreeMap<String, Value>,
    /// The translations an undo does not put back, by name, and why.
    left: BTreeMap<String, String>,
}

/// Which stored documents a configuration import changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ImportScope {
    /// Make the store hold exactly the documents given: a document not given is deleted (a
    /// site-local one, and one the actor does not administer, are kept).
    #[default]
    Everything,
    /// Import only the documents named — each must be among those given — and leave every other
    /// stored document as it is: nothing is deleted.
    Only(BTreeSet<String>),
    /// As [`Everything`](Self::Everything), but the stored documents named stay when they are not
    /// among those given: a deploy's import keeps what the same deploy installed (sixty-eighth
    /// review BI7).
    Keeping(BTreeSet<String>),
    /// Change the stored documents as said, and leave every other one as it is: no documents
    /// are given with it.
    Edit(crate::config_transfer::Edit),
    /// Import the documents given and delete those named that are not given, while each document
    /// named holds what is said here (`None`: is not stored): a change made since the caller read
    /// them refuses the import. Every other document stays (what a preview brings to its site).
    Exactly(BTreeMap<String, Option<Value>>),
}

impl ImportScope {
    /// The only documents the import may change (none: any).
    fn only(&self) -> Option<BTreeSet<String>> {
        match self {
            Self::Everything | Self::Keeping(_) => None,
            Self::Only(names) => Some(names.clone()),
            Self::Edit(edit) => Some(BTreeSet::from([edit.name.clone()])),
            Self::Exactly(held) => Some(held.keys().cloned().collect()),
        }
    }

    /// Refused when a document of [`Exactly`](Self::Exactly) is not `stored` as it was read, or
    /// one is given that it does not name.
    fn check_held(
        &self,
        documents: &crate::config_transfer::Documents,
        stored: &BTreeMap<String, Value>,
    ) -> Result<()> {
        let Self::Exactly(held) = self else {
            return Ok(());
        };
        if let Some(name) = documents.0.keys().find(|name| !held.contains_key(*name)) {
            return Err(Error::internal(format!("`{name}` is given and not named")));
        }
        for (name, value) in held {
            if stored.get(name) != value.as_ref() {
                return Err(Error::conflict(format!(
                    "`{name}` was changed since it was compared: nothing of the configuration was \
                     imported"
                )));
            }
        }
        Ok(())
    }

    /// The action and the summary under which an undo's document is recorded.
    fn restores(&self) -> Option<&(AuditAction, Value)> {
        match self {
            Self::Edit(crate::config_transfer::Edit {
                change: crate::config_transfer::EditChange::Restore { record, .. },
                ..
            }) => Some(record),
            _ => None,
        }
    }

    /// The documents that stay in the store only because the import names them as installed by its
    /// deploy: for its audit record (seventieth review BK4).
    fn kept(
        &self,
        documents: &crate::config_transfer::Documents,
        stored: &BTreeMap<String, Value>,
    ) -> Option<BTreeSet<String>> {
        let Self::Keeping(names) = self else {
            return None;
        };
        let mut names = names.clone();
        names.retain(|name| stored.contains_key(name) && !documents.0.contains_key(name));
        (!names.is_empty()).then_some(names)
    }

    /// What the store holds after `documents` are imported over `stored` by an actor holding
    /// `authority`.
    fn after(
        &self,
        authority: &Authority,
        documents: &crate::config_transfer::Documents,
        stored: &BTreeMap<String, Value>,
    ) -> BTreeMap<String, Value> {
        match self {
            Self::Everything => crate::config_transfer::staged(authority, documents, stored),
            Self::Keeping(names) => {
                let mut after = crate::config_transfer::staged(authority, documents, stored);
                for (name, value) in stored.iter().filter(|(name, _)| names.contains(*name)) {
                    after.entry(name.clone()).or_insert_with(|| value.clone());
                }
                after
            }
            Self::Only(_) => crate::config_transfer::overlaid(documents, stored),
            Self::Edit(edit) => {
                let mut after = crate::config_transfer::overlaid(documents, stored);
                if edit.deletes() {
                    after.remove(&edit.name);
                }
                if edit.takes_translations() {
                    after.retain(|name, _| {
                        corlith_entity::config_translation::overlay_target(name)
                            .is_none_or(|(_, original)| original != edit.name)
                    });
                }
                after
            }
            Self::Exactly(held) => {
                let mut after = crate::config_transfer::overlaid(documents, stored);
                after.retain(|name, _| !held.contains_key(name) || documents.0.contains_key(name));
                after
            }
        }
    }
}

/// Every check of an import of `documents` by an actor holding `authority`, reading `db` (the
/// gate's transaction for the import, the site's database for its dry run): the namespaces it
/// administers, plugin settings, text formats, presentations and entry forms, languages,
/// listings, stage sets, search settings and translation overlays — and the redacted secrets
/// restored from what is stored. Writes nothing, to the database or to the disk (thirty-ninth
/// review AF6: what the store should hold is computed in memory, never staged in a directory).
async fn check_import(
    ctx: &AppContext,
    db: &Db,
    authority: &Authority,
    documents: &mut crate::config_transfer::Documents,
    scope: &ImportScope,
) -> Result<CheckedImport> {
    use crate::config_transfer::{check_namespaces, check_plugin_settings, restore_secrets};
    if let ImportScope::Only(names) = scope {
        crate::config_transfer::only(documents, names)?;
    }
    refuse_nothing(authority)?;
    if let ImportScope::Edit(edit) = scope {
        // Who may change the document is decided before anything is said about it.
        check_namespaces(authority, &edit.names())?;
    }
    check_namespaces(authority, documents)?;
    let installed = ctx.plugins.manager().list().await?;
    crate::plugin_secrets::mark(&ctx.config, installed.iter().map(|plugin| &plugin.manifest));
    check_plugin_settings(ctx, db, documents, &installed).await?;
    let stored = ctx.config.on(db.clone()).list("").await?;
    // The document as it is stored now, with the one change made to it: under the lock nobody's
    // change of another part of it is undone.
    if let ImportScope::Edit(edit) = scope {
        *documents = edit.of(ctx, &stored)?;
    }
    let mut left = BTreeMap::new();
    if let ImportScope::Edit(edit) = scope
        && let Some(translations) = edit.translations()
    {
        let after = scope.after(authority, documents, &stored);
        let (kept, not_kept) =
            crate::language::configuration::restorable(ctx, authority, translations, &after)?;
        documents.0.extend(kept);
        left = not_kept;
    }
    // As the administration's forms would store them; what an undo puts back is what was stored.
    if scope.restores().is_none() {
        for (name, data) in &mut documents.0 {
            *data = ctx.config.normalised(name, data.take());
        }
    }
    scope.check_held(documents, &stored)?;
    // Text formats: widening one needs full authority, as in the admin.
    crate::text::check_import(authority, &documents.0, &stored)?;
    // **Every check below judges what the store will hold** (forty-first review AH2): the
    // documents given laid over the stored ones — so a stored document that depends on one
    // given (an entry form, a presentation, the search settings naming a field it drops) is
    // checked as a full import of the same documents would check it, whatever `scope` names.
    let after = scope.after(authority, documents, &stored);
    let mut errors = corlith_core::ValidationErrors::new();
    for (prefix, most) in ctx.config.too_many(&stored, &after) {
        errors.add(
            crate::config_transfer::FIELD,
            msg!("kernel-config-too-many", prefix = prefix, max = most),
        );
    }
    errors.into_result()?;
    // Presentations and entry forms against the subtypes they describe.
    // (What is in force now is not asked: a dry run fills no cache, which would wait for the gate.)
    let renditions = ctx.media.site_renditions().context_after(&after);
    crate::display::check_import(&ctx.display, &after, &stored, &renditions)?;
    // Languages: no prefix taking a route, no language removed that content is written in —
    // decided on what the store will hold, so a document the actor does not administer is
    // kept, never read as removed (fourteenth review E6).
    crate::language::check_import(ctx, db, &after, &stored).await?;
    // Listings: every one the store will hold against the subtypes it will hold, and the ones
    // that change against the site's paths (fifteenth review F14: not the archive alone).
    crate::listings::check_import(ctx, db, &after, &stored).await?;
    // The site's styles: fonts the theme it will have brings.
    crate::design::site::check_import(ctx, &after, &stored).await?;
    // Stage sets: against the content types and the items in their stages.
    crate::stages::config::check_import(db, &after, &stored).await?;
    // Search settings: against the subtypes they name.
    crate::search::check_import(&after, &stored)?;
    // Overlays of configuration translation: against their originals as they will be stored —
    // those given (changed as the check says) and, for an import of only some documents, the
    // stored ones whose original it changes, refused as a full import would refuse them.
    crate::language::configuration::check_import(ctx, authority, &mut documents.0, &after)?;
    let changed = scope.only();
    if let Some(names) = changed {
        let mut dependent: BTreeMap<String, Value> = stored
            .iter()
            .filter(|(name, _)| {
                !documents.0.contains_key(*name)
                    && after.contains_key(*name)
                    && corlith_entity::config_translation::overlay_target(name)
                        .is_some_and(|(_, original)| names.contains(original))
            })
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        crate::language::configuration::check_import(ctx, authority, &mut dependent, &after)?;
    }
    restore_secrets(ctx, documents, &stored)?;
    let target = scope.after(authority, documents, &stored);
    Ok(CheckedImport {
        stored,
        after,
        target,
        left,
    })
}

/// What an import of `documents` by `actor` would change, changing nothing (thirty-eighth
/// review AE3, AE5): the same step-up as the import, asked by the gate itself, and the same
/// checks, then the difference. Read-only for the database, the disk and the locks too
/// (thirty-ninth review AF6): it reads the actor's authority and the store as they are now —
/// it takes no lock of the gate's, which every change of authority waits for — and compares in
/// memory, staging nothing (stored secrets least of all). A secret document sent with a value
/// is reported as updated whatever is stored, and one sent redacted as unchanged: the report
/// never says whether a secret sent equals the one stored, which `config.export` does not show
/// the same caller. The import itself decides again, under the lock.
pub async fn preview_import(
    ctx: &AppContext,
    actor: &Actor,
    documents: crate::config_transfer::Documents,
) -> Result<corlith_entity::ImportSummary> {
    preview_import_in(ctx, actor, documents, &ImportScope::Everything).await
}

/// [`preview_import`] of an import of `scope`.
pub async fn preview_import_in(
    ctx: &AppContext,
    actor: &Actor,
    mut documents: crate::config_transfer::Documents,
    scope: &ImportScope,
) -> Result<corlith_entity::ImportSummary> {
    two_step::require_second_factor(ctx, actor).await?;
    use crate::config_transfer::on_archive;
    let authority = authority_now(ctx, actor).await?;
    let given = crate::config_transfer::secrets_given(ctx, &documents);
    let checked = check_import(ctx, &ctx.db, &authority, &mut documents, scope).await?;
    let mut summary = ctx
        .config
        .diff_values(&checked.target)
        .await
        .map_err(on_archive)?;
    // The same refusals as the import itself (sixth review W7), and its warnings.
    summary.warnings = plugins::subtype_changes(
        ctx,
        &summary.deleted,
        &summary.updated,
        &checked.stored,
        &documents.0,
    )
    .await?
    .0;
    summary.left = checked.left;
    summary
        .warnings
        .extend(crate::text::deleted_in_use(&ctx.db, &checked.stored, &summary.deleted).await?);
    for name in given {
        if !checked.target.contains_key(&name) {
            continue;
        }
        if checked.stored.contains_key(&name) && !summary.updated.contains(&name) {
            summary.updated.push(name);
        }
    }
    summary.updated.sort();
    Ok(summary)
}

/// Import configuration `documents` (see [`crate::config_transfer`] for the namespace
/// rules) through the gate: under the lock, in one transaction with its audit record and
/// with the grants of subtypes it deletes retired. With `dry_run` nothing changes and only
/// what would change is returned ([`preview_import`], the same step-up and checks). Content
/// problems are reported on the `archive` field; a document of a namespace the actor does not
/// administer is refused with access denied.
pub async fn import_config(
    ctx: &AppContext,
    actor: &Actor,
    documents: crate::config_transfer::Documents,
    dry_run: bool,
) -> Result<corlith_entity::ImportSummary> {
    import_config_in(ctx, actor, documents, dry_run, &ImportScope::Everything).await
}

/// [`import_config`] of `scope`: with [`ImportScope::Only`], the documents named and nothing
/// else (recorded with the names).
pub async fn import_config_in(
    ctx: &AppContext,
    actor: &Actor,
    mut documents: crate::config_transfer::Documents,
    dry_run: bool,
    scope: &ImportScope,
) -> Result<corlith_entity::ImportSummary> {
    if dry_run {
        return preview_import_in(ctx, actor, documents, scope).await;
    }
    // The import asks for the password itself; the second factor comes from the session's
    // recent step-up (sixteenth review G4).
    two_step::require_second_factor(ctx, actor).await?;
    use crate::config_transfer::on_archive;
    // Who may import what is decided first (and again under the lock).
    crate::config_transfer::check_namespaces(&authority_now(ctx, actor).await?, &documents)?;
    // Under the lock with the plugin state this process holds being the stored one: no
    // plugin can change (that takes the lock too) between the settings check and the write.
    let lock = plugins::lock_with_current_plugins(ctx).await?;
    let plan = Plan::current(&lock).await?;
    let authority = authority(&lock, &plan, actor).await?;
    let CheckedImport {
        stored,
        after,
        target,
        left,
    } = check_import(ctx, &lock.db(), &authority, &mut documents, scope).await?;
    let config = ctx.config.on(lock.db());
    let (mut summary, events) = config
        .import_values_deferred(&target)
        .await
        .map_err(on_archive)?;
    drop(config);
    // A subtype plugins restrict is not deleted, nor a field of it, by an import either (fifth
    // review V2, sixth review W7: the refusal rolls the whole import back with the lock); plugins
    // not running that would restrict it get the change recorded against them.
    let (warnings, changes) = plugins::subtype_changes(
        ctx,
        &summary.deleted,
        &summary.updated,
        &stored,
        &documents.0,
    )
    .await?;
    summary.warnings = warnings;
    summary.left.clone_from(&left);
    let noted = ctx.plugins.note_while_dormant(lock.db(), &changes).await?;
    // The paths the listings now stored claim, checked under the paths' write lock (fifteenth
    // review F7): a refusal rolls the import back with the lock.
    crate::listings::sync_claims(&lock.db(), &ctx.config.on(lock.db()), true).await?;
    // Grants of deleted subtypes' permissions are retired with them.
    let deleted_subtypes: BTreeSet<String> = summary
        .deleted
        .iter()
        .filter_map(|name| name.strip_prefix("subtype."))
        .map(|subtype| format!("{subtype}."))
        .collect();
    if !deleted_subtypes.is_empty() {
        lock.revoke_retired(
            actor,
            |permission| {
                deleted_subtypes
                    .iter()
                    .any(|prefix| permission.starts_with(prefix.as_str()))
            },
            "subtype deleted by a configuration import",
        )
        .await?;
    }
    // Grants of deleted text formats' permissions too (ninth review Z5): a format recreated
    // later under the same name starts with no grants, rather than reviving old ones unseen.
    let deleted_formats: BTreeSet<String> = summary
        .deleted
        .iter()
        .filter_map(|name| name.strip_prefix(crate::text::FORMAT_PREFIX))
        .map(|format| format!("{}{format}.use", crate::text::FORMAT_PREFIX))
        .collect();
    if !deleted_formats.is_empty() {
        lock.revoke_retired(
            actor,
            |permission| deleted_formats.contains(permission),
            "text format deleted by a configuration import",
        )
        .await?;
    }
    // Items of newly staged content types settle into their stages; removed moves' grants go.
    crate::stages::config::after_import(&lock, actor, &after, &stored).await?;
    // Removed languages' configuration translations go with them (seventeenth review H11).
    crate::language::after_import(&ctx.config.on(lock.db()), &after, &stored).await?;
    // Grants of removed languages' translate permissions too (thirteenth review D19).
    let retired_languages = crate::language::retired_by_import(&after, &stored);
    if !retired_languages.is_empty() {
        lock.revoke_retired(
            actor,
            |permission| retired_languages.contains(permission),
            "language removed by a configuration import",
        )
        .await?;
    }
    // The formats' permissions as imported, and grants they now forbid revoked, in this
    // transaction (ninth review Z6).
    if summary
        .created
        .iter()
        .chain(&summary.updated)
        .chain(&summary.deleted)
        .any(|name| name.starts_with(crate::text::FORMAT_PREFIX))
    {
        ctx.text.declare_from(lock.db()).await?;
        revoke_forbidden_locked(&lock, actor).await?;
    }
    let kept = scope.kept(&documents, &stored);
    if let Some((action, summary)) = scope.restores() {
        // One document put back: recorded as its change by hand is, so that it reads, is read by
        // and is undone like one; with the translations that came back, stayed out or went.
        let name = scope.only().and_then(|names| names.into_iter().next());
        let name = name.as_deref().unwrap_or_default();
        let held = if documents.0.contains_key(name) {
            &documents.0
        } else {
            &stored
        };
        let translations = crate::language::configuration::of_document(held, name);
        let mut summary =
            crate::language::configuration::with(summary.clone(), name, &translations);
        if !left.is_empty() {
            summary["translations_left"] = json!(left.keys().collect::<Vec<_>>());
        }
        lock.record(actor, *action, Target::config(name), summary)
            .await?;
    } else if !summary.is_empty() || kept.is_some() {
        lock.record(
            actor,
            actions::CONFIG_IMPORT,
            Target::config("configuration"),
            json!({
                "created": summary.created,
                "updated": summary.updated,
                "deleted": summary.deleted,
                "only": scope.only(),
                "kept": kept,
            }),
        )
        .await?;
    }
    lock.release().await?;
    drop(noted);
    // After the commit: other readers see the new structure when the events arrive.
    events.fire().await;
    ctx.entity_access.sync_permissions().await?;
    let formats: Vec<String> = [&summary.created, &summary.updated, &summary.deleted]
        .into_iter()
        .flatten()
        .filter(|name| name.starts_with(crate::text::FORMAT_PREFIX))
        .cloned()
        .collect();
    if !formats.is_empty() {
        crate::text::after_change(ctx, &formats).await;
    }
    if [&summary.created, &summary.updated, &summary.deleted]
        .into_iter()
        .flatten()
        .any(|name| name == crate::renditions::DOCUMENT)
    {
        ctx.media.renditions_changed(ctx).await;
    }
    // Counted once the lock is released: it reads every item of the types with formatted text,
    // and every other change would wait (seventy-ninth review BT14). The import is done by now,
    // so a count that fails is noted and does not fail it.
    match crate::text::deleted_in_use(&ctx.db, &stored, &summary.deleted).await {
        Ok(warnings) => summary.warnings.extend(warnings),
        Err(error) => {
            tracing::warn!(%error, "the content written in the deleted text formats could not be counted");
        }
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    tokio::task_local! {
        /// Where a change made inside it reports its transaction's bound on lock waits as it
        /// stands once its change hooks ran ([`after_change_hooks`]).
        static LOCK_WAIT_AFTER_HOOKS: Arc<std::sync::Mutex<Option<String>>>;
    }

    tokio::task_local! {
        /// The deadline of the change hooks of the changes this task makes
        /// ([`super::change_hooks_deadline`]).
        pub(super) static HOOKS_DEADLINE: std::time::Duration;
    }

    /// An import that deletes a text format counts the content written in it once its lock is
    /// released: another change goes through while it counts (seventy-ninth review BT14).
    #[corlith_db::test]
    async fn an_import_that_counts_content_keeps_no_other_change_waiting(db: Db) {
        use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let operator = Actor::testing_operator();
        let name = |name: &str| Identifier::new(name).expect("a name");
        let note = Subtype::new(name("content"), name("note"), "Note").with_field(
            FieldDefinition::new(name("body"), "Body", name("formatted_text")),
        );
        ctx.entity_access
            .create_subtype(&operator, note)
            .await
            .expect("subtype");
        let mut mine = corlith_text::TextFormat::basic().expect("built in");
        mine.name = name("mine");
        mine.label = "Mine".to_owned();
        let without = crate::config_transfer::export_documents(ctx, &operator)
            .await
            .expect("exports");
        let mut with = without.clone();
        let mine = serde_json::to_value(&mine).expect("JSON");
        with.insert("text.format.mine".to_owned(), mine);
        let documents = crate::config_transfer::Documents;
        import_config(ctx, &operator, documents(with), false)
            .await
            .expect("imported");
        let mut data = EntityData::new("A note");
        data.fields.insert(
            "body".to_owned(),
            json!({ "value": "one", "format": "mine" }),
        );
        let note = NewEntity::new(name("content"), name("note"), data);
        crate::text::as_site(ctx.entities.create(note, RevisionMeta::default()))
            .await
            .expect("a note");
        let count = Arc::new(tokio::sync::Barrier::new(2));
        let import = crate::text::COUNT.scope(
            Arc::clone(&count),
            import_config(ctx, &operator, documents(without), false),
        );
        let meanwhile = async {
            count.wait().await;
            let role = NewRole {
                name: "other".to_owned(),
                label: "Other".to_owned(),
                ..NewRole::default()
            };
            let change = create_role(ctx, &operator, role);
            let changed = tokio::time::timeout(std::time::Duration::from_secs(10), change).await;
            count.wait().await;
            changed
        };
        let (imported, changed) = tokio::join!(import, meanwhile);
        let changed = changed.expect("BT14: the import held the lock while it counted");
        changed.expect("a role");
        let imported = imported.expect("imported");
        let told = |warning: &String| warning.contains("mine");
        assert!(imported.warnings.iter().any(told), "{imported:?}");
    }

    /// The bound on lock waits of the connection `db` runs on, as the server reports it (`None`
    /// on SQLite, which has none).
    async fn lock_wait_setting(db: &Db) -> Option<String> {
        let sql = match db.dialect() {
            corlith_db::Dialect::Postgres => "current_setting('lock_timeout')",
            corlith_db::Dialect::MySql => "CAST(@@SESSION.innodb_lock_wait_timeout AS CHAR)",
            corlith_db::Dialect::Sqlite => return None,
        };
        let (value,): (String,) = db
            .fetch_one(
                &Query::select()
                    .expr(
                        corlith_db::frag(
                            db.dialect(),
                            sql,
                            std::iter::empty::<corlith_db::sea_query::Value>(),
                        )
                        .expect("sql"),
                    )
                    .to_owned(),
            )
            .await
            .expect("read");
        Some(value)
    }

    /// Called by every change once its change hooks ran and its own bound was restored: inside
    /// [`LOCK_WAIT_AFTER_HOOKS`], it reads the transaction's bound there. Nothing outside such a
    /// test reads anything.
    pub(super) async fn after_change_hooks(db: &Db) {
        if let Ok(seen) = LOCK_WAIT_AFTER_HOOKS.try_with(Arc::clone) {
            let setting = lock_wait_setting(db).await;
            *seen.lock().expect("not poisoned") = setting;
        }
    }

    /// Twenty-eighth review, missing test 3: once a change's hooks ran (each lock wait bounded
    /// by [`CHANGE_HOOK_LIMIT`]), the change's own bound — none, for a change taken with
    /// [`Governance::lock`] — is restored before what follows in its transaction (the cache's
    /// sequence row, the decision epoch): a revocation's last writes wait as they did before
    /// the hooks were bounded. Read inside the transaction, before the commit.
    #[corlith_db::test]
    async fn the_bound_on_lock_waits_is_restored_after_the_change_hooks(db: Db) {
        let app = crate::AppBuilder::testing(db.clone())
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let Some(default) = lock_wait_setting(&db).await else {
            return; // SQLite: a writer waits for the one write lock, whatever the bound.
        };
        let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hook_ran = Arc::clone(&ran);
        ctx.governance
            .on_change(Arc::new(move |_: Db, _: Vec<String>| {
                hook_ran.store(true, std::sync::atomic::Ordering::SeqCst);
                Box::pin(async { Ok(()) })
            }));
        let seen = Arc::new(std::sync::Mutex::new(None));
        LOCK_WAIT_AFTER_HOOKS
            .scope(Arc::clone(&seen), async {
                let lock = ctx.governance.lock().await.expect("the gate");
                lock.record(
                    &Actor::system(),
                    actions::SITE_KEY_RESET,
                    Target::config("probe"),
                    serde_json::json!({}),
                )
                .await
                .expect("recorded");
                lock.release().await.expect("released");
            })
            .await;
        assert!(
            ran.load(std::sync::atomic::Ordering::SeqCst),
            "the hooks ran"
        );
        let seen = seen.lock().expect("not poisoned").clone();
        assert_eq!(
            seen.as_deref(),
            Some(default.as_str()),
            "the hooks' bound on lock waits outlived them in the change's transaction"
        );
    }

    /// Twenty-eighth review U5: the change hooks together are bounded between two of them —
    /// once they have taken the deadline the next is not begun and the change fails — and none
    /// is cut short.
    #[corlith_db::test]
    async fn change_hooks_past_their_deadline_fail_the_change_between_two_hooks(db: Db) {
        let ran = Arc::new(std::sync::Mutex::new(Vec::new()));
        let hook = |name: &'static str, pause: std::time::Duration| {
            let ran = Arc::clone(&ran);
            ChangeHook(Arc::new(move |_: Db, _: Vec<String>| {
                let ran = Arc::clone(&ran);
                Box::pin(async move {
                    tokio::time::sleep(pause).await;
                    ran.lock().expect("not poisoned").push(name);
                    Ok(())
                })
            }))
        };
        let hooks = [
            hook("slow", std::time::Duration::from_millis(200)),
            hook("next", std::time::Duration::ZERO),
        ];
        let actions = ["probe".to_owned()];
        let outcome =
            run_change_hooks(&hooks, &db, &actions, std::time::Duration::from_millis(50)).await;
        assert!(outcome.is_err(), "U5: hooks past their deadline passed");
        assert_eq!(
            *ran.lock().expect("not poisoned"),
            ["slow"],
            "U5: the slow hook was cut short, or the next was begun past the deadline"
        );
        ran.lock().expect("not poisoned").clear();
        run_change_hooks(&hooks, &db, &actions, CHANGE_HOOKS_DEADLINE)
            .await
            .expect("within the deadline");
        assert_eq!(*ran.lock().expect("not poisoned"), ["slow", "next"]);
    }

    /// Twenty-ninth review V8: the deadline holds through the gate itself — two hooks
    /// registered on the application, a change released past the deadline — not only when the
    /// function is called directly: the second hook is not begun, the change fails and is rolled
    /// back (its record is not there); within the deadline both run and the change stands.
    #[corlith_db::test]
    async fn a_change_whose_hooks_pass_their_deadline_is_rolled_back_by_the_gate(db: Db) {
        let app = crate::AppBuilder::testing(db.clone())
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let ran = Arc::new(std::sync::Mutex::new(Vec::new()));
        for (name, pause) in [
            ("slow", std::time::Duration::from_millis(300)),
            ("next", std::time::Duration::ZERO),
        ] {
            let ran = Arc::clone(&ran);
            ctx.governance
                .on_change(Arc::new(move |_: Db, recorded: Vec<String>| {
                    let ran = Arc::clone(&ran);
                    Box::pin(async move {
                        if recorded
                            .iter()
                            .any(|action| action == actions::CACHE_CLEAR.name())
                        {
                            tokio::time::sleep(pause).await;
                            ran.lock().expect("not poisoned").push(name);
                        }
                        Ok(())
                    })
                }));
        }
        let change = |probe: &'static str| async move {
            let lock = ctx.governance.lock().await.expect("the gate");
            lock.record(
                &Actor::system(),
                actions::CACHE_CLEAR,
                Target::cache(probe),
                serde_json::json!({}),
            )
            .await
            .expect("recorded");
            lock.release().await
        };
        let recorded = |probe: &'static str| async move {
            crate::governance::audit_log(
                ctx,
                &crate::governance::AuditQuery {
                    search: Some(probe.to_owned()),
                    limit: 10,
                    ..crate::governance::AuditQuery::default()
                },
            )
            .await
            .expect("log")
            .total
        };
        let late = HOOKS_DEADLINE
            .scope(std::time::Duration::from_millis(100), change("late-probe"))
            .await;
        assert!(late.is_err(), "V8: a change past its hooks' deadline stood");
        assert_eq!(
            *ran.lock().expect("not poisoned"),
            ["slow"],
            "V8: the next hook was begun past the deadline"
        );
        assert_eq!(
            recorded("late-probe").await,
            0,
            "V8: the change was not rolled back"
        );
        ran.lock().expect("not poisoned").clear();
        change("timely-probe").await.expect("within the deadline");
        assert_eq!(*ran.lock().expect("not poisoned"), ["slow", "next"]);
        assert_eq!(recorded("timely-probe").await, 1);
    }

    /// Twenty-ninth review V1, through the record site (thirtieth review): a failed operation's
    /// record — written by `run_action`, read by its readers (here a holder of
    /// `media.administer`) — names the error's kind, never its text, which may carry a value they
    /// are not shown elsewhere. Thirtieth review W6: the text is kept in a second record on the
    /// same target, which an administrator reads and the action's readers see only as redacted.
    #[corlith_db::test]
    async fn a_failed_operations_record_names_the_errors_kind_only(db: Db) {
        let app = crate::AppBuilder::testing(db.clone())
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let file_reader = corlith_auth::Principal::anonymous([crate::media::MEDIA_ADMINISTER]);
        let administrator = corlith_auth::Principal {
            is_admin: true,
            ..corlith_auth::Principal::anonymous(Vec::<String>::new())
        };
        let newest = |reader: &corlith_auth::Principal| {
            let reader = reader.clone();
            async move {
                audit::audit_log_for(
                    ctx,
                    &reader,
                    &AuditQuery {
                        limit: 2,
                        ..AuditQuery::default()
                    },
                )
                .await
                .expect("read")
                .entries
            }
        };
        for (index, (error, kind)) in [
            (
                Error::invalid("path", "/embargoed-merger is taken"),
                "validation",
            ),
            (
                Error::conflict("duplicate key /embargoed-merger"),
                "conflict",
            ),
            (
                Error::internal("sending failed: 550 smtp.example.org"),
                "internal",
            ),
            (Error::not_found("/embargoed-merger"), "not_found"),
        ]
        .into_iter()
        .enumerate()
        {
            let text = error.to_string();
            let failed: Result<()> = run_media_action(
                ctx,
                &Actor::testing_operator(),
                crate::media::MEDIA_ADMINISTER,
                audit::actions::MEDIA_DELETE,
                &format!("file-{index}"),
                json!({ "file": index }),
                || async { Err(error) },
                |_| json!({}),
            )
            .await;
            assert_eq!(failed.expect_err("failed").code(), kind);
            let read = newest(&administrator).await;
            if kind != "internal" {
                // Thirty-first review X4: a refusal writes what it wrote before the thirtieth
                // review — the attempt and the failure, no detail.
                assert_eq!(read[0].action, "media.delete", "{read:?}");
                assert_eq!(read[0].summary["phase"], json!("failed"));
                assert_eq!(read[1].action, "media.delete", "{read:?}");
                assert_eq!(read[1].summary["phase"], json!("attempted"));
                continue;
            }
            // The action's reader: the failure's kind, and a detail record they cannot read.
            let read = newest(&file_reader).await;
            let [detail, record] = read.as_slice() else {
                panic!("two records: {read:?}");
            };
            assert_eq!(record.action, "media.delete");
            assert_eq!(
                record.summary,
                json!({ "phase": "failed", "file": index, "error": kind })
            );
            assert_eq!(detail.action, "audit.failure_detail");
            assert!(detail.redacted && detail.summary == Value::Null && detail.target.is_empty());
            let shown = serde_json::to_string(&read).expect("json");
            assert!(
                !shown.contains("embargoed") && !shown.contains("smtp"),
                "V1: an error's text reached the action's readers: {shown}"
            );
            // An administrator: the text, in the hash chain.
            let read = newest(&administrator).await;
            assert_eq!(
                read[0].summary,
                json!({ "action": "media.delete", "error": kind, "origin": "unverified", "text": text }),
                "W6"
            );
            assert_eq!(read[0].target, read[1].target);
        }
        assert!(crate::governance::verify_audit_chain(ctx).await.is_ok());
    }

    #[test]
    fn restricted_permissions_and_the_implicit_roles() {
        let open = Permission::new("p", "a.b", "Open");
        let restricted = Permission::new("p", "a.c", "Restricted").restricted();
        assert_eq!(grant_refusal(ANONYMOUS_ROLE, &open), None);
        assert_eq!(
            grant_refusal(ANONYMOUS_ROLE, &restricted),
            Some(anonymous_restricted())
        );
        assert_eq!(grant_refusal(AUTHENTICATED_ROLE, &restricted), None);
        assert!(needs_confirmation(AUTHENTICATED_ROLE, &restricted));
        assert!(!needs_confirmation(AUTHENTICATED_ROLE, &open));
        assert!(!needs_confirmation("editor", &restricted));
    }

    #[test]
    fn implicit_roles_are_not_assignable() {
        let role = |name: &str| Role {
            name: name.to_owned(),
            label: name.to_owned(),
            position: 0,
            is_admin: false,
            locked: false,
        };
        let roles = [
            role(ANONYMOUS_ROLE),
            role(AUTHENTICATED_ROLE),
            role("editor"),
        ];
        let names: Vec<&str> = assignable(&roles).map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["editor"]);
        let mut errors = ValidationErrors::new();
        check_assignable(&roles, &["editor".into(), "anonymous".into()], &mut errors);
        assert_eq!(errors.get("roles").len(), 1);
    }

    #[test]
    fn require_step_up_refuses_a_user_actor_without_origin() {
        let id = Uuid::now_v7();
        let refused = |actor: &Actor| matches!(require_step_up(actor), Err(Error::Validation(errors)) if !errors.get(STEP_UP_FIELD).is_empty());
        // An account's actor that states nothing is held to a session's rule (seventeenth
        // review H3): a request path that forgets its origin is refused, never exempt.
        assert!(refused(&Actor::user(id)));
        let session = Origin {
            session: Some("digest".to_owned()),
            bearer: Bearer::Session,
            ..Origin::default()
        };
        assert!(refused(&Actor::user(id).from_origin(session.clone())));
        // An origin without a session states nothing either.
        assert!(refused(&Actor::user(id).from_origin(Origin::default())));
        let token = Origin {
            bearer: Bearer::Token,
            ..Origin::default()
        };
        assert!(refused(&Actor::user(id).from_origin(token)));
        // A stepped-up session, code with no one present said so, and actors that are no
        // account pass.
        let stepped_up = Origin {
            stepped_up: true,
            ..session
        };
        assert!(!refused(&Actor::user(id).from_origin(stepped_up)));
        assert!(!refused(&Actor::unattended(id)));
        assert!(!refused(&Actor::testing_operator()));
        assert!(!refused(&Actor::system()));
        assert!(!refused(&Actor::plugin(
            Identifier::new("p").expect("name")
        )));
        // Giving an unattended actor a request's origin takes the exemption away.
        assert!(refused(
            &Actor::unattended(id).from_origin(Origin::default())
        ));
    }

    #[test]
    fn actors_and_sources() {
        let id = Uuid::now_v7();
        assert_eq!(Actor::user(id).user_id(), Some(id));
        assert_eq!(Actor::user(id).source(), Source::Admin);
        assert_eq!(Actor::testing_operator().source(), Source::Cli);
        assert!(Actor::testing_operator().is_unlimited() && Actor::system().is_unlimited());
        assert!(!Actor::user(id).is_unlimited());
        let plugin = Actor::plugin(Identifier::new("p").expect("name"));
        assert_eq!(plugin.source(), Source::Plugin);
        assert_eq!(plugin.user_id(), None);
        assert_eq!(
            Actor::testing_operator().via(Source::Import).source(),
            Source::Import
        );
        assert_eq!(
            Actor::principal(&corlith_auth::Principal::default()).user_id(),
            None
        );
        for source in Source::ALL {
            assert!(!source.as_str().is_empty());
        }
        assert_eq!(Actor::system().to_string(), "system");
        assert_eq!(truncate("abcdef", 3), "abc");
    }
    /// Thirty-ninth review AF5 (exploit): outside a request's scope — a task spawned from one, a
    /// job, a deferred event — the actor of a principal's change fell back to the account's own
    /// whole actor: no ceiling (a token's scope lost), no binding, attributed like an admin page.
    /// Now it is a detached actor: held to the principal's permissions, refused every step-up,
    /// recorded as `unattended`. Inside a scope of the same account it is the scope's actor;
    /// inside one of another account it is detached too.
    #[tokio::test]
    async fn no_request_actor_falls_back_to_the_whole_account() {
        let id = Uuid::now_v7();
        let principal = corlith_auth::Principal {
            user: Some(corlith_auth::UserSummary {
                id,
                username: "someone".to_owned(),
                email: "someone@example.com".to_owned(),
            }),
            permissions: ["content.view_published".to_owned()].into_iter().collect(),
            ..corlith_auth::Principal::default()
        };
        let detached = request_actor(&principal);
        assert_eq!(detached.user_id(), Some(id));
        assert!(
            !detached.is_unnarrowed_self(id),
            "held to the principal's permissions"
        );
        assert_eq!(detached.source(), Source::Unattended);
        assert!(
            require_step_up(&detached).is_err(),
            "never a change of authority"
        );
        assert!(detached.refuse_unbound_authority().is_err());
        let scoped = Actor::for_request(
            &principal,
            Origin {
                bearer: Bearer::Token,
                token: Some(Uuid::now_v7()),
                ..Origin::default()
            },
            Source::Api,
        );
        let inside = acting_for_request(scoped.clone(), &principal, async {
            request_actor(&principal)
        })
        .await;
        // Handed out to record: bound never to change authority (forty-second review AI6).
        assert_eq!(inside, scoped.clone().bound_to(false, true));
        let other = Actor::user(Uuid::now_v7());
        let elsewhere =
            acting_for_request(other, &principal, async { request_actor(&principal) }).await;
        assert_eq!(elsewhere.source(), Source::Unattended);
        assert!(!elsewhere.is_unnarrowed_self(id));
        // A visitor who is not signed in is no one, inside a scope or out.
        let anonymous = request_actor(&corlith_auth::Principal::default());
        assert_eq!(anonymous.user_id(), None);
    }

    /// Forty-first review AH6 (exploit): inside a scope whose actor has no account — the
    /// operator's, around every command-line tool half — a visitor's principal (no account
    /// either) matched it, and its change was recorded as the operator's. And inside a session's
    /// scope, a service that asked got a copy of the session's actor with its step-up, which it
    /// could hand to a gate function. No account matches nothing; an account matches only the
    /// principal its request resolved (its credential: a token's scope is not its session's);
    /// and what is handed out can record, never step up.
    #[tokio::test]
    async fn ah6_the_request_actor_is_never_another_callers_or_stepped_up() {
        let operator_principal = corlith_auth::Principal {
            is_admin: true,
            ..corlith_auth::Principal::default()
        };
        let visitor = corlith_auth::Principal::default();
        let inside = acting_for_request(Actor::testing_operator(), &operator_principal, async {
            request_actor(&visitor)
        })
        .await;
        assert!(!inside.is_operator(), "a visitor is not the operator");
        assert_eq!(inside.user_id(), None);
        let operator = acting_for_request(Actor::testing_operator(), &operator_principal, async {
            request_actor(&operator_principal)
        })
        .await;
        assert!(!operator.is_operator(), "no account matches nothing");
        // A session that stepped up: the account's change is recorded with its origin, but what
        // is handed out has no step-up to pass a gate with.
        let id = Uuid::now_v7();
        let session_principal = corlith_auth::Principal {
            user: Some(corlith_auth::UserSummary {
                id,
                username: "ada".to_owned(),
                email: "ada@example.com".to_owned(),
            }),
            is_admin: true,
            ..corlith_auth::Principal::default()
        };
        let stepped_up = Actor::user(id)
            .from_origin(Origin::testing(Bearer::Session, true).with_session("0123456789abcdef"));
        require_step_up(&stepped_up).expect("the session stepped up");
        let handed = acting_for_request(stepped_up.clone(), &session_principal, async {
            request_actor(&session_principal)
        })
        .await;
        assert_eq!(handed.user_id(), Some(id));
        assert_eq!(handed.origin().bearer(), Bearer::Session);
        assert!(
            !handed.origin().stepped_up(),
            "the step-up stays with the request"
        );
        assert!(require_step_up(&handed).is_err());
        // The same account through another credential (a token's narrowed principal) is not the
        // session's request.
        let token_principal = corlith_auth::Principal {
            is_admin: false,
            permissions: ["content.view_published".to_owned()].into_iter().collect(),
            ..session_principal.clone()
        };
        let other = acting_for_request(stepped_up, &session_principal, async {
            request_actor(&token_principal)
        })
        .await;
        assert_eq!(
            other.source(),
            Source::Unattended,
            "detached, not the session's"
        );
        assert!(!other.is_unnarrowed_self(id));
    }

    /// Forty-second review AI6 (exploit): what `request_actor` and `author_of` hand out was
    /// stripped of a step-up, a password and a witness only; an actor that passes a step-up gate
    /// without any of them — the operator, the system, an account's unattended actor (the
    /// schedule runner's scope) — was handed out whole, and passed every gate. What is handed out
    /// records and never acts: every step-up gate refuses it, whoever it is; the other direction,
    /// it still records as itself.
    #[tokio::test]
    async fn ai6_what_is_handed_out_to_record_passes_no_gate() {
        let id = Uuid::now_v7();
        let account = corlith_auth::Principal {
            user: Some(corlith_auth::UserSummary {
                id,
                username: "ada".to_owned(),
                email: "ada@example.com".to_owned(),
            }),
            ..corlith_auth::Principal::default()
        };
        let operator = corlith_auth::Principal {
            is_admin: true,
            ..corlith_auth::Principal::default()
        };
        for (who, actor, principal) in [
            ("the operator", Actor::testing_operator(), &operator),
            ("the system", Actor::system(), &operator),
            (
                "a schedule's unattended account",
                Actor::unattended(id).via(Source::System),
                &account,
            ),
        ] {
            require_step_up(&actor).unwrap_or_else(|error| panic!("{who} itself passes: {error}"));
            let authored = authoring(&actor, principal, async { author_of(principal) }).await;
            assert!(
                require_step_up(&authored).is_err(),
                "{who}: the author handed out passes no gate"
            );
            assert_eq!(
                authored.attribution().kind,
                actor.attribution().kind,
                "{who}: it records as itself"
            );
        }
        // The schedule runner's scope: an account's unattended actor with its principal.
        let scoped =
            acting_for_request(Actor::unattended(id).via(Source::System), &account, async {
                request_actor(&account)
            })
            .await;
        assert_eq!(scoped.user_id(), Some(id), "it records as the account");
        assert!(
            require_step_up(&scoped).is_err(),
            "the request's actor handed out passes no gate"
        );
    }

    #[test]
    fn the_english_constants_are_the_messages_wording() {
        for (constant, message) in [
            (ANONYMOUS_RESTRICTED, anonymous_restricted()),
            (AUTHENTICATED_RESTRICTED, authenticated_restricted()),
            (LAST_ADMIN, last_admin()),
            (SELF_BLOCK, self_block()),
            (SELF_DELETE, self_delete()),
            (SELF_DEMOTE, self_demote()),
            (SELF_LOCKOUT, self_lockout()),
            (ADMIN_FLAG, admin_flag()),
            (LAST_ROLE_ADMINISTRATOR, last_role_administrator()),
            (ADMIN_ROLES_ONLY_BY_ADMINS, admin_roles_only_by_admins()),
            (ROLE_BEYOND_ACTOR, role_beyond_actor()),
            (ADMIN_ACCOUNT, admin_account()),
            (ACCOUNT_BEYOND_ACTOR, account_beyond_actor()),
            (ADMIN_ROLE_DELETE, admin_role_delete()),
            (ROLE_CHANGE_BEYOND_ACTOR, role_change_beyond_actor()),
            (ADMIN_TWO_STEP_MARK, admin_two_step_mark()),
            (NOT_HELD, not_held()),
            (RESTRICTED_BY_ADMINS, restricted_by_admins()),
            (REVOKE_NOT_HELD, revoke_not_held()),
            (ENROLMENT_CREDENTIALS, enrolment_credentials()),
            (STEP_UP_NEEDED, step_up_needed()),
            (REVOKE_RESTRICTED_BY_ADMINS, revoke_restricted_by_admins()),
            (NO_AUTHORITY, no_authority()),
            (PENDING_ONLY_BY_SIGN_UP, pending_only_by_sign_up()),
            (PENDING_NO_ROLES, pending_no_roles()),
        ] {
            assert_eq!(Text::from(message).as_str(), constant);
        }
    }
}
