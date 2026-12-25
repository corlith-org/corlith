//! The Page Designer on the server (docs/design/page-designer.md): what a designed
//! composition is read, saved, compiled and served with.
//!
//! * **The editor's functions** ([`read`], [`save`], [`compile_draft`]): one field of one item
//!   the person may edit. Saving goes through the ordinary content update, so permissions,
//!   hooks, review stages, conflicts and revisions are what they are everywhere else.
//! * **The rules of every save** ([`check_change`]; run by `crate::composition` on
//!   `entity.validate`, so by every write path, not by this module's callers): a design of a
//!   newer version is never saved over; without [`DESIGN_USE`] only content changes; without
//!   [`DESIGN_OVERLAY`] nothing is newly put over the page.

pub mod live;
pub(crate) mod pieces;
pub mod prefs;
pub(crate) mod render;
pub mod serve;
pub mod site;
pub mod starters;
pub mod survey;

use std::collections::{BTreeMap, BTreeSet};

use corlith_auth::Principal;
use corlith_composition::content_only::content_only;
use corlith_composition::design::PlacedLook;
use corlith_composition::{COMPOSITION, Composition, Design, OwnDesign, PartKinds, versions};
use corlith_core::{Error, Identifier, Permission, Result, Text, ValidationErrors, msg};
use corlith_design::{Fault, Table};
use corlith_entity::{Entity, FieldDefinition, Subtype};
use serde::Serialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::EntityEdit;
use crate::context::AppContext;
use crate::module::Module;

/// The module's name (reserved).
pub const DESIGN_MODULE: &str = "design";
/// Open the designer and change structure and look, on items the person may edit. No role but
/// an administrator's holds this or any other of the module's permissions until it is given to it.
pub const DESIGN_USE: &str = "design.use";
/// Fixed and sticky position, and stacking.
pub const DESIGN_OVERLAY: &str = "design.overlay";

/// The module: its permissions (its routes are mounted by the application builder, outside
/// the session layer).
#[derive(Debug, Clone, Copy, Default)]
pub struct DesignModule;

#[async_trait::async_trait]
impl Module for DesignModule {
    fn name(&self) -> &'static str {
        DESIGN_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[
            crate::system::SYSTEM,
            crate::composition::COMPOSITION_MODULE,
        ]
    }

    fn permissions(&self) -> Vec<Permission> {
        permissions()
    }
}

/// The module's permissions.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(
            DESIGN_MODULE,
            DESIGN_USE,
            msg!("kernel-design-permission-use"),
        )
        .description(msg!("kernel-design-permission-use-description")),
        Permission::new(
            DESIGN_MODULE,
            DESIGN_OVERLAY,
            msg!("kernel-design-permission-overlay"),
        )
        .description(msg!("kernel-design-permission-overlay-description"))
        // It can cover Corlith's own parts of a page.
        .restricted(),
        Permission::new(
            DESIGN_MODULE,
            site::DESIGN_SITE_ADMINISTER,
            msg!("kernel-design-permission-site"),
        )
        .description(msg!("kernel-design-permission-site-description"))
        // It changes every designed page at once.
        .restricted(),
        Permission::new(
            DESIGN_MODULE,
            starters::DESIGN_STARTERS,
            msg!("kernel-design-permission-starters"),
        )
        .description(msg!("kernel-design-permission-starters-description")),
    ]
}

/// What the person may do in the designer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct May {
    /// Change structure and look; without it, content only.
    pub design: bool,
    pub overlay: bool,
}

impl May {
    pub fn of(principal: &Principal) -> Self {
        Self {
            design: principal.can(DESIGN_USE),
            overlay: principal.can(DESIGN_OVERLAY),
        }
    }
}

// ---------------------------------------------------------------------------------------
// The editor's functions
// ---------------------------------------------------------------------------------------

