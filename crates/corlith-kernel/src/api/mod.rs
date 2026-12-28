//! The web API (`/api/v1/…`), wired from `corlith-api`: the routes of its operation table,
//! authentication by API token or session cookie, rate limits, CORS, body limits and the
//! error envelope. Every read and write goes through the services the admin interface uses
//! ([`crate::EntityAccess`], the authority gate, text formats, media, paths), so the API has
//! the admin's access rules, never a second, weaker path. Where the admin interface needs
//! `admin.access` on top of a permission, the API needs it too (eleventh review B4): listing
//! and reading other accounts (`admin.access` + `user.view`; e-mail addresses, and searching
//! by them, only for `user.administer` or one's own account) and every content write
//! (`admin.access` + the content permission). Reading published content needs only the view
//! permissions, as the public site does.
//!
//! # Requests
//!
//! In order, for every request under `/api` (the router mounts this beside the site's
//! routes, outside the Inertia and CSRF layers, inside the security headers, the access log
//! and the session layer):
//!
//! 1. **Off?** With `[api] enabled = false` (the default) every request answers
//!    `api_disabled` (404).
//! 2. **CORS.** A preflight from a listed origin (`[api] cors_origins`) is answered; any
//!    other gets no CORS headers. Responses to listed origins name exactly that origin and
//!    never allow credentials, so a page elsewhere can use a token, never the visitor's
//!    cookie.
//! 3. **Client budget** ([`ApiSettings::client_requests_per_minute`]) on the client address
//!    the kernel resolves behind trusted proxies (IPv6 by /64), before anything is read.
//! 4. **Credentials** ([`auth`]): `Authorization: Bearer <token>` (the session is then
//!    ignored), else the session cookie (writes need the session's `X-XSRF-TOKEN` and the
//!    site's origin, the site's own CSRF check), else anonymous. A token that does not verify
//!    answers 401 whatever the reason.
//! 5. **Credential budget** ([`ApiSettings::requests_per_minute`]) per token or account; for an
//!    agent's token then its pause and its own calls per minute, which every server shares
//!    ([`crate::governance::agents`]).
//! 6. **Body.** At most [`ApiSettings::max_body_bytes`] (413), `application/json` only (415),
//!    strict (`corlith_api::body`).
//! 7. The operation. Responses are `Cache-Control: no-store` (the description excepted),
//!    `Vary: Authorization, Cookie, Origin`.
//!
//! Before step 3 the request's **language** is decided ([`language`]: the `language`
//! parameter, then the URL's language, then `Accept-Language`, then the site language), and
//! everything after it runs in that language: items are shown in their version for it
//! (`crate::language::translation`), messages are written in it (the error codes never
//! change), and the response names it in `Content-Language` (with `Vary: Accept-Language`
//! when the header was consulted).

mod auth;
mod handlers;
mod language;
mod tools;
mod translations;

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_EXPOSE_HEADERS, ACCESS_CONTROL_MAX_AGE, CACHE_CONTROL, CONTENT_LANGUAGE, ORIGIN,
    RETRY_AFTER, VARY, WWW_AUTHENTICATE,
};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodFilter, MethodRouter, any, get, on, post};
use corlith_api::cors::{self, CorsPolicy};
use corlith_api::limits::Buckets;
use corlith_api::operations::{self, Operation};
use corlith_api::token::TokenKey;
use corlith_api::{ApiError, Code, OPERATIONS};
use corlith_core::settings::ApiSettings;
use corlith_core::{Error, Permission, Result, Settings, msg};
use corlith_http::csrf::CsrfConfig;
use corlith_http::{BaseUrl, SecurityConfig};
use corlith_media::ClientKey;
use tokio::sync::OnceCell;
use tower_sessions::{SessionManagerLayer, SessionStore};

use crate::context::AppContext;
use crate::governance::agents::AGENTS_ADMINISTER;
use crate::governance::api_tokens::{API_TOKENS_ADMINISTER, API_TOKENS_OWN};
use crate::module::Module;
use crate::plugin_visitors::gate;

pub use auth::{Caller, Credential};
pub(crate) use auth::{token_caller, token_stands_for};

/// The module's name (reserved) and the provider of its permissions and schema.
pub const API_MODULE: &str = "api";
/// Where the API is mounted (reserved: no alias or redirect may take it).
pub const API_PREFIX: &str = corlith_api::PREFIX;

