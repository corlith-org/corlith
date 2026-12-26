//! Two-step sign-in pages: the second step of a sign-in (`Auth/TwoStep`), setting up an
//! authenticator a role requires before the first session (`Auth/TwoStepSetup`,
//! `Auth/TwoStepCodes`), the account's own security page (`Admin/Account/Security`) and an
//! administrator's reset of another account's second step.
//!
//! The rules live in the kernel (`corlith_kernel::two_step` for the pending sign-in and the
//! session, `corlith_kernel::governance::two_step` for the gated, audited changes) and in
//! `corlith-auth` (codes, throttling, storage); these handlers connect them to pages. A secret
//! or recovery codes are only ever in the one response that shows them — to the request that
//! proved the password (and enrolment code, or current second factor) — and never again on a
//! `GET` (fifteenth review F4); every response of these routes is `no-store`, sends no
//! `Referer` and asks Inertia to encrypt the page in the browser's history (F5: the key is
//! replaced at every sign-in and sign-out, `corlith_http::session::clear_history`).

use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::HeaderValue;
use axum::http::header::REFERRER_POLICY;
use axum::response::Response;
use corlith_auth::{RecoveryCodes, TwoStepSetup};
use corlith_core::{Error, Message, ValidationErrors, msg};
use corlith_http::session::{self, Flash, Session};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::two_step::{self as flow, CodeOutcome, ProofOutcome, SIGN_IN_AGAIN};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::permissions::ADMIN_ACCESS;
use crate::support::{done, parse_id};

pub const CODE: &str = "/login/two-step";
pub const CODE_CANCEL: &str = "/login/two-step/cancel";
pub const SETUP: &str = "/login/two-step/setup";
pub const SECURITY: &str = "/admin/account/security";
pub const SECURITY_TWO_STEP: &str = "/admin/account/security/two-step";
pub const SECURITY_CONFIRM: &str = "/admin/account/security/two-step/confirm";
pub const SECURITY_CANCEL: &str = "/admin/account/security/two-step/cancel";
pub const SECURITY_CODES: &str = "/admin/account/security/recovery-codes";
/// Confirm it is you before privileged changes (sixteenth review G4).
pub const STEP_UP: &str = "/admin/account/step-up";
/// The answer to a passed step-up, on the page that asked for it.
pub fn stepped_up() -> Message {
    msg!("admin-two-step-stepped-up")
}
const LOGIN: &str = "/login";

/// `{ otp }`: an authenticator code or a recovery code.
#[derive(Debug, Deserialize)]
pub struct CodeInput {
    #[serde(default)]
    otp: String,
}

/// `{ password, otp? }`: the acting account's current password and, when it has an
/// authenticator, a current code of it or a recovery code (step-up; for a confirmation, the
/// code of the new authenticator).
#[derive(Debug, Deserialize)]
pub struct PasswordInput {
    #[serde(default)]
    password: String,
    #[serde(default)]
    otp: Option<String>,
}

impl PasswordInput {
    fn otp(&self) -> Option<&str> {
        self.otp.as_deref()
    }
}

/// No `Referer` from a page about credentials (`no-store` is set on the routes).
fn private(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

/// A page about credentials: kept encrypted in the browser's history (F5).
fn sealed(inertia: Inertia) -> Inertia {
    inertia.encrypt_history(true)
}

fn client_ip(ctx: &AppContext, inertia: &Inertia) -> Option<std::net::IpAddr> {
    let parts = inertia.parts();
    corlith_kernel::client::request_client_ip(ctx, &parts.extensions, &parts.headers)
}

/// The site's name (the issuer an authenticator app shows).
async fn issuer(ctx: &AppContext) -> String {
    match ctx.site().await {
        Ok(site) if !site.name.trim().is_empty() => site.name,
        _ => "Corlith".to_owned(),
    }
}

/// `TwoStepEnrolment`: the secret, its `otpauth://` address and that address as a QR code.
pub fn enrolment(setup: &TwoStepSetup, issuer: &str, account: &str) -> Value {
    let uri = setup.secret.otpauth_uri(issuer, account);
    json!({
        "secret": setup.secret.base32(),
        "uri": uri,
        "account": account,
        "issuer": issuer,
        "qr": qr(&uri),
    })
}

/// The QR code of `text` as rows of `0`/`1` (`1` dark), medium error correction.
fn qr(text: &str) -> Value {
    use qrcodegen::{QrCode, QrCodeEcc};
    match QrCode::encode_text(text, QrCodeEcc::Medium) {
        Ok(code) => {
            let size = code.size();
            let modules: Vec<String> = (0..size)
                .map(|y| {
                    (0..size)
                        .map(|x| if code.get_module(x, y) { '1' } else { '0' })
                        .collect()
                })
                .collect();
            json!({ "size": size, "modules": modules })
        }
        // An address too long for any QR version: the secret is still shown as text.
        Err(_) => json!({ "size": 0, "modules": [] }),
    }
}

/// A missing or void pending sign-in: back to the login page, saying so.
async fn sign_in_again(inertia: &Inertia, session: &Session) -> Result<Response, HttpError> {
    session::flash(session, Flash::error(flow::sign_in_again())).await?;
    Ok(private(inertia.redirect(LOGIN)))
}

/// Whether `error` is the kernel's "the pending sign-in is gone" answer.
fn is_gone(error: &Error) -> bool {
    matches!(error, Error::Validation(errors) if errors.get("otp") == [SIGN_IN_AGAIN])
}

/// Where a completed sign-in goes: the intended page, else the admin or the front page.
async fn home(ctx: &AppContext, user: Uuid) -> Result<&'static str, HttpError> {
    let principal = ctx.access.principal_for(Some(user)).await?;
    Ok(if principal.can(ADMIN_ACCESS) {
        "/admin"
    } else {
        "/"
    })
}

