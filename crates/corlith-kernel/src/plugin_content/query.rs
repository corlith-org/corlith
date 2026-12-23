//! `content-query`: the filters of an [`ItemQuery`] as one query of the entity store.
//!
//! As a person it is their restricted query, so what they may not view is neither returned nor
//! counted on. A condition can say something about a value without showing it, so a person
//! filters only by what they could read: no fields while something hides fields of the type,
//! and no author but themselves unless they may list the accounts. An access hook may hide an
//! item the query found: another takes its place, and the cursor is sealed, so neither a short
//! page nor a place that is skipped tells that there is one.

use std::collections::BTreeMap;

use corlith_auth::SealingKey;
use corlith_core::Identifier;
use corlith_entity::{
    Comparable, Condition, Direction, Entity, EntityQuery, FieldKind, FieldRestriction, MAX_LIMIT,
    Quantifier, Restriction, SortKey, Subtype, TimeBound, TimeOp,
};
use corlith_plugin::ServiceResult;
use corlith_plugin::content::{FieldCondition, ItemOrder, ItemPage, ItemQuery, TimeRange};
use corlith_plugin::records::Op;
use corlith_plugin::services::ServiceError;
use serde_json::Value;
use uuid::Uuid;

use super::dates::moment;
use super::person::Person;
use super::{item_id, json, order};
use crate::context::AppContext;

const DEFAULT_LIMIT: u32 = 50;
/// How far a cursor leads.
const MAX_OFFSET: u64 = 100_000;

fn name(text: &str) -> ServiceResult<Identifier> {
    Identifier::new(text).map_err(|_| ServiceError::invalid("not a name"))
}

/// The types asked about: those named, else all of the entity type.
async fn subtypes(
    ctx: &AppContext,
    person: Option<&Person<'_>>,
    entity_type: &Identifier,
    named: &[String],
) -> ServiceResult<Vec<Subtype>> {
    let all = ctx.subtypes.list(entity_type).await?;
    Ok(all
        .into_iter()
        .filter(|subtype| named.is_empty() || named.iter().any(|n| subtype.name.as_str() == n))
        .filter(|subtype| {
            person.is_none_or(|person| crate::items::type_visible(&person.principal, subtype))
        })
        .collect())
}

/// The kind of field `field`, the same in every type that has it.
fn kind(subtypes: &[Subtype], field: &str) -> ServiceResult<FieldKind> {
    let mut kinds = subtypes
        .iter()
        .filter_map(|subtype| subtype.field(field))
        .map(|field| FieldKind::of(field.field_type.as_str()));
    let first = kinds
        .next()
        .ok_or_else(|| ServiceError::invalid(format!("no such field: `{field}`")))?;
    if kinds.any(|kind| kind != first) {
        return Err(ServiceError::invalid(format!(
            "`{field}` is not the same in every type: name one"
        )));
    }
    Ok(first)
}

fn condition(kind: FieldKind, asked: &FieldCondition) -> ServiceResult<Restriction> {
    let field = name(&asked.field)?;
    let unusable = || {
        ServiceError::invalid(format!(
            "the condition on `{}` does not fit the field",
            asked.field
        ))
    };
    let value = &asked.value;
    let fits = |value: &Value| match kind {
        FieldKind::Text | FieldKind::Reference => value.is_string(),
        FieldKind::Number { .. } => value.is_number(),
        FieldKind::Boolean => value.is_boolean(),
        FieldKind::DateTime | FieldKind::Opaque => false,
    };
    let bound = || match (kind, value) {
        (FieldKind::Number { .. }, Value::Number(number)) => Ok(Comparable::Number(number.clone())),
        (FieldKind::DateTime, Value::String(text)) => moment(text).map(Comparable::DateTime),
        _ => Err(unusable()),
    };
    let held = |condition| {
        Restriction::Field(FieldRestriction {
            name: field.clone(),
            quantifier: Quantifier::Any,
            condition,
        })
    };
    if kind == FieldKind::Opaque {
        return Err(unusable());
    }
    Ok(match asked.op {
        Op::Missing => held(Condition::IsNull),
        Op::Present => held(Condition::IsNotNull),
        // A moment is the same however it is written.
        Op::Eq | Op::Ne if kind == FieldKind::DateTime => {
            let same = Restriction::AllOf(vec![
                held(Condition::Gte(bound()?)),
                held(Condition::Lte(bound()?)),
            ]);
            if asked.op == Op::Eq {
                same
            } else {
                Restriction::Not(Box::new(same))
            }
        }
        Op::Eq if fits(value) => held(Condition::Eq(value.clone())),
        Op::Ne if fits(value) => held(Condition::Ne(value.clone())),
        Op::In => match value {
            Value::Array(values) if values.iter().all(fits) => held(Condition::In(values.clone())),
            _ => return Err(unusable()),
        },
        Op::Lt => held(Condition::Lt(bound()?)),
        Op::Lte => held(Condition::Lte(bound()?)),
        Op::Gt => held(Condition::Gt(bound()?)),
        Op::Gte => held(Condition::Gte(bound()?)),
        // The entity store finds text whole or anywhere in a value, not at its start.
        Op::Eq | Op::Ne | Op::StartsWith => return Err(unusable()),
    })
}

