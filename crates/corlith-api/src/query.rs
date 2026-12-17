//! List parameters of `GET /api/v1/types/{type}/items`, checked against the content type.
//!
//! | Parameter | Meaning |
//! |---|---|
//! | `limit` | items per page, 1–[`MAX_PAGE`] (default [`DEFAULT_PAGE`]) |
//! | `cursor` | the `next_cursor` of the previous page (same other parameters) |
//! | `order` | up to [`MAX_ORDER`] keys `key:asc` / `key:desc`, comma-separated: `title`, `created_at`, `updated_at` or a sortable field (default `created_at:desc`) |
//! | `select` | the members to return: `title`, `published`, `owner`, `created_at`, `updated_at` and field names (`id`, `type`, `revision`, `editable` and the kernel's `language`, `languages` and `translation` always come) |
//! | `expand` | up to [`MAX_EXPAND`] reference fields whose items to return beside the page (`expanded`) |
//! | `where.<name>.<op>` | a condition, up to [`MAX_FILTERS`]; see below |
//! | `language` | the language items are shown in (resolved by the kernel, which hands every operation exactly one, so the cursor is bound to it) |
//!
//! Conditions and sort orders apply to each item's original (its own language's values);
//! the kernel then shows each item in the request's language.
//!
//! Conditions (`where.<name>.<op>=<value>`): `title.contains`, `published.eq` (`true` or
//! `false`), `owner.eq=me` (the caller's own items), and on fields by type —
//! text, long text, email, URL and list fields: `eq`, `ne`, `in`, `contains`; integer and
//! decimal fields: `eq`, `ne`, `in`, `gt`, `gte`, `lt`, `lte`; boolean fields: `eq`, `ne`;
//! date-and-time fields: `gt`, `gte`, `lt`, `lte` (RFC 3339); reference fields: `eq`, `ne`,
//! `in` (item ids); every field also `is_null` and `is_not_null` (value `true`). `in` takes up
//! to [`MAX_IN_VALUES`] comma-separated values. Formatted text, JSON, file and image fields
//! (and field types this crate does not know) cannot be filtered or sorted on: their stored
//! form is not what every caller is shown (a formatted text's source goes only to those who
//! may edit the item).
//!
//! Everything unknown, repeated or out of bounds is refused ([`Code::InvalidQuery`]), never
//! ignored. Conditions only ever narrow the listing, which the kernel then restricts to what
//! the caller may view **in the database**, so a filter can never count or reveal an item
//! the caller cannot see.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use corlith_core::{Identifier, msg};
use corlith_entity::{
    Comparable, Condition, Direction, EntityQuery, Restriction, SortKey, Subtype,
};
use serde_json::{Number, Value};
use uuid::Uuid;

use crate::cursor;
use crate::error::ApiError;

/// Items per page when `limit` is not given.
pub const DEFAULT_PAGE: u32 = 20;
/// Most items per page.
pub const MAX_PAGE: u32 = 100;
/// Furthest position a cursor may hold (deep offsets cost the database; filter instead).
pub const MAX_OFFSET: u64 = 10_000;
/// Most `where.…` conditions.
pub const MAX_FILTERS: usize = 8;
/// Most values of one `in` condition.
pub const MAX_IN_VALUES: usize = 50;
/// Longest value of a condition, in characters.
pub const MAX_VALUE_CHARS: usize = 256;
/// Most `order` keys.
pub const MAX_ORDER: usize = 2;
/// Most `expand` fields.
pub const MAX_EXPAND: usize = 3;
/// Most `select` members.
pub const MAX_SELECT: usize = 64;
/// Most query parameters at all.
pub const MAX_PARAMS: usize = 32;

/// The members an item always has, whatever `select` says.
pub const ALWAYS: [&str; 4] = ["id", "type", "revision", "editable"];
/// The item's own members `select` may name.
pub const PROPERTIES: [&str; 5] = ["title", "published", "owner", "created_at", "updated_at"];

/// How a field type may be filtered and sorted: the one classification the listing builder
/// shares (`corlith_entity::FieldKind`).
pub use corlith_entity::FieldKind as Kind;

/// One condition of a listing.
#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    TitleContains(String),
    Published(bool),
    /// Items owned by the caller (`owner.eq=me`).
    OwnedByCaller,
    Field {
        name: Identifier,
        condition: Condition,
    },
}

