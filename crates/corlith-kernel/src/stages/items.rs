//! Items in stages: what a principal may see and do, and the one place that writes a stage.
//!
//! # Versions
//!
//! An item of a staged content type has a **current** version (the row: what every reader
//! shows) and may have a **pending** one (a newer revision the row does not show). The
//! **latest** version is the pending one when there is one, else the current one; saves and
//! moves act on it. A published item's new version begins in the set's starting stage and waits
//! as the pending version; the published one stays public until a move into a live stage makes
//! the pending version current. A move of the **live** version (taking a published item down,
//! or moving it between live stages) changes the current version and leaves a pending one as
//! it is.
//!
//! # A save
//!
//! [`EntityAccess::stage_save`] decides, for a principal allowed to edit the item, where the
//! saved version goes: without a move it stays in its stage (a published item's first edit
//! begins a pending version in the starting stage); with a move, the move must exist from the
//! version's stage, the principal must hold its permission, give the note it requires, and —
//! for a move under the own-work rule — must not have changed the version's content since it
//! was last live (this save's changes included). Whatever is decided is written with a ticket
//! the save guard ([`super::guard`]) checks, and a move is audited ([`super::ITEM_MOVE`]).
//!
//! # Who sees a pending version
//!
//! Only whoever may view the item **unpublished** ([`EntityAccess::may_view_unpublished`]:
//! role permissions, every `restrict_query` restriction and the access hooks, decided on the
//! item as if it were not published): its values (the edit form, the web API), its stage, its
//! revisions in the revision list and their contents, the review queue. Every public reader
//! (pages, lists, listings, feeds, pieces, search, sitemaps) reads the row, which never holds
//! it.

use std::collections::{BTreeMap, BTreeSet};

use corlith_auth::Principal;
use corlith_core::{Error, Identifier, Message, Result, Text, msg};
use corlith_entity::{Entity, EntityData, EntityQuery, Restriction, Revision, RevisionMeta};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{ITEM_MOVE, MAX_NOTE_CHARS, Stage, StageMove, StageSet, move_permission, with_ticket};
use crate::access::{EntityAccess, EntityEdit, Operation, Target};
use crate::governance::{Governance, Target as AuditTarget};

/// Revisions the own-work rule and the history walk at most.
pub const MAX_WALK: usize = 1000;
/// Entries of an item's history shown at most.
pub const MAX_HISTORY: usize = 100;
/// Items the review queue lists at most.
pub const QUEUE_LIMIT: u32 = 200;

/// Which version of an item a move acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Version {
    /// The pending version when there is one, else the current one.
    #[default]
    Latest,
    /// The current (published) version, leaving a pending one as it is.
    Live,
}

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "" | "latest" => Some(Self::Latest),
            "live" => Some(Self::Live),
            _ => None,
        }
    }
}

/// A move someone asks for: its name and their note.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveRequest {
    pub name: String,
    pub note: String,
}

impl MoveRequest {
    pub fn new(name: impl Into<String>, note: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            note: note.into(),
        }
    }
}

/// A stage as the admin and the web API show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StageView {
    pub name: Identifier,
    pub label: String,
    pub live: bool,
}

impl From<&Stage> for StageView {
    fn from(stage: &Stage) -> Self {
        Self {
            name: stage.name.clone(),
            label: stage.label.clone(),
            live: stage.live,
        }
    }
}

/// A move a principal may make on an item now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MoveView {
    pub name: Identifier,
    pub label: String,
    pub to: StageView,
    pub version: Version,
    pub note_required: bool,
    /// The own-work rule applies and the principal changed the version: they may not make it.
    pub own_work: bool,
}

/// An item's pending version, for whoever may see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PendingView {
    pub revision_id: Uuid,
    pub stage: StageView,
}

/// What a principal sees of an item's stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemStage {
    pub set: Identifier,
    pub set_label: String,
    /// The current version's stage.
    pub stage: StageView,
    /// The pending version: only for whoever may view the item unpublished.
    pub pending: Option<PendingView>,
    /// The revision saves and moves of the latest version name (`If-Match`, `revision_id`):
    /// the pending one when the principal may see it, else the current one.
    pub latest_revision_id: Uuid,
    /// The moves the principal may make now (empty when they may not edit the item).
    pub moves: Vec<MoveView>,
}

/// One entry of an item's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    pub revision_id: Uuid,
    pub at: chrono::DateTime<chrono::Utc>,
    pub author_id: Option<Uuid>,
    /// The stage of the revision this one was made from (`None`: the item's first revision,
    /// or one saved before stages were recorded).
    pub from: Option<StageView>,
    pub to: StageView,
    /// `move` (the stage changed), `save` (it did not) or `created`.
    pub kind: &'static str,
    /// The note, or the revision's log message.
    pub note: String,
    /// The revision is the item's pending version.
    pub pending: bool,
    /// The revision is the item's current version.
    pub current: bool,
}

/// One item of the review queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueItem {
    pub id: Uuid,
    pub subtype: Identifier,
    pub title: String,
    pub language: String,
    pub translation_of: Option<Uuid>,
    pub set: Identifier,
    pub stage: StageView,
    /// The waiting version is the pending one (the item is published meanwhile).
    pub pending: bool,
    pub updated_at: chrono::DateTime<chrono::Utc>,
    pub moves: Vec<MoveView>,
}

/// The stage of the version a save or move of `version` starts from, on `stored`.
fn from_stage<'s>(set: &'s StageSet, stored: &Entity, version: Version) -> Result<&'s Stage> {
    let stage = match (version, &stored.pending) {
        (Version::Latest, Some(pending)) => set.pending_stage(&pending.stage),
        // A published item's next version begins in the starting stage.
        (Version::Latest, None) if stored.status => set.effective(None, false),
        _ => set.effective(stored.stage.as_deref(), stored.status),
    };
    stage.ok_or_else(|| Error::internal("a stored stage set has no starting or live stage"))
}

/// The accounts that changed the content of the version at `start` since it was last live, by
/// walking the revisions it was made from (`revisions`: the item's, any order). `None` when
/// the walk is longer than [`MAX_WALK`] (the own-work rule then fails closed).
fn content_authors(set: &StageSet, revisions: &[Revision], start: Uuid) -> Option<BTreeSet<Uuid>> {
    let by_id: BTreeMap<Uuid, &Revision> = revisions.iter().map(|r| (r.id, r)).collect();
    let is_live = |revision: &Revision| {
        revision
            .stage
            .as_deref()
            .and_then(|stage| set.stage(stage))
            .is_some_and(|stage| stage.live)
            && revision.status
    };
    let mut authors = BTreeSet::new();
    let mut next = by_id.get(&start).copied();
    let mut steps = 0;
    while let Some(revision) = next {
        steps += 1;
        if steps > MAX_WALK {
            return None;
        }
        // Content that was live was approved: the walk ends there.
        if is_live(revision) {
            break;
        }
        let parent = revision.parent_id.and_then(|id| by_id.get(&id).copied());
        let changed = parent.is_none_or(|parent| {
            parent.title != revision.title || parent.fields != revision.fields
        });
        if changed && let Some(author) = revision.author_id {
            authors.insert(author);
        }
        next = parent;
    }
    Some(authors)
}

