//! `Admin/Dashboard`.

use axum::extract::State;
use axum::response::Response;
use corlith_auth::UserQuery;
use corlith_core::Identifier;
use corlith_entity::{Direction, EntityQuery, SortKey};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::editorial::{self, PUBLISHING_ADMINISTER};
use corlith_kernel::{AppContext, CONTENT, Principal};
use serde_json::json;

use crate::permissions::{ADMIN_ACCESS, CONFIG_ADMINISTER};
use crate::view::entity_summaries;

/// Recently updated items shown.
pub const RECENT: u32 = 10;

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let content = Identifier::new(CONTENT)?;
    // Counts only what the principal may view, like every other list.
    let total = ctx
        .entity_access
        .query(&principal, EntityQuery::new(content.clone()).limit(1))
        .await?
        .total;
    let users = ctx
        .users
        .list(&UserQuery {
            limit: 1,
            ..UserQuery::default()
        })
        .await?
        .total;
    let plugins = ctx.plugins.list().await?.len();
    let recent = ctx
        .entity_access
        .query(
            &principal,
            EntityQuery::new(content)
                .sort(SortKey::UpdatedAt, Direction::Desc)
                .limit(RECENT),
        )
        .await?
        .items;
    // Whoever may set the site's time zone is asked for it until somebody has.
    let asks =
        principal.can(PUBLISHING_ADMINISTER) && editorial::chosen_zone(&ctx).await?.is_none();
    let time_zone_settings = asks.then_some(if principal.can(CONFIG_ADMINISTER) {
        crate::editor::TIME_ZONE_SETTINGS
    } else {
        crate::editor::SCHEDULED_URL
    });
    inertia
        .render(
            "Admin/Dashboard",
            Props::new()
                .value(
                    "stats",
                    json!({ "content": total, "users": users, "plugins": plugins }),
                )
                .value("recent", entity_summaries(&ctx, &recent).await?)
                .value(
                    "cards",
                    corlith_kernel::plugin_admin::cards(&ctx, &principal).await?,
                )
                .value("plugin_news", crate::browse::news(&ctx, &principal).await?)
                // Configuration the running site found unsafe (sixth review W6), and what holds the
                // collection of unused files.
                .value("warnings", corlith_kernel::warnings::standing(&ctx).await)
                .value("time_zone_settings", time_zone_settings),
        )
        .await
}
