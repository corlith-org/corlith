//! The entity query builder.
//!
//! # Injection safety
//!
//! Statements are sea-query trees; the only custom SQL comes from `corlith_db::json` and
//! `corlith_db::frag_with`, which accept static text only. Every caller-controlled input —
//! subtypes, owner, title search, field names, condition values, limit and offset — is a
//! bind parameter. Field names are [`Identifier`]s *and* are bound (as JSON paths or
//! keys), so not even a validated identifier is written into the SQL text.
//!
//! # Semantics
//!
//! Identical on every backend (pinned by `tests/conformance.rs`): see [`Condition`],
//! [`Quantifier`] and [`SortKey`], and the `corlith_db::json` module for how numbers and
//! text compare.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use corlith_core::{Error, Identifier, Result};
use corlith_db::Db;
use corlith_db::json::{self, Cmp, JsonDialect, Scalar, Test};
use corlith_db::sea_query::{
    Asterisk, Expr, ExprTrait, Func, JoinType, Order, Query, SelectStatement,
};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value, json};
use uuid::Uuid;

use crate::entity::{E, Entity, EntityRow, col, decode, fold, select_entities};
use crate::field_type::canonical_datetime;

/// Largest page a query may return.
pub const MAX_LIMIT: u32 = 200;
/// Page size when none is given.
pub const DEFAULT_LIMIT: u32 = 50;

/// One page of results.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Matches across all pages.
    pub total: u64,
    pub limit: u32,
    pub offset: u64,
}

/// A number or datetime to compare a field against.
#[derive(Debug, Clone, PartialEq)]
pub enum Comparable {
    /// Matches `integer` / `decimal` values (compared numerically).
    Number(Number),
    /// Matches `datetime` values (compared in canonical UTC form).
    DateTime(DateTime<Utc>),
}

impl Comparable {
    /// A float bound; `None` for NaN or infinity, which JSON cannot hold.
    pub fn float(value: f64) -> Option<Self> {
        Number::from_f64(value).map(Self::Number)
    }
}

impl From<i64> for Comparable {
    fn from(value: i64) -> Self {
        Self::Number(value.into())
    }
}

impl From<Number> for Comparable {
    fn from(value: Number) -> Self {
        Self::Number(value)
    }
}

impl From<DateTime<Utc>> for Comparable {
    fn from(value: DateTime<Utc>) -> Self {
        Self::DateTime(value)
    }
}

impl Comparable {
    fn to_json(&self) -> Value {
        match self {
            Self::Number(number) => Value::Number(number.clone()),
            Self::DateTime(at) => Value::String(canonical_datetime(at)),
        }
    }

    /// A JSON number, or an RFC 3339 string for a datetime.
    fn from_json(value: Value) -> std::result::Result<Self, String> {
        match value {
            Value::Number(number) => Ok(Self::Number(number)),
            Value::String(text) => DateTime::parse_from_rfc3339(&text)
                .map(|at| Self::DateTime(at.with_timezone(&Utc)))
                .map_err(|_| format!("`{text}` is not an RFC 3339 date and time")),
            other => Err(format!("cannot compare against {other}")),
        }
    }
}

/// A condition on one field.
///
/// By default ([`EntityQuery::field`], [`Quantifier::Any`]) a condition on a multi-valued
/// field matches when *any* of its values does; `Ne` and `IsNull` are the negations of `Eq`
/// and `IsNotNull` (no value equals / no value at all). Use
/// [`EntityQuery::field_quantified`] for [`Quantifier::All`] and [`Quantifier::None`].
///
/// JSON form (used by [`Restriction`]): `{"op": "eq", "value": …}` with `op` one of `eq`,
/// `ne`, `in` (value: array), `contains` (string), `gt`, `gte`, `lt`, `lte` (number, or an
/// RFC 3339 string for datetimes), `is_null`, `is_not_null` (no value).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ConditionRepr", into = "ConditionRepr")]
pub enum Condition {
    /// Typed equality with a scalar (`null`, boolean, number or string); comparing with an
    /// object or a list is a validation error. Text equality is exact (case-sensitive);
    /// numbers compare numerically (`1` equals `1.0`).
    Eq(Value),
    Ne(Value),
    /// Equal to any of these scalars (none: matches nothing).
    In(Vec<Value>),
    /// Case-insensitive substring match on text values (both sides lower-cased with Rust's
    /// Unicode `to_lowercase`). `%` and `_` are literal.
    Contains(String),
    Gt(Comparable),
    Gte(Comparable),
    Lt(Comparable),
    Lte(Comparable),
    /// The field is absent, `null` or an empty list.
    IsNull,
    IsNotNull,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConditionRepr {
    op: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    value: Value,
}

impl TryFrom<ConditionRepr> for Condition {
    type Error = String;

    fn try_from(repr: ConditionRepr) -> std::result::Result<Self, String> {
        let ConditionRepr { op, value } = repr;
        let no_value = |condition: Self, value: &Value| {
            if value.is_null() {
                Ok(condition)
            } else {
                Err(format!("`{op}` takes no value"))
            }
        };
        match op.as_str() {
            "eq" => Ok(Self::Eq(value)),
            "ne" => Ok(Self::Ne(value)),
            "in" => match value {
                Value::Array(values) => Ok(Self::In(values)),
                _ => Err("`in` needs an array value".to_owned()),
            },
            "contains" => match value {
                Value::String(text) => Ok(Self::Contains(text)),
                _ => Err("`contains` needs a string value".to_owned()),
            },
            "gt" => Comparable::from_json(value).map(Self::Gt),
            "gte" => Comparable::from_json(value).map(Self::Gte),
            "lt" => Comparable::from_json(value).map(Self::Lt),
            "lte" => Comparable::from_json(value).map(Self::Lte),
            "is_null" => no_value(Self::IsNull, &value),
            "is_not_null" => no_value(Self::IsNotNull, &value),
            other => Err(format!("unknown condition `{other}`")),
        }
    }
}

impl From<Condition> for ConditionRepr {
    fn from(condition: Condition) -> Self {
        let (op, value) = match condition {
            Condition::Eq(value) => ("eq", value),
            Condition::Ne(value) => ("ne", value),
            Condition::In(values) => ("in", Value::Array(values)),
            Condition::Contains(text) => ("contains", Value::String(text)),
            Condition::Gt(bound) => ("gt", bound.to_json()),
            Condition::Gte(bound) => ("gte", bound.to_json()),
            Condition::Lt(bound) => ("lt", bound.to_json()),
            Condition::Lte(bound) => ("lte", bound.to_json()),
            Condition::IsNull => ("is_null", Value::Null),
            Condition::IsNotNull => ("is_not_null", Value::Null),
        };
        Self {
            op: op.to_owned(),
            value,
        }
    }
}

/// How a [`Condition`] applies to the values of a (possibly multi-valued) field.
///
/// `All` and `None` look only at the values present: `All` holds vacuously for an empty
/// field (combine it with `IsNotNull` to require values) and `None` holds for one. Under
/// them `Ne` is the element test "this value differs", `IsNotNull` holds for every present
/// value and `IsNull` for none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quantifier {
    /// At least one value matches (see [`Condition`] for `Ne` and `IsNull`). The default.
    #[default]
    Any,
    /// Every value matches.
    All,
    /// No value matches.
    None,
}

