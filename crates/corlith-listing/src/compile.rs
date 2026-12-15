//! Criteria, sorts and the address parameter compiled into `corlith_entity` restrictions and
//! sort keys.
//!
//! Nothing here reaches SQL text: the result is a [`Restriction`] tree and [`SortKey`]s, which
//! the entity query builder turns into bound parameters (field names included). Every value is
//! typed by what it compares with before it becomes a condition — a number for a number field,
//! an RFC 3339 time for a time, an item id for a reference — and anything else is refused, so
//! no input can change the shape of the query beyond the conditions the definition declares.

use std::collections::BTreeMap;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::MachineName;
use corlith_entity::{
    Bundle, Comparable, Condition, Direction, FieldDefinition, FieldKind, FieldRestriction,
    Quantifier, Restriction, SortKey, TimeBound, TimeOp,
};
use serde_json::{Number, Value};
use uuid::Uuid;

use crate::definition::{AddressParameter, Criterion, Listing, Match, On, Op, SortBy, SortSpec};
use crate::{MAX_IN_VALUES, MAX_TEXT_CHARS, MAX_WITHIN_DAYS, PAGE_LANGUAGE, VIEWER};

/// What compiling needs to know about the request: the time, who views, and the languages.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    pub now: DateTime<Utc>,
    /// The viewing account (`author` = `viewer` matches nothing without one).
    pub viewer: Option<Uuid>,
    /// The page's language (`language` = `page`).
    pub language: &'a str,
    /// The site language: items written before languages existed (`und`) are in it.
    pub site_language: &'a str,
}

impl Context<'static> {
    /// A context for checking values only.
    pub fn probe() -> Self {
        Self {
            now: DateTime::UNIX_EPOCH,
            viewer: None,
            language: "en",
            site_language: "en",
        }
    }
}

/// The fields of the bundles a listing covers: each field's definition, kind and the bundles
/// that have it (one type in all of them).
#[derive(Debug, Clone, Default)]
pub struct FieldMap(BTreeMap<String, (FieldDefinition, Vec<MachineName>)>);

impl FieldMap {
    /// The fields of `bundles`; refused when one field name has two types.
    pub fn of(bundles: &[Bundle]) -> Result<Self, String> {
        let mut map: BTreeMap<String, (FieldDefinition, Vec<MachineName>)> = BTreeMap::new();
        for bundle in bundles {
            for field in &bundle.fields {
                match map.get_mut(field.name.as_str()) {
                    Some((known, holders)) => {
                        if known.field_type != field.field_type {
                            return Err(format!(
                                "the field `{}` has different types in these content types",
                                field.name
                            ));
                        }
                        holders.push(bundle.name.clone());
                    }
                    None => {
                        map.insert(
                            field.name.to_string(),
                            (field.clone(), vec![bundle.name.clone()]),
                        );
                    }
                }
            }
        }
        Ok(Self(map))
    }

    pub fn kind(&self, name: &MachineName) -> Option<FieldKind> {
        self.definition(name)
            .map(|field| FieldKind::of(field.field_type.as_str()))
    }

    pub fn definition(&self, name: &MachineName) -> Option<&FieldDefinition> {
        self.0.get(name.as_str()).map(|(field, _)| field)
    }

    /// The bundles that have field `name`.
    pub fn holders(&self, name: &MachineName) -> &[MachineName] {
        self.0
            .get(name.as_str())
            .map_or(&[][..], |(_, holders)| holders.as_slice())
    }
}

/// Whether `field` references terms.
pub fn references_terms(field: &FieldDefinition) -> bool {
    corlith_display::registry::references_terms(field)
}

fn text(value: &Value) -> Result<String, String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => {
            if text.chars().count() > MAX_TEXT_CHARS {
                Err(format!("must be at most {MAX_TEXT_CHARS} characters"))
            } else if text.chars().any(char::is_control) {
                Err("must not contain control characters".to_owned())
            } else {
                Ok(text.clone())
            }
        }
        _ => Err("must be a text".to_owned()),
    }
}

fn boolean(value: &Value) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| "must be `true` or `false`".to_owned())
}

fn id(value: &Value) -> Result<Uuid, String> {
    value
        .as_str()
        .and_then(|text| Uuid::try_parse(text).ok())
        .ok_or_else(|| "must be an id".to_owned())
}

