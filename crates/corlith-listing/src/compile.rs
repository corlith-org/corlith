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
use corlith_core::{Identifier, KeyName, Text, msg};
use corlith_entity::{
    Comparable, Condition, Direction, FieldDefinition, FieldKind, FieldRestriction, Quantifier,
    Restriction, SortKey, Subtype, TimeBound, TimeOp,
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

/// The fields of the subtypes a listing covers: each field's definition, kind and the subtypes
/// that have it (one type in all of them).
#[derive(Debug, Clone, Default)]
pub struct FieldMap(BTreeMap<String, (FieldDefinition, Vec<Identifier>)>);

impl FieldMap {
    /// The fields of `subtypes`; refused when one field name has two types.
    pub fn of(subtypes: &[Subtype]) -> Result<Self, Text> {
        let mut map: BTreeMap<String, (FieldDefinition, Vec<Identifier>)> = BTreeMap::new();
        for subtype in subtypes {
            for field in &subtype.fields {
                match map.get_mut(field.name.as_str()) {
                    Some((known, holders)) => {
                        if known.field_type != field.field_type {
                            return Err(msg!(
                                "listing-field-type-conflict",
                                field = field.name.as_str()
                            )
                            .into());
                        }
                        holders.push(subtype.name.clone());
                    }
                    None => {
                        map.insert(
                            field.name.to_string(),
                            (field.clone(), vec![subtype.name.clone()]),
                        );
                    }
                }
            }
        }
        Ok(Self(map))
    }

    pub fn kind(&self, name: &Identifier) -> Option<FieldKind> {
        self.definition(name)
            .map(|field| FieldKind::of(field.field_type.as_str()))
    }

    pub fn definition(&self, name: &Identifier) -> Option<&FieldDefinition> {
        self.0.get(name.as_str()).map(|(field, _)| field)
    }

    /// The subtypes that have field `name`.
    pub fn holders(&self, name: &Identifier) -> &[Identifier] {
        self.0
            .get(name.as_str())
            .map_or(&[][..], |(_, holders)| holders.as_slice())
    }
}

/// Whether `field` references terms.
pub fn references_terms(field: &FieldDefinition) -> bool {
    corlith_display::registry::references_terms(field)
}

fn text(value: &Value) -> Result<String, Text> {
    match value {
        Value::String(text) if !text.trim().is_empty() => {
            if text.chars().count() > MAX_TEXT_CHARS {
                Err(msg!("listing-text-too-long", max = MAX_TEXT_CHARS).into())
            } else if text.chars().any(char::is_control) {
                Err(msg!("listing-control-characters").into())
            } else {
                Ok(text.clone())
            }
        }
        _ => Err(msg!("listing-must-be-text").into()),
    }
}

fn boolean(value: &Value) -> Result<bool, Text> {
    value
        .as_bool()
        .ok_or_else(|| msg!("listing-must-be-boolean").into())
}

/// The stable key `value` names a term by (`key:<term set>/<key>`), if it does.
pub fn named_term(value: &Value) -> Option<KeyName> {
    KeyName::parse(value.as_str()?)
}

fn id(value: &Value) -> Result<Uuid, Text> {
    value
        .as_str()
        .and_then(|text| Uuid::try_parse(text).ok())
        .ok_or_else(|| msg!("listing-must-be-id").into())
}

fn moment(value: &Value) -> Result<DateTime<Utc>, Text> {
    value
        .as_str()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.with_timezone(&Utc))
        .ok_or_else(|| msg!("listing-must-be-moment").into())
}

fn days_ago(value: &Value, now: DateTime<Utc>) -> Result<DateTime<Utc>, Text> {
    let days = value
        .as_i64()
        .filter(|days| (1..=MAX_WITHIN_DAYS).contains(days))
        .ok_or_else(|| Text::from(msg!("listing-days-range", max = MAX_WITHIN_DAYS)))?;
    Ok(now - TimeDelta::days(days))
}

fn none(value: &Value) -> Result<(), Text> {
    if value.is_null() {
        Ok(())
    } else {
        Err(msg!("listing-takes-no-value").into())
    }
}

