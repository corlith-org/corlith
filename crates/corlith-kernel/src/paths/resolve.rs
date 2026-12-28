//! Answering requests: the router's fallback (aliases, then redirects), the internal path's
//! redirect to its alias, `robots.txt` and the sitemap.

use std::convert::Infallible;

use axum::Router;
use axum::extract::{FromRequestParts, OriginalUri, Path, Request, State};
use axum::http::header::LOCATION;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use corlith_auth::Principal;
use corlith_core::{Error, Result};
use corlith_entity::{Direction, EntityQuery, SortKey};
use corlith_http::HttpError;
use corlith_http::inertia::is_inertia;
use corlith_paths::canonical::{self, encode};
use corlith_paths::config::CasePolicy;
use corlith_paths::robots;
use corlith_paths::sitemap::{self, Entry, MAX_URLS};
use corlith_paths::store::StoredTarget;
use serde_json::json;
use tower::ServiceExt;
use uuid::Uuid;

use super::hook_path_resolved;
use crate::context::AppContext;
use crate::language::RequestLanguage;

/// What resolved a request to the page it shows: inserted into a request re-dispatched from
/// an alias to the item's internal path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The alias (canonical) the visitor asked for.
    pub alias: String,
    pub entity_type: String,
    pub entity_id: Uuid,
}

/// The [`Resolved`] of this request, if it came through an alias, and the request's language
/// (an extractor that never fails).
#[derive(Debug, Clone, Default)]
pub struct Via(pub Option<Resolved>, pub RequestLanguage);

impl<S: Send + Sync> FromRequestParts<S> for Via {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Infallible> {
        Ok(Self(
            parts.extensions.get::<Resolved>().cloned(),
            parts
                .extensions
                .get::<RequestLanguage>()
                .cloned()
                .unwrap_or_default(),
        ))
    }
}

/// `path` (an encoded site path) in the URL space of `language` (its prefix added).
async fn localized(ctx: &AppContext, language: &RequestLanguage, path: &str) -> Result<String> {
    if language.prefix.is_empty() {
        return Ok(path.to_owned());
    }
    Ok(ctx
        .languages
        .settings()
        .await?
        .localized_path(&language.code, path))
}

/// The answer to every path nothing else answers: the same for an unknown path, a path an
/// unpublished or forbidden item's alias holds, and a redirect to such an item.
fn not_found() -> Response {
    HttpError::from(Error::not_found("page")).into_response()
}

/// On a 404: something is there which the visitor may not see. Nobody is told of the address
/// (`page.missing`); the visitor's answer does not differ.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Closed;

pub(crate) fn closed() -> Response {
    let mut response = not_found();
    response.extensions_mut().insert(Closed);
    response
}

/// A redirect with `status` to `location` (a checked path or URL). A value that cannot be a
/// header (it never can: targets are checked when saved) is not found.
fn redirect(status: StatusCode, location: &str) -> Response {
    match HeaderValue::from_str(location) {
        Ok(value) => {
            let mut response = status.into_response();
            response.headers_mut().insert(LOCATION, value);
            response
        }
        Err(_) => not_found(),
    }
}

/// Whether `principal` may view item `id` (the same check as its page).
async fn visible(ctx: &AppContext, principal: &Principal, id: Uuid) -> bool {
    ctx.entity_access
        .load(principal, id, crate::Operation::View)
        .await
        .is_ok()
}

