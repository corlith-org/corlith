//! A private file for one person (`file-grant`): an address that works for the account or guest
//! it was made for, until its end, for so many downloads.
//!
//! The address carries nothing but the sealed id of the grant. Everything else is looked up each
//! time it is used: that the grant was not revoked, that the package that made it runs and still
//! has the file, who is asking, and how many downloads are left. The address alone is worth
//! nothing to somebody else.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::header::{ACCEPT_RANGES, CONTENT_DISPOSITION};
use axum::http::{HeaderMap, HeaderValue, Method, Response};
use chrono::{SecondsFormat, TimeDelta};
use corlith_core::{Error, Identifier, Result};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_http::HttpError;
use corlith_media::Visibility;
use corlith_plugin::services::ServiceError;
use corlith_plugin::visitors::{Batch, FileGrant, FileLink, FileServed, Holder};
use corlith_plugin::{Capability, MediaReach, ServiceResult};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use uuid::Uuid;

use super::schema::GRANTS;
use super::{Keys, after, guests, here};
use crate::context::AppContext;

/// Below the library's own address, which no page of the site can have.
pub(crate) const ROUTE: &str = "/files/granted/{token}";
const PREFIX: &str = "/files/granted/";
const PURPOSE: &str = "corlith-plugin-file-grant-v1";
const SERVED: &str = "file.served";

