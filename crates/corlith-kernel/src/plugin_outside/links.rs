//! The core's own check of the links in published content, and what packages with
//! `links:results` are told of it.
//!
//! Nothing is asked of other sites unless a running package may see the results. Every few
//! minutes a job reads some more of the published items, as a visitor who is not signed in sees
//! them, notes the addresses at other sites they link to, and tries those whose time has come:
//! one at a time per site, without following a redirect (where it leads is noted), and never at
//! an address that is not public ([`super::ask`]). A link that works is tried again after a
//! week, one that does not after a day.
//!
//! A package hears of a link only beside items everyone may see now, or of types it may read.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use chrono::TimeDelta;
use corlith_auth::Principal;
use corlith_core::{Error, Identifier, Result};
use corlith_db::schema::{Column, Index, Table, Type};
use corlith_db::sea_query::{Cond, Expr, ExprTrait, Order, Query};
use corlith_db::{Timestamp, insert_ignore};
use corlith_entity::{Entity, FormattedText};
use corlith_plugin::content::ItemRef;
use corlith_plugin::outside::{FoundLink, LinkPage, LinkQuery};
use corlith_plugin::services::ServiceError;
use corlith_plugin::{Capability, PluginStatus, ServiceResult};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::access::{Operation, Target};
use crate::context::AppContext;
use crate::plugin_personal::Person;

const LINKS: &str = "plugin_links";
const USES: &str = "plugin_link_uses";
/// Items read, and links tried, in one run.
const ITEMS: u64 = 200;
const TRIED: u64 = 40;
/// Links tried at once, each of another site.
const AT_ONCE: usize = 8;
/// Links noted of one item, and items named beside one link.
const PER_ITEM: usize = 200;
const NAMED: u64 = 50;
const MAX_ADDRESS: usize = 2_000;
const DEFAULT_LIMIT: u32 = 50;
const AGAIN_WORKING: TimeDelta = TimeDelta::days(7);
const AGAIN_BROKEN: TimeDelta = TimeDelta::days(1);
/// One try is given up after this long, and may be begun again after [`CLAIMED`].
const WAIT: Duration = Duration::from_secs(10);
const CLAIMED: TimeDelta = TimeDelta::minutes(10);
const MAX_ANSWER_BYTES: usize = 2 * 1024 * 1024;
/// Where the reading of items goes on (key/value store).
const NAMESPACE: &str = "link_check";
const CURSOR: &str = "after";

