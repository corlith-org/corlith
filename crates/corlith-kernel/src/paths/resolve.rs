//! Answering requests: the router's fallback (aliases, then redirects), the internal path's
//! redirect to its alias, `robots.txt` and the sitemap.

use std::convert::Infallible;

use axum::Router;
use axum::body::Body;
use axum::extract::{FromRequestParts, OriginalUri, Path, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, LOCATION};
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use corlith_auth::Principal;
use corlith_core::{Error, Result};
use corlith_entity::{Direction, EntityQuery, SortKey};
use corlith_http::HttpError;
use corlith_paths::canonical::{self, encode};
use corlith_paths::config::CasePolicy;
use corlith_paths::robots;
use corlith_paths::sitemap::{self, Entry, MAX_URLS};
use corlith_paths::store::StoredTarget;
use serde_json::json;
use tower::ServiceExt;
use uuid::Uuid;

use super::{HOOK_PATH_RESOLVED, content};
use crate::context::AppContext;

/// What resolved a request to the page it shows: inserted into a request re-dispatched from
/// an alias to the item's internal path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The alias (canonical) the visitor asked for.
    pub alias: String,
    pub entity_id: Uuid,
}

/// The [`Resolved`] of this request, if it came through an alias (an extractor that never
/// fails).
#[derive(Debug, Clone, Default)]
pub struct Via(pub Option<Resolved>);

impl<S: Send + Sync> FromRequestParts<S> for Via {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Infallible> {
        Ok(Self(parts.extensions.get::<Resolved>().cloned()))
    }
}

/// The answer to every path nothing else answers: the same for an unknown path, a path an
/// unpublished or forbidden item's alias holds, and a redirect to such an item.
fn not_found() -> Response {
    HttpError::from(Error::not_found("page")).into_response()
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

/// Whether the request is an Inertia visit (a redirect elsewhere must leave the page with a
/// full visit: `409` with `X-Inertia-Location`).
fn is_inertia(parts: &Parts) -> bool {
    parts
        .headers
        .get("x-inertia")
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"true"))
}

