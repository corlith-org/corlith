//! The groups of a listing: its items counted and summed up by a value or a referenced item they
//! share.
//!
//! **What a figure may tell.** A count or a sum of items the viewer may not see would tell of
//! them, so none is counted:
//!
//! * the database counts what a list of the same items would hold for this viewer, never more;
//! * while access hooks decide on the listing's items one by one, the first
//!   [`MAX_SCANNED`](super::MAX_SCANNED) are decided on and only those the viewer may view are
//!   counted. Are there more, no figure is true and none is given ([`Grouped::withheld`]): the
//!   groups found are named, by name, and nothing is said of how many there are;
//! * an item that names a referenced item the viewer may not view is in the group of those
//!   without one, like an item that names nothing. Are there more referenced items than are
//!   decided on (`EntityAccess::reach`), the figures are left out likewise.

use std::collections::BTreeMap;

use corlith_auth::Principal;
use corlith_core::{Identifier, Result};
use corlith_entity::{FieldKind, Figures, Group, GroupKey, GroupOrder, Restriction};
use corlith_listing::{
    AddressParameter, Figure, GroupLink, Groups, Listing, Total, VisitorInput, groups,
};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::referenced::Labels;
use super::{
    MAX_SCANNED, Prepared, Request, language, query, scan, terms_by_id, visible_references,
};
use crate::context::AppContext;

/// The groups of a listing, as a page, a piece and the preview show them.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Grouped {
    pub items: Vec<ShownGroup>,
    /// Whether there are more groups than are shown.
    pub more: bool,
    /// Whether the figures are left out, as no true one can be given (see the module
    /// documentation).
    pub withheld: bool,
}

/// One group.
#[derive(Debug, Clone, Serialize)]
pub struct ShownGroup {
    /// The value its items share, or the title of the item they name; `null` for those without.
    pub name: Value,
    /// What the address parameter or the visitor filter takes to show its items
    /// ([`Listing::group_link`]), if one can.
    pub value: Option<String>,
    /// One for each figure the listing asks for; `null` where there is none.
    pub totals: Vec<Value>,
}

/// Whether the visitor chose one group, or some: then its items are shown.
fn narrowed(listing: &Listing, groups: &Groups, request: &Request<'_>) -> bool {
    let by_address = request.parameter.is_some()
        && matches!(
            &listing.parameter,
            Some(AddressParameter::Term { field, .. }) if *field == groups.field
        );
    by_address || request.input.selects(listing, &groups.field)
}

/// The groups `prepared`'s items fall into for `principal`; `None` where the items themselves
/// are to be shown: the listing has no groups, or the visitor chose one of them.
pub async fn grouped(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &Prepared,
    request: &Request<'_>,
) -> Result<Option<Grouped>> {
    let listing = &prepared.listing;
    let Some(groups) = &listing.groups else {
        return Ok(None);
    };
    if prepared.unavailable.is_some() || narrowed(listing, groups, request) {
        return Ok(None);
    }
    let most = request.limit.unwrap_or(groups::MAX_SHOWN_GROUPS).max(1);
    let Some(mut grouping) = groups.grouping(&prepared.fields, most) else {
        return Ok(None);
    };
    let (code, settings) = language(ctx, request.language).await?;
    let input = visible_references(ctx, principal, prepared, request.input).await?;
    let named = Box::pin(terms_by_id(ctx, principal, prepared)).await?;
    let mut query = query(
        ctx,
        &named,
        principal,
        &Request {
            input: &input,
            ..*request
        },
        &code,
        &settings.default,
    )?;
    let reached = ctx
        .entity_access
        .reach(principal, &mut query, Some(&mut grouping))
        .await?;
    let mut withheld = !reached;
    if prepared.checked {
        let found = scan(ctx, principal, &query, &code, 0, MAX_SCANNED, MAX_SCANNED).await?;
        withheld |= !found.exhausted;
        let ids = found.shown.into_iter().map(|(_, item)| item.id).collect();
        query = query.restrict(Restriction::Ids(ids));
    }
    if withheld && grouping.order == GroupOrder::Count {
        // The order would tell which has more.
        grouping.order = GroupOrder::Key;
        grouping.direction = corlith_entity::Direction::Asc;
    }
    let mut found = ctx
        .entity_access
        .grouped(principal, query, &grouping)
        .await?;
    let shown = usize::try_from(grouping.limit.saturating_sub(1)).unwrap_or(usize::MAX);
    let more = found.len() > shown;
    found.truncate(shown);
    let titles = titles(ctx, principal, &found, &code).await?;
    let link = listing.group_link();
    let measured = groups.measured();
    let items = found
        .into_iter()
        .filter_map(|group| {
            let (name, value) = match &group.key {
                GroupKey::None => (Value::Null, None),
                GroupKey::Value(value) => (value.clone(), Some(written(value))),
                // One no version of which may be viewed is not named.
                GroupKey::Item(id) => (
                    Value::String(titles.get(id)?.clone()),
                    Some(id.hyphenated().to_string()),
                ),
            };
            let totals = groups
                .totals
                .iter()
                .map(|total| {
                    if withheld {
                        Value::Null
                    } else {
                        figure(total, &group, &measured)
                    }
                })
                .collect();
            let value = value.filter(|value| match &link {
                Some(GroupLink::Address) => true,
                Some(GroupLink::Filter { key }) => chooses(prepared, key, value),
                None => false,
            });
            Some(ShownGroup {
                name,
                value,
                totals,
            })
        })
        .collect();
    Ok(Some(Grouped {
        items,
        more,
        withheld,
    }))
}

