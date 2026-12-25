//! Compositions in the application (module `composition`, a reserved name): the
//! `composition` field type, its presenter and the `composer` input (`corlith-composition`),
//! and what a save must check beyond the value itself.
//!
//! * **The field type** checks every value in full on every save (shape, kinds, settings,
//!   limits; see the crate). Its values carry authority when shown, so a load handler may
//!   only keep or hide one and a save hook may not introduce one (`load_may_rewrite` is
//!   `false`: the entity pipeline's `hook_introduced` rule), and the items and files inside a
//!   value get the system-wide rules: embedded items are checked against storage and kept in
//!   the reference index (an embed never blocks deleting the embedded item: it is left
//!   dangling and shown as unavailable, so an author cannot pin someone else's item; twelfth
//!   review C7), files go through the media rules (the writer rule, usage tracking, private
//!   files). A multi-valued field gets every rule for each of its items (twelfth review C2).
//! * **On save** (`entity.validate`, every write path) a composition that is not kept as
//!   stored needs an author (the principal of the `EntityAccess` operation, or the site), the
//!   author must hold the field's text format permission (`text.format.<name>.use`), its marks
//!   and links must be ones that format keeps, and every item embedded anew must be one the
//!   author may view (the same message as a missing one: existence is not revealed).
//! * **When shown**, embedded items go through the render tree's item resolution (titles
//!   only for items the viewer may view; the others' parts are removed); the values a page or
//!   an API answer carries keep only the embeds the viewer may view ([`keep_embeds`],
//!   [`viewable_embeds`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use corlith_auth::Principal;
use corlith_composition::{
    COMPOSITION, ComposerInput, Composition, CompositionField, CompositionPresenter,
    CompositionSettings, DesignedRules, InlineRules, Part, PartKinds, check_links,
};
use corlith_core::{Error, HookBus, Identifier, Result, Text, ValidationErrors, handler_fn, msg};
use corlith_display::Registry;
use corlith_entity::hooks::EntityHook;
use corlith_entity::{EntityService, Subtype, SubtypeStore};
use corlith_text::Policy;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::access::{EntityAccess, Operation, Target};
use crate::context::AppContext;
use crate::module::{Module, Registrar};
use crate::text::{AuthorKind, TextService, current_author, may_use};

/// The module's name (reserved).
pub const COMPOSITION_MODULE: &str = "composition";

/// The message for an embedded item that does not exist or that the author may not view:
/// the entity pipeline's own message for a reference to a missing item, so the two cannot be
/// told apart.
fn missing_item(entity_type: &Identifier) -> Text {
    msg!(
        "entity-reference-must-exist",
        entity_type = entity_type.as_str()
    )
    .into()
}

/// The part kind that shows a plugin's piece.
const PIECE_KIND: &str = "piece";

/// Registers the `composition` field type.
#[derive(Debug, Clone, Copy, Default)]
pub struct CompositionModule;

#[async_trait]
impl Module for CompositionModule {
    fn name(&self) -> &'static str {
        COMPOSITION_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM, crate::text::TEXT_MODULE]
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.field_type(Arc::new(CompositionField));
    }
}

/// Add the `composition` presenter and the `composer` input to the display registry.
pub(crate) fn register_display(registry: &Registry) -> Result<()> {
    registry.register_presenter(Arc::new(CompositionPresenter))?;
    registry.register_input(Arc::new(ComposerInput))
}

/// What runs may carry under a text format's policy: a mark when the format keeps its
/// element, links of the schemes it keeps (and site paths when it keeps relative URLs), only
/// when it keeps `a` with `href`.
pub fn inline_rules(policy: &Policy) -> InlineRules {
    let has = |element: &str| policy.elements.contains_key(element);
    let links = policy
        .elements
        .get("a")
        .is_some_and(|attributes| attributes.contains("href"));
    InlineRules {
        strong: has("strong") || has("b"),
        emphasis: has("em") || has("i"),
        code: has("code"),
        schemes: if links {
            policy
                .url_schemes
                .iter()
                .filter(|scheme| matches!(scheme.as_str(), "http" | "https" | "mailto"))
                .cloned()
                .collect()
        } else {
            BTreeSet::new()
        },
        relative: links && policy.links.allow_relative,
    }
}

