//! Account self-service: `Auth/Register`, `Auth/Verify`, `Auth/ForgotPassword`,
//! `Auth/ResetPassword`, and `Auth/SignInLink` (a link the operator made).
//!
//! The security-sensitive logic lives in `corlith-auth` (tokens, policy, throttling) and
//! `corlith-mail` (`AccountRequests`: the request path does the same work whatever the
//! address); these handlers only connect them to pages:
//!
//! * a request is answered with one message whether or not the address has an account; a
//!   sign-up asks for the address alone, and the username is chosen with the password on the page
//!   the link leads to (seventh review X1), as is whether update emails are wanted (off by
//!   default; eighty-third review BX3);
//! * a token is read from the URL only to render the form and travels in the POST body;
//!   pages that carry one are never cached and send `Referrer-Policy: no-referrer`;
//! * every unusable token gives the same error, a password that fails the policy (or a taken
//!   username) does not consume it; redemptions are budgeted per client and per link, and
//!   only one redemption of a link hashes at a time (seventh review X3);
//! * success redirects to the login page: nothing logs the person in, but the operator's
//!   one-time sign-in link, which does nothing else (`corlith user sign-in-link`);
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
use corlith_core::{Error, Message, Text, ValidationErrors, msg};
use corlith_http::session::{self, Session};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::{AppContext, Input, governance};
use serde::Deserialize;

use crate::support::{Params, done};

/// What a request-phase answer says: the same whether or not the address can be used.
pub fn registration_requested() -> Text {
    msg!("admin-account-registration-requested").into()
}
pub fn reset_requested() -> Text {
    msg!("admin-account-reset-requested").into()
}
pub fn verified() -> Text {
    msg!("admin-account-verified").into()
}
pub fn password_changed() -> Text {
    msg!("admin-account-password-reset").into()
}
/// The password confirmation did not match (shape only: depends on the input alone).
pub fn mismatch() -> Text {
    msg!("admin-account-mismatch").into()
}

const VERIFY: &str = "/verify";
const RESET: &str = "/reset-password";
const LOGIN: &str = "/login";
const SIGN_IN: &str = governance::accounts::SIGN_IN_LINK_PATH;

