//! `Admin/Plugins/Site`: what plugins do to the whole site (`corlith_kernel::plugin_visitors`) —
//! what they close, and their short links — and the private links past what is closed. Gated by `plugins.administer`.

use std::collections::BTreeSet;

use axum::extract::State;
use axum::response::Response;

use corlith_core::{Identifier, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::plugin_visitors::{gate, links};
use corlith_kernel::{AppContext, Input, Principal};
use corlith_plugin::visitors::{GateAnswer, GateStay};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::permissions::PLUGIN_ADMINISTER;
use crate::support::{admin, done};

pub const INDEX: &str = "/admin/plugins/site";
pub const LINKS: &str = "/admin/plugins/site/links";
/// Most short links shown.
const SHOWN: u64 = 500;

async fn page(
    ctx: &AppContext,
    inertia: Inertia,
    link: Option<String>,
) -> Result<Response, HttpError> {
    let known: BTreeSet<String> = ctx
        .roles
        .list()
        .await?
        .into_iter()
        .map(|role| role.name.to_string())
        .collect();
    let closed: Vec<Value> = gate::rules(ctx)
        .await?
        .into_iter()
        .map(|(plugin, rule)| {
            json!({
                "plugin": plugin,
                "name": rule.name,
                "scope": {
                    "path": rule.scope.path,
                    "subtype": rule.scope.subtype,
                    "item": rule.scope.item,
                    "from": rule.scope.from,
                    "until": rule.scope.until,
                },
                "except": rule.except.iter().map(|open| json!({
                    "path": open.path,
                    "subtype": open.subtype,
                    "item": open.item,
                })).collect::<Vec<_>>(),
                "roles": rule.roles,
                "kept_out": rule.kept_out,
                // Mistyped, renamed or removed: they let nobody in and keep nobody out.
                "unknown_roles": rule.kept_out.iter().chain(&rule.roles)
                    .filter(|role| !known.contains(*role)).collect::<BTreeSet<_>>(),
                // Days, or 0 for until the browser closes.
                "stay": rule.password_setting.as_ref().map(|_| match rule.stay {
                    None => gate::DAYS,
                    Some(GateStay::Days(days)) => i64::from(days),
                    Some(GateStay::Browser) => 0,
                }),
                "not_found": rule.answer == GateAnswer::NotFound,
                "password": rule.password_setting.is_some(),
                "private_link": rule.private_link,
            })
        })
        .collect();
    // What these closed stays closed although they do not run, until somebody decides.
    let held: Vec<Value> = ctx
        .plugins
        .manager()
        .list()
        .await?
        .into_iter()
        .filter(|plugin| closed.iter().any(|rule| rule["plugin"] == json!(plugin.id)))
        .filter_map(|plugin| Some(json!({ "plugin": plugin.id, "reason": plugin.held? })))
        .collect();
    let short: Vec<Value> = links::links(ctx, SHOWN)
        .await?
        .into_iter()
        .map(|(plugin, link)| {
            json!({
                "plugin": plugin,
                "path": link.path,
                "target": link.target,
                "status": link.status,
            })
        })
        .collect();
    let props = Props::new()
        .value("closed", closed)
        .value("held", held)
        .value("links", short)
        .value("link", link);
    inertia.render("Admin/Plugins/Site", props).await
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    page(&ctx, inertia, None).await
}

#[derive(Debug, Deserialize)]
struct LinkInput {
    plugin: Identifier,
    rule: String,
    days: i64,
}

/// A new private link, shown in this one response.
pub async fn make_link(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: LinkInput = input.parse()?;
    let link = gate::private_link(&ctx, &input.plugin, &input.rule, input.days).await?;
    page(&ctx, inertia, Some(link)).await
}

#[derive(Debug, Deserialize)]
struct RuleInput {
    plugin: Identifier,
    rule: String,
}

pub async fn end_links(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: RuleInput = input.parse()?;
    gate::end_links(&ctx, &input.plugin, &input.rule).await?;
    done(
        &inertia,
        &session,
        msg!("admin-plugin-site-links-ended"),
        INDEX,
    )
    .await
}
