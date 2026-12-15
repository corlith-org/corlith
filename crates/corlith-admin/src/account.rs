//! Account self-service: `Auth/Register`, `Auth/Verify`, `Auth/ForgotPassword` and
//! `Auth/ResetPassword`.
//!
//! The security-sensitive logic lives in `corlith-auth` (tokens, policy, throttling) and
//! `corlith-mail` (`AccountRequests`: the request path does the same work whatever the
//! address); these handlers only connect them to pages:
//!
//! * a request is answered with one message whether or not the address has an account; a
//!   sign-up asks for the address only, and the username is chosen with the password on the
//!   page the link leads to (seventh review X1);
//! * a token is read from the URL only to render the form and travels in the POST body;
//!   pages that carry one are never cached and send `Referrer-Policy: no-referrer`;
//! * every unusable token gives the same error, a password that fails the policy (or a taken
//!   username) does not consume it; redemptions are budgeted per client and per link, and
//!   only one redemption of a link hashes at a time (seventh review X3);
//! * success redirects to the login page: nothing logs the person in;
//! * no response of these routes, errors and redirects included, is ever stored by a cache
//!   (`Cache-Control: no-store`, set on the routes; seventh review X9).
//!
//! The pages exist only when the site enables them (`accounts.registration`,
//! `accounts.password_reset` with a mail transport); otherwise every route answers like any
//! unknown URL.

use std::net::IpAddr;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::HeaderValue;
use axum::http::header::{CACHE_CONTROL, REFERRER_POLICY};
use axum::response::Response;
use corlith_auth::{RequestOutcome, SignUp};
use corlith_core::{Error, ValidationErrors};
use corlith_http::session::{self, Session};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::{AppContext, Input, governance};
use serde::Deserialize;

use crate::support::{Params, done};

/// What a request-phase answer says: the same whether or not the address can be used.
pub const REGISTRATION_REQUESTED: &str = "If that address can be used, we have sent a message \
     to it. Open the link in it to confirm the address and choose your username and password.";
pub const RESET_REQUESTED: &str = "If an account uses that address, we have sent a message to it \
     with a link to choose a new password.";
pub const VERIFIED: &str = "Your address is confirmed and your password is set. You can log in.";
pub const PASSWORD_RESET: &str = "Your password was changed. Log in with the new password.";
/// The password confirmation did not match (shape only: depends on the input alone).
pub const MISMATCH: &str = "does not match the password";

const VERIFY: &str = "/verify";
const RESET: &str = "/reset-password";
const LOGIN: &str = "/login";

fn not_found() -> HttpError {
    Error::not_found("page").into()
}

/// Sign-up pages exist only while `accounts.registration` is open.
fn registration(ctx: &AppContext) -> Result<(), HttpError> {
    ctx.mail
        .registration_open()
        .then_some(())
        .ok_or_else(not_found)
}

/// Password-reset pages exist only with a mail transport and `accounts.password_reset`.
fn password_reset(ctx: &AppContext) -> Result<(), HttpError> {
    ctx.mail
        .password_reset_enabled()
        .then_some(())
        .ok_or_else(not_found)
}

/// Which account links the login page offers (`Auth/Login` props).
pub fn login_links(ctx: &AppContext) -> serde_json::Value {
    serde_json::json!({
        "registration": ctx.mail.registration_open(),
        "password_reset": ctx.mail.password_reset_enabled(),
    })
}

/// The proxy-aware client address of the request (never a raw header).
fn client_ip(ctx: &AppContext, inertia: &Inertia) -> Option<IpAddr> {
    let parts = inertia.parts();
    corlith_kernel::client::request_client_ip(ctx, &parts.extensions, &parts.headers)
}

