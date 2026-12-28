//! The page behind a link that shares a preview: an item's latest version, shown to whoever has
//! the address. A package made the link (`preview-link`,
//! [`corlith_kernel::plugin_content::preview`]), or a person did
//! ([`corlith_kernel::editorial::share`]), whose page says that it is a preview and until when. It
//! is drawn as the site's own page of the item, for a visitor who is not signed in whoever asks,
//! is kept nowhere, listed nowhere and tells no other site its address.

use std::collections::BTreeMap;

use axum::extract::{Path, RawQuery, Request, State};
use axum::http::header::{CACHE_CONTROL, REFERRER_POLICY};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::Response;
use corlith_entity::Subtype;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::AppContext;
use corlith_kernel::client::request_client_ip;
use corlith_kernel::editorial::share;
use corlith_kernel::paths::{self, LayoutPage};
use corlith_kernel::plugin_content::preview;
use corlith_kernel::presented::Presented;
use serde_json::{Value, json};

use crate::presented::{Finished, finish_page};
use crate::view::{SubtypeView, public_entity_view};

pub const PAGE: &str = "/shared-preview/{link}";
pub const FILE: &str = "/shared-preview/{link}/files/{file}";
/// Of a link a person made: the token is in the query, which no access log has.
pub const ITEM_PAGE: &str = share::PATH;
pub const ITEM_FILE: &str = "/shared-preview/item/files/{file}";

fn closed(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

pub async fn page(
    State(ctx): State<AppContext>,
    Path(link): Path<String>,
    RawQuery(query): RawQuery,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let shown = preview::open(&ctx, &link, query.as_deref().unwrap_or_default()).await?;
    drawn(&ctx, inertia, &shown.subtype, shown.presented, None).await
}

/// The page of `presented` as a visitor who is not signed in has it. `said`: what the page tells
/// of the link itself.
async fn drawn(
    ctx: &AppContext,
    inertia: Inertia,
    subtype: &Subtype,
    mut presented: Presented,
    said: Option<Value>,
) -> Result<Response, HttpError> {
    let fields = BTreeMap::from([(presented.entity.id, presented.entity.fields.clone())]);
    let Finished { markup, urls, .. } = finish_page(ctx, &mut presented.tree, &[], &fields).await?;
    // The page around it is a visitor's, never that of the person who happens to look.
    let visitor = ctx.access.principal_for(None).await?;
    let around = LayoutPage::Page {
        path: "/",
        title: &presented.entity.title,
    };
    let display = serde_json::to_value(&presented.tree).map_err(corlith_core::Error::internal)?;
    let layout = paths::layout(ctx, &visitor, around);
    let mut layout = corlith_kernel::design::live::round(Some(&display), layout).await?;
    if let Some(meta) = layout.get_mut("meta").and_then(Value::as_object_mut) {
        meta.insert("noindex".to_owned(), Value::Bool(true));
    }
    let mut props = Props::new()
        .value("subtype", SubtypeView::from(subtype))
        .value("entity", public_entity_view(ctx, &presented.entity).await?)
        .value("display", &presented.tree)
        .value("byline", presented.byline)
        .value("media", Value::Object(presented.media.files))
        .value("markup", markup)
        .value("urls", urls)
        .value("layout", layout);
    if let Some(said) = said {
        props = props.value("shared_preview", said);
    }
    Ok(closed(
        inertia.without_forms().render("Site/Entity", props).await?,
    ))
}

pub async fn file(
    State(ctx): State<AppContext>,
    Path((link, file)): Path<(String, String)>,
    RawQuery(query): RawQuery,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, HttpError> {
    let query = query.unwrap_or_default();
    let served = preview::file(&ctx, &link, &file, &query, &method, &headers).await?;
    Ok(closed(served))
}

/// The token in `query`, beside whatever a mail program added to the address.
fn token(query: Option<&str>) -> &str {
    query
        .and_then(|query| {
            let mut parts = query.split('&');
            parts.find_map(|part| part.strip_prefix("token="))
        })
        .unwrap_or_default()
}

pub async fn item_page(
    State(ctx): State<AppContext>,
    RawQuery(query): RawQuery,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let parts = inertia.parts();
    let client = request_client_ip(&ctx, &parts.extensions, &parts.headers);
    let shown = share::open(&ctx, token(query.as_deref()), client).await?;
    let said = json!({ "until": shown.until });
    drawn(&ctx, inertia, &shown.subtype, shown.presented, Some(said)).await
}

pub async fn item_file(
    State(ctx): State<AppContext>,
    Path(file): Path<String>,
    request: Request,
) -> Result<Response, HttpError> {
    let client = request_client_ip(&ctx, request.extensions(), request.headers());
    let token = token(request.uri().query());
    let (method, headers) = (request.method(), request.headers());
    let served = share::file(&ctx, token, &file, client, method, headers).await?;
    Ok(closed(served))
}
