//! Classification: term sets and their terms, as ordinary entities.
//!
//! * **Terms are entities** of the `term` type; a **term set** is a subtype of it (stored,
//!   exported and imported like every subtype, created and changed through the authority gate
//!   with `structure.administer`). Terms go through `EntityService` like any item: fields,
//!   revisions, hooks, access (`term.view_published`, and per set `term.<set>.create`,
//!   `.edit_own`, `.edit_any`, `.delete_own`, `.delete_any`) and reference integrity.
//! * **Hierarchy** is two ordinary fields every set made here has: `parent` (a reference to
//!   a term of the same set, `on_delete = set_null`: deleting a term moves its children to
//!   the top level) and `position` (an integer ordering siblings, then the title). The
//!   `entity.term.validate` handler refuses a parent that would make a term its own ancestor
//!   and a tree deeper than [`MAX_DEPTH`] levels; [`save_tree`] needs an edit permission of
//!   the set, checks a whole new tree and authorises every move first, then saves the moves
//!   shallowest first (a revision each) through the editor's own access, under the set's lock,
//!   undoing them all if one fails. Reads ([`tree`]) never trust the stored hierarchy to be
//!   acyclic: a term whose ancestry loops or leaves the visible terms is shown at the top
//!   level, so a cycle that concurrent saves in different processes might make (each checked
//!   against the other's old state) cannot hide or duplicate terms.
//! * **Referencing terms** is the `entity_reference` field type with `target_type = "term"`
//!   (and the set in `target_subtypes`), edited through the `term_select` or
//!   `term_autocomplete` inputs (`corlith-display`). With `create_new`, an editor who may
//!   create terms in the set adds one by typing its name ([`create_typed_terms`]).
//! * **Term pages** (`/term/<id>`) list the published content that references the term,
//!   restricted in the query to what the visitor may view ([`items_query`]): counts are of
//!   visible items only.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use corlith_auth::Principal;
use corlith_core::{Error, HookBus, Identifier, Result, Text, ValidationErrors, handler_fn, msg};
use corlith_display::registry::{TermAutocompleteSettings, parse as parse_settings};
use corlith_display::replies::FormOffer;
use corlith_entity::{
    Condition, Direction, Entity, EntityHook, EntityQuery, EntityService, FieldDefinition,
    FieldRestriction, Quantifier, Restriction, SortKey, Subtype,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::access::{EntityEdit, Operation, Target};
use crate::context::AppContext;
use crate::governance::Actor;

/// The module's name (reserved).
pub const TERMS_MODULE: &str = "terms";
/// The entity type of terms.
pub const TERM: &str = "term";
/// The hierarchy fields of a term set.
pub const PARENT_FIELD: &str = "parent";
pub const POSITION_FIELD: &str = "position";
/// Deepest nesting of a term set (the top level is 1).
pub const MAX_DEPTH: usize = 8;
/// Most terms of a set the tree reads and edits.
pub const MAX_TERMS: usize = 5_000;
/// Most terms one save may create by name.
pub const MAX_NEW_TERMS: usize = 10;
/// Items per term page.
pub const PAGE_SIZE: u32 = 20;

fn term() -> Result<Identifier> {
    Identifier::new(TERM)
}

/// The terms module: the `term.validate` hierarchy check is wired by the application; on
/// install, published terms become viewable by everyone (`term.view_published` for the
/// anonymous and authenticated roles), as published content is, so term pages are public.
#[derive(Debug, Clone, Copy, Default)]
pub struct TermsModule;

#[async_trait::async_trait]
impl crate::module::Module for TermsModule {
    fn name(&self) -> &'static str {
        TERMS_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM]
    }

    /// Terms have public pages at `/term/<id>`.
    fn routed_types(&self) -> Vec<crate::paths::RoutedType> {
        vec![crate::paths::routed::TERM_ROUTE]
    }

    async fn install(&self, ctx: &AppContext) -> Result<()> {
        let view = crate::access::view_permission(TERM, true);
        for role in [
            corlith_auth::ANONYMOUS_ROLE,
            corlith_auth::AUTHENTICATED_ROLE,
        ] {
            crate::governance::grant(ctx, &Actor::system(), role, &view, false).await?;
        }
        Ok(())
    }
}

/// The query context of the site itself (compiled-in maintenance: every item).
fn site_context() -> Value {
    json!({ "kind": "principal", "account": null, "roles": [], "admin": true, "permissions": [] })
}

/// A new term set: a `term` subtype with the hierarchy fields.
pub fn new_set(name: Identifier, label: &str, description: &str) -> Result<Subtype> {
    let mut subtype = Subtype::new(term()?, name.clone(), label.trim());
    subtype.description = description.trim().to_owned();
    subtype.fields = hierarchy_fields(&name)?;
    Ok(subtype)
}

/// `parent` (a reference to a term of the same set; deleting it moves the children up) and
/// `position` (siblings' order).
pub fn hierarchy_fields(set: &Identifier) -> Result<Vec<FieldDefinition>> {
    Ok(vec![
        FieldDefinition::new(
            Identifier::new(PARENT_FIELD)?,
            "Parent",
            Identifier::new("entity_reference")?,
        )
        .settings(json!({ "target_type": TERM, "target_subtypes": [set], "on_delete": "set_null" }))
        .description("The term this one is filed under (none: the top level)."),
        FieldDefinition::new(
            Identifier::new(POSITION_FIELD)?,
            "Position",
            Identifier::new("integer")?,
        )
        .settings(json!({ "min": -100_000, "max": 100_000 }))
        .description("Orders terms with the same parent: lower first."),
    ])
}

