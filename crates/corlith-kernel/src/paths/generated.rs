//! Generated aliases: the token values of an item, the alias its subtype's pattern gives it,
//! keeping it in line after every save, and following a term's moves down its tree.
//!
//! * **Public values only.** An alias is a public address: every token value is what a
//!   visitor who is not signed in may know. The title, subtype, id, dates and language are the
//!   item's own; `{parents}` (terms) names only the parents such a visitor may view, reached
//!   through a `parent` field such a visitor may see (field access decides it, per term, and
//!   on a translation's own version too): the walk up the tree stops at the first parent that
//!   is hidden, unpublished, of another set or behind a hidden `parent` field, so nothing above
//!   it is named either. The parents named are recorded with the alias (its *sources*), and
//!   the alias answers only while they may still be named ([`super::sources`]): visibility is
//!   checked again on every answer, not only when the alias was made (twentieth review L1).
//!   A change through the authority gate that may change what such a visitor sees queues the
//!   aliases of every term set whose pattern names the parents again (recorded with the change,
//!   carried out after it: [`super::follow_ups`]).
//! * **Published versions only** (fifteenth review F20, twentieth review L2, twenty-second
//!   review N3). An address is claimed in the one namespace only for a version that is
//!   published — a translation only while its item is published too: an unpublished item or
//!   translation gets no generated alias, and one that was published and is hidden again
//!   keeps the alias it had, whatever its title becomes — so no `-2` suffix tells anyone that
//!   a hidden item holds a path, and no unpublished title names an address. When an item is
//!   saved, its translations' aliases are brought in line too.
//! * **Written from what is stored at the write** (twenty-second review N7). An alias is
//!   computed from versions read before it is written; it is written only if none of them
//!   changed meanwhile (checked under the path write lock), else computed again — so a run
//!   that read an older title never overwrites what a newer save wrote, whichever writer
//!   (the item's save, the follow job, a regeneration) runs first or at the same time.
//! * **The current version.** An alias follows the item as stored (its row), never a pending
//!   version of an item in review stages: a pending title never names a public address.
//! * **Moves follow down the tree** ([`FollowTerm`]). A term's descendants get their generated
//!   aliases again when the term changed in a way they may depend on — anything but its
//!   revision and dates (its title, publication, parent and language, and every field an access
//!   or field-access decision may read: twenty-fourth review Q4), under a set whose pattern
//!   uses `{parents}` (twentieth review L4) — each move
//!   leaving a redirect at the old address, which keeps the sources it had (twenty-second
//!   review N4: a hidden parent's name answers in no redirect, but the history is not lost and
//!   its paths are not freed). One job waits per term (a tree save: one per set) however
//!   often it is saved, and it gives up its key when it starts, so a change made while it runs
//!   queues the next one. A descendant whose alias cannot be made is logged and skipped (L6).
//!   The job's changes are audited, with the old addresses each descendant's cap pushed out.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use crate::boxed::Boxed;
use corlith_auth::Principal;
use corlith_core::{Error, Identifier, Result};
use corlith_entity::{Entity, EntityHook};
use corlith_paths::NO_LANGUAGE;
use corlith_paths::pattern::{Token, TokenValues};
use corlith_paths::slug::{clean_segment, fit_alias};
use corlith_paths::store::AliasRequest;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::Read;
use super::hook_alias_generate;
use super::sources::parent_shown;
use crate::access::{Operation, Target};
use crate::context::AppContext;
use crate::governance::{Actor, Target as AuditTarget};
use crate::jobs::{Job, JobContext, NewJob};
use crate::terms::{MAX_DEPTH, PARENT_FIELD, TERM};

/// Who token values are computed for: a visitor who is not signed in (an alias, a public
/// address) or the viewer of a page (its page title and description).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Audience<'a> {
    Public,
    Viewer(&'a Principal),
}

/// The token values of `entity` (a version: an original or a translation) for `audience`.
pub(crate) async fn token_values(
    ctx: &AppContext,
    audience: Audience<'_>,
    entity: &Entity,
) -> Result<TokenValues> {
    Ok(named_values(ctx, audience, entity).await?.0)
}

