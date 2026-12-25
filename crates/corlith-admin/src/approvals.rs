//! `Admin/Approvals/Index` and `Admin/Approvals/Show`: what API tokens asked a person for
//! (ARCHITECTURE "The approval inbox and undo") — list, look, approve, refuse, and whether the
//! site takes requests at all. Who may do what is decided by `corlith_kernel::governance::approvals`:
//! it shows what was asked only to whoever could make the call, and runs an approved call as the
//! person who approves it. What the site says of a request is sent apart from the asker's words;
//! both are shown as text. Every response of these routes is `no-store`.

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::{Error, msg};
use corlith_http::session::{self, Session};
use corlith_http::{Flash, HttpError, Inertia, Props};
use corlith_kernel::governance::approval_notices;
use corlith_kernel::governance::approvals::{self, APPROVALS_DECIDE, ASKABLE, Shown};
use corlith_kernel::tools::Invoker;
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::permissions::ADMIN_ACCESS;
use crate::support::{Params, done, parse_id, text};

/// The list's path.
pub const INDEX: &str = "/admin/approvals";
pub const ENABLE: &str = "/admin/approvals/enable";
pub const DISABLE: &str = "/admin/approvals/disable";
/// Where an account says whether it wants mail about requests.
pub const NOTICES: &str = "/admin/approvals/notices";
pub const REQUEST: &str = "/admin/approvals/{id}";
pub const APPROVE: &str = "/admin/approvals/{id}/approve";
pub const REFUSE: &str = "/admin/approvals/{id}/refuse";

fn allowed(principal: &Principal) -> Result<(), HttpError> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(APPROVALS_DECIDE)?;
    Ok(())
}

fn row(shown: &Shown) -> Value {
    let request = &shown.request;
    json!({
        "id": request.id,
        "tool": request.tool,
        "state": request.state.as_str(),
        "account": shown.account,
        "agent": shown.agent,
        "created_at": request.created_at,
        "expires_at": request.expires_at,
        "ended_at": request.ended_at,
        "decided_by": shown.decided_by,
    })
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    let all = text(&params, "all") == "1";
    let requests = approvals::list(&ctx, &principal.actor(), all).await?;
    inertia
        .render(
            "Admin/Approvals/Index",
            Props::new()
                .value("requests", requests.iter().map(row).collect::<Vec<_>>())
                .value("all", all)
                .value("enabled", approvals::enabled(&ctx).await?)
                .value("can_enable", principal.is_admin)
                .value("tools", ASKABLE)
                .value("mail_me", approval_notices::wanted(&ctx, account).await?),
        )
        .await
}

/// `{ wanted }`: whether one's own account is mailed about new requests.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoticesInput {
    wanted: bool,
}

pub async fn notices(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    let chosen: NoticesInput = input.parse()?;
    approval_notices::choose(&ctx, account, chosen.wanted).await?;
    let said = if chosen.wanted {
        msg!("admin-approvals-mail-on")
    } else {
        msg!("admin-approvals-mail-off")
    };
    done(&inertia, &session, said, INDEX).await
}

pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let viewer = Invoker::signed_in(&principal);
    let shown = approvals::show(&ctx, &viewer, parse_id(&id)?).await?;
    let request = &shown.request;
    inertia
        .encrypt_history(true)
        .render(
            "Admin/Approvals/Show",
            Props::new()
                .value("request", row(&shown))
                .value("readable", shown.readable)
                .value("input", &request.input)
                .value("reason", &request.reason)
                .value("about", &shown.site)
                .value("refused_now", &shown.site_refuses)
                .value("changed", shown.changed)
                .value("plan", shown.plan())
                .value("note", &request.note),
        )
        .await
}

fn page(id: uuid::Uuid) -> String {
    format!("{INDEX}/{id}")
}

/// `{ plan }`: the digest of the plan the page showed.
#[derive(Debug, Deserialize)]
struct ApproveInput {
    #[serde(default)]
    plan: String,
}

pub async fn approve(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let input: ApproveInput = input.parse()?;
    let id = parse_id(&id)?;
    let approver = Invoker::signed_in(&principal);
    match approvals::approve(&ctx, &approver, id, &input.plan).await {
        Ok(decided) => {
            done(
                &inertia,
                &session,
                msg!("admin-approvals-ran", tool = decided.tool),
                &page(id),
            )
            .await
        }
        // The plan is another now, or somebody was faster: the page says how it stands.
        Err(Error::Conflict(message)) => {
            session::flash(&session, Flash::error(message)).await?;
            Ok(inertia.redirect(&page(id)))
        }
        Err(error) => Err(error.into()),
    }
}

/// `{ note? }`: for whoever asked.
#[derive(Debug, Deserialize)]
struct RefuseInput {
    #[serde(default)]
    note: Option<String>,
}

pub async fn refuse(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let input: RefuseInput = input.parse()?;
    let id = parse_id(&id)?;
    match approvals::refuse(&ctx, &principal.actor(), id, input.note.as_deref()).await {
        Ok(_) => done(&inertia, &session, msg!("admin-approvals-refused"), INDEX).await,
        Err(Error::Conflict(message)) => {
            session::flash(&session, Flash::error(message)).await?;
            Ok(inertia.redirect(&page(id)))
        }
        Err(error) => Err(error.into()),
    }
}

pub async fn enable(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    approvals::enable(&ctx, &principal.actor()).await?;
    done(&inertia, &session, msg!("admin-approvals-enabled"), INDEX).await
}

pub async fn disable(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    approvals::disable(&ctx, &principal.actor()).await?;
    done(&inertia, &session, msg!("admin-approvals-disabled"), INDEX).await
}