/// A sort key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrderKey {
    Title,
    CreatedAt,
    UpdatedAt,
    Field(Identifier),
}

/// What `select` kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub properties: BTreeSet<String>,
    pub fields: BTreeSet<String>,
}

impl Selection {
    pub fn keeps_property(&self, name: &str) -> bool {
        self.properties.contains(name)
    }

    pub fn keeps_field(&self, name: &str) -> bool {
        self.fields.contains(name)
    }
}

/// A checked list request.
#[derive(Debug, Clone, PartialEq)]
pub struct ListRequest {
    pub limit: u32,
    pub offset: u64,
    pub filters: Vec<Filter>,
    pub order: Vec<(OrderKey, Direction)>,
    pub select: Option<Selection>,
    pub expand: Vec<Identifier>,
    fingerprint: String,
}

/// Read and check the single-valued parameter `key`.
fn single<'a>(
    params: &'a BTreeMap<&str, Vec<&'a str>>,
    key: &str,
) -> Result<Option<&'a str>, ApiError> {
    match params.get(key).map(Vec::as_slice) {
        None => Ok(None),
        Some([value]) => Ok(Some(value)),
        Some(_) => Err(ApiError::query(msg!("api-query-once", key = key))),
    }
}

fn list(value: &str) -> Vec<&str> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect()
}

fn too_long(value: &str) -> bool {
    value.chars().count() > MAX_VALUE_CHARS
}

/// The field `name` of `subtype`, if it has one.
fn field_kind(subtype: &Subtype, name: &str) -> Option<(Identifier, Kind)> {
    subtype
        .fields
        .iter()
        .find(|field| field.name.as_str() == name)
        .map(|field| (field.name.clone(), Kind::of(field.field_type.as_str())))
}

fn number(value: &str, integer: bool, key: &str) -> Result<Number, ApiError> {
    let number: Number = serde_json::from_str(value.trim())
        .map_err(|_| ApiError::query(msg!("api-query-not-number", key = key, value = value)))?;
    if integer && number.as_i64().is_none() {
        return Err(ApiError::query(msg!(
            "api-query-not-whole",
            key = key,
            value = value
        )));
    }
    Ok(number)
}

/// One scalar of a condition on a field of `kind`.
fn scalar(kind: Kind, value: &str, key: &str) -> Result<Value, ApiError> {
    match kind {
        Kind::Text => Ok(Value::String(value.to_owned())),
        Kind::Number { integer } => Ok(Value::Number(number(value, integer, key)?)),
        Kind::Boolean => match value {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(ApiError::query(msg!("api-query-boolean", key = key))),
        },
        Kind::Reference => Uuid::try_parse(value.trim())
            .map(|id| Value::String(id.to_string()))
            .map_err(|_| ApiError::query(msg!("api-query-not-id", key = key, value = value))),
        Kind::DateTime | Kind::Opaque => {
            Err(ApiError::query(msg!("api-query-not-condition", key = key)))
        }
    }
}

/// The bound of a `gt`/`gte`/`lt`/`lte` condition.
fn bound(kind: Kind, value: &str, key: &str) -> Result<Comparable, ApiError> {
    match kind {
        Kind::Number { integer } => Ok(Comparable::Number(number(value, integer, key)?)),
        Kind::DateTime => DateTime::parse_from_rfc3339(value.trim())
            .map(|at| Comparable::DateTime(at.with_timezone(&Utc)))
            .map_err(|_| ApiError::query(msg!("api-query-not-moment", key = key, value = value))),
        _ => Err(ApiError::query(msg!("api-query-not-condition", key = key))),
    }
}