/// The values of an `in`: a list of 1 to [`MAX_IN_VALUES`].
fn list(value: &Value) -> Result<&Vec<Value>, Text> {
    match value {
        Value::Array(items) if !items.is_empty() && items.len() <= MAX_IN_VALUES => Ok(items),
        _ => Err(msg!("listing-list-size", max = MAX_IN_VALUES).into()),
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

fn not_for(on: On, op: Op) -> Text {
    msg!("listing-no-condition", on = on.name(), op = op.name()).into()
}

/// The restriction of a condition on an item's own property `on` (never `field`).
pub fn property_restriction(
    on: On,
    op: Op,
    value: &Value,
    cx: &Context<'_>,
) -> Result<Restriction, Text> {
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
fn languages(values: &[Value], cx: &Context<'_>) -> Result<Restriction, Text> {
    let mut codes = Vec::new();
    for value in values {
        let code = match value.as_str() {
            Some(PAGE_LANGUAGE) => cx.language.to_owned(),
            Some(code) if is_language(code) => code.to_ascii_lowercase(),
            _ => return Err(msg!("listing-language-codes").into()),
        };
        // Items written before languages existed are in the site language.
        if code == cx.site_language
            && !codes
                .iter()
                .any(|known| known == corlith_entity::DEFAULT_LANGUAGE)
        {
            codes.push(corlith_entity::DEFAULT_LANGUAGE.to_owned());
        }
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    Ok(Restriction::Languages(codes))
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
fn scalar(kind: FieldKind, value: &Value) -> Result<Value, Text> {
    match kind {
        FieldKind::Text => text(value).map(Value::String),
        FieldKind::Number { integer } => match value {
            Value::Number(number) if !integer || number.as_i64().is_some() => {
                Ok(Value::Number(number.clone()))
            }
            Value::Number(_) => Err(msg!("listing-must-be-whole").into()),
            _ => Err(msg!("listing-must-be-number").into()),
        },
        FieldKind::Boolean => boolean(value).map(Value::Bool),
        // Ids are compared as stored: lower case, hyphenated.
        // A term named by its key is looked up before a listing runs; as it is, the text is no id,
        // so it equals nothing.
        FieldKind::Reference => match named_term(value) {
            Some(name) => Ok(Value::String(name.to_string())),
            None => id(value).map(|id| Value::String(id.hyphenated().to_string())),
        },
        FieldKind::DateTime | FieldKind::Opaque => Err(msg!("listing-cannot-compare").into()),
    }
}

fn bound(kind: FieldKind, value: &Value) -> Result<Comparable, Text> {
    match kind {
        FieldKind::Number { integer } => match scalar(kind, value)? {
            Value::Number(number) if !integer || number.as_i64().is_some() => {
                Ok(Comparable::Number(number))
            }
            _ => Err(msg!("listing-must-be-number").into()),
        },
        FieldKind::DateTime => moment(value).map(Comparable::DateTime),
        _ => Err(msg!("listing-cannot-compare").into()),
    }
}

/// The condition `op value` on a field of `kind`: the operators its kind takes (and
/// `within_days` and `upcoming` for dates and times), each value typed by the kind.
pub fn field_condition(
    kind: FieldKind,
    op: Op,
    value: &Value,
    cx: &Context<'_>,
) -> Result<Condition, Text> {
    let allowed = kind.operators().contains(&op.name())
        || (op.counts_from_now() && kind == FieldKind::DateTime);
    if !allowed {
        return Err(match kind.operators() {
            [] => msg!("listing-field-no-select"),
            operators => msg!(
                "listing-not-field-condition",
                op = op.name(),
                operators = operators.join(", ")
            ),
        }
        .into());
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
        Op::Upcoming => {
            none(value)?;
            Condition::Gte(Comparable::DateTime(cx.now))
        }
    })
}

/// The operators a visitor filter on a property may use.
const VISITOR_OPS: [Op; 5] = [Op::Eq, Op::In, Op::Contains, Op::Gte, Op::Lte];

/// Why a visitor filter on property `on` cannot use `op`, if it cannot.
pub fn visitor_property_problem(on: On, op: Op) -> Option<Text> {
    let fits = match on {
        On::Title => op == Op::Contains,
        On::Author | On::Language => op == Op::Eq,
        On::Created | On::Updated => matches!(op, Op::Gte | Op::Lte),
        On::Published | On::Field => false,
    };
    (!fits).then(|| {
        match on {
            On::Title => msg!("listing-visitor-title"),
            On::Author | On::Language => msg!("listing-visitor-eq", on = on.name()),
            On::Created | On::Updated => msg!("listing-visitor-range", on = on.name()),
            On::Published | On::Field => msg!("listing-visitor-no-filter", on = on.name()),
        }
        .into()
    })
}

/// Why a visitor filter on a field of `kind` cannot use `op`, if it cannot.
pub fn visitor_field_problem(kind: FieldKind, op: Op) -> Option<Text> {
    if VISITOR_OPS.contains(&op) && kind.operators().contains(&op.name()) {
        return None;
    }
    let offered: Vec<&str> = VISITOR_OPS
        .iter()
        .map(|op| op.name())
        .filter(|op| kind.operators().contains(op))
        .collect();
    Some(
        if offered.is_empty() {
            msg!("listing-visitor-field-none")
        } else {
            msg!(
                "listing-visitor-field-one-of",
                operators = offered.join(", ")
            )
        }
        .into(),
    )
}

/// One criterion (a condition or a group) compiled.
fn criterion(item: &Criterion, fields: &FieldMap, cx: &Context<'_>) -> Result<Restriction, Text> {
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
                .ok_or_else(|| Text::from(msg!("listing-not-a-field", field = field.as_str())))?;
            Ok(field_restriction(
                field,
                *quantifier,
                field_condition(kind, *op, value, cx)?,
            ))
        }
        Criterion::Condition { on: On::Field, .. } => Err(msg!("listing-names-no-field").into()),
        Criterion::Condition { on, op, value, .. } => property_restriction(*on, *op, value, cx),
        Criterion::Group { matching, items } => group(*matching, items, fields, cx),
    }
}

/// A field restriction.
pub fn field_restriction(
    field: &Identifier,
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
) -> Result<Restriction, Text> {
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
    /// The listing's criteria as one restriction (its subtypes excluded: the query is limited
    /// to them separately).
    pub fn restriction(&self, fields: &FieldMap, cx: &Context<'_>) -> Result<Restriction, Text> {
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
