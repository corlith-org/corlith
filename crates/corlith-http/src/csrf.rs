//! CSRF protection.
//!
//! Each session holds a random token (32 bytes, base64url). It is mirrored to the
//! JavaScript-readable `XSRF-TOKEN` cookie, which the Inertia client echoes as the
//! `X-XSRF-TOKEN` header. Unsafe methods must carry a matching header (compared in
//! constant time) and, when the browser sends `Origin`, come from the site's own origin.
//! Failures become [`HttpError::Csrf`] (403, code `csrf`), rendered by the Inertia
//! middleware like any other error.
//!
//! A token exists only with a session, and a session only once something needs one: a visitor
//! whose page holds no form that posts gets neither ([`Inertia::without_forms`]). A token is
//! issued by [`ensure`] when a page that may hold a form is rendered, for any session that is
//! being kept (signed in, a message or errors waiting), and with the refusal of an unsafe
//! request, so a retry can succeed — unless the request comes from another site ([`foreign`]).
//! An unsafe request without a session has no token to match and is refused like any other
//! mismatch.
//!
//! The token cookie follows the session cookie: set with it, for as long, and gone with it.
//! [`with_sessions`], the one way to install the session layer, sees to that; the middleware
//! only checks requests and issues tokens.
//!
//! [`Inertia::without_forms`]: crate::Inertia::without_forms

use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::header::{ORIGIN, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use corlith_core::{Error, Result};
use tower_sessions::cookie::Cookie;
use tower_sessions::cookie::time::Duration;
use tower_sessions::{SessionManagerLayer, SessionStore};

use crate::cookie::{self, CookieSpec};
use crate::error::HttpError;
use crate::headers::{SEC_FETCH_SITE, SESSION_COOKIE, X_XSRF_TOKEN, XSRF_COOKIE, is_refresh};
use crate::session::{self, CSRF_TOKEN, Session};
use crate::url::{BaseUrl, Origin};

/// Bytes of randomness in a token.
pub const TOKEN_BYTES: usize = 32;

/// Configuration of the CSRF middleware.
#[derive(Debug, Clone)]
pub struct CsrfConfig {
    /// Unsafe requests with an `Origin` header must match this origin; the cookie is
    /// `Secure` when it is https.
    pub base_url: BaseUrl,
}

/// The session's current token, if one was issued.
pub async fn token(session: &Session) -> Result<Option<String>> {
    session::get(session, CSRF_TOKEN).await
}

/// Replace the session's token (done on login) and return the new one.
pub async fn rotate(session: &Session) -> Result<String> {
    let mut bytes = [0u8; TOKEN_BYTES];
    rand::fill(&mut bytes);
    let token = URL_SAFE_NO_PAD.encode(bytes);
    session::insert(session, CSRF_TOKEN, &token).await?;
    Ok(token)
}

/// The session's token, issued now if it has none (which starts the session, if there was
/// none): for an answer whose page may post.
pub(crate) async fn ensure(session: &Session) -> Result<String> {
    match token(session).await? {
        Some(token) => Ok(token),
        None => rotate(session).await,
    }
}

/// The token the client must hold after this response: that of a session being kept, issued
/// now if it has none. `None` for a visitor without a session, for whom none is started.
async fn kept(session: &Session) -> Result<Option<String>> {
    // Reading the token loads the session, so one its cookie names but the store does not
    // know counts as none.
    if let Some(token) = token(session).await? {
        return Ok(Some(token));
    }
    if session.is_empty().await {
        return Ok(None);
    }
    rotate(session).await.map(Some)
}

/// The session of a request, handed from inside the session layer to outside it.
#[derive(Clone, Default)]
struct Held(Arc<OnceLock<Session>>);

/// `router` with the session layer `sessions` and, around it, what keeps the `XSRF-TOKEN`
/// cookie with the session cookie: every answer that sets the session cookie sets the token's
/// for the same time, whoever wrote to the session and however late (an error page, a redirect
/// to sign in, the web API); one that keeps no session removes a token cookie the browser sent.
/// An answer whose session another request ended meanwhile says nothing about either cookie
/// (forty-eighth review AO1), nor does one to a request that names a session replaced a moment
/// before, by a sign-in say (sixty-third review BD3). One with a server error saves nothing and renews neither.
pub fn with_sessions<S, Store>(
    router: Router<S>,
    sessions: SessionManagerLayer<Store>,
    config: Arc<CsrfConfig>,
) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Store: SessionStore + Clone,
{
    router
        .layer(from_fn(hand_over))
        .layer(sessions)
        .layer(from_fn_with_state(config, pair_cookies))
}

/// Just inside the session layer: a session about to be saved has a token, and
/// [`pair_cookies`] sees which session it was.
async fn hand_over(request: Request, next: Next) -> Response {
    let session = request.extensions().get::<Session>().cloned();
    if let Some(session) = &session
        && let Some(Held(held)) = request.extensions().get::<Held>()
    {
        // The cell is this request's own and is filled once.
        let _ = held.set(session.clone());
    }
    let response = next.run(request).await;
    // Only one that was written to: an untouched session is not even loaded (the web API does
    // not look at it when a request brings a token of its own).
    if let Some(session) = session
        && session.is_modified()
    {
        if let Err(error) = kept(&session).await {
            tracing::error!(%error, "could not issue a CSRF token");
        }
        if let Err(error) = session::lengthen(&session).await {
            tracing::error!(%error, "could not keep a session for the page it goes on to");
        }
    }
    response
}

/// Just outside the session layer: the token cookie follows what became of the session.
async fn pair_cookies(
    State(config): State<Arc<CsrfConfig>>,
    mut request: Request,
    next: Next,
) -> Response {
    let sent = cookie::get(request.headers(), XSRF_COOKIE).is_some();
    let held = Held::default();
    request.extensions_mut().insert(held.clone());
    let (mut response, overtaken) = session::overtaken(next.run(request)).await;
    if overtaken {
        // Another request ended or replaced the session, and its answer gives the browser what it
        // is to hold: neither set cookies in their place nor remove any.
        forget_cookies(response.headers_mut());
        return response;
    }
    let Some(session) = held.0.get() else {
        return response;
    };
    let spec = CookieSpec {
        secure: config.base_url.is_https(),
        http_only: false,
    };
    let cookie = if session.id().is_none() {
        // No session was kept: none came, the one named is gone, or it was not saved.
        sent.then(|| cookie::removal(XSRF_COOKIE, spec))
    } else if let Some(lifetime) = session_cookie_lifetime(response.headers()) {
        match token(session).await {
            Ok(token) => token.map(|token| {
                let mut cookie = cookie::build(XSRF_COOKIE, &token, spec);
                cookie.set_max_age(lifetime);
                cookie
            }),
            Err(error) => {
                tracing::error!(%error, "could not read the CSRF token");
                None
            }
        }
    } else {
        None
    };
    if let Some(cookie) = cookie {
        cookie::set(response.headers_mut(), &cookie);
    }
    response
}

/// Take what `headers` say about the session's two cookies out of them.
fn forget_cookies(headers: &mut HeaderMap) {
    let ours = |value: &HeaderValue| {
        let cookie = value
            .to_str()
            .ok()
            .and_then(|text| Cookie::parse(text).ok());
        cookie.is_some_and(|cookie| [SESSION_COOKIE, XSRF_COOKIE].contains(&cookie.name()))
    };
    let kept: Vec<HeaderValue> = headers
        .get_all(SET_COOKIE)
        .iter()
        .filter(|value| !ours(value))
        .cloned()
        .collect();
    headers.remove(SET_COOKIE);
    for value in kept {
        headers.append(SET_COOKIE, value);
    }
}

/// How long the session cookie `headers` sets lasts (`Some(None)`: until the browser closes);
/// `None` when they set none.
fn session_cookie_lifetime(headers: &HeaderMap) -> Option<Option<Duration>> {
    headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| Cookie::parse(value.to_str().ok()?).ok())
        .find(|cookie| cookie.name() == SESSION_COOKIE)
        .map(|cookie| cookie.max_age())
}