/// Whether two items' field values are the same content: a field with an empty value (null,
/// `""`, `[]`, or a list of only such items) is the same as no value, as the save stores it.
/// A form sends every field it offers, so a save that changes nothing must not count as a
/// change under the own-work rule.
fn same_values(
    submitted: &serde_json::Map<String, serde_json::Value>,
    stored: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    use serde_json::Value;
    fn empty(value: &Value) -> bool {
        match value {
            Value::Null => true,
            Value::String(text) => text.is_empty(),
            Value::Array(items) => items.iter().all(empty),
            _ => false,
        }
    }
    let kept = |values: &serde_json::Map<String, Value>| -> BTreeMap<String, Value> {
        values
            .iter()
            .filter(|(_, value)| !empty(value))
            .map(|(name, value)| {
                let value = match value {
                    Value::Array(items) => {
                        Value::Array(items.iter().filter(|item| !empty(item)).cloned().collect())
                    }
                    other => other.clone(),
                };
                (name.clone(), value)
            })
            .collect()
    };
    kept(submitted) == kept(stored)
}

/// The revisions of `stored`'s pending version that are not part of its current one: the
/// pending revision and those it was made from, back to the current revision or a live one
/// (every revision but the current one when that walk is longer than [`MAX_WALK`]).
fn pending_chain(stored: &Entity, revisions: &[Revision]) -> BTreeSet<Uuid> {
    let mut chain = BTreeSet::new();
    let Some(pending) = &stored.pending else {
        return chain;
    };
    let by_id: BTreeMap<Uuid, &Revision> = revisions.iter().map(|r| (r.id, r)).collect();
    let mut next = Some(pending.revision_id);
    while let Some(id) = next {
        if id == stored.revision_id || !chain.insert(id) {
            break;
        }
        // Past the bound, fail closed: every revision but the current one is hidden
        // (sixteenth review G13).
        if chain.len() > MAX_WALK {
            return revisions
                .iter()
                .map(|revision| revision.id)
                .filter(|id| *id != stored.revision_id)
                .collect();
        }
        next = by_id
            .get(&id)
            .filter(|revision| !revision.status)
            .and_then(|revision| revision.parent_id);
    }
    chain
}

fn note_problem(mv: &StageMove, note: &str) -> Option<Message> {
    if note.chars().count() > MAX_NOTE_CHARS {
        return Some(msg!("kernel-stages-note-too-long"));
    }
    if note
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Some(msg!("kernel-stages-control-characters"));
    }
    (mv.note_required && note.trim().is_empty()).then(|| msg!("kernel-stages-note-required"))
}

/// Whether `principal` may make `mv` from `from` (permission, the stage it starts from), not
/// counting the note and the own-work rule.
fn offered(set: &StageSet, mv: &StageMove, from: &Stage, principal: &Principal) -> bool {
    mv.from.contains(&from.name)
        && principal.can(&move_permission(set.name.as_str(), mv.name.as_str()))
}

/// A move found possible ([`EntityAccess::check_move`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    /// The revision it acts on.
    pub expected: Uuid,
    pub from: String,
    pub to: String,
}

/// How the latest version of an item reaches the stage a file of it says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Route {
    /// The stage it starts from, once the import's own save is made.
    pub from: String,
    /// The moves to make, in order (empty: it is there).
    pub moves: Vec<String>,
    /// What the file says and an import does not do here (`stage`, `published`).
    pub left: Vec<&'static str>,
}

/// The shortest way from stage `from` to stage `to` by moves `principal` may make itself: never a
/// move that somebody else than the version's author must make, and never through a live stage, so
/// that nothing is published on the way to a stage that is not.
fn way(
    set: &StageSet,
    principal: &Principal,
    from: &Identifier,
    to: &Identifier,
) -> Option<Vec<String>> {
    let mut seen = BTreeSet::from([from.clone()]);
    let mut ways = std::collections::VecDeque::from([(from.clone(), Vec::new())]);
    while let Some((at, way)) = ways.pop_front() {
        if at == *to {
            return Some(way);
        }
        for mv in &set.moves {
            let open = mv.from.contains(&at)
                && !mv.not_by_author
                && principal.can(&move_permission(set.name.as_str(), mv.name.as_str()))
                && (mv.to == *to || set.stage(mv.to.as_str()).is_some_and(|stage| !stage.live));
            if open && seen.insert(mv.to.clone()) {
                let mut longer = way.clone();
                longer.push(mv.name.to_string());
                ways.push_back((mv.to.clone(), longer));
            }
        }
    }
    None
}

/// How the latest version of an item of `set` reaches stage `wanted`, published or not as its file
/// says, by the moves `principal` may make: `stored` is the item (`None`: one still to be made) and
/// `changes` says whether the import saves content first. Refused when no such way leads there.
pub(crate) fn route(
    set: &StageSet,
    principal: &Principal,
    stored: Option<&Entity>,
    changes: bool,
    (wanted, published): (&str, bool),
) -> Result<Route> {
    let refused = |field: &str, why: String| Err(Error::invalid(field, Text::plain(why)));
    let Some(to) = set.stage(wanted) else {
        return refused(
            "stage",
            format!(
                "`{wanted}` is no stage of `{}`, which this type uses",
                set.name
            ),
        );
    };
    if to.live && !published {
        return refused(
            "stage",
            format!("`{wanted}` is a published stage, and the file says `published: false`"),
        );
    }
    let live = stored.is_some_and(|stored| stored.status);
    let mut left = Vec::new();
    // A published item with no version in review, and nothing to save: it is where it is.
    if let Some(stored) = stored
        && stored.status
        && stored.pending.is_none()
        && !changes
    {
        let at = set.effective(stored.stage.as_deref(), true);
        if !to.live || at.is_some_and(|at| at.name == to.name) {
            if !to.live {
                left.push("stage");
            }
            return Ok(Route {
                from: at.map(|at| at.name.to_string()).unwrap_or_default(),
                moves: Vec::new(),
                left,
            });
        }
    }
    let from = match stored {
        Some(stored) => from_stage(set, stored, Version::Latest)?,
        None => set
            .effective(None, false)
            .ok_or_else(|| Error::internal("a stored stage set has no starting stage"))?,
    };
    if published && !live && !to.live {
        // Its version in review is what the file holds; the published one is not in it.
        left.push("published");
    }
    match way(set, principal, &from.name, &to.name) {
        Some(moves) => Ok(Route {
            from: from.name.to_string(),
            moves,
            left,
        }),
        None => refused(
            "stage",
            format!(
                "no moves you may make yourself lead from stage `{}` to `{wanted}`: import the item without `stage`, or have it moved there",
                from.name
            ),
        ),
    }
}

