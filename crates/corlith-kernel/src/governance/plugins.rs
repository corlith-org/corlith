//! **Plugin trust and capability consent through the authority gate** (fourth review F2).
//!
//! Installing (or staging), approving, rejecting, enabling (with the capabilities granted),
//! disabling, uninstalling, activating or rolling back a plugin, changing its settings and
//! revoking a publisher key are authority changes. Each runs under the gate's lock, with
//! the plugin store writing in the lock's transaction ([`crate::Plugins::in_gate`]), and
//! writes an audit record in that same transaction: the change and its record commit
//! together or not at all.
//!
//! # Rules
//!
//! * **Who.** The command line ([`Actor::operator`]) and the installer have full
//!   authority (audited). A signed-in administrator has full authority; any other active
//!   user must hold `plugin.administer` ([`super::PLUGIN_ADMINISTER`]) and is *limited*.
//!   Plugins, visitors and token holders have none.
//! * **Granting a capability confers authority.** A limited actor may grant a plugin only
//!   capabilities whose permissions it holds itself, as [`capability_permissions`] maps
//!   them; anything without a clean mapping is granted by administrators only. This holds
//!   for enabling and approving (the capabilities granted) and for activating or rolling
//!   back to a version (the capabilities that version runs with).
//! * **Step-up.** Enabling and approving a plugin, and revoking a publisher key, need the
//!   signed-in user's password re-entered ([`crate::step_up`]), checked here, before the
//!   lock is taken.
//! * **Revoking a publisher key** needs full authority. The revocation is also written to
//!   the plugin directory ([`crate::plugins::REVOCATION_FILE`]), outside the database, and
//!   restored into the plugin manager at startup ([`restore_revocations`]): emptying the
//!   publisher ledger cannot lift it (fourth review F6).
//! * **Settings.** Every value is checked against the plugin's manifest; secret values are
//!   recorded as redacted.
//! * **Removed restrictions.** Enabling and approving must acknowledge, item for item, the
//!   restrictions the change removes ([`PluginReview::removed_restrictions`]); the audit record
//!   lists them.
//! * **Running a version that removes restrictions** (enable, approve, activate, roll back)
//!   needs full authority whenever the change's removed restrictions are not empty
//!   ([`authority_to_run`], sixth review W1), on top of the step-up and the acknowledgement.
//! * **Disabling and uninstalling** a security-critical plugin need a confirmation naming
//!   every restriction removed *and* bound to the version and consent digest shown
//!   ([`crate::Plugins::check_removal`]); the plugin manager refuses a stale one.
//! * **Recovery** ([`recover_version`]) runs an earlier version of a held plugin despite its
//!   revoked signer: full authority only, password re-entered, the manager's
//!   [`RecoveryRecord`] is the audit record (`plugin.recover`).
//! * **Background work** ([`maintain`], run by [`spawn_watch`]) rolls back versions that fail
//!   their probation and activates releases that have soaked (`plugins.release_age`), each
//!   audited as the system's in the transaction of the change.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Error, Identifier, Message, Result, ValidationErrors, msg};
use corlith_plugin::{
    Capability, InstallPolicy, InstalledPlugin, ProbationEvent, RecoveryDecision, RecoveryRecord,
};
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::actions;
use super::{
    Actor, Authority, GovernanceLock, PLUGIN_ADMINISTER, Plan, Target, authority, named_reason,
    no_authority, said,
};
use crate::access::{subtype_permission, view_permission};
use crate::context::AppContext;
use crate::host::{config_prefix, kv_namespace};
use crate::plugins::{
    InGate, RemovalConfirmation, key_fingerprint, mirror_revocation, stale_state,
};
use crate::step_up::{self, StepUp};

/// Why a publisher key revocation is refused to a non-administrator.
pub const REVOKE_KEY_ADMIN_ONLY: &str = "Only administrators can revoke a publisher key.";
/// Why recovering a version is refused to a non-administrator.
pub const RECOVER_ADMIN_ONLY: &str = "Only administrators can recover a plugin version.";
/// Why a limited actor may not administer plugins at all.
pub const NOT_A_PLUGIN_ADMINISTRATOR: &str = "You cannot administer plugins.";
/// Why a limited actor may not grant a capability without a permission mapping.
pub const CAPABILITY_ADMINS_ONLY: &str = "only administrators can grant it";
/// The field of the password re-entered for a step-up.
pub const PASSWORD_FIELD: &str = "password";
pub const PASSWORD_REQUIRED: &str = "Enter your current password to confirm this change.";
pub const WRONG_PASSWORD: &str = "This is not your current password.";

/// The message of [`REVOKE_KEY_ADMIN_ONLY`], shown in the language of the request.
pub fn revoke_key_admin_only() -> Message {
    msg!("kernel-plugins-revoke-key-admin-only")
}

/// The message of [`RECOVER_ADMIN_ONLY`], shown in the language of the request.
pub fn recover_admin_only() -> Message {
    msg!("kernel-plugins-recover-admin-only")
}

/// The message of [`NOT_A_PLUGIN_ADMINISTRATOR`], shown in the language of the request.
pub fn not_a_plugin_administrator() -> Message {
    msg!("kernel-plugins-not-a-plugin-administrator")
}

/// The message of [`CAPABILITY_ADMINS_ONLY`], shown in the language of the request.
pub fn capability_admins_only() -> Message {
    msg!("kernel-plugins-capability-admins-only")
}

/// The message of [`PASSWORD_REQUIRED`], shown in the language of the request.
pub fn password_required() -> Message {
    msg!("kernel-plugins-password-required")
}

/// The message of [`WRONG_PASSWORD`], shown in the language of the request.
pub fn wrong_password() -> Message {
    msg!("kernel-plugins-wrong-password")
}

/// The message of [`REMOVING_RESTRICTIONS_ADMIN_ONLY`], shown in the language of the request.
pub fn removing_restrictions_admin_only() -> Message {
    msg!("kernel-plugins-removing-restrictions-admin-only")
}

/// The message of [`REMOVAL_ADMIN_ONLY`], shown in the language of the request.
pub fn removal_admin_only() -> Message {
    msg!("kernel-plugins-removal-admin-only")
}

/// The message of [`LEDGER_ADOPT_ADMIN_ONLY`], shown in the language of the request.
pub fn ledger_adopt_admin_only() -> Message {
    msg!("kernel-plugins-ledger-adopt-admin-only")
}

/// The permissions a capability confers in effect, for the rule "grant only what you
/// hold" (`None`: it has no clean mapping, so only administrators grant it). `subtypes`
/// are the stored subtypes of the capability's entity type (`None`: the type is unknown).
///
/// | Capability | Held when the actor holds |
/// |---|---|
/// | `log`, `kv` | nothing: they reach only the plugin's own log lines and data |
/// | `entity:read:<type>` | `<type>.view_published` and `<type>.view_unpublished` |
/// | `entity:write:<type>` | `<type>.<subtype>.create`, `.edit_any` and `.delete_any` of every subtype of the type (a type without subtypes: administrators only) |
/// | `config:read`, `http:fetch:<host>`, `visitor:read`, everything interface 0.3 added | administrators only |
pub fn capability_permissions(
    capability: &Capability,
    subtypes: Option<&[Identifier]>,
) -> Option<Vec<String>> {
    match capability {
        Capability::Log | Capability::Kv => Some(Vec::new()),
        Capability::EntityRead(entity_type) => {
            subtypes?;
            Some(vec![
                view_permission(entity_type.as_str(), true),
                view_permission(entity_type.as_str(), false),
            ])
        }
        Capability::EntityWrite(entity_type) => {
            let subtypes = subtypes.filter(|subtypes| !subtypes.is_empty())?;
            Some(
                subtypes
                    .iter()
                    .flat_map(|subtype| {
                        ["create", "edit_any", "delete_any"].map(|action| {
                            subtype_permission(entity_type.as_str(), subtype.as_str(), action)
                        })
                    })
                    .collect(),
            )
        }
        // Nobody but an administrator holds in effect what any other confers: a kind added later
        // starts there too.
        _ => None,
    }
}

/// Check the re-entered password of a signed-in user (the operator and the installer need
/// none; anyone else is refused by the authority check that follows). The account's step-up
/// budget — and, after it, its second-step budget — is spent only for an actor that stands for
/// the whole account (thirty-ninth review AF7): an actor narrowed to a token's scope is refused
/// before any password is checked, so it cannot use up its owner's tries.
pub(super) async fn step_up(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
) -> Result<Actor> {
    actor.refuse_unbound_authority()?;
    let Some(user) = actor.user_id() else {
        return Ok(actor.clone());
    };
    if !actor.is_unnarrowed_self(user) {
        return Err(Error::access_denied(said(no_authority())));
    }
    let password = password.filter(|password| !password.is_empty());
    let Some(password) = password else {
        return Err(Error::invalid(PASSWORD_FIELD, password_required()));
    };
    match step_up::confirm_password(ctx, user, password).await? {
        StepUp::Confirmed(proof) => actor.clone().with_password(proof),
        StepUp::WrongPassword => Err(Error::invalid(PASSWORD_FIELD, wrong_password())),
        StepUp::Throttled(retry_after) => Err(Error::invalid(
            PASSWORD_FIELD,
            step_up::throttled(retry_after),
        )),
    }
}