/// One composition field of an item, to be edited in the designer.
#[derive(Debug, Clone)]
pub struct Edited {
    /// The item in its latest version (the pending one of an item in review stages), with the
    /// fields the person may see.
    pub item: Entity,
    pub subtype: Subtype,
    /// What [`save`] is given back: a save over a newer revision is a conflict.
    pub revision_id: Uuid,
    /// The stored value, an empty composition when there is none. Its design may be absent, of
    /// a newer version (then nothing can be saved: `newer`), or `{ version, follow: true }`.
    pub value: Value,
    /// The stored design was written by a newer Corlith.
    pub newer: bool,
    /// The original's design, for a translation that follows it.
    pub followed: Option<OwnDesign>,
    /// The same field of the original as stored, for a translation. Only for [`Edited::check`]:
    /// the person may not be one who sees it.
    original: Option<Value>,
    pub may: May,
}

impl Edited {
    /// Refuse `sent` for this field from `principal` by the rules every save has (the module
    /// documentation), as a problem keyed `fields.<field>`: for a draft, which is kept without
    /// being saved. What is valid in itself is for the save to say.
    pub fn check(&self, principal: &Principal, field: &Identifier, sent: &Value) -> Result<()> {
        let mut errors = ValidationErrors::new();
        let stored = self.item.fields.get(field.as_str());
        for problem in check_change(
            Some(principal),
            stored,
            Some(sent),
            Translated {
                original: self.original.as_ref(),
                new: false,
            },
        ) {
            errors.add(format!("fields.{field}"), problem);
        }
        errors.into_result()
    }
}

/// The definition of `field`, when it is a composition field that allows a design.
fn designed_field<'a>(subtype: &'a Subtype, field: &Identifier) -> Result<&'a FieldDefinition> {
    subtype
        .field(field.as_str())
        .filter(|definition| {
            definition.field_type.as_str() == COMPOSITION
                && !definition.cardinality.is_multiple()
                && allows_design(definition)
        })
        .ok_or_else(|| Error::not_found("page"))
}

/// Whether the settings of a composition field allow a design.
pub(crate) fn allows_design(definition: &FieldDefinition) -> bool {
    corlith_composition::CompositionSettings::parse(&definition.settings)
        .is_ok_and(|settings| settings.design)
}

/// Field `field` of item (or translation) `id` for the designer. Not found when the item is
/// not one `principal` may see, the field is not theirs to see or allows no design; refused
/// when they may see the item and not edit it.
pub async fn read(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    field: &Identifier,
) -> Result<Edited> {
    let (stored, latest) = ctx.entity_access.load_latest(principal, id).await?;
    let subtype = ctx
        .subtypes
        .get(&stored.entity_type, &stored.subtype)
        .await?;
    designed_field(&subtype, field)?;
    let visible = ctx
        .display
        .visible_fields(principal, &stored, &subtype)
        .await?;
    if !visible.contains(field.as_str()) {
        return Err(Error::not_found("page"));
    }
    let revision_id = stored.latest_revision_id();
    let mut item = latest;
    item.fields.retain(|name, _| visible.contains(name));
    let value = item
        .fields
        .get(field.as_str())
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or_else(nothing_yet);
    let followed = followed_by(ctx, principal, &stored, field, &value).await?;
    let original = match stored.translation_of {
        Some(original) => match ctx.entities.get_raw(original).await {
            Ok(mut original) => original.fields.remove(field.as_str()),
            Err(Error::NotFound(_)) => None,
            Err(error) => return Err(error),
        },
        None => None,
    };
    Ok(Edited {
        newer: versions::is_newer(&value),
        item,
        subtype,
        revision_id,
        value,
        followed,
        original,
        may: May::of(principal),
    })
}

/// The value of a field that has none.
fn nothing_yet() -> Value {
    json!({ "parts": [] })
}

/// The original's design, when `value` (of `field` of `stored`) follows it and `principal` may
/// see it.
async fn followed_by(
    ctx: &AppContext,
    principal: &Principal,
    stored: &Entity,
    field: &Identifier,
    value: &Value,
) -> Result<Option<OwnDesign>> {
    let follows = Composition::from_value(value)
        .is_some_and(|value| matches!(value.design, Some(Design::Followed(_))));
    match stored.translation_of {
        Some(original) if follows => original_design(ctx, principal, original, field).await,
        _ => Ok(None),
    }
}

