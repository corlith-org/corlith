//! `Auth/Login`: sign in and out (the second step of a sign-in is in `two_step`).

use std::time::Duration;

use axum::extract::{Query as UrlQuery, State};
use axum::response::Response;
use corlith_auth::LoginOutcome;
use corlith_core::{Error, Text, ValidationErrors, msg};
use corlith_http::session::{self, Session};
use corlith_http::{HttpError, Inertia};
use corlith_kernel::two_step::AfterPassword;
use corlith_kernel::{AppContext, Input};
use serde::Deserialize;
use serde_json::json;

use crate::permissions::ADMIN_ACCESS;

/// The one message every failed login gets (unknown account, wrong password, blocked),
/// so the response reveals nothing.
pub fn failed() -> Text {
    msg!("admin-login-failed").into()
}

/// The message of a throttled login. Known and unknown identifiers are throttled alike,
/// so it reveals nothing about whether an account exists either.
pub fn throttled(retry_after: Duration) -> Text {
    corlith_kernel::governance::two_step::throttled(retry_after)
}

#[derive(Debug, Deserialize)]
pub struct LoginInput {
    #[serde(default)]
    identifier: String,
    #[serde(default)]
    password: String,
    /// The page of this site to go on to ([`onward`]).
    #[serde(default)]
    to: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Asked {
    #[serde(default)]
    to: Option<String>,
}

/// Longest address of a page to go on to.
const MAX_ONWARD: usize = 2_000;

/// `to`, if it is a page of this site and nowhere else, as a redirect can name it.
pub(crate) fn onward(to: Option<&str>) -> Option<String> {
    to.filter(|to| to.len() <= MAX_ONWARD)
        .and_then(corlith_http::url::local_path)
        .map(corlith_http::url::in_ascii)
}

/// The page to go on to stays in the form: a visitor who only looks gets no session for it.
pub async fn page(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    UrlQuery(asked): UrlQuery<Asked>,
) -> Result<Response, HttpError> {
    let props = json!({
        "accounts": crate::account::login_links(&ctx),
        "to": onward(asked.to.as_deref()),
    });
    inertia.render("Auth/Login", props).await
}

pub async fn login(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let input: LoginInput = input.parse()?;
    let mut errors = ValidationErrors::new();
    if input.identifier.trim().is_empty() {
        errors.add("identifier", crate::support::required());
    }
    if input.password.is_empty() {
        errors.add("password", crate::support::required());
    }
    errors.into_result()?;

    // The socket peer, or behind a configured trusted proxy the forwarded client.
    let parts = inertia.parts();
    let ip = corlith_kernel::client::request_client_ip(&ctx, &parts.extensions, &parts.headers);
    let (user, epoch) = match ctx
        .users
        .authenticate_detailed(&input.identifier, &input.password, ip)
        .await?
    {
        LoginOutcome::Success {
            user,
            credential_epoch,
        } => (user, credential_epoch),
        LoginOutcome::Failed => return Err(Error::invalid("identifier", failed()).into()),
        LoginOutcome::Throttled { retry_after } => {
            // Recorded for operators: the client's network only, never the identifier tried.
            let mut event = corlith_kernel::events::Event::warning(
                "auth",
                "sign_in.throttled",
                "Sign-in attempts were throttled.",
            )
            .with("retry_after_secs", retry_after.as_secs().to_string());
            if let Some(ip) = ip {
                event = event.with("network", corlith_kernel::events::network_of(ip));
            }
            ctx.events.record(event).await;
            return Err(Error::invalid("identifier", throttled(retry_after)).into());
        }
    };
    // An account with two-step sign-in is not signed in yet: the session holds only a pending
    // sign-in (no user), and the second step's page completes it.
    let after =
        corlith_kernel::two_step::after_password(&ctx, &session, user.id, epoch, ip).await?;
    // Kept only now, in the session the sign-in goes on with: an earlier one may have ended.
    if let Some(to) = onward(input.to.as_deref()) {
        session::set_intended(&session, &to).await?;
    }
    match after {
        AfterPassword::SignedIn => {}
        AfterPassword::Code => return Ok(inertia.redirect(crate::two_step::CODE)),
        AfterPassword::Setup => return Ok(inertia.redirect(crate::two_step::SETUP)),
    }
    signed_in(&ctx, inertia, user.id).await
}

/// Where someone who has just signed in goes: the page they asked for, else their own start page.
pub(crate) async fn signed_in(
    ctx: &AppContext,
    inertia: Inertia,
    user: uuid::Uuid,
) -> Result<Response, HttpError> {
    let principal = ctx.access.principal_for(Some(user)).await?;
    let home = if principal.can(ADMIN_ACCESS) {
        "/admin"
    } else {
        "/"
    };
    inertia.redirect_intended(home).await
}

pub async fn logout(inertia: Inertia, session: Session) -> Result<Response, HttpError> {
    session::sign_out(&session).await?;
    // Whoever uses this browser next has not been let in anywhere.
    corlith_kernel::plugin_visitors::gate::leave();
    Ok(inertia.redirect("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_goes_on_within_the_site_only() {
        assert_eq!(onward(Some("/a?b=c")).as_deref(), Some("/a?b=c"));
        let long = format!("/{}", "a".repeat(MAX_ONWARD));
        for bad in [
            "",
            "a",
            "//evil.example",
            "//evil.example/a?b=c",
            "///evil.example",
            "/\\evil.example",
            "https://evil.example",
            "/a\r\nb",
            &long,
        ] {
            assert_eq!(onward(Some(bad)), None, "{bad}");
        }
    }

    #[test]
    fn throttle_messages_round_up() {
        assert_eq!(
            throttled(Duration::from_secs(1)),
            "Too many attempts. Try again in 1 second."
        );
        assert_eq!(
            throttled(Duration::ZERO),
            "Too many attempts. Try again in 1 second."
        );
        assert_eq!(
            throttled(Duration::from_secs(42)),
            "Too many attempts. Try again in 42 seconds."
        );
        assert_eq!(
            throttled(Duration::from_secs(60)),
            "Too many attempts. Try again in 1 minute."
        );
        assert_eq!(
            throttled(Duration::from_secs(61)),
            "Too many attempts. Try again in 2 minutes."
        );
    }
}