/// Take the gate's lock with this process's plugin manager holding the stored plugin
/// state: no plugin changes while the lock is held (every change takes it), so what the
/// checks read under it is what the change applies to.
pub(crate) async fn lock_with_current_plugins(ctx: &AppContext) -> Result<GovernanceLock> {
    ctx.plugins.lock_gate(&ctx.governance).await
}

/// The authority of `actor` over plugins, read under the lock.
pub(super) async fn plugin_authority(g: &GovernanceLock, actor: &Actor) -> Result<Authority> {
    if actor.is_powerless() {
        return Err(Error::access_denied(said(no_authority())));
    }
    let plan = Plan::current(g).await?;
    let authority = authority(g, &plan, actor).await?;
    match &authority {
        Authority::Nothing => Err(Error::access_denied(said(no_authority()))),
        Authority::Limited(held) if !held.contains(PLUGIN_ADMINISTER) => {
            Err(Error::access_denied(said(not_a_plugin_administrator())))
        }
        _ => Ok(authority),
    }
}

/// Whether `actor` could administer plugins now (read without the lock, to decide whether
/// work worth doing before it is: the lock re-checks).
pub(super) async fn is_plugin_administrator(ctx: &AppContext, actor: &Actor) -> bool {
    !actor.is_powerless()
        && super::authority_now(ctx, actor)
            .await
            .is_ok_and(|authority| authority.holds(PLUGIN_ADMINISTER))
}

/// Why a limited actor may not enable, approve, activate or roll back to a version that
/// removes restrictions.
pub const REMOVING_RESTRICTIONS_ADMIN_ONLY: &str = "Only administrators can run a version that \
     removes restrictions: removing a restriction needs more authority than adding one.";

/// **The one place removing restrictions needs what adding them needs** (sixth review W1): the
/// authority of `actor` over plugins ([`plugin_authority`]) and, when the change `removed` lists
/// (the review's removed restrictions of the exact version that will run, read under the
/// lock) is not empty, *full* authority. Every path that makes a version run (enable, approve,
/// activate, roll back) takes its authority here; recovery needs full authority always.
async fn authority_to_run(
    g: &GovernanceLock,
    actor: &Actor,
    removed: &[String],
) -> Result<Authority> {
    let authority = plugin_authority(g, actor).await?;
    if !removed.is_empty() && !matches!(authority, Authority::Full) {
        return Err(Error::access_denied(said(
            removing_restrictions_admin_only(),
        )));
    }
    Ok(authority)
}