/// How the values of a field type may be selected and ordered in listings (the web API's
/// conditions and the listing builder's criteria share it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Number {
        integer: bool,
    },
    Boolean,
    DateTime,
    Reference,
    /// Not selectable or sortable: formatted text (its source is not what every reader is
    /// shown), JSON, files and field types this crate does not know.
    Opaque,
}

impl FieldKind {
    /// The kind of field type `name`.
    pub fn of(field_type: &str) -> Self {
        match field_type {
            "text" | "long_text" | "email" | "url" | "list" => Self::Text,
            "integer" => Self::Number { integer: true },
            "decimal" => Self::Number { integer: false },
            "boolean" => Self::Boolean,
            "datetime" => Self::DateTime,
            "entity_reference" => Self::Reference,
            _ => Self::Opaque,
        }
    }

    /// Whether values of this kind may be sorted on.
    pub fn sortable(self) -> bool {
        !matches!(self, Self::Opaque | Self::Reference)
    }

    /// The condition operators values of this kind take (the names of [`Condition`]'s JSON
    /// form).
    pub fn operators(self) -> &'static [&'static str] {
        match self {
            Self::Text => &["eq", "ne", "in", "contains", "is_null", "is_not_null"],
            Self::Number { .. } => &[
                "eq",
                "ne",
                "in",
                "gt",
                "gte",
                "lt",
                "lte",
                "is_null",
                "is_not_null",
            ],
            Self::Boolean => &["eq", "ne", "is_null", "is_not_null"],
            Self::DateTime => &["gt", "gte", "lt", "lte", "is_null", "is_not_null"],
            Self::Reference => &["eq", "ne", "in", "is_null", "is_not_null"],
            Self::Opaque => &[],
        }
    }
}

/// An ordering comparison with a moment, on the row's own creation or change time (inside a
/// [`Restriction`]). JSON form: `{"op": "gte", "at": "<RFC 3339>"}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeBound {
    pub op: TimeOp,
    pub at: DateTime<Utc>,
}

/// The comparison of a [`TimeBound`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeOp {
    Gt,
    Gte,
    Lt,
    Lte,
}

/// A condition on one field, inside a [`Restriction`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldRestriction {
    pub name: Identifier,
    #[serde(default)]
    pub quantifier: Quantifier,
    pub condition: Condition,
}

/// A predicate ANDed onto an [`EntityQuery`]: it can only ever remove rows from the result.
///
/// This is what [`EntityHook::RestrictQuery`](crate::EntityHook::RestrictQuery) handlers
/// return, so access control and multi-tenancy can narrow every list query. A handler never
/// receives the query itself, only a description of it; whatever it replies, the original
/// filters, sort, limit and offset are kept, and its restrictions are ANDed with them (and
/// with every other handler's). Restrictions from a subtype-scoped hook apply only to rows of
/// that subtype.
///
/// JSON form (externally tagged): `{"status": true}`, `{"owner": "<uuid>"}`,
/// `{"subtypes": ["article"]}`, `{"ids": ["<uuid>"]}`,
/// `{"field": {"name": "rating", "quantifier": "all", "condition": {"op": "gt", "value": 3}}}`,
/// `{"languages": ["fr"]}` (the row's language), `{"translation": true}` (the row is a
/// translation of another item; `false`: an original), `{"original": {...}}` (the row is a
/// translation whose original matches the inner restriction), `{"title_contains": "x"}`
/// (case-insensitive, as [`EntityQuery::title_contains`]), `{"created": {"op": "gte", "at":
/// "<RFC 3339>"}}` and `{"updated": {...}}` (the row's own times, see [`TimeBound`]),
/// `{"stages": ["draft"]}` (the current revision's stage, see [`Entity`](crate::Entity)'s
/// "Stages"), `{"pending_stages": ["in_review"]}` (the row has a pending revision in one of
/// these stages), `{"all_of": [...]}`, `{"any_of": [...]}`, `{"not": {...}}`. Empty `subtypes`,
/// `ids`, `languages`, `stages`, `pending_stages` and `any_of` match nothing; an empty `all_of`
/// matches everything.
///
/// **Translations answer to their original's restrictions too** (thirteenth review D2): a
/// translation row is returned only if **both** the row and its original pass every handler's
/// restrictions — a translation holds no shared values and has its own id, so a restriction on
/// a shared field or on an item's id must hold on the original. Because the row must pass as
/// well, an *allow-list* restriction (`{"field": …}` on a shared field, `{"ids": […]}`) is false
/// on every translation row and hides every translation, even of the items it allows: this
/// fails closed (fourteenth review E9). A handler that means to allow items in every language
/// says so for the rows, for example `{"any_of": [{"translation": true}, {"ids": […]}]}` (a
/// translation row passes; its original must still be one of the ids), or writes the rule as
/// a deny-list (`{"not": …}`), which a row without the value passes. A restriction meant to
/// pick languages belongs in the query's own filters, not in `restrict_query`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Restriction {
    Status(bool),
    Owner(Uuid),
    Subtypes(Vec<Identifier>),
    Ids(Vec<Uuid>),
    Field(FieldRestriction),
    Languages(Vec<String>),
    Translation(bool),
    Original(Box<Restriction>),
    TitleContains(String),
    Created(TimeBound),
    Updated(TimeBound),
    Stages(Vec<String>),
    PendingStages(Vec<String>),
    AllOf(Vec<Restriction>),
    AnyOf(Vec<Restriction>),
    Not(Box<Restriction>),
    /// Some item a reference field names passes a query of its own ([`Through`]). Only code of
    /// this process makes one: it has no JSON form, so no handler can reply with it.
    #[serde(skip)]
    Through(Through),
}

/// The items reference field `field` of a row names, narrowed by a query over them: of one
/// entity type, originals only, one step.
///
/// The query is restricted like any other: [`EntityService`](crate::EntityService) asks the
/// `restrict_query` handlers about it with **its own** context, so an item the caller may not
/// list is as good as not referenced. A query without a context is what a handler that decides
/// by who asks refuses.
#[derive(Debug, Clone, PartialEq)]
pub struct Through {
    pub field: Identifier,
    pub query: Box<EntityQuery>,
}

impl Through {
    pub fn new(field: Identifier, query: EntityQuery) -> Self {
        Self {
            field,
            query: Box::new(query),
        }
    }

