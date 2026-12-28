//! Placements: the site's pieces in zones (`corlith_theme::placements`), stored as
//! configuration and resolved for one page and one viewer.
//!
//! * **Stored** as `theme.placements` (owner `placements.administer`): changed only through the
//!   authority gate, audited (`theme.placements.update`); what a piece names (a menu, a
//!   `block` item, a term set, a plugin's piece hook) is checked when saved, and tolerated
//!   when missing later (the piece is left out). An item is placed by its id or by its stable key
//!   (`key:<type>/<key>`), by an actor who may view it.
//! * **Resolved per viewer**, server-side, after the page cache: each piece shows only what
//!   the viewer may see — a menu through the same restricted listing as the page's menus, a
//!   content piece only when the viewer may view the item (`EntityAccess::load`), with its
//!   field access and presentation, a term list restricted in the query. Visibility conditions
//!   (paths, page kinds, content types, roles, language) are evaluated here, never in the
//!   browser. A page's path is its address without the language's URL prefix; its language is
//!   the request's (`crate::language::RequestLanguage`). Pieces that show content show the
//!   version the viewer sees in that language, by the same fallback rules as pages
//!   (`crate::language::translation::shown`), and link with that language's addresses.
//! * **Cached** only for visitors whose pages are cached (not signed in, nothing deciding per
//!   request): keyed by the shared change counter, the page and its language, tagged with the placements
//!   document, never when a piece shows a private file. Signed-in viewers' pieces are resolved
//!   per request, so a piece one role may see never reaches another from a cache. The pieces
//!   never enter the page cache itself: they reach a page in its `layout` prop (or, on
//!   sign-in and error pages, in the `theme` shared prop), both built per response.
//! * **Plugin pieces** come only from the plugin's own hook `<plugin id>.piece`, asked after
//!   the cache of the zones and kept (or not) as the plugin declares: see
//!   `crate::plugin_public::pieces`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use corlith_auth::Principal;
use corlith_cache::{Computed, Tag};
use corlith_core::{Error, Identifier, KeyName, Result, ValidationErrors, msg};
use corlith_entity::{Direction, Entity, EntityQuery, SortKey};
use corlith_theme::placements::{PLACEMENTS_DOCUMENT, PieceSpec, Placement, Placements, Shows};
use corlith_theme::{PageContext, PageKind};
use serde_json::{Map, Value, json};

use crate::boxed::Boxed;
use crate::context::AppContext;
use crate::governance::{Actor, Target};
use crate::keys::Viewer;
use crate::terms::TERM;

/// Place pieces into zones.
pub const PLACEMENTS_ADMINISTER: &str = "placements.administer";
/// Audit action.
pub const PLACEMENTS_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::THEME_PLACEMENTS_UPDATE;
/// The entity type of custom content pieces.
pub const BLOCK: &str = "block";
/// How long anonymous visitors' resolved pieces are kept (an entry of an older change counter
/// is read by nobody; this lets the backend prune it).
const PIECES_TTL: Duration = Duration::from_secs(3600);

/// The hook a plugin answers for its pieces: `<plugin id>.piece` (its own namespace).
pub fn piece_hook(plugin: &Identifier) -> String {
    format!("{plugin}.piece")
}

/// The stored placements (none when nothing was saved; a malformed document is logged and
/// treated as none).
pub async fn stored(ctx: &AppContext) -> Result<Placements> {
    Ok(ctx
        .themes
        .document::<Placements>(PLACEMENTS_DOCUMENT)
        .await?
        .unwrap_or_default())
}

/// Problems with what `placements` name, on top of their shape (`Placements::check`).
///
/// Boxed ([`corlith_core::boxed`]).
fn check_references<'a>(
    ctx: &'a AppContext,
    actor: &'a Actor,
    placements: &'a Placements,
) -> Boxed<'a, Result<ValidationErrors>> {
    Box::pin(check_references_now(ctx, actor, placements))
}

