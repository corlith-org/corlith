//! Review stages (module `stages`, a reserved name): the stages an item of a content type
//! passes through before and after it is public, the moves between them and who may make each.
//!
//! * **Stage sets are configuration** (`stage_set.<name>`, [`StageSet`]), owned by the
//!   restricted [`STAGES_ADMINISTER`]: stages (each **live** or not), the **starting stage**
//!   new versions begin in, the **moves** (from one or more stages to one, each with a
//!   generated permission [`move_permission`], optionally refused to the version's authors —
//!   the **own-work rule** — and optionally needing a **note**), the content types assigned to
//!   the set, and the moves schedules make. Checked alone on save and import ([`StageSet::problems`]),
//!   against the site on save and import ([`config`]: subtypes exist and are assigned once, no
//!   stage in use removed, no stage in use made live or not live, no content type with pending
//!   versions unassigned), changed only through the authority gate, audited.
//! * **The published flag stays the one source of truth for visibility.** A stage maps onto
//!   it: an item's current revision is in a live stage exactly when the item is published.
//!   What a reader shows is the row, always. A newer version of a published item waits as the
//!   item's **pending version** (a pending revision, `corlith_entity::Entity::pending`) while
//!   the published one stays public; making a move into a live stage makes it current.
//! * **No save changes the stage or the published state without a move** ([`guard`], on
//!   `entity.validate`, for every save of an item of a staged content type, whoever makes it:
//!   the content form, autosave, the web API, a revert, a translation, a schedule, a plugin, a
//!   hook's nested save, a configuration import). Only the moves this module authorises carry
//!   a ticket that lets one through ([`items`]).
//! * **Items** ([`items`]): the effective stage, the moves a principal may make, making them,
//!   the history (derived from the revisions: who, when, from, to, note) and the review queue.

pub mod config;
pub mod items;

use std::collections::BTreeSet;
use std::future::Future;
use std::sync::{Arc, Mutex};

use corlith_cache::{CacheBin, Computed};
use corlith_core::{
    Error, HookBus, Identifier, Permission, PermissionRegistry, Result, Text, ValidationErrors,
    handler_fn, msg,
};
use corlith_entity::{ConfigSchema, ConfigStore, Entity, EntityHook, hook_depth};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::module::Module;

/// The module's name (reserved).
pub const STAGES_MODULE: &str = "stages";
/// Define, change and delete stage sets (restricted).
pub const STAGES_ADMINISTER: &str = "stages.administer";
/// Configuration documents: `stage_set.<name>`.
pub const DOCUMENT_PREFIX: &str = "stage_set.";
/// Provider of the generated move permissions.
pub const MOVE_PROVIDER: &str = "stage_moves";
/// The entity type stage sets cover.
pub const STAGED_TYPE: &str = crate::CONTENT;
/// Audit actions.
pub const SET_UPDATE: crate::governance::AuditAction = crate::governance::actions::STAGE_SET_UPDATE;
pub const SET_DELETE: crate::governance::AuditAction = crate::governance::actions::STAGE_SET_DELETE;
pub const ITEM_MOVE: crate::governance::AuditAction =
    crate::governance::actions::CONTENT_STAGE_MOVE;

/// Bounds of a stage set.
pub const MAX_SETS: usize = 50;
pub const MAX_STAGES: usize = 20;
pub const MAX_MOVES: usize = 60;
pub const MAX_SUBTYPES: usize = 100;
pub const MAX_LABEL_CHARS: usize = 100;
pub const MAX_DESCRIPTION_CHARS: usize = 1000;
/// Longest note on a move.
pub const MAX_NOTE_CHARS: usize = 2000;

/// The message of a save that would change the stage or the published state without a move.
pub fn needs_a_move() -> Text {
    msg!("kernel-stages-needs-a-move").into()
}

