//! Two-step sign-in pages: the second step of a sign-in (`Auth/TwoStep`), setting up an
//! authenticator a role requires before the first session (`Auth/TwoStepSetup`,
//! `Auth/TwoStepCodes`), the account's own security page and what an administrator does for another
//! account: resetting its second step and making it an enrolment code.
//!
//! The security page is one page in two places ([`Place`]): in the administration
//! (`Admin/Account/Security`), for whoever may enter it, and on the site (`Auth/Security` at
//! [`OWN_SECURITY`]), for everybody with an account. Both are for the person in their own session
//! alone, never for an agent or an API token.
//!
//! The rules live in the kernel (`corlith_kernel::two_step` for the pending sign-in and the
//! session, `governance::two_step` for the gated, audited changes) and in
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
use corlith_kernel::editorial::share;
use corlith_kernel::two_step::{self as flow, CodeOutcome, ProofOutcome, SIGN_IN_AGAIN};
use corlith_kernel::{AppContext, Input, Principal, Routes, governance};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::permissions::ADMIN_ACCESS;
use crate::support::{done, parse_id};

pub const CODE: &str = "/login/two-step";
pub const CODE_CANCEL: &str = "/login/two-step/cancel";
pub const SETUP: &str = "/login/two-step/setup";
pub const SECURITY: &str = "/admin/account/security";
/// The same page on the site, for every account.
pub const OWN_SECURITY: &str = "/account/security";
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

/// Where the security page is shown: its forms post to addresses below its own, and it says who
/// may enter.
pub trait Place: Send + Sync + 'static {
    const PAGE: &'static str;
    const COMPONENT: &'static str;
    fn admits(principal: &Principal) -> corlith_core::Result<()>;
}

/// In the administration.
#[derive(Debug)]
pub struct Administration;

impl Place for Administration {
    const PAGE: &'static str = SECURITY;
    const COMPONENT: &'static str = "Admin/Account/Security";
    fn admits(principal: &Principal) -> corlith_core::Result<()> {
        principal.require(ADMIN_ACCESS)
    }
}

/// On the site, beside the account's address.
#[derive(Debug)]
pub struct Site;

impl Place for Site {
    const PAGE: &'static str = OWN_SECURITY;
    const COMPONENT: &'static str = "Auth/Security";
    fn admits(principal: &Principal) -> corlith_core::Result<()> {
        principal
            .is_authenticated()
            .then_some(())
            .ok_or(Error::Unauthenticated)
    }
}

/// The actor of a request to the page at `P`: whoever may enter there, in a session of their own.
async fn admitted<P: Place>(
    ctx: &AppContext,
    principal: &Principal,
) -> Result<governance::Actor, HttpError> {
    P::admits(principal)?;
    let actor = principal.actor();
    governance::address::own(ctx, &actor).await?;
    Ok(actor)
}

/// The routes of the page at `P`. Never stored by any cache.
pub fn routes<P: Place>(routes: Routes) -> Routes {
    let at = |form: &str| format!("{}/{form}", P::PAGE);
    let (links, link) = (at("preview-links"), at("preview-links/{link}"));
    let (two_step, confirm, cancel, codes, sessions) = (
        at("two-step"),
        at("two-step/confirm"),
        at("two-step/cancel"),
        at("recovery-codes"),
        at("sessions"),
    );
    routes
        .get(P::PAGE, security_page::<P>)
        .get(&two_step, to_security::<P>)
        .post(&two_step, begin::<P>)
        .delete(&two_step, remove::<P>)
        .get(&confirm, to_security::<P>)
        .post(&confirm, confirm_setup::<P>)
        .post(&cancel, cancel_setup::<P>)
        .get(&codes, to_security::<P>)
        .post(&codes, recovery_codes::<P>)
        .post(&sessions, end_sessions::<P>)
        .delete(&links, withdraw_links::<P>)
        .delete(&link, withdraw_link::<P>)
        .no_store(P::PAGE)
        .no_store(&two_step)
        .no_store(&confirm)
        .no_store(&cancel)
        .no_store(&codes)
        .no_store(&sessions)
        .no_store(&links)
        .no_store(&link)
}