/// The stage the latest version of `stored` is in.
pub(crate) fn latest_stage(set: &StageSet, stored: &Entity) -> Option<String> {
    match &stored.pending {
        Some(pending) => set.pending_stage(&pending.stage),
        None => set.effective(stored.stage.as_deref(), stored.status),
    }
    .map(|stage| stage.name.to_string())
}

impl EntityAccess {
    /// Whether `principal` may view `entity` (as stored) as if it were not published: what
    /// seeing its pending version needs (see the module documentation).
    pub async fn may_view_unpublished(
        &self,
        principal: &Principal,
        entity: &Entity,
    ) -> Result<bool> {
        let mut unpublished = entity.clone();
        unpublished.status = false;
        self.allows(principal, Operation::View, &Target::entity(&unpublished))
            .await
    }

    /// The stage set of `entity`'s content type, if it has one (an item with a pending version
    /// and no set is an error: [`EntityAccess::staged_item`]).
    pub async fn stage_set_of(&self, entity: &Entity) -> Result<Option<StageSet>> {
        self.staged_item(entity).await
    }

    /// The moves `principal` may make on `stored` now, for `version`.
    async fn moves_for(
        &self,
        principal: &Principal,
        set: &StageSet,
        stored: &Entity,
        version: Version,
    ) -> Result<Vec<MoveView>> {
        let from = from_stage(set, stored, version)?;
        let candidates: Vec<&StageMove> = set
            .moves
            .iter()
            .filter(|mv| offered(set, mv, from, principal))
            .collect();
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let authors = if candidates.iter().any(|mv| mv.not_by_author) {
            self.authors_of(set, stored, version).await?
        } else {
            Some(BTreeSet::new())
        };
        Ok(candidates
            .into_iter()
            .filter_map(|mv| {
                let to = set.stage(mv.to.as_str())?;
                // A move of the live version takes it down; moves into a live stage are the
                // latest version's.
                if version == Version::Live && to.live {
                    return None;
                }
                let own_work = mv.not_by_author
                    && authors.as_ref().is_none_or(|authors| {
                        principal
                            .user_id()
                            .is_none_or(|account| authors.contains(&account))
                    });
                Some(MoveView {
                    name: mv.name.clone(),
                    label: mv.label.clone(),
                    to: StageView::from(to),
                    version,
                    note_required: mv.note_required,
                    own_work,
                })
            })
            .collect())
    }

    /// The content authors of `stored`'s `version` since it was last live (`None`: too long
    /// a history to tell).
    async fn authors_of(
        &self,
        set: &StageSet,
        stored: &Entity,
        version: Version,
    ) -> Result<Option<BTreeSet<Uuid>>> {
        let start = match version {
            Version::Latest => stored.latest_revision_id(),
            Version::Live => stored.revision_id,
        };
        // A published item's next version starts from the live content: nobody changed it yet.
        if version == Version::Latest && stored.pending.is_none() && stored.status {
            return Ok(Some(BTreeSet::new()));
        }
        let revisions = self.entity_service().revisions(stored.id).await?;
        Ok(content_authors(set, &revisions, start))
    }

    /// What `principal` sees of `stored`'s stage (`None`: its content type has no stage set).
    /// The caller has decided that `principal` may view the item.
    pub async fn item_stage(
        &self,
        principal: &Principal,
        stored: &Entity,
    ) -> Result<Option<ItemStage>> {
        let Some(set) = self.stage_set_of(stored).await? else {
            return Ok(None);
        };
        // What is shown of it in the request's language: its labels translated (the decisions
        // below read names, never labels).
        let set = match self.stages() {
            Some(stages) => stages.shown(set).await,
            None => set,
        };
        let current = set
            .effective(stored.stage.as_deref(), stored.status)
            .ok_or_else(|| Error::internal("a stored stage set has no starting or live stage"))?;
        let sees_pending = match &stored.pending {
            Some(_) => self.may_view_unpublished(principal, stored).await?,
            None => true,
        };
        let pending =
            match (&stored.pending, sees_pending) {
                (Some(pending), true) => Some(PendingView {
                    revision_id: pending.revision_id,
                    stage: StageView::from(set.pending_stage(&pending.stage).ok_or_else(|| {
                        Error::internal("a stored stage set has no starting stage")
                    })?),
                }),
                _ => None,
            };
        let editable = self
            .allows(principal, Operation::Update, &Target::entity(stored))
            .await?;
        let mut moves = Vec::new();
        if editable && sees_pending {
            moves.extend(
                self.moves_for(principal, &set, stored, Version::Latest)
                    .await?,
            );
            if stored.status {
                moves.extend(
                    self.moves_for(principal, &set, stored, Version::Live)
                        .await?,
                );
            }
        }
        Ok(Some(ItemStage {
            set: set.name.clone(),
            set_label: set.label.clone(),
            stage: StageView::from(current),
            latest_revision_id: if sees_pending {
                stored.latest_revision_id()
            } else {
                stored.revision_id
            },
            pending,
            moves,
        }))
    }

    /// The revisions of `stored` that `principal` may not see: its pending version's, unless
    /// they may view the item unpublished.
    pub async fn hidden_revisions(
        &self,
        principal: &Principal,
        stored: &Entity,
        revisions: &[Revision],
    ) -> Result<BTreeSet<Uuid>> {
        if stored.pending.is_none() || self.may_view_unpublished(principal, stored).await? {
            return Ok(BTreeSet::new());
        }
        Ok(pending_chain(stored, revisions))
    }

    /// The latest version of `id` for `principal` to edit: loaded for update, and its pending
    /// version only if they may view the item unpublished (refused otherwise: a save would
    /// have to name it). Returns the stored row and the latest version.
    pub async fn load_latest(&self, principal: &Principal, id: Uuid) -> Result<(Entity, Entity)> {
        let stored = self.load(principal, id, Operation::Update).await?;
        if stored.pending.is_none() {
            return Ok((stored.clone(), stored));
        }
        if !self.may_view_unpublished(principal, &stored).await? {
            return Err(newer_version_hidden());
        }
        let latest = self.entity_service().latest(&stored).await?;
        Ok((stored, latest))
    }