/// Refuse capabilities a limited actor does not hold (see [`capability_permissions`]);
/// errors are keyed `capabilities`.
async fn check_grant(
    ctx: &AppContext,
    g: &GovernanceLock,
    authority: &Authority,
    granted: &BTreeSet<Capability>,
) -> Result<()> {
    let Authority::Limited(held) = authority else {
        return Ok(());
    };
    let subtypes = ctx.subtypes.on(g.db());
    let mut errors = ValidationErrors::new();
    for capability in granted {
        let entity_type = match capability {
            Capability::EntityRead(entity_type) | Capability::EntityWrite(entity_type) => {
                Some(entity_type)
            }
            _ => None,
        };
        let names = match entity_type {
            Some(entity_type) if ctx.entity_types.get(entity_type.as_str()).is_some() => Some(
                subtypes
                    .list(entity_type)
                    .await?
                    .into_iter()
                    .map(|subtype| subtype.name)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        };
        match capability_permissions(capability, names.as_deref()) {
            None => {
                errors.add(
                    "capabilities",
                    named_reason(&capability.to_string(), capability_admins_only()),
                );
            }
            Some(needed) => {
                let missing: Vec<&String> = needed
                    .iter()
                    .filter(|permission| !held.contains(*permission))
                    .collect();
                if !missing.is_empty() {
                    errors.add(
                        "capabilities",
                        msg!(
                            "kernel-plugins-capability-needs",
                            capability = capability.to_string(),
                            needed = missing
                                .iter()
                                .map(|p| format!("`{p}`"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    );
                }
            }
        }
    }
    errors.into_result()
}

fn names(capabilities: &BTreeSet<Capability>) -> Vec<String> {
    let sorted: BTreeSet<String> = capabilities.iter().map(ToString::to_string).collect();
    sorted.into_iter().collect()
}

/// Commit a gated plugin change (or, on failure, roll it back) and release the plugin
/// lifecycle; a rolled-back change makes this process reload what was stored.
async fn settle<T>(
    ctx: &AppContext,
    lock: GovernanceLock,
    outcome: Result<(T, InGate<'_>)>,
) -> Result<T> {
    match outcome {
        Ok((value, held)) => {
            let committed = lock.release().await;
            drop(held);
            match committed {
                Ok(()) => {
                    ctx.plugins.note_change();
                    // The ledger head, outside the database: an emptied or rewritten ledger
                    // is detected at the next start (fourth review F6).
                    if let Err(error) = crate::plugins::export_ledger_head(&ctx.plugins).await {
                        tracing::error!(%error, "could not export the publisher ledger head");
                    }
                    crate::plugin_public::addresses::follow(ctx).await;
                    Ok(value)
                }
                Err(error) => {
                    reload(ctx).await;
                    Err(error)
                }
            }
        }
        Err(error) => {
            drop(lock);
            reload(ctx).await;
            Err(error)
        }
    }
}

async fn reload(ctx: &AppContext) {
    if let Err(error) = ctx.plugins.refresh().await {
        tracing::warn!(%error, "could not reload the plugin state after a failed change");
    }
}

/// The install policy with every revocation known applied: the settings', the revocation
/// file's and the publisher ledger's.
pub(crate) async fn install_policy(ctx: &AppContext) -> Result<InstallPolicy> {
    let mut policy = ctx.install_policy.clone();
    policy
        .revoked_keys
        .extend(ctx.plugins.revoked_keys().await?.into_keys());
    Ok(policy)
}

/// Install a package (or stage it beside the running version): `plugin.install` or
/// `plugin.stage`.
pub async fn install(ctx: &AppContext, actor: &Actor, package: &[u8]) -> Result<InstalledPlugin> {
    install_from(ctx, actor, package, None).await
}

/// [`install`], with the catalogue the package came from for the record.
pub(super) async fn install_from(
    ctx: &AppContext,
    actor: &Actor,
    package: &[u8],
    catalogue: Option<Value>,
) -> Result<InstalledPlugin> {
    // New code can run at once (a same-key upgrade asking for nothing new): not on a session
    // alone (seventeenth review H3).
    super::require_step_up(actor)?;
    let policy = install_policy(ctx).await?;
    // A theme package is checked whole (every file by its contents, every stylesheet through
    // the filter) before the manager sees it: one that does not compile is never installed.
    let theme = corlith_plugin::Package::from_archive(package)
        .ok()
        .filter(|parsed| parsed.manifest.is_theme());
    let mut theme_checked = false;
    // The expensive part first (fifth review V5): the lock is not held for the compile. Only for
    // an actor who could install at all (re-checked under the lock).
    if is_plugin_administrator(ctx, actor).await {
        ctx.plugins.precompile_trusted(package, &policy).await;
        if let Some(theme) = &theme {
            crate::themes::check_package(theme)?;
            theme_checked = true;
        }
    }
    let lock = lock_with_current_plugins(ctx).await?;
    plugin_authority(&lock, actor).await?;
    if !theme_checked && let Some(theme) = &theme {
        crate::themes::check_package(theme)?;
    }
    let unauthenticated = check_ledger_key_for_install(&ctx.settings)?;
    let outcome = async {
        let (outcome, held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| async move {
                manager.install_recorded(package, &policy).await
            })
            .await?;
        // Refused after the release's soak clock was reset (the site's install gate, or a
        // replacement its dependents forbid): the reset is committed with a record of the
        // refusal, then the refusal is reported (seventh review X14). Rolling it back would let
        // a refused release keep a running clock.
        let installed = match outcome {
            Ok(installed) => installed,
            Err(refusal) => {
                lock.record(
                    actor,
                    actions::PLUGIN_INSTALL_REFUSED,
                    Target::plugin(refusal.id.as_str()),
                    json!({
                        "version": refusal.version.to_string(),
                        "reason": refusal.error.to_string(),
                    }),
                )
                .await?;
                return Ok((Err(refusal.error), held));
            }
        };
        lock.record(
            actor,
            if installed.staged {
                actions::PLUGIN_STAGE
            } else {
                actions::PLUGIN_INSTALL
            },
            Target::plugin(installed.id.as_str()),
            json!({
                "version": installed.version.to_string(),
                "staged": installed.staged,
                "status": format!("{:?}", installed.status).to_lowercase(),
                "signer": installed.verification.key().map(key_fingerprint),
                "unauthenticated_ledger": unauthenticated,
                "catalogue": catalogue,
            }),
        )
        .await?;
        Ok((Ok(installed), held))
    }
    .await;
    settle(ctx, lock, outcome).await?
}

/// The field the removed restrictions an actor acknowledges are reported on.
pub const ACKNOWLEDGE_FIELD: &str = "acknowledge_removed";

/// Refuse a consent (enable, approve) that does not acknowledge, item for item, the
/// restrictions it removes (`shown`: what the review lists, [`PluginReview::removed_restrictions`]);
/// errors are keyed `acknowledge_removed` and name them. Nothing to acknowledge, nothing to
/// send.
fn check_acknowledged(shown: &[String], acknowledged: &[String]) -> Result<()> {
    let wanted: BTreeSet<&str> = shown.iter().map(String::as_str).collect();
    let given: BTreeSet<&str> = acknowledged.iter().map(String::as_str).collect();
    if wanted == given {
        return Ok(());
    }
    Err(Error::invalid(
        ACKNOWLEDGE_FIELD,
        if shown.is_empty() {
            msg!("kernel-plugins-acknowledge-nothing")
        } else {
            msg!(
                "kernel-plugins-acknowledge-each",
                restrictions = shown.join("; ")
            )
        },
    ))
}

/// Grant `granted` and enable `id`, bound to the consent digest the actor reviewed:
/// `plugin.enable`. Needs the password re-entered. `acknowledged` must name, item for item,
/// the restrictions enabling it removes ([`PluginReview::removed_restrictions`]).
pub async fn enable(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
    id: &Identifier,
    granted: BTreeSet<Capability>,
    consent_sha256: &str,
    acknowledged: &[String],
) -> Result<()> {
    let actor = step_up(ctx, actor, password).await?;
    let actor = &actor;
    super::two_step::require_second_factor(ctx, actor).await?;
    let lock = lock_with_current_plugins(ctx).await?;
    let removed = ctx.plugins.manager().review(id).await?.removed_restrictions;
    let authority = authority_to_run(&lock, actor, &removed).await?;
    check_grant(ctx, &lock, &authority, &granted).await?;
    check_acknowledged(&removed, acknowledged)?;
    crate::plugin_content::types::check(ctx, &lock, actor, id, false).await?;
    let recorded = names(&granted);
    let outcome = async {
        let ((), held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| async move {
                manager.enable_reviewed(id, granted, consent_sha256).await
            })
            .await?;
        lock.record(
            actor,
            actions::PLUGIN_ENABLE,
            Target::plugin(id.as_str()),
            json!({
                "granted": recorded,
                "consent_sha256": consent_sha256,
                "removed_restrictions": removed,
            }),
        )
        .await?;
        Ok(((), held))
    }
    .await;
    settle(ctx, lock, outcome).await?;
    // Outside the lock, which each change of the structure takes itself.
    crate::plugin_content::types::make(ctx, actor, id).await
}

/// Approve the candidate `version` staged beside `id`'s running version, granting
/// `granted`: `plugin.approve`. Needs the password re-entered. `acknowledged` must name,
/// item for item, the restrictions approving it removes from the running version
/// ([`CandidateSummary::removed_restrictions`]); the audit record lists them.
#[allow(clippy::too_many_arguments)]
pub async fn approve(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
    id: &Identifier,
    version: &semver::Version,
    granted: BTreeSet<Capability>,
    consent_sha256: &str,
    acknowledged: &[String],
) -> Result<InstalledPlugin> {
    let actor = step_up(ctx, actor, password).await?;
    let actor = &actor;
    super::two_step::require_second_factor(ctx, actor).await?;
    let lock = lock_with_current_plugins(ctx).await?;
    // What the review of exactly this candidate lists (a candidate of another version is
    // left to the plugin manager to refuse).
    let removed = match ctx.plugins.manager().review_candidate(id).await {
        Ok(review) if &review.version == version => review.removed_restrictions,
        _ => Vec::new(),
    };
    let authority = authority_to_run(&lock, actor, &removed).await?;
    check_grant(ctx, &lock, &authority, &granted).await?;
    check_acknowledged(&removed, acknowledged)?;
    crate::plugin_content::types::check(ctx, &lock, actor, id, true).await?;
    let recorded = names(&granted);
    let outcome = async {
        let (plugin, held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| async move {
                manager.approve(id, version, granted, consent_sha256).await
            })
            .await?;
        lock.record(
            actor,
            actions::PLUGIN_APPROVE,
            Target::plugin(id.as_str()),
            json!({
                "version": version.to_string(),
                "granted": recorded,
                "consent_sha256": consent_sha256,
                "removed_restrictions": removed,
            }),
        )
        .await?;
        Ok((plugin, held))
    }
    .await;
    let running = settle(ctx, lock, outcome).await?;
    crate::plugin_content::types::make(ctx, actor, id).await?;
    Ok(running)
}

/// Discard the candidate staged beside `id`'s running version: `plugin.reject`.
pub async fn reject(ctx: &AppContext, actor: &Actor, id: &Identifier) -> Result<()> {
    super::require_step_up(actor)?;
    let lock = lock_with_current_plugins(ctx).await?;
    plugin_authority(&lock, actor).await?;
    let candidate = ctx
        .plugins
        .manager()
        .list()
        .await?
        .into_iter()
        .find(|plugin| &plugin.id == id)
        .and_then(|plugin| plugin.candidate)
        .map(|candidate| candidate.version.to_string());
    let outcome = async {
        let ((), held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| async move { manager.reject(id).await })
            .await?;
        lock.record(
            actor,
            actions::PLUGIN_REJECT,
            Target::plugin(id.as_str()),
            json!({ "candidate": candidate }),
        )
        .await?;
        Ok(((), held))
    }
    .await;
    settle(ctx, lock, outcome).await
}

/// Why a limited actor may not remove a security-critical plugin's restrictions (disable or
/// uninstall it, or change its settings).
pub const REMOVAL_ADMIN_ONLY: &str = "Only administrators can disable, uninstall or change the \
     settings of a plugin that restricts access: removing a restriction needs more authority \
     than adding one.";

/// **Removing restrictions needs what adding them needs** (fifth review V3): for a plugin whose
/// removal list is not empty (it supplies restrictions), disabling, uninstalling and saving
/// its settings need full authority and the password re-entered, before the lock is taken.
/// Returns whether the step-up was done (so the lock can tell a plugin that became
/// security-critical in between).
async fn removal_authority(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
    id: &Identifier,
) -> Result<bool> {
    if ctx.plugins.removal(id).await?.items.is_empty() {
        return Ok(false);
    }
    if actor.is_powerless() {
        return Err(Error::access_denied(said(no_authority())));
    }
    if !matches!(super::authority_now(ctx, actor).await?, Authority::Full) {
        return Err(Error::access_denied(said(removal_admin_only())));
    }
    let actor = step_up(ctx, actor, password).await?;
    let actor = &actor;
    super::two_step::require_second_factor(ctx, actor).await?;
    Ok(true)
}

/// The same rule, read again under the lock: full authority, and a step-up already done. A
/// plugin that became security-critical since [`removal_authority`] looked is a conflict (the
/// caller retries with the password), never a removal without it.
async fn removal_recheck(
    ctx: &AppContext,
    lock: &GovernanceLock,
    actor: &Actor,
    id: &Identifier,
    stepped_up: bool,
) -> Result<()> {
    if ctx.plugins.removal_now(id).await?.items.is_empty() {
        return Ok(());
    }
    let plan = Plan::current(lock).await?;
    if !matches!(authority(lock, &plan, actor).await?, Authority::Full) {
        return Err(Error::access_denied(said(removal_admin_only())));
    }
    if !stepped_up {
        return Err(Error::conflict(said(stale_state())));
    }
    Ok(())
}

/// Disable `id` (its grant is kept): `plugin.disable`. A security-critical plugin needs
/// `confirmed` to name exactly what that removes, and to be bound to the version and
/// consent digest shown with it ([`crate::Plugins::check_removal`]; the plugin manager
/// refuses a confirmation given for another version).
pub async fn disable(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
    id: &Identifier,
    confirmed: Option<&RemovalConfirmation>,
) -> Result<()> {
    let stepped_up = removal_authority(ctx, actor, password, id).await?;
    let lock = lock_with_current_plugins(ctx).await?;
    plugin_authority(&lock, actor).await?;
    removal_recheck(ctx, &lock, actor, id, stepped_up).await?;
    let confirmation = ctx.plugins.check_removal(id, confirmed).await?;
    let outcome = async {
        let ((), held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| {
                let confirmation = confirmation.clone();
                async move {
                    match &confirmation {
                        Some(confirmed) => manager.disable_confirmed(id, confirmed).await,
                        None => manager.disable(id).await,
                    }
                }
            })
            .await?;
        lock.record(
            actor,
            actions::PLUGIN_DISABLE,
            Target::plugin(id.as_str()),
            json!({ "confirmed": confirmation }),
        )
        .await?;
        Ok(((), held))
    }
    .await;
    settle(ctx, lock, outcome).await
}

/// Uninstall `id` and delete what the host keeps for it — its key/value namespace, its
/// settings and every role's grants of its permissions — in the same transaction:
/// `plugin.uninstall` (as for [`disable`], a security-critical plugin needs `confirmed`).
pub async fn uninstall(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
    id: &Identifier,
    confirmed: Option<&RemovalConfirmation>,
) -> Result<()> {
    let stepped_up = removal_authority(ctx, actor, password, id).await?;
    let lock = lock_with_current_plugins(ctx).await?;
    plugin_authority(&lock, actor).await?;
    removal_recheck(ctx, &lock, actor, id, stepped_up).await?;
    let confirmation = ctx.plugins.check_removal(id, confirmed).await?;
    let outcome = async {
        let ((), held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| {
                let confirmation = confirmation.clone();
                async move {
                    match &confirmation {
                        Some(confirmed) => manager.uninstall_confirmed(id, confirmed).await,
                        None => manager.uninstall(id).await,
                    }
                }
            })
            .await?;
        let mut kv_keys = 0;
        if let Ok(namespace) = kv_namespace(id) {
            kv_keys = ctx.kv.on(lock.db()).delete_namespace(&namespace).await?;
        }
        let roles_ended = super::loans::forget(&lock, actor, id).await?;
        let service_rows = crate::plugin_services::forget(ctx, &lock.db(), id).await?;
        let config = ctx.config.on(lock.db());
        let prefix = config_prefix(id);
        config.delete(&prefix).await?;
        let settings: Vec<String> = config
            .list(&format!("{prefix}."))
            .await?
            .into_keys()
            .collect();
        for name in &settings {
            config.delete(name).await?;
        }
        // A theme chosen as the site's stops being chosen (thirteenth review D17): a package
        // installed later under the same id, by any publisher, goes live only through
        // `theme.activate`.
        let site_theme_cleared = config
            .get_as::<crate::themes::SiteTheme>(crate::themes::SITE_DOCUMENT)
            .await?
            .is_some_and(|site| site.active.as_ref() == Some(id));
        if site_theme_cleared {
            config
                .set_as(
                    crate::themes::SITE_DOCUMENT,
                    &crate::themes::SiteTheme::default(),
                )
                .await?;
        }
        drop(config);
        let permission_prefix = format!("plugin.{id}.");
        Box::pin(lock.revoke_retired(
            actor,
            |permission| permission.starts_with(&permission_prefix),
            &format!("plugin {id} uninstalled"),
        ))
        .await?;
        lock.record(
            actor,
            actions::PLUGIN_UNINSTALL,
            Target::plugin(id.as_str()),
            json!({
                "confirmed": confirmation,
                "settings_deleted": settings.len(),
                "kv_keys_deleted": kv_keys,
                "service_rows_deleted": service_rows,
                "roles_ended": roles_ended,
                "site_theme_cleared": site_theme_cleared,
            }),
        )
        .await?;
        Ok(((), held))
    }
    .await;
    settle(ctx, lock, outcome).await
}

/// Run an earlier installed version of a held plugin again despite its revoked signer —
/// an administrator's itemised decision ([`RecoveryDecision`]): `plugin.recover`.
/// Administrators only (full authority), with the password re-entered; the
/// [`RecoveryRecord`] the plugin manager returns is the audit record. Errors are keyed
/// `version`, `contents_sha256`, `accept_removed`, `reason` and `password`.
pub async fn recover_version(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
    id: &Identifier,
    decision: &RecoveryDecision,
) -> Result<RecoveryRecord> {
    let mut decision = decision.clone();
    decision.reason = decision.reason.trim().to_owned();
    if decision.reason.is_empty() {
        return Err(Error::invalid(
            "reason",
            msg!("kernel-plugins-recover-reason-required"),
        ));
    }
    let actor = step_up(ctx, actor, password).await?;
    let actor = &actor;
    super::two_step::require_second_factor(ctx, actor).await?;
    let lock = lock_with_current_plugins(ctx).await?;
    let plan = Plan::current(&lock).await?;
    if actor.is_powerless() || !matches!(authority(&lock, &plan, actor).await?, Authority::Full) {
        return Err(Error::access_denied(said(recover_admin_only())));
    }
    let outcome = async {
        let (record, held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| {
                let decision = decision.clone();
                async move { manager.recover_version(id, &decision).await }
            })
            .await?;
        lock.record(
            actor,
            actions::PLUGIN_RECOVER,
            Target::plugin(id.as_str()),
            serde_json::to_value(&record).map_err(Error::internal)?,
        )
        .await?;
        Ok((record, held))
    }
    .await;
    settle(ctx, lock, outcome).await
}

/// The capabilities `version` of `id` runs with once active (its recorded grant).
async fn grant_of(
    ctx: &AppContext,
    id: &Identifier,
    version: impl Fn(&corlith_plugin::InstalledVersion) -> bool,
) -> Result<Option<BTreeSet<Capability>>> {
    Ok(ctx
        .plugins
        .manager()
        .versions(id)
        .await?
        .into_iter()
        .find(|installed| version(installed))
        .map(|installed| installed.granted))
}

/// The restrictions the running version of `id` has that the installed version `target` selects
/// does not (what switching to it removes, as far as the recorded versions show; the plugin
/// manager stages a switch that weakens a running plugin for approval besides).
async fn removed_by_switch(
    ctx: &AppContext,
    id: &Identifier,
    target: impl Fn(&corlith_plugin::InstalledVersion) -> bool,
) -> Result<Vec<String>> {
    let versions = ctx.plugins.manager().versions(id).await?;
    let (Some(current), Some(target)) = (
        versions.iter().find(|installed| installed.current),
        versions.iter().find(|installed| target(installed)),
    ) else {
        return Ok(Vec::new());
    };
    Ok(current
        .restrictions
        .iter()
        .filter(|hook| !target.restrictions.contains(hook))
        .cloned()
        .collect())
}

/// Make the installed `version` of `id` the active one: `plugin.activate`. A limited
/// actor must hold what that version runs with.
pub async fn activate(
    ctx: &AppContext,
    actor: &Actor,
    id: &Identifier,
    version: &semver::Version,
) -> Result<InstalledPlugin> {
    super::require_step_up(actor)?;
    let lock = lock_with_current_plugins(ctx).await?;
    let removed = removed_by_switch(ctx, id, |installed| &installed.version == version).await?;
    let authority = authority_to_run(&lock, actor, &removed).await?;
    if let Some(granted) = grant_of(ctx, id, |installed| &installed.version == version).await? {
        check_grant(ctx, &lock, &authority, &granted).await?;
    }
    let outcome = async {
        let (plugin, held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| async move {
                manager.activate(id, version).await
            })
            .await?;
        lock.record(
            actor,
            actions::PLUGIN_ACTIVATE,
            Target::plugin(id.as_str()),
            switched(&plugin),
        )
        .await?;
        Ok((plugin, held))
    }
    .await;
    let running = settle(ctx, lock, outcome).await?;
    crate::plugin_content::types::make(ctx, actor, id).await?;
    Ok(running)
}

/// Return to the version that was active before the current one: `plugin.rollback`. A
/// limited actor must hold what that version runs with.
pub async fn rollback(ctx: &AppContext, actor: &Actor, id: &Identifier) -> Result<InstalledPlugin> {
    super::require_step_up(actor)?;
    let lock = lock_with_current_plugins(ctx).await?;
    let removed = removed_by_switch(ctx, id, |installed| installed.previous).await?;
    let authority = authority_to_run(&lock, actor, &removed).await?;
    if let Some(granted) = grant_of(ctx, id, |installed| installed.previous).await? {
        check_grant(ctx, &lock, &authority, &granted).await?;
    }
    let outcome = async {
        let (plugin, held) = ctx
            .plugins
            .in_gate(
                lock.db(),
                |manager| async move { manager.rollback(id).await },
            )
            .await?;
        lock.record(
            actor,
            actions::PLUGIN_ROLLBACK,
            Target::plugin(id.as_str()),
            switched(&plugin),
        )
        .await?;
        Ok((plugin, held))
    }
    .await;
    settle(ctx, lock, outcome).await
}

fn switched(plugin: &InstalledPlugin) -> Value {
    json!({
        "version": plugin.version.to_string(),
        "staged": plugin.staged,
        "status": format!("{:?}", plugin.status).to_lowercase(),
        "granted": names(&plugin.granted),
    })
}

/// Store settings of plugin `id` (`plugin.<id>.<key>`), each checked against the
/// installed manifest's declaration ([`corlith_plugin::Manifest::check_config_value`]); a
/// `null` value removes the stored one (the plugin then sees its default). All or
/// nothing; errors are keyed `settings.<key>`: `plugin.settings`, with secret values
/// redacted. Every instance forgets its cached plugin decisions (the lock moves the shared
/// epoch).
pub async fn save_settings(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
    id: &Identifier,
    values: &BTreeMap<String, Value>,
) -> Result<()> {
    let stepped_up = removal_authority(ctx, actor, password, id).await?;
    // The key of secrets is made before the lock is taken (making it takes the lock).
    let installed = ctx.plugins.list().await?;
    let sealing = if installed.iter().any(|plugin| {
        &plugin.id == id
            && values
                .keys()
                .any(|key| crate::plugin_secrets::is_secret(&plugin.manifest, key))
    }) {
        Some(crate::plugin_secrets::key(ctx).await?)
    } else {
        None
    };
    let lock = lock_with_current_plugins(ctx).await?;
    plugin_authority(&lock, actor).await?;
    removal_recheck(ctx, &lock, actor, id, stepped_up).await?;
    let manifest = ctx
        .plugins
        .manager()
        .list()
        .await?
        .into_iter()
        .find(|plugin| &plugin.id == id)
        .map(|plugin| plugin.manifest)
        .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
    let prefix = config_prefix(id);
    // A secret shown as `REDACTED` and sent back unchanged keeps the stored value.
    crate::plugin_secrets::mark(&ctx.config, [&manifest]);
    let secret = |key: &str| ctx.config.is_secret(&format!("{prefix}.{key}"));
    let kept =
        |key: &str, value: &Value| value.as_str() == Some(corlith_entity::REDACTED) && secret(key);
    let mut errors = ValidationErrors::new();
    for (key, value) in values {
        if kept(key, value) {
            continue;
        }
        if value.is_null() && !manifest.config.is_empty() {
            if Identifier::new(key.as_str())
                .ok()
                .is_none_or(|name| !manifest.config.contains_key(&name))
            {
                errors.add(
                    format!("settings.{key}"),
                    msg!("kernel-plugins-not-a-setting", key = key, id = id.as_str()),
                );
            }
            continue;
        }
        if let Err(error) = corlith_entity::validate_config_name(key).and_then(|()| {
            if value.is_null() {
                Ok(())
            } else {
                manifest.check_config_value(key, value)
            }
        }) {
            errors.add(format!("settings.{key}"), setting_message(&error));
        }
    }
    errors.into_result()?;
    let config = ctx.config.on(lock.db());
    let mut set = Map::new();
    let mut cleared = Vec::new();
    for (key, value) in values {
        if kept(key, value) {
            continue;
        }
        let name = format!("{prefix}.{key}");
        if value.is_null() {
            config.delete(&name).await?;
            cleared.push(key.clone());
        } else {
            if crate::plugin_secrets::is_secret(&manifest, key) {
                // The manifest changed since the key was asked for.
                let sealing = sealing
                    .as_ref()
                    .ok_or_else(|| Error::conflict(format!("plugin `{id}` has just changed")))?;
                let sealed = crate::plugin_secrets::seal(sealing, &name, value)?;
                config.set(&name, &sealed).await?;
            } else {
                config.set(&name, value).await?;
            }
            set.insert(
                key.clone(),
                if secret(key) {
                    Value::String(corlith_entity::REDACTED.to_owned())
                } else {
                    value.clone()
                },
            );
        }
    }
    drop(config);
    // A role taken off the plugin's list is not held through it any more.
    super::loans::recheck(ctx, &lock, actor, id).await?;
    lock.record(
        actor,
        actions::PLUGIN_SETTINGS,
        Target::plugin(id.as_str()),
        json!({ "set": set, "cleared": cleared }),
    )
    .await?;
    lock.release().await
}

/// The message of a refused setting value, without its field key.
fn setting_message(error: &Error) -> String {
    match error {
        Error::Validation(errors) => errors
            .iter()
            .flat_map(|(_, messages)| messages.iter().map(corlith_core::Text::current))
            .collect::<Vec<_>>()
            .join("; "),
        other => other.to_string(),
    }
}

/// A publisher key as the admin interface and the command line list it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PublisherKey {
    /// Lowercase hex.
    pub key: String,
    pub fingerprint: String,
    /// The `plugins.trusted_keys` scope (`None`: any id; only for trusted keys).
    pub scope: Option<String>,
    /// Trusted by the site's settings.
    pub trusted: bool,
    /// It came with Corlith; `plugins.trust_official_publisher = false` leaves it out.
    pub official: bool,
    /// Why it was revoked (`None`: not revoked).
    pub revoked: Option<String>,
}

/// Refuse `principal` unless they administer plugins now: for what is theirs to do beside a
/// plugin's lifecycle, as signing in at a service for it.
pub(crate) async fn may_administer(ctx: &AppContext, principal: &crate::Principal) -> Result<()> {
    principal.require(crate::items::ADMIN_ACCESS)?;
    if is_plugin_administrator(ctx, &principal.actor()).await {
        return Ok(());
    }
    Err(Error::access_denied(said(not_a_plugin_administrator())))
}

/// Choose the text format of what plugin `id` writes itself (`None`: back to the default):
/// `plugin.settings`, with the password re-entered. A format that keeps more than basic HTML is
/// given to a package as it is to a role: by whoever holds all authority.
pub async fn save_text_format(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
    id: &Identifier,
    format: Option<&str>,
) -> Result<()> {
    let actor = &step_up(ctx, actor, password).await?;
    let wide = match format {
        Some(name) => match ctx.text.format(name).await {
            Ok(format) => !format.format().policy.within_basic(),
            Err(Error::NotFound(_)) => {
                return Err(Error::invalid("format", msg!("kernel-text-not-a-format")));
            }
            Err(error) => return Err(error),
        },
        None => false,
    };
    let lock = lock_with_current_plugins(ctx).await?;
    let authority = plugin_authority(&lock, actor).await?;
    if wide && !matches!(authority, Authority::Full) {
        return Err(Error::access_denied(crate::text::loosen_by_admins()));
    }
    let installed = ctx.plugins.manager().list().await?;
    if !installed.iter().any(|plugin| &plugin.id == id) {
        return Err(Error::not_found(format!("plugin `{id}`")));
    }
    crate::plugin_content::store_format(&lock.db(), id, format).await?;
    lock.record(
        actor,
        actions::PLUGIN_SETTINGS,
        Target::plugin(id.as_str()),
        json!({ "text_format": format }),
    )
    .await?;
    lock.release().await
}

/// The site's publisher keys: every trusted one (from `plugins.trusted_keys`) and every
/// revoked one (from the publisher ledger, the settings and the revocation file), revoked
/// ones marked.
pub async fn publisher_keys(ctx: &AppContext) -> Result<Vec<PublisherKey>> {
    let revoked = ctx.plugins.revoked_keys().await?;
    let mut keys: BTreeMap<String, PublisherKey> = BTreeMap::new();
    let settings = &ctx.settings.plugins;
    let official = |key: &str| {
        let mut own = settings.trusted_keys.iter();
        settings.official.publisher_keys.iter().any(|k| k == key) && !own.any(|k| k == key)
    };
    for entry in &settings.all_trusted_keys() {
        let (key, scope) = match entry.split_once('@') {
            Some((key, scope)) => (key, Some(scope.to_owned())),
            None => (entry.as_str(), None),
        };
        let key = key.trim().to_ascii_lowercase();
        keys.insert(
            key.clone(),
            PublisherKey {
                fingerprint: key_fingerprint(&key),
                revoked: revoked.get(&key).cloned(),
                official: official(&key),
                key,
                scope,
                trusted: true,
            },
        );
    }
    for (key, reason) in revoked {
        keys.entry(key.clone()).or_insert_with(|| PublisherKey {
            fingerprint: key_fingerprint(&key),
            key,
            scope: None,
            trusted: false,
            official: false,
            revoked: Some(reason),
        });
    }
    Ok(keys.into_values().collect())
}

/// Revoke publisher key `key` for good, with the reason: full authority only, with the
/// password re-entered by a signed-in administrator. Every plugin it signed stops and is
/// held (restrictions still denying) until it is disabled or uninstalled. The revocation
/// goes to the plugin directory's revocation file first (outside the database), then into
/// the publisher ledger and the audit log (`plugin.key_revoked`) in one transaction.
/// Errors are keyed `key`, `reason` and `password`.
pub async fn revoke_publisher_key(
    ctx: &AppContext,
    actor: &Actor,
    password: Option<&str>,
    key: &str,
    reason: &str,
) -> Result<Vec<Identifier>> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(Error::invalid(
            "reason",
            msg!("kernel-plugins-revoke-reason-required"),
        ));
    }
    let key = key.trim().to_ascii_lowercase();
    if !crate::plugins::is_key(&key) {
        return Err(Error::invalid("key", msg!("kernel-plugins-key-format")));
    }
    let actor = step_up(ctx, actor, password).await?;
    let actor = &actor;
    super::two_step::require_second_factor(ctx, actor).await?;
    let lock = lock_with_current_plugins(ctx).await?;
    let plan = Plan::current(&lock).await?;
    if actor.is_powerless() || !matches!(authority(&lock, &plan, actor).await?, Authority::Full) {
        return Err(Error::access_denied(said(revoke_key_admin_only())));
    }
    // Outside the database first: a failure later leaves the key revoked, never the
    // other way round.
    mirror_revocation(ctx.plugins.dir(), &key, reason)?;
    let outcome = async {
        let (stopped, held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| {
                let key = key.clone();
                async move { manager.revoke_key(&key, reason).await }
            })
            .await?;
        lock.record(
            actor,
            actions::PLUGIN_KEY_REVOKED,
            Target::key(key_fingerprint(&key)),
            json!({
                "key": key,
                "reason": reason,
                "stopped": stopped.iter().map(ToString::to_string).collect::<Vec<_>>(),
            }),
        )
        .await?;
        Ok((stopped, held))
    }
    .await;
    settle(ctx, lock, outcome).await
}

/// At startup: put every revocation recorded outside the database (settings and the
/// revocation file) that the publisher ledger lacks back into it, holding what those keys
/// signed, audited as the system's (`plugin.key_revoked` with `restored`). Nothing to do
/// on an intact site.
pub(crate) async fn restore_revocations(ctx: &AppContext) -> Result<Vec<String>> {
    let outside = ctx.plugins.outside_revocations()?;
    if outside.is_empty() {
        return Ok(Vec::new());
    }
    let lock = lock_with_current_plugins(ctx).await?;
    let known = ctx.plugins.manager().revoked_keys().await;
    let missing: Vec<(String, String)> = outside
        .into_iter()
        .filter(|(key, _)| !known.contains_key(key))
        .collect();
    if missing.is_empty() {
        return Ok(Vec::new());
    }
    let actor = Actor::system();
    let outcome = async {
        let (stopped, held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| {
                let missing = missing.clone();
                async move {
                    let mut stopped = Vec::new();
                    for (key, reason) in &missing {
                        stopped.push(manager.revoke_key(key, reason).await?);
                    }
                    Ok(stopped)
                }
            })
            .await?;
        for ((key, reason), stopped) in missing.iter().zip(&stopped) {
            tracing::error!(
                %key,
                "a key revoked outside the database was missing from the publisher ledger; \
                 the revocation was restored"
            );
            lock.record(
                &actor,
                actions::PLUGIN_KEY_REVOKED,
                Target::key(key_fingerprint(key)),
                json!({
                    "key": key,
                    "reason": reason,
                    "restored": true,
                    "stopped": stopped.iter().map(ToString::to_string).collect::<Vec<_>>(),
                }),
            )
            .await?;
        }
        Ok((missing.iter().map(|(key, _)| key.clone()).collect(), held))
    }
    .await;
    settle(ctx, lock, outcome).await
}
/// What one round of [`maintain`] did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Maintenance {
    /// Releases that aged past the site's minimum release age and were activated
    /// (`plugin.promote_soaked`), as `(plugin, version)`.
    pub promoted: Vec<(Identifier, semver::Version)>,
    /// Versions that failed their probation and were rolled back, held or staged
    /// (`plugin.probation_failed`).
    pub probation: Vec<ProbationEvent>,
}

/// The reason a candidate staged after a failed probation carries (the plugin manager's
/// wording): a candidate with it was rolled back automatically.
pub const PROBATION_REASON: &str = "failed its probation";

/// The background work on plugins, through the gate and audited in the same transaction
/// as the change (`actor`: the system):
///
/// * [`PluginManager::enforce_probation`](corlith_plugin::PluginManager::enforce_probation):
///   a version that trapped or timed out during its probation is rolled back (or its
///   plugin held); each is recorded as `plugin.probation_failed`;
/// * [`PluginManager::promote_soaked`](corlith_plugin::PluginManager::promote_soaked): a
///   staged release that only waited for the site's minimum release age
///   (`plugins.release_age`) and is old enough is activated (re-checked as an upgrade by
///   the plugin manager); each is recorded as `plugin.promote_soaked`.
///
/// `now` is the current Unix time (`None`: the system clock; tests inject one). A rollback
/// another gated call already performed (every lifecycle change enforces probations; a
/// listing never does, eighth review Y11) is recorded here too, once, from the candidate it
/// staged.
pub async fn maintain(ctx: &AppContext, now: Option<u64>) -> Result<Maintenance> {
    let mut policy = install_policy(ctx).await?;
    if let (Some(age), Some(now)) = (policy.release_age.as_mut(), now) {
        age.now = Some(now);
    }
    // Failures seen before the lock is taken: taking it may reopen the manager (another
    // instance changed something), which must not forget them (ninth review Z3).
    ctx.plugins.note_failed_probations();
    let lock = lock_with_current_plugins(ctx).await?;
    let actor = Actor::system();
    let remembered = ctx.plugins.failed_probations();
    let outcome = async {
        let ((events, promoted), held) = ctx
            .plugins
            .in_gate(lock.db(), |manager| {
                let policy = policy.clone();
                let remembered = remembered.clone();
                async move {
                    let mut events = manager.enforce_probation().await;
                    for event in manager.enforce_failed(&remembered).await {
                        if !events
                            .iter()
                            .any(|seen| seen.id == event.id && seen.version == event.version)
                        {
                            events.push(event);
                        }
                    }
                    let promoted = manager.promote_soaked(&policy).await?;
                    Ok((events, promoted))
                }
            })
            .await?;
        let mut recorded: BTreeSet<(Identifier, semver::Version)> = BTreeSet::new();
        for event in &events {
            lock.record(
                &actor,
                actions::PLUGIN_PROBATION_FAILED,
                Target::plugin(event.id.as_str()),
                serde_json::to_value(event).map_err(Error::internal)?,
            )
            .await?;
            recorded.insert((event.id.clone(), event.version.clone()));
        }
        // A rollback performed by an earlier lifecycle call left only its candidate behind:
        // record it unless it already was.
        let mut late = Vec::new();
        for plugin in ctx.plugins.manager().list().await? {
            let Some(candidate) = &plugin.candidate else {
                continue;
            };
            let key = (plugin.id.clone(), candidate.version.clone());
            if candidate
                .reasons
                .iter()
                .any(|reason| reason.contains(PROBATION_REASON))
                && !recorded.contains(&key)
                && !probation_recorded(ctx, &key.0, &key.1).await?
            {
                late.push(ProbationEvent {
                    id: key.0,
                    version: key.1,
                    faults: 0,
                    rolled_back_to: Some(plugin.version.clone()),
                    staged: true,
                    detail: candidate.reasons.join("; "),
                });
            }
        }
        for event in &late {
            lock.record(
                &actor,
                actions::PLUGIN_PROBATION_FAILED,
                Target::plugin(event.id.as_str()),
                serde_json::to_value(event).map_err(Error::internal)?,
            )
            .await?;
        }
        let mut all = events;
        all.extend(late);
        let mut promotions = Vec::new();
        for plugin in promoted {
            lock.record(
                &actor,
                actions::PLUGIN_PROMOTE_SOAKED,
                Target::plugin(plugin.id.as_str()),
                json!({
                    "version": plugin.version.to_string(),
                    "status": format!("{:?}", plugin.status).to_lowercase(),
                    "granted": names(&plugin.granted),
                }),
            )
            .await?;
            promotions.push((plugin.id.clone(), plugin.version.clone()));
        }
        Ok((
            Maintenance {
                promoted: promotions,
                probation: all,
            },
            held,
        ))
    }
    .await;
    let outcome = match outcome {
        // Nothing was changed, so nothing is committed: a commit would forget every cached page
        // of the site, on every instance, and begin the watch's ten minutes again
        // ([`Plugins::note_change`](crate::plugins::Plugins::note_change)), without an end.
        Ok((done, held))
            if done.probation.is_empty() && done.promoted.is_empty() && !held.wrote() =>
        {
            drop(lock);
            drop(held);
            ctx.plugins.forget_failed_probations(&remembered);
            return Ok(done);
        }
        outcome => outcome,
    };
    let done = settle(ctx, lock, outcome).await?;
    // Committed: the remembered failures are recorded (or were already).
    ctx.plugins.forget_failed_probations(&remembered);
    Ok(done)
}

/// Whether the audit log already holds a `plugin.probation_failed` record of `version`.
async fn probation_recorded(
    ctx: &AppContext,
    id: &Identifier,
    version: &semver::Version,
) -> Result<bool> {
    let page = super::audit::audit_log(
        ctx,
        &super::audit::AuditQuery {
            action: Some("plugin.probation_failed".to_owned()),
            search: Some(id.to_string()),
            limit: 500,
            ..super::audit::AuditQuery::default()
        },
    )
    .await?;
    let version = version.to_string();
    Ok(page.entries.iter().any(|entry| {
        entry.target == id.as_str() && entry.summary["version"].as_str() == Some(version.as_str())
    }))
}

/// Keep this process's plugins in step with the database, every `period`, until the handle
/// is aborted, and enforce the probation of a version this process activated (the faults
/// that decide it are counted in this process, so only this process can see them).
/// Returns at once.
///
/// This stays a loop of every instance rather than a scheduled job: both the refresh and the
/// probation are per-process state, and a job runs on one instance only. The cluster-wide
/// part of [`maintain`] (activating releases that finished their soak period) is the
/// `kernel.plugins_maintain` schedule ([`crate::jobs`]).
pub fn spawn_watch(ctx: &AppContext, period: std::time::Duration) -> tokio::task::JoinHandle<()> {
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(period);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // A failed probation wakes the watch at once (ninth review Z3): the rollback is
            // recorded under the gate by the process that saw it, within moments, so a
            // restart cannot bring the failed version back, and whether this process runs
            // workers does not matter.
            let signal = ctx.plugins.manager().probation_signal();
            tokio::select! {
                _ = ticks.tick() => {}
                () = signal.notified() => {}
            }
            // Remembered before anything can reopen the manager, and due until recorded,
            // however long ago the probation began (an earlier attempt may have failed).
            let failed = ctx.plugins.note_failed_probations();
            if let Err(error) = ctx.plugins.refresh().await {
                tracing::warn!(%error, "could not check for plugin changes");
                if !failed {
                    continue;
                }
            }
            if !ctx.plugins.probation_active() && !failed {
                continue;
            }
            match maintain(&ctx, None).await {
                Ok(done) => {
                    for event in &done.probation {
                        tracing::error!(plugin = %event.id, version = %event.version, detail = %event.detail, "plugin version failed its probation");
                    }
                    for (id, version) in &done.promoted {
                        tracing::info!(plugin = %id, %version, "release soaked; activated");
                    }
                }
                Err(error) => tracing::warn!(%error, "plugin maintenance failed"),
            }
        }
    })
}

