//! Server-side rendering of the first page (the server half of Inertia v3 SSR).
//!
//! On a full (non-Inertia) visit to a route that opted in, the page object is posted as
//! JSON to a local render service (`{url}/render`, the server started by the frontend's
//! SSR bundle). It answers `{"head": ["<title>…</title>", …], "body": "<script
//! data-page=…>…</script><div data-server-rendered=\"true\" id=\"app\">…</div>"}`; the
//! rendered markup is embedded so search engines and visitors without JavaScript see the
//! page, and the browser client hydrates it.
//!
//! The render service is our own subtype, but the transport is treated as untrusted:
//!
//! * strict timeout, response size cap and `Content-Type: application/json` check;
//! * the body must have exactly the shape above; only the markup inside the root element is
//!   kept — the page data script is always the server's own escaped copy;
//! * markup containing a `<script` is refused, and head entries other than `<title>`,
//!   `<meta>` and `<link>` are dropped, so no inline script or style is ever introduced and
//!   the content security policy stays `script-src 'self'`;
//! * any failure — down, slow, error status, oversized, malformed — falls back to client
//!   rendering; a page never fails because rendering is unavailable. After
//!   `failure_threshold` consecutive failures a circuit breaker skips the service for
//!   `cooldown`, then lets one trial request through;
//! * so many renders at once and no more ([`Renders`]): a page above that is drawn in the
//!   browser without waiting, error pages first.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::http::header::CONTENT_TYPE;
use corlith_core::settings::SsrSettings;
use corlith_core::{Error, Result};
use serde::Deserialize;

use super::{Page, PageCatalogue};

/// Markup to embed for a server-rendered page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsrOutput {
    /// Elements for `<head>` (already filtered to `<title>`, `<meta>` and `<link>`).
    pub head: Vec<String>,
    /// The rendered markup inside the root element.
    pub html: String,
}

/// Renders a page on the server. Implementations must be fast to fail: the caller falls
/// back to client rendering on any error.
#[async_trait]
pub trait SsrRenderer: Send + Sync {
    /// Render `page`, shown with `catalogue` (sent to the render service beside the page as
    /// `catalogue` and `catalogueHash`).
    async fn render(&self, page: &Page, catalogue: Option<&PageCatalogue>) -> Result<SsrOutput>;
}

/// How many pages are rendered at once. The render service draws one after the other, some
/// fifteen milliseconds each, so the last of them still has most of its time left.
const MOST_RENDERS: usize = 16;
/// An error page is rendered only while fewer than this are under way: any address that does not
/// exist asks for one, so they are the first to go without (sixty-ninth review BJ7).
const MOST_BEFORE_ERRORS: usize = 4;

/// The renders under way in this process.
#[derive(Debug, Default)]
pub(crate) struct Renders(AtomicUsize);

/// A place among [`Renders`], free again when dropped, also when the visitor went away.
#[derive(Debug)]
pub(crate) struct Place<'a>(&'a AtomicUsize);

