//! `Admin/Structure/*`: subtypes and their fields. Subtype changes go through the kernel's
//! `EntityAccess`, which keeps the per-subtype permissions in step.

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_core::{Identifier, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::{AppContext, Input, LargeInput, Principal, subtype_rename};
use serde::Deserialize;
use serde_json::json;

use crate::permissions::STRUCTURE_ADMINISTER;
use crate::support::{admin, done, entity_type, subtype};
use crate::view::{SubtypeView, subtype_errors, subtype_views};

const INDEX: &str = "/admin/structure";

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, STRUCTURE_ADMINISTER)?;
    let mut entity_types = Vec::new();
    for def in ctx.entity_types.all() {
        let subtypes = ctx.subtypes.list(&def.name).await?;
        entity_types.push(json!({
            "name": def.name,
            "label": def.label,
            "subtypes": subtype_views(&subtypes),
        }));
    }
    inertia
        .render(
            "Admin/Structure/Index",
            Props::new().value("entity_types", entity_types),
        )
        .await
}

async fn form(
    ctx: &AppContext,
    inertia: Inertia,
    entity_type: &Identifier,
    subtype: Option<SubtypeView>,
) -> Result<Response, HttpError> {
    let field_types: Vec<_> = ctx
        .field_types
        .all()
        .iter()
        .map(|field_type| json!({ "name": field_type.name(), "label": field_type.label() }))
        .collect();
    inertia
        .render(
            "Admin/Structure/Form",
            Props::new()
                .value("entity_type", entity_type)
                .value("subtype", subtype)
                .value("field_types", field_types),
        )
        .await
}

pub async fn create_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(kind): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, STRUCTURE_ADMINISTER)?;
    let entity_type = entity_type(&ctx, &kind)?;
    form(&ctx, inertia, &entity_type, None).await
}

pub async fn edit_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name)): Path<(String, String)>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, STRUCTURE_ADMINISTER)?;
    let entity_type = entity_type(&ctx, &kind)?;
    let subtype = subtype(&ctx, &entity_type, &name).await?;
    form(
        &ctx,
        inertia,
        &entity_type,
        Some(SubtypeView::from(&subtype)),
    )
    .await
}

pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(kind): Path<String>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    admin(&principal, STRUCTURE_ADMINISTER)?;
    let input: SubtypeView = input.parse()?;
    let entity_type = entity_type(&ctx, &kind)?;
    let name = input.name.clone();
    let subtype = input.into_subtype(entity_type, &name)?;
    let created = ctx
        .entity_access
        .create_subtype(&principal.actor(), subtype.clone())
        .await
        .map_err(|error| match error {
            corlith_core::Error::Conflict(_) => {
                corlith_core::Error::invalid("name", msg!("admin-already-in-use"))
            }
            other => subtype_errors(other, &subtype),
        })?;
    done(
        &inertia,
        &session,
        msg!("admin-structure-created", label = created.label),
        INDEX,
    )
    .await
}

/// `POST /admin/structure/designed-page`: the content type "Designed page" for a site that began
/// without it.
pub async fn add_designed_page(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, STRUCTURE_ADMINISTER)?;
    let created = corlith_kernel::system::add_designed_page(&ctx, &principal.actor()).await?;
    done(
        &inertia,
        &session,
        msg!("admin-structure-created", label = created.label),
        INDEX,
    )
    .await
}

pub async fn update(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    admin(&principal, STRUCTURE_ADMINISTER)?;
    let input: SubtypeView = input.parse()?;
    let entity_type = entity_type(&ctx, &kind)?;
    let existing = subtype(&ctx, &entity_type, &name).await?;
    let subtype = input.into_subtype(entity_type, existing.name.as_str())?;
    let updated = ctx
        .entity_access
        .update_subtype(&principal.actor(), subtype.clone())
        .await
        .map_err(|error| subtype_errors(error, &subtype))?;
    done(
        &inertia,
        &session,
        msg!("admin-structure-saved", label = updated.label),
        INDEX,
    )
    .await
}

pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, STRUCTURE_ADMINISTER)?;
    let entity_type = entity_type(&ctx, &kind)?;
    let subtype = subtype(&ctx, &entity_type, &name).await?;
    ctx.entity_access
        .delete_subtype(&principal.actor(), &entity_type, &subtype.name)
        .await?;
    done(
        &inertia,
        &session,
        msg!("admin-structure-deleted", label = subtype.label),
        INDEX,
    )
    .await
}

/// `{ new_name }`.
#[derive(Debug, Deserialize)]
pub struct RenameInput {
    #[serde(default)]
    new_name: String,
}

/// Change a subtype's identifier; its entities, permissions and role grants move with
/// it (see `corlith_kernel::subtype_rename`). Errors are keyed `new_name`.
pub async fn rename(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, STRUCTURE_ADMINISTER)?;
    let input: RenameInput = input.parse()?;
    let entity_type = entity_type(&ctx, &kind)?;
    let current = subtype(&ctx, &entity_type, &name).await?;
    let new_name = Identifier::new(input.new_name.trim())
        .map_err(|error| corlith_core::Error::invalid("new_name", error.to_string()))?;
    let renamed = subtype_rename::rename_subtype(
        &ctx,
        &principal.actor(),
        &entity_type,
        &current.name,
        new_name,
    )
    .await
    .map_err(|error| match error {
        corlith_core::Error::Validation(errors) => corlith_core::Error::invalid(
            "new_name",
            errors
                .iter()
                .flat_map(|(_, messages)| messages.iter().cloned())
                .collect::<Vec<_>>()
                .join(" "),
        ),
        corlith_core::Error::Conflict(message) => corlith_core::Error::invalid("new_name", message),
        other => other,
    })?;
    done(
        &inertia,
        &session,
        msg!(
            "admin-structure-renamed",
            label = renamed.label,
            name = renamed.name.as_str()
        ),
        &format!("{INDEX}/{entity_type}/{}/edit", renamed.name),
    )
    .await
}