/// [`token_values`], the items whose titles `{parents}` names (the parents, or their
/// translations whose titles were used), top first, and every version read for them.
async fn named_values(
    ctx: &AppContext,
    audience: Audience<'_>,
    entity: &Entity,
) -> Result<(TokenValues, Vec<Uuid>, Read)> {
    let label = match ctx.subtypes.get(&entity.entity_type, &entity.subtype).await {
        Ok(subtype) => subtype.label,
        Err(_) => entity.subtype.to_string(),
    };
    let languages = ctx.languages.settings().await?;
    let parents = if entity.entity_type.as_str() == TERM {
        let anonymous;
        let principal = match audience {
            Audience::Viewer(principal) => principal,
            Audience::Public => {
                anonymous = ctx.access.principal_for_session(None, 0).await?;
                &anonymous
            }
        };
        term_parents(ctx, principal, entity).await?
    } else {
        (Vec::new(), Read::default())
    };
    let (parents, read) = parents;
    let (sources, titles) = parents.into_iter().unzip();
    Ok((
        TokenValues {
            title: entity.title.clone(),
            subtype: entity.subtype.to_string(),
            subtype_label: label,
            id: entity.item_id().hyphenated().to_string(),
            created: entity.created_at,
            site: ctx.paths.site_name().await,
            parents: titles,
            language: crate::language::translation::original_language(entity, &languages),
        },
        sources,
        read,
    ))
}

/// The parents of term `version` that `principal` may know, top first, each with the id of
/// the version whose title is used (see the module documentation); a translation's parents in
/// its language where `principal` may view that translation.
async fn term_parents(
    ctx: &AppContext,
    principal: &Principal,
    version: &Entity,
) -> Result<(Vec<(Uuid, String)>, Read)> {
    let mut read = Read::default();
    let mut at = match ctx.entities.get_raw(version.item_id()).await {
        Ok(original) => original,
        Err(Error::NotFound(_)) => return Ok((Vec::new(), read)),
        Err(error) => return Err(error),
    };
    read.named(&at);
    let language = version
        .is_translation()
        .then_some(version.language.as_str());
    // A translation's own `parent` field decides for its version too (field access may differ
    // per language).
    if version.is_translation() && !parent_shown(ctx, principal, version).await? {
        return Ok((Vec::new(), read));
    }
    let mut named = Vec::new();
    let mut seen = BTreeSet::from([at.id]);
    for _ in 1..MAX_DEPTH {
        // The hierarchy is a field like any other: hidden from the audience, it names nothing.
        if !parent_shown(ctx, principal, &at).await? {
            break;
        }
        let Some(parent_id) = at
            .fields
            .get(PARENT_FIELD)
            .and_then(Value::as_str)
            .and_then(|id| Uuid::parse_str(id).ok())
        else {
            break;
        };
        if !seen.insert(parent_id) {
            break;
        }
        let parent = match ctx.entities.get_raw(parent_id).await {
            Ok(parent) => parent,
            Err(Error::NotFound(_)) => break,
            Err(error) => return Err(error),
        };
        read.named(&parent);
        if parent.entity_type != at.entity_type
            || parent.subtype != at.subtype
            || parent.is_translation()
            || !ctx
                .entity_access
                .allows(principal, Operation::View, &Target::entity(&parent))
                .await?
        {
            break;
        }
        let mut title = (parent.id, parent.title.clone());
        let translation = match language {
            Some(code) => crate::language::translation::translation_in(ctx, &parent, code).await?,
            None => None,
        };
        if let Some(translation) = &translation {
            read.named(translation);
        }
        if let Some(translation) = translation
            && ctx
                .entity_access
                .allows(principal, Operation::View, &Target::entity(&translation))
                .await?
        {
            title = (translation.id, translation.title);
        }
        named.push(title);
        at = parent;
    }
    named.reverse();
    Ok((named, read))
}

/// A generated alias: its path, the items whose titles it names besides its own item's, and
/// the versions it was computed from (written only while they are what is stored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Generated {
    pub path: String,
    pub sources: Vec<Uuid>,
    pub read: Read,
}

