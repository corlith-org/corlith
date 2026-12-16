//! `Admin/Caches/Index`: what the cache is doing in this process, and the "Clear caches"
//! action (`cache.clear`, audited). Gated by the restricted `cache.administer`.

use axum::extract::State;
use axum::response::Response;
use corlith_core::msg;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance::{self, CACHE_CLEAR};
use corlith_kernel::{AppContext, Principal, pages};
use serde_json::json;

use crate::permissions::CACHE_ADMINISTER;
use crate::support::{admin, done};

const INDEX: &str = "/admin/caches";

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, CACHE_ADMINISTER)?;
    let settings = &ctx.settings.cache;
    let pending = ctx.cache.pending_invalidations();
    inertia
        .render(
            "Admin/Caches/Index",
            Props::new()
                .value(
                    "cache",
                    json!({
                        "backend": settings.backend,
                        "pages_enabled": settings.pages,
                        "page_ttl_secs": settings.page_ttl_secs,
                        "page_http_max_age_secs": settings.page_http_max_age_secs,
                        // `null`: everything must be invalidated.
                        "pending_invalidations": (pending != usize::MAX).then_some(pending),
                    }),
                )
                .value("pages", ctx.pages.stats()),
        )
        .await
}

pub async fn clear(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, CACHE_ADMINISTER)?;
    governance::run_cache_action(
        &ctx,
        &principal.actor(),
        CACHE_CLEAR,
        "all",
        json!({ "scope": "every cache, on every instance" }),
        || pages::clear_all(&ctx.cache),
        |()| json!({}),
    )
    .await?;
    done(&inertia, &session, msg!("admin-caches-cleared"), INDEX).await
}
