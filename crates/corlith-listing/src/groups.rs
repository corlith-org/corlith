//! Groups: a listing's items counted and summed up by a value they share, instead of shown one
//! by one.
//!
//! What a listing groups by is a field holding one value, or a reference field (a group for
//! each item it names). The figures are of number and date fields of the items themselves.
//! Which items are counted, and which referenced items make a group, is decided for each viewer
//! where the listing runs (the kernel's `listings`).

use std::collections::BTreeSet;

use corlith_core::{Identifier, ValidationErrors, msg};
use corlith_entity::{
    Direction, FieldDefinition, FieldKind, GroupBy, GroupOrder, Grouping, Restriction,
};
use serde::{Deserialize, Serialize};

use crate::compile::FieldMap;
use crate::definition::{AddressParameter, Layout, Listing, Op};

/// Most groups a listing shows.
pub const MAX_SHOWN_GROUPS: u32 = corlith_entity::MAX_GROUPS - 1;
/// Most figures of one group.
pub const MAX_TOTALS: usize = 6;

/// How a listing groups its items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Groups {
    /// The field whose value, or whose referenced item, the items of a group share.
    pub field: Identifier,
    #[serde(default)]
    pub layout: Layout,
    /// What is said of each group (at least one figure).
    #[serde(default = "counted")]
    pub totals: Vec<Total>,
    #[serde(default)]
    pub order: Order,
    #[serde(default)]
    pub descending: bool,
    /// The most groups shown.
    #[serde(default = "most")]
    pub limit: u32,
}

fn counted() -> Vec<Total> {
    vec![Total {
        of: Figure::Count,
        field: None,
    }]
}

fn most() -> u32 {
    50
}

/// What groups are ordered by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// Their value, or the title of the item they stand for.
    #[default]
    Name,
    /// How many items they have.
    Count,
}

/// A figure of a group.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Total {
    pub of: Figure,
    /// The field it is of, for every figure but the count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<Identifier>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Figure {
    /// How many items there are.
    Count,
    Sum,
    Average,
    Minimum,
    Maximum,
}

impl Figure {
    /// Whether it can be of a field of `kind`: dates have an earliest and a latest only.
    pub fn suits(self, kind: FieldKind) -> bool {
        match kind {
            FieldKind::Number { .. } => self != Self::Count,
            FieldKind::DateTime => matches!(self, Self::Minimum | Self::Maximum),
            _ => false,
        }
    }
}

/// How a visitor gets from a group to its items, on the listing's own page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GroupLink {
    /// The value is the last part of the address (the address parameter).
    Address,
    /// The value is that of a visitor filter.
    Filter { key: Identifier },
}

/// Whether items can be grouped by `field`: a reference, or one short value.
pub fn can_group(field: &FieldDefinition) -> bool {
    match FieldKind::of(field.field_type.as_str()) {
        FieldKind::Reference => true,
        FieldKind::Text => {
            field.field_type.as_str() != "long_text" && !field.cardinality.is_multiple()
        }
        FieldKind::Number { .. } | FieldKind::Boolean => !field.cardinality.is_multiple(),
        FieldKind::DateTime | FieldKind::Opaque => false,
    }
}

impl Groups {
    /// The fields of the items it reads: what it groups by and what its figures are of.
    pub fn fields(&self) -> impl Iterator<Item = &Identifier> {
        std::iter::once(&self.field).chain(self.totals.iter().filter_map(|t| t.field.as_ref()))
    }

    /// The fields its figures are of, each once.
    pub fn measured(&self) -> Vec<Identifier> {
        let fields: BTreeSet<&Identifier> = self
            .totals
            .iter()
            .filter_map(|t| t.field.as_ref())
            .collect();
        fields.into_iter().cloned().collect()
    }

    pub(crate) fn problems(&self, errors: &mut ValidationErrors) {
        if self.totals.is_empty() || self.totals.len() > MAX_TOTALS {
            errors.add(
                "groups.totals",
                msg!("listing-totals-count", max = MAX_TOTALS),
            );
        }
        if self.totals.iter().collect::<BTreeSet<_>>().len() != self.totals.len() {
            errors.add("groups.totals", msg!("listing-used-twice"));
        }
        for (index, total) in self.totals.iter().enumerate() {
            if (total.of == Figure::Count) == total.field.is_some() {
                errors.add(
                    format!("groups.totals.{index}"),
                    msg!("listing-total-field-exactly"),
                );
            }
        }
        if !(1..=MAX_SHOWN_GROUPS).contains(&self.limit) {
            errors.add(
                "groups.limit",
                msg!("listing-page-size", max = MAX_SHOWN_GROUPS),
            );
        }
    }

    pub(crate) fn problems_against(&self, fields: &FieldMap, errors: &mut ValidationErrors) {
        let field = self.field.as_str();
        let problem = match fields.kind(&self.field) {
            None => Some(msg!("listing-not-a-field", field = field)),
            Some(_) if !fields.every(&self.field, can_group) => {
                Some(msg!("listing-cannot-group", field = field))
            }
            Some(FieldKind::Reference) if fields.target(&self.field).is_none() => {
                Some(msg!("listing-cannot-follow", field = field))
            }
            Some(_) => None,
        };
        if let Some(problem) = problem {
            errors.add("groups.field", problem);
        }
        for (index, total) in self.totals.iter().enumerate() {
            let Some(field) = &total.field else {
                continue;
            };
            let single = fields.every(field, |field| !field.cardinality.is_multiple());
            let problem = match fields.kind(field) {
                None => Some(msg!("listing-not-a-field", field = field.as_str())),
                Some(kind) if !single || !total.of.suits(kind) => {
                    Some(msg!("listing-cannot-total", field = field.as_str()))
                }
                Some(_) => None,
            };
            if let Some(problem) = problem {
                errors.add(format!("groups.totals.{index}"), problem);
            }
        }
    }

    /// The question the database is asked: one group more than are shown, to say whether there
    /// are more. `None` for a field that cannot be grouped by.
    pub fn grouping(&self, fields: &FieldMap, limit: u32) -> Option<Grouping> {
        let by = match fields.kind(&self.field)? {
            FieldKind::Reference => {
                GroupBy::Reference(fields.through(&self.field, Restriction::AllOf(Vec::new()))?)
            }
            _ => GroupBy::Field(self.field.clone()),
        };
        Some(Grouping {
            by,
            fields: self.measured(),
            order: match self.order {
                Order::Name => GroupOrder::Key,
                Order::Count => GroupOrder::Count,
            },
            direction: if self.descending {
                Direction::Desc
            } else {
                Direction::Asc
            },
            limit: self.limit.min(limit).saturating_add(1),
        })
    }
}

impl Listing {
    /// How a visitor gets to the items of one group: by the address parameter, or by the first
    /// visitor filter, on the field the listing groups by.
    pub fn group_link(&self) -> Option<GroupLink> {
        let groups = self.groups.as_ref()?;
        self.page.as_ref()?;
        if let Some(AddressParameter::Term { field, .. }) = &self.parameter
            && *field == groups.field
        {
            return Some(GroupLink::Address);
        }
        self.visitor_filters
            .iter()
            .find(|filter| filter.selects(&groups.field))
            .map(|filter| GroupLink::Filter {
                key: filter.key.clone(),
            })
    }
}

impl crate::VisitorFilter {
    /// Whether it leaves the items with one value (or some) of their own field `field`.
    pub fn selects(&self, field: &Identifier) -> bool {
        self.through.is_none()
            && self.field.as_ref() == Some(field)
            && matches!(self.op, Op::Eq | Op::In)
    }
}