/// The items the content pieces of `placements` name, as written: an id or `key:<type>/<key>`.
pub fn named_items(placements: &Placements) -> BTreeSet<String> {
    let items = placements.placements.iter();
    items
        .filter_map(|placement| match &placement.piece {
            PieceSpec::Content { item } => Some(item.clone()),
            _ => None,
        })
        .collect()
}

/// Those of `items` (as [`named_items`] gives them) that name a block `viewer` may view, with it.
/// One that is not there and one the viewer may not view are both left out.
pub(crate) async fn blocks_named(
    ctx: &AppContext,
    viewer: Viewer<'_>,
    items: BTreeSet<String>,
) -> Result<BTreeMap<String, Entity>> {
    let id = |item: &str| uuid::Uuid::parse_str(item).ok();
    let name = |item: &str| Some((BLOCK, KeyName::parse(item)?));
    let ids = items.iter().filter_map(|item| id(item)).collect();
    let names = items.iter().filter_map(|item| name(item)).collect();
    let seen = crate::keys::viewable(ctx, viewer, BLOCK, &ids).await?;
    let keyed = crate::keys::seen(ctx, viewer, &names).await?;
    Ok(items
        .into_iter()
        .filter_map(|item| {
            let block = match (id(&item), name(&item)) {
                (Some(id), _) => seen.iter().find(|block| block.id == id),
                (_, Some(name)) => keyed.get(&name),
                _ => None,
            };
            let block = block.cloned()?;
            Some((item, block))
        })
        .collect())
}

/// [`blocks_named`] by the pieces of `placements`, as `principal` may view them.
pub async fn placed_blocks(
    ctx: &AppContext,
    principal: &Principal,
    placements: &Placements,
) -> Result<BTreeMap<String, Entity>> {
    blocks_named(ctx, Viewer::Of(principal), named_items(placements)).await
}

/// Which of the items `placements` name may be placed: those `actor` may view, and those a piece
/// names already. One that is not there and one the actor may not view are one answer.
async fn placeable_items(
    ctx: &AppContext,
    actor: &Actor,
    placements: &Placements,
) -> Result<BTreeSet<String>> {
    let mut placeable = named_items(&stored(ctx).await?);
    let added = &named_items(placements) - &placeable;
    let principal = crate::paths::viewer_of(ctx, actor).await?;
    let seen = blocks_named(ctx, Viewer::from(&principal), added).await?;
    placeable.extend(seen.into_keys());
    Ok(placeable)
}

async fn check_references_now(
    ctx: &AppContext,
    actor: &Actor,
    placements: &Placements,
) -> Result<ValidationErrors> {
    let mut errors = placements.check();
    let placeable = placeable_items(ctx, actor, placements).await?;
    let languages = ctx.languages.settings().await?;
    let menus: Vec<String> = ctx
        .paths
        .menus()
        .await?
        .into_iter()
        .map(|menu| menu.name.to_string())
        .collect();
    let listings = crate::listings::stored(ctx).await?;
    for placement in &placements.placements {
        let at = format!("placements.{}", placement.id);
        // A language condition names one of the site's languages (codes are stored lower case).
        for language in &placement.conditions.languages {
            if languages.language(&language.to_ascii_lowercase()).is_none() {
                errors.add(
                    format!("{at}.conditions.languages"),
                    msg!(
                        "kernel-themes-not-a-site-language",
                        language = language.as_str()
                    ),
                );
            }
        }
        match &placement.piece {
            PieceSpec::Menu { menu } => {
                if !menus.iter().any(|known| known == menu.as_str()) {
                    errors.add(
                        format!("{at}.menu"),
                        msg!("kernel-themes-not-a-menu", menu = menu.as_str()),
                    );
                }
            }
            PieceSpec::Content { item } => {
                if !placeable.contains(item) {
                    errors.add(format!("{at}.item"), msg!("kernel-themes-not-a-block"));
                }
            }
            PieceSpec::Terms { set, .. } => {
                if ctx
                    .subtypes
                    .get(&Identifier::new(TERM)?, set)
                    .await
                    .is_err()
                {
                    errors.add(
                        format!("{at}.set"),
                        msg!("kernel-themes-not-a-term-set", set = set.as_str()),
                    );
                }
            }
            PieceSpec::Plugin {
                plugin,
                name,
                settings,
            } => {
                let placed = crate::plugin_public::pieces::Placed {
                    plugin: plugin.clone(),
                    name: name.clone(),
                    settings: settings.clone(),
                };
                let problems = crate::plugin_public::pieces::problems(ctx, &placed).await?;
                for (field, messages) in problems.iter() {
                    for message in messages {
                        errors.add(format!("{at}.{field}"), message.clone());
                    }
                }
            }
            PieceSpec::Listing { listing, .. } => {
                if !listings
                    .iter()
                    .any(|known| known.name.as_str() == listing.as_str())
                {
                    errors.add(
                        format!("{at}.listing"),
                        msg!("kernel-themes-not-a-listing", listing = listing.as_str()),
                    );
                }
            }
            PieceSpec::Branding { .. } | PieceSpec::Text { .. } | PieceSpec::Search {} => {}
        }
    }
    Ok(errors)
}

