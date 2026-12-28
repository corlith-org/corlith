//! Roles plugins give until a moment (`accounts:roles`, interface 0.3): the only way authority
//! comes from a plugin, and what holds it.
//!
//! * **Which roles.** One an administrator listed in the plugin's setting `grantable_roles`, that
//!   exists, is not implicit, is no administrator role, holds no restricted permission and does
//!   not ask for two-step sign-in ([`why_not`]): lending ends no session, so one signed in with a
//!   password alone would hold it. Read under the gate's lock, so a setting, a role or a grant changed at the
//!   same moment comes wholly before or after.
//! * **Until when.** Every reader of a loan asks whether it has ended ([`corlith_auth::RoleLoan`]),
//!   so it gives nothing from that moment on any server; principals are read for each request and
//!   no cache keeps one.
//! * **When a plugin may not any more** (the role left the setting, became administrative, or the
//!   capability or the plugin went), its loans are ended: with the change of the setting and with
//!   the removal, and otherwise by [`settle`] within a minute.
//! * Each loan and each end of one before its time is audited, as the plugin's or the site's.

use std::collections::BTreeSet;
use std::time::Duration;

use chrono::{NaiveDateTime, Utc};
use corlith_auth::{ANONYMOUS_ROLE, AUTHENTICATED_ROLE, RoleLoan, UserStatus};
use corlith_core::{Identifier, Result};
use corlith_plugin::declared::GRANTABLE_ROLES;
use corlith_plugin::services::ServiceError;
use corlith_plugin::{Capability, InstalledPlugin, ServiceResult};
use serde_json::{Value, json};
use uuid::Uuid;

use super::credentials::Subject;
use super::{Actor, GovernanceLock, Plan, Target, actions};
use crate::context::AppContext;
use crate::host::config_prefix;

/// How long a call waits for the gate: a plugin called from inside it must not wait for ever.
const WAIT: Duration = Duration::from_secs(5);

fn giver(plugin: &Identifier) -> String {
    format!("plugin:{plugin}")
}

/// Why `role` is never lent, or `None`.
async fn why_not(g: &GovernanceLock, plan: &Plan, role: &str) -> Result<Option<&'static str>> {
    if role == ANONYMOUS_ROLE || role == AUTHENTICATED_ROLE {
        return Ok(Some("the role is implicit"));
    }
    let Some(found) = plan.roles.iter().find(|found| found.name == role) else {
        return Ok(Some("there is no such role"));
    };
    if found.is_admin {
        return Ok(Some("an administrator role is never given by a plugin"));
    }
    if g.roles.two_step_roles().await?.contains(role) {
        return Ok(Some("the role asks for two-step sign-in"));
    }
    // A permission nobody declares any more may have been a restricted one.
    let restricted = plan.grants.get(role).is_some_and(|granted| {
        granted.iter().any(|id| {
            g.permissions
                .get(id)
                .is_none_or(|permission| permission.restricted)
        })
    });
    Ok(restricted.then_some("a role with a restricted permission is never given by a plugin"))
}

/// The roles `plugin` may lend now.
async fn lendable(
    ctx: &AppContext,
    g: &GovernanceLock,
    plan: &Plan,
    plugin: &InstalledPlugin,
) -> Result<BTreeSet<String>> {
    if !plugin.granted.contains(&Capability::AccountsRoles) {
        return Ok(BTreeSet::new());
    }
    let name = format!("{}.{GRANTABLE_ROLES}", config_prefix(&plugin.id));
    let listed = ctx.config.on(g.db()).get(&name).await?;
    let listed = listed.as_ref().and_then(Value::as_array);
    let mut lendable = BTreeSet::new();
    for role in listed.into_iter().flatten().filter_map(Value::as_str) {
        if why_not(g, plan, role).await?.is_none() {
            lendable.insert(role.to_owned());
        }
    }
    Ok(lendable)
}

fn summary(loan: &RoleLoan) -> Value {
    json!({ "role": loan.role, "given_by": loan.given_by, "until": loan.ends_at })
}

