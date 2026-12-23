//! Dates a package gives an item (`content:dates`): when it was made, and when it is published
//! or taken back by itself.
//!
//! A person's schedule is the editorial one ([`crate::editorial::schedule`]), run as them. A
//! package has no account to run one as, so its own dates wait here and are carried out every
//! minute, as long as the package runs with both grants and the item is at the revision the
//! date was given for (the package's own later saves move it along). Items of a type with
//! review stages are published by a move, which a package cannot make.

use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::{Error, Identifier, Result};
use corlith_db::schema::{Column, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::{Db, Timestamp};
use corlith_entity::{Entity, RevisionMeta};
use corlith_plugin::content::ItemSave;
use corlith_plugin::services::ServiceError;
use corlith_plugin::{Capability, ServiceResult};
use uuid::Uuid;

use crate::context::AppContext;
use crate::editorial::schedule::{Action, MAX_AHEAD_DAYS};
use crate::governance::Actor;

pub(crate) const DATES: &str = "plugin_content_dates";
/// Carried out in one run at most.
const BATCH: u64 = 50;

pub(crate) const TABLE: Table = Table::new(DATES)
    .columns(&[
        Column::new("plugin", Type::Text { max: Some(64) }),
        Column::new("item", Type::Uuid),
        Column::new("action", Type::Text { max: Some(16) }),
        Column::new("run_at", Type::Timestamp),
        Column::new("revision", Type::Uuid),
    ])
    .primary_key(&["item", "action"]);

/// The dates of one save, read before anything is written.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Planned {
    pub created: Option<DateTime<Utc>>,
    publish: Option<DateTime<Utc>>,
    unpublish: Option<DateTime<Utc>>,
}

pub(crate) fn moment(text: &str) -> ServiceResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .map(|at| at.with_timezone(&Utc))
        .map_err(|_| ServiceError::invalid("a time is written `YYYY-MM-DDTHH:MM:SSZ`"))
}

pub(super) fn staged() -> ServiceError {
    ServiceError::invalid("an item with review stages is published by a move, which a person makes")
}

impl Planned {
    pub async fn of(ctx: &AppContext, item: &ItemSave) -> ServiceResult<Self> {
        let read = |text: &Option<String>| text.as_deref().map(moment).transpose();
        let planned = Self {
            created: read(&item.created)?,
            publish: read(&item.publish_at)?,
            unpublish: read(&item.unpublish_at)?,
        };
        if planned.any() {
            let now = crate::editorial::db_now(&ctx.db).await?;
            // The start of what every database keeps as a time.
            let first = DateTime::from_timestamp(86_400, 0).unwrap_or(DateTime::UNIX_EPOCH);
            if planned.created.is_some_and(|at| at > now || at < first) {
                return Err(ServiceError::invalid("an item was made after 1970, by now"));
            }
            let last = now + TimeDelta::days(MAX_AHEAD_DAYS);
            if planned.schedules().any(|(_, at)| at <= now || at > last) {
                return Err(ServiceError::invalid(
                    "an item is published and taken back at a time that lies ahead",
                ));
            }
        }
        Ok(planned)
    }

    pub fn any(&self) -> bool {
        self.created.is_some() || self.schedules().next().is_some()
    }

    pub fn schedules(&self) -> impl Iterator<Item = (Action, DateTime<Utc>)> + use<> {
        [
            (Action::Publish, self.publish),
            (Action::Unpublish, self.unpublish),
        ]
        .into_iter()
        .filter_map(|(action, at)| Some((action, at?)))
    }
}

/// Set when `item` was made. Its content, revision and history are not touched.
pub(crate) async fn set_created(ctx: &AppContext, item: &Entity, at: DateTime<Utc>) -> Result<()> {
    ctx.db
        .execute(
            &Query::update()
                .table("entities")
                .value("created_at", Timestamp::from_datetime(at)?)
                .and_where(Expr::col("id").eq(item.id))
                .to_owned(),
        )
        .await?;
    let tags = [
        corlith_cache::Tag::entity(&item.entity_type, item.item_id()),
        corlith_cache::Tag::subtype_list(&item.entity_type, &item.subtype),
    ];
    if let Err(error) = ctx.cache.invalidate_tags(&tags).await {
        tracing::warn!(%error, "the cache invalidation after a change of date failed; it stays pending");
    }
    Ok(())
}