/// The page. `setup` is the secret of a setup this very request started (after the step-up),
/// `codes` new recovery codes this request made: each shown in this one response only.
async fn security<P: Place>(
    ctx: &AppContext,
    principal: &Principal,
    session: &Session,
    inertia: Inertia,
    setup: Option<&TwoStepSetup>,
    codes: Option<&RecoveryCodes>,
) -> Result<Response, HttpError> {
    let actor = admitted::<P>(ctx, principal).await?;
    let user = principal.user.as_ref().ok_or(Error::Unauthenticated)?;
    let status = ctx.users.two_step_status(user.id).await?;
    let enrolment = match setup {
        Some(setup) => Some(enrolment(setup, &issuer(ctx).await, &user.username)),
        None => None,
    };
    let sessions = governance::own_sessions::list(ctx, session, &actor).await?;
    let (links, complete) = share::own(ctx, principal, &actor).await?;
    let links: Vec<Value> = links.iter().map(own_link).collect();
    Ok(private(
        sealed(inertia)
            .render(
                P::COMPONENT,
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
                    .value("address", crate::address::summary(ctx, principal).await?)
                    .value("sessions", sessions)
                    .value(
                        "preview_links",
                        json!({ "links": links, "complete": complete }),
                    ),
            )
            .await?,
    ))
}

/// `OwnPreviewLink`: never its address.
fn own_link(own: &share::OwnLink) -> Value {
    json!({
        "id": own.link.id,
        "title": own.title,
        "by_token": own.link.made_with.is_some(),
        "made_at": own.link.made_at,
        "until": own.link.until,
        "first_opened_at": own.link.first_used_at,
    })
}

async fn security_page<P: Place>(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    security::<P>(&ctx, &principal, &session, inertia, None, None).await
}

async fn begin<P: Place>(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let actor = admitted::<P>(&ctx, &principal).await?;
    let input: PasswordInput = input.parse()?;
    let setup = flow::begin(&ctx, &session, &actor, &input.password, input.otp()).await?;
    security::<P>(&ctx, &principal, &session, inertia, Some(&setup), None).await
}

async fn confirm_setup<P: Place>(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let actor = admitted::<P>(&ctx, &principal).await?;
    let input: PasswordInput = input.parse()?;
    let otp = input.otp().unwrap_or_default();
    let codes = flow::confirm(&ctx, &session, &actor, &input.password, otp).await?;
    security::<P>(&ctx, &principal, &session, inertia, None, Some(&codes)).await
}

/// `GET` of an address the security page's forms post to. Those posts answer the page itself
/// (secrets and codes are in that one response), so the browser is left at the posted address:
/// a reload, or the way back after a refused form (validation errors return to the previous
/// address), comes here and is sent to the security page — which shows no secret (F4).
async fn to_security<P: Place>(inertia: Inertia) -> Response {
    inertia.redirect(P::PAGE)
}

async fn cancel_setup<P: Place>(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let actor = admitted::<P>(&ctx, &principal).await?;
    flow::cancel(&ctx, &session, &actor).await?;
    let said = msg!("admin-two-step-setup-cancelled");
    done(&inertia, &session, said, P::PAGE).await
}

async fn recovery_codes<P: Place>(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let actor = admitted::<P>(&ctx, &principal).await?;
    let input: PasswordInput = input.parse()?;
    let codes =
        flow::replace_recovery_codes(&ctx, &session, &actor, &input.password, input.otp()).await?;
    security::<P>(&ctx, &principal, &session, inertia, None, Some(&codes)).await
}

async fn remove<P: Place>(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let actor = admitted::<P>(&ctx, &principal).await?;
    let input: PasswordInput = input.parse()?;
    flow::remove(&ctx, &session, &actor, &input.password, input.otp()).await?;
    done(&inertia, &session, msg!("admin-two-step-off"), P::PAGE).await
}

