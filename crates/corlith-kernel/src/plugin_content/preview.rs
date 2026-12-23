//! Links that show one item's latest version to whoever has them (`preview-link`).
//!
//! * **The address** names the link and carries its end and a signature by a key of this
//!   site's; the link is also a row here, so it can be withdrawn. A forged, moved, expired,
//!   withdrawn or uninstalled package's link is the same "not found".
//! * **What it shows** is decided anew each time: the item's latest version (the pending one,
//!   or one never published) in its full presentation, as a visitor who is not signed in would
//!   see its fields. Other items it refers to appear only if that visitor may view them.
//! * **Its private pictures** are served below the same signed address and end with it; their
//!   ordinary addresses are not handed out.

use chrono::{DateTime, TimeDelta, Utc};
use corlith_auth::SealingKey;
use corlith_core::{Error, Identifier, Result};
use corlith_db::Timestamp;
use corlith_db::schema::{Column, Index, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{Entity, Subtype};
use corlith_media::{Signature, UrlSigner, Visibility};
use corlith_plugin::content::{MAX_PREVIEW_DAYS, PreviewLink};
use corlith_plugin::services::ServiceError;
use corlith_plugin::{Capability, ServiceResult};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{dates, item_id, no_item, stored};
use crate::context::AppContext;
use crate::governance::{Actor, Target, actions};
use crate::presented::Presented;

pub(crate) const PREVIEWS: &str = "plugin_content_previews";
/// Where the pages are: `<PREFIX>/<link>`, and `<PREFIX>/<link>/files/<file>`.
pub const PREFIX: &str = "/shared-preview";
const PURPOSE: &str = "shared-preview";
const KEY_NAMESPACE: &str = "shared_preview";
const KEY_NAME: &str = "key";
/// Links one package has at a time.
const MAX_LINKS: i64 = 1_000;

pub(crate) const TABLE: Table = Table::new(PREVIEWS)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("plugin", Type::Text { max: Some(64) }),
        Column::new("item", Type::Uuid),
        Column::new("until", Type::Timestamp),
    ])
    .primary_key(&["id"]);

pub(crate) const BY_PLUGIN: Index =
    Index::new("plugin_content_previews_idx", PREVIEWS, &["plugin"]);

async fn signer(ctx: &AppContext) -> Result<UrlSigner> {
    let key = crate::governance::site_key(
        ctx,
        KEY_NAMESPACE,
        KEY_NAME,
        SealingKey::from_hex,
        SealingKey::generate,
        SealingKey::to_hex,
    )
    .await?;
    let days = u64::try_from(MAX_PREVIEW_DAYS + 1).unwrap_or(1);
    let lifetime = std::time::Duration::from_secs(days * 24 * 60 * 60);
    Ok(UrlSigner::new(key.to_hex().as_bytes())?.with_max_lifetime(lifetime))
}

/// What the signature covers: the link and the item it was made for.
fn resource(link: Uuid, item: Uuid) -> String {
    format!("{link}/{item}")
}

fn unseen() -> Error {
    Error::not_found("page")
}