/// The router's fallback: aliases, then redirects, then not found (see the module
/// documentation of [`crate::paths`]). `direct` is the router without this fallback.
pub(crate) async fn fallback(ctx: AppContext, direct: Router, request: Request) -> Response {
    // Only what looks may be led elsewhere; its body, if any, is nobody's business.
    let looks = matches!(*request.method(), Method::GET | Method::HEAD);
    let asked = looks.then(|| {
        let mut asked = Request::new(());
        *asked.method_mut() = request.method().clone();
        *asked.uri_mut() = request.uri().clone();
        *asked.headers_mut() = request.headers().clone();
        // The language, and the session: who runs the site is not counted as its visitor.
        *asked.extensions_mut() = request.extensions().clone();
        asked.into_parts().0
    });
    let answered = match resolve(&ctx, direct, request).await {
        Ok(response) => response,
        Err(error) => HttpError::from(error).into_response(),
    };
    let Some(asked) = asked.filter(|_| answered.status() == StatusCode::NOT_FOUND) else {
        return answered;
    };
    // Whatever the reason it is not found: a hidden item's address answers like no address.
    match crate::plugin_visitors::links::instead(&ctx, &asked).await {
        Ok(Some(other)) => other,
        Ok(None) => answered,
        Err(error) => {
            tracing::warn!(%error, "could not ask plugins' short links");
            answered
        }
    }
}

async fn resolve(ctx: &AppContext, direct: Router, request: Request) -> Result<Response> {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return Ok(not_found());
    }
    let Some(found) = canonical::resolve(request.uri().path()) else {
        return Ok(not_found());
    };
    let (mut parts, body) = request.into_parts();
    let principal = crate::principal::resolve(ctx, &parts).await?;
    let settings = ctx.paths.settings().await?;
    let language = parts
        .extensions
        .get::<RequestLanguage>()
        .cloned()
        .unwrap_or_default();
    // A spelling in another letter case answers like an unknown path under `not_found`.
    if found.variant && found.case_differs && settings.case == CasePolicy::NotFound {
        // Whatever is there in the right spelling: told, it would say that something is.
        return Ok(closed());
    }

    // An entry of another site, named by its number: kept only for the very path and number, so
    // a page's own `p` is answered by the page.
    if let Some(response) = old_number(
        ctx,
        &principal,
        &found.canonical,
        parts.uri.query(),
        is_inertia(&parts.headers),
    )
    .await?
    {
        return Ok(response);
    }

    // A listing's page (its path was checked against every alias and redirect when saved).
    if let Some(routed) = crate::listings::route(ctx, &found.canonical).await? {
        if found.variant {
            let spelled = match &routed.rest {
                crate::listings::Rest::Page => routed.path.clone(),
                crate::listings::Rest::Value(value) => format!("{}/{value}", routed.path),
                crate::listings::Rest::Feed => {
                    format!("{}/{}", routed.path, crate::listings::FEED_SEGMENT)
                }
            };
            return Ok(redirect(
                StatusCode::MOVED_PERMANENTLY,
                &localized(ctx, &language, &encode(&spelled)).await?,
            ));
        }
        let internal = match parts.uri.query() {
            Some(query) => format!("{}?{query}", routed.internal()),
            None => routed.internal(),
        };
        let original = parts.uri.clone();
        parts.uri = internal
            .parse::<Uri>()
            .map_err(|_| Error::internal("an internal path did not parse"))?;
        if parts.extensions.get::<OriginalUri>().is_none() {
            parts.extensions.insert(OriginalUri(original));
        }
        parts
            .extensions
            .insert(crate::listings::ViaPath(found.canonical.clone()));
        let response = direct
            .oneshot(Request::from_parts(parts, body))
            .await
            .unwrap_or_else(|never| match never {});
        // A term the visitor may not view, or none.
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(closed());
        }
        return Ok(response);
    }

    let alias = match alias_for_visit(ctx, &principal, &found.canonical, &language.code).await? {
        AliasFound::Hidden => return Ok(closed()),
        AliasFound::Item(hit) => Some(hit),
        AliasFound::Nothing => None,
    };
    if let Some(alias) = alias {
        // Only an item of a type with public pages has one (a stored alias of any other type
        // answers like an unknown path).
        let Some(internal) = ctx.paths.internal_path(&alias.entity_type, alias.entity_id) else {
            return Ok(not_found());
        };
        if found.variant {
            // Only to an item the visitor may view: the redirect would reveal the alias.
            if !visible(ctx, &principal, alias.entity_id).await {
                return Ok(closed());
            }
            return Ok(redirect(
                StatusCode::MOVED_PERMANENTLY,
                &localized(ctx, &language, &encode(&alias.path)).await?,
            ));
        }
        // The item's page, rendered by its own route (and its access check) as if the
        // internal path had been asked for; the page keeps the address the visitor used.
        let internal = match parts.uri.query() {
            Some(query) => format!("{internal}?{query}"),
            None => internal,
        };
        let original = parts.uri.clone();
        parts.uri = internal
            .parse::<Uri>()
            .map_err(|_| Error::internal("an internal path did not parse"))?;
        if parts.extensions.get::<OriginalUri>().is_none() {
            parts.extensions.insert(OriginalUri(original));
        }
        parts.extensions.insert(Resolved {
            alias: alias.path.clone(),
            entity_type: alias.entity_type.clone(),
            entity_id: alias.entity_id,
        });
        let response = direct
            .oneshot(Request::from_parts(parts, body))
            .await
            .unwrap_or_else(|never| match never {});
        // A refused or missing item answers exactly like an unknown path.
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(closed());
        }
        let hook = hook_path_resolved(&alias.entity_type);
        if response.status().is_success() && ctx.hooks.idle([hook.as_str()]).is_ok_and(|idle| !idle)
        {
            // Observe only: replies are ignored, so nothing here can change the response.
            let _ = ctx
                .hooks
                .dispatch(
                    &hook,
                    &json!({
                        "entity_type": alias.entity_type,
                        "id": alias.entity_id,
                        "path": alias.path,
                    }),
                )
                .await;
        }
        return Ok(response);
    }

    if let Some(stored) = ctx
        .paths
        .redirect_at_in(&found.canonical, &language.code)
        .await?
    {
        let inertia = is_inertia(&parts.headers);
        let answered = answer(ctx, &principal, &stored, &language.code, inertia).await?;
        return Ok(answered.unwrap_or_else(closed));
    }
    Ok(crate::plugin_public::mounted(ctx, &found.canonical, &parts)
        .await?
        .unwrap_or_else(not_found))
}

