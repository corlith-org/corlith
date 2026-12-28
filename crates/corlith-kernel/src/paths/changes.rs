//! Changes of aliases, redirects, patterns, settings and menus.
//!
//! Every change made in the admin runs through the authority gate: under its lock, the
//! permission checked there, the write and its cache invalidation in one transaction with
//! the audit record (the conventions of [`crate::governance`]). The content form's alias,
//! metadata and menu placement are written after the item is saved ([`apply_form`]); the
//! menu placement is a menu change, so it goes through the gate too. The alias and metadata
//! writes are audited by their own transaction when they change something
//! ([`super::PathsService`]).

use std::collections::BTreeMap;

use chrono::{TimeDelta, Utc};
use corlith_core::{Error, Identifier, Result, Text, msg};
use corlith_entity::{Direction, Entity, EntityQuery, SortKey};
use corlith_paths::config::{
    ItemMeta, PathSettings, SETTINGS_DOCUMENT, SubtypePatterns, pattern_document,
};
use corlith_paths::menu::{
    self as menus, BUILT_IN, LinkTarget, MAX_DEPTH, MAX_MENUS, Menu, MenuLink,
};
use corlith_paths::pattern::{Pattern, TokenValues};
use corlith_paths::slug::fit_alias;
use corlith_paths::store::{self, AliasRequest, PathStore, Redirect, RedirectWrite, StoredTarget};
use corlith_paths::target::{Target as LinkTargetCheck, parse_target};
use corlith_paths::{NO_LANGUAGE, Reserved, Status, canonicalise};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::runs::Run;
use super::{
    ALIAS_DELETE, ALIAS_REGENERATE, ALIAS_UPDATE, ALIASES_TAG, Audit, MENU_CREATE, MENU_DELETE,
    MENU_INSTALL, MENU_UPDATE, MENUS_ADMINISTER, MENUS_TAG, PATHS_ADMINISTER, PATTERN_UPDATE,
    REDIRECT_CREATE, REDIRECT_DELETE, REDIRECT_PRUNE, REDIRECT_UPDATE, REDIRECTS_ADMINISTER,
    REDIRECTS_EXTERNAL, REDIRECTS_TAG, SETTINGS_UPDATE, site_context,
};
use crate::context::AppContext;
use crate::governance::{Actor, GovernanceLock, Target};
use crate::jobs::{JobContext, NewJob};
use crate::keys::{Reference, Viewer};
use crate::principal::Principal;

/// Commit `tx` with the invalidation of `tags` recorded in it, record the audit entry and
/// release the gate; then this process forgets the tags at once.
#[allow(clippy::too_many_arguments)]
async fn finish(
    ctx: &AppContext,
    lock: GovernanceLock,
    mut tx: corlith_db::Tx,
    tags: &[&str],
    actor: &Actor,
    action: crate::governance::AuditAction,
    target: Target,
    summary: Value,
) -> Result<()> {
    ctx.paths.invalidate_in(&mut tx, tags).await?;
    tx.commit().await?;
    lock.record(actor, action, target, summary).await?;
    lock.release().await?;
    ctx.paths.invalidated(tags).await;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Aliases
// ---------------------------------------------------------------------------------------

/// Give the item of alias `id` the manual alias `path` (cleaned; errors keyed `path`), as
/// `actor` holding `paths.administer`: the first free form of it — another item's automatic
/// redirect is taken over (deleted) only when `actor` also manages redirects
/// (`redirects.administer`; twentieth review L3). Audited `paths.alias.update`, with the
/// redirects taken over, if any. The alias keeps the sources of the address it replaces that
/// the new path still names (twenty-second review N2).
pub async fn set_alias(ctx: &AppContext, actor: &Actor, id: Uuid, path: &str) -> Result<String> {
    let cleaned = super::check_address(ctx, path, "path").await?;
    let keep = ctx.paths.settings().await?.redirects_per_item;
    let lock = ctx.governance.lock().await?;
    let authority = lock.require(actor, PATHS_ADMINISTER).await?;
    let current = PathStore::new(lock.db())
        .alias(id)
        .await?
        .ok_or_else(|| Error::not_found("alias"))?;
    let sources = super::generated::manual_sources(ctx, &current, &cleaned).await?;
    let mut tx = lock.db().begin_write().await?;
    let change = store::assign_alias(
        &mut tx,
        &AliasRequest {
            entity_type: current.entity_type.clone(),
            entity_id: current.entity_id,
            language: current.language.clone(),
            path: cleaned,
            manual: true,
            sources,
            leave_redirect: true,
            displace: authority.holds(REDIRECTS_ADMINISTER),
            keep_redirects: keep,
        },
    )
    .await?;
    let path = change.current.path.clone();
    finish(
        ctx,
        lock,
        tx,
        &[ALIASES_TAG, REDIRECTS_TAG],
        actor,
        ALIAS_UPDATE,
        Target::of("alias", current.entity_id.to_string()),
        json!({
            "before": current.path, "after": path, "displaced": change.displaced,
            "manual_before": current.manual, "manual": change.current.manual,
            // Old addresses the redirect cap pushed out: free again (twenty-third review P3).
            "evicted": change.evicted,
        }),
    )
    .await?;
    Ok(path)
}

/// The alias a content file gives item `id` of `entity_type` in `slot`: exactly `path`, taking over
/// nobody's address.
fn typed(
    (entity_type, id, slot): (&str, Uuid, &str),
    path: &str,
    sources: Vec<Uuid>,
    keep: u32,
) -> AliasRequest {
    AliasRequest {
        entity_type: entity_type.to_owned(),
        entity_id: id,
        language: slot.to_owned(),
        path: path.to_owned(),
        manual: true,
        sources,
        leave_redirect: true,
        displace: false,
        keep_redirects: keep,
    }
}

/// Assign `request` in `tx`, refused (keyed `address`) unless its very path is free: what a file
/// says is given as it is said, never with a number behind it.
async fn assign_exactly(
    tx: &mut corlith_db::Tx,
    request: &AliasRequest,
) -> Result<store::AliasChange> {
    let change = store::assign_alias(tx, request).await?;
    if change.current.path != request.path {
        return Err(address_taken(&request.path));
    }
    Ok(change)
}

fn address_taken(path: &str) -> Error {
    let why = format!("`{path}` is taken on this site");
    Error::invalid("address", Text::plain(why))
}

/// Refused as [`give_address`] would be when the address is taken. Only reads, so a dry run of
/// many files holds up nobody's writes.
pub(crate) async fn address_fits(
    ctx: &AppContext,
    item: (&str, Uuid, &str),
    path: &str,
) -> Result<()> {
    let keep = ctx.paths.settings().await?.redirects_per_item;
    let mut tx = ctx.db.begin().await?;
    let free = store::is_free(&mut tx, &typed(item, path, Vec::new(), keep)).await?;
    tx.rollback().await?;
    if free {
        Ok(())
    } else {
        Err(address_taken(path))
    }
}

/// Give item `item` (its entity type, its id, and the language of the translation or
/// [`NO_LANGUAGE`]) the typed address `path`, checked and canonical, as `actor` holding
/// `paths.administer`; refused when anything else has it. Audited `paths.alias.update`.
pub(crate) async fn give_address(
    ctx: &AppContext,
    actor: &Actor,
    item: (&str, Uuid, &str),
    path: &str,
) -> Result<()> {
    let cleaned = super::check_address(ctx, path, "address").await?;
    let keep = ctx.paths.settings().await?.redirects_per_item;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, PATHS_ADMINISTER).await?;
    let (entity_type, id, slot) = item;
    let current = PathStore::new(lock.db())
        .alias_of(entity_type, id, slot)
        .await?;
    let sources = match &current {
        Some(current) => super::generated::manual_sources(ctx, current, &cleaned).await?,
        None => Vec::new(),
    };
    let mut tx = lock.db().begin_write().await?;
    let change = assign_exactly(&mut tx, &typed(item, &cleaned, sources, keep)).await?;
    finish(
        ctx,
        lock,
        tx,
        &[ALIASES_TAG, REDIRECTS_TAG],
        actor,
        ALIAS_UPDATE,
        Target::of("alias", id.to_string()),
        json!({
            "manual_before": current.as_ref().map(|current| current.manual),
            "manual": change.current.manual,
            "before": current.map(|current| current.path), "after": change.current.path,
            "displaced": change.displaced, "evicted": change.evicted,
        }),
    )
    .await
}