/// The alias `entity`'s subtype pattern gives it, after the `path_alias.<type>.generate`
/// handlers; `None` when there is no pattern or it gives nothing usable (see the hook's
/// failure semantics).
pub(crate) async fn generate(ctx: &AppContext, entity: &Entity) -> Result<Option<Generated>> {
    let Some(patterns) = ctx
        .paths
        .patterns(entity.entity_type.as_str(), entity.subtype.as_str())
        .await?
    else {
        return Ok(None);
    };
    if patterns.alias.is_empty() {
        return Ok(None);
    }
    let settings = ctx.paths.settings().await?;
    let (values, mut sources, mut read) = named_values(ctx, Audience::Public, entity).await?;
    read.saw(entity);
    // Only a pattern naming the parents names other items.
    if !patterns.alias.tokens().any(|token| token == Token::Parents) {
        sources.clear();
    }
    let rendered = patterns.alias.render(&values, |value| {
        clean_segment(value, settings.transliterate)
    });
    let Ok(mut alias) = fit_alias(&rendered, settings.transliterate) else {
        return Ok(None);
    };
    let hook = hook_alias_generate(entity.entity_type.as_str());
    // A closed bus is not "nobody subscribed" (forty-fourth review AK2): the alias its handlers
    // would have altered is not written unaltered; the work fails, to be done again.
    if !ctx.hooks.idle([hook.as_str()])? {
        let payload = json!({
            "entity_type": entity.entity_type,
            "subtype": entity.subtype,
            "id": entity.id,
            "title": entity.title,
            "pattern": patterns.alias,
            "alias": alias,
        });
        let reply = match ctx.hooks.try_filter(&hook, payload).await {
            Ok(reply) => reply,
            Err(error) => {
                tracing::warn!(%error, id = %entity.id, "{hook} failed; no alias generated");
                return Ok(None);
            }
        };
        let Some(altered) = reply.get("alias").and_then(Value::as_str) else {
            tracing::warn!(id = %entity.id, "{hook} returned no alias; none generated");
            return Ok(None);
        };
        match fit_alias(altered, settings.transliterate) {
            Ok(cleaned) => alias = cleaned,
            Err(_) => return Ok(None),
        }
    }
    if ctx.paths.reserved().is_reserved(&alias) {
        tracing::warn!(id = %entity.id, %alias, "a generated alias starts with a reserved prefix; none generated");
        return Ok(None);
    }
    // Under a language's URL prefix it would be unreachable (twentieth review L5).
    if super::language_prefix(ctx, &alias).await?.is_some() {
        tracing::warn!(id = %entity.id, %alias, "a generated alias starts with a language's prefix; none generated");
        return Ok(None);
    }
    Ok(Some(Generated {
        path: alias,
        sources,
        read,
    }))
}

/// What bringing one version's generated alias in line did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Refreshed {
    /// Its path changed.
    pub moved: bool,
    /// The old addresses of the item the redirect cap pushed out (twenty-second review N4).
    pub evicted: Vec<String>,
}

/// How often a version's alias is computed again when something it was computed from changed
/// before it could be written (twenty-second review N7); the change that keeps it moving
/// brings it in line itself.
const WRITE_ATTEMPTS: usize = 5;

/// Bring the generated alias of `version` (as stored: its row, never a version a save handed
/// over — a save in review stages writes a pending version while the row stays the published
/// one) in line with its subtype's pattern — only while it is published, and a translation
/// only while its item is ([`super::holds_back`]); an item without an alias gets one.
/// `replace_manual`: a manual alias is replaced too (the item form, "follow the pattern"),
/// and removed when the pattern gives nothing; otherwise a manual alias is kept. Written only
/// from versions that are still what is stored ([`Generated::read`]). Types that are not
/// routed have none.
///
/// Boxed ([`corlith_core::boxed`]).
pub(crate) fn follow_pattern<'a>(
    ctx: &'a AppContext,
    version: &'a Entity,
    replace_manual: bool,
) -> Boxed<'a, Result<Refreshed>> {
    Box::pin(follow_pattern_now(ctx, version, replace_manual))
}

