//! Bringing changes from a preview to the live site.
//!
//! [`plan`] reads both sites and decides everything: what is brought, what stops because both
//! sides changed it, what cannot be brought and what is left for a person. Nothing is written.
//! [`run`] makes exactly the plan's changes: configuration through the gate's import, items
//! through the saves the tools use, each held to what the plan read. A save refused part way
//! leaves the earlier ones made, and [`Done`] says which.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Error, Result};
use corlith_entity::{DeletionHold, Entity, HeldVersions, REDACTED};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::compare::{Change, How, Side, What};
use super::state::{self, FIELD, KEY, PUBLISHED, STAGE, State, TITLE, WHOLE};
use crate::config_transfer::Documents;
use crate::context::AppContext;
use crate::governance::{self, ImportScope};
use crate::items::Gone;
use crate::tools::{Invoker, ItemChangeRequest, NewItemRequest, Reads, Writes};

/// What an address in a copy without personal data ends with (`corlith-backup`).
const STAND_IN: &str = "@example.invalid";
/// Documents that name items: they are imported after the items were brought.
const NAMING_ITEMS: [&str; 3] = [
    crate::context::SITE_CONFIG,
    corlith_paths::menu::MENU_PREFIX,
    corlith_theme::placements::PLACEMENTS_DOCUMENT,
];

/// What is asked for: changes by name (none: every one), and deletions, each by its whole name.
#[derive(Debug, Clone, Default)]
pub struct Choice {
    pub only: Vec<String>,
    pub delete: Vec<String>,
}

/// Whether `selector` names `change`: `config`, `content`, `term`, a type (`content/article`), a
/// whole name, or a type and an id in place of the key.
fn names(selector: &str, change: &Change) -> bool {
    let within = |name: &str| {
        name.strip_prefix(selector)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', ':']))
    };
    match &change.what {
        What::Document(_) => within(&change.name),
        What::Item(id) => {
            within(&change.name)
                || selector.rsplit_once('/').is_some_and(|(of, last)| {
                    last == id.to_string() && change.name.starts_with(&format!("{of}/"))
                })
        }
        What::Address(_) | What::File(_) => false,
    }
}

/// Whether `selector` names `change` and nothing beside it.
fn names_exactly(selector: &str, change: &Change) -> bool {
    selector.matches('/').count() == change.name.matches('/').count()
        && names(selector, change)
        && !(matches!(change.what, What::Document(_)) && selector != change.name)
}

/// The preview changes come from.
#[derive(Debug, Clone)]
pub struct Origin {
    pub id: Uuid,
    pub name: String,
}

/// Something the plan does.
#[derive(Debug, Clone, Serialize)]
pub struct Brings {
    pub name: String,
    pub how: How,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    /// What to look at before agreeing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// Something that is not brought.
#[derive(Debug, Clone, Serialize)]
pub struct Stays {
    pub name: String,
    pub why: String,
}

/// What a promotion would do, as it is shown.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub digest: String,
    pub brings: Vec<Brings>,
    /// Changed on both sides: a person decides.
    pub conflicts: Vec<Change>,
    /// Asked for, and it cannot be brought.
    pub refused: Vec<Stays>,
    /// Changed in the preview, and never brought by a promotion.
    pub left: Vec<Stays>,
}

/// One item to create or change.
#[derive(Debug, Clone)]
struct ItemStep {
    id: Uuid,
    name: String,
    entity_type: String,
    subtype: String,
    /// The live site's version it is made over (`None`: a new item).
    over: Option<Uuid>,
    title: Option<String>,
    fields: Map<String, Value>,
    published: Option<bool>,
    key: Option<String>,
    /// Whether the live site's type has review stages, once the configuration was brought: what
    /// is saved is then a version in review.
    review: bool,
    /// What of the comparison this settles.
    settles: Vec<String>,
}

#[derive(Debug, Clone)]
struct DeletionStep {
    id: Uuid,
    name: String,
    entity_type: String,
    subtype: String,
    hold: DeletionHold,
}

/// Documents imported in one transaction: what each held on the live site, and what it is to hold
/// (`None`: it is deleted).
type Import = BTreeMap<String, (Option<Value>, Option<Value>)>;

/// Everything a promotion does, decided.
#[derive(Debug)]
pub struct Plan {
    origin: Origin,
    before: Import,
    items: Vec<ItemStep>,
    after: Import,
    deletions: Vec<DeletionStep>,
    pub report: Report,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.report.brings.is_empty()
    }
}

