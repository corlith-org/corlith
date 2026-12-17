//! `Admin/People/Roles` and `Admin/People/RoleForm`: create, rename, reorder and delete
//! roles. The built-in roles cannot be deleted and keep their administrator flag; the
//! invariants (last administrator, self-lockout, who may change the administrator flag)
//! are the kernel's `governance` rules.

use std::collections::BTreeSet;

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_auth::{NewRole, Role, RoleUpdate};
use corlith_core::msg;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance;
use corlith_kernel::{AppContext, Input, Principal};
use serde::{Deserialize, Serialize};

use crate::people::KEEP;
use crate::permissions::ROLE_ADMINISTER;
use crate::support::{admin, done};

const INDEX: &str = "/admin/people/roles";

/// `RoleRow`.
#[derive(Debug, Serialize)]
pub struct RoleRow {
    name: String,
    label: String,
    position: i32,
    is_admin: bool,
    locked: bool,
    two_step_required: bool,
}

impl RoleRow {
    fn new(role: &Role, marked: &BTreeSet<String>) -> Self {
        Self {
            name: role.name.clone(),
            label: role.label.clone(),
            position: role.position,
            is_admin: role.is_admin,
            locked: role.locked,
            two_step_required: marked.contains(&role.name),
        }
    }
}

/// `{ name?, label, position, is_admin, two_step_required? }` (`name` only on create).
#[derive(Debug, Deserialize)]
pub struct RoleInput {
    #[serde(default)]
    name: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    position: i32,
    #[serde(default)]
    is_admin: bool,
    /// Members must sign in with two steps; absent: unchanged.
    #[serde(default)]
    two_step_required: Option<bool>,
}

/// A role named in the path; an unknown one is simply not found.
async fn role(ctx: &AppContext, name: &str) -> Result<Role, HttpError> {
    Ok(ctx.roles.get(name).await?)
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, ROLE_ADMINISTER)?;
    let marked = ctx.roles.two_step_roles().await?;
    let roles: Vec<RoleRow> = ctx
        .roles
        .list()
        .await?
        .iter()
        .map(|role| RoleRow::new(role, &marked))
        .collect();
    inertia
        .render(
            "Admin/People/Roles",
            Props::new()
                .value("roles", roles)
                .value("can_set_admin", principal.is_admin),
        )
        .await
}

async fn form(
    principal: &Principal,
    inertia: Inertia,
    role: Option<RoleRow>,
) -> Result<Response, HttpError> {
    inertia
        .render(
            "Admin/People/RoleForm",
            Props::new()
                .value("role", role)
                .value("can_set_admin", principal.is_admin),
        )
        .await
}

pub async fn create_form(principal: Principal, inertia: Inertia) -> Result<Response, HttpError> {
    admin(&principal, ROLE_ADMINISTER)?;
    form(&principal, inertia, None).await
}

pub async fn edit_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, ROLE_ADMINISTER)?;
    let role = role(&ctx, &name).await?;
    let marked = ctx.roles.two_step_roles().await?;
    form(&principal, inertia, Some(RoleRow::new(&role, &marked))).await
}

pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, ROLE_ADMINISTER)?;
    let input: RoleInput = input.parse()?;
    let created = governance::create_role(
        &ctx,
        &principal.actor(),
        NewRole {
            name: input.name.trim().to_owned(),
            label: input.label,
            position: input.position,
            is_admin: input.is_admin,
        },
    )
    .await?;
    if input.two_step_required == Some(true) {
        governance::update_role_with(
            &ctx,
            &principal.actor(),
            &created.name,
            RoleUpdate::default(),
            Some(true),
        )
        .await?;
    }
    done(
        &inertia,
        &session,
        msg!("admin-roles-created", label = created.label),
        INDEX,
    )
    .await
}

pub async fn update(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, ROLE_ADMINISTER)?;
    let current = role(&ctx, &name).await?;
    let input: RoleInput = input.parse()?;
    let updated = governance::update_role_with(
        &ctx,
        &principal.actor(),
        &current.name,
        RoleUpdate {
            label: Some(input.label),
            position: Some(input.position),
            is_admin: Some(input.is_admin),
        },
        input.two_step_required,
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-roles-saved", label = updated.label),
        INDEX,
    )
    .await
}

pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, ROLE_ADMINISTER)?;
    let current = role(&ctx, &name).await?;
    let deleted = governance::delete_role(&ctx, &principal.actor(), &current.name, &KEEP).await?;
    done(
        &inertia,
        &session,
        msg!("admin-roles-deleted", label = deleted.label),
        INDEX,
    )
    .await
}