/// The answer of redirect `stored` to a visit of `principal` in language `code`; `None` when it
/// leads nowhere for them. `inertia`: the request is an Inertia visit (a redirect elsewhere must
/// leave the page with a full visit: `409` with `X-Inertia-Location`).
async fn answer(
    ctx: &AppContext,
    principal: &Principal,
    stored: &corlith_paths::store::Redirect,
    code: &str,
    inertia: bool,
) -> Result<Option<Response>> {
    let Some(location) = redirect_location(ctx, principal, stored, code).await? else {
        return Ok(None);
    };
    ctx.paths.count_hit(stored.id);
    let external = matches!(stored.target, StoredTarget::Url { .. });
    if external && inertia {
        return Ok(Some(match HeaderValue::from_str(&location) {
            Ok(value) => {
                let mut response = StatusCode::CONFLICT.into_response();
                response.headers_mut().insert("x-inertia-location", value);
                response
            }
            Err(_) => not_found(),
        }));
    }
    let status = redirect_status(ctx, stored).await?;
    let status = StatusCode::from_u16(status)
        .map_err(|_| Error::internal("a stored redirect status is not a status"))?;
    Ok(Some(redirect(status, &location)))
}

/// The answer to `/blog?p=12` (`path` canonical, in the current request's language) when a
/// redirect is kept for that path and number, and leads somewhere for this visitor: another site
/// named its entries so. One that leads to an item the visitor may not see is as if it were not
/// kept, so that the page's answer tells nobody of it (seventy-sixth review BQ1). `inertia`: the
/// request is an Inertia visit.
pub async fn old_number(
    ctx: &AppContext,
    principal: &Principal,
    path: &str,
    query: Option<&str>,
    inertia: bool,
) -> Result<Option<Response>> {
    let Some(number) = query.and_then(canonical::number_in) else {
        return Ok(None);
    };
    let code = crate::language::translation::current()
        .unwrap_or_default()
        .code;
    let source = canonical::numbered(path, number);
    match ctx.paths.redirect_at_in(&source, &code).await? {
        Some(stored) => answer(ctx, principal, &stored, &code, inertia).await,
        None => Ok(None),
    }
}

