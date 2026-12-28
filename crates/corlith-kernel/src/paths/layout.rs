//! The public pages' `layout` prop: menus as the visitor may see them, the active trail and
//! breadcrumbs, the canonical URL and the page metadata (docs/PAGES.md, "Paths, menus and
//! page metadata").
//!
//! Built for every response, after the page cache (it never becomes part of a cached page).
//! Menus link items by id: an item the visitor may not view is left out with the links below
//! it, decided by the same restricted listing every list uses. A link that names its item by key
//! is resolved to the id first, and left out when no item has the key: a page cannot tell that
//! from an item the visitor may not view. For visitors who are not signed
//! in (and only while the page cache would cache their pages) the resolved menus are cached,
//! keyed by the shared change counter (moved by every entity write and authority change) and
//! tagged with the menus, the aliases and the authority tag; everyone else's are resolved per
//! request, so no title a role may see reaches another role from a cache.

use std::collections::{BTreeMap, HashMap};

use corlith_auth::Principal;
use corlith_cache::{Computed, Tag};
use corlith_core::{Error, Result};
use corlith_paths::config::{MAX_DESCRIPTION_CHARS, MAX_TITLE_CHARS};
use corlith_paths::menu::{
    LinkTarget, MAX_TITLE_CHARS as MAX_LINK_TITLE, Menu, MenuLink, ResolvedLink, clean_text, trail,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{ALIASES_TAG, MENUS_TAG, META_TAG, hook_menu_links};
use crate::boxed::Boxed;
use crate::context::AppContext;

/// The items `ids` of `entity_type`, as a listing restricted like every list.
fn ids_query(entity_type: &str, ids: Vec<Uuid>) -> Result<corlith_entity::EntityQuery> {
    Ok(
        corlith_entity::EntityQuery::new(corlith_core::Identifier::new(entity_type)?)
            .restrict(corlith_entity::Restriction::Ids(ids))
            .limit(corlith_entity::MAX_LIMIT),
    )
}

/// The entity type of an item page's entity (a routed type: content when it says none).
fn entity_type_of(entity: &Value) -> Result<&'static str> {
    match entity.get("entity_type").and_then(Value::as_str) {
        None | Some(crate::CONTENT) => Ok(crate::CONTENT),
        Some(crate::terms::TERM) => Ok(crate::terms::TERM),
        Some(other) => Err(Error::internal(format!(
            "an item page of `{other}`, which has no public pages"
        ))),
    }
}

/// The page a layout is for.
#[derive(Debug, Clone, Copy)]
pub enum LayoutPage<'a> {
    /// The front page.
    Home,
    /// An item's page: its props (`Entity` of docs/PAGES.md) and whether it was reached
    /// through its alias; and the headings of its body ([`crate::presented::finish_page`]).
    Entity {
        entity: &'a Value,
        outline: &'a [Value],
    },
    /// Another public page at `path` (canonical, internal), titled `title` (a term's page).
    Page { path: &'a str, title: &'a str },
    /// A listing's page at `path` (canonical, as the visitor reached it), with its own page
    /// metadata.
    Listing {
        path: &'a str,
        title: &'a str,
        description: &'a str,
        noindex: bool,
    },
    /// The search page at `path`, titled `title`: never indexed by search engines.
    Search { path: &'a str, title: &'a str },
}

/// What a visible item shows in a menu.
#[derive(Debug, Clone)]
struct Shown {
    title: String,
    href: String,
}

/// The language pages are built in now (the request's; the site language outside one).
async fn language_now(ctx: &AppContext) -> Result<(String, crate::language::LanguageSettings)> {
    crate::language::translation::now(ctx).await
}

