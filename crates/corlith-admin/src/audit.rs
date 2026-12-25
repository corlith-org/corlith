//! `Admin/Audit/Index`: the audit log of authority changes (accounts, credentials, roles,
//! grants, configuration imports, plugin trust and consent, content structure), newest first,
//! with the result of verifying its hash chain (`chain`), filtered by action family, source and a
//! search in the actor's name or the target. Gated by the restricted `audit.view`; what of each
//! record the reader may see is decided by the kernel (`governance::audit_log_for`), by each
//! action's readers in `governance::actions`: the targets and summaries of address, redirect and
//! menu records only for those who administer them, a record of an unknown action only for those
//! who administer addresses, and a hidden one marked `redacted`. This
//! page is the only door that shows audit records to a person; the command line verifies the
//! chain only (`corlith audit verify`), and no export or web API serves the records.
//! `Admin/Audit/Show` is one record, with what undoing it would change
//! (`corlith_kernel::governance::undo`).

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::{Error, msg};
use corlith_http::session::{self, Session};
use corlith_http::{Flash, HttpError, Inertia, Props};
use corlith_kernel::governance::{self, AuditQuery, Source, undo};
use corlith_kernel::tools::Invoker;
use corlith_kernel::{AppContext, Principal};
use serde_json::json;

use crate::permissions::AUDIT_VIEW;
use crate::support::{Params, admin, done, offset, parse_id, text};
use crate::view::Paginated;

/// Records per page.
pub const PAGE_SIZE: u64 = 50;
/// The action families offered as a filter.
pub const ACTIONS: [&str; 19] = [
    "user.",
    "role.",
    "config.",
    "plugin.",
    "subtype.",
    "job.",
    "cache.",
    "mail.",
    "text.",
    "paths.",
    "redirect.",
    "menu.",
    "media.",
    "display.",
    "listing.",
    "agent.",
    "approval.",
    "site_assistant.",
    "audit.",
];

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, AUDIT_VIEW)?;
    let action = text(&params, "action");
    let source = text(&params, "source");
    let q = text(&params, "q");
    let offset = offset(&params);
    let page = governance::audit_log_for(
        &ctx,
        &principal,
        &AuditQuery {
            action: ACTIONS
                .iter()
                .find(|family| **family == action)
                .map(|family| (*family).to_owned()),
            source: Source::ALL
                .into_iter()
                .find(|known| known.as_str() == source),
            search: Some(q.clone()),
            limit: PAGE_SIZE,
            offset,
        },
    )
    .await?;
    let entries = Paginated::new(page.entries, page.total, PAGE_SIZE, offset);
    let chain = governance::verify_audit_chain(&ctx).await?;
    inertia
        .render(
            "Admin/Audit/Index",
            Props::new()
                .value("entries", entries)
                .value(
                    "filters",
                    json!({ "action": action, "source": source, "q": q }),
                )
                .value("actions", ACTIONS)
                .value("sources", Source::ALL.map(Source::as_str))
                .value("chain", chain),
        )
        .await
}

/// One record's path.
pub const RECORD: &str = "/admin/audit/{id}";
pub const UNDO: &str = "/admin/audit/{id}/undo";

/// `Admin/Audit/Show`: one record, and what undoing it would change, or why it cannot be undone.
pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, AUDIT_VIEW)?;
    let reader = Invoker::signed_in(&principal);
    let found = undo::look(&ctx, &reader, parse_id(&id)?).await?;
    let ready = found.ready();
    inertia
        .render(
            "Admin/Audit/Show",
            Props::new().value("record", &found.record).value(
                "undo",
                json!({
                    "possible": found.possible,
                    "ready": ready,
                    "problem": found.problem.as_ref().map(corlith_core::Text::current),
                    "now": found.now,
                    "then": found.then,
                    "translations": found.translations,
                    "left": found.left,
                }),
            ),
        )
        .await
}

/// Undo the record: the gate asks for the step-up and for the change's own permission.
pub async fn undo(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, AUDIT_VIEW)?;
    let id = parse_id(&id)?;
    let page = format!("/admin/audit/{id}");
    match undo::undo(&ctx, &Invoker::signed_in(&principal), id).await {
        Ok(undone) if !undone.left.is_empty() => {
            let left = undone.left.join(" ");
            let said = msg!("admin-audit-undone-partly", left = left);
            done(&inertia, &session, said, &page).await
        }
        Ok(_) => done(&inertia, &session, msg!("admin-audit-undone"), &page).await,
        // Something is in the way since the page was shown: it says what.
        Err(Error::Conflict(message)) => {
            session::flash(&session, Flash::error(message)).await?;
            Ok(inertia.redirect(&page))
        }
        Err(error) => Err(error.into()),
    }
}