/// What a run did, also one that stopped.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Done {
    pub documents: Vec<String>,
    /// Items saved, with the parts of the comparison that settles.
    pub items: Vec<(Uuid, Vec<String>)>,
    pub revisions: Vec<Uuid>,
    pub deleted: Vec<Uuid>,
}

impl Done {
    /// Move the states the comparison begins with to where they are now for what was brought:
    /// `preview` is what the preview held when it was planned. What was not brought stays a
    /// change.
    pub fn settle(&self, [of_preview, of_live]: [&mut State; 2], preview: &State) {
        for begun in [of_preview, of_live] {
            for name in &self.documents {
                match preview.documents.get(name) {
                    Some(digest) => begun.documents.insert(name.clone(), digest.clone()),
                    None => begun.documents.remove(name),
                };
            }
            for (id, parts) in &self.items {
                let Some(now) = preview.items.get(id) else {
                    continue;
                };
                let item = begun.items.entry(*id).or_insert_with(|| {
                    let mut item = now.clone();
                    item.parts.clear();
                    item
                });
                for part in parts {
                    match now.parts.get(part) {
                        Some(digest) => item.parts.insert(part.clone(), digest.clone()),
                        None => item.parts.remove(part),
                    };
                }
            }
            for id in &self.deleted {
                begun.items.remove(id);
            }
        }
    }
}

/// Whether `value` holds the string `found` accepts, at any depth.
fn holds(value: &Value, found: &impl Fn(&str) -> bool) -> bool {
    match value {
        Value::String(text) => found(text),
        Value::Array(values) => values.iter().any(|value| holds(value, found)),
        Value::Object(members) => members.values().any(|value| holds(value, found)),
        _ => false,
    }
}

/// Which of `ids` the values of `step` name.
fn named(step: &ItemStep, ids: &BTreeSet<Uuid>) -> BTreeSet<Uuid> {
    ids.iter()
        .filter(|id| {
            let id = id.to_string();
            step.fields
                .values()
                .any(|value| holds(value, &|text| text.contains(&id)))
        })
        .copied()
        .collect()
}

/// The text formats the values of `fields` are in, at any depth.
fn formats(fields: &Map<String, Value>) -> BTreeSet<String> {
    fn gather(value: &Value, into: &mut BTreeSet<String>) {
        match value {
            Value::Array(values) => values.iter().for_each(|value| gather(value, into)),
            Value::Object(members) => {
                if members.contains_key("value")
                    && let Some(format) = members.get("format").and_then(Value::as_str)
                {
                    into.insert(format.to_owned());
                }
                members.values().for_each(|value| gather(value, into));
            }
            _ => {}
        }
    }
    let mut found = BTreeSet::new();
    fields.values().for_each(|value| gather(value, &mut found));
    found
}

/// What the configuration document `name` decides about who sees or does what, to be read before
/// it is brought. `None`: nothing of the kind. Every namespace is decided on
/// (`every_namespace_that_decides_access_has_a_note`).
fn decides(name: &str) -> Option<&'static str> {
    let prefix = crate::config_transfer::namespace(name)?.prefix;
    Some(if prefix == crate::text::FORMAT_PREFIX {
        "a text format: it decides what markup the site shows, and who may write it"
    } else if prefix == crate::stages::DOCUMENT_PREFIX {
        "review stages: they decide who publishes what"
    } else if prefix == corlith_listing::DOCUMENT_PREFIX {
        "a listing: it decides what its page, its feed and the web API show of a saved query"
    } else if prefix == crate::cards::SETTINGS_DOCUMENT {
        "account cards: it decides what of an account's card is public"
    } else if prefix == "subtype." {
        "a type: it decides which fields its items have, and what holds for them"
    } else if prefix == corlith_display::PRESENTATION_PREFIX {
        "a presentation: it decides which fields of an item are shown"
    } else if prefix == corlith_search::settings::DOCUMENT {
        "search: it decides what is found"
    } else if prefix == crate::context::SITE_CONFIG {
        "the site's settings: they decide what the front page shows"
    } else if prefix == crate::renditions::DOCUMENT {
        "image renditions: they decide which smaller pictures the site makes of its images"
    } else if prefix == crate::editorial::share::SHARE_DOCUMENT {
        "links that share a preview: it decides how long one may show what is not published"
    } else if prefix == crate::films::DOCUMENT {
        "films: it decides which outside services the site's pages may play them from"
    } else {
        return None;
    })
}