async fn follow_pattern_now(
    ctx: &AppContext,
    version: &Entity,
    replace_manual: bool,
) -> Result<Refreshed> {
    if !ctx.paths.routed().contains(version.entity_type.as_str()) {
        return Ok(Refreshed::default());
    }
    for _ in 0..WRITE_ATTEMPTS {
        let entity = match ctx.entities.get_raw(version.id).await {
            Ok(stored) => stored,
            Err(Error::NotFound(_)) => return Ok(Refreshed::default()),
            Err(error) => return Err(error),
        };
        let entity_type = entity.entity_type.as_str();
        // A translation's alias is its item's alias in the translation's language.
        let (item, language) = if entity.is_translation() {
            (entity.item_id(), entity.language.as_str())
        } else {
            (entity.id, NO_LANGUAGE)
        };
        let current = ctx
            .paths
            .store()
            .alias_of(entity_type, item, language)
            .await?;
        let manual = current.as_ref().is_some_and(|alias| alias.manual);
        if manual && !replace_manual {
            return Ok(Refreshed::default());
        }
        // Sources a migration could not know: once looked at here and not made again, it is
        // held, not queued again at every start (twenty-third review P8).
        let unknown = current.as_ref().is_some_and(|alias| {
            !alias.manual
                && alias
                    .sources
                    .contains(&corlith_paths::store::UNKNOWN_SOURCE)
        });
        let mut read = Read::default();
        read.saw(&entity);
        let wanted = if super::holds_back(ctx, &entity, &mut read).await? {
            None
        } else {
            generate(ctx, &entity).await?
        };
        let Some(wanted) = wanted else {
            // No generated alias: a manual one the form no longer wants goes (a hidden
            // version's generated one, from when it was published, stays where it is).
            if manual {
                remove_manual(ctx, &entity).await?;
            } else if unknown {
                ctx.paths.hold_unknown(entity_type, item, language).await?;
            }
            return Ok(Refreshed::default());
        };
        read.extend(wanted.read);
        let keep = ctx.paths.settings().await?.redirects_per_item;
        let request = AliasRequest {
            entity_type: entity_type.to_owned(),
            entity_id: item,
            language: language.to_owned(),
            path: wanted.path,
            manual: false,
            sources: wanted.sources,
            leave_redirect: true,
            displace: false,
            keep_redirects: keep,
        };
        // Whether it is already in line is decided under the path write lock, with what it
        // was computed from (twenty-third review P4). `None`: something it was computed from
        // changed meanwhile; computed again.
        match ctx.paths.write_alias_from(&request, &read).await {
            Ok(Some(change)) => {
                return Ok(Refreshed {
                    moved: change.moved() || change.previous.is_none(),
                    evicted: change.evicted,
                });
            }
            Ok(None) => {}
            Err(Error::Validation(problems)) => {
                if unknown {
                    ctx.paths.hold_unknown(entity_type, item, language).await?;
                }
                return Err(Error::Validation(problems));
            }
            Err(error) => return Err(error),
        }
    }
    tracing::warn!(id = %version.id, "what an alias is made from kept changing while it was written; left to the change that moves it");
    Ok(Refreshed::default())
}

/// Remove the manual alias of `version` (the item form's choice to follow a pattern that gives
/// nothing): a translation's leaves no redirect, an item's does.
async fn remove_manual(ctx: &AppContext, version: &Entity) -> Result<()> {
    let entity_type = version.entity_type.as_str();
    if version.is_translation() {
        ctx.paths
            .remove_alias_in(entity_type, version.item_id(), &version.language)
            .await
            .map(drop)
    } else {
        ctx.paths
            .remove_alias(entity_type, version.id)
            .await
            .map(drop)
    }
}

/// The sources a manual alias at `path` keeps of the address `current` it replaces (twenty-second
/// review N2): all of them at the same path; at another, every one it cannot tell the path no
/// longer names — failing closed (twenty-third review P12, twenty-fourth review Q5). A source is
/// dropped only when none of these is found anywhere in the new path's text (its letters and
/// digits, joined): a word of the source's current title, its initials, or a word (or the
/// initials) of a segment of the address being replaced (which named it when it was made, under
/// whatever title it had then) — each cleaned with transliteration and without, so a change of
/// that setting since does not hide it. A source whose title cannot be read any more is kept.
/// So a segment edited around the title (`/project-falcon-v2/…`), words joined
/// (`/falconspecs`), initials (`/pf/…`) or a source renamed since keep it; only a path sharing
/// none of those drops it.
pub(crate) async fn manual_sources(
    ctx: &AppContext,
    current: &corlith_paths::store::Alias,
    path: &str,
) -> Result<Vec<Uuid>> {
    if current.path == path {
        return Ok(current.sources.clone());
    }
    let joined = |text: &str| -> String { text.chars().filter(|c| c.is_alphanumeric()).collect() };
    // The new path's text, as typed and transliterated.
    let wanted = [
        joined(path),
        joined(&corlith_paths::slug::clean_alias(path, true).unwrap_or_default()),
    ];
    let named_in = |form: &str| !form.is_empty() && wanted.iter().any(|text| text.contains(form));
    // The forms of `text` (a title or a segment) a path may name it by.
    let forms = |text: &str| -> Vec<String> {
        let mut forms = Vec::new();
        for transliterate in [true, false] {
            let cleaned = clean_segment(text, transliterate);
            let words: Vec<&str> = cleaned.split('-').filter(|word| !word.is_empty()).collect();
            forms.extend(words.iter().map(|word| joined(word)));
            if words.len() > 1 {
                forms.push(
                    words
                        .iter()
                        .filter_map(|word| word.chars().next())
                        .collect(),
                );
            }
        }
        forms
    };
    let before: Vec<String> = current.path.split('/').flat_map(&forms).collect();
    if before.iter().any(|form| named_in(form)) {
        return Ok(current.sources.clone());
    }
    let mut kept = Vec::new();
    for source in &current.sources {
        let named = match ctx.entities.get_raw(*source).await {
            Ok(named) => forms(&named.title).iter().any(|form| named_in(form)),
            Err(Error::NotFound(_)) => true,
            Err(error) => return Err(error),
        };
        if named {
            kept.push(*source);
        }
    }
    Ok(kept)
}