/// What runs of a **designed** field may carry under a text format's policy: [`inline_rules`],
/// and what only designs have, each when the format keeps the element (or scheme) it is:
///
/// | In a run | The format keeps |
/// |---|---|
/// | `underline`, `strike`, `raised`, `lowered` | `u`; `s` or `del`; `sup`; `sub` |
/// | a colour of the theme | `span`: the element that says nothing but how its text looks |
/// | a telephone link | links, and the scheme `tel` |
/// | a link to an anchor of the page | links, and addresses of this site |
///
/// So of the formats Corlith comes with, `rich` allows all of it, `plain` and `basic` only
/// anchor links.
pub fn designed_rules(policy: &Policy) -> DesignedRules {
    let has = |element: &str| policy.elements.contains_key(element);
    let links = policy
        .elements
        .get("a")
        .is_some_and(|attributes| attributes.contains("href"));
    DesignedRules {
        inline: inline_rules(policy),
        underline: has("u"),
        strike: has("s") || has("del"),
        raised: has("sup"),
        lowered: has("sub"),
        phone: links && policy.url_schemes.contains("tel"),
        anchors: links && policy.links.allow_relative,
        colours: has("span"),
    }
}

/// The save-time checks (`entity.validate`).
#[derive(Debug, Clone)]
pub(crate) struct Checks {
    pub text: TextService,
    pub access: EntityAccess,
    pub entities: EntityService,
    pub subtypes: SubtypeStore,
    /// The running application, which knows the plugins' pieces.
    pub site: crate::host::Site,
}

/// Register the `entity.validate` handler.
pub(crate) fn register_hooks(hooks: &HookBus, checks: Checks) {
    hooks.register(
        EntityHook::Validate.name(),
        COMPOSITION_MODULE,
        HookBus::DEFAULT_PRIORITY,
        handler_fn(move |payload: Value| {
            let checks = checks.clone();
            async move { checks.validate(&payload).await }
        }),
    );
}

/// The `composition` fields of `subtype`.
fn composition_fields(subtype: &Subtype) -> impl Iterator<Item = &corlith_entity::FieldDefinition> {
    subtype
        .fields
        .iter()
        .filter(|field| field.field_type.as_str() == COMPOSITION)
}

/// The compositions a field value holds: the value itself, or each item of a list (a
/// multi-valued field). Every rule about compositions iterates these (twelfth review C2: a
/// list must not slip past a rule that only looked at a single value). Items that do not parse
/// are left out: the field type reports them.
fn compositions(value: &Value) -> Vec<Composition> {
    match value {
        Value::Array(items) => items.iter().filter_map(Composition::from_value).collect(),
        single => Composition::from_value(single).into_iter().collect(),
    }
}

/// `fields` (of `subtype`) with a stand-in for each description of a picture that is still empty:
/// what an unsaved edit is checked as, so that a description being written holds up nothing else.
/// Never stored.
pub(crate) fn described(subtype: &Subtype, fields: &Map<String, Value>) -> Map<String, Value> {
    let mut fields = fields.clone();
    for field in composition_fields(subtype) {
        match fields.get_mut(field.name.as_str()) {
            Some(Value::Array(items)) => items.iter_mut().for_each(describe),
            Some(value) => describe(value),
            None => {}
        }
    }
    fields
}

fn describe(value: &mut Value) {
    fn words(picture: Option<&mut Value>) {
        if let Some(Value::String(alt)) = picture.and_then(|picture| picture.get_mut("alt"))
            && alt.trim().is_empty()
        {
            "-".clone_into(alt);
        }
    }
    fn visit(value: &mut Value) {
        match value.get("kind").and_then(Value::as_str) {
            Some("image") => words(Some(value)),
            Some("gallery") => {
                for item in value
                    .get_mut("items")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    words(Some(item));
                }
            }
            Some("compare") => {
                for side in ["before", "after"] {
                    words(value.get_mut(side));
                }
            }
            // Its settings are its package's.
            Some(PIECE_KIND) => {}
            _ => match value {
                Value::Array(items) => items.iter_mut().for_each(visit),
                Value::Object(keys) => keys.values_mut().for_each(visit),
                _ => {}
            },
        }
    }
    if let Some(parts) = value.get_mut("parts") {
        visit(parts);
    }
}