    /// `(source, target)` of every reference held by the field to an item that passes the
    /// query, over the index of references as `r` joined to its targets as `e`.
    fn references(&self, json: &dyn JsonDialect) -> Result<SelectStatement> {
        Ok(Query::select()
            .from_as("entity_references", "r")
            .join_as(
                JoinType::InnerJoin,
                "entities",
                E,
                Expr::col((E, "id")).equals(("r", "target_id")),
            )
            .and_where(Expr::col(("r", "field_name")).eq(self.field.as_str()))
            .and_where(self.query.filter(json)?)
            .to_owned())
    }

    /// The items with such a reference. The inner select stands apart (`DISTINCT`): MySQL would
    /// make one join of it and the query around it, and then finds wrong rows for a condition
    /// on a field (the fault [`corlith_db::json`] works around within one query).
    fn sources(&self, json: &dyn JsonDialect) -> Result<SelectStatement> {
        let mut apart = self.references(json)?;
        apart.distinct().column(("r", "source_id"));
        Ok(Query::select()
            .column(("s", "source_id"))
            .from_subquery(apart, "s")
            .to_owned())
    }

    /// Each pair of an item (`source_id`) and one it names (`target_id`), once however often
    /// it names it.
    pub(crate) fn pairs(&self, json: &dyn JsonDialect) -> Result<SelectStatement> {
        let mut select = self.references(json)?;
        select
            .distinct()
            .column(("r", "source_id"))
            .column(("r", "target_id"));
        Ok(select)
    }

    /// For each item (`source_id`), the place (`delta`) of the first one it names.
    fn firsts(&self, json: &dyn JsonDialect) -> Result<SelectStatement> {
        let mut select = self.references(json)?;
        select
            .column(("r", "source_id"))
            .expr_as(Expr::col(("r", "delta")).min(), "delta")
            .group_by_col(("r", "source_id"));
        Ok(select)
    }
}

/// Upper bound on the size of all restrictions of one query (nodes plus list items), so a
/// handler cannot build an unbounded statement.
pub const MAX_RESTRICTION_SIZE: usize = 10_000;

impl Restriction {
    /// Nodes plus list items: the statement size this restriction contributes.
    pub fn size(&self) -> usize {
        match self {
            Self::Status(_)
            | Self::Owner(_)
            | Self::Translation(_)
            | Self::TitleContains(_)
            | Self::Created(_)
            | Self::Updated(_) => 1,
            Self::Languages(items) | Self::Stages(items) | Self::PendingStages(items) => {
                1 + items.len()
            }
            Self::Subtypes(items) => 1 + items.len(),
            Self::Ids(items) => 1 + items.len(),
            Self::Field(field) => match &field.condition {
                Condition::In(values) => 1 + values.len(),
                _ => 1,
            },
            Self::AllOf(items) | Self::AnyOf(items) => {
                1 + items.iter().map(Self::size).sum::<usize>()
            }
            Self::Not(inner) | Self::Original(inner) => 1 + inner.size(),
            Self::Through(through) => 1 + through.query.restriction_size(),
        }
    }

    /// Hand every query over referenced items in it to `visit`.
    fn each_through(&mut self, visit: &mut dyn FnMut(&mut EntityQuery)) {
        match self {
            Self::AllOf(items) | Self::AnyOf(items) => {
                for item in items {
                    item.each_through(visit);
                }
            }
            Self::Not(inner) | Self::Original(inner) => inner.each_through(visit),
            Self::Through(through) => {
                through.query.each_through(visit);
                visit(&mut through.query);
            }
            Self::Status(_)
            | Self::Owner(_)
            | Self::Subtypes(_)
            | Self::Ids(_)
            | Self::Field(_)
            | Self::Languages(_)
            | Self::Translation(_)
            | Self::TitleContains(_)
            | Self::Created(_)
            | Self::Updated(_)
            | Self::Stages(_)
            | Self::PendingStages(_) => {}
        }
    }
}

/// What to sort by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SortKey {
    CreatedAt,
    UpdatedAt,
    Title,
    /// A field value: ranked by JSON type (boolean, number, string, list, object), then by
    /// number, then by text in byte order. Entities without the field (or with `null`)
    /// sort last in both directions; a list sorts by its type only.
    Field(Identifier),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Asc,
    Desc,
}

impl Direction {
    fn order(self) -> Order {
        match self {
            Self::Asc => Order::Asc,
            Self::Desc => Order::Desc,
        }
    }
}

/// Which rows of a type a query reads: originals only (the default: every listing shows each
/// item once), every row, or the translations of some originals.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Rows {
    #[default]
    Originals,
    All,
    TranslationsOf(Vec<Uuid>),
}

/// One sort key of a query: of the row itself, or of the first item one of its reference
/// fields names.
#[derive(Debug, Clone, PartialEq)]
struct Sort {
    through: Option<Through>,
    key: SortKey,
    direction: Direction,
}

/// A query over the entities of one type.
///
/// By default only originals are read ([`Rows::Originals`]): a translation is a language
/// version of an item, never an item of its own in a listing. [`every_row`](Self::every_row)
/// and [`translations_of`](Self::translations_of) read translations too.
#[derive(Debug, Clone, PartialEq)]
pub struct EntityQuery {
    entity_type: Identifier,
    rows: Rows,
    languages: Vec<String>,
    subtypes: Vec<Identifier>,
    status: Option<bool>,
    owner: Option<Uuid>,
    title_contains: Option<String>,
    conditions: Vec<(Identifier, Quantifier, Condition)>,
    /// ANDed predicates the caller asked for.
    restrictions: Vec<(Option<Identifier>, Restriction)>,
    /// Statements naming `(id, revision_id)` pairs a row must be one of (see
    /// [`rows_at`](Self::rows_at)).
    rows_at: Vec<SelectStatement>,
    /// ANDed predicates of the `restrict_query` handlers (access); `Some(subtype)` confines
    /// one to rows of that subtype. A translation row must also have an original that passes
    /// them (see [`Restriction`]).
    access: Vec<(Option<Identifier>, Restriction)>,
    context: Value,
    sorts: Vec<Sort>,
    /// Only rows after this position in (change time, id) order: a keyset page
    /// ([`after_updated`](Self::after_updated)).
    after: Option<(DateTime<Utc>, Uuid)>,
    limit: u32,
    offset: u64,
}

impl EntityQuery {
    /// Every entity of `entity_type`, newest first, [`DEFAULT_LIMIT`] per page.
    pub fn new(entity_type: Identifier) -> Self {
        Self {
            entity_type,
            rows: Rows::Originals,
            languages: Vec::new(),
            subtypes: Vec::new(),
            status: None,
            owner: None,
            title_contains: None,
            conditions: Vec::new(),
            restrictions: Vec::new(),
            rows_at: Vec::new(),
            access: Vec::new(),
            context: Value::Null,
            sorts: Vec::new(),
            after: None,
            limit: DEFAULT_LIMIT,
            offset: 0,
        }
    }

    /// Read translations as well as originals (lookups by id, access checks on one row).
    #[must_use]
    pub fn every_row(mut self) -> Self {
        self.rows = Rows::All;
        self
    }