/// `field` of item (or translation) `id` as the saved version `revision` has it, to be brought
/// back in the designer: its value, in the present form of a design, and the original's design
/// when it follows it. Not found when [`read`] would not give the field, the revision is not one
/// of the item, or is one of a pending version `principal` may not see.
pub async fn read_revision(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    field: &Identifier,
    revision: Uuid,
) -> Result<(Value, Option<OwnDesign>)> {
    read(ctx, principal, id, field).await?;
    let stored = ctx.entities.get_raw(id).await?;
    let revisions = ctx.entities.revisions(id).await?;
    let hidden = ctx
        .entity_access
        .hidden_revisions(principal, &stored, &revisions)
        .await?;
    if hidden.contains(&revision) || !revisions.iter().any(|known| known.id == revision) {
        return Err(Error::not_found("page"));
    }
    let then = ctx.entities.get_revision(revision).await?;
    let value = then
        .fields
        .get(field.as_str())
        .filter(|value| !value.is_null())
        .map_or_else(nothing_yet, versions::present);
    let followed = followed_by(ctx, principal, &stored, field, &value).await?;
    Ok((value, followed))
}

/// The design of `field` of the original `id`, when `principal` may view the original and the
/// field on it.
async fn original_design(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    field: &Identifier,
) -> Result<Option<OwnDesign>> {
    let original = match ctx.entity_access.viewable(principal, id).await {
        Ok(original) => original,
        Err(Error::NotFound(_) | Error::AccessDenied(_) | Error::Unauthenticated) => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let subtype = ctx
        .subtypes
        .get(&original.entity_type, &original.subtype)
        .await?;
    let stored = ctx.entities.get_raw(id).await?;
    let shown = ctx
        .display
        .restrict(principal, &original, &stored, &subtype)
        .await?;
    Ok(shown
        .fields
        .get(field.as_str())
        .and_then(Composition::from_value)
        .and_then(|composition| composition.design)
        .and_then(|design| design.own().cloned()))
}

/// Save `value` as `field` of item (or translation) `id`, everything else of the item kept as
/// its latest version has it: the ordinary content update, as `principal`. `expected` is
/// [`Edited::revision_id`]; when the item has a newer revision nothing is written
/// ([`Error::Conflict`]). Problems are keyed `fields.<field>`, those of [`check_change`]
/// included. For an item in review stages the new version waits there as any other, and
/// `published` (whether visitors may see the item; `None`: as it is) is not read. A translation
/// stays marked as it was, outdated or current: whether its words are is not said here.
pub async fn save(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    field: &Identifier,
    expected: Uuid,
    value: Value,
    published: Option<bool>,
) -> Result<Entity> {
    let (stored, latest) = ctx.entity_access.load_latest(principal, id).await?;
    let subtype = ctx
        .subtypes
        .get(&stored.entity_type, &stored.subtype)
        .await?;
    designed_field(&subtype, field)?;
    let mut fields = latest.fields.clone();
    fields.insert(field.to_string(), value);
    let named = field.to_string();
    let fields = crate::items::offered_fields(
        ctx,
        principal,
        &subtype,
        Some(&latest),
        std::iter::once(&named),
        fields,
    )
    .await?;
    let edit = EntityEdit {
        title: latest.title.clone(),
        published: published.unwrap_or(latest.status),
        fields,
    };
    if stored.is_translation() {
        crate::language::translation::save_moving(ctx, principal, id, expected, edit, true, None)
            .await
    } else {
        ctx.entity_access
            .update(principal, id, expected, edit)
            .await
    }
}

/// A draft's sheet, for the canvas to compare with its own and for a preview to link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompiledDraft {
    pub css: String,
    /// The first 16 hexadecimal digits of the SHA-256 of `css`.
    pub fingerprint: String,
    /// The class of the page itself.
    pub page: Option<String>,
    /// Part id → area → class names.
    pub classes: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

/// Compile the design of `value` (an unsaved value of `field` of item `id`, which `principal`
/// may edit) as visitors would get it: the site's devices, the limits, the check of the sheet.
/// A design that is followed is the original's; one that is off, absent or of a newer version
/// gives an empty sheet. What cannot be compiled is a problem keyed `fields.<field>`. Nothing
/// is stored.
pub async fn compile_draft(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    field: &Identifier,
    value: &Value,
) -> Result<CompiledDraft> {
    let stored = ctx
        .entity_access
        .load(principal, id, crate::Operation::Update)
        .await?;
    let subtype = ctx
        .subtypes
        .get(&stored.entity_type, &stored.subtype)
        .await?;
    designed_field(&subtype, field)?;
    let key = format!("fields.{field}");
    let Some(composition) = Composition::from_value(value) else {
        return Err(Error::invalid(key, msg!("composition-not-object")));
    };
    let design = match composition.design {
        Some(Design::Own(own)) => Some(own),
        Some(Design::Followed(_)) => match stored.translation_of {
            Some(original) => original_design(ctx, principal, original, field).await?,
            None => None,
        },
        Some(Design::Newer(_)) | None => None,
    }
    .filter(|own| own.off.is_none())
    .unwrap_or_else(OwnDesign::empty);
    let devices = site::sheet(ctx).await.devices.clone();
    let compiled = serve::compile(&design, &devices).map_err(|fault| {
        if let Fault::Unsafe(_) = &fault {
            tracing::error!(%fault, "a design's sheet did not pass its check");
        }
        Error::invalid(
            key,
            msg!("kernel-design-not-compiled", problem = fault.to_string()),
        )
    })?;
    Ok(CompiledDraft {
        css: compiled.css,
        fingerprint: compiled.fingerprint,
        page: compiled.page,
        classes: compiled.classes,
    })
}

/// The check every sheet passes before anyone gets it.
pub(crate) fn check_sheet(css: &str) -> std::result::Result<(), String> {
    corlith_theme::css::check_design(css).map_err(|problems| {
        problems
            .iter()
            .map(|problem| format!("line {}: {}", problem.line, problem.message))
            .collect::<Vec<_>>()
            .join("; ")
    })
}

// ---------------------------------------------------------------------------------------
// The rules of every save
// ---------------------------------------------------------------------------------------

/// Whether `composition` holds what only a designed field may: a design, or a kind of part
/// ordinary fields do not know.
fn is_designed(composition: &Composition) -> bool {
    composition.design.is_some()
        || composition.walk().iter().any(|(part, _)| {
            PartKinds
                .designed()
                .iter()
                .any(|kind| kind.name == part.kind())
        })
}

/// The values of a field, one for each item of a list.
fn items(value: Option<&Value>) -> Vec<&Value> {
    match value {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.iter().collect(),
        Some(single) => vec![single],
    }
}

/// Why `sent` may not take the place of `stored` in a composition field (each the field's
/// value, `None` or `null` for none), by the rules of the module documentation.
///
/// `author` is `None` for the site itself, which may do anything but save over a newer design.
/// `translated` is what a translation is of: copying the original's parts and following its design
/// is content, designing the copy is not; and what lies over the original lies over a translation
/// that follows it.
pub(crate) fn check_change(
    author: Option<&Principal>,
    stored: Option<&Value>,
    sent: Option<&Value>,
    translated: Translated<'_>,
) -> Vec<Text> {
    let (before, after) = (items(stored), items(sent));
    let mut problems = Vec::new();
    for old in &before {
        // Kept unchanged anywhere in the list, it is not saved over.
        if !after.contains(old)
            && let Err(problem) = versions::may_replace(old, &Value::Null)
        {
            problems.push(problem);
        }
    }
    let Some(author) = author else {
        return problems;
    };
    let may = May::of(author);
    if !problems.is_empty() || (may.design && may.overlay) {
        return problems;
    }
    let originals = items(translated.original);
    let copied = translated.new && stored.is_none_or(Value::is_null);
    let nothing = || Composition::plain(Vec::new());
    for at in 0..before.len().max(after.len()) {
        let (old, new) = (before.get(at), after.get(at));
        if old == new {
            continue;
        }
        let new = new
            .and_then(|value| Composition::from_value(value))
            .unwrap_or_else(nothing);
        let old = match old {
            Some(old) => Composition::from_value(old),
            None => originals
                .get(at)
                .filter(|_| copied)
                .and_then(|value| follower(value)),
        }
        .unwrap_or_else(nothing);
        if !may.design && (is_designed(&old) || is_designed(&new)) {
            // Which settings of a piece are content comes with the pieces' manifests; until
            // then none is.
            if let Err(found) = content_only(&old, &new, &|_, _, _| false) {
                problems.extend(found);
            }
        }
        if !may.overlay {
            let original = originals
                .get(at)
                .and_then(|value| Composition::from_value(value));
            if original.is_some_and(|original| says_otherwise(&original, &old, &new)) {
                problems.push(msg!("kernel-design-overlay-words").into());
                continue;
            }
            let over = overlays(&new);
            if !over.is_subset(&overlays(&old)) {
                problems.push(msg!("kernel-design-overlay-needed").into());
            } else if over
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .any(|id| said_in(&new, id) != said_in(&old, id))
            {
                problems.push(msg!("kernel-design-overlay-words").into());
            }
        }
    }
    problems
}

/// What [`check_change`] is told of the item a translation is of.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Translated<'a> {
    /// The same field of that item, as stored.
    pub original: Option<&'a Value>,
    /// The translation is not stored yet.
    pub new: bool,
}