/// The visible items among `ids` (of `entity_type`) for `principal`, by the decision of their own
/// pages (eighty-fourth review BZ3), with their titles and addresses in the current language (a
/// translation's title where the visitor sees one).
async fn visible_items(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &str,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, Shown>> {
    let (code, languages) = language_now(ctx).await?;
    let mut shown = HashMap::new();
    if !ctx.paths.routed().contains(entity_type) {
        return Ok(shown);
    }
    for chunk in ids.chunks(corlith_entity::MAX_LIMIT as usize) {
        let page = ctx
            .entity_access
            .query(principal, ids_query(entity_type, chunk.to_vec())?)
            .await?;
        let visible = ctx.entity_access.settled(principal, page.items).await?;
        let found: Vec<Uuid> = visible.iter().map(|item| item.id).collect();
        let addresses: HashMap<Uuid, String> =
            crate::language::translation::addresses_for(ctx, principal, entity_type, &found, &code)
                .await?
                .into_iter()
                .map(|(id, path)| (id, languages.localized_path(&code, &path)))
                .collect();
        let items = crate::language::translation::localize(ctx, principal, visible).await?;
        for item in items {
            if let Some(href) = addresses.get(&item.id) {
                shown.insert(
                    item.id,
                    Shown {
                        title: item.title,
                        href: href.clone(),
                    },
                );
            }
        }
    }
    Ok(shown)
}

/// The visible items and terms a menu may show (content items and terms by id: ids are
/// unique across both).
struct Visible {
    items: HashMap<Uuid, Shown>,
    terms: HashMap<Uuid, Shown>,
}

fn resolve_links(links: &[MenuLink], visible: &Visible) -> Vec<ResolvedLink> {
    let mut out = Vec::new();
    for link in links.iter().filter(|link| link.enabled) {
        let entity = match &link.target {
            LinkTarget::Item { id } => Some((visible.items.get(id), Some(*id), None)),
            LinkTarget::Term { id } => Some((visible.terms.get(id), None, Some(*id))),
            // Named by a key no item has (every other was resolved: `super::menus_by_id`).
            LinkTarget::KeyedItem(_) | LinkTarget::KeyedTerm(_) => continue,
            LinkTarget::Path { .. } | LinkTarget::Url { .. } => None,
        };
        let (title, href, item, term, external) = match (entity, &link.target) {
            (Some((Some(shown), item, term)), _) => (
                if link.title.is_empty() {
                    clean_text(&shown.title, MAX_LINK_TITLE)
                } else {
                    link.title.clone()
                },
                shown.href.clone(),
                item,
                term,
                false,
            ),
            // Not visible (or gone): the link and the links below it are left out.
            (Some((None, _, _)), _) => continue,
            (None, LinkTarget::Url { url }) => (link.title.clone(), url.clone(), None, None, true),
            (None, LinkTarget::Path { path }) => {
                (link.title.clone(), path.clone(), None, None, false)
            }
            (None, _) => continue,
        };
        out.push(ResolvedLink {
            id: link.id.clone(),
            title,
            href,
            item,
            term,
            external,
            active: false,
            in_trail: false,
            children: resolve_links(&link.children, visible),
        });
    }
    out
}

/// Whether `link` goes to the `menu_link.<type>.prepare` handlers of `entity_type`: links to
/// terms to the term's, everything else (items, paths, URLs) to the content's.
fn hooked_as(link: &ResolvedLink, entity_type: &str) -> bool {
    if link.term.is_some() {
        entity_type == crate::terms::TERM
    } else {
        entity_type == crate::CONTENT
    }
}

fn flatten(links: &[ResolvedLink], entity_type: &str, out: &mut Vec<Value>) {
    for link in links {
        if hooked_as(link, entity_type) {
            out.push(json!({
                "id": link.id,
                "title": link.title,
                "href": link.href,
                "item": link.item.or(link.term),
            }));
        }
        flatten(&link.children, entity_type, out);
    }
}

fn retitle(links: &mut [ResolvedLink], entity_type: &str, titles: &mut std::vec::IntoIter<String>) {
    for link in links {
        if hooked_as(link, entity_type)
            && let Some(title) = titles.next()
        {
            link.title = title;
        }
        retitle(&mut link.children, entity_type, titles);
    }
}

/// Run the `menu_link.<type>.prepare` handlers of each routed type with subscribers on the
/// links of one menu that point at that type: only titles may change (see
/// [`hook_menu_links`]); a handler's failure or a refused reply leaves the menu out. A closed
/// bus is no answer at all (forty-fourth review AK2, forty-fifth review AL12): an error, never an
/// empty menu that would be cached for every visitor.
async fn alter_titles(ctx: &AppContext, menu: &str, links: &mut Vec<ResolvedLink>) -> Result<()> {
    for routed in ctx.paths.routed().iter() {
        let hook = hook_menu_links(routed.entity_type);
        if ctx.hooks.idle([hook.as_str()])? {
            continue;
        }
        if !alter_titles_of(ctx, &hook, routed.entity_type, menu, links).await? {
            links.clear();
            return Ok(());
        }
    }
    Ok(())
}

/// One type's handlers on `links`: whether the menu may be shown.
async fn alter_titles_of(
    ctx: &AppContext,
    hook: &str,
    entity_type: &str,
    menu: &str,
    links: &mut [ResolvedLink],
) -> Result<bool> {
    let mut flat = Vec::new();
    flatten(links, entity_type, &mut flat);
    if flat.is_empty() {
        return Ok(true);
    }
    let payload = json!({ "entity_type": entity_type, "menu": menu, "links": flat });
    let reply = match ctx.hooks.try_filter(hook, payload).await {
        Ok(reply) => reply,
        // The bus closed under the handlers: no answer, not a refusal.
        Err(error) if ctx.hooks.is_closed() => return Err(error),
        Err(error) => {
            tracing::warn!(%error, menu, "{hook} failed; the menu is left out");
            return Ok(false);
        }
    };
    let titles: Option<Vec<String>> = reply
        .get("links")
        .and_then(Value::as_array)
        .filter(|replied| replied.len() == flat.len())
        .and_then(|replied| {
            replied
                .iter()
                .zip(&flat)
                .map(|(after, before)| {
                    let same = ["id", "href", "item"]
                        .iter()
                        .all(|key| after.get(*key) == before.get(*key));
                    let title = after.get("title").and_then(Value::as_str)?;
                    same.then(|| clean_text(title, MAX_LINK_TITLE))
                        .filter(|title| !title.is_empty())
                })
                .collect()
        });
    match titles {
        Some(titles) => {
            retitle(links, entity_type, &mut titles.into_iter());
            Ok(true)
        }
        None => {
            tracing::warn!(
                menu,
                "{hook} changed more than titles; the menu is left out"
            );
            Ok(false)
        }
    }
}

/// Every menu as `principal` may see it, by name.
pub async fn resolved_menus(
    ctx: &AppContext,
    principal: &Principal,
) -> Result<BTreeMap<String, Vec<ResolvedLink>>> {
    if crate::plugin_visitors::is_bare() {
        // Every menu is there, so no theme meets one missing; none says what the site holds.
        let menus = ctx.paths.menus().await?.into_iter();
        return Ok(menus
            .map(|menu| (menu.name.to_string(), Vec::new()))
            .collect());
    }
    let compute = || async {
        // Their labels and titles in the page's language (configuration translation).
        let mut menus = Vec::new();
        for menu in ctx.paths.menus().await? {
            let document = corlith_paths::menu::document(menu.name.as_str());
            menus.push(ctx.config_translations.shown(&document, menu).await);
        }
        // What is named by key is decided about by the id that has it now, as any other link.
        super::menus_by_id(ctx, &mut menus).await?;
        let linked = |pick: fn(&Menu) -> Vec<Uuid>| {
            let mut ids: Vec<Uuid> = menus.iter().flat_map(pick).collect();
            ids.sort_unstable();
            ids.dedup();
            ids
        };
        let visible = Visible {
            items: visible_items(ctx, principal, crate::CONTENT, &linked(Menu::items)).await?,
            terms: visible_items(ctx, principal, crate::terms::TERM, &linked(Menu::terms)).await?,
        };
        let mut resolved = BTreeMap::new();
        for menu in menus {
            let mut links = resolve_links(&menu.links, &visible);
            alter_titles(ctx, menu.name.as_str(), &mut links).await?;
            resolved.insert(menu.name.to_string(), links);
        }
        Ok::<_, Error>(resolved)
    };
    // Shared only between visitors who are not signed in, and only when their pages are cached
    // the same way (no plugin can decide differently per request).
    if ctx.pages.bypass_reason(principal).is_some() {
        return compute().await;
    }
    let epoch = crate::plugins::decision_epoch(&ctx.db).await?;
    let tags = || -> Result<Vec<Tag>> {
        Ok(vec![
            Tag::new(MENUS_TAG)?,
            Tag::new(ALIASES_TAG)?,
            crate::pages::authority_tag()?,
        ])
    };
    let cached = ctx
        .paths
        .bin()
        .get_or_compute_json(
            &format!("menus:anonymous:e{epoch}:{}", language_now(ctx).await?.0),
            || async {
                // An entry of an older counter is read by nobody: it expires (tenth review A23).
                Ok(Computed {
                    value: Some(compute().await?),
                    ttl: Some(LAYOUT_TTL),
                    tags: tags()?,
                })
            },
        )
        .await;
    match cached {
        Ok(Some(menus)) => Ok(menus),
        Ok(None) => compute().await,
        Err(error) => {
            tracing::warn!(%error, "the menu cache failed; resolving the menus directly");
            compute().await
        }
    }
}

fn crumb(title: &str, href: Option<&str>) -> Value {
    json!({ "title": title, "href": href })
}

/// Breadcrumbs from the alias hierarchy: every proper prefix of `alias` that is an address, in
/// the page's language, of an item the visitor may view (titled as they are shown it).
async fn path_crumbs(ctx: &AppContext, principal: &Principal, alias: &str) -> Result<Vec<Value>> {
    let segments: Vec<&str> = alias.trim_start_matches('/').split('/').collect();
    let mut found = Vec::new();
    let (code, languages) = language_now(ctx).await?;
    for end in 1..segments.len() {
        let prefix = format!("/{}", segments[..end].join("/"));
        // What a visit to it would answer in the page's language: that language's address of a
        // translation the reader may view, else the item's own; never one that may not be
        // answered (twenty-second review N8).
        if let super::AliasFound::Item(hit) =
            super::alias_for_visit(ctx, principal, &prefix, &code).await?
        {
            found.push((prefix, hit.entity_type, hit.entity_id));
        }
    }
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let mut items = HashMap::new();
    for routed in ctx.paths.routed().iter() {
        let ids: Vec<Uuid> = found
            .iter()
            .filter(|(_, entity_type, _)| entity_type == routed.entity_type)
            .map(|(_, _, id)| *id)
            .collect();
        if !ids.is_empty() {
            items.extend(visible_items(ctx, principal, routed.entity_type, &ids).await?);
        }
    }
    Ok(found
        .into_iter()
        .filter_map(|(prefix, _, id)| {
            items.get(&id).map(|shown| {
                crumb(
                    &clean_text(&shown.title, MAX_TITLE_CHARS),
                    Some(&languages.localized_path(&code, &corlith_paths::encode(&prefix))),
                )
            })
        })
        .collect())
}

/// The crumb of the listing that says it is where `entity`'s content type is listed
/// (`listings::breadcrumb_of`), titled in the page's language; none where a plugin closes its page
/// to `principal`.
async fn listing_crumb(
    ctx: &AppContext,
    principal: &Principal,
    entity: &Value,
) -> Result<Option<Value>> {
    let Some(subtype) = entity.get("subtype").and_then(Value::as_str) else {
        return Ok(None);
    };
    let Some(listing) = crate::listings::breadcrumb_of(ctx, subtype).await? else {
        return Ok(None);
    };
    let at_home = crate::home::listing(ctx)
        .await?
        .is_some_and(|home| home.name == listing.name);
    let name = listing.name.clone();
    let document = format!("{}{name}", corlith_listing::DOCUMENT_PREFIX);
    let Some(page) = ctx.config_translations.shown(&document, listing).await.page else {
        return Ok(None);
    };
    let path = if at_home {
        super::HOME
    } else {
        page.path.as_str()
    };
    let internal = format!("{}{name}", crate::listings::INTERNAL_PREFIX);
    let addresses = vec![path.to_owned(), page.path.clone(), internal];
    let open =
        crate::plugin_visitors::gate::open_addresses(ctx, principal, vec![(addresses, ())]).await?;
    if open.is_empty() {
        return Ok(None);
    }
    let (code, languages) = language_now(ctx).await?;
    let href = languages.localized_path(&code, &corlith_paths::encode(path));
    Ok(Some(crumb(
        &clean_text(&page.title, MAX_TITLE_CHARS),
        Some(&href),
    )))
}

/// How long a cached layout is kept at most (one of an older change counter is read by
/// nobody; this lets the backend prune it).
const LAYOUT_TTL: std::time::Duration = std::time::Duration::from_secs(3600);

/// The `layout` prop of `page` for `principal`. For visitors whose pages are cached (not
/// signed in, nothing deciding per request), the whole prop is cached too (tenth review
/// A11): keyed by the shared change counter (every entity write and authority change moves
/// it) and the page, and tagged with everything else it reads — menus, aliases, item
/// metadata, the site settings, the item's patterns and subtype, the authority tag — so a
/// warm hit reads no table but the counter's.
pub fn layout<'a>(
    ctx: &'a AppContext,
    principal: &'a Principal,
    page: LayoutPage<'a>,
) -> Boxed<'a, Result<Value>> {
    Box::pin(with_zones(ctx, principal, page))
}

