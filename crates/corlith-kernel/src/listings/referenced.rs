//! Columns of referenced items: the title of the items a reference field names, or a field of
//! theirs, beside the item's own fields in a listing's table or list.
//!
//! Three decisions stand between a referenced item and a column, each the one its own page
//! takes: the viewer sees the reference field of the listed item, may view the referenced item
//! (the restricted query, then the full decision with its access hooks), and sees the field of
//! it. Where one says no the column is empty, as it is for an item that names nothing.
//!
//! What is found becomes part of the listed item's own tree, under a name no field has
//! (`author.bio`), so that every place that shows a listing shows it without knowing of it.

use std::collections::{BTreeMap, BTreeSet};

use corlith_auth::Principal;
use corlith_core::{Identifier, Result};
use corlith_display::LabelPlacement;
use corlith_display::tree::{Emphasis, FieldItem, Item, Node};
use corlith_entity::{Entity, EntityQuery, Restriction};
use corlith_listing::{Layout, ReferencedField, Show, ShownField};
use serde_json::Value;
use uuid::Uuid;

use super::{Prepared, fields_presentation};
use crate::context::AppContext;
use crate::display::MAX_REFERENCES;
use crate::media::PageMedia;
use crate::presented::{Presented, referenced};

/// Most referenced items one column shows of an item.
const MAX_NAMED: usize = 5;

/// How many of the items one item names are looked at for them, at most: those the viewer may not
/// view take no place among the ones shown (eighty-fourth review BZ9).
const MAX_ASKED: usize = 25;

/// The labels of the fields a listing shows, in one language.
pub(super) struct Labels(BTreeMap<(Option<Identifier>, Identifier), String>);

impl Labels {
    /// The labels in language `code` (as written when `None`). A listing that shows neither fields
    /// nor groups needs none, and nothing is read for it: this is asked on every page view.
    pub(super) async fn of(ctx: &AppContext, prepared: &Prepared, code: Option<&str>) -> Self {
        let listing = &prepared.listing;
        if listing.groups.is_none() && !matches!(listing.show, Show::Fields { .. }) {
            return Self(BTreeMap::new());
        }
        let mut subtypes: Vec<(Option<Identifier>, Identifier, Identifier)> = prepared
            .subtypes
            .iter()
            .map(|subtype| (None, subtype.entity_type.clone(), subtype.name.clone()))
            .collect();
        for through in listing.followed() {
            let target = prepared.fields.target(&through);
            subtypes.extend(target.into_iter().flat_map(|target| &target.subtypes).map(
                |subtype| {
                    let through = Some(through.clone());
                    (through, subtype.entity_type.clone(), subtype.name.clone())
                },
            ));
        }
        let mut labels = BTreeMap::new();
        for (through, entity_type, name) in subtypes {
            let Ok(found) = ctx.subtypes.get_in(&entity_type, &name, code).await else {
                continue;
            };
            for field in found.fields {
                labels
                    .entry((through.clone(), field.name))
                    .or_insert(field.label);
            }
        }
        Self(labels)
    }

    fn label(&self, through: Option<&Identifier>, field: &Identifier) -> String {
        self.0
            .get(&(through.cloned(), field.clone()))
            .cloned()
            .unwrap_or_else(|| field.to_string())
    }

    /// The label of the listed items' own field `field`.
    pub(super) fn own(&self, field: &Identifier) -> String {
        self.label(None, field)
    }

    pub(super) fn column(&self, field: &ShownField) -> String {
        match field {
            ShownField::Own(field) => self.own(field),
            ShownField::Referenced(ReferencedField {
                through,
                field: None,
            }) => self.own(through),
            ShownField::Referenced(ReferencedField {
                through,
                field: Some(field),
            }) => format!(
                "{} – {}",
                self.own(through),
                self.label(Some(through), field)
            ),
        }
    }
}

