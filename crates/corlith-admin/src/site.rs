//! The public site: `Site/Home` and `Site/Entity`.
//!
//! Anonymous visitors' pages are cached ([`corlith_kernel::pages`]): the cached unit is the
//! page's props (the data and the URL, nothing of the visitor). Signed-in visitors are always
//! rendered fresh. The response's `Cache-Control` and `Vary` come from the page's cache
//! metadata, merged with the envelope's (shared props, flash messages: per visitor).
//!
//! `Site/Entity` carries the files its file and image fields reference (`media`); a page
//! showing a private file is never cached (its metadata is uncacheable), and the file itself
//! is served only after an access check, as `private, no-store`.
//!
//! `/` shows the item or the listing the site's settings name as its home page
//! (`corlith_kernel::home`), an item to whoever may view it; every other address of it leads there.
//!
//! The `layout` prop (menus, breadcrumbs, canonical URL, page metadata) and `Site/Home`'s
//! `urls` are built per response after the page cache too (`corlith_kernel::paths`): a
//! changed alias or menu never waits for a cached page. `/content/<id>` of an item with an
//! alias redirects to the alias; the alias itself is resolved by the router's fallback.
//!
//! Items are shown through presentations (`corlith_kernel::display`): `Site/Entity` carries the
//! render tree of its item in `full` (`display`), `Site/Home` one per item in `summary`
//! (`displays`). Both are built inside the cached render with the visitor's field access
//! applied first: a field the visitor may not see is removed from the item's values, so no
//! prop — tree, fields, rendered text, files — carries it; and the values are then cut down
//! to the fields the tree shows (`crate::presented`). Their formatted text (`markup`) and the
//! addresses of the items they link to (`urls`) are added after the cache.
//!
//! Formatted text is rendered **after** the page cache, from the source the cached props
//! hold, through the kernel's text service (its own cache, read back only by sanitising
//! again): the rendered markup is never part of a cached page, and reaches the page only as
//! the typed `markup` prop (`{ "safe_html": … }` by tree node), which the frontend's one
//! `FormattedText` component renders as element content.

use axum::extract::{Path, Query, State};
use axum::http::header::{ACCEPT_LANGUAGE, HOST};
use axum::http::{HeaderMap, HeaderValue, Uri};
use axum::response::Response;
use corlith_core::Identifier;
use corlith_entity::{Direction, EntityQuery, SortKey, Subtype};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::deploy::Warmed;
use corlith_kernel::design::live::{self, Asked, LIST_KEY};
use corlith_kernel::media::PageMedia;
use corlith_kernel::pages::{CacheMetadata, Context, PageRequest, Rendered, Tag, authority_tag};
use corlith_kernel::paths::{self, LayoutPage, Via};
use corlith_kernel::{AppContext, CONTENT, Principal, SITE_CONFIG};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

use crate::presented::{
    Finished, fields_by_id, finish, finish_page, present, present_as, trees_of,
};
use crate::support::{Params, offset, parse_id};
use crate::view::{Paginated, SubtypeView, public_entity_view, public_entity_views};

/// Items per front page.
pub const HOME_PAGE_SIZE: u32 = 10;

/// The tags every public page carries: the authority that decides what is visible, and the
/// content type's listings.
pub(crate) fn base_metadata(ctx: &AppContext) -> corlith_core::Result<CacheMetadata> {
    let mut metadata = CacheMetadata::new()
        .with_max_age(ctx.pages.max_age())
        .with_context(Context::new(Context::URL_PATH)?)
        .with_tag(authority_tag()?);
    // Bylines follow the card settings (and each card's own tag, added where one is shown).
    for tag in corlith_kernel::cards::tags()? {
        metadata = metadata.with_tag(tag);
    }
    Ok(metadata)
}

/// The page's props as the Inertia response takes them, and the headers its cache metadata
/// derives. A page of the public site holds no form that posts, so it sets no cookie for a
/// visitor who has none.
pub(crate) async fn respond(
    inertia: Inertia,
    component: &str,
    page: Rendered,
) -> Result<Response, HttpError> {
    // The sheets of the page's designs, gathered from the trees and zones it has by now.
    let styles = corlith_kernel::design::serve::page_styles(&page.props);
    let mut props = Props::new();
    if let Some(styles) = styles {
        props = props.value("page_styles", styles);
    }
    for (key, value) in page.props {
        props = props.value(key, value);
    }
    let mut response = inertia.without_forms().render(component, props).await?;
    corlith_kernel::pages::apply_policy(&mut response, &page.policy);
    Ok(response)
}

