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
//! * **When in doubt, it is on** (sixty-eighth review BI3): an entry that is there and cannot be
//!   read (a newer version's, or a damaged one) is maintenance a person turned on ([`read`]),
//!   and a process that has read nothing yet and gets no answer turns visitors away as well. An
//!   administrator still signs in, and `corlith maintenance off` removes an entry it cannot read.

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
use corlith_core::{Identifier, Result, Text, msg};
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
    /// Since when, RFC 3339 (UTC); none when that is not known ([`Self::unknown`]).
    pub since: Option<String>,
    /// What `Retry-After` says, in seconds.
    pub retry_after: u32,
    /// The deploy that turned it on ([`crate::deploy`]), which turns off no other maintenance
    /// than its own; none when a person did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy: Option<String>,
}

impl Maintenance {
    /// What is taken to be on when the state cannot be read: nobody knows since when, nor who
    /// turned it on, so no deploy takes it for its own.
    pub(crate) fn unknown() -> Self {
        Self {
            since: None,
            retry_after: DEFAULT_RETRY_AFTER,
            deploy: None,
        }
    }
}

/// The state in the stored entry `value`: an entry that is there and says something this code
/// does not understand is on ([`Maintenance::unknown`]).
pub(crate) fn read(value: serde_json::Value) -> Maintenance {
    serde_json::from_value(value).unwrap_or_else(|error| {
        tracing::warn!(%error, "the stored maintenance state is unreadable: taken to be on");
        Maintenance::unknown()
    })
}

/// How long after a change another process may still go by the state before it.
pub fn interval(settings: &corlith_core::Settings) -> Duration {
    Duration::from_millis(settings.cache.sync_interval_ms).min(MAX_INTERVAL)
}

/// The state as stored now (`None`: off). An entry that cannot be read is on ([`read`]); an
/// error means that the database did not answer.
pub async fn stored(kv: &KvStore) -> Result<Option<Maintenance>> {
    let entry = kv.namespace(Identifier::new(NAMESPACE)?).get(KEY).await?;
    Ok(entry.map(read))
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
    /// others meanwhile go by what was known. With an interval of zero every request asks for
    /// itself, and none waits for another (sixty-eighth review BI4).
    pub async fn now(&self) -> Option<Maintenance> {
        if self.interval.is_zero() {
            return self.ask().await;
        }
        if let Some(state) = self.fresh() {
            return state;
        }
        let turn = match (self.asking.try_lock(), self.known()) {
            (Ok(turn), _) => turn,
            (Err(_), Some((_, state))) => return state,
            // Nothing is known yet: what the one that asks finds out is known to all who waited,
            // however long it took.
            (Err(_), None) => {
                let turn = self.asking.lock().await;
                if let Some((_, state)) = self.known() {
                    return state;
                }
                turn
            }
        };
        if let Some(state) = self.fresh() {
            return state;
        }
        let state = self.ask().await;
        drop(turn);
        state
    }

    /// Ask the database, and remember the answer. Without one, what was known goes on; if
    /// nothing was, the site is taken to be in maintenance (sixty-eighth review BI3).
    async fn ask(&self) -> Option<Maintenance> {
        // Read before the database is asked: what is found is at least this old.
        let at = self.clock.monotonic();
        let found = stored(&self.kv).await;
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let state = match found {
            Ok(state) => state,
            Err(error) => {
                tracing::warn!(%error, "could not read whether the site is in maintenance");
                known
                    .as_ref()
                    .map_or_else(|| Some(Maintenance::unknown()), |(_, state)| state.clone())
            }
        };
        // Of several that asked at once, the one that began last knows best.
        if known.as_ref().is_none_or(|(before, _)| *before <= at) {
            *known = Some((at, state.clone()));
        }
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
    let inertia = corlith_http::inertia::is_inertia(headers);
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
    use corlith_db::Db;

    use super::*;

    fn mode(db: &Db, interval: Duration) -> MaintenanceMode {
        MaintenanceMode::new(
            KvStore::new(db.clone()),
            Arc::new(corlith_cache::SystemClock),
            interval,
        )
    }

    /// Exploit (sixty-eighth review BI3): a process that has read nothing yet and gets no answer
    /// took the site for open. A database without the table stands for one that does not answer.
    /// What was read before goes on, on or off.
    #[corlith_db::test]
    async fn bi3_without_an_answer_it_is_on_unless_known_to_be_off(db: Db) {
        for interval in [Duration::ZERO, MAX_INTERVAL] {
            let mode = mode(&db, interval);
            stored(&mode.kv).await.expect_err("no table");
            assert_eq!(mode.now().await, Some(Maintenance::unknown()));
            // Known to be off, long enough ago to ask again.
            let mode = MaintenanceMode {
                known: Arc::new(Mutex::new(Some((Duration::ZERO, None)))),
                interval: Duration::ZERO,
                ..mode
            };
            assert_eq!(mode.now().await, None);
        }
    }

    #[test]
    fn bi3_an_entry_that_is_not_understood_is_on() {
        for value in [
            serde_json::json!({}),
            serde_json::json!({ "since": "2026-12-23T00:00:00Z", "mode": "all" }),
            serde_json::json!({ "retry_after": "soon", "deploy": "x" }),
            serde_json::json!("on"),
            serde_json::Value::Null,
        ] {
            assert_eq!(read(value.clone()), Maintenance::unknown(), "{value}");
        }
    }

    /// Whoever waits for a process's first answer goes by it, also when it took longer than the
    /// interval, instead of asking in its turn.
    #[corlith_db::test]
    async fn bi4_the_first_answer_is_for_all_who_wait(db: Db) {
        let mode = mode(&db, Duration::from_millis(1));
        let answer = Some(Maintenance {
            retry_after: 7,
            ..Maintenance::unknown()
        });
        let turn = mode.asking.lock().await;
        let mut waiting = Box::pin(mode.now());
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut waiting)
                .await
                .is_err(),
            "nothing is known yet"
        );
        *mode.known.lock().expect("lock") = Some((Duration::ZERO, answer.clone()));
        drop(turn);
        assert_eq!(waiting.await, answer);
        let known = Some((Duration::ZERO, answer));
        assert_eq!(mode.known(), known, "nobody asked once more");
    }

    /// Exploit (sixty-eighth review BI4): with an interval of zero every request waited for the
    /// one that asked. Somebody holds the turn here and never gives it back.
    #[corlith_db::test]
    async fn bi4_with_no_interval_nobody_waits_for_another(db: Db) {
        let mode = mode(&db, Duration::ZERO);
        let _turn = mode.asking.lock().await;
        for _ in 0..2 {
            tokio::time::timeout(Duration::from_secs(20), mode.now())
                .await
                .expect("no queue");
        }
    }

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