fn condition(kind: Kind, op: &str, value: &str, key: &str) -> Result<Condition, ApiError> {
    if !kind.operators().contains(&op) {
        return Err(ApiError::query(match kind.operators() {
            [] => msg!("api-query-no-conditions", key = key),
            ops => msg!(
                "api-query-takes-conditions",
                key = key,
                operators = ops.join(", ")
            ),
        }));
    }
    Ok(match op {
        "eq" => Condition::Eq(scalar(kind, value, key)?),
        "ne" => Condition::Ne(scalar(kind, value, key)?),
        "contains" => Condition::Contains(value.to_owned()),
        "in" => {
            let items = list(value);
            if items.is_empty() || items.len() > MAX_IN_VALUES {
                return Err(ApiError::query(msg!(
                    "api-query-in-values",
                    key = key,
                    max = MAX_IN_VALUES
                )));
            }
            Condition::In(
                items
                    .into_iter()
                    .map(|item| scalar(kind, item, key))
                    .collect::<Result<_, _>>()?,
            )
        }
        "gt" => Condition::Gt(bound(kind, value, key)?),
        "gte" => Condition::Gte(bound(kind, value, key)?),
        "lt" => Condition::Lt(bound(kind, value, key)?),
        "lte" => Condition::Lte(bound(kind, value, key)?),
        "is_null" | "is_not_null" => {
            if !matches!(value, "" | "true") {
                return Err(ApiError::query(msg!("api-query-takes-true", key = key)));
            }
            if op == "is_null" {
                Condition::IsNull
            } else {
                Condition::IsNotNull
            }
        }
        _ => return Err(ApiError::query(msg!("api-query-not-condition", key = key))),
    })
}

/// The condition `where.<name>.<op>=<value>` on `subtype`.
fn filter(subtype: &Subtype, rest: &str, value: &str) -> Result<Filter, ApiError> {
    let key = format!("where.{rest}");
    if too_long(value) {
        return Err(ApiError::query(msg!(
            "api-query-value-too-long",
            key = key.as_str(),
            max = MAX_VALUE_CHARS
        )));
    }
    let (name, op) = rest.split_once('.').ok_or_else(|| {
        ApiError::query(msg!(
            "api-query-filter-form",
            key = key.as_str(),
            syntax = "where.<name>.<operator>"
        ))
    })?;
    match (name, op) {
        ("title", "contains") => return Ok(Filter::TitleContains(value.to_owned())),
        ("published", "eq") => {
            return match value {
                "true" => Ok(Filter::Published(true)),
                "false" => Ok(Filter::Published(false)),
                _ => Err(ApiError::query(msg!("api-query-boolean", key = key))),
            };
        }
        ("owner", "eq") => {
            return if value == "me" {
                Ok(Filter::OwnedByCaller)
            } else {
                Err(ApiError::query(msg!(
                    "api-query-only-me",
                    key = key.as_str()
                )))
            };
        }
        ("title" | "published" | "owner", _) => {
            return Err(ApiError::query(msg!(
                "api-query-property-operator",
                key = key.as_str()
            )));
        }
        _ => {}
    }
    let (name, kind) = field_kind(subtype, name).ok_or_else(|| {
        ApiError::query(msg!("api-query-no-field", key = key.as_str(), name = name))
    })?;
    Ok(Filter::Field {
        condition: condition(kind, op, value, &key)?,
        name,
    })
}