/// The columns of referenced items for one page of results.
#[derive(Default)]
pub(super) struct Columns<'a> {
    shown: &'a [ShownField],
    layout: Layout,
    labels: BTreeMap<String, String>,
    /// By reference field: the items that may be shown, as the viewer sees them.
    targets: BTreeMap<Identifier, BTreeMap<Uuid, Presented>>,
    /// Listed item → reference field → the first items it names that may be shown.
    named: BTreeMap<Uuid, BTreeMap<Identifier, Vec<Uuid>>>,
}

/// The referenced items `prepared` shows columns of, for `items` (`stored`: the same as stored).
pub(super) async fn columns<'a>(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &'a Prepared,
    items: &[Entity],
    stored: &BTreeMap<Uuid, Entity>,
) -> Result<Columns<'a>> {
    let Show::Fields { fields, layout } = &prepared.listing.show else {
        return Ok(Columns::default());
    };
    // Reference field → the fields of its items that are shown.
    let mut wanted: BTreeMap<&Identifier, Vec<Identifier>> = BTreeMap::new();
    for field in fields {
        if let ShownField::Referenced(referenced) = field {
            wanted
                .entry(&referenced.through)
                .or_default()
                .extend(referenced.field.clone());
        }
    }
    if wanted.is_empty() {
        return Ok(Columns::default());
    }
    let (code, languages) = crate::language::translation::now(ctx).await?;
    let labels = Labels::of(
        ctx,
        prepared,
        languages.translated(&code).then_some(code.as_str()),
    )
    .await;
    let mut columns = Columns {
        shown: fields,
        layout: *layout,
        labels: fields
            .iter()
            .map(|field| (field.name(), labels.column(field)))
            .collect(),
        ..Columns::default()
    };
    for item in items {
        let subtype = prepared
            .subtypes
            .iter()
            .find(|subtype| subtype.name == item.subtype);
        let (Some(raw), Some(subtype)) = (stored.get(&item.id), subtype) else {
            continue;
        };
        let visible = ctx.display.visible_fields(principal, raw, subtype).await?;
        let named = wanted
            .keys()
            .filter(|through| visible.contains(through.as_str()))
            .map(|through| {
                let mut ids = referenced(item.fields.get(through.as_str()));
                ids.truncate(MAX_ASKED);
                ((*through).clone(), ids)
            })
            .collect();
        columns.named.insert(item.id, named);
    }
    let mut budget = MAX_REFERENCES;
    for (through, wanted) in wanted {
        let Some(target) = prepared.fields.target(through) else {
            continue;
        };
        // Every item's first before any item's second: one that names many takes no other's place.
        let mut ids: BTreeSet<Uuid> = BTreeSet::new();
        for at in 0..MAX_ASKED {
            let named = columns
                .named
                .values()
                .filter_map(|named| named.get(through));
            for id in named.filter_map(|named| named.get(at)) {
                if ids.len() < budget {
                    ids.insert(*id);
                }
            }
        }
        if ids.is_empty() || target.subtypes.is_empty() {
            continue;
        }
        budget = budget.saturating_sub(ids.len());
        let query = EntityQuery::new(target.entity_type.clone())
            .subtypes(target.subtypes.iter().map(|subtype| subtype.name.clone()))
            .limit(u32::try_from(ids.len()).unwrap_or(corlith_entity::MAX_LIMIT))
            .restrict(Restriction::Ids(ids.into_iter().collect()));
        let listed = ctx.entity_access.query(principal, query).await?;
        let raw = crate::presented::stored(ctx, &listed.items).await?;
        let mut originals: Vec<Entity> = raw.values().cloned().collect();
        let viewable = ctx
            .entity_access
            .viewable_ids(principal, &originals)
            .await?;
        // Cut now, not before: only what is shown is read any further.
        let mut first: BTreeSet<Uuid> = BTreeSet::new();
        for named in columns
            .named
            .values_mut()
            .filter_map(|named| named.get_mut(through))
        {
            named.retain(|id| viewable.contains(id));
            named.truncate(MAX_NAMED);
            first.extend(named.iter());
        }
        originals.retain(|item| first.contains(&item.id));
        let seen = crate::language::translation::shown_all(ctx, principal, &originals, Some(&code))
            .await?;
        let mut presented = BTreeMap::new();
        for (id, entity) in seen {
            let subtype = target
                .subtypes
                .iter()
                .find(|subtype| subtype.name == entity.subtype);
            let (Some(raw), Some(subtype)) = (raw.get(&id), subtype) else {
                continue;
            };
            let presentation = fields_presentation(ctx, subtype, &wanted, *layout)?;
            presented.insert(
                id,
                crate::presented::present_through(
                    ctx,
                    principal,
                    &entity,
                    raw,
                    subtype,
                    &presentation,
                )
                .await?,
            );
        }
        columns.targets.insert(through.clone(), presented);
    }
    Ok(columns)
}

