//! `role create|list`. The admin interface manages roles too (People > Roles); both go
//! through the kernel's authority gate (`corlith_kernel::governance`).

use corlith_auth::NewRole;
use corlith_core::{Error, Result};
use corlith_kernel::AppContext;
use corlith_kernel::governance::{self, Actor};

use crate::{Environment, Io, RoleCommand};

pub async fn run(command: RoleCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    let setup = env.setup().await?;
    match command {
        RoleCommand::Create {
            name,
            label,
            grants,
        } => create(setup.context(), &name, &label, &grants, io).await,
        RoleCommand::List => list(setup.context(), io).await,
    }
}

/// Create a (non-administrator) role holding `grants`, atomically: unknown or refused
/// permissions leave no role behind.
pub async fn create(
    ctx: &AppContext,
    name: &str,
    label: &str,
    grants: &[String],
    io: &mut Io<'_>,
) -> Result<()> {
    let unknown: Vec<&str> = grants
        .iter()
        .map(String::as_str)
        .filter(|permission| !ctx.permissions.contains(permission))
        .collect();
    if !unknown.is_empty() {
        return Err(Error::invalid(
            "grant",
            format!("unknown permissions: {}", unknown.join(", ")),
        ));
    }
    let role = governance::create_role_with_grants(
        ctx,
        &Actor::operator(),
        NewRole {
            name: name.to_owned(),
            label: label.to_owned(),
            ..NewRole::default()
        },
        grants.to_vec(),
        false,
    )
    .await?;
    let granted = if grants.is_empty() {
        "no permissions".to_owned()
    } else {
        grants.join(", ")
    };
    io.line(format!(
        "Created role {} ({}) with {granted}",
        role.name, role.label
    ))
}

pub async fn list(ctx: &AppContext, io: &mut Io<'_>) -> Result<()> {
    for role in ctx.roles.list().await? {
        let permissions = if role.is_admin {
            "every permission".to_owned()
        } else {
            let granted = ctx.roles.permissions_of(&role.name).await?;
            if granted.is_empty() {
                "no permissions".to_owned()
            } else {
                granted.join(", ")
            }
        };
        io.line(format!("{} ({}): {permissions}", role.name, role.label))?;
    }
    Ok(())
}
