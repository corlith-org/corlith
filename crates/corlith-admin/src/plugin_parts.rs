//! The parts of the administration that packages draw or fill, each asked for by the page that
//! has a place for it once that is shown ([`corlith_kernel::plugin_admin`] decides who gets
//! what). The answers are data: a [`UiDocument`](corlith_plugin::UiDocument), values the editor
//! may take over, lines of text.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_auth::UserQuery;
use corlith_core::{Error, msg};
use corlith_http::session::{self as flash, Flash, Session};
use corlith_http::{HttpError, Inertia};
use corlith_kernel::governance;
use corlith_kernel::language::RequestLanguage;
use corlith_kernel::plugin_admin::{self as parts, Draft};
use corlith_kernel::plugin_outside::connections;
use corlith_kernel::plugin_public::documents::Shown;
use corlith_kernel::plugin_public::secrets::withhold_forms;
use corlith_kernel::plugin_public::with_words;
use corlith_kernel::{AppContext, Input, LargeInput, Principal};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::permissions::{ADMIN_ACCESS, PLUGIN_ADMINISTER, USER_VIEW};
use crate::support::{Params, done, parse_id, parse_name, text};

pub const PANEL: &str = "/admin/plugin-parts/{id}/panels/{name}";
pub const CARD: &str = "/admin/plugin-parts/{id}/cards/{name}";
pub const COLUMN: &str = "/admin/plugin-parts/{id}/columns/{name}";
pub const ACTION: &str = "/admin/plugin-parts/{id}/actions/{name}";

pub const CONNECTION: &str = "/admin/plugins/{id}/connections/{name}";
pub const ACCOUNTS: &str = "/admin/plugin-parts/accounts";
/// Accounts found at most by one search.
const ACCOUNTS_FOUND: i64 = 20;

type Answer = Result<Json<Value>, HttpError>;

/// The items of a list a column or an action is about.
#[derive(Debug, Deserialize)]
struct Chosen {
    entity_type: String,
    ids: Vec<Uuid>,
}

pub async fn panel(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((id, name)): Path<(String, String)>,
    input: LargeInput,
) -> Answer {
    let draft: Draft = input.parse()?;
    let id = parse_name(&id)?;
    let answer = parts::draw_panel(&ctx, &principal, &id, &name, draft).await?;
    let mut document = serde_json::to_value(&answer.document).map_err(Error::internal)?;
    withhold_forms(&id, &mut document, Shown::InAdministration)?;
    Ok(Json(
        json!({ "document": with_words(document), "proposals": answer.proposals }),
    ))
}

pub async fn card(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((id, name)): Path<(String, String)>,
    language: RequestLanguage,
) -> Answer {
    let id = parse_name(&id)?;
    let document = parts::draw_card(&ctx, &principal, &id, &name, &language.code).await?;
    let mut document = serde_json::to_value(document).map_err(Error::internal)?;
    withhold_forms(&id, &mut document, Shown::InAdministration)?;
    Ok(Json(json!({ "document": with_words(document) })))
}

pub async fn column(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((id, name)): Path<(String, String)>,
    language: RequestLanguage,
    input: Input,
) -> Answer {
    let chosen: Chosen = input.parse()?;
    let (id, entity_type) = (parse_name(&id)?, parse_name(&chosen.entity_type)?);
    let (ids, code) = (&chosen.ids, &language.code);
    let answer = parts::list_column(&ctx, &principal, &id, &name, &entity_type, ids, code).await?;
    Ok(Json(json!({ "cells": answer.cells })))
}

pub async fn action(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((id, name)): Path<(String, String)>,
    input: Input,
) -> Answer {
    let chosen: Chosen = input.parse()?;
    let (id, entity_type) = (parse_name(&id)?, parse_name(&chosen.entity_type)?);
    let answer =
        parts::list_action(&ctx, &principal, &id, &name, &entity_type, &chosen.ids).await?;
    Ok(Json(json!({
        "done": answer.done,
        "failed": answer.failed,
        "message": answer.message,
    })))
}

/// Accounts for a package's `account` setting: `?q=` finds, `?id=` names one. For whoever may
/// change the settings and list the accounts.
pub async fn accounts(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
) -> Answer {
    principal.require(ADMIN_ACCESS)?;
    principal.require(PLUGIN_ADMINISTER)?;
    principal.require(USER_VIEW)?;
    let (id, search) = (text(&params, "id"), text(&params, "q"));
    let found = if !id.is_empty() {
        match ctx.users.get(parse_id(&id)?).await {
            Ok(user) => vec![user],
            Err(Error::NotFound(_)) => Vec::new(),
            Err(error) => return Err(error.into()),
        }
    } else if search.is_empty() {
        Vec::new()
    } else {
        let query = UserQuery {
            search: Some(search),
            limit: ACCOUNTS_FOUND,
            ..UserQuery::default()
        };
        ctx.users.list(&query).await?.users
    };
    let items: Vec<Value> = found
        .iter()
        .map(|user| json!({ "id": user.id, "name": user.username }))
        .collect();
    Ok(Json(json!({ "items": items })))
}

/// `{ format, password }`: the text format of what a package writes (empty: the default).
#[derive(Debug, Deserialize)]
struct TextFormatInput {
    #[serde(default)]
    format: String,
    #[serde(default)]
    password: String,
}

pub async fn save_text_format(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(PLUGIN_ADMINISTER)?;
    let input: TextFormatInput = input.parse()?;
    let id = parse_name(&id)?;
    let format = Some(input.format.trim()).filter(|format| !format.is_empty());
    let (actor, password) = (principal.actor(), Some(input.password.as_str()));
    governance::plugins::save_text_format(&ctx, &actor, password, &id, format).await?;
    let message = msg!("admin-plugins-settings-saved", id = id.as_str());
    done(&inertia, &session, message, &format!("/admin/plugins/{id}")).await
}

/// Send the administrator to the provider of a connection, to sign the site in there.
pub async fn connect(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((id, name)): Path<(String, String)>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let id = parse_name(&id)?;
    let provider = connections::begin(&ctx, &principal, &id, &name).await?;
    Ok(inertia.location(&provider))
}

/// Where the provider sends them back to. What went wrong is said on the plugins page: this
/// address is good for one visit, and there is nothing to show at it.
pub async fn connected(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let (state, code) = (text(&params, "state"), text(&params, "code"));
    let mut back = "/admin/plugins".to_owned();
    let said = match connections::finish(&ctx, &principal, &state, &code).await {
        Ok((id, _)) => {
            back = format!("/admin/plugins/{id}");
            Flash::success(msg!("admin-plugins-settings-saved", id = id.as_str()))
        }
        Err(error @ (Error::Unauthenticated | Error::AccessDenied(_))) => return Err(error.into()),
        Err(error) => {
            tracing::warn!(%error, "signing in at a package's provider failed");
            Flash::error(msg!("admin-parts-connection-failed"))
        }
    };
    flash::flash(&session, said).await?;
    Ok(inertia.redirect(&back))
}

pub async fn disconnect(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((id, name)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let id = parse_name(&id)?;
    connections::disconnect(&ctx, &principal, &id, &name).await?;
    let message = msg!("admin-plugins-settings-saved", id = id.as_str());
    done(&inertia, &session, message, &format!("/admin/plugins/{id}")).await
}