/// Delete alias `id` (its path then redirects to the item), as `actor` holding
/// `paths.administer`. Audited `paths.alias.delete`.
pub async fn delete_alias(ctx: &AppContext, actor: &Actor, id: Uuid) -> Result<()> {
    let keep = ctx.paths.settings().await?.redirects_per_item;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, PATHS_ADMINISTER).await?;
    let mut tx = lock.db().begin_write().await?;
    let (removed, evicted) = store::delete_alias(&mut tx, id, Some(keep)).await?;
    let removed = removed.ok_or_else(|| Error::not_found("alias"))?;
    finish(
        ctx,
        lock,
        tx,
        &[ALIASES_TAG, REDIRECTS_TAG],
        actor,
        ALIAS_DELETE,
        Target::of("alias", removed.entity_id.to_string()),
        json!({ "path": removed.path, "evicted": evicted }),
    )
    .await
}

// ---------------------------------------------------------------------------------------
// Redirects
// ---------------------------------------------------------------------------------------

/// A redirect source as typed: a path of this site, canonical, not reserved; or such a path or
/// `/` with the number of an entry of another site (`/blog?p=12`, [`corlith_paths::canonical::numbered`]). No other
/// source holds a `?` or a `#`: written `%3F`, one would give the text of a numbered source
/// without the checks of its path (seventy-sixth review BQ5).
fn redirect_source(reserved: &Reserved, source: &str) -> Result<String> {
    let source = source.trim();
    if let Some((path, query)) = source.split_once('?')
        && let Some(number) = corlith_paths::canonical::number_in(query)
    {
        let path = match path {
            "" | "/" => "/".to_owned(),
            path => redirect_source(reserved, path)?,
        };
        return Ok(corlith_paths::canonical::numbered(&path, number));
    }
    let canonical = canonicalise(source)
        .filter(|path| !path.contains(['?', '#']))
        .ok_or_else(|| Error::invalid("source", msg!("kernel-paths-source-form")))?;
    if canonical == "/" {
        return Err(Error::invalid(
            "source",
            msg!("kernel-paths-source-front-page"),
        ));
    }
    if let Some(prefix) = reserved.reserved_by(&canonical) {
        return Err(Error::invalid(
            "source",
            msg!("paths-alias-reserved", prefix = prefix),
        ));
    }
    Ok(canonical)
}

/// A redirect target as typed: a checked path of this site, or a checked external URL (a URL
/// of this site's own host counts as a path, whether written with `http` or `https`).
fn redirect_target(ctx: &AppContext, target: &str) -> Result<StoredTarget> {
    let checked =
        parse_target(target).map_err(|error| Error::invalid("target", error.message()))?;
    Ok(match checked {
        LinkTargetCheck::Internal(path) => StoredTarget::Path { path },
        LinkTargetCheck::External(url) => {
            let other_scheme = url.strip_prefix("https://").map_or_else(
                || {
                    url.strip_prefix("http://")
                        .map(|rest| format!("https://{rest}"))
                },
                |rest| Some(format!("http://{rest}")),
            );
            let local = corlith_http::BaseUrl::parse(&ctx.settings.app.base_url)
                .ok()
                .and_then(|base| {
                    base.local_target(&url)
                        .or_else(|| base.local_target(other_scheme.as_deref()?))
                });
            match local.map(|path| parse_target(&path)) {
                Some(Ok(LinkTargetCheck::Internal(path))) => StoredTarget::Path { path },
                _ => StoredTarget::Url { url },
            }
        }
    })
}

/// Create (`id` `None`) or change a redirect as `actor` (`redirects.administer`; an external
/// target needs `redirects.external` too). Errors keyed `source`, `target` and `status`.
/// Audited `redirect.create` / `redirect.update`.
pub async fn save_redirect(
    ctx: &AppContext,
    actor: &Actor,
    id: Option<Uuid>,
    source: &str,
    target: &str,
    status: u16,
) -> Result<Redirect> {
    let source = redirect_source(ctx.paths.reserved(), source)?;
    // Under a language's URL prefix it would never answer. The store refuses it through the
    // language's claim; asked of the settings too, for a language whose claim a listing's page
    // held when the site started (twenty-second review N9).
    if let Some(prefix) = super::language_prefix(ctx, path_of(&source)).await? {
        return Err(Error::invalid(
            "source",
            msg!("paths-source-is-language", prefix = prefix),
        ));
    }
    let target = redirect_target(ctx, target)?;
    let status = Status::from_code(status)
        .ok_or_else(|| Error::invalid("status", msg!("kernel-paths-status")))?;
    write_redirect(ctx, actor, id, (NO_LANGUAGE, source), target, status).await
}

/// The path of a redirect's source, without the number in its query.
fn path_of(source: &str) -> &str {
    source.split_once('?').map_or(source, |(path, _)| path)
}

/// Where an address of another site leads here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LeadsTo {
    /// To item `id`; in `language`, when it was the address of its translation into it.
    Item {
        entity_type: String,
        id: Uuid,
        language: Option<String>,
    },
    /// To a page of this site, by its checked path.
    Page(String),
}

/// The slot and the source under which the address `source` of another site is kept: under a
/// language's prefix only that of a translation into it, in the language's own slot.
async fn kept_at(
    ctx: &AppContext,
    source: &str,
    language: Option<&str>,
) -> Result<(String, String)> {
    let source = redirect_source(ctx.paths.reserved(), source)?;
    let Some(prefix) = super::language_prefix(ctx, path_of(&source)).await? else {
        return Ok((NO_LANGUAGE.to_owned(), source));
    };
    let settings = ctx.languages.settings().await?;
    let own = language
        .and_then(|code| settings.language(code))
        .filter(|language| settings.prefix_of(language) == prefix);
    match (own, source.strip_prefix(&format!("/{prefix}"))) {
        (Some(language), Some(rest)) => {
            let rest = if rest.starts_with('/') {
                rest.to_owned()
            } else {
                format!("/{rest}")
            };
            let source = redirect_source(ctx.paths.reserved(), &rest)?;
            Ok((language.code.clone(), source))
        }
        _ => Err(Error::invalid(
            "source",
            msg!("paths-source-is-language", prefix = prefix),
        )),
    }
}

/// What [`keep_address`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeptAddress {
    /// A redirect was made.
    Made(Uuid),
    /// The address leads to the item already.
    Leads,
}

/// Make the address `source`, which another site answered at, lead to `lead` (301) as `actor`
/// (`redirects.administer`): nothing when it is the item's own address or a redirect to it
/// already; refused (keyed `source`) when it is anything else's.
/// Audited `redirect.create`.
pub(crate) async fn keep_address(
    ctx: &AppContext,
    actor: &Actor,
    source: &str,
    lead: &LeadsTo,
) -> Result<KeptAddress> {
    let language = match lead {
        LeadsTo::Item { language, .. } => language.as_deref(),
        LeadsTo::Page(_) => None,
    };
    let (slot, source) = kept_at(ctx, source, language).await?;
    let target = match lead {
        LeadsTo::Page(path) => StoredTarget::Path { path: path.clone() },
        // Without a prefix the address says nothing of the language: the redirect does.
        LeadsTo::Item {
            entity_type,
            id,
            language: Some(code),
        } if slot == NO_LANGUAGE => {
            let page = ctx
                .paths
                .internal_path(entity_type, *id)
                .ok_or_else(|| Error::not_found("page"))?;
            StoredTarget::Path {
                path: ctx.languages.settings().await?.localized_path(code, &page),
            }
        }
        LeadsTo::Item {
            entity_type, id, ..
        } => StoredTarget::Item {
            entity_type: entity_type.clone(),
            id: *id,
        },
    };
    let store = PathStore::new(ctx.db.clone());
    let alias = store.alias_at(&slot, &source).await?;
    let own = alias.is_some_and(|alias| {
        matches!(lead, LeadsTo::Item { id, language, .. }
            if *id == alias.entity_id && (language.is_none() || slot != NO_LANGUAGE))
    });
    let redirect = store.redirect_at(&slot, &source).await?;
    if own || redirect.is_some_and(|redirect| redirect.target == target) {
        return Ok(KeptAddress::Leads);
    }
    let saved = write_redirect(ctx, actor, None, (&slot, source), target, Status::Moved).await?;
    Ok(KeptAddress::Made(saved.id))
}

/// Why the address `source` — of a translation into `language`, when it is given — cannot be made
/// to lead to something new, if it cannot, as far as reading tells ([`keep_address`] decides).
pub(crate) async fn address_clash(
    ctx: &AppContext,
    source: &str,
    language: Option<&str>,
) -> Result<Option<Text>> {
    let (slot, source) = match kept_at(ctx, source, language).await {
        Ok(kept) => kept,
        Err(Error::Validation(errors)) => {
            return Ok(Some(Text::plain(errors.to_string())));
        }
        Err(error) => return Err(error),
    };
    let store = PathStore::new(ctx.db.clone());
    if store.alias_at(&slot, &source).await?.is_some() {
        return Ok(Some(msg!("paths-source-is-alias").into()));
    }
    if store.redirect_at(&slot, &source).await?.is_some() {
        return Ok(Some(msg!("paths-source-redirects").into()));
    }
    Ok(None)
}

