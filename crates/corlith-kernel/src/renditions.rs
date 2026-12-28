//! The site's image renditions, as the administration keeps them.
//!
//! * **Where they come from.** `[media] renditions` in the server's settings decides alone when
//!   it is set: the administration then only shows them. Otherwise the configuration document
//!   [`DOCUMENT`] decides once it is stored, and until then the list the site started with
//!   ([`crate::media::STARTING_RENDITIONS`] for a new site, none for an older one).
//! * **Who.** `media.administer`, through the authority gate, audited with what was there before
//!   and after, so a change can be undone. An import of the document is held to the same bounds
//!   by its schema.
//! * **What is used stays.** A rendition that a presentation or an entry form names is not
//!   removed: the refusal says where. An import (an undo included) that would leave one naming
//!   a rendition that is gone is refused by the check of those documents
//!   (`display::check_import`, against [`SiteRenditions::context_after`]).
//! * **Every instance.** Each reads the document through the shared cache ([`SiteRenditions`]),
//!   and files made with a rendition that is gone or changed are removed
//!   (`MediaService::reconcile_renditions`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use corlith_cache::{CacheBin, Computed, Tag};
use corlith_core::{Error, Identifier, Result, Text, ValidationErrors, msg};
use corlith_display::document::{ENTRY_FORM_PREFIX, PRESENTATION_PREFIX, parse_name};
use corlith_display::settings::SettingKind;
use corlith_display::{EntryForm, Presentation, Registry, SettingsContext};
use corlith_entity::{ConfigSchema, ConfigStore};
use corlith_media::Derivatives;
use corlith_media::rendition::ImageRendition;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::context::AppContext;
use crate::governance::{Actor, Target, actions};
use crate::media::MEDIA_ADMINISTER;

/// The configuration document of the renditions.
pub const DOCUMENT: &str = "media.renditions";
/// The most renditions the administration keeps: every upload of a picture makes each.
pub const MAX_RENDITIONS: usize = 20;
/// The longest label of a rendition, in characters.
pub const MAX_LABEL_CHARS: usize = 100;

/// The document: the renditions, in the order the administration lists them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renditions {
    #[serde(default)]
    pub renditions: Vec<ImageRendition>,
}

/// What is wrong with one rendition, keyed by its member.
fn rendition_problems(rendition: &ImageRendition) -> ValidationErrors {
    let mut errors = match rendition.validate() {
        Err(Error::Validation(errors)) => errors,
        _ => ValidationErrors::new(),
    };
    if corlith_display::text::refuse(&rendition.label, MAX_LABEL_CHARS).is_err() {
        errors.add(
            "label",
            msg!("kernel-renditions-label", max = MAX_LABEL_CHARS),
        );
    }
    errors
}

impl Renditions {
    /// Problems, keyed `renditions.<position>.<member>`.
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if self.renditions.len() > MAX_RENDITIONS {
            errors.add(
                "renditions",
                msg!("kernel-renditions-too-many", max = MAX_RENDITIONS),
            );
        }
        let mut names = BTreeSet::new();
        for (index, rendition) in self.renditions.iter().enumerate() {
            for (key, messages) in rendition_problems(rendition).iter() {
                for message in messages {
                    errors.add(format!("renditions.{index}.{key}"), message.clone());
                }
            }
            if !names.insert(rendition.name.as_str()) {
                errors.add(
                    format!("renditions.{index}.name"),
                    msg!("kernel-renditions-name-taken"),
                );
            }
        }
        errors
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        self.renditions.iter().map(|one| one.name.as_str())
    }
}

/// The configuration schema of [`DOCUMENT`].
#[derive(Debug, Clone, Copy, Default)]
pub struct RenditionsSchema;

impl ConfigSchema for RenditionsSchema {
    fn prefix(&self) -> &str {
        DOCUMENT
    }

    fn validate(&self, _name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        match serde_json::from_value::<Renditions>(data.clone()) {
            Ok(renditions) => renditions.problems(),
            Err(error) => {
                let mut errors = ValidationErrors::new();
                errors.add(
                    "",
                    msg!("kernel-renditions-not-settings", error = error.to_string()),
                );
                errors
            }
        }
    }

    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    fn translatable(&self, _name: &str, _data: &Value) -> Vec<corlith_entity::TranslatableText> {
        Vec::new()
    }
}