/// `{ session, password, otp? }`: the key of one of the account's other sessions, or
/// [`EVERYWHERE`].
#[derive(Debug, Deserialize)]
struct EndInput {
    #[serde(default)]
    session: String,
    #[serde(flatten)]
    proof: PasswordInput,
}

/// Every session of the account but the one of the request.
const EVERYWHERE: &str = "all";

async fn end_sessions<P: Place>(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let actor = admitted::<P>(&ctx, &principal).await?;
    let EndInput {
        session: which,
        proof,
    } = input.parse()?;
    if which.is_empty() {
        return Err(Error::invalid("session", crate::support::required()).into());
    }
    let one = (which != EVERYWHERE).then_some(which.as_str());
    governance::own_sessions::end(&ctx, &session, &actor, one, &proof.password, proof.otp())
        .await?;
    let said = if one.is_some() {
        msg!("admin-own-session-ended")
    } else {
        msg!("admin-own-sessions-ended")
    };
    done(&inertia, &session, said, P::PAGE).await
}

/// Withdraw every link to a preview that the account made. That only takes access away, so it asks
/// for no password: whoever finds a link they do not know can end it at once.
async fn withdraw_links<P: Place>(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    withdraw::<P>(&ctx, &principal, &inertia, &session, None).await
}

async fn withdraw_link<P: Place>(
    State(ctx): State<AppContext>,
    Path(link): Path<String>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let link = parse_id(&link)?;
    withdraw::<P>(&ctx, &principal, &inertia, &session, Some(link)).await
}

async fn withdraw<P: Place>(
    ctx: &AppContext,
    principal: &Principal,
    inertia: &Inertia,
    session: &Session,
    only: Option<Uuid>,
) -> Result<Response, HttpError> {
    let actor = admitted::<P>(ctx, principal).await?;
    let withdrawn = share::withdraw_own(ctx, &actor, only).await?;
    let said = msg!("admin-share-withdrawn", links = withdrawn);
    done(inertia, session, said, P::PAGE).await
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
    let proof =
        governance::two_step::step_up(&ctx, &principal.actor(), Some(&input.password), input.otp())
            .await
            .map_err(|error| match error {
                // Keyed for the dialog that asked, which stays open (`step_up_password`,
                // `step_up_otp`), not for the fields of the page behind it.
                Error::Validation(errors) => {
                    let mut keyed = ValidationErrors::new();
                    keyed.add(governance::STEP_UP_FIELD, governance::step_up_needed());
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
// What an administrator does for another account.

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
    let (account, had) = governance::two_step::reset(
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

/// Make another account the enrolment code its next sign-in asks for, shown in this one response
/// to the administrator, who hands it over: what `corlith user two-step-enrolment-code` does.
pub async fn enrolment_code(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    input: Input,
) -> Result<Response, HttpError> {
    // The answer is the account's form, so it asks for what that asks for.
    crate::support::admin(&principal, governance::USER_ADMINISTER)?;
    principal.require(corlith_auth::TWO_STEP_RESET)?;
    let id = parse_id(&id)?;
    let input: PasswordInput = input.parse()?;
    // The person's page offers it only where a sign-in will ask for one.
    let account = ctx.users.get(id).await?;
    if !account.is_active()
        || ctx.users.two_step_status(id).await?.enrolled()
        || !ctx.users.two_step_required(id).await?
    {
        return Err(Error::invalid("password", msg!("admin-two-step-no-code-needed")).into());
    }
    let (account, code) = governance::two_step::issue_enrolment_code(
        &ctx,
        &principal.actor(),
        id,
        Some(&input.password),
        input.otp(),
    )
    .await?;
    let shown = code.shown();
    Ok(private(
        crate::people::person(&ctx, &principal, sealed(inertia), &account, Some(&shown)).await?,
    ))
}

/// `GET` of the address above, which the browser is left at: the person's form, without the code.
pub async fn to_person(Path(id): Path<String>, inertia: Inertia) -> Result<Response, HttpError> {
    let id = parse_id(&id)?;
    Ok(inertia.redirect(&format!("/admin/people/{id}/edit")))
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
