//! What a visitor is shown of a designed composition: first what is **kept back**, then how the
//! rest is drawn.
//!
//! * [`withhold`] is the one place that takes out of an item's values what a design keeps back:
//!   every part with a condition, with the parts inside it, and the design itself. Whatever
//!   leaves the server for someone who may not edit the item goes through it — page values and
//!   render trees ([`prepare`]), the web API, search, account cards, access to a private file —
//!   and nothing that follows it (hooks, caches, media, addresses) ever holds the rest.
//! * A condition is **not yet decided** for the person asking: a part that has one is kept
//!   from everyone, which is what no cache can get wrong. `docs/design/page-designer.md`,
//!   section 8.4, has the rule that replaces it ([`shown_to_anyone`]).
//! * A translation that follows the original's design is held to the original's conditions, by
//!   part id, and to those of every part the original has around that id: moving a part out of
//!   its box in a translation does not open it. An original that is gone, hidden or cannot be
//!   read gives nothing at all.
//! * [`prepare`] keeps what drawing needs (class names, never the design) beside the values it
//!   cleans, and [`Drawn::put_into`] puts the drawn parts into the render tree.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use corlith_auth::Principal;
use corlith_composition::check::{DesignedRules, inline_problems};
use corlith_composition::design::{PartConditions, PartDesign};
use corlith_composition::link::{LinkChoice, LinkTarget};
use corlith_composition::model::{Afterwards, Part, Run};
use corlith_composition::{
    COMPOSITION, Composition, CompositionPresenter, Design, OwnDesign, PRESENTER, versions,
};
use corlith_core::{Error, Result, Text, msg};
use corlith_display::Presentation;
use corlith_display::registry::{Presented as PresentedValue, Presenter};
use corlith_display::tree::{DesignedPart, Inside, Node, RenderTree, ShownPart};
use corlith_entity::{Entity, EntityService, FieldDefinition, Subtype};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::serve::Drawing;
use crate::context::AppContext;

/// Whether a part with these conditions is shown. The one decision about conditions: until they
/// are decided for each person, none is met.
fn shown_to_anyone(_conditions: &PartConditions) -> bool {
    false
}

/// The ids of the parts a design keeps back in `composition`: those with a condition, and every
/// part inside one.
fn kept_back(composition: &Composition) -> BTreeSet<String> {
    fn visit(parts: &[Part], design: &OwnDesign, inside: bool, out: &mut BTreeSet<String>) {
        for part in parts {
            let kept = inside
                || design
                    .part(part.id())
                    .and_then(|part| part.conditions.as_ref())
                    .is_some_and(|conditions| !shown_to_anyone(conditions));
            if kept {
                out.insert(part.id().to_owned());
            }
            for slot in part.slots() {
                visit(slot, design, kept, out);
            }
        }
    }
    let mut out = BTreeSet::new();
    if let Some(Design::Own(design)) = &composition.design {
        visit(&composition.parts, design, false, &mut out);
        // An entry whose part is not there (in a translation it may be) names what it keeps back.
        out.extend(
            design
                .parts
                .iter()
                .flatten()
                .filter(|(_, part)| {
                    part.conditions
                        .as_ref()
                        .is_some_and(|conditions| !shown_to_anyone(conditions))
                })
                .map(|(id, _)| id.clone()),
        );
    }
    out
}

/// `value` with what its design keeps back taken out, the design still in it (the original's,
/// for one that follows; `original` is the original's value). Nothing when it cannot be read,
/// follows a design that is not there to be read, or has or follows the design of a newer Corlith:
/// that is never drawn in part ([`Opened::newer`]). With it, the whole design it is drawn with, if
/// one is shown.
fn open_parts(value: &Value, original: Option<&Value>) -> Option<(Composition, Option<OwnDesign>)> {
    let mut composition = Composition::from_value(value)?;
    let (kept, whole) = match &composition.design {
        None => return Some((composition, None)),
        Some(Design::Followed(_)) => {
            let original = Composition::from_value(original?)?;
            let kept = kept_back(&original);
            let whole = match original.design {
                Some(Design::Followed(_) | Design::Newer(_)) => return None,
                Some(Design::Own(own)) => Some(own),
                None => None,
            };
            composition.design = None;
            (kept, whole)
        }
        Some(Design::Newer(_)) => return None,
        Some(Design::Own(own)) => (kept_back(&composition), Some(own.clone())),
    };
    composition.retain(&|part, _| !kept.contains(part.id()));
    Some((composition, whole.filter(|design| design.off.is_none())))
}

/// The fields of the item a translation is of, read at most once and only when a value follows.
struct Original<'a> {
    entities: &'a EntityService,
    id: Uuid,
    read: Option<Option<Entity>>,
}

impl<'a> Original<'a> {
    fn new(entities: &'a EntityService, id: Uuid) -> Self {
        Self {
            entities,
            id,
            read: None,
        }
    }

    /// The original after its `load` hooks: a field they hide on it is not there to follow.
    async fn entity(&mut self) -> Result<Option<&Entity>> {
        if self.read.is_none() {
            self.read = Some(match self.entities.get(self.id).await {
                Ok(original) => Some(original),
                Err(Error::NotFound(_)) => None,
                Err(error) => return Err(error),
            });
        }
        Ok(self.read.as_ref().and_then(Option::as_ref))
    }
}

fn follows(value: &Value) -> bool {
    value.pointer("/design/follow").is_some()
}

/// Item `at` of a field's value (a single value is its item 0).
fn item_at(value: Option<&Value>, at: usize) -> Option<&Value> {
    match value? {
        Value::Array(items) => items.get(at),
        single => (at == 0).then_some(single),
    }
}

fn composition_fields(subtype: &Subtype) -> impl Iterator<Item = &FieldDefinition> {
    subtype
        .fields
        .iter()
        .filter(|field| field.field_type.as_str() == COMPOSITION)
}

/// The compositions of `fields` that have a design, cleaned ([`open_parts`]): field → place in
/// the field → what is left (`None`: nothing).
async fn opened(
    entities: &EntityService,
    subtype: &Subtype,
    original: Uuid,
    fields: &Map<String, Value>,
) -> Result<BTreeMap<String, BTreeMap<usize, Opened>>> {
    let mut out: BTreeMap<String, BTreeMap<usize, Opened>> = BTreeMap::new();
    let mut source = Original::new(entities, original);
    for field in composition_fields(subtype) {
        let name = field.name.as_str();
        for (at, value) in super::items(fields.get(name)).into_iter().enumerate() {
            if value.get("design").is_none() {
                continue;
            }
            let mut revision = None;
            let mut newer = versions::is_newer(value);
            let left = if !newer && follows(value) {
                let original = source.entity().await?;
                revision = original.map(|original| original.revision_id);
                let original = original.and_then(|original| item_at(original.fields.get(name), at));
                newer = original.is_some_and(versions::is_newer);
                open_parts(value, original)
            } else {
                open_parts(value, None)
            };
            let (left, design) = left.unzip();
            out.entry(name.to_owned()).or_default().insert(
                at,
                Opened {
                    left,
                    design: design.flatten(),
                    followed: revision,
                    newer,
                },
            );
        }
    }
    Ok(out)
}