/// `path` as the checked path of a page of this site.
pub(crate) fn page_path(ctx: &AppContext, path: &str) -> Result<String> {
    match redirect_target(ctx, path)? {
        StoredTarget::Path { path } => Ok(path),
        StoredTarget::Url { .. } | StoredTarget::Item { .. } => Err(Error::invalid(
            "target",
            Text::plain("the path of a page of this site"),
        )),
    }
}

/// The redirect `id`, as stored.
pub(crate) async fn stored_redirect(ctx: &AppContext, id: Uuid) -> Result<Option<Redirect>> {
    PathStore::new(ctx.db.clone()).redirect(id).await
}

/// Write a redirect of checked parts through the gate ([`save_redirect`]).
async fn write_redirect(
    ctx: &AppContext,
    actor: &Actor,
    id: Option<Uuid>,
    (language, source): (&str, String),
    target: StoredTarget,
    status: Status,
) -> Result<Redirect> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, REDIRECTS_ADMINISTER).await?;
    if matches!(target, StoredTarget::Url { .. }) {
        lock.require(actor, REDIRECTS_EXTERNAL).await?;
    }
    let before = match id {
        Some(id) => Some(
            PathStore::new(lock.db())
                .redirect(id)
                .await?
                .ok_or_else(|| Error::not_found("redirect"))?,
        ),
        None => None,
    };
    // What the target names (a file's address) is recorded with it (thirty-first review X3).
    let named = ctx
        .media
        .namer()
        .named(&serde_json::to_value(&target).map_err(Error::internal)?);
    // A request for a path without a prefix is in this language (seventy-eighth review BS17).
    // Read as stored, not through the cache: filling it would wait for the gate held here.
    let settings = crate::language::LanguageService::load(&ctx.config.on(lock.db())).await?;
    let unprefixed = settings
        .languages
        .iter()
        .find(|language| settings.prefix_of(language).is_empty());
    let mut tx = lock.db().begin_write().await?;
    let saved = store::save_redirect_in(
        &mut tx,
        unprefixed.map(|language| language.code.as_str()),
        &RedirectWrite {
            id,
            language: language.to_owned(),
            source,
            target,
            status,
        },
    )
    .await?;
    ctx.media
        .files()
        .record_held_in(
            &mut tx,
            &crate::file_uses::redirect_holder(saved.id),
            &named,
        )
        .await?;
    finish(
        ctx,
        lock,
        tx,
        &[REDIRECTS_TAG],
        actor,
        if id.is_some() {
            REDIRECT_UPDATE
        } else {
            REDIRECT_CREATE
        },
        Target::of("redirect", saved.source.clone()),
        json!({ "before": before, "after": saved }),
    )
    .await?;
    Ok(saved)
}

/// Delete redirect `id` as `actor` (`redirects.administer`). Audited `redirect.delete`.
pub async fn delete_redirect(ctx: &AppContext, actor: &Actor, id: Uuid) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, REDIRECTS_ADMINISTER).await?;
    let mut tx = lock.db().begin_write().await?;
    let deleted = store::delete_redirect(&mut tx, id)
        .await?
        .ok_or_else(|| Error::not_found("redirect"))?;
    ctx.media
        .files()
        .record_held_in(&mut tx, &crate::file_uses::redirect_holder(id), &[])
        .await?;
    finish(
        ctx,
        lock,
        tx,
        &[REDIRECTS_TAG],
        actor,
        REDIRECT_DELETE,
        Target::of("redirect", deleted.source.clone()),
        json!({ "redirect": deleted }),
    )
    .await
}

/// At most how many freed paths one prune's audit record lists (it counts all).
const MAX_AUDITED_PRUNED: usize = 200;

/// Delete the automatic redirects not used for `unused_days` days (1–3650; errors keyed
/// `unused_days`), as `actor` (`redirects.administer`). Audited `redirect.prune`, with the
/// paths it freed (the first [`MAX_AUDITED_PRUNED`]; twenty-fourth review Q7: a freed path may
/// be taken by another item).
pub async fn prune_redirects(ctx: &AppContext, actor: &Actor, unused_days: u32) -> Result<u64> {
    if !(1..=3650).contains(&unused_days) {
        return Err(Error::invalid(
            "unused_days",
            msg!("kernel-paths-unused-days"),
        ));
    }
    let cutoff = Utc::now() - TimeDelta::days(i64::from(unused_days));
    let lock = ctx.governance.lock().await?;
    lock.require(actor, REDIRECTS_ADMINISTER).await?;
    let mut tx = lock.db().begin_write().await?;
    let pruned = store::prune_automatic(&mut tx, cutoff, MAX_AUDITED_PRUNED).await?;
    finish(
        ctx,
        lock,
        tx,
        &[REDIRECTS_TAG],
        actor,
        REDIRECT_PRUNE,
        Target::of("redirect", "automatic"),
        json!({
            "unused_days": unused_days, "deleted": pruned.deleted, "pruned": pruned.sources,
        }),
    )
    .await?;
    Ok(pruned.deleted)
}

// ---------------------------------------------------------------------------------------
// Configuration documents
// ---------------------------------------------------------------------------------------

/// Write (or with `None` delete) configuration documents under the gate as `actor` holding
/// `permission`, with one audit record.
async fn write_documents(
    ctx: &AppContext,
    actor: &Actor,
    permission: &str,
    documents: Vec<(String, Option<Value>)>,
    action: crate::governance::AuditAction,
    target: Target,
    summary: Value,
) -> Result<()> {
    write_documents_over(
        ctx,
        actor,
        (permission, None),
        documents,
        action,
        target,
        summary,
    )
    .await
}

/// [`write_documents`], refused as a conflict when `base` — a document and the value the change
/// was computed from — is not what the store holds under the gate's lock: a change made meanwhile
/// is never overwritten (forty-third review AJ10).
async fn write_documents_over(
    ctx: &AppContext,
    actor: &Actor,
    (permission, base): (&str, Option<(&str, &Menu)>),
    documents: Vec<(String, Option<Value>)>,
    action: crate::governance::AuditAction,
    target: Target,
    mut summary: Value,
) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, permission).await?;
    let config = ctx.config.on(lock.db());
    // Compared as menus, not as stored text (forty-fourth review AK6): a document stored
    // without a member its reading defaults equals the menu read from it.
    if let Some((name, expected)) = base
        && config
            .get(name)
            .await?
            .and_then(|stored| serde_json::from_value::<Menu>(stored).ok())
            .as_ref()
            != Some(expected)
    {
        return Err(Error::conflict(
            corlith_core::Text::from(msg!("kernel-paths-menu-changed")).current(),
        ));
    }
    for (name, value) in &documents {
        match value {
            Some(value) => config.set(name, value).await?,
            None => {
                summary =
                    crate::language::configuration::recorded_with(&config, name, summary).await?;
                config.delete(name).await?;
            }
        }
    }
    drop(config);
    let tx = lock.db().begin_write().await?;
    finish(ctx, lock, tx, &[MENUS_TAG], actor, action, target, summary).await
}

/// Why `patterns` cannot be used: an alias pattern whose output (with any values) starts
/// with a reserved prefix.
pub(crate) fn pattern_problem(reserved: &Reserved, patterns: &SubtypePatterns) -> Option<Text> {
    if patterns.alias.is_empty() {
        return None;
    }
    let sample = TokenValues {
        title: "x".into(),
        subtype: patterns.subtype.to_string(),
        subtype_label: "x".into(),
        id: "x".into(),
        created: Utc::now(),
        site: "x".into(),
        parents: Vec::new(),
        language: "x".into(),
    };
    let rendered = patterns.alias.render(&sample, |value| {
        corlith_paths::slug::clean_segment(value, true)
    });
    match fit_alias(&rendered, true) {
        Ok(alias) => reserved
            .reserved_by(&alias)
            .map(|prefix| msg!("paths-alias-reserved", prefix = prefix).into()),
        Err(_) => None,
    }
}

fn pattern(field: &str, source: &str) -> Result<Pattern> {
    Pattern::parse(source.trim()).map_err(|error| Error::invalid(field, error.message()))
}