/// Items that name term `id` in one of their references to terms.
fn has_term(subtypes: &[Subtype], id: &str) -> ServiceResult<Restriction> {
    let mut fields: Vec<&Identifier> = subtypes
        .iter()
        .flat_map(|subtype| &subtype.fields)
        .filter(|field| {
            field.field_type.as_str() == "entity_reference"
                && field.settings.get("target_type").and_then(Value::as_str)
                    == Some(crate::terms::TERM)
        })
        .map(|field| &field.name)
        .collect();
    fields.sort();
    fields.dedup();
    let named = |field: &Identifier| {
        Restriction::Field(FieldRestriction {
            name: field.clone(),
            quantifier: Quantifier::Any,
            condition: Condition::Eq(Value::from(id)),
        })
    };
    Ok(Restriction::AnyOf(fields.into_iter().map(named).collect()))
}

fn within(
    range: &TimeRange,
    bounded: fn(TimeBound) -> Restriction,
) -> ServiceResult<Vec<Restriction>> {
    let mut out = Vec::new();
    for (end, op) in [(&range.from, TimeOp::Gte), (&range.to, TimeOp::Lt)] {
        if let Some(end) = end {
            out.push(bounded(TimeBound {
                op,
                at: moment(end)?,
            }));
        }
    }
    Ok(out)
}