/// After any save not made by the item form: the generated (not manual) alias of `entity`
/// follows the pattern ([`follow_pattern`]) — and, for an item, its translations' aliases, whose
/// right to an address follows the item's publication (twenty-second review N3).
pub async fn refresh_generated(ctx: &AppContext, entity: &Entity) -> Result<()> {
    follow_pattern(ctx, entity, false).await?;
    if entity.is_translation() || !ctx.paths.routed().contains(entity.entity_type.as_str()) {
        return Ok(());
    }
    let has_pattern = ctx
        .paths
        .patterns(entity.entity_type.as_str(), entity.subtype.as_str())
        .await?
        .is_some_and(|patterns| !patterns.alias.is_empty());
    if !has_pattern {
        return Ok(());
    }
    let stored = match ctx.entities.get_raw(entity.id).await {
        Ok(stored) => stored,
        Err(Error::NotFound(_)) => return Ok(()),
        Err(error) => return Err(error),
    };
    for translation in crate::language::translation::translations_of(ctx, &stored).await? {
        follow_pattern(ctx, &translation, false).await?;
    }
    Ok(())
}

/// The background job that brings the generated aliases of terms in line: the descendants of
/// `root` (and `root` itself `with_root`) after it was saved, or every term of `set` after a
/// tree save.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FollowTerm {
    #[serde(default)]
    pub root: Option<Uuid>,
    #[serde(default)]
    pub set: Option<String>,
    #[serde(default)]
    pub with_root: bool,
}

impl Job for FollowTerm {
    const TYPE: &'static str = "paths.follow_term";

    fn summary(&self) -> Value {
        json!({ "root": self.root, "set": self.set, "with_root": self.with_root })
    }
}

/// At most how many pushed-out addresses one follow job's audit record lists (it counts all).
const MAX_AUDITED_EVICTIONS: usize = 200;

/// The unique key of `job`: one waits per term (with its own addresses or without) or set.
pub(crate) fn follow_key(job: &FollowTerm) -> String {
    match (&job.root, &job.set) {
        (Some(root), _) if job.with_root => format!("paths.follow_term.{}.self", root.simple()),
        (Some(root), _) => format!("paths.follow_term.{}", root.simple()),
        (None, Some(set)) => format!("paths.follow_term.set.{set}"),
        (None, None) => "paths.follow_term".to_owned(),
    }
}

async fn enqueue_follow(ctx: &AppContext, job: &FollowTerm) -> Result<()> {
    let Some(producer) = ctx.paths.producer() else {
        return Err(Error::internal("the paths module has no job producer"));
    };
    ctx.jobs
        .jobs()
        .enqueue(NewJob::new(producer, job)?.unique_key(follow_key(job)))
        .await
        .map(drop)
}

/// Whether term set `set`'s alias pattern names the parents (only then do descendants follow).
async fn names_parents(ctx: &AppContext, set: &str) -> Result<bool> {
    Ok(ctx
        .paths
        .patterns(TERM, set)
        .await?
        .is_some_and(|patterns| patterns.alias.tokens().any(|token| token == Token::Parents)))
}

tokio::task_local! {
    /// Set while a tree save runs: its moves queue one job for the set, not one each.
    static TREE_SAVE: ();
}

/// Run the term tree save `work` of set `set`: its moves queue one [`FollowTerm`] for the set
/// (when its pattern names the parents) once it is done, not one per moved term.
pub async fn by_tree<F, T>(ctx: &AppContext, set: &Identifier, work: F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    let done = TREE_SAVE.scope((), work).await?;
    let queued = async {
        if names_parents(ctx, set.as_str()).await? {
            enqueue_follow(
                ctx,
                &FollowTerm {
                    root: None,
                    set: Some(set.to_string()),
                    with_root: false,
                },
            )
            .await?;
        }
        Ok::<_, Error>(())
    };
    if let Err(error) = queued.await {
        tracing::warn!(%error, %set, "could not queue the aliases of a rearranged term set");
    }
    Ok(done)
}