pub(crate) fn is_safe(method: &Method) -> bool {
    matches!(
        *method,
        Method::GET | Method::HEAD | Method::OPTIONS | Method::TRACE
    )
}

/// Constant-time comparison (the length is not secret).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// In a request's extensions, put there by the application itself (never read from the request):
/// what answers it holds unsafe requests to a proof of its own, carried in the form. Such a
/// request needs no `X-XSRF-TOKEN` when the browser says that it comes from this site; one the
/// browser says nothing about, or something else, passes the usual check or is refused.
///
/// It is what lets a visitor without cookies or scripts send a form.
#[derive(Debug, Clone, Copy)]
pub struct HandlerChecks;

/// Whether the browser states that a request comes from a page of this site: silence is not
/// enough.
fn from_this_site(config: &CsrfConfig, headers: &HeaderMap) -> bool {
    let site = headers.get(SEC_FETCH_SITE).map(|value| value.as_bytes());
    if headers.contains_key(ORIGIN) {
        !foreign(config, headers)
    } else {
        site == Some(b"same-origin")
    }
}

/// The CSRF middleware. Install with
/// `axum::middleware::from_fn_with_state(Arc::new(config), csrf::middleware)`.
pub async fn middleware(
    State(config): State<Arc<CsrfConfig>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(session) = request.extensions().get::<Session>().cloned() else {
        return HttpError::from(Error::internal(
            "the CSRF middleware requires the session layer",
        ))
        .into_response();
    };
    let sent = cookie::get(request.headers(), XSRF_COOKIE);

    let checked_later = request.extensions().get::<HandlerChecks>().is_some()
        && from_this_site(&config, request.headers());
    if !is_safe(request.method()) && !checked_later {
        match verify(&config, &session, request.headers()).await {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(method = %request.method(), path = request.uri().path(), "CSRF check failed");
                // The refusal carries a token, so sending the form again succeeds.
                if !foreign(&config, request.headers()) {
                    repeat(&session, sent.as_deref(), ensure(&session).await.map(Some));
                }
                return HttpError::Csrf.into_response();
            }
            Err(error) => return HttpError::from(error).into_response(),
        }
    }

    let refresh = is_refresh(request.method(), request.headers());
    let response = next.run(request).await;
    if !refresh {
        repeat(&session, sent.as_deref(), kept(&session).await);
    }
    response
}