pub(crate) fn not_found() -> HttpError {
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
pub(crate) fn token_page(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

/// The wait a throttled request is told to expect, in whole minutes.
pub(crate) fn wait_minutes(retry_after: Duration) -> u64 {
    retry_after.as_secs().div_ceil(60).max(1)
}

/// Answer a request: the same message for every address (a throttled client also gets the
/// wait; that depends on the client only).
async fn answered(
    inertia: &Inertia,
    session: &Session,
    outcome: RequestOutcome,
    accepted: Text,
    throttled: impl FnOnce(u64) -> Message,
    next: &str,
) -> Result<Response, HttpError> {
    let message = match outcome {
        RequestOutcome::Accepted => accepted,
        RequestOutcome::Throttled { retry_after } => throttled(wait_minutes(retry_after)).into(),
    };
    done(inertia, session, message, next).await
}

/// Percent-encode a query value so `to` can carry another path's own query.
fn query_value(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// `path`, keeping a safe local `to` when the visitor is on the way somewhere.
fn with_to(path: &str, to: Option<&str>) -> String {
    match crate::auth::onward(to) {
        Some(to) => format!("{path}?to={}", query_value(&to)),
        None => path.to_owned(),
    }
}

fn login_with(to: Option<&str>) -> String {
    with_to(LOGIN, to)
}

// ---------------------------------------------------------------------------------------
// Sign-up.

pub async fn register_page(
    State(ctx): State<AppContext>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    registration(&ctx)?;
    let to = crate::auth::onward(params.get("to").map(String::as_str));
    inertia
        .render("Auth/Register", Props::new().value("to", to))
        .await
}

/// `{ email, to }`: no username is asked for here (it is chosen on the verify page, by the holder of
/// the link). `to` is the page of this site to return to after sign-in. Anything else, such as the
/// choice about update emails that this form once had, is ignored.
#[derive(Debug, Deserialize)]
pub struct RegisterInput {
    #[serde(default)]
    email: String,
    #[serde(default)]
    to: Option<String>,
}

pub async fn register(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    registration(&ctx)?;
    let input: RegisterInput = input.parse()?;
    let to = crate::auth::onward(input.to.as_deref());
    let ip = client_ip(&ctx, &inertia);
    let outcome = ctx
        .mail
        .requests()?
        .request_registration_keeping(SignUp::new(input.email), ip, to.clone())
        .await?;
    answered(
        &inertia,
        &session,
        outcome,
        registration_requested(),
        |minutes| msg!("admin-account-registration-throttled", minutes = minutes),
        &login_with(to.as_deref()),
    )
    .await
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
    answered(
        &inertia,
        &session,
        outcome,
        reset_requested(),
        |minutes| msg!("admin-account-reset-throttled", minutes = minutes),
        LOGIN,
    )
    .await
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

/// The token in the address of the page a link leads to: empty if there is none.
pub(crate) fn token_in(params: &Params) -> String {
    params
        .get("token")
        .map(|token| token.trim())
        .filter(|token| token_shape(token))
        .unwrap_or_default()
        .to_owned()
}

async fn token_form(
    inertia: Inertia,
    params: &Params,
    component: &str,
) -> Result<Response, HttpError> {
    let to = crate::auth::onward(params.get("to").map(String::as_str));
    let response = inertia
        .render(
            component,
            Props::new()
                .value("token", token_in(params))
                .value("to", to),
        )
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

/// `{ token, password, password_confirmation }` (and `username` and `updates_opt_in`, off when it is
/// left out, on the verify page), from the POST body (never the URL).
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
    #[serde(default)]
    updates_opt_in: bool,
    /// The page of this site to go on to after sign-in (`POST /verify` only).
    #[serde(default)]
    to: Option<String>,
}

/// Show `errors` on the page `path` again, with the token so the person can try another
/// password. The token pages send no `Referer`, so the usual "back" redirect cannot be used.
pub(crate) async fn again(
    inertia: &Inertia,
    session: &Session,
    path: &str,
    token: &str,
    errors: &ValidationErrors,
    to: Option<&str>,
) -> Result<Response, HttpError> {
    session::flash_errors(session, errors, None).await?;
    let target = if token_shape(token) && !token.is_empty() {
        format!("{path}?token={token}")
    } else {
        path.to_owned()
    };
    let target = match crate::auth::onward(to) {
        Some(to) if target.contains('?') => format!("{target}&to={}", query_value(&to)),
        Some(to) => format!("{target}?to={}", query_value(&to)),
        None => target,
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
    message: Text,
) -> Result<Response, HttpError>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = corlith_core::Result<corlith_auth::User>>,
{
    let token = input.token.trim();
    if input.password != input.password_confirmation {
        let mut errors = ValidationErrors::new();
        errors.add("password_confirmation", mismatch());
        return again(inertia, session, path, token, &errors, input.to.as_deref()).await;
    }
    match action(token.to_owned()).await {
        Ok(_) => done(inertia, session, message, &login_with(input.to.as_deref())).await,
        Err(Error::Validation(errors)) => {
            again(inertia, session, path, token, &errors, input.to.as_deref()).await
        }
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
    let updates = input.updates_opt_in;
    let ip = client_ip(&ctx, &inertia);
    redeem(
        &inertia,
        &session,
        VERIFY,
        &input,
        |token| {
            let ctx = ctx.clone();
            async move {
                governance::verify_email(&ctx, &token, &username, &password, updates, ip).await
            }
        },
        verified(),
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
        password_changed(),
    )
    .await
}

/// The page a sign-in link leads to: a button, so that a program that opens links before a person
/// does (a mail scanner, a preview) does not use it up. It exists on every site: only the operator
/// makes such links.
pub async fn sign_in_link_page(
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    token_form(inertia, &params, "Auth/SignInLink").await
}

/// `{ token }`, from the POST body.
#[derive(Debug, Deserialize)]
pub struct LinkInput {
    #[serde(default)]
    pub(crate) token: String,
}

/// Use the link up: signed in, or the page again with the one error.
pub async fn sign_in_link(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let input: LinkInput = input.parse()?;
    let token = input.token.trim();
    let ip = client_ip(&ctx, &inertia);
    match corlith_kernel::two_step::sign_in_with_link(&ctx, &session, token, ip).await {
        Ok(user) => Ok(token_page(
            crate::auth::signed_in(&ctx, inertia, user.id).await?,
        )),
        Err(Error::Validation(errors)) => {
            again(&inertia, &session, SIGN_IN, token, &errors, None).await
        }
        Err(error) => Err(error.into()),
    }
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
        assert_eq!(wait_minutes(Duration::from_secs(1)), 1);
        assert_eq!(wait_minutes(Duration::from_secs(61)), 2);
    }
}