impl Renders {
    /// A place for a page, or `None`, at once, when it is to be drawn in the browser.
    pub fn place(&self, error_page: bool) -> Option<Place<'_>> {
        let most = if error_page {
            MOST_BEFORE_ERRORS
        } else {
            MOST_RENDERS
        };
        let before = self.0.fetch_add(1, Ordering::Relaxed);
        // Given back at once when it is one too many.
        let place = Place(&self.0);
        (before < most).then_some(place)
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The root element the client hydrates, as the v3 render service writes it.
const ROOT_OPEN: &str = "<div data-server-rendered=\"true\" id=\"app\">";
const ROOT_CLOSE: &str = "</div>";
const SCRIPT_OPEN: &str = "<script data-page=\"app\" type=\"application/json\">";
const SCRIPT_CLOSE: &str = "</script>";

#[derive(Deserialize)]
struct WireOutput {
    head: Vec<String>,
    body: String,
}

/// Validate and reduce a render service answer to what may be embedded.
pub(crate) fn accept(bytes: &[u8]) -> std::result::Result<SsrOutput, String> {
    let wire: WireOutput =
        serde_json::from_slice(bytes).map_err(|error| format!("not the expected JSON: {error}"))?;
    let after_script = wire
        .body
        .strip_prefix(SCRIPT_OPEN)
        .and_then(|rest| rest.split_once(SCRIPT_CLOSE))
        .map(|(_, rest)| rest)
        .ok_or("the body does not start with the page data script")?;
    let html = after_script
        .strip_prefix(ROOT_OPEN)
        .and_then(|rest| rest.strip_suffix(ROOT_CLOSE))
        .ok_or("the body does not end with the server-rendered root element")?;
    if contains_ignore_case(html, "<script") {
        return Err("the rendered markup contains a script element".to_owned());
    }
    let head = wire
        .head
        .iter()
        .filter_map(|element| {
            let kept = head_element(element);
            if kept.is_none() {
                tracing::debug!("dropped a server-rendered head element outside the allow-list");
            }
            kept
        })
        .collect();
    Ok(SsrOutput {
        head,
        html: html.to_owned(),
    })
}

/// Attributes kept on each allowed head element (anything else drops the element).
const TITLE_ATTRIBUTES: &[&str] = &["data-inertia", "inertia"];
const META_ATTRIBUTES: &[&str] = &[
    "name",
    "content",
    "property",
    "charset",
    "data-inertia",
    "inertia",
];
const LINK_ATTRIBUTES: &[&str] = &[
    "rel",
    "href",
    "hreflang",
    "type",
    "sizes",
    "media",
    "title",
    "data-inertia",
    "inertia",
];
/// `rel` values a head `<link>` may have.
const LINK_RELS: &[&str] = &["canonical", "alternate", "icon", "apple-touch-icon"];

/// One head element, rebuilt from an allow-list (second review L8: the filter was a
/// prefix denylist that let `<meta http-equiv=refresh>` through): `<title>` with plain
/// text, `<meta>` with descriptive attributes (no `http-equiv`), `<link>` with an allowed
/// `rel` and no script URL. Anything else — another element, another attribute, a second
/// element, markup inside the title — drops the element. The kept element is re-serialized
/// from the parsed parts, so nothing the service wrote is passed through verbatim.
pub(crate) fn head_element(element: &str) -> Option<String> {
    let element = element.trim();
    let rest = element.strip_prefix('<')?;
    let name_end = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let tag = rest[..name_end].to_ascii_lowercase();
    let after_name = &rest[name_end..];
    match tag.as_str() {
        "title" => {
            let (attributes, inner) = after_name.split_once('>')?;
            let lower = inner.to_ascii_lowercase();
            let text = inner.get(..lower.strip_suffix("</title>")?.len())?;
            if text.contains(['<', '>']) {
                return None;
            }
            let attributes = parse_attributes(attributes, TITLE_ATTRIBUTES)?;
            Some(format!("<title{}>{text}</title>", serialize(&attributes)))
        }
        "meta" | "link" => {
            let body = after_name.strip_suffix('>')?;
            let body = body.strip_suffix('/').unwrap_or(body);
            if body.contains(['<', '>']) {
                return None;
            }
            let allowed = if tag == "meta" {
                META_ATTRIBUTES
            } else {
                LINK_ATTRIBUTES
            };
            let attributes = parse_attributes(body, allowed)?;
            if tag == "link" {
                let rel = attributes.iter().find(|(name, _)| name == "rel")?;
                if !LINK_RELS.contains(&rel.1.to_ascii_lowercase().as_str()) {
                    return None;
                }
                let href = attributes.iter().find(|(name, _)| name == "href")?;
                let scheme = href.1.trim().to_ascii_lowercase();
                if scheme.starts_with("javascript:") || scheme.starts_with("data:") {
                    return None;
                }
            }
            Some(format!("<{tag}{}>", serialize(&attributes)))
        }
        _ => None,
    }
}

/// `name="value"` pairs (double, single or no quotes; a bare name has an empty value), all
/// in `allowed` and none repeated; `None` on anything else.
fn parse_attributes(text: &str, allowed: &[&str]) -> Option<Vec<(String, String)>> {
    let mut attributes: Vec<(String, String)> = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return Some(attributes);
        }
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        let name = rest[..end].to_ascii_lowercase();
        rest = &rest[end..];
        let value = if let Some(after) = rest.trim_start().strip_prefix('=') {
            let after = after.trim_start();
            let (value, remaining) = match after.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let close = after[1..].find(quote)? + 1;
                    (&after[1..close], &after[close + 1..])
                }
                _ => {
                    let end = after
                        .find(|c: char| c.is_whitespace())
                        .unwrap_or(after.len());
                    (&after[..end], &after[end..])
                }
            };
            rest = remaining;
            value.to_owned()
        } else {
            String::new()
        };
        if !allowed.contains(&name.as_str()) || attributes.iter().any(|(seen, _)| *seen == name) {
            return None;
        }
        attributes.push((name, value));
    }
}