async fn with_zones(
    ctx: &AppContext,
    principal: &Principal,
    page: LayoutPage<'_>,
) -> Result<Value> {
    let plain: Boxed<'_, _> = Box::pin(layout_without_zones(ctx, principal, page));
    let mut layout = plain.await?;
    // The pieces of the theme zones, resolved for this page and viewer (`crate::themes`).
    let shown = crate::themes::placements::for_layout(ctx, principal, page).await?;
    if let Value::Object(layout) = &mut layout {
        layout.insert("zones".to_owned(), shown.zones);
        if !shown.parts.is_empty() {
            layout.insert("parts".to_owned(), Value::Object(shown.parts));
        }
        crate::plugin_public::head::describe(ctx, principal, page, &shown.path, layout).await;
    }
    Ok(layout)
}

/// The [`layout`] of `entity`'s page as a visitor who is not signed in has it, for the designer's
/// canvas. Built anew: the item may not be public, so nothing of it is kept for visitors.
pub async fn visitor_layout(ctx: &AppContext, entity: &Value) -> Result<Value> {
    let visitor = super::resolve::anonymous(ctx).await?;
    let page = LayoutPage::Entity {
        entity,
        outline: &[],
    };
    let mut layout = build_layout(ctx, &visitor, page).await?;
    let shown = crate::themes::placements::for_layout(ctx, &visitor, page).await?;
    if let Value::Object(layout) = &mut layout {
        layout.insert("zones".to_owned(), shown.zones);
    }
    Ok(layout)
}

