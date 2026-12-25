//! What a package sets for the whole site, one document per package and kind.

use corlith_core::{Error, Identifier, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query, SelectStatement};
use corlith_db::{Db, Tx, upsert};
use corlith_plugin::ServiceResult;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::schema::RULES;
use super::{LOCK_WAIT, now};
use crate::context::AppContext;

/// Replace what `plugin` set as `kind`. Every process, and every cached page, follows with the
/// commit: it moves the shared change counter.
pub(super) async fn set(
    ctx: &AppContext,
    plugin: &Identifier,
    kind: &str,
    value: &impl Serialize,
) -> ServiceResult<()> {
    let text = serde_json::to_string(value).map_err(Error::internal)?;
    ctx.db
        .retry_transient(|| async {
            let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
            write(ctx, &mut tx, plugin, kind, &text).await?;
            tx.commit().await
        })
        .await?;
    Ok(())
}

/// [`set`], made of what is set now, which nobody else changes meanwhile. Returns what is then set.
pub(super) async fn change<T: Serialize + DeserializeOwned + Default>(
    ctx: &AppContext,
    plugin: &Identifier,
    kind: &str,
    alter: impl Fn(&mut T),
) -> Result<T> {
    ctx.db
        .retry_transient(|| async {
            let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
            let mut value: T = read(tx.fetch_optional(&stored(plugin, kind)).await?)?;
            alter(&mut value);
            let text = serde_json::to_string(&value).map_err(Error::internal)?;
            write(ctx, &mut tx, plugin, kind, &text).await?;
            tx.commit().await?;
            Ok(value)
        })
        .await
}

async fn write(
    ctx: &AppContext,
    tx: &mut Tx,
    plugin: &Identifier,
    kind: &str,
    text: &str,
) -> Result<()> {
    tx.execute(
        &Query::insert()
            .into_table(RULES)
            .columns(["plugin", "kind", "value", "set_at"])
            .values([
                plugin.as_str().into(),
                kind.into(),
                text.into(),
                now(ctx).into(),
            ])
            .map_err(Error::internal)?
            .on_conflict(upsert(&["plugin", "kind"], &["value", "set_at"]))
            .to_owned(),
    )
    .await?;
    tx.execute(&crate::plugins::decision_epoch_bump()).await?;
    Ok(())
}

fn stored(plugin: &Identifier, kind: &str) -> SelectStatement {
    Query::select()
        .column("value")
        .from(RULES)
        .and_where(Expr::col("plugin").eq(plugin.as_str()))
        .and_where(Expr::col("kind").eq(kind))
        .to_owned()
}

fn read<T: DeserializeOwned + Default>(row: Option<(String,)>) -> Result<T> {
    row.map_or(Ok(T::default()), |(text,)| {
        serde_json::from_str(&text).map_err(Error::internal)
    })
}

/// What `plugin` set as `kind`.
pub(super) async fn get<T: DeserializeOwned + Default>(
    db: &Db,
    plugin: &Identifier,
    kind: &str,
) -> Result<T> {
    read(db.fetch_optional(&stored(plugin, kind)).await?)
}

/// What every package set as `kind`, in the order of their ids.
pub(super) async fn all<T: DeserializeOwned>(db: &Db, kind: &str) -> Result<Vec<(Identifier, T)>> {
    let rows: Vec<(String, String)> = db
        .fetch_all(
            &Query::select()
                .columns(["plugin", "value"])
                .from(RULES)
                .and_where(Expr::col("kind").eq(kind))
                .order_by("plugin", Order::Asc)
                .to_owned(),
        )
        .await?;
    rows.into_iter()
        .map(|(plugin, text)| {
            let value = serde_json::from_str(&text).map_err(Error::internal)?;
            Ok((Identifier::new(plugin)?, value))
        })
        .collect()
}
