use std::sync::Arc;

use axum::Form;
use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{FromRequest, Request, State};
use axum::http::header::{
    ACCEPT, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, LOCATION, RETRY_AFTER, SET_COOKIE, VARY,
};
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use http_body_util::BodyExt;
use serde_json::{Map, Value};

use super::extract::{InertiaState, back_target};
use super::{
    InertiaConfig, PageOptions, PrivatePage, Props, is_inertia, render, request_path, snapshot,
};
use crate::error::{ErrorReport, HttpError};
use crate::headers::{
    PURPOSE, X_INERTIA_ERROR_BAG, X_INERTIA_LOCATION, X_INERTIA_REDIRECT, X_INERTIA_VERSION,
    is_refresh,
};
use crate::pace::is_too_slow;
use crate::session::{self, Session};
use crate::url::Origin;

/// Largest request body captured as "old input" for re-filling a failed form.
const OLD_INPUT_LIMIT: u64 = 64 * 1024;

/// Marks a request whose page may be rendered on the server; see [`enable_ssr`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct SsrOptIn;

/// Opt every route of a router into server-side rendering (public pages; never the admin):
/// `public_routes.layer(axum::middleware::from_fn(inertia::enable_ssr))`. Has no effect
/// unless [`super::InertiaConfig::ssr`] is set.
pub async fn enable_ssr(mut request: Request, next: Next) -> Response {
    request.extensions_mut().insert(SsrOptIn);
    next.run(request).await
}

/// A small form or JSON body kept for re-filling a failed form. The bytes are shared with
/// the body handed to the handler (no copy) and parsed only if validation fails.
#[derive(Debug)]
struct OldInput {
    bytes: Bytes,
    is_json: bool,
}

impl OldInput {
    async fn parse(self) -> Option<Map<String, Value>> {
        if self.is_json {
            serde_json::from_slice(&self.bytes).ok()
        } else {
            parse_form(self.bytes).await
        }
    }
}

/// The Inertia middleware. Install with
/// `axum::middleware::from_fn_with_state(Arc::new(config), inertia::middleware)`, inside
/// the session layer and outside the CSRF middleware (so CSRF failures render as pages).
pub async fn middleware(
    State(config): State<Arc<InertiaConfig>>,
    mut request: Request,
    next: Next,
) -> Response {
    let inertia = is_inertia(request.headers());
    let method = request.method().clone();

    if inertia && method == Method::GET {
        let sent = request
            .headers()
            .get(X_INERTIA_VERSION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        // The assets' part of the version; the catalogue's is checked where the page is
        // rendered (its language may be decided further in).
        let assets = sent
            .split(super::CATALOGUE_VERSION_SEPARATOR)
            .next()
            .unwrap_or_default();
        if assets != config.version() {
            let (parts, _) = request.into_parts();
            return version_conflict(&config, &parts, config.version());
        }
    }

    let old_input = if is_unsafe(&method) {
        match buffer_input(&mut request).await {
            Ok(input) => input,
            Err(status) => {
                let mut response = status.into_response();
                add_vary(&mut response);
                return response;
            }
        }
    } else {
        None
    };
    request
        .extensions_mut()
        .insert(InertiaState(Arc::clone(&config)));
    let (parts, body) = request.into_parts();
    let head = snapshot(&parts);
    let mut response = next.run(Request::from_parts(parts, body)).await;

    if let Some(report) = response.extensions_mut().remove::<ErrorReport>() {
        let rendered = render_error(&config, &head, report, old_input).await;
        response = keep_cookies(&response, rendered);
    }
    let mut response = adjust_redirect(&config, &head, inertia, response);
    add_vary(&mut response);
    response
}

/// `replacement` with the `Set-Cookie` headers inner layers put on `original`, and its
/// `Cache-Control` (a route that is never stored stays so when its error is rendered here;
/// seventh review X9) and `Retry-After`, which programs read.
fn keep_cookies(original: &Response, mut replacement: Response) -> Response {
    for cookie in original.headers().get_all(SET_COOKIE) {
        replacement.headers_mut().append(SET_COOKIE, cookie.clone());
    }
    for name in [CACHE_CONTROL, RETRY_AFTER] {
        if let Some(value) = original.headers().get(&name) {
            replacement.headers_mut().insert(name, value.clone());
        }
    }
    replacement
}

/// `409` with `X-Inertia-Location`: the client loads the page in full (assets or catalogue
/// changed since its page was loaded).
pub(crate) fn version_conflict(config: &InertiaConfig, parts: &Parts, version: &str) -> Response {
    let location = config.base_url.absolute(&request_path(parts));
    let mut response = conflict(&X_INERTIA_LOCATION, &location);
    if let Ok(version) = HeaderValue::from_str(version) {
        response.headers_mut().insert(X_INERTIA_VERSION, version);
    }
    add_vary(&mut response);
    response
}

fn is_unsafe(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn conflict(header: &axum::http::HeaderName, url: &str) -> Response {
    let mut response = StatusCode::CONFLICT.into_response();
    if let Ok(value) = HeaderValue::from_str(url) {
        response.headers_mut().insert(header.clone(), value);
    }
    response
}

fn add_vary(response: &mut Response) {
    private_pages(response);
    let present = response
        .headers()
        .get_all(VARY)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| {
            value
                .split(',')
                .any(|item| item.trim().eq_ignore_ascii_case("x-inertia"))
        });
    if !present {
        response
            .headers_mut()
            .append(VARY, HeaderValue::from_static("X-Inertia"));
    }
}

/// Pages carry the visitor's own props (`auth`, `menu`, flash), so an HTML page or an
/// Inertia page object is never stored by a shared cache: `Cache-Control: private,
/// no-cache` unless the handler set its own (second review L8).
///
/// A [`PrivatePage`] is not stored at all, whatever the handler said (the page cache's policy
/// lets a browser keep a page for a while): the browser would show it again after a sign-out,
/// without asking (fifty-eighth review AY1).
fn private_pages(response: &mut Response) {
    if response.extensions().get::<PrivatePage>().is_some() {
        let stored = !response
            .headers()
            .get_all(CACHE_CONTROL)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .any(|directive| directive.trim().eq_ignore_ascii_case("no-store"));
        if stored {
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
        }
        return;
    }
    if response.headers().contains_key(CACHE_CONTROL) {
        return;
    }
    let page = response.headers().contains_key("x-inertia")
        || response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .trim_start()
                    .to_ascii_lowercase()
                    .starts_with("text/html")
            });
    if page {
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    }
}