/// Why production will not run plugins without a ledger key (sixth review W10).
pub const LEDGER_KEY_REQUIRED: &str = "plugins.ledger_key is not set: in production the publisher \
     ledger must be authenticated, or anyone who can write to the database can inject a trusted \
     publisher pin or exemption. Generate a key with `corlith plugin ledger-key generate` and set \
     it as plugins.ledger_key (or CORLITH_PLUGINS__LEDGER_KEY). To run without one anyway, which is \
     unsafe, set plugins.allow_unauthenticated_ledger = true.";

/// `None` when the ledger is authenticated or the environment is not production; otherwise
/// whether the operator allowed running without a key.
fn unauthenticated_ledger(settings: &corlith_core::Settings) -> Option<bool> {
    (settings.app.environment.is_production() && settings.plugins.ledger_key.is_none())
        .then_some(settings.plugins.allow_unauthenticated_ledger)
}

/// Whether the first plugin would be refused here until somebody sets a ledger key: in
/// production, where no key is set and none could be kept
/// ([`crate::plugins::keep_ledger_key`]).
pub fn wants_a_ledger_key(ctx: &AppContext) -> bool {
    unauthenticated_ledger(&ctx.settings) == Some(false) && !ctx.plugins.ledger_key_missing()
}

/// Refuse installing a plugin in production with no ledger key (unless allowed); returns
/// whether it relies on that allowance.
fn check_ledger_key_for_install(settings: &corlith_core::Settings) -> Result<bool> {
    match unauthenticated_ledger(settings) {
        Some(false) => Err(Error::conflict(LEDGER_KEY_REQUIRED)),
        Some(true) => Ok(true),
        None => Ok(false),
    }
}

