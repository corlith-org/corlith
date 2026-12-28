//! What a site keeps for its designers (`corlith_kernel::design::starters`): the designer lists,
//! brings and saves sections, pages and the looks new parts start with. JSON, as its other calls.

use axum::Json;
use axum::extract::{Path, State};
use corlith_http::HttpError;
use corlith_kernel::design::starters::{self, For};
use corlith_kernel::{AppContext, Input, LargeInput, Principal};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::permissions::ADMIN_ACCESS;
use crate::support::parse_id;

/// `GET /admin/design/starters` → `{starters: About[]}`.
pub async fn list(
    State(ctx): State<AppContext>,
    principal: Principal,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let starters = starters::all(&ctx, &principal).await?;
    Ok(Json(json!({ "starters": starters })))
}

/// `GET /admin/design/starters/{id}` → `{about, value, files}`.
pub async fn one(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let kept = starters::get(&ctx, &principal, parse_id(&id)?).await?;
    Ok(Json(json!(kept)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    #[serde(rename = "for")]
    is_for: For,
    name: String,
    #[serde(default)]
    category: String,
    value: Value,
}

/// `POST /admin/design/starters` → the new one's `About`.
pub async fn keep(
    State(ctx): State<AppContext>,
    principal: Principal,
    input: LargeInput,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let sent: Kept = input.parse()?;
    let about = starters::keep(
        &ctx,
        &principal,
        sent.is_for,
        &sent.name,
        &sent.category,
        &sent.value,
    )
    .await?;
    Ok(Json(json!(about)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Renamed {
    name: String,
    #[serde(default)]
    category: String,
}

/// `POST /admin/design/starters/{id}` → its `About`.
pub async fn rename(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    input: Input,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let sent: Renamed = input.parse()?;
    let id = parse_id(&id)?;
    let about = starters::rename(&ctx, &principal, id, &sent.name, &sent.category).await?;
    Ok(Json(json!(about)))
}

/// `POST /admin/design/starters/{id}/delete` → `{removed}`.
pub async fn remove(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let removed = starters::remove(&ctx, &principal, parse_id(&id)?).await?;
    Ok(Json(json!({ "removed": removed })))
}
