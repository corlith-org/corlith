//! Items as a presentation shows them: what the public pages, the admin item view and the
//! content pieces of zones share.
//!
//! [`present`] runs inside a page's (possibly cached) render: the viewer's field access
//! first — a field they may not see is removed from the item's values, so nothing built
//! from them (props, rendered text, files) carries it — then the render tree, and then the
//! item's values are cut down to the fields the tree shows: a page sends only what its
//! presentation shows (a field hidden in the presentation is in no prop, its text is not
//! rendered and its files are not described or signed; eleventh review B6). [`finish`] runs
//! after the cache: the rendered formatted text of the trees (`markup`) and the addresses of
//! the items they link to (`urls`).
//!
//! Hiding a field in a presentation is presentation, not access control: the field stays
//! readable wherever field access lets the viewer read it (the web API, other
//! presentations). Field access (`view_fields`) is the confidentiality boundary.

use std::collections::{BTreeMap, BTreeSet};

use crate::AppContext;
use crate::display::{linked_items, markup};
use crate::media::PageMedia;
use corlith_core::Result;
use corlith_display::tree::{Node, RenderTree};
use corlith_entity::{Entity, Subtype};
use serde_json::{Map, Value};
use uuid::Uuid;

/// One item ready for a page: its values limited to what the viewer may see, its render
/// tree, and the files the tree shows.
#[derive(Debug, Clone)]
pub struct Presented {
    pub entity: Entity,
    pub tree: RenderTree,
    pub media: PageMedia,
    /// Whether the item's own page says its type, author and date ([`corlith_display::Presentation`]).
    pub byline: bool,
}

/// `entity` (as the `load` hooks left it) in presentation `name` for `principal`.
pub async fn present(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    entity: &Entity,
    subtype: &Subtype,
    name: &str,
) -> Result<Presented> {
    // Field access is decided on the item as stored, like every access decision.
    let stored = ctx.entities.get_raw(entity.id).await?;
    present_as(ctx, principal, entity, &stored, subtype, name).await
}

/// [`present`] with field access decided on `decided_on` (the item as stored; for an item
/// not saved yet, the unsaved one its author would own): the live preview of a working copy.
pub async fn present_as(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    entity: &Entity,
    decided_on: &Entity,
    subtype: &Subtype,
    name: &str,
) -> Result<Presented> {
    present_with(
        ctx,
        principal,
        entity,
        decided_on,
        subtype,
        Through::Named(name),
    )
    .await
}

/// `entity` through `presentation` itself (not a stored one): a listing's table or list of
/// chosen fields. Field access decided on the item as stored, as [`present`] does.
pub async fn present_through(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    entity: &Entity,
    subtype: &Subtype,
    presentation: &corlith_display::Presentation,
) -> Result<Presented> {
    let stored = ctx.entities.get_raw(entity.id).await?;
    present_with(
        ctx,
        principal,
        entity,
        &stored,
        subtype,
        Through::Given(presentation),
    )
    .await
}

/// Which presentation an item is shown through.
enum Through<'a> {
    Named(&'a str),
    Given(&'a corlith_display::Presentation),
}

async fn present_with(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    entity: &Entity,
    decided_on: &Entity,
    subtype: &Subtype,
    through: Through<'_>,
) -> Result<Presented> {
    let visible = ctx
        .display
        .visible_fields(principal, decided_on, subtype)
        .await?;
    let mut shown = entity.clone();
    shown.fields.retain(|field, _| visible.contains(field));
    let (tree, byline) = match through {
        Through::Named(name) => {
            let byline = ctx.display.presentation(subtype, name).await?.byline;
            let tree = ctx
                .display
                .render(ctx, principal, &shown, subtype, name, &visible)
                .await?;
            (tree, byline)
        }
        Through::Given(presentation) => {
            let tree = ctx
                .display
                .render_presentation(ctx, principal, &shown, subtype, presentation, &visible)
                .await?;
            (tree, presentation.byline)
        }
    };
    // Only what the tree shows goes into the page.
    let in_tree: BTreeSet<&str> = tree.field_names().into_iter().collect();
    shown
        .fields
        .retain(|field, _| in_tree.contains(field.as_str()));
    keep_shown_references(ctx, subtype, &tree, &mut shown.fields);
    // The files of those fields (a private one makes the page uncacheable).
    let media = ctx.media.page_media(subtype, &shown.fields).await?;
    Ok(Presented {
        entity: shown,
        tree,
        media,
        byline,
    })
}

/// Reference values cut down to the items the tree shows (an item the viewer may not view
/// was removed from the tree, so its id leaves the values too; eleventh review B18), the
/// items embedded in compositions included.
fn keep_shown_references(
    ctx: &AppContext,
    subtype: &Subtype,
    tree: &RenderTree,
    fields: &mut Map<String, Value>,
) {
    let linked: BTreeSet<Uuid> = tree
        .nodes()
        .filter_map(|node| match node {
            Node::Item { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    // A composition keeps only the embeds the tree shows (the viewer may view them).
    crate::composition::keep_embeds(subtype, &linked, fields);
    let shown = |value: &Value| {
        value
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
            .is_some_and(|id| linked.contains(&id))
    };
    for definition in &subtype.fields {
        let references = ctx
            .subtypes
            .field_types()
            .get(definition.field_type.as_str())
            .is_some_and(|field_type| field_type.reference_target(&definition.settings).is_some());
        if !references {
            continue;
        }
        let name = definition.name.as_str();
        match fields.get_mut(name) {
            Some(Value::Array(items)) => {
                items.retain(shown);
                if items.is_empty() {
                    fields.remove(name);
                }
            }
            Some(value) if !shown(value) => {
                fields.remove(name);
            }
            _ => {}
        }
    }
}

/// After the cache: the `markup` of every tree (from the item fields the cached props hold,
/// keyed by item id) and the `urls` of every item the trees link to.
pub async fn finish(
    ctx: &AppContext,
    trees: &[RenderTree],
    fields: &BTreeMap<Uuid, Map<String, Value>>,
) -> Result<(Value, Value)> {
    let mut rendered = Map::new();
    let mut linked = Vec::new();
    let empty = Map::new();
    for tree in trees {
        rendered.extend(markup(ctx, tree, fields.get(&tree.id).unwrap_or(&empty)).await?);
        linked.extend(linked_items(tree));
    }
    let urls = crate::display::item_urls(ctx, &linked).await?;
    Ok((Value::Object(rendered), Value::Object(urls)))
}

/// The trees in a page's props (`display`, or every value of `displays`).
pub fn trees_of(value: Option<&Value>) -> Vec<RenderTree> {
    match value {
        Some(Value::Object(map)) if map.contains_key("items") => {
            serde_json::from_value(Value::Object(map.clone()))
                .into_iter()
                .collect()
        }
        Some(Value::Object(map)) => map
            .values()
            .filter_map(|tree| serde_json::from_value(tree.clone()).ok())
            .collect(),
        _ => Vec::new(),
    }
}

/// The fields of the entities in `values` (entity props), by id.
pub fn fields_by_id<'a>(
    values: impl IntoIterator<Item = &'a Value>,
) -> BTreeMap<Uuid, Map<String, Value>> {
    values
        .into_iter()
        .filter_map(|entity| {
            let id = entity
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| Uuid::parse_str(id).ok())?;
            let fields = entity.get("fields").and_then(Value::as_object)?.clone();
            Some((id, fields))
        })
        .collect()
}