/// The types of content that have review stages on `live` once `import` was made there.
async fn staged_types(live: &AppContext, import: &Import) -> Result<BTreeSet<String>> {
    let prefix = crate::stages::DOCUMENT_PREFIX;
    let mut documents = live.config.list(prefix).await?;
    for (name, (_, value)) in import {
        if name.starts_with(prefix) {
            match value {
                Some(value) => documents.insert(name.clone(), value.clone()),
                None => documents.remove(name),
            };
        }
    }
    Ok(documents
        .iter()
        // One that does not parse is refused by the import, and left out by the site.
        .filter_map(|(name, value)| crate::stages::parse(name, value).ok())
        .flat_map(|set| set.subtypes)
        .map(|subtype| subtype.to_string())
        .collect())
}

/// What stands in the way of `value`, whatever it is of.
fn unfit(value: &Value) -> Option<&'static str> {
    if holds(value, &|text| text.contains(STAND_IN)) {
        Some("holds an address that stands in for one that was taken out of the preview")
    } else if holds(value, &|text| text == REDACTED) {
        Some("holds a secret, which is not compared")
    } else {
        None
    }
}

fn is_after(document: &str) -> bool {
    NAMING_ITEMS.iter().any(|name| document.starts_with(name))
}

/// Decided one after the other, then told as one.
struct Planning<'a> {
    preview: &'a AppContext,
    live: &'a AppContext,
    site: &'a Reads<'a>,
    choice: &'a Choice,
    brings: Vec<Brings>,
    refused: Vec<Stays>,
    left: Vec<Stays>,
}