/// Replace the site's placements, as `actor` holding `placements.administer`. Errors keyed
/// `placements…` (see `Placements::check` and the reference checks). Audited
/// `theme.placements.update` with the placements before and after.
pub async fn save(ctx: &AppContext, actor: &Actor, placements: Placements) -> Result<Placements> {
    check_references(ctx, actor, &placements)
        .await?
        .into_result()?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, PLACEMENTS_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = config.get(PLACEMENTS_DOCUMENT).await?;
    config
        .set(
            PLACEMENTS_DOCUMENT,
            &serde_json::to_value(&placements).map_err(Error::internal)?,
        )
        .await?;
    drop(config);
    lock.record(
        actor,
        PLACEMENTS_UPDATE,
        Target::config(PLACEMENTS_DOCUMENT),
        json!({ "before": before, "after": placements }),
    )
    .await?;
    lock.release().await?;
    Ok(placements)
}

/// One resolved piece, and whether it may be shared between anonymous visitors.
struct Resolved {
    piece: Value,
    shareable: bool,
    /// What the live parts of a designed block were filled in from.
    tags: Vec<Tag>,
}

fn title(placement: &Placement) -> Value {
    if placement.title.trim().is_empty() {
        Value::Null
    } else {
        Value::String(placement.title.clone())
    }
}