fn throttled(retry_after: Duration) -> Error {
    Error::invalid("otp", crate::auth::throttled(retry_after))
}

// ---------------------------------------------------------------------------------------
// The second step of a sign-in.

pub async fn code_page(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let ip = client_ip(&ctx, &inertia);
    match flow::pending(&ctx, &session, flow::Need::Code, ip).await {
        Ok(_) => Ok(private(inertia.render("Auth/TwoStep", Props::new()).await?)),
        Err(error) if is_gone(&error) => sign_in_again(&inertia, &session).await,
        Err(error) => Err(error.into()),
    }
}

pub async fn code(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let input: CodeInput = input.parse()?;
    if input.otp.trim().is_empty() {
        return Err(Error::invalid("otp", crate::support::required()).into());
    }
    let ip = client_ip(&ctx, &inertia);
    let pending = match flow::pending(&ctx, &session, flow::Need::Code, ip).await {
        Ok(pending) => pending,
        Err(error) if is_gone(&error) => return sign_in_again(&inertia, &session).await,
        Err(error) => return Err(error.into()),
    };
    match flow::complete_with_code(&ctx, &session, &input.otp, ip).await? {
        CodeOutcome::SignedIn {
            recovery_codes_left,
        } => {
            if let Some(left) = recovery_codes_left {
                session::flash(
                    &session,
                    Flash::warning(msg!("admin-two-step-recovery-used", count = left)),
                )
                .await?;
            }
            let home = home(&ctx, pending.user()).await?;
            Ok(private(inertia.redirect_intended(home).await?))
        }
        CodeOutcome::Failed => {
            Err(Error::invalid("otp", corlith_auth::TWO_STEP_INVALID_CODE).into())
        }
        CodeOutcome::Locked => {
            Err(Error::invalid("otp", corlith_auth::TWO_STEP_AUTHENTICATOR_LOCKED).into())
        }
        CodeOutcome::Throttled(retry_after) => Err(throttled(retry_after).into()),
    }
}

pub async fn cancel_sign_in(inertia: Inertia, session: Session) -> Result<Response, HttpError> {
    flow::forget(&session).await?;
    Ok(private(inertia.redirect(LOGIN)))
}

// ---------------------------------------------------------------------------------------
// Setting up an authenticator before the first session (a role requires one): an enrolment
// code first (mailed or issued, F2), then the authenticator.

/// `Auth/TwoStepSetup`: `stage` is `proof` (an enrolment code is asked for; `mailed` says
/// whether this sign-in sent one) or `setup` (a code of the new authenticator); `enrolment`
/// holds the secret only in the response to the proof.
async fn setup_view(
    inertia: Inertia,
    pending: &flow::PendingSignIn,
    enrolment: Option<Value>,
) -> Result<Response, HttpError> {
    let stage = match pending.need() {
        flow::Need::Proof => "proof",
        _ => "setup",
    };
    Ok(private(
        sealed(inertia)
            .render(
                "Auth/TwoStepSetup",
                Props::new()
                    .value("stage", stage)
                    .value("mailed", pending.mailed())
                    .value("enrolment", enrolment),
            )
            .await?,
    ))
}

