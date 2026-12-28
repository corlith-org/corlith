//! Presentations and entry forms, wired from `corlith-display`.
//!
//! * **Configuration.** `presentation.<type>.<subtype>.<name>` and
//!   `entry_form.<type>.<subtype>.<name>` documents, owned by `structure.administer` like the
//!   subtypes they describe: exported and imported (each document checked alone by its schema,
//!   and against the subtype it names — from the same import or the stored ones — by
//!   [`check_import`]), validated at start ([`DisplayService::start`]: a document that does
//!   not parse stops the start; one that names a presenter, input or image rendition that is gone,
//!   or no longer fits its subtype, is logged and applied as far as it still fits, the defaults
//!   standing in), and changed only through the
//!   authority gate ([`save_presentation`], [`save_entry_form`], [`reset_document`]), audited
//!   `display.presentation.update` / `display.entry_form.update` / `display.*.reset`. A
//!   change moves the decision epoch (every gate change does), so no cached page outlives it.
//!   Renaming or deleting a subtype moves or deletes its documents in the same transaction.
//! * **Field access** ([`DisplayService::visible_fields`]): the `view_fields` entity hooks
//!   (`entity.view_fields`, `entity.<type>.view_fields`, `entity.<type>.<subtype>.view_fields`),
//!   *collect*, hide wins: every handler is asked, a reply `{"hidden": [field…]}` hides those
//!   fields, and a failing handler or a malformed reply hides every field. **Field access is
//!   a confidentiality boundary** ([`visible_fields`], one function every reader and writer
//!   goes through): a hidden field is in nothing a response is built from (render tree, the
//!   entity's fields, rendered text, files, the web API's items, expansions and revisions),
//!   is not offered by an entry form (so it can be neither read back nor overwritten through
//!   one), and no listing of a subtype with field access handlers selects, sorts or counts on
//!   its fields ([`field_access_hooked`]). **Hiding a field in a presentation is not access
//!   control**: it decides what a page shows, and pages send only the fields their tree
//!   shows, but the field stays readable wherever field access lets the viewer read it (the
//!   web API, other presentations).
//! * **Rendering** ([`DisplayService::render`]): the render tree of an item in a presentation,
//!   built from the visible fields only, reference titles filled only for items the viewer may
//!   view (the others removed), then the `present` hooks (*alter*): a reply may reorder, hide
//!   and annotate within the bounds `corlith_display::replies` checks; a refused reply or a
//!   failing handler leaves the tree with no fields (fail closed, logged). Formatted text stays
//!   a reference ([`markup`] renders it after the page cache, through the text formats).
//! * **Entry forms** ([`DisplayService::offer`]): the components a form offers, then the
//!   `prepare_form` hooks (*alter*, only tightening); a refused reply or a failing handler
//!   refuses the form and its save. [`apply_offer`] holds a save to the offer: fields not
//!   offered keep their stored values (a new item: none), and fields the form requires must
//!   have one — on top of the field definitions' own validation, which nothing here loosens.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use corlith_auth::Principal;
use corlith_cache::{CacheBin, Computed, Tag};
use corlith_core::{Error, HookBus, Identifier, Result, Text, ValidationErrors, msg};
use corlith_display::build::build;
use corlith_display::document::{ENTRY_FORM_PREFIX, PRESENTATION_PREFIX, parse_name};
use corlith_display::replies::{FormOffer, apply_form, apply_present, present_items};
use corlith_display::tree::{Node, RenderTree};
use corlith_display::{EntryForm, Presentation, Registry, SettingsContext};
use corlith_entity::{
    ConfigSchema, ConfigStore, Entity, EntityQuery, EntityService, FormattedText, Restriction,
    Subtype, SubtypeStore,
};
use corlith_text::SafeHtml;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::access::query_context;
use crate::context::AppContext;
use crate::governance::{Actor, STRUCTURE_ADMINISTER, Target as AuditTarget};
use crate::module::Module;
use crate::renditions::SiteRenditions;

/// The module's name (reserved).
pub const DISPLAY_MODULE: &str = "display";
/// Entity event: which fields a viewer may see (collect, hide wins).
pub const VIEW_FIELDS_EVENT: &str = "view_fields";
/// Entity event: the render tree of an item about to be shown (alter, within bounds).
pub const PRESENT_EVENT: &str = "present";
/// Entity event: the components of an entry form about to be offered (alter, tighten only).
pub const PREPARE_FORM_EVENT: &str = "prepare_form";
/// Audit actions.
pub const PRESENTATION_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::PRESENTATION_UPDATE;
pub const ENTRY_FORM_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::ENTRY_FORM_UPDATE;
pub const PRESENTATION_RESET: crate::governance::AuditAction =
    crate::governance::actions::PRESENTATION_RESET;
pub const ENTRY_FORM_RESET: crate::governance::AuditAction =
    crate::governance::actions::ENTRY_FORM_RESET;
/// Most referenced items whose titles one render tree resolves (beyond: not shown).
pub const MAX_REFERENCES: usize = 100;
/// Most presentations and entry forms per subtype.
pub const MAX_DOCUMENTS_PER_SUBTYPE: usize = 20;

/// The scoped names of an entity `event` for `entity_type`/`subtype`, broad to narrow.
pub fn scoped(event: &str, entity_type: &Identifier, subtype: &Identifier) -> [String; 3] {
    [
        format!("entity.{event}"),
        format!("entity.{entity_type}.{event}"),
        format!("entity.{entity_type}.{subtype}.{event}"),
    ]
}

/// The display module: nothing to install; its service is built by the application.
#[derive(Debug, Clone, Copy, Default)]
pub struct DisplayModule;

#[async_trait]
impl Module for DisplayModule {
    fn name(&self) -> &'static str {
        DISPLAY_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM]
    }
}

/// Which kind of document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Presentation,
    EntryForm,
}

impl Kind {
    fn prefix(self) -> &'static str {
        match self {
            Self::Presentation => PRESENTATION_PREFIX,
            Self::EntryForm => ENTRY_FORM_PREFIX,
        }
    }

    /// The names that always exist.
    fn built_in(self) -> &'static [&'static str] {
        match self {
            Self::Presentation => &[corlith_display::FULL, corlith_display::SUMMARY],
            Self::EntryForm => &[corlith_display::DEFAULT_FORM],
        }
    }
}

