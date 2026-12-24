//! **Maintenance mode** (ARCHITECTURE "Maintenance and deploys"): while it is on, the site
//! answers `503 Service Unavailable` with `Retry-After` to everyone but the signed-in accounts
//! that hold [`SITE_MAINTENANCE`].
//!
//! * **What answers 503**: every page, form and upload of the site and the administration, the
//!   web API and the agent interface (an API token always: a token is a program's, and the
//!   programs are what maintenance keeps out), plugins' webhooks, and the pages messages link to
//!   (unsubscribing, confirming a sender).
//! * **What goes on working**: signing in and out with its second step ([`stays_open`]), the
//!   whole site for a session whose account holds [`SITE_MAINTENANCE`] (administrators do),
//!   `/healthz`, and the files served outside the pages (the frontend's assets, theme files, the
//!   interface's catalogues). Background jobs go on as well.
//! * **The state** is one key/value entry ([`KEY`]), written only by the authority gate
//!   ([`crate::governance::operations`]), with its audit record in the same transaction.
//! * **Several instances**: each process asks the database again once what it knows is older than
//!   [`interval`] (`cache.sync_interval_ms`, at most [`MAX_INTERVAL`]), whatever the cache
//!   backend, so all of them follow within that time. While the database does not answer, a
//!   process keeps to what it last read.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::header::{
    ACCEPT, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, RETRY_AFTER,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use corlith_core::{Error, Identifier, Result, Text, msg};
use corlith_entity::KvStore;
use corlith_http::error::ErrorReport;
use corlith_http::html::escape;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::context::AppContext;
use crate::language::RequestLanguage;

/// Who may turn maintenance mode on and off, and use the site while it is on.
pub const SITE_MAINTENANCE: &str = "site.maintenance";

/// The key/value namespace of the kernel's own state.
pub(crate) const NAMESPACE: &str = crate::module::KERNEL_PROVIDER;
/// The entry that is there while maintenance is on.
pub const KEY: &str = "maintenance";

/// `Retry-After` when none is given, in seconds.
pub const DEFAULT_RETRY_AFTER: u32 = 300;
/// The longest `Retry-After` taken: a day.
pub const MAX_RETRY_AFTER: u32 = 24 * 60 * 60;

/// The longest a process goes on with what it knows ([`interval`]).
pub const MAX_INTERVAL: Duration = Duration::from_secs(1);

/// The state while maintenance is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Maintenance {
    /// Since when, RFC 3339 (UTC).
    pub since: String,
    /// What `Retry-After` says, in seconds.
    pub retry_after: u32,
    /// The deploy that turned it on ([`crate::deploy`]), which turns off no other maintenance
    /// than its own; none when a person did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy: Option<String>,
}

/// How long after a change another process may still go by the state before it.
pub fn interval(settings: &corlith_core::Settings) -> Duration {
    Duration::from_millis(settings.cache.sync_interval_ms).min(MAX_INTERVAL)
}

/// The state as stored now (`None`: off).
pub async fn stored(kv: &KvStore) -> Result<Option<Maintenance>> {
    match kv.namespace(Identifier::new(NAMESPACE)?).get(KEY).await? {
        None => Ok(None),
        Some(value) => serde_json::from_value(value).map(Some).map_err(|error| {
            Error::storage(format!(
                "the stored maintenance state is unreadable: {error}"
            ))
        }),
    }
}

/// What this process last read, and when.
type Known = Option<(Duration, Option<Maintenance>)>;

/// The state as this process follows it.
#[derive(Debug, Clone)]
pub struct MaintenanceMode {
    kv: KvStore,
    clock: Arc<dyn corlith_cache::Clock>,
    interval: Duration,
    known: Arc<Mutex<Known>>,
    asking: Arc<tokio::sync::Mutex<()>>,
}

impl MaintenanceMode {
    pub(crate) fn new(
        kv: KvStore,
        clock: Arc<dyn corlith_cache::Clock>,
        interval: Duration,
    ) -> Self {
        Self {
            kv,
            clock,
            interval,
            known: Arc::default(),
            asking: Arc::default(),
        }
    }