/// What a visit finds among the aliases at a path, in a language ([`alias_for_visit`]).
#[derive(Debug, Clone)]
pub(crate) enum AliasFound {
    /// The alias of an item (whether the visitor may view the item is the item's page's
    /// decision, or the caller's).
    Item(super::AliasHit),
    /// A language's own alias the visitor may not be shown: answered like an unknown path.
    Hidden,
    Nothing,
}

/// The alias a visit of `principal` in language `code` finds at `canonical`: the language's own
/// (a translation's) first — **only for a principal who may view that translation**; for
/// anyone else the path is unknown (fourteenth review E3: its slug comes from a title that may
/// be under embargo) — else the site-wide one. The home page's item is found at `/`. An alias that names a title no longer public
/// is unknown to everyone (twentieth review L1, [`super::sources`]). The site's pages and the
/// web API's path resolution both ask here.
pub(crate) async fn alias_for_visit(
    ctx: &AppContext,
    principal: &Principal,
    canonical: &str,
    code: &str,
) -> Result<AliasFound> {
    if canonical == super::HOME {
        return Ok(match ctx.home_item().await? {
            Some(entity_id) => AliasFound::Item(super::AliasHit {
                entity_type: crate::CONTENT.to_owned(),
                entity_id,
                path: canonical.to_owned(),
                sources: Vec::new(),
            }),
            None => AliasFound::Nothing,
        });
    }
    let (hit, slot) = match ctx.paths.alias_in_slot(canonical, code).await? {
        Some(hit) => {
            if !crate::language::translation::slot_shown(ctx, principal, hit.entity_id, code)
                .await?
            {
                return Ok(AliasFound::Hidden);
            }
            (hit, code)
        }
        None => match ctx.paths.alias_at(canonical).await? {
            Some(hit) => (hit, corlith_paths::NO_LANGUAGE),
            None => return Ok(AliasFound::Nothing),
        },
    };
    if !super::address_shown(ctx, &hit.entity_type, hit.entity_id, slot, &hit.sources).await? {
        return Ok(AliasFound::Hidden);
    }
    Ok(AliasFound::Item(hit))
}

/// Where redirect `stored` sends a visit of `principal` in language `code`: its path or URL,
/// or the address of the item it names in that language (its prefix and alias). `None` — an
/// unknown path — when it names an item the visitor may not view, of a type without pages,
/// was left in a language's slot by a translation the visitor may not view (fifteenth review
/// F9: otherwise it confirms an unpublished translation's old slug), or was left by an alias
/// that named a title no longer public (twentieth review L1).
pub(crate) async fn redirect_location(
    ctx: &AppContext,
    principal: &Principal,
    stored: &corlith_paths::store::Redirect,
    code: &str,
) -> Result<Option<String>> {
    Ok(Some(match &stored.target {
        StoredTarget::Path { path } => path.clone(),
        StoredTarget::Url { url } => url.clone(),
        StoredTarget::Item { entity_type, id } => {
            let slot_hidden = stored.language != corlith_paths::NO_LANGUAGE
                && !crate::language::translation::slot_shown(ctx, principal, *id, &stored.language)
                    .await?;
            if slot_hidden
                || !ctx.paths.routed().contains(entity_type)
                || !super::address_shown(ctx, entity_type, *id, &stored.language, &stored.sources)
                    .await?
                || !visible(ctx, principal, *id).await
            {
                return Ok(None);
            }
            crate::language::translation::address(ctx, principal, entity_type, *id, code).await?
        }
    }))
}

/// The status redirect `stored` is answered with: its own, but 302 while it leads to the item the
/// home page shows, which it does only as long as the setting says so (sixty-ninth review BJ6).
pub(crate) async fn redirect_status(
    ctx: &AppContext,
    stored: &corlith_paths::store::Redirect,
) -> Result<u16> {
    Ok(match &stored.target {
        StoredTarget::Item { entity_type, id } if super::is_home(ctx, entity_type, *id).await? => {
            StatusCode::FOUND.as_u16()
        }
        _ => stored.status.code(),
    })
}