/// A composition whose design has been read and applied.
struct Opened {
    /// What anyone may see of it; `None`: nothing.
    left: Option<Composition>,
    /// The whole design it is drawn with; `None` when it is shown without one.
    design: Option<OwnDesign>,
    /// The revision of the original whose design is followed.
    followed: Option<Uuid>,
    /// Whether a newer Corlith wrote its design: nothing of it is shown.
    newer: bool,
}

/// What a page says in the place of a composition a newer Corlith designed.
fn made_by_a_newer_one() -> Composition {
    Composition::plain(vec![Part::Paragraph {
        id: "newer".to_owned(),
        text: vec![Run::plain(
            Text::from(msg!("kernel-design-newer-shown")).current(),
        )],
    }])
}

/// Write `compositions` back into field `name` of `fields` without their designs.
fn put_back(
    fields: &mut Map<String, Value>,
    name: &str,
    compositions: &BTreeMap<usize, Option<Composition>>,
) {
    let plain = |composition: &Option<Composition>| {
        composition
            .as_ref()
            .and_then(|composition| {
                serde_json::to_value(Composition::plain(composition.parts.clone())).ok()
            })
            .unwrap_or(Value::Null)
    };
    match fields.get_mut(name) {
        Some(Value::Array(items)) => {
            for (at, composition) in compositions {
                if let Some(item) = items.get_mut(*at) {
                    *item = plain(composition);
                }
            }
            items.retain(|item| !item.is_null());
            if items.is_empty() {
                fields.remove(name);
            }
        }
        Some(value) => {
            *value = compositions.get(&0).map_or(Value::Null, plain);
            if value.is_null() {
                fields.remove(name);
            }
        }
        None => {}
    }
}

/// Take out of `fields` (values of an item of `subtype`) everything a design keeps back, and the
/// designs themselves. `original` is the item's own id: for a translation, that of the item it is
/// a translation of (`Entity::item_id`). Values without a design stay byte for byte.
pub(crate) async fn withhold(
    entities: &EntityService,
    subtype: &Subtype,
    original: Uuid,
    fields: &mut Map<String, Value>,
) -> Result<()> {
    for (name, values) in opened(entities, subtype, original, fields).await? {
        let left = values
            .into_iter()
            .map(|(at, value)| (at, value.left))
            .collect();
        put_back(fields, &name, &left);
    }
    Ok(())
}

/// Whether field `name` of `stored` shows `file` to those who may see the field: not when the
/// file is only in a part its design keeps back.
pub(crate) async fn shows_file(
    entities: &EntityService,
    subtype: &Subtype,
    stored: &Entity,
    name: &str,
    file: Uuid,
) -> Result<bool> {
    let Some(value) = stored.fields.get(name) else {
        return Ok(true);
    };
    let fields = Map::from_iter([(name.to_owned(), value.clone())]);
    let designed = opened(entities, subtype, stored.item_id(), &fields).await?;
    let Some(opened) = designed.get(name) else {
        return Ok(true);
    };
    let holds = |composition: &Composition, design: Option<&OwnDesign>| {
        composition.files().iter().any(|(id, _)| *id == file)
            || design.is_some_and(|design| files_behind(composition, design).contains(&file))
    };
    Ok(super::items(Some(value))
        .into_iter()
        .enumerate()
        .any(|(at, value)| match opened.get(&at) {
            Some(opened) => opened.left.as_ref().is_some_and(|left| {
                holds(
                    &Composition::plain(left.parts.clone()),
                    opened.design.as_ref(),
                )
            }),
            None => Composition::from_value(value).is_some_and(|value| holds(&value, None)),
        }))
}

// ---------------------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------------------

/// A designed composition as it will be drawn.
#[derive(Debug)]
struct DrawnValue {
    composition: Composition,
    design: OwnDesign,
    page: super::serve::Drawing,
    /// When it is drawn, by the site's clock.
    now: DateTime<Utc>,
}

/// What [`prepare`] keeps for drawing an item's designed compositions.
#[derive(Debug, Default)]
pub(crate) struct Drawn {
    /// Field → place in the cleaned field → the composition, for those shown with their design.
    fields: BTreeMap<String, BTreeMap<usize, DrawnValue>>,
    /// The items parts link to, all of which the viewer may view.
    links: BTreeSet<Uuid>,
}

/// [`withhold`], for a page: `entity`'s values are cleaned, and what drawing its designs needs is
/// returned. `decided_on` is the item as stored, on which its field access was decided. Items
/// that `principal` may not view leave designed compositions here, embedded or linked.
pub(crate) async fn prepare(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    decided_on: &Entity,
    entity: &mut Entity,
) -> Result<Drawn> {
    let mut opened = opened(&ctx.entities, subtype, decided_on.item_id(), &entity.fields).await?;
    if opened.is_empty() {
        return Ok(Drawn::default());
    }
    let mut wanted: BTreeMap<String, BTreeSet<Uuid>> = BTreeMap::new();
    for composition in opened
        .values()
        .flat_map(BTreeMap::values)
        .filter_map(|value| value.left.as_ref())
    {
        for (entity_type, id) in composition.embeds() {
            wanted
                .entry(entity_type.to_string())
                .or_default()
                .insert(id);
        }
    }
    let links: BTreeSet<Uuid> = if wanted.is_empty() {
        BTreeSet::new()
    } else {
        crate::display::viewable_titles(ctx, principal, wanted)
            .await?
            .into_keys()
            .collect()
    };
    let mut fields: BTreeMap<String, BTreeMap<usize, DrawnValue>> = BTreeMap::new();
    for (name, values) in &mut opened {
        // A translation shown as its item has the original's id and shared values, and its own
        // language and revision: a shared value is in the original's revision.
        let shared = subtype.field(name).is_some_and(|field| !field.per_language);
        let revision = if shared && entity.language != decided_on.language {
            decided_on.revision_id
        } else {
            entity.revision_id
        };
        // Values of which nothing is left go from the list: those after them move up.
        let mut gone = 0;
        for (at, value) in values.iter_mut() {
            if value.newer {
                value.left = Some(made_by_a_newer_one());
                continue;
            }
            let Some(composition) = &mut value.left else {
                gone += 1;
                continue;
            };
            composition.retain_embeds(&|id| links.contains(&id));
            let Some(design) = value.design.take() else {
                continue;
            };
            let page =
                super::serve::drawing(ctx, value.followed.unwrap_or(revision), &design).await;
            fields.entry(name.clone()).or_default().insert(
                at - gone,
                DrawnValue {
                    composition: composition.clone(),
                    design,
                    page,
                    now: ctx.clock.now(),
                },
            );
        }
    }
    for (name, values) in opened {
        let left = values
            .into_iter()
            .map(|(at, value)| (at, value.left))
            .collect();
        put_back(&mut entity.fields, &name, &left);
    }
    Ok(Drawn { fields, links })
}