/// Whether `new`, a translation that follows the design of `original`, says something else than
/// before in a part that lies over the page there. What it may say without the permission: what
/// `old` said there while it followed the design too, the original's own words, or nothing.
/// (While `old` had another design, its words were not over the page.)
fn says_otherwise(original: &Composition, old: &Composition, new: &Composition) -> bool {
    let follows = |value: &Composition| matches!(value.design, Some(Design::Followed(_)));
    follows(new)
        && overlays(original).iter().any(|(id, _)| {
            let said = said_in(new, id);
            !said.is_empty()
                && said != said_in(original, id)
                && !(follows(old) && said == said_in(old, id))
        })
}

/// What a new translation of `value` starts from: its parts, following its design.
fn follower(value: &Value) -> Option<Composition> {
    let mut copy = value.clone();
    if let Some(design) = copy.get_mut("design") {
        *design = json!({ "version": versions::CURRENT, "follow": true });
    }
    Composition::from_value(&copy)
}

/// What part `id` holds, itself and the parts inside it: words, links, pictures. An empty `id` is
/// the page, which holds every part.
fn said_in(composition: &Composition, id: &str) -> Vec<corlith_composition::Part> {
    if id.is_empty() {
        return composition.parts.clone();
    }
    composition
        .walk()
        .into_iter()
        .map(|(part, _)| part)
        .filter(|part| part.id() == id)
        .cloned()
        .collect()
}