async fn resolve_piece(
    ctx: &AppContext,
    principal: &Principal,
    page: &PageContext<'_>,
    placement: &Placement,
    menus: &mut Option<std::collections::BTreeMap<String, Vec<corlith_paths::menu::ResolvedLink>>>,
) -> Result<Option<Resolved>> {
    let shared = |piece: Value| {
        Ok(Some(Resolved {
            piece,
            shareable: true,
            tags: Vec::new(),
        }))
    };
    let id = placement.id.as_str();
    match &placement.piece {
        PieceSpec::Branding { show_logo } => shared(
            json!({ "kind": "branding", "id": id, "title": title(placement), "show_logo": show_logo }),
        ),
        PieceSpec::Text { text } => {
            shared(json!({ "kind": "text", "id": id, "title": title(placement), "text": text }))
        }
        PieceSpec::Listing { listing, limit } => {
            listing_piece(ctx, principal, page, placement, listing, *limit).await
        }
        PieceSpec::Search {} => {
            // The search page in the page's language; the same for every viewer.
            let languages = ctx.languages.settings().await?;
            shared(json!({
                "kind": "search",
                "id": id,
                "title": title(placement),
                "action": languages.localized_path(page.language, crate::search::PAGE_PATH),
            }))
        }
        PieceSpec::Menu { menu } => {
            if menus.is_none() {
                *menus = Some(crate::paths::resolved_menus(ctx, principal).await?);
            }
            let Some(mut links) = menus
                .as_ref()
                .and_then(|all| all.get(menu.as_str()))
                .cloned()
            else {
                return Ok(None);
            };
            if links.is_empty() {
                return Ok(None);
            }
            // The links carry the page language's addresses: so does the page's own.
            let languages = ctx.languages.settings().await?;
            let here = languages.localized_path(page.language, &corlith_paths::encode(page.path));
            // An error page's pieces are kept for every address: marked afterwards.
            if page.kind != PageKind::Error {
                corlith_paths::menu::trail(&mut links, &here, None);
            }
            shared(json!({
                "kind": "menu",
                "id": id,
                "title": title(placement),
                "menu": menu,
                "links": serde_json::to_value(links).map_err(Error::internal)?,
            }))
        }
        PieceSpec::Content { item } => {
            let Ok(item) = uuid::Uuid::parse_str(item) else {
                return Ok(None);
            };
            // Only for a viewer who may view the item, in the version they see in the page's
            // language — its translation, a fallback's, else the original — as an item page
            // shows it (anything else: left out, silently).
            let stored = match ctx.entities.get_raw(item).await {
                Ok(stored) if stored.entity_type.as_str() == BLOCK && !stored.is_translation() => {
                    stored
                }
                Ok(_) | Err(Error::NotFound(_)) => return Ok(None),
                Err(error) => return Err(error),
            };
            let entity = match crate::language::translation::shown(
                ctx,
                principal,
                &stored,
                Some(page.language),
            )
            .await
            {
                Ok(Some(entity)) => entity,
                Ok(None) | Err(Error::AccessDenied(_) | Error::Unauthenticated) => {
                    return Ok(None);
                }
                Err(error) => return Err(error),
            };
            let subtype = ctx
                .subtypes
                .get(&entity.entity_type, &entity.subtype)
                .await?;
            let presented =
                crate::presented::present(ctx, principal, &entity, &subtype, corlith_display::FULL)
                    .await?;
            let fields =
                std::collections::BTreeMap::from([(entity.id, presented.entity.fields.clone())]);
            let (markup, urls) =
                crate::presented::finish(ctx, std::slice::from_ref(&presented.tree), &fields)
                    .await?;
            Ok(Some(Resolved {
                piece: json!({
                    "kind": "content",
                    "id": id,
                    "title": title(placement),
                    "item": { "id": entity.id, "title": entity.title, "language": entity.language },
                    "display": serde_json::to_value(&presented.tree).map_err(Error::internal)?,
                    "markup": markup,
                    "media": Value::Object(presented.media.files.clone()),
                    "urls": urls,
                }),
                // A private file is shown only after an access check, per viewer.
                shareable: presented.media.shareable(),
                tags: presented.media.tags,
            }))
        }
        PieceSpec::Terms { set, limit } => {
            let query = EntityQuery::new(Identifier::new(TERM)?)
                .subtype(set.clone())
                .status(true)
                .sort(SortKey::Title, Direction::Asc)
                .limit(u32::from(*limit));
            let found = ctx.entity_access.query(principal, query).await?;
            // Each term as the viewer sees it in the page's language, linked in that language.
            let languages = ctx.languages.settings().await?;
            let shown = crate::language::translation::localize_in(
                ctx,
                principal,
                found.items,
                Some(page.language),
            )
            .await?;
            let ids: Vec<uuid::Uuid> = shown.iter().map(|term| term.id).collect();
            let addresses = crate::language::translation::addresses_for(
                ctx,
                principal,
                TERM,
                &ids,
                page.language,
            )
            .await?;
            let terms: Vec<Value> = shown
                .iter()
                .filter_map(|term| {
                    let href = languages.localized_path(page.language, addresses.get(&term.id)?);
                    Some(json!({ "id": term.id, "title": term.title, "href": href }))
                })
                .collect();
            if terms.is_empty() {
                return Ok(None);
            }
            shared(json!({ "kind": "terms", "id": id, "title": title(placement), "terms": terms }))
        }
        // As placed: what it shows is asked for after the cache of the zones
        // (`crate::plugin_public::pieces::fill`).
        PieceSpec::Plugin {
            plugin,
            name,
            settings,
        } => shared(json!({
            "kind": "plugin",
            "id": id,
            "title": title(placement),
            "plugin": plugin,
            "name": name,
            "settings": settings,
        })),
    }
}

