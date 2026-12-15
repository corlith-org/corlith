//! CSRF protection.
//!
//! Each session holds a random token (32 bytes, base64url). It is mirrored to the
//! JavaScript-readable `XSRF-TOKEN` cookie, which the Inertia client echoes as the
//! `X-XSRF-TOKEN` header. Unsafe methods must carry a matching header (compared in
//! constant time) and, when the browser sends `Origin`, come from the site's own origin.
//! Failures become [`HttpError::Csrf`] (403, code `csrf`), rendered by the Inertia
//! middleware like any other error.
//!
//! Requires the session layer outside it.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::ORIGIN;
use axum::http::{HeaderMap, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use corlith_core::{Error, Result};

use crate::cookie::{self, CookieSpec};
use crate::error::HttpError;
use crate::headers::{X_XSRF_TOKEN, XSRF_COOKIE};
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

async fn ensure(session: &Session) -> Result<String> {
    match token(session).await? {
        Some(token) => Ok(token),
        None => rotate(session).await,
    }
}

fn is_safe(method: &Method) -> bool {
    matches!(
        *method,
        Method::GET | Method::HEAD | Method::OPTIONS | Method::TRACE
    )
}

/// Constant-time comparison (the length is not secret).
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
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
    let sent_cookie = cookie::get(request.headers(), XSRF_COOKIE);

    if !is_safe(request.method()) {
        match verify(&config, &session, request.headers()).await {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(method = %request.method(), path = request.uri().path(), "CSRF check failed");
                return finish(
                    &config,
                    &session,
                    sent_cookie,
                    HttpError::Csrf.into_response(),
                )
                .await;
            }
            Err(error) => return HttpError::from(error).into_response(),
        }
    }

    let response = next.run(request).await;
    finish(&config, &session, sent_cookie, response).await
}

/// Whether an unsafe request's headers pass the check: an `Origin` (when sent) equal to the
/// site's, and an `X-XSRF-TOKEN` equal to the session's token. The middleware's check, also
/// used by routes mounted outside it (the web API's cookie-authenticated writes).
pub async fn verify(config: &CsrfConfig, session: &Session, headers: &HeaderMap) -> Result<bool> {
    let origin_ok = match headers.get(ORIGIN) {
        None => true,
        Some(value) => value
            .to_str()
            .ok()
            .and_then(Origin::parse)
            .is_some_and(|origin| &origin == config.base_url.origin()),
    };
    let header = headers
        .get(X_XSRF_TOKEN)
        .and_then(|value| value.to_str().ok());
    let token_ok = match (token(session).await?, header) {
        (Some(expected), Some(sent)) => constant_time_eq(expected.as_bytes(), sent.as_bytes()),
        _ => false,
    };
    Ok(origin_ok && token_ok)
}

/// Make sure the session has a token and the client's cookie mirrors it.
async fn finish(
    config: &CsrfConfig,
    session: &Session,
    sent_cookie: Option<String>,
    mut response: Response,
) -> Response {
    match ensure(session).await {
        Ok(token) if sent_cookie.as_deref() != Some(token.as_str()) => {
            let spec = CookieSpec {
                secure: config.base_url.is_https(),
                http_only: false,
            };
            cookie::set(
                response.headers_mut(),
                &cookie::build(XSRF_COOKIE, &token, spec),
            );
        }
        Ok(_) => {}
        Err(error) => tracing::error!(%error, "could not issue a CSRF token"),
    }
    response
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
        let first = ensure(&session).await.expect("issue");
        assert_eq!(ensure(&session).await.expect("stable"), first);
        assert_eq!(
            URL_SAFE_NO_PAD.decode(&first).expect("b64").len(),
            TOKEN_BYTES
        );
        let second = rotate(&session).await.expect("rotate");
        assert_ne!(first, second);
        assert_eq!(token(&session).await.expect("read"), Some(second));
    }
}