/// The message of a save without a move that would change what the public sees of a live
/// item (its title or fields): such a change waits for review (sixteenth review G5).
pub fn live_needs_review() -> Text {
    msg!("kernel-stages-live-needs-review").into()
}

/// The answer for an item with a pending version whose content type no stage set covers: it
/// is never treated as unstaged (sixteenth review G1).
pub fn no_set_for_pending() -> Text {
    msg!("kernel-stages-no-set-for-pending").into()
}

/// One stage of a set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stage {
    pub name: Identifier,
    pub label: String,
    /// Items whose current revision is in this stage are published.
    #[serde(default)]
    pub live: bool,
}

/// One allowed move: from any of `from` to `to`, by holders of its permission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageMove {
    pub name: Identifier,
    pub label: String,
    pub from: Vec<Identifier>,
    pub to: Identifier,
    /// The own-work rule: whoever changed the version's content since it was last live may
    /// not make this move.
    #[serde(default)]
    pub not_by_author: bool,
    /// The move needs a note.
    #[serde(default)]
    pub note_required: bool,
}

/// A stage set (`stage_set.<name>`; see the module documentation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageSet {
    pub name: Identifier,
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub stages: Vec<Stage>,
    /// Where new items and new versions of published items begin (not live).
    pub start: Identifier,
    #[serde(default)]
    pub moves: Vec<StageMove>,
    /// The content types (subtypes of `content`) whose items pass through these stages.
    #[serde(default)]
    pub subtypes: Vec<Identifier>,
    /// The move a publish schedule makes (into a live stage).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_publish: Option<Identifier>,
    /// The move an unpublish schedule makes (out of the live stage, into one that is not).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_unpublish: Option<Identifier>,
}

/// `stage_move.<set>.<move>`: making move `name` of stage set `set`.
pub fn move_permission(set: &str, name: &str) -> String {
    format!("stage_move.{set}.{name}")
}

fn label_problems(errors: &mut ValidationErrors, key: &str, label: &str) {
    let length = label.trim().chars().count();
    if length == 0 {
        errors.add(key, msg!("display-required"));
    } else if label.chars().count() > MAX_LABEL_CHARS {
        errors.add(key, msg!("kernel-stages-too-long", max = MAX_LABEL_CHARS));
    } else if label.chars().any(char::is_control) {
        errors.add(key, msg!("kernel-stages-control-characters"));
    }
}

impl StageSet {
    /// The document name of this set.
    pub fn document_name(&self) -> String {
        format!("{DOCUMENT_PREFIX}{}", self.name)
    }

    pub fn stage(&self, name: &str) -> Option<&Stage> {
        self.stages.iter().find(|stage| stage.name.as_str() == name)
    }

    pub fn move_named(&self, name: &str) -> Option<&StageMove> {
        self.moves.iter().find(|mv| mv.name.as_str() == name)
    }

    /// The stage where items published before the set applied to them sit: the first live one.
    fn first_live(&self) -> Option<&Stage> {
        self.stages.iter().find(|stage| stage.live)
    }

    fn start_stage(&self) -> Option<&Stage> {
        self.stage(self.start.as_str())
    }

    /// The stage an item's current revision is in, given its stored stage and published state:
    /// the stored one when it is a stage of this set that agrees with the published state,
    /// else the first live stage (published) or the starting stage (not published). The
    /// published state decides; a stage never contradicts it. `None` only for a set that
    /// fails its own checks.
    pub fn effective(&self, stored: Option<&str>, published: bool) -> Option<&Stage> {
        stored
            .and_then(|name| self.stage(name))
            .filter(|stage| stage.live == published)
            .or_else(|| {
                if published {
                    self.first_live()
                } else {
                    self.start_stage()
                }
            })
    }

    /// The stage a pending version stored in `stored` is in (a stage that is not live; the
    /// starting stage when the stored one is not a stage of this set).
    pub fn pending_stage(&self, stored: &str) -> Option<&Stage> {
        self.stage(stored)
            .filter(|stage| !stage.live)
            .or_else(|| self.start_stage())
    }