impl Planning<'_> {
    fn refuse(&mut self, name: &str, why: impl std::fmt::Display) {
        self.refused.push(Stays {
            name: name.to_owned(),
            why: why.to_string(),
        });
    }

    fn leave(&mut self, name: &str, why: &str) {
        self.left.push(Stays {
            name: name.to_owned(),
            why: why.to_owned(),
        });
    }

    fn deletes(&self, change: &Change) -> bool {
        self.choice
            .delete
            .iter()
            .any(|selector| names_exactly(selector, change))
    }

    /// Whether `change` is one to bring; what it is told as otherwise.
    fn wanted(&mut self, change: &Change) -> bool {
        match change.how {
            How::Deleted if self.deletes(change) => return true,
            How::Deleted => {
                self.leave(
                    &change.name,
                    "deleted in the preview: --delete with its name deletes it here",
                );
                return false;
            }
            _ => {}
        }
        if !change.stand_ins.is_empty() {
            let parts: Vec<&str> = change
                .stand_ins
                .iter()
                .map(String::as_str)
                .filter(|part| *part != WHOLE)
                .collect();
            let of = if parts.is_empty() {
                "it".to_owned()
            } else {
                parts.join(", ")
            };
            self.refuse(
                &change.name,
                format!(
                    "personal data was taken out of {of} in the preview: change it here by hand"
                ),
            );
            return false;
        }
        true
    }

    async fn documents(&mut self, changes: &[&Change], invoker: &Invoker) -> Result<[Import; 2]> {
        let mut imports = [Import::new(), Import::new()];
        let theirs = state::documents(self.preview, invoker.actor()).await?;
        // As it is stored: what the import compares under its lock.
        let ours = self.live.config.list("").await?;
        for change in changes {
            let What::Document(name) = &change.what else {
                continue;
            };
            if !self.wanted(change) {
                continue;
            }
            let value = match change.how {
                How::Deleted => None,
                _ => theirs.get(name).cloned(),
            };
            if let Some(why) = value.as_ref().and_then(unfit) {
                self.refuse(&change.name, why);
                continue;
            }
            self.brings.push(Brings {
                name: change.name.clone(),
                how: change.how,
                parts: change.parts.clone(),
                notes: decides(name).map(str::to_owned).into_iter().collect(),
            });
            imports[usize::from(is_after(name))]
                .insert(name.clone(), (ours.get(name).cloned(), value));
        }
        Ok(imports)
    }

    /// The step that brings `change`, an item of the preview, unless it cannot be made. `staged`
    /// are the types of content that have review stages on the live site by then.
    async fn item(
        &mut self,
        id: Uuid,
        change: &Change,
        now: &State,
        staged: &BTreeSet<String>,
    ) -> Result<Option<ItemStep>> {
        let Some(shown) = now.items.get(&id) else {
            return Err(Error::internal("a changed item that is not there"));
        };
        let item = self.preview.entities.get_raw(id).await?;
        let latest = self.preview.entities.latest(&item).await?;
        if latest.revision_id != shown.revision {
            return Err(Error::conflict(
                "the preview changed while it was compared: compare it again",
            ));
        }
        let (entity_type, subtype) = (shown.entity_type.as_str(), shown.subtype.as_str());
        let ours = match self.live.entities.get_raw(id).await {
            Ok(ours) => Some(ours),
            Err(Error::NotFound(_)) => None,
            Err(error) => return Err(error),
        };
        if let Some(ours) = &ours
            && (ours.entity_type.as_str() != entity_type || ours.subtype.as_str() != subtype)
        {
            self.refuse(&change.name, "is of another type on the live site");
            return Ok(None);
        }
        let review = entity_type == crate::stages::STAGED_TYPE && staged.contains(subtype);
        let waits =
            latest.revision_id != item.revision_id || (item.stage.is_some() && !item.status);
        let written = change
            .parts
            .iter()
            .any(|part| part == TITLE || part.starts_with(FIELD));
        if waits && written && !review && ours.as_ref().is_some_and(|ours| ours.status) {
            self.leave(
                &change.name,
                "a version that waits in review in the preview: its type has no review stages \
                 here, so it would be public at once. Bring the stages first, or publish it in \
                 the preview",
            );
            return Ok(None);
        }
        let mut step = ItemStep {
            id,
            name: change.name.clone(),
            entity_type: entity_type.to_owned(),
            subtype: subtype.to_owned(),
            over: ours.as_ref().map(Entity::latest_revision_id),
            title: None,
            fields: Map::new(),
            published: None,
            key: None,
            review,
            settles: Vec::new(),
        };
        for part in &change.parts {
            let field = part.strip_prefix(FIELD);
            match (part.as_str(), field) {
                (_, Some(field)) => {
                    let value = latest.fields.get(field).cloned().unwrap_or(Value::Null);
                    step.fields.insert(field.to_owned(), value);
                }
                (TITLE, _) => step.title = Some(latest.title.clone()),
                // The stages of either site: the save here takes no published state either.
                (PUBLISHED, _) if item.stage.is_some() || review => {
                    self.leave(
                        &change.name,
                        "its stage: an item in review stages is moved by a person",
                    );
                    continue;
                }
                (PUBLISHED, _) => step.published = Some(item.status),
                (KEY, _) if now.items[&id].key.is_some() && !self.has_key(id).await? => {
                    step.key.clone_from(&shown.key);
                }
                (KEY, _) => {
                    self.leave(&change.name, "its key: a key that was given is not changed");
                    continue;
                }
                // Told with `published`.
                (STAGE, _) => continue,
                (other, _) => {
                    self.leave(&change.name, &format!("its {other}"));
                    continue;
                }
            }
            step.settles.push(part.clone());
        }
        if step.settles.is_empty() {
            return Ok(None);
        }
        let values = step.fields.values().find_map(unfit);
        let title = step.title.as_ref().filter(|title| title.contains(STAND_IN));
        if let Some(why) = values.or_else(|| title.and_then(|title| unfit(&json!(title)))) {
            self.refuse(&change.name, why);
            return Ok(None);
        }
        Ok(Some(step))
    }

    async fn has_key(&self, id: Uuid) -> Result<bool> {
        Ok(self.site.key_of(id).await?.is_some())
    }

    /// Why the live site would not take `step`, as its save would say; `coming` are the items
    /// brought with it, and `types` the types whose definition is.
    async fn problem(
        &self,
        step: &ItemStep,
        coming: &BTreeSet<Uuid>,
        types: &BTreeSet<String>,
    ) -> Result<Option<String>> {
        // What an import still changes is checked when the item is saved.
        if types.contains(&format!("{}.{}", step.entity_type, step.subtype)) {
            return Ok(None);
        }
        let checked = async {
            let subtype = self
                .site
                .item_type(&step.entity_type, &step.subtype)
                .await?;
            if let Some(key) = &step.key {
                self.site
                    .key_for(&subtype, key, step.over.map(|_| step.id))
                    .await?;
            }
            let fields = step.fields.clone();
            if !named(step, coming).is_empty() {
                let ours = match step.over {
                    Some(_) => Some(self.site.latest_item(step.id).await?.1),
                    None => None,
                };
                return self
                    .site
                    .coming_fields(&subtype, ours.as_ref(), fields)
                    .await;
            }
            match step.over {
                Some(over) => self
                    .site
                    .changed_item(&subtype, step.id, Some(over), step.title.clone(), fields)
                    .await
                    .map(drop),
                None => {
                    let title = step.title.clone().unwrap_or_default();
                    self.site
                        .new_item(&subtype, title, fields, false)
                        .await
                        .map(drop)
                }
            }
        };
        let checked: crate::boxed::Boxed<'_, Result<()>> = Box::pin(checked);
        match checked.await {
            Ok(()) => Ok(None),
            Err(
                error @ (Error::Validation(_)
                | Error::NotFound(_)
                | Error::Conflict(_)
                | Error::AccessDenied(_)),
            ) => Ok(Some(format!("the live site does not take it: {error}"))),
            Err(error) => Err(error),
        }
    }

    /// `steps` without those that cannot be made, each after the ones it names.
    async fn ready(
        &mut self,
        mut steps: Vec<ItemStep>,
        types: &BTreeSet<String>,
    ) -> Result<Vec<ItemStep>> {
        let new = |steps: &[ItemStep]| -> BTreeSet<Uuid> {
            let new = steps.iter().filter(|step| step.over.is_none());
            new.map(|step| step.id).collect()
        };
        // An item that names one that is refused is refused for that.
        loop {
            let coming = new(&steps);
            let mut kept = Vec::new();
            let before = steps.len();
            for step in steps {
                let problem: crate::boxed::Boxed<'_, Result<Option<String>>> =
                    Box::pin(self.problem(&step, &coming, types));
                match problem.await? {
                    Some(why) => self.refuse(&step.name, why),
                    None => kept.push(step),
                }
            }
            steps = kept;
            if steps.len() == before {
                break;
            }
        }
        let mut coming = new(&steps);
        let mut ordered = Vec::new();
        while !steps.is_empty() {
            let (now, later): (Vec<_>, Vec<_>) = steps
                .into_iter()
                .partition(|step| named(step, &coming).is_empty());
            if now.is_empty() {
                for step in &later {
                    self.refuse(&step.name, "names new items that name it in turn");
                }
                break;
            }
            for step in &now {
                coming.remove(&step.id);
            }
            ordered.extend(now);
            steps = later;
        }
        Ok(ordered)
    }

    async fn deletion(&mut self, id: Uuid, change: &Change) -> Result<DeletionStep> {
        let effects = self.site.deletion_effects(id).await?;
        let item = self.site.stored_item(id).await?;
        let mut notes = Vec::new();
        for (many, what) in [
            (effects.removes.len().saturating_sub(1), "deleted with it"),
            (effects.rewrites.len(), "lose what they say of it"),
        ] {
            if many > 0 {
                notes.push(format!("{many} other item(s) {what}"));
            }
        }
        self.brings.push(Brings {
            name: change.name.clone(),
            how: How::Deleted,
            parts: Vec::new(),
            notes,
        });
        let versions = |item: &Entity| HeldVersions {
            current: item.revision_id,
            latest: item.latest_revision_id(),
        };
        Ok(DeletionStep {
            id,
            name: change.name.clone(),
            entity_type: item.entity_type.to_string(),
            subtype: item.subtype.to_string(),
            hold: DeletionHold {
                removes: effects
                    .removes
                    .iter()
                    .map(|item| (item.id, versions(item)))
                    .collect(),
                rewrites: effects
                    .rewrites
                    .iter()
                    .map(|item| (item.id, item.revision_id))
                    .collect(),
                // The plan does not tell of what shows the item inside its text.
                embeds: None,
            },
        })
    }
}