    /// The history of `stored` (newest first, at most [`MAX_HISTORY`] entries): its revisions
    /// with their stages, without those `principal` may not see. The caller has decided that
    /// `principal` may edit the item (the revision list's rule).
    pub async fn stage_history(
        &self,
        principal: &Principal,
        stored: &Entity,
    ) -> Result<Vec<HistoryEntry>> {
        let Some(set) = self.stage_set_of(stored).await? else {
            return Ok(Vec::new());
        };
        let revisions = self.entity_service().revisions(stored.id).await?;
        let hidden = self.hidden_revisions(principal, stored, &revisions).await?;
        let by_id: BTreeMap<Uuid, &Revision> = revisions.iter().map(|r| (r.id, r)).collect();
        let view = |revision: &Revision| {
            set.effective(revision.stage.as_deref(), revision.status)
                .map(StageView::from)
        };
        let pending = stored.pending.as_ref().map(|pending| pending.revision_id);
        Ok(revisions
            .iter()
            .filter(|revision| !hidden.contains(&revision.id))
            .take(MAX_HISTORY)
            .filter_map(|revision| {
                let to = view(revision)?;
                let parent = revision.parent_id.and_then(|id| by_id.get(&id).copied());
                let from = parent.and_then(view);
                let kind = match &from {
                    None if revision.parent_id.is_none() => "created",
                    Some(from) if from.name == to.name => "save",
                    _ => "move",
                };
                Some(HistoryEntry {
                    revision_id: revision.id,
                    at: revision.created_at,
                    author_id: revision.author_id,
                    from,
                    to,
                    kind,
                    note: revision.log.clone(),
                    pending: Some(revision.id) == pending,
                    current: revision.id == stored.revision_id,
                })
            })
            .collect())
    }

    /// `set` as a refusal names its stages and moves: in the request's language.
    async fn named(&self, set: &StageSet) -> StageSet {
        match self.stages() {
            Some(stages) => stages.shown(set.clone()).await,
            None => set.clone(),
        }
    }