pub(crate) const LINKS_TABLE: Table = Table::new(LINKS)
    .columns(&[
        // The digest of the address: an address is too long for a key.
        Column::new("id", Type::Text { max: Some(64) }),
        Column::new("address", Type::Text { max: None }),
        Column::new("status", Type::Int).nullable(),
        Column::new("leads_to", Type::Text { max: None }).nullable(),
        Column::new("tried_at", Type::Timestamp).nullable(),
        Column::new("due_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

pub(crate) const BY_DUE: Index = Index::new("plugin_links_due_idx", LINKS, &["due_at"]);

pub(crate) const USES_TABLE: Table = Table::new(USES)
    .columns(&[
        Column::new("link", Type::Text { max: Some(64) }),
        Column::new("item", Type::Uuid),
        Column::new("entity_type", Type::Text { max: Some(64) }),
    ])
    .primary_key(&["link", "item"]);

pub(crate) const BY_ITEM: Index = Index::new("plugin_link_uses_item_idx", USES, &["item"]);

fn digest(address: &str) -> String {
    hex::encode(Sha256::digest(address.as_bytes()))
}

/// Whether anybody may see what would be found.
async fn wanted(ctx: &AppContext) -> Result<bool> {
    let installed = ctx.plugins.manager().list().await?;
    Ok(installed.iter().any(|plugin| {
        plugin.active
            && plugin.status == PluginStatus::Enabled
            && plugin.granted.contains(&Capability::LinksResults)
    }))
}

/// Read more items and try the links that are due. How many were tried.
pub async fn check(ctx: &AppContext) -> Result<u64> {
    if !wanted(ctx).await? {
        return Ok(0);
    }
    read_items(ctx).await?;
    try_due(ctx).await
}

async fn read_items(ctx: &AppContext) -> Result<()> {
    let kv = ctx.kv.namespace(Identifier::new(NAMESPACE)?);
    let after = kv.get(CURSOR).await?;
    let after = after
        .and_then(|value| Uuid::parse_str(value.as_str()?).ok())
        .unwrap_or(Uuid::nil());
    let ids: Vec<(Uuid,)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .column("id")
                .from("entities")
                .and_where(Expr::col("entity_type").eq(crate::CONTENT))
                .and_where(Expr::col("id").gt(after))
                .order_by("id", Order::Asc)
                .limit(ITEMS)
                .to_owned(),
        )
        .await?;
    let ids: Vec<Uuid> = ids.into_iter().map(|(id,)| id).collect();
    let visitor = ctx.access.principal_for(None).await?;
    for item in ctx.entities.get_many_raw(&ids).await? {
        let addresses = addresses(ctx, &visitor, &item).await?;
        note(ctx, &item, addresses).await?;
    }
    // After the last one it begins again.
    let last = ids.last().filter(|_| ids.len() as u64 == ITEMS);
    kv.set(CURSOR, &json!(last)).await?;
    if last.is_none() {
        forget_unused(ctx).await?;
    }
    Ok(())
}

/// The addresses at other sites that `visitor` finds in `item`.
async fn addresses(
    ctx: &AppContext,
    visitor: &Principal,
    item: &Entity,
) -> Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    let access = &ctx.entity_access;
    if !item.status
        || !access
            .allows(visitor, Operation::View, &Target::entity(item))
            .await?
    {
        return Ok(found);
    }
    let subtype = ctx.subtypes.get(&item.entity_type, &item.subtype).await?;
    let visible = ctx.display.visible_fields(visitor, item, &subtype).await?;
    let mut texts = Vec::new();
    for (name, value) in &item.fields {
        if !visible.contains(name) {
            continue;
        }
        if subtype
            .field(name)
            .is_some_and(|field| field.field_type.as_str() == "url")
        {
            let values = value
                .as_array()
                .map_or(std::slice::from_ref(value), Vec::as_slice);
            found.extend(
                values
                    .iter()
                    .filter_map(|value| elsewhere(ctx, value.as_str()?)),
            );
        } else {
            formatted(value, &mut texts);
        }
    }
    for text in texts {
        // As it is shown: what the format leaves out is no link.
        if let Ok(urls) = ctx.text.render(&text).await.urls() {
            found.extend(urls.iter().filter_map(|url| elsewhere(ctx, url)));
        }
    }
    Ok(found.into_iter().take(PER_ITEM).collect())
}

/// The formatted texts in `value`, those inside compositions too.
fn formatted(value: &Value, out: &mut Vec<FormattedText>) {
    match value {
        Value::Object(map) => {
            if map.contains_key("format")
                && let Ok(text) = serde_json::from_value::<FormattedText>(value.clone())
            {
                out.push(text);
            } else {
                map.values().for_each(|value| formatted(value, out));
            }
        }
        Value::Array(values) => values.iter().for_each(|value| formatted(value, out)),
        _ => {}
    }
}

/// `address` without its fragment, if it is a page of another site.
fn elsewhere(ctx: &AppContext, address: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(address).ok()?;
    let own = reqwest::Url::parse(&ctx.settings.app.base_url).ok();
    let own = own.as_ref().and_then(reqwest::Url::host_str);
    let web = matches!(url.scheme(), "http" | "https");
    if !web || url.host_str().is_none() || url.host_str() == own {
        return None;
    }
    // Nothing is asked of a bare address or another port ([`corlith_plugin::net`]).
    if url.domain().is_none() || url.port().is_some() {
        return None;
    }
    // One with a name or password in it is told nobody.
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string()).filter(|address| address.len() <= MAX_ADDRESS)
}