/// After term `term` was updated from `original`: queue [`FollowTerm`] for it when its set's
/// pattern names the parents, anything its descendants' addresses may depend on changed
/// ([`super::Named`]: not only what they name of it, but every field an access or field-access
/// decision about it may read; twenty-fourth review Q4), and it has children.
async fn follow_term_later(
    ctx: &AppContext,
    term: &Entity,
    original: Option<&Entity>,
) -> Result<()> {
    if TREE_SAVE.try_with(|()| ()).is_ok() {
        return Ok(());
    }
    if original.is_some_and(|original| super::Named::of(original) == super::Named::of(term)) {
        return Ok(());
    }
    if !names_parents(ctx, term.subtype.as_str()).await? {
        return Ok(());
    }
    let root = term.item_id();
    if !crate::terms::has_children(&ctx.entities, &term.subtype, root).await? {
        return Ok(());
    }
    enqueue_follow(
        ctx,
        &FollowTerm {
            root: Some(root),
            set: None,
            with_root: false,
        },
    )
    .await
}

/// The descendants of `root` in `parents` (id → parent), shallowest first, at most
/// [`crate::terms::MAX_TERMS`]; a loop in the stored hierarchy is walked once.
pub(crate) fn descendants(root: Uuid, parents: &BTreeMap<Uuid, Option<Uuid>>) -> Vec<Uuid> {
    let mut children: BTreeMap<Uuid, Vec<Uuid>> = BTreeMap::new();
    for (child, parent) in parents {
        if let Some(parent) = parent {
            children.entry(*parent).or_default().push(*child);
        }
    }
    let mut found = Vec::new();
    let mut seen = BTreeSet::from([root]);
    let mut frontier = std::collections::VecDeque::from([root]);
    while let Some(at) = frontier.pop_front() {
        for child in children.get(&at).map(Vec::as_slice).unwrap_or_default() {
            if found.len() >= crate::terms::MAX_TERMS {
                return found;
            }
            if seen.insert(*child) {
                found.push(*child);
                frontier.push_back(*child);
            }
        }
    }
    found
}

/// Every term in `parents`, shallowest first (the tops, then what is below them; terms in a
/// loop last), at most [`crate::terms::MAX_TERMS`].
pub(crate) fn whole_set(parents: &BTreeMap<Uuid, Option<Uuid>>) -> Vec<Uuid> {
    let mut found: Vec<Uuid> = parents
        .iter()
        .filter(|(_, parent)| parent.is_none_or(|parent| !parents.contains_key(&parent)))
        .map(|(id, _)| *id)
        .collect();
    let mut seen: BTreeSet<Uuid> = found.iter().copied().collect();
    let tops = found.clone();
    for top in tops {
        for below in descendants(top, parents) {
            if seen.insert(below) {
                found.push(below);
            }
        }
    }
    found.extend(parents.keys().filter(|id| !seen.contains(id)));
    found.truncate(crate::terms::MAX_TERMS);
    found
}

