//! HTTP test harness (feature `testing`): request builders, a cookie-carrying client that
//! drives an axum `Router` with `tower::ServiceExt::oneshot`, and Inertia assertions.
//!
//! ```ignore
//! let mut client = TestClient::new(app);
//! let page = client.get("/").await.page();          // HTML visit, reads `data-page`
//! let response = client.post_form("/login", &[("name", "a")]).await; // XSRF handled
//! assert_inertia_component(&client.inertia_get("/").await, "Home");
//! ```
//!
//! This is test support code: it panics with a descriptive message on malformed input.

use std::collections::BTreeMap;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::header::{ACCEPT, CONTENT_TYPE, COOKIE, LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode, request};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;
use tower_sessions::cookie::Cookie;
use tower_sessions::cookie::time::OffsetDateTime;

use crate::headers::{X_INERTIA, X_INERTIA_VERSION, X_XSRF_TOKEN, XSRF_COOKIE};
use crate::inertia::Page;

const PAGE_SCRIPT_OPEN: &str = r#"<script data-page="app" type="application/json">"#;

/// A request builder for `method path`.
pub fn request(method: Method, path: &str) -> request::Builder {
    Request::builder().method(method).uri(path)
}

/// A plain browser `GET`.
pub fn get(path: &str) -> request::Builder {
    request(Method::GET, path).header(ACCEPT, "text/html, application/xhtml+xml")
}

/// An Inertia request (`X-Inertia: true`, plus `X-Inertia-Version` when given).
pub fn inertia(method: Method, path: &str, version: Option<&str>) -> request::Builder {
    let builder = request(method, path)
        .header(X_INERTIA, "true")
        .header("x-requested-with", "XMLHttpRequest")
        .header(ACCEPT, "text/html, application/xhtml+xml");
    match version {
        Some(version) if !version.is_empty() => builder.header(X_INERTIA_VERSION, version),
        _ => builder,
    }
}

/// An Inertia `GET`.
pub fn inertia_get(path: &str, version: Option<&str>) -> request::Builder {
    inertia(Method::GET, path, version)
}

/// `application/x-www-form-urlencoded` encoding of `fields`.
pub fn form_body(fields: &[(&str, &str)]) -> String {
    fn encode(text: &str) -> String {
        text.bytes()
            .map(|byte| match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                    char::from(byte).to_string()
                }
                b' ' => "+".to_owned(),
                _ => format!("%{byte:02X}"),
            })
            .collect()
    }
    fields
        .iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// A form `POST` request with `fields`.
pub fn post_form(path: &str, fields: &[(&str, &str)]) -> Request<Body> {
    request(Method::POST, path)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(form_body(fields)))
        .expect("valid form request")
}

/// A JSON request with `method`.
pub fn json_request(method: Method, path: &str, body: &Value) -> Request<Body> {
    request(method, path)
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "application/json")
        .body(Body::from(body.to_string()))
        .expect("valid JSON request")
}

/// A fully buffered response.
#[derive(Debug, Clone)]
pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl TestResponse {
    pub async fn from_response(response: axum::response::Response) -> Self {
        let (parts, body) = response.into_parts();
        let body = body.collect().await.expect("response body").to_bytes();
        Self {
            status: parts.status,
            headers: parts.headers,
            body,
        }
    }

    pub fn text(&self) -> String {
        String::from_utf8(self.body.to_vec()).expect("UTF-8 body")
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("JSON body")
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(name)
            .map(|value| value.to_str().expect("ASCII header"))
    }

    /// All values of a (repeatable) header.
    pub fn header_all(&self, name: &str) -> Vec<&str> {
        self.headers
            .get_all(name)
            .iter()
            .map(|value| value.to_str().expect("ASCII header"))
            .collect()
    }

    pub fn location(&self) -> Option<&str> {
        self.header(LOCATION.as_str())
    }

    pub fn is_inertia(&self) -> bool {
        self.header(X_INERTIA.as_str()) == Some("true")
    }

    /// The page object, from the JSON body of an Inertia response or the `data-page`
    /// script of an HTML document.
    pub fn page(&self) -> Page {
        if self.is_inertia() {
            serde_json::from_slice(&self.body).expect("Inertia page JSON")
        } else {
            page_from_html(&self.text()).expect("HTML document with a data-page script")
        }
    }
}

/// Extract the page object from an HTML document's `data-page` script.
pub fn page_from_html(html: &str) -> Option<Page> {
    let start = html.find(PAGE_SCRIPT_OPEN)? + PAGE_SCRIPT_OPEN.len();
    let end = start + html[start..].find("</script>")?;
    serde_json::from_str(&html[start..end]).ok()
}

/// Assert `response` is an Inertia page (JSON or HTML) for `component`; returns it.
pub fn assert_inertia_component(response: &TestResponse, component: &str) -> Page {
    let page = response.page();
    assert_eq!(
        page.component, component,
        "expected component {component}, got {} (status {})",
        page.component, response.status
    );
    page
}

