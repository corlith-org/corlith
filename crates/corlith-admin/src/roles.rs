//! `Admin/People/Roles` and `Admin/People/RoleForm`: create, rename, reorder and delete
//! roles. The built-in roles cannot be deleted and keep their administrator flag; the
//! invariants (last administrator, self-lockout, who may change the administrator flag)
//! are the kernel's `governance` rules.

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_auth::{NewRole, Role, RoleUpdate};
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
    weight: i32,
    is_admin: bool,
    locked: bool,
}

impl From<&Role> for RoleRow {
    fn from(role: &Role) -> Self {
        Self {
            name: role.name.clone(),
            label: role.label.clone(),
            weight: role.weight,
            is_admin: role.is_admin,
            locked: role.locked,
        }
    }
}

/// `{ name?, label, weight, is_admin }` (`name` only on create).
#[derive(Debug, Deserialize)]
pub struct RoleInput {
    #[serde(default)]
    name: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    weight: i32,
    #[serde(default)]
    is_admin: bool,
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
    let roles: Vec<RoleRow> = ctx.roles.list().await?.iter().map(RoleRow::from).collect();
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
    form(&principal, inertia, Some(RoleRow::from(&role))).await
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
            weight: input.weight,
            is_admin: input.is_admin,
        },
    )
    .await?;
    done(
        &inertia,
        &session,
        format!("Created role {}.", created.label),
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
    let updated = governance::update_role(
        &ctx,
        &principal.actor(),
        &current.name,
        RoleUpdate {
            label: Some(input.label),
            weight: Some(input.weight),
            is_admin: Some(input.is_admin),
        },
    )
    .await?;
    done(
        &inertia,
        &session,
        format!("Saved role {}.", updated.label),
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
        format!("Deleted role {}.", deleted.label),
        INDEX,
    )
    .await
}