/// Everything in the design of `composition` that needs [`DESIGN_OVERLAY`]: the part it is on
/// (empty for the page), and where and what it is. What is over the page already can still be
/// looked after by others: its colours and sizes, and taking it away. What it says and where it
/// leads cannot ([`said_in`]): a bar somebody was allowed to place would be anybody's false
/// sign-in.
fn overlays(composition: &Composition) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    let Some(own) = composition.design.as_ref().and_then(Design::own) else {
        return out;
    };
    let table = Table::core();
    let mut add = |of: &str, area: &str, placed: PlacedLook<'_>| {
        for (name, value) in placed.look {
            let restricted = table
                .property(name)
                .is_some_and(|property| property.permission.is_some());
            if restricted {
                let alone = json!({ "page": { "styles": { "base": { name: value } } } });
                if corlith_design::permissions(table, &alone)
                    .iter()
                    .any(|permission| permission == DESIGN_OVERLAY)
                {
                    out.insert((
                        of.to_owned(),
                        format!("{area} {} {name} {value}", placed.path()),
                    ));
                }
            }
        }
    };
    if let Some(styles) = own.page.as_ref().and_then(|page| page.styles.as_ref()) {
        for placed in styles.looks() {
            add("", "page", placed);
        }
    }
    for (id, part) in own.parts.iter().flatten() {
        for (area, styles) in part.styles.iter().flatten() {
            for placed in styles.looks() {
                add(id, area, placed);
            }
        }
    }
    out
}

/// The composition fields of `subtype` whose settings allow a design, with their values in
/// `fields` (each item of a list).
pub(crate) fn designed_values<'a>(
    subtype: &'a Subtype,
    fields: &'a Map<String, Value>,
) -> Vec<(&'a FieldDefinition, &'a Value)> {
    subtype
        .fields
        .iter()
        .filter(|field| field.field_type.as_str() == COMPOSITION)
        .flat_map(|field| {
            items(fields.get(field.name.as_str()))
                .into_iter()
                .map(move |value| (field, value))
        })
        .collect()
}
