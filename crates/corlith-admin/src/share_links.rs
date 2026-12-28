//! Links that share a preview of an item (`corlith_kernel::editorial::share`):
//! `Admin/Content/ShareLinks`, reached from the item's editing page — its live links, making
//! one, withdrawing one or all — and how long the site lets a link last. A new link's address is
//! in the one response to making it. The page a link leads to is [`crate::shared_preview`]'s.

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_core::{Error, Text, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::editorial::share::{
    self, LIMIT_DAYS, Link, PUBLISHING_SHARE_PREVIEWS, ShareSettings,
};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::editor::SCHEDULED_URL;
use crate::permissions::ADMIN_ACCESS;
use crate::support::{done, entity_type, parse_id};

pub const PAGE: &str = "/admin/content/{type}/{id}/share-links";
pub const LINK: &str = "/admin/content/{type}/{id}/share-links/{link}";
pub const SETTINGS: &str = "/admin/scheduled/preview-links";

fn url(kind: &str, id: Uuid) -> String {
    format!("/admin/content/{kind}/{id}/share-links")
}

fn allowed(principal: &Principal) -> Result<(), HttpError> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(PUBLISHING_SHARE_PREVIEWS)?;
    Ok(())
}

async fn row(ctx: &AppContext, link: &Link) -> corlith_core::Result<Value> {
    let names = crate::view::usernames(ctx, [Some(link.made_by)]).await?;
    Ok(json!({
        "id": link.id,
        "made_by": names.get(&link.made_by),
        "by_token": link.made_with.is_some(),
        "made_at": link.made_at,
        "until": link.until,
        "first_opened_at": link.first_used_at,
    }))
}

async fn render(
    ctx: &AppContext,
    principal: &Principal,
    (kind, id): (&str, &str),
    inertia: Inertia,
    created: Option<Value>,
) -> Result<Response, HttpError> {
    let (kind, id) = (entity_type(ctx, kind)?, parse_id(id)?);
    // Decides who may be here at all: whoever may make a link.
    let links = share::list(ctx, principal, &kind, id).await?;
    let (stored, latest) = ctx.entity_access.load_latest(principal, id).await?;
    let mut rows = Vec::with_capacity(links.len());
    for link in &links {
        rows.push(row(ctx, link).await?);
    }
    let settings = share::settings(ctx).await?;
    inertia
        .encrypt_history(true)
        .render(
            "Admin/Content/ShareLinks",
            Props::new()
                .value(
                    "item",
                    json!({
                        "title": latest.title,
                        "edit_url": format!("/admin/content/{kind}/{id}/edit"),
                    }),
                )
                .value("url", url(kind.as_str(), id))
                .value("links", rows)
                .value("shareable", share::has_draft(ctx, &stored).await?)
                .value(
                    "lifetime",
                    json!({
                        "default_days": settings.default_days(),
                        "max_days": settings.max_days,
                    }),
                )
                .value("created", created),
        )
        .await
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    render(&ctx, &principal, (&kind, &id), inertia, None).await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NewLink {
    #[serde(default)]
    days: Option<i64>,
}

pub async fn make(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    inertia: Inertia,
    input: Input,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let input: NewLink = input.parse()?;
    let days = input
        .days
        .ok_or_else(|| Error::invalid("days", crate::support::required()))?;
    let (entity_type, item) = (entity_type(&ctx, &kind)?, parse_id(&id)?);
    let made = share::make(
        &ctx,
        &principal,
        &principal.actor(),
        &entity_type,
        item,
        Some(days),
    )
    .await?;
    let created = json!({ "address": made.address(), "until": made.link.until });
    render(&ctx, &principal, (&kind, &id), inertia, Some(created)).await
}

async fn withdraw(
    ctx: &AppContext,
    principal: &Principal,
    (kind, id, link): (&str, &str, Option<&str>),
    inertia: &Inertia,
    session: &Session,
) -> Result<Response, HttpError> {
    allowed(principal)?;
    let (kind, id) = (entity_type(ctx, kind)?, parse_id(id)?);
    let link = link.map(parse_id).transpose()?;
    let gone = share::withdraw(ctx, principal, &principal.actor(), &kind, id, link).await?;
    done(
        inertia,
        session,
        msg!("admin-share-withdrawn", links = gone),
        &url(kind.as_str(), id),
    )
    .await
}

pub async fn withdraw_one(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id, link)): Path<(String, String, String)>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let what = (kind.as_str(), id.as_str(), Some(link.as_str()));
    withdraw(&ctx, &principal, what, &inertia, &session).await
}

pub async fn withdraw_all(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let what = (kind.as_str(), id.as_str(), None);
    withdraw(&ctx, &principal, what, &inertia, &session).await
}

/// What the page of scheduled changes says of the setting: `{max_days, limit}`.
pub async fn settings_prop(ctx: &AppContext) -> corlith_core::Result<Value> {
    let settings = share::settings(ctx).await?;
    Ok(json!({ "max_days": settings.max_days, "limit": LIMIT_DAYS }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsInput {
    #[serde(default)]
    max_days: Option<i64>,
}

pub async fn save_settings(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let input: SettingsInput = input.parse()?;
    let max_days = input
        .max_days
        .ok_or_else(|| Error::invalid("max_days", crate::support::required()))?;
    let saved = share::save_settings(&ctx, &principal.actor(), ShareSettings { max_days }).await?;
    let said = Text::from(msg!("admin-share-settings-saved", days = saved.max_days));
    done(&inertia, &session, said, SCHEDULED_URL).await
}
