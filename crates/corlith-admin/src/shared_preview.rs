//! The page behind a package's preview link (`preview-link`): an item's latest version, shown to
//! whoever has the address ([`corlith_kernel::plugin_content::preview`]). It is drawn as the
//! site's own page of the item, for a visitor who is not signed in whoever asks, is kept
//! nowhere, listed nowhere and tells no other site its address.

use std::collections::BTreeMap;

use axum::extract::{Path, RawQuery, State};
use axum::http::header::{CACHE_CONTROL, REFERRER_POLICY};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::Response;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::AppContext;
use corlith_kernel::paths::{self, LayoutPage};
use corlith_kernel::plugin_content::preview;
use serde_json::Value;

use crate::presented::{Finished, finish_page};
use crate::view::{SubtypeView, public_entity_view};

pub const PAGE: &str = "/shared-preview/{link}";
pub const FILE: &str = "/shared-preview/{link}/files/{file}";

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
    let mut presented = shown.presented;
    let fields = BTreeMap::from([(presented.entity.id, presented.entity.fields.clone())]);
    let Finished { markup, urls, .. } =
        finish_page(&ctx, &mut presented.tree, &[], &fields).await?;
    // The page around it is a visitor's, never that of the person who happens to look.
    let visitor = ctx.access.principal_for(None).await?;
    let around = LayoutPage::Page {
        path: "/",
        title: &presented.entity.title,
    };
    let display = serde_json::to_value(&presented.tree).map_err(corlith_core::Error::internal)?;
    let layout = paths::layout(&ctx, &visitor, around);
    let mut layout = corlith_kernel::design::live::round(Some(&display), layout).await?;
    if let Some(meta) = layout.get_mut("meta").and_then(Value::as_object_mut) {
        meta.insert("noindex".to_owned(), Value::Bool(true));
    }
    let props = Props::new()
        .value("subtype", SubtypeView::from(&shown.subtype))
        .value("entity", public_entity_view(&ctx, &presented.entity).await?)
        .value("display", &presented.tree)
        .value("byline", presented.byline)
        .value("media", Value::Object(presented.media.files))
        .value("markup", markup)
        .value("urls", urls)
        .value("layout", layout);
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
