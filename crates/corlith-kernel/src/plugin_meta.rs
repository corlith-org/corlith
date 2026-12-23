//! The address, page metadata and redirects of content as plugins read and change them
//! (`content:meta`, interface 0.3).
//!
//! A change is one transaction under the authority gate's lock, audited as the plugin's: all of
//! it happens or none. It follows the rules an editor's does — a reserved path, a language's
//! prefix, another item's address or another redirect is refused, never taken over or evaded
//! with a number — and an item whose live version changes only through review is left alone,
//! since what a plugin sets here would be public at once.
//!
//! A translation has an address of its own; everything else belongs to the item it translates.

use corlith_core::{Error, Identifier, Result};
use corlith_db::Tx;
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_entity::Entity;
use corlith_paths::store::{self, AliasRequest, RedirectWrite, StoredTarget};
use corlith_paths::{ItemMeta, NO_LANGUAGE, Status};
use corlith_plugin::ServiceResult;
use corlith_plugin::services::{MAX_REDIRECTS, Meta, MetaPatch, ServiceError};
use serde_json::json;
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{Actor, Target};
use crate::paths::{ALIAS_UPDATE, ALIASES_TAG, META_TAG, REDIRECTS_TAG};

/// The item `id` names, if it has pages: closed types and types without pages have no metadata.
async fn find(ctx: &AppContext, entity_type: &Identifier, id: &str) -> Result<Option<Entity>> {
    if corlith_core::is_closed_entity_type(entity_type.as_str()) {
        return Err(Error::access_denied(format!(
            "`{entity_type}` entities are not available to plugins"
        )));
    }
    let Ok(id) = Uuid::parse_str(id) else {
        return Ok(None);
    };
    if !ctx.paths.routed().contains(entity_type.as_str()) {
        return Ok(None);
    }
    match ctx.entities.get_raw(id).await {
        Ok(entity) if entity.entity_type == *entity_type => Ok(Some(entity)),
        Ok(_) | Err(Error::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The item and the slot of its aliases that `entity` stands for.
fn slot(entity: &Entity) -> (Uuid, &str) {
    if entity.is_translation() {
        (entity.item_id(), entity.language.as_str())
    } else {
        (entity.id, NO_LANGUAGE)
    }
}

/// The redirects that lead to an item in one slot.
fn redirects(
    entity_type: &str,
    item: Uuid,
    language: &str,
) -> corlith_db::sea_query::SelectStatement {
    Query::select()
        .columns(["id", "source"])
        .from(corlith_paths::schema::REDIRECTS)
        .and_where(Expr::col("target_kind").eq("item"))
        .and_where(Expr::col("entity_type").eq(entity_type))
        .and_where(Expr::col("entity_id").eq(item))
        .and_where(Expr::col("language").eq(language))
        .order_by("source", Order::Asc)
        .limit(MAX_REDIRECTS as u64)
        .to_owned()
}

async fn describe(ctx: &AppContext, entity: &Entity) -> Result<Meta> {
    let (item, language) = slot(entity);
    let entity_type = entity.entity_type.as_str();
    let alias = ctx.paths.alias_of_in(entity_type, item, language).await?;
    let own = ctx.paths.item_meta(item).await?;
    let found: Vec<(Uuid, String)> = ctx
        .db
        .fetch_all(&redirects(entity_type, item, language))
        .await?;
    let text = |text: String| (!text.is_empty()).then_some(text);
    Ok(Meta {
        address: alias.or_else(|| ctx.paths.internal_path(entity_type, item)),
        title: text(own.title),
        description: text(own.description),
        noindex: own.noindex,
        redirects: found.into_iter().map(|(_, source)| source).collect(),
    })
}

pub(crate) async fn get(
    ctx: &AppContext,
    entity_type: &Identifier,
    id: &str,
) -> ServiceResult<Option<Meta>> {
    match find(ctx, entity_type, id).await? {
        Some(entity) => Ok(Some(describe(ctx, &entity).await?)),
        None => Ok(None),
    }
}

/// An address or a redirect the site cannot give: reserved, a language's, or another's.
fn taken(error: Error) -> ServiceError {
    match error {
        Error::Validation(_) => ServiceError::conflict(error.public_message().to_string()),
        other => other.into(),
    }
}

pub(crate) async fn set(
    ctx: &AppContext,
    plugin: &Identifier,
    entity_type: &Identifier,
    id: &str,
    patch: MetaPatch,
) -> ServiceResult<Meta> {
    let entity = find(ctx, entity_type, id)
        .await?
        .ok_or_else(|| ServiceError::not_found("no such item"))?;
    if entity.status && ctx.entity_access.stage_set_of(&entity).await?.is_some() {
        return Err(ServiceError::conflict(
            "the item is public and changes only through review",
        ));
    }
    let page = patch.title.is_some() || patch.description.is_some() || patch.noindex.is_some();
    if entity.is_translation() && page {
        return Err(ServiceError::invalid(
            "the title, description and noindex belong to the item this translates",
        ));
    }
    let (item, language) = slot(&entity);
    let address = match &patch.address {
        Some(path) => Some(
            crate::paths::check_address(ctx, path, "address")
                .await
                .map_err(taken)?,
        ),
        None => None,
    };
    let mut sources = Vec::new();
    for path in patch.redirects.iter().flatten() {
        let source = crate::paths::check_address(ctx, path, "redirects")
            .await
            .map_err(taken)?;
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    let before = describe(ctx, &entity).await?;
    let actor = Actor::plugin(plugin.clone());
    let keep = ctx.paths.settings().await?.redirects_per_item;
    let lock = ctx.governance.lock().await?;
    let mut tx = lock.db().begin_write().await?;
    let change = Change {
        entity_type: entity_type.as_str(),
        item,
        language,
    };
    let mut evicted = Vec::new();
    if let Some(path) = address {
        evicted = change.address(&mut tx, path, keep).await?;
    }
    if patch.redirects.is_some() {
        change.redirects(&mut tx, &sources).await?;
    }
    if page {
        let own = ctx.paths.item_meta(item).await?;
        let meta = ItemMeta {
            title: patch.title.clone().unwrap_or(own.title),
            description: patch.description.clone().unwrap_or(own.description),
            noindex: patch.noindex.unwrap_or(own.noindex),
        }
        .cleaned();
        store::set_metadata(&mut tx, entity_type.as_str(), item, &meta).await?;
    }
    let tags = [ALIASES_TAG, REDIRECTS_TAG, META_TAG];
    ctx.paths.invalidate_in(&mut tx, &tags).await?;
    tx.commit().await?;
    lock.record(
        &actor,
        ALIAS_UPDATE,
        Target::of("alias", item.to_string()),
        json!({ "before": before, "changed": patch, "evicted": evicted }),
    )
    .await?;
    lock.release().await?;
    ctx.paths.invalidated(&tags).await;
    Ok(describe(ctx, &entity).await?)
}

/// What is changed: one item's addresses in one slot.
struct Change<'a> {
    entity_type: &'a str,
    item: Uuid,
    language: &'a str,
}

impl Change<'_> {
    /// Give the item exactly `path`. What the new address pushed out of its history.
    async fn address(&self, tx: &mut Tx, path: String, keep: u32) -> ServiceResult<Vec<String>> {
        let wanted = path.clone();
        let change = store::assign_alias(
            tx,
            &AliasRequest {
                entity_type: self.entity_type.to_owned(),
                entity_id: self.item,
                language: self.language.to_owned(),
                path,
                manual: true,
                sources: Vec::new(),
                leave_redirect: true,
                displace: false,
                keep_redirects: keep,
            },
        )
        .await
        .map_err(taken)?;
        // The store looks for the next free form; a plugin is told instead.
        if change.current.path != wanted {
            return Err(ServiceError::conflict("the address is another item's"));
        }
        Ok(change.evicted)
    }

    /// Let exactly `sources` lead to the item.
    async fn redirects(&self, tx: &mut Tx, sources: &[String]) -> ServiceResult<()> {
        let mut every = redirects(self.entity_type, self.item, self.language);
        every.reset_limit();
        let held: Vec<(Uuid, String)> = tx.fetch_all(&every).await?;
        for (id, source) in &held {
            if !sources.contains(source) {
                store::delete_redirect(tx, *id).await?;
            }
        }
        for source in sources {
            if held.iter().any(|(_, held)| held == source) {
                continue;
            }
            store::save_redirect(
                tx,
                &RedirectWrite {
                    id: None,
                    language: self.language.to_owned(),
                    source: source.clone(),
                    target: StoredTarget::Item {
                        entity_type: self.entity_type.to_owned(),
                        id: self.item,
                    },
                    status: Status::Moved,
                },
            )
            .await
            .map_err(taken)?;
        }
        Ok(())
    }
}
