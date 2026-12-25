//! `Admin/Dashboard`.

use axum::extract::State;
use axum::response::Response;
use corlith_auth::UserQuery;
use corlith_core::{Error, Identifier, Result, msg};
use corlith_entity::{Direction, EntityQuery, SortKey};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::backup::schedule;
use corlith_kernel::editorial::{self, PUBLISHING_ADMINISTER};
use corlith_kernel::governance::{self, first_run};
use corlith_kernel::tools::SITE_STATUS;
use corlith_kernel::{AppContext, CONTENT, Input, Principal};
use serde::Deserialize;
use serde_json::json;

use crate::permissions::{ADMIN_ACCESS, CONFIG_ADMINISTER};
use crate::support::done;
use crate::view::entity_summaries;

/// Where an administrator starts a scheduled backup now.
pub const BACKUP_NOW: &str = "/admin/backups/now";

/// `POST /admin/backups/now`: the gate decides who may, and asks for the step-up.
pub async fn backup_now(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> std::result::Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    governance::operations::start_backup(&ctx, &principal.actor()).await?;
    done(
        &inertia,
        &session,
        msg!("admin-dashboard-backups-asked"),
        "/admin",
    )
    .await
}

/// Where an administrator says whether they want mail about a failed backup.
pub const BACKUP_NOTICES: &str = "/admin/backups/notices";

/// `{ wanted }`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoticesInput {
    wanted: bool,
}

/// `PUT /admin/backups/notices`: one's own choice, for administrators, whom the mail goes to.
pub async fn backup_notices(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> std::result::Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    if !principal.is_admin {
        return Err(Error::access_denied("only administrators are mailed about backups").into());
    }
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    let chosen: NoticesInput = input.parse()?;
    schedule::choose_mail(&ctx, account, chosen.wanted).await?;
    let said = if chosen.wanted {
        msg!("admin-dashboard-backups-mail-on")
    } else {
        msg!("admin-dashboard-backups-mail-off")
    };
    done(&inertia, &session, said, "/admin").await
}

/// How long a new site is told what is left to do.
const FIRST_DAYS: i64 = 30;

/// What is left to do on a site `corlith setup` made lately, for `principal` if it administers it.
async fn first_steps(ctx: &AppContext, principal: &Principal) -> Result<Vec<&'static str>> {
    let mut steps = Vec::new();
    let Some(user) = principal.user.as_ref().filter(|_| principal.is_admin) else {
        return Ok(steps);
    };
    let lately = ctx.clock.now() - chrono::Duration::days(FIRST_DAYS);
    if first_run::set_up_at(ctx)
        .await?
        .is_none_or(|at| at < lately)
    {
        return Ok(steps);
    }
    if !ctx.users.two_step_status(user.id).await?.enrolled() {
        steps.push("two_step");
    }
    if !ctx.mail.is_configured() {
        steps.push("mail");
    }
    let one = EntityQuery::new(Identifier::new(CONTENT)?).limit(1);
    if ctx.entity_access.query(principal, one).await?.total == 0 {
        steps.push("content");
    }
    Ok(steps)
}

/// Recently updated items shown.
pub const RECENT: u32 = 10;

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> std::result::Result<Response, HttpError> {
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
    let backups = if principal.can(SITE_STATUS) {
        schedule::report(&ctx).await?
    } else {
        None
    };
    // What became of each run, for those who are told how the schedule stands. `corlith backup
    // list` shows them also once no schedule is set up.
    let records = if backups.is_some() {
        schedule::records(&ctx).await?
    } else {
        Vec::new()
    };
    // Asked of whoever is mailed about failures, while the site makes backups.
    let mail = match principal.user_id().filter(|_| principal.is_admin) {
        Some(account) if backups.is_some() => Some(json!({
            "wanted": schedule::mail_wanted(&ctx, account).await?,
            "to_all": schedule::mail_to_all(&ctx).await?,
        })),
        _ => None,
    };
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
                .value("backups", backups)
                .value("backup_records", records)
                .value("backup_mail", mail)
                .value("can_back_up", principal.is_admin)
                .value("time_zone_settings", time_zone_settings)
                .value("first_steps", first_steps(&ctx, &principal).await?),
        )
        .await
}
