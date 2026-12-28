//! `Admin/TextFormats/*`: the text formats — what each keeps, and who may use it — and the
//! server-rendered preview of formatted text.
//!
//! * The pages need the restricted `text.administer`. A change goes through the authority
//!   gate (`corlith_kernel::text::save_format`): audited, and a change that lets a format
//!   keep more needs an administrator. The editable markup is limited to what
//!   `corlith-text` offers (`policy::ELEMENT_UNIVERSE` and its siblings).
//! * Who may use a format is the grant of its permission, changed here through the same
//!   writer as the permissions page (`governance::save_grants`), with the same rules.
//! * `POST /admin/text/preview` renders what an author typed with the format's filters and
//!   sanitiser — the same permission as saving, rate-limited per account — and answers
//!   `{ "html": SafeHtml }`, which the editor shows through the frontend's one
//!   `FormattedText` component.

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::extract::{Path, State};
use axum::response::Response;
use corlith_auth::AUTHENTICATED_ROLE;
use corlith_core::{Error, Identifier, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance::{self, grant_refusal};
use corlith_kernel::text::{self as kernel_text, TEXT_ADMINISTER, format_permission};
use corlith_kernel::{AppContext, Input, LargeInput, Principal};
use corlith_text::policy::{
    ELEMENT_UNIVERSE, GLOBAL_ATTRIBUTE_UNIVERSE, MAX_IMAGE_DIMENSION, SCHEME_UNIVERSE,
};
use corlith_text::{Limits, SafeHtml, TextFormat};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::permissions::ADMIN_ACCESS;
use crate::support::{admin, done, parse_name};

const INDEX: &str = "/admin/text-formats";

/// The built-in filters a format may list, in the order the form offers them.
pub const FILTERS: [&str; 5] = [
    "escape_text",
    "line_breaks",
    "markdown",
    "auto_link",
    "heading_ids",
];

/// One row of `Admin/TextFormats/Index`.
#[derive(Debug, Serialize)]
struct FormatRow {
    name: String,
    label: String,
    version: u32,
    restricted: bool,
    trusted_only: bool,
    filters: Vec<Value>,
    elements: usize,
    /// Roles granted its permission (administrator roles hold it implicitly).
    roles: Vec<String>,
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, TEXT_ADMINISTER)?;
    let matrix = ctx.roles.matrix().await?;
    let mut rows = Vec::new();
    for compiled in ctx.text.formats().await? {
        let format = compiled.format();
        let permission = format.permission_name();
        rows.push(FormatRow {
            name: format.name.to_string(),
            label: format.label.clone(),
            version: format.version,
            restricted: format_permission(format).restricted,
            trusted_only: format.trusted_only,
            filters: format
                .filters
                .iter()
                .map(|filter| serde_json::to_value(filter).map_err(Error::internal))
                .collect::<corlith_core::Result<_>>()?,
            elements: format.policy.elements.len(),
            roles: matrix
                .roles
                .iter()
                .filter(|role| {
                    role.is_admin
                        || matrix
                            .grants
                            .get(&role.name)
                            .is_some_and(|granted| granted.contains(&permission))
                })
                .map(|role| role.name.clone())
                .collect(),
        });
    }
    inertia
        .render(
            "Admin/TextFormats/Index",
            Props::new().value("formats", rows),
        )
        .await
}

/// What a format may be configured with (the form's choices).
fn universe(ctx: &AppContext) -> Value {
    json!({
        "elements": ELEMENT_UNIVERSE
            .iter()
            .map(|(name, attributes)| json!({ "name": name, "attributes": attributes }))
            .collect::<Vec<_>>(),
        "global_attributes": GLOBAL_ATTRIBUTE_UNIVERSE,
        "url_schemes": SCHEME_UNIVERSE,
        "filters": FILTERS,
        "image_hosts": ctx.text.settings().image_hosts,
        "max_image_dimension": MAX_IMAGE_DIMENSION,
        "limits_ceiling": Limits::CEILING,
    })
}

pub async fn form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, TEXT_ADMINISTER)?;
    let compiled = ctx.text.format(parse_name(&name)?.as_str()).await?;
    let format = compiled.format();
    let permission = format_permission(format);
    let matrix = ctx.roles.matrix().await?;
    let roles: Vec<Value> = matrix
        .roles
        .iter()
        .map(|role| {
            json!({
                "name": role.name,
                "label": role.label,
                "is_admin": role.is_admin,
                "granted": role.is_admin
                    || matrix
                        .grants
                        .get(&role.name)
                        .is_some_and(|granted| granted.contains(&permission.id)),
                "unavailable": grant_refusal(&role.name, &permission).map(|reason| corlith_core::Text::from(reason).current()),
            })
        })
        .collect();
    inertia
        .render(
            "Admin/TextFormats/Form",
            Props::new()
                .value("format", format)
                .value("restricted", permission.restricted)
                .value(
                    "permission",
                    crate::permissions::PermissionName::of(&permission),
                )
                .value("roles", roles)
                .value("universe", universe(&ctx))
                .value("can_loosen", principal.is_admin)
                .value("confirm_restricted_roles", [AUTHENTICATED_ROLE]),
        )
        .await
}