/// The router's fallback: aliases, then redirects, then not found (see the module
/// documentation of [`crate::paths`]). `direct` is the router without this fallback.
pub(crate) async fn fallback(ctx: AppContext, direct: Router, request: Request) -> Response {
    match resolve(&ctx, direct, request).await {
        Ok(response) => response,
        Err(error) => HttpError::from(error).into_response(),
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
    // A spelling in another letter case answers like an unknown path under `not_found`.
    if found.variant && found.case_differs && settings.case == CasePolicy::NotFound {
        return Ok(not_found());
    }

    if let Some(alias) = ctx.paths.alias_at(&found.canonical).await? {
        if alias.entity_type != crate::CONTENT {
            return Ok(not_found());
        }
        if found.variant {
            // Only to an item the visitor may view: the redirect would reveal the alias.
            if !visible(ctx, &principal, alias.entity_id).await {
                return Ok(not_found());
            }
            return Ok(redirect(
                StatusCode::MOVED_PERMANENTLY,
                &encode(&alias.path),
            ));
        }
        // The item's page, rendered by its own route (and its access check) as if the
        // internal path had been asked for; the page keeps the address the visitor used.
        let internal = match parts.uri.query() {
            Some(query) => format!("/content/{}?{query}", alias.entity_id.hyphenated()),
            None => format!("/content/{}", alias.entity_id.hyphenated()),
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
            entity_id: alias.entity_id,
        });
        let response = direct
            .oneshot(Request::from_parts(parts, body))
            .await
            .unwrap_or_else(|never| match never {});
        // A refused or missing item answers exactly like an unknown path.
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(not_found());
        }
        if response.status().is_success()
            && ctx.hooks.idle([HOOK_PATH_RESOLVED]).is_ok_and(|idle| !idle)
        {
            // Observe only: replies are ignored, so nothing here can change the response.
            let _ = ctx
                .hooks
                .dispatch(
                    HOOK_PATH_RESOLVED,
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

    if let Some(stored) = ctx.paths.redirect_at(&found.canonical).await? {
        let location = match &stored.target {
            StoredTarget::Path { path } => path.clone(),
            StoredTarget::Url { url } => url.clone(),
            StoredTarget::Item { id, .. } => {
                if !visible(ctx, &principal, *id).await {
                    return Ok(not_found());
                }
                match ctx.paths.alias_of(*id).await? {
                    Some(path) => encode(&path),
                    None => format!("/content/{}", id.hyphenated()),
                }
            }
        };
        ctx.paths.count_hit(stored.id);
        let external = matches!(stored.target, StoredTarget::Url { .. });
        if external && is_inertia(&parts) {
            return Ok(match HeaderValue::from_str(&location) {
                Ok(value) => {
                    let mut response = StatusCode::CONFLICT.into_response();
                    response.headers_mut().insert("x-inertia-location", value);
                    response
                }
                Err(_) => not_found(),
            });
        }
        let status = StatusCode::from_u16(stored.status.code())
            .map_err(|_| Error::internal("a stored redirect status is not a status"))?;
        return Ok(redirect(status, &location));
    }
    Ok(not_found())
}

/// `/content/<id>` of an item that has an alias: 301 to the alias, unless the request came
/// through the alias (call after the item's page was rendered, so access was checked).
pub async fn internal_redirect(ctx: &AppContext, via: &Via, id: Uuid) -> Result<Option<Response>> {
    if via.0.is_some() {
        return Ok(None);
    }
    Ok(ctx
        .paths
        .alias_of(id)
        .await?
        .map(|alias| redirect(StatusCode::MOVED_PERMANENTLY, &encode(&alias))))
}

fn text_response(content_type: &'static str, body: String) -> Response {
    let mut response = Response::new(Body::from(body));
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    // Public site data only, the same for everyone: shared caches may keep it briefly.
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

/// `GET /robots.txt`.
pub(crate) async fn robots(State(ctx): State<AppContext>) -> Result<Response, HttpError> {
    let settings = ctx.paths.settings().await?;
    let sitemap = settings.sitemap.then(|| ctx.paths.absolute("/sitemap.xml"));
    Ok(text_response(
        "text/plain; charset=utf-8",
        robots::render(&settings.robots, sitemap.as_deref()),
    ))
}

/// How many items the sitemap lists (as seen by a visitor who is not signed in).
async fn anonymous(ctx: &AppContext) -> Result<Principal> {
    ctx.access.principal_for_session(None, 0).await
}

/// How long a cached sitemap document is kept at most (an entry of an older change counter
/// is read by nobody; this lets the backend prune it).
const SITEMAP_TTL: std::time::Duration = std::time::Duration::from_secs(3600);

/// A sitemap value (a document, or the number of listed items), from the `paths` bin when the visitor's pages
/// would be cached too (tenth review A11: an anonymous public endpoint costs O(1) database
/// work on a warm cache). Keyed by the shared change counter, which every entity write and
/// authority change moves, and tagged with the aliases, the item metadata (`noindex`), the
/// content listing and the authority tag; computed once per key however many ask at once.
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
        Ok(vec![
            corlith_cache::Tag::new(super::ALIASES_TAG)?,
            corlith_cache::Tag::new(super::META_TAG)?,
            corlith_cache::Tag::entity_list(&content()?),
            crate::pages::authority_tag()?,
        ])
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

/// `GET /sitemap.xml`: the index of the sitemap pages.
pub(crate) async fn sitemap_index(State(ctx): State<AppContext>) -> Result<Response, HttpError> {
    if !ctx.paths.settings().await?.sitemap {
        return Err(Error::not_found("page").into());
    }
    let principal = anonymous(&ctx).await?;
    let total = listed(&ctx, &principal).await?;
    // The front page is one more URL, on the first page.
    let pages: Vec<String> = (1..=sitemap::pages_for(total + 1))
        .map(|page| ctx.paths.absolute(&format!("/sitemap/{page}.xml")))
        .collect();
    Ok(text_response(
        "application/xml; charset=utf-8",
        sitemap::index(&pages),
    ))
}

/// How many items the sitemap lists at most (published items `principal` may view), cached.
async fn listed(ctx: &AppContext, principal: &Principal) -> Result<u64> {
    cached_sitemap(ctx, principal, "total", || async {
        Ok(ctx
            .entity_access
            .query(
                principal,
                EntityQuery::new(content()?).status(true).limit(1),
            )
            .await?
            .total)
    })
    .await
}

/// `GET /sitemap/<n>.xml`: one page of at most [`MAX_URLS`] URLs — the front page (on the
/// first) and every item a visitor who is not signed in may view, except those asking not to
/// be indexed, at their canonical address, oldest first.
pub(crate) async fn sitemap_page(
    State(ctx): State<AppContext>,
    Path(page): Path<String>,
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
    // A page past the last is refused before anything is built or cached for it.
    if number > sitemap::pages_for(listed(&ctx, &principal).await? + 1) {
        return Err(Error::not_found("page").into());
    }
    let document: Option<String> = cached_sitemap(&ctx, &principal, &number.to_string(), || {
        sitemap_document(&ctx, &principal, number)
    })
    .await?;
    let document = document.ok_or_else(|| Error::not_found("page"))?;
    Ok(text_response("application/xml; charset=utf-8", document))
}

/// Sitemap page `number` (from 1) as `principal` may see it; `None` past the last page.
async fn sitemap_document(
    ctx: &AppContext,
    principal: &Principal,
    number: u64,
) -> Result<Option<String>> {
    let content = content()?;
    // Positions in the whole list: the front page is 0, the n-th item (oldest first) n.
    let first = (number - 1) * MAX_URLS as u64;
    let mut entries = Vec::new();
    let (mut offset, mut remaining) = if first == 0 {
        entries.push(Entry {
            loc: ctx.paths.absolute("/"),
            last_modified: None,
        });
        (0, MAX_URLS as u64 - 1)
    } else {
        (first - 1, MAX_URLS as u64)
    };
    while remaining > 0 {
        let limit = u32::try_from(remaining.min(u64::from(corlith_entity::MAX_LIMIT)))
            .unwrap_or(corlith_entity::MAX_LIMIT);
        let batch = ctx
            .entity_access
            .query(
                principal,
                EntityQuery::new(content.clone())
                    .status(true)
                    .sort(SortKey::CreatedAt, Direction::Asc)
                    .limit(limit)
                    .offset(offset),
            )
            .await?;
        if first > 0 && offset >= batch.total {
            return Ok(None);
        }
        if batch.items.is_empty() {
            break;
        }
        let ids: Vec<Uuid> = batch.items.iter().map(|item| item.id).collect();
        let hidden = ctx.paths.store().noindexed(&ids).await?;
        let addresses = ctx.paths.addresses(&ids).await?;
        for item in batch.items.iter().filter(|item| !hidden.contains(&item.id)) {
            if let Some(address) = addresses.get(&item.id) {
                entries.push(Entry {
                    loc: format!("{}{address}", ctx.paths.origin()),
                    last_modified: Some(item.updated_at),
                });
            }
        }
        let read = batch.items.len() as u64;
        offset += read;
        remaining = remaining.saturating_sub(read);
    }
    Ok(Some(sitemap::urlset(&entries)))
}