    /// Read only the translations of these originals (an empty list matches nothing).
    #[must_use]
    pub fn translations_of(mut self, originals: impl IntoIterator<Item = Uuid>) -> Self {
        self.rows = Rows::TranslationsOf(originals.into_iter().collect());
        self
    }

    /// Only rows in these languages (cumulative; empty: every language).
    #[must_use]
    pub fn languages(mut self, languages: impl IntoIterator<Item = String>) -> Self {
        self.languages.extend(languages);
        self
    }

    /// Which rows the query reads.
    pub fn rows(&self) -> &Rows {
        &self.rows
    }

    /// Restrict to these subtypes (cumulative).
    #[must_use]
    pub fn subtypes(mut self, subtypes: impl IntoIterator<Item = Identifier>) -> Self {
        self.subtypes.extend(subtypes);
        self
    }

    #[must_use]
    pub fn subtype(self, subtype: Identifier) -> Self {
        self.subtypes([subtype])
    }

    /// Only published (`true`) or unpublished (`false`) entities.
    #[must_use]
    pub fn status(mut self, published: bool) -> Self {
        self.status = Some(published);
        self
    }

    #[must_use]
    pub fn owner(mut self, owner_id: Uuid) -> Self {
        self.owner = Some(owner_id);
        self
    }

    /// Case-insensitive substring match on the title (Rust `to_lowercase` on both sides).
    /// `%` and `_` are literal.
    #[must_use]
    pub fn title_contains(mut self, text: impl Into<String>) -> Self {
        self.title_contains = Some(text.into());
        self
    }

    /// Add a field condition (all conditions must hold), matching when any value of the
    /// field does (see [`Condition`]).
    #[must_use]
    pub fn field(self, name: Identifier, condition: Condition) -> Self {
        self.field_quantified(name, Quantifier::Any, condition)
    }

    /// Add a field condition with an explicit [`Quantifier`].
    #[must_use]
    pub fn field_quantified(
        mut self,
        name: Identifier,
        quantifier: Quantifier,
        condition: Condition,
    ) -> Self {
        self.conditions.push((name, quantifier, condition));
        self
    }

    /// AND a [`Restriction`] onto the query.
    #[must_use]
    pub fn restrict(mut self, restriction: Restriction) -> Self {
        self.restrictions.push((None, restriction));
        self
    }

    /// Only rows whose `(id, revision_id)` pair `statement` selects (cumulative): a caller's
    /// own index over entities (search), joined in the database so that the access
    /// restrictions, the total and the paging apply to exactly the rows that pass both. Naming
    /// the revision makes an entry written for an older revision match nothing. `statement`
    /// selects exactly two columns, an entity id and a revision id, and is built with
    /// sea-query's typed API or `corlith_db::frag` (bound values only). Handlers of
    /// `entity.restrict_query` see only that the query is narrowed so (`"rows_at"`).
    #[must_use]
    pub fn rows_at(mut self, statement: SelectStatement) -> Self {
        self.rows_at.push(statement);
        self
    }

    /// AND an access restriction (a `restrict_query` handler's), for every row or only for
    /// rows of `subtype`.
    pub(crate) fn restrict_access(
        &mut self,
        subtype: Option<Identifier>,
        restriction: Restriction,
    ) {
        self.access.push((subtype, restriction));
    }

    /// Who or what is asking, passed to `entity.restrict_query` handlers as `context` (for
    /// example the account and roles). Not used by the query itself.
    #[must_use]
    pub fn with_context(mut self, context: Value) -> Self {
        self.context = context;
        self
    }

    pub fn context(&self) -> &Value {
        &self.context
    }

    /// The subtypes the query is limited to (empty: all).
    pub fn subtype_filter(&self) -> &[Identifier] {
        &self.subtypes
    }

    /// Total [`Restriction::size`] of the restrictions added so far.
    pub fn restriction_size(&self) -> usize {
        self.restrictions
            .iter()
            .chain(&self.access)
            .map(|(_, r)| r.size())
            .chain(
                self.sorts
                    .iter()
                    .filter_map(|sort| sort.through.as_ref())
                    .map(|through| 1 + through.query.restriction_size()),
            )
            .sum()
    }

    /// Hand every query over referenced items ([`Through`]) in this one to `visit`, inner ones
    /// first: whoever runs the query says for whom each of them is asked.
    pub fn each_through(&mut self, visit: &mut dyn FnMut(&mut EntityQuery)) {
        for (_, restriction) in self.restrictions.iter_mut().chain(&mut self.access) {
            restriction.each_through(visit);
        }
        for through in self
            .sorts
            .iter_mut()
            .filter_map(|sort| sort.through.as_mut())
        {
            through.query.each_through(visit);
            visit(&mut through.query);
        }
    }

    /// The query as the access handlers are asked about it when it looks at referenced items:
    /// which items, for whom, and nothing of what else is wanted of them.
    pub(crate) fn question(&self) -> Self {
        Self::new(self.entity_type.clone())
            .subtypes(self.subtypes.iter().cloned())
            .with_context(self.context.clone())
    }

    /// The access restrictions added so far.
    pub(crate) fn access(&self) -> &[(Option<Identifier>, Restriction)] {
        &self.access
    }

    /// A read-only description handed to `entity.restrict_query` handlers.
    pub(crate) fn describe(&self) -> Value {
        let conditions: Vec<Value> = self
            .conditions
            .iter()
            .map(|(name, quantifier, condition)| {
                json!({ "name": name, "quantifier": quantifier, "condition": condition })
            })
            .collect();
        json!({
            "rows": match &self.rows {
                Rows::Originals => json!("originals"),
                Rows::All => json!("all"),
                Rows::TranslationsOf(ids) => json!({ "translations_of": ids }),
            },
            "languages": self.languages,
            "subtypes": self.subtypes,
            "status": self.status,
            "owner": self.owner,
            "title_contains": self.title_contains,
            "conditions": conditions,
            "rows_at": !self.rows_at.is_empty(),
            "limit": self.limit,
            "offset": self.offset,
        })
    }

    /// Add a sort key; earlier keys take precedence. Ties always fall back to the id.
    /// [`SortKey::Title`] orders by the lower-cased title, then the title, in byte order.
    #[must_use]
    pub fn sort(mut self, key: SortKey, direction: Direction) -> Self {
        self.sorts.push(Sort {
            through: None,
            key,
            direction,
        });
        self
    }

    /// Add a sort key of the first item `through` leads to (of several, the one its field names
    /// first). Rows without one sort last in both directions.
    #[must_use]
    pub fn sort_through(mut self, through: Through, key: SortKey, direction: Direction) -> Self {
        self.sorts.push(Sort {
            through: Some(through),
            key,
            direction,
        });
        self
    }