/// Whether `value` is, or holds, something shaped like a composition.
fn has_parts(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(|item| item.get("parts").is_some()),
        single => single.get("parts").is_some(),
    }
}

impl Checks {
    async fn validate(&self, payload: &Value) -> Result<Value> {
        // In what is stored too: a save that leaves a design out changes it.
        let any = [payload.get("fields"), payload.pointer("/original/fields")]
            .into_iter()
            .filter_map(|fields| fields.and_then(Value::as_object))
            .any(|fields| fields.values().any(has_parts));
        let (Some(entity_type), Some(subtype)) = (
            payload.get("entity_type").and_then(Value::as_str),
            payload.get("subtype").and_then(Value::as_str),
        ) else {
            return Ok(json!({ "errors": {} }));
        };
        if !any {
            return Ok(json!({ "errors": {} }));
        }
        let subtype = self
            .subtypes
            .get(&Identifier::new(entity_type)?, &Identifier::new(subtype)?)
            .await?;
        let empty = Map::new();
        let fields = payload
            .get("fields")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let stored = payload
            .get("original")
            .and_then(|original| original.get("fields"))
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let author = current_author();
        let mut errors = ValidationErrors::new();
        let translated = self.translated(payload, &subtype).await?;
        let new = payload.get("original").is_none_or(Value::is_null);
        for field in composition_fields(&subtype) {
            let name = field.name.as_str();
            // What a design allows this author to change, whatever else is wrong. (A value
            // without an author is refused below.)
            if fields.get(name) != stored.get(name) {
                let principal = match &author {
                    Some(AuthorKind::Principal(principal)) => Some(principal.as_ref()),
                    _ => None,
                };
                for problem in crate::design::check_change(
                    principal,
                    stored.get(name),
                    fields.get(name),
                    crate::design::Translated {
                        original: translated.as_ref().and_then(|fields| fields.get(name)),
                        new,
                    },
                ) {
                    errors.add(format!("fields.{name}"), problem);
                }
            }
            let Some(value) = fields.get(name).filter(|value| !value.is_null()) else {
                continue;
            };
            // Kept as stored: someone allowed to wrote it.
            if stored.get(name) == Some(value) {
                continue;
            }
            // The field type reports settings that do not parse.
            let Ok(settings) = CompositionSettings::parse(&field.settings) else {
                continue;
            };
            let old = stored.get(name).map(compositions).unwrap_or_default();
            let before: BTreeSet<Uuid> = old
                .iter()
                .flat_map(|composition| composition.embeds().into_iter().map(|(_, id)| id))
                .collect();
            let key = format!("fields.{name}");
            // Every item of the value that is not an item stored in the field (an item kept
            // as stored needs nothing more, as a single value kept as stored).
            for composition in compositions(value)
                .iter()
                .filter(|composition| !old.contains(composition))
            {
                let mut found = self
                    .problems(author.as_ref(), &settings, composition)
                    .await?;
                found.extend(
                    self.embed_problems(author.as_ref(), composition, &before)
                        .await?,
                );
                let placed = new_pieces(composition, &old);
                if !placed.is_empty() {
                    let ctx = self.site.context().map_err(Error::from)?;
                    found.extend(piece_problems(&ctx, &placed).await?);
                }
                for problem in found {
                    if !errors.get(&key).contains(&problem) {
                        errors.add(key.clone(), problem);
                    }
                }
            }
        }
        Ok(json!({ "errors": errors }))
    }