pub(super) async fn grant(
    ctx: &AppContext,
    plugin: &Identifier,
    grant: &FileGrant,
) -> ServiceResult<FileLink> {
    let unknown = || ServiceError::not_found("no private file of this package");
    let file = Uuid::parse_str(&grant.media).map_err(|_| unknown())?;
    let known = crate::plugin_media::get(ctx, plugin, &grant.media, MediaReach::Seen)
        .await?
        .ok_or_else(unknown)?;
    if !known.private {
        return Err(unknown());
    }
    let (kind, holder) = match &grant.holder {
        Holder::Account { id } => ("account", id),
        Holder::Guest { id } => ("guest", id),
    };
    let holder = Uuid::parse_str(holder)
        .map_err(|_| ServiceError::invalid("whom the file is for is no id of the host's"))?;
    let until = chrono::DateTime::parse_from_rfc3339(&grant.until)
        .map_err(|_| ServiceError::invalid("the end is no time"))?
        .with_timezone(&chrono::Utc);
    let id = Uuid::new_v4();
    ctx.db
        .execute(
            &Query::insert()
                .into_table(GRANTS)
                .columns(["id", "plugin", "file_id", "holder", "downloads", "until"])
                .values([
                    id.into(),
                    plugin.as_str().into(),
                    file.into(),
                    format!("{kind}:{holder}").into(),
                    i64::from(grant.downloads).into(),
                    Timestamp::saturating(until).into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await?;
    let token = Keys::of(ctx).await?.seal(PURPOSE, "", &id)?;
    Ok(FileLink {
        id: id.to_string(),
        address: format!("{PREFIX}{token}"),
    })
}

pub(super) async fn revoke(ctx: &AppContext, plugin: &Identifier, id: &str) -> ServiceResult<bool> {
    let Ok(id) = Uuid::parse_str(id) else {
        return Ok(false);
    };
    let gone = ctx
        .db
        .execute(
            &Query::delete()
                .from_table(GRANTS)
                .and_where(Expr::col("id").eq(id))
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await?;
    Ok(gone > 0)
}

pub(crate) async fn serve(
    State(ctx): State<AppContext>,
    principal: crate::principal::Principal,
    Path(token): Path<String>,
    method: Method,
) -> std::result::Result<Response<Body>, HttpError> {
    Ok(send(&ctx, principal.user_id(), &token, &method).await?)
}

/// Every refusal is the same "not found", but for a visitor who is not signed in and would have
/// to be: they are asked to.
async fn send(
    ctx: &AppContext,
    account: Option<Uuid>,
    token: &str,
    method: &Method,
) -> Result<Response<Body>> {
    let missing = || Error::not_found("file");
    let id: Uuid = Keys::of(ctx)
        .await?
        .open(PURPOSE, "", token)
        .ok_or_else(missing)?;
    let row: Option<(String, Uuid, String)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(["plugin", "file_id", "holder"])
                .from(GRANTS)
                .and_where(Expr::col("id").eq(id))
                .and_where(Expr::col("downloads").gt(0_i64))
                .and_where(Expr::col("until").gt(after(ctx, TimeDelta::zero())))
                .to_owned(),
        )
        .await?;
    let (plugin, file, holder) = row.ok_or_else(missing)?;
    let plugin = Identifier::new(plugin)?;
    let manifest = ctx
        .plugins
        .manager()
        .running_manifest(&plugin)
        .filter(|manifest| manifest.capabilities.contains(&Capability::FilesGrant))
        .ok_or_else(missing)?;
    let theirs = match holder.split_once(':') {
        Some(("account", wanted)) => match account {
            Some(account) => account.to_string() == wanted,
            None => return Err(Error::Unauthenticated),
        },
        Some(("guest", wanted)) => {
            let whose = manifest.guest_scope.as_ref().unwrap_or(&plugin);
            let visit = here();
            guests::current(ctx, &visit, whose)
                .await?
                .is_some_and(|guest| guest.to_string() == wanted)
        }
        _ => false,
    };
    if !theirs {
        return Err(missing());
    }
    // Still the package's own, and still private.
    let own = crate::plugin_media::get(ctx, &plugin, &file.to_string(), MediaReach::Seen)
        .await
        .map_err(Error::from)?;
    if !own.is_some_and(|item| item.private) {
        return Err(missing());
    }
    let record = ctx.media.files().get(file).await?;
    if record.visibility != Visibility::Private {
        return Err(missing());
    }
    if method == Method::GET {
        // Counted before it is sent, in one step: requests at the same time share what is left.
        let counted = ctx
            .db
            .execute(
                &Query::update()
                    .table(GRANTS)
                    .value("downloads", Expr::col("downloads").sub(1_i64))
                    .and_where(Expr::col("id").eq(id))
                    .and_where(Expr::col("downloads").gt(0_i64))
                    .to_owned(),
            )
            .await?;
        if counted == 0 {
            return Err(missing());
        }
    }
    // No range or condition of the browser's: every download is the whole file and counts.
    let server = &ctx.media.media().server;
    let mut response = server
        .serve_authorized(file, method, &HeaderMap::new())
        .await?;
    let name = corlith_media::filename::content_disposition("attachment", &record.filename);
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_DISPOSITION,
        HeaderValue::from_str(&name).map_err(Error::internal)?,
    );
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("none"));
    if method != Method::GET {
        return Ok(response);
    }
    Ok(told_when_sent(ctx, response, &plugin, id, record.size))
}

/// `response`, with the event `file.served` for `plugin` once its last byte was handed over.
fn told_when_sent(
    ctx: &AppContext,
    response: Response<Body>,
    plugin: &Identifier,
    grant: Uuid,
    size: u64,
) -> Response<Body> {
    let site = ctx.downgrade();
    let plugin = plugin.clone();
    let mut left = Some(size);
    response.map(|body| {
        Body::new(body.map_frame(move |frame| {
            let sent = frame.data_ref().map_or(0, |data| data.len() as u64);
            left = left.map(|left| left.saturating_sub(sent));
            if left == Some(0) {
                left = None;
                let (site, plugin) = (site.clone(), plugin.clone());
                tokio::spawn(async move {
                    if let Some(ctx) = site.upgrade() {
                        served(&ctx, &plugin, grant).await;
                    }
                });
            }
            frame
        }))
    })
}

async fn served(ctx: &AppContext, plugin: &Identifier, grant: Uuid) {
    let batch = Batch {
        events: vec![FileServed {
            at: ctx.clock.now().to_rfc3339_opts(SecondsFormat::Secs, true),
            grant: grant.to_string(),
        }],
    };
    match serde_json::to_value(batch) {
        Ok(Value::Object(mut payload)) => {
            payload.insert("package".to_owned(), json!(plugin));
            ctx.hooks.dispatch(SERVED, &Value::Object(payload)).await;
        }
        Ok(_) => {}
        Err(error) => tracing::error!(%error, "an event could not be written"),
    }
}