/// `{ label, filters, policy, limits, trusted_only }`: everything of a format but its name
/// (from the path) and version (moved on by the save).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FormatInput {
    label: String,
    #[serde(default)]
    filters: Value,
    policy: Value,
    #[serde(default)]
    limits: Value,
    #[serde(default)]
    trusted_only: bool,
}

pub async fn save(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    admin(&principal, TEXT_ADMINISTER)?;
    let name = parse_name(&name)?;
    let input: FormatInput = input.parse()?;
    let mut document = serde_json::Map::new();
    document.insert("name".into(), json!(name));
    document.insert("label".into(), json!(input.label.trim()));
    document.insert("version".into(), json!(1));
    if !input.filters.is_null() {
        document.insert("filters".into(), input.filters);
    }
    document.insert("policy".into(), input.policy);
    if !input.limits.is_null() {
        document.insert("limits".into(), input.limits);
    }
    document.insert("trusted_only".into(), json!(input.trusted_only));
    let format: TextFormat = serde_json::from_value(Value::Object(document)).map_err(|error| {
        Error::invalid(
            "format",
            msg!(
                "admin-text-formats-invalid-document",
                error = error.to_string()
            ),
        )
    })?;
    format
        .validate()
        .map_err(|error| Error::invalid("format", error.to_string()))?;
    let saved = kernel_text::save_format(&ctx, &principal.actor(), format).await?;
    let message = if saved.widening.is_empty() {
        msg!("admin-text-formats-saved", label = saved.format.label)
    } else {
        msg!(
            "admin-text-formats-saved-widened",
            label = saved.format.label,
            widening = saved.widening.join("; ")
        )
    };
    done(&inertia, &session, message, &format!("{INDEX}/{name}")).await
}

/// `{ roles, confirm_restricted? }`: the roles that may use the format.
#[derive(Debug, Deserialize)]
struct RolesInput {
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default)]
    confirm_restricted: bool,
}

pub async fn save_roles(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, TEXT_ADMINISTER)?;
    let compiled = ctx.text.format(parse_name(&name)?.as_str()).await?;
    let permission = compiled.permission_name();
    let input: RolesInput = input.parse()?;
    let wanted: BTreeSet<String> = input.roles.into_iter().collect();
    let matrix = ctx.roles.matrix().await?;
    let known: BTreeSet<&str> = matrix.roles.iter().map(|role| role.name.as_str()).collect();
    if let Some(unknown) = wanted.iter().find(|role| !known.contains(role.as_str())) {
        return Err(Error::invalid(
            "roles",
            msg!("admin-text-formats-role-unknown", role = unknown),
        )
        .into());
    }
    // Only the roles whose grant of this permission changes; administrator roles hold it.
    let mut grants: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for role in matrix.roles.iter().filter(|role| !role.is_admin) {
        let mut granted = matrix.grants.get(&role.name).cloned().unwrap_or_default();
        let changed = if wanted.contains(&role.name) {
            granted.insert(permission.clone())
        } else {
            granted.remove(&permission)
        };
        if changed {
            grants.insert(role.name.clone(), granted.into_iter().collect());
        }
    }
    if !grants.is_empty() {
        governance::save_grants(
            &ctx,
            &principal.actor(),
            grants,
            input.confirm_restricted,
            &[ADMIN_ACCESS, TEXT_ADMINISTER],
        )
        .await?;
    }
    done(
        &inertia,
        &session,
        msg!(
            "admin-text-formats-access-saved",
            label = &compiled.format().label
        ),
        &format!("{INDEX}/{name}"),
    )
    .await
}

/// `{ format, value }`.
#[derive(Debug, Deserialize)]
struct PreviewInput {
    #[serde(default)]
    format: String,
    #[serde(default)]
    value: String,
}

/// The preview's answer: the rendered text, as the typed prop the frontend renders.
#[derive(Debug, Serialize)]
struct Preview {
    html: SafeHtml,
}

pub async fn preview(
    State(ctx): State<AppContext>,
    principal: Principal,
    input: LargeInput,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let input: PreviewInput = input.parse()?;
    let format = Identifier::new(input.format.trim())
        .map_err(|_| Error::invalid("format", msg!("admin-text-formats-unknown")))?;
    let html = ctx
        .text
        .preview(&principal, format.as_str(), &input.value)
        .await?;
    Ok(Json(
        serde_json::to_value(Preview { html }).map_err(Error::internal)?,
    ))
}