/// Decide what bringing `changes` — the comparison of `preview`, which holds `now`, with `live` —
/// does. Writes nothing.
pub async fn plan(
    [preview, live]: [&AppContext; 2],
    invoker: &Invoker,
    origin: Origin,
    (changes, now): (&[Change], &State),
    choice: &Choice,
) -> Result<Plan> {
    super::operator_only(invoker.actor())?;
    for selector in choice.only.iter().chain(&choice.delete) {
        if !changes.iter().any(|change| names(selector, change)) {
            return Err(Error::invalid(
                "only",
                format!("`{selector}` names nothing that changed"),
            ));
        }
    }
    for selector in &choice.delete {
        let named = |change: &&Change| {
            change.how == How::Deleted
                && change.side != Side::Live
                && names_exactly(selector, change)
        };
        if !changes.iter().any(|change| named(&change)) {
            return Err(Error::invalid(
                "delete",
                format!("`{selector}` is not the whole name of something deleted in the preview"),
            ));
        }
    }
    let chosen = |change: &&Change| {
        choice.only.is_empty()
            || choice
                .only
                .iter()
                .chain(&choice.delete)
                .any(|selector| names(selector, change))
    };
    let writes = Writes::promoting(live, invoker)?;
    let site = writes.reading();
    let mut planning = Planning {
        preview,
        live,
        site: &site,
        choice,
        brings: Vec::new(),
        refused: Vec::new(),
        left: Vec::new(),
    };
    let conflicts: Vec<Change> = changes
        .iter()
        .filter(|change| change.side == Side::Both)
        .filter(chosen)
        .cloned()
        .collect();
    let ready: Vec<&Change> = changes
        .iter()
        .filter(|change| change.side == Side::Preview)
        .collect();
    for change in &ready {
        if matches!(change.what, What::Address(_) | What::File(_)) && choice.only.is_empty() {
            planning.leave(&change.name, "addresses and files are not brought");
        }
    }
    let ready: Vec<&Change> = ready.into_iter().filter(chosen).collect();

    let [before, after] = planning.documents(&ready, invoker).await?;
    let staged = staged_types(live, &before).await?;
    let mut steps = Vec::new();
    let mut deletions = Vec::new();
    for change in &ready {
        let What::Item(id) = change.what else {
            continue;
        };
        // One that is deleted in the preview is here still: nobody deleted it on this side.
        let translation = match now.items.get(&id) {
            Some(item) => item.translates.is_some(),
            None => site.stored_item(id).await?.is_translation(),
        };
        if translation {
            planning.leave(&change.name, "translations are not brought");
            continue;
        }
        if !planning.wanted(change) {
            continue;
        }
        if change.how == How::Deleted {
            deletions.push(planning.deletion(id, change).await?);
        } else if let Some(step) = planning.item(id, change, now, &staged).await? {
            steps.push(step);
        }
    }
    let types: BTreeSet<String> = before
        .keys()
        .filter_map(|name| name.strip_prefix("subtype."))
        .map(str::to_owned)
        .collect();
    let items = planning.ready(steps, &types).await?;
    for step in &items {
        let mut notes: Vec<String> = formats(&step.fields)
            .into_iter()
            .map(|format| format!("text in the format `{format}`"))
            .collect();
        if step.review {
            notes.push("a version in review here, not public until it is published".to_owned());
        }
        match step.published {
            Some(true) => notes.push("published".to_owned()),
            Some(false) if step.over.is_some() => notes.push("taken down".to_owned()),
            _ => {}
        }
        planning.brings.push(Brings {
            name: step.name.clone(),
            how: if step.over.is_some() {
                How::Changed
            } else {
                How::Created
            },
            parts: step.settles.clone(),
            notes,
        });
    }
    let Planning {
        brings,
        refused,
        left,
        ..
    } = planning;
    let digest = digest_of(&origin, [&before, &after], &items, &deletions);
    Ok(Plan {
        origin,
        before,
        items,
        after,
        deletions,
        report: Report {
            digest,
            brings,
            conflicts,
            refused,
            left,
        },
    })
}