/// Whether a body read failed because the body limit was exceeded.
fn is_length_limit(error: &axum::Error) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = source {
        if current.is::<http_body_util::LengthLimitError>() {
            return true;
        }
        source = current.source();
    }
    false
}

/// Buffer a small form or JSON body, putting it back for the handler. A body that cannot
/// be read ends the request: `413` when it exceeds the body limit, `400` otherwise.
async fn buffer_input(request: &mut Request) -> Result<Option<OldInput>, StatusCode> {
    let Some(content_type) = request
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_ascii_lowercase)
    else {
        return Ok(None);
    };
    let is_form = content_type.starts_with("application/x-www-form-urlencoded");
    let is_json = content_type.starts_with("application/json");
    // Content-Length when sent, else the body's own exact size (in-process requests).
    let length = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .or_else(|| request.body().size_hint().exact());
    if !(is_form || is_json) || length.is_none_or(|length| length > OLD_INPUT_LIMIT) {
        return Ok(None);
    }
    let body = std::mem::take(request.body_mut());
    let bytes = match body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(error) if is_length_limit(&error) => return Err(StatusCode::PAYLOAD_TOO_LARGE),
        Err(error) if is_too_slow(&error) => return Err(StatusCode::REQUEST_TIMEOUT),
        Err(error) => {
            tracing::debug!(%error, "could not read the request body");
            return Err(StatusCode::BAD_REQUEST);
        }
    };
    *request.body_mut() = Body::from(bytes.clone());
    Ok(Some(OldInput { bytes, is_json }))
}

async fn parse_form(bytes: Bytes) -> Option<Map<String, Value>> {
    let form_request = Request::builder()
        .method(Method::POST)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(bytes))
        .ok()?;
    let Form(pairs) = Form::<Vec<(String, String)>>::from_request(form_request, &())
        .await
        .ok()?;
    Some(
        pairs
            .into_iter()
            .map(|(key, value)| (key, Value::String(value)))
            .collect(),
    )
}

fn wants_json(head: &Parts) -> bool {
    !is_inertia(&head.headers)
        && head
            .headers
            .get(ACCEPT)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|accept| accept.contains("application/json"))
}

async fn render_error(
    config: &InertiaConfig,
    head: &Parts,
    report: ErrorReport,
    old_input: Option<OldInput>,
) -> Response {
    // A region that asks for itself again keeps what it shows, and prepares no way to sign in.
    if wants_json(head) || is_refresh(&head.method, &head.headers) {
        return report.json_response();
    }
    let session = head.extensions.get::<Session>();

    if let (Some(errors), Some(session)) = (&report.validation, session) {
        let bag = head
            .headers
            .get(X_INERTIA_ERROR_BAG)
            .and_then(|value| value.to_str().ok())
            .filter(|bag| !bag.is_empty());
        let old = match old_input {
            Some(input) => input.parse().await.unwrap_or_default(),
            None => Map::new(),
        };
        let flashed = async {
            session::flash_errors(session, errors, bag).await?;
            session::flash_old_input(session, old).await
        };
        if let Err(error) = flashed.await {
            tracing::error!(%error, "could not flash validation errors");
        }
        let target = back_target(config, head);
        return redirect(StatusCode::SEE_OTHER, &target);
    }

    if report.code == corlith_core::Error::Unauthenticated.code() {
        if let Some(session) = session
            && head.method == Method::GET
            && let Err(error) = session::set_intended(session, &request_path(head)).await
        {
            tracing::error!(%error, "could not remember the intended URL");
        }
        return redirect(StatusCode::FOUND, &config.login_path);
    }

    let mut props = Props::new()
        .value("status", report.status.as_u16())
        .value("message", &report.message);
    // The one failure the client acts on (it sends the request again). Which part of the site
    // failed otherwise is for the log (forty-eighth review AO8).
    if report.code == HttpError::CSRF_CODE {
        props = props.value("code", report.code);
    }
    match render(
        config,
        head,
        &config.error_component,
        props,
        report.status,
        error_options(head, &report),
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            tracing::error!(%error, "could not render the error page");
            report.json_response()
        }
    }
}