    /// Check that `principal` may make `request` on `stored`'s `version` (from stage `from`):
    /// the move exists from there, its permission is held, its note is given, and under the
    /// own-work rule the principal did not change the version (`changes`: this save changes
    /// its content). Returns the move and the stage it leads to.
    #[allow(clippy::too_many_arguments)]
    async fn authorize_move<'s>(
        &self,
        principal: &Principal,
        set: &'s StageSet,
        stored: &Entity,
        version: Version,
        from: &Stage,
        request: &MoveRequest,
        changes: bool,
    ) -> Result<(&'s StageMove, &'s Stage)> {
        let mv = set
            .move_named(request.name.trim())
            .ok_or_else(|| Error::invalid("move", msg!("kernel-stages-not-this-items-move")))?;
        let to = set
            .stage(mv.to.as_str())
            .ok_or_else(|| Error::internal("a stored move leads to no stage"))?;
        let step = |named: &StageSet| {
            let shown = named.move_named(mv.name.as_str()).unwrap_or(mv);
            shown.label.trim().to_owned()
        };
        if !mv.from.contains(&from.name) {
            let named = self.named(set).await;
            let from = named.stage(from.name.as_str()).unwrap_or(from);
            return Err(Error::invalid(
                "move",
                msg!(
                    "kernel-stages-cannot-from",
                    step = step(&named),
                    from = from.label.trim()
                ),
            ));
        }
        if version == Version::Live && to.live {
            return Err(Error::invalid("move", msg!("kernel-stages-live-on-latest")));
        }
        if !principal.can(&move_permission(set.name.as_str(), mv.name.as_str())) {
            return Err(if principal.is_authenticated() {
                Error::access_denied(
                    Text::from(msg!(
                        "kernel-stages-may-not-make-move",
                        step = step(&self.named(set).await)
                    ))
                    .current(),
                )
            } else {
                Error::Unauthenticated
            });
        }
        if let Some(problem) = note_problem(mv, &request.note) {
            return Err(Error::invalid("note", problem));
        }
        if mv.not_by_author {
            let account = principal.user_id();
            let authors = self.authors_of(set, stored, version).await?;
            let own = changes
                || account.is_none()
                || authors.is_none_or(|authors| {
                    account.is_some_and(|account| authors.contains(&account))
                });
            if own {
                return Err(Error::access_denied(
                    Text::from(msg!(
                        "kernel-stages-someone-else-moves",
                        step = step(&self.named(set).await)
                    ))
                    .current(),
                ));
            }
        }
        Ok((mv, to))
    }

    /// A save no principal makes (a plugin's host write) of stored item `current`, edited at
    /// `expected` (its row's or its latest revision), to `data`. An item of a staged content
    /// type whose row is live is not changed: the title and fields of `data` over its latest
    /// version become a pending version in the set's starting stage, which waits for review
    /// like any other change (sixteenth review G5). `None` for every other item: the caller
    /// saves it as usual (the save guard keeps its stage and published state).
    pub(crate) async fn save_unattended(
        &self,
        current: &Entity,
        expected: Uuid,
        data: EntityData,
        meta: RevisionMeta,
    ) -> Result<Option<Entity>> {
        let Some(set) = self.staged_item(current).await? else {
            return Ok(None);
        };
        if !current.status {
            return Ok(None);
        }
        let latest_id = current.latest_revision_id();
        if expected != current.revision_id && expected != latest_id {
            return Err(Error::conflict(
                Text::from(msg!("kernel-stages-changed", id = current.id.to_string())).current(),
            ));
        }
        let start = set
            .stage(set.start.as_str())
            .ok_or_else(|| Error::internal("a stage set has its starting stage"))?;
        let mut next = self.entity_service().latest(current).await?.data();
        next.title = data.title;
        next.fields = data.fields;
        next.status = start.live;
        let write = self.entity_service().save_pending(
            current.id,
            latest_id,
            next,
            start.name.to_string(),
            meta,
        );
        with_ticket(Some(current.id), start, write).await.map(Some)
    }

    /// Save `edit` of item `stored` (loaded for update by `principal`) whose content type uses
    /// `set`, as the latest version edited at `expected_latest`, with an optional move (see
    /// the module documentation). `log` is the revision's message when no note is given.
    /// Returns the version written (the item's row, or its pending version).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn stage_save(
        &self,
        principal: &Principal,
        stored: Entity,
        set: &StageSet,
        expected_latest: Uuid,
        edit: EntityEdit,
        request: Option<&MoveRequest>,
        log: &str,
    ) -> Result<Entity> {
        if expected_latest != stored.latest_revision_id() {
            return Err(Error::conflict(
                Text::from(msg!("kernel-stages-changed", id = stored.id.to_string())).current(),
            ));
        }
        if stored.pending.is_some() && !self.may_view_unpublished(principal, &stored).await? {
            return Err(newer_version_hidden());
        }
        let latest = self.entity_service().latest(&stored).await?;
        let subtype = self
            .entity_service()
            .subtypes()
            .get(&stored.entity_type, &stored.subtype)
            .await?;
        let hidden = self.hidden_fields(principal, &stored, &subtype).await?;
        let mut data = latest.data();
        crate::access::merge_edit(&mut data, edit, &hidden);
        let changes = data.title != latest.title || !same_values(&data.fields, &latest.fields);
        let from = from_stage(set, &stored, Version::Latest)?;
        let (mv, to) = match request {
            None => (None, from),
            Some(request) => {
                let (mv, to) = self
                    .authorize_move(
                        principal,
                        set,
                        &stored,
                        Version::Latest,
                        from,
                        request,
                        changes,
                    )
                    .await?;
                (Some(mv), to)
            }
        };
        data.status = to.live;
        self.check_version_publish(principal, &stored, to.live)
            .await?;
        let meta = crate::revisions::meta(principal, revision_log(log, mv, to, request));
        let entities = self.entity_service();
        let stage = Some(to.name.to_string());
        let id = stored.id;
        let write = async {
            match (&stored.pending, to.live, stored.status) {
                (Some(pending), true, _) => {
                    entities
                        .promote(id, pending.revision_id, data, stage, meta)
                        .await
                }
                (Some(_), false, _) | (None, false, true) => {
                    entities
                        .save_pending(id, expected_latest, data, to.name.to_string(), meta)
                        .await
                }
                (None, _, _) => {
                    entities
                        .update_in_stage(id, stored.revision_id, data, stage, meta)
                        .await
                }
            }
        };
        let saved = with_ticket(Some(id), to, crate::text::as_author(principal, write)).await?;
        if mv.is_some() {
            self.record_move(principal, &saved, set, Version::Latest, request)
                .await;
        }
        Ok(saved)
    }

    /// Create an item of a staged content type: in the starting stage, or — with a move — in
    /// the stage the move leads to, if `principal` may make it from the starting stage (the
    /// creator wrote the version: a move under the own-work rule is someone else's).
    pub(crate) async fn stage_create(
        &self,
        principal: &Principal,
        set: &StageSet,
        new: corlith_entity::NewEntity,
        request: Option<&MoveRequest>,
        log: &str,
    ) -> Result<Entity> {
        let start = set
            .effective(None, false)
            .ok_or_else(|| Error::internal("a stored stage set has no starting stage"))?;
        let mut new = new;
        if new.data.status && request.is_none() {
            return Err(Error::invalid("published", super::needs_a_move()));
        }
        let (mv, to) = match request {
            None => (None, start),
            Some(request) => {
                let placeholder = Entity {
                    id: Uuid::nil(),
                    entity_type: new.entity_type.clone(),
                    subtype: new.subtype.clone(),
                    title: String::new(),
                    status: false,
                    owner_id: principal.user_id(),
                    language: new.data.language.clone(),
                    fields: serde_json::Map::new(),
                    revision_id: Uuid::nil(),
                    created_at: chrono::Utc::now(),
                    updated_at: chrono::Utc::now(),
                    translation_of: None,
                    stage: None,
                    pending: None,
                };
                let (mv, to) = self
                    .authorize_move(
                        principal,
                        set,
                        &placeholder,
                        Version::Latest,
                        start,
                        request,
                        true,
                    )
                    .await?;
                (Some(mv), to)
            }
        };
        new.data.status = to.live;
        new.stage = Some(to.name.to_string());
        let meta = crate::revisions::meta(principal, revision_log(log, mv, to, request));
        let entities = self.entity_service();
        let created = with_ticket(
            None,
            to,
            crate::text::as_author(principal, entities.create(new, meta)),
        )
        .await?;
        if mv.is_some() {
            self.record_move(principal, &created, set, Version::Latest, request)
                .await;
        }
        Ok(created)
    }

    /// Make move `request` on `version` of item `id` without changing its content: the latest
    /// version (as a save of its own values: [`stage_save`](Self::stage_save)), or the live one
    /// (a new current revision of the live values in the move's stage; a pending version is
    /// left as it is). `expected` is the revision the principal saw: the latest one, or the
    /// current one for the live version.
    pub async fn make_move(
        &self,
        principal: &Principal,
        id: Uuid,
        expected: Uuid,
        version: Version,
        request: &MoveRequest,
    ) -> Result<Entity> {
        let stored = self.load(principal, id, Operation::Update).await?;
        let set = self
            .stage_set_of(&stored)
            .await?
            .ok_or_else(|| Error::invalid("move", msg!("kernel-stages-no-stages")))?;
        match version {
            Version::Latest => {
                let latest = self.entity_service().latest(&stored).await?;
                let edit = EntityEdit {
                    title: latest.title.clone(),
                    published: latest.status,
                    fields: latest.fields.clone(),
                };
                self.stage_save(principal, stored, &set, expected, edit, Some(request), "")
                    .await
            }
            Version::Live => {
                if expected != stored.revision_id {
                    return Err(Error::conflict(
                        Text::from(msg!("kernel-stages-changed", id = id.to_string())).current(),
                    ));
                }
                let from = from_stage(&set, &stored, Version::Live)?;
                let (mv, to) = self
                    .authorize_move(
                        principal,
                        &set,
                        &stored,
                        Version::Live,
                        from,
                        request,
                        false,
                    )
                    .await?;
                let mut data = stored.data();
                data.status = to.live;
                self.check_version_publish(principal, &stored, to.live)
                    .await?;
                let meta = crate::revisions::meta(
                    principal,
                    revision_log("", Some(mv), to, Some(request)),
                );
                let entities = self.entity_service();
                let saved = with_ticket(
                    Some(id),
                    to,
                    crate::text::as_author(
                        principal,
                        entities.update_in_stage(
                            id,
                            stored.revision_id,
                            data,
                            Some(to.name.to_string()),
                            meta,
                        ),
                    ),
                )
                .await?;
                self.record_move(principal, &saved, &set, Version::Live, Some(request))
                    .await;
                Ok(saved)
            }
        }
    }

    /// Check that `principal` may make `request` on `version` of item `id`, as
    /// [`make_move`](Self::make_move) will: the revision it would act on, the stage it starts from
    /// and the one it leads to. Nothing is written.
    pub(crate) async fn check_move(
        &self,
        principal: &Principal,
        id: Uuid,
        version: Version,
        request: &MoveRequest,
    ) -> Result<Step> {
        let stored = self.load(principal, id, Operation::Update).await?;
        let set = self
            .stage_set_of(&stored)
            .await?
            .ok_or_else(|| Error::invalid("move", msg!("kernel-stages-no-stages")))?;
        let expected = match version {
            Version::Latest => {
                if stored.pending.is_some()
                    && !self.may_view_unpublished(principal, &stored).await?
                {
                    return Err(newer_version_hidden());
                }
                stored.latest_revision_id()
            }
            Version::Live if stored.status => stored.revision_id,
            Version::Live => {
                return Err(Error::invalid(
                    "move",
                    Text::plain("the item is not published"),
                ));
            }
        };
        let from = from_stage(&set, &stored, version)?;
        let (_, to) = self
            .authorize_move(principal, &set, &stored, version, from, request, false)
            .await?;
        self.check_version_publish(principal, &stored, to.live)
            .await?;
        Ok(Step {
            expected,
            from: from.name.to_string(),
            to: to.name.to_string(),
        })
    }

    /// Audit a move (after its write: a failure to record is logged, the move stands, as the
    /// history in the revisions records it anyway). The record names the item, its stage set and
    /// the revision, never the move or the stages: an item's stage is shown only to whoever may
    /// view it unpublished (see the module documentation), in its history, while the record is
    /// read by every holder of `audit.view` (twenty-ninth review V1).
    async fn record_move(
        &self,
        principal: &Principal,
        saved: &Entity,
        set: &StageSet,
        version: Version,
        request: Option<&MoveRequest>,
    ) {
        let summary = json!({
            "set": set.name,
            "version": version,
            "revision": saved.revision_id,
            "noted": request.is_some_and(|request| !request.note.trim().is_empty()),
        });
        if let Err(error) = record(self.governance(), principal, saved.item_id(), summary).await {
            tracing::error!(%error, item = %saved.id, "a stage move could not be audited");
        }
    }

    /// The review queue of `principal`: items whose latest version waits in a stage that is not
    /// live and from which they may make a move, that they may edit and see (at most
    /// [`QUEUE_LIMIT`], most recently changed first).
    pub async fn review_queue(&self, principal: &Principal) -> Result<Vec<QueueItem>> {
        let Some(stages) = self.stages() else {
            return Ok(Vec::new());
        };
        let mut queue = Vec::new();
        for set in stages.sets().await? {
            let waiting: Vec<String> = set
                .stages
                .iter()
                .filter(|stage| !stage.live)
                .filter(|stage| {
                    set.moves
                        .iter()
                        .any(|mv| offered(&set, mv, stage, principal))
                })
                .map(|stage| stage.name.to_string())
                .collect();
            if waiting.is_empty() || set.subtypes.is_empty() {
                continue;
            }
            let query = EntityQuery::new(Identifier::new(super::STAGED_TYPE)?)
                .every_row()
                .subtypes(set.subtypes.iter().cloned())
                .restrict(Restriction::AnyOf(vec![
                    Restriction::PendingStages(waiting.clone()),
                    Restriction::AllOf(vec![
                        Restriction::Status(false),
                        Restriction::Stages(waiting.clone()),
                    ]),
                ]))
                .sort(
                    corlith_entity::SortKey::UpdatedAt,
                    corlith_entity::Direction::Desc,
                )
                .limit(QUEUE_LIMIT);
            let page = self.query(principal, query).await?;
            for row in page.items {
                if queue.len() >= QUEUE_LIMIT as usize {
                    break;
                }
                let stored = self.entity_service().get_raw(row.id).await?;
                if !self
                    .allows(principal, Operation::Update, &Target::entity(&stored))
                    .await?
                {
                    continue;
                }
                let Some(state) = self.item_stage(principal, &stored).await? else {
                    continue;
                };
                let (stage, pending, title) = match &state.pending {
                    Some(pending) => {
                        let latest = self.entity_service().latest(&stored).await?;
                        (pending.stage.clone(), true, latest.title)
                    }
                    // A pending version the principal may not see is not theirs to review.
                    None if stored.pending.is_some() => continue,
                    None => (state.stage.clone(), false, stored.title.clone()),
                };
                if stage.live {
                    continue;
                }
                queue.push(QueueItem {
                    id: stored.id,
                    subtype: stored.subtype.clone(),
                    title,
                    language: stored.language.clone(),
                    translation_of: stored.translation_of,
                    set: set.name.clone(),
                    stage,
                    pending,
                    updated_at: stored.updated_at,
                    moves: state
                        .moves
                        .into_iter()
                        .filter(|mv| mv.version == Version::Latest)
                        .collect(),
                });
            }
        }
        queue.sort_by_key(|item| std::cmp::Reverse(item.updated_at));
        Ok(queue)
    }
}