/// A 301 to `location` (a path the site built: an item's address in a language), but a 302 to the
/// home page: another item may be that any day.
pub async fn moved_to(ctx: &AppContext, location: &str) -> Result<Response> {
    let languages = ctx.languages.settings().await?;
    let home = languages
        .enabled()
        .any(|language| languages.localized_path(&language.code, super::HOME) == location);
    Ok(if home {
        found(location)
    } else {
        redirect(StatusCode::MOVED_PERMANENTLY, location)
    })
}

/// A 302 to `location`, for an address that is elsewhere only while a setting says so (the
/// home page, `crate::home`): nothing remembers it.
pub fn found(location: &str) -> Response {
    redirect(StatusCode::FOUND, location)
}

/// The internal path of an item of `entity_type` (`/content/<id>`, `/term/<id>`) that has an
/// alias: 301 to the alias (its alias in the request's language only when `principal` may view
/// that version), unless the request came through the alias (call after the item's page was
/// rendered, so access was checked). The home page's item is at `/` alone (302, [`moved_to`]).
pub async fn internal_redirect(
    ctx: &AppContext,
    principal: &Principal,
    via: &Via,
    entity_type: &str,
    id: Uuid,
) -> Result<Option<Response>> {
    let language = &via.1;
    if super::is_home(ctx, entity_type, id).await? {
        let home = localized(ctx, language, super::HOME).await?;
        return Ok(Some(redirect(StatusCode::FOUND, &home)));
    }
    if via.0.is_some() {
        return Ok(None);
    }
    match crate::language::translation::alias_for(ctx, principal, entity_type, id, &language.code)
        .await?
    {
        Some(alias) => Ok(Some(redirect(
            StatusCode::MOVED_PERMANENTLY,
            &localized(ctx, language, &encode(&alias)).await?,
        ))),
        None => Ok(None),
    }
}

/// A public document the same for every visitor, under the pages' HTTP policy
/// ([`crate::pages::PageCache::public_document`]; twenty-ninth review V7), reused no longer
/// than what it was computed from declared (`bound`; thirty-first review X1).
fn text_response(
    ctx: &AppContext,
    headers: &HeaderMap,
    content_type: &'static str,
    body: String,
    bound: &corlith_cache::lifetime::Bounded,
) -> Response {
    ctx.pages
        .public_document(headers, content_type, body.into_bytes(), bound)
}