pub(crate) fn object(
    entries: impl IntoIterator<Item = (&'static str, Value)>,
) -> Map<String, Value> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

pub(crate) fn json<T: serde::Serialize>(value: &T) -> corlith_core::Result<Value> {
    serde_json::to_value(value)
        .map_err(|error| corlith_core::Error::internal(format!("page props: {error}")))
}

/// The start of the front page `requested` falls in, at most the last page there is for this
/// visitor (0 when nothing is listed). The first page needs no check; any other asks how many
/// items the visitor may list, with the same restrictions the page itself runs under.
async fn clamped_offset(
    ctx: &AppContext,
    principal: &Principal,
    requested: u64,
) -> corlith_core::Result<u64> {
    if requested == 0 {
        return Ok(0);
    }
    let site = ctx.site().await?;
    let mut query = EntityQuery::new(Identifier::new(CONTENT)?)
        .status(true)
        .limit(1);
    if !site.front_page_subtype.is_empty() {
        query = query.subtype(Identifier::new(site.front_page_subtype)?);
    }
    let total = ctx.entity_access.query(principal, query).await?.total;
    Ok(clamp_to_pages(requested, total, HOME_PAGE_SIZE))
}

/// `requested` moved to the start of its page of `size` items, and no further than the last
/// page of `total` items.
fn clamp_to_pages(requested: u64, total: u64, size: u32) -> u64 {
    let size = u64::from(size.max(1));
    let last = total.saturating_sub(1) / size * size;
    (requested / size * size).min(last)
}

/// The front page that starts at `offset` (the start of a page there is), from the cache or
/// rendered into it.
async fn home_page(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    offset: u64,
) -> corlith_core::Result<Rendered> {
    // The one query parameter the page reads, in a fixed form: other parameters cannot
    // make more entries.
    let request = PageRequest {
        page: corlith_kernel::pages::CachedPage::Home,
        path: "/".to_owned(),
        query: format!("offset={offset}"),
    };
    ctx.pages
        .render(principal, &request, || async {
            // Everything is read in here: nothing the cache could store was read before its
            // snapshot.
            let site = ctx.site().await?;
            let content = Identifier::new(CONTENT)?;
            let mut query = EntityQuery::new(content.clone())
                .status(true)
                .sort(SortKey::CreatedAt, Direction::Desc)
                .limit(HOME_PAGE_SIZE)
                .offset(offset);
            let mut metadata = base_metadata(ctx)?
                .with_context(Context::url_query())
                .with_tag(Tag::config(SITE_CONFIG)?)
                .with_tag(Tag::entity_list(&content));
            if !site.front_page_subtype.is_empty() {
                let subtype = Identifier::new(site.front_page_subtype)?;
                metadata = metadata.with_tag(Tag::subtype_list(&content, &subtype));
                query = query.subtype(subtype);
            }
            // Restricted in the database to what the visitor may view: the total agrees. Each
            // item in the version the visitor sees in the request's language.
            let mut page = ctx.entity_access.query(principal, query).await?;
            page.items = corlith_kernel::language::translation::localize(
                ctx,
                principal,
                std::mem::take(&mut page.items),
            )
            .await?;
            // Each item in its `summary` presentation, with only the fields the visitor may
            // see (in its values, its tree and its files).
            let mut shown = Vec::new();
            let mut displays = Map::new();
            let mut media = PageMedia::default();
            let mut subtypes: BTreeMap<Identifier, Subtype> = BTreeMap::new();
            let stored = crate::presented::stored(ctx, &page.items).await?;
            for entity in &page.items {
                metadata = metadata.with_tag(Tag::entity(&content, entity.id));
                // Deleted since the list was read.
                let Some(raw) = stored.get(&entity.id) else {
                    continue;
                };
                if !subtypes.contains_key(&entity.subtype) {
                    let subtype = ctx.subtypes.get(&content, &entity.subtype).await?;
                    metadata = metadata.with_tag(Tag::config(&Subtype::config_name(
                        &content,
                        &entity.subtype,
                    ))?);
                    subtypes.insert(entity.subtype.clone(), subtype);
                }
                let Some(subtype) = subtypes.get(&entity.subtype) else {
                    continue;
                };
                let presented = live::among_others(present_as(
                    ctx,
                    principal,
                    entity,
                    raw,
                    subtype,
                    corlith_display::SUMMARY,
                ))
                .await?;
                displays.insert(entity.id.to_string(), json(&presented.tree)?);
                media.add(presented.media);
                shown.push(presented.entity);
            }
            metadata = metadata.merged(&media.metadata());
            let items = Paginated::from_page(&page, public_entity_views(ctx, &shown).await?);
            let props = object([
                ("items", json(&items)?),
                ("displays", Value::Object(displays)),
                ("media", Value::Object(media.files)),
            ]);
            Ok((props, metadata))
        })
        .await
}

/// How many pages of the front page's list are warmed in each language, with each item on them.
const WARMED_LISTS: u64 = 5;

/// Render the pages visitors ask for most into the cache, as an anonymous visitor of each
/// language gets them: the home page (the first pages of its list, or the item chosen for it), and
/// the newest items. A page that cannot be rendered is reported and stops no other.
pub(crate) async fn warm(ctx: &AppContext) -> corlith_core::Result<Warmed> {
    let settings = ctx.languages.settings().await?;
    let visitor = ctx.access.principal_for(None).await?;
    let mut warmed = Warmed::default();
    let mut seen = BTreeSet::new();
    for language in settings.enabled() {
        // What a visitor's own request in the language says of it, however the site chooses.
        let path = format!("/{}", settings.prefix_of(language));
        let mut headers = HeaderMap::new();
        for (name, value) in [
            (HOST, language.domain.as_deref()),
            (ACCEPT_LANGUAGE, Some(language.code.as_str())),
        ] {
            if let Some(Ok(value)) = value.map(HeaderValue::from_str) {
                headers.insert(name, value);
            }
        }
        let Ok((language, _)) =
            corlith_kernel::language::resolve::decide(&settings, &path, &headers)
        else {
            continue;
        };
        if !seen.insert(language.code.clone()) {
            continue;
        }
        let code = language.code.clone();
        let done = corlith_kernel::language::interface::within(
            ctx,
            language,
            warm_language(ctx, &visitor, &code),
        )
        .await;
        warmed.pages += done.pages;
        warmed.problems.extend(done.problems);
    }
    Ok(warmed)
}

async fn warm_language(ctx: &AppContext, visitor: &corlith_auth::Principal, code: &str) -> Warmed {
    let mut warmed = Warmed::default();
    let mut note = |page: &str, done: corlith_core::Result<()>| match done {
        Ok(()) => warmed.pages += 1,
        Err(error) => warmed.problems.push(format!("{page} ({code}): {error}")),
    };
    let newest = match warm_home(ctx, visitor, &mut note).await {
        Ok(newest) => newest,
        Err(error) => {
            note("/", Err(error));
            Vec::new()
        }
    };
    for id in newest {
        let done = item_page(ctx, visitor, id, Asked::default(), false).await;
        note(&format!("/content/{id}"), done.map(|_| ()));
    }
    warmed
}

/// Warm what `/` shows, and name the newest items, whose own pages come next. A listing chosen
/// as the home page is rendered for its first visitor: its page is made for a request.
async fn warm_home(
    ctx: &AppContext,
    visitor: &corlith_auth::Principal,
    note: &mut (impl FnMut(&str, corlith_core::Result<()>) + Send),
) -> corlith_core::Result<Vec<uuid::Uuid>> {
    let mut chosen = ctx.home_item().await?;
    if let Some(id) = chosen {
        match item_page(ctx, visitor, id, Asked::default(), true).await {
            // Not for visitors: they get the list.
            Err(error) if is_hidden(&error) => chosen = None,
            done => note("/", done.map(|_| ())),
        }
    }
    let listed = chosen.is_none() && corlith_kernel::home::listing(ctx).await?.is_none();
    let size = u64::from(HOME_PAGE_SIZE);
    let mut newest = Vec::new();
    for list in 0..WARMED_LISTS {
        let mut query = EntityQuery::new(Identifier::new(CONTENT)?)
            .status(true)
            .sort(SortKey::CreatedAt, Direction::Desc)
            .limit(HOME_PAGE_SIZE)
            .offset(list * size);
        let subtype = ctx.site().await?.front_page_subtype;
        if listed && !subtype.is_empty() {
            query = query.subtype(Identifier::new(subtype)?);
        }
        let page = ctx.entity_access.query(visitor, query).await?;
        // Beyond the last page there is none.
        if page.items.is_empty() && list > 0 {
            break;
        }
        if listed {
            let done = home_page(ctx, visitor, list * size).await;
            note("/", done.map(|_| ()));
        }
        // The chosen item's own address leads to `/`.
        newest.extend(
            page.items
                .iter()
                .map(|item| item.id)
                .filter(|id| chosen != Some(*id)),
        );
        if page.items.len() < HOME_PAGE_SIZE as usize {
            break;
        }
    }
    Ok(newest)
}

/// Whether `error` says that an item is not there for a visitor.
fn is_hidden(error: &corlith_core::Error) -> bool {
    matches!(
        error,
        corlith_core::Error::NotFound(_)
            | corlith_core::Error::AccessDenied(_)
            | corlith_core::Error::Unauthenticated
    )
}

/// `GET /`: the item or listing the site chose (`corlith_kernel::home`), otherwise published
/// content (of the configured front page subtype, if any), newest first.
pub async fn home(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    Query(pairs): Query<Vec<(String, String)>>,
    uri: Uri,
    headers: HeaderMap,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    // An entry of a site that was imported, by its number (`/?p=12`).
    let visit = corlith_http::inertia::is_inertia(&headers);
    if let Some(response) =
        corlith_kernel::paths::old_number(&ctx, &principal, "/", uri.query(), visit).await?
    {
        return Ok(response);
    }
    if let Some(id) = ctx.home_item().await? {
        match Shown::read(&ctx, &principal, id, &params, true).await {
            Ok(shown) => {
                let page = shown.finished(&ctx, &principal).await?;
                return respond(inertia, "Site/Home", page).await;
            }
            // Not for this visitor: they get the list, which leaves it out.
            Err(error) if is_hidden(&error) => {}
            Err(error) => return Err(error.into()),
        }
    }
    if let Some(listing) = corlith_kernel::home::listing(&ctx).await? {
        return crate::listings::home(&ctx, &principal, listing.name.as_str(), &pairs, inertia)
            .await;
    }
    // Only a real page becomes part of the cache key (fifth review V8): the offset is moved
    // to the start of the page it falls in, and beyond the last page it is the last page.
    // Every spelling of an out-of-range offset is that one page, cached or not.
    let offset = clamped_offset(&ctx, &principal, offset(&params)).await?;
    let page = home_page(&ctx, &principal, offset).await?;
    let mut page = page;
    // Per response, after the cache: the rendered text of the trees, each item's address
    // (alias) and those of the items the trees link to, and the layout.
    let items: Vec<Value> = page
        .props
        .get("items")
        .and_then(|items| items.get("items"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (markup, linked) = finish(
        &ctx,
        &trees_of(page.props.get("displays")),
        &fields_by_id(&items),
    )
    .await?;
    page.props.insert("markup".to_owned(), markup);
    let mut urls = paths::home_urls(&ctx, &principal, &page.props).await?;
    if let (Value::Object(urls), Value::Object(linked)) = (&mut urls, linked) {
        for (id, href) in linked {
            urls.entry(id).or_insert(href);
        }
    }
    page.props.insert("urls".to_owned(), urls);
    let layout = paths::layout(&ctx, &principal, LayoutPage::Home).await?;
    page.props.insert("layout".to_owned(), layout);
    respond(inertia, "Site/Home", page).await
}

/// The page of item `id` (its own, or with `at_home` the home page) with the page of a listing
/// `asked` for, from the cache where it may be.
async fn item_page(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    id: uuid::Uuid,
    asked: Asked,
    at_home: bool,
) -> corlith_core::Result<Rendered> {
    // The canonical path: every spelling of the id is the same page.
    let request = if at_home {
        PageRequest {
            page: corlith_kernel::pages::CachedPage::Home,
            path: "/".to_owned(),
            query: format!("item={}&{}", id.hyphenated(), asked.query()),
        }
    } else {
        PageRequest {
            page: corlith_kernel::pages::CachedPage::Entity,
            path: format!("/content/{}", id.hyphenated()),
            query: asked.query(),
        }
    };
    ctx.pages
        .render(principal, &request, || async {
            // The version the visitor sees in the request's language (a translation completed
            // with the shared values, or the original), under the item's identity.
            let entity =
                corlith_kernel::language::translation::load_shown(ctx, principal, id).await?;
            if entity.entity_type.as_str() != CONTENT {
                return Err(corlith_core::Error::not_found("page"));
            }
            let subtype = ctx
                .subtypes
                .get(&entity.entity_type, &entity.subtype)
                .await?;
            // The item in its `full` presentation, with only the fields the visitor may see;
            // the files those fields show (a private one makes the page uncacheable: it is
            // served only after an access check, per visitor).
            let presented = live::paged(
                asked,
                present(ctx, principal, &entity, &subtype, corlith_display::FULL),
            )
            .await?;
            let mut metadata = base_metadata(ctx)?
                .with_context(Context::url_query())
                .merged(&presented.media.metadata())
                .with_tag(Tag::entity(&entity.entity_type, entity.id))
                .with_tag(Tag::subtype_list(&entity.entity_type, &entity.subtype))
                .with_tag(Tag::config(&Subtype::config_name(
                    &entity.entity_type,
                    &entity.subtype,
                ))?);
            if at_home {
                metadata = metadata.with_tag(Tag::config(SITE_CONFIG)?);
            }
            let props = object([
                ("subtype", json(&SubtypeView::from(&subtype))?),
                (
                    "entity",
                    json(&public_entity_view(ctx, &presented.entity).await?)?,
                ),
                ("display", json(&presented.tree)?),
                ("byline", Value::Bool(presented.byline && !at_home)),
                ("media", Value::Object(presented.media.files)),
            ]);
            Ok((props, metadata))
        })
        .await
}

/// One entity the visitor may view (anything else is not found).
pub async fn entity(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    Query(params): Query<Params>,
    via: Via,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let id = parse_id(&id)?;
    // A translation's own id is its item's page in its language (once the visitor may see it).
    if let Some(location) =
        corlith_kernel::language::translation::translation_page(&ctx, &principal, id).await?
    {
        return Ok(paths::moved_to(&ctx, &location).await?);
    }
    let shown = Shown::read(&ctx, &principal, id, &params, false).await?;
    // An item with an alias is at its alias: the internal path redirects there (only now,
    // once the page showed the visitor may view it).
    if let Some(redirect) = paths::internal_redirect(&ctx, &principal, &via, CONTENT, id).await? {
        return Ok(crate::support::with_query(redirect, &shown.asked.query()));
    }
    let page = shown.finished(&ctx, &principal).await?;
    respond(inertia, "Site/Entity", page).await
}

/// An item's page, at its own address or as the site's home page.
struct Shown {
    page: Rendered,
    /// The page of a listing on it.
    asked: Asked,
    /// What is drawn before a press on "More".
    first: Option<Value>,
}

impl Shown {
    /// Item `id` as `principal` may see it (at its own address, or `at_home`), with the page of a
    /// listing `params` ask for.
    async fn read(
        ctx: &AppContext,
        principal: &Principal,
        id: uuid::Uuid,
        params: &Params,
        at_home: bool,
    ) -> corlith_core::Result<Self> {
        // The one thing the page reads of the query, in a fixed form: a later page of a listing on it.
        let mut asked = Asked::parse(params.get(LIST_KEY).map(String::as_str));
        let mut page = item_page(ctx, principal, id, Asked::default(), at_home).await?;
        // Only a page some listing there has: the page itself says which there are, so whatever else
        // an address asks for is never kept as a page of its own.
        let there = page
            .props
            .get("display")
            .is_some_and(|display| asked.is_on(display));
        if !there {
            asked = Asked::default();
        }
        // Before a press on "More": what stands round the page stays as it is.
        let first = page.props.get("display").cloned();
        if asked != Asked::default() {
            page = item_page(ctx, principal, id, asked, at_home).await?;
        }
        Ok(Self { page, asked, first })
    }

    /// The page with what is made for each answer: its text, addresses and layout.
    async fn finished(
        self,
        ctx: &AppContext,
        principal: &Principal,
    ) -> corlith_core::Result<Rendered> {
        let Self {
            mut page, first, ..
        } = self;
        let mut finished = Finished::default();
        if let Some(mut tree) = trees_of(page.props.get("display")).pop() {
            let fields = fields_by_id(page.props.get("entity"));
            finished = finish_page(ctx, &mut tree, &[], &fields).await?;
            page.props.insert("display".to_owned(), json(&tree)?);
        }
        page.props.insert("markup".to_owned(), finished.markup);
        page.props.insert("urls".to_owned(), finished.urls);
        let layout = match page.props.get("entity") {
            Some(entity) => {
                let layout = paths::layout(
                    ctx,
                    principal,
                    LayoutPage::Entity {
                        entity,
                        outline: &finished.outline,
                    },
                );
                live::round(first.as_ref(), layout).await?
            }
            None => Value::Null,
        };
        page.props.insert("layout".to_owned(), layout);
        Ok(page)
    }
}