/// At startup: in production with no ledger key and a plugin installed (in any state), refuse
/// to start unless `plugins.allow_unauthenticated_ledger` is set; when it is, warn and write an
/// audit record as the system (sixth review W10).
pub(crate) async fn check_ledger_key_at_startup(
    governance: &super::Governance,
    settings: &corlith_core::Settings,
    plugins_installed: bool,
) -> Result<()> {
    let Some(allowed) = unauthenticated_ledger(settings) else {
        return Ok(());
    };
    if !plugins_installed {
        return Ok(());
    }
    if !allowed {
        return Err(Error::config(LEDGER_KEY_REQUIRED));
    }
    tracing::warn!(
        "plugins.allow_unauthenticated_ledger is set and plugins.ledger_key is not: the publisher \
         ledger is not authenticated, so anyone who can write to the database can inject a trusted \
         publisher pin or exemption (unsafe)"
    );
    let lock = governance.lock().await?;
    lock.record(
        &Actor::system(),
        actions::PLUGIN_UNAUTHENTICATED_LEDGER,
        Target::config("plugin publisher ledger"),
        json!({ "setting": "plugins.allow_unauthenticated_ledger" }),
    )
    .await?;
    lock.release().await
}

/// What the startup adoption of a configured `plugins.ledger_key` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartupAdoption {
    /// No key, or the ledger is already authenticated.
    NotNeeded,
    /// The ledger was exactly the anchored head: adopted, through the gate, audited.
    Adopted,
    /// The ledger has entries beyond the anchored head (or does not verify against it): nothing
    /// was adopted, plugins stay held, and `corlith plugin ledger-adopt` decides (sixth review
    /// W3). The number of surplus entries (0 when the ledger does not verify at all).
    Pending(usize),
}