/// Save the patterns of subtype `subtype` of the routed type `entity_type` (a content type or
/// a term set) as `actor` (`paths.administer`). Errors keyed `alias`, `title`, `description`.
/// Audited `paths.pattern.update`.
pub async fn save_pattern(
    ctx: &AppContext,
    actor: &Actor,
    entity_type: &str,
    subtype: &str,
    alias: &str,
    title: &str,
    description: &str,
) -> Result<SubtypePatterns> {
    if !ctx.paths.routed().contains(entity_type) {
        return Err(Error::not_found("subtype"));
    }
    let content = Identifier::new(entity_type).map_err(|_| Error::not_found("subtype"))?;
    let subtype = Identifier::new(subtype).map_err(|_| Error::not_found("subtype"))?;
    ctx.subtypes.get(&content, &subtype).await?;
    let mut errors = corlith_core::ValidationErrors::new();
    let mut parse = |field: &str, source: &str| match pattern(field, source) {
        Ok(pattern) => pattern,
        Err(Error::Validation(problems)) => {
            for message in problems.get(field) {
                errors.add(field, message.clone());
            }
            Pattern::default()
        }
        Err(_) => Pattern::default(),
    };
    let patterns = SubtypePatterns {
        entity_type: content.clone(),
        subtype: subtype.clone(),
        alias: parse("alias", alias),
        title: parse("title", title),
        description: parse("description", description),
    };
    if let Some(problem) = pattern_problem(ctx.paths.reserved(), &patterns) {
        errors.add("alias", problem);
    }
    errors.into_result()?;
    let document = pattern_document(content.as_str(), subtype.as_str());
    let before = ctx.config.get(&document).await?;
    let empty =
        patterns.alias.is_empty() && patterns.title.is_empty() && patterns.description.is_empty();
    write_documents(
        ctx,
        actor,
        PATHS_ADMINISTER,
        vec![(
            document.clone(),
            (!empty)
                .then(|| serde_json::to_value(&patterns))
                .transpose()
                .map_err(Error::internal)?,
        )],
        PATTERN_UPDATE,
        Target::config(&document),
        json!({ "before": before, "after": patterns }),
    )
    .await?;
    Ok(patterns)
}

/// Save the path settings as `actor` (`paths.administer`). Errors keyed `robots`. Audited
/// `paths.settings.update`.
pub async fn save_settings(
    ctx: &AppContext,
    actor: &Actor,
    settings: PathSettings,
) -> Result<PathSettings> {
    let settings = settings.checked().map_err(Error::Validation)?;
    let before = ctx.config.get(SETTINGS_DOCUMENT).await?;
    write_documents(
        ctx,
        actor,
        PATHS_ADMINISTER,
        vec![(
            SETTINGS_DOCUMENT.to_owned(),
            Some(serde_json::to_value(&settings).map_err(Error::internal)?),
        )],
        SETTINGS_UPDATE,
        Target::config(SETTINGS_DOCUMENT),
        json!({ "before": before, "after": settings }),
    )
    .await?;
    Ok(settings)
}

// ---------------------------------------------------------------------------------------
// Menus
// ---------------------------------------------------------------------------------------

/// Create the built-in menus that do not exist yet (installation; audited `menu.install`).
pub(crate) async fn install_menus(ctx: &AppContext) -> Result<()> {
    let actor = Actor::system();
    for (name, label) in BUILT_IN {
        let document = menus::document(name);
        if ctx.config.get(&document).await?.is_some() {
            continue;
        }
        let menu = Menu::new(Identifier::new(name)?, label);
        write_documents(
            ctx,
            &actor,
            MENUS_ADMINISTER,
            vec![(
                document.clone(),
                Some(serde_json::to_value(&menu).map_err(Error::internal)?),
            )],
            MENU_INSTALL,
            Target::config(&document),
            json!({ "menu": menu }),
        )
        .await?;
    }
    Ok(())
}

/// Create an empty menu as `actor` (`menus.administer`). Errors keyed `name` and `label`.
/// Audited `menu.create`.
pub async fn create_menu(ctx: &AppContext, actor: &Actor, name: &str, label: &str) -> Result<Menu> {
    let menu = new_menu(&ctx.paths.menus().await?, name, label)?;
    let document = menus::document(menu.name.as_str());
    write_documents(
        ctx,
        actor,
        MENUS_ADMINISTER,
        vec![(
            document.clone(),
            Some(serde_json::to_value(&menu).map_err(Error::internal)?),
        )],
        MENU_CREATE,
        Target::config(&document),
        json!({ "menu": menu }),
    )
    .await?;
    Ok(menu)
}

/// Replace menu `name`'s label and links as `actor` (`menus.administer`). Errors keyed
/// `label`, `links` and `links.<id>`. Audited `menu.update` with the menu before and after.
pub async fn save_menu(
    ctx: &AppContext,
    actor: &Actor,
    name: &str,
    label: &str,
    links: Vec<MenuLink>,
) -> Result<Menu> {
    let before = ctx.paths.menu(name).await?;
    save_menu_in(ctx, actor, before, label, links, false).await
}

/// [`save_menu`] of links computed from `base`, the menu as the caller read it: refused as a
/// conflict when the stored menu is no longer `base` under the gate's lock, so two changes made
/// at once never lose one (forty-third review AJ10; the menu tools).
pub async fn save_menu_over(
    ctx: &AppContext,
    actor: &Actor,
    base: Menu,
    links: Vec<MenuLink>,
) -> Result<Menu> {
    let label = base.label.clone();
    save_menu_in(ctx, actor, base, &label, links, true).await
}

/// Give the menu `base`, as the caller read it, the label `label`; its key and its links stay.
/// Refused as [`save_menu_over`] is.
pub(crate) async fn relabel_menu_over(
    ctx: &AppContext,
    actor: &Actor,
    base: Menu,
    label: &str,
) -> Result<Menu> {
    let links = base.links.clone();
    save_menu_in(ctx, actor, base, label, links, true).await
}

/// Why a menu with `name` and `label` cannot be made beside `existing`, or the menu it would be.
/// Errors keyed `name` and `label`.
pub(crate) fn new_menu(existing: &[Menu], name: &str, label: &str) -> Result<Menu> {
    let name = Identifier::new(name.trim())
        .map_err(|_| Error::invalid("name", msg!("kernel-paths-menu-name-form")))?;
    if existing.iter().any(|menu| menu.name == name) {
        return Err(Error::invalid("name", msg!("kernel-paths-menu-exists")));
    }
    if existing.len() >= MAX_MENUS {
        return Err(Error::invalid(
            "name",
            msg!("kernel-paths-too-many-menus", max = MAX_MENUS),
        ));
    }
    Menu::new(name, label)
        .normalised()
        .map_err(Error::Validation)
}

async fn save_menu_in(
    ctx: &AppContext,
    actor: &Actor,
    before: Menu,
    label: &str,
    links: Vec<MenuLink>,
    held_to_before: bool,
) -> Result<Menu> {
    let menu = Menu {
        name: before.name.clone(),
        label: label.to_owned(),
        links,
    }
    .normalised()
    .map_err(Error::Validation)?;
    check_new_targets(ctx, actor, &before, &menu).await?;
    let document = menus::document(menu.name.as_str());
    write_documents_over(
        ctx,
        actor,
        (
            MENUS_ADMINISTER,
            held_to_before.then_some((document.as_str(), &before)),
        ),
        vec![(
            document.clone(),
            Some(serde_json::to_value(&menu).map_err(Error::internal)?),
        )],
        MENU_UPDATE,
        Target::config(&document),
        json!({ "before": before, "after": menu }),
    )
    .await?;
    Ok(menu)
}

/// A link a person adds to an item or a term must point at one they may view, of the kind the
/// link names: a link to anything else — no such item, one of another type, one they may not
/// see — is refused with one answer naming nothing (errors keyed `links.<id>`). What they may
/// view is what the actor may: for one narrowed to a token's scope, its account's view held to
/// the scope, never the owner's whole view (thirty-ninth review AF7). Links the menu already had
/// are kept as they are (someone who may see more put them there); the operator and the system
/// are not people with a view to check.
async fn check_new_targets(
    ctx: &AppContext,
    actor: &Actor,
    before: &Menu,
    after: &Menu,
) -> Result<()> {
    if actor.user_id().is_none() {
        return Ok(());
    }
    let kept: Vec<&LinkTarget> = before
        .flatten()
        .into_iter()
        .map(|(_, _, link)| &link.target)
        .collect();
    let links = after.flatten();
    let added: Vec<&MenuLink> = links
        .iter()
        .map(|(_, _, link)| *link)
        .filter(|link| !kept.contains(&&link.target))
        .collect();
    let principal = viewer_of(ctx, actor).await?;
    let viewer = Viewer::from(&principal);
    // Named by key: a key of no item and one of an item out of sight are the same refusal.
    let named = added.iter().filter_map(|link| reference(&link.target));
    let seen = crate::keys::seen(ctx, viewer, &named.collect()).await?;
    let mut by_id: std::collections::BTreeSet<(&str, Uuid)> = std::collections::BTreeSet::new();
    for entity_type in [crate::CONTENT, crate::terms::TERM] {
        let ids = added.iter().filter_map(|link| linked_item(&link.target));
        let ids = ids.filter(|(of, _)| *of == entity_type).map(|(_, id)| id);
        let found = crate::keys::viewable(ctx, viewer, entity_type, &ids.collect()).await?;
        by_id.extend(found.into_iter().map(|item| (entity_type, item.id)));
    }
    let mut errors = corlith_core::ValidationErrors::new();
    for link in added {
        let visible = match (linked_item(&link.target), reference(&link.target)) {
            (Some(item), _) => by_id.contains(&item),
            (None, Some(name)) => seen.contains_key(&name),
            (None, None) => continue,
        };
        if !visible {
            errors.add(
                format!("links.{}", link.id),
                msg!("kernel-paths-link-not-shown"),
            );
        }
    }
    errors.into_result()
}