/// The digest of everything a run does: the values, what they are written over, and in which
/// order. What is only told is not in it.
fn digest_of(
    origin: &Origin,
    imports: [&Import; 2],
    items: &[ItemStep],
    deletions: &[DeletionStep],
) -> String {
    let documents = |import: &Import| -> Vec<Value> {
        let of = |value: &Option<Value>| value.as_ref().map(state::digest);
        import
            .iter()
            .map(|(name, (over, value))| json!([name, of(over), of(value)]))
            .collect()
    };
    let items: Vec<Value> = items
        .iter()
        .map(|step| {
            json!([
                step.id,
                step.entity_type,
                step.subtype,
                step.over,
                step.key,
                step.published,
                step.review,
                step.title
                    .as_ref()
                    .map(|title| state::digest(&json!(title))),
                state::digest(&Value::Object(step.fields.clone())),
                step.fields.keys().collect::<Vec<_>>(),
            ])
        })
        .collect();
    let deletions: Vec<Value> = deletions
        .iter()
        .map(|step| {
            let removes: Vec<Value> = step
                .hold
                .removes
                .iter()
                .map(|(id, held)| json!([id, held.current, held.latest]))
                .collect();
            json!([step.id, removes, step.hold.rewrites])
        })
        .collect();
    let all = json!([
        "corlith.preview-promotion.2",
        origin.id,
        documents(imports[0]),
        items,
        documents(imports[1]),
        deletions,
    ]);
    hex::encode(Sha256::digest(all.to_string().as_bytes()))
}