/// A listing piece: the first `limit` results of listing `name` for `principal` in the page's
/// language — each through the listing's own view decision and the viewer's field access
/// (`crate::listings::run`), shown as the listing shows results — linked in that language.
/// Left out when the listing is gone, cannot run or has nothing to show the viewer.
async fn listing_piece(
    ctx: &AppContext,
    principal: &Principal,
    page: &PageContext<'_>,
    placement: &Placement,
    name: &Identifier,
    limit: u8,
) -> Result<Option<Resolved>> {
    let listing = match crate::listings::get(ctx, name.as_str()).await {
        Ok(listing) => listing,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let prepared = crate::listings::prepare(ctx, &listing).await?;
    if prepared.unavailable.is_some() {
        return Ok(None);
    }
    let input = corlith_listing::VisitorInput::default();
    let request = crate::listings::Request {
        input: &input,
        parameter: None,
        limit: Some(u32::from(limit)),
        language: Some(page.language),
        after: None,
    };
    let languages = ctx.languages.settings().await?;
    if let Some(groups) = crate::listings::grouped(ctx, principal, &prepared, &request).await? {
        if groups.items.is_empty() {
            return Ok(None);
        }
        return Ok(Some(Resolved {
            piece: json!({
                "kind": "listing",
                "id": placement.id,
                "title": title(placement),
                "listing": crate::listings::describe(ctx, &prepared, page.language, &languages).await,
                "groups": groups,
                "items": [],
                "displays": {},
                "markup": {},
                "media": {},
                "urls": {},
                "more": groups.more,
            }),
            shareable: true,
            tags: crate::listings::tags(&listing, &[])?,
        }));
    }
    let results = crate::listings::run(ctx, principal, &prepared, &request).await?;
    if results.items.is_empty() {
        return Ok(None);
    }
    let shown = crate::listings::show(ctx, principal, &prepared, &results).await?;
    let trees: Vec<corlith_display::tree::RenderTree> = shown
        .trees
        .values()
        .filter_map(crate::presented::read_tree)
        .collect();
    let fields: std::collections::BTreeMap<uuid::Uuid, Map<String, Value>> = shown
        .items
        .iter()
        .map(|item| (item.id, item.fields.clone()))
        .collect();
    let (markup, mut urls) = crate::presented::finish(ctx, &trees, &fields).await?;
    // The items' own addresses, in the page's language.
    let ids: Vec<uuid::Uuid> = shown.items.iter().map(|item| item.id).collect();
    let own = crate::listings::addresses(
        ctx,
        principal,
        listing.entity_type.as_str(),
        &ids,
        page.language,
    )
    .await?;
    if let Value::Object(urls) = &mut urls {
        urls.extend(own);
    }
    let items: Vec<Value> = shown
        .items
        .iter()
        .map(|item| {
            json!({ "id": item.id, "title": item.title, "subtype": item.subtype, "language": item.language })
        })
        .collect();
    let mut tags = crate::listings::tags(&listing, &results.items)?;
    tags.extend(shown.media.tags.iter().cloned());
    Ok(Some(Resolved {
        piece: json!({
            "kind": "listing",
            "id": placement.id,
            "title": title(placement),
            "listing": crate::listings::describe(ctx, &prepared, page.language, &languages).await,
            "groups": null,
            "items": items,
            "displays": shown.trees,
            "markup": markup,
            "media": Value::Object(shown.media.files.clone()),
            "urls": urls,
            "more": results.more,
        }),
        // A private file is shown only after an access check, per viewer.
        shareable: shown.media.shareable(),
        tags,
    }))
}

/// The pieces of the zones, whether they may be shared, and what they were made of.
type ZonePieces = (Map<String, Value>, bool, Vec<Tag>);

/// The pieces of every zone for `page` and `principal`, by zone name, in order, and whether
/// the result may be shared between anonymous visitors, and what it was made of beside the
/// placements.
fn compute<'a>(
    ctx: &'a AppContext,
    principal: &'a Principal,
    page: &'a PageContext<'a>,
    only: Option<&'a [String]>,
) -> Boxed<'a, Result<ZonePieces>> {
    Box::pin(computed(ctx, principal, page, only))
}

