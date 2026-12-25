//! Search: the public search page (`Site/Search`) and the admin's search settings
//! (`Admin/Search/Index`, `search.administer`). What is found and shown is decided by
//! `corlith_kernel::search`; this module only maps it to pages.
//!
//! The public page answers `GET /search?q=…&page=…`. Every search takes from the searcher's
//! budget (per client address, or per account when signed in); past it the page says when to
//! try again (429) and nothing is searched. Pages for visitors who are not signed in are
//! cached like every public page, keyed by the canonical terms, the page and the language;
//! what the visitor typed is echoed per response, after the cache, as text, and told to the plugins
//! that may count searches, without who searched (`corlith_kernel::plugin_events`).

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use corlith_core::msg;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::pages::{CacheMetadata, Context, PageRequest};
use corlith_kernel::paths::{self, LayoutPage};
use corlith_kernel::search::{self, Languages, SEARCH_ADMINISTER};
use corlith_kernel::{AppContext, Input, Principal};
use corlith_search::SearchSettings;
use corlith_search::settings::{SEARCHED_TYPES, TEXT_TYPES};
use corlith_search::text::{MAX_QUERY_CHARS, Terms};
use serde_json::{Map, Value, json};

use crate::support::{Params, admin, done, text};

/// The admin page.
pub const INDEX: &str = "/admin/search";
/// The title of the search page.
const TITLE: &str = "Search";

/// What the visitor typed, bounded and stripped of control characters (echoed as text).
fn typed(params: &Params) -> String {
    text(params, "q")
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_QUERY_CHARS)
        .collect()
}

/// The `page` parameter, from 1; anything else is the first page.
fn page_number(params: &Params) -> u64 {
    params
        .get("page")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|page| *page >= 1)
        .map_or(0, |page| (page - 1).min(search::MAX_PAGES - 1))
}

/// `GET /search`: `Site/Search`.
pub async fn page(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let query = typed(&params);
    let terms = Terms::parse(&query);
    let page = page_number(&params);
    let (code, _) = corlith_kernel::language::translation::now(&ctx).await?;
    let mut throttled: Option<u64> = None;
    let mut props = Map::new();
    let mut policy = None;
    if !terms.is_empty() {
        let parts = inertia.parts();
        let client =
            corlith_kernel::client::request_client_ip(&ctx, &parts.extensions, &parts.headers);
        if let Err(wait) = ctx.search.admit(&ctx, &principal, client) {
            throttled = Some(wait.as_secs().saturating_add(1));
        }
    }
    if throttled.is_none() && !terms.is_empty() {
        let request = PageRequest {
            page: corlith_kernel::pages::CachedPage::Search,
            path: search::PAGE_PATH.to_owned(),
            query: format!("q={}&page={page}", terms.canonical()),
        };
        let rendered = ctx
            .pages
            .render(&principal, &request, || async {
                let found = search::run(
                    &ctx,
                    &principal,
                    &search::Request {
                        text: &query,
                        page,
                        page_size: None,
                        languages: Languages::One(&code),
                        entity_type: None,
                        subtype: None,
                        status: None,
                        restriction: None,
                    },
                )
                .await?;
                let mut metadata = CacheMetadata::new()
                    .with_max_age(ctx.pages.max_age())
                    .with_context(Context::new(Context::URL_PATH)?)
                    .with_context(Context::url_query());
                for tag in search::tags(&found.hits)? {
                    metadata = metadata.with_tag(tag);
                }
                let mut props = Map::new();
                props.insert(
                    "found".to_owned(),
                    json!({
                        "items": found.hits.iter().map(|hit| json!({
                            "id": hit.item_id,
                            "entity_type": hit.row.entity_type,
                            "subtype": hit.row.subtype,
                            "language": hit.row.language,
                            "title": hit.title,
                            "snippet": hit.snippet,
                        })).collect::<Vec<_>>(),
                        "terms": found.terms.as_slice(),
                        "total": found.total,
                        "page": found.page + 1,
                        "page_size": found.page_size,
                        "pages": found.pages(),
                        "more": found.more,
                    }),
                );
                Ok((props, metadata))
            })
            .await?;
        props = rendered.props;
        policy = Some(rendered.policy);
    }
    // Per response, after the cache: the items' addresses for this visitor.
    let mut found = props.remove("found").unwrap_or_else(|| {
        json!({
            "items": [], "terms": terms.as_slice(), "total": 0, "page": 1,
            "page_size": 0, "pages": 1, "more": false,
        })
    });
    if let Some(Value::Array(items)) = found.get_mut("items") {
        for entity_type in SEARCHED_TYPES {
            let ids: Vec<uuid::Uuid> = items
                .iter()
                .filter(|item| item.get("entity_type").and_then(Value::as_str) == Some(entity_type))
                .filter_map(|item| item.get("id")?.as_str()?.parse().ok())
                .collect();
            if ids.is_empty() {
                continue;
            }
            let hrefs =
                corlith_kernel::listings::addresses(&ctx, &principal, entity_type, &ids, &code)
                    .await?;
            for item in items.iter_mut() {
                let href = item
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| hrefs.get(id))
                    .cloned();
                if let (Some(href), Some(object)) = (href, item.as_object_mut()) {
                    object.insert("href".to_owned(), href);
                }
            }
        }
    }
    if throttled.is_none() {
        corlith_kernel::plugin_events::searched(
            &ctx,
            &principal,
            inertia.parts(),
            &query,
            found["total"].as_u64().unwrap_or(0),
            page + 1,
            &code,
        );
    }
    let title = if query.is_empty() {
        TITLE.to_owned()
    } else {
        format!("{TITLE}: {query}")
    };
    let layout = paths::layout(
        &ctx,
        &principal,
        LayoutPage::Search {
            path: search::PAGE_PATH,
            title: &title,
        },
    )
    .await?;
    let languages = ctx.languages.settings().await?;
    // The search form is a `GET`.
    let mut response = inertia
        .without_forms()
        .render(
            "Site/Search",
            Props::new()
                .value("layout", layout)
                .value(
                    "search",
                    json!({
                        "query": query,
                        "action": languages.localized_path(&code, search::PAGE_PATH),
                        "throttled": throttled,
                    }),
                )
                .value("found", found),
        )
        .await?;
    if let Some(policy) = &policy {
        corlith_kernel::pages::apply_policy(&mut response, policy);
    }
    if throttled.is_some() {
        corlith_http::inertia::set_page_status(&mut response, StatusCode::TOO_MANY_REQUESTS);
    }
    Ok(response)
}