/// Presentations and entry forms of one application (cheap to clone).
#[derive(Debug, Clone)]
pub struct DisplayService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    registry: Arc<Registry>,
    renditions: Arc<SiteRenditions>,
    config: ConfigStore,
    subtypes: SubtypeStore,
    hooks: Arc<HookBus>,
    /// The originals a translation's field access is decided on as well.
    entities: EntityService,
    bin: CacheBin,
    /// The overlays translating labels and help texts into the request's language.
    translations: crate::language::configuration::ConfigTranslations,
}

/// What [`DisplayService::new`] needs.
pub(crate) struct DisplayWiring {
    pub config: ConfigStore,
    pub subtypes: SubtypeStore,
    pub entities: EntityService,
    pub hooks: Arc<HookBus>,
    pub bin: CacheBin,
    /// The image renditions in force.
    pub renditions: Arc<SiteRenditions>,
}

/// The configuration schema of both document kinds: the document alone (parse, presenters,
/// inputs and their settings, labels), named like its content.
#[derive(Debug)]
struct DisplaySchema {
    kind: Kind,
    registry: Arc<Registry>,
}

impl ConfigSchema for DisplaySchema {
    fn prefix(&self) -> &str {
        self.kind.prefix()
    }

    /// A subtype's presentations and entry forms: named after the subtype, which they also
    /// hold; they move with it.
    fn rename_subtype(
        &self,
        name: &str,
        data: &Value,
        rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        let prefix = format!(
            "{}{}.{}.",
            self.kind.prefix(),
            rename.entity_type,
            rename.from
        );
        let own = name.strip_prefix(&prefix)?;
        let mut data = data.clone();
        if let Value::Object(map) = &mut data {
            map.insert("subtype".to_owned(), Value::String(rename.to.to_string()));
        }
        Some((
            format!(
                "{}{}.{}.{own}",
                self.kind.prefix(),
                rename.entity_type,
                rename.to
            ),
            data,
        ))
    }

    /// The document's label, its sections' labels (keyed by section name) and, in an entry
    /// form, each component's help text (keyed by field name).
    fn translatable(&self, _name: &str, data: &Value) -> Vec<corlith_entity::TranslatableText> {
        use corlith_display::document::{MAX_HELP_CHARS, MAX_LABEL_CHARS};
        use corlith_entity::config_translation::pointer;
        let mut members = corlith_entity::Members::new(data);
        members.line("label", pointer(&["label"]), MAX_LABEL_CHARS);
        for (index, name) in members.named("/sections", "name") {
            members.line(
                format!("sections.{name}.label"),
                pointer(&["sections", &index.to_string(), "label"]),
                MAX_LABEL_CHARS,
            );
        }
        if self.kind == Kind::EntryForm {
            for (index, field) in members.named("/components", "field") {
                members.lines(
                    format!("components.{field}.help"),
                    pointer(&["components", &index.to_string(), "help"]),
                    MAX_HELP_CHARS,
                );
            }
        }
        members.finish()
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        // Whether a rendition a document names exists is judged against what the store will
        // hold (`check_import`), which may bring the rendition with it.
        let context = SettingsContext {
            image_renditions: named_in(data),
        };
        match parse_document(self.kind, name, data) {
            Ok(Document::Presentation(doc)) => {
                errors = doc.problems(&self.registry, &context);
            }
            Ok(Document::EntryForm(doc)) => {
                errors = doc.problems(&self.registry, &context);
            }
            Err(problem) => {
                errors.add("", problem);
            }
        }
        errors
    }
}