/// Who `actor` is when what it may view is asked: its account as it stands now, held to the
/// actor's scope (a visitor's for one without an account); `None` for the operator and the system,
/// who may view everything.
pub(crate) async fn viewer_of(
    ctx: &AppContext,
    actor: &Actor,
) -> Result<Option<corlith_auth::Principal>> {
    if actor.is_unlimited() {
        return Ok(None);
    }
    let principal = ctx.access.principal_for(actor.user_id()).await?;
    Ok(Some(actor.narrowed_principal(principal)))
}

/// The item or term `target` names by its key, if it does.
pub fn reference(target: &LinkTarget) -> Option<Reference> {
    match target {
        LinkTarget::KeyedItem(name) => Some((crate::CONTENT, name.clone())),
        LinkTarget::KeyedTerm(name) => Some((crate::terms::TERM, name.clone())),
        LinkTarget::Item { .. }
        | LinkTarget::Term { .. }
        | LinkTarget::Path { .. }
        | LinkTarget::Url { .. } => None,
    }
}

/// What the links of `menu` name by key.
pub fn references(menu: &Menu) -> std::collections::BTreeSet<Reference> {
    menu.flatten()
        .into_iter()
        .filter_map(|(_, _, link)| reference(&link.target))
        .collect()
}

/// `menus` with every item and term they name by a key it has now named by its id, whoever may
/// view it; a link whose key names nothing stays as it is. One statement for all of them, none
/// when no link names a key.
pub(crate) async fn menus_by_id(ctx: &AppContext, menus: &mut [Menu]) -> Result<()> {
    let names = menus.iter().flat_map(references).collect();
    let held = crate::keys::named_ids(&ctx.db, &names).await?;
    if held.is_empty() {
        return Ok(());
    }
    for menu in menus {
        menu.each_target(&mut |target| {
            if let Some(id) = reference(target).and_then(|name| held.get(&name)) {
                *target = match target {
                    LinkTarget::KeyedTerm(_) => LinkTarget::Term { id: *id },
                    _ => LinkTarget::Item { id: *id },
                };
            }
        });
    }
    Ok(())
}

/// Delete menu `name` as `actor` (`menus.administer`); the built-in menus are refused (409).
/// Audited `menu.delete`.
pub async fn delete_menu(ctx: &AppContext, actor: &Actor, name: &str) -> Result<()> {
    if BUILT_IN.iter().any(|(built_in, _)| *built_in == name) {
        return Err(Error::conflict(
            Text::from(msg!("kernel-paths-built-in-menus")).current(),
        ));
    }
    let menu = ctx.paths.menu(name).await?;
    delete_menu_over(ctx, actor, menu).await
}

/// [`delete_menu`] of `menu`, a menu of the site as the caller read it: refused as a conflict when
/// the stored menu is no longer that under the gate's lock, so a link added meanwhile does not go
/// with it (seventy-first review BL15).
pub(crate) async fn delete_menu_over(ctx: &AppContext, actor: &Actor, menu: Menu) -> Result<()> {
    let document = menus::document(menu.name.as_str());
    write_documents_over(
        ctx,
        actor,
        (MENUS_ADMINISTER, Some((document.as_str(), &menu))),
        vec![(document.clone(), None)],
        MENU_DELETE,
        Target::config(&document),
        json!({ "menu": menu }),
    )
    .await
}

/// The id of the link the content form gives item `id` (unique, at most 32 characters).
pub fn item_link_id(id: Uuid) -> String {
    let simple = id.simple().to_string();
    format!("i{}", simple.get(1..).unwrap_or(&simple))
}

/// Remove the link `id` from `links`, putting its children where it was. Whether it was found.
fn take_link(links: &mut Vec<MenuLink>, id: &str) -> Option<MenuLink> {
    if let Some(index) = links.iter().position(|link| link.id == id) {
        let mut removed = links.remove(index);
        let children = std::mem::take(&mut removed.children);
        for (offset, child) in children.into_iter().enumerate() {
            links.insert(index + offset, child);
        }
        return Some(removed);
    }
    links
        .iter_mut()
        .find_map(|link| take_link(&mut link.children, id))
}

/// The children list of link `parent` (or the top level), and the depth of a link put there.
fn children_of<'a>(
    links: &'a mut Vec<MenuLink>,
    parent: Option<&str>,
    depth: usize,
) -> Option<(&'a mut Vec<MenuLink>, usize)> {
    let Some(parent) = parent else {
        return Some((links, depth));
    };
    for link in links.iter_mut() {
        if link.id == parent {
            return Some((&mut link.children, depth + 1));
        }
        if let Some(found) = children_of(&mut link.children, Some(parent), depth + 1) {
            return Some(found);
        }
    }
    None
}

/// Whether `link` is the one the content form gives the item: by its id, or — in a menu brought
/// from another site, where the item had another id — by the form of its id and by naming the item
/// by its key (`own`).
fn is_form_link(link: &MenuLink, link_id: &str, own: Option<&Reference>) -> bool {
    link.id == link_id
        || (own.is_some()
            && reference(&link.target).as_ref() == own
            && link.id.len() == link_id.len()
            && link
                .id
                .strip_prefix('i')
                .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_hexdigit())))
}

/// How a link names item `id` by its key, when it has one.
async fn own_reference(ctx: &AppContext, id: Uuid) -> Result<Option<Reference>> {
    let names = crate::keys::names_of(&ctx.db, &std::collections::BTreeSet::from([id])).await?;
    Ok(names.into_values().next().and_then(|(entity_type, name)| {
        [crate::CONTENT, crate::terms::TERM]
            .into_iter()
            .find(|known| *known == entity_type)
            .map(|known| (known, name))
    }))
}

/// Where the content form puts an item's link.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MenuPlacement {
    pub menu: String,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub title: String,
}

/// The item's link in the menus (where the content form shows it): its menu, its parent and
/// title.
pub async fn item_link(ctx: &AppContext, id: Uuid) -> Result<Option<Value>> {
    let link_id = item_link_id(id);
    let own = own_reference(ctx, id).await?;
    for menu in ctx.paths.menus().await? {
        for (_, parent, link) in menu.flatten() {
            if is_form_link(link, &link_id, own.as_ref()) {
                return Ok(Some(json!({
                    "menu": menu.name,
                    "id": link.id,
                    "parent": parent,
                    "title": link.title,
                })));
            }
        }
    }
    Ok(None)
}

/// The menu link target of item `id` of the routed type `entity_type`.
fn link_target(entity_type: &str, id: Uuid) -> Result<LinkTarget> {
    match entity_type {
        crate::CONTENT => Ok(LinkTarget::Item { id }),
        crate::terms::TERM => Ok(LinkTarget::Term { id }),
        other => Err(Error::internal(format!(
            "no menu link points at items of `{other}`"
        ))),
    }
}

/// The item a link target points at by its id, with its entity type.
fn linked_item(target: &LinkTarget) -> Option<(&'static str, Uuid)> {
    match target {
        LinkTarget::Item { id } => Some((crate::CONTENT, *id)),
        LinkTarget::Term { id } => Some((crate::terms::TERM, *id)),
        LinkTarget::KeyedItem(_)
        | LinkTarget::KeyedTerm(_)
        | LinkTarget::Path { .. }
        | LinkTarget::Url { .. } => None,
    }
}