/// `addresses` are what `item` links to now.
async fn note(ctx: &AppContext, item: &Entity, addresses: BTreeSet<String>) -> Result<()> {
    let now = Timestamp::saturating(ctx.clock.now());
    let links: BTreeMap<String, String> = addresses
        .into_iter()
        .map(|address| (digest(&address), address))
        .collect();
    let (addresses, links) = (&links, &links);
    ctx.db
        .retry_transient(|| async move {
            let mut tx = ctx.db.begin_write().await?;
            tx.execute(
                &Query::delete()
                    .from_table(USES)
                    .and_where(Expr::col("item").eq(item.id))
                    .to_owned(),
            )
            .await?;
            for (id, address) in addresses {
                tx.execute(
                    &Query::insert()
                        .into_table(LINKS)
                        .columns(["id", "address", "due_at"])
                        .values([id.as_str().into(), address.as_str().into(), now.into()])
                        .map_err(Error::internal)?
                        .on_conflict(insert_ignore(&["id"]))
                        .to_owned(),
                )
                .await?;
            }
            for id in links.keys() {
                tx.execute(
                    &Query::insert()
                        .into_table(USES)
                        .columns(["link", "item", "entity_type"])
                        .values([
                            id.as_str().into(),
                            item.id.into(),
                            item.entity_type.as_str().into(),
                        ])
                        .map_err(Error::internal)?
                        .to_owned(),
                )
                .await?;
            }
            tx.commit().await
        })
        .await
}

/// Items that are gone, then links no item has.
async fn forget_unused(ctx: &AppContext) -> Result<()> {
    let without =
        |table: &'static str, column: &'static str, of: &'static str, its: &'static str| {
            Query::delete()
                .from_table(table)
                .and_where(
                    Expr::col(column)
                        .in_subquery(Query::select().column(its).from(of).to_owned())
                        .not(),
                )
                .to_owned()
        };
    ctx.db
        .execute(&without(USES, "item", "entities", "id"))
        .await?;
    ctx.db.execute(&without(LINKS, "id", USES, "link")).await?;
    Ok(())
}

/// Forget the links that name `person`, in whichever address: what was found of them is a copy
/// of what content says, and comes back only while content says it.
pub(crate) async fn forget_mentions(ctx: &AppContext, person: &Person) -> Result<u64> {
    let rows: Vec<(String, String, Option<String>)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["id", "address", "leads_to"])
                .from(LINKS)
                .and_where(person.like("address").or(person.like("leads_to")))
                .to_owned(),
        )
        .await?;
    let ids: Vec<String> = rows
        .into_iter()
        .filter(|(_, address, leads_to)| {
            let mut texts = [Some(address), leads_to.as_ref()].into_iter().flatten();
            texts.any(|text| person.is_named_in(text))
        })
        .map(|(id, ..)| id)
        .collect();
    let mut gone = 0;
    for ids in corlith_db::in_chunks(&ids) {
        for (table, column) in [(USES, "link"), (LINKS, "id")] {
            gone += ctx
                .db
                .execute(
                    &Query::delete()
                        .from_table(table)
                        .and_where(Expr::col(column).is_in(ids.iter().cloned()))
                        .to_owned(),
                )
                .await?;
        }
    }
    Ok(gone)
}