    /// The fields of the item a translation is of (`None` for what is no translation).
    async fn translated(
        &self,
        payload: &Value,
        subtype: &Subtype,
    ) -> Result<Option<Map<String, Value>>> {
        let original = payload
            .get("translation_of")
            .and_then(Value::as_str)
            .and_then(|id| Uuid::parse_str(id).ok())
            .filter(|_| composition_fields(subtype).any(crate::design::allows_design));
        match original {
            None => Ok(None),
            Some(id) => match self.entities.get_raw(id).await {
                Ok(original) => Ok(Some(original.fields)),
                Err(Error::NotFound(_)) => Ok(None),
                Err(error) => Err(error),
            },
        }
    }

    /// The author, format and inline problems of a composition that is new or changed.
    async fn problems(
        &self,
        author: Option<&AuthorKind>,
        settings: &CompositionSettings,
        composition: &Composition,
    ) -> Result<Vec<Text>> {
        let Some(author) = author.filter(|author| !matches!(author, AuthorKind::Package(_))) else {
            return Ok(vec![msg!("kernel-composition-author").into()]);
        };
        let format = match self.text.format(settings.format.as_str()).await {
            Ok(format) => format,
            Err(Error::NotFound(_)) => {
                return Ok(vec![
                    msg!("kernel-text-no-format", format = settings.format.as_str()).into(),
                ]);
            }
            Err(error) => return Err(error),
        };
        if !may_use(author, format.format()) {
            return Ok(vec![
                msg!(
                    "kernel-text-format-not-allowed",
                    label = format.format().label.clone()
                )
                .into(),
            ]);
        }
        let policy = &format.format().policy;
        Ok(if settings.design {
            check_links(composition, designed_rules(policy))
        } else {
            check_links(composition, &inline_rules(policy))
        })
    }

    /// Items embedded anew that the author may not view (each reported as missing).
    async fn embed_problems(
        &self,
        author: Option<&AuthorKind>,
        composition: &Composition,
        before: &BTreeSet<Uuid>,
    ) -> Result<Vec<Text>> {
        let Some(AuthorKind::Principal(principal)) = author else {
            // The site may embed anything; no author was refused above.
            return Ok(Vec::new());
        };
        embed_problems(&self.entities, &self.access, principal, composition, before).await
    }
}

/// The pieces of `composition` that `old` does not have so. (One stored before stays, whatever
/// became of the plugin.)
fn new_pieces(
    composition: &Composition,
    old: &[Composition],
) -> Vec<crate::plugin_public::pieces::Placed> {
    let known: Vec<&Part> = old
        .iter()
        .flat_map(|composition| composition.walk())
        .map(|(part, _)| part)
        .collect();
    composition
        .walk()
        .into_iter()
        .filter_map(|(part, _)| {
            let Part::Piece {
                plugin,
                name,
                settings,
                ..
            } = part
            else {
                return None;
            };
            // What of the page's own stands inside it is no matter of the plugin's.
            let stored = |old: &&Part| {
                matches!(old, Part::Piece { plugin: p, name: n, settings: s, .. }
                    if p == plugin && n == name && s == settings)
            };
            (!known.iter().any(stored)).then(|| crate::plugin_public::pieces::Placed {
                plugin: plugin.clone(),
                name: name.clone(),
                settings: settings.clone(),
            })
        })
        .collect()
}

/// Those of `placed` that their plugin does not offer, or not with these settings.
async fn piece_problems(
    ctx: &AppContext,
    placed: &[crate::plugin_public::pieces::Placed],
) -> Result<Vec<Text>> {
    let mut problems = Vec::new();
    for placed in placed {
        let found = crate::plugin_public::pieces::problems(ctx, placed).await?;
        if !found.is_empty() {
            problems.push(
                msg!(
                    "kernel-composition-piece",
                    plugin = placed.plugin.as_str(),
                    name = placed.name.as_str()
                )
                .into(),
            );
        }
    }
    Ok(problems)
}

