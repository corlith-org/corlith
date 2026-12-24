//! `Admin/Imports/Index` and `Admin/Imports/Show`: what was imported from other sites, what each
//! import said of single things, and rolling one back, gated by the restricted
//! `import.administer`. An import begins on the command line only (ARCHITECTURE "Importers").
//! Names and titles come from another site's file: text, rendered as text.

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::msg;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::imports::{IMPORT_ADMINISTER, page};
use corlith_kernel::{AppContext, Principal};
use serde_json::json;
use uuid::Uuid;

use crate::support::{Params, admin, done, parse_id, text};

/// The page of imports.
pub const INDEX: &str = "/admin/imports";
/// Messages per page.
pub const PAGE_SIZE: u64 = 50;

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, IMPORT_ADMINISTER)?;
    let runs = page::runs(&ctx, &principal.actor()).await?;
    inertia
        .render("Admin/Imports/Index", Props::new().value("runs", runs))
        .await
}

pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, IMPORT_ADMINISTER)?;
    let actor = principal.actor();
    let run = page::run(&ctx, &actor, parse_id(&id)?).await?;
    let level = text(&params, "level");
    let level = page::levels().into_iter().find(|known| *known == level);
    let after = Uuid::parse_str(&text(&params, "after")).ok();
    let (messages, more) = page::messages(&ctx, &actor, run.id, level, after, PAGE_SIZE).await?;
    let next = messages.last().filter(|_| more).map(|message| message.id);
    inertia
        .render(
            "Admin/Imports/Show",
            Props::new()
                .value("run", run)
                .value("messages", messages)
                .value("filters", json!({ "level": level.unwrap_or_default() }))
                .value("levels", page::levels())
                .value("first", after.is_none())
                .value("next", next),
        )
        .await
}

/// `POST /admin/imports/{id}/rollback`: begin to roll the import back. The account confirms that
/// it is itself first (the `step_up` error the admin's dialog answers).
pub async fn roll_back(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, IMPORT_ADMINISTER)?;
    let id = parse_id(&id)?;
    corlith_kernel::tools::roll_back_import(&ctx, &principal, id).await?;
    let to = format!("{INDEX}/{id}");
    done(&inertia, &session, msg!("admin-imports-rolling-back"), &to).await
}