fn moment(value: &Value) -> Result<DateTime<Utc>, String> {
    value
        .as_str()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.with_timezone(&Utc))
        .ok_or_else(|| "must be an RFC 3339 date and time".to_owned())
}

fn days_ago(value: &Value, now: DateTime<Utc>) -> Result<DateTime<Utc>, String> {
    let days = value
        .as_i64()
        .filter(|days| (1..=MAX_WITHIN_DAYS).contains(days))
        .ok_or_else(|| format!("must be a whole number of days from 1 to {MAX_WITHIN_DAYS}"))?;
    Ok(now - TimeDelta::days(days))
}

fn none(value: &Value) -> Result<(), String> {
    if value.is_null() {
        Ok(())
    } else {
        Err("takes no value".to_owned())
    }
}

/// The values of an `in`: a list of 1 to [`MAX_IN_VALUES`].
fn list(value: &Value) -> Result<&Vec<Value>, String> {
    match value {
        Value::Array(items) if !items.is_empty() && items.len() <= MAX_IN_VALUES => Ok(items),
        _ => Err(format!("must be a list of 1 to {MAX_IN_VALUES} values")),
    }
}

fn time_op(op: Op) -> Option<TimeOp> {
    match op {
        Op::Gt => Some(TimeOp::Gt),
        Op::Gte => Some(TimeOp::Gte),
        Op::Lt => Some(TimeOp::Lt),
        Op::Lte => Some(TimeOp::Lte),
        _ => None,
    }
}

fn not_for(on: On, op: Op) -> String {
    format!("`{}` takes no `{}` condition", on.name(), op.name())
}

/// The restriction of a condition on an item's own property `on` (never `field`).
pub fn property_restriction(
    on: On,
    op: Op,
    value: &Value,
    cx: &Context<'_>,
) -> Result<Restriction, String> {
    match (on, op) {
        (On::Title, Op::Contains) => Ok(Restriction::TitleContains(text(value)?)),
        (On::Published, Op::Eq) => Ok(Restriction::Status(boolean(value)?)),
        (On::Published, Op::Ne) => Ok(Restriction::Status(!boolean(value)?)),
        (On::Author, Op::Eq) if value.as_str() == Some(VIEWER) => Ok(match cx.viewer {
            Some(viewer) => Restriction::Owner(viewer),
            // Nobody is signed in: nobody's items.
            None => Restriction::Ids(Vec::new()),
        }),
        (On::Author, Op::Eq) => Ok(Restriction::Owner(id(value)?)),
        (On::Author, Op::In) => Ok(Restriction::AnyOf(
            list(value)?
                .iter()
                .map(|item| id(item).map(Restriction::Owner))
                .collect::<Result<_, _>>()?,
        )),
        (On::Created | On::Updated, Op::WithinDays) => {
            let bound = TimeBound {
                op: TimeOp::Gte,
                at: days_ago(value, cx.now)?,
            };
            Ok(time_restriction(on, bound))
        }
        (On::Created | On::Updated, op) if time_op(op).is_some() => {
            let bound = TimeBound {
                op: time_op(op).ok_or_else(|| not_for(on, op))?,
                at: moment(value)?,
            };
            Ok(time_restriction(on, bound))
        }
        (On::Language, Op::Eq) => Ok(languages(std::slice::from_ref(value), cx)?),
        (On::Language, Op::In) => Ok(languages(list(value)?, cx)?),
        _ => Err(not_for(on, op)),
    }
}

fn time_restriction(on: On, bound: TimeBound) -> Restriction {
    if on == On::Updated {
        Restriction::Updated(bound)
    } else {
        Restriction::Created(bound)
    }
}