    /// The problems of the set on its own (keys are document paths).
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        label_problems(&mut errors, "label", &self.label);
        if self.description.chars().count() > MAX_DESCRIPTION_CHARS {
            errors.add(
                "description",
                msg!("kernel-stages-too-long", max = MAX_DESCRIPTION_CHARS),
            );
        }
        if self.stages.is_empty() || self.stages.len() > MAX_STAGES {
            errors.add("stages", msg!("kernel-stages-count", max = MAX_STAGES));
        }
        let mut names = BTreeSet::new();
        for (index, stage) in self.stages.iter().enumerate() {
            if !names.insert(stage.name.as_str()) {
                errors.add(
                    format!("stages.{index}.name"),
                    msg!("kernel-stages-name-used"),
                );
            }
            label_problems(&mut errors, &format!("stages.{index}.label"), &stage.label);
        }
        if !self.stages.iter().any(|stage| stage.live) {
            errors.add("stages", msg!("kernel-stages-needs-live"));
        }
        if !self.stages.iter().any(|stage| !stage.live) {
            errors.add("stages", msg!("kernel-stages-needs-not-live"));
        }
        match self.start_stage() {
            None => {
                errors.add("start", msg!("kernel-stages-not-a-stage"));
            }
            Some(stage) if stage.live => {
                errors.add("start", msg!("kernel-stages-start-live"));
            }
            Some(_) => {}
        }
        if self.moves.len() > MAX_MOVES {
            errors.add(
                "moves",
                msg!("kernel-stages-too-many-moves", max = MAX_MOVES),
            );
        }
        let mut moves = BTreeSet::new();
        for (index, mv) in self.moves.iter().enumerate() {
            let key = format!("moves.{index}");
            if !moves.insert(mv.name.as_str()) {
                errors.add(format!("{key}.name"), msg!("kernel-stages-move-name-used"));
            }
            label_problems(&mut errors, &format!("{key}.label"), &mv.label);
            let to = self.stage(mv.to.as_str());
            if to.is_none() {
                errors.add(format!("{key}.to"), msg!("kernel-stages-not-a-stage"));
            }
            if mv.from.is_empty() {
                errors.add(format!("{key}.from"), msg!("kernel-stages-names-no-stage"));
            }
            let mut seen = BTreeSet::new();
            for from in &mv.from {
                if self.stage(from.as_str()).is_none() {
                    errors.add(
                        format!("{key}.from"),
                        msg!("kernel-stages-from-unknown", stage = from.as_str()),
                    );
                }
                if !seen.insert(from.as_str()) {
                    errors.add(
                        format!("{key}.from"),
                        msg!("kernel-stages-from-twice", stage = from.as_str()),
                    );
                }
                // Staying in a stage that is not live is an ordinary save, never a move.
                if from == &mv.to && to.is_some_and(|stage| !stage.live) {
                    errors.add(format!("{key}.from"), msg!("kernel-stages-stay-live-only"));
                }
            }
        }
        for (key, chosen, live) in [
            ("scheduled_publish", &self.scheduled_publish, true),
            ("scheduled_unpublish", &self.scheduled_unpublish, false),
        ] {
            let Some(name) = chosen else { continue };
            match self.move_named(name.as_str()) {
                None => {
                    errors.add(key, msg!("kernel-stages-not-a-move"));
                }
                Some(mv) => {
                    if self.stage(mv.to.as_str()).is_some_and(|to| to.live != live) {
                        errors.add(
                            key,
                            if live {
                                msg!("kernel-stages-into-live")
                            } else {
                                msg!("kernel-stages-into-not-live")
                            },
                        );
                    }
                }
            }
        }
        if self.subtypes.len() > MAX_SUBTYPES {
            errors.add(
                "subtypes",
                msg!("kernel-stages-too-many-subtypes", max = MAX_SUBTYPES),
            );
        }
        let mut subtypes = BTreeSet::new();
        for subtype in &self.subtypes {
            if !subtypes.insert(subtype.as_str()) {
                errors.add(
                    "subtypes",
                    msg!("kernel-stages-subtype-twice", subtype = subtype.as_str()),
                );
            }
        }
        errors
    }
}