pub(crate) async fn schedule(
    ctx: &AppContext,
    plugin: &Identifier,
    item: &Entity,
    action: Action,
    at: DateTime<Utc>,
) -> Result<()> {
    ctx.db
        .execute(
            &Query::insert()
                .into_table(DATES)
                .columns(["plugin", "item", "action", "run_at", "revision"])
                .values([
                    plugin.as_str().into(),
                    item.id.into(),
                    action.as_str().into(),
                    Timestamp::from_datetime(at)?.into(),
                    item.revision_id.into(),
                ])
                .map_err(Error::internal)?
                .on_conflict(corlith_db::upsert(
                    &["item", "action"],
                    &["plugin", "run_at", "revision"],
                ))
                .to_owned(),
        )
        .await
        .map(drop)
}

/// The dates given for revision `from` of `item` hold for `to`, which the package saved.
pub(crate) async fn rebase(
    db: &Db,
    plugin: &Identifier,
    item: Uuid,
    from: Uuid,
    to: Uuid,
) -> Result<()> {
    db.execute(
        &Query::update()
            .table(DATES)
            .value("revision", to)
            .and_where(Expr::col("plugin").eq(plugin.as_str()))
            .and_where(Expr::col("item").eq(item))
            .and_where(Expr::col("revision").eq(from))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Whether `plugin` runs with every one of `needed`.
pub(crate) async fn runs_with(
    ctx: &AppContext,
    plugin: &Identifier,
    needed: &[Capability],
) -> Result<bool> {
    let installed = ctx.plugins.manager().list().await?;
    Ok(installed.iter().any(|found| {
        found.id == *plugin
            && found.active
            && found.status == corlith_plugin::PluginStatus::Enabled
            && needed.iter().all(|one| found.granted.contains(one))
    }))
}

type Row = (String, Uuid, String, Uuid);

/// Carry out what is due. How many items changed.
pub async fn run_due(ctx: &AppContext) -> Result<u64> {
    let now = crate::editorial::db_now(&ctx.db).await?;
    let due: Vec<Row> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["plugin", "item", "action", "revision"])
                .from(DATES)
                .and_where(Expr::col("run_at").lte(Timestamp::saturating(now)))
                .order_by("run_at", Order::Asc)
                .limit(BATCH)
                .to_owned(),
        )
        .await?;
    let mut changed = 0;
    for (plugin, item, action, revision) in due {
        let publish = action == Action::Publish.as_str();
        match carry_out(ctx, &plugin, item, revision, publish).await {
            Ok(true) => changed += 1,
            Ok(false) => {
                tracing::info!(%plugin, %item, %action, "a package's date was left out: the item or the grant changed");
            }
            // Refused for good; anything else is tried again.
            Err(
                error @ (Error::Validation(_)
                | Error::NotFound(_)
                | Error::Conflict(_)
                | Error::AccessDenied(_)),
            ) => {
                tracing::warn!(%plugin, %item, %action, %error, "a package's date could not be kept");
            }
            Err(error) => return Err(error),
        }
        ctx.db
            .execute(
                &Query::delete()
                    .from_table(DATES)
                    .and_where(Expr::col("item").eq(item))
                    .and_where(Expr::col("action").eq(action.as_str()))
                    .and_where(Expr::col("run_at").lte(Timestamp::saturating(now)))
                    .to_owned(),
            )
            .await?;
    }
    Ok(changed)
}

async fn carry_out(
    ctx: &AppContext,
    plugin: &str,
    item: Uuid,
    revision: Uuid,
    publish: bool,
) -> Result<bool> {
    let plugin = Identifier::new(plugin)?;
    let raw = match ctx.entities.get_raw(item).await {
        Ok(raw) => raw,
        Err(Error::NotFound(_)) => return Ok(false),
        Err(error) => return Err(error),
    };
    let needed = [
        Capability::ContentDates,
        Capability::EntityWrite(raw.entity_type.clone()),
    ];
    if raw.revision_id != revision
        || raw.status == publish
        || ctx.entity_access.stage_set_of(&raw).await?.is_some()
        || !runs_with(ctx, &plugin, &needed).await?
    {
        return Ok(false);
    }
    let mut data = raw.data();
    data.status = publish;
    let what = if publish { "Published" } else { "Taken back" };
    let meta = RevisionMeta::new(None, format!("{what} at the time plugin {plugin} set"))
        .by(Actor::plugin(plugin.clone()).attribution());
    let update = ctx.entities.update(item, revision, data, meta);
    let saved = crate::paths::as_plugin(&plugin, update).await?;
    rebase(&ctx.db, &plugin, item, revision, saved.revision_id).await?;
    Ok(true)
}