/// A language tag as stored (lower case), or `page` for the page's language.
fn languages(values: &[Value], cx: &Context<'_>) -> Result<Restriction, String> {
    let mut codes = Vec::new();
    for value in values {
        let code = match value.as_str() {
            Some(PAGE_LANGUAGE) => cx.language.to_owned(),
            Some(code) if is_language(code) => code.to_ascii_lowercase(),
            _ => return Err("must be language codes, or `page` for the page's language".to_owned()),
        };
        // Items written before languages existed are in the site language.
        if code == cx.site_language
            && !codes
                .iter()
                .any(|known| known == corlith_entity::DEFAULT_LANGCODE)
        {
            codes.push(corlith_entity::DEFAULT_LANGCODE.to_owned());
        }
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    Ok(Restriction::Langcodes(codes))
}

fn is_language(tag: &str) -> bool {
    let mut parts = tag.split('-');
    tag.len() <= 12
        && parts.next().is_some_and(|first| {
            (2..=3).contains(&first.len()) && first.chars().all(|c| c.is_ascii_alphabetic())
        })
        && parts.all(|part| {
            (2..=8).contains(&part.len()) && part.chars().all(|c| c.is_ascii_alphanumeric())
        })
}

/// One scalar compared with a field of `kind`.
fn scalar(kind: FieldKind, value: &Value) -> Result<Value, String> {
    match kind {
        FieldKind::Text => text(value).map(Value::String),
        FieldKind::Number { integer } => match value {
            Value::Number(number) if !integer || number.as_i64().is_some() => {
                Ok(Value::Number(number.clone()))
            }
            Value::Number(_) => Err("must be a whole number".to_owned()),
            _ => Err("must be a number".to_owned()),
        },
        FieldKind::Boolean => boolean(value).map(Value::Bool),
        // Ids are compared as stored: lower case, hyphenated.
        FieldKind::Reference => id(value).map(|id| Value::String(id.hyphenated().to_string())),
        FieldKind::DateTime | FieldKind::Opaque => Err("cannot be compared this way".to_owned()),
    }
}

fn bound(kind: FieldKind, value: &Value) -> Result<Comparable, String> {
    match kind {
        FieldKind::Number { integer } => match scalar(kind, value)? {
            Value::Number(number) if !integer || number.as_i64().is_some() => {
                Ok(Comparable::Number(number))
            }
            _ => Err("must be a number".to_owned()),
        },
        FieldKind::DateTime => moment(value).map(Comparable::DateTime),
        _ => Err("cannot be compared this way".to_owned()),
    }
}

/// The condition `op value` on a field of `kind`: the operators its kind takes (and
/// `within_days` for dates and times), each value typed by the kind.
pub fn field_condition(
    kind: FieldKind,
    op: Op,
    value: &Value,
    cx: &Context<'_>,
) -> Result<Condition, String> {
    let allowed = kind.operators().contains(&op.name())
        || (op == Op::WithinDays && kind == FieldKind::DateTime);
    if !allowed {
        return Err(match kind.operators() {
            [] => "this field cannot be selected on".to_owned(),
            operators => format!(
                "`{}` is not a condition of this field (it takes {})",
                op.name(),
                operators.join(", ")
            ),
        });
    }
    Ok(match op {
        Op::Eq => Condition::Eq(scalar(kind, value)?),
        Op::Ne => Condition::Ne(scalar(kind, value)?),
        Op::In => Condition::In(
            list(value)?
                .iter()
                .map(|item| scalar(kind, item))
                .collect::<Result<_, _>>()?,
        ),
        Op::Contains => Condition::Contains(text(value)?),
        Op::Gt => Condition::Gt(bound(kind, value)?),
        Op::Gte => Condition::Gte(bound(kind, value)?),
        Op::Lt => Condition::Lt(bound(kind, value)?),
        Op::Lte => Condition::Lte(bound(kind, value)?),
        Op::IsNull => {
            none(value)?;
            Condition::IsNull
        }
        Op::IsNotNull => {
            none(value)?;
            Condition::IsNotNull
        }
        Op::WithinDays => Condition::Gte(Comparable::DateTime(days_ago(value, cx.now)?)),
    })
}

/// The operators a visitor filter on a property may use.
const VISITOR_OPS: [Op; 5] = [Op::Eq, Op::In, Op::Contains, Op::Gte, Op::Lte];

/// Why a visitor filter on property `on` cannot use `op`, if it cannot.
pub fn visitor_property_problem(on: On, op: Op) -> Option<String> {
    let fits = match on {
        On::Title => op == Op::Contains,
        On::Author | On::Language => op == Op::Eq,
        On::Created | On::Updated => matches!(op, Op::Gte | Op::Lte),
        On::Published | On::Field => false,
    };
    (!fits).then(|| match on {
        On::Title => "a title filter is `contains`".to_owned(),
        On::Author | On::Language => format!("a {} filter is `eq`", on.name()),
        On::Created | On::Updated => format!("a {} filter is `gte` or `lte`", on.name()),
        On::Published | On::Field => format!("visitors cannot filter on `{}`", on.name()),
    })
}

/// Why a visitor filter on a field of `kind` cannot use `op`, if it cannot.
pub fn visitor_field_problem(kind: FieldKind, op: Op) -> Option<String> {
    if VISITOR_OPS.contains(&op) && kind.operators().contains(&op.name()) {
        return None;
    }
    let offered: Vec<&str> = VISITOR_OPS
        .iter()
        .map(|op| op.name())
        .filter(|op| kind.operators().contains(op))
        .collect();
    Some(if offered.is_empty() {
        "visitors cannot filter on this field".to_owned()
    } else {
        format!("a filter on this field is one of {}", offered.join(", "))
    })
}

/// One criterion (a condition or a group) compiled.
fn criterion(item: &Criterion, fields: &FieldMap, cx: &Context<'_>) -> Result<Restriction, String> {
    match item {
        Criterion::Condition {
            on: On::Field,
            field: Some(field),
            op,
            value,
            quantifier,
        } => {
            let kind = fields
                .kind(field)
                .ok_or_else(|| format!("`{field}` is not a field here"))?;
            Ok(field_restriction(
                field,
                *quantifier,
                field_condition(kind, *op, value, cx)?,
            ))
        }
        Criterion::Condition { on: On::Field, .. } => Err("names no field".to_owned()),
        Criterion::Condition { on, op, value, .. } => property_restriction(*on, *op, value, cx),
        Criterion::Group { matching, items } => group(*matching, items, fields, cx),
    }
}

/// A field restriction.
pub fn field_restriction(
    field: &MachineName,
    quantifier: Quantifier,
    condition: Condition,
) -> Restriction {
    Restriction::Field(FieldRestriction {
        name: field.clone(),
        quantifier,
        condition,
    })
}

fn group(
    matching: Match,
    items: &[Criterion],
    fields: &FieldMap,
    cx: &Context<'_>,
) -> Result<Restriction, String> {
    let compiled = items
        .iter()
        .map(|item| criterion(item, fields, cx))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(match matching {
        Match::All => Restriction::AllOf(compiled),
        // An empty "any" group would match nothing; with no criteria a group selects all.
        Match::Any if compiled.is_empty() => Restriction::AllOf(compiled),
        Match::Any => Restriction::AnyOf(compiled),
    })
}

/// The sort keys of `sorts` (newest first when there are none).
pub fn sort_keys(sorts: &[SortSpec]) -> Vec<(SortKey, Direction)> {
    if sorts.is_empty() {
        return vec![(SortKey::CreatedAt, Direction::Desc)];
    }
    sorts
        .iter()
        .filter_map(|sort| {
            let key = match (sort.by, &sort.field) {
                (SortBy::Created, _) => SortKey::CreatedAt,
                (SortBy::Updated, _) => SortKey::UpdatedAt,
                (SortBy::Title, _) => SortKey::Title,
                (SortBy::Field, Some(field)) => SortKey::Field(field.clone()),
                (SortBy::Field, None) => return None,
            };
            let direction = if sort.descending {
                Direction::Desc
            } else {
                Direction::Asc
            };
            Some((key, direction))
        })
        .collect()
}

impl Listing {
    /// The listing's criteria as one restriction (its bundles excluded: the query is limited
    /// to them separately).
    pub fn restriction(&self, fields: &FieldMap, cx: &Context<'_>) -> Result<Restriction, String> {
        group(self.criteria.matching, &self.criteria.items, fields, cx)
    }

    /// The restriction of the address parameter's value `value` (an id). For a term: items
    /// whose term field holds it; for an author: the items they own.
    pub fn parameter_restriction(&self, value: Uuid) -> Option<Restriction> {
        match self.parameter.as_ref()? {
            AddressParameter::Term { field, .. } => Some(field_restriction(
                field,
                Quantifier::Any,
                Condition::Eq(Value::String(value.hyphenated().to_string())),
            )),
            AddressParameter::Author { .. } => Some(Restriction::Owner(value)),
        }
    }
}

/// A number from a visitor's text (`integer`: a whole one).
pub(crate) fn number_from(text: &str, integer: bool) -> Option<Value> {
    let number: Number = serde_json::from_str(text.trim()).ok()?;
    (!integer || number.as_i64().is_some()).then_some(Value::Number(number))
}