/// The titles of the items `groups` stand for, in the version the viewer sees in language `code`.
async fn titles(
    ctx: &AppContext,
    principal: &Principal,
    groups: &[Group],
    code: &str,
) -> Result<BTreeMap<Uuid, String>> {
    let ids: Vec<Uuid> = groups
        .iter()
        .filter_map(|group| match group.key {
            GroupKey::Item(id) => Some(id),
            _ => None,
        })
        .collect();
    let stored = ctx.entities.get_many_raw(&ids).await?;
    Ok(
        crate::language::translation::shown_all(ctx, principal, &stored, Some(code))
            .await?
            .into_iter()
            .map(|(id, item)| (id, item.title))
            .collect(),
    )
}

/// `value` as an address says it.
fn written(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Whether visitor filter `key` takes `value` for exactly that: it is one of its choices, and not
/// too long, nor read as something else (a comma parts two values).
fn chooses(prepared: &Prepared, key: &Identifier, value: &str) -> bool {
    let pairs = [(key.to_string(), value.to_owned())];
    let read = VisitorInput::parse(&prepared.listing, &prepared.fields, &pairs, true, &[]);
    let Ok(read) = read else {
        return false;
    };
    match read.filters.first().map(|chosen| &chosen.value) {
        Some(Value::Array(values)) => match values.as_slice() {
            [Value::String(one)] => one == value,
            [_] => true,
            _ => false,
        },
        Some(Value::String(one)) => one == value,
        Some(_) => true,
        None => false,
    }
}

/// Figure `total` of `group`, whose figures are of the fields `measured`.
fn figure(total: &Total, group: &Group, measured: &[Identifier]) -> Value {
    let of = total
        .field
        .as_ref()
        .and_then(|field| measured.iter().position(|one| one == field))
        .and_then(|index| group.figures.get(index));
    let from = |pick: fn(&Figures) -> Option<Value>| of.and_then(pick).unwrap_or(Value::Null);
    match total.of {
        Figure::Count => json!(group.count),
        Figure::Sum => from(|of| of.sum.clone().map(Value::Number)),
        Figure::Average => from(|of| of.average.clone().map(Value::Number)),
        Figure::Minimum => from(|of| of.min.clone()),
        Figure::Maximum => from(|of| of.max.clone()),
    }
}

/// How the frontend shows the groups of `prepared` (`null` without any): what they are of, each
/// figure, and how a group leads to its items at `path`, the listing's own page.
pub(super) fn describe(prepared: &Prepared, labels: &Labels, path: Option<&str>) -> Value {
    let Some(groups) = &prepared.listing.groups else {
        return Value::Null;
    };
    let totals: Vec<Value> = groups
        .totals
        .iter()
        .map(|total| {
            let date = total
                .field
                .as_ref()
                .and_then(|field| prepared.fields.kind(field))
                == Some(FieldKind::DateTime);
            json!({
                "of": total.of,
                "label": total.field.as_ref().map(|field| labels.own(field)),
                "date": date,
            })
        })
        .collect();
    json!({
        "label": labels.own(&groups.field),
        "layout": groups.layout,
        "totals": totals,
        "link": prepared.listing.group_link(),
        "path": path,
    })
}