pub async fn setup_page(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let ip = client_ip(&ctx, &inertia);
    match flow::pending_enrolment(&ctx, &session, ip).await {
        // The secret is never shown again (F4): a setup in progress asks for its code.
        Ok(pending) => setup_view(inertia, &pending, None).await,
        Err(error) if is_gone(&error) => sign_in_again(&inertia, &session).await,
        Err(error) => Err(error.into()),
    }
}

pub async fn setup(
    State(ctx): State<AppContext>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let input: CodeInput = input.parse()?;
    if input.otp.trim().is_empty() {
        return Err(Error::invalid("otp", crate::support::required()).into());
    }
    let ip = client_ip(&ctx, &inertia);
    let pending = match flow::pending_enrolment(&ctx, &session, ip).await {
        Ok(pending) => pending,
        Err(error) if is_gone(&error) => return sign_in_again(&inertia, &session).await,
        Err(error) => return Err(error.into()),
    };
    if pending.need() == flow::Need::Proof {
        return match flow::complete_proof(&ctx, &session, &input.otp, ip).await {
            Ok(ProofOutcome::Setup(setup)) => {
                let account = ctx.users.get(pending.user()).await?.username;
                let enrolment = enrolment(&setup, &issuer(&ctx).await, &account);
                let proved = flow::pending_enrolment(&ctx, &session, ip).await?;
                setup_view(inertia, &proved, Some(enrolment)).await
            }
            Ok(ProofOutcome::Failed) => {
                Err(Error::invalid("otp", corlith_auth::TWO_STEP_INVALID_CODE).into())
            }
            Ok(ProofOutcome::Throttled(retry_after)) => Err(throttled(retry_after).into()),
            Err(error) if is_gone(&error) => sign_in_again(&inertia, &session).await,
            Err(error) => Err(error.into()),
        };
    }
    let codes = match flow::complete_setup(&ctx, &session, &input.otp, ip).await {
        Ok(codes) => codes,
        Err(error) if is_gone(&error) => return sign_in_again(&inertia, &session).await,
        Err(error) => return Err(error.into()),
    };
    let continue_url = match session::take_intended(&session).await? {
        Some(intended) => intended,
        None => home(&ctx, pending.user()).await?.to_owned(),
    };
    Ok(private(
        sealed(inertia)
            .render(
                "Auth/TwoStepCodes",
                Props::new()
                    .value("recovery_codes", codes.shown())
                    .value("continue_url", continue_url),
            )
            .await?,
    ))
}

// ---------------------------------------------------------------------------------------
// The account's own security page.

/// The page. `setup` is the secret of a setup this very request started (after the step-up),
/// `codes` new recovery codes this request made: each shown in this one response only.
async fn security(
    ctx: &AppContext,
    principal: &Principal,
    session: &Session,
    inertia: Inertia,
    setup: Option<&TwoStepSetup>,
    codes: Option<&RecoveryCodes>,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let user = principal.user.as_ref().ok_or(Error::Unauthenticated)?;
    let status = ctx.users.two_step_status(user.id).await?;
    let enrolment = match setup {
        Some(setup) => Some(enrolment(setup, &issuer(ctx).await, &user.username)),
        None => None,
    };
    Ok(private(
        sealed(inertia)
            .render(
                "Admin/Account/Security",
                Props::new()
                    .value(
                        "two_step",
                        json!({
                            "enrolled": status.enrolled(),
                            "enrolled_at": status.enrolled_at,
                            "recovery_codes_left": status.recovery_codes_left,
                            "required": ctx.users.two_step_required(user.id).await?,
                            "setup_in_progress": flow::setup_in_progress(ctx, session, user.id).await?,
                        }),
                    )
                    .value("enrolment", enrolment)
                    .value("recovery_codes", codes.map(RecoveryCodes::shown))
                    .value("address", crate::address::summary(ctx, principal).await?),
            )
            .await?,
    ))
}

pub async fn security_page(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    security(&ctx, &principal, &session, inertia, None, None).await
}

pub async fn begin(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let input: PasswordInput = input.parse()?;
    let setup = flow::begin(
        &ctx,
        &session,
        &principal.actor(),
        &input.password,
        input.otp(),
    )
    .await?;
    security(&ctx, &principal, &session, inertia, Some(&setup), None).await
}

pub async fn confirm(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let input: PasswordInput = input.parse()?;
    let codes = flow::confirm(
        &ctx,
        &session,
        &principal.actor(),
        &input.password,
        input.otp().unwrap_or_default(),
    )
    .await?;
    security(&ctx, &principal, &session, inertia, None, Some(&codes)).await
}

