//! What a visitor may change: the declared visitor filters and sorts and the page, read from
//! the page address's query (or the web API's).
//!
//! Only the keys the definition declares are read; every value is bounded
//! ([`MAX_VISITOR_VALUE_CHARS`], [`MAX_VISITOR_VALUES`]), held to the filter's choices when it
//! has some, and typed by what it compares with before it becomes a condition (see
//! [`crate::compile`]). In **strict** mode (the web API) anything unknown, repeated or invalid
//! is refused; in **lenient** mode (pages, where other parameters such as campaign tags are
//! common) it is ignored â€” never passed on â€” and the canonical form ([`VisitorInput::canonical`],
//! the page cache's key) holds only what was used.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Identifier, Text, ValidationErrors, msg};
use corlith_entity::{Direction, FieldKind, Quantifier, Restriction, SortKey};
use serde_json::Value;
use uuid::Uuid;

use crate::compile::{self, Context, FieldMap, field_restriction, number_from, sort_keys};
use crate::definition::{Listing, On, Op, Paging, SortSpec, Used, VisitorFilter};
use crate::{MAX_PAGES, MAX_VISITOR_VALUE_CHARS, MAX_VISITOR_VALUES};

/// Most query parameters read at all (strict mode refuses more).
pub const MAX_PARAMS: usize = 32;

/// A visitor's checked choices.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VisitorInput {
    /// The visitor filters given, in declaration order.
    pub filters: Vec<Chosen>,
    /// The index of the chosen visitor sort.
    pub sort: Option<usize>,
    /// The page, from 0.
    pub page: u64,
}

/// One visitor filter as given.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    /// The index of the filter in the definition.
    pub index: usize,
    /// The value, typed (the JSON a condition takes).
    pub value: Value,
    /// The value as the visitor wrote it (trimmed), to show back.
    pub raw: String,
}

/// One value of a visitor filter, typed (the JSON a condition takes).
fn typed(filter: &VisitorFilter, kind: Option<FieldKind>, raw: &str) -> Result<Value, Text> {
    let raw = raw.trim();
    if raw.chars().count() > MAX_VISITOR_VALUE_CHARS {
        return Err(msg!("listing-value-too-long", max = MAX_VISITOR_VALUE_CHARS).into());
    }
    if raw.chars().any(char::is_control) {
        return Err(msg!("listing-control-characters").into());
    }
    if !filter.choices.is_empty() && !filter.choices.iter().any(|choice| choice.value == raw) {
        return Err(msg!("listing-not-a-choice").into());
    }
    let id = || {
        Uuid::try_parse(raw)
            .map(|id| Value::String(id.hyphenated().to_string()))
            .map_err(|_| Text::from(msg!("listing-not-id")))
    };
    match (filter.on, kind) {
        (On::Title, _) => Ok(Value::String(raw.to_owned())),
        (On::Author, _) => id(),
        (On::Language, _) => Ok(Value::String(raw.to_ascii_lowercase())),
        (On::Created | On::Updated, _) | (On::Field, Some(FieldKind::DateTime)) => {
            moment(raw, filter.op).map(Value::String)
        }
        (On::Field, Some(FieldKind::Text)) => Ok(Value::String(raw.to_owned())),
        (On::Field, Some(FieldKind::Number { integer })) => {
            number_from(raw, integer).ok_or_else(|| msg!("listing-not-number").into())
        }
        (On::Field, Some(FieldKind::Boolean)) => match raw {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(msg!("listing-boolean-form").into()),
        },
        (On::Field, Some(FieldKind::Reference)) => id(),
        _ => Err(msg!("listing-cannot-filter").into()),
    }
}

/// A date (`YYYY-MM-DD`: the start of that day, or for `lte` its end, in UTC) or an RFC 3339
/// time, as RFC 3339.
fn moment(raw: &str, op: Op) -> Result<String, Text> {
    if let Ok(at) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Ok(at.with_timezone(&chrono::Utc).to_rfc3339());
    }
    let date = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .map_err(|_| Text::from(msg!("listing-not-date")))?;
    let time = if op == Op::Lte {
        date.and_hms_micro_opt(23, 59, 59, 999_999)
    } else {
        date.and_hms_opt(0, 0, 0)
    }
    .ok_or_else(|| Text::from(msg!("listing-not-date")))?;
    Ok(time.and_utc().to_rfc3339())
}