    /// Only rows after the row changed at `at` with id `id`, in (change time, id) order: the
    /// next page of a keyset paging sorted by [`SortKey::UpdatedAt`] ascending (ties fall back
    /// to the id, ascending), so rows written or removed meanwhile never shift a page. A row
    /// changed again since moves to the end.
    #[must_use]
    pub fn after_updated(mut self, at: DateTime<Utc>, id: Uuid) -> Self {
        self.after = Some((at, id));
        self
    }

    /// Page size, clamped to `1..=`[`MAX_LIMIT`].
    #[must_use]
    pub fn limit(mut self, limit: u32) -> Self {
        self.limit = limit.clamp(1, MAX_LIMIT);
        self
    }

    #[must_use]
    pub fn offset(mut self, offset: u64) -> Self {
        self.offset = offset;
        self
    }

    pub fn entity_type(&self) -> &Identifier {
        &self.entity_type
    }

    /// Run the query: one statement for the page, one for the total.
    pub(crate) async fn run(&self, db: &Db) -> Result<Page<Entity>> {
        let json = json::for_backend(db.backend());
        let rows: Vec<EntityRow> = db.fetch_all(&self.select_statement(json)?).await?;
        let items = decode(rows)?;
        let (total,): (i64,) = db.fetch_one(&self.count_statement(json)?).await?;
        Ok(Page {
            items,
            total: u64::try_from(total).unwrap_or_default(),
            limit: self.limit,
            offset: self.offset,
        })
    }

    /// How many rows pass the query for each of `targets` that one of `fields` (each a field of
    /// a subtype) refers to: one statement, over the index of references. A target nothing refers
    /// to is not in the answer.
    pub(crate) async fn run_counts(
        &self,
        db: &Db,
        fields: &[(Identifier, Identifier)],
        targets: &[Uuid],
    ) -> Result<BTreeMap<Uuid, u64>> {
        if fields.is_empty() || targets.is_empty() {
            return Ok(BTreeMap::new());
        }
        let json = json::for_backend(db.backend());
        let any = fields
            .iter()
            .map(|(subtype, field)| {
                col("subtype")
                    .eq(subtype.as_str())
                    .and(Expr::col(("r", "field_name")).eq(field.as_str()))
            })
            .reduce(|left, right| left.or(right))
            .unwrap_or_else(|| constant(false));
        let statement = Query::select()
            .column(("r", "target_id"))
            .expr(Func::count_distinct(Expr::col(("r", "source_id"))))
            .from_as("entity_references", "r")
            .join_as(
                JoinType::InnerJoin,
                "entities",
                E,
                Expr::col((E, "id")).equals(("r", "source_id")),
            )
            .and_where(Expr::col(("r", "target_id")).is_in(targets.iter().copied()))
            .and_where(any)
            .and_where(self.filter(json)?)
            .group_by_col(("r", "target_id"))
            .to_owned();
        let rows: Vec<(Uuid, i64)> = db.fetch_all(&statement).await?;
        Ok(rows
            .into_iter()
            .map(|(target, count)| (target, u64::try_from(count).unwrap_or_default()))
            .collect())
    }

    fn count_statement(&self, json: &dyn JsonDialect) -> Result<SelectStatement> {
        Ok(Query::select()
            .expr(Func::count(Expr::col(Asterisk)))
            .from_as("entities", E)
            .and_where(self.filter(json)?)
            .to_owned())
    }

    fn select_statement(&self, json: &dyn JsonDialect) -> Result<SelectStatement> {
        let mut select = select_entities();
        select.and_where(self.filter(json)?);
        let default_sort = [Sort {
            through: None,
            key: SortKey::CreatedAt,
            direction: Direction::Desc,
        }];
        let sorts = if self.sorts.is_empty() {
            &default_sort[..]
        } else {
            &self.sorts[..]
        };
        for (index, sort) in sorts.iter().enumerate() {
            let order = sort.direction.order();
            // The row whose key it is: the item itself, or the first one it names.
            let row = match &sort.through {
                None => E.to_owned(),
                Some(through) => {
                    let (first, reference) = (format!("f{index}"), format!("p{index}"));
                    let target = format!("s{index}");
                    select
                        .join_subquery(
                            JoinType::LeftJoin,
                            through.firsts(json)?,
                            first.clone(),
                            Expr::col((first.clone(), "source_id")).equals((E, "id")),
                        )
                        .join_as(
                            JoinType::LeftJoin,
                            "entity_references",
                            reference.clone(),
                            Expr::col((reference.clone(), "source_id"))
                                .equals((first.clone(), "source_id"))
                                .and(
                                    Expr::col((reference.clone(), "field_name"))
                                        .eq(through.field.as_str()),
                                )
                                .and(
                                    Expr::col((reference.clone(), "delta"))
                                        .equals((first, "delta")),
                                ),
                        )
                        .join_as(
                            JoinType::LeftJoin,
                            "entities",
                            target.clone(),
                            Expr::col((target.clone(), "id")).equals((reference, "target_id")),
                        )
                        .order_by_expr(Expr::col((target.clone(), "id")).is_null(), Order::Asc);
                    target
                }
            };
            let col = |column: &'static str| Expr::col((row.clone(), column));
            match &sort.key {
                SortKey::CreatedAt => {
                    select.order_by_expr(col("created_at"), order);
                }
                SortKey::UpdatedAt => {
                    select.order_by_expr(col("updated_at"), order);
                }
                SortKey::Title => {
                    select
                        .order_by_expr(json.text_order(col("title_folded"))?, order.clone())
                        .order_by_expr(json.text_order(col("title"))?, order);
                }
                SortKey::Field(name) => {
                    let keys = json.sort_keys(col("fields"), name)?;
                    // Missing and `null` values last, in both directions.
                    select
                        .order_by_expr(keys.rank.clone().is_null(), Order::Asc)
                        .order_by_expr(keys.rank, order.clone())
                        .order_by_expr(keys.number, order.clone())
                        .order_by_expr(keys.text, order);
                }
            }
        }
        let offset = Ord::min(self.offset, i64::MAX as u64);
        select
            .order_by((E, "id"), Order::Asc)
            .limit(u64::from(self.limit))
            .offset(offset);
        Ok(select)
    }

