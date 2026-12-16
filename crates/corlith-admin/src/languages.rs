//! `Admin/Languages/Index`: the site's languages (`languages.administer`, through the
//! authority gate), and the account's own choice of the admin's language.

use axum::extract::State;
use axum::response::Response;
use corlith_core::{Error, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::language::{self, LANGUAGES_ADMINISTER, LANGUAGES_CHOOSE, LanguageSettings};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;

use crate::permissions::ADMIN_ACCESS;
use crate::support::done;

/// The languages page.
pub const INDEX: &str = "/admin/languages";
/// Where an account chooses its admin language.
pub const PREFERENCE: &str = "/admin/account/language";

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(LANGUAGES_ADMINISTER)?;
    let settings = ctx.languages.settings().await?;
    inertia
        .render(
            "Admin/Languages/Index",
            Props::new().value("settings", settings),
        )
        .await
}

pub async fn save(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let settings: LanguageSettings = input.parse()?;
    language::save_settings(&ctx, &principal.actor(), settings).await?;
    done(&inertia, &session, msg!("admin-languages-saved"), INDEX).await
}

/// `{ language }`: an enabled language's code, or empty to follow the site.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    #[serde(default)]
    language: String,
}

/// The account's own admin language (`languages.choose`).
pub async fn choose(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(LANGUAGES_CHOOSE)?;
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    let choice: Choice = input.parse()?;
    let code = choice.language.trim();
    language::resolve::set_preference(&ctx, account, (!code.is_empty()).then_some(code)).await?;
    done(&inertia, &session, msg!("admin-languages-chosen"), "/admin").await
}
