//! Security headers, request ids and the request body limit.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::HeaderValue;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, REFERRER_POLICY, SET_COOKIE, STRICT_TRANSPORT_SECURITY,
    X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};

use crate::headers::X_REQUEST_ID;
use crate::url::{BaseUrl, Origin};

/// Middleware: every response of the routes it wraps — pages, redirects and errors alike —
/// carries `Cache-Control: no-store`, replacing whatever the handler set, so no cache (a
/// shared one configured to store everything included) keeps a copy or the cookie with it.
/// For the account pages (seventh review X9).
pub async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The default `Cache-Control` of every response (seventh review X9 remainder), applied
/// outermost, after the session layer has added its cookies:
///
/// * a response nobody gave a policy gets `no-store`: dynamic answers (JSON, redirects, form
///   results, errors) may depend on the session, and nothing marks them safe to keep. Pages
///   already carry `private, no-cache`, or `private, no-store` for a signed-in account (the
///   Inertia layer), the page cache stamps what it
///   stores (`private, max-age=…`) and static assets their long policy, so none of those
///   changes;
/// * a response that carries `Set-Cookie` is never stored by a shared cache whatever its
///   handler said: unless its policy is `private` or `no-store` already, it becomes
///   `no-store` (a shared cache would otherwise hand the cookie, a session, to everyone).
pub fn default_cache_control(response: &mut Response) {
    let headers = response.headers();
    let safe_for_cookies = headers
        .get_all(CACHE_CONTROL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|directive| directive.trim().to_ascii_lowercase())
        .any(|directive| directive == "private" || directive == "no-store");
    let unset = !headers.contains_key(CACHE_CONTROL);
    let cookie = headers.contains_key(SET_COOKIE);
    if unset || (cookie && !safe_for_cookies) {
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
}

/// Per-request nonce for inline scripts (only issued in Vite dev mode, for the React
/// refresh preamble). Read it from the request extensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CspNonce(String);

impl CspNonce {
    fn generate() -> Self {
        let mut bytes = [0u8; 16];
        rand::fill(&mut bytes);
        Self(STANDARD.encode(bytes))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Configuration of the security layers.
#[derive(Debug, Clone)]
pub struct SecurityConfig {
    /// HSTS is sent when this is https.
    pub base_url: BaseUrl,
    /// Vite dev server; allowed as a script/style/connect source (plus its websocket).
    pub dev_server: Option<Origin>,
    /// Largest accepted request body, in bytes.
    pub body_limit: usize,
    /// Hosts (`name` or `name:port`) whose HTTPS images pages may show besides the site's
    /// own (`text.image_hosts`): added to `img-src` as `https://<host>`.
    pub image_hosts: Vec<String>,
}

impl SecurityConfig {
    pub const DEFAULT_BODY_LIMIT: usize = 8 * 1024 * 1024;

    pub fn new(base_url: BaseUrl, dev_server_url: Option<&str>) -> Self {
        Self {
            base_url,
            dev_server: dev_server_url.and_then(Origin::parse),
            body_limit: Self::DEFAULT_BODY_LIMIT,
            image_hosts: Vec::new(),
        }
    }
}

/// The `Content-Security-Policy` value. Production allows only same-origin scripts and
/// styles; dev mode adds the Vite server, its websocket, inline styles (injected by Vite)
/// and the nonce-bearing refresh preamble.
pub fn content_security_policy(dev_server: Option<&Origin>, nonce: Option<&CspNonce>) -> String {
    content_security_policy_with_images(dev_server, nonce, &[])
}

/// [`content_security_policy`] with `https://<host>` added to `img-src` for each of
/// `image_hosts` (a host that is not a plain `name` or `name:port` is left out: nothing
/// else can reach the header).
pub fn content_security_policy_with_images(
    dev_server: Option<&Origin>,
    nonce: Option<&CspNonce>,
    image_hosts: &[String],
) -> String {
    let images: String = image_hosts
        .iter()
        .filter(|host| {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
        })
        .map(|host| format!(" https://{host}"))
        .collect();
    let Some(dev) = dev_server else {
        return format!(
            "default-src 'self'; script-src 'self'; style-src 'self'; \
             img-src 'self' data: blob:{images}; font-src 'self' data:; connect-src 'self'; \
             object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'"
        );
    };
    let ws = format!(
        "{}://{}",
        if dev.is_https() { "wss" } else { "ws" },
        dev.authority()
    );
    let nonce = nonce
        .map(|nonce| format!(" 'nonce-{}'", nonce.as_str()))
        .unwrap_or_default();
    format!(
        "default-src 'self'; script-src 'self' {dev}{nonce}; style-src 'self' 'unsafe-inline' {dev}; \
         img-src 'self' data: blob: {dev}{images}; font-src 'self' data: {dev}; connect-src 'self' {dev} {ws}; \
         object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'"
    )
}

/// In a response's extensions, put there by the application itself: a page made to stand in a
/// frame of this site's own pages (its policy says `frame-ancestors 'self'`). Every other
/// response may not be framed at all.
#[derive(Debug, Clone, Copy)]
pub struct FramedByThisSite;

async fn headers(
    State(config): State<Arc<SecurityConfig>>,
    mut request: Request,
    next: Next,
) -> Response {
    let nonce = config.dev_server.as_ref().map(|_| CspNonce::generate());
    if let Some(nonce) = &nonce {
        request.extensions_mut().insert(nonce.clone());
    }
    let mut response = next.run(request).await;
    default_cache_control(&mut response);
    let framing = match response.extensions().get::<FramedByThisSite>() {
        Some(FramedByThisSite) => HeaderValue::from_static("SAMEORIGIN"),
        None => HeaderValue::from_static("DENY"),
    };
    let headers = response.headers_mut();
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(X_FRAME_OPTIONS, framing);
    // A handler may be stricter: pages that carry a one-time token send `no-referrer`.
    if !headers.contains_key(REFERRER_POLICY) {
        headers.insert(
            REFERRER_POLICY,
            HeaderValue::from_static("strict-origin-when-cross-origin"),
        );
    }
    if !headers.contains_key(CONTENT_SECURITY_POLICY)
        && let Ok(csp) = HeaderValue::from_str(&content_security_policy_with_images(
            config.dev_server.as_ref(),
            nonce.as_ref(),
            &config.image_hosts,
        ))
    {
        headers.insert(CONTENT_SECURITY_POLICY, csp);
    }
    if config.base_url.is_https() {
        headers.insert(
            STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    response
}

/// Longest client-sent request id accepted.
pub const MAX_REQUEST_ID_LEN: usize = 128;

/// Whether a client-sent `X-Request-Id` may be kept: 1–128 ASCII letters, digits, `-`, `_`,
/// `.` or `:`. Anything else is replaced with a generated id, so a visitor cannot put
/// arbitrary text into logs or response headers through it.
pub fn is_valid_request_id(id: &[u8]) -> bool {
    (1..=MAX_REQUEST_ID_LEN).contains(&id.len())
        && id
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

/// Drop an unacceptable (or repeated) incoming `X-Request-Id`; the next layer generates one.
async fn screen_request_id(mut request: Request, next: Next) -> Response {
    let headers = request.headers();
    let keep = headers.get_all(X_REQUEST_ID).iter().count() <= 1
        && headers
            .get(X_REQUEST_ID)
            .is_none_or(|id| is_valid_request_id(id.as_bytes()));
    if !keep {
        request.headers_mut().remove(X_REQUEST_ID);
    }
    next.run(request).await
}

/// Wrap `router` with the security headers, `X-Request-Id` generation/propagation (client
/// ids are kept only when [`is_valid_request_id`]) and the request body limit. Apply it last
/// (outermost).
pub fn apply<S>(router: Router<S>, config: SecurityConfig) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    let limit = config.body_limit;
    router
        .layer(from_fn_with_state(Arc::new(config), headers))
        .layer(RequestBodyLimitLayer::new(limit))
        .layer(PropagateRequestIdLayer::new(X_REQUEST_ID))
        .layer(SetRequestIdLayer::new(X_REQUEST_ID, MakeRequestUuid))
        .layer(from_fn(screen_request_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_policy_is_self_only() {
        let csp = content_security_policy(None, None);
        assert!(csp.contains("script-src 'self';"));
        assert!(!csp.contains("unsafe-inline") && !csp.contains("nonce"));
        assert!(csp.contains("frame-ancestors 'none'"));
    }

    #[test]
    fn dev_policy_allows_the_dev_server_and_nonce() {
        let dev = Origin::parse("http://localhost:5173").expect("origin");
        let nonce = CspNonce("abc".into());
        let csp = content_security_policy(Some(&dev), Some(&nonce));
        assert!(csp.contains("script-src 'self' http://localhost:5173 'nonce-abc';"));
        assert!(csp.contains("connect-src 'self' http://localhost:5173 ws://localhost:5173;"));
        let secure = Origin::parse("https://vite.example").expect("origin");
        assert!(content_security_policy(Some(&secure), None).contains("wss://vite.example"));
    }

    #[test]
    fn image_hosts_extend_img_src_only() {
        let hosts = vec![
            "img.example.org".to_owned(),
            "cdn.example.org:8443".to_owned(),
            "bad host; script-src *".to_owned(),
        ];
        let csp = content_security_policy_with_images(None, None, &hosts);
        assert!(csp.contains(
            "img-src 'self' data: blob: https://img.example.org https://cdn.example.org:8443;"
        ));
        assert!(csp.contains("script-src 'self';"));
        assert!(!csp.contains("bad host"));
        assert_eq!(
            content_security_policy_with_images(None, None, &[]),
            content_security_policy(None, None)
        );
        let dev = Origin::parse("http://localhost:5173").expect("origin");
        assert!(
            content_security_policy_with_images(Some(&dev), None, &hosts).contains(
                "img-src 'self' data: blob: http://localhost:5173 https://img.example.org"
            )
        );
    }

    #[test]
    fn request_id_policy() {
        assert!(is_valid_request_id(b"req-123_abc.def:9"));
        assert!(is_valid_request_id(&[b'a'; MAX_REQUEST_ID_LEN]));
        for bad in [
            &b""[..],
            b"a b",
            b"a\tb",
            b"a\"b",
            b"\xc3\xa9",
            &[b'a'; MAX_REQUEST_ID_LEN + 1],
        ] {
            assert!(!is_valid_request_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn nonces_differ() {
        let a = CspNonce::generate();
        assert_ne!(a, CspNonce::generate());
        assert_eq!(STANDARD.decode(a.as_str()).expect("b64").len(), 16);
        let config = SecurityConfig::new(
            BaseUrl::parse("http://x.example").expect("valid"),
            Some("http://localhost:5173"),
        );
        assert!(config.dev_server.is_some());
        assert_eq!(config.body_limit, SecurityConfig::DEFAULT_BODY_LIMIT);
    }
}