    fn known(&self) -> Known {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn fresh(&self) -> Option<Option<Maintenance>> {
        self.known()
            .filter(|(at, _)| self.clock.monotonic().saturating_sub(*at) < self.interval)
            .map(|(_, state)| state)
    }

    /// The state, at most [`interval`] old: one request at a time asks the database, and the
    /// others meanwhile go by what was known.
    pub async fn now(&self) -> Option<Maintenance> {
        if let Some(state) = self.fresh() {
            return state;
        }
        let known = self.known();
        let turn = match (self.asking.try_lock(), &known) {
            (Ok(turn), _) => turn,
            (Err(_), Some((_, state))) if !self.interval.is_zero() => return state.clone(),
            (Err(_), _) => self.asking.lock().await,
        };
        if let Some(state) = self.fresh() {
            return state;
        }
        // Read before the database is asked: what is found is at least this old.
        let at = self.clock.monotonic();
        let state = match stored(&self.kv).await {
            Ok(state) => state,
            Err(error) => {
                tracing::warn!(%error, "could not read whether the site is in maintenance");
                known.and_then(|(_, state)| state)
            }
        };
        *self.known.lock().unwrap_or_else(PoisonError::into_inner) = Some((at, state.clone()));
        drop(turn);
        state
    }

    /// Ask the database at the next question (this process has just changed the state).
    pub(crate) fn forget(&self) {
        *self.known.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Whether `path` (without its language prefix) answers everyone during maintenance: signing in,
/// its second step, with the one-time link the operator made (`corlith user sign-in-link`), and
/// signing out — how the accounts that may use the site get in.
pub fn stays_open(path: &str) -> bool {
    path == crate::mail::LOGIN_PATH
        || path.starts_with("/login/")
        || path == "/logout"
        || path == "/sign-in-link"
}

/// Inside the session: every page of the site and the administration.
pub(crate) async fn pages(State(ctx): State<AppContext>, request: Request, next: Next) -> Response {
    let Some(state) = ctx.maintenance.now().await else {
        return next.run(request).await;
    };
    if stays_open(request.uri().path()) {
        return next.run(request).await;
    }
    let (parts, body) = request.into_parts();
    // Someone who cannot be told is let in no more than anyone else.
    let admitted = crate::principal::resolve(&ctx, &parts)
        .await
        .is_ok_and(|principal| principal.can(SITE_MAINTENANCE));
    if admitted {
        return next.run(Request::from_parts(parts, body)).await;
    }
    answer(&state, &parts.headers, parts.extensions.get())
}

/// What is served outside the session and never for a signed-in account: webhooks and the pages
/// messages link to.
pub(crate) async fn outside(
    State(ctx): State<AppContext>,
    request: Request,
    next: Next,
) -> Response {
    match ctx.maintenance.now().await {
        None => next.run(request).await,
        Some(state) => answer(
            &state,
            request.headers(),
            request.extensions().get::<RequestLanguage>(),
        ),
    }
}

/// What a request gets that is not let in: `503` with `Retry-After`, never stored by a cache. A
/// visitor's browser gets a page that needs nothing else of the site; a program that asks for
/// JSON, and a visit the frontend makes, get the error in their own form.
pub(crate) fn answer(
    state: &Maintenance,
    headers: &HeaderMap,
    language: Option<&RequestLanguage>,
) -> Response {
    let message = Text::from(msg!(
        "kernel-maintenance-text",
        minutes = u64::from(state.retry_after.div_ceil(60).max(1))
    ))
    .current();
    let inertia = headers.contains_key("x-inertia");
    let json = headers
        .get(ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|accept| accept.contains("application/json"));
    let mut response = if inertia || json {
        let report = ErrorReport {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "maintenance",
            message,
            validation: None,
        };
        let mut response = report.json_response();
        response.extensions_mut().insert(report);
        response
    } else {
        page(&message, language)
    };
    let headers = response.headers_mut();
    headers.insert(RETRY_AFTER, HeaderValue::from(state.retry_after));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The page's own look: it asks the site for nothing while the site is worked on.
const STYLE: &str = "body{margin:0;min-height:100vh;display:flex;align-items:center;\
justify-content:center;font-family:system-ui,sans-serif;line-height:1.5;color:#1f2937;\
background:#f9fafb}main{max-width:32rem;padding:2rem}h1{font-size:1.5rem;margin:0 0 .75rem}\
p{margin:0 0 .75rem}a{color:#1d4ed8}\
@media (prefers-color-scheme:dark){body{color:#e5e7eb;background:#111827}a{color:#93c5fd}}";

fn page(message: &str, language: Option<&RequestLanguage>) -> Response {
    let say = |message| escape(&Text::from(message).current());
    let language = language.cloned().unwrap_or_default();
    let direction = if language.direction == crate::language::Direction::Rtl {
        "rtl"
    } else {
        "ltr"
    };
    let prefix = match language.source {
        crate::language::LanguageSource::Url if !language.prefix.is_empty() => {
            format!("/{}", language.prefix)
        }
        _ => String::new(),
    };
    let title = say(msg!("kernel-maintenance-title"));
    let body = format!(
        "<!doctype html><html lang=\"{code}\" dir=\"{direction}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"robots\" content=\"noindex\"><title>{title}</title>\
         <style>{STYLE}</style></head><body><main><h1>{title}</h1><p>{message}</p>\
         <p><a href=\"{login}\">{sign_in}</a></p></main></body></html>",
        code = escape(&language.code),
        message = escape(message),
        login = escape(&format!("{prefix}{}", crate::mail::LOGIN_PATH)),
        sign_in = say(msg!("kernel-maintenance-sign-in")),
    );
    let mut response = (StatusCode::SERVICE_UNAVAILABLE, body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    // Nothing but the page's own style sheet, named by its digest.
    let policy = format!(
        "default-src 'none'; style-src 'sha256-{}'; base-uri 'none'; form-action 'none'; \
         frame-ancestors 'none'",
        STANDARD.encode(Sha256::digest(STYLE.as_bytes()))
    );
    if let Ok(policy) = HeaderValue::from_str(&policy) {
        headers.insert(CONTENT_SECURITY_POLICY, policy);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_signing_in_and_out_stays_open() {
        for path in [
            "/login",
            "/login/two-step",
            "/login/two-step/setup",
            "/logout",
            "/sign-in-link",
        ] {
            assert!(stays_open(path), "{path}");
        }
        for path in [
            "/",
            "/loginx",
            "/admin",
            "/register",
            "/logout/x",
            "/content/1",
        ] {
            assert!(!stays_open(path), "{path}");
        }
    }
}