/// `GET /robots.txt`.
pub(crate) async fn robots(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Response, HttpError> {
    let text = if ctx.settings.preview.is_on() {
        crate::preview::ROBOTS_TXT.to_owned()
    } else {
        let settings = ctx.paths.settings().await?;
        let sitemap = settings.sitemap.then(|| ctx.paths.absolute("/sitemap.xml"));
        robots::render(&settings.robots, sitemap.as_deref())
    };
    Ok(text_response(
        &ctx,
        &headers,
        "text/plain; charset=utf-8",
        text,
        &corlith_cache::lifetime::Bounded::none(),
    ))
}

/// A visitor who is not signed in, as the sitemap is built for.
pub(crate) async fn anonymous(ctx: &AppContext) -> Result<Principal> {
    ctx.access.principal_for_session(None, 0).await
}

/// How long a cached sitemap document is kept at most (an entry of an older change counter
/// is read by nobody; this lets the backend prune it).
const SITEMAP_TTL: std::time::Duration = std::time::Duration::from_secs(3600);

/// A sitemap value (a document, or the number of listed items), from the `paths` bin when the visitor's pages
/// would be cached too (tenth review A11: an anonymous public endpoint costs O(1) database
/// work on a warm cache). Keyed by the shared change counter, which every entity write and
/// authority change moves, and tagged with the aliases, the item metadata (`noindex`), the
/// listing of every routed type and the authority tag; computed once per key however many ask
/// at once.
async fn cached_sitemap<T, F, Fut>(
    ctx: &AppContext,
    principal: &Principal,
    name: &str,
    compute: F,
) -> Result<T>
where
    T: serde::Serialize + serde::de::DeserializeOwned,
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    if ctx.pages.bypass_reason(principal).is_some() {
        return compute().await;
    }
    let epoch = crate::plugins::decision_epoch(&ctx.db).await?;
    let tags = || -> Result<Vec<corlith_cache::Tag>> {
        let mut tags = vec![
            corlith_cache::Tag::new(super::ALIASES_TAG)?,
            corlith_cache::Tag::new(super::META_TAG)?,
            crate::pages::authority_tag()?,
        ];
        for routed in ctx.paths.routed().iter() {
            tags.push(corlith_cache::Tag::entity_list(
                &corlith_core::Identifier::new(routed.entity_type)?,
            ));
        }
        Ok(tags)
    };
    let cached = ctx
        .paths
        .bin()
        .get_or_compute_json(&format!("sitemap:e{epoch}:{name}"), || async {
            let value = compute().await?;
            Ok(corlith_cache::Computed {
                value: Some(value),
                ttl: Some(SITEMAP_TTL),
                tags: tags()?,
            })
        })
        .await;
    match cached {
        Ok(Some(value)) => Ok(value),
        Ok(None) => compute().await,
        Err(error) => {
            tracing::warn!(%error, "the sitemap cache failed; building the sitemap directly");
            compute().await
        }
    }
}