/// The warning shown while an adoption waits for an operator's decision.
pub const LEDGER_ADOPTION_PENDING: &str = "the publisher ledger has entries beyond the head last \
     exported (or does not verify against it), so the new plugins.ledger_key was not adopted and \
     plugins are held: run `corlith plugin ledger-adopt` to review those entries and decide";

/// At startup, with a `plugins.ledger_key` configured: adopt a publisher ledger written before
/// the key existed, once, through the gate as the system, with an audit record (fourth review
/// F6, fifth review V4) — but only when the ledger is exactly the head anchored outside the
/// database. Entries beyond it may have been appended by whoever can write to the database, so
/// they are never adopted automatically: the application starts with the plugins held and a
/// warning, and an operator decides ([`adopt_ledger`], sixth review W3). Until it is adopted a
/// keyed manager treats every unauthenticated ledger entry as tampering, so this runs before the
/// manager is opened.
pub(crate) async fn adopt_ledger_key_at_startup(
    governance: &super::Governance,
    db: &corlith_db::Db,
    settings: &corlith_core::settings::PluginSettings,
) -> Result<StartupAdoption> {
    let Some(key) = crate::plugins::ledger_key(settings)? else {
        return Ok(StartupAdoption::NotNeeded);
    };
    let outside = crate::plugins::PluginStateTable::new(db.clone());
    if !corlith_plugin::ledger_adoption_needed(&outside, &key).await? {
        return Ok(StartupAdoption::NotNeeded);
    }
    let lock = governance.lock().await?;
    let store = crate::plugins::PluginStateTable::new(lock.db());
    // Read again under the lock: another instance may have adopted it meanwhile.
    if !corlith_plugin::ledger_adoption_needed(&store, &key).await? {
        return Ok(StartupAdoption::NotNeeded);
    }
    let anchor = crate::plugins::anchors(settings)?.ledger_head;
    match corlith_plugin::adopt_ledger_key(&store, &key, anchor.as_ref()).await {
        Ok(adoption) => {
            lock.record(
                &Actor::system(),
                actions::PLUGIN_ADOPT_LEDGER_KEY,
                Target::config("plugin publisher ledger"),
                json!({
                    "entries_vouched": adoption.vouched.entries,
                    "head": adoption.vouched.digest,
                }),
            )
            .await?;
            lock.release().await?;
            Ok(StartupAdoption::Adopted)
        }
        Err(Error::Conflict(why)) => {
            let surplus = corlith_plugin::ledger_adoption_surplus(&store, anchor.as_ref())
                .await
                .map_or(0, |entries| entries.len());
            tracing::warn!(surplus, %why, "{LEDGER_ADOPTION_PENDING}");
            drop(lock);
            Ok(StartupAdoption::Pending(surplus))
        }
        Err(error) => Err(error),
    }
}

