//! Accounts and roles beside their creation (ARCHITECTURE "Tools"): listed and shown, given and
//! taken roles, deleted; an account's sessions, listed and ended; the one-time sign-in link; a
//! role deleted. Every change is the gate's own, with the rules of the pages of accounts and
//! roles, and each has a dry run: the gate makes the change and takes it back
//! ([`Preview::rehearse`]).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_auth::{User, UserQuery, UserStatus};
use corlith_core::{Error, Result};
use corlith_tools::{CliShape, Definition, Effect, Front, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::defs::{RoleName, Username, account_named, said};
use super::{Change, Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::governance::actions;
use crate::governance::{ROLE_ADMINISTER, USER_ADMINISTER};

/// Who may see accounts (declared by `corlith-auth`).
const USER_VIEW: &str = "user.view";
/// Accounts a page holds unless asked.
const DEFAULT_PAGE: u32 = 50;
/// The most accounts a page holds.
const MAX_PAGE: u32 = 500;

/// Every tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with(UserList)?
        .with(UserShow)?
        .with_preview(UserDelete)?
        .with_preview(RoleChange(&USER_ASSIGN_ROLE_TOOL))?
        .with_preview(RoleChange(&USER_REMOVE_ROLE_TOOL))?
        .with(UserSessions)?
        .with_preview(UserEndSessions)?
        .with_preview(UserSignInLink)?
        .with_preview(RoleDelete)
}

fn time(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// `roles` as a line for a person.
fn roles_line(roles: &[String]) -> String {
    if roles.is_empty() {
        "no roles".to_owned()
    } else {
        roles.join(", ")
    }
}

// ---------------------------------------------------------------------------------------
// user.list, user.show
// ---------------------------------------------------------------------------------------

const USER_LIST_TOOL: Definition = Definition {
    name: "user.list",
    summary: "List accounts by username, with their roles.",
    permissions: &[USER_VIEW],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("users"),
        ..CliShape::words(&["user", "list"])
    },
    not_on: &[],
};

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct UsersInput {
    /// Only accounts with this in their username or email address (needs `user.administer`).
    search: Option<String>,
    /// Only accounts of this status: active, blocked or pending.
    status: Option<String>,
    /// At most this many (50 unless given, 500 at most).
    limit: Option<u32>,
    /// Pass over this many first.
    offset: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct UserRow {
    id: String,
    username: String,
    /// None (`null`) for a caller without `user.administer`, but for a person's own account.
    email: Option<String>,
    status: String,
    roles: Vec<String>,
    created_at: String,
    last_login_at: Option<String>,
}

fn user_row(site: &Reads<'_>, (user, roles): (User, Vec<String>)) -> UserRow {
    UserRow {
        id: user.id.to_string(),
        email: site.address_of(&user),
        username: user.username,
        status: user.status.as_str().to_owned(),
        roles,
        created_at: time(user.created_at),
        last_login_at: user.last_login_at.map(time),
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Users {
    users: Vec<UserRow>,
    /// How many match in all.
    total: i64,
}

struct UserList;

#[async_trait]
impl Tool<AppContext, Invoker> for UserList {
    type Input = UsersInput;
    type Output = Users;
    type Plan = Users;

    fn definition(&self) -> &'static Definition {
        &USER_LIST_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: UsersInput) -> Result<Users> {
        let status = input.status.map(UserStatus::try_from).transpose()?;
        let limit = input.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
        let (found, total) = site
            .accounts(&UserQuery {
                search: input.search,
                status,
                limit: i64::from(limit),
                offset: i64::from(input.offset.unwrap_or(0)),
            })
            .await?;
        Ok(Users {
            users: found
                .into_iter()
                .map(|account| user_row(site, account))
                .collect(),
            total,
        })
    }

    async fn commit(&self, _: &Writes<'_>, users: Users) -> Result<Users> {
        Ok(users)
    }

    fn text(&self, output: &Users) -> Vec<String> {
        output
            .users
            .iter()
            .map(|user| {
                let address = user
                    .email
                    .as_ref()
                    .map_or_else(String::new, |email| format!(" <{email}>"));
                format!(
                    "{}{address} {}: {}",
                    user.username,
                    user.status,
                    roles_line(&user.roles)
                )
            })
            .chain([format!("{} of {}", output.users.len(), output.total)])
            .collect()
    }
}

const USER_SHOW_TOOL: Definition = Definition {
    name: "user.show",
    summary: "Show one account: its status and its roles; to who administers accounts also whether its address is confirmed and whether it uses two-step sign-in.",
    cli: CliShape {
        positional: &["username"],
        ..CliShape::words(&["user", "show"])
    },
    ..USER_LIST_TOOL
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct UserDetail {
    id: String,
    username: String,
    /// None (`null`) for a caller without `user.administer`, but for a person's own account.
    email: Option<String>,
    /// Whether the address was confirmed. This and the next three are none (`null`) for a caller
    /// without `user.administer`, whom the pages of accounts do not show them either.
    email_confirmed: Option<bool>,
    /// When the address was confirmed.
    email_confirmed_at: Option<String>,
    status: String,
    roles: Vec<String>,
    /// Whether it signs in with a second step.
    two_step: Option<bool>,
    /// Whether one of its roles requires a second step.
    two_step_required: Option<bool>,
    created_at: String,
    updated_at: String,
    last_login_at: Option<String>,
}

struct UserShow;

#[async_trait]
impl Tool<AppContext, Invoker> for UserShow {
    type Input = Username;
    type Output = UserDetail;
    type Plan = UserDetail;

    fn definition(&self) -> &'static Definition {
        &USER_SHOW_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: Username) -> Result<UserDetail> {
        let user = account_named(site, &input.username).await?;
        let facts = site.account_facts(user.id).await?;
        let sign_in = facts.sign_in.as_ref();
        Ok(UserDetail {
            id: user.id.to_string(),
            email: site.address_of(&user),
            username: user.username,
            email_confirmed: sign_in.map(|facts| facts.confirmed_at.is_some()),
            email_confirmed_at: sign_in.and_then(|facts| facts.confirmed_at).map(time),
            status: user.status.as_str().to_owned(),
            two_step: sign_in.map(|facts| facts.two_step),
            two_step_required: sign_in.map(|facts| facts.two_step_required),
            roles: facts.roles,
            created_at: time(user.created_at),
            updated_at: time(user.updated_at),
            last_login_at: user.last_login_at.map(time),
        })
    }

    async fn commit(&self, _: &Writes<'_>, user: UserDetail) -> Result<UserDetail> {
        Ok(user)
    }

    fn text(&self, output: &UserDetail) -> Vec<String> {
        let or_never = |at: &Option<String>| at.clone().unwrap_or_else(|| "never".to_owned());
        let confirmed = match (output.email_confirmed, &output.email_confirmed_at) {
            (None, _) => String::new(),
            (Some(_), Some(at)) => format!(", confirmed {at}"),
            (Some(_), None) => ", not confirmed".to_owned(),
        };
        let mut lines = vec![
            format!("{} ({})", output.username, output.id),
            format!("Status: {}", output.status),
            format!("Roles: {}", roles_line(&output.roles)),
        ];
        if let Some(email) = &output.email {
            lines.push(format!("Email: {email}{confirmed}"));
        }
        if let Some(two_step) = output.two_step {
            lines.push(format!(
                "Two-step sign-in: {}",
                match (two_step, output.two_step_required) {
                    (true, _) => "on",
                    (false, Some(true)) => "required by a role, not set up yet",
                    (false, _) => "off",
                }
            ));
        }
        lines.push(format!("Created: {}", output.created_at));
        lines.push(format!(
            "Last signed in: {}",
            or_never(&output.last_login_at)
        ));
        lines
    }
}

// ---------------------------------------------------------------------------------------
// user.delete
// ---------------------------------------------------------------------------------------

const USER_DELETE_TOOL: Definition = Definition {
    name: "user.delete",
    summary: "Delete an account (never the last active administrator's); what it wrote stays.",
    permissions: &[USER_ADMINISTER],
    authority: true,
    effect: Effect::Destructive,
    idempotent: false,
    audit: Some(actions::USER_DELETE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["username"],
        ..CliShape::words(&["user", "delete"])
    },
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct DeletedAccount {
    id: String,
    username: String,
    /// Whether it was only a dry run: the account is still there.
    dry_run: bool,
}

struct UserDelete;

#[async_trait]
impl Tool<AppContext, Invoker> for UserDelete {
    type Input = Username;
    type Output = DeletedAccount;
    type Plan = User;

    fn definition(&self) -> &'static Definition {
        &USER_DELETE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: Username) -> Result<User> {
        account_named(site, &input.username).await
    }

    async fn commit(&self, site: &Writes<'_>, user: User) -> Result<DeletedAccount> {
        let user = site.delete_user(user.id).await?;
        Ok(DeletedAccount {
            id: user.id.to_string(),
            username: user.username,
            dry_run: false,
        })
    }

    fn text(&self, output: &DeletedAccount) -> Vec<String> {
        let account = format!("{} ({})", output.username, output.id);
        if output.dry_run {
            said(vec![format!("user {account} would be deleted.")], true)
        } else {
            vec![format!("Deleted user {account}")]
        }
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for UserDelete {
    fn preview(&self, user: &User) -> DeletedAccount {
        DeletedAccount {
            id: user.id.to_string(),
            username: user.username.clone(),
            dry_run: true,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, user: &User) -> Result<()> {
        site.rehearse_change(Change::DeleteUser(user.id)).await
    }
}

// ---------------------------------------------------------------------------------------
// user.assign_role, user.remove_role
// ---------------------------------------------------------------------------------------

const USER_ASSIGN_ROLE_TOOL: Definition = Definition {
    name: "user.assign_role",
    summary: "Give an account a role, its others unchanged (a role you hold every permission of).",
    permissions: &[USER_ADMINISTER],
    authority: true,
    effect: Effect::Write,
    idempotent: true,
    audit: Some(actions::USER_UPDATE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["username", "role"],
        ..CliShape::words(&["user", "assign-role"])
    },
    not_on: &[],
};

const USER_REMOVE_ROLE_TOOL: Definition = Definition {
    name: "user.remove_role",
    summary: "Take a role from an account, its others unchanged (the last active administrator keeps theirs).",
    idempotent: false,
    cli: CliShape {
        positional: &["username", "role"],
        ..CliShape::words(&["user", "remove-role"])
    },
    ..USER_ASSIGN_ROLE_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AccountRole {
    username: String,
    /// The role's key, e.g. `editor`.
    role: String,
}

pub(super) struct RolePlan {
    id: Uuid,
    username: String,
    held: Vec<String>,
    add: Vec<String>,
    remove: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct AccountRoles {
    username: String,
    /// The account's roles after the change (in a dry run: as they would be).
    roles: Vec<String>,
    changed: bool,
    /// Whether it was only a dry run: the account's roles are as they were.
    dry_run: bool,
}

/// `user.assign_role` or `user.remove_role`, by its definition.
struct RoleChange(&'static Definition);

#[async_trait]
impl Tool<AppContext, Invoker> for RoleChange {
    type Input = AccountRole;
    type Output = AccountRoles;
    type Plan = RolePlan;

    fn definition(&self) -> &'static Definition {
        self.0
    }

    async fn plan(&self, site: &Reads<'_>, input: AccountRole) -> Result<RolePlan> {
        let user = account_named(site, &input.username).await?;
        let role = site.role(&input.role).await?.name;
        let held = site.account_facts(user.id).await?.roles;
        let (add, remove) = if self.0.name == USER_ASSIGN_ROLE_TOOL.name {
            (vec![role], Vec::new())
        } else {
            (Vec::new(), vec![role])
        };
        Ok(RolePlan {
            id: user.id,
            username: user.username,
            held,
            add,
            remove,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: RolePlan) -> Result<AccountRoles> {
        let (roles, changed) = site.change_roles(plan.id, &plan.add, &plan.remove).await?;
        Ok(AccountRoles {
            username: plan.username,
            roles,
            changed,
            dry_run: false,
        })
    }

    fn text(&self, output: &AccountRoles) -> Vec<String> {
        let mut lines = vec![format!(
            "{}: {}",
            output.username,
            roles_line(&output.roles)
        )];
        if !output.changed {
            lines.push("No changes: the account already had the role.".to_owned());
        }
        said(lines, output.dry_run)
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for RoleChange {
    fn preview(&self, plan: &RolePlan) -> AccountRoles {
        let mut roles = plan.held.clone();
        roles.retain(|role| !plan.remove.contains(role));
        for role in &plan.add {
            if !roles.contains(role) {
                roles.push(role.clone());
            }
        }
        AccountRoles {
            username: plan.username.clone(),
            changed: roles != plan.held,
            roles,
            dry_run: true,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, plan: &RolePlan) -> Result<()> {
        site.rehearse_change(Change::Roles {
            id: plan.id,
            add: &plan.add,
            remove: &plan.remove,
        })
        .await
    }
}

// ---------------------------------------------------------------------------------------
// user.sessions, user.end_sessions
// ---------------------------------------------------------------------------------------

/// Why sessions are listed on the command line only.
const LISTED_BY_THE_OPERATOR: &str = "whose a session is stands only inside it, so the site's sessions are looked through one by one: a question for the operator, not one to be asked over the web again and again";

const USER_SESSIONS_TOOL: Definition = Definition {
    name: "user.sessions",
    summary: "List the sessions an account is signed in on.",
    permissions: &[USER_ADMINISTER],
    cli: CliShape {
        positional: &["username"],
        rows: Some("sessions"),
        ..CliShape::words(&["user", "sessions"])
    },
    not_on: &[
        (Front::Api, LISTED_BY_THE_OPERATOR),
        (Front::Agent, LISTED_BY_THE_OPERATOR),
    ],
    ..USER_LIST_TOOL
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct SessionRow {
    /// What names it for `user.end_sessions` (it signs nobody in).
    session: String,
    /// When it ends unless it is used before.
    expires_at: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Sessions {
    username: String,
    sessions: Vec<SessionRow>,
    /// Whether every session of the site was looked at. If not, the account may have more: end
    /// them all instead of one by one.
    complete: bool,
}

struct UserSessions;

#[async_trait]
impl Tool<AppContext, Invoker> for UserSessions {
    type Input = Username;
    type Output = Sessions;
    type Plan = Sessions;

    fn definition(&self) -> &'static Definition {
        &USER_SESSIONS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: Username) -> Result<Sessions> {
        let user = account_named(site, &input.username).await?;
        let (sessions, complete) = site.account_sessions(user.id).await?;
        Ok(Sessions {
            username: user.username,
            complete,
            sessions: sessions
                .into_iter()
                .map(|(session, expires_at)| SessionRow {
                    session,
                    expires_at: time(expires_at),
                })
                .collect(),
        })
    }

    async fn commit(&self, _: &Writes<'_>, sessions: Sessions) -> Result<Sessions> {
        Ok(sessions)
    }

    fn text(&self, output: &Sessions) -> Vec<String> {
        let mut lines: Vec<String> = output
            .sessions
            .iter()
            .map(|session| format!("{} until {}", session.session, session.expires_at))
            .collect();
        if !output.complete {
            lines.push(format!(
                "The site has more sessions than are looked at: {} may be signed in on others.",
                output.username
            ));
        } else if lines.is_empty() {
            lines.push(format!("{} is signed in nowhere.", output.username));
        }
        lines
    }
}

const USER_END_SESSIONS_TOOL: Definition = Definition {
    name: "user.end_sessions",
    summary: "Sign an account out: of one session, or of every one, which also ends its API tokens and any sign-in link.",
    permissions: &[USER_ADMINISTER],
    authority: true,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::USER_SESSIONS_END.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["username"],
        ..CliShape::words(&["user", "end-sessions"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct EndInput {
    username: String,
    /// Only this session, as `user.sessions` names it.
    session: Option<String>,
}

pub(super) struct EndPlan {
    id: Uuid,
    username: String,
    session: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Ended {
    username: String,
    /// The session ended (none: every one).
    session: Option<String>,
    /// Whether it was only a dry run: no session was ended.
    dry_run: bool,
}

struct UserEndSessions;

#[async_trait]
impl Tool<AppContext, Invoker> for UserEndSessions {
    type Input = EndInput;
    type Output = Ended;
    type Plan = EndPlan;

    fn definition(&self) -> &'static Definition {
        &USER_END_SESSIONS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: EndInput) -> Result<EndPlan> {
        let user = account_named(site, &input.username).await?;
        Ok(EndPlan {
            id: user.id,
            username: user.username,
            session: input.session,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: EndPlan) -> Result<Ended> {
        site.sign_out(plan.id, plan.session.as_deref()).await?;
        Ok(Ended {
            username: plan.username,
            session: plan.session,
            dry_run: false,
        })
    }

    fn text(&self, output: &Ended) -> Vec<String> {
        let which = output
            .session
            .as_ref()
            .map_or("every session".to_owned(), |key| format!("session {key}"));
        let verb = if output.dry_run {
            "would be signed out of"
        } else {
            "is signed out of"
        };
        said(
            vec![format!("{} {verb} {which}", output.username)],
            output.dry_run,
        )
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for UserEndSessions {
    fn preview(&self, plan: &EndPlan) -> Ended {
        Ended {
            username: plan.username.clone(),
            session: plan.session.clone(),
            dry_run: true,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, plan: &EndPlan) -> Result<()> {
        site.rehearse_change(Change::EndSessions(plan.id, plan.session.as_deref()))
            .await
    }
}

// ---------------------------------------------------------------------------------------
// user.sign_in_link
// ---------------------------------------------------------------------------------------

/// Why the link is made on the command line only.
const OPERATOR_ONLY: &str = "whoever holds the link is the account: only the operator of the machine the site runs on makes one";

const USER_SIGN_IN_LINK_TOOL: Definition = Definition {
    name: "user.sign_in_link",
    summary: "Make a link that signs an active account in for one session, once, within ten minutes. It confirms no change that asks for the password and resets no second step: `user two-step-reset` does that. For an account that uses two-step sign-in it is made only with --recovery, which is recorded.",
    permissions: &[USER_ADMINISTER],
    authority: true,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::USER_SIGN_IN_LINK.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["username"],
        ..CliShape::words(&["user", "sign-in-link"])
    },
    not_on: &[(Front::Api, OPERATOR_ONLY), (Front::Agent, OPERATOR_ONLY)],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct LinkFor {
    username: String,
    /// Also for an account that uses two-step sign-in, whose second step the link passes over
    /// this once: the next sign-in asks for it again. The record says so.
    #[serde(default)]
    recovery: bool,
}

pub(super) struct LinkPlan {
    id: Uuid,
    username: String,
    recovery: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct IssuedLink {
    username: String,
    /// The link, shown this once (none in a dry run). It replaces one made before.
    link: Option<String>,
    expires_at: Option<String>,
    recovery: bool,
}

struct UserSignInLink;

#[async_trait]
impl Tool<AppContext, Invoker> for UserSignInLink {
    type Input = LinkFor;
    type Output = IssuedLink;
    type Plan = LinkPlan;

    fn definition(&self) -> &'static Definition {
        &USER_SIGN_IN_LINK_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: LinkFor) -> Result<LinkPlan> {
        if !site.by_operator() {
            return Err(Error::access_denied(OPERATOR_ONLY));
        }
        let user = account_named(site, &input.username).await?;
        Ok(LinkPlan {
            id: user.id,
            username: user.username,
            recovery: input.recovery,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: LinkPlan) -> Result<IssuedLink> {
        let (link, expires_at) = site.sign_in_link(plan.id, plan.recovery).await?;
        Ok(IssuedLink {
            username: plan.username,
            link: Some(link),
            expires_at: Some(time(expires_at)),
            recovery: plan.recovery,
        })
    }

    fn text(&self, output: &IssuedLink) -> Vec<String> {
        match (&output.link, &output.expires_at) {
            (Some(link), Some(expires_at)) => vec![
                format!("Signs {} in once, until {expires_at}:", output.username),
                link.clone(),
            ],
            _ => said(
                vec![format!(
                    "a link that signs {} in would be made.",
                    output.username
                )],
                true,
            ),
        }
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for UserSignInLink {
    fn preview(&self, plan: &LinkPlan) -> IssuedLink {
        IssuedLink {
            username: plan.username.clone(),
            link: None,
            expires_at: None,
            recovery: plan.recovery,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, plan: &LinkPlan) -> Result<()> {
        site.rehearse_change(Change::SignInLink {
            id: plan.id,
            recovery: plan.recovery,
        })
        .await
    }
}

// ---------------------------------------------------------------------------------------
// role.delete
// ---------------------------------------------------------------------------------------

const ROLE_DELETE_TOOL: Definition = Definition {
    name: "role.delete",
    summary: "Delete a role with its grants: who had it loses what it gave (never a built-in role).",
    permissions: &[ROLE_ADMINISTER],
    authority: true,
    effect: Effect::Destructive,
    idempotent: false,
    audit: Some(actions::ROLE_DELETE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["role"],
        ..CliShape::words(&["role", "delete"])
    },
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct DeletedRole {
    role: String,
    /// What it was granted.
    permissions: Vec<String>,
    /// Whether it was only a dry run: the role is still there.
    dry_run: bool,
}

struct RoleDelete;

#[async_trait]
impl Tool<AppContext, Invoker> for RoleDelete {
    type Input = RoleName;
    type Output = DeletedRole;
    /// The role and its grants.
    type Plan = (String, Vec<String>);

    fn definition(&self) -> &'static Definition {
        &ROLE_DELETE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: RoleName) -> Result<(String, Vec<String>)> {
        let role = site.role(&input.role).await?;
        let permissions = site.role_permissions(&role.name).await?;
        Ok((role.name, permissions))
    }

    async fn commit(
        &self,
        site: &Writes<'_>,
        (role, permissions): (String, Vec<String>),
    ) -> Result<DeletedRole> {
        site.delete_role(&role).await?;
        Ok(DeletedRole {
            role,
            permissions,
            dry_run: false,
        })
    }

    fn text(&self, output: &DeletedRole) -> Vec<String> {
        let role = format!(
            "{}, with {}",
            output.role,
            if output.permissions.is_empty() {
                "no permissions".to_owned()
            } else {
                output.permissions.join(", ")
            }
        );
        if output.dry_run {
            said(vec![format!("role {role}, would be deleted.")], true)
        } else {
            vec![format!("Deleted role {role}")]
        }
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for RoleDelete {
    fn preview(&self, (role, permissions): &(String, Vec<String>)) -> DeletedRole {
        DeletedRole {
            role: role.clone(),
            permissions: permissions.clone(),
            dry_run: true,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, (role, _): &(String, Vec<String>)) -> Result<()> {
        site.rehearse_change(Change::DeleteRole(role)).await
    }
}