/// Check `[api]` before anything starts: the CORS origins must be origins (never `*`).
pub fn plan(settings: &Settings) -> Result<CorsPolicy> {
    CorsPolicy::new(&settings.api.cors_origins)
        .map_err(|error| Error::config(error.message.to_string()))
}

/// Declares the token permissions and applies the schema; its routes are mounted by the
/// application builder ([`mount`]), outside the page layers.
#[derive(Debug, Clone, Copy, Default)]
pub struct ApiModule;

impl Module for ApiModule {
    fn name(&self) -> &'static str {
        API_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM]
    }

    fn migrations(&self) -> &'static [corlith_db::schema::Migration] {
        crate::governance::api_tokens::SCHEMA
    }

    fn permissions(&self) -> Vec<Permission> {
        permissions()
    }
}

/// The module's permissions.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(
            API_MODULE,
            API_TOKENS_OWN,
            msg!("kernel-api-permission-own"),
        )
        .description(msg!("kernel-api-permission-own-description")),
        Permission::new(
            API_MODULE,
            API_TOKENS_ADMINISTER,
            msg!("kernel-api-permission-administer"),
        )
        .description(msg!("kernel-api-permission-administer-description"))
        .restricted(),
        Permission::new(
            API_MODULE,
            AGENTS_ADMINISTER,
            msg!("kernel-agents-permission"),
        )
        .description(msg!("kernel-agents-permission-description"))
        .restricted(),
    ]
}

/// What every API request shares.
#[derive(Clone)]
pub(crate) struct ApiState {
    pub ctx: AppContext,
    inner: Arc<Inner>,
}

struct Inner {
    settings: ApiSettings,
    cors: CorsPolicy,
    clients: Buckets<ClientKey>,
    credentials: Buckets<String>,
    key: OnceCell<TokenKey>,
    csrf: CsrfConfig,
}

impl std::fmt::Debug for ApiState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiState").finish_non_exhaustive()
    }
}

impl ApiState {
    /// The site's token digest key (read once per process).
    pub(crate) async fn key(&self) -> Result<&TokenKey> {
        self.inner
            .key
            .get_or_try_init(|| crate::governance::api_tokens::token_key(&self.ctx))
            .await
    }

    pub(crate) fn settings(&self) -> &ApiSettings {
        &self.inner.settings
    }

    pub(crate) fn csrf(&self) -> &CsrfConfig {
        &self.inner.csrf
    }
}

/// An error as a response: the envelope, its status, and `Retry-After` / `WWW-Authenticate`
/// where they apply.
pub(crate) fn error_response(error: &ApiError) -> Response {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = (status, axum::Json(error.envelope())).into_response();
    if let Some(secs) = error.retry_after
        && let Ok(value) = HeaderValue::from_str(&secs.to_string())
    {
        response.headers_mut().insert(RETRY_AFTER, value);
    }
    if error.code == Code::Unauthenticated {
        response.headers_mut().insert(
            WWW_AUTHENTICATE,
            HeaderValue::from_static("Bearer realm=\"corlith\""),
        );
    }
    response
}

/// The framework error `error` as a response (5xx detail logged, never sent).
pub(crate) fn framework_error(error: Error) -> ApiError {
    if error.status() >= 500 {
        tracing::error!(%error, "API request failed");
    }
    ApiError::from(error)
}

fn method_filter(method: operations::Method) -> MethodFilter {
    match method {
        operations::Method::Get => MethodFilter::GET,
        operations::Method::Post => MethodFilter::POST,
        operations::Method::Put => MethodFilter::PUT,
        operations::Method::Patch => MethodFilter::PATCH,
        operations::Method::Delete => MethodFilter::DELETE,
    }
}

async fn route_not_found() -> Response {
    error_response(&ApiError::new(Code::RouteNotFound))
}