/// The refusal of a save whose newer version the principal may not see.
fn newer_version_hidden() -> Error {
    Error::access_denied(Text::from(msg!("kernel-stages-newer-hidden")).current())
}

/// The log message of a staged save: the note, else for a move "Moved to <stage>", else `log`.
fn revision_log(
    log: &str,
    mv: Option<&StageMove>,
    to: &Stage,
    request: Option<&MoveRequest>,
) -> String {
    let note = request.map(|request| request.note.trim()).unwrap_or("");
    if !note.is_empty() {
        return note.to_owned();
    }
    match mv {
        Some(_) => format!("Moved to {}", to.label.trim()),
        None => log.to_owned(),
    }
}

/// An audit record of a move of item `item` by `principal`, under the authority gate's lock.
async fn record(
    governance: &Governance,
    principal: &Principal,
    item: Uuid,
    summary: serde_json::Value,
) -> Result<()> {
    let lock = governance.lock().await?;
    lock.record(
        &crate::governance::author_of(principal),
        ITEM_MOVE,
        AuditTarget::of("content", item.hyphenated().to_string()),
        summary,
    )
    .await?;
    lock.release().await
}

/// A move request read from form or API input: `move` (a name; empty: none) and `note`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MoveInput {
    #[serde(default, rename = "move")]
    pub name: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