pub(crate) async fn run(
    ctx: &AppContext,
    plugin: &Identifier,
    person: Option<&Person<'_>>,
    entity_type: &Identifier,
    asked: ItemQuery,
) -> ServiceResult<ItemPage> {
    let mut asked = asked;
    if person.is_some_and(|person| person.published) {
        if asked.status == Some(false) {
            return Ok(ItemPage::default());
        }
        asked.status = Some(true);
    }
    let whose = person.map(|person| scope(plugin, person, entity_type, &asked));
    let whose = whose.transpose()?;
    let offset = match (&asked.cursor, &whose) {
        (None, _) => 0,
        (Some(cursor), Some(whose)) => resume(ctx, whose, cursor).await?,
        (Some(cursor), None) => cursor
            .parse::<u64>()
            .ok()
            .filter(|offset| *offset <= MAX_OFFSET)
            .ok_or_else(|| ServiceError::invalid("the cursor is not one this host made"))?,
    };
    let limit = asked.limit.unwrap_or(DEFAULT_LIMIT);
    let subtypes = subtypes(ctx, person, entity_type, &asked.subtypes).await?;
    if subtypes.is_empty() {
        return Ok(ItemPage::default());
    }
    let by_field = !asked.fields.is_empty()
        || !asked.terms.is_empty()
        || matches!(asked.order, Some(ItemOrder::Field { .. }));
    if let Some(person) = person {
        let hides = |subtype| ctx.display.field_access_hooked(subtype);
        if by_field && subtypes.iter().any(hides) {
            return Err(ServiceError::denied(
                "some fields are hidden from people: they cannot be filtered by",
            ));
        }
        let own = person.principal.user_id();
        if asked
            .author
            .as_deref()
            .is_some_and(|author| item_id(author) != own)
            && !crate::items::may_list_users(&person.principal)
        {
            return Err(ServiceError::denied("they may not see who wrote what"));
        }
    }
    let context = match person {
        Some(person) => crate::access::query_context(&person.principal, entity_type),
        None => crate::access::plugin_context(plugin),
    };
    let mut query = EntityQuery::new(entity_type.clone())
        .subtypes(subtypes.iter().map(|subtype| subtype.name.clone()))
        .with_context(context);
    if let Some(status) = asked.status {
        query = query.status(status);
    }
    if let Some(text) = &asked.title_contains {
        query = query.title_contains(text);
    }
    if let Some(author) = &asked.author {
        // An id that is no account's wrote nothing.
        query = query.owner(item_id(author).unwrap_or(Uuid::nil()));
    }
    if let Some(language) = &asked.language {
        query = query.languages([language.clone()]);
    }
    let mut held = Vec::new();
    for asked in &asked.fields {
        held.push(condition(kind(&subtypes, &asked.field)?, asked)?);
    }
    for term in &asked.terms {
        held.push(has_term(&subtypes, term)?);
    }
    if let Some(range) = &asked.created {
        held.extend(within(range, Restriction::Created)?);
    }
    if let Some(range) = &asked.changed {
        held.extend(within(range, Restriction::Updated)?);
    }
    if let Some(stage) = asked.stage {
        let shown = Restriction::Stages(vec![stage.clone()]);
        // That a published item has a version waiting is told to editors only.
        held.push(match person {
            Some(_) => shown,
            None => Restriction::AnyOf(vec![shown, Restriction::PendingStages(vec![stage])]),
        });
    }
    for restriction in held {
        query = query.restrict(restriction);
    }
    let direction = if asked.descending {
        Direction::Desc
    } else {
        Direction::Asc
    };
    let places = match &asked.order {
        Some(ItemOrder::Position { list }) => {
            Some(order::positions(ctx, plugin, entity_type, list).await?)
        }
        _ => None,
    };
    let query = match &asked.order {
        None | Some(ItemOrder::Position { .. }) => query,
        Some(ItemOrder::Title {}) => query.sort(SortKey::Title, direction),
        Some(ItemOrder::Created {}) => query.sort(SortKey::CreatedAt, direction),
        Some(ItemOrder::Changed {}) => query.sort(SortKey::UpdatedAt, direction),
        Some(ItemOrder::Field { field }) => {
            if !kind(&subtypes, field)?.sortable() {
                return Err(ServiceError::invalid(format!("`{field}` has no order")));
            }
            query.sort(SortKey::Field(name(field)?), direction)
        }
    };
    let found = Found {
        ctx,
        query,
        places,
        descending: asked.descending,
    };
    if let (Some(person), Some(whose)) = (person, whose) {
        return visible(&found, person, &whose, offset, limit).await;
    }
    let mut items = found.at(offset, limit + 1).await?;
    let page = usize::try_from(limit).unwrap_or(usize::MAX);
    let next = (items.len() > page).then(|| (offset + u64::from(limit)).to_string());
    items.truncate(page);
    Ok(ItemPage {
        items: items.iter().map(json).collect::<Result<_, _>>()?,
        next,
    })
}

/// What a query finds, in its order, from any place on.
struct Found<'a> {
    ctx: &'a AppContext,
    query: EntityQuery,
    places: Option<BTreeMap<Uuid, i64>>,
    descending: bool,
}

impl Found<'_> {
    async fn at(&self, offset: u64, limit: u32) -> ServiceResult<Vec<Entity>> {
        let query = self.query.clone();
        match &self.places {
            Some(places) => placed(self.ctx, query, places, self.descending, offset, limit).await,
            None => {
                let page = query.offset(offset).limit(limit);
                Ok(self.ctx.entities.query(&page).await?.items)
            }
        }
    }
}

/// Times one call looks further when access hooks hide what the query found.
const MAX_ROUNDS: usize = 10;

/// One page of what `person` may see, from `offset` on. It is short, with a `next`, only when
/// hooks hid hundreds of items in a row.
async fn visible(
    found: &Found<'_>,
    person: &Person<'_>,
    whose: &[u8],
    offset: u64,
    limit: u32,
) -> ServiceResult<ItemPage> {
    let ctx = found.ctx;
    let page = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut items = Vec::new();
    let mut at = offset;
    for round in 0..MAX_ROUNDS {
        // Usually nothing is hidden and the first look is enough.
        let wanted = if round == 0 { limit + 1 } else { MAX_LIMIT };
        let looked = found.at(at, wanted).await?;
        let ids: Vec<Uuid> = looked.iter().map(|item| item.id).collect();
        let stored = ctx.entities.get_many_raw(&ids).await?;
        for (place, item) in (at..).zip(&looked) {
            let raw = stored.iter().find(|raw| raw.id == item.id);
            let Some(raw) = raw else { continue };
            if !person.sees(raw).await? {
                continue;
            }
            if items.len() == page {
                let next = Some(seal(ctx, whose, place).await?);
                return Ok(ItemPage { items, next });
            }
            items.push(person.shown(item, raw).await?);
        }
        let all = looked.len() < usize::try_from(wanted).unwrap_or(usize::MAX);
        at += looked.len() as u64;
        if all || at > MAX_OFFSET {
            return Ok(ItemPage { items, next: None });
        }
    }
    let next = Some(seal(ctx, whose, at).await?);
    Ok(ItemPage { items, next })
}