/// The routes of the operation table (and nothing else: every other path or method under
/// `/api` is `route_not_found`).
pub(crate) fn routes() -> Router<ApiState> {
    let mut paths: Vec<(&'static str, MethodRouter<ApiState>)> = Vec::new();
    for operation in OPERATIONS {
        let op: &'static Operation = operation;
        let handler = move |State(state): State<ApiState>, request: Request| async move {
            handlers::dispatch(state, op, request).await
        };
        match paths.iter_mut().find(|(path, _)| *path == op.path) {
            Some((_, router)) => {
                let existing = std::mem::take(router);
                *router = existing.on(method_filter(op.method), handler);
            }
            None => paths.push((op.path, on(method_filter(op.method), handler))),
        }
    }
    let mut router = Router::new();
    for (path, methods) in paths {
        router = router.route(path, methods.fallback(route_not_found));
    }
    // The tools' fronts ([`tools`]), behind the same gate.
    let tool = format!("{}/{{name}}", corlith_tools::openapi::TOOLS_PATH);
    router
        .route(
            corlith_tools::openapi::TOOLS_PATH,
            get(tools::list).fallback(route_not_found),
        )
        .route(&tool, post(tools::call).fallback(route_not_found))
        .route(
            corlith_tools::openapi::AGENT_PATH,
            post(tools::agent).fallback(route_not_found),
        )
        .route(API_PREFIX, any(route_not_found))
        .route(&format!("{API_PREFIX}/{{*rest}}"), any(route_not_found))
}

/// The API's router with its own stack, ready to merge beside the site's routes: the
/// security headers and body limit, the access log, the session layer with its token cookie
/// (for cookie access), the per-request principal cache and the API's own gate ([`gate`]).
pub(crate) fn mount<Store>(
    ctx: &AppContext,
    cors: CorsPolicy,
    sessions: SessionManagerLayer<Store>,
    security: SecurityConfig,
    base_url: BaseUrl,
) -> Router
where
    Store: SessionStore + Clone,
{
    let csrf = CsrfConfig { base_url };
    let state = ApiState {
        ctx: ctx.clone(),
        inner: Arc::new(Inner {
            settings: ctx.settings.api.clone(),
            cors,
            clients: Buckets::per_minute(ctx.settings.api.client_requests_per_minute),
            credentials: Buckets::per_minute(ctx.settings.api.requests_per_minute),
            key: OnceCell::new(),
            csrf: csrf.clone(),
        }),
    };
    let router = routes()
        .layer(axum::middleware::from_fn_with_state(state.clone(), gate))
        .layer(axum::middleware::from_fn_with_state(
            ctx.clone(),
            crate::client::watch_proxy,
        ))
        .with_state(state)
        .layer(axum::middleware::from_fn(crate::principal::cache_layer));
    let router = corlith_http::csrf::with_sessions(router, sessions, Arc::new(csrf))
        .layer(corlith_http::access_log::layer());
    corlith_http::security::apply(router, security)
}

/// Steps 1–5 of the module documentation, then the operation, then the response headers.
async fn gate(State(state): State<ApiState>, mut request: Request, next: Next) -> Response {
    if !state.settings().enabled {
        return error_response(&ApiError::new(Code::ApiDisabled));
    }
    let origin = request
        .headers()
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let allowed_origin = origin
        .as_deref()
        .and_then(|origin| state.inner.cors.allow(origin));
    if request.method() == Method::OPTIONS {
        return preflight(allowed_origin.as_deref());
    }
    let settings = match state.ctx.languages.settings().await {
        Ok(settings) => settings,
        Err(error) => {
            tracing::warn!(%error, "could not read the languages; the API answers in the site defaults");
            crate::language::LanguageSettings::default()
        }
    };
    let resolved = request
        .extensions()
        .get::<crate::language::RequestLanguage>()
        .cloned()
        .unwrap_or_else(|| crate::language::RequestLanguage::default_of(&settings));
    let (decided, refused) =
        language::decide(&settings, request.uri(), request.headers(), &resolved);
    if let Some(error) = refused {
        let mut response =
            crate::language::interface::within(&state.ctx, decided.language.clone(), async {
                error_response(&error)
            })
            .await;
        finish(&mut response, allowed_origin.as_deref(), Some(&decided));
        return response;
    }
    request.extensions_mut().insert(decided.language.document());
    request.extensions_mut().insert(decided.language.clone());
    let client = ClientKey::from(crate::client::request_client_ip(
        &state.ctx,
        request.extensions(),
        request.headers(),
    ));
    let mut response =
        crate::language::interface::within(&state.ctx, decided.language.clone(), async {
            match admit(&state, client, request, next).await {
                Ok(response) => response,
                Err(error) => error_response(&error),
            }
        })
        .await;
    finish(&mut response, allowed_origin.as_deref(), Some(&decided));
    response
}

/// Budgets and credentials, then the operation.
async fn admit(
    state: &ApiState,
    client: ClientKey,
    request: Request,
    next: Next,
) -> std::result::Result<Response, ApiError> {
    let now = state.ctx.clock.monotonic();
    state
        .inner
        .clients
        .admit(&client, now)
        .map_err(|wait| ApiError::rate_limited(wait.as_secs().saturating_add(1)))?;
    let (request, caller) = auth::authenticate(state, request).await?;
    if let Some(key) = caller.budget_key() {
        state
            .inner
            .credentials
            .admit(&key, now)
            .map_err(|wait| ApiError::rate_limited(wait.as_secs().saturating_add(1)))?;
    }
    // During maintenance the API is there for a signed-in session that may use the site then, and
    // for no token: a token is a program's (`crate::maintenance`).
    if let Some(maintenance) = state.ctx.maintenance.now().await
        && !(matches!(caller.credential, auth::Credential::Session)
            && caller.principal.can(crate::maintenance::SITE_MAINTENANCE))
    {
        return Err(ApiError::maintenance(u64::from(maintenance.retry_after)));
    }
    let mut request = request;
    // Every change the request makes through the gate for its own account is attributed to its
    // actor — its token and address included —, also where a service records it without being
    // handed one (a stage move: thirty-eighth review AE6).
    let actor = caller.actor(crate::governance::Source::Api);
    // An agent's pause and its calls per minute, held in the database by every server.
    if let Some(agent) = &caller.agent {
        crate::governance::agents::admit_call(&state.ctx, &actor, agent)
            .await
            .map_err(framework_error)?;
    }
    let principal = caller.principal.clone();
    // Where a plugin closed the whole site, the web API says no more than the pages do.
    match gate::admits_api(&state.ctx, &principal).await? {
        gate::Api::Open => {}
        gate::Api::Refused => return Err(ApiError::new(Code::Forbidden)),
        gate::Api::Unknown => return Err(ApiError::not_found()),
    }
    request.extensions_mut().insert(caller);
    Ok(crate::governance::acting_for_request(actor, &principal, next.run(request)).await)
}

/// The answer to a CORS preflight: allowed only for a listed origin.
fn preflight(allowed_origin: Option<&str>) -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    if let Some(origin) = allowed_origin
        && let Ok(value) = HeaderValue::from_str(origin)
    {
        let headers = response.headers_mut();
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, value);
        headers.insert(
            ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static(cors::ALLOW_METHODS),
        );
        headers.insert(
            ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static(cors::ALLOW_HEADERS),
        );
        headers.insert(
            ACCESS_CONTROL_MAX_AGE,
            HeaderValue::from_static(cors::MAX_AGE),
        );
    }
    finish(&mut response, None, None);
    response
}