/// A client keeping cookies between requests and adding `X-XSRF-TOKEN` (from the
/// `XSRF-TOKEN` cookie) to unsafe requests and `X-Inertia-Version` (from the last page
/// seen) to Inertia requests.
#[derive(Debug, Clone)]
pub struct TestClient {
    app: Router,
    cookies: BTreeMap<String, String>,
    version: Option<String>,
}

impl TestClient {
    pub fn new(app: Router) -> Self {
        Self {
            app,
            cookies: BTreeMap::new(),
            version: None,
        }
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies.get(name).map(String::as_str)
    }

    pub fn set_cookie(&mut self, name: &str, value: &str) {
        self.cookies.insert(name.to_owned(), value.to_owned());
    }

    pub fn remove_cookie(&mut self, name: &str) {
        self.cookies.remove(name);
    }

    /// The asset version sent on Inertia requests (defaults to the last page's).
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    pub fn set_version(&mut self, version: Option<&str>) {
        self.version = version.map(str::to_owned);
    }

    /// Send `request` with the jar's cookies and the XSRF header (unless already set).
    pub async fn send(&mut self, request: Request<Body>) -> TestResponse {
        self.dispatch(request, true).await
    }

    /// Send `request` with the jar's cookies but never add an XSRF header.
    pub async fn send_without_xsrf(&mut self, request: Request<Body>) -> TestResponse {
        self.dispatch(request, false).await
    }

    async fn dispatch(&mut self, mut request: Request<Body>, add_xsrf: bool) -> TestResponse {
        let headers = request.headers_mut();
        if !headers.contains_key(COOKIE) && !self.cookies.is_empty() {
            let jar = self
                .cookies
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>()
                .join("; ");
            headers.insert(COOKIE, HeaderValue::from_str(&jar).expect("cookie header"));
        }
        let unsafe_method = !matches!(
            *request.method(),
            Method::GET | Method::HEAD | Method::OPTIONS | Method::TRACE
        );
        if add_xsrf
            && unsafe_method
            && !request.headers().contains_key(X_XSRF_TOKEN)
            && let Some(token) = self.cookies.get(XSRF_COOKIE)
        {
            let value = HeaderValue::from_str(token).expect("token header");
            request.headers_mut().insert(X_XSRF_TOKEN, value);
        }
        let response = self
            .app
            .clone()
            .oneshot(request)
            .await
            .expect("router is infallible");
        let response = TestResponse::from_response(response).await;
        self.store_cookies(&response);
        // The assets' part of the page's version only: a test client moves between pages
        // shown with different catalogues (the admin's, the public site's, another language's)
        // without the full page load a browser makes; the catalogue part is tested on its own.
        let assets = |version: String| {
            version
                .split(crate::inertia::CATALOGUE_VERSION_SEPARATOR)
                .next()
                .unwrap_or_default()
                .to_owned()
        };
        if response.is_inertia()
            && let Ok(page) = serde_json::from_slice::<Page>(&response.body)
        {
            self.version = Some(assets(page.version));
        } else if let Some(page) = response
            .header(CONTENT_TYPE.as_str())
            .filter(|ct| ct.starts_with("text/html"))
            .and_then(|_| page_from_html(&response.text()))
        {
            self.version = Some(assets(page.version));
        }
        response
    }

    fn store_cookies(&mut self, response: &TestResponse) {
        let now = OffsetDateTime::now_utc();
        for value in response.header_all(SET_COOKIE.as_str()) {
            let cookie = Cookie::parse(value.to_owned()).expect("valid Set-Cookie");
            let expired = cookie
                .max_age()
                .is_some_and(|age| age.is_zero() || age.is_negative())
                || cookie.expires_datetime().is_some_and(|at| at <= now);
            if expired {
                self.cookies.remove(cookie.name());
            } else {
                self.cookies
                    .insert(cookie.name().to_owned(), cookie.value().to_owned());
            }
        }
    }

    pub async fn get(&mut self, path: &str) -> TestResponse {
        self.send(get(path).body(Body::empty()).expect("request"))
            .await
    }

    pub async fn inertia_get(&mut self, path: &str) -> TestResponse {
        let request = inertia_get(path, self.version.as_deref())
            .body(Body::empty())
            .expect("request");
        self.send(request).await
    }

    /// An Inertia request with a JSON body (how the client submits forms).
    pub async fn inertia_json(&mut self, method: Method, path: &str, body: &Value) -> TestResponse {
        let request = inertia(method, path, self.version.as_deref())
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("request");
        self.send(request).await
    }

    pub async fn post_form(&mut self, path: &str, fields: &[(&str, &str)]) -> TestResponse {
        self.send(post_form(path, fields)).await
    }

    pub async fn post_json(&mut self, path: &str, body: &Value) -> TestResponse {
        self.send(json_request(Method::POST, path, body)).await
    }

    /// Follow a redirect with a `GET` (as an Inertia request when `inertia`).
    pub async fn follow(&mut self, response: &TestResponse, inertia: bool) -> TestResponse {
        let location = response.location().expect("redirect has a Location");
        if inertia {
            self.inertia_get(location).await
        } else {
            self.get(location).await
        }
    }
}
