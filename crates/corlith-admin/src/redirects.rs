//! `Admin/Redirects/Index`: redirects (list, search, create, change, delete) and the pruning
//! of unused automatic redirects. Gated by `redirects.administer`; a target on another site
//! needs the restricted `redirects.external` too. Every change goes through the authority
//! gate and is audited (`corlith_kernel::paths`).

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::msg;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::paths::{self, REDIRECTS_ADMINISTER, REDIRECTS_EXTERNAL};
use corlith_kernel::{AppContext, Input, Principal};
use corlith_paths::Status;
use corlith_paths::store::{Redirect, StoredTarget};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::support::{Params, admin, done, offset, parse_id, text};
use crate::view::Paginated;

const INDEX: &str = "/admin/redirects";
/// Redirects listed per page.
pub const PAGE_SIZE: u32 = 50;

/// One row (`RedirectRow` of docs/PAGES.md).
#[derive(Debug, Serialize)]
struct RedirectRow {
    id: Uuid,
    source: String,
    target: String,
    target_kind: &'static str,
    status: u16,
    automatic: bool,
    hits: i64,
    last_used_at: Option<chrono::DateTime<chrono::Utc>>,
    created_at: chrono::DateTime<chrono::Utc>,
}

impl From<Redirect> for RedirectRow {
    fn from(redirect: Redirect) -> Self {
        let (target_kind, target) = match redirect.target {
            StoredTarget::Path { path } => ("path", path),
            StoredTarget::Url { url } => ("url", url),
            StoredTarget::Item { id, .. } => ("item", format!("/content/{}", id.hyphenated())),
        };
        Self {
            id: redirect.id,
            source: corlith_paths::encode(&redirect.source),
            target,
            target_kind,
            status: redirect.status.code(),
            automatic: redirect.automatic,
            hits: redirect.hits,
            last_used_at: redirect.last_used_at,
            created_at: redirect.created_at,
        }
    }
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, REDIRECTS_ADMINISTER)?;
    let q = text(&params, "q");
    let offset = offset(&params);
    // Uses counted by this process so far are written first, so the counts shown are current.
    if let Err(error) = ctx.paths.flush_hits().await {
        tracing::warn!(%error, "could not record redirect uses");
    }
    let listing = ctx
        .paths
        .store()
        .list_redirects(&q, offset, u64::from(PAGE_SIZE))
        .await?;
    let rows: Vec<RedirectRow> = listing.items.into_iter().map(RedirectRow::from).collect();
    inertia
        .render(
            "Admin/Redirects/Index",
            Props::new()
                .value(
                    "redirects",
                    Paginated::new(rows, listing.total, u64::from(PAGE_SIZE), offset),
                )
                .value("filters", json!({ "q": q }))
                .value(
                    "statuses",
                    Status::ALL
                        .iter()
                        .map(|status| status.code())
                        .collect::<Vec<_>>(),
                )
                .value("can_external", principal.can(REDIRECTS_EXTERNAL)),
        )
        .await
}

/// `{ source, target, status }`.
#[derive(Debug, Deserialize)]
struct RedirectInput {
    #[serde(default)]
    source: String,
    #[serde(default)]
    target: String,
    #[serde(default = "moved")]
    status: u16,
}

fn moved() -> u16 {
    Status::Moved.code()
}

async fn save(
    ctx: &AppContext,
    principal: &Principal,
    id: Option<Uuid>,
    input: &Input,
) -> corlith_core::Result<Redirect> {
    let input: RedirectInput = input.parse()?;
    paths::save_redirect(
        ctx,
        &principal.actor(),
        id,
        &input.source,
        &input.target,
        input.status,
    )
    .await
}

pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, REDIRECTS_ADMINISTER)?;
    let saved = save(&ctx, &principal, None, &input).await?;
    done(
        &inertia,
        &session,
        msg!(
            "admin-redirects-created",
            source = corlith_paths::encode(&saved.source)
        ),
        INDEX,
    )
    .await
}

pub async fn update(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, REDIRECTS_ADMINISTER)?;
    let id = parse_id(&id)?;
    let saved = save(&ctx, &principal, Some(id), &input).await?;
    done(
        &inertia,
        &session,
        msg!(
            "admin-redirects-saved",
            source = corlith_paths::encode(&saved.source)
        ),
        INDEX,
    )
    .await
}

pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, REDIRECTS_ADMINISTER)?;
    let id = parse_id(&id)?;
    paths::delete_redirect(&ctx, &principal.actor(), id).await?;
    done(&inertia, &session, msg!("admin-redirects-deleted"), INDEX).await
}

#[derive(Debug, Deserialize)]
struct PruneInput {
    #[serde(default)]
    unused_days: u32,
}

pub async fn prune(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, REDIRECTS_ADMINISTER)?;
    let input: PruneInput = input.parse()?;
    if let Err(error) = ctx.paths.flush_hits().await {
        tracing::warn!(%error, "could not record redirect uses before pruning");
    }
    let deleted = paths::prune_redirects(&ctx, &principal.actor(), input.unused_days).await?;
    done(
        &inertia,
        &session,
        msg!("admin-redirects-pruned", count = deleted),
        INDEX,
    )
    .await
}