/// The renditions in force, shared by everything of this instance that asks for them.
pub struct SiteRenditions {
    config: ConfigStore,
    bin: CacheBin,
    /// What holds without the document.
    start: Vec<ImageRendition>,
    /// The server's settings decide, and the document is not read.
    fixed: bool,
    now: RwLock<Arc<Vec<ImageRendition>>>,
    derivatives: OnceLock<Derivatives>,
}

impl std::fmt::Debug for SiteRenditions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SiteRenditions")
            .field("fixed", &self.fixed)
            .field("now", &self.now())
            .finish_non_exhaustive()
    }
}

impl SiteRenditions {
    pub(crate) fn new(
        config: ConfigStore,
        bin: CacheBin,
        start: Vec<ImageRendition>,
        fixed: bool,
    ) -> Self {
        Self {
            config,
            bin,
            now: RwLock::new(Arc::new(start.clone())),
            start,
            fixed,
            derivatives: OnceLock::new(),
        }
    }

    /// Keep `derivatives` making what is in force here.
    pub(crate) fn bind(&self, derivatives: Derivatives) {
        if self.derivatives.set(derivatives).is_err() {
            tracing::error!("the image derivatives were bound twice");
        }
    }

    /// Whether the server's settings decide, so the administration changes nothing.
    pub fn fixed(&self) -> bool {
        self.fixed
    }