/// The ledger entries beyond the anchored head, for the operator's decision
/// (`corlith plugin ledger-adopt`): empty when nothing waits.
pub async fn ledger_adoption_surplus(
    ctx: &AppContext,
) -> Result<Vec<corlith_plugin::SurplusEntry>> {
    let Some(key) = crate::plugins::ledger_key(&ctx.settings.plugins)? else {
        return Err(Error::conflict(
            "plugins.ledger_key is not set: there is no key to adopt the publisher ledger with",
        ));
    };
    let store = crate::plugins::PluginStateTable::new(ctx.db.clone());
    if !corlith_plugin::ledger_adoption_needed(&store, &key).await? {
        return Ok(Vec::new());
    }
    let anchor = crate::plugins::anchors(&ctx.settings.plugins)?.ledger_head;
    corlith_plugin::ledger_adoption_surplus(&store, anchor.as_ref()).await
}

/// Adopt the configured `plugins.ledger_key` with an explicit decision on every surplus entry
/// (`decision` names each one's hash, accepted or rejected; see
/// [`corlith_plugin::adopt_ledger_key_decided`]): `plugin.ledger_key.adopt`, through the gate, in
/// one transaction with its audit record, which lists the accepted and rejected hashes. Full
/// authority only (the operator on the command line).
pub async fn adopt_ledger(
    ctx: &AppContext,
    actor: &Actor,
    decision: &corlith_plugin::AdoptionDecision,
) -> Result<corlith_plugin::LedgerAdoption> {
    super::require_step_up(actor)?;
    let Some(key) = crate::plugins::ledger_key(&ctx.settings.plugins)? else {
        return Err(Error::conflict(
            "plugins.ledger_key is not set: there is no key to adopt the publisher ledger with",
        ));
    };
    let lock = lock_with_current_plugins(ctx).await?;
    if actor.is_powerless()
        || !matches!(
            authority(&lock, &Plan::current(&lock).await?, actor).await?,
            Authority::Full
        )
    {
        return Err(Error::access_denied(said(ledger_adopt_admin_only())));
    }
    let store = crate::plugins::PluginStateTable::new(lock.db());
    let anchor = crate::plugins::anchors(&ctx.settings.plugins)?.ledger_head;
    let adoption =
        corlith_plugin::adopt_ledger_key_decided(&store, &key, anchor.as_ref(), decision).await?;
    // The manager is reopened on the adopted ledger in the same transaction: it trusts the
    // ledger now, so the plugins held while the adoption waited start again at once (nothing
    // recorded them as suspended, seventh review X13), and whatever it appends (revocations
    // taken meanwhile) is serialized under the lock and commits with the adoption.
    let outcome = async {
        let held = ctx.plugins.reopen_in_gate(lock.db()).await?;
        lock.record(
            actor,
            actions::PLUGIN_ADOPT_LEDGER_KEY,
            Target::config("plugin publisher ledger"),
            json!({
                "entries_vouched": adoption.vouched.entries,
                "head": adoption.vouched.digest,
                "accepted": adoption.accepted,
                "rejected": adoption.rejected,
            }),
        )
        .await?;
        Ok(((), held))
    }
    .await;
    if let Err(error) = settle(ctx, lock, outcome).await {
        // The manager reopened in the rolled-back transaction trusted an adoption that did not
        // happen: reopen it from what is stored.
        if let Err(rebuild) = ctx.plugins.rebuild().await {
            tracing::error!(%rebuild, "could not reopen the plugin manager after a failed adoption");
        }
        return Err(error);
    }
    ctx.warnings.clear(crate::warnings::LEDGER_ADOPTION_PENDING);
    Ok(adoption)
}