/// `placements` with every item a piece names by its key named by the id that has it now, whoever
/// may view it: the piece decides that by the id. One whose key names nothing stays, and is left
/// out. One statement for all of them, none when no piece names a key.
async fn blocks_by_id(ctx: &AppContext, mut placements: Placements) -> Result<Placements> {
    let name = |piece: &PieceSpec| match piece {
        PieceSpec::Content { item } => KeyName::parse(item).map(|name| (BLOCK, name)),
        _ => None,
    };
    let names = placements.placements.iter();
    let names = names.filter_map(|placed| name(&placed.piece)).collect();
    let held = crate::keys::named_ids(&ctx.db, &names).await?;
    for placed in &mut placements.placements {
        if let Some(id) = name(&placed.piece).and_then(|name| held.get(&name)) {
            placed.piece = PieceSpec::Content {
                item: id.to_string(),
            };
        }
    }
    Ok(placements)
}

async fn computed(
    ctx: &AppContext,
    principal: &Principal,
    page: &PageContext<'_>,
    only: Option<&[String]>,
) -> Result<ZonePieces> {
    // Headings and text pieces in the page's language (configuration translation; the cache
    // of pieces is keyed by the language).
    let placements = ctx
        .config_translations
        .localized(Some(page.language), PLACEMENTS_DOCUMENT, stored(ctx).await?)
        .await;
    let placements = blocks_by_id(ctx, placements).await?;
    let roles: Vec<String> = principal.roles.iter().cloned().collect();
    let mut zones: Map<String, Value> = Map::new();
    let mut shareable = true;
    let mut tags = Vec::new();
    let mut menus = None;
    for placement in placements
        .placements
        .iter()
        .filter(|placement| placement.enabled)
    {
        let shown = match only {
            Some(ids) => ids.contains(&placement.id),
            None => placement.conditions.matches(page, &roles),
        };
        if !shown {
            continue;
        }
        let Some(resolved) = resolve_piece(ctx, principal, page, placement, &mut menus).await?
        else {
            continue;
        };
        shareable &= resolved.shareable;
        tags.extend(resolved.tags);
        if let Value::Array(pieces) = zones
            .entry(placement.zone.name().to_owned())
            .or_insert_with(|| Value::Array(Vec::new()))
        {
            pieces.push(resolved.piece);
        }
    }
    Ok((zones, shareable, tags))
}