/// Whether `subtype` is a term set with the hierarchy fields (a parent referencing its own
/// set). A set without them is a flat list.
pub fn hierarchical(subtype: &Subtype) -> bool {
    subtype.entity_type.as_str() == TERM
        && subtype.field(PARENT_FIELD).is_some_and(|field| {
            field.field_type.as_str() == "entity_reference"
                && field.settings.get("target_type").and_then(Value::as_str) == Some(TERM)
                && field
                    .settings
                    .get("target_subtypes")
                    .and_then(Value::as_array)
                    .is_some_and(|sets| {
                        sets.len() == 1 && sets[0].as_str() == Some(subtype.name.as_str())
                    })
        })
}

/// Create term set `name` as `actor` (`structure.administer`, through the gate).
pub async fn create_set(
    ctx: &AppContext,
    actor: &Actor,
    name: Identifier,
    label: &str,
    description: &str,
) -> Result<Subtype> {
    ctx.entity_access
        .create_subtype(actor, new_set(name, label, description)?)
        .await
}

// ---------------------------------------------------------------------------------------
// Reading the hierarchy
// ---------------------------------------------------------------------------------------

/// One term's place in its set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub id: Uuid,
    pub title: String,
    pub parent: Option<Uuid>,
    pub position: i64,
    pub published: bool,
}

impl Place {
    fn of(entity: &Entity) -> Self {
        Self {
            id: entity.id,
            title: entity.title.clone(),
            parent: entity
                .fields
                .get(PARENT_FIELD)
                .and_then(Value::as_str)
                .and_then(|id| Uuid::parse_str(id).ok()),
            position: entity
                .fields
                .get(POSITION_FIELD)
                .and_then(Value::as_i64)
                .unwrap_or(0),
            published: entity.status,
        }
    }
}

/// Every term of `set` as stored (up to [`MAX_TERMS`]), in pages, with the site's context
/// (this is the hierarchy's own bookkeeping, never shown as such).
pub(crate) async fn stored_places(
    entities: &EntityService,
    set: &Identifier,
) -> Result<Vec<Place>> {
    let mut places = Vec::new();
    let mut offset = 0_u64;
    loop {
        let page = entities
            .query(
                &EntityQuery::new(term()?)
                    .subtype(set.clone())
                    .sort(SortKey::CreatedAt, Direction::Asc)
                    .limit(corlith_entity::MAX_LIMIT)
                    .offset(offset)
                    .with_context(site_context()),
            )
            .await?;
        let ids: Vec<Uuid> = page.items.iter().map(|item| item.id).collect();
        // The places as stored, never as a `load` handler presents them.
        places.extend(entities.get_many_raw(&ids).await?.iter().map(Place::of));
        offset += page.items.len() as u64;
        if page.items.is_empty() || offset >= page.total || places.len() >= MAX_TERMS {
            break;
        }
    }
    places.truncate(MAX_TERMS);
    Ok(places)
}

/// The stored parent of every term of `set` (up to [`MAX_TERMS`]), by term.
pub(crate) async fn set_parents(
    entities: &EntityService,
    set: &Identifier,
) -> Result<BTreeMap<Uuid, Option<Uuid>>> {
    Ok(stored_places(entities, set)
        .await?
        .into_iter()
        .map(|place| (place.id, place.parent))
        .collect())
}

/// Whether some term of `set` has `id` as its stored parent (one bounded query).
pub(crate) async fn has_children(
    entities: &EntityService,
    set: &Identifier,
    id: Uuid,
) -> Result<bool> {
    let page = entities
        .query(
            &EntityQuery::new(term()?)
                .subtype(set.clone())
                .restrict(Restriction::Field(FieldRestriction {
                    name: Identifier::new(PARENT_FIELD)?,
                    quantifier: Quantifier::Any,
                    condition: Condition::Eq(Value::String(id.to_string())),
                }))
                .limit(1)
                .with_context(site_context()),
        )
        .await?;
    Ok(!page.items.is_empty())
}

/// One node of a term tree as a page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeNode {
    pub id: Uuid,
    pub title: String,
    pub published: bool,
    pub position: i64,
    pub children: Vec<TreeNode>,
}