/// Why adopting a ledger is refused to a non-administrator.
pub const LEDGER_ADOPT_ADMIN_ONLY: &str = "Only administrators can adopt the publisher ledger.";

/// The subtype changes a configuration import makes that plugin restrictions may depend on
/// (sixth review W7): each `subtype.<type>.<subtype>` document in `deleted`, and each field an
/// updated one loses (`before`: the stored documents, `after`: the imported ones). Refused
/// (a conflict naming them) while a plugin restricting the subtype runs
/// ([`crate::Plugins::refuse_while_bound`]); returns the warnings about plugins installed but not
/// running, and the changes to record against those
/// ([`crate::Plugins::note_while_dormant`]).
pub(crate) async fn subtype_changes(
    ctx: &AppContext,
    deleted: &[String],
    updated: &[String],
    before: &BTreeMap<String, Value>,
    after: &BTreeMap<String, Value>,
) -> Result<(Vec<String>, Vec<(Identifier, Identifier, String)>)> {
    let subtype_of = |name: &str| {
        let mut parts = name.split('.');
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some("subtype"), Some(entity_type), Some(subtype), None) => {
                Identifier::new(entity_type)
                    .ok()
                    .zip(Identifier::new(subtype).ok())
            }
            _ => None,
        }
    };
    let field_names = |document: Option<&Value>| -> BTreeSet<String> {
        document
            .and_then(|document| document.get("fields"))
            .and_then(Value::as_array)
            .map(|fields| {
                fields
                    .iter()
                    .filter_map(|field| field.get("name").and_then(Value::as_str))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut warnings = Vec::new();
    let mut changes = Vec::new();
    for name in deleted {
        if let Some((entity_type, subtype)) = subtype_of(name) {
            warnings.extend(
                ctx.plugins
                    .refuse_while_bound(&entity_type, &subtype, "deleting")
                    .await?,
            );
            changes.push((
                entity_type.clone(),
                subtype.clone(),
                format!(
                    "the subtype `{entity_type}.{subtype}` was deleted by a configuration import"
                ),
            ));
        }
    }
    for name in updated {
        let Some((entity_type, subtype)) = subtype_of(name) else {
            continue;
        };
        let kept = field_names(after.get(name));
        for field in field_names(before.get(name)).difference(&kept) {
            warnings.extend(
                ctx.plugins
                    .refuse_while_bound(
                        &entity_type,
                        &subtype,
                        &format!("deleting the field `{field}` of"),
                    )
                    .await?,
            );
            changes.push((
                entity_type.clone(),
                subtype.clone(),
                format!(
                    "the field `{field}` of the subtype `{entity_type}.{subtype}` was deleted by a \
                     configuration import"
                ),
            ));
        }
    }
    Ok((warnings, changes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str) -> Identifier {
        Identifier::new(value).expect("name")
    }

    #[test]
    fn capabilities_map_to_the_permissions_they_confer() {
        let content = name("content");
        let subtypes = [name("article"), name("page")];
        assert_eq!(capability_permissions(&Capability::Log, None), Some(vec![]));
        assert_eq!(capability_permissions(&Capability::Kv, None), Some(vec![]));
        assert_eq!(
            capability_permissions(&Capability::EntityRead(content.clone()), Some(&subtypes)),
            Some(vec![
                "content.view_published".to_owned(),
                "content.view_unpublished".to_owned()
            ])
        );
        assert_eq!(
            capability_permissions(&Capability::EntityRead(content.clone()), None),
            None,
            "an unknown type: administrators only"
        );
        let write =
            capability_permissions(&Capability::EntityWrite(content.clone()), Some(&subtypes))
                .expect("mapped");
        assert_eq!(write.len(), 6);
        assert!(write.contains(&"content.page.delete_any".to_owned()));
        assert_eq!(
            capability_permissions(&Capability::EntityWrite(content), Some(&[])),
            None,
            "a type without subtypes: administrators only"
        );
        for admin_only in ["config:read", "visitor:read", "http:fetch:api.example.com"] {
            let capability: Capability = admin_only.parse().expect("capability");
            assert_eq!(capability_permissions(&capability, Some(&subtypes)), None);
        }
        let set: BTreeSet<Capability> = ["log", "kv"]
            .iter()
            .map(|c| c.parse().expect("c"))
            .collect();
        assert_eq!(names(&set), ["kv", "log"]);
    }
}
