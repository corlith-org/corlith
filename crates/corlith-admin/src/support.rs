//! Helpers shared by every handler: gates, path and query parsing, and the
//! "flash, then redirect" ending of a successful mutation.

use std::collections::HashMap;

use axum::http::header::LOCATION;
use axum::response::Response;
use corlith_core::{Error, Identifier, Result, Text, msg};
use corlith_entity::Subtype;
use corlith_http::session::{self, Flash, Session};
use corlith_http::{HttpError, Inertia};
use corlith_kernel::{AppContext, Principal};
use uuid::Uuid;

use crate::permissions::ADMIN_ACCESS;

/// Query string parameters.
pub type Params = HashMap<String, String>;

/// The admin area gate: `admin.access` plus `permission`.
pub fn admin(principal: &Principal, permission: &str) -> Result<()> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(permission)
}

/// A path id; anything that is not a UUID is simply not found.
pub fn parse_id(id: &str) -> Result<Uuid> {
    Uuid::parse_str(id).map_err(|_| Error::not_found("page"))
}

/// A path identifier; anything invalid is simply not found.
pub fn parse_name(name: &str) -> Result<Identifier> {
    Identifier::new(name).map_err(|_| Error::not_found("page"))
}

/// A registered entity type named in the path.
pub fn entity_type(ctx: &AppContext, name: &str) -> Result<Identifier> {
    let name = parse_name(name)?;
    ctx.entity_types
        .get(name.as_str())
        .map(|_| name)
        .ok_or_else(|| Error::not_found("entity type"))
}

/// An existing subtype named in the path.
pub async fn subtype(ctx: &AppContext, entity_type: &Identifier, name: &str) -> Result<Subtype> {
    ctx.subtypes.get(entity_type, &parse_name(name)?).await
}

/// A trimmed text parameter (empty when absent).
pub fn text(params: &Params, key: &str) -> String {
    params
        .get(key)
        .map(|value| value.trim().to_owned())
        .unwrap_or_default()
}

/// The `offset` parameter; anything that is not a non-negative integer is 0.
pub fn offset(params: &Params) -> u64 {
    params
        .get("offset")
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(0)
}

/// Flash `message` as a success and redirect to `to`: how every successful mutation ends.
pub async fn done(
    inertia: &Inertia,
    session: &Session,
    message: impl Into<corlith_core::Text>,
    to: &str,
) -> Result<Response, HttpError> {
    session::flash(session, Flash::success(message)).await?;
    Ok(inertia.redirect(to))
}

/// The problem of a required field left empty.
pub fn required() -> Text {
    msg!("admin-is-required").into()
}

/// `redirect` with `query` (in a form of our own making) added to where it leads.
pub(crate) fn with_query(mut redirect: Response, query: &str) -> Response {
    if query.is_empty() {
        return redirect;
    }
    let location = redirect
        .headers()
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(|location| format!("{location}?{query}"));
    if let Some(value) = location.and_then(|location| location.parse().ok()) {
        redirect.headers_mut().insert(LOCATION, value);
    }
    redirect
}