    /// Every filter of the query, ANDed; never NULL.
    pub(crate) fn filter(&self, json: &dyn JsonDialect) -> Result<Expr> {
        let mut parts = vec![col("entity_type").eq(self.entity_type.as_str())];
        match &self.rows {
            Rows::Originals => parts.push(col("translation_of").is_null()),
            Rows::All => {}
            Rows::TranslationsOf(ids) if ids.is_empty() => parts.push(constant(false)),
            Rows::TranslationsOf(ids) => parts.push(
                col("translation_of")
                    .is_not_null()
                    .and(col("translation_of").is_in(ids.iter().copied())),
            ),
        }
        if !self.languages.is_empty() {
            parts.push(col("language").is_in(self.languages.iter().map(String::as_str)));
        }
        if !self.subtypes.is_empty() {
            parts.push(col("subtype").is_in(self.subtypes.iter().map(Identifier::as_str)));
        }
        if let Some(status) = self.status {
            parts.push(col("status").eq(status));
        }
        if let Some(owner) = self.owner {
            parts.push(col("owner_id").eq(owner));
        }
        if let Some(text) = &self.title_contains {
            parts.push(json.contains(col("title_folded"), &fold(text))?);
        }
        for (name, quantifier, condition) in &self.conditions {
            parts.push(quantified(json, name, *quantifier, condition)?);
        }
        for statement in &self.rows_at {
            parts.push(Expr::tuple([col("id"), col("revision_id")]).in_subquery(statement.clone()));
        }
        if let Some((at, id)) = self.after {
            let at = corlith_db::Timestamp::saturating(at);
            parts.push(
                col("updated_at")
                    .gt(at)
                    .or(col("updated_at").eq(at).and(col("id").gt(id))),
            );
        }
        for (scope, restriction) in self.restrictions.iter().chain(&self.access) {
            let narrowed = restriction_expr(json, restriction)?;
            parts.push(match scope {
                Some(subtype) => col("subtype").ne(subtype.as_str()).or(narrowed),
                None => narrowed,
            });
        }
        // A translation is visible only where its original is: its original must pass the
        // same access restrictions (thirteenth review D2).
        if self.rows != Rows::Originals && !self.access.is_empty() {
            let on_original = Restriction::AllOf(
                self.access
                    .iter()
                    .map(|(scope, restriction)| match scope {
                        Some(subtype) => Restriction::AnyOf(vec![
                            Restriction::Not(Box::new(Restriction::Subtypes(vec![
                                subtype.clone(),
                            ]))),
                            restriction.clone(),
                        ]),
                        None => restriction.clone(),
                    })
                    .collect(),
            );
            parts.push(restriction_expr(
                json,
                &Restriction::AnyOf(vec![
                    Restriction::Translation(false),
                    Restriction::Original(Box::new(on_original)),
                ]),
            )?);
        }
        Ok(all(parts))
    }
}

/// `column IN (items)` that is false (never NULL) for an empty list and a NULL column.
fn in_list(column: Expr, items: &[String]) -> Expr {
    if items.is_empty() {
        return constant(false);
    }
    column
        .clone()
        .is_not_null()
        .and(column.is_in(items.iter().map(String::as_str)))
}

fn constant(value: bool) -> Expr {
    Expr::val(value)
}

fn all(parts: Vec<Expr>) -> Expr {
    parts
        .into_iter()
        .reduce(|left, right| left.and(right))
        .unwrap_or_else(|| constant(true))
}

/// A restriction as a boolean expression that is never NULL.
fn restriction_expr(json: &dyn JsonDialect, restriction: &Restriction) -> Result<Expr> {
    Ok(match restriction {
        Restriction::Status(status) => col("status").eq(*status),
        Restriction::Owner(owner) => col("owner_id")
            .is_not_null()
            .and(col("owner_id").eq(*owner)),
        Restriction::Subtypes(subtypes) if subtypes.is_empty() => constant(false),
        Restriction::Subtypes(subtypes) => {
            col("subtype").is_in(subtypes.iter().map(Identifier::as_str))
        }
        Restriction::Ids(ids) if ids.is_empty() => constant(false),
        Restriction::Ids(ids) => col("id").is_in(ids.iter().copied()),
        Restriction::Languages(codes) if codes.is_empty() => constant(false),
        Restriction::Languages(codes) => col("language").is_in(codes.iter().map(String::as_str)),
        Restriction::Translation(true) => col("translation_of").is_not_null(),
        Restriction::Translation(false) => col("translation_of").is_null(),
        Restriction::Stages(stages) => in_list(col("stage"), stages),
        Restriction::PendingStages(stages) => in_list(col("pending_stage"), stages),
        Restriction::Field(field) => {
            quantified(json, &field.name, field.quantifier, &field.condition)?
        }
        Restriction::TitleContains(text) => json.contains(col("title_folded"), &fold(text))?,
        Restriction::Created(bound) => time_expr(col("created_at"), *bound),
        Restriction::Updated(bound) => time_expr(col("updated_at"), *bound),
        Restriction::AllOf(items) => all(items
            .iter()
            .map(|item| restriction_expr(json, item))
            .collect::<Result<_>>()?),
        Restriction::AnyOf(items) => items
            .iter()
            .map(|item| restriction_expr(json, item))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .reduce(|left, right| left.or(right))
            .unwrap_or_else(|| constant(false)),
        Restriction::Not(inner) => restriction_expr(json, inner)?.not(),
        // The inner select reads `entities` under the same alias, which shadows the outer one.
        Restriction::Through(through) => col("id").in_subquery(through.sources(json)?),
        // The inner select reads `entities` under the same alias, which shadows the outer one:
        // `inner` is evaluated on the original's row.
        Restriction::Original(inner) => col("translation_of").is_not_null().and(
            col("translation_of").in_subquery(
                Query::select()
                    .column((E, "id"))
                    .from_as("entities", E)
                    .and_where(col("translation_of").is_null())
                    .and_where(restriction_expr(json, inner)?)
                    .to_owned(),
            ),
        ),
    })
}

/// `column` (a row's own creation or change time, never NULL) compared with `bound`, which is
/// bound as a [`Timestamp`] so every backend compares in time order. The bound is clamped into
/// [`ROW_TIMES`]: every row's own times lie inside it (they are the times rows were written), so
/// the answer is the same, and MySQL and MariaDB bind the value as a `TIMESTAMP`, which they
/// compare wrongly outside that range (MariaDB answered nothing for bounds in the years 1000 and
/// 9999).
fn time_expr(column: Expr, bound: TimeBound) -> Expr {
    let (earliest, latest) = ROW_TIMES;
    let at = corlith_db::Timestamp::saturating(bound.at.clamp(
        DateTime::from_timestamp(earliest, 0).unwrap_or(DateTime::UNIX_EPOCH),
        DateTime::from_timestamp(latest, 0).unwrap_or(DateTime::UNIX_EPOCH),
    ));
    match bound.op {
        TimeOp::Gt => column.gt(at),
        TimeOp::Gte => column.gte(at),
        TimeOp::Lt => column.lt(at),
        TimeOp::Lte => column.lte(at),
    }
}

/// The range time bounds on rows' own times are clamped into, in seconds since the epoch: a day
/// after the start of a `TIMESTAMP`'s range to a day before its end (1970-01-02 to 2038-01-18).
const ROW_TIMES: (i64, i64) = (86_400, 2_147_397_247);