/// The pieces of every zone for `page` and `principal` (see the module documentation for what
/// is cached). Never fails a page: a problem is logged and the zones show their defaults.
///
/// Boxed ([`corlith_core::boxed`]), in one function: a check follows its callers by its name.
pub fn pieces<'a>(
    ctx: &'a AppContext,
    principal: &'a Principal,
    page: &'a PageContext<'a>,
) -> Boxed<'a, Value> {
    Box::pin(async move {
        if crate::plugin_visitors::is_bare() {
            return Value::Object(Map::new());
        }
        let result = async {
            // What the page itself left of its budget for live parts; all blocks share it.
            let left = crate::design::live::left_now();
            let kept = ctx.pages.bypass_reason(principal).is_none();
            // Error pages answer any address, so nothing of theirs is kept by address (a flood
            // of unknown ones must not fill the cache): it is kept by which placements the
            // address matches, of which the placements allow only so many, and exactly those
            // are resolved.
            let matched = match (kept, page.kind) {
                (true, PageKind::Error) => Some(matching(ctx, principal, page).await?),
                _ => None,
            };
            let only = matched.as_deref();
            let compute =
                || crate::design::live::with_left(left, compute(ctx, principal, page, only));
            if !kept {
                return Ok::<Value, Error>(Value::Object(compute().await?.0));
            }
            let epoch = crate::plugins::decision_epoch(&ctx.db).await?;
            let shown_on = match only {
                Some(ids) => serde_json::to_string(ids).map_err(Error::internal)?,
                None => page.path.to_owned(),
            };
            let key = format!(
                "pieces:anonymous:e{epoch}{}:{}:{}:{}:{shown_on}",
                left.key(),
                page.kind.name(),
                page.subtype.unwrap_or_default(),
                page.language,
            );
            let mut tags = vec![
                Tag::config(PLACEMENTS_DOCUMENT)?,
                crate::pages::authority_tag()?,
            ];
            let cached = ctx
                .paths
                .bin()
                .get_or_compute_json(&key, || async {
                    let (zones, shareable, more) = compute().await?;
                    tags.extend(more);
                    Ok(Computed {
                        // Not shareable (a private file): not stored, computed again next time.
                        value: shareable.then_some(Value::Object(zones)),
                        ttl: Some(PIECES_TTL),
                        tags,
                    })
                })
                .await;
            match cached {
                Ok(Some(value)) => Ok(value),
                Ok(None) => Ok(Value::Object(compute().await?.0)),
                Err(error) => {
                    tracing::warn!(%error, "the pieces cache failed; resolving directly");
                    Ok(Value::Object(compute().await?.0))
                }
            }
        }
        .await;
        match result {
            Ok(mut zones) => {
                if page.kind == PageKind::Error
                    && let Err(error) = mark_menus(ctx, page, &mut zones).await
                {
                    tracing::warn!(%error, "the menus of an error page mark no link");
                }
                crate::plugin_public::pieces::fill(ctx, principal, page, &mut zones).await;
                zones
            }
            Err(error) => {
                tracing::warn!(%error, "the pieces of this page could not be resolved; the zones show their defaults");
                json!({})
            }
        }
    })
}

/// The ids of the placements `page` shows to `principal`, in order.
async fn matching(
    ctx: &AppContext,
    principal: &Principal,
    page: &PageContext<'_>,
) -> Result<Vec<String>> {
    let roles: Vec<String> = principal.roles.iter().cloned().collect();
    let placements = stored(ctx).await?.placements.into_iter();
    Ok(placements
        .filter(|placed| placed.enabled && placed.conditions.matches(page, &roles))
        .map(|placed| placed.id)
        .collect())
}

/// Mark the link to `page`'s own address, and those above it, in the menus of `zones`: what
/// [`resolve_piece`] leaves out of an error page's pieces, which other addresses share.
async fn mark_menus(ctx: &AppContext, page: &PageContext<'_>, zones: &mut Value) -> Result<()> {
    let languages = ctx.languages.settings().await?;
    let here = languages.localized_path(page.language, &corlith_paths::encode(page.path));
    let lists = zones.as_object_mut().into_iter().flat_map(Map::values_mut);
    for piece in lists.filter_map(Value::as_array_mut).flatten() {
        if piece.get("kind").and_then(Value::as_str) != Some("menu") {
            continue;
        }
        let Some(links) = piece.get_mut("links") else {
            continue;
        };
        let mut marked: Vec<corlith_paths::menu::ResolvedLink> =
            serde_json::from_value(links.take()).map_err(Error::internal)?;
        corlith_paths::menu::trail(&mut marked, &here, None);
        *links = serde_json::to_value(marked).map_err(Error::internal)?;
    }
    Ok(())
}