/// `GET` of an address the security page's forms post to. Those posts answer the page itself
/// (secrets and codes are in that one response), so the browser is left at the posted address:
/// a reload, or the way back after a refused form (validation errors return to the previous
/// address), comes here and is sent to the security page — which shows no secret (F4).
pub async fn to_security(inertia: Inertia) -> Response {
    inertia.redirect(SECURITY)
}

pub async fn cancel_setup(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    flow::cancel(&ctx, &session, &principal.actor()).await?;
    done(
        &inertia,
        &session,
        msg!("admin-two-step-setup-cancelled"),
        SECURITY,
    )
    .await
}

pub async fn recovery_codes(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let input: PasswordInput = input.parse()?;
    let codes = flow::replace_recovery_codes(
        &ctx,
        &session,
        &principal.actor(),
        &input.password,
        input.otp(),
    )
    .await?;
    security(&ctx, &principal, &session, inertia, None, Some(&codes)).await
}

pub async fn remove(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let input: PasswordInput = input.parse()?;
    flow::remove(
        &ctx,
        &session,
        &principal.actor(),
        &input.password,
        input.otp(),
    )
    .await?;
    done(&inertia, &session, msg!("admin-two-step-off"), SECURITY).await
}

/// The session's step-up (`{password, otp?}`): the password again and, while the account has
/// an authenticator, a code of it or a recovery code, under the step-up and second-step
/// budgets. For [`corlith_kernel::STEP_UP_WINDOW`] the session may then make the privileged
/// changes that need it — creating and changing accounts, roles and grants, API tokens; the
/// second factor of plugin approvals and configuration imports (sixteenth review G4). Back to
/// the page it came from.
pub async fn step_up(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    // Any signed-in account may confirm it is itself: what the window allows is decided by
    // each change's own permissions.
    let user = principal.user_id().ok_or(Error::Unauthenticated)?;
    let input: PasswordInput = input.parse()?;
    let proof = corlith_kernel::governance::two_step::step_up(
        &ctx,
        &principal.actor(),
        Some(&input.password),
        input.otp(),
    )
    .await
    .map_err(|error| match error {
        // Keyed for the dialog that asked, which stays open (`step_up_password`,
        // `step_up_otp`), not for the fields of the page behind it.
        Error::Validation(errors) => {
            let mut keyed = ValidationErrors::new();
            keyed.add(
                corlith_kernel::governance::STEP_UP_FIELD,
                corlith_kernel::governance::step_up_needed(),
            );
            for (key, messages) in errors.iter() {
                for message in messages {
                    keyed.add(format!("step_up_{key}"), message.clone());
                }
            }
            Error::Validation(keyed)
        }
        other => other,
    })?;
    corlith_kernel::record_step_up(&session, user, proof).await?;
    // Said, not only implied by the dialog closing: the change is not made until it is sent
    // again.
    session::flash(&session, Flash::success(stepped_up())).await?;
    Ok(private(inertia.back()))
}

// ---------------------------------------------------------------------------------------
// An administrator's reset of another account.

pub async fn reset(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    // `user.two_step.reset` (or full authority) is checked by the gate.
    principal.require(ADMIN_ACCESS)?;
    let id = parse_id(&id)?;
    let input: PasswordInput = input.parse()?;
    if input.password.is_empty() {
        let mut errors = ValidationErrors::new();
        errors.add("password", msg!("admin-two-step-password-needed"));
        return Err(Error::Validation(errors).into());
    }
    let (account, had) = corlith_kernel::governance::two_step::reset(
        &ctx,
        &principal.actor(),
        id,
        Some(&input.password),
        input.otp(),
    )
    .await?;
    let message = if had {
        msg!("admin-two-step-reset", name = account.username)
    } else {
        msg!("admin-two-step-none", name = account.username)
    };
    done(
        &inertia,
        &session,
        message,
        &format!("/admin/people/{}/edit", account.id),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_codes_are_square_rows_of_modules() {
        let code = qr("otpauth://totp/Site:ada?secret=ABC");
        let size = code["size"].as_u64().expect("a size");
        let rows = code["modules"].as_array().expect("rows");
        assert!(size >= 21);
        assert_eq!(rows.len() as u64, size);
        for row in rows {
            let row = row.as_str().expect("text");
            assert_eq!(row.len() as u64, size);
            assert!(row.bytes().all(|b| b == b'0' || b == b'1'));
        }
        // Too long for any version: empty, never a failure.
        let huge = qr(&"x".repeat(8_000));
        assert_eq!(huge["size"], 0);
        assert!(is_gone(&Error::invalid("otp", SIGN_IN_AGAIN)));
        assert!(!is_gone(&Error::invalid("otp", "other")));
    }
}