impl Columns<'_> {
    /// Put the columns of listed item `presented` among its own fields, in the listing's order.
    pub(super) fn add_to(&self, presented: &mut Presented) {
        if self.targets.is_empty() {
            return;
        }
        let mut own = std::mem::take(&mut presented.tree.items);
        for field in self.shown {
            match field {
                ShownField::Own(name) => {
                    let at = own.iter().position(
                        |item| matches!(item, Item::Field(field) if field.field == name.as_str()),
                    );
                    if let Some(at) = at {
                        presented.tree.items.push(own.remove(at));
                    }
                }
                ShownField::Referenced(referenced) => {
                    if let Some(item) = self.column(referenced, presented) {
                        presented.tree.items.push(Item::Field(item));
                    }
                }
            }
        }
        // What a handler made of the tree beside the fields asked for.
        presented.tree.items.append(&mut own);
    }

    /// The column `referenced` of `presented`, whose values and files take in what it shows.
    fn column(&self, referenced: &ReferencedField, presented: &mut Presented) -> Option<FieldItem> {
        let targets = self.targets.get(&referenced.through)?;
        let named = self
            .named
            .get(&presented.entity.id)?
            .get(&referenced.through)?;
        let name = referenced.name();
        let mut item = FieldItem {
            key: format!("field:{name}"),
            field: name.clone(),
            label: self.labels.get(&name).cloned().unwrap_or_default(),
            label_position: match self.layout {
                Layout::Table => LabelPlacement::None,
                Layout::List => LabelPlacement::Beside,
            },
            multiple: false,
            values: Vec::new(),
            note: None,
            emphasis: Emphasis::Normal,
        };
        // The formatted texts among the values: a node says which by its place.
        let mut texts: Vec<Value> = Vec::new();
        for target in named.iter().filter_map(|id| targets.get(id)) {
            let Some(field) = &referenced.field else {
                item.values.push(Node::Item {
                    entity_type: target.entity.entity_type.to_string(),
                    id: target.entity.id,
                    title: target.entity.title.clone(),
                    link: true,
                });
                continue;
            };
            let shown = target
                .tree
                .items
                .iter()
                .flat_map(Item::fields)
                .find(|shown| shown.field == field.as_str());
            let Some(shown) = shown else {
                continue;
            };
            item.multiple |= shown.multiple;
            for node in &shown.values {
                let mut node = node.clone();
                if let Node::Markup { field, index, .. } = &mut node {
                    let value = match target.entity.fields.get(field.as_str()) {
                        Some(Value::Array(values)) => values.get(*index),
                        value => value,
                    };
                    texts.push(value.cloned().unwrap_or(Value::Null));
                    field.clone_from(&name);
                    *index = texts.len() - 1;
                }
                item.values.push(node);
            }
            let PageMedia {
                files,
                private,
                tags,
                passing,
            } = &target.media;
            // Its files of other columns are in here too: they are on this page anyway.
            presented.media.files.extend(files.clone());
            presented.media.take(tags, *private, *passing);
        }
        if item.values.is_empty() {
            return None;
        }
        item.multiple |= item.values.len() > 1;
        if !texts.is_empty() {
            presented.entity.fields.insert(name, Value::Array(texts));
        }
        Some(item)
    }
}