/// Items `composition` embeds, other than those of `before`, that `principal` may not view (each
/// reported as missing).
async fn embed_problems(
    entities: &EntityService,
    access: &EntityAccess,
    principal: &Principal,
    composition: &Composition,
    before: &BTreeSet<Uuid>,
) -> Result<Vec<Text>> {
    let added: Vec<(&Identifier, Uuid)> = composition
        .embeds()
        .into_iter()
        .filter(|(_, id)| !before.contains(id))
        .collect();
    if added.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = added.iter().map(|(_, id)| *id).collect();
    let stored = entities.get_many_raw(&ids).await?;
    let mut problems = Vec::new();
    for (entity_type, id) in added {
        // A missing item (or one of another type) is the pipeline's own reference error.
        let Some(raw) = stored.iter().find(|raw| raw.id == id) else {
            continue;
        };
        if &raw.entity_type != entity_type {
            continue;
        }
        if !access
            .allows(principal, Operation::View, &Target::entity(raw))
            .await?
        {
            let problem = missing_item(entity_type);
            if !problems.contains(&problem) {
                problems.push(problem);
            }
        }
    }
    Ok(problems)
}

/// Everything wrong with `value`, a composition with a design that stands in no field yet, as
/// `principal` would be told of it on saving a page with it: its shape, looks and links, its
/// pieces, and embedded items they may not view. What only the field can say (its kinds, its text
/// format) is said when a page is saved with it.
pub(crate) async fn problems_alone(
    ctx: &AppContext,
    principal: &Principal,
    value: &Value,
) -> Result<Vec<Text>> {
    let settings = match CompositionSettings::parse(&json!({ "design": true })) {
        Ok(settings) => settings,
        Err(problems) => return Ok(problems),
    };
    let rules = corlith_composition::check::DesignedRules::all();
    let composition = match corlith_composition::check::check(value, &settings, rules) {
        Ok(composition) => composition,
        Err(problems) => return Ok(problems),
    };
    let mut problems = crate::design::check_change(
        Some(principal),
        None,
        Some(value),
        crate::design::Translated::default(),
    );
    problems.extend(piece_problems(ctx, &new_pieces(&composition, &[])).await?);
    let none = BTreeSet::new();
    problems.extend(
        embed_problems(
            &ctx.entities,
            &ctx.entity_access,
            principal,
            &composition,
            &none,
        )
        .await?,
    );
    Ok(problems)
}

/// `fields` (of `subtype`) with the embeds of every composition (every item of a list
/// included) cut down to the items in `shown` (those a page's render tree shows: the viewer
/// may view them).
pub fn keep_embeds(subtype: &Subtype, shown: &BTreeSet<Uuid>, fields: &mut Map<String, Value>) {
    let keep = |item: &mut Value| {
        let Some(mut composition) = Composition::from_value(item) else {
            return;
        };
        if composition
            .embeds()
            .iter()
            .all(|(_, id)| shown.contains(id))
        {
            return;
        }
        composition.retain_embeds(&|id| shown.contains(&id));
        *item = serde_json::to_value(&composition).unwrap_or(Value::Null);
    };
    for field in composition_fields(subtype) {
        let name = field.name.as_str();
        match fields.get_mut(name) {
            Some(Value::Array(items)) => {
                items.iter_mut().for_each(keep);
                items.retain(|item| !item.is_null());
                if items.is_empty() {
                    fields.remove(name);
                }
            }
            Some(value) => {
                keep(value);
                if value.is_null() {
                    fields.remove(name);
                }
            }
            None => {}
        }
    }
}