fn order(subtype: &Subtype, value: &str) -> Result<Vec<(OrderKey, Direction)>, ApiError> {
    let keys = list(value);
    if keys.is_empty() || keys.len() > MAX_ORDER {
        return Err(ApiError::query(msg!(
            "api-query-order-count",
            max = MAX_ORDER
        )));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(keys.len());
    for item in keys {
        let (name, direction) = match item.split_once(':') {
            Some((name, "asc")) => (name, Direction::Asc),
            Some((name, "desc")) => (name, Direction::Desc),
            _ => {
                return Err(ApiError::query(msg!(
                    "api-query-order-form",
                    item = item,
                    syntax = "<key>:asc or <key>:desc"
                )));
            }
        };
        if !seen.insert(name) {
            return Err(ApiError::query(msg!("api-query-order-twice", name = name)));
        }
        let key = match name {
            "title" => OrderKey::Title,
            "created_at" => OrderKey::CreatedAt,
            "updated_at" => OrderKey::UpdatedAt,
            _ => match field_kind(subtype, name) {
                Some((name, kind)) if kind.sortable() => OrderKey::Field(name),
                Some(_) => {
                    return Err(ApiError::query(msg!(
                        "api-query-order-unsortable",
                        name = name
                    )));
                }
                None => {
                    return Err(ApiError::query(msg!(
                        "api-query-order-unknown",
                        name = name
                    )));
                }
            },
        };
        out.push((key, direction));
    }
    Ok(out)
}

fn selection(subtype: &Subtype, value: &str) -> Result<Selection, ApiError> {
    let names = list(value);
    if names.is_empty() || names.len() > MAX_SELECT {
        return Err(ApiError::query(msg!(
            "api-query-select-count",
            max = MAX_SELECT
        )));
    }
    let mut selection = Selection::default();
    for name in names {
        if ALWAYS.contains(&name) {
            continue;
        }
        if PROPERTIES.contains(&name) {
            selection.properties.insert(name.to_owned());
        } else if subtype
            .fields
            .iter()
            .any(|field| field.name.as_str() == name)
        {
            selection.fields.insert(name.to_owned());
        } else {
            return Err(ApiError::query(msg!(
                "api-query-select-unknown",
                name = name
            )));
        }
    }
    Ok(selection)
}

fn expand(subtype: &Subtype, value: &str) -> Result<Vec<Identifier>, ApiError> {
    let names = list(value);
    if names.is_empty() || names.len() > MAX_EXPAND {
        return Err(ApiError::query(msg!(
            "api-query-expand-count",
            max = MAX_EXPAND
        )));
    }
    let mut out: Vec<Identifier> = Vec::new();
    for name in names {
        match field_kind(subtype, name) {
            Some((name, Kind::Reference)) => {
                if !out.contains(&name) {
                    out.push(name);
                }
            }
            Some(_) => {
                return Err(ApiError::query(msg!(
                    "api-query-expand-not-reference",
                    name = name
                )));
            }
            None => {
                return Err(ApiError::query(msg!(
                    "api-query-expand-unknown",
                    name = name
                )));
            }
        }
    }
    Ok(out)
}

/// `select` and `expand` of a single-item read (`GET …/items/{id}`): no other parameter.
pub fn read_options(
    subtype: &Subtype,
    pairs: &[(String, String)],
) -> Result<(Option<Selection>, Vec<Identifier>), ApiError> {
    let params = group(pairs)?;
    for key in params.keys() {
        if !matches!(*key, "select" | "expand" | crate::LANGUAGE_PARAM) {
            return Err(ApiError::query(msg!("api-query-unknown-param", key = *key)));
        }
    }
    let select = single(&params, "select")?
        .map(|value| selection(subtype, value))
        .transpose()?;
    let expand = single(&params, "expand")?
        .map(|value| expand(subtype, value))
        .transpose()?
        .unwrap_or_default();
    Ok((select, expand))
}

/// The pairs grouped by key (bounded).
fn group(pairs: &[(String, String)]) -> Result<BTreeMap<&str, Vec<&str>>, ApiError> {
    if pairs.len() > MAX_PARAMS {
        return Err(ApiError::query(msg!(
            "api-query-params-count",
            max = MAX_PARAMS
        )));
    }
    let mut params: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (key, value) in pairs {
        params.entry(key.as_str()).or_default().push(value.as_str());
    }
    Ok(params)
}

/// The cursor-less pagination of other lists (users, tokens): `limit` and `cursor` only.
pub fn page(pairs: &[(String, String)], allowed: &[&str]) -> Result<(u32, u64), ApiError> {
    let params = group(pairs)?;
    for key in params.keys() {
        if !matches!(*key, "limit" | "cursor" | crate::LANGUAGE_PARAM) && !allowed.contains(key) {
            return Err(ApiError::query(msg!("api-query-unknown-param", key = *key)));
        }
    }
    let limit = limit(&params)?;
    let offset = match single(&params, "cursor")? {
        Some(value) => cursor::decode(value, &cursor::fingerprint(pairs))?,
        None => 0,
    };
    Ok((limit, offset))
}

fn limit(params: &BTreeMap<&str, Vec<&str>>) -> Result<u32, ApiError> {
    match single(params, "limit")? {
        None => Ok(DEFAULT_PAGE),
        Some(value) => match value.parse::<u32>() {
            Ok(limit) if (1..=MAX_PAGE).contains(&limit) => Ok(limit),
            _ => Err(ApiError::query(msg!("api-query-limit", max = MAX_PAGE))),
        },
    }
}

impl ListRequest {
    /// Check `pairs` (the query string, in order) against `subtype`.
    pub fn parse(subtype: &Subtype, pairs: &[(String, String)]) -> Result<Self, ApiError> {
        let params = group(pairs)?;
        let mut filters = Vec::new();
        for (key, values) in &params {
            match *key {
                "limit" | "cursor" | "order" | "select" | "expand" | crate::LANGUAGE_PARAM => {}
                _ => {
                    let Some(rest) = key.strip_prefix("where.") else {
                        return Err(ApiError::query(msg!("api-query-unknown-param", key = *key)));
                    };
                    let [value] = values.as_slice() else {
                        return Err(ApiError::query(msg!("api-query-once", key = *key)));
                    };
                    filters.push(filter(subtype, rest, value)?);
                }
            }
        }
        if filters.len() > MAX_FILTERS {
            return Err(ApiError::query(msg!(
                "api-query-filters-count",
                max = MAX_FILTERS
            )));
        }
        let fingerprint = cursor::fingerprint(pairs);
        let offset = match single(&params, "cursor")? {
            Some(value) => cursor::decode(value, &fingerprint)?,
            None => 0,
        };
        Ok(Self {
            limit: limit(&params)?,
            offset,
            filters,
            order: single(&params, "order")?
                .map(|value| order(subtype, value))
                .transpose()?
                .unwrap_or_default(),
            select: single(&params, "select")?
                .map(|value| selection(subtype, value))
                .transpose()?,
            expand: single(&params, "expand")?
                .map(|value| expand(subtype, value))
                .transpose()?
                .unwrap_or_default(),
            fingerprint,
        })
    }

    /// The query of this request over `subtype`'s items. `caller` is the account asking
    /// (`owner.eq=me` matches nothing without one). The kernel adds the caller's access
    /// restriction before running it.
    pub fn to_query(&self, subtype: &Subtype, caller: Option<Uuid>) -> EntityQuery {
        let mut query = EntityQuery::new(subtype.entity_type.clone()).subtype(subtype.name.clone());
        for filter in &self.filters {
            query = match filter {
                Filter::TitleContains(text) => query.title_contains(text.clone()),
                Filter::Published(published) => query.status(*published),
                Filter::OwnedByCaller => match caller {
                    Some(id) => query.owner(id),
                    None => query.restrict(Restriction::Ids(Vec::new())),
                },
                Filter::Field { name, condition } => query.field(name.clone(), condition.clone()),
            };
        }
        let order = if self.order.is_empty() {
            vec![(OrderKey::CreatedAt, Direction::Desc)]
        } else {
            self.order.clone()
        };
        for (key, direction) in order {
            let key = match key {
                OrderKey::Title => SortKey::Title,
                OrderKey::CreatedAt => SortKey::CreatedAt,
                OrderKey::UpdatedAt => SortKey::UpdatedAt,
                OrderKey::Field(name) => SortKey::Field(name),
            };
            query = query.sort(key, direction);
        }
        query.offset(self.offset).limit(self.limit)
    }

    /// Whether a condition or a sort key names a field (not only the item's own members).
    pub fn uses_fields(&self) -> bool {
        self.filters
            .iter()
            .any(|filter| matches!(filter, Filter::Field { .. }))
            || self
                .order
                .iter()
                .any(|(key, _)| matches!(key, OrderKey::Field(_)))
    }

    /// The cursor of the page after one of `returned` items out of `total`, if any follows
    /// (and the position stays within [`MAX_OFFSET`]).
    pub fn next_cursor(&self, returned: usize, total: u64) -> Option<String> {
        next_cursor(&self.fingerprint, self.offset, returned, total)
    }
}

/// The cursor after a page at `offset` of `returned` items out of `total`.
pub fn next_cursor(fingerprint: &str, offset: u64, returned: usize, total: u64) -> Option<String> {
    let next = offset.saturating_add(u64::try_from(returned).unwrap_or(u64::MAX));
    (returned > 0 && next < total && next <= MAX_OFFSET).then(|| cursor::encode(next, fingerprint))
}

#[cfg(test)]
mod tests {
    use corlith_entity::FieldDefinition;
    use serde_json::json;

    use super::*;
    use crate::error::Code;

    fn name(value: &str) -> Identifier {
        Identifier::new(value).expect("valid")
    }

    fn subtype() -> Subtype {
        let mut subtype = Subtype::new(name("content"), name("article"), "Article");
        for (field, kind) in [
            ("subtitle", "text"),
            ("rating", "integer"),
            ("price", "decimal"),
            ("featured", "boolean"),
            ("due", "datetime"),
            ("related", "entity_reference"),
            ("body", "formatted_text"),
            ("meta", "json"),
            ("photo", "image"),
        ] {
            subtype = subtype.with_field(FieldDefinition::new(name(field), field, name(kind)));
        }
        subtype
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn parse(items: &[(&str, &str)]) -> Result<ListRequest, ApiError> {
        ListRequest::parse(&subtype(), &pairs(items))
    }

    #[test]
    fn defaults() {
        let request = parse(&[]).expect("valid");
        assert_eq!(request.limit, DEFAULT_PAGE);
        assert_eq!(request.offset, 0);
        assert!(
            request.filters.is_empty() && request.select.is_none() && request.expand.is_empty()
        );
        assert_eq!(request.next_cursor(0, 10), None);
        assert!(request.next_cursor(20, 30).is_some());
        assert_eq!(request.next_cursor(20, 20), None);
    }

    #[test]
    fn typed_conditions() {
        let request = parse(&[
            ("where.title.contains", "rust"),
            ("where.published.eq", "true"),
            ("where.owner.eq", "me"),
            ("where.subtitle.in", "a, b"),
            ("where.rating.gte", "3"),
            ("where.price.lt", "9.5"),
            ("where.due.lt", "2026-01-01T00:00:00Z"),
            ("where.related.eq", "0190F0D2-6C6A-7000-8000-000000000001"),
        ])
        .expect("valid");
        assert_eq!(request.filters.len(), 8);
        assert!(request.uses_fields());
        assert!(
            !parse(&[("where.title.contains", "x"), ("order", "title:asc")])
                .expect("valid")
                .uses_fields()
        );
        assert!(parse(&[("where.featured.eq", "false")]).is_ok());
        assert!(request.filters.contains(&Filter::Field {
            name: name("subtitle"),
            condition: Condition::In(vec![json!("a"), json!("b")]),
        }));
        assert!(request.filters.contains(&Filter::Field {
            name: name("related"),
            condition: Condition::Eq(json!("0190f0d2-6c6a-7000-8000-000000000001")),
        }));
        assert!(request.filters.contains(&Filter::OwnedByCaller));
        assert!(parse(&[("where.rating.is_null", "true")]).is_ok());
    }

    #[test]
    fn opaque_fields_cannot_be_filtered_or_sorted() {
        for (key, value) in [
            ("where.body.contains", "secret"),
            ("where.body.eq", "x"),
            ("where.meta.eq", "x"),
            ("where.photo.is_null", "true"),
            ("order", "body:asc"),
            ("order", "meta:desc"),
            ("order", "related:asc"),
        ] {
            let error = parse(&[(key, value)]).expect_err("refused");
            assert_eq!(error.code, Code::InvalidQuery, "{key}={value}");
        }
    }

    #[test]
    fn everything_else_is_refused_not_ignored() {
        for items in [
            vec![("page", "2")],
            vec![("filter[title]", "x")],
            vec![("where.nope.eq", "x")],
            vec![("where.rating", "3")],
            vec![("where.rating.like", "3")],
            vec![("where.rating.gt", "three")],
            vec![("where.rating.eq", "1.5")],
            vec![("where.featured.eq", "yes")],
            vec![("where.due.gt", "tomorrow")],
            vec![("where.related.eq", "nope")],
            vec![("where.owner.eq", "00000000-0000-0000-0000-000000000000")],
            vec![("where.title.eq", "x")],
            vec![
                ("where.subtitle.contains", "a"),
                ("where.subtitle.contains", "b"),
            ],
            vec![("limit", "0")],
            vec![("limit", "101")],
            vec![("limit", "10"), ("limit", "20")],
            vec![("order", "title")],
            vec![("order", "title:up")],
            vec![("order", "title:asc,title:desc")],
            vec![("order", "title:asc,created_at:asc,updated_at:asc")],
            vec![("select", "nope")],
            vec![("expand", "subtitle")],
            vec![("expand", "nope")],
            vec![("cursor", "c1.forged")],
            vec![("where.subtitle.eq", &"x".repeat(MAX_VALUE_CHARS + 1))],
        ] {
            let error = parse(&items).expect_err("refused");
            assert!(
                matches!(error.code, Code::InvalidQuery | Code::InvalidCursor),
                "{items:?}: {error}"
            );
        }
        let many: Vec<(String, String)> = (0..=MAX_FILTERS)
            .map(|i| {
                (
                    format!(
                        "where.subtitle.{}",
                        ["eq", "ne", "contains", "in", "is_null", "is_not_null"][i % 6]
                    ),
                    format!("{i}"),
                )
            })
            .collect();
        assert!(ListRequest::parse(&subtype(), &many).is_err());
        let too_many_in = vec![(
            "where.rating.in".to_owned(),
            (0..=MAX_IN_VALUES)
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(","),
        )];
        assert!(ListRequest::parse(&subtype(), &too_many_in).is_err());
        let flood: Vec<(String, String)> = (0..=MAX_PARAMS)
            .map(|i| (format!("x{i}"), String::new()))
            .collect();
        assert!(ListRequest::parse(&subtype(), &flood).is_err());
    }

    #[test]
    fn order_select_expand_and_cursor() {
        let first = parse(&[
            ("order", "rating:desc,title:asc"),
            ("select", "title,rating,id"),
            ("expand", "related"),
            ("limit", "5"),
        ])
        .expect("valid");
        assert_eq!(
            first.order,
            vec![
                (OrderKey::Field(name("rating")), Direction::Desc),
                (OrderKey::Title, Direction::Asc)
            ]
        );
        let select = first.select.clone().expect("select");
        assert!(select.keeps_property("title") && select.keeps_field("rating"));
        assert!(!select.keeps_field("subtitle"));
        assert_eq!(first.expand, vec![name("related")]);
        let cursor = first.next_cursor(5, 12).expect("more");
        let second = parse(&[
            ("order", "rating:desc,title:asc"),
            ("select", "title,rating,id"),
            ("expand", "related"),
            ("limit", "7"),
            ("cursor", &cursor),
        ])
        .expect("same query, next page");
        assert_eq!(second.offset, 5);
        // The same cursor with other conditions is refused.
        let error = parse(&[("order", "title:asc"), ("cursor", &cursor)]).expect_err("other");
        assert_eq!(error.code, Code::InvalidCursor);
        // No cursor past the bound.
        assert_eq!(next_cursor("f", MAX_OFFSET, 1, u64::MAX), None);
    }

    #[test]
    fn a_cursor_is_bound_to_its_language() {
        let french = parse(&[("order", "title:asc"), ("language", "fr")]).expect("valid");
        let cursor = french.next_cursor(20, 50).expect("more");
        let next = parse(&[
            ("order", "title:asc"),
            ("language", "fr"),
            ("cursor", &cursor),
        ])
        .expect("same language");
        assert_eq!(next.offset, 20);
        let german = parse(&[
            ("order", "title:asc"),
            ("language", "de"),
            ("cursor", &cursor),
        ])
        .expect_err("another language");
        assert_eq!(german.code, Code::InvalidCursor);
        // Every reader takes the key.
        assert!(read_options(&subtype(), &pairs(&[("language", "fr")])).is_ok());
        assert!(page(&pairs(&[("language", "fr")]), &[]).is_ok());
    }

    #[test]
    fn read_options_take_select_and_expand_only() {
        let (select, expand) = read_options(
            &subtype(),
            &pairs(&[("select", "title"), ("expand", "related")]),
        )
        .expect("valid");
        assert!(select.is_some());
        assert_eq!(expand.len(), 1);
        assert!(read_options(&subtype(), &pairs(&[("limit", "5")])).is_err());
        assert_eq!(page(&pairs(&[("limit", "5")]), &[]).expect("page"), (5, 0));
        assert!(page(&pairs(&[("where.x.eq", "5")]), &[]).is_err());
        assert!(page(&pairs(&[("q", "a")]), &["q"]).is_ok());
    }

    #[test]
    fn the_query_carries_every_condition() {
        let request = parse(&[("where.owner.eq", "me"), ("where.rating.gt", "2")]).expect("valid");
        let without_caller = request.to_query(&subtype(), None);
        assert!(without_caller.restriction_size() > 0, "matches nothing");
        let with_caller = request.to_query(&subtype(), Some(Uuid::now_v7()));
        assert_eq!(with_caller.restriction_size(), 0);
        assert_eq!(with_caller.subtype_filter(), &[name("article")]);
    }
}