impl MoveInput {
    /// The request, if a move was named.
    pub fn request(&self) -> Option<MoveRequest> {
        let name = self.name.as_deref().map(str::trim).unwrap_or("");
        (!name.is_empty()).then(|| MoveRequest::new(name, self.note.clone().unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, Value};

    fn revision(
        id: Uuid,
        parent: Option<Uuid>,
        stage: &str,
        status: bool,
        title: &str,
        author: Option<Uuid>,
    ) -> Revision {
        Revision {
            id,
            entity_id: Uuid::nil(),
            title: title.into(),
            status,
            fields: Map::new(),
            author_id: author,
            log: String::new(),
            created_at: chrono::Utc::now(),
            stage: Some(stage.into()),
            parent_id: parent,
            attribution: None,
            recorded_at: None,
            hash: None,
            previous_hash: None,
            seq: None,
        }
    }

    /// G13 (sixteenth review): past the walk's bound, the pending chain fails closed — every
    /// revision but the current one is hidden, not just the newest thousand.
    #[test]
    fn hidden_revisions_fail_closed_on_long_chains() {
        let current = Uuid::now_v7();
        let mut revisions = vec![revision(current, None, "published", true, "Live", None)];
        let mut parent = current;
        for _ in 0..(MAX_WALK + 2) {
            let id = Uuid::now_v7();
            revisions.push(revision(id, Some(parent), "draft", false, "Pending", None));
            parent = id;
        }
        let mut stored: Entity = serde_json::from_value(json!({
            "id": Uuid::nil(), "entity_type": "content", "subtype": "report", "title": "Live",
            "status": true, "owner_id": null, "language": "en", "fields": {},
            "revision_id": current, "created_at": chrono::Utc::now(),
            "updated_at": chrono::Utc::now(), "stage": "published",
        }))
        .expect("entity");
        stored.pending = Some(corlith_entity::Pending {
            revision_id: parent,
            stage: "draft".into(),
        });
        let hidden = pending_chain(&stored, &revisions);
        assert_eq!(hidden.len(), revisions.len() - 1);
        assert!(!hidden.contains(&current));
        // The first pending revision, the furthest from the newest, is hidden too.
        assert!(hidden.contains(&revisions[1].id));
    }

    /// Exploit: an import moves an item only by moves its principal holds, never by one somebody
    /// else must make, and never through a published stage on the way to another.
    #[test]
    fn a_route_takes_only_the_moves_one_may_make() {
        let set: StageSet = serde_json::from_value(json!({
            "name": "editorial", "label": "Editorial", "start": "draft", "subtypes": ["report"],
            "stages": [
                { "name": "draft", "label": "Draft" },
                { "name": "review", "label": "Review" },
                { "name": "approved", "label": "Approved" },
                { "name": "published", "label": "Published", "live": true },
                { "name": "archived", "label": "Archived" }
            ],
            "moves": [
                { "name": "submit", "label": "Submit", "from": ["draft"], "to": "review" },
                { "name": "approve", "label": "Approve", "from": ["review"], "to": "approved", "not_by_author": true },
                { "name": "direct", "label": "Publish", "from": ["review"], "to": "published" },
                { "name": "archive", "label": "Archive", "from": ["published"], "to": "archived" }
            ]
        }))
        .expect("a stage set");
        let holding = |moves: &[&str]| {
            Principal::anonymous(moves.iter().map(|name| move_permission("editorial", name)))
        };
        let all = holding(&["submit", "approve", "direct", "archive"]);
        let to = |principal: &Principal, stage: &str, published: bool| {
            route(&set, principal, None, true, (stage, published)).map(|route| route.moves)
        };
        assert_eq!(to(&all, "review", false).expect("a way"), ["submit"]);
        assert_eq!(
            to(&all, "published", true).expect("a way"),
            ["submit", "direct"]
        );
        assert!(to(&holding(&["submit"]), "published", true).is_err());
        assert!(to(&holding(&["direct"]), "published", true).is_err());
        assert!(to(&all, "approved", false).is_err(), "somebody else's");
        assert!(to(&all, "archived", false).is_err(), "through a live stage");
        assert!(to(&all, "published", false).is_err(), "said not published");
    }

    /// Exploit: the plan of a move refuses all that the move itself refuses, so that no dry run
    /// and no request in the approval inbox promises more. Each rule alone, against a principal who
    /// has everything else; nothing is written.
    #[corlith_db::test]
    async fn a_planned_move_is_refused_as_the_move_would_be(db: corlith_db::Db) {
        let app = crate::AppBuilder::testing(db).build().await.expect("built");
        let ctx = app.context();
        let ident = |name: &str| corlith_core::Identifier::new(name).expect("a name");
        let by = crate::governance::Actor::system();
        let french =
            json!({ "code": "fr", "name": "Français", "direction": "ltr", "enabled": true });
        let mut settings = ctx.languages.settings().await.expect("languages");
        settings
            .languages
            .push(serde_json::from_value(french).expect("a language"));
        crate::language::save_settings(ctx, &by, settings)
            .await
            .expect("saved");
        for name in ["report", "plain"] {
            let subtype = corlith_entity::Subtype::new(ident("content"), ident(name), name);
            ctx.entity_access
                .create_subtype(&by, subtype)
                .await
                .expect("a type");
        }
        let set = json!({
            "name": "desk", "label": "Desk", "start": "draft", "subtypes": ["report"],
            "stages": [
                { "name": "draft", "label": "Draft" },
                { "name": "published", "label": "Published", "live": true },
                { "name": "featured", "label": "Featured", "live": true }
            ],
            "moves": [
                { "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" },
                { "name": "feature", "label": "Feature", "from": ["published"], "to": "featured" },
                { "name": "withdraw", "label": "Withdraw", "from": ["published"], "to": "draft" }
            ]
        });
        let set = serde_json::from_value(set).expect("a stage set");
        crate::stages::config::save(ctx, &by, set, true)
            .await
            .expect("saved");
        let admin = Principal {
            is_admin: true,
            ..Principal::default()
        };
        let access = &ctx.entity_access;
        let edit = |title: &str| EntityEdit {
            title: title.to_owned(),
            published: false,
            fields: Map::new(),
        };
        let make = async |subtype: &str| {
            access
                .create(&admin, ident("content"), ident(subtype), edit("One"))
                .await
                .expect("made")
        };
        let holding = |permissions: &[&str]| {
            let moves =
                ["publish", "feature", "withdraw"].map(|name| move_permission("desk", name));
            let given = permissions.iter().map(|one| (*one).to_owned());
            Principal::anonymous(given.chain(moves))
        };
        let views = ["content.view_published", "content.view_unpublished"];
        let editor = holding(&[&views[..], &["content.report.edit_any"]].concat());
        let plan = async |principal: &Principal, id, version, name: &str| {
            let request = MoveRequest::new(name, "");
            access.check_move(principal, id, version, &request).await
        };
        let says = |refused: Result<Step>, what: &str| {
            let said = format!("{:?}", refused.map(|step| step.to).expect_err(what));
            assert!(said.contains(what), "{what}: {said}");
        };

        let item = make("report").await;
        let step = plan(&editor, item.id, Version::Latest, "publish").await;
        assert_eq!(step.expect("one may").to, "published");
        // Who may not change the item; who may not make the move.
        plan(&holding(&views), item.id, Version::Latest, "publish")
            .await
            .map(|step| step.to)
            .expect_err("no right to change the item");
        let no_move = [&views[..], &["content.report.edit_any"]].concat();
        plan(
            &Principal::anonymous(no_move),
            item.id,
            Version::Latest,
            "publish",
        )
        .await
        .map(|step| step.to)
        .expect_err("no right to make the move");
        // A type without stages, and an item that is not up.
        let plain = make("plain").await;
        let refused = plan(&admin, plain.id, Version::Latest, "publish").await;
        says(refused, "kernel-stages-no-stages");
        let refused = plan(&editor, item.id, Version::Live, "publish").await;
        says(refused, "not published");

        // A translation is not published before its item by somebody who may not change the item.
        let translation = access
            .create_translation(&admin, item.id, "fr", edit("Un"))
            .await
            .expect("translated");
        let translate = ["content.report.translate_any", "language.fr.translate"];
        let translator = holding(&[&views[..], &translate].concat());
        let refused = plan(&translator, translation.id, Version::Latest, "publish").await;
        let why = msg!("kernel-access-publish-translation");
        says(refused, &Text::from(why).current());
        plan(&editor, translation.id, Version::Latest, "publish")
            .await
            .expect("who may change the item");

        // Up, with a newer version.
        let publish = MoveRequest::new("publish", "");
        let up = access
            .make_move(&admin, item.id, item.revision_id, Version::Latest, &publish)
            .await
            .expect("published");
        let refused = plan(&editor, item.id, Version::Live, "feature").await;
        says(refused, "kernel-stages-live-on-latest");
        access
            .update_moving_logged(&admin, item.id, up.revision_id, edit("Two"), None, "")
            .await
            .expect("a newer version");
        for (version, name) in [(Version::Latest, "publish"), (Version::Live, "withdraw")] {
            plan(&editor, item.id, version, name).await.expect(name);
        }
        // Who may change an item sees its versions, unless a handler hides unpublished ones.
        ctx.hooks.register(
            "entity.content.report.access",
            "test",
            corlith_core::HookBus::DEFAULT_PRIORITY,
            corlith_core::handler_fn(|payload: Value| async move {
                let hides = payload["operation"] == "view" && payload["entity"]["status"] == false;
                Ok(json!({ "allowed": !hides }))
            }),
        );
        let refused = plan(&editor, item.id, Version::Latest, "publish").await;
        let why = msg!("kernel-stages-newer-hidden");
        says(refused, &Text::from(why).current());
    }

    #[test]
    fn empty_values_are_no_change() {
        let stored: Map<String, serde_json::Value> =
            serde_json::from_value(json!({ "body": "x", "tags": ["a"] })).expect("map");
        let submitted: Map<String, serde_json::Value> = serde_json::from_value(
            json!({ "body": "x", "tags": ["a", ""], "summary": "", "other": [], "none": null }),
        )
        .expect("map");
        assert!(same_values(&submitted, &stored));
        let changed: Map<String, serde_json::Value> =
            serde_json::from_value(json!({ "body": "y", "tags": ["a"] })).expect("map");
        assert!(!same_values(&changed, &stored));
        let added: Map<String, serde_json::Value> =
            serde_json::from_value(json!({ "body": "x", "tags": ["a"], "summary": "new" }))
                .expect("map");
        assert!(!same_values(&added, &stored));
    }

    #[test]
    fn content_authors_are_those_who_changed_it_since_it_was_live() {
        let set = super::super::tests::editorial();
        let (alice, bob, carol) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let ids: Vec<Uuid> = (0..5).map(|_| Uuid::now_v7()).collect();
        let revisions = vec![
            // Written by Alice, published by Carol.
            revision(ids[0], None, "draft", false, "One", Some(alice)),
            revision(ids[1], Some(ids[0]), "published", true, "One", Some(carol)),
            // Bob edits after publication; Carol submits without changing it.
            revision(ids[2], Some(ids[1]), "draft", false, "Two", Some(bob)),
            revision(ids[3], Some(ids[2]), "in_review", false, "Two", Some(carol)),
            // A plugin (no author) edits.
            revision(ids[4], Some(ids[3]), "in_review", false, "Three", None),
        ];
        let authors = content_authors(&set, &revisions, ids[4]).expect("short");
        assert_eq!(authors, BTreeSet::from([bob]));
        let first = content_authors(&set, &revisions, ids[0]).expect("short");
        assert_eq!(first, BTreeSet::from([alice]));
        // A walk that starts at live content finds nobody.
        assert!(
            content_authors(&set, &revisions, ids[1])
                .expect("short")
                .is_empty()
        );
    }

    #[test]
    fn notes_and_versions_are_checked() {
        let set = super::super::tests::editorial();
        let retire = set.move_named("retire").expect("retire");
        let submit = set.move_named("submit").expect("submit");
        assert_eq!(
            note_problem(retire, " "),
            Some(msg!("kernel-stages-note-required"))
        );
        assert_eq!(note_problem(retire, "why"), None);
        assert_eq!(note_problem(submit, ""), None);
        assert_eq!(
            note_problem(submit, &"x".repeat(2001)),
            Some(msg!("kernel-stages-note-too-long"))
        );
        assert_eq!(
            note_problem(submit, "a\u{1b}b"),
            Some(msg!("kernel-stages-control-characters"))
        );
        assert_eq!(note_problem(submit, "line\nline"), None);
        assert_eq!(Version::parse("live"), Some(Version::Live));
        assert_eq!(Version::parse(""), Some(Version::Latest));
        assert_eq!(Version::parse("other"), None);
        let input = MoveInput {
            name: Some(" submit ".into()),
            note: None,
        };
        assert_eq!(input.request(), Some(MoveRequest::new("submit", "")));
        assert_eq!(MoveInput::default().request(), None);
        assert_eq!(
            revision_log("Updated", None, set.stage("draft").expect("draft"), None),
            "Updated"
        );
        assert_eq!(
            revision_log(
                "",
                Some(submit),
                set.stage("in_review").expect("stage"),
                None
            ),
            "Moved to In review"
        );
    }
}