/// A field condition under its quantifier; never NULL.
fn quantified(
    json: &dyn JsonDialect,
    field: &Identifier,
    quantifier: Quantifier,
    condition: &Condition,
) -> Result<Expr> {
    // Substring search runs over the folded mirror, which has the same shape as `fields`.
    let doc = || match condition {
        Condition::Contains(_) => col("fields_search"),
        _ => col("fields"),
    };
    let test = element_test(condition)?;
    Ok(match quantifier {
        Quantifier::Any => match condition {
            Condition::Ne(value) => json
                .any_element(doc(), field, &Test::Is(scalar(value)?))?
                .not(),
            Condition::IsNull => json.any_element(doc(), field, &Test::Present)?.not(),
            Condition::IsNotNull => json.any_element(doc(), field, &Test::Present)?,
            _ => json.any_element(doc(), field, &test)?,
        },
        // No present value satisfies the element test.
        Quantifier::None => json
            .any_element(doc(), field, &Test::All(vec![Test::Present, test]))?
            .not(),
        // No present value fails the element test.
        Quantifier::All => json
            .any_element(
                doc(),
                field,
                &Test::All(vec![Test::Present, Test::Not(Box::new(test))]),
            )?
            .not(),
    })
}

/// The per-value test of `condition`.
fn element_test(condition: &Condition) -> Result<Test> {
    let bound = |op: Cmp, bound: &Comparable| match bound {
        Comparable::Number(number) => Test::Number(op, number.clone()),
        // Datetimes are stored in a fixed-width canonical form, so byte order is time order.
        Comparable::DateTime(at) => Test::Text(op, canonical_datetime(at)),
    };
    Ok(match condition {
        Condition::Eq(value) => Test::Is(scalar(value)?),
        Condition::Ne(value) => Test::Not(Box::new(Test::Is(scalar(value)?))),
        Condition::In(values) => Test::In(values.iter().map(scalar).collect::<Result<_>>()?),
        Condition::Contains(text) => Test::Contains(fold(text)),
        Condition::Gt(b) => bound(Cmp::Gt, b),
        Condition::Gte(b) => bound(Cmp::Gte, b),
        Condition::Lt(b) => bound(Cmp::Lt, b),
        Condition::Lte(b) => bound(Cmp::Lte, b),
        Condition::IsNotNull => Test::Const(true),
        Condition::IsNull => Test::Const(false),
    })
}

fn scalar(value: &Value) -> Result<Scalar> {
    Scalar::from_json(value).ok_or_else(|| {
        Error::invalid(
            "condition",
            "a field can only be compared with null, a boolean, a number or a string",
        )
    })
}

#[cfg(test)]
mod tests {
    use corlith_db::Backend;
    use corlith_db::sea_query::{MysqlQueryBuilder, PostgresQueryBuilder, SqliteQueryBuilder};
    use serde_json::json;

    use super::*;

    /// The statement's SQL text and bound values on `backend`.
    fn render(
        backend: Backend,
        statement: impl Fn(&dyn JsonDialect) -> Result<SelectStatement>,
    ) -> (String, Vec<corlith_db::sea_query::Value>) {
        let statement = statement(json::for_backend(backend)).expect("builds");
        let (sql, values) = match backend {
            Backend::Postgres => statement.build(PostgresQueryBuilder),
            Backend::MySql | Backend::MariaDb => statement.build(MysqlQueryBuilder),
            Backend::Sqlite => statement.build(SqliteQueryBuilder),
        };
        (sql, values.0)
    }

    fn both(query: &EntityQuery) -> Vec<(Backend, String, Vec<corlith_db::sea_query::Value>)> {
        Backend::ALL
            .into_iter()
            .flat_map(|backend| {
                let select = render(backend, |json| query.select_statement(json));
                let count = render(backend, |json| query.count_statement(json));
                [(backend, select.0, select.1), (backend, count.0, count.1)]
            })
            .collect()
    }

    fn name(s: &str) -> Identifier {
        Identifier::new(s).expect("valid")
    }

    #[test]
    fn limit_is_clamped_and_defaults_apply() {
        let query = EntityQuery::new(name("content"));
        assert_eq!(query.limit, DEFAULT_LIMIT);
        assert_eq!(query.clone().limit(10_000).limit, MAX_LIMIT);
        assert_eq!(query.clone().limit(0).limit, 1);
        assert_eq!(query.entity_type().as_str(), "content");
        assert_eq!(Comparable::float(f64::NAN), None);
        assert_eq!(
            Comparable::float(1.5),
            Some(Comparable::Number(Number::from_f64(1.5).expect("finite")))
        );
        assert_eq!(Comparable::from(Number::from(3)), Comparable::from(3_i64));
    }

    #[test]
    fn caller_input_never_reaches_the_sql_text() {
        let evil = "x'); DROP TABLE entities; --";
        let query = EntityQuery::new(name("content"))
            .subtype(name("article"))
            .status(true)
            .owner(Uuid::nil())
            .title_contains(evil)
            .field(name("body"), Condition::Eq(json!(evil)))
            .field(name("body"), Condition::Ne(json!(evil)))
            .field(name("body"), Condition::In(vec![json!(evil)]))
            .field(name("body"), Condition::Contains(evil.into()))
            .field(name("count"), Condition::Gt(5.into()))
            .field(name("count"), Condition::Gte(5.into()))
            .field(name("count"), Condition::Lt(5.into()))
            .field(name("when"), Condition::Lte(Utc::now().into()))
            .field(name("body"), Condition::IsNull)
            .field(name("body"), Condition::IsNotNull)
            .sort(SortKey::Field(name("body")), Direction::Asc)
            .sort(SortKey::Title, Direction::Desc)
            .sort(SortKey::UpdatedAt, Direction::Asc)
            .sort(SortKey::CreatedAt, Direction::Desc)
            .offset(u64::MAX);
        for (backend, sql, values) in both(&query) {
            assert!(!sql.contains("DROP"), "{backend:?}: {sql}");
            assert!(!sql.contains("body"), "field names are bound: {sql}");
            assert!(!sql.contains("article"), "{sql}");
            let placeholders = match backend {
                Backend::Postgres => sql.matches('$').count(),
                _ => sql.matches('?').count(),
            };
            assert_eq!(placeholders, values.len(), "{backend:?}: {sql}");
        }
        let (sql, values) = render(Backend::Postgres, |json| query.select_statement(json));
        assert_eq!(
            values.last(),
            Some(&corlith_db::sea_query::Value::BigUnsigned(Some(
                i64::MAX as u64
            )))
        );
        assert!(sql.ends_with(&format!(
            "\"e\".\"id\" ASC LIMIT ${} OFFSET ${}",
            values.len() - 1,
            values.len()
        )));
    }

    #[test]
    fn comparing_with_containers_is_a_validation_error() {
        for condition in [
            Condition::Eq(json!({ "a": 1 })),
            Condition::Ne(json!([1])),
            Condition::In(vec![json!(1), json!({ "x": "y" })]),
        ] {
            let query = EntityQuery::new(name("content")).field(name("meta"), condition);
            for backend in Backend::ALL {
                assert!(matches!(
                    query.select_statement(json::for_backend(backend)),
                    Err(Error::Validation(_))
                ));
            }
        }
    }