/// A page or redirect that carries a one-time token: never stored by any cache, and the
/// browser sends no `Referer` from it.
fn token_page(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

/// The wait a throttled request is told to expect, appended to the usual message.
fn wait_hint(retry_after: Duration) -> String {
    let minutes = retry_after.as_secs().div_ceil(60).max(1);
    format!(
        " You have made many requests: wait about {minutes} minute{} before asking again.",
        if minutes == 1 { "" } else { "s" }
    )
}

/// Answer a request: the same message for every address (a throttled client also gets the
/// wait; that depends on the client only).
async fn answered(
    inertia: &Inertia,
    session: &Session,
    outcome: RequestOutcome,
    message: &str,
) -> Result<Response, HttpError> {
    let message = match outcome {
        RequestOutcome::Accepted => message.to_owned(),
        RequestOutcome::Throttled { retry_after } => format!("{message}{}", wait_hint(retry_after)),
    };
    done(inertia, session, message, LOGIN).await
}

// ---------------------------------------------------------------------------------------
// Sign-up.

pub async fn register_page(
    State(ctx): State<AppContext>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    registration(&ctx)?;
    inertia.render("Auth/Register", Props::new()).await
}

/// `{ email }`: no username is asked for here (it is chosen on the verify page, by the
/// holder of the link).
#[derive(Debug, Deserialize)]
pub struct RegisterInput {
    #[serde(default)]
    email: String,
}

pub async fn register(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    registration(&ctx)?;
    let input: RegisterInput = input.parse()?;
    let ip = client_ip(&ctx, &inertia);
    let outcome = ctx
        .mail
        .requests()?
        .request_registration(SignUp::new(input.email), ip)
        .await?;
    answered(&inertia, &session, outcome, REGISTRATION_REQUESTED).await
}

// ---------------------------------------------------------------------------------------
// Password reset request.

pub async fn forgot_page(
    State(ctx): State<AppContext>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    password_reset(&ctx)?;
    inertia.render("Auth/ForgotPassword", Props::new()).await
}

/// `{ email }`. Usernames are not accepted: finding the account of a username on the
/// request path would make the work depend on whether it exists.
#[derive(Debug, Deserialize)]
pub struct ForgotInput {
    #[serde(default)]
    email: String,
}

pub async fn forgot(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    password_reset(&ctx)?;
    let input: ForgotInput = input.parse()?;
    let ip = client_ip(&ctx, &inertia);
    let outcome = ctx
        .mail
        .requests()?
        .request_password_reset(&input.email, ip)
        .await?;
    answered(&inertia, &session, outcome, RESET_REQUESTED).await
}

// ---------------------------------------------------------------------------------------
// The pages a link leads to.

/// Shape of a token (`<uuid>.<64 hex>`): only text that looks like one is ever put back
/// into a URL.
fn token_shape(token: &str) -> bool {
    token.len() <= 128
        && token
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-' || byte == b'.')
}

async fn token_form(
    inertia: Inertia,
    params: &Params,
    component: &str,
) -> Result<Response, HttpError> {
    let token = params
        .get("token")
        .map(|token| token.trim())
        .filter(|token| token_shape(token))
        .unwrap_or_default()
        .to_owned();
    let response = inertia
        .render(component, Props::new().value("token", token))
        .await?;
    Ok(token_page(response))
}

pub async fn verify_page(
    State(ctx): State<AppContext>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    registration(&ctx)?;
    token_form(inertia, &params, "Auth/Verify").await
}

pub async fn reset_page(
    State(ctx): State<AppContext>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    password_reset(&ctx)?;
    token_form(inertia, &params, "Auth/ResetPassword").await
}

/// `{ token, password, password_confirmation }` (and `username` on the verify page), from
/// the POST body (never the URL).
#[derive(Debug, Deserialize)]
pub struct TokenInput {
    #[serde(default)]
    token: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    password_confirmation: String,
}

/// Show `errors` on the page `path` again, with the token so the person can try another
/// password. The token pages send no `Referer`, so the usual "back" redirect cannot be used.
async fn again(
    inertia: &Inertia,
    session: &Session,
    path: &str,
    token: &str,
    errors: &ValidationErrors,
) -> Result<Response, HttpError> {
    session::flash_errors(session, errors, None).await?;
    let target = if token_shape(token) && !token.is_empty() {
        format!("{path}?token={token}")
    } else {
        path.to_owned()
    };
    Ok(token_page(inertia.redirect(&target)))
}

/// Redeem a token with `redeem`: a failure shows the page again; success goes to the login
/// page with `message`.
async fn redeem<F, Fut>(
    inertia: &Inertia,
    session: &Session,
    path: &str,
    input: &TokenInput,
    action: F,
    message: &str,
) -> Result<Response, HttpError>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = corlith_core::Result<corlith_auth::User>>,
{
    let token = input.token.trim();
    if input.password != input.password_confirmation {
        let mut errors = ValidationErrors::new();
        errors.add("password_confirmation", MISMATCH);
        return again(inertia, session, path, token, &errors).await;
    }
    match action(token.to_owned()).await {
        Ok(_) => done(inertia, session, message, LOGIN).await,
        Err(Error::Validation(errors)) => again(inertia, session, path, token, &errors).await,
        Err(error) => Err(error.into()),
    }
}

pub async fn verify(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    registration(&ctx)?;
    let input: TokenInput = input.parse()?;
    let password = input.password.clone();
    let username = input.username.clone();
    let ip = client_ip(&ctx, &inertia);
    redeem(
        &inertia,
        &session,
        VERIFY,
        &input,
        |token| {
            let ctx = ctx.clone();
            async move { governance::verify_email(&ctx, &token, &username, &password, ip).await }
        },
        VERIFIED,
    )
    .await
}

pub async fn reset(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    password_reset(&ctx)?;
    let input: TokenInput = input.parse()?;
    let password = input.password.clone();
    let ip = client_ip(&ctx, &inertia);
    let client = corlith_kernel::mail::client_key(ip);
    redeem(
        &inertia,
        &session,
        RESET,
        &input,
        |token| {
            let ctx = ctx.clone();
            async move {
                let user = governance::reset_password(&ctx, &token, &password, ip).await?;
                // The change is done and its sessions are ended; tell the owner.
                ctx.mail.password_changed(&user, Some(&client)).await;
                Ok(user)
            }
        },
        PASSWORD_RESET,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_token_shaped_text_is_put_back_into_a_url() {
        assert!(token_shape(
            "0190b1c2-3d4e-7f50-8a6b-7c8d9e0f1a2b.0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ));
        assert!(!token_shape("a/../b"));
        assert!(!token_shape("x&y=z"));
        assert!(!token_shape("a\r\nSet-Cookie: x=1"));
        assert!(!token_shape(&"a".repeat(200)));
    }

    #[test]
    fn the_wait_is_rounded_up_to_whole_minutes() {
        assert!(wait_hint(Duration::from_secs(1)).contains("1 minute "));
        assert!(wait_hint(Duration::from_secs(61)).contains("2 minutes"));
    }
}
