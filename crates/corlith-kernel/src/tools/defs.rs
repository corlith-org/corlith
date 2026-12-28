//! The tools of this slice (ARCHITECTURE "Tools"): each a [`Definition`], typed input and
//! output, a plan that reads and decides on a view that reads only ([`Reads`]), and a commit
//! that acts through the authority gate as the invoker's actor (narrowed to the caller's scope
//! and bound to the definition: [`Writes`]). No body here names the site's context, its
//! database, the gate or any actor (a syntax-tree scan holds them to it: `scan.rs`). Their
//! command-line spelling is in the definition; the command line keeps the words and output the
//! commands had before they became tools.

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use corlith_auth::{NewRole, User, UserStatus};
use corlith_core::{Error, Result};
use corlith_tools::{CliShape, Definition, Effect, Files, Preview, Registry, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Change, Invoker, Reads, Tools, Writes};
use crate::config_transfer::Documents;
use crate::context::AppContext;
use crate::governance::actions;
use crate::governance::{
    CACHE_ADMINISTER, CACHE_CLEAR, ImportScope, JOBS_ADMINISTER, ROLE_ADMINISTER, USER_ADMINISTER,
    UserChange,
};

/// What every cache clear clears.
const CACHE_SCOPE: &str = "every cache, on every instance";
use crate::jobs::{JobFilter, JobState};

/// Who administers configuration (declared by the administration module).
pub(super) const CONFIG_ADMINISTER: &str = "config.administer";
/// The environment variable `user.create` reads a password from on the command line.
pub const PASSWORD_ENV: &str = "CORLITH_PASSWORD";

/// Every tool of the site.
pub(super) fn registry() -> Result<Tools> {
    Registry::new()
        .with_preview(CacheClear)?
        .with_preview(UserCreate)?
        .with_preview(UserStatusTool(UserStatus::Blocked))?
        .with_preview(UserStatusTool(UserStatus::Active))?
        .with(RoleList)?
        .with_preview(RoleCreate)?
        .with(RolePermissions)?
        .with_preview(RoleGrant)?
        .with_preview(RoleRevoke)?
        .with(ConfigExport)?
        .with_preview(ConfigImport)?
        .with(SearchStatus)?
        .with(JobsList)?
        .with(JobsShow)?
        .with(SiteStatus)?
        .with(RoutesList)
        .and_then(super::content::register)
        .and_then(super::menus::register)
        .and_then(super::files::register)
        .and_then(super::imports::register)
        .and_then(super::accounts::register)
        .and_then(super::operate::register)
        .and_then(super::translations::register)
        .and_then(super::describe::register)
        .and_then(super::operations::register)
        .and_then(super::agents::register)
        .and_then(super::approvals::register)
        .and_then(super::undo::register)
        .and_then(super::preview::register)
        .and_then(super::structure::register)
        .and_then(super::library::register)
        .and_then(super::renditions::register)
        .and_then(super::share::register)
}

/// `lines` as a dry run says them: what would be so, and that nothing was changed.
pub(super) fn said(lines: Vec<String>, dry_run: bool) -> Vec<String> {
    if !dry_run {
        return lines;
    }
    lines
        .into_iter()
        .map(|line| format!("Dry run: {line}"))
        .chain(["Nothing was changed.".to_owned()])
        .collect()
}

/// No input.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Nothing {}

// ---------------------------------------------------------------------------------------
// cache.clear
// ---------------------------------------------------------------------------------------

