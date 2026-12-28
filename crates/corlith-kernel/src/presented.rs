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
use crate::design::live::Viewed;
use crate::display::{linked_items, markup};
use crate::media::PageMedia;
use corlith_core::{Identifier, Result};
use corlith_display::tree::{Headed, Node, RenderTree};
use corlith_entity::{Entity, Subtype};
use corlith_text::{Anchors, SafeHtml};
use serde_json::{Map, Value, json};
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

/// The rows of `items` as stored, by id, read together: what [`present_as`] decides each
/// item of a list on. An item deleted meanwhile is left out.
pub async fn stored(ctx: &AppContext, items: &[Entity]) -> Result<BTreeMap<Uuid, Entity>> {
    let ids: Vec<Uuid> = items.iter().map(|item| item.id).collect();
    Ok(ctx
        .entities
        .get_many_raw(&ids)
        .await?
        .into_iter()
        .map(|row| (row.id, row))
        .collect())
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

/// The latest version of `raw` (as stored) in its full presentation as a visitor who is not
/// signed in sees its fields, public or not: what a link that shares a preview shows. A
/// translation is completed from its original as stored. With `shared_by`, never a field that
/// person may not see either. The caller has decided that the link shows the item.
pub(crate) async fn latest_for_a_visitor(
    ctx: &AppContext,
    raw: &Entity,
    shared_by: Option<&corlith_auth::Principal>,
) -> Result<(Subtype, Presented)> {
    let subtype = ctx.subtypes.get(&raw.entity_type, &raw.subtype).await?;
    let latest = ctx.entities.latest(raw).await?;
    let mut item = match raw.translation_of {
        Some(original) => {
            let original = ctx.entities.get_raw(original).await?;
            crate::language::translation::complete(&latest, &original, &subtype)
        }
        None => latest,
    };
    if let Some(sharer) = shared_by {
        let visible = ctx.display.visible_fields(sharer, raw, &subtype).await?;
        item.fields.retain(|field, _| visible.contains(field));
    }
    let visitor = ctx.access.principal_for(None).await?;
    let full = corlith_display::FULL;
    let presented = present_as(ctx, &visitor, &item, raw, &subtype, full).await?;
    Ok((subtype, presented))
}

impl Presented {
    /// Give the private files of the item addresses below `below`, with `query`, and no others:
    /// they are served to whoever has the link that shows the item, and end with it.
    pub(crate) fn serve_files_below(&mut self, below: &str, query: &str) {
        for (id, view) in &mut self.media.files {
            let private = view["visibility"] == json!(corlith_media::Visibility::Private);
            if let Some(view) = view.as_object_mut().filter(|_| private) {
                view.insert(
                    "url".to_owned(),
                    Value::from(format!("{below}/files/{id}?{query}")),
                );
                view.insert("renditions".to_owned(), json!({}));
            }
        }
    }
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
/// chosen fields. Field access decided on `decided_on` (the item as stored), as
/// [`present_as`] does.
pub async fn present_through(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    entity: &Entity,
    decided_on: &Entity,
    subtype: &Subtype,
    presentation: &corlith_display::Presentation,
) -> Result<Presented> {
    present_with(
        ctx,
        principal,
        entity,
        decided_on,
        subtype,
        Through::Given(presentation),
    )
    .await
}

/// Field `field` alone of an item, without its label, as `viewed` sees it: a field of the item on
/// its own designed page.
pub(crate) async fn one_field(viewed: &Viewed<'_>, field: &Identifier) -> Result<Presented> {
    let presentation = crate::listings::fields_presentation(
        viewed.ctx,
        viewed.subtype,
        std::slice::from_ref(field),
        corlith_listing::Layout::Table,
    )?;
    present_with(
        viewed.ctx,
        viewed.principal,
        viewed.entity,
        viewed.decided_on,
        viewed.subtype,
        Through::Given(&presentation),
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
    // What a design keeps back leaves here, before anything reads the values.
    let drawn =
        crate::design::render::prepare(ctx, principal, subtype, decided_on, &mut shown).await?;
    let (mut tree, byline) = match through {
        Through::Named(name) => {
            let byline = ctx.display.presentation(subtype, name).await?.byline;
            let tree = ctx
                .display
                .render_designed(ctx, principal, &shown, subtype, name, &visible, &drawn)
                .await?;
            (tree, byline)
        }
        Through::Given(presentation) => {
            let tree = ctx
                .display
                .present_designed(
                    ctx,
                    principal,
                    &shown,
                    subtype,
                    presentation,
                    &visible,
                    &drawn,
                )
                .await?;
            (tree, presentation.byline)
        }
    };
    // Only what the tree shows goes into the page.
    let in_tree: BTreeSet<&str> = tree.field_names().into_iter().collect();
    shown
        .fields
        .retain(|field, _| in_tree.contains(field.as_str()));
    let behind: Vec<Uuid> = in_tree
        .iter()
        .flat_map(|field| drawn.files(field))
        .collect();
    keep_shown_references(ctx, subtype, &tree, drawn.links(), &mut shown.fields);
    // The files of those fields and of those behind their parts (a private one makes
    // the page uncacheable).
    let mut media = ctx
        .media
        .page_media_with(subtype, &shown.fields, behind)
        .await?;
    // Last: what the design's live parts show, which no hook hears of.
    let viewed = Viewed {
        ctx,
        principal,
        entity,
        decided_on,
        subtype,
        visible: &visible,
        outline: &[],
    };
    crate::design::live::fill(viewed, &mut tree, &shown.fields, &mut media).await;
    Ok(Presented {
        entity: shown,
        tree,
        media,
        byline,
    })
}

/// Reference values cut down to the items the tree shows (an item the viewer may not view
/// was removed from the tree, so its id leaves the values too; eleventh review B18), the
/// items embedded in compositions included; parts of designed ones may also link to those in
/// `links`, all of which the viewer may view.
fn keep_shown_references(
    ctx: &AppContext,
    subtype: &Subtype,
    tree: &RenderTree,
    links: &BTreeSet<Uuid>,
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
    let embedded: BTreeSet<Uuid> = linked.union(links).copied().collect();
    crate::composition::keep_embeds(subtype, &embedded, fields);
    keep_references(ctx, subtype, &linked, fields);
}

/// The fields of `subtype` whose values are ids of items.
pub(crate) fn reference_fields<'a>(ctx: &AppContext, subtype: &'a Subtype) -> Vec<&'a str> {
    let refers = |definition: &corlith_entity::FieldDefinition| {
        ctx.subtypes
            .field_types()
            .get(definition.field_type.as_str())
            .is_some_and(|field_type| field_type.reference_target(&definition.settings).is_some())
    };
    let fields = subtype.fields.iter().filter(|field| refers(field));
    fields.map(|field| field.name.as_str()).collect()
}

/// The ids in `value`, a reference field's.
pub(crate) fn referenced(value: Option<&Value>) -> Vec<Uuid> {
    let one = |value: &Value| value.as_str().and_then(|id| Uuid::parse_str(id).ok());
    match value {
        Some(Value::Array(values)) => values.iter().filter_map(one).collect(),
        Some(value) => one(value).into_iter().collect(),
        None => Vec::new(),
    }
}

/// The reference fields among `fields` (of `subtype`) cut down to the items in `kept`; one that is
/// left with none is not there.
pub(crate) fn keep_references(
    ctx: &AppContext,
    subtype: &Subtype,
    kept: &BTreeSet<Uuid>,
    fields: &mut Map<String, Value>,
) {
    let shown = |value: &Value| {
        value
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
            .is_some_and(|id| kept.contains(&id))
    };
    for name in reference_fields(ctx, subtype) {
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

/// Most headings of a page a package hears of, and most characters of one.
const MAX_OUTLINE: usize = 200;
const MAX_OUTLINE_TEXT: usize = 200;

/// What [`finish_page`] made.
#[derive(Debug, Default)]
pub struct Finished {
    pub markup: Value,
    pub urls: Value,
    /// The headings of the item's body, in order: `level`, `text` and `anchor` of each.
    pub outline: Vec<Value>,
}

/// [`finish`] for the page of one item: every heading in `main` gets an anchor, once on the page
/// and the same as long as its words are, and `others` are shown beside it.
pub async fn finish_page(
    ctx: &AppContext,
    main: &mut RenderTree,
    others: &[RenderTree],
    fields: &BTreeMap<Uuid, Map<String, Value>>,
) -> Result<Finished> {
    let (markup, urls) = finish(ctx, others, fields).await?;
    let (Value::Object(mut markup), Value::Object(mut urls)) = (markup, urls) else {
        return Ok(Finished::default());
    };
    let empty = Map::new();
    let own = fields.get(&main.id).unwrap_or(&empty);
    let mut rendered = crate::display::rendered(ctx, main, own).await;
    let outline = outline(main, &mut rendered);
    for (key, html) in rendered {
        let html = serde_json::to_value(html).map_err(corlith_core::Error::internal)?;
        markup.insert(key, html);
    }
    urls.extend(crate::display::item_urls(ctx, &linked_items(main)).await?);
    Ok(Finished {
        markup: Value::Object(markup),
        urls: Value::Object(urls),
        outline,
    })
}

/// The headings [`finish_page`] will find in `tree`, with the anchors it will give them.
pub(crate) async fn headings(
    ctx: &AppContext,
    tree: &RenderTree,
    fields: &Map<String, Value>,
) -> Vec<Value> {
    let mut rendered = crate::display::rendered(ctx, tree, fields).await;
    outline(&mut tree.clone(), &mut rendered)
}

/// Give the headings of `tree` and of its texts in `markup` their anchors.
fn outline(tree: &mut RenderTree, markup: &mut BTreeMap<String, SafeHtml>) -> Vec<Value> {
    let mut anchors = Anchors::default();
    for html in markup.values() {
        // One that cannot be read again is shown as it is.
        if let Err(error) = anchors.reserve(html) {
            tracing::warn!(%error, "the headings of a text are not known");
        }
    }
    for own in tree.own_anchors() {
        anchors.reserve_id(own);
    }
    let mut found: Vec<(u8, String, String)> = Vec::new();
    let mut done = BTreeSet::new();
    tree.headed(|place| match place {
        Headed::Markup(key) => {
            let Some(html) = markup.get_mut(key).filter(|_| done.insert(key.to_owned())) else {
                return;
            };
            match anchors.place(html) {
                Ok((placed, headings)) => {
                    *html = placed;
                    let anchored = headings.into_iter();
                    found.extend(anchored.filter_map(|one| Some((one.level, one.title, one.id?))));
                }
                Err(error) => {
                    tracing::warn!(%error, "the headings of a text get no anchors");
                }
            }
        }
        Headed::Heading {
            level,
            text,
            anchor,
        } => {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            // What a designer named keeps its name: links to it exist.
            let own = anchor.take().unwrap_or_else(|| anchors.take(&text));
            // As it is drawn: the title of the page is its only heading of level 1.
            found.push((level.clamp(2, 6), text, own.clone()));
            *anchor = Some(own);
        }
    });
    found.retain(|(_, text, _)| !text.is_empty());
    found.truncate(MAX_OUTLINE);
    let told = |(level, text, anchor): (u8, String, String)| {
        let text: String = text.chars().take(MAX_OUTLINE_TEXT).collect();
        json!({ "level": level, "text": text, "anchor": anchor })
    };
    found.into_iter().map(told).collect()
}

/// The trees in a page's props (`display`, or every value of `displays`).
pub fn trees_of(value: Option<&Value>) -> Vec<RenderTree> {
    match value {
        Some(Value::Object(map)) if map.contains_key("items") => {
            read_tree(&Value::Object(map.clone())).into_iter().collect()
        }
        Some(Value::Object(map)) => map.values().filter_map(read_tree).collect(),
        _ => Vec::new(),
    }
}

/// The render tree `value`. One that cannot be read back is shown without its links and texts:
/// that is a fault of the site (a plugin's change included), so it is written to the log, once for
/// each version of a page, with the part it is in and nothing of what the page says.
pub(crate) fn read_tree(value: &Value) -> Option<RenderTree> {
    match serde_json::from_value(value.clone()) {
        Ok(tree) => Some(tree),
        Err(_) => {
            if first_told(value) {
                let of = |key: &str| {
                    let value = value.get(key).and_then(Value::as_str).unwrap_or("");
                    value.chars().take(64).collect::<String>()
                };
                tracing::error!(
                    item = of("id"),
                    kind = of("entity_type"),
                    presentation = of("presentation"),
                    error = corlith_display::tree::unreadable(value),
                    "a finished page cannot be read back; it is sent without its links and texts"
                );
            }
            None
        }
    }
}

/// Whether this unreadable tree is met for the first time, as far as is remembered.
fn first_told(value: &Value) -> bool {
    use std::hash::{DefaultHasher, Hash, Hasher};
    /// Most of them remembered; then it starts anew.
    const MOST: usize = 1000;
    static TOLD: std::sync::Mutex<BTreeSet<u64>> = std::sync::Mutex::new(BTreeSet::new());
    let mut hasher = DefaultHasher::new();
    value.to_string().hash(&mut hasher);
    let mut told = TOLD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if told.len() >= MOST {
        told.clear();
    }
    told.insert(hasher.finish())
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

#[cfg(test)]
mod tests {
    use super::*;

    /// What was written to the log while `work` ran.
    fn logged(work: impl FnOnce()) -> String {
        #[derive(Clone, Default)]
        struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().expect("log").extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let log = Log::default();
        let to = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || to.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, work);
        let written = log.0.lock().expect("log").clone();
        String::from_utf8(written).expect("text")
    }

    /// Proof: such a page lost its links and texts and nobody was told.
    #[test]
    fn a_page_that_cannot_be_read_back_is_logged_once_for_each_version() {
        let id = Uuid::now_v7();
        let page = |words: &str| {
            let part = json!({ "part": "countdown", "over": true, "wings": words });
            json!({ "entity_type": "content", "subtype": "page", "id": id, "presentation": "full", "items": [
                { "kind": "field", "key": "field:body", "field": "body", "label": "Body", "label_position": "none", "multiple": false,
                  "values": [{ "kind": "composition", "parts": [{ "part": "box", "parts": [part] }] }] },
            ] })
        };
        let (one, two) = (page("zebra"), page("giraffe"));
        let log = logged(|| {
            for _ in 0..3 {
                assert!(trees_of(Some(&one)).is_empty());
                assert!(trees_of(Some(&json!({ "x": two }))).is_empty());
            }
        });
        assert_eq!(log.lines().count(), 2, "{log}");
        assert!(log.contains(&id.to_string()), "{log}");
        assert!(
            log.contains("box > countdown: unknown key `wings`"),
            "{log}"
        );
        assert!(!log.contains("zebra") && !log.contains("giraffe"), "{log}");
    }
}