async fn layout_without_zones(
    ctx: &AppContext,
    principal: &Principal,
    page: LayoutPage<'_>,
) -> Result<Value> {
    if ctx.pages.bypass_reason(principal).is_some() {
        return build_layout(ctx, principal, page).await;
    }
    let (name, subtype, entity_type) = match page {
        LayoutPage::Home => ("home".to_owned(), None, crate::CONTENT),
        // Titled by the caller: built per request.
        LayoutPage::Page { .. } | LayoutPage::Listing { .. } | LayoutPage::Search { .. } => {
            return build_layout(ctx, principal, page).await;
        }
        LayoutPage::Entity { entity, .. } => (
            entity
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("an entity page without an id"))?
                .to_owned(),
            entity.get("subtype").and_then(Value::as_str),
            entity_type_of(entity)?,
        ),
    };
    let tags = || -> Result<Vec<Tag>> {
        let mut tags = vec![
            Tag::new(MENUS_TAG)?,
            Tag::new(ALIASES_TAG)?,
            Tag::new(META_TAG)?,
            Tag::config(crate::context::SITE_CONFIG)?,
            Tag::config(crate::design::site::SITE_DOCUMENT)?,
            crate::pages::authority_tag()?,
        ];
        if let Some(subtype) = subtype {
            let kind = corlith_core::Identifier::new(entity_type)?;
            tags.push(Tag::config(&corlith_paths::config::pattern_document(
                entity_type,
                subtype,
            ))?);
            if let Ok(subtype) = corlith_core::Identifier::new(subtype) {
                tags.push(Tag::config(&corlith_entity::Subtype::config_name(
                    &kind, &subtype,
                ))?);
            }
        }
        Ok(tags)
    };
    let epoch = crate::plugins::decision_epoch(&ctx.db).await?;
    let code = language_now(ctx).await?.0;
    let cached = ctx
        .paths
        .bin()
        .get_or_compute_json(
            &format!("layout:anonymous:e{epoch}:{code}:{name}"),
            || async {
                Ok(Computed {
                    value: Some(build_layout(ctx, principal, page).await?),
                    ttl: Some(LAYOUT_TTL),
                    tags: tags()?,
                })
            },
        )
        .await;
    match cached {
        Ok(Some(layout)) => Ok(layout),
        Ok(None) => build_layout(ctx, principal, page).await,
        Err(error) => {
            tracing::warn!(%error, "the layout cache failed; building the layout directly");
            build_layout(ctx, principal, page).await
        }
    }
}