/// Put the link to `target` (an item or a term) at `placement` (or, with `None`, take it out
/// of every menu), as `actor` (`menus.administer`). One audited `menu.update` per menu changed.
async fn place_item(
    ctx: &AppContext,
    actor: &Actor,
    mut target: LinkTarget,
    placement: Option<&MenuPlacement>,
) -> Result<()> {
    let Some((_, id)) = linked_item(&target) else {
        return Err(Error::internal("a menu placement links an item"));
    };
    let link_id = item_link_id(id);
    let own = own_reference(ctx, id).await?;
    let mut changed: BTreeMap<String, (Menu, Menu)> = BTreeMap::new();
    for menu in ctx.paths.menus().await? {
        let mut after = menu.clone();
        let links = menu.flatten();
        let links = links
            .iter()
            .filter(|(_, _, link)| is_form_link(link, &link_id, own.as_ref()));
        for (_, _, link) in links {
            take_link(&mut after.links, &link.id);
            // A link that named the item by its key goes on doing so.
            if own.is_some() && reference(&link.target) == own {
                target = link.target.clone();
            }
        }
        if after != menu {
            changed.insert(menu.name.to_string(), (menu, after));
        }
    }
    if let Some(placement) = placement {
        let (before, mut after) = match changed.remove(&placement.menu) {
            Some(pair) => pair,
            None => {
                let menu = ctx
                    .paths
                    .menu(&placement.menu)
                    .await
                    .map_err(|_| Error::invalid("menu", msg!("kernel-paths-not-a-menu")))?;
                (menu.clone(), menu)
            }
        };
        let Some((siblings, depth)) = children_of(&mut after.links, placement.parent.as_deref(), 1)
        else {
            return Err(Error::invalid(
                "menu",
                msg!("kernel-paths-parent-not-in-menu"),
            ));
        };
        if depth > MAX_DEPTH {
            return Err(Error::invalid(
                "menu",
                msg!("kernel-paths-menu-depth", max = MAX_DEPTH),
            ));
        }
        let position = siblings
            .iter()
            .map(|link| link.position)
            .max()
            .map_or(0, |position| {
                position.saturating_add(1).min(menus::MAX_POSITION)
            });
        siblings.push(MenuLink {
            id: link_id,
            title: placement.title.clone(),
            target,
            position,
            enabled: true,
            children: Vec::new(),
        });
        changed.insert(placement.menu.clone(), (before, after));
    }
    for (_, (before, after)) in changed {
        // A link the form adds points at an item its author may view, as in the menu editor
        // (twentieth review L7).
        check_new_targets(ctx, actor, &before, &after)
            .await
            .map_err(|error| match error {
                Error::Validation(_) => Error::invalid("menu", msg!("kernel-paths-link-not-shown")),
                other => other,
            })?;
        let after = after.normalised().map_err(|errors| {
            let message = errors
                .iter()
                .flat_map(|(_, messages)| messages.iter().cloned())
                .next()
                .unwrap_or_else(|| msg!("kernel-paths-menu-not-valid").into());
            Error::invalid("menu", message)
        })?;
        let document = menus::document(after.name.as_str());
        write_documents(
            ctx,
            actor,
            MENUS_ADMINISTER,
            vec![(
                document.clone(),
                Some(serde_json::to_value(&after).map_err(Error::internal)?),
            )],
            MENU_UPDATE,
            Target::config(&document),
            json!({ "before": before, "after": after, "item": id }),
        )
        .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// The content form
// ---------------------------------------------------------------------------------------

/// Deserialize a present key (even `null`) as `Some`.
fn present<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize)]
struct PathInput {
    #[serde(default)]
    alias: String,
    #[serde(default)]
    manual: bool,
}

#[derive(Debug, Deserialize)]
struct FormInput {
    #[serde(default)]
    path: Option<PathInput>,
    #[serde(default)]
    meta: Option<ItemMeta>,
    #[serde(default, deserialize_with = "present")]
    menu: Option<Option<MenuPlacement>>,
}

/// What the content form asks for besides the item itself, checked before the item is saved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormPaths {
    /// `Some(Some(path))`: this manual alias; `Some(None)`: no manual alias (follow the
    /// pattern, or none); `None`: not sent.
    alias: Option<(bool, Option<String>)>,
    meta: Option<ItemMeta>,
    /// `Some(None)` removes the item's link.
    menu: Option<Option<MenuPlacement>>,
}

/// Check the item form's `path`, `meta` and `menu` (errors keyed `path.alias`, `menu`;
/// changing menus needs `menus.administer`, else 403) for an item of `entity_type` (a type
/// with public pages; any other has none). Nothing is written yet.
pub async fn parse_form(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &Identifier,
    input: &crate::Input,
) -> Result<FormPaths> {
    if !ctx.paths.routed().contains(entity_type.as_str()) {
        return Ok(FormPaths::default());
    }
    let input: FormInput = input.parse()?;
    let alias = match input.path {
        None => None,
        Some(PathInput { manual: false, .. }) => Some((false, None)),
        Some(PathInput {
            manual: true,
            alias,
        }) if alias.trim().is_empty() => Some((true, None)),
        Some(PathInput {
            manual: true,
            alias,
        }) => Some((
            true,
            Some(super::check_address(ctx, &alias, "path.alias").await?),
        )),
    };
    if let Some(Some(placement)) = &input.menu {
        if !principal.can(MENUS_ADMINISTER) {
            return Err(menus_need_permission());
        }
        let menu = ctx
            .paths
            .menu(&placement.menu)
            .await
            .map_err(|_| Error::invalid("menu", msg!("kernel-paths-not-a-menu")))?;
        if let Some(parent) = &placement.parent
            && !menu.flatten().iter().any(|(_, _, link)| &link.id == parent)
        {
            return Err(Error::invalid(
                "menu",
                msg!("kernel-paths-parent-not-in-menu"),
            ));
        }
    } else if matches!(input.menu, Some(None)) && !principal.can(MENUS_ADMINISTER) {
        return Err(menus_need_permission());
    }
    Ok(FormPaths {
        alias,
        meta: input.meta.map(ItemMeta::cleaned),
        menu: input.menu.map(|placement| {
            placement.map(|mut placement| {
                placement.title = corlith_paths::menu::clean_text(
                    &placement.title,
                    corlith_paths::menu::MAX_TITLE_CHARS,
                );
                placement
            })
        }),
    })
}

/// The answer when a save of a published item in review stages would change its public
/// settings without publishing (sixteenth review G2).
pub fn held_with_review() -> Text {
    msg!("kernel-paths-held-with-review").into()
}

/// Before a save of stored item `id` (making move `request`, if any): refused when `form`
/// would change what the public sees of it now — its address, page metadata (`noindex`
/// included) or menu place — while the save does not publish it. An item in review stages
/// whose row is live keeps its public settings until a version is published: a change to
/// them waits for the same move as its content (sixteenth review G2: a pending version's
/// manual alias or description would otherwise be public at once, without review). The one
/// write path stays [`apply_form`], after the save.
pub async fn check_held(
    ctx: &AppContext,
    id: Uuid,
    form: &FormPaths,
    request: Option<&crate::stages::items::MoveRequest>,
) -> Result<()> {
    let stored = ctx.entities.get_raw(id).await?;
    if !ctx.paths.routed().contains(stored.entity_type.as_str()) || !stored.status {
        return Ok(());
    }
    let Some(set) = ctx.entity_access.stage_set_of(&stored).await? else {
        return Ok(());
    };
    let publishes = request
        .and_then(|request| set.move_named(&request.name))
        .and_then(|mv| set.stage(mv.to.as_str()))
        .is_some_and(|stage| stage.live);
    if publishes {
        return Ok(());
    }
    let (item, slot) = if stored.is_translation() {
        (stored.item_id(), stored.language.as_str())
    } else {
        (stored.id, NO_LANGUAGE)
    };
    if let Some(wanted) = &form.alias {
        let current = ctx
            .paths
            .store()
            .alias_of(stored.entity_type.as_str(), item, slot)
            .await?;
        let manual = current.as_ref().filter(|alias| alias.manual);
        let changed = match wanted {
            (false, _) => manual.is_some(),
            (true, Some(path)) => manual.is_none_or(|alias| &alias.path != path),
            (true, None) => manual.is_some(),
        };
        if changed {
            return Err(Error::invalid("path.alias", held_with_review()));
        }
    }
    if stored.is_translation() {
        return Ok(());
    }
    if let Some(meta) = &form.meta
        && *meta
            != ctx
                .paths
                .store()
                .metadata(stored.id)
                .await?
                .unwrap_or_default()
    {
        return Err(Error::invalid("meta", held_with_review()));
    }
    if let Some(placement) = &form.menu {
        let link = item_link(ctx, stored.id).await?;
        let same = match (placement, &link) {
            (None, None) => true,
            (Some(placement), Some(link)) => {
                link["menu"].as_str() == Some(placement.menu.as_str())
                    && link["parent"].as_str() == placement.parent.as_deref()
                    && link["title"].as_str() == Some(placement.title.as_str())
            }
            _ => false,
        };
        if !same {
            return Err(Error::invalid("menu", held_with_review()));
        }
    }
    Ok(())
}