async fn try_due(ctx: &AppContext) -> Result<u64> {
    let now = ctx.clock.now();
    let due: Vec<(String, String, Timestamp)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["id", "address", "due_at"])
                .from(LINKS)
                .and_where(Expr::col("due_at").lte(Timestamp::saturating(now)))
                .and_where(
                    Expr::col("id")
                        .in_subquery(Query::select().column("link").from(USES).to_owned()),
                )
                .order_by("due_at", Order::Asc)
                .limit(TRIED)
                .to_owned(),
        )
        .await?;
    // One of each site at a time; the others wait for the next run.
    let mut sites = BTreeSet::new();
    let mut mine = Vec::new();
    for (id, address, was) in due {
        let site = reqwest::Url::parse(&address)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned));
        if !sites.insert(site) {
            continue;
        }
        let claimed = ctx
            .db
            .execute(
                &Query::update()
                    .table(LINKS)
                    .value("due_at", Timestamp::saturating(now + CLAIMED))
                    .and_where(Expr::col("id").eq(id.as_str()))
                    .and_where(Expr::col("due_at").eq(was))
                    .to_owned(),
            )
            .await?;
        if claimed == 1 {
            mine.push((id, address));
        }
    }
    let mut tried = 0;
    for some in mine.chunks(AT_ONCE) {
        let mut asked = JoinSet::new();
        for (id, address) in some.iter().cloned() {
            let ctx = ctx.clone();
            asked.spawn(async move { (id, answer(&ctx, &address).await) });
        }
        // One whose try broke off stays claimed and comes up again.
        while let Some(answered) = asked.join_next().await {
            let Ok((id, (status, leads_to))) = answered else {
                continue;
            };
            let now = ctx.clock.now();
            let works = status.is_some_and(|status| status < 400);
            let again = if works { AGAIN_WORKING } else { AGAIN_BROKEN };
            ctx.db
                .execute(
                    &Query::update()
                        .table(LINKS)
                        .value("status", status.map(i32::from))
                        .value("leads_to", leads_to)
                        .value("tried_at", Timestamp::saturating(now))
                        .value("due_at", Timestamp::saturating(now + again))
                        .and_where(Expr::col("id").eq(id.as_str()))
                        .to_owned(),
                )
                .await?;
            tried += 1;
        }
    }
    Ok(tried)
}

/// What `address` answers, and where it leads if that is a redirect; nothing if there is no
/// answer, or the address is not one of the public web.
async fn answer(ctx: &AppContext, address: &str) -> (Option<u16>, Option<String>) {
    let headers = || {
        vec![
            ("user-agent".to_owned(), "Corlith link check".to_owned()),
            ("accept".to_owned(), "*/*".to_owned()),
            ("range".to_owned(), "bytes=0-1023".to_owned()),
        ]
    };
    let ask = async |method: &str| {
        let asked = super::ask_web(ctx, method, address, headers(), MAX_ANSWER_BYTES, WAIT);
        asked.await.ok()
    };
    let mut found = ask("HEAD").await;
    // Many a server answers `HEAD` wrongly: only what `GET` says makes a link broken.
    if found.as_ref().is_none_or(|answer| answer.status >= 400) {
        found = ask("GET").await.or(found);
    }
    let Some(found) = found else {
        return (None, None);
    };
    let leads_to = (300..400)
        .contains(&found.status)
        .then(|| {
            let mut headers = found.headers.iter();
            let (_, to) = headers.find(|(name, _)| name.eq_ignore_ascii_case("location"))?;
            let to = reqwest::Url::parse(address).ok()?.join(to).ok()?;
            Some(to.to_string()).filter(|to| to.len() <= MAX_ADDRESS)
        })
        .flatten();
    (Some(found.status), leads_to)
}

/// Whether `plugin` may hear of item `id`.
async fn told_of(
    ctx: &AppContext,
    plugin: &Identifier,
    visitor: &Principal,
    entity_type: &str,
    id: Uuid,
) -> Result<bool> {
    let entity_type = Identifier::new(entity_type)?;
    let raw = match ctx.entities.get_raw(id).await {
        Ok(raw) => raw,
        Err(Error::NotFound(_)) => return Ok(false),
        Err(error) => return Err(error),
    };
    let read = Capability::EntityRead(entity_type);
    if crate::plugin_content::dates::runs_with(ctx, plugin, &[read]).await? {
        return Ok(true);
    }
    let access = &ctx.entity_access;
    access
        .allows(visitor, Operation::View, &Target::entity(&raw))
        .await
}