fn serialize(attributes: &[(String, String)]) -> String {
    attributes
        .iter()
        .map(|(name, value)| {
            let escaped = value
                .replace('"', "&quot;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            format!(" {name}=\"{escaped}\"")
        })
        .collect()
}

fn contains_ignore_case(text: &str, needle: &str) -> bool {
    text.as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

/// Consecutive-failure circuit breaker, **per page component** (second review L8: one
/// global breaker let a single heavy page switch server rendering off site-wide). Keys are
/// the page components the server itself renders, a small fixed set.
#[derive(Debug)]
struct Breaker {
    threshold: u32,
    cooldown: Duration,
    state: Mutex<HashMap<String, (u32, Option<Instant>)>>,
}

impl Breaker {
    /// Whether a request for `key` may be made now. While open nothing passes; once the
    /// cooldown has passed one trial request is let through (half-open).
    fn allow(&self, key: &str) -> bool {
        let mut states = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let state = states.entry(key.to_owned()).or_default();
        match state.1 {
            Some(until) if Instant::now() < until => false,
            Some(_) => {
                // Half-open: re-arm so concurrent requests wait for the trial's outcome.
                state.1 = Some(Instant::now() + self.cooldown);
                true
            }
            None => true,
        }
    }

    fn success(&self, key: &str) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }

    fn failure(&self, key: &str) {
        let mut states = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let state = states.entry(key.to_owned()).or_default();
        state.0 = state.0.saturating_add(1);
        if state.0 >= self.threshold {
            state.1 = Some(Instant::now() + self.cooldown);
        }
    }
}

/// [`SsrRenderer`] posting to a local render service over HTTP.
pub struct HttpSsrRenderer {
    client: reqwest::Client,
    endpoint: String,
    timeout: Duration,
    max_bytes: usize,
    breaker: Breaker,
}

impl fmt::Debug for HttpSsrRenderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpSsrRenderer")
            .field("endpoint", &self.endpoint)
            .field("timeout", &self.timeout)
            .field("max_bytes", &self.max_bytes)
            .finish_non_exhaustive()
    }
}

