//! Serving theme files: `GET /theme-assets/<id>/<fingerprint>/<path>` (a compiled file of a
//! running theme) and `GET /theme-tokens/<id>/<fingerprint>.css` (the token stylesheet of
//! the site's settings).
//!
//! Mounted outside the session and CSRF layers (like the frontend's own assets): no cookie
//! is read or set. Only what this process compiled of the version that runs now is served, by
//! exact lookup (the request path is a key, never a file path); a miss compiles only the
//! site's own theme, so no request can make this process compile the other installed themes
//! in turn (thirteenth review D15, D16). An address names one content for ever (its
//! fingerprint is a digest of the bytes), so responses are `public, immutable`. Every
//! response carries `nosniff`, `Cross-Origin-Resource-Policy: same-origin` and a content
//! security policy that lets nothing run (`default-src 'none'; sandbox`): an SVG opened
//! directly cannot run script even if one got past the SVG check.

use axum::Router;
use axum::extract::{Path, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use corlith_core::Identifier;
use corlith_theme::spec::is_plain_path;

use crate::context::AppContext;

/// The served files' policy.
pub const ASSET_CSP: &str = "default-src 'none'; sandbox";
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// The routes (state: the application).
pub fn router(ctx: AppContext) -> Router {
    Router::new()
        .route("/theme-assets/{id}/{fingerprint}/{*path}", get(asset))
        .route("/theme-tokens/{id}/{file}", get(tokens))
        .with_state(ctx)
}

pub(crate) fn is_fingerprint(text: &str) -> bool {
    text.len() == 16
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn not_found() -> Response {
    let mut response = StatusCode::NOT_FOUND.into_response();
    response
        .headers_mut()
        .insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(ASSET_CSP));
    response
}

pub(crate) fn respond(content_type: &'static str, bytes: Vec<u8>) -> Response {
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(ASSET_CSP));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static(IMMUTABLE));
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    response
}

async fn asset(
    State(ctx): State<AppContext>,
    Path((id, fingerprint, path)): Path<(String, String, String)>,
) -> Response {
    let Ok(theme) = Identifier::new(id.as_str()) else {
        return not_found();
    };
    if !is_fingerprint(&fingerprint) || !is_plain_path(&path) {
        return not_found();
    }
    let mut file = ctx.themes.file(&id, &fingerprint, &path);
    if file.is_none()
        && ctx.themes.may_compile_on_request(&theme).await
        && ctx.themes.compiled(&theme).await.is_ok()
    {
        // Not compiled in this process yet (after a start, or changed by another instance).
        file = ctx.themes.file(&id, &fingerprint, &path);
    }
    match file {
        Some(file) => respond(file.content_type, file.bytes),
        None => not_found(),
    }
}

async fn tokens(
    State(ctx): State<AppContext>,
    Path((id, file)): Path<(String, String)>,
) -> Response {
    let Ok(theme) = Identifier::new(id.as_str()) else {
        return not_found();
    };
    let Some(fingerprint) = file.strip_suffix(".css").filter(|fp| is_fingerprint(fp)) else {
        return not_found();
    };
    let mut found = ctx.themes.tokens_file(&id, fingerprint);
    if found.is_none() && ctx.themes.may_compile_on_request(&theme).await {
        // The sheets of the site theme as of now: computed again only when the site changed
        // since this process last did (fifteenth review F15), at most once a second.
        if let Ok(epoch) = crate::plugins::decision_epoch(&ctx.db).await
            && ctx.themes.may_compute_missed_tokens(&theme, epoch)
            && ctx.themes.applied(&theme).await.is_ok()
        {
            ctx.themes.tokens_computed(&theme, epoch);
            found = ctx.themes.tokens_file(&id, fingerprint);
        }
    }
    match found {
        Some(file) => respond(file.content_type, file.bytes.clone()),
        None => not_found(),
    }
}