/// Make the changes of `plan` on the site of `live`, and note each in `done` as it is made.
/// Recorded when it starts and when it ends, also when it stops half way.
pub async fn run(live: &AppContext, invoker: &Invoker, plan: &Plan, done: &mut Done) -> Result<()> {
    let writes = Writes::promoting(live, invoker)?;
    let run = Uuid::now_v7();
    let of = json!({
        "run": run,
        "preview": plan.origin.name,
        "digest": plan.report.digest,
    });
    let said = |phase: &str, more: Value| {
        let mut detail = of.clone();
        detail["phase"] = json!(phase);
        if let (Some(detail), Value::Object(more)) = (detail.as_object_mut(), more) {
            detail.extend(more);
        }
        detail
    };
    let started = said("started", json!({ "changes": plan.report.brings.len() }));
    writes.record_promotion(plan.origin.id, started).await?;
    // Whatever a service records without being handed an actor, the operator did.
    let working: crate::boxed::Boxed<'_, Result<()>> = Box::pin(governance::acting_for_request(
        invoker.actor().clone(),
        invoker.principal(),
        make(&writes, plan, done),
    ));
    let made = working.await;
    let phase = if made.is_ok() { "completed" } else { "failed" };
    let ended = said(
        phase,
        json!({
            "documents": done.documents,
            "revision_ids": done.revisions,
            "deleted": done.deleted.len(),
        }),
    );
    let recorded = writes.record_promotion(plan.origin.id, ended).await;
    made.and(recorded)
}

async fn make(writes: &Writes<'_>, plan: &Plan, done: &mut Done) -> Result<()> {
    let log = format!(
        "Brought from the preview {} ({}) by the operator",
        plan.origin.name, plan.origin.id
    );
    import(writes, &plan.before, done).await?;
    let mut gone = Gone::default();
    for step in &plan.items {
        let saving: crate::boxed::Boxed<'_, Result<Option<Entity>>> =
            Box::pin(save(writes, step, &log));
        let saved = saving.await.map_err(|error| stopped(&step.name, &error))?;
        if let Some(saved) = saved {
            let latest = saved.latest_revision_id();
            gone.rewritten.insert(step.id, saved.revision_id);
            done.revisions.push(latest);
        }
        done.items.push((step.id, step.settles.clone()));
    }
    import(writes, &plan.after, done).await?;
    for step in &plan.deletions {
        let hold = gone.hold(&step.hold);
        if !hold.removes.contains_key(&step.id) {
            // It went with one deleted before it.
            done.deleted.push(step.id);
            continue;
        }
        let removing: crate::boxed::Boxed<'_, Result<BTreeMap<Uuid, Uuid>>> =
            Box::pin(writes.remove_listed((&step.entity_type, &step.subtype), step.id, &hold));
        let rewritten = removing
            .await
            .map_err(|error| stopped(&step.name, &error))?;
        gone.rewritten.extend(rewritten);
        gone.removed.extend(hold.removes.keys().copied());
        done.deleted.push(step.id);
    }
    Ok(())
}

fn stopped(name: &str, error: &Error) -> Error {
    Error::conflict(format!(
        "{name} was not brought, nor what comes after it: {error}"
    ))
}

async fn import(writes: &Writes<'_>, import: &Import, done: &mut Done) -> Result<()> {
    if import.is_empty() {
        return Ok(());
    }
    let given: BTreeMap<String, Value> = import
        .iter()
        .filter_map(|(name, (_, value))| Some((name.clone(), value.clone()?)))
        .collect();
    let held = import
        .iter()
        .map(|(name, (over, _))| (name.clone(), over.clone()))
        .collect();
    let scope = ImportScope::Exactly(held);
    writes
        .import_configuration(Documents::from_values(given)?, &scope)
        .await?;
    done.documents.extend(import.keys().cloned());
    Ok(())
}