    /// The renditions as this instance last read them.
    pub fn now(&self) -> Arc<Vec<ImageRendition>> {
        Arc::clone(&self.now.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// What settings may name, as last read.
    pub fn settings_context(&self) -> SettingsContext {
        context_of(&self.now())
    }

    /// What `document` says is in force (`None`: there is none).
    fn of_document(&self, document: Option<&Value>) -> Vec<ImageRendition> {
        let Some(document) = document.filter(|_| !self.fixed) else {
            return self.start.clone();
        };
        match serde_json::from_value::<Renditions>(document.clone()) {
            Ok(stored) if stored.problems().is_empty() => stored.renditions,
            _ => {
                tracing::error!(
                    document = DOCUMENT,
                    "malformed; the renditions the site started with are used"
                );
                self.start.clone()
            }
        }
    }

    fn take(&self, list: Vec<ImageRendition>) -> Result<Arc<Vec<ImageRendition>>> {
        let held = self.now();
        if *held == list {
            return Ok(held);
        }
        if let Some(derivatives) = self.derivatives.get() {
            derivatives.set_renditions(list.clone())?;
        }
        let list = Arc::new(list);
        *self.now.write().unwrap_or_else(PoisonError::into_inner) = Arc::clone(&list);
        Ok(list)
    }

    /// The renditions in force, read through the shared cache.
    pub async fn current(&self) -> Result<Arc<Vec<ImageRendition>>> {
        if self.fixed {
            return Ok(self.now());
        }
        let read = || async { self.config.get(DOCUMENT).await };
        let tags = || -> Result<Vec<Tag>> {
            Ok(vec![Tag::config(DOCUMENT)?, crate::pages::authority_tag()?])
        };
        let cached = self
            .bin
            .get_or_compute_json(DOCUMENT, || async {
                Ok(Computed::value(read().await?, tags()?))
            })
            .await;
        let document = match cached {
            Ok(Some(found)) => found,
            Ok(None) => read().await?,
            Err(error) => {
                tracing::warn!(%error, "the cache failed; reading the renditions directly");
                read().await?
            }
        };
        self.take(self.of_document(document.as_ref()))
    }

    /// The renditions in force, read from the database itself: before files are removed for
    /// what they say.
    pub(crate) async fn stored(&self) -> Result<Arc<Vec<ImageRendition>>> {
        if self.fixed {
            return Ok(self.now());
        }
        let document = self.config.get(DOCUMENT).await?;
        self.take(self.of_document(document.as_ref()))
    }

    /// What settings may name once the store holds `after` (every document it will hold), for the
    /// checks of the documents that name renditions. Without the document the site has the
    /// renditions it started with, whatever is in force now: so neither an import nor an undo
    /// takes a rendition away that something names (eighty-fourth review BZ1).
    pub(crate) fn context_after(&self, after: &BTreeMap<String, Value>) -> SettingsContext {
        context_of(&self.of_document(after.get(DOCUMENT)))
    }
}

fn context_of(renditions: &[ImageRendition]) -> SettingsContext {
    SettingsContext {
        image_renditions: renditions.iter().map(|one| one.name.to_string()).collect(),
    }
}

/// One place that names a rendition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Use {
    /// `presentation` or `entry_form`.
    pub kind: &'static str,
    pub entity_type: String,
    pub subtype: String,
    pub name: String,
    pub field: String,
}

impl Use {
    /// The place in words: its type, the presentation or form, and the field.
    pub(crate) fn place(&self) -> String {
        format!(
            "{}.{}: {} ({})",
            self.entity_type, self.subtype, self.name, self.field
        )
    }
}

/// Every setting of a presentation or an entry form among `documents` that names a rendition,
/// by the rendition's name. Which settings those are, the presenters and inputs say.
pub(crate) fn uses_in(
    documents: &BTreeMap<String, Value>,
    registry: &Registry,
) -> BTreeMap<String, Vec<Use>> {
    let mut found: BTreeMap<String, Vec<Use>> = BTreeMap::new();
    for (document, data) in documents {
        let (kind, prefix) = if document.starts_with(PRESENTATION_PREFIX) {
            ("presentation", PRESENTATION_PREFIX)
        } else if document.starts_with(ENTRY_FORM_PREFIX) {
            ("entry_form", ENTRY_FORM_PREFIX)
        } else {
            continue;
        };
        let Some((entity_type, subtype, name)) = parse_name(prefix, document) else {
            continue;
        };
        let components: Vec<(Identifier, Option<_>, Value)> = if kind == "presentation" {
            let Ok(doc) = serde_json::from_value::<Presentation>(data.clone()) else {
                continue;
            };
            doc.components
                .into_iter()
                .map(|component| {
                    let presenter = registry.presenter(component.presenter.as_str());
                    let settings = presenter.and_then(|presenter| presenter.settings());
                    (component.field, settings, component.settings)
                })
                .collect()
        } else {
            let Ok(doc) = serde_json::from_value::<EntryForm>(data.clone()) else {
                continue;
            };
            doc.components
                .into_iter()
                .map(|component| {
                    let input = registry.input(component.input.as_str());
                    let settings = input.and_then(|input| input.settings());
                    (component.field, settings, component.settings)
                })
                .collect()
        };
        for (field, described, settings) in components {
            for setting in described.into_iter().flatten() {
                if !matches!(setting.kind, SettingKind::ImageRendition) {
                    continue;
                }
                if let Some(rendition) = settings.get(setting.name).and_then(Value::as_str) {
                    found.entry(rendition.to_owned()).or_default().push(Use {
                        kind,
                        entity_type: entity_type.to_string(),
                        subtype: subtype.to_string(),
                        name: name.to_string(),
                        field: field.to_string(),
                    });
                }
            }
        }
    }
    found
}

/// The presentations and entry forms of `config`, by name.
async fn display_documents(config: &ConfigStore) -> Result<BTreeMap<String, Value>> {
    let mut documents = config.list(PRESENTATION_PREFIX).await?;
    documents.extend(config.list(ENTRY_FORM_PREFIX).await?);
    Ok(documents)
}

/// Where each rendition is used now.
pub async fn uses(ctx: &AppContext) -> Result<BTreeMap<String, Vec<Use>>> {
    let documents = display_documents(&ctx.config).await?;
    Ok(uses_in(&documents, ctx.display.registry()))
}

/// The refusal to remove `name`, naming where it is used.
fn in_use(name: &str, uses: &[Use]) -> Error {
    let places: Vec<String> = uses.iter().take(10).map(Use::place).collect();
    Error::invalid(
        "rendition",
        msg!(
            "kernel-renditions-in-use",
            name = name,
            places = places.join("; "),
            count = uses.len()
        ),
    )
}

/// A change of one rendition.
#[derive(Debug, Clone)]
pub enum Change {
    Add(ImageRendition),
    /// The rendition of the same name is replaced.
    Replace(ImageRendition),
    Remove(Identifier),
}

/// Refused where the server's settings decide the renditions.
fn changeable(site: &SiteRenditions) -> Result<()> {
    if site.fixed() {
        return Err(Error::conflict(
            Text::from(msg!("kernel-renditions-fixed")).current(),
        ));
    }
    Ok(())
}

/// `before` with `change` made, or why not: `base` is the rendition as whoever changes or
/// removes it read it (a conflict when it is another now), and `uses` where each is named now.
fn changed(
    before: &Renditions,
    change: Change,
    base: Option<&ImageRendition>,
    uses: &BTreeMap<String, Vec<Use>>,
) -> Result<Renditions> {
    if let Change::Add(rendition) | Change::Replace(rendition) = &change {
        rendition_problems(rendition).into_result()?;
    }
    let mut after = before.clone();
    let held = |name: &Identifier| {
        let at = before.renditions.iter().position(|one| one.name == *name);
        let at = at.ok_or_else(|| Error::not_found("image rendition"))?;
        if base.is_some_and(|base| *base != before.renditions[at]) {
            return Err(Error::conflict(
                Text::from(msg!("kernel-renditions-changed")).current(),
            ));
        }
        Ok(at)
    };
    match change {
        Change::Add(rendition) => {
            if before.names().any(|name| name == rendition.name.as_str()) {
                return Err(Error::invalid("name", msg!("kernel-renditions-name-taken")));
            }
            after.renditions.push(rendition);
        }
        Change::Replace(rendition) => {
            let at = held(&rendition.name)?;
            after.renditions[at] = rendition;
        }
        Change::Remove(name) => {
            let at = held(&name)?;
            if let Some(uses) = uses.get(name.as_str()) {
                return Err(in_use(name.as_str(), uses));
            }
            after.renditions.remove(at);
        }
    }
    after.problems().into_result()?;
    Ok(after)
}

/// Rendition `name`, as stored now.
pub(crate) async fn get(ctx: &AppContext, name: &str) -> Result<ImageRendition> {
    let held = ctx.media.site_renditions().stored().await?;
    held.iter()
        .find(|one| one.name.as_str() == name)
        .cloned()
        .ok_or_else(|| Error::not_found("image rendition"))
}

/// Refused unless `change` could be made to the site as it is now: every check of [`change`]
/// but who makes it. Writes nothing.
pub(crate) async fn check(ctx: &AppContext, change: Change) -> Result<()> {
    let site = ctx.media.site_renditions();
    changeable(site)?;
    let before = Renditions {
        renditions: site.stored().await?.to_vec(),
    };
    changed(&before, change, None, &uses(ctx).await?).map(drop)
}

/// Make `change` as `actor` (`media.administer`), audited.
pub async fn change(ctx: &AppContext, actor: &Actor, change: Change) -> Result<()> {
    change_in(ctx, actor, change, None).await
}

/// [`change`] of the rendition `base`, as whoever makes it read it: a conflict when the stored
/// one is no longer that.
pub(crate) async fn change_over(
    ctx: &AppContext,
    actor: &Actor,
    base: &ImageRendition,
    change: Change,
) -> Result<()> {
    change_in(ctx, actor, change, Some(base)).await
}

async fn change_in(
    ctx: &AppContext,
    actor: &Actor,
    change: Change,
    base: Option<&ImageRendition>,
) -> Result<()> {
    let site = ctx.media.site_renditions();
    changeable(site)?;
    if let Change::Add(rendition) | Change::Replace(rendition) = &change {
        rendition_problems(rendition).into_result()?;
    }
    // What files are made with now is noted first, so that those of a changed one can be told.
    ctx.media.reconcile_renditions().await?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, MEDIA_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    // Recorded as it is stored, so that undoing the first change takes the document away again.
    let stored = config.get(DOCUMENT).await?;
    let before = Renditions {
        renditions: site.of_document(stored.as_ref()),
    };
    let named = uses_in(&display_documents(&config).await?, ctx.display.registry());
    let after = changed(&before, change, base, &named)?;
    let value = serde_json::to_value(&after).map_err(Error::internal)?;
    config.set(DOCUMENT, &value).await?;
    drop(config);
    lock.record(
        actor,
        actions::MEDIA_RENDITIONS_UPDATE,
        Target::config(DOCUMENT),
        json!({ "before": stored, "after": after }),
    )
    .await?;
    lock.release().await?;
    ctx.media.renditions_changed(ctx).await;
    Ok(())
}