/// Run [`FollowTerm`] (the job's handler; it gave up its unique key first): each term it
/// covers, and each of its translations, gets its generated alias again; one that fails is
/// logged and skipped. Returns how many versions were refreshed. Audited
/// `paths.alias.follow` when an address changed.
pub(crate) async fn follow_term(
    ctx: &AppContext,
    job: &FollowTerm,
    context: &JobContext,
) -> Result<u64> {
    let (set, mut terms) = match (job.root, &job.set) {
        (Some(root), _) => {
            let root = match ctx.entities.get_raw(root).await {
                Ok(root) if root.entity_type.as_str() == TERM => root,
                Ok(_) | Err(Error::NotFound(_)) => return Ok(0),
                Err(error) => return Err(error),
            };
            let parents = crate::terms::set_parents(&ctx.entities, &root.subtype).await?;
            (root.subtype.clone(), descendants(root.id, &parents))
        }
        (None, Some(set)) => {
            let set = Identifier::new(set.as_str())?;
            let parents = crate::terms::set_parents(&ctx.entities, &set).await?;
            let all = whole_set(&parents);
            (set, all)
        }
        (None, None) => return Ok(0),
    };
    if let Some(root) = job.root.filter(|_| job.with_root) {
        terms.insert(0, root);
    }
    let (mut refreshed, mut changed, mut failed) = (0_u64, 0_u64, 0_u64);
    let mut evicted: Vec<String> = Vec::new();
    let mut evicted_count = 0_u64;
    for chunk in terms.chunks(corlith_entity::MAX_LIMIT as usize) {
        for term in ctx.entities.get_many_raw(chunk).await? {
            if context.is_cancelled() {
                return Err(Error::conflict("following the term was cancelled"));
            }
            let versions = std::iter::once(term.clone())
                .chain(crate::language::translation::translations_of(ctx, &term).await?);
            for version in versions {
                // One version whose alias cannot be made (every free form of it taken, or
                // under a language's prefix) keeps the job going (L6).
                match follow_pattern(ctx, &version, false).await {
                    Ok(done) => {
                        if done.moved {
                            changed += 1;
                        }
                        evicted_count += done.evicted.len() as u64;
                        for path in done.evicted {
                            if evicted.len() < MAX_AUDITED_EVICTIONS {
                                evicted.push(path);
                            }
                        }
                    }
                    Err(Error::Validation(problems)) => {
                        tracing::warn!(%problems, id = %version.id, "could not bring a term's alias in line; skipped");
                        failed += 1;
                        continue;
                    }
                    Err(error) => return Err(error),
                }
                refreshed += 1;
            }
        }
    }
    if changed > 0 || evicted_count > 0 {
        // No authority change: the gate is held for the record only (twenty-fourth review Q2).
        let lock = ctx.governance.lock_for_records().await?;
        let recorded = lock
            .record(
                &Actor::system(),
                super::ALIAS_FOLLOW,
                AuditTarget::of("alias", follow_key(job)),
                json!({
                    "root": job.root, "set": set, "with_root": job.with_root,
                    "refreshed": refreshed, "changed": changed, "failed": failed,
                    // Old addresses of the descendants the redirect cap pushed out: their paths
                    // are free again (twenty-second review N4).
                    "evicted": evicted, "evicted_count": evicted_count,
                }),
            )
            .await;
        if let Err(error) = recorded {
            return Err(lock.abandon(error).await);
        }
        lock.release().await?;
    }
    Ok(refreshed)
}

/// The term sets whose alias pattern names the parents (read before any transaction is begun:
/// on SQLite a read through the pool while holding a write transaction can wait for itself).
pub(super) async fn sets_naming_parents(ctx: &AppContext) -> Result<Vec<String>> {
    let prefix = corlith_paths::config::pattern_document(TERM, "");
    let mut sets = Vec::new();
    for (_, data) in ctx.config.list(&prefix).await? {
        let Ok(patterns) = serde_json::from_value::<corlith_paths::config::SubtypePatterns>(data)
        else {
            continue;
        };
        if patterns.alias.tokens().any(|token| token == Token::Parents) {
            sets.push(patterns.subtype.to_string());
        }
    }
    Ok(sets)
}

/// Queue [`FollowTerm`] in `tx` for each of `sets` (a follow-up of a change through the gate:
/// [`super::follow_ups`]).
pub(super) async fn follow_sets(
    ctx: &AppContext,
    sets: &[String],
    tx: &mut corlith_db::Tx,
) -> Result<()> {
    for set in sets {
        let job = FollowTerm {
            root: None,
            set: Some(set.clone()),
            with_root: false,
        };
        let Some(producer) = ctx.paths.producer() else {
            return Err(Error::internal("the paths module has no job producer"));
        };
        ctx.jobs
            .jobs()
            .enqueue_in(
                tx,
                NewJob::new(producer, &job)?.unique_key(follow_key(&job)),
            )
            .await?;
    }
    Ok(())
}

/// At startup: the term sets with an alias whose sources are unknown (stored before sources
/// existed, marked by the paths migration `0005_unknown_sources`; they answer like an unknown
/// path meanwhile) are brought in line (twenty-second review N5).
pub(crate) async fn follow_unknown_sources(ctx: &AppContext) -> Result<()> {
    let ids = ctx
        .paths
        .store()
        .unknown_sources(TERM, crate::terms::MAX_TERMS as u64)
        .await?;
    let mut sets = BTreeSet::new();
    for chunk in ids.chunks(corlith_entity::MAX_LIMIT as usize) {
        for term in ctx.entities.get_many_raw(chunk).await? {
            sets.insert(term.subtype.to_string());
        }
    }
    for set in sets {
        enqueue_follow(
            ctx,
            &FollowTerm {
                root: None,
                set: Some(set),
                with_root: false,
            },
        )
        .await?;
    }
    Ok(())
}

