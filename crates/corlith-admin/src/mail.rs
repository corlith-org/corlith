//! `Admin/Mail/Index`: how mail is sent (transport status, never credentials), the mail
//! queue's counts with a link to the jobs page, and the suppression list with add and
//! remove, which are audited (`mail.suppress`, `mail.unsuppress`), and the addresses packages may
//! send from beside the site's own (`mail.sender.add`, `mail.sender.remove`; the link in the
//! message to such an address confirms it, [`corlith_kernel::plugin_outside::senders`]). Gated by the restricted
//! `mail.administer`.

use axum::extract::{Query, State};
use axum::response::Response;
use corlith_core::msg;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance::{
    self, MAIL_SENDER_ADD, MAIL_SENDER_REMOVE, MAIL_SUPPRESS, MAIL_UNSUPPRESS,
};
use corlith_kernel::jobs::{JobFilter, JobState};
use corlith_kernel::plugin_outside::senders;
use corlith_kernel::{AppContext, Input, Principal};
use corlith_mail::SuppressionReason;
use serde::Deserialize;
use serde_json::json;

use crate::permissions::MAIL_ADMINISTER;
use crate::support::{Params, admin, done, offset};

const INDEX: &str = "/admin/mail";
/// Suppressed addresses listed per page.
pub const PAGE_SIZE: u32 = 100;

/// The jobs of the mail queue in `state`.
async fn queued(ctx: &AppContext, state: JobState) -> corlith_core::Result<u64> {
    ctx.jobs
        .matching(&JobFilter {
            state: Some(state),
            queue: Some(corlith_mail::QUEUE.to_owned()),
            ..JobFilter::default()
        })
        .await
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, MAIL_ADMINISTER)?;
    let offset = offset(&params);
    let mail = &ctx.mail;
    let settings = mail.settings();
    let smtp = mail.transport_kind() == "smtp";
    // One more than a page, to know whether there is a next one.
    let mut suppressions = mail
        .mailer()
        .suppressions(PAGE_SIZE + 1, u32::try_from(offset).unwrap_or(u32::MAX))
        .await?;
    let more = suppressions.len() > PAGE_SIZE as usize;
    suppressions.truncate(PAGE_SIZE as usize);
    inertia
        .render(
            "Admin/Mail/Index",
            Props::new()
                .value(
                    "transport",
                    json!({
                        "kind": mail.transport_kind(),
                        "configured": mail.is_configured(),
                        "host": smtp.then(|| settings.host.clone()),
                        "port": smtp.then(|| settings.port()),
                        "tls": smtp.then_some(settings.tls),
                        "from": settings.from,
                    }),
                )
                .value(
                    "accounts",
                    json!({
                        "registration": mail.registration_open(),
                        "password_reset": mail.password_reset_enabled(),
                    }),
                )
                .value(
                    "queue",
                    json!({
                        "queue": corlith_mail::QUEUE,
                        "pending": queued(&ctx, JobState::Pending).await?,
                        "running": queued(&ctx, JobState::Running).await?,
                        "dead": queued(&ctx, JobState::Dead).await?,
                    }),
                )
                .value("senders", senders::list(&ctx).await?)
                .value("suppressions", suppressions)
                .value(
                    "paging",
                    json!({ "offset": offset, "page_size": PAGE_SIZE, "more": more }),
                ),
        )
        .await
}

/// `{ email }`.
#[derive(Debug, Deserialize)]
pub struct AddressInput {
    #[serde(default)]
    email: String,
}

pub async fn suppress(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, MAIL_ADMINISTER)?;
    let input: AddressInput = input.parse()?;
    let address = input.email.trim().to_owned();
    // A malformed address is a form error, not an audited operation.
    corlith_mail::Mailbox::parse(&address)?;
    governance::run_mail_action(
        &ctx,
        &principal.actor(),
        MAIL_SUPPRESS,
        &address,
        json!({ "reason": SuppressionReason::Manual.as_str() }),
        || {
            ctx.mail
                .mailer()
                .suppress(&address, SuppressionReason::Manual)
        },
        |()| json!({}),
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-mail-suppressed-notice", address = address),
        INDEX,
    )
    .await
}

pub async fn unsuppress(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, MAIL_ADMINISTER)?;
    let input: AddressInput = input.parse()?;
    let address = input.email.trim().to_owned();
    corlith_mail::Mailbox::parse(&address)?;
    let removed = governance::run_mail_action(
        &ctx,
        &principal.actor(),
        MAIL_UNSUPPRESS,
        &address,
        json!({}),
        || ctx.mail.mailer().unsuppress(&address),
        |removed| json!({ "was_suppressed": removed }),
    )
    .await?;
    let message = if removed {
        msg!("admin-mail-allowed", address = address)
    } else {
        msg!("admin-mail-not-suppressed", address = address)
    };
    done(&inertia, &session, message, INDEX).await
}

/// `{ sender }`.
#[derive(Debug, Deserialize)]
pub struct SenderInput {
    #[serde(default)]
    sender: String,
}

/// The address of `input` as it is listed and audited.
fn sender(input: &SenderInput) -> corlith_core::Result<String> {
    senders::listed(&input.sender).map(|mailbox| mailbox.address().to_owned())
}

pub async fn add_sender(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, MAIL_ADMINISTER)?;
    // A malformed address is a form error, not an audited operation.
    let address = sender(&input.parse()?)?;
    governance::run_mail_action(
        &ctx,
        &principal.actor(),
        MAIL_SENDER_ADD,
        &address,
        json!({}),
        || senders::add(&ctx, &address),
        |()| json!({}),
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-mail-sender-asked", address = address),
        INDEX,
    )
    .await
}

pub async fn remove_sender(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, MAIL_ADMINISTER)?;
    let address = sender(&input.parse()?)?;
    governance::run_mail_action(
        &ctx,
        &principal.actor(),
        MAIL_SENDER_REMOVE,
        &address,
        json!({}),
        || senders::remove(&ctx, &address),
        |removed| json!({ "was_listed": removed }),
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-mail-sender-removed", address = address),
        INDEX,
    )
    .await
}
