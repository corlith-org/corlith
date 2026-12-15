//! `Admin/Events/Index` and `Admin/Events/Show`: the operational events (warnings, errors,
//! failed jobs and mail, plugin faults, throttled sign-ins), newest first, filtered by
//! severity, source, time and text, gated by the restricted `events.view`. Authority changes
//! are the audit log's (`Admin/Audit/Index`), which the pages link to; nothing of it is copied
//! here. Every stored string is untrusted text, rendered as text.

use axum::extract::{Path, Query, State};
use axum::response::Response;
use chrono::{Duration, Utc};
use corlith_core::Error;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::events::{EVENTS_VIEW, EventQuery, Severity};
use corlith_kernel::{AppContext, Principal};
use serde_json::json;

use crate::support::{Params, admin, offset, parse_id, text};
use crate::view::Paginated;

/// The events page.
pub const INDEX: &str = "/admin/events";
/// Records per page.
pub const PAGE_SIZE: u64 = 50;
/// The time ranges offered (`since`), as hours.
pub const RANGES: [(&str, i64); 4] = [("1h", 1), ("24h", 24), ("7d", 24 * 7), ("30d", 24 * 30)];

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, EVENTS_VIEW)?;
    let severity = Severity::parse(&text(&params, "severity"));
    let sources = ctx.events.sources().await?;
    let source = text(&params, "source");
    let source = sources.iter().find(|known| **known == source).cloned();
    let range = text(&params, "since");
    let since = RANGES
        .iter()
        .find(|(name, _)| *name == range)
        .map(|(_, hours)| Utc::now() - Duration::hours(*hours));
    let q: String = text(&params, "q").chars().take(100).collect();
    let offset = offset(&params);
    let page = ctx
        .events
        .list(&EventQuery {
            severity,
            source: source.clone(),
            since,
            until: None,
            text: Some(q.clone()),
            limit: PAGE_SIZE,
            offset,
        })
        .await?;
    let events = Paginated::new(page.items, page.total, PAGE_SIZE, offset);
    inertia
        .render(
            "Admin/Events/Index",
            Props::new()
                .value("events", events)
                .value(
                    "filters",
                    json!({
                        "severity": severity.map(Severity::as_str).unwrap_or_default(),
                        "source": source.unwrap_or_default(),
                        "since": if since.is_some() { range } else { String::new() },
                        "q": q,
                    }),
                )
                .value("severities", Severity::ALL.map(Severity::as_str).to_vec())
                .value("sources", sources)
                .value(
                    "ranges",
                    RANGES.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
                )
                .value("audit_url", "/admin/audit"),
        )
        .await
}

pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, EVENTS_VIEW)?;
    let id = parse_id(&id)?;
    let event = ctx
        .events
        .get(id)
        .await?
        .ok_or_else(|| Error::not_found("event"))?;
    inertia
        .render(
            "Admin/Events/Show",
            Props::new()
                .value("event", event)
                .value("audit_url", "/admin/audit"),
        )
        .await
}