/// How an error page is drawn. Outside the admin it is a public page like any other: rendered
/// on the server (never for a signed-in account, see `render`), and holding no form, so it
/// starts no session. A failed CSRF check keeps the session its retry needs.
fn error_options(head: &Parts, report: &ErrorReport) -> PageOptions {
    let path = head.uri.path();
    let admin = path == "/admin" || path.starts_with("/admin/");
    let public = !admin && report.code != HttpError::CSRF_CODE;
    PageOptions {
        server_render: public,
        without_forms: public,
        ..PageOptions::default()
    }
}

fn redirect(status: StatusCode, location: &str) -> Response {
    let mut response = status.into_response();
    if let Ok(value) = HeaderValue::from_str(location) {
        response.headers_mut().insert(LOCATION, value);
    }
    response
}

/// Inertia rules for redirects: external targets and targets with a fragment become
/// `409` control responses for Inertia requests; `302` after `PUT`/`PATCH`/`DELETE` (and
/// `QUERY`) becomes `303` so the browser follows with `GET`.
fn adjust_redirect(
    config: &InertiaConfig,
    head: &Parts,
    inertia: bool,
    mut response: Response,
) -> Response {
    if !response.status().is_redirection() {
        return response;
    }
    let Some(location) = response
        .headers()
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
    else {
        return response;
    };
    let prefetch = head
        .headers
        .get(PURPOSE)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"prefetch"));
    if inertia && !prefetch {
        if let Some(origin) = Origin::parse(&location)
            && &origin != config.base_url.origin()
        {
            return keep_cookies(&response, conflict(&X_INERTIA_LOCATION, &location));
        }
        if location.contains('#') {
            let absolute = if location.starts_with('/') {
                config.base_url.absolute(&location)
            } else {
                location
            };
            return keep_cookies(&response, conflict(&X_INERTIA_REDIRECT, &absolute));
        }
    }
    let rewrites = matches!(head.method, Method::PUT | Method::PATCH | Method::DELETE)
        || head.method.as_str() == "QUERY";
    if response.status() == StatusCode::FOUND && rewrites {
        *response.status_mut() = StatusCode::SEE_OTHER;
    }
    response
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::routing::get;
    use tower::ServiceExt;

    use super::*;
    use crate::url::BaseUrl;
    use crate::vite::Vite;

    /// What the browser is told to keep of an answer with the policies `said`, `marked` or not.
    async fn kept(said: &'static [&'static str], marked: bool) -> Vec<String> {
        let base = BaseUrl::parse("https://site.example").expect("an address");
        let vite = Arc::new(Vite::dev("http://localhost:5173"));
        let config = Arc::new(InertiaConfig::new(base, vite, "src/main.tsx"));
        let answer = move || async move {
            let mut response = axum::response::Html("a page").into_response();
            for policy in said {
                response
                    .headers_mut()
                    .append(CACHE_CONTROL, HeaderValue::from_static(policy));
            }
            if marked {
                response.extensions_mut().insert(PrivatePage);
            }
            response
        };
        let app = Router::new()
            .route("/", get(answer))
            .layer(axum::middleware::from_fn_with_state(config, middleware));
        let response = app
            .oneshot(Request::new(Body::empty()))
            .await
            .expect("an answer");
        response
            .headers()
            .get_all(CACHE_CONTROL)
            .iter()
            .map(|value| value.to_str().expect("text").to_owned())
            .collect()
    }

    /// Sixtieth review BA3: no cache stores a page marked as private, whatever the handler said,
    /// and one that said so itself keeps its own words. Any other page keeps its policy.
    #[tokio::test]
    async fn a_marked_page_is_never_stored() {
        for said in [
            &[][..],
            &["public, max-age=600"],
            &["private, no-cache"],
            &["private", "max-age=60"],
            // Not the directive, only like it.
            &["private, no-store-please"],
        ] {
            assert_eq!(kept(said, true).await, ["private, no-store"], "{said:?}");
        }
        for said in [
            &["no-store"][..],
            &["No-Store, private"],
            &["private", "no-store"],
        ] {
            assert_eq!(kept(said, true).await, said, "{said:?}");
        }
        assert_eq!(kept(&[], false).await, ["private, no-cache"]);
        assert_eq!(
            kept(&["private, max-age=60"], false).await,
            ["private, max-age=60"]
        );
    }
}