/// The after-save, after-update and after-delete handlers of every routed type (registered once
/// the application exists: generating an alias reads access, field access and languages).
pub(crate) fn register_hooks(ctx: &AppContext) -> Result<()> {
    for routed in ctx.paths.routed().iter() {
        let entity_type = Identifier::new(routed.entity_type)?;
        let weak = ctx.downgrade();
        ctx.hooks.register(
            EntityHook::Saved.for_type(&entity_type),
            super::PATHS_MODULE,
            corlith_core::HookBus::DEFAULT_PRIORITY,
            corlith_core::handler_fn(move |payload: Value| {
                let weak = weak.clone();
                async move {
                    let (Some(ctx), Ok(entity)) =
                        (weak.upgrade(), serde_json::from_value::<Entity>(payload))
                    else {
                        return Ok(Value::Null);
                    };
                    if !super::saved_by_form()
                        && let Err(error) = refresh_generated(&ctx, &entity).await
                    {
                        tracing::warn!(%error, id = %entity.id, "could not generate the alias of a saved item");
                    }
                    Ok(Value::Null)
                }
            }),
        );
        if routed.entity_type == TERM {
            let weak = ctx.downgrade();
            ctx.hooks.register(
                EntityHook::Updated.for_type(&entity_type),
                super::PATHS_MODULE,
                corlith_core::HookBus::DEFAULT_PRIORITY,
                corlith_core::handler_fn(move |mut payload: Value| {
                    let weak = weak.clone();
                    async move {
                        let original = payload
                            .as_object_mut()
                            .and_then(|map| map.remove("original"))
                            .and_then(|original| serde_json::from_value::<Entity>(original).ok());
                        let (Some(ctx), Ok(entity)) =
                            (weak.upgrade(), serde_json::from_value::<Entity>(payload))
                        else {
                            return Ok(Value::Null);
                        };
                        if let Err(error) =
                            follow_term_later(&ctx, &entity, original.as_ref()).await
                        {
                            tracing::warn!(%error, id = %entity.id, "could not queue the aliases below a saved term");
                        }
                        Ok(Value::Null)
                    }
                }),
            );
        }
        let weak = ctx.downgrade();
        let kind = routed.entity_type;
        ctx.hooks.register(
            EntityHook::Deleted.for_type(&entity_type),
            super::PATHS_MODULE,
            corlith_core::HookBus::DEFAULT_PRIORITY,
            corlith_core::handler_fn(move |payload: Value| {
                let weak = weak.clone();
                async move {
                    let Some(ctx) = weak.upgrade() else {
                        return Ok(Value::Null);
                    };
                    // A deleted translation takes its language's alias of the item with it; a
                    // deleted item everything that names it.
                    let translation = serde_json::from_value::<Entity>(payload.clone())
                        .ok()
                        .filter(Entity::is_translation);
                    if let Some(translation) = translation {
                        if let Err(error) = ctx
                            .paths
                            .remove_alias_in(kind, translation.item_id(), &translation.language)
                            .await
                        {
                            tracing::warn!(%error, id = %translation.id, "could not remove the alias of a deleted translation");
                        }
                    } else if let Some(id) = payload
                        .get("id")
                        .and_then(Value::as_str)
                        .and_then(|id| Uuid::parse_str(id).ok())
                        && let Err(error) = ctx.paths.forget(kind, id).await
                    {
                        tracing::warn!(%error, %id, "could not remove the aliases of a deleted item");
                    }
                    Ok(Value::Null)
                }
            }),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descendants_are_bounded_and_walk_a_loop_once() {
        let id: Vec<Uuid> = (0..6).map(|_| Uuid::now_v7()).collect();
        let parents = BTreeMap::from([
            (id[0], None),
            (id[1], Some(id[0])),
            (id[2], Some(id[1])),
            (id[3], Some(id[0])),
            // A loop below the root and one apart from it.
            (id[4], Some(id[5])),
            (id[5], Some(id[4])),
        ]);
        let below = descendants(id[0], &parents);
        assert_eq!(below.len(), 3);
        assert!(below.iter().position(|x| *x == id[1]) < below.iter().position(|x| *x == id[2]));
        assert!(descendants(id[2], &parents).is_empty());
        assert_eq!(descendants(id[4], &parents), vec![id[5]]);
    }
}