/// `fields` (of `subtype`) with the embeds of every composition cut down to the items
/// `principal` may view (decided as an item's own page decides).
pub async fn viewable_embeds(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    fields: &mut Map<String, Value>,
) -> Result<()> {
    let mut wanted: BTreeMap<String, BTreeSet<Uuid>> = BTreeMap::new();
    for field in composition_fields(subtype) {
        let Some(value) = fields.get(field.name.as_str()) else {
            continue;
        };
        for composition in compositions(value) {
            for (entity_type, id) in composition.embeds() {
                wanted
                    .entry(entity_type.to_string())
                    .or_default()
                    .insert(id);
            }
        }
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let viewable: BTreeSet<Uuid> = crate::display::viewable_titles(ctx, principal, wanted)
        .await?
        .into_keys()
        .collect();
    keep_embeds(subtype, &viewable, fields);
    Ok(())
}

/// What the composer needs for each `composition` field of `subtype` (`composition` prop of
/// the content form): the kinds the field offers (name, label, container, inline, settings),
/// the text format, whether `principal` may write in it, and the marks and links runs may
/// carry under it.
pub async fn form_props(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
) -> Result<Value> {
    let mut out = Map::new();
    let pieces = crate::plugin_public::pieces::choices(ctx).await?;
    let no_pieces = pieces.as_array().is_none_or(Vec::is_empty);
    for field in composition_fields(subtype) {
        let Ok(settings) = CompositionSettings::parse(&field.settings) else {
            continue;
        };
        let kinds: Vec<Value> = PartKinds
            .all()
            .iter()
            .filter(|kind| settings.kind(kind.name).is_some())
            .filter(|kind| kind.name != PIECE_KIND || !no_pieces)
            .map(|kind| {
                if kind.name == PIECE_KIND {
                    // The pieces to choose from, in the place of settings: it has none.
                    return json!({
                        "name": kind.name,
                        "label": kind.label,
                        "container": false,
                        "inline": false,
                        "settings": { "pieces": pieces },
                    });
                }
                json!({
                    "name": kind.name,
                    "label": kind.label,
                    "container": kind.container,
                    "inline": kind.inline,
                    "settings": field
                        .settings
                        .get("kinds")
                        .and_then(|kinds| kinds.get(kind.name))
                        .cloned()
                        .unwrap_or(Value::Null),
                })
            })
            .collect();
        let (permitted, rules) = match ctx.text.format(settings.format.as_str()).await {
            Ok(format) => (
                principal.can(&format.permission_name()),
                inline_rules(&format.format().policy),
            ),
            Err(Error::NotFound(_)) => (
                false,
                InlineRules {
                    strong: false,
                    emphasis: false,
                    code: false,
                    schemes: BTreeSet::new(),
                    relative: false,
                },
            ),
            Err(error) => return Err(error),
        };
        out.insert(
            field.name.to_string(),
            json!({
                "kinds": kinds,
                "format": settings.format,
                "permitted": permitted,
                "design": settings.design && !field.cardinality.is_multiple(),
                "marks": {
                    "strong": rules.strong,
                    "emphasis": rules.emphasis,
                    "code": rules.code,
                },
                "links": {
                    "schemes": rules.schemes,
                    "relative": rules.relative,
                },
                "max_parts": settings.max_parts,
                "max_depth": settings.max_depth,
            }),
        );
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn designed_text_follows_the_formats_markup() {
        let rich = designed_rules(&Policy::rich());
        assert_eq!(rich, DesignedRules::all(), "rich allows all of it");
        for policy in [Policy::plain(), Policy::basic()] {
            let ordinary = DesignedRules::from(&inline_rules(&policy));
            let rules = DesignedRules {
                // Both keep links to the site's own pages, so to a place on this one.
                anchors: false,
                ..designed_rules(&policy)
            };
            assert_eq!(rules, ordinary, "nothing else");
        }
        let mut plainer = Policy::rich();
        plainer.elements.remove("span");
        assert!(!designed_rules(&plainer).colours);
        plainer.elements.remove("a");
        let rules = designed_rules(&plainer);
        assert!(!rules.phone && !rules.anchors);
    }

    #[test]
    fn inline_rules_follow_the_formats_markup() {
        let basic = inline_rules(&Policy::basic());
        assert!(basic.strong && basic.emphasis && basic.code && basic.relative);
        assert_eq!(
            basic.schemes,
            BTreeSet::from(["http".into(), "https".into(), "mailto".into()])
        );
        let mut narrow = Policy::basic();
        narrow.elements.remove("strong");
        narrow.elements.remove("a");
        let rules = inline_rules(&narrow);
        assert!(!rules.strong && rules.emphasis);
        assert!(rules.schemes.is_empty() && !rules.relative);
        let mut no_relative = Policy::basic();
        no_relative.links.allow_relative = false;
        no_relative.url_schemes.remove("mailto");
        let rules = inline_rules(&no_relative);
        assert!(!rules.relative && !rules.schemes.contains("mailto"));
    }
}