/// Write what [`parse_form`] checked for the saved `entity`; returns its alias afterwards.
///
/// The addresses follow the item's **current** version as stored (its row), not `entity`: a
/// save of an item in review stages may have written a pending version, which changes nothing
/// anyone sees — its title must never name a generated alias (nor leave a redirect at the
/// slug before it) while the published version stays current. What its writes push out of the
/// item's history is audited as `principal`'s.
pub async fn apply_form(
    ctx: &AppContext,
    principal: &Principal,
    entity: &Entity,
    form: FormPaths,
) -> Result<Option<String>> {
    super::acting_for(principal, apply_form_now(ctx, principal, entity, form)).await
}

/// [`apply_form`], in the principal's name.
async fn apply_form_now(
    ctx: &AppContext,
    principal: &Principal,
    entity: &Entity,
    form: FormPaths,
) -> Result<Option<String>> {
    if !ctx.paths.routed().contains(entity.entity_type.as_str()) {
        return Ok(None);
    }
    let current = ctx.entities.get_raw(entity.id).await?;
    let entity = &current;
    let entity_type = entity.entity_type.as_str();
    let paths = &ctx.paths;
    // A translation's alias is its item's alias in the translation's language; page metadata
    // and menu places belong to the item (its original).
    let (item, slot) = if entity.is_translation() {
        (entity.item_id(), entity.language.as_str())
    } else {
        (entity.id, NO_LANGUAGE)
    };
    match form.alias {
        None => {
            super::refresh_generated(ctx, entity).await?;
        }
        Some((true, Some(path))) => {
            // An explicit alias of the form takes the next free path, never another item's
            // old address (twentieth review L3: only the audited alias editor may, for those
            // who manage redirects). It keeps the sources of the address it replaces that it
            // still names (twenty-second review N2).
            let sources = match paths.store().alias_of(entity_type, item, slot).await? {
                Some(current) => super::generated::manual_sources(ctx, &current, &path).await?,
                None => Vec::new(),
            };
            paths
                .write_alias(&AliasRequest {
                    entity_type: entity_type.to_owned(),
                    entity_id: item,
                    language: slot.to_owned(),
                    path,
                    manual: true,
                    sources,
                    leave_redirect: true,
                    displace: false,
                    keep_redirects: paths.settings().await?.redirects_per_item,
                })
                .await?;
        }
        Some((true, None)) => {
            if entity.is_translation() {
                paths.remove_alias_in(entity_type, item, slot).await?;
            } else {
                paths.remove_alias(entity_type, item).await?;
            }
        }
        Some((false, _)) => {
            super::generated::follow_pattern(ctx, entity, true, Audit::Each).await?;
        }
    }
    if entity.is_translation() {
        return paths.alias_of_in(entity_type, item, slot).await;
    }
    if let Some(meta) = &form.meta {
        paths.write_meta(entity_type, entity.id, meta).await?;
    }
    if let Some(placement) = &form.menu {
        place_item(
            ctx,
            &principal.actor(),
            link_target(entity_type, entity.id)?,
            placement.as_ref(),
        )
        .await?;
    }
    paths.alias_of(entity_type, entity.id).await
}

// ---------------------------------------------------------------------------------------
// Regenerating aliases
// ---------------------------------------------------------------------------------------

/// The background job that brings every generated alias in line with its pattern (and gives
/// items without an alias one): `entity_type` limits it to one routed type (`content`, `term`),
/// `subtype` to one of its subtypes (a content type, a term set). Translations follow their
/// item.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RegenerateAliases {
    #[serde(default)]
    pub entity_type: Option<String>,
    #[serde(default)]
    pub subtype: Option<String>,
}

/// The key/value namespace and key of the regeneration's progress.
const PROGRESS: (&str, &str) = ("paths", "regenerate");

async fn set_progress(ctx: &AppContext, progress: &Value) {
    let saved = match Identifier::new(PROGRESS.0) {
        Ok(namespace) => ctx.kv.namespace(namespace).set(PROGRESS.1, progress).await,
        Err(error) => Err(error),
    };
    if let Err(error) = saved {
        tracing::warn!(%error, "could not record the progress of alias regeneration");
    }
}

/// The progress of the last regeneration (`RegenerateStatus` of docs/PAGES.md), if any.
pub async fn regenerate_status(ctx: &AppContext) -> Result<Option<Value>> {
    ctx.kv
        .namespace(Identifier::new(PROGRESS.0)?)
        .get(PROGRESS.1)
        .await
}

/// The refusal of a menu change by someone without `menus.administer`.
fn menus_need_permission() -> Error {
    Error::access_denied(Text::from(msg!("kernel-paths-menus-need-permission")).current())
}

/// Queue the regeneration as `actor` (`paths.administer`): `entity_type` empty: every routed
/// type (or, with a `subtype`, content); `subtype` empty: every subtype of it. Errors keyed
/// `subtype`. Audited `paths.alias.regenerate`. Only one runs at a time.
pub async fn enqueue_regenerate(
    ctx: &AppContext,
    actor: &Actor,
    entity_type: &str,
    subtype: &str,
) -> Result<()> {
    let not_a_subtype = || Error::invalid("subtype", msg!("kernel-paths-not-a-content-type"));
    let entity_type = match (entity_type.trim(), subtype.trim()) {
        ("", "") => None,
        // A subtype named alone is a content type (as before term sets had patterns).
        ("", _) => Some(crate::CONTENT.to_owned()),
        (name, _) if ctx.paths.routed().contains(name) => Some(name.to_owned()),
        _ => return Err(not_a_subtype()),
    };
    let subtype = match (subtype.trim(), &entity_type) {
        ("", _) | (_, None) => None,
        (name, Some(entity_type)) => {
            let name = Identifier::new(name).map_err(|_| not_a_subtype())?;
            ctx.subtypes
                .get(&Identifier::new(entity_type.as_str())?, &name)
                .await
                .map_err(|_| not_a_subtype())?;
            Some(name.to_string())
        }
    };
    let producer = ctx
        .paths
        .producer()
        .ok_or_else(|| Error::internal("the paths module has no job producer"))?
        .clone();
    let job = RegenerateAliases {
        entity_type: entity_type.clone(),
        subtype: subtype.clone(),
    };
    let lock = ctx.governance.lock().await?;
    lock.require(actor, PATHS_ADMINISTER).await?;
    // The job, its "queued" progress and the audit record in the gate's one transaction
    // (twenty-second review N11): no worker sees the job before its progress says queued, a
    // failed enqueue leaves no "queued" behind, and a request that finds a job waiting or
    // running (the unique key) leaves that job's progress alone.
    let mut tx = lock.db().begin_write().await?;
    let enqueued = ctx
        .jobs
        .jobs()
        .enqueue_in(
            &mut tx,
            NewJob::new(&producer, &job)?.unique_key("paths.regenerate"),
        )
        .await?;
    tx.commit().await?;
    if !enqueued.deduplicated {
        ctx.kv
            .on(lock.db())
            .namespace(Identifier::new(PROGRESS.0)?)
            .set(
                PROGRESS.1,
                &json!({
                    "state": "queued", "entity_type": entity_type, "subtype": subtype,
                    "total": 0, "done": 0, "changed": 0, "started_at": null,
                    "finished_at": null, "error": null,
                }),
            )
            .await?;
    }
    let scope = scope(entity_type.as_deref(), subtype.as_deref());
    lock.record(
        actor,
        ALIAS_REGENERATE,
        Target::of("alias", scope),
        json!({ "entity_type": entity_type, "subtype": subtype }),
    )
    .await?;
    lock.release().await?;
    ctx.jobs.jobs().wake();
    Ok(())
}

/// The routed types regeneration `job` covers: the one it names, or — a subtype named alone
/// — content, as when it is queued (twentieth review L10: a job queued before term sets had
/// patterns names no entity type), or every one.
fn regenerated_types(job: &RegenerateAliases, routed: &super::RoutedTypes) -> Vec<&'static str> {
    let wanted = match (&job.entity_type, &job.subtype) {
        (Some(entity_type), _) => Some(entity_type.as_str()),
        (None, Some(_)) => Some(crate::CONTENT),
        (None, None) => None,
    };
    routed
        .iter()
        .map(|routed| routed.entity_type)
        .filter(|name| wanted.is_none_or(|wanted| wanted == *name))
        .collect()
}

