//! Lists a package keeps in an order set by hand (`order-set`). A list belongs to its package:
//! two packages' lists of one name are two lists.

use std::collections::BTreeMap;

use corlith_core::{Error, Identifier, Result};
use corlith_db::schema::{Column, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Order as Sort, Query};
use corlith_plugin::ServiceResult;
use corlith_plugin::content::Order;
use corlith_plugin::services::ServiceError;
use uuid::Uuid;

use super::person::Person;
use super::{no_item, stored};
use crate::access::Operation;
use crate::context::AppContext;
use crate::plugin_services::transact;

pub(crate) const POSITIONS: &str = "plugin_content_positions";
/// Items one list has a place for.
pub(crate) const MAX_POSITIONS: usize = 1_000;

pub(crate) const TABLE: Table = Table::new(POSITIONS)
    .columns(&[
        Column::new("plugin", Type::Text { max: Some(64) }),
        Column::new("entity_type", Type::Text { max: Some(64) }),
        Column::new("list", Type::Text { max: Some(64) }),
        Column::new("item", Type::Uuid),
        Column::new("position", Type::BigInt),
    ])
    .primary_key(&["plugin", "entity_type", "list", "item"]);

fn rows(
    plugin: &Identifier,
    entity_type: &Identifier,
    list: &str,
) -> corlith_db::sea_query::SelectStatement {
    Query::select()
        .columns(["item", "position"])
        .from(POSITIONS)
        .and_where(Expr::col("plugin").eq(plugin.as_str()))
        .and_where(Expr::col("entity_type").eq(entity_type.as_str()))
        .and_where(Expr::col("list").eq(list))
        .order_by("position", Sort::Asc)
        .limit(MAX_POSITIONS as u64)
        .to_owned()
}

/// The places of `plugin`'s list.
pub(crate) async fn positions(
    ctx: &AppContext,
    plugin: &Identifier,
    entity_type: &Identifier,
    list: &str,
) -> Result<BTreeMap<Uuid, i64>> {
    let found: Vec<(Uuid, i64)> = ctx.db.fetch_all(&rows(plugin, entity_type, list)).await?;
    Ok(found.into_iter().collect())
}

/// Every item exists, and with `person` is one they may change; else nothing is set.
pub(crate) async fn set(
    ctx: &AppContext,
    plugin: &Identifier,
    person: Option<&Person<'_>>,
    entity_type: &Identifier,
    order: Order,
) -> ServiceResult<()> {
    let mut places: BTreeMap<Uuid, i64> = BTreeMap::new();
    for (id, position) in &order.positions {
        let item = match person {
            Some(person) => person.item(entity_type, id, Operation::Update).await?,
            None => stored(ctx, entity_type, id).await?.ok_or_else(no_item)?,
        };
        places.insert(item.item_id(), i64::from(*position));
    }
    let list = order.list.as_str();
    transact(&ctx.db, || async {
        let mut tx = ctx.db.begin_write().await?;
        // One change of a package's lists at a time.
        crate::plugin_records::lock(&mut tx, plugin).await?;
        let held: Vec<(Uuid, i64)> = tx.fetch_all(&rows(plugin, entity_type, list)).await?;
        let new = places
            .keys()
            .filter(|id| !held.iter().any(|(held, _)| held == *id))
            .count();
        if held.len() + new > MAX_POSITIONS {
            return Err(ServiceError::limit(format!(
                "a list has a place for {MAX_POSITIONS} items"
            ))
            .into());
        }
        for (item, position) in &places {
            tx.execute(
                &Query::insert()
                    .into_table(POSITIONS)
                    .columns(["plugin", "entity_type", "list", "item", "position"])
                    .values([
                        plugin.as_str().into(),
                        entity_type.as_str().into(),
                        list.into(),
                        (*item).into(),
                        (*position).into(),
                    ])
                    .map_err(Error::internal)?
                    .on_conflict(corlith_db::upsert(
                        &["plugin", "entity_type", "list", "item"],
                        &["position"],
                    ))
                    .to_owned(),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    })
    .await?;
    // Its pieces may show items in this order.
    crate::plugin_public::pieces::changed(&ctx.cache, plugin).await;
    Ok(())
}

/// Forget the places of items that are gone.
pub(crate) async fn prune(ctx: &AppContext) -> Result<u64> {
    ctx.db
        .execute(
            &Query::delete()
                .from_table(POSITIONS)
                .and_where(
                    Expr::col("item")
                        .in_subquery(Query::select().column("id").from("entities").to_owned())
                        .not(),
                )
                .to_owned(),
        )
        .await
}
