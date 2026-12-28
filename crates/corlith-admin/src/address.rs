//! `Auth/Address` at `/account/address`, where a signed-in person confirms and changes the
//! address of their account, and `Auth/ConfirmAddress`, which the link in the message opens.
//! The rules are `corlith_kernel::governance::address`'s.
//!
//! * Asking is answered with one message whoever has the address. What the page then says waits
//!   is the same too.
//! * Opening the link changes nothing: a button uses it, in the session of the account that
//!   asked. Without a session the page says to sign in and open the link again; the token is not
//!   kept anywhere meanwhile.
//! * The pages exist where the site sends mail, for every account; elsewhere every route answers
//!   like any unknown URL. No answer is stored by a cache, nor sends a `Referer`.

use axum::extract::{Query, State};
use axum::response::Response;
use corlith_auth::RequestOutcome;
use corlith_core::{Error, Message, Text, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::mail::{ADDRESS_LINK_PATH, ADDRESS_PATH};
use corlith_kernel::{AppContext, Input, Principal, governance};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::account::{LinkInput, again, not_found, token_in, token_page, wait_minutes};
use crate::support::{Params, done};

/// Where a link to the address in use is sent again.
pub const LINK_AGAIN: &str = "/account/address/link";
/// Where the account says whether it wants update emails.
pub const UPDATES: &str = "/account/address/updates";

/// What asking to change the address answers: the same whoever has it.
pub fn change_requested() -> Text {
    msg!("admin-address-change-requested").into()
}
pub fn link_requested() -> Text {
    msg!("admin-address-link-requested").into()
}

pub fn updates_saved(wanted: bool) -> Text {
    if wanted {
        msg!("admin-address-updates-on").into()
    } else {
        msg!("admin-address-updates-off").into()
    }
}

fn enabled(ctx: &AppContext) -> Result<(), HttpError> {
    ctx.mail.is_configured().then_some(()).ok_or_else(not_found)
}

/// The address of `principal` and whether it is confirmed, for the pages that lead here: `null`
/// where there is no such page.
pub async fn summary(ctx: &AppContext, principal: &Principal) -> corlith_core::Result<Value> {
    let Some(user) = principal.user.as_ref().filter(|_| ctx.mail.is_configured()) else {
        return Ok(Value::Null);
    };
    Ok(json!({
        "href": ADDRESS_PATH,
        "email": user.email,
        "confirmed": ctx.users.email_verified_at(user.id).await?.is_some(),
    }))
}

pub async fn page(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    enabled(&ctx)?;
    let user = principal.user.as_ref().ok_or(Error::Unauthenticated)?;
    let waiting = governance::address::awaited(&ctx, &principal.actor()).await?;
    let (wanted, since) = ctx.users.updates_choice(user.id).await?;
    let props = Props::new()
        .value("updates", json!({ "wanted": wanted, "since": since }))
        .value("email", &user.email)
        .value(
            "confirmed",
            ctx.users.email_verified_at(user.id).await?.is_some(),
        )
        .value(
            "waiting",
            waiting.map(
                |waiting| json!({ "address": waiting.address, "expires_at": waiting.expires_at }),
            ),
        )
        .value(
            "second_step",
            ctx.users.two_step_status(user.id).await?.enrolled(),
        );
    let inertia = inertia.encrypt_history(true);
    Ok(token_page(inertia.render("Auth/Address", props).await?))
}

/// `{ email, password, otp? }`: the new address and the step-up.
#[derive(Debug, Deserialize)]
pub struct ChangeInput {
    #[serde(default)]
    email: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    otp: Option<String>,
}

pub async fn change(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    enabled(&ctx)?;
    principal.user_id().ok_or(Error::Unauthenticated)?;
    let input: ChangeInput = input.parse()?;
    let outcome = governance::address::ask_to_change(
        &ctx,
        &principal.actor(),
        &input.email,
        &input.password,
        input.otp.as_deref(),
    )
    .await?;
    asked(&inertia, &session, outcome, change_requested()).await
}

pub async fn send_link(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    enabled(&ctx)?;
    principal.user_id().ok_or(Error::Unauthenticated)?;
    let outcome = governance::address::ask_to_confirm(&ctx, &principal.actor()).await?;
    asked(&inertia, &session, outcome, link_requested()).await
}

/// `{ updates_opt_in }`.
#[derive(Debug, Deserialize)]
pub struct UpdatesInput {
    #[serde(default)]
    updates_opt_in: bool,
}

pub async fn updates(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    enabled(&ctx)?;
    principal.user_id().ok_or(Error::Unauthenticated)?;
    let wanted = input.parse::<UpdatesInput>()?.updates_opt_in;
    governance::address::choose_updates(&ctx, &principal.actor(), wanted).await?;
    let answer = done(&inertia, &session, updates_saved(wanted), ADDRESS_PATH).await?;
    Ok(token_page(answer))
}

async fn asked(
    inertia: &Inertia,
    session: &Session,
    outcome: RequestOutcome,
    accepted: Text,
) -> Result<Response, HttpError> {
    let message = match outcome {
        RequestOutcome::Accepted => accepted,
        RequestOutcome::Throttled { retry_after } => msg!(
            "admin-address-throttled",
            minutes = wait_minutes(retry_after)
        )
        .into(),
    };
    Ok(token_page(
        done(inertia, session, message, ADDRESS_PATH).await?,
    ))
}

/// The page the link leads to.
pub async fn link_page(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    enabled(&ctx)?;
    let props = Props::new()
        .value("token", token_in(&params))
        .value("signed_in", principal.is_authenticated());
    Ok(token_page(
        inertia.render("Auth/ConfirmAddress", props).await?,
    ))
}

/// Use the link up, or show the page again with the one error.
pub async fn use_link(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    enabled(&ctx)?;
    principal.user_id().ok_or(Error::Unauthenticated)?;
    let input: LinkInput = input.parse()?;
    let token = input.token.trim();
    match governance::address::confirm(&ctx, &session, &principal.actor(), token).await {
        Ok(confirmed) => {
            let message: Message = if confirmed.changed {
                msg!("admin-address-changed")
            } else {
                msg!("admin-address-confirmed")
            };
            Ok(token_page(
                done(&inertia, &session, message, ADDRESS_PATH).await?,
            ))
        }
        Err(Error::Validation(errors)) => {
            again(&inertia, &session, ADDRESS_LINK_PATH, token, &errors, None).await
        }
        Err(error) => Err(error.into()),
    }
}