pub(crate) async fn make(
    ctx: &AppContext,
    plugin: &Identifier,
    entity_type: &Identifier,
    id: &str,
    until: &str,
) -> ServiceResult<PreviewLink> {
    let item = stored(ctx, entity_type, id).await?.ok_or_else(no_item)?;
    let end = dates::moment(until)?;
    let now = ctx.clock.now();
    if end <= now || end > now + TimeDelta::days(MAX_PREVIEW_DAYS) {
        return Err(ServiceError::invalid(
            "the link ends too late, or has ended",
        ));
    }
    prune(ctx).await?;
    let (held,): (i64,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(corlith_db::sea_query::Func::count(Expr::col("id")))
                .from(PREVIEWS)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await?;
    if held >= MAX_LINKS {
        return Err(ServiceError::limit("too many preview links at a time"));
    }
    let link = Uuid::now_v7();
    let signed = signer(ctx)
        .await?
        .sign_at(PURPOSE, &resource(link, item.id), Some(end), now)?;
    ctx.db
        .execute(
            &Query::insert()
                .into_table(PREVIEWS)
                .columns(["id", "plugin", "item", "until"])
                .values([
                    link.into(),
                    plugin.as_str().into(),
                    item.id.into(),
                    Timestamp::from_datetime(end)?.into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await?;
    record(ctx, plugin, item.item_id(), link, "made").await?;
    Ok(PreviewLink {
        id: link.to_string(),
        address: format!("{PREFIX}/{link}?{}", signed.query()),
        until: until.to_owned(),
    })
}

/// In the item's history: that a link was made or ended, never its address.
async fn record(
    ctx: &AppContext,
    plugin: &Identifier,
    item: Uuid,
    link: Uuid,
    what: &str,
) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    lock.record(
        &Actor::plugin(plugin.clone()),
        actions::CONTENT_PREVIEW_LINK,
        Target::of("content", item.to_string()),
        json!({ "link": link, "what": what }),
    )
    .await?;
    lock.release().await
}

pub(crate) async fn withdraw(
    ctx: &AppContext,
    plugin: &Identifier,
    link: &str,
) -> ServiceResult<bool> {
    let Some(link) = item_id(link) else {
        return Ok(false);
    };
    let row: Option<(Uuid,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("item")
                .from(PREVIEWS)
                .and_where(Expr::col("id").eq(link))
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await?;
    let Some((item,)) = row else {
        return Ok(false);
    };
    let gone = ctx
        .db
        .execute(
            &Query::delete()
                .from_table(PREVIEWS)
                .and_where(Expr::col("id").eq(link))
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await?;
    if gone > 0 {
        record(ctx, plugin, item, link, "withdrawn").await?;
    }
    Ok(gone > 0)
}

/// Forget the links that have ended.
pub(crate) async fn prune(ctx: &AppContext) -> Result<u64> {
    let now = Timestamp::saturating(ctx.clock.now());
    ctx.db
        .execute(
            &Query::delete()
                .from_table(PREVIEWS)
                .and_where(Expr::col("until").lte(now))
                .to_owned(),
        )
        .await
}

/// What a link shows.
#[derive(Debug, Clone)]
pub struct Preview {
    pub subtype: Subtype,
    /// The item's latest version as shown; its private files lead below the link's address.
    pub presented: Presented,
    pub until: DateTime<Utc>,
}

/// What the address `<PREFIX>/<link>?<query>` shows now; not found for every address that is
/// not one, or no longer.
pub async fn open(ctx: &AppContext, link: &str, query: &str) -> Result<Preview> {
    let link = item_id(link).ok_or_else(unseen)?;
    let signature = Signature::from_query(query).map_err(|_| unseen())?;
    let row: Option<(String, Uuid, Timestamp)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(["plugin", "item", "until"])
                .from(PREVIEWS)
                .and_where(Expr::col("id").eq(link))
                .to_owned(),
        )
        .await?;
    let (plugin, item, until) = row.ok_or_else(unseen)?;
    let until = until.as_datetime();
    if signature.expires != Some(until.timestamp()) {
        return Err(unseen());
    }
    signer(ctx)
        .await?
        .verify(PURPOSE, &resource(link, item), &signature, ctx.clock.now())
        .map_err(|_| unseen())?;
    // A package that is switched off, or lost the grant, shows nothing any more.
    let plugin = Identifier::new(plugin)?;
    if !dates::runs_with(ctx, &plugin, &[Capability::ContentPreview]).await? {
        return Err(unseen());
    }
    let raw = match ctx.entities.get_raw(item).await {
        Ok(raw) => raw,
        Err(Error::NotFound(_)) => return Err(unseen()),
        Err(error) => return Err(error),
    };
    let (subtype, mut presented) = crate::display::as_preview(Box::pin(present(ctx, &raw))).await?;
    own_addresses(&mut presented, &format!("{PREFIX}/{link}"), &signature);
    Ok(Preview {
        subtype,
        presented,
        until,
    })
}

async fn present(ctx: &AppContext, raw: &Entity) -> Result<(Subtype, Presented)> {
    let subtype = ctx.subtypes.get(&raw.entity_type, &raw.subtype).await?;
    let latest = ctx.entities.latest(raw).await?;
    let item = match raw.translation_of {
        Some(original) => {
            let original = ctx.entities.get_raw(original).await?;
            crate::language::translation::complete(&latest, &original, &subtype)
        }
        None => latest,
    };
    let visitor = ctx.access.principal_for(None).await?;
    let full = corlith_display::FULL;
    let presented = crate::presented::present_as(ctx, &visitor, &item, raw, &subtype, full).await?;
    Ok((subtype, presented))
}

/// Give the private files of `presented` addresses below the link's, and no others.
fn own_addresses(presented: &mut Presented, below: &str, signature: &Signature) {
    for (id, view) in &mut presented.media.files {
        let private = view["visibility"] == json!(Visibility::Private);
        if let Some(view) = view.as_object_mut().filter(|_| private) {
            let address = format!("{below}/files/{id}?{}", signature.query());
            view.insert("url".to_owned(), Value::from(address));
            view.insert("renditions".to_owned(), json!({}));
        }
    }
}

/// The file `file` that the page of `link` shows now, for the same signature.
pub async fn file(
    ctx: &AppContext,
    link: &str,
    file: &str,
    query: &str,
    method: &axum::http::Method,
    headers: &axum::http::HeaderMap,
) -> Result<axum::http::Response<axum::body::Body>> {
    let shown = open(ctx, link, query).await?;
    let file = item_id(file).ok_or_else(unseen)?;
    if !shown.presented.media.files.contains_key(&file.to_string()) {
        return Err(unseen());
    }
    let server = &ctx.media.media().server;
    server.serve_authorized(file, method, headers).await
}