type Row = (String, String, Option<i32>, Option<String>, Timestamp);

/// A page may hold fewer links than asked for, and `next`: those left out are beside no item
/// the package may hear of.
pub(crate) async fn query(
    ctx: &AppContext,
    plugin: &Identifier,
    asked: LinkQuery,
) -> ServiceResult<LinkPage> {
    let limit = asked.limit.unwrap_or(DEFAULT_LIMIT);
    let mut select = Query::select();
    select
        .columns(["id", "address", "status", "leads_to", "tried_at"])
        .from(LINKS)
        .and_where(Expr::col("tried_at").is_not_null());
    if asked.broken {
        select.cond_where(
            Cond::any()
                .add(Expr::col("status").is_null())
                .add(Expr::col("status").gte(400)),
        );
    }
    if let Some(item) = &asked.item {
        let id = Uuid::parse_str(&item.id).unwrap_or(Uuid::nil());
        select.and_where(
            Expr::col("id").in_subquery(
                Query::select()
                    .column("link")
                    .from(USES)
                    .and_where(Expr::col("item").eq(id))
                    .and_where(Expr::col("entity_type").eq(item.entity_type.as_str()))
                    .to_owned(),
            ),
        );
    }
    if let Some(cursor) = &asked.cursor {
        if cursor.len() != 64 || !cursor.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ServiceError::invalid(
                "the cursor is not one this host made",
            ));
        }
        select.and_where(Expr::col("id").gt(cursor.as_str()));
    }
    select
        .order_by("id", Order::Asc)
        .limit(u64::from(limit) + 1);
    let mut rows: Vec<Row> = ctx.db.fetch_all(&select).await?;
    let page = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = rows.len() > page;
    rows.truncate(page);
    let next = rows.last().filter(|_| more).map(|row| row.0.clone());
    let visitor = ctx.access.principal_for(None).await?;
    let mut links = Vec::with_capacity(rows.len());
    for (id, address, status, leads_to, at) in rows {
        let uses: Vec<(String, Uuid)> = ctx
            .db
            .fetch_all(
                &Query::select()
                    .columns(["entity_type", "item"])
                    .from(USES)
                    .and_where(Expr::col("link").eq(id))
                    .order_by("item", Order::Asc)
                    .limit(NAMED)
                    .to_owned(),
            )
            .await?;
        let mut items = Vec::new();
        for (entity_type, item) in uses {
            // Whatever the visitor of this request passes.
            let told = told_of(ctx, plugin, &visitor, &entity_type, item);
            if crate::plugin_visitors::as_stranger(told).await? {
                items.push(ItemRef::new(entity_type, item.to_string()));
            }
        }
        if !items.is_empty() {
            links.push(FoundLink {
                address,
                items,
                status: status.and_then(|status| u16::try_from(status).ok()),
                leads_to,
                at: at.as_datetime().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            });
        }
    }
    Ok(LinkPage { links, next })
}

/// Have the links of `item` tried in the next run. An item without any is answered the same.
pub(crate) async fn recheck(ctx: &AppContext, item: &ItemRef) -> ServiceResult<()> {
    let Ok(id) = Uuid::parse_str(&item.id) else {
        return Ok(());
    };
    ctx.db
        .execute(
            &Query::update()
                .table(LINKS)
                .value("due_at", Timestamp::saturating(ctx.clock.now()))
                .and_where(
                    Expr::col("id").in_subquery(
                        Query::select()
                            .column("link")
                            .from(USES)
                            .and_where(Expr::col("item").eq(id))
                            .to_owned(),
                    ),
                )
                .to_owned(),
        )
        .await?;
    Ok(())
}