/// `GET /sitemap.xml`: the index of the sitemap pages — one series per enabled language
/// (`/sitemap/<n>.xml` for the site language, `/<prefix>/sitemap/<n>.xml` for the others).
pub(crate) async fn sitemap_index(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Response, HttpError> {
    if !ctx.paths.settings().await?.sitemap {
        return Err(Error::not_found("page").into());
    }
    let principal = anonymous(&ctx).await?;
    let languages = ctx.languages.settings().await?;
    let (pages, bound) = corlith_cache::lifetime::bounded(async {
        let mut pages = Vec::new();
        for language in languages.enabled() {
            let total: u64 = listed(&ctx, &principal, &language.code)
                .await?
                .iter()
                .map(|(_, count)| count)
                .sum();
            // The front page and the listings' pages are more URLs, first.
            let fixed = fixed_addresses(&ctx, &principal).await?.len() as u64;
            for page in 1..=sitemap::pages_for(total + fixed) {
                pages.push(ctx.paths.absolute(
                    &languages.localized_path(&language.code, &format!("/sitemap/{page}.xml")),
                ));
            }
        }
        Ok::<_, Error>(pages)
    })
    .await;
    Ok(text_response(
        &ctx,
        &headers,
        "application/xml; charset=utf-8",
        sitemap::index(&pages?),
        &bound,
    ))
}

/// The rows of `entity_type` a sitemap in language `code` lists: published originals written
/// in it (and, for the site language, those written before languages existed) and published
/// translations into it — each a version a visitor of that language is shown at its own
/// address.
fn sitemap_query(entity_type: &str, code: &str, default: &str) -> Result<EntityQuery> {
    let mut codes = vec![code.to_owned()];
    if code == default {
        codes.push(corlith_entity::DEFAULT_LANGUAGE.to_owned());
    }
    Ok(
        EntityQuery::new(corlith_core::Identifier::new(entity_type)?)
            .every_row()
            .languages(codes)
            .status(true),
    )
}

/// What [`listed`] calls the pages of packages, which are no type.
const PACKAGE_PAGES: &str = "package pages";

/// How many versions of each routed type the sitemap in language `code` lists at most
/// (published ones the database lets `principal` view, counted in the query; those an access hook
/// refuses are left out of the page they would be on), in the order the sitemap lists
/// them — each count cached.
async fn listed(
    ctx: &AppContext,
    principal: &Principal,
    code: &str,
) -> Result<Vec<(&'static str, u64)>> {
    let default = ctx.languages.settings().await?.default;
    let mut counts = Vec::new();
    for routed in ctx.paths.routed().iter() {
        let entity_type = routed.entity_type;
        let total = cached_sitemap(
            ctx,
            principal,
            &format!("total:{entity_type}:{code}"),
            || async {
                Ok(ctx
                    .entity_access
                    .query(
                        principal,
                        sitemap_query(entity_type, code, &default)?.limit(1),
                    )
                    .await?
                    .total)
            },
        )
        .await?;
        counts.push((entity_type, total));
    }
    // Once, in the site's own language: a package's page is one page. A site without packages
    // is spared the count, and keeping it.
    if code == default && !ctx.plugins.ids().is_empty() {
        let total = cached_sitemap(
            ctx,
            principal,
            &format!("total:packages:{code}"),
            || async {
                let pages = crate::plugin_visitors::sitemap::pages(ctx, principal).await?;
                Ok(pages.len() as u64)
            },
        )
        .await?;
        counts.push((PACKAGE_PAGES, total));
    }
    Ok(counts)
}

/// The addresses the sitemap lists before any item: the front page, then each listing's page
/// that needs nothing from its address, does not ask to be left out and is not closed to
/// `principal` by a plugin. An item or a listing shown as the front page is listed as that, unless
/// it asks to be left out.
async fn fixed_addresses(ctx: &AppContext, principal: &Principal) -> Result<Vec<String>> {
    let home = crate::home::listing(ctx).await?;
    let unlisted = match ctx.home_item().await? {
        Some(id) => {
            !ctx.paths.store().noindexed(&[id]).await?.is_empty()
                && visible(ctx, principal, id).await
        }
        None => home
            .as_ref()
            .and_then(|listing| listing.page.as_ref())
            .is_some_and(|page| page.noindex),
    };
    let home = home.map(|listing| listing.name);
    let mut pages = Vec::new();
    for listing in crate::home::choices(ctx).await? {
        if home.as_ref() == Some(&listing.name) {
            continue;
        }
        let internal = format!("{}{}", crate::listings::INTERNAL_PREFIX, listing.name);
        if let Some(page) = listing.page.filter(|page| !page.noindex) {
            pages.push((vec![page.path.clone(), internal], page.path));
        }
    }
    let open = crate::plugin_visitors::gate::open_addresses(ctx, principal, pages).await?;
    let front = (!unlisted).then(|| super::HOME.to_owned());
    Ok(front
        .into_iter()
        .chain(open.into_iter().map(|(_, path)| path))
        .collect())
}

/// `GET /sitemap/<n>.xml`: one page of at most [`MAX_URLS`] URLs — the front page and the
/// listings' pages (on the first), then every item of each routed type (content, then terms) a visitor who is not
/// signed in may view, except those asking not to be indexed, at their canonical address,
/// oldest first, and in the site's own language the public pages packages name
/// ([`crate::plugin_visitors::sitemap`]).
pub(crate) async fn sitemap_page(
    State(ctx): State<AppContext>,
    language: RequestLanguage,
    Path(page): Path<String>,
    headers: HeaderMap,
) -> Result<Response, HttpError> {
    let number: u64 = page
        .strip_suffix(".xml")
        .filter(|digits| {
            !digits.is_empty()
                && digits.len() <= 6
                && digits.bytes().all(|b| b.is_ascii_digit())
                && !digits.starts_with('0')
        })
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| Error::not_found("page"))?;
    if !ctx.paths.settings().await?.sitemap {
        return Err(Error::not_found("page").into());
    }
    let principal = anonymous(&ctx).await?;
    let code = language.code.clone();
    let (document, bound) = corlith_cache::lifetime::bounded(async {
        let counts = listed(&ctx, &principal, &code).await?;
        let total: u64 = counts.iter().map(|(_, count)| count).sum();
        // A page past the last is refused before anything is built or cached for it.
        let fixed = fixed_addresses(&ctx, &principal).await?.len() as u64;
        if number > sitemap::pages_for(total + fixed) {
            return Ok(None);
        }
        cached_sitemap(&ctx, &principal, &format!("{code}:{number}"), || {
            sitemap_document(&ctx, &principal, &code, number, &counts)
        })
        .await
    })
    .await;
    let document: Option<String> = document?;
    let document = document.ok_or_else(|| Error::not_found("page"))?;
    let mut response = text_response(
        &ctx,
        &headers,
        "application/xml; charset=utf-8",
        document,
        &bound,
    );
    language.vary(&mut response);
    Ok(response)
}