impl HttpSsrRenderer {
    /// A renderer for the service at `url` (its origin; `/render` is appended).
    pub fn new(url: &str, timeout: Duration, max_bytes: usize) -> Result<Self> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| Error::internal(format!("cannot build HTTP client: {error}")))?;
        Ok(Self {
            client,
            endpoint: format!("{}/render", url.trim().trim_end_matches('/')),
            timeout,
            max_bytes,
            breaker: Breaker {
                threshold: 3,
                cooldown: Duration::from_secs(30),
                state: Mutex::default(),
            },
        })
    }

    /// Skip the service for `cooldown` after `threshold` consecutive failures.
    pub fn with_circuit_breaker(mut self, threshold: u32, cooldown: Duration) -> Self {
        self.breaker.threshold = threshold.max(1);
        self.breaker.cooldown = cooldown;
        self
    }

    /// The renderer the settings describe, or `None` when SSR is disabled.
    pub fn from_settings(settings: &SsrSettings) -> Result<Option<Self>> {
        if !settings.enabled {
            return Ok(None);
        }
        let max_bytes = usize::try_from(settings.max_response_bytes).unwrap_or(usize::MAX);
        Ok(Some(
            Self::new(
                &settings.url,
                Duration::from_millis(settings.timeout_ms),
                max_bytes,
            )?
            .with_circuit_breaker(
                settings.failure_threshold,
                Duration::from_millis(settings.cooldown_ms),
            ),
        ))
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    async fn attempt(
        &self,
        page: &Page,
        catalogue: Option<&PageCatalogue>,
    ) -> std::result::Result<SsrOutput, String> {
        let mut body =
            serde_json::to_value(page).map_err(|error| format!("the page object: {error}"))?;
        if let (Some(catalogue), Some(object)) = (catalogue, body.as_object_mut()) {
            let compiled: serde_json::Value = serde_json::from_str(&catalogue.json)
                .map_err(|error| format!("the catalogue: {error}"))?;
            object.insert("catalogue".to_owned(), compiled);
            object.insert("catalogueHash".to_owned(), catalogue.hash.clone().into());
        }
        let mut response = self
            .client
            .post(&self.endpoint)
            .timeout(self.timeout)
            .json(&body)
            .send()
            .await
            .map_err(|error| describe(&error))?;
        if !response.status().is_success() {
            return Err(format!(
                "the render service answered HTTP {}",
                response.status().as_u16()
            ));
        }
        let json = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .trim_start()
                    .to_ascii_lowercase()
                    .starts_with("application/json")
            });
        if !json {
            return Err("the render service did not answer with JSON".to_owned());
        }
        if response
            .content_length()
            .is_some_and(|length| length > self.max_bytes as u64)
        {
            return Err(format!("the render exceeded {} bytes", self.max_bytes));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| describe(&error))? {
            if body.len() + chunk.len() > self.max_bytes {
                return Err(format!("the render exceeded {} bytes", self.max_bytes));
            }
            body.extend_from_slice(&chunk);
        }
        accept(&body)
    }
}

fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "the render service timed out".to_owned()
    } else if error.is_connect() {
        "could not connect to the render service".to_owned()
    } else {
        "the render request failed".to_owned()
    }
}