    #[test]
    fn conditions_round_trip_through_json() {
        let at = DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
            .expect("valid")
            .with_timezone(&Utc);
        for condition in [
            Condition::Eq(json!(1)),
            Condition::Ne(json!("x")),
            Condition::In(vec![json!(1), json!(2)]),
            Condition::Contains("a".into()),
            Condition::Gt(3.into()),
            Condition::Gte(at.into()),
            Condition::Lt(Comparable::float(1.5).expect("finite")),
            Condition::Lte(at.into()),
            Condition::IsNull,
            Condition::IsNotNull,
        ] {
            let json = serde_json::to_value(&condition).expect("ser");
            assert_eq!(
                serde_json::from_value::<Condition>(json).expect("de"),
                condition
            );
        }
        for bad in [
            json!({ "op": "in", "value": 1 }),
            json!({ "op": "contains", "value": 1 }),
            json!({ "op": "gt", "value": "yesterday" }),
            json!({ "op": "gt", "value": true }),
            json!({ "op": "is_null", "value": 1 }),
            json!({ "op": "like" }),
            json!({ "op": "eq", "value": 1, "extra": 2 }),
        ] {
            assert!(
                serde_json::from_value::<Condition>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        assert_eq!(
            serde_json::from_value::<Quantifier>(json!("none")).expect("de"),
            Quantifier::None
        );
        assert_eq!(Quantifier::default(), Quantifier::Any);
    }

    #[test]
    fn restrictions_are_bound_sized_and_scoped() {
        let evil = "x'); DROP TABLE entities; --";
        let restriction = Restriction::AllOf(vec![
            Restriction::Owner(Uuid::nil()),
            Restriction::Subtypes(vec![name("article"), name("page")]),
            Restriction::Ids(vec![]),
            Restriction::Not(Box::new(Restriction::Status(true))),
            Restriction::AnyOf(vec![Restriction::Field(FieldRestriction {
                name: name("body"),
                quantifier: Quantifier::All,
                condition: Condition::In(vec![json!(evil), json!(1)]),
            })]),
            Restriction::TitleContains(evil.to_owned()),
            Restriction::Created(TimeBound {
                op: TimeOp::Gte,
                at: Utc::now(),
            }),
            Restriction::Updated(TimeBound {
                op: TimeOp::Lt,
                at: Utc::now(),
            }),
        ]);
        assert_eq!(restriction.size(), 1 + 1 + 3 + 1 + 2 + (1 + 3) + 3);
        let json = serde_json::to_value(&restriction).expect("ser");
        assert_eq!(
            serde_json::from_value::<Restriction>(json).expect("de"),
            restriction
        );
        let mut query = EntityQuery::new(name("content"))
            .restrict(restriction)
            .with_context(json!({ "who": evil }));
        query.restrict_access(Some(name("page")), Restriction::Status(true));
        assert_eq!(query.restriction_size(), 16);
        assert_eq!(query.context()["who"], json!(evil));
        for (backend, sql, _) in both(&query) {
            assert!(!sql.contains("DROP"), "{backend:?}: {sql}");
            assert!(!sql.contains("article"), "{sql}");
            assert!(
                sql.contains("\"subtype\" <> ") || sql.contains("`subtype` <> "),
                "{sql}"
            );
        }
        let described = query.describe();
        assert_eq!(described["limit"], json!(DEFAULT_LIMIT));
        assert!(described["conditions"].as_array().expect("list").is_empty());
    }

    #[test]
    fn field_kinds_say_what_may_be_selected_and_sorted() {
        assert_eq!(FieldKind::of("text"), FieldKind::Text);
        assert_eq!(
            FieldKind::of("integer"),
            FieldKind::Number { integer: true }
        );
        assert_eq!(
            FieldKind::of("decimal"),
            FieldKind::Number { integer: false }
        );
        assert_eq!(FieldKind::of("boolean"), FieldKind::Boolean);
        assert_eq!(FieldKind::of("datetime"), FieldKind::DateTime);
        assert_eq!(FieldKind::of("entity_reference"), FieldKind::Reference);
        for opaque in [
            "formatted_text",
            "json",
            "file",
            "image",
            "composition",
            "x",
        ] {
            assert_eq!(FieldKind::of(opaque), FieldKind::Opaque, "{opaque}");
            assert!(FieldKind::of(opaque).operators().is_empty());
            assert!(!FieldKind::of(opaque).sortable());
        }
        assert!(!FieldKind::Reference.sortable());
        assert!(FieldKind::DateTime.sortable());
        assert!(!FieldKind::DateTime.operators().contains(&"eq"));
        assert!(FieldKind::Boolean.operators().contains(&"ne"));
    }

    #[test]
    fn time_bounds_parse_strictly() {
        let bound: TimeBound =
            serde_json::from_value(json!({ "op": "lte", "at": "2026-01-01T00:00:00Z" }))
                .expect("valid");
        assert_eq!(bound.op, TimeOp::Lte);
        for bad in [
            json!({ "op": "eq", "at": "2026-01-01T00:00:00Z" }),
            json!({ "op": "gt", "at": "yesterday" }),
            json!({ "op": "gt", "at": "2026-01-01T00:00:00Z", "x": 1 }),
        ] {
            assert!(
                serde_json::from_value::<TimeBound>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        // Far-off moments are clamped into what every backend stores, never an error.
        let query = EntityQuery::new(name("content")).restrict(Restriction::Created(TimeBound {
            op: TimeOp::Gt,
            at: DateTime::<Utc>::MIN_UTC,
        }));
        for backend in Backend::ALL {
            assert!(query.select_statement(json::for_backend(backend)).is_ok());
        }
    }

    #[test]
    fn rows_at_narrows_by_id_and_revision_and_keeps_values_bound() {
        let evil = "x'); DROP TABLE entities; --";
        let index = Query::select()
            .column("entity_id")
            .column("revision_id")
            .from("search_documents")
            .and_where(Expr::col("title_terms").eq(evil))
            .to_owned();
        let query = EntityQuery::new(name("content")).rows_at(index);
        for (backend, sql, values) in both(&query) {
            assert!(!sql.contains("DROP"), "{backend:?}: {sql}");
            assert!(sql.contains("search_documents"), "{sql}");
            assert!(sql.contains(" IN (SELECT"), "{backend:?}: {sql}");
            assert!(
                values.contains(&corlith_db::sea_query::Value::from(evil)),
                "{backend:?}"
            );
        }
        assert_eq!(query.describe()["rows_at"], json!(true));
        assert_eq!(
            EntityQuery::new(name("content")).describe()["rows_at"],
            json!(false)
        );
    }

    #[test]
    fn default_sort_is_newest_first() {
        let query = EntityQuery::new(name("content"));
        let (sql, values) = render(Backend::Postgres, |json| query.select_statement(json));
        assert!(sql.contains("ORDER BY \"e\".\"created_at\" DESC, \"e\".\"id\" ASC"));
        assert_eq!(values.len(), 3);
    }
}