const CACHE_CLEAR_TOOL: Definition = Definition {
    name: "cache.clear",
    summary: "Clear every cache, on every instance (the site is slower until it warms up again).",
    permissions: &[CACHE_ADMINISTER],
    authority: false,
    effect: Effect::Write,
    idempotent: true,
    audit: Some(CACHE_CLEAR.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape::words(&["cache", "clear"]),
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Cleared {
    /// Whether the caches were cleared (false in a dry run).
    cleared: bool,
    /// What is (or would be) cleared.
    scope: String,
}

struct CacheClear;

#[async_trait]
impl Tool<AppContext, Invoker> for CacheClear {
    type Input = Nothing;
    type Output = Cleared;
    type Plan = ();

    fn definition(&self) -> &'static Definition {
        &CACHE_CLEAR_TOOL
    }

    /// What `run_cache_action` checks under the gate's lock, read now: the same refusal.
    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<()> {
        site.require(CACHE_ADMINISTER).await
    }

    async fn commit(&self, site: &Writes<'_>, (): ()) -> Result<Cleared> {
        site.clear_caches(json!({ "scope": CACHE_SCOPE })).await?;
        Ok(Cleared {
            cleared: true,
            scope: CACHE_SCOPE.to_owned(),
        })
    }

    fn text(&self, output: &Cleared) -> Vec<String> {
        if output.cleared {
            vec!["Every cache was cleared.".to_owned()]
        } else {
            vec![format!(
                "Dry run: {} would be cleared; nothing was changed.",
                output.scope
            )]
        }
    }
}

impl Preview<AppContext, Invoker> for CacheClear {
    fn preview(&self, (): &()) -> Cleared {
        Cleared {
            cleared: false,
            scope: CACHE_SCOPE.to_owned(),
        }
    }
}

// ---------------------------------------------------------------------------------------
// user.create, user.block, user.unblock
// ---------------------------------------------------------------------------------------

const USER_CREATE_TOOL: Definition = Definition {
    name: "user.create",
    summary: "Create an active user account, with roles.",
    permissions: &[USER_ADMINISTER],
    authority: true,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::USER_CREATE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["username", "email"],
        renamed: &[("roles", "role")],
        secret: Some(("password", PASSWORD_ENV)),
        ..CliShape::words(&["user", "create"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct NewAccount {
    username: String,
    email: String,
    /// Roles to assign (each must exist), e.g. `administrator`.
    #[serde(default)]
    roles: Vec<String>,
    /// The password (checked against the policy). Never an argument on the command line.
    password: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Account {
    /// The new account's id (none in a dry run).
    id: Option<String>,
    username: String,
    email: String,
    status: String,
    roles: Vec<String>,
    /// Whether it was only a dry run: no account was created.
    dry_run: bool,
}

struct UserCreate;

#[async_trait]
impl Tool<AppContext, Invoker> for UserCreate {
    type Input = NewAccount;
    type Output = Account;
    type Plan = UserChange;

    fn definition(&self) -> &'static Definition {
        &USER_CREATE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: NewAccount) -> Result<UserChange> {
        for role in &input.roles {
            site.role(role).await?;
        }
        Ok(UserChange {
            username: input.username,
            email: input.email,
            status: UserStatus::Active,
            roles: input.roles,
            password: Some(input.password),
        })
    }

    async fn commit(&self, site: &Writes<'_>, change: UserChange) -> Result<Account> {
        let roles = change.roles.clone();
        let user = site.create_user(change).await?;
        Ok(Account {
            id: Some(user.id.to_string()),
            username: user.username,
            email: user.email,
            status: user.status.as_str().to_owned(),
            roles,
            dry_run: false,
        })
    }

    fn text(&self, output: &Account) -> Vec<String> {
        let roles = if output.roles.is_empty() {
            String::new()
        } else {
            format!(" with roles {}", output.roles.join(", "))
        };
        match &output.id {
            Some(id) => vec![format!("Created user {} ({id}){roles}", output.username)],
            None => said(
                vec![format!("user {} would be created{roles}.", output.username)],
                true,
            ),
        }
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for UserCreate {
    fn preview(&self, change: &UserChange) -> Account {
        Account {
            id: None,
            username: change.username.clone(),
            email: change.email.clone(),
            status: change.status.as_str().to_owned(),
            roles: change.roles.clone(),
            dry_run: true,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, change: &UserChange) -> Result<()> {
        site.rehearse_change(Change::CreateUser(change)).await
    }
}

const USER_BLOCK_TOOL: Definition = Definition {
    name: "user.block",
    summary: "Block a user: they can no longer sign in (the last active administrator cannot be blocked).",
    permissions: &[USER_ADMINISTER],
    authority: true,
    effect: Effect::Write,
    idempotent: true,
    audit: Some(actions::USER_STATUS.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["username"],
        ..CliShape::words(&["user", "block"])
    },
    not_on: &[],
};

const USER_UNBLOCK_TOOL: Definition = Definition {
    name: "user.unblock",
    summary: "Unblock a user.",
    cli: CliShape {
        positional: &["username"],
        ..CliShape::words(&["user", "unblock"])
    },
    ..USER_BLOCK_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Username {
    pub(super) username: String,
}

/// The account called `username`, or not found.
pub(super) async fn account_named(site: &Reads<'_>, username: &str) -> Result<User> {
    site.user_named(username)
        .await?
        .ok_or_else(|| Error::not_found(format!("user `{username}`")))
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct AccountStatus {
    username: String,
    status: String,
    /// Whether it was only a dry run: the account is as it was.
    dry_run: bool,
}

/// `user.block` (to [`UserStatus::Blocked`]) or `user.unblock` (to [`UserStatus::Active`]).
struct UserStatusTool(UserStatus);

#[async_trait]
impl Tool<AppContext, Invoker> for UserStatusTool {
    type Input = Username;
    type Output = AccountStatus;
    /// The account and its name.
    type Plan = (Uuid, String);

    fn definition(&self) -> &'static Definition {
        if self.0 == UserStatus::Blocked {
            &USER_BLOCK_TOOL
        } else {
            &USER_UNBLOCK_TOOL
        }
    }

    async fn plan(&self, site: &Reads<'_>, input: Username) -> Result<(Uuid, String)> {
        let user = account_named(site, &input.username).await?;
        Ok((user.id, user.username))
    }

    async fn commit(&self, site: &Writes<'_>, (id, _): (Uuid, String)) -> Result<AccountStatus> {
        // Under the site-wide lock: the last active administrator cannot be blocked.
        let user = site.set_user_status(id, self.0).await?;
        Ok(AccountStatus {
            username: user.username,
            status: user.status.as_str().to_owned(),
            dry_run: false,
        })
    }

    fn text(&self, output: &AccountStatus) -> Vec<String> {
        let verb = if output.dry_run { "would be" } else { "is now" };
        said(
            vec![format!("{} {verb} {}", output.username, output.status)],
            output.dry_run,
        )
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for UserStatusTool {
    fn preview(&self, (_, username): &(Uuid, String)) -> AccountStatus {
        AccountStatus {
            username: username.clone(),
            status: self.0.as_str().to_owned(),
            dry_run: true,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, (id, _): &(Uuid, String)) -> Result<()> {
        site.rehearse_change(Change::Status(*id, self.0)).await
    }
}

// ---------------------------------------------------------------------------------------
// role.list, role.create
// ---------------------------------------------------------------------------------------

const ROLE_LIST_TOOL: Definition = Definition {
    name: "role.list",
    summary: "List roles and their permissions.",
    permissions: &[ROLE_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("roles"),
        ..CliShape::words(&["role", "list"])
    },
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RoleRow {
    name: String,
    label: String,
    /// An administrator role holds every permission.
    is_admin: bool,
    /// What it is granted (empty for an administrator role, which holds everything).
    permissions: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Roles {
    roles: Vec<RoleRow>,
}

struct RoleList;

#[async_trait]
impl Tool<AppContext, Invoker> for RoleList {
    type Input = Nothing;
    type Output = Roles;
    type Plan = Roles;

    fn definition(&self) -> &'static Definition {
        &ROLE_LIST_TOOL
    }

    async fn commit(&self, _: &Writes<'_>, roles: Roles) -> Result<Roles> {
        Ok(roles)
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<Roles> {
        let mut roles = Vec::new();
        for role in site.roles().await? {
            let permissions = if role.is_admin {
                Vec::new()
            } else {
                site.role_permissions(&role.name).await?
            };
            roles.push(RoleRow {
                name: role.name,
                label: role.label,
                is_admin: role.is_admin,
                permissions,
            });
        }
        Ok(Roles { roles })
    }

    fn text(&self, output: &Roles) -> Vec<String> {
        output
            .roles
            .iter()
            .map(|role| {
                let permissions = if role.is_admin {
                    "every permission".to_owned()
                } else if role.permissions.is_empty() {
                    "no permissions".to_owned()
                } else {
                    role.permissions.join(", ")
                };
                format!("{} ({}): {permissions}", role.name, role.label)
            })
            .collect()
    }
}

const ROLE_CREATE_TOOL: Definition = Definition {
    name: "role.create",
    summary: "Create a role (not an administrator role) with the given permissions.",
    permissions: &[ROLE_ADMINISTER],
    authority: true,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::ROLE_CREATE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["name", "label"],
        renamed: &[("grants", "grant")],
        ..CliShape::words(&["role", "create"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct NewRoleInput {
    /// The key, e.g. `editor`.
    name: String,
    /// The label people see, e.g. `Editor`.
    label: String,
    /// Permissions to grant, e.g. `admin.access`.
    #[serde(default)]
    grants: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct CreatedRole {
    name: String,
    label: String,
    grants: Vec<String>,
    /// Whether it was only a dry run: no role was created.
    dry_run: bool,
}

/// The role `input` describes.
fn new_role(input: &NewRoleInput) -> NewRole {
    NewRole {
        name: input.name.clone(),
        label: input.label.clone(),
        ..NewRole::default()
    }
}

struct RoleCreate;

#[async_trait]
impl Tool<AppContext, Invoker> for RoleCreate {
    type Input = NewRoleInput;
    type Output = CreatedRole;
    type Plan = NewRoleInput;

    fn definition(&self) -> &'static Definition {
        &ROLE_CREATE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: NewRoleInput) -> Result<NewRoleInput> {
        let unknown: Vec<&str> = input
            .grants
            .iter()
            .map(String::as_str)
            .filter(|permission| !site.declares(permission))
            .collect();
        if !unknown.is_empty() {
            return Err(Error::invalid(
                "grant",
                format!("unknown permissions: {}", unknown.join(", ")),
            ));
        }
        Ok(input)
    }

    async fn commit(&self, site: &Writes<'_>, input: NewRoleInput) -> Result<CreatedRole> {
        // Atomic: refused permissions leave no role behind.
        let role = site
            .create_role(new_role(&input), input.grants.clone())
            .await?;
        Ok(CreatedRole {
            name: role.name,
            label: role.label,
            grants: input.grants,
            dry_run: false,
        })
    }

    fn text(&self, output: &CreatedRole) -> Vec<String> {
        let granted = if output.grants.is_empty() {
            "no permissions".to_owned()
        } else {
            output.grants.join(", ")
        };
        let role = format!("{} ({}) with {granted}", output.name, output.label);
        if output.dry_run {
            said(vec![format!("role {role} would be created.")], true)
        } else {
            vec![format!("Created role {role}")]
        }
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for RoleCreate {
    fn preview(&self, input: &NewRoleInput) -> CreatedRole {
        CreatedRole {
            name: input.name.clone(),
            label: input.label.clone(),
            grants: input.grants.clone(),
            dry_run: true,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, input: &NewRoleInput) -> Result<()> {
        site.rehearse_change(Change::CreateRole(&new_role(input), &input.grants))
            .await
    }
}

// ---------------------------------------------------------------------------------------
// role.permissions, role.grant, role.revoke
// ---------------------------------------------------------------------------------------

const ROLE_PERMISSIONS_TOOL: Definition = Definition {
    name: "role.permissions",
    summary: "What one role is granted.",
    permissions: &[ROLE_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["role"],
        ..CliShape::words(&["role", "permissions"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RoleName {
    /// The role's key, e.g. `editor`.
    pub(super) role: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub(super) struct RoleGrantsOutput {
    role: String,
    /// An administrator role holds every permission (its grants are not listed).
    is_admin: bool,
    /// What it is granted.
    permissions: Vec<String>,
    /// Whether this call changed its grants, or in a dry run would (always false for
    /// `role.permissions`).
    changed: bool,
    /// Whether it was only a dry run: `permissions` is what the role would be granted.
    dry_run: bool,
}

/// The lines of a role's grants for a person.
fn grants_text(output: &RoleGrantsOutput) -> Vec<String> {
    let permissions = if output.is_admin {
        "every permission".to_owned()
    } else if output.permissions.is_empty() {
        "no permissions".to_owned()
    } else {
        output.permissions.join(", ")
    };
    vec![format!("{}: {permissions}", output.role)]
}

struct RolePermissions;

#[async_trait]
impl Tool<AppContext, Invoker> for RolePermissions {
    type Input = RoleName;
    type Output = RoleGrantsOutput;
    type Plan = RoleGrantsOutput;

    fn definition(&self) -> &'static Definition {
        &ROLE_PERMISSIONS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: RoleName) -> Result<RoleGrantsOutput> {
        let role = site.role(&input.role).await?;
        let permissions = if role.is_admin {
            Vec::new()
        } else {
            site.role_permissions(&role.name).await?
        };
        Ok(RoleGrantsOutput {
            role: role.name,
            is_admin: role.is_admin,
            permissions,
            changed: false,
            dry_run: false,
        })
    }

    async fn commit(&self, _: &Writes<'_>, output: RoleGrantsOutput) -> Result<RoleGrantsOutput> {
        Ok(output)
    }

    fn text(&self, output: &RoleGrantsOutput) -> Vec<String> {
        grants_text(output)
    }
}

const ROLE_GRANT_TOOL: Definition = Definition {
    name: "role.grant",
    summary: "Grant permissions to a role, through the authority gate with the permission page's rules (the command line only today: no web front carries a step-up).",
    permissions: &[ROLE_ADMINISTER],
    authority: true,
    effect: Effect::Write,
    idempotent: true,
    audit: Some(actions::ROLE_GRANTS.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["role"],
        renamed: &[("permissions", "permission")],
        ..CliShape::words(&["role", "grant"])
    },
    not_on: &[],
};

const ROLE_REVOKE_TOOL: Definition = Definition {
    name: "role.revoke",
    summary: "Revoke permissions from a role, through the authority gate with the permission page's rules (the command line only today: no web front carries a step-up).",
    cli: CliShape {
        positional: &["role"],
        renamed: &[("permissions", "permission")],
        ..CliShape::words(&["role", "revoke"])
    },
    ..ROLE_GRANT_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GrantInput {
    /// The role's key, e.g. `editor`.
    role: String,
    /// The permissions, e.g. `content.view_published`.
    permissions: Vec<String>,
    /// Grant a restricted permission to `authenticated`, knowing it gives it to everyone (a dry
    /// run does without).
    #[serde(default)]
    confirm_restricted: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RevokeInput {
    /// The role's key, e.g. `editor`.
    role: String,
    /// The permissions, e.g. `content.view_published`.
    permissions: Vec<String>,
}

/// A change of one role's grants, checked as far as it can be outside the gate.
pub(super) struct GrantsPlan {
    role: String,
    /// What it is granted now.
    held: Vec<String>,
    add: Vec<String>,
    remove: Vec<String>,
    confirmed: bool,
}

/// The role exists and at least one permission is named — the gate decides the rest under its
/// lock: who may change grants at all, an administrator role (refused: it keeps no grants), what
/// the caller may grant or revoke, restricted permissions, and that no one locks themselves or
/// the site out of role administration.
async fn grants_plan(
    site: &Reads<'_>,
    role: &str,
    permissions: &[String],
) -> Result<(String, Vec<String>)> {
    let role = site.role(role).await?;
    if permissions.is_empty() {
        return Err(Error::invalid("permission", "name at least one permission"));
    }
    let held = site.role_permissions(&role.name).await?;
    Ok((role.name, held))
}

/// The change of grants `plan` would make, made and taken back by the gate. As for every tool, a
/// dry run is not asked for the confirmation the change itself needs (sixty-eighth review BI17).
async fn grants_rehearsal(site: &Reads<'_>, plan: &GrantsPlan) -> Result<()> {
    site.rehearse_change(Change::Grants {
        role: &plan.role,
        add: &plan.add,
        remove: &plan.remove,
        confirmed: true,
    })
    .await
}

/// The role's grants as `plan` would leave them.
fn grants_preview(plan: &GrantsPlan) -> RoleGrantsOutput {
    let held: BTreeSet<&String> = plan.held.iter().collect();
    let after: BTreeSet<&String> = held
        .iter()
        .copied()
        .chain(&plan.add)
        .filter(|permission| !plan.remove.contains(permission))
        .collect();
    RoleGrantsOutput {
        role: plan.role.clone(),
        is_admin: false,
        changed: after != held,
        permissions: after.into_iter().cloned().collect(),
        dry_run: true,
    }
}

/// The gate's change of grants, reported as stored.
async fn grants_commit(site: &Writes<'_>, plan: GrantsPlan) -> Result<RoleGrantsOutput> {
    let (permissions, changed) = site
        .change_grants(&plan.role, plan.add, plan.remove, plan.confirmed)
        .await?;
    Ok(RoleGrantsOutput {
        role: plan.role,
        // The gate refuses an administrator role's grants.
        is_admin: false,
        permissions,
        changed,
        dry_run: false,
    })
}

fn grants_changed_text(output: &RoleGrantsOutput) -> Vec<String> {
    let mut lines = grants_text(output);
    if !output.changed {
        lines.push("No changes: the role's grants already were so.".to_owned());
    }
    said(lines, output.dry_run)
}

struct RoleGrant;

#[async_trait]
impl Tool<AppContext, Invoker> for RoleGrant {
    type Input = GrantInput;
    type Output = RoleGrantsOutput;
    type Plan = GrantsPlan;

    fn definition(&self) -> &'static Definition {
        &ROLE_GRANT_TOOL
    }

    /// As [`grants_plan`], and every permission granted is declared.
    async fn plan(&self, site: &Reads<'_>, input: GrantInput) -> Result<GrantsPlan> {
        let (role, held) = grants_plan(site, &input.role, &input.permissions).await?;
        let unknown: Vec<&str> = input
            .permissions
            .iter()
            .map(String::as_str)
            .filter(|permission| !site.declares(permission))
            .collect();
        if !unknown.is_empty() {
            return Err(Error::invalid(
                "permission",
                format!("unknown permissions: {}", unknown.join(", ")),
            ));
        }
        Ok(GrantsPlan {
            role,
            held,
            add: input.permissions,
            remove: Vec::new(),
            confirmed: input.confirm_restricted,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: GrantsPlan) -> Result<RoleGrantsOutput> {
        grants_commit(site, plan).await
    }

    fn text(&self, output: &RoleGrantsOutput) -> Vec<String> {
        grants_changed_text(output)
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for RoleGrant {
    fn preview(&self, plan: &GrantsPlan) -> RoleGrantsOutput {
        grants_preview(plan)
    }

    async fn rehearse(&self, site: &Reads<'_>, plan: &GrantsPlan) -> Result<()> {
        grants_rehearsal(site, plan).await
    }
}

struct RoleRevoke;

#[async_trait]
impl Tool<AppContext, Invoker> for RoleRevoke {
    type Input = RevokeInput;
    type Output = RoleGrantsOutput;
    type Plan = GrantsPlan;

    fn definition(&self) -> &'static Definition {
        &ROLE_REVOKE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: RevokeInput) -> Result<GrantsPlan> {
        let (role, held) = grants_plan(site, &input.role, &input.permissions).await?;
        Ok(GrantsPlan {
            role,
            held,
            add: Vec::new(),
            remove: input.permissions,
            confirmed: false,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: GrantsPlan) -> Result<RoleGrantsOutput> {
        grants_commit(site, plan).await
    }

    fn text(&self, output: &RoleGrantsOutput) -> Vec<String> {
        grants_changed_text(output)
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for RoleRevoke {
    fn preview(&self, plan: &GrantsPlan) -> RoleGrantsOutput {
        grants_preview(plan)
    }

    async fn rehearse(&self, site: &Reads<'_>, plan: &GrantsPlan) -> Result<()> {
        grants_rehearsal(site, plan).await
    }
}

// ---------------------------------------------------------------------------------------
// config.export, config.import
// ---------------------------------------------------------------------------------------

const CONFIG_EXPORT_TOOL: Definition = Definition {
    name: "config.export",
    summary: "Every configuration document the caller administers (secrets redacted but for the command line).",
    permissions: &[CONFIG_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        files: Files::DirectoryOut("documents"),
        ..CliShape::words(&["config", "export"])
    },
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Exported {
    /// The documents, by name.
    documents: BTreeMap<String, Value>,
}

struct ConfigExport;

#[async_trait]
impl Tool<AppContext, Invoker> for ConfigExport {
    type Input = Nothing;
    type Output = Exported;
    type Plan = Exported;

    fn definition(&self) -> &'static Definition {
        &CONFIG_EXPORT_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<Exported> {
        // What the caller administers: the actor's authority, which the gate narrows to its
        // scope for every read (never past a token's scope).
        Ok(Exported {
            documents: site.exported_configuration().await?,
        })
    }

    async fn commit(&self, _: &Writes<'_>, exported: Exported) -> Result<Exported> {
        Ok(exported)
    }

    fn text(&self, output: &Exported) -> Vec<String> {
        vec![format!(
            "Exported {} configuration documents",
            output.documents.len()
        )]
    }
}

const CONFIG_IMPORT_TOOL: Definition = Definition {
    name: "config.import",
    summary: "Make the stored configuration match the documents given exactly: documents not given are deleted (site-local ones are kept). With `only`, import just the documents named and leave every other one as it is.",
    permissions: &[CONFIG_ADMINISTER],
    authority: true,
    effect: Effect::Destructive,
    idempotent: true,
    audit: Some(actions::CONFIG_IMPORT.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        files: Files::DirectoryIn("documents"),
        ..CliShape::words(&["config", "import"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToImport {
    /// The documents, by name.
    documents: BTreeMap<String, Value>,
    /// Import only these documents (each one given, at least one); leave every other one as it is.
    #[serde(default)]
    only: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub(super) struct Imported {
    created: Vec<String>,
    updated: Vec<String>,
    deleted: Vec<String>,
    /// Worth knowing, not stopping the import (in the structured formats; the text keeps the
    /// command's earlier output).
    warnings: Vec<String>,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
}

struct ConfigImport;

/// What an import was planned to do: the documents, and what the dry run said.
pub(super) struct ImportPlan {
    documents: Documents,
    scope: ImportScope,
    would: Imported,
}

pub(super) fn imported(summary: corlith_entity::ImportSummary, dry_run: bool) -> Imported {
    Imported {
        created: summary.created,
        updated: summary.updated,
        deleted: summary.deleted,
        warnings: summary.warnings,
        dry_run,
    }
}

/// What an import did, or would do, for a person.
pub(super) fn import_text(output: &Imported) -> Vec<String> {
    if output.created.is_empty() && output.updated.is_empty() && output.deleted.is_empty() {
        return vec!["No changes: the configuration already matches.".to_owned()];
    }
    let prefix = if output.dry_run { "would be " } else { "" };
    let mut lines = Vec::new();
    for (names, verb) in [
        (&output.created, "created"),
        (&output.updated, "updated"),
        (&output.deleted, "deleted"),
    ] {
        lines.extend(names.iter().map(|name| format!("{name}: {prefix}{verb}")));
    }
    if output.dry_run {
        lines.push("Dry run: nothing was changed.".to_owned());
    }
    lines
}

#[async_trait]
impl Tool<AppContext, Invoker> for ConfigImport {
    type Input = ToImport;
    type Output = Imported;
    type Plan = ImportPlan;

    fn definition(&self) -> &'static Definition {
        &CONFIG_IMPORT_TOOL
    }

    /// The gate's preview of the import: the same step-up and every check, from a read of the
    /// store, no lock taken and nothing written (and no code path of the import's own).
    async fn plan(&self, site: &Reads<'_>, input: ToImport) -> Result<ImportPlan> {
        let documents = Documents::from_values(input.documents)?;
        // "Only these: none" is not "everything" (forty-first review AH4): absence is the full
        // import, an empty list is refused.
        let scope = match input.only {
            None => ImportScope::Everything,
            Some(names) if names.is_empty() => {
                return Err(Error::invalid("only", "name at least one document"));
            }
            Some(names) => ImportScope::Only(names.into_iter().collect()),
        };
        let summary = site.preview_import(documents.clone(), &scope).await?;
        Ok(ImportPlan {
            documents,
            scope,
            would: imported(summary, true),
        })
    }

    /// The same documents, imported: the gate checks again under its lock and records it.
    async fn commit(&self, site: &Writes<'_>, plan: ImportPlan) -> Result<Imported> {
        let summary = site
            .import_configuration(plan.documents, &plan.scope)
            .await?;
        Ok(imported(summary, false))
    }

    fn text(&self, output: &Imported) -> Vec<String> {
        import_text(output)
    }
}

impl Preview<AppContext, Invoker> for ConfigImport {
    fn preview(&self, plan: &ImportPlan) -> Imported {
        plan.would.clone()
    }
}

// ---------------------------------------------------------------------------------------
// search.status, jobs.list
// ---------------------------------------------------------------------------------------

const SEARCH_STATUS_TOOL: Definition = Definition {
    name: "search.status",
    summary: "The search index in use, how many documents it holds and the last rebuild.",
    permissions: &[crate::search::SEARCH_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape::words(&["search", "status"]),
    not_on: &[],
};

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub(super) struct Rebuild {
    #[serde(default)]
    state: String,
    #[serde(default)]
    done: u64,
    #[serde(default)]
    total: u64,
    #[serde(default)]
    finished_at: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub(super) struct IndexStatus {
    index: String,
    documents: u64,
    /// The last rebuild, if there was one.
    rebuild: Option<Rebuild>,
}

/// The search index's status, typed.
async fn index_status(site: &Reads<'_>) -> Result<IndexStatus> {
    serde_json::from_value(site.search_status().await?).map_err(Error::internal)
}

struct SearchStatus;

#[async_trait]
impl Tool<AppContext, Invoker> for SearchStatus {
    type Input = Nothing;
    type Output = IndexStatus;
    type Plan = IndexStatus;

    fn definition(&self) -> &'static Definition {
        &SEARCH_STATUS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<IndexStatus> {
        index_status(site).await
    }

    async fn commit(&self, _: &Writes<'_>, status: IndexStatus) -> Result<IndexStatus> {
        Ok(status)
    }

    fn text(&self, output: &IndexStatus) -> Vec<String> {
        vec![
            format!("Index: {}", output.index),
            format!("Documents: {}", output.documents),
            match &output.rebuild {
                None => "Last rebuild: none".to_owned(),
                Some(rebuild) => format!(
                    "Last rebuild: {} ({} of {} rows){}",
                    if rebuild.state.is_empty() {
                        "unknown"
                    } else {
                        &rebuild.state
                    },
                    rebuild.done,
                    rebuild.total,
                    rebuild
                        .finished_at
                        .as_deref()
                        .map(|at| format!(", finished {at}"))
                        .unwrap_or_default(),
                ),
            },
        ]
    }
}

const JOBS_LIST_TOOL: Definition = Definition {
    name: "jobs.list",
    summary: "List background jobs, newest first (never their payloads).",
    permissions: &[JOBS_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        renamed: &[("job_type", "type")],
        rows: Some("jobs"),
        ..CliShape::words(&["jobs", "list"])
    },
    not_on: &[],
};

fn default_limit() -> u32 {
    50
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct JobsQuery {
    /// Only jobs in this state: pending, running, succeeded, dead or cancelled.
    #[serde(default)]
    state: Option<String>,
    /// Only this queue.
    #[serde(default)]
    queue: Option<String>,
    /// Only this job type.
    #[serde(default)]
    job_type: Option<String>,
    /// At most this many (default 50, at most 500).
    #[serde(default = "default_limit")]
    limit: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct JobRow {
    id: String,
    state: String,
    queue: String,
    job_type: String,
    attempts: u32,
    max_attempts: u32,
    /// The last error (redacted and bounded).
    last_error: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Jobs {
    jobs: Vec<JobRow>,
}

struct JobsList;

#[async_trait]
impl Tool<AppContext, Invoker> for JobsList {
    type Input = JobsQuery;
    type Output = Jobs;
    type Plan = Jobs;

    fn definition(&self) -> &'static Definition {
        &JOBS_LIST_TOOL
    }

    async fn commit(&self, _: &Writes<'_>, jobs: Jobs) -> Result<Jobs> {
        Ok(jobs)
    }

    async fn plan(&self, site: &Reads<'_>, input: JobsQuery) -> Result<Jobs> {
        let state = input
            .state
            .as_deref()
            .map(|text| {
                JobState::parse(text).ok_or_else(|| {
                    Error::invalid(
                        "state",
                        format!(
                            "`{text}` is not a job state (pending, running, succeeded, dead, cancelled)"
                        ),
                    )
                })
            })
            .transpose()?;
        let filter = JobFilter {
            state,
            queue: input.queue,
            job_type: input.job_type,
            producer: None,
            limit: input.limit,
            offset: 0,
        };
        let jobs = site
            .jobs(&filter)
            .await?
            .into_iter()
            .map(|job| JobRow {
                id: job.id.to_string(),
                state: job.state.as_str().to_owned(),
                queue: job.queue,
                job_type: job.job_type,
                attempts: job.attempts,
                max_attempts: job.max_attempts,
                last_error: job.last_error,
            })
            .collect();
        Ok(Jobs { jobs })
    }

    fn text(&self, output: &Jobs) -> Vec<String> {
        if output.jobs.is_empty() {
            return vec!["No jobs.".to_owned()];
        }
        output
            .jobs
            .iter()
            .map(|job| {
                format!(
                    "{}  {}  {:8}  {}  attempt {}/{}  {}",
                    job.id,
                    job.state,
                    job.queue,
                    job.job_type,
                    job.attempts,
                    job.max_attempts,
                    job.last_error.as_deref().unwrap_or("")
                )
            })
            .collect()
    }
}

const JOBS_SHOW_TOOL: Definition = Definition {
    name: "jobs.show",
    summary: "Show one background job: its state, its times and why its attempts failed (never its payload).",
    permissions: &[JOBS_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["id"],
        rows: Some("failed_attempts"),
        ..CliShape::words(&["jobs", "show"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct JobQuery {
    /// The job's id, as `jobs.list` gives it.
    id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct AttemptRow {
    /// Counted from 1, and from 1 again when somebody has the job tried again.
    attempt: u32,
    /// `failed`, `timed_out`, `panicked`, or `lost`: its worker stopped.
    outcome: String,
    /// Why (redacted and bounded).
    error: String,
    worker: Option<String>,
    started_at: String,
    ended_at: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct JobShown {
    id: String,
    state: String,
    queue: String,
    /// Whether that queue is paused.
    queue_paused: bool,
    job_type: String,
    /// Who queued it.
    producer: String,
    priority: i32,
    attempts: u32,
    max_attempts: u32,
    created_at: String,
    /// When it is due, or was.
    run_at: String,
    started_at: Option<String>,
    finished_at: Option<String>,
    /// The worker that runs it.
    worker: Option<String>,
    /// Somebody asked for it to stop.
    cancel_requested: bool,
    /// Its payload holds secrets or says who somebody is.
    sensitive: bool,
    /// What its type says of it.
    summary: Value,
    last_error: Option<String>,
    /// Its failed attempts, oldest first.
    failed_attempts: Vec<AttemptRow>,
    /// What may be done with it: `retry`, `cancel`.
    actions: Vec<String>,
}

struct JobsShow;

#[async_trait]
impl Tool<AppContext, Invoker> for JobsShow {
    type Input = JobQuery;
    type Output = JobShown;
    type Plan = JobShown;

    fn definition(&self) -> &'static Definition {
        &JOBS_SHOW_TOOL
    }

    async fn commit(&self, _: &Writes<'_>, job: JobShown) -> Result<JobShown> {
        Ok(job)
    }

    async fn plan(&self, site: &Reads<'_>, input: JobQuery) -> Result<JobShown> {
        let id = Uuid::parse_str(input.id.trim())
            .map_err(|_| Error::invalid("id", "this is not a job's id"))?;
        let (job, attempts) = site.job(id).await?.ok_or_else(|| Error::not_found("job"))?;
        let at = |at: chrono::DateTime<chrono::Utc>| {
            at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        };
        let paused = site.paused_queues().await?;
        let mut actions = Vec::new();
        if job.can_retry() {
            actions.push("retry".to_owned());
        }
        if job.can_cancel() {
            actions.push("cancel".to_owned());
        }
        Ok(JobShown {
            id: job.id.to_string(),
            state: job.state.as_str().to_owned(),
            queue_paused: paused.iter().any(|paused| paused.queue == job.queue),
            queue: job.queue,
            job_type: job.job_type,
            producer: job.producer,
            priority: job.priority,
            attempts: job.attempts,
            max_attempts: job.max_attempts,
            created_at: at(job.created_at),
            run_at: at(job.run_at),
            started_at: job.started_at.map(at),
            finished_at: job.finished_at.map(at),
            worker: job.locked_by,
            cancel_requested: job.cancel_requested,
            sensitive: job.sensitive,
            summary: job.summary,
            last_error: job.last_error,
            failed_attempts: attempts
                .into_iter()
                .map(|attempt| AttemptRow {
                    attempt: attempt.attempt,
                    outcome: attempt.outcome.as_str().to_owned(),
                    error: attempt.error,
                    worker: attempt.worker,
                    started_at: at(attempt.started_at),
                    ended_at: at(attempt.ended_at),
                })
                .collect(),
            actions,
        })
    }

    fn text(&self, job: &JobShown) -> Vec<String> {
        let mut lines = vec![
            format!("Job {}", job.id),
            format!("Type: {} (queued by {})", job.job_type, job.producer),
            format!(
                "State: {}{}",
                job.state,
                if job.cancel_requested && job.state == "running" {
                    ", asked to stop"
                } else {
                    ""
                }
            ),
            format!(
                "Queue: {}{}, priority {}",
                job.queue,
                if job.queue_paused { " (paused)" } else { "" },
                job.priority
            ),
            format!("Attempts: {} of {}", job.attempts, job.max_attempts),
            format!("Queued: {}", job.created_at),
            format!("Due: {}", job.run_at),
        ];
        for (name, value) in [
            ("Started", &job.started_at),
            ("Finished", &job.finished_at),
            ("Worker", &job.worker),
            ("Last error", &job.last_error),
        ] {
            if let Some(value) = value {
                lines.push(format!("{name}: {value}"));
            }
        }
        if job.sensitive {
            lines.push("Its payload is private and not shown.".to_owned());
        } else if !job.summary.is_null() {
            lines.push(format!("About: {}", job.summary));
        }
        for attempt in &job.failed_attempts {
            lines.push(format!(
                "Attempt {} {} at {}: {}",
                attempt.attempt, attempt.outcome, attempt.ended_at, attempt.error
            ));
        }
        for action in &job.actions {
            lines.push(format!("Possible: corlith jobs {action} {}", job.id));
        }
        lines
    }
}

// ---------------------------------------------------------------------------------------
// site.status, routes.list
// ---------------------------------------------------------------------------------------

/// Who may read the site's status and routes (declared by the system module).
pub const SITE_STATUS: &str = "site.status";

const SITE_STATUS_TOOL: Definition = Definition {
    name: "site.status",
    summary: "The site's version, database and its migrations, storage, mail, jobs, search, cache backend and scheduled backups.",
    permissions: &[SITE_STATUS],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape::words(&["status"]),
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct DatabaseStatus {
    /// `postgres`, `mysql` or `sqlite`.
    backend: String,
    /// Migrations this code knows that are completely applied.
    migrations_applied: usize,
    /// Migrations this code knows that are not (`provider/name`).
    migrations_pending: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct StorageStatus {
    /// Where public files are stored.
    public: String,
    /// Where private files are stored.
    private: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct MailStatus {
    transport: String,
    configured: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct JobCountRow {
    queue: String,
    state: String,
    count: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Status {
    version: String,
    database: DatabaseStatus,
    storage: StorageStatus,
    mail: MailStatus,
    jobs: Vec<JobCountRow>,
    /// The job queues somebody paused.
    paused_queues: Vec<String>,
    search: IndexStatus,
    /// The cache backend: `none`, `memory`, `database` or `chain`.
    cache: String,
    /// The backups the site makes by itself, when it does.
    backups: Option<crate::backup::schedule::Report>,
}

struct SiteStatus;

#[async_trait]
impl Tool<AppContext, Invoker> for SiteStatus {
    type Input = Nothing;
    type Output = Status;
    type Plan = Status;

    fn definition(&self) -> &'static Definition {
        &SITE_STATUS_TOOL
    }

    async fn commit(&self, _: &Writes<'_>, status: Status) -> Result<Status> {
        Ok(status)
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<Status> {
        let recorded = site.applied_steps().await?;
        let (mut applied, mut pending) = (0, Vec::new());
        for migration in &site.facts().migrations {
            let done = recorded
                .iter()
                .filter(|(provider, name, _)| {
                    provider == migration.provider && name == migration.name
                })
                .count();
            if done < migration.steps.len() {
                pending.push(format!("{}/{}", migration.provider, migration.name));
            } else {
                applied += 1;
            }
        }
        let (public, private) = site.storage();
        let (transport, configured) = site.mail();
        Ok(Status {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            database: DatabaseStatus {
                backend: site.database_backend().to_owned(),
                migrations_applied: applied,
                migrations_pending: pending,
            },
            storage: StorageStatus { public, private },
            mail: MailStatus {
                transport: transport.to_owned(),
                configured,
            },
            jobs: site
                .job_counts()
                .await?
                .into_iter()
                .map(|count| JobCountRow {
                    queue: count.queue,
                    state: count.state.as_str().to_owned(),
                    count: count.count,
                })
                .collect(),
            paused_queues: site
                .paused_queues()
                .await?
                .into_iter()
                .map(|paused| paused.queue)
                .collect(),
            search: index_status(site).await?,
            cache: site
                .cache_backend()?
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            backups: site.scheduled_backups().await?,
        })
    }

    fn text(&self, output: &Status) -> Vec<String> {
        let pending = if output.database.migrations_pending.is_empty() {
            "none pending".to_owned()
        } else {
            format!("pending: {}", output.database.migrations_pending.join(", "))
        };
        let mut jobs: BTreeMap<&str, u64> = BTreeMap::new();
        for row in &output.jobs {
            *jobs.entry(row.state.as_str()).or_default() += row.count;
        }
        let jobs = if jobs.is_empty() {
            "none".to_owned()
        } else {
            jobs.iter()
                .map(|(state, count)| format!("{count} {state}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        vec![
            format!("Version: {}", output.version),
            format!(
                "Database: {}, {} migrations applied, {pending}",
                output.database.backend, output.database.migrations_applied
            ),
            format!(
                "Storage: public files in `{}`, private files in `{}`",
                output.storage.public, output.storage.private
            ),
            format!(
                "Mail: {}{}",
                output.mail.transport,
                if output.mail.configured {
                    ""
                } else {
                    " (not configured)"
                }
            ),
            if output.paused_queues.is_empty() {
                format!("Jobs: {jobs}")
            } else {
                format!("Jobs: {jobs}; paused: {}", output.paused_queues.join(", "))
            },
            format!(
                "Search: {} ({} documents)",
                output.search.index, output.search.documents
            ),
            format!("Cache: {}", output.cache),
            match &output.backups {
                Some(report) => format!("Backups: {report} ({})", report.place),
                None => "Backups: none on a schedule".to_owned(),
            },
        ]
    }
}

const ROUTES_LIST_TOOL: Definition = Definition {
    name: "routes.list",
    summary: "Every route of the site with what it needs: the modules' pages, the web API's operations and the tools.",
    permissions: &[SITE_STATUS],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("routes"),
        ..CliShape::words(&["routes"])
    },
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RouteRow {
    method: String,
    path: String,
    /// The module (or `api`, `tools`) that answers it.
    provider: String,
    /// What it needs, where it is declared: permissions, `account` (a signed-in caller), or
    /// `public`. Empty: the module's handler decides (not declared).
    needs: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RouteList {
    routes: Vec<RouteRow>,
}

struct RoutesList;

/// A route that needs a signed-in caller (and no particular permission).
const ACCOUNT: &str = "account";

/// What a tool's web route needs: a signed-in caller holding its permissions, confirmation for
/// a destructive one, and the step-up for one that changes authority — which no web API caller
/// has, so such a route is the command line's only (thirty-seventh review AD14).
fn tool_needs(definition: &Definition) -> Vec<String> {
    let mut needs = vec![ACCOUNT.to_owned()];
    needs.extend(definition.permissions.iter().map(|p| (*p).to_owned()));
    if definition.effect == Effect::Destructive {
        needs.push("confirm".to_owned());
    }
    if definition.authority {
        needs.push("step-up (command line only)".to_owned());
    }
    needs
}

#[async_trait]
impl Tool<AppContext, Invoker> for RoutesList {
    type Input = Nothing;
    type Output = RouteList;
    type Plan = RouteList;

    fn definition(&self) -> &'static Definition {
        &ROUTES_LIST_TOOL
    }

    async fn commit(&self, _: &Writes<'_>, routes: RouteList) -> Result<RouteList> {
        Ok(routes)
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<RouteList> {
        let mut routes: Vec<RouteRow> = site
            .facts()
            .routes
            .iter()
            .map(|route| RouteRow {
                method: route.method.clone(),
                path: route.path.clone(),
                provider: route.module.to_owned(),
                needs: Vec::new(),
            })
            .collect();
        routes.extend(corlith_api::OPERATIONS.iter().map(|op| RouteRow {
            method: op.method.as_str().to_owned(),
            path: op.path.to_owned(),
            provider: crate::api::API_MODULE.to_owned(),
            needs: vec![if op.needs_account { ACCOUNT } else { "public" }.to_owned()],
        }));
        routes.push(RouteRow {
            method: "GET".to_owned(),
            path: corlith_tools::openapi::TOOLS_PATH.to_owned(),
            provider: "tools".to_owned(),
            needs: vec![ACCOUNT.to_owned()],
        });
        routes.push(RouteRow {
            method: "POST".to_owned(),
            path: corlith_tools::openapi::AGENT_PATH.to_owned(),
            provider: "tools".to_owned(),
            needs: vec![ACCOUNT.to_owned()],
        });
        for described in super::registry()?.described() {
            let definition = described.definition;
            if definition.on(corlith_tools::Front::Api) {
                routes.push(RouteRow {
                    method: "POST".to_owned(),
                    path: corlith_tools::openapi::tool_path(definition.name),
                    provider: "tools".to_owned(),
                    needs: tool_needs(definition),
                });
            }
        }
        Ok(RouteList { routes })
    }

    fn text(&self, output: &RouteList) -> Vec<String> {
        output
            .routes
            .iter()
            .map(|route| {
                let needs = if route.needs.is_empty() {
                    "decided by its handler".to_owned()
                } else {
                    route.needs.join(", ")
                };
                format!(
                    "{:6} {}  ({}; {needs})",
                    route.method, route.path, route.provider
                )
            })
            .collect()
    }
}