/// `places` as a forest: siblings by position then title. A term whose parent is not among
/// `places` (not visible, gone) or whose ancestry loops is placed at the top level, so every
/// term appears exactly once; nesting stops at [`MAX_DEPTH`] (deeper terms are put at the
/// deepest level allowed).
pub fn forest(places: &[Place]) -> Vec<TreeNode> {
    let known: BTreeMap<Uuid, &Place> = places.iter().map(|place| (place.id, place)).collect();
    // A term's effective parent: its own, unless walking up from it loops or leaves `places`.
    let effective = |place: &Place| -> Option<Uuid> {
        let parent = place.parent?;
        let mut seen = BTreeSet::from([place.id]);
        let mut at = parent;
        loop {
            if !seen.insert(at) {
                return None;
            }
            match known.get(&at)?.parent {
                None => return Some(parent),
                Some(next) => at = next,
            }
        }
    };
    let mut children: BTreeMap<Option<Uuid>, Vec<&Place>> = BTreeMap::new();
    for place in places {
        children.entry(effective(place)).or_default().push(place);
    }
    for list in children.values_mut() {
        list.sort_by(|a, b| {
            a.position
                .cmp(&b.position)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
    }
    fn build(
        parent: Option<Uuid>,
        depth: usize,
        children: &BTreeMap<Option<Uuid>, Vec<&Place>>,
        flattened: &mut Vec<TreeNode>,
    ) -> Vec<TreeNode> {
        let mut out = Vec::new();
        for place in children.get(&parent).map(Vec::as_slice).unwrap_or_default() {
            let mut node = TreeNode {
                id: place.id,
                title: place.title.clone(),
                published: place.published,
                position: place.position,
                children: Vec::new(),
            };
            if depth < MAX_DEPTH {
                node.children = build(Some(place.id), depth + 1, children, flattened);
            } else {
                // Beyond the deepest level: shown as siblings at that level.
                let mut deeper = build(Some(place.id), depth + 1, children, flattened);
                flattened.append(&mut deeper);
            }
            out.push(node);
            out.append(flattened);
        }
        out
    }
    build(None, 1, &children, &mut Vec::new())
}

/// The places of `items` (terms of `set`) as `principal` may see them: with field access
/// handlers on the set, a term whose `parent` (or `position`) the principal may not see is
/// placed as if it had none (eleventh review B3: the hierarchy is a field like any other).
async fn places_as_seen(
    ctx: &AppContext,
    principal: &Principal,
    set: &Subtype,
    items: &[Entity],
) -> Result<Vec<Place>> {
    if !ctx.display.field_access_hooked(set) {
        return Ok(items.iter().map(Place::of).collect());
    }
    let ids: Vec<Uuid> = items.iter().map(|item| item.id).collect();
    let stored = ctx.entities.get_many_raw(&ids).await?;
    let mut places = Vec::with_capacity(items.len());
    for item in items {
        let Some(raw) = stored.iter().find(|raw| raw.id == item.id) else {
            continue;
        };
        let shown = ctx.display.restrict(principal, item, raw, set).await?;
        places.push(Place::of(&shown));
    }
    Ok(places)
}

/// The terms of `set` `principal` may view, as a tree (restricted like every list).
pub async fn tree(
    ctx: &AppContext,
    principal: &Principal,
    set: &Identifier,
) -> Result<Vec<TreeNode>> {
    let subtype = ctx.subtypes.get(&term()?, set).await?;
    let mut places = Vec::new();
    let mut offset = 0_u64;
    loop {
        let page = ctx
            .entity_access
            .query(
                principal,
                EntityQuery::new(term()?)
                    .subtype(set.clone())
                    .sort(SortKey::CreatedAt, Direction::Asc)
                    .limit(corlith_entity::MAX_LIMIT)
                    .offset(offset),
            )
            .await?;
        places.extend(places_as_seen(ctx, principal, &subtype, &page.items).await?);
        offset += page.items.len() as u64;
        if page.items.is_empty() || offset >= page.total || places.len() >= MAX_TERMS {
            break;
        }
    }
    Ok(forest(&places))
}

// ---------------------------------------------------------------------------------------
// Checking the hierarchy
// ---------------------------------------------------------------------------------------

/// The parents of every term of a set a whole-tree save is moving to (checked as a whole
/// before it starts): the validate handler judges each step against it, not against the
/// half-saved set, and without reading the set again for each step (eleventh review B10).
#[derive(Debug, Clone)]
struct Plan {
    set: Identifier,
    parents: BTreeMap<Uuid, Option<Uuid>>,
    /// The entity nesting depth the plan was set at: only the saves of the tree save itself
    /// (one level deeper) are judged against it, not saves its hook handlers make (twelfth
    /// review C5).
    depth: u32,
}

tokio::task_local! {
    static PLANNED: Plan;
}

async fn with_plan<F: Future>(plan: Plan, work: F) -> F::Output {
    PLANNED.scope(plan, work).await
}

/// One lock per term set for whole-tree saves in this process: two arrangements of one set
/// never interleave (each is checked against the set as it is when it holds the lock).
async fn set_lock(set: &Identifier) -> Result<tokio::sync::OwnedMutexGuard<()>> {
    static LOCKS: std::sync::OnceLock<
        std::sync::Mutex<BTreeMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
    > = std::sync::OnceLock::new();
    let lock = {
        let mut locks = LOCKS
            .get_or_init(Default::default)
            .lock()
            .map_err(|_| Error::internal("the term set locks are poisoned"))?;
        std::sync::Arc::clone(locks.entry(set.to_string()).or_default())
    };
    Ok(lock.lock_owned().await)
}

/// Why giving `id` the parent `parent` in a set whose terms have `parents` (id → parent)
/// is refused, if it is: the term would be its own ancestor, or the tree would be deeper
/// than [`MAX_DEPTH`] (its new depth plus the levels below it).
pub fn placement_problem(
    id: Uuid,
    parent: Option<Uuid>,
    parents: &BTreeMap<Uuid, Option<Uuid>>,
) -> Option<Text> {
    let too_deep = || Text::from(msg!("kernel-terms-too-deep", max = MAX_DEPTH));
    let Some(parent) = parent else {
        return depth_below(id, parents)
            .filter(|below| *below > MAX_DEPTH)
            .map(|_| too_deep());
    };
    if parent == id {
        return Some(msg!("kernel-terms-own-parent").into());
    }
    // Walk up from the new parent: reaching `id` is a cycle.
    let mut depth = 1;
    let mut at = Some(parent);
    let mut seen = BTreeSet::new();
    while let Some(current) = at {
        if current == id {
            return Some(msg!("kernel-terms-own-ancestor").into());
        }
        if !seen.insert(current) {
            // The stored ancestry already loops above (it is not `id`'s doing).
            break;
        }
        depth += 1;
        at = parents.get(&current).copied().flatten();
    }
    let below = depth_below(id, parents).unwrap_or(1);
    (depth - 1 + below > MAX_DEPTH).then(too_deep)
}

/// Levels in the subtree of `id`, itself included (`None` when it loops).
fn depth_below(id: Uuid, parents: &BTreeMap<Uuid, Option<Uuid>>) -> Option<usize> {
    let mut children: BTreeMap<Uuid, Vec<Uuid>> = BTreeMap::new();
    for (child, parent) in parents {
        if let Some(parent) = parent {
            children.entry(*parent).or_default().push(*child);
        }
    }
    let mut deepest = 1;
    let mut frontier = vec![(id, 1_usize)];
    let mut seen = BTreeSet::from([id]);
    while let Some((at, level)) = frontier.pop() {
        deepest = deepest.max(level);
        for child in children.get(&at).map(Vec::as_slice).unwrap_or_default() {
            if !seen.insert(*child) {
                return None;
            }
            frontier.push((*child, level + 1));
        }
    }
    Some(deepest)
}

/// The `entity.term.validate` handler: a term's new parent may not make it its own ancestor
/// or the set deeper than [`MAX_DEPTH`] (errors keyed `fields.parent`).
async fn validate_hierarchy(entities: &EntityService, payload: &Value) -> Result<Value> {
    let no_errors = || Ok(json!({ "errors": {} }));
    let Ok(entity) = serde_json::from_value::<Entity>(payload.clone()) else {
        return no_errors();
    };
    let subtype = match entities
        .subtypes()
        .get(&entity.entity_type, &entity.subtype)
        .await
    {
        Ok(subtype) => subtype,
        Err(Error::NotFound(_)) => return no_errors(),
        Err(error) => return Err(error),
    };
    if !hierarchical(&subtype) {
        return no_errors();
    }
    let place = Place::of(&entity);
    let original_parent = payload
        .get("original")
        .filter(|original| !original.is_null())
        .and_then(|original| serde_json::from_value::<Entity>(original.clone()).ok())
        .map(|original| Place::of(&original).parent);
    let planned = PLANNED.try_with(Clone::clone).ok().filter(|plan| {
        plan.set == entity.subtype && corlith_entity::hook_depth() == plan.depth + 1
    });
    if original_parent == Some(place.parent) && planned.is_none() {
        // The parent did not change: nothing about the hierarchy to check.
        return no_errors();
    }
    // A whole-tree save's plan holds every term of the set (read once for the whole save).
    let mut parents: BTreeMap<Uuid, Option<Uuid>> = match planned {
        Some(plan) => plan.parents,
        None => stored_places(entities, &entity.subtype)
            .await?
            .into_iter()
            .map(|stored| (stored.id, stored.parent))
            .collect(),
    };
    parents.insert(place.id, place.parent);
    let mut errors = ValidationErrors::new();
    if let Some(problem) = placement_problem(place.id, place.parent, &parents) {
        errors.add(format!("fields.{PARENT_FIELD}"), problem);
    }
    Ok(json!({ "errors": errors }))
}

/// Register the hierarchy check on `entity.term.validate`.
pub(crate) fn register_hooks(hooks: &HookBus, entities: EntityService) -> Result<()> {
    hooks.register(
        EntityHook::Validate.for_type(&term()?),
        TERMS_MODULE,
        HookBus::DEFAULT_PRIORITY,
        handler_fn(move |payload: Value| {
            let entities = entities.clone();
            async move { validate_hierarchy(&entities, &payload).await }
        }),
    );
    Ok(())
}

/// One term's place in a tree an editor saves.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeEntry {
    pub id: Uuid,
    #[serde(default)]
    pub parent: Option<Uuid>,
    #[serde(default)]
    pub position: i64,
}

/// Save the hierarchy of `set` as `principal` arranged it: `entries` name terms of the set
/// with their new parent and position. All or nothing (eleventh review B7, B8):
///
/// 1. The principal needs an edit permission of the set (`term.<set>.edit_own` or
///    `.edit_any`) before anything is read.
/// 2. Under the set's lock, every term and parent named must be a term of the set the
///    principal may list; anything else — no such term, another set's, one they may not see —
///    gets the same answer, naming nothing.
/// 3. The whole new tree is checked (no cycle, at most [`MAX_DEPTH`] levels; errors keyed
///    `tree`, naming only terms the principal may see), and every term whose place changes
///    must be one the principal may edit — all before the first write.
/// 4. The moves are saved in one storage transaction (each through the principal's own
///    access, a revision each, each conditional on the term's revision being the one read):
///    any failure — a validation error, a term changed meanwhile, a crash — writes nothing
///    (twelfth review C5). The set's lock is per process: a concurrent change to one of the
///    moved terms (any instance, any form) is caught by the revision checks, but two saves on
///    different instances that move *different* terms are each checked against the tree as
///    they read it (see ROADMAP); the hierarchy reads ([`forest`]) never trust the stored
///    hierarchy.
///
/// Returns how many terms moved.
pub async fn save_tree(
    ctx: &AppContext,
    principal: &Principal,
    set: &Identifier,
    entries: &[TreeEntry],
) -> Result<usize> {
    let subtype = ctx.subtypes.get(&term()?, set).await?;
    let may = |action: &str| {
        principal.can(&crate::access::subtype_permission(
            TERM,
            set.as_str(),
            action,
        ))
    };
    if !may("edit_any") && !may("edit_own") {
        return Err(Error::access_denied(
            Text::from(msg!("kernel-terms-may-not-rearrange")).current(),
        ));
    }
    if !hierarchical(&subtype) {
        return Err(Error::invalid("tree", msg!("kernel-terms-no-hierarchy")));
    }
    if entries.len() > MAX_TERMS {
        return Err(Error::invalid(
            "tree",
            msg!("kernel-terms-too-many-arranged", max = MAX_TERMS),
        ));
    }
    let _locked = set_lock(set).await?;
    let stored: BTreeMap<Uuid, Place> = stored_places(&ctx.entities, set)
        .await?
        .into_iter()
        .map(|place| (place.id, place))
        .collect();
    let listable = listable_terms(ctx, principal, set).await?;
    let unknown = || Error::invalid("tree", msg!("kernel-terms-unknown-term"));
    let mut plan: BTreeMap<Uuid, Option<Uuid>> = stored
        .values()
        .map(|place| (place.id, place.parent))
        .collect();
    let mut changed = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in entries {
        if !seen.insert(entry.id) {
            return Err(Error::invalid("tree", msg!("kernel-terms-listed-twice")));
        }
        let place = stored
            .get(&entry.id)
            .filter(|_| listable.contains(&entry.id))
            .ok_or_else(unknown)?;
        if let Some(parent) = entry.parent
            && !(stored.contains_key(&parent) && listable.contains(&parent))
        {
            return Err(unknown());
        }
        if !(-100_000..=100_000).contains(&entry.position) {
            return Err(Error::invalid("tree", msg!("kernel-terms-position-range")));
        }
        plan.insert(entry.id, entry.parent);
        if place.parent != entry.parent || place.position != entry.position {
            changed.push(entry.clone());
        }
    }
    let title = |id: Uuid| {
        stored
            .get(&id)
            .filter(|_| listable.contains(&id))
            .map_or("", |place| place.title.as_str())
    };
    for entry in &changed {
        if let Some(problem) = placement_problem(entry.id, entry.parent, &plan) {
            return Err(Error::invalid(
                "tree",
                msg!(
                    "kernel-terms-title-problem",
                    title = title(entry.id),
                    problem = problem.current()
                ),
            ));
        }
    }
    // Every move authorised before the first write.
    let ids: Vec<Uuid> = changed.iter().map(|entry| entry.id).collect();
    let raw = ctx.entities.get_many_raw(&ids).await?;
    for entry in &changed {
        let Some(current) = raw.iter().find(|raw| raw.id == entry.id) else {
            return Err(unknown());
        };
        if !ctx
            .entity_access
            .allows(principal, Operation::Update, &Target::entity(current))
            .await?
        {
            return Err(Error::access_denied(
                Text::from(msg!("kernel-terms-may-not-move", title = title(entry.id))).current(),
            ));
        }
    }
    // Shallowest first: each move files a term under a parent already in its new place.
    changed.sort_by_key(|entry| planned_depth(entry.id, &plan));
    let count = changed.len();
    let plan = Plan {
        set: set.clone(),
        parents: plan,
        depth: corlith_entity::hook_depth(),
    };
    // One transaction for every move (twelfth review C5): a failure anywhere — a validation
    // error, a term changed meanwhile, a crash — writes nothing.
    let raw: BTreeMap<Uuid, Entity> = raw.into_iter().map(|raw| (raw.id, raw)).collect();
    let mut moves = Vec::with_capacity(changed.len());
    for entry in &changed {
        let current = raw.get(&entry.id).ok_or_else(unknown)?;
        moves.push((
            entry.id,
            current.revision_id,
            EntityEdit {
                title: current.title.clone(),
                published: current.status,
                fields: placed(&current.fields, entry.parent, entry.position),
            },
        ));
    }
    // The moved terms' descendants follow in one background job for the set.
    crate::paths::by_tree(
        ctx,
        set,
        with_plan(
            plan,
            ctx.entity_access
                .update_many(principal, moves, "Rearranged the term set"),
        ),
    )
    .await
    .map_err(|error| match error {
        Error::Validation(errors) => Error::invalid(
            "tree",
            msg!(
                "kernel-terms-arrangement-failed",
                errors = errors.to_string()
            ),
        ),
        other => other,
    })?;
    Ok(count)
}

/// `fields` with the hierarchy fields set to `parent` and `position`.
fn placed(fields: &Map<String, Value>, parent: Option<Uuid>, position: i64) -> Map<String, Value> {
    let mut fields = fields.clone();
    match parent {
        Some(parent) => {
            fields.insert(PARENT_FIELD.to_owned(), Value::String(parent.to_string()));
        }
        None => {
            fields.remove(PARENT_FIELD);
        }
    }
    fields.insert(POSITION_FIELD.to_owned(), Value::from(position));
    fields
}

/// How deep `id` sits in the arrangement `parents` (the top level is 1; a loop, which the
/// checks before refuse, counts as deepest).
fn planned_depth(id: Uuid, parents: &BTreeMap<Uuid, Option<Uuid>>) -> usize {
    let mut depth = 1;
    let mut at = parents.get(&id).copied().flatten();
    while let Some(parent) = at {
        depth += 1;
        if depth > MAX_TERMS {
            break;
        }
        at = parents.get(&parent).copied().flatten();
    }
    depth
}

/// The terms of `set` `principal` may list (as the tree editor shows them).
async fn listable_terms(
    ctx: &AppContext,
    principal: &Principal,
    set: &Identifier,
) -> Result<BTreeSet<Uuid>> {
    let mut ids = BTreeSet::new();
    let mut offset = 0_u64;
    loop {
        let page = ctx
            .entity_access
            .query(
                principal,
                EntityQuery::new(term()?)
                    .subtype(set.clone())
                    .sort(SortKey::CreatedAt, Direction::Asc)
                    .limit(corlith_entity::MAX_LIMIT)
                    .offset(offset),
            )
            .await?;
        ids.extend(page.items.iter().map(|item| item.id));
        offset += page.items.len() as u64;
        if page.items.is_empty() || offset >= page.total || ids.len() >= MAX_TERMS {
            break;
        }
    }
    Ok(ids)
}

// ---------------------------------------------------------------------------------------
// Referencing terms
// ---------------------------------------------------------------------------------------

/// The term set a term reference field picks from: its only `target_subtypes` entry.
pub fn field_set(field: &FieldDefinition) -> Option<Identifier> {
    if !corlith_display::registry::references_terms(field) {
        return None;
    }
    let sets = field.settings.get("target_subtypes")?.as_array()?;
    match sets.as_slice() {
        [only] => only.as_str().and_then(|set| Identifier::new(set).ok()),
        _ => None,
    }
}

/// A value a term input submits for a term that does not exist yet: `{"new": "<name>"}`.
fn typed_name(value: &Value) -> Option<&str> {
    match value {
        Value::Object(map) if map.len() == 1 => map.get("new").and_then(Value::as_str),
        _ => None,
    }
}

/// Replace the typed new terms of `fields` (`{"new": "<name>"}` values of the components
/// whose input is `term_autocomplete` with `create_new`) by the ids of terms: an existing
/// term of the set with that name (any letter case) the principal may view, else a new
/// published term created as `principal` (who needs `term.<set>.create`). At most
/// [`MAX_NEW_TERMS`] per save. A typed name anywhere else is left as it is (the field type
/// refuses it). Errors are keyed `fields.<name>`.
pub async fn create_typed_terms(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    offer: &FormOffer,
    mut fields: Map<String, Value>,
) -> Result<Map<String, Value>> {
    let mut created = 0_usize;
    for offered in &offer.components {
        let component = &offered.component;
        if component.input.as_str() != "term_autocomplete" {
            continue;
        }
        let settings: TermAutocompleteSettings =
            parse_settings(&component.settings).unwrap_or_default();
        let key = format!("fields.{}", component.field);
        let Some(definition) = subtype.field(component.field.as_str()) else {
            continue;
        };
        let Some(value) = fields.get_mut(component.field.as_str()) else {
            continue;
        };
        let items: Vec<&mut Value> = match value {
            Value::Array(items) => items.iter_mut().collect(),
            single => vec![single],
        };
        for item in items {
            let Some(name) = typed_name(item).map(str::to_owned) else {
                continue;
            };
            if !settings.create_new {
                return Err(Error::invalid(key, msg!("kernel-terms-choose-existing")));
            }
            let Some(set) = field_set(definition) else {
                return Err(Error::invalid(key, msg!("kernel-terms-no-new-here")));
            };
            let name = corlith_display::text::clean(&name, corlith_entity::MAX_TITLE_CHARS)
                .map_err(|problem| {
                    Error::invalid(
                        key.clone(),
                        msg!("kernel-terms-new-name-problem", problem = problem.current()),
                    )
                })?;
            if name.is_empty() {
                return Err(Error::invalid(key, msg!("kernel-terms-new-needs-name")));
            }
            if let Some(found) = existing_term(ctx, principal, &set, &name).await? {
                *item = Value::String(found.to_string());
                continue;
            }
            created += 1;
            if created > MAX_NEW_TERMS {
                return Err(Error::invalid(
                    key,
                    msg!("kernel-terms-too-many-new", max = MAX_NEW_TERMS),
                ));
            }
            let term = ctx
                .entity_access
                .create(
                    principal,
                    term()?,
                    set.clone(),
                    EntityEdit {
                        title: name,
                        published: true,
                        fields: Map::new(),
                    },
                )
                .await
                .map_err(|error| match error {
                    Error::AccessDenied(_) | Error::Unauthenticated => {
                        Error::invalid(key.clone(), msg!("kernel-terms-may-not-add"))
                    }
                    other => other,
                })?;
            *item = Value::String(term.id.to_string());
        }
    }
    Ok(fields)
}

/// The term of `set` named `name` (any letter case) that `principal` may view, if any. Every
/// term whose name holds `name` is looked at, a page at a time: the one of exactly that name
/// need not be among the first.
async fn existing_term(
    ctx: &AppContext,
    principal: &Principal,
    set: &Identifier,
    name: &str,
) -> Result<Option<Uuid>> {
    let query = EntityQuery::new(term()?)
        .subtype(set.clone())
        .title_contains(name);
    let wanted = name.to_lowercase();
    let mut offset = 0;
    while offset < MAX_TERMS as u64 {
        let page = ctx
            .entity_access
            .query(
                principal,
                query
                    .clone()
                    .limit(corlith_entity::MAX_LIMIT)
                    .offset(offset),
            )
            .await?;
        if let Some(found) = page
            .items
            .iter()
            .find(|item| item.title.to_lowercase() == wanted)
        {
            return Ok(Some(found.id));
        }
        offset += page.items.len() as u64;
        if page.items.is_empty() || offset >= page.total {
            break;
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------------------
// Term pages
// ---------------------------------------------------------------------------------------

/// The published content items that reference term `id` of `set` through a term reference
/// field that may hold terms of that set, newest first: every content subtype's such fields,
/// each confined to its subtype (an item matches when any value of one is the term). The
/// caller runs it through `EntityAccess::query`, so it is restricted to what the visitor may
/// view and its total counts only those. Matches nothing when no field references the set.
///
/// The fields of a subtype with field access handlers are left out (eleventh review B3):
/// which items a listing selects and counts would reveal values of fields the visitor may
/// not see, so a listing selects only on fields no handler can hide.
pub async fn items_query(ctx: &AppContext, set: &Identifier, id: Uuid) -> Result<EntityQuery> {
    let any = fields_of(ctx, set)
        .await?
        .into_iter()
        .map(|(subtype, field)| {
            Restriction::AllOf(vec![
                Restriction::Subtypes(vec![subtype]),
                Restriction::Field(FieldRestriction {
                    name: field,
                    quantifier: Quantifier::Any,
                    condition: Condition::Eq(Value::String(id.to_string())),
                }),
            ])
        })
        .collect();
    Ok(EntityQuery::new(Identifier::new(crate::CONTENT)?)
        .status(true)
        .restrict(Restriction::AnyOf(any))
        .sort(SortKey::CreatedAt, Direction::Desc))
}

/// How many items the page of each of terms `ids` of `set` lists for `principal` (those of
/// [`items_query`]), with one question for all of them; a term that lists none is left out.
pub async fn counts(
    ctx: &AppContext,
    principal: &Principal,
    set: &Identifier,
    ids: &[Uuid],
) -> Result<BTreeMap<Uuid, u64>> {
    let fields = fields_of(ctx, set).await?;
    let query = EntityQuery::new(Identifier::new(crate::CONTENT)?).status(true);
    ctx.entity_access
        .count_referring(principal, query, &fields, ids)
        .await
}

/// The fields of content types that may hold terms of `set`, each with its type, without those of
/// types with field access handlers ([`items_query`]).
async fn fields_of(ctx: &AppContext, set: &Identifier) -> Result<Vec<(Identifier, Identifier)>> {
    let content = Identifier::new(crate::CONTENT)?;
    let mut out = Vec::new();
    for subtype in ctx.subtypes.list(&content).await? {
        if ctx.display.field_access_hooked(&subtype) {
            continue;
        }
        for field in &subtype.fields {
            if !corlith_display::registry::references_terms(field) {
                continue;
            }
            let sets = field
                .settings
                .get("target_subtypes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if sets.is_empty()
                || sets
                    .iter()
                    .any(|allowed| allowed.as_str() == Some(set.as_str()))
            {
                out.push((subtype.name.clone(), field.name.clone()));
            }
        }
    }
    Ok(out)
}

/// The child terms of term `id` `principal` may view, ordered like the tree.
pub async fn children(
    ctx: &AppContext,
    principal: &Principal,
    set: &Identifier,
    id: Uuid,
) -> Result<Vec<TreeNode>> {
    let subtype = ctx.subtypes.get(&term()?, set).await?;
    let page = ctx
        .entity_access
        .query(
            principal,
            EntityQuery::new(term()?)
                .subtype(set.clone())
                .restrict(Restriction::Field(FieldRestriction {
                    name: Identifier::new(PARENT_FIELD)?,
                    quantifier: Quantifier::Any,
                    condition: Condition::Eq(Value::String(id.to_string())),
                }))
                .limit(corlith_entity::MAX_LIMIT),
        )
        .await?;
    // Selected on `parent`: with field access handlers on the set, only the children whose
    // parent the principal may see.
    let places: Vec<Place> = places_as_seen(ctx, principal, &subtype, &page.items)
        .await?
        .into_iter()
        .filter(|place| place.parent == Some(id))
        .map(|place| Place {
            parent: None,
            ..place
        })
        .collect();
    Ok(forest(&places))
}

/// Whether `principal` may view term `id` (as its page decides).
pub async fn may_view(ctx: &AppContext, principal: &Principal, id: Uuid) -> Result<bool> {
    let stored = match ctx.entities.get_raw(id).await {
        Ok(stored) => stored,
        Err(Error::NotFound(_)) => return Ok(false),
        Err(error) => return Err(error),
    };
    ctx.entity_access
        .allows(principal, Operation::View, &Target::entity(&stored))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(count: usize) -> Vec<Uuid> {
        (0..count).map(|_| Uuid::now_v7()).collect()
    }

    fn place(id: Uuid, parent: Option<Uuid>, position: i64, title: &str) -> Place {
        Place {
            id,
            title: title.into(),
            parent,
            position,
            published: true,
        }
    }

    #[test]
    fn cycles_and_depth_are_refused() {
        let id = ids(10);
        // A chain id0 <- id1 <- id2.
        let parents = BTreeMap::from([(id[0], None), (id[1], Some(id[0])), (id[2], Some(id[1]))]);
        assert!(placement_problem(id[0], Some(id[0]), &parents).is_some());
        assert!(
            placement_problem(id[0], Some(id[2]), &parents)
                .is_some_and(|p| p.contains("own ancestor"))
        );
        assert!(placement_problem(id[2], Some(id[0]), &parents).is_none());
        assert!(placement_problem(id[1], None, &parents).is_none());
        // A chain of MAX_DEPTH levels: nothing more fits below its last term, and the chain
        // cannot be put below anything.
        let chain = ids(MAX_DEPTH);
        let mut deep: BTreeMap<Uuid, Option<Uuid>> = BTreeMap::new();
        for (index, term) in chain.iter().enumerate() {
            deep.insert(*term, index.checked_sub(1).map(|up| chain[up]));
        }
        let extra = Uuid::now_v7();
        deep.insert(extra, None);
        assert!(placement_problem(extra, Some(chain[MAX_DEPTH - 1]), &deep).is_some());
        assert!(placement_problem(extra, Some(chain[MAX_DEPTH - 2]), &deep).is_none());
        assert!(
            placement_problem(chain[0], Some(extra), &deep).is_some_and(|p| p.contains("deeper"))
        );
        // A stored loop elsewhere does not hang the check.
        let looped = BTreeMap::from([(id[3], Some(id[4])), (id[4], Some(id[3])), (id[5], None)]);
        assert!(placement_problem(id[5], Some(id[3]), &looped).is_none());
    }

    #[test]
    fn forests_place_every_term_once_whatever_the_stored_parents() {
        let id = ids(6);
        let places = vec![
            place(id[0], None, 1, "b"),
            place(id[1], None, 0, "z"),
            place(id[2], Some(id[0]), 0, "child"),
            // A loop and a parent that is not visible: both at the top level.
            place(id[3], Some(id[4]), 5, "loop a"),
            place(id[4], Some(id[3]), 5, "loop b"),
            place(id[5], Some(Uuid::now_v7()), 9, "orphan"),
        ];
        let tree = forest(&places);
        let top: Vec<&str> = tree.iter().map(|node| node.title.as_str()).collect();
        assert_eq!(top, ["z", "b", "loop a", "loop b", "orphan"]);
        assert_eq!(tree[1].children[0].title, "child");
        fn count(nodes: &[TreeNode]) -> usize {
            nodes.iter().map(|node| 1 + count(&node.children)).sum()
        }
        assert_eq!(count(&tree), places.len());
        // Too deep: the levels below the deepest are shown at the deepest level.
        let chain = ids(MAX_DEPTH + 2);
        let deep: Vec<Place> = chain
            .iter()
            .enumerate()
            .map(|(index, term)| place(*term, index.checked_sub(1).map(|up| chain[up]), 0, "t"))
            .collect();
        let tree = forest(&deep);
        assert_eq!(count(&tree), deep.len());
        fn height(nodes: &[TreeNode]) -> usize {
            nodes
                .iter()
                .map(|node| 1 + height(&node.children))
                .max()
                .unwrap_or(0)
        }
        assert_eq!(height(&tree), MAX_DEPTH);
    }

    #[test]
    fn typed_names_have_one_shape() {
        assert_eq!(typed_name(&json!({ "new": "Rust" })), Some("Rust"));
        assert_eq!(typed_name(&json!({ "new": "Rust", "id": "x" })), None);
        assert_eq!(typed_name(&json!("Rust")), None);
        let field = FieldDefinition::new(
            Identifier::new("tags").expect("name"),
            "Tags",
            Identifier::new("entity_reference").expect("name"),
        )
        .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] }));
        assert_eq!(
            field_set(&field).map(|set| set.to_string()),
            Some("topics".into())
        );
        let set = new_set(Identifier::new("topics").expect("name"), "Topics", "").expect("set");
        assert!(hierarchical(&set));
        let mut flat = set.clone();
        flat.fields.clear();
        assert!(!hierarchical(&flat));
    }
}