/// [`built_layout`], on the heap: the cache hands it on through many functions.
fn build_layout<'a>(
    ctx: &'a AppContext,
    principal: &'a Principal,
    page: LayoutPage<'a>,
) -> Boxed<'a, Result<Value>> {
    Box::pin(built_layout(ctx, principal, page))
}

async fn built_layout(
    ctx: &AppContext,
    principal: &Principal,
    page: LayoutPage<'_>,
) -> Result<Value> {
    let site = ctx.site_shown().await?;
    let (code, languages) = language_now(ctx).await?;
    let mut menus = resolved_menus(ctx, principal).await?;
    let page_title = match page {
        LayoutPage::Page { title, .. }
        | LayoutPage::Listing { title, .. }
        | LayoutPage::Search { title, .. } => Some(clean_text(title, MAX_TITLE_CHARS)),
        _ => None,
    };
    let (path, item, entity) = match page {
        LayoutPage::Home => ("/".to_owned(), None, None),
        LayoutPage::Page { path, .. }
        | LayoutPage::Listing { path, .. }
        | LayoutPage::Search { path, .. } => (path.to_owned(), None, None),
        LayoutPage::Entity { entity, .. } => {
            let id = entity
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| Uuid::parse_str(id).ok())
                .ok_or_else(|| Error::internal("an entity page without an id"))?;
            (
                crate::language::translation::path_for(
                    ctx,
                    principal,
                    entity_type_of(entity)?,
                    id,
                    &code,
                )
                .await?,
                Some(id),
                Some(entity),
            )
        }
    };
    let entity_type = match entity {
        Some(entity) => entity_type_of(entity)?,
        None => crate::CONTENT,
    };
    let spelled = languages.localized_path(&code, &corlith_paths::encode(&path));
    let mut trails = BTreeMap::new();
    for (name, links) in &mut menus {
        trails.insert(name.clone(), trail(links, &spelled, item));
    }
    let title_of = |entity: &Value| {
        entity
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    // Breadcrumbs: Home, then the main menu's trail or the alias hierarchy, then the page.
    let home = languages.localized_path(&code, "/");
    let mut breadcrumbs = vec![crumb("Home", (path != "/").then_some(home.as_str()))];
    // The home page's item is at the start of its own trail.
    if let Some(entity) = entity.filter(|_| path != super::HOME) {
        let main = trails.get("main").cloned().unwrap_or_default();
        if main.len() > 1 {
            for link in &main[..main.len() - 1] {
                breadcrumbs.push(crumb(&link.title, Some(&link.href)));
            }
        } else if main.is_empty() {
            breadcrumbs.extend(path_crumbs(ctx, principal, &path).await?);
        }
        if entity_type == crate::CONTENT
            && let Some(listed) = listing_crumb(ctx, principal, entity).await?
            && !breadcrumbs.iter().any(|one| one["href"] == listed["href"])
        {
            breadcrumbs.push(listed);
        }
        breadcrumbs.push(crumb(&clean_text(&title_of(entity), MAX_TITLE_CHARS), None));
    }
    if let Some(title) = &page_title
        && path != super::HOME
    {
        breadcrumbs.push(crumb(title, None));
    }
    let canonical_url = ctx.paths.absolute(&spelled);
    let (alternates, switcher) =
        language_links(ctx, principal, &languages, &code, &path, entity_type, item).await?;
    let (title, description, noindex, kind) = match (entity, item) {
        (Some(entity), Some(id)) => {
            let meta = ctx.paths.item_meta(id).await?;
            let entity_type = entity_type_of(entity)?;
            let patterns = match entity.get("subtype").and_then(Value::as_str) {
                Some(subtype) => ctx.paths.patterns(entity_type, subtype).await?,
                None => None,
            };
            // The values of the version shown (its title and language) on the item as stored,
            // with a term's parents as this viewer may know them.
            let mut version = ctx.entities.get_raw(id).await?;
            version.title = title_of(entity);
            if let Some(language) = entity.get("language").and_then(Value::as_str)
                && language != version.language
            {
                // A translation shown under its item's identity.
                version.language = language.to_owned();
                version.translation_of = Some(id);
            }
            let values =
                super::token_values(ctx, super::generated::Audience::Viewer(principal), &version)
                    .await?;
            let from_pattern =
                |pick: fn(&corlith_paths::SubtypePatterns) -> &corlith_paths::Pattern,
                 max: usize| {
                    patterns
                        .as_ref()
                        .map(|patterns| {
                            clean_text(&pick(patterns).render(&values, str::to_owned), max)
                        })
                        .unwrap_or_default()
                };
            let title = [
                meta.title.clone(),
                from_pattern(|p| &p.title, MAX_TITLE_CHARS),
                clean_text(&values.title, MAX_TITLE_CHARS),
            ]
            .into_iter()
            .find(|title| !title.is_empty())
            .unwrap_or_default();
            let description = if meta.description.is_empty() {
                from_pattern(|p| &p.description, MAX_DESCRIPTION_CHARS)
            } else {
                meta.description.clone()
            };
            let kind = if path == super::HOME {
                "website"
            } else {
                "article"
            };
            (title, description, meta.noindex, kind)
        }
        _ => match page_title {
            Some(title) => match page {
                LayoutPage::Listing {
                    description,
                    noindex,
                    ..
                } => (
                    title,
                    clean_text(description, MAX_DESCRIPTION_CHARS),
                    noindex,
                    "website",
                ),
                LayoutPage::Search { .. } => (title, String::new(), true, "website"),
                _ => (title, String::new(), false, "website"),
            },
            None => (
                clean_text(&site.name, MAX_TITLE_CHARS),
                String::new(),
                false,
                "website",
            ),
        },
    };
    let menus: Map<String, Value> = menus
        .into_iter()
        .map(|(name, links)| Ok((name, serde_json::to_value(links).map_err(Error::internal)?)))
        .collect::<Result<_>>()?;
    let mut layout = json!({
        "canonical_url": canonical_url,
        "alternates": alternates,
        "languages": switcher,
        "menus": menus,
        "breadcrumbs": breadcrumbs,
        "meta": {
            "title": title,
            "description": description,
            "noindex": noindex,
            "og": {
                "title": title,
                "description": description,
                "type": kind,
                "url": canonical_url,
                "site_name": site.name,
            },
        },
    });
    // The site's button back to the top, for the pages whose own design does not say.
    if let Some(to_top) = crate::design::site::sheet(ctx)
        .await
        .to_top
        .and_then(corlith_composition::design::ToTop::shown)
    {
        layout["to_top"] = json!(to_top);
    }
    Ok(layout)
}