#[async_trait]
impl SsrRenderer for HttpSsrRenderer {
    async fn render(&self, page: &Page, catalogue: Option<&PageCatalogue>) -> Result<SsrOutput> {
        let key = page.component.as_str();
        if !self.breaker.allow(key) {
            return Err(Error::internal(
                "server-side rendering is paused after repeated failures",
            ));
        }
        // The client timeout covers the body too; this bounds anything it does not.
        let outcome = tokio::time::timeout(self.timeout, self.attempt(page, catalogue))
            .await
            .unwrap_or_else(|_| Err("the render service timed out".to_owned()));
        match outcome {
            Ok(output) => {
                self.breaker.success(key);
                Ok(output)
            }
            Err(problem) => {
                self.breaker.failure(key);
                Err(Error::internal(format!(
                    "server-side rendering failed: {problem}"
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn body(inner: &str) -> String {
        format!(
            "{SCRIPT_OPEN}{{\"component\":\"Home\"}}{SCRIPT_CLOSE}{ROOT_OPEN}{inner}{ROOT_CLOSE}"
        )
    }

    #[test]
    fn accepts_the_v3_shape_and_keeps_only_safe_head_elements() {
        let answer = json!({
            "head": [
                "<title data-inertia=\"\">Home</title>",
                " <META name=\"description\" content=\"d\">",
                "<link rel=\"canonical\" href=\"/\">",
                "<script>alert(1)</script>",
                "<style>body{}</style>",
                "<meta name=\"x\"><script>alert(1)</script>",
                "<base href=\"https://evil.example/\">"
            ],
            "body": body("<h1>Hi</h1><div>nested</div>")
        });
        let output = accept(answer.to_string().as_bytes()).expect("accepted");
        assert_eq!(output.html, "<h1>Hi</h1><div>nested</div>");
        assert_eq!(output.head.len(), 3, "{:?}", output.head);
    }

    /// Second review L8: head elements are allow-listed and rebuilt, not prefix-matched.
    #[test]
    fn l8_head_elements_outside_the_allow_list_are_dropped() {
        for refused in [
            "<meta http-equiv=\"refresh\" content=\"0;url=https://evil.example/\">",
            "<meta name=\"x\" onload=\"alert(1)\">",
            "<link rel=\"stylesheet\" href=\"/x.css\">",
            "<link rel=\"canonical\" href=\"javascript:alert(1)\">",
            "<link rel=\"icon\" href=\"data:text/html,x\">",
            "<title>a<b>b</b></title>",
            "<titlex>no</titlex>",
            "<meta name=\"a\" name=\"b\">",
            "<meta name=\"a\"><meta name=\"b\">",
            "<base href=\"/\">",
        ] {
            assert_eq!(head_element(refused), None, "{refused}");
        }
        assert_eq!(
            head_element("<TITLE data-inertia=\"\">Home &amp; away</title>").as_deref(),
            Some("<title data-inertia=\"\">Home &amp; away</title>")
        );
        assert_eq!(
            head_element("<meta name=description content='x \"y\"' />").as_deref(),
            Some("<meta name=\"description\" content=\"x &quot;y&quot;\">")
        );
    }

    /// What the render service wrote of dates and numbers (`frontend/src/lib/written.ts`) reaches
    /// the browser unchanged, or it writes them its own way and draws the page again.
    #[test]
    fn what_the_server_wrote_of_dates_comes_along_unchanged() {
        let tag = "<meta name=\"corlith-written\" content=\"{&quot;d|en|{}&quot;:{&quot;0&quot;:&quot;1 &lt;of&gt; &amp;amp; \u{202f}AM&quot;}}\">";
        assert_eq!(head_element(tag).as_deref(), Some(tag));
    }

    #[test]
    fn refuses_anything_else() {
        let cases = [
            "not json".to_owned(),
            json!({"head": [], "body": 3}).to_string(),
            json!({"head": [], "body": "<div id=\"app\">x</div>"}).to_string(),
            json!({"head": [], "body": format!("{SCRIPT_OPEN}{{}}")}).to_string(),
            json!({"head": [], "body": format!("{SCRIPT_OPEN}{{}}{SCRIPT_CLOSE}<div id=\"app\">x</div>")}).to_string(),
            json!({"head": [], "body": body("<img src=x><SCRIPT src=/x.js></SCRIPT>")}).to_string(),
        ];
        for case in cases {
            assert!(accept(case.as_bytes()).is_err(), "{case}");
        }
    }

    #[test]
    fn breaker_opens_after_threshold_and_half_opens_after_cooldown() {
        let breaker = Breaker {
            threshold: 2,
            cooldown: Duration::from_millis(30),
            state: Mutex::default(),
        };
        assert!(breaker.allow("Heavy"));
        breaker.failure("Heavy");
        assert!(breaker.allow("Heavy"), "below threshold");
        breaker.failure("Heavy");
        assert!(!breaker.allow("Heavy"), "open");
        // Second review L8: one failing page does not switch rendering off for the others.
        assert!(breaker.allow("Home"), "other pages still render");
        std::thread::sleep(Duration::from_millis(40));
        assert!(breaker.allow("Heavy"), "half-open trial");
        assert!(!breaker.allow("Heavy"), "only one trial at a time");
        breaker.success("Heavy");
        assert!(breaker.allow("Heavy"), "closed again");
    }

    #[test]
    fn settings_build_a_renderer_only_when_enabled() {
        let mut settings = SsrSettings::default();
        assert!(
            HttpSsrRenderer::from_settings(&settings)
                .expect("ok")
                .is_none()
        );
        settings.enabled = true;
        settings.url = "http://127.0.0.1:13714/".into();
        let renderer = HttpSsrRenderer::from_settings(&settings)
            .expect("ok")
            .expect("enabled");
        assert_eq!(renderer.endpoint(), "http://127.0.0.1:13714/render");
        assert_eq!(renderer.timeout, Duration::from_millis(1_500));
        assert_eq!(renderer.breaker.threshold, 3);
        assert!(format!("{renderer:?}").contains("/render"));
        let zero = HttpSsrRenderer::new("http://x", Duration::from_secs(1), 1)
            .expect("ok")
            .with_circuit_breaker(0, Duration::ZERO);
        assert_eq!(zero.breaker.threshold, 1);
    }
}