impl Drawn {
    /// The items the drawn parts link to.
    pub(crate) fn links(&self) -> &BTreeSet<Uuid> {
        &self.links
    }

    /// The files behind parts of field `name` that are drawn.
    pub(crate) fn files(&self, name: &str) -> Vec<Uuid> {
        self.fields
            .get(name)
            .into_iter()
            .flat_map(BTreeMap::values)
            .flat_map(|value| files_behind(&value.composition, &value.design))
            .collect()
    }

    /// Put the drawn compositions into `tree` in the place of the plain ones: `presentation` is
    /// what the tree was built from, `values` the item's cleaned values.
    pub(crate) fn put_into(
        &self,
        tree: &mut RenderTree,
        subtype: &Subtype,
        presentation: &Presentation,
        values: &Map<String, Value>,
    ) {
        if self.fields.is_empty() {
            return;
        }
        let tree_id = tree.id;
        for shown in tree.fields_mut() {
            let Some(drawn) = self.fields.get(&shown.field) else {
                continue;
            };
            let settings = presentation
                .components
                .iter()
                .find(|component| {
                    component.field.as_str() == shown.field
                        && component.presenter.as_str() == PRESENTER
                })
                .map_or(&Value::Null, |component| &component.settings);
            let rendition = settings.get("image_rendition").and_then(Value::as_str);
            let Some(field) = subtype.field(&shown.field) else {
                continue;
            };
            let mut nodes = Vec::new();
            for (index, value) in super::items(values.get(&shown.field))
                .into_iter()
                .enumerate()
            {
                match drawn.get(&index) {
                    Some(drawn) => nodes.push(drawn.node(rendition)),
                    None => {
                        let value = PresentedValue {
                            id: tree_id,
                            field,
                            value,
                            index,
                        };
                        nodes.extend(CompositionPresenter.present(value, settings));
                    }
                }
            }
            shown.values = nodes;
        }
    }
}

/// What is behind a part as a whole and drawn there, never written into a sheet: pictures, films
/// and slideshows, the lowest first.
fn layers_behind(entry: &PartDesign) -> Vec<Value> {
    let layers = entry
        .styles
        .as_ref()
        .and_then(|styles| styles.get("self")?.base.as_ref()?.get("background"));
    let mut drawn: Vec<Value> = layers
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|layer| {
            ["picture", "film", "slideshow"]
                .iter()
                .any(|kind| layer.get(kind).is_some())
        })
        .cloned()
        .collect();
    drawn.reverse();
    drawn
}