/// Run the regeneration (the job's handler): each item's generated alias — and each of its
/// translations' — follows its subtype's pattern; manual aliases are kept. Progress is
/// recorded as it goes (`total` and `done` count items, `changed` their addresses, translations'
/// among them). Audited once, `paths.alias.regenerate`, when it changed any: the count is written
/// with each change ([`Run`]), so an attempt that is stopped has recorded what it changed.
pub async fn regenerate(
    ctx: &AppContext,
    job: &RegenerateAliases,
    context: &JobContext,
) -> Result<u64> {
    let started = Utc::now();
    let progress = |state: &str, total: u64, done: u64, changed: u64, error: Option<&str>| {
        json!({
            "state": state, "entity_type": job.entity_type, "subtype": job.subtype,
            "total": total, "done": done, "changed": changed, "started_at": started,
            "finished_at": (state == "done" || state == "failed").then(Utc::now),
            "error": error,
        })
    };
    let types = regenerated_types(job, ctx.paths.routed());
    let (mut total, mut done, mut changed) = (0_u64, 0_u64, 0_u64);
    // The run is the system's; who asked for it is in the record made when it was queued.
    let run = Run::new(
        ctx,
        ALIAS_REGENERATE,
        scope(job.entity_type.as_deref(), job.subtype.as_deref()),
        json!({ "entity_type": job.entity_type, "subtype": job.subtype }),
    );
    let outcome = async {
        for entity_type in types {
            let mut query = EntityQuery::new(Identifier::new(entity_type)?)
                .sort(SortKey::CreatedAt, Direction::Asc)
                .limit(corlith_entity::MAX_LIMIT);
            if let Some(subtype) = &job.subtype {
                query = query.subtype(Identifier::new(subtype.as_str())?);
            }
            let query = query.with_context(site_context());
            let mut offset = 0_u64;
            let counted = total;
            loop {
                let page = ctx.entities.query(&query.clone().offset(offset)).await?;
                total = counted + page.total;
                if page.items.is_empty() {
                    break;
                }
                for entity in &page.items {
                    // `done` counts items, `changed` addresses: an item's translations are
                    // brought in line with it.
                    run.reached("done", done + 1);
                    let versions = std::iter::once(entity.clone())
                        .chain(crate::language::translation::translations_of(ctx, entity).await?);
                    for version in versions {
                        if context.is_cancelled() {
                            return Err(Error::conflict("the regeneration was cancelled"));
                        }
                        // One version whose alias cannot be made (every free form of it taken)
                        // keeps the job going.
                        let audit = Audit::Run(&run);
                        match super::generated::follow_pattern(ctx, &version, false, audit).await {
                            Ok(done) => {
                                if done.moved {
                                    changed += 1;
                                }
                            }
                            Err(Error::Validation(problems)) => {
                                tracing::warn!(%problems, id = %version.id, "could not regenerate an alias; skipped");
                            }
                            Err(error) => return Err(error),
                        }
                    }
                    done += 1;
                }
                offset += page.items.len() as u64;
                set_progress(ctx, &progress("running", total, done, changed, None)).await;
            }
        }
        Ok(())
    }
    .await;
    run.ended(ctx).await?;
    match outcome {
        Ok(()) => {
            set_progress(ctx, &progress("done", total.max(done), done, changed, None)).await;
            Ok(changed)
        }
        Err(error) => {
            set_progress(
                ctx,
                &progress("failed", 0, 0, 0, Some(&error.public_message())),
            )
            .await;
            Err(error)
        }
    }
}

/// What a regeneration covers, as its records name it.
fn scope(entity_type: Option<&str>, subtype: Option<&str>) -> String {
    match (entity_type, subtype) {
        (Some(entity_type), Some(subtype)) => format!("{entity_type}.{subtype}"),
        (Some(entity_type), None) => entity_type.to_owned(),
        _ => "*".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seventy-first review BL15: a menu that changed since it was read is not deleted with what
    /// somebody put into it in between.
    #[corlith_db::test]
    async fn a_menu_goes_only_as_it_was_read(db: corlith_db::Db) {
        let app = crate::AppBuilder::testing(db).build().await.expect("built");
        let (ctx, system) = (app.context(), Actor::system());
        let read = create_menu(ctx, &system, "extra", "Extra")
            .await
            .expect("made");
        let now = save_menu(ctx, &system, "extra", "Theirs", Vec::new())
            .await
            .expect("changed");
        let refused = delete_menu_over(ctx, &system, read).await;
        assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
        assert!(ctx.paths.menu("extra").await.is_ok());
        // The same of its name: the links somebody added since are not put back.
        let stale = Menu {
            label: "Extra".to_owned(),
            ..now.clone()
        };
        let refused = relabel_menu_over(ctx, &system, stale, "Mine").await;
        assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
        let now = relabel_menu_over(ctx, &system, now, "Mine")
            .await
            .expect("renamed");
        delete_menu_over(ctx, &system, now).await.expect("deleted");
        assert!(ctx.paths.menu("extra").await.is_err());
    }

    /// Exploit: an import gives an address only as somebody who administers them, and exactly the
    /// one asked for: never another item's, nor one with a number behind it.
    #[corlith_db::test]
    async fn an_address_is_given_by_who_may_and_as_it_is_said(db: corlith_db::Db) {
        let app = crate::AppBuilder::testing(db).build().await.expect("built");
        let (ctx, system) = (app.context(), Actor::system());
        let (first, second) = (Uuid::now_v7(), Uuid::now_v7());
        let of = |id| (crate::CONTENT, id, NO_LANGUAGE);
        let nobody = Actor::user(Uuid::now_v7());
        let refused = give_address(ctx, &nobody, of(first), "/mine").await;
        assert!(
            matches!(refused, Err(Error::AccessDenied(_))),
            "{refused:?}"
        );
        give_address(ctx, &system, of(first), "/mine")
            .await
            .expect("given");
        for refused in [
            give_address(ctx, &system, of(second), "/mine").await,
            address_fits(ctx, of(second), "/mine").await,
        ] {
            assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
        }
        address_fits(ctx, of(second), "/theirs")
            .await
            .expect("free");
        let store = ctx.paths.store();
        let held = store
            .alias_of(crate::CONTENT, first, NO_LANGUAGE)
            .await
            .expect("read")
            .expect("held");
        assert_eq!((held.path.as_str(), held.manual), ("/mine", true));
        let none = store
            .alias_of(crate::CONTENT, second, NO_LANGUAGE)
            .await
            .expect("read");
        assert!(none.is_none(), "neither the refusals nor the try wrote one");
    }

    /// An address written by a plugin's call is recorded as the plugin's; one nobody in
    /// particular writes, as the system's. (The operator's: `corlith-cli`, `content_files.rs`.)
    #[corlith_db::test]
    async fn an_address_write_is_recorded_as_whose_it_is(db: corlith_db::Db) {
        let app = crate::AppBuilder::testing(db).build().await.expect("built");
        let ctx = app.context();
        save_pattern(
            ctx,
            &Actor::system(),
            "content",
            "article",
            "{title}",
            "",
            "",
        )
        .await
        .expect("pattern");
        let save = |title: &str| {
            let item = corlith_entity::NewEntity::new(
                Identifier::new(crate::CONTENT).expect("name"),
                Identifier::new("article").expect("name"),
                corlith_entity::EntityData::new(title)
                    .published(true)
                    .field("body", json!("Body")),
            );
            async move {
                ctx.entities
                    .create(item, corlith_entity::RevisionMeta::default())
                    .await
                    .map(drop)
            }
        };
        let plugin = Identifier::new("tests").expect("name");
        super::super::as_plugin(&plugin, save("by plugin"))
            .await
            .expect("written");
        save("by nobody").await.expect("written");
        crate::revisions::carry_out(ctx).await.expect("carried");
        let entries = crate::governance::audit_log(
            ctx,
            &crate::governance::AuditQuery {
                action: Some(ALIAS_UPDATE.name().to_owned()),
                limit: 10,
                ..Default::default()
            },
        )
        .await
        .expect("audit")
        .entries;
        let who = |path: &str| {
            entries
                .iter()
                .find(|entry| entry.summary["after"] == json!(path))
                .map(|entry| entry.actor_kind.clone())
        };
        assert_eq!(who("/by-plugin").as_deref(), Some("plugin"), "{entries:?}");
        assert_eq!(who("/by-nobody").as_deref(), Some("system"));
    }

    #[test]
    fn a_subtype_named_alone_regenerates_content_only() {
        let routed = super::super::RoutedTypes::new([
            super::super::routed::CONTENT_ROUTE,
            super::super::routed::TERM_ROUTE,
        ])
        .expect("types");
        let job = |entity_type: Option<&str>, subtype: Option<&str>| RegenerateAliases {
            entity_type: entity_type.map(str::to_owned),
            subtype: subtype.map(str::to_owned),
        };
        // A job queued before term sets had patterns: a subtype, no entity type.
        let queued: RegenerateAliases =
            serde_json::from_value(json!({ "subtype": "article" })).expect("job");
        assert_eq!(regenerated_types(&queued, &routed), ["content"]);
        assert_eq!(
            regenerated_types(&job(None, None), &routed),
            ["content", "term"]
        );
        assert_eq!(
            regenerated_types(&job(Some("term"), Some("topics")), &routed),
            ["term"]
        );
    }
}