/// Stage set `name` from `data`: unknown keys refused, named like its content.
pub fn parse(name: &str, data: &Value) -> std::result::Result<StageSet, Text> {
    let set: StageSet = serde_json::from_value(data.clone())
        .map_err(|error| Text::from(msg!("kernel-stages-not-a-set", error = error.to_string())))?;
    let own = set.document_name();
    if own != name {
        return Err(msg!("kernel-named-so", name = own).into());
    }
    Ok(set)
}

/// The configuration schema of `stage_set.*`: the document alone.
#[derive(Debug, Clone, Copy, Default)]
pub struct StageSetSchema;

impl ConfigSchema for StageSetSchema {
    fn prefix(&self) -> &str {
        DOCUMENT_PREFIX
    }

    /// The content types a set covers: a renamed one stays covered (sixteenth review G1).
    fn rename_subtype(
        &self,
        name: &str,
        data: &Value,
        rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        if rename.entity_type.as_str() != STAGED_TYPE {
            return None;
        }
        rename
            .in_list_at(data, "subtypes")
            .map(|data| (name.to_owned(), data))
    }

    /// The set's label and description, and the labels of its stages and moves (keyed by
    /// their names).
    fn translatable(&self, _name: &str, data: &Value) -> Vec<corlith_entity::TranslatableText> {
        use corlith_entity::config_translation::pointer;
        let mut members = corlith_entity::Members::new(data);
        members.line("label", pointer(&["label"]), MAX_LABEL_CHARS);
        members.lines(
            "description",
            pointer(&["description"]),
            MAX_DESCRIPTION_CHARS,
        );
        for (list, key) in [("stages", "stages"), ("moves", "moves")] {
            for (index, name) in members.named(&format!("/{list}"), "name") {
                members.line(
                    format!("{key}.{name}.label"),
                    pointer(&[list, &index.to_string(), "label"]),
                    MAX_LABEL_CHARS,
                );
            }
        }
        members.finish()
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        match parse(name, data) {
            Ok(set) => set.problems(),
            Err(problem) => {
                let mut errors = ValidationErrors::new();
                errors.add("", problem);
                errors
            }
        }
    }
}

/// The module: its permission (the routes are the admin module's).
#[derive(Debug, Clone, Copy, Default)]
pub struct StagesModule;

#[async_trait::async_trait]
impl Module for StagesModule {
    fn name(&self) -> &'static str {
        STAGES_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM]
    }

    fn permissions(&self) -> Vec<Permission> {
        permissions()
    }
}

/// The module's permissions (the move permissions are generated from the stored sets).
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(
            STAGES_MODULE,
            STAGES_ADMINISTER,
            msg!("kernel-stages-permission"),
        )
        .description(msg!("kernel-stages-permission-description"))
        .restricted(),
    ]
}