async fn save(writes: &Writes<'_>, step: &ItemStep, log: &str) -> Result<Option<Entity>> {
    let Some(over) = step.over else {
        let request = NewItemRequest {
            entity_type: step.entity_type.clone(),
            subtype: step.subtype.clone(),
            title: step.title.clone().unwrap_or_default(),
            fields: step.fields.clone(),
            published: step.published.unwrap_or(false),
            key: step.key.clone(),
        };
        return writes.promote_new(request, step.id, log).await.map(Some);
    };
    let request = ItemChangeRequest {
        entity_type: step.entity_type.clone(),
        subtype: step.subtype.clone(),
        id: step.id,
        expected: over,
        title: step.title.clone(),
        fields: step.fields.clone(),
        set_key: step.key.clone(),
        replace_key: false,
    };
    writes.promote_change(request, step.published, log).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(what: What, name: &str) -> Change {
        Change {
            what,
            name: name.to_owned(),
            side: Side::Preview,
            how: How::Deleted,
            parts: Vec::new(),
            stand_ins: Vec::new(),
        }
    }

    #[test]
    fn a_name_chooses_what_it_says_and_a_deletion_only_by_its_whole_name() {
        let id = Uuid::now_v7();
        let item = change(What::Item(id), "content/article/about");
        for selector in ["content", "content/article", "content/article/about"] {
            assert!(names(selector, &item), "{selector}");
        }
        let by_id = format!("content/article/{id}");
        assert!(names(&by_id, &item) && names_exactly(&by_id, &item));
        assert!(names_exactly("content/article/about", &item));
        for selector in ["cont", "content/art", "content/page/about", "term", ""] {
            assert!(!names(selector, &item), "{selector:?}");
        }
        for selector in ["content", "content/article"] {
            assert!(!names_exactly(selector, &item), "{selector}");
        }
        let document = change(What::Document("menu.main".to_owned()), "config:menu.main");
        assert!(names("config", &document) && !names_exactly("config", &document));
        assert!(names_exactly("config:menu.main", &document));
        assert!(!names("config:menu", &document));
        assert!(!names("file", &change(What::File(id), "file x")));
    }

    #[test]
    fn an_id_is_no_key_so_a_name_that_ends_in_one_names_one_item() {
        crate::keys::parse(&Uuid::now_v7().to_string(), "key").expect_err("a key has no hyphen");
    }

    /// A namespace added later is decided on here before a preview brings a document of it.
    #[test]
    fn every_namespace_that_decides_access_has_a_note() {
        let without: Vec<&str> = crate::config_transfer::NAMESPACES
            .iter()
            .map(|namespace| namespace.prefix)
            .filter(|prefix| decides(prefix).is_none())
            .collect();
        assert_eq!(
            without,
            [
                "system.module.",
                "plugin.",
                "paths.",
                corlith_paths::menu::MENU_PREFIX,
                corlith_display::ENTRY_FORM_PREFIX,
                corlith_theme::placements::PLACEMENTS_DOCUMENT,
                crate::themes::DOCUMENT_PREFIX,
                crate::design::site::SITE_DOCUMENT,
                crate::editorial::SETTINGS_DOCUMENT,
                crate::language::SETTINGS_DOCUMENT,
                corlith_entity::OVERLAY_PREFIX,
            ]
        );
    }

    #[test]
    fn a_text_format_is_found_at_any_depth() {
        let text = |format: &str| json!({ "format": format, "value": "x" });
        let fields = json!({
            "body": text("plain"),
            "parts": [{ "inner": { "note": text("full") } }, text("basic")],
            "other": { "format": "a4" },
        });
        let fields = fields.as_object().expect("an object");
        let found: Vec<String> = formats(fields).into_iter().collect();
        assert_eq!(found, ["basic", "full", "plain"]);
    }

    #[test]
    fn a_stand_in_and_a_secret_are_seen_at_any_depth() {
        assert!(unfit(&json!({"a": ["x person-1@example.invalid"]})).is_some());
        assert!(unfit(&json!({"a": REDACTED})).is_some());
        assert!(unfit(&json!({"a": "somebody@example.org"})).is_none());
    }
}