/// Sitemap page `number` (from 1) of language `code` as `principal` may see it; `None` past
/// the last page. `counts` are [`listed`]'s: positions in the whole list are
/// [`fixed_addresses`], then each routed type's versions in turn, oldest first. Each type's part of the page
/// is read in batches from its offset: the work is the page's, never the list's before it.
async fn sitemap_document(
    ctx: &AppContext,
    principal: &Principal,
    code: &str,
    number: u64,
    counts: &[(&'static str, u64)],
) -> Result<Option<String>> {
    let languages = ctx.languages.settings().await?;
    let first = (number - 1) * MAX_URLS as u64;
    let end = first + MAX_URLS as u64;
    let total: u64 = counts.iter().map(|(_, count)| count).sum();
    let fixed = fixed_addresses(ctx, principal).await?;
    if first >= total + fixed.len() as u64 {
        return Ok(None);
    }
    let mut entries: Vec<Entry> = fixed
        .iter()
        .skip(usize::try_from(first).unwrap_or(usize::MAX))
        .take(MAX_URLS)
        .map(|path| Entry {
            loc: ctx.paths.absolute(&languages.localized_path(code, path)),
            last_modified: None,
        })
        .collect();
    let mut start = fixed.len() as u64;
    for (entity_type, count) in counts {
        let (low, high) = (first.max(start), end.min(start + count));
        start += count;
        if low >= high {
            continue;
        }
        let (mut offset, mut remaining) = (low - (start - count), high - low);
        if *entity_type == PACKAGE_PAGES {
            let pages = crate::plugin_visitors::sitemap::pages(ctx, principal).await?;
            let skipped = usize::try_from(offset).unwrap_or(usize::MAX);
            let taken = usize::try_from(remaining).unwrap_or(usize::MAX);
            entries.extend(pages.into_iter().skip(skipped).take(taken));
            continue;
        }
        while remaining > 0 {
            let limit = u32::try_from(remaining.min(u64::from(corlith_entity::MAX_LIMIT)))
                .unwrap_or(corlith_entity::MAX_LIMIT);
            let batch = ctx
                .entity_access
                .query(
                    principal,
                    sitemap_query(entity_type, code, &languages.default)?
                        .sort(SortKey::CreatedAt, Direction::Asc)
                        .limit(limit)
                        .offset(offset),
                )
                .await?;
            if batch.items.is_empty() {
                break;
            }
            let read = batch.items.len() as u64;
            // By the decision of the items' own pages (eighty-fourth review BZ3).
            let items = ctx.entity_access.settled(principal, batch.items).await?;
            // Every version at its item's address in this language.
            let ids: Vec<Uuid> = items.iter().map(corlith_entity::Entity::item_id).collect();
            let hidden = ctx.paths.store().noindexed(&ids).await?;
            let addresses = crate::language::translation::addresses_for(
                ctx,
                principal,
                entity_type,
                &ids,
                code,
            )
            .await?;
            for item in items
                .iter()
                .filter(|item| !hidden.contains(&item.item_id()))
            {
                // The item on the front page is listed as the front page, once.
                if let Some(address) = addresses.get(&item.item_id())
                    && address != super::HOME
                {
                    entries.push(Entry {
                        loc: format!(
                            "{}{}",
                            ctx.paths.origin(),
                            languages.localized_path(code, address)
                        ),
                        last_modified: Some(item.updated_at),
                    });
                }
            }
            offset += read;
            remaining = remaining.saturating_sub(read);
        }
    }
    Ok(Some(sitemap::urlset(&entries)))
}