const CURSOR: &[u8] = b"corlith-plugin-content-cursor-v1";
const CURSOR_KEY: &str = "content_cursor_key";

async fn cursor_key(ctx: &AppContext) -> ServiceResult<SealingKey> {
    Ok(crate::governance::site_key(
        ctx,
        crate::plugin_secrets::KEY_NAMESPACE,
        CURSOR_KEY,
        SealingKey::from_hex,
        SealingKey::generate,
        SealingKey::to_hex,
    )
    .await?)
}

/// What a person's cursor is bound to: the package, who is looking and the whole query but its
/// limit. In another query its place would tell how much of that one is hidden.
fn scope(
    plugin: &Identifier,
    person: &Person<'_>,
    entity_type: &Identifier,
    asked: &ItemQuery,
) -> ServiceResult<Vec<u8>> {
    let query = ItemQuery {
        cursor: None,
        limit: None,
        ..asked.clone()
    };
    let bound = serde_json::json!([
        plugin,
        entity_type,
        person.principal.user_id(),
        person.published,
        query
    ]);
    Ok(serde_json::to_vec(&bound).map_err(corlith_core::Error::internal)?)
}

async fn seal(ctx: &AppContext, whose: &[u8], place: u64) -> ServiceResult<String> {
    let key = cursor_key(ctx).await?;
    // Eight bytes whatever the place, so the length tells nothing of it.
    let sealed = key.seal(CURSOR, whose, &place.to_be_bytes())?;
    Ok(hex::encode(sealed))
}

async fn resume(ctx: &AppContext, whose: &[u8], cursor: &str) -> ServiceResult<u64> {
    let key = cursor_key(ctx).await?;
    hex::decode(cursor)
        .ok()
        .and_then(|sealed| key.open(CURSOR, whose, &sealed))
        .and_then(|place| Some(u64::from_be_bytes(place.try_into().ok()?)))
        .filter(|place| *place <= MAX_OFFSET)
        .ok_or_else(|| ServiceError::invalid("the cursor is not one this host made for this query"))
}

/// One page in the order of a list: the items that have a place in it, items of one place by
/// title, then every other by title.
async fn placed(
    ctx: &AppContext,
    query: EntityQuery,
    places: &BTreeMap<Uuid, i64>,
    descending: bool,
    offset: u64,
    limit: u32,
) -> ServiceResult<Vec<Entity>> {
    let ids: Vec<Uuid> = places.keys().copied().collect();
    let mut first: Vec<Entity> = Vec::new();
    for chunk in ids.chunks(corlith_entity::MAX_LIMIT as usize) {
        let some = query
            .clone()
            .restrict(Restriction::Ids(chunk.to_vec()))
            .limit(corlith_entity::MAX_LIMIT);
        first.extend(ctx.entities.query(&some).await?.items);
    }
    first.sort_by_cached_key(|item| {
        let place = places.get(&item.id).copied().unwrap_or(i64::MAX);
        let place = if descending { -place } else { place };
        (place, item.title.to_lowercase(), item.id)
    });
    let ahead = first.len() as u64;
    let start = usize::try_from(offset).unwrap_or(usize::MAX);
    let wanted = limit as usize;
    let mut page: Vec<Entity> = first.into_iter().skip(start).take(wanted).collect();
    let missing = wanted - page.len();
    if missing > 0 {
        let others = query
            .restrict(Restriction::Not(Box::new(Restriction::Ids(ids))))
            .sort(SortKey::Title, Direction::Asc)
            .offset(offset.saturating_sub(ahead))
            .limit(u32::try_from(missing).unwrap_or(limit));
        page.extend(ctx.entities.query(&others).await?.items);
    }
    Ok(page)
}