/// The files behind the parts of `composition`.
fn files_behind(composition: &Composition, design: &OwnDesign) -> Vec<Uuid> {
    composition
        .walk()
        .into_iter()
        .filter_map(|(part, _)| design.part(part.id()))
        .flat_map(layers_behind)
        .flat_map(|layer| {
            let one = ["/picture/file", "/film/file", "/film/picture"];
            let many = layer.pointer("/slideshow/files").and_then(Value::as_array);
            one.iter()
                .filter_map(|at| layer.pointer(at))
                .chain(many.into_iter().flatten())
                .filter_map(id_of)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn id_of(value: &Value) -> Option<Uuid> {
    Uuid::parse_str(value.as_str()?).ok()
}

fn picture(file: Uuid, rendition: Option<&str>) -> Node {
    Node::Image {
        file,
        rendition: rendition.map(str::to_owned),
        alt: String::new(),
        title: None,
    }
}

/// `layer` of [`layers_behind`] as `ShownBehind`: its pictures as nodes, and the screens a film
/// is not for as ranges of window widths.
fn shown_behind(layer: Value, rendition: Option<&str>, page: &Drawing) -> Option<Value> {
    let Value::Object(mut layer) = layer else {
        return None;
    };
    if let Some(chosen) = layer.remove("picture") {
        let node = picture(id_of(chosen.get("file")?)?, rendition);
        return Some(json!({ "node": node, "picture": chosen }));
    }
    if let Some(Value::Object(mut film)) = layer.remove("film") {
        let instead = film.remove("picture");
        if let Some(file) = instead.as_ref().and_then(id_of) {
            film.insert("picture".to_owned(), json!(picture(file, rendition)));
        }
        let not_on: Option<Vec<String>> = film
            .get("not_on")
            .and_then(|names| serde_json::from_value(names.clone()).ok());
        return Some(json!({ "film": page.moving(&film, not_on.as_ref()) }));
    }
    let Some(Value::Object(mut slideshow)) = layer.remove("slideshow") else {
        return None;
    };
    let nodes: Vec<Node> = slideshow
        .remove("files")
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(id_of)
        .map(|file| picture(file, rendition))
        .collect();
    slideshow.insert("nodes".to_owned(), json!(nodes));
    Some(json!({ "slideshow": slideshow }))
}

/// The value `content` serialises to, as an object.
fn object(content: &impl serde::Serialize) -> Map<String, Value> {
    match serde_json::to_value(content) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// Runs as shown: a link that would not pass the checks of a save is dropped, the text stays.
fn runs(runs: &[Run]) -> Value {
    let rules = DesignedRules::all();
    let shown: Vec<Run> = runs
        .iter()
        .map(|run| {
            let mut run = run.clone();
            if run.link.is_some() {
                let alone = Run {
                    link: run.link.clone(),
                    ..Run::plain("")
                };
                if !inline_problems(&[alone], &rules).is_empty() {
                    run.link = None;
                }
            }
            run
        })
        .collect();
    json!(shown)
}

/// A link as a visitor follows it: `{ href, new_tab?, rel? }`. Items are addressed by id (the
/// address redirects to the item's own, whatever it is by then); one without a page has none.
fn shown_link(link: &LinkChoice) -> Option<Value> {
    let href = match &link.target {
        LinkTarget::File(file) => format!("{}/{file}", crate::media::FILES_PATH),
        LinkTarget::Item(item) => match item.entity_type.as_str() {
            page @ (crate::CONTENT | crate::terms::TERM) => format!("/{page}/{}", item.id),
            _ => return None,
        },
        other => {
            let href = other.href()?;
            let run = Run {
                link: Some(href.clone()),
                ..Run::plain("")
            };
            if !inline_problems(&[run], &DesignedRules::all()).is_empty() {
                return None;
            }
            href
        }
    };
    let mut shown = Map::from_iter([("href".to_owned(), Value::String(href))]);
    let stored = object(link);
    for key in ["new_tab", "rel"] {
        if let Some(value) = stored.get(key) {
            shown.insert(key.to_owned(), value.clone());
        }
    }
    Some(Value::Object(shown))
}

impl DrawnValue {
    fn node(&self, rendition: Option<&str>) -> Node {
        Node::Composition {
            parts: self.parts(&self.composition.parts, rendition),
            styles: Some(self.page.styles.clone()),
        }
    }

    fn parts(&self, parts: &[Part], rendition: Option<&str>) -> Vec<ShownPart> {
        parts
            .iter()
            .filter_map(|part| self.part(part, rendition))
            .map(|part| ShownPart::Designed(Box::new(part)))
            .collect()
    }

    /// `ShownLook` of part `part`: names ready to use, never the design.
    fn look(&self, part: &Part, rendition: Option<&str>) -> Map<String, Value> {
        let mut look = Map::new();
        let mut areas = Map::new();
        for (area, classes) in self.page.classes(part.id(), part.kind()) {
            let classes = Value::String(classes.join(" "));
            if area == "self" {
                look.insert("class".to_owned(), classes);
            } else {
                areas.insert(area, classes);
            }
        }
        if !areas.is_empty() {
            look.insert("areas".to_owned(), Value::Object(areas));
        }
        let Some(entry) = self.design.part(part.id()) else {
            return look;
        };
        let stored = object(entry);
        for key in [
            "element", "anchor", "label", "loads", "pattern", "edges", "tilts",
        ] {
            if let Some(value) = stored.get(key) {
                look.insert(key.to_owned(), value.clone());
            }
        }
        if let Some(motion) = &entry.motion {
            let moving = self.page.moving(motion, motion.not_on.as_ref());
            look.insert("motion".to_owned(), moving);
        }
        if let Some(scroll) = &entry.scroll {
            let moving = self.page.moving(scroll, scroll.not_on.as_ref());
            look.insert("scroll".to_owned(), moving);
        }
        let behind: Vec<Value> = layers_behind(entry)
            .into_iter()
            .filter_map(|layer| shown_behind(layer, rendition, &self.page))
            .collect();
        if !behind.is_empty() {
            look.insert("behind".to_owned(), Value::Array(behind));
        }
        look
    }

    /// `part` as shown; one of a live kind as what was chosen, for [`super::live::fill`] to put
    /// in its place what there is for the viewer.
    fn part(&self, part: &Part, rendition: Option<&str>) -> Option<DesignedPart> {
        if let Some(chosen) = super::live::chosen(part) {
            return Some(DesignedPart {
                part: part.kind().to_owned(),
                look: self.look(part, rendition),
                content: chosen,
                ..DesignedPart::default()
            });
        }
        // The part's own words and settings, without its id and what is inside it.
        let mut content = object(part);
        for key in ["kind", "id", "parts", "columns"] {
            content.remove(key);
        }
        let mut name = part.kind();
        let mut node = None;
        let mut inside = Inside::None;
        if content.remove("link").is_some()
            && let Some(link) = part.link().and_then(shown_link)
        {
            content.insert("link".to_owned(), link);
        }
        match part {
            Part::Paragraph { text, .. }
            | Part::Heading { text, .. }
            | Part::Quote { text, .. } => {
                content.remove("text");
                content.insert("runs".to_owned(), runs(text));
            }
            Part::Notice { text, .. } => {
                content.insert("text".to_owned(), runs(text));
            }
            Part::List { items, .. } => {
                let items: Vec<Value> = items.iter().map(|item| runs(item)).collect();
                content.insert("items".to_owned(), Value::Array(items));
            }
            Part::Table { rows, .. } => {
                let rows: Vec<Vec<Value>> = rows
                    .iter()
                    .map(|row| row.iter().map(|cell| runs(cell)).collect())
                    .collect();
                content.insert("rows".to_owned(), json!(rows));
            }
            Part::Image {
                file,
                alt,
                caption,
                small,
                ..
            } => {
                name = "media";
                content.remove("small");
                // On a screen the site does not have there is no other picture.
                if let Some(small) = small
                    && let Some(max) = self.page.up_to(&small.on)
                {
                    let node = picture(small.file, rendition);
                    content.insert("small".to_owned(), json!({ "node": node, "max": max }));
                }
                content.remove("file");
                content.remove("alt");
                if !caption.is_empty() {
                    content.insert("caption".to_owned(), runs(caption));
                }
                node = Some(Node::Image {
                    file: *file,
                    rendition: rendition.map(str::to_owned),
                    alt: alt.clone(),
                    title: None,
                });
            }
            Part::File { file, .. } => {
                name = "media";
                content.clear();
                node = Some(Node::File { file: *file });
            }
            Part::Embed {
                entity_type, item, ..
            } => {
                content.clear();
                node = Some(Node::Item {
                    entity_type: entity_type.to_string(),
                    id: *item,
                    title: String::new(),
                    link: true,
                });
            }
            Part::Countdown { until, then, .. } => {
                // Right without scripts too: no cache keeps a page past the moment.
                if let Ok(until) = DateTime::parse_from_rfc3339(until) {
                    if until <= self.now {
                        content.insert("over".to_owned(), Value::Bool(true));
                    } else {
                        corlith_cache::valid_until(until.to_utc());
                    }
                }
                let then = match then {
                    Afterwards::Hide(_) => json!({ "hide": true }),
                    Afterwards::Text(text) => json!({ "text": runs(text) }),
                    Afterwards::Link(link) => match shown_link(link) {
                        Some(link) => json!({ "link": link }),
                        None => json!({ "hide": true }),
                    },
                };
                content.insert("then".to_owned(), then);
            }
            Part::IconList { items, .. } => {
                let items: Vec<Value> = items
                    .iter()
                    .map(|item| {
                        let mut shown = object(item);
                        shown.remove("id");
                        shown.insert("text".to_owned(), runs(&item.text));
                        Value::Object(shown)
                    })
                    .collect();
                content.insert("items".to_owned(), Value::Array(items));
            }
            Part::Gallery { items, .. } => {
                let items: Vec<Value> = items
                    .iter()
                    .map(|item| {
                        let mut shown = object(item);
                        shown.remove("id");
                        if let Some(caption) = &item.caption {
                            shown.insert("caption".to_owned(), runs(caption));
                        }
                        Value::Object(shown)
                    })
                    .collect();
                content.insert("items".to_owned(), Value::Array(items));
            }
            Part::Columns { columns, .. } => {
                inside = Inside::Columns(
                    columns
                        .iter()
                        .map(|column| self.parts(&column.parts, rendition))
                        .collect(),
                );
            }
            Part::Group { parts, .. }
            | Part::Box { parts, .. }
            | Part::SidePanel { parts, .. }
            | Part::Hint { parts, .. } => inside = Inside::Parts(self.parts(parts, rendition)),
            Part::Tabs { .. }
            | Part::Accordion { .. }
            | Part::Slides { .. }
            | Part::Flip { .. } => {
                if let Part::Tabs {
                    folds_on: Some(device),
                    ..
                } = part
                {
                    content.remove("folds_on");
                    if let Some(widths) = self.page.looks_of(device) {
                        content.insert("folds_on".to_owned(), widths);
                    }
                }
                let stored = content.remove("items");
                let items = stored.as_ref().and_then(Value::as_array);
                inside = Inside::Items(
                    part.slots()
                        .into_iter()
                        .enumerate()
                        .map(|(at, parts)| {
                            let mut own = items
                                .and_then(|items| items.get(at)?.as_object().cloned())
                                .unwrap_or_default();
                            own.remove("id");
                            own.remove("parts");
                            (own, self.parts(parts, rendition))
                        })
                        .collect(),
                );
            }
            _ => {}
        }
        Some(DesignedPart {
            part: name.to_owned(),
            look: self.look(part, rendition),
            node,
            content,
            inside,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// When everything here is drawn, whatever the day is.
    fn day() -> DateTime<Utc> {
        "2026-06-01T00:00:00Z".parse().expect("a time")
    }

    const FILE: &str = "018f0000-0000-7000-8000-000000000001";

    /// One part of every kind a visitor is shown, each with its own settings.
    fn every_kind() -> Value {
        json!([
            { "kind": "paragraph", "id": "a1", "text": [{ "text": "x", "marks": ["underline"], "colour": "accent" }] },
            { "kind": "heading", "id": "a2", "level": 2, "text": [{ "text": "x" }], "link": { "anchor": "here" } },
            { "kind": "list", "id": "a3", "ordered": true, "items": [[{ "text": "x" }]], "icon": { "name": "star" } },
            { "kind": "quote", "id": "a4", "text": [{ "text": "x" }], "citation": "y" },
            { "kind": "code", "id": "a5", "text": "x", "language": "rust", "file_name": "main.rs", "numbers": true, "copies": true },
            { "kind": "separator", "id": "a6", "text": "x", "icon": { "name": "star" } },
            { "kind": "image", "id": "a7", "file": FILE, "alt": "x", "caption": [{ "text": "y" }], "link": { "file": FILE }, "opens_large": true },
            { "kind": "file", "id": "a8", "file": FILE, "description": "x" },
            { "kind": "embed", "id": "a9", "entity_type": "content", "item": FILE },
            { "kind": "table", "id": "b1", "header": true, "rows": [[[{ "text": "x" }]]] },
            { "kind": "columns", "id": "b2", "columns": [{ "parts": [{ "kind": "spacer", "id": "b3" }] }, { "parts": [] }] },
            { "kind": "group", "id": "b4", "label": "x", "parts": [] },
            { "kind": "box", "id": "b5", "parts": [], "link": { "web": "https://example.com/", "new_tab": true, "rel": ["nofollow"] } },
            { "kind": "button", "id": "b6", "text": "x", "icon": { "name": "star" }, "icon_after": true, "second_text": "y", "link": { "phone": "+44 20" } },
            { "kind": "icon", "id": "b7", "icon": { "name": "star" }, "alt": "x" },
            { "kind": "icon_list", "id": "d9", "items": [{ "id": "i7", "icon": { "name": "star" }, "text": [{ "text": "x", "colour": "accent" }] }, { "id": "i8", "text": [] }] },
            { "kind": "video", "id": "b8", "source": { "file": FILE }, "title": "x", "picture": FILE, "captions": FILE, "loop": true, "muted": true, "plays_itself": true, "opens_large": true, "start": 1, "end": 2 },
            { "kind": "audio", "id": "b9", "file": FILE, "title": "x" },
            { "kind": "shape_text", "id": "c1", "text": "x", "line": "wave", "start": 1, "reversed": true },
            { "kind": "notice", "id": "c2", "tone": "error", "title": "x", "text": [{ "text": "y" }], "closes": true },
            { "kind": "tabs", "id": "c3", "label": "x", "at_side": true, "folds_on": "phone", "items": [{ "id": "i1", "title": "y", "icon": { "name": "star" }, "parts": [] }] },
            { "kind": "accordion", "id": "c4", "level": 3, "one_open": true, "questions": true, "strips": true, "items": [{ "id": "i2", "title": "y", "open": true, "picture": FILE, "parts": [] }] },
            { "kind": "slides", "id": "c5", "label": "x", "arrows": true, "dots": true, "loop": true, "plays_every": 3000, "items": [{ "id": "i3", "title": "y", "parts": [] }] },
            { "kind": "flip", "id": "c6", "turns": "sideways", "items": [{ "id": "i4", "title": "y", "parts": [] }, { "id": "i5", "title": "z", "parts": [] }] },
            { "kind": "side_panel", "id": "c7", "button": "x", "icon": { "name": "star" }, "side": "end", "label": "y", "parts": [] },
            { "kind": "hint", "id": "c8", "text": "x", "parts": [] },
            { "kind": "counter", "id": "c9", "from": 0, "to": 5, "decimals": 1, "before": "x", "after": "y", "label": "z", "time": 100 },
            { "kind": "progress", "id": "d1", "value": 5, "label": "x", "form": "ring" },
            { "kind": "rating", "id": "d2", "value": 4000, "of": 5, "icon": { "name": "star" }, "label": "x" },
            { "kind": "countdown", "id": "d3", "until": "2030-01-01T00:00:00Z", "units": ["days"], "then": { "text": [{ "text": "x" }] } },
            { "kind": "chart", "id": "d4", "form": "bars", "title": "x", "rows": [{ "label": "y", "value": 1, "colour": { "token": "accent" } }] },
            { "kind": "gallery", "id": "d5", "opens_large": true, "at_first": 3, "items": [{ "id": "i6", "file": FILE, "alt": "x", "caption": [{ "text": "y" }], "groups": ["z"] }] },
            { "kind": "compare", "id": "d6", "start": 5, "before": { "file": FILE, "alt": "x", "label": "y" }, "after": { "file": FILE, "alt": "x", "label": "y" } },
            { "kind": "map", "id": "d7", "zoom": 3, "places": [{ "name": "x", "latitude": 1, "longitude": 1, "text": "y" }] },
            { "kind": "changing_text", "id": "d8", "before": "x", "words": ["y"], "after": "z", "how": "typed", "level": 2, "loop": true },
        ])
    }

    /// What the core draws from a design's own entry reaches the page beside its classes.
    #[test]
    fn drawings_of_a_design_are_sent() {
        let composition = Composition::from_value(&json!({ "parts": [
            { "kind": "separator", "id": "a1" },
            { "kind": "box", "id": "a2", "parts": [] },
        ] }))
        .expect("a composition");
        let design: OwnDesign = serde_json::from_value(json!({ "version": 1, "parts": {
            "a1": { "name": "Mine", "pattern": { "name": "wave", "height": 12, "weight": 2 } },
            "a2": { "edges": { "bottom": { "shape": "curve", "turned": true } } },
        } }))
        .expect("a design");
        let drawn = DrawnValue {
            composition,
            design,
            page: crate::design::serve::Drawing::default(),
            now: day(),
        };
        let value = serde_json::to_value(drawn.node(None)).expect("json");
        assert_eq!(
            value["parts"][0]["look"],
            json!({ "pattern": { "name": "wave", "height": 12, "weight": 2 } })
        );
        assert_eq!(
            value["parts"][1]["look"],
            json!({ "edges": { "bottom": { "shape": "curve", "turned": true } } })
        );
    }

    /// A page knows no names of devices: it is sent the widths they mean.
    #[test]
    fn screens_are_sent_as_widths_and_a_countdown_says_that_it_is_over() {
        let tabs = |id: &str, on: &str| json!({ "kind": "tabs", "id": id, "label": "x", "folds_on": on, "items": [{ "id": format!("{id}1"), "title": "y", "parts": [] }] });
        let countdown = |id: &str, until: &str| json!({ "kind": "countdown", "id": id, "until": until, "units": ["days"], "then": { "hide": true } });
        let composition = Composition::from_value(&json!({ "parts": [
            tabs("a", "tablet"), tabs("b", "gone"), { "kind": "spacer", "id": "c" },
            countdown("d", "2026-06-01T02:00:00+02:00"), countdown("e", "2026-06-01T00:00:01Z"),
        ] }))
        .expect("a composition");
        let design: OwnDesign = serde_json::from_value(json!({ "version": 1, "parts": {
            "a": { "motion": { "name": "rise", "when": "seen", "time": 800, "not_on": ["phone", "tablet", "gone"] } },
            "c": { "motion": { "name": "fade", "when": "load", "not_on": ["gone"] } },
            "e": { "scroll": { "follows": "slower", "leaves": "fade", "not_on": ["gone", "phone"] } },
        } }))
        .expect("a design");
        let drawn = DrawnValue {
            composition,
            design,
            page: Drawing::for_devices(&corlith_design::Table::core().devices),
            now: day(),
        };
        let value = serde_json::to_value(drawn.node(None)).expect("json");
        let part = |at: usize| value["parts"][at].clone();
        assert_eq!(part(0)["folds_on"], json!({ "on": "tablet", "max": 1024 }));
        assert_eq!(part(1).get("folds_on"), None);
        assert_eq!(
            part(0)["look"]["motion"],
            json!({ "name": "rise", "when": "seen", "time": 800, "not_on": [{ "max": 767 }, { "min": 768, "max": 1024 }] })
        );
        assert_eq!(
            part(2)["look"]["motion"],
            json!({ "name": "fade", "when": "load" })
        );
        assert_eq!(part(3)["over"], json!(true));
        assert_eq!(part(4).get("over"), None);
        let back = serde_json::from_value::<Node>(value.clone());
        assert!(back.is_ok_and(|back| json!(back) == value), "read back");
        // Movement with scrolling is sent in the same way.
        assert_eq!(
            part(4)["look"]["scroll"],
            json!({ "follows": "slower", "leaves": "fade", "not_on": [{ "max": 767 }] })
        );
    }

    /// Films, slideshows, second pictures and the order of loading are sent as the components
    /// take them: devices as widths, files as nodes, each file told to the page.
    #[test]
    fn what_moves_and_what_is_for_small_screens_is_sent_with_widths() {
        let file = |n: u8| format!("018f0000-0000-7000-8000-0000000000{n:02}");
        let composition = Composition::from_value(&json!({ "parts": [
            { "kind": "box", "id": "a1", "parts": [] },
            { "kind": "box", "id": "a2", "parts": [] },
            { "kind": "image", "id": "a3", "file": FILE, "alt": "x", "small": { "file": file(4), "on": "phone" } },
            { "kind": "image", "id": "a4", "file": FILE, "alt": "x", "small": { "file": file(4), "on": "watch" } },
        ] }))
        .expect("a composition");
        let behind =
            |layers: Value| json!({ "styles": { "self": { "base": { "background": layers } } } });
        let design: OwnDesign = serde_json::from_value(json!({ "version": 1, "parts": {
            "a1": behind(json!([
                { "film": { "file": file(2), "picture": file(3), "start": 2, "not_on": ["phone", "wide", "gone"] } },
                { "picture": { "file": file(1), "fit": "contain" } },
                { "colour": { "token": "surface" } },
            ])),
            "a2": behind(json!([{ "slideshow": { "files": [file(5), file(6)], "every": 4000, "how": "slide" } }])),
            "a3": { "loads": "first" },
        } }))
        .expect("a design");
        let named: BTreeSet<String> = files_behind(&composition, &design)
            .iter()
            .map(Uuid::to_string)
            .collect();
        assert_eq!(named, [1, 2, 3, 5, 6].map(file).into());
        let page = Drawing::for_devices(&corlith_design::Table::core().devices);
        let drawn = DrawnValue {
            composition,
            design,
            page,
            now: day(),
        };
        let node = drawn.node(None);
        let value = serde_json::to_value(&node).expect("json");
        let image = |n: u8| json!({ "kind": "image", "file": file(n), "alt": "" });
        assert_eq!(
            value["parts"][0]["look"]["behind"],
            json!([
                { "node": image(1), "picture": { "file": file(1), "fit": "contain" } },
                { "film": { "file": file(2), "picture": image(3), "start": 2, "not_on": [{ "max": 767 }, { "min": 1025 }] } },
            ])
        );
        assert_eq!(
            value["parts"][1]["look"]["behind"],
            json!([{ "slideshow": { "nodes": [image(5), image(6)], "every": 4000, "how": "slide" } }])
        );
        assert_eq!(value["parts"][2]["look"]["loads"], "first");
        assert_eq!(
            value["parts"][2]["small"],
            json!({ "node": image(4), "max": 767 })
        );
        assert_eq!(value["parts"][3].get("small"), None);
        let back: Node = serde_json::from_value(value.clone()).expect("read back");
        assert_eq!(serde_json::to_value(&back).expect("json"), value);
    }

    /// The names of the fields between `from` and the brace that closes it, in the source of the
    /// model: what a part can say, whoever adds to it.
    fn fields_of(source: &str, from: &str) -> Vec<String> {
        let start = source
            .find(from)
            .unwrap_or_else(|| panic!("`{from}` is in the model"));
        let indent = from.len() - from.trim_start().len();
        let end = format!("\n{}}}", " ".repeat(indent));
        let text = &source[start + from.len()..];
        let text = &text[..text.find(&end).expect("its end")];
        let mut renamed = None;
        let mut out = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with("//") {
                continue;
            }
            if let Some(at) = line.find("rename = \"") {
                renamed = line[at + 10..].split('"').next().map(str::to_owned);
            }
            let name = line
                .trim_start_matches("pub ")
                .split(": ")
                .next()
                .unwrap_or("");
            if line.contains(": ") && name.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                out.push(renamed.take().unwrap_or_else(|| name.to_owned()));
            }
        }
        assert!(!out.is_empty(), "{from}");
        out
    }

    /// Every setting of every part that changes what is sent, once each at least, beside
    /// [`every_kind`]: the other ways of a choice, and all that [`fields_of`] finds missing.
    fn every_other_setting() -> Value {
        let item = |id: &str| json!({ "id": id, "title": "y", "icon": { "set": "mine", "name": "star" }, "parts": [{ "kind": "spacer", "id": format!("{id}p") }] });
        json!([
            { "kind": "paragraph", "id": "z1", "text": [{ "text": "x", "marks": ["strong", "emphasis", "code", "underline", "strike", "raised"], "link": "/a" }, { "text": "y", "marks": ["lowered"], "link": "mailto:a@example.com" }] },
            { "kind": "heading", "id": "z2", "level": 0, "text": [{ "text": "x" }], "link": { "path": "/a" } },
            { "kind": "image", "id": "z3", "file": FILE, "alt": "x", "small": { "file": FILE, "on": "phone" }, "link": { "item": { "entity_type": "content", "id": FILE } } },
            { "kind": "icon", "id": "z4", "icon": { "name": "star" }, "link": { "email": "a@example.com" }, "draws": { "when": "seen", "time": 900, "again": true, "filled": "after" } },
            { "kind": "video", "id": "z5", "source": { "outside": "youtube", "code": "abc" }, "title": "x" },
            { "kind": "video", "id": "z6", "source": { "file": FILE }, "title": "x", "corner": true, "plays_itself": true },
            { "kind": "shape_text", "id": "z7", "text": "x", "line": "arc", "link": { "path": "/a" } },
            { "kind": "tabs", "id": "z8", "label": "x", "ring": true, "items": [item("q1"), item("q2")] },
            { "kind": "slides", "id": "z9", "label": "x", "across": 3, "across_on": { "phone": 1 }, "items": [item("q3")] },
            { "kind": "flip", "id": "y1", "turns": "upwards", "items": [item("q4"), item("q5")] },
            { "kind": "accordion", "id": "y2", "level": null, "items": [item("q6")] },
            { "kind": "countdown", "id": "y3", "until": "2001-01-01T00:00:00Z", "units": ["days", "hours", "minutes", "seconds"], "then": { "hide": true } },
            { "kind": "countdown", "id": "y4", "until": "2999-01-01T00:00:00Z", "units": ["days"], "then": { "link": { "path": "/a" } } },
            { "kind": "button", "id": "y5", "text": "x", "link": { "path": "/a" } },
            { "kind": "table", "id": "y6", "rows": [[[{ "text": "x", "marks": ["underline"] }]]] },
        ])
    }

    /// Everything a design's own entry adds to a part, and every way of a layer behind a box.
    fn every_look(ids: &[String]) -> OwnDesign {
        let entry = json!({
            "name": "Mine", "anchor": "here", "element": "section", "label": "x", "hide_on": ["phone"],
            "tilts": true, "loads": "first",
            "motion": { "name": "rise", "when": "seen", "time": 800, "delay": 100, "each": 50, "not_on": ["phone"] },
            "scroll": { "follows": "slower", "leaves": "fade", "strength": 20, "not_on": ["phone"] },
            "pattern": { "name": "wave", "height": 12, "weight": 2 },
            "edges": { "top": { "shape": "curve" }, "bottom": { "shape": "curve", "turned": true, "inverted": true, "in_front": true } },
            "styles": { "self": { "base": { "background": [
                { "film": { "file": FILE, "picture": FILE, "start": 2, "not_on": ["phone"] } },
                { "slideshow": { "files": [FILE, FILE], "every": 4000, "how": "slide" } },
                { "picture": { "file": FILE, "fit": "contain" } },
                { "colour": { "token": "surface" } },
            ] } } },
        });
        let parts: Map<String, Value> = ids.iter().map(|id| (id.clone(), entry.clone())).collect();
        serde_json::from_value(json!({ "version": 1, "parts": parts })).expect("a design")
    }

    /// Two pages could not be read back because a setting was not known where trees are read
    /// (the picture of a strip, a countdown that is over). So: every field the model has for a
    /// part is used here, with every look, and what is drawn from it is read back whole. A new
    /// field fails here until it is used, and then until it is known there.
    /// The parts the server fills in are held to the same where they are filled: every page of
    /// `corlith-admin/tests/design_live.rs` is read back.
    #[test]
    fn every_setting_of_every_part_is_drawn_and_read_back() {
        let mut all = every_kind();
        let (Value::Array(parts), Value::Array(others)) = (&mut all, every_other_setting()) else {
            panic!("lists");
        };
        parts.extend(others);
        let source = include_str!("../../../corlith-composition/src/model.rs");
        let (_, kinds) = source.split_once("pub enum Part {").expect("the parts");
        let mut used: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        fn keys(value: &Value, out: &mut BTreeSet<String>) {
            match value {
                Value::Object(map) => {
                    out.extend(map.keys().cloned());
                    map.values().for_each(|value| keys(value, out));
                }
                Value::Array(values) => values.iter().for_each(|value| keys(value, out)),
                _ => {}
            }
        }
        let mut anywhere = BTreeSet::new();
        keys(&json!(parts), &mut anywhere);
        for part in parts.iter() {
            let kind = part["kind"].as_str().expect("a kind").to_owned();
            let map = part.as_object().expect("a part");
            used.entry(kind).or_default().extend(map.keys().cloned());
        }
        let composition = Composition::from_value(&json!({ "parts": all })).expect("a composition");
        for part in &composition.parts {
            let camel: String = part
                .kind()
                .split('_')
                .map(|word| word[..1].to_uppercase() + &word[1..])
                .collect();
            for field in fields_of(kinds, &format!("\n    {camel} {{")[1..]) {
                assert!(
                    used[part.kind()].contains(&field),
                    "`{field}` of `{}` is in no example here",
                    part.kind()
                );
            }
        }
        for inner in [
            "Run",
            "IconChoice",
            "PartItem",
            "Panel",
            "Draws",
            "IconItem",
            "Picture",
            "SmallPicture",
            "Compared",
            "MapPlace",
            "ChartRow",
            "Column",
        ] {
            for field in fields_of(source, &format!("pub struct {inner} {{")) {
                assert!(
                    anywhere.contains(&field),
                    "`{field}` of `{inner}` is in no example here"
                );
            }
        }
        let ids: Vec<String> = composition
            .walk()
            .iter()
            .map(|(part, _)| part.id().to_owned())
            .collect();
        let look = every_look(&ids);
        let mut named = BTreeSet::new();
        keys(&serde_json::to_value(&look).expect("json"), &mut named);
        let designs = include_str!("../../../corlith-composition/src/design.rs");
        for (inner, but) in [
            ("PartDesign", ["conditions", "shared"].as_slice()),
            ("PartMotion", &[]),
            ("PartScroll", &[]),
            ("LinePattern", &[]),
            ("Edges", &[]),
            ("Edge", &[]),
        ] {
            for field in fields_of(designs, &format!("pub struct {inner} {{")) {
                assert!(
                    but.contains(&field.as_str()) || named.contains(&field),
                    "`{field}` of `{inner}` is in no look here"
                );
            }
        }
        for design in [OwnDesign::empty(), look] {
            let drawn = DrawnValue {
                composition: composition.clone(),
                design,
                page: Drawing::for_devices(&corlith_design::Table::core().devices),
                now: day(),
            };
            let value = serde_json::to_value(drawn.node(Some("large"))).expect("json");
            assert_eq!(
                value["parts"].as_array().map(Vec::len),
                Some(composition.parts.len())
            );
            for part in value["parts"].as_array().expect("parts") {
                let read = serde_json::from_value::<DesignedPart>(part.clone());
                assert!(read.is_ok(), "{read:?}: {part}");
            }
            let back: Node = serde_json::from_value(value.clone()).expect("read back");
            assert_eq!(serde_json::to_value(&back).expect("json"), value);
        }
    }

    /// Trees are read back from the page cache and from hooks: every kind survives that whole.
    #[test]
    fn every_kind_is_drawn_and_read_back() {
        let parts = every_kind();
        let composition =
            Composition::from_value(&json!({ "parts": parts })).expect("a composition");
        let count = composition.parts.len();
        let live = corlith_display::tree::LIVE_PARTS.len();
        assert_eq!(count + live, corlith_display::tree::DESIGNED_PARTS.len());
        let drawn = DrawnValue {
            composition,
            design: OwnDesign::empty(),
            page: crate::design::serve::Drawing::default(),
            now: day(),
        };
        let node = drawn.node(Some("large"));
        let value = serde_json::to_value(&node).expect("json");
        assert_eq!(value["parts"].as_array().map(Vec::len), Some(count));
        for part in value["parts"].as_array().expect("parts") {
            let read = serde_json::from_value::<DesignedPart>(part.clone());
            assert!(read.is_ok(), "{read:?}: {part}");
            let read = serde_json::from_value::<ShownPart>(part.clone());
            assert!(read.is_ok(), "{read:?}: {part}");
        }
        let back: Node = serde_json::from_value(value.clone()).expect("read back");
        assert_eq!(serde_json::to_value(&back).expect("json"), value);
        // No id of a part or an item of one leaves the server.
        fn ids(value: &Value, out: &mut Vec<String>) {
            match value {
                Value::Object(map) => {
                    out.extend(
                        map.get("id")
                            .and_then(Value::as_str)
                            .filter(|id| *id != FILE)
                            .map(str::to_owned),
                    );
                    map.values().for_each(|value| ids(value, out));
                }
                Value::Array(values) => values.iter().for_each(|value| ids(value, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        ids(&value, &mut found);
        assert!(found.is_empty(), "{found:?}");
        let part = |at: usize| value["parts"][at].clone();
        assert_eq!(part(1)["link"], json!({ "href": "#here" }));
        assert_eq!(part(6)["part"], "media");
        assert_eq!(part(6)["link"], json!({ "href": format!("/files/{FILE}") }));
        assert_eq!(
            part(12)["link"],
            json!({ "href": "https://example.com/", "new_tab": true, "rel": ["nofollow"] })
        );
    }

    fn kept(value: Value, original: Option<Value>) -> Option<Vec<String>> {
        open_parts(&value, original.as_ref()).map(|(left, _)| {
            left.walk()
                .into_iter()
                .map(|(part, _)| part.id().to_owned())
                .collect()
        })
    }

    #[test]
    fn a_translation_is_held_to_the_originals_conditions_wherever_its_parts_are() {
        let paragraph =
            |id: &str| json!({ "kind": "paragraph", "id": id, "text": [{ "text": id }] });
        let original = json!({
            "parts": [paragraph("open"), { "kind": "box", "id": "box", "parts": [paragraph("inner")] }],
            "design": { "version": 1, "parts": { "box": { "conditions": { "signed_in": true } } } },
        });
        // `inner` has been moved out of the box, which itself is gone.
        let translation = json!({
            "parts": [paragraph("open"), paragraph("inner")],
            "design": { "version": 1, "follow": true },
        });
        assert_eq!(
            kept(translation.clone(), Some(original)),
            Some(vec!["open".to_owned()])
        );
        // Without an original to ask, nothing.
        assert_eq!(kept(translation, None), None);
    }
}
