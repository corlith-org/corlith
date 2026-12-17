//! `Admin/Audit/Index`: the audit log of authority changes (accounts, credentials, roles,
//! grants, configuration imports, plugin trust and consent, content structure), newest first,
//! with the result of verifying its hash chain (`chain`), filtered by action family, source and a
//! search in the actor's name or the target. Gated by the restricted `audit.view`; the
//! summaries of address and redirect records are shown only to those who administer addresses
//! or redirects.

use axum::extract::{Query, State};
use axum::response::Response;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance::{self, AuditQuery, Source};
use corlith_kernel::{AppContext, Principal};
use serde_json::json;

use crate::permissions::AUDIT_VIEW;
use crate::support::{Params, admin, offset, text};
use crate::view::Paginated;

/// Records per page.
pub const PAGE_SIZE: u64 = 50;
/// The action families offered as a filter.
pub const ACTIONS: [&str; 15] = [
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
];

/// The action families whose records list addresses (evicted, pruned, changed paths), which may
/// name titles hidden from visitors (stale redirects).
const PATH_FAMILIES: [&str; 2] = ["paths.", "redirect."];

/// Hide the summaries of [`PATH_FAMILIES`] records from a reader who administers neither
/// addresses nor redirects (twenty-fifth review R8): who did what, when and to which item is
/// still listed; the paths are not. The chain is verified on the stored records.
fn redact_paths(principal: &Principal, entries: &mut [governance::AuditEntry]) {
    if principal.can(corlith_kernel::paths::PATHS_ADMINISTER)
        || principal.can(corlith_kernel::paths::REDIRECTS_ADMINISTER)
    {
        return;
    }
    for entry in entries {
        if PATH_FAMILIES
            .iter()
            .any(|family| entry.action.starts_with(family))
        {
            entry.summary = json!({ "redacted": true });
        }
    }
}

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
    let page = governance::audit_log(
        &ctx,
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
    let mut entries = page.entries;
    redact_paths(&principal, &mut entries);
    let entries = Paginated::new(entries, page.total, PAGE_SIZE, offset);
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