/// The headers every API response carries: no caching, what it varies by, its language (once
/// decided) and, for a listed origin, CORS.
fn finish(
    response: &mut Response<Body>,
    allowed_origin: Option<&str>,
    language: Option<&language::Decided>,
) {
    let headers = response.headers_mut();
    if !headers.contains_key(CACHE_CONTROL) {
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    let by_header = language.is_some_and(|decided| decided.by_header);
    headers.insert(
        VARY,
        HeaderValue::from_static(if by_header {
            "Authorization, Cookie, Origin, Accept-Language"
        } else {
            "Authorization, Cookie, Origin"
        }),
    );
    // The request's language, unless the operation named the languages of what it shows
    // (`handlers::served_in`: an item shown in a fallback or as written). A configured code
    // (checked when the languages were saved), so always a header value.
    if let Some(decided) = language
        && !headers.contains_key(CONTENT_LANGUAGE)
        && let Ok(value) = HeaderValue::from_str(&decided.language.code)
    {
        headers.insert(CONTENT_LANGUAGE, value);
    }
    if let Some(origin) = allowed_origin
        && let Ok(value) = HeaderValue::from_str(origin)
    {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, value);
        headers.insert(
            ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static(cors::EXPOSE_HEADERS),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cors_plan_refuses_stars_and_paths() {
        let mut settings = Settings::default();
        assert!(plan(&settings).is_ok());
        settings.api.cors_origins = vec!["*".into()];
        assert!(plan(&settings).is_err());
        settings.api.cors_origins = vec!["https://app.example.org/x".into()];
        assert!(plan(&settings).is_err());
        settings.api.cors_origins = vec!["https://app.example.org".into()];
        assert!(plan(&settings).is_ok_and(|policy| policy.is_enabled()));
    }

    #[test]
    fn the_token_permissions_are_declared_and_administration_is_restricted() {
        let declared = permissions();
        assert!(declared.iter().all(|p| p.provider == API_MODULE));
        assert!(
            declared
                .iter()
                .any(|p| p.id == API_TOKENS_ADMINISTER && p.restricted)
        );
        assert!(
            declared
                .iter()
                .any(|p| p.id == API_TOKENS_OWN && !p.restricted)
        );
    }
}