/// The `hreflang` alternates of a page at `path` (decoded, unprefixed) and the language
/// switcher's links. An item's alternates name only the languages it has a published version
/// in that a visitor who is not signed in may view (its original's, its translations'), at
/// the addresses such a visitor is shown; every other page exists in every enabled language.
/// `x-default` is the site language's address. The switcher links each language at the
/// address `principal` is shown there: a translation's own alias only to whoever may view it
/// (fourteenth review E3).
async fn language_links(
    ctx: &AppContext,
    principal: &Principal,
    languages: &crate::language::LanguageSettings,
    code: &str,
    path: &str,
    entity_type: &str,
    item: Option<Uuid>,
) -> Result<(Vec<Value>, Vec<Value>)> {
    if languages.enabled().count() < 2 {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut versions: Option<Vec<String>> = None;
    let anonymous = match item {
        Some(_) => Some(ctx.access.principal_for_session(None, 0).await?),
        None => None,
    };
    if let (Some(id), Some(anonymous)) = (item, &anonymous) {
        let original = ctx.entities.get_raw(id).await?;
        let mut found = Vec::new();
        if ctx
            .entity_access
            .allows(
                anonymous,
                crate::Operation::View,
                &crate::Target::entity(&original),
            )
            .await?
        {
            found.push(crate::language::translation::original_language(
                &original, languages,
            ));
        }
        for translation in crate::language::translation::translations_of(ctx, &original).await? {
            if ctx
                .entity_access
                .allows(
                    anonymous,
                    crate::Operation::View,
                    &crate::Target::entity(&translation),
                )
                .await?
            {
                found.push(translation.language);
            }
        }
        versions = Some(found);
    }
    let mut alternates = Vec::new();
    let mut switcher = Vec::new();
    for language in languages.enabled() {
        let (target, public) = match (item, &anonymous) {
            (Some(id), Some(anonymous)) => (
                crate::language::translation::address(
                    ctx,
                    principal,
                    entity_type,
                    id,
                    &language.code,
                )
                .await?,
                crate::language::translation::address(
                    ctx,
                    anonymous,
                    entity_type,
                    id,
                    &language.code,
                )
                .await?,
            ),
            _ => {
                let target = languages.localized_path(&language.code, &corlith_paths::encode(path));
                (target.clone(), target)
            }
        };
        let available = versions
            .as_ref()
            .is_none_or(|found| found.contains(&language.code));
        if available {
            alternates.push(json!({
                "hreflang": language.code,
                "href": ctx.paths.absolute(&public),
            }));
            if language.code == languages.default {
                alternates.push(json!({
                    "hreflang": "x-default",
                    "href": ctx.paths.absolute(&public),
                }));
            }
        }
        switcher.push(json!({
            "code": language.code,
            "name": language.name,
            "dir": language.direction.as_str(),
            "href": target,
            "current": language.code == code,
            "available": available,
        }));
    }
    Ok((alternates, switcher))
}

/// `Site/Home`'s `urls` prop: each listed item's address for `principal` (alias, else
/// `/content/<id>`).
pub async fn home_urls(
    ctx: &AppContext,
    principal: &Principal,
    props: &Map<String, Value>,
) -> Result<Value> {
    let ids: Vec<Uuid> = props
        .get("items")
        .and_then(|items| items.get("items"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("id").and_then(Value::as_str))
                .filter_map(|id| Uuid::parse_str(id).ok())
                .collect()
        })
        .unwrap_or_default();
    let (code, languages) = language_now(ctx).await?;
    let addresses =
        crate::language::translation::addresses_for(ctx, principal, crate::CONTENT, &ids, &code)
            .await?;
    Ok(Value::Object(
        addresses
            .into_iter()
            .map(|(id, address)| {
                (
                    id.hyphenated().to_string(),
                    Value::String(languages.localized_path(&code, &address)),
                )
            })
            .collect(),
    ))
}