// ---------------------------------------------------------------------------------------
// Admin
// ---------------------------------------------------------------------------------------

/// What the settings form offers: the subtypes of the searched types with their text fields.
async fn options(ctx: &AppContext) -> corlith_core::Result<Value> {
    let mut subtypes = Vec::new();
    for entity_type in SEARCHED_TYPES {
        for subtype in ctx
            .subtypes
            .list(&corlith_core::Identifier::new(entity_type)?)
            .await?
        {
            let fields: Vec<Value> = subtype
                .fields
                .iter()
                .filter(|field| TEXT_TYPES.contains(&field.field_type.as_str()))
                .map(|field| json!({ "name": field.name, "label": field.label, "field_type": field.field_type }))
                .collect();
            subtypes.push(json!({
                "key": corlith_search::settings::subtype_key(entity_type, subtype.name.as_str()),
                "entity_type": entity_type,
                "subtype": subtype.name,
                "label": subtype.label,
                "fields": fields,
                "title_only": search::guarded(ctx, &subtype),
            }));
        }
    }
    Ok(json!({
        "subtypes": subtypes,
        "limits": {
            "max_fields": corlith_search::settings::MAX_FIELDS,
            "max_page_size": corlith_search::settings::MAX_PAGE_SIZE,
        },
    }))
}

/// `Admin/Search/Index`: the settings, what the form offers and the index's status.
pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, SEARCH_ADMINISTER)?;
    inertia
        .render(
            "Admin/Search/Index",
            Props::new()
                .value("settings", search::settings(&ctx).await?)
                .value("options", options(&ctx).await?)
                .value("status", search::status(&ctx).await?),
        )
        .await
}

/// `PUT /admin/search` with the settings: stored, then the index is rebuilt.
pub async fn save(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, SEARCH_ADMINISTER)?;
    let settings: SearchSettings = input.parse()?;
    search::save_settings(&ctx, &principal.actor(), settings).await?;
    done(
        &inertia,
        &session,
        msg!("admin-search-settings-saved"),
        INDEX,
    )
    .await
}

/// `POST /admin/search/rebuild`: queue a rebuild of the index.
pub async fn rebuild(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, SEARCH_ADMINISTER)?;
    search::enqueue_rebuild(&ctx, &principal.actor()).await?;
    done(&inertia, &session, msg!("admin-search-rebuilding"), INDEX).await
}

/// `GET /admin/search/status`: the index's status as JSON (the page polls it while a rebuild
/// runs).
pub async fn status(
    State(ctx): State<AppContext>,
    principal: Principal,
) -> Result<Json<Value>, HttpError> {
    admin(&principal, SEARCH_ADMINISTER)?;
    Ok(Json(search::status(&ctx).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_is_bounded_and_pages_start_at_one() {
        let mut params = Params::new();
        params.insert("q".into(), format!("  a\u{0}b{}", "x".repeat(500)));
        let query = typed(&params);
        assert_eq!(query.chars().count(), MAX_QUERY_CHARS);
        assert!(query.starts_with("ab"));
        for (raw, page) in [
            ("1", 0),
            ("3", 2),
            ("0", 0),
            ("-1", 0),
            ("x", 0),
            ("999", 49),
        ] {
            params.insert("page".into(), raw.into());
            assert_eq!(page_number(&params), page, "{raw}");
        }
    }
}