/// Whether `headers` carry an `Origin` that is not the site's.
fn wrong_origin(config: &CsrfConfig, headers: &HeaderMap) -> bool {
    headers.get(ORIGIN).is_some_and(|value| {
        value.to_str().ok().and_then(Origin::parse).as_ref() != Some(config.base_url.origin())
    })
}

/// Whether the browser says a request comes from another site's page. Such a request arrives
/// without the visitor's cookies (they are `SameSite=Lax`), so a session started for it would
/// replace the one the visitor is signed in with (review 46 AM1).
///
/// A request that says nothing is not foreign: browsers send `Origin` with every post across
/// sites (`null` when they hide it, which is foreign), so what has neither header is an old
/// browser on the site's own page, for which a retry must work, or no browser at all, which has
/// no session to lose. This decides only whether a refusal starts a session, never whether a
/// request is refused.
fn foreign(config: &CsrfConfig, headers: &HeaderMap) -> bool {
    let site = headers.get(SEC_FETCH_SITE).map(|value| value.as_bytes());
    wrong_origin(config, headers) || matches!(site, Some(b"cross-site" | b"same-site"))
}

/// Have both cookies set again when the browser's token cookie is not `token`, the one of the
/// session being kept: writing to the session renews it.
fn repeat(session: &Session, sent: Option<&str>, token: Result<Option<String>>) {
    match token {
        Ok(Some(token)) if sent != Some(token.as_str()) => session.set_expiry(session.expiry()),
        Ok(_) => {}
        Err(error) => tracing::error!(%error, "could not issue a CSRF token"),
    }
}

/// Whether an unsafe request's headers pass the check: an `Origin` (when sent) equal to the
/// site's, and an `X-XSRF-TOKEN` equal to the session's token. The middleware's check, also
/// used by routes mounted outside it (the web API's cookie-authenticated writes).
pub async fn verify(config: &CsrfConfig, session: &Session, headers: &HeaderMap) -> Result<bool> {
    let header = headers
        .get(X_XSRF_TOKEN)
        .and_then(|value| value.to_str().ok());
    let token_ok = match (token(session).await?, header) {
        (Some(expected), Some(sent)) => constant_time_eq(expected.as_bytes(), sent.as_bytes()),
        _ => false,
    };
    Ok(token_ok && !wrong_origin(config, headers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_compares_exactly() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn only_the_browsers_own_word_makes_a_request_this_sites() {
        let config = CsrfConfig {
            base_url: BaseUrl::parse("https://example.org").expect("a base URL"),
        };
        let from = |pairs: &[(&'static str, &'static str)]| {
            let mut headers = HeaderMap::new();
            for (name, value) in pairs {
                headers.insert(*name, HeaderValue::from_static(value));
            }
            from_this_site(&config, &headers)
        };
        assert!(from(&[("origin", "https://example.org")]));
        assert!(from(&[("sec-fetch-site", "same-origin")]));
        assert!(!from(&[]), "silence is not enough");
        assert!(!from(&[("origin", "null")]));
        assert!(!from(&[("origin", "https://evil.example")]));
        assert!(!from(&[("sec-fetch-site", "same-site")]));
        assert!(!from(&[("sec-fetch-site", "none")]));
        assert!(!from(&[
            ("origin", "https://evil.example"),
            ("sec-fetch-site", "same-origin")
        ]));
        assert!(!from(&[
            ("origin", "https://example.org"),
            ("sec-fetch-site", "cross-site")
        ]));
    }

    #[test]
    fn safe_methods() {
        for method in [Method::GET, Method::HEAD, Method::OPTIONS, Method::TRACE] {
            assert!(is_safe(&method));
        }
        for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
            assert!(!is_safe(&method));
        }
    }

    #[tokio::test]
    async fn tokens_are_long_random_and_rotate() {
        let session = Session::new(
            None,
            std::sync::Arc::new(tower_sessions::MemoryStore::default()),
            None,
        );
        assert_eq!(token(&session).await.expect("read"), None);
        assert_eq!(kept(&session).await.expect("read"), None);
        assert!(session.is_empty().await, "asking starts nothing");
        let first = ensure(&session).await.expect("issue");
        assert_eq!(ensure(&session).await.expect("stable"), first);
        assert_eq!(
            kept(&session).await.expect("kept"),
            Some(first.clone()),
            "a session being kept has its token"
        );
        assert_eq!(
            URL_SAFE_NO_PAD.decode(&first).expect("b64").len(),
            TOKEN_BYTES
        );
        let second = rotate(&session).await.expect("rotate");
        assert_ne!(first, second);
        assert_eq!(token(&session).await.expect("read"), Some(second));
    }
}