impl VisitorInput {
    /// Read `pairs` (the query, in order) for `listing`. `extra` names further keys the caller
    /// reads itself (the web API's `cursor`), which are neither refused nor used here.
    pub fn parse(
        listing: &Listing,
        fields: &FieldMap,
        pairs: &[(String, String)],
        strict: bool,
        extra: &[&str],
    ) -> Result<Self, ValidationErrors> {
        let mut errors = ValidationErrors::new();
        if pairs.len() > MAX_PARAMS && strict {
            errors.add("query", msg!("listing-params-count", max = MAX_PARAMS));
            return Err(errors);
        }
        let mut grouped: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (key, value) in pairs.iter().take(MAX_PARAMS) {
            grouped
                .entry(key.as_str())
                .or_default()
                .push(value.as_str());
        }
        let mut input = Self::default();
        for (key, values) in &grouped {
            let known = *key == "page"
                || *key == "sort"
                || extra.contains(key)
                || listing
                    .visitor_filters
                    .iter()
                    .any(|filter| filter.key.as_str() == *key);
            if !known && strict {
                errors.add(*key, msg!("listing-unknown-param"));
            }
            if values.len() > 1 && known && strict {
                errors.add(*key, msg!("listing-given-once"));
            }
        }
        let single = |key: &str| -> Option<&str> {
            match grouped.get(key).map(Vec::as_slice) {
                Some([value]) => Some(value).copied(),
                _ => None,
            }
        };
        for (index, filter) in listing.visitor_filters.iter().enumerate() {
            let Some(raw) = single(filter.key.as_str()) else {
                continue;
            };
            if raw.trim().is_empty() {
                continue;
            }
            let kind = filter
                .field
                .as_ref()
                .and_then(|field| fields.kind_at(filter.through.as_ref(), field));
            let value = if filter.op == Op::In {
                let parts: Vec<&str> = raw
                    .split(',')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .collect();
                if parts.is_empty() || parts.len() > MAX_VISITOR_VALUES {
                    Err(msg!("listing-takes-values", max = MAX_VISITOR_VALUES).into())
                } else {
                    parts
                        .into_iter()
                        .map(|part| typed(filter, kind, part))
                        .collect::<Result<Vec<_>, _>>()
                        .map(Value::Array)
                }
            } else {
                typed(filter, kind, raw)
            };
            match value {
                Ok(value) => input.filters.push(Chosen {
                    index,
                    value,
                    raw: raw.trim().to_owned(),
                }),
                Err(problem) if strict => {
                    errors.add(filter.key.as_str(), problem);
                }
                Err(_) => {}
            }
        }
        if let Some(raw) = single("sort").filter(|raw| !raw.is_empty()) {
            match listing
                .visitor_sorts
                .iter()
                .position(|choice| choice.key.as_str() == raw)
            {
                Some(index) => input.sort = Some(index),
                None if strict => {
                    errors.add("sort", msg!("listing-unknown-sort"));
                }
                None => {}
            }
        }
        if let Some(raw) = single("page") {
            match raw.parse::<u64>() {
                Ok(page) if (1..=MAX_PAGES).contains(&page) => input.page = page - 1,
                _ if strict => {
                    errors.add("page", msg!("listing-page-range", max = MAX_PAGES));
                }
                _ => {}
            }
        }
        if listing.paging == Paging::None {
            input.page = 0;
        }
        if errors.is_empty() {
            Ok(input)
        } else {
            Err(errors)
        }
    }

    /// The fields the visitor's choices select or sort on.
    pub fn fields(&self, listing: &Listing) -> BTreeSet<Used> {
        let mut out: BTreeSet<Used> = self
            .filters
            .iter()
            .filter_map(|chosen| listing.visitor_filters.get(chosen.index))
            .flat_map(VisitorFilter::fields)
            .collect();
        if let Some(choice) = self.sort.and_then(|index| listing.visitor_sorts.get(index)) {
            out.extend(choice.sort.iter().flat_map(SortSpec::fields));
        }
        out
    }

    /// Whether the visitor chose among the values of the listed items' own field `field`.
    pub fn selects(&self, listing: &Listing, field: &Identifier) -> bool {
        self.filters.iter().any(|chosen| {
            listing
                .visitor_filters
                .get(chosen.index)
                .is_some_and(|filter| filter.selects(field))
        })
    }

    /// The visitor's filters as one restriction (`None` without any).
    pub fn restriction(
        &self,
        listing: &Listing,
        fields: &FieldMap,
        cx: &Context<'_>,
    ) -> Result<Option<Restriction>, Text> {
        let mut parts = Vec::new();
        for Chosen { index, value, .. } in &self.filters {
            let Some(filter) = listing.visitor_filters.get(*index) else {
                continue;
            };
            let through = filter.through.as_ref();
            let condition = match (&filter.field, filter.on) {
                (Some(field), On::Field) => {
                    let kind = compile::kind_of(fields, through, field)?;
                    field_restriction(
                        field,
                        Quantifier::Any,
                        compile::field_condition(kind, filter.op, value, cx)?,
                    )
                }
                (_, on) => compile::property_restriction(on, filter.op, value, cx)?,
            };
            parts.push(compile::on_item(fields, through, condition)?);
        }
        Ok((!parts.is_empty()).then_some(Restriction::AllOf(parts)))
    }

    /// The visitor's chosen sort order, else the listing's.
    pub fn sorts<'a>(&self, listing: &'a Listing) -> &'a [SortSpec] {
        match self.sort.and_then(|index| listing.visitor_sorts.get(index)) {
            Some(choice) => &choice.sort,
            None => &listing.sort,
        }
    }

    /// The sort keys of [`sorts`](Self::sorts).
    pub fn sort_keys(&self, listing: &Listing) -> Vec<(SortKey, Direction)> {
        sort_keys(self.sorts(listing))
    }

    /// An unambiguous text of what was used (the page cache's key, beside the path): the
    /// filters by key with their typed values, the sort's key and the page.
    pub fn canonical(&self, listing: &Listing) -> String {
        let filters: Vec<(&str, &Value)> = self
            .filters
            .iter()
            .filter_map(|chosen| {
                Some((
                    listing.visitor_filters.get(chosen.index)?.key.as_str(),
                    &chosen.value,
                ))
            })
            .collect();
        let sort = self
            .sort
            .and_then(|index| listing.visitor_sorts.get(index))
            .map(|choice| choice.key.as_str());
        serde_json::json!({ "f": filters, "s": sort, "p": self.page }).to_string()
    }

    /// The visitor's choices by key, as the page shows them back (as written).
    pub fn shown(&self, listing: &Listing) -> serde_json::Map<String, Value> {
        self.filters
            .iter()
            .filter_map(|chosen| {
                let key = listing.visitor_filters.get(chosen.index)?.key.to_string();
                Some((key, Value::String(chosen.raw.clone())))
            })
            .collect()
    }

    /// The visitor's chosen sort order's key.
    pub fn sort_key<'a>(&self, listing: &'a Listing) -> Option<&'a str> {
        self.sort
            .and_then(|index| listing.visitor_sorts.get(index))
            .map(|choice| choice.key.as_str())
    }
}