/// Every text a component's settings hold: what of them a document can name as a rendition.
fn named_in(data: &Value) -> BTreeSet<String> {
    data["components"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|component| component["settings"].as_object())
        .flat_map(|settings| settings.values())
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

/// A parsed document of either kind.
#[derive(Debug, Clone, PartialEq)]
pub enum Document {
    Presentation(Presentation),
    EntryForm(EntryForm),
}

/// Document `name` of `kind` from `data`: unknown keys refused, and named like its content.
pub fn parse_document(kind: Kind, name: &str, data: &Value) -> std::result::Result<Document, Text> {
    let (document, own_name) = match kind {
        Kind::Presentation => {
            let doc: Presentation = serde_json::from_value(data.clone()).map_err(|error| {
                Text::from(msg!(
                    "kernel-display-not-presentation",
                    error = error.to_string()
                ))
            })?;
            let own = doc.document_name();
            (Document::Presentation(doc), own)
        }
        Kind::EntryForm => {
            let doc: EntryForm = serde_json::from_value(data.clone()).map_err(|error| {
                Text::from(msg!(
                    "kernel-display-not-entry-form",
                    error = error.to_string()
                ))
            })?;
            let own = doc.document_name();
            (Document::EntryForm(doc), own)
        }
    };
    if own_name != name {
        return Err(msg!("kernel-named-so", name = own_name).into());
    }
    Ok(document)
}

/// The kind of document `name`, if it is one.
pub fn kind_of(name: &str) -> Option<Kind> {
    if name.starts_with(PRESENTATION_PREFIX) {
        Some(Kind::Presentation)
    } else if name.starts_with(ENTRY_FORM_PREFIX) {
        Some(Kind::EntryForm)
    } else {
        None
    }
}

impl DisplayService {
    pub(crate) fn new(wiring: DisplayWiring) -> Self {
        let registry = Arc::new(Registry::new());
        for kind in [Kind::Presentation, Kind::EntryForm] {
            wiring.config.register_schema(Arc::new(DisplaySchema {
                kind,
                registry: Arc::clone(&registry),
            }));
        }
        Self {
            inner: Arc::new(Inner {
                registry,
                renditions: wiring.renditions,
                translations: crate::language::configuration::ConfigTranslations::new(
                    wiring.config.clone(),
                    wiring.bin.clone(),
                ),
                config: wiring.config,
                subtypes: wiring.subtypes,
                hooks: wiring.hooks,
                entities: wiring.entities,
                bin: wiring.bin,
            }),
        }
    }

    /// The presenters and inputs.
    pub fn registry(&self) -> &Arc<Registry> {
        &self.inner.registry
    }

    /// What settings may name (the image renditions), as last read.
    pub fn settings_context(&self) -> SettingsContext {
        self.inner.renditions.settings_context()
    }

    /// Check every stored document at start: one that does not parse stops the start; one
    /// that is no longer valid on its own (a presenter, input or rendition that is gone) or no
    /// longer fits its subtype is logged, and rendering falls back to the defaults for it.
    pub(crate) async fn start(&self) -> Result<()> {
        self.inner.renditions.current().await?;
        let context = self.settings_context();
        for kind in [Kind::Presentation, Kind::EntryForm] {
            for (name, data) in self.inner.config.list(kind.prefix()).await? {
                let document = parse_document(kind, &name, &data).map_err(|problem| {
                    Error::config(format!("{name} {problem}; the site does not start"))
                })?;
                let (alone, subtype) = match &document {
                    Document::Presentation(doc) => (
                        doc.problems(&self.inner.registry, &context),
                        (doc.entity_type.clone(), doc.subtype.clone()),
                    ),
                    Document::EntryForm(doc) => (
                        doc.problems(&self.inner.registry, &context),
                        (doc.entity_type.clone(), doc.subtype.clone()),
                    ),
                };
                if !alone.is_empty() {
                    // A presenter, input or image rendition that is gone (a module uninstalled, a
                    // rendition removed from `[media] renditions`): rendering falls back to the
                    // defaults, so the site starts (eleventh review B13).
                    tracing::warn!(document = %name, problems = %alone, "a display document names something that no longer exists; the defaults are used for it");
                    continue;
                }
                match self.inner.subtypes.get(&subtype.0, &subtype.1).await {
                    Ok(stored) => {
                        let fits = match &document {
                            Document::Presentation(doc) => {
                                doc.problems_against(&stored, &self.inner.registry, &context)
                            }
                            Document::EntryForm(doc) => {
                                doc.problems_against(&stored, &self.inner.registry, &context)
                            }
                        };
                        if !fits.is_empty() {
                            tracing::warn!(document = %name, problems = %fits, "a display document no longer fits its content type; applied as far as it fits");
                        }
                    }
                    Err(Error::NotFound(_)) => {
                        tracing::warn!(document = %name, "a display document names a content type that does not exist; ignored");
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    /// A stored document through the cache (tagged with the document and the authority tag,
    /// which every gate change — display changes and imports included — moves).
    async fn stored(&self, name: &str) -> Result<Option<Value>> {
        let read = || async { self.inner.config.get(name).await };
        let tags =
            || -> Result<Vec<Tag>> { Ok(vec![Tag::config(name)?, crate::pages::authority_tag()?]) };
        let cached = self
            .inner
            .bin
            .get_or_compute_json(&format!("display:{name}"), || async {
                Ok(Computed::value(read().await?, tags()?))
            })
            .await;
        match cached {
            Ok(Some(found)) => Ok(found),
            Ok(None) => read().await,
            Err(error) => {
                tracing::warn!(%error, "the cache failed; reading a display document directly");
                read().await
            }
        }
    }

    /// Presentation `name` of `subtype`: the stored one, else the built-in for `full` and
    /// `summary`. A stored document that no longer parses is logged and replaced by the
    /// built-in (`full`'s for another name). Not found for an unknown custom name.
    pub async fn presentation(&self, subtype: &Subtype, name: &str) -> Result<Presentation> {
        let name = Identifier::new(name).map_err(|_| Error::not_found("presentation"))?;
        let document = Presentation::document(
            subtype.entity_type.as_str(),
            subtype.name.as_str(),
            name.as_str(),
        );
        match self.stored(&document).await? {
            Some(data) => match parse_document(Kind::Presentation, &document, &data) {
                Ok(Document::Presentation(doc)) => return Ok(doc),
                _ => {
                    tracing::error!(%document, "a stored presentation is malformed; the built-in one is used");
                }
            },
            None if !Kind::Presentation.built_in().contains(&name.as_str()) => {
                return Err(Error::not_found("presentation"));
            }
            None => {}
        }
        Ok(Presentation::default_for(
            subtype,
            &name,
            &self.inner.registry,
        ))
    }

    /// Entry form `name` of `subtype`: the stored one, else the built-in `default`.
    pub async fn entry_form(&self, subtype: &Subtype, name: &str) -> Result<EntryForm> {
        let name = Identifier::new(name).map_err(|_| Error::not_found("entry form"))?;
        let document = EntryForm::document(
            subtype.entity_type.as_str(),
            subtype.name.as_str(),
            name.as_str(),
        );
        match self.stored(&document).await? {
            Some(data) => match parse_document(Kind::EntryForm, &document, &data) {
                Ok(Document::EntryForm(doc)) => return Ok(doc),
                _ => {
                    tracing::error!(%document, "a stored entry form is malformed; the built-in one is used");
                }
            },
            None if !Kind::EntryForm.built_in().contains(&name.as_str()) => {
                return Err(Error::not_found("entry form"));
            }
            None => {}
        }
        Ok(EntryForm::default_for(subtype, &name))
    }

    /// The names of `subtype`'s documents of `kind`: the built-in ones first, then those
    /// stored, each with whether it is stored (customised).
    pub async fn names(&self, kind: Kind, subtype: &Subtype) -> Result<Vec<(String, bool)>> {
        let prefix = format!("{}{}.{}.", kind.prefix(), subtype.entity_type, subtype.name);
        let stored: BTreeSet<String> = self
            .inner
            .config
            .list(&prefix)
            .await?
            .into_keys()
            .filter_map(|key| key.strip_prefix(&prefix).map(str::to_owned))
            .collect();
        let mut names: Vec<(String, bool)> = kind
            .built_in()
            .iter()
            .map(|name| ((*name).to_owned(), stored.contains(*name)))
            .collect();
        names.extend(
            stored
                .iter()
                .filter(|name| !kind.built_in().contains(&name.as_str()))
                .map(|name| (name.clone(), true)),
        );
        Ok(names)
    }

    // -- field access ---------------------------------------------------------------------

    /// The fields of `entity` (as stored) that `principal` may see, after the `view_fields`
    /// hooks (hide wins; a failure hides everything): **the one decision of field access**
    /// (see [`visible_fields`]).
    pub async fn visible_fields(
        &self,
        principal: &Principal,
        entity: &Entity,
        subtype: &Subtype,
    ) -> Result<BTreeSet<String>> {
        visible_fields(
            &self.inner.hooks,
            &self.inner.entities,
            principal,
            entity,
            subtype,
        )
        .await
    }

    /// `entity` with only the fields `principal` may see (decided on `stored`, the item as
    /// stored; `entity` may be the `load`-hooked copy of it).
    pub async fn restrict(
        &self,
        principal: &Principal,
        entity: &Entity,
        stored: &Entity,
        subtype: &Subtype,
    ) -> Result<Entity> {
        let visible = self.visible_fields(principal, stored, subtype).await?;
        let mut shown = entity.clone();
        shown.fields.retain(|field, _| visible.contains(field));
        Ok(shown)
    }

    /// Whether field access handlers may hide fields of `subtype` from someone (a closed bus
    /// counts as yes). While they may, no listing selects, sorts or counts on its fields: which
    /// items match would reveal hidden values (eleventh review B3).
    pub fn field_access_hooked(&self, subtype: &Subtype) -> bool {
        field_access_hooked(&self.inner.hooks, subtype)
    }

    // -- rendering ------------------------------------------------------------------------
}

/// Whether `view_fields` handlers are subscribed for `subtype` (a closed bus counts as yes).
pub fn field_access_hooked(hooks: &HookBus, subtype: &Subtype) -> bool {
    let names = scoped(VIEW_FIELDS_EVENT, &subtype.entity_type, &subtype.name);
    !matches!(hooks.idle(names.iter().map(String::as_str)), Ok(true))
}

/// **Field access** — a confidentiality boundary, unlike hiding a field in a presentation
/// (which only decides what a page shows): the fields of `entity` (as stored; for a new item,
/// an unsaved one) that `principal` may see, after the `view_fields` hooks (collect, hide
/// wins; a failing handler or a malformed reply hides every field). Every reader and writer
/// goes through it: pages and their props, files and signed URLs (built from the visible
/// fields only), access to a private file through a reference (only through a field the
/// viewer may see), the web API (items, `expand`, revisions), edit forms (a field the
/// principal cannot see is neither offered nor shown, nor given to `prepare_form` handlers,
/// and keeps its stored value on save), reverts (a hidden field keeps its current value),
/// working copies and their previews, and
/// listings (no selection, sort or count on the fields of a subtype with handlers:
/// [`field_access_hooked`]).
///
/// **A translation's fields are decided on its original as well** (fourteenth review E1): a
/// field is visible on a translation only when it is visible on the translation *and* on its
/// original (as stored), hide wins — a translation has its own id and none of the shared
/// values a module may key on, so a field hidden on the item is hidden in every language,
/// per-language fields included. The hooks of a translation (or of an unsaved one) receive
/// its `original` beside `entity`; a translation whose original is gone shows no field.
pub async fn visible_fields(
    hooks: &HookBus,
    entities: &EntityService,
    principal: &Principal,
    entity: &Entity,
    subtype: &Subtype,
) -> Result<BTreeSet<String>> {
    let all: BTreeSet<String> = subtype.fields.iter().map(|f| f.name.to_string()).collect();
    let names = scoped(VIEW_FIELDS_EVENT, &entity.entity_type, &entity.subtype);
    // A closed bus is no answer (forty-fourth review AK1, AK2): an error, never "every field"
    // nor an ordinary "none".
    if hooks.idle(names.iter().map(String::as_str))? {
        return Ok(all);
    }
    let Some(original_id) = entity.translation_of else {
        return hooked_fields(hooks, &names, principal, entity, None, &all).await;
    };
    let original = match entities.get_raw(original_id).await {
        Ok(original) => original,
        Err(Error::NotFound(_)) => return Ok(BTreeSet::new()),
        Err(error) => return Err(error),
    };
    let on_original = hooked_fields(hooks, &names, principal, &original, None, &all).await?;
    let on_version = hooked_fields(hooks, &names, principal, entity, Some(&original), &all).await?;
    Ok(on_original.intersection(&on_version).cloned().collect())
}

/// The fields of `all` the `view_fields` handlers of `names` leave visible on `entity`
/// (`original`: the item a translation is a version of).
async fn hooked_fields(
    hooks: &HookBus,
    names: &[String],
    principal: &Principal,
    entity: &Entity,
    original: Option<&Entity>,
    all: &BTreeSet<String>,
) -> Result<BTreeSet<String>> {
    let payload = json!({
        "entity_type": entity.entity_type,
        "subtype": entity.subtype,
        "id": entity.id,
        "entity": entity,
        "original": original,
        "fields": all,
        "context": query_context(principal, &entity.entity_type),
        "principal_class": crate::access::principal_class(principal),
    });
    let mut hidden = BTreeSet::new();
    for name in names {
        for outcome in hooks.dispatch_checked(name, &payload).await? {
            let Ok(reply) = outcome.result else {
                tracing::warn!(hook = %name, "a field access handler failed; every field is hidden");
                return Ok(BTreeSet::new());
            };
            match reply.get("hidden") {
                None | Some(Value::Null) => {}
                Some(Value::Array(list)) => {
                    for field in list {
                        match field.as_str() {
                            Some(field) => {
                                hidden.insert(field.to_owned());
                            }
                            None => {
                                tracing::warn!(hook = %name, "a field access reply is malformed; every field is hidden");
                                return Ok(BTreeSet::new());
                            }
                        }
                    }
                }
                Some(_) => {
                    tracing::warn!(hook = %name, "a field access reply is malformed; every field is hidden");
                    return Ok(BTreeSet::new());
                }
            }
        }
    }
    Ok(all.difference(&hidden).cloned().collect())
}

impl DisplayService {
    /// The render tree of `entity` (as `load` handlers left it) for `principal` in
    /// presentation `name`, built only from `visible` fields (see the module documentation).
    pub async fn render(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        entity: &Entity,
        subtype: &Subtype,
        name: &str,
        visible: &BTreeSet<String>,
    ) -> Result<RenderTree> {
        let presentation = self.presentation(subtype, name).await?;
        let presentation = self
            .inner
            .translations
            .shown(&presentation.document_name(), presentation)
            .await;
        self.render_presentation(ctx, principal, entity, subtype, &presentation, visible)
            .await
    }

    /// [`render`](Self::render), with the designs of the item's compositions (`entity` holds the
    /// values [`crate::design::render::prepare`] cleaned).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn render_designed(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        entity: &Entity,
        subtype: &Subtype,
        name: &str,
        visible: &BTreeSet<String>,
        drawn: &crate::design::render::Drawn,
    ) -> Result<RenderTree> {
        let presentation = self.presentation(subtype, name).await?;
        let presentation = self
            .inner
            .translations
            .shown(&presentation.document_name(), presentation)
            .await;
        self.present_designed(
            ctx,
            principal,
            entity,
            subtype,
            &presentation,
            visible,
            drawn,
        )
        .await
    }

    /// `subtype` with its labels and descriptions in the task's language (configuration
    /// translation). For what is shown; never saved.
    pub async fn shown_subtype(&self, subtype: &Subtype) -> Subtype {
        let document = Subtype::config_name(&subtype.entity_type, &subtype.name);
        self.inner
            .translations
            .shown(&document, subtype.clone())
            .await
    }

    /// [`render`](Self::render) through `presentation` itself rather than a stored one (a
    /// listing's table of chosen fields): the same field access, reference resolution and
    /// `present` hooks.
    pub async fn render_presentation(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        entity: &Entity,
        subtype: &Subtype,
        presentation: &Presentation,
        visible: &BTreeSet<String>,
    ) -> Result<RenderTree> {
        let drawn = crate::design::render::Drawn::default();
        self.present_designed(
            ctx,
            principal,
            entity,
            subtype,
            presentation,
            visible,
            &drawn,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn present_designed(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        entity: &Entity,
        subtype: &Subtype,
        presentation: &Presentation,
        visible: &BTreeSet<String>,
        drawn: &crate::design::render::Drawn,
    ) -> Result<RenderTree> {
        // Field labels in the page's language.
        let subtype = &self.shown_subtype(subtype).await;
        let mut tree = build(
            presentation,
            subtype,
            &self.inner.registry,
            entity.id,
            &entity.fields,
            &|field| visible.contains(field),
        );
        drawn.put_into(&mut tree, subtype, presentation, &entity.fields);
        resolve_items(ctx, principal, &mut tree).await?;
        tree.prune_empty();
        self.present_hooks(entity, visible, &mut tree).await;
        Ok(tree)
    }

    /// The `present` rounds (broad to narrow), each reply checked against what was offered.
    async fn present_hooks(
        &self,
        entity: &Entity,
        visible: &BTreeSet<String>,
        tree: &mut RenderTree,
    ) {
        let names = scoped(PRESENT_EVENT, &entity.entity_type, &entity.subtype);
        match self.inner.hooks.idle(names.iter().map(String::as_str)) {
            Ok(true) => return,
            Ok(false) => {}
            Err(_) => {
                tree.items.clear();
                return;
            }
        }
        // The handlers see the fields the viewer may see, nothing else.
        let mut shown = entity.clone();
        shown.fields.retain(|field, _| visible.contains(field));
        // A preview renders unsaved values: the handlers are told so, and are given no
        // revision to file them under (twelfth review C10).
        let preview = is_preview();
        let mut shown = serde_json::to_value(&shown).map_err(Error::internal);
        if preview && let Ok(Value::Object(map)) = &mut shown {
            map.insert("revision_id".to_owned(), Value::Null);
        }
        let Ok(shown) = shown else {
            tree.items.clear();
            return;
        };
        for name in &names {
            let payload = json!({
                "entity_type": entity.entity_type,
                "subtype": entity.subtype,
                "id": entity.id,
                "presentation": tree.presentation,
                "entity": shown,
                "preview": preview,
                "items": present_items(&tree.items),
            });
            let outcome = match self.inner.hooks.try_filter(name, payload).await {
                Ok(reply) => apply_present(&tree.items, &reply),
                Err(error) => Err(error),
            };
            match outcome {
                Ok(items) => tree.items = items,
                Err(error) => {
                    tracing::warn!(hook = %name, %error, id = %entity.id, "a present handler failed or was refused; no fields are shown");
                    tree.items.clear();
                    return;
                }
            }
        }
        tree.prune_empty();
    }

    // -- entry forms ----------------------------------------------------------------------

    /// What entry form `name` of `subtype` offers `principal` for `entity` (as stored; `None`:
    /// a new item), after the `prepare_form` hooks. Only fields the principal may see are
    /// offered (field access, [`visible_fields`]; for a new item decided on an unsaved one
    /// they would own): a field they cannot see can neither be read through the form nor
    /// overwritten (eleventh review B5). Refused (an error) when a handler fails or its reply
    /// is refused: a form whose tightening could not be applied is not offered.
    pub async fn offer(
        &self,
        principal: &Principal,
        subtype: &Subtype,
        entity: Option<&Entity>,
        name: &str,
    ) -> Result<FormOffer> {
        let form = self.entry_form(subtype, name).await?;
        // Labels, help texts and section labels in the request's language: only what the form
        // shows (the values it accepts are decided on the stored documents).
        let form = self
            .inner
            .translations
            .shown(&form.document_name(), form)
            .await;
        let mut offer = FormOffer::new(
            form.effective(&self.shown_subtype(subtype).await, &self.inner.registry),
        );
        let unsaved;
        let decided_on = match entity {
            Some(entity) => entity,
            None => {
                unsaved = unsaved_item(subtype, principal);
                &unsaved
            }
        };
        let visible = self.visible_fields(principal, decided_on, subtype).await?;
        // A translation's form offers its per-language fields only: the shared ones are the
        // original's, and no translation holds them.
        let translation = decided_on.is_translation();
        offer.components.retain(|offered| {
            visible.contains(offered.component.field.as_str())
                && (!translation
                    || subtype
                        .field(offered.component.field.as_str())
                        .is_some_and(|field| field.per_language))
        });
        let names = scoped(PREPARE_FORM_EVENT, &subtype.entity_type, &subtype.name);
        if self.inner.hooks.idle(names.iter().map(String::as_str))? {
            return Ok(offer);
        }
        // The handlers see the fields the principal may see, nothing else (twelfth review C14).
        let shown = entity.map(|entity| {
            let mut shown = entity.clone();
            shown.fields.retain(|field, _| visible.contains(field));
            shown
        });
        for hook in &names {
            let payload = json!({
                "entity_type": subtype.entity_type,
                "subtype": subtype.name,
                "id": entity.map(|entity| entity.id),
                "form": form.name,
                "entity": shown,
                "principal_class": crate::access::principal_class(principal),
                "components": offer.items(),
            });
            let reply = self.inner.hooks.try_filter(hook, payload).await.map_err(|error| {
                tracing::warn!(%hook, %error, "a prepare_form handler failed; the form is refused");
                Error::plugin(Text::from(msg!("kernel-display-form-refused")).current())
            })?;
            offer = apply_form(&offer, &reply).map_err(|error| {
                tracing::warn!(%hook, %error, "a prepare_form reply was refused; the form is refused");
                Error::plugin(Text::from(msg!("kernel-display-form-changed")).current())
            })?;
        }
        Ok(offer)
    }
}

tokio::task_local! {
    static PREVIEW: ();
}

/// Run `work` — the rendering of an unsaved working copy (the live preview) — as a preview:
/// `present` handlers are told (`"preview": true`, no `revision_id`), and formatted text is
/// rendered without the shared render cache (twelfth review C8, C10).
pub async fn as_preview<F: std::future::Future>(work: F) -> F::Output {
    PREVIEW.scope((), work).await
}

/// Whether the current task renders a preview ([`as_preview`]).
pub fn is_preview() -> bool {
    PREVIEW.try_with(|()| ()).is_ok()
}

/// An item of `subtype` that `principal` is about to create (no id, no values): what field
/// access decides on for a new item.
pub fn unsaved_item(subtype: &Subtype, principal: &Principal) -> Entity {
    let now = chrono::Utc::now();
    Entity {
        id: Uuid::nil(),
        entity_type: subtype.entity_type.clone(),
        subtype: subtype.name.clone(),
        title: String::new(),
        status: false,
        owner_id: principal.user_id(),
        language: corlith_entity::EntityData::default().language,
        fields: Map::new(),
        revision_id: Uuid::nil(),
        created_at: now,
        updated_at: now,
        translation_of: None,
        stage: None,
        pending: None,
    }
}

/// The fields to save from a form submission held to `offer`: offered fields as submitted,
/// fields not offered as stored (`stored`; none for a new item: a value for a field the form
/// does not offer is not taken). A field the offer requires must have a value (`fields.<name>`
/// "is required"); the field definitions' own validation runs afterwards, unchanged.
pub fn apply_offer(
    offer: &FormOffer,
    mut submitted: Map<String, Value>,
    stored: Option<&Map<String, Value>>,
) -> Result<Map<String, Value>> {
    let offered = offer.fields();
    let mut errors = ValidationErrors::new();
    let mut out = Map::new();
    for name in &offered {
        let value = submitted.remove(name).unwrap_or(Value::Null);
        if offer.requires(name) && is_empty(&value) {
            errors.add(format!("fields.{name}"), msg!("display-required"));
        }
        out.insert(name.clone(), value);
    }
    if let Some(stored) = stored {
        for (name, value) in stored {
            if !offered.contains(name) {
                out.insert(name.clone(), value.clone());
            }
        }
    }
    errors.into_result()?;
    Ok(out)
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.iter().all(is_empty),
        Value::Object(map) => map
            .get("value")
            .and_then(Value::as_str)
            .is_some_and(|text| text.trim().is_empty()),
        _ => false,
    }
}

/// Fill the titles of the referenced items `principal` may view and remove the others (at
/// most [`MAX_REFERENCES`] per tree; more are not shown).
async fn resolve_items(
    ctx: &AppContext,
    principal: &Principal,
    tree: &mut RenderTree,
) -> Result<()> {
    let mut wanted: BTreeMap<String, BTreeSet<Uuid>> = BTreeMap::new();
    for node in tree.nodes() {
        if let Node::Item {
            entity_type, id, ..
        } = node
        {
            wanted.entry(entity_type.clone()).or_default().insert(*id);
        }
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let titles = viewable_titles(ctx, principal, wanted).await?;
    // At every level: an item embedded in a composition is filled or removed the same way.
    tree.retain_nodes(|node| match node {
        Node::Item { id, title, .. } => match titles.get(id) {
            Some(found) => {
                *title = found.clone();
                true
            }
            None => false,
        },
        _ => true,
    });
    Ok(())
}

/// The titles of the items of `wanted` (entity type → ids) that `principal` may view: the
/// restricted listing (what the viewer may list), then the full access decision on each (the
/// access hooks), as the item's own page would decide; at most [`MAX_REFERENCES`] items are
/// looked at, the rest count as not viewable. Unknown entity types have no viewable items.
pub(crate) async fn viewable_titles(
    ctx: &AppContext,
    principal: &Principal,
    wanted: BTreeMap<String, BTreeSet<Uuid>>,
) -> Result<BTreeMap<Uuid, String>> {
    let mut titles: BTreeMap<Uuid, String> = BTreeMap::new();
    let mut budget = MAX_REFERENCES;
    for (entity_type, ids) in wanted {
        let Ok(entity_type) = Identifier::new(entity_type) else {
            continue;
        };
        // A closed type has no viewable items. A second line: the query below answers nothing for
        // one either (`access::view_restriction`).
        if ctx.entity_types.get(entity_type.as_str()).is_none()
            || corlith_core::is_closed_entity_type(entity_type.as_str())
        {
            continue;
        }
        let ids: Vec<Uuid> = ids.into_iter().take(budget).collect();
        budget = budget.saturating_sub(ids.len());
        let limit = u32::try_from(ids.len()).unwrap_or(corlith_entity::MAX_LIMIT);
        let page = ctx
            .entity_access
            .query(
                principal,
                EntityQuery::new(entity_type)
                    .restrict(Restriction::Ids(ids))
                    .limit(limit.clamp(1, corlith_entity::MAX_LIMIT)),
            )
            .await?;
        let stored = ctx
            .entities
            .get_many_raw(&page.items.iter().map(|item| item.id).collect::<Vec<_>>())
            .await?;
        let viewable = ctx.entity_access.viewable_ids(principal, &stored).await?;
        for shown in &page.items {
            if viewable.contains(&shown.id) {
                titles.insert(shown.id, shown.title.clone());
            }
        }
        if budget == 0 {
            break;
        }
    }
    Ok(titles)
}

/// The rendered formatted text of `tree`'s markup nodes (key → `{"safe_html": …}`), from the
/// item's `fields` (the source, as the cached page holds it), through the text formats.
/// Called after the page cache: rendered markup is never part of a cached page.
pub async fn markup(
    ctx: &AppContext,
    tree: &RenderTree,
    fields: &Map<String, Value>,
) -> Result<Map<String, Value>> {
    let rendered = rendered(ctx, tree, fields).await;
    let json = |(key, html)| Ok((key, serde_json::to_value(html).map_err(Error::internal)?));
    rendered.into_iter().map(json).collect()
}

/// [`markup`] before it is sent.
pub(crate) async fn rendered(
    ctx: &AppContext,
    tree: &RenderTree,
    fields: &Map<String, Value>,
) -> BTreeMap<String, SafeHtml> {
    let mut out = BTreeMap::new();
    for node in tree.nodes() {
        let Node::Markup {
            key,
            field,
            index,
            summary,
        } = node
        else {
            continue;
        };
        if out.contains_key(key) {
            continue;
        }
        let value = match fields.get(field) {
            Some(Value::Array(items)) => items.get(*index),
            Some(value) if *index == 0 => Some(value),
            _ => None,
        };
        let Some(text) = value.and_then(FormattedText::from_value) else {
            continue;
        };
        let html = match summary {
            Some(chars) => ctx.text.summary(&text, *chars as usize).await,
            None => ctx.text.render(&text).await,
        };
        out.insert(key.clone(), html);
    }
    out
}

/// The item ids `tree` links to (for their addresses).
pub fn linked_items(tree: &RenderTree) -> Vec<(String, Uuid)> {
    tree.nodes()
        .filter_map(|node| match node {
            Node::Item {
                entity_type,
                id,
                link: true,
                ..
            } => Some((entity_type.clone(), *id)),
            _ => None,
        })
        .collect()
}

/// The addresses of `items` (entity type, id) that have pages (item id → link): content items
/// at their alias or `/content/<id>`, terms at theirs or `/term/<id>`. Items of other types
/// have no page and get no address (they are shown unlinked).
pub async fn item_urls(ctx: &AppContext, items: &[(String, Uuid)]) -> Result<Map<String, Value>> {
    let pick = |wanted: &str| -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = items
            .iter()
            .filter(|(entity_type, _)| entity_type == wanted)
            .map(|(_, id)| *id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    };
    let mut out = Map::new();
    for routed in ctx.paths.routed().iter() {
        let ids = pick(routed.entity_type);
        for (id, href) in crate::paths::addresses(ctx, routed.entity_type, &ids).await? {
            out.insert(id.hyphenated().to_string(), Value::String(href));
        }
    }
    Ok(out)
}

/// The file ids `tree` shows (its `media`).
pub fn shown_files(tree: &RenderTree) -> Vec<Uuid> {
    tree.nodes()
        .filter_map(|node| match node {
            Node::Image { file, .. } | Node::File { file } => Some(*file),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Changes, through the authority gate
// ---------------------------------------------------------------------------------------

/// Check `document` against `subtype` (errors keyed as the document's), then store it as
/// `actor` under the gate (`structure.administer`), audited `action` with before and after.
async fn write(
    ctx: &AppContext,
    actor: &Actor,
    name: String,
    value: Option<Value>,
    action: crate::governance::AuditAction,
) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, STRUCTURE_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = config.get(&name).await?;
    let mut summary = json!({ "before": before, "after": value });
    match &value {
        Some(value) => config.set(&name, value).await?,
        None => {
            summary =
                crate::language::configuration::recorded_with(&config, &name, summary).await?;
            config.delete(&name).await?;
        }
    }
    drop(config);
    lock.record(actor, action, AuditTarget::config(&name), summary)
        .await?;
    lock.release().await?;
    let tag = Tag::config(&name)?;
    if let Err(error) = ctx.cache.invalidate_tags(&[tag]).await {
        tracing::warn!(%error, "the cache invalidation after a display change failed; it stays pending");
    }
    Ok(())
}

/// How many documents of `kind` `subtype` may still get (custom names count).
async fn room(ctx: &AppContext, kind: Kind, subtype: &Subtype, name: &str) -> Result<()> {
    let names = ctx.display.names(kind, subtype).await?;
    if names.iter().any(|(existing, _)| existing == name) || names.len() < MAX_DOCUMENTS_PER_SUBTYPE
    {
        Ok(())
    } else {
        Err(Error::invalid(
            "name",
            msg!("kernel-display-too-many", max = MAX_DOCUMENTS_PER_SUBTYPE),
        ))
    }
}

/// Store `presentation` (for an existing subtype, checked against it) as `actor`
/// (`structure.administer`), audited [`PRESENTATION_UPDATE`].
pub async fn save_presentation(
    ctx: &AppContext,
    actor: &Actor,
    presentation: Presentation,
) -> Result<Presentation> {
    let subtype = ctx
        .subtypes
        .get(&presentation.entity_type, &presentation.subtype)
        .await?;
    ctx.media.renditions().await?;
    presentation
        .problems_against(
            &subtype,
            ctx.display.registry(),
            &ctx.display.settings_context(),
        )
        .into_result()?;
    room(
        ctx,
        Kind::Presentation,
        &subtype,
        presentation.name.as_str(),
    )
    .await?;
    let value = serde_json::to_value(&presentation).map_err(Error::internal)?;
    write(
        ctx,
        actor,
        presentation.document_name(),
        Some(value),
        PRESENTATION_UPDATE,
    )
    .await?;
    Ok(presentation)
}

/// Store `form` (checked against its subtype: no required field hidden) as `actor`, audited
/// [`ENTRY_FORM_UPDATE`].
pub async fn save_entry_form(
    ctx: &AppContext,
    actor: &Actor,
    form: EntryForm,
) -> Result<EntryForm> {
    let subtype = ctx.subtypes.get(&form.entity_type, &form.subtype).await?;
    ctx.media.renditions().await?;
    form.problems_against(
        &subtype,
        ctx.display.registry(),
        &ctx.display.settings_context(),
    )
    .into_result()?;
    room(ctx, Kind::EntryForm, &subtype, form.name.as_str()).await?;
    let value = serde_json::to_value(&form).map_err(Error::internal)?;
    write(
        ctx,
        actor,
        form.document_name(),
        Some(value),
        ENTRY_FORM_UPDATE,
    )
    .await?;
    Ok(form)
}

/// Delete a stored document (a built-in name goes back to its default; a custom one is
/// gone), audited `display.*.reset`.
pub async fn reset_document(
    ctx: &AppContext,
    actor: &Actor,
    kind: Kind,
    subtype: &Subtype,
    name: &str,
) -> Result<()> {
    let name = Identifier::new(name).map_err(|_| Error::not_found("document"))?;
    let document = match kind {
        Kind::Presentation => Presentation::document(
            subtype.entity_type.as_str(),
            subtype.name.as_str(),
            name.as_str(),
        ),
        Kind::EntryForm => EntryForm::document(
            subtype.entity_type.as_str(),
            subtype.name.as_str(),
            name.as_str(),
        ),
    };
    if ctx.config.get(&document).await?.is_none() {
        return Err(Error::not_found("document"));
    }
    let action = match kind {
        Kind::Presentation => PRESENTATION_RESET,
        Kind::EntryForm => ENTRY_FORM_RESET,
    };
    write(ctx, actor, document, None, action).await
}

/// Inside a subtype deletion (under the gate): delete the subtype's documents.
pub(crate) async fn delete_documents(
    config: &ConfigStore,
    entity_type: &Identifier,
    subtype: &Identifier,
) -> Result<()> {
    for kind in [Kind::Presentation, Kind::EntryForm] {
        let prefix = format!("{}{entity_type}.{subtype}.", kind.prefix());
        for name in config.list(&prefix).await?.into_keys() {
            config.delete(&name).await?;
        }
    }
    Ok(())
}

/// A configuration import's display documents, checked against the subtypes they name (the
/// imported version of a subtype when the import has one, else the stored one): a document
/// for a subtype that will not exist, a field that is not the subtype's, a presenter or input
/// that cannot handle its field's type, or a required field hidden from a form refuses the
/// import (keyed by document).
pub(crate) fn check_import(
    display: &DisplayService,
    documents: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
    context: &SettingsContext,
) -> Result<()> {
    let mut errors = ValidationErrors::new();
    for (name, data) in documents {
        let Some(kind) = kind_of(name) else {
            continue;
        };
        // Malformed documents are refused by the schema with their own message.
        let Ok(document) = parse_document(kind, name, data) else {
            continue;
        };
        let Some((entity_type, subtype, _)) = parse_name(kind.prefix(), name) else {
            continue;
        };
        let subtype_document = Subtype::config_name(&entity_type, &subtype);
        let found = documents
            .get(&subtype_document)
            .or_else(|| stored.get(&subtype_document))
            .and_then(|data| serde_json::from_value::<Subtype>(data.clone()).ok());
        let Some(subtype) = found else {
            errors.add(name.clone(), msg!("kernel-display-no-content-type"));
            continue;
        };
        let problems = match &document {
            Document::Presentation(doc) => {
                doc.problems_against(&subtype, display.registry(), context)
            }
            Document::EntryForm(doc) => doc.problems_against(&subtype, display.registry(), context),
        };
        for (key, messages) in problems.iter() {
            for message in messages {
                errors.add(
                    name.clone(),
                    msg!("kernel-problem-at", key = key, problem = message.current()),
                );
            }
        }
    }
    // At most `MAX_DOCUMENTS_PER_SUBTYPE` of each kind per subtype (the built-in ones counted),
    // as the admin allows (eleventh review B17).
    let mut counts: BTreeMap<(&'static str, String, String), usize> = BTreeMap::new();
    for name in documents.keys() {
        let Some(kind) = kind_of(name) else {
            continue;
        };
        let Some((entity_type, subtype, document)) = parse_name(kind.prefix(), name) else {
            continue;
        };
        if kind.built_in().contains(&document.as_str()) {
            continue;
        }
        *counts
            .entry((kind.prefix(), entity_type.to_string(), subtype.to_string()))
            .or_insert_with(|| kind.built_in().len()) += 1;
    }
    for ((prefix, entity_type, subtype), count) in counts {
        if count > MAX_DOCUMENTS_PER_SUBTYPE {
            errors.add(
                format!("{prefix}{entity_type}.{subtype}"),
                msg!("kernel-display-too-many", max = MAX_DOCUMENTS_PER_SUBTYPE),
            );
        }
    }
    errors
        .into_result()
        .map_err(crate::config_transfer::on_archive)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> Identifier {
        Identifier::new(text).expect("name")
    }

    #[test]
    fn the_hook_policy_classifies_the_display_events_for_typed_scopes_only() {
        use corlith_plugin::hook_policy::{Classification, Data, Effect};
        let policy = crate::plugins::kernel_hook_policy(
            [DISPLAY_MODULE],
            &crate::paths::RoutedTypes::default(),
        );
        let plugin = name("probe");
        for (hook, effect) in [
            ("entity.content.view_fields", Effect::Collect),
            ("entity.content.article.view_fields", Effect::Collect),
            ("entity.content.present", Effect::Alter),
            ("entity.term.topics.present", Effect::Alter),
            ("entity.content.article.prepare_form", Effect::Alter),
        ] {
            match policy.classify(&plugin, hook) {
                Classification::Class(class) => {
                    let entity_type = hook.split('.').nth(1).expect("a type");
                    assert_eq!(class.data, Data::Entity(name(entity_type)), "{hook}");
                    assert_eq!(class.effect, effect, "{hook}");
                }
                other => panic!("{hook}: {other:?}"),
            }
        }
        // The broad forms reach every entity type: refused to plugins.
        for hook in [
            "entity.view_fields",
            "entity.present",
            "entity.prepare_form",
        ] {
            assert!(
                matches!(policy.classify(&plugin, hook), Classification::Refused(_)),
                "{hook}"
            );
        }
        // A plugin named like the module cannot claim its namespace.
        assert!(!matches!(
            policy.classify(&name(DISPLAY_MODULE), "display.anything"),
            Classification::Class(_)
        ));
    }

    #[test]
    fn documents_must_name_their_content() {
        let data = json!({ "entity_type": "content", "subtype": "article", "name": "full", "label": "Full" });
        assert!(
            parse_document(
                Kind::Presentation,
                "presentation.content.article.full",
                &data
            )
            .is_ok()
        );
        assert!(
            parse_document(Kind::Presentation, "presentation.content.page.full", &data).is_err()
        );
        assert!(parse_document(Kind::EntryForm, "entry_form.content.article.full", &data).is_ok());
        assert_eq!(kind_of("presentation.x.y.z"), Some(Kind::Presentation));
        assert_eq!(kind_of("entry_form.x.y.z"), Some(Kind::EntryForm));
        assert_eq!(kind_of("subtype.x.y"), None);
        assert_eq!(
            scoped(VIEW_FIELDS_EVENT, &name("content"), &name("article")),
            [
                "entity.view_fields",
                "entity.content.view_fields",
                "entity.content.article.view_fields"
            ]
        );
    }

    #[test]
    fn saves_keep_what_the_form_does_not_offer_and_require_what_it_tightens() {
        use corlith_display::document::EffectiveComponent;
        let component = |field: &str, required: bool| EffectiveComponent {
            field: name(field),
            input: name("text_line"),
            settings: json!({}),
            required,
            label: field.into(),
            help: String::new(),
            section: None,
        };
        let offer = FormOffer::new(vec![
            component("title_line", true),
            component("note", false),
        ]);
        let submitted = json!({ "title_line": "x", "note": "y", "secret": "forged" });
        let stored = json!({ "secret": "kept", "note": "old" });
        let Value::Object(submitted) = submitted else {
            panic!("object")
        };
        let Value::Object(stored) = stored else {
            panic!("object")
        };
        let saved = apply_offer(&offer, submitted.clone(), Some(&stored)).expect("valid");
        assert_eq!(
            saved["secret"], "kept",
            "a field the form hides keeps its value"
        );
        assert_eq!(saved["note"], "y");
        let created = apply_offer(&offer, submitted, None).expect("valid");
        assert!(!created.contains_key("secret"), "not offered: not taken");
        let missing = json!({ "note": "y" });
        let Value::Object(missing) = missing else {
            panic!("object")
        };
        let Err(Error::Validation(errors)) = apply_offer(&offer, missing, None) else {
            panic!("refused")
        };
        assert_eq!(errors.get("fields.title_line"), ["is required"]);
        assert!(is_empty(&json!({ "value": " ", "format": "plain" })));
        assert!(is_empty(&json!(["", null])));
        assert!(!is_empty(&json!(false)));
    }
}