/// The generated permissions of `sets`: one per move.
pub fn move_permissions(sets: &[StageSet]) -> Vec<Permission> {
    sets.iter()
        .flat_map(|set| {
            set.moves.iter().map(move |mv| {
                let to = set
                    .stage(mv.to.as_str())
                    .map_or(mv.to.as_str(), |stage| stage.label.as_str());
                let permission = Permission::new(
                    MOVE_PROVIDER,
                    move_permission(set.name.as_str(), mv.name.as_str()),
                    msg!(
                        "kernel-stages-move-permission",
                        set = set.label.trim(),
                        step = mv.label.trim()
                    ),
                )
                .description(msg!(
                    "kernel-stages-move-permission-description",
                    set = set.label.trim(),
                    to = to.trim()
                ));
                // A move into a live stage publishes: authority only full authority confers
                // (sixteenth review G14).
                if set.stage(mv.to.as_str()).is_some_and(|stage| stage.live) {
                    permission.restricted()
                } else {
                    permission
                }
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------------------

/// The stored stage sets (cached until a change passes the authority gate) and the move
/// permissions declared from them.
#[derive(Debug, Clone)]
pub struct StageService {
    config: ConfigStore,
    bin: CacheBin,
    permissions: Arc<PermissionRegistry>,
    declared: Arc<Mutex<Vec<String>>>,
    translations: crate::language::configuration::ConfigTranslations,
}

impl StageService {
    pub(crate) fn new(
        config: ConfigStore,
        bin: CacheBin,
        permissions: Arc<PermissionRegistry>,
    ) -> Self {
        Self {
            translations: crate::language::configuration::ConfigTranslations::new(
                config.clone(),
                bin.clone(),
            ),
            config,
            bin,
            permissions,
            declared: Arc::default(),
        }
    }

    /// `set` with its labels in the task's language (configuration translation): for what is
    /// shown (an item's stage and moves, the review queue). Never saved, and never what a
    /// decision reads.
    pub async fn shown(&self, set: StageSet) -> StageSet {
        let document = set.document_name();
        self.translations.shown(&document, set).await
    }

    /// The sets stored on `config` that parse (a malformed one is logged and left out).
    async fn load(config: &ConfigStore) -> Result<Vec<StageSet>> {
        let mut sets = Vec::new();
        for (name, data) in config.list(DOCUMENT_PREFIX).await? {
            match parse(&name, &data) {
                Ok(set) => sets.push(set),
                Err(problem) => {
                    tracing::error!(document = %name, %problem, "a stored stage set is malformed; it is left out");
                }
            }
        }
        Ok(sets)
    }

    /// Every stored stage set, cached until a change passes the authority gate (every set
    /// change and import does); the move permissions are declared from them.
    pub async fn sets(&self) -> Result<Vec<StageSet>> {
        let cached = self
            .bin
            .get_or_compute_json("stage_sets", || async {
                Ok(Computed::value(
                    Self::load(&self.config).await?,
                    vec![crate::pages::authority_tag()?],
                ))
            })
            .await;
        let sets = match cached {
            Ok(Some(sets)) => sets,
            Ok(None) => Self::load(&self.config).await?,
            Err(error) => {
                tracing::warn!(%error, "the cache failed; reading the stage sets directly");
                Self::load(&self.config).await?
            }
        };
        self.declare(&sets);
        Ok(sets)
    }

    /// The set content type `subtype` of `entity_type` uses, if any.
    pub async fn for_subtype(
        &self,
        entity_type: &Identifier,
        subtype: &Identifier,
    ) -> Result<Option<StageSet>> {
        if entity_type.as_str() != STAGED_TYPE {
            return Ok(None);
        }
        Ok(self
            .sets()
            .await?
            .into_iter()
            .find(|set| set.subtypes.contains(subtype)))
    }

    /// Set `name`, if stored.
    pub async fn get(&self, name: &str) -> Result<Option<StageSet>> {
        Ok(self
            .sets()
            .await?
            .into_iter()
            .find(|set| set.name.as_str() == name))
    }

    /// Declare the move permissions of `sets`, if they changed since this process last did.
    fn declare(&self, sets: &[StageSet]) {
        let permissions = move_permissions(sets);
        let key: Vec<String> = permissions
            .iter()
            .map(|permission| {
                format!(
                    "{}:{}:{}",
                    permission.id, permission.title, permission.restricted
                )
            })
            .collect();
        let mut declared = self
            .declared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *declared == key {
            return;
        }
        // One atomic replacement: a concurrent check never sees no moves at all, and a
        // declaration that failed is not recorded as made (sixteenth review G25).
        match self
            .permissions
            .replace_provider(MOVE_PROVIDER, permissions)
        {
            Ok(()) => *declared = key,
            Err(error) => tracing::warn!(%error, "could not declare the move permissions"),
        }
    }

    /// Register the save guard ([`guard`]) on `entity.validate`.
    pub(crate) fn register_hooks(&self, hooks: &HookBus) {
        let service = self.clone();
        hooks.register(
            EntityHook::Validate.name(),
            STAGES_MODULE,
            HookBus::DEFAULT_PRIORITY,
            handler_fn(move |payload: Value| {
                let service = service.clone();
                // Asked in the saving task, where the ticket is known.
                let ticket = current_ticket();
                async move { guard(&service, ticket, &payload).await }
            }),
        );
    }
}

// ---------------------------------------------------------------------------------------
// The save guard
// ---------------------------------------------------------------------------------------

/// What a move this module authorised lets one save write: the item (`None`: a new one), the
/// stage its new revision is in and whether that stage is live.
#[derive(Debug, Clone)]
pub(crate) struct Ticket {
    entity: Option<Uuid>,
    stage: String,
    live: bool,
    /// The entity nesting depth the ticket was issued at: only the operation started there
    /// (one level deeper) is the one authorised, not saves its hook handlers make.
    depth: u32,
}

tokio::task_local! {
    static TICKET: Ticket;
}

/// Run the entity operation `work` with a ticket for item `entity` (`None`: the item `work`
/// creates) into `stage`.
pub(crate) async fn with_ticket<F: Future>(
    entity: Option<Uuid>,
    stage: &Stage,
    work: F,
) -> F::Output {
    TICKET
        .scope(
            Ticket {
                entity,
                stage: stage.name.to_string(),
                live: stage.live,
                depth: hook_depth(),
            },
            work,
        )
        .await
}

/// Whether this task is writing item `id` under a ticket, a new item when `new`: a write of
/// the stage engine, whose moves record what they publish. A save its hook handlers make is
/// none (seventy-ninth review BT16).
pub(crate) fn writing_in_stage(id: uuid::Uuid, new: bool) -> bool {
    current_ticket().is_some_and(|ticket| ticket.entity.map_or(new, |entity| entity == id))
}

/// The ticket of the operation being validated, if it is the one it was issued for.
fn current_ticket() -> Option<Ticket> {
    TICKET
        .try_with(|ticket| (hook_depth() == ticket.depth + 1).then(|| ticket.clone()))
        .ok()
        .flatten()
}

/// The `entity.validate` reply for a save of an item of a staged content type: its stage and
/// published state are those a ticket names, or — without a ticket — those it had (a new item:
/// the starting stage, not published). Drafts (working copies) are never written and are not
/// checked here.
async fn guard(service: &StageService, ticket: Option<Ticket>, payload: &Value) -> Result<Value> {
    if payload.get("draft") == Some(&Value::Bool(true)) {
        return Ok(Value::Null);
    }
    let entity: Entity = serde_json::from_value(payload.clone()).map_err(|error| {
        Error::internal(format!("a validate payload is not an entity: {error}"))
    })?;
    let original: Option<Entity> = match payload.get("original") {
        None | Some(Value::Null) => None,
        Some(original) => Some(serde_json::from_value(original.clone()).map_err(|error| {
            Error::internal(format!(
                "a validate payload's original is not an entity: {error}"
            ))
        })?),
    };
    let Some(set) = service
        .for_subtype(&entity.entity_type, &entity.subtype)
        .await?
    else {
        // An item with a pending version is staged whatever its type is called now: no save
        // treats it as unstaged (sixteenth review G1).
        if original
            .as_ref()
            .is_some_and(|original| original.pending.is_some())
        {
            return Ok(json!({ "errors": { "status": [no_set_for_pending()] } }));
        }
        return Ok(Value::Null);
    };
    let ticket = ticket.filter(|ticket| match ticket.entity {
        Some(id) => id == entity.id && original.is_some(),
        None => original.is_none(),
    });
    let allowed = match (&ticket, &original) {
        (Some(ticket), _) => {
            entity.stage.as_deref() == Some(ticket.stage.as_str()) && entity.status == ticket.live
        }
        (None, None) => {
            !entity.status
                && entity
                    .stage
                    .as_deref()
                    .is_none_or(|stage| stage == set.start.as_str())
        }
        (None, Some(original)) => {
            let before = set
                .effective(original.stage.as_deref(), original.status)
                .map(|stage| stage.name.as_str());
            let after = set
                .effective(entity.stage.as_deref(), entity.status)
                .map(|stage| stage.name.as_str());
            // Without a move nothing changes what the public sees of a live item: its title and
            // fields wait for review in a pending version (sixteenth review G5: a plugin's
            // host write, a nested save, any raw save). A delete's removal of references to
            // what it deletes is the one exception: no review can hold it back.
            if original.status
                && payload.get("detaching") != Some(&Value::Bool(true))
                && (entity.title != original.title || entity.fields != original.fields)
            {
                return Ok(json!({ "errors": { "status": [live_needs_review()] } }));
            }
            entity.status == original.status && before == after
        }
    };
    if allowed {
        return Ok(Value::Null);
    }
    Ok(json!({ "errors": { "status": [needs_a_move()] } }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str) -> Identifier {
        Identifier::new(value).expect("valid")
    }

    pub(crate) fn editorial() -> StageSet {
        serde_json::from_value(json!({
            "name": "editorial",
            "label": "Editorial review",
            "stages": [
                { "name": "draft", "label": "Draft" },
                { "name": "in_review", "label": "In review" },
                { "name": "published", "label": "Published", "live": true },
                { "name": "retired", "label": "Retired" }
            ],
            "start": "draft",
            "moves": [
                { "name": "submit", "label": "Submit", "from": ["draft"], "to": "in_review" },
                { "name": "publish", "label": "Publish", "from": ["in_review", "published"],
                  "to": "published", "not_by_author": true },
                { "name": "retire", "label": "Retire", "from": ["published"], "to": "retired",
                  "note_required": true }
            ],
            "subtypes": ["article"],
            "scheduled_publish": "publish",
            "scheduled_unpublish": "retire"
        }))
        .expect("a stage set")
    }

    #[test]
    fn a_valid_set_has_no_problems_and_round_trips() {
        let set = editorial();
        assert!(set.problems().is_empty(), "{:?}", set.problems());
        let schema = StageSetSchema;
        let value = serde_json::to_value(&set).expect("json");
        assert!(
            schema
                .validate("stage_set.editorial", &value, None)
                .is_empty()
        );
        assert!(!schema.validate("stage_set.other", &value, None).is_empty());
        let mut unknown = value.clone();
        unknown["surprise"] = json!(true);
        assert!(
            !schema
                .validate("stage_set.editorial", &unknown, None)
                .is_empty()
        );
        assert_eq!(
            move_permission("editorial", "publish"),
            "stage_move.editorial.publish"
        );
        let ids: Vec<String> = move_permissions(&[set])
            .into_iter()
            .map(|permission| permission.id)
            .collect();
        assert_eq!(
            ids,
            [
                "stage_move.editorial.submit",
                "stage_move.editorial.publish",
                "stage_move.editorial.retire"
            ]
        );
    }

    #[test]
    fn problems_are_found() {
        type Change = Box<dyn Fn(&mut StageSet)>;
        let cases: Vec<(&str, Change)> = vec![
            ("label", Box::new(|set| set.label = " ".into())),
            ("label", Box::new(|set| set.label = "x".repeat(101))),
            ("label", Box::new(|set| set.label = "a\u{7}".into())),
            (
                "description",
                Box::new(|set| set.description = "x".repeat(1001)),
            ),
            ("stages", Box::new(|set| set.stages.clear())),
            (
                "stages",
                Box::new(|set| set.stages.retain(|stage| !stage.live)),
            ),
            (
                "stages",
                Box::new(|set| set.stages.retain(|stage| stage.live)),
            ),
            (
                "stages.1.name",
                Box::new(|set| set.stages[1].name = name("draft")),
            ),
            ("start", Box::new(|set| set.start = name("nowhere"))),
            ("start", Box::new(|set| set.start = name("published"))),
            (
                "moves.1.name",
                Box::new(|set| set.moves[1].name = name("submit")),
            ),
            (
                "moves.0.to",
                Box::new(|set| set.moves[0].to = name("nowhere")),
            ),
            ("moves.0.from", Box::new(|set| set.moves[0].from.clear())),
            (
                "moves.0.from",
                Box::new(|set| set.moves[0].from = vec![name("nowhere")]),
            ),
            (
                "moves.0.from",
                Box::new(|set| set.moves[0].from = vec![name("draft"), name("draft")]),
            ),
            (
                "moves.0.from",
                Box::new(|set| set.moves[0].from = vec![name("in_review")]),
            ),
            (
                "scheduled_publish",
                Box::new(|set| set.scheduled_publish = Some(name("retire"))),
            ),
            (
                "scheduled_publish",
                Box::new(|set| set.scheduled_publish = Some(name("nothing"))),
            ),
            (
                "scheduled_unpublish",
                Box::new(|set| set.scheduled_unpublish = Some(name("publish"))),
            ),
            (
                "subtypes",
                Box::new(|set| set.subtypes = vec![name("a"), name("a")]),
            ),
            (
                "subtypes",
                Box::new(|set| set.subtypes = (0..101).map(|i| name(&format!("b{i}"))).collect()),
            ),
            (
                "moves",
                Box::new(|set| {
                    let template = set.moves[0].clone();
                    set.moves = (0..61)
                        .map(|i| StageMove {
                            name: name(&format!("m{i}")),
                            ..template.clone()
                        })
                        .collect();
                }),
            ),
            (
                "stages",
                Box::new(|set| {
                    let template = set.stages[0].clone();
                    set.stages = (0..21)
                        .map(|i| Stage {
                            name: name(&format!("s{i}")),
                            ..template.clone()
                        })
                        .collect();
                }),
            ),
        ];
        for (key, change) in cases {
            let mut set = editorial();
            change(&mut set);
            let problems = set.problems();
            let found = problems.iter().any(|(field, _)| field.starts_with(key));
            assert!(found, "{key}: {problems:?}");
        }
        // A stage index key: `moves.0.to` above, but staying in the live stage is a move.
        let mut set = editorial();
        set.moves[1].from = vec![name("published")];
        assert!(set.problems().is_empty());
    }

    #[test]
    fn the_effective_stage_follows_the_published_state() {
        let set = editorial();
        let effective = |stored: Option<&str>, published: bool| {
            set.effective(stored, published)
                .map(|stage| stage.name.to_string())
        };
        assert_eq!(
            effective(Some("in_review"), false).as_deref(),
            Some("in_review")
        );
        // A stored stage that disagrees with the published state is not believed.
        assert_eq!(
            effective(Some("in_review"), true).as_deref(),
            Some("published")
        );
        assert_eq!(
            effective(Some("published"), false).as_deref(),
            Some("draft")
        );
        // Items saved before the set applied: by their published state.
        assert_eq!(effective(None, true).as_deref(), Some("published"));
        assert_eq!(effective(None, false).as_deref(), Some("draft"));
        assert_eq!(effective(Some("gone"), false).as_deref(), Some("draft"));
        assert_eq!(
            set.pending_stage("in_review")
                .map(|stage| stage.name.as_str()),
            Some("in_review")
        );
        assert_eq!(
            set.pending_stage("published")
                .map(|stage| stage.name.as_str()),
            Some("draft")
        );
    }
}