/// Give `account` the role `role` until `until` (`YYYY-MM-DDTHH:MM:SSZ`), for `plugin`.
pub(crate) async fn lend(
    ctx: &AppContext,
    plugin: &Identifier,
    account: &str,
    role: &str,
    until: &str,
) -> ServiceResult<()> {
    let ends_at = NaiveDateTime::parse_from_str(until, "%Y-%m-%dT%H:%M:%SZ")
        .map_err(|_| ServiceError::invalid("the end is no moment"))?
        .and_utc();
    if ends_at <= Utc::now() {
        return Err(ServiceError::invalid("the end has passed"));
    }
    let account = Uuid::parse_str(account).map_err(|_| ServiceError::not_found("account"))?;
    let lock = ctx.governance.lock_within(WAIT).await?;
    let plan = Plan::current(&lock).await?;
    let installed = ctx.plugins.manager().list().await?;
    let installed = installed
        .into_iter()
        .find(|found| &found.id == plugin)
        .ok_or_else(|| ServiceError::denied("the plugin is not installed"))?;
    if let Some(why) = why_not(&lock, &plan, role).await? {
        return Err(ServiceError::denied(why));
    }
    if !lendable(ctx, &lock, &plan, &installed)
        .await?
        .contains(role)
    {
        return Err(ServiceError::denied("the plugin may not give this role"));
    }
    let user = lock.users.get(account).await?;
    if user.status != UserStatus::Active {
        return Err(ServiceError::conflict("the account is not active"));
    }
    let loan = RoleLoan {
        user_id: user.id,
        role: role.to_owned(),
        given_by: giver(plugin),
        ends_at,
    };
    if lock.users.loans_of(user.id).await?.contains(&loan) {
        return Ok(());
    }
    lock.users.lend_role(&lock.witness(), &loan).await?;
    lock.record(
        &Actor::plugin(plugin.clone()),
        actions::USER_ROLE_LEND,
        Target::user(&user),
        summary(&loan),
    )
    .await?;
    Ok(lock.release().await?)
}

/// Take back `role` from `account` if `plugin` gave it; whether it was still in force.
pub(crate) async fn take_back(
    ctx: &AppContext,
    plugin: &Identifier,
    account: &str,
    role: &str,
) -> ServiceResult<bool> {
    let Ok(account) = Uuid::parse_str(account) else {
        return Ok(false);
    };
    let lock = ctx.governance.lock_within(WAIT).await?;
    let given_by = giver(plugin);
    let mut loans = lock.users.loans_of(account).await?;
    loans.retain(|loan| loan.role == role && loan.given_by == given_by);
    if loans.is_empty() {
        return Ok(false);
    }
    end(&lock, &Actor::plugin(plugin.clone()), &loans, "taken back").await?;
    lock.release().await?;
    Ok(true)
}

/// End `loans`, each audited unless its time had come. Nothing is recorded of one whose time had
/// come, and it took a role all the same: the change is about every borrower.
async fn end(g: &GovernanceLock, actor: &Actor, loans: &[RoleLoan], why: &str) -> Result<u64> {
    for loan in loans {
        g.concerns(Subject::Account(loan.user_id));
    }
    for loan in loans.iter().filter(|loan| loan.ends_at > Utc::now()) {
        let user = g.users.get(loan.user_id).await?;
        let mut summary = summary(loan);
        if let Value::Object(fields) = &mut summary {
            fields.insert("reason".to_owned(), why.into());
        }
        g.record(actor, actions::USER_ROLE_END, Target::user(&user), summary)
            .await?;
    }
    g.users.end_loans(&g.witness(), loans).await
}

/// End everything `plugin` lent, in the gate's transaction (it is being removed).
pub(super) async fn forget(g: &GovernanceLock, actor: &Actor, plugin: &Identifier) -> Result<u64> {
    let loans = g.users.loans_by(&giver(plugin)).await?;
    end(g, actor, &loans, "the plugin was uninstalled").await
}

/// End what `plugin` lent and may not any more, in the gate's transaction (its settings
/// changed).
pub(super) async fn recheck(
    ctx: &AppContext,
    g: &GovernanceLock,
    actor: &Actor,
    plugin: &Identifier,
) -> Result<u64> {
    let mut loans = g.users.loans_by(&giver(plugin)).await?;
    if loans.is_empty() {
        return Ok(0);
    }
    let plan = Plan::current(g).await?;
    let installed = ctx.plugins.manager().list().await?;
    let allowed = match installed.iter().find(|found| &found.id == plugin) {
        Some(found) => lendable(ctx, g, &plan, found).await?,
        None => BTreeSet::new(),
    };
    loans.retain(|loan| !allowed.contains(&loan.role));
    end(
        g,
        actor,
        &loans,
        "the plugin may not give this role any more",
    )
    .await
}

/// Delete the loans that ended, and end those whose plugin may not give them any more. How many.
pub(crate) async fn settle(ctx: &AppContext) -> Result<u64> {
    if ctx.users.all_loans().await?.is_empty() {
        return Ok(0);
    }
    let lock = super::plugins::lock_with_current_plugins(ctx).await?;
    let mut loans = lock.users.all_loans().await?;
    let now = Utc::now();
    let givers: BTreeSet<String> = loans.iter().map(|loan| loan.given_by.clone()).collect();
    loans.retain(|loan| loan.ends_at <= now);
    let mut ended = end(&lock, &Actor::system(), &loans, "its time had come").await?;
    for given_by in givers {
        if let Some(plugin) = given_by
            .strip_prefix("plugin:")
            .and_then(|id| Identifier::new(id).ok())
        {
            ended += recheck(ctx, &lock, &Actor::system(), &plugin).await?;
        }
    }
    if ended == 0 {
        return Ok(0);
    }
    lock.release().await?;
    Ok(ended)
}