/// A page context for `kind` at `path` (lower case, without query and without the language's
/// URL prefix) showing an item of `subtype`, in `language`.
pub fn page_context<'a>(
    path: &'a str,
    kind: PageKind,
    subtype: Option<&'a str>,
    language: &'a str,
) -> PageContext<'a> {
    PageContext {
        path,
        kind,
        subtype,
        language,
        shows: None,
    }
}

/// What a public page with a layout shows of pieces: its zones, and those inside its content (by
/// part id).
pub(crate) struct LayoutPieces {
    pub zones: Value,
    pub parts: Map<String, Value>,
    /// The page's address, without the language's prefix.
    pub path: String,
}

/// The pieces of a public page with a layout (home, item, term, listing and search pages, plugins'
/// pages and previews).
pub(crate) async fn for_layout(
    ctx: &AppContext,
    principal: &Principal,
    page: crate::paths::LayoutPage<'_>,
) -> Result<LayoutPieces> {
    use crate::paths::LayoutPage;
    let (code, _) = crate::language::translation::now(ctx).await?;
    let mut shown = None;
    let mut headings: &[Value] = &[];
    let (path, kind, subtype) = match page {
        LayoutPage::Home => ("/".to_owned(), PageKind::Home, None),
        LayoutPage::Page { path, .. } => {
            // Term pages; the preview of an item not saved yet is an item page.
            let kind = if path.to_lowercase().starts_with("/term/") {
                PageKind::Term
            } else {
                PageKind::Item
            };
            (path.to_owned(), kind, None)
        }
        LayoutPage::Listing { path, .. } => (path.to_owned(), PageKind::Listing, None),
        LayoutPage::Search { path, .. } => (path.to_owned(), PageKind::Search, None),
        LayoutPage::Entity { entity, outline } => {
            shown = Some(entity);
            headings = outline;
            let entity_type = entity
                .get("entity_type")
                .and_then(Value::as_str)
                .unwrap_or(crate::CONTENT);
            let routed = ctx.paths.routed().get(entity_type).copied();
            let kind = routed.map_or(PageKind::Item, |routed| routed.page_kind);
            // Content type conditions name content types: a term set is none.
            let subtype = entity
                .get("subtype")
                .and_then(Value::as_str)
                .filter(|_| entity_type == crate::CONTENT);
            let id = entity
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| uuid::Uuid::parse_str(id).ok());
            // The item's address in the page's language (as the visitor reached it).
            let path = match (id, routed) {
                (Some(id), Some(_)) => {
                    crate::language::translation::path_for(ctx, principal, entity_type, id, &code)
                        .await?
                }
                _ => "/".to_owned(),
            };
            (path, kind, subtype)
        }
    };
    // An item or a listing shown as the home page is the home page (`crate::home`): what stands
    // on the front page only stands there whatever is shown there.
    let kind = if path == crate::paths::HOME {
        PageKind::Home
    } else {
        kind
    };
    let lower = path.to_lowercase();
    let mut context = page_context(&lower, kind, subtype, &code);
    // The page was drawn from it, so this visitor sees it. A page made around something else (a
    // preview link's, an error's) comes without one and names nothing.
    context.shows = shown.and_then(|entity| {
        Some(Shows {
            entity_type: entity
                .get("entity_type")
                .and_then(Value::as_str)
                .unwrap_or(crate::CONTENT),
            id: entity.get("id").and_then(Value::as_str)?,
            subtype: entity
                .get("subtype")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            outline: headings,
        })
    });
    if let Some(shows) = context.shows {
        crate::plugin_visits::shown(shows);
    }
    let zones = pieces(ctx, principal, &context).await;
    let parts = match shown {
        Some(entity) => {
            crate::plugin_public::pieces::in_content(ctx, principal, &context, entity).await
        }
        None => Map::new(),
    };
    Ok(LayoutPieces { zones, parts, path })
}
