//! Server-side adapter for the Inertia protocol (v3).
//!
//! * [`middleware`] (install with `from_fn_with_state(Arc<InertiaConfig>, ..)`) handles the
//!   asset version check, `302 → 303` after `PUT`/`PATCH`/`DELETE`, external and fragment
//!   redirects for Inertia requests, `Vary: X-Inertia`, and renders [`HttpError`]s.
//! * The [`Inertia`] extractor renders pages: `inertia.render("Content/Index", props)`.
//! * [`SharedProps`] is implemented by the kernel to add props to every page.
//! * [`SsrRenderer`] renders full visits on the server for routes that opt in (with
//!   [`Inertia::server_rendered`] or the [`enable_ssr`] middleware on a group of routes),
//!   falling back to client rendering on any failure, and never for a signed-in account.
//!
//! [`HttpError`]: crate::HttpError

mod extract;
mod middleware;
mod props;
mod ssr;

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use axum::Json;
use axum::extract::OriginalUri;
use axum::http::header::CONTENT_TYPE;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use corlith_core::{Error, Result, ValidationErrors};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use self::extract::Inertia;
pub use self::middleware::{enable_ssr, middleware};
pub use self::props::{Merge, OnceProp, Props, SCROLL_DATA, ScrollMeta};
use self::props::{Partial, Selection, list};
pub use self::ssr::{HttpSsrRenderer, SsrOutput, SsrRenderer};

/// Give a rendered page `status` (a plugin's page answering 404, a throttled search's 429).
/// What [`Inertia::render`] answered instead of a page — a version conflict (`409` and
/// `X-Inertia-Location`: new assets or another catalogue, so the browser loads the page in
/// full) — keeps its own status: overwriting it would leave the client holding neither the
/// page nor the instruction to load it.
pub fn set_page_status(response: &mut axum::response::Response, status: axum::http::StatusCode) {
    if response.status() == axum::http::StatusCode::OK {
        *response.status_mut() = status;
    }
}

/// The version of a page with `catalogue`: the assets' version, and the hash of the whole wording
/// the catalogue is, or is part of.
pub(crate) fn page_version(assets: &str, catalogue: Option<&PageCatalogue>) -> String {
    match catalogue {
        Some(catalogue) => format!("{assets}{CATALOGUE_VERSION_SEPARATOR}{}", catalogue.whole),
        None => assets.to_owned(),
    }
}
use crate::headers::{
    X_INERTIA, X_INERTIA_ERROR_BAG, X_INERTIA_EXCEPT_ONCE_PROPS,
    X_INERTIA_INFINITE_SCROLL_MERGE_INTENT, X_INERTIA_PARTIAL_COMPONENT, X_INERTIA_PARTIAL_DATA,
    X_INERTIA_PARTIAL_EXCEPT, X_INERTIA_RESET, is_refresh,
};
use crate::html;
use crate::security::CspNonce;
use crate::session::{self, Session};
use crate::url::BaseUrl;
use crate::vite::Vite;

/// Props added to every page (current user, site name, menus, ...). Implemented by the
/// kernel; page props with the same key take precedence, except for the
/// [owned](Self::owned_keys) ones.
#[async_trait]
pub trait SharedProps: Send + Sync {
    async fn shared(&self, parts: &Parts) -> Result<Map<String, Value>>;

    /// The shared props of a page of `component` (what the adapter calls). Defaults to
    /// [`shared`](Self::shared): only an implementation whose props depend on the kind of page
    /// (the kernel's theme zones of sign-in and error pages) overrides it.
    async fn shared_for(&self, parts: &Parts, component: &str) -> Result<Map<String, Value>> {
        let _ = component;
        self.shared(parts).await
    }

    /// Props made from the page's others, once the shared ones are among them: they replace
    /// whatever the page set under their keys. Every page passes here, so what is true of all
    /// pages (the sheets of the designs a page shows) is said in one place. Only values the page
    /// has at hand are seen ([`Props::get`]), not those it computes when asked. None by default.
    fn derived(&self, component: &str, props: &Props) -> Map<String, Value> {
        let _ = (component, props);
        Map::new()
    }

    /// Whether the page is rendered for a signed-in account, and so is kept encrypted in the
    /// browser's history ([`InertiaConfig::encrypt_history`]), stored by no cache (`no-store`)
    /// and never rendered on the server: whatever it lists, its shared props say who is signed
    /// in. Asked after [`shared_for`](Self::shared_for), for every page.
    /// Nobody is by default.
    async fn signed_in(&self, parts: &Parts) -> Result<bool> {
        let _ = parts;
        Ok(false)
    }

    /// Top-level keys that belong to the shared props and the HTTP layer alone (tenth review
    /// A17: a top-level prop has exactly one owner). A page that defines one has it dropped
    /// (and logged as the bug it is), so the shared value, or the HTTP layer's own, is what
    /// every page carries. None by default.
    fn owned_keys(&self) -> &'static [&'static str] {
        &[]
    }
}

/// No shared props.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSharedProps;

#[async_trait]
impl SharedProps for NoSharedProps {
    async fn shared(&self, _parts: &Parts) -> Result<Map<String, Value>> {
        Ok(Map::new())
    }
}

/// The HTML document around the first page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootTemplate {
    pub lang: String,
    /// Initial `<title>`; the client manages it afterwards.
    pub title: String,
    /// Extra trusted markup for `<head>` (not escaped).
    pub head: String,
}

impl Default for RootTemplate {
    fn default() -> Self {
        Self {
            lang: "en".to_owned(),
            title: corlith_core::brand::NAME.to_owned(),
            head: String::new(),
        }
    }
}

/// The language of a response's HTML document, from the request's extensions (set by the
/// application's language resolution): `lang` and `dir` on the root element. Without one the
/// template's `lang` applies and `dir` is left out (left to right).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentLanguage {
    lang: String,
    rtl: bool,
}

impl DocumentLanguage {
    /// `lang` is escaped where it is written; only well-formed language tags should reach it.
    pub fn new(lang: impl Into<String>, rtl: bool) -> Self {
        Self {
            lang: lang.into(),
            rtl,
        }
    }

    pub fn lang(&self) -> &str {
        &self.lang
    }

    /// Written right to left.
    pub fn rtl(&self) -> bool {
        self.rtl
    }
}

/// The interface catalogue a page is shown with, set per request by the application (from
/// its language and whether it is an admin page). Full loads preload it
/// (`<link rel="preload" data-messages>`), and the render service is sent it with the page, so
/// the server's markup and the browser's agree.
///
/// It may be a part of the wording: most pages are not sent what only some show. The page's
/// asset version names the whole it belongs to (`<assets>~<whole>`), so an Inertia visit to a
/// page with other wording is a full page load, and one between a page with the part and a page
/// with the whole is not. A page shown with the whole says so ([`Page::whole_wording`]), and a
/// browser that has only the part fetches the rest before it draws the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageCatalogue {
    /// Where the browser fetches it: a path of this site.
    pub href: String,
    /// Its content digest (hexadecimal).
    pub hash: String,
    /// The digest of the whole catalogue of its language and scope: [`hash`](Self::hash) itself
    /// when this is the whole.
    pub whole: String,
    /// The compiled catalogue (JSON).
    pub json: Arc<str>,
}

/// The separator between the assets' version and the hash of the whole catalogue in a page's
/// version.
pub const CATALOGUE_VERSION_SEPARATOR: char = '~';

/// Stylesheets a full page load links in `<head>` after the frontend's own, chosen from the
/// page object (a site's theme: `corlith_kernel::themes`). Every address must be a path of
/// this site made only of `[A-Za-z0-9/._-]` (no `//`, no `..`): anything else is dropped,
/// so no stylesheet from elsewhere and no markup can reach the document through it.
pub trait PageStyles: Send + Sync {
    fn stylesheets(&self, page: &Page) -> Vec<String>;

    /// The icon of the browser tab, an address held to the same rule as a stylesheet's.
    fn icon(&self, _page: &Page) -> Option<String> {
        None
    }

    /// The frontend modules `page` shows that are loaded on demand (manifest keys): their
    /// styles are linked before [`stylesheets`](Self::stylesheets), so the page is styled
    /// before, and without, its scripts.
    fn modules(&self, _page: &Page) -> Vec<String> {
        Vec::new()
    }

    /// Structured data about `page` for search engines, each a JSON document. The server writes
    /// it into the head itself ([`structured_data`]): the renderer's markup may hold no script
    /// element, whatever its type.
    fn structured_data(&self, _page: &Page) -> Vec<String> {
        Vec::new()
    }
}

/// `data` as `application/ld+json` elements. What is not a JSON object or list is left out, and
/// the rest is written anew, so nothing can close the element.
fn structured_data(data: &[String]) -> String {
    data.iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|value| value.is_object() || value.is_array())
        .filter_map(|value| html::script_json(&value).ok())
        .map(|json| format!("<script type=\"application/ld+json\">{json}</script>\n"))
        .collect()
}

/// Whether `href` may be linked as a page stylesheet (see [`PageStyles`]).
pub fn is_page_style(href: &str) -> bool {
    href.starts_with('/')
        && !href.starts_with("//")
        && !href.contains("..")
        && href.len() <= 512
        && href
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
}

/// Configuration of the Inertia adapter.
pub struct InertiaConfig {
    pub base_url: BaseUrl,
    pub vite: Arc<Vite>,
    /// Vite entry point (manifest key), e.g. `src/main.tsx`.
    pub entry: String,
    pub template: RootTemplate,
    pub shared: Arc<dyn SharedProps>,
    /// Where unauthenticated visitors are sent.
    pub login_path: String,
    /// Page component rendering errors, with props `{ status, message }`.
    pub error_component: String,
    /// Set `encryptHistory` on every page rendered for a signed-in account
    /// ([`SharedProps::signed_in`]), and for anybody on those whose component's name starts with
    /// this (a page can say otherwise, [`Inertia::encrypt_history`]). Only for a site whose
    /// address is a secure context ([`BaseUrl::is_secure_context`]): elsewhere the client cannot
    /// encrypt, and does not finish showing such a page.
    pub encrypt_history: Option<&'static str>,
    /// Server-side renderer for routes that opt in; `None` renders every page in the browser.
    pub ssr: Option<Arc<dyn SsrRenderer>>,
    renders: ssr::Renders,
    /// Extra stylesheets of full page loads (see [`PageStyles`]).
    pub styles: Option<Arc<dyn PageStyles>>,
}

impl std::fmt::Debug for InertiaConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InertiaConfig")
            .field("base_url", &self.base_url)
            .field("vite", &self.vite)
            .field("entry", &self.entry)
            .field("template", &self.template)
            .field("login_path", &self.login_path)
            .field("error_component", &self.error_component)
            .field("encrypt_history", &self.encrypt_history)
            .field("ssr", &self.ssr.is_some())
            .finish_non_exhaustive()
    }
}

impl InertiaConfig {
    pub fn new(base_url: BaseUrl, vite: Arc<Vite>, entry: impl Into<String>) -> Self {
        Self {
            base_url,
            vite,
            entry: entry.into(),
            template: RootTemplate::default(),
            shared: Arc::new(NoSharedProps),
            login_path: "/login".to_owned(),
            error_component: "Error".to_owned(),
            encrypt_history: None,
            ssr: None,
            renders: ssr::Renders::default(),
            styles: None,
        }
    }

    /// Link the stylesheets `styles` chooses on every full page load.
    pub fn with_styles(mut self, styles: Arc<dyn PageStyles>) -> Self {
        self.styles = Some(styles);
        self
    }

    /// Render opted-in routes on the server with `renderer`.
    pub fn with_ssr(mut self, renderer: Arc<dyn SsrRenderer>) -> Self {
        self.ssr = Some(renderer);
        self
    }

    pub fn with_shared(mut self, shared: Arc<dyn SharedProps>) -> Self {
        self.shared = shared;
        self
    }

    pub fn with_template(mut self, template: RootTemplate) -> Self {
        self.template = template;
        self
    }

    pub fn with_login_path(mut self, path: impl Into<String>) -> Self {
        self.login_path = path.into();
        self
    }

    /// The current asset version.
    pub fn version(&self) -> &str {
        self.vite.version()
    }
}

/// The page object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub component: String,
    pub props: Map<String, Value>,
    pub url: String,
    pub version: String,
    /// The page shows wording only some pages are sent: it needs the whole catalogue, which its
    /// version names. The client library keeps this with the page in the browser's history.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_wording: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub encrypt_history: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clear_history: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preserve_fragment: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub deferred_props: BTreeMap<String, Vec<String>>,
    /// Props (dot paths) the client appends to / shallow-merges on partial reloads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merge_props: Vec<String>,
    /// Props the client prepends to on partial reloads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prepend_props: Vec<String>,
    /// Props the client merges recursively on partial reloads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deep_merge_props: Vec<String>,
    /// `<prop path>.<field>` pairs: merged items replace existing ones with the same field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub match_props_on: Vec<String>,
    /// Props evaluated once and kept by the client, by key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub once_props: BTreeMap<String, OnceProp>,
    /// Pagination state of infinite-scroll props, by key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub scroll_props: BTreeMap<String, ScrollMeta>,
    /// Top-level keys that came from the shared props (kept by instant visits).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_props: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash: Option<Value>,
}

/// Marks a response that carries a page rendered for a signed-in account
/// ([`SharedProps::signed_in`]), or one kept encrypted in the browser's history: the
/// [`middleware`] forbids every cache to store it, whatever the handler said.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PrivatePage;

/// Per-render page options set through the extractor.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PageOptions {
    pub encrypt_history: Option<bool>,
    pub clear_history: bool,
    pub preserve_fragment: bool,
    /// Render on the server (full visits only, when a renderer is configured).
    pub server_render: bool,
    /// The page holds no form that posts: no session is started for it.
    pub without_forms: bool,
}

/// Whether the request with `headers` is an Inertia visit (`X-Inertia: true`): the one way to tell.
pub fn is_inertia(headers: &HeaderMap) -> bool {
    headers
        .get(X_INERTIA)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"true"))
}

fn header<'a>(headers: &'a HeaderMap, name: &axum::http::HeaderName) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// The request's path and query as the client sees it (before any `nest` stripping).
pub(crate) fn request_path(parts: &Parts) -> String {
    let uri = parts
        .extensions
        .get::<OriginalUri>()
        .map_or(&parts.uri, |original| &original.0);
    uri.path_and_query()
        .map_or_else(|| uri.path().to_owned(), |pq| pq.as_str().to_owned())
}

/// A copy of the request head (method, URI, headers, extensions) that outlives the
/// request itself.
pub(crate) fn snapshot(parts: &Parts) -> Parts {
    let (mut copy, ()) = Request::new(()).into_parts();
    copy.method = parts.method.clone();
    copy.uri = parts.uri.clone();
    copy.version = parts.version;
    copy.headers = parts.headers.clone();
    copy.extensions = parts.extensions.clone();
    copy
}

/// `{ field: first message }`, the shape the Inertia client renders.
fn first_messages(errors: &ValidationErrors) -> Map<String, Value> {
    errors
        .iter()
        .filter_map(|(field, messages)| {
            messages
                .first()
                .map(|message| (field.to_owned(), Value::String(message.current())))
        })
        .collect()
}

/// The `errors` prop: flashed errors, nested under the error bag when one was named by
/// the failed request or by this one.
async fn errors_prop(parts: &Parts, session: Option<&Session>) -> Result<Value> {
    let flashed = match session {
        Some(session) => session::take_errors(session).await?,
        None => None,
    };
    let Some(flashed) = flashed else {
        return Ok(json!({}));
    };
    let errors = Value::Object(first_messages(&flashed.errors));
    let bag = flashed
        .bag
        .or_else(|| header(&parts.headers, &X_INERTIA_ERROR_BAG).map(str::to_owned))
        .filter(|bag| !bag.is_empty());
    Ok(match bag {
        Some(bag) => json!({ bag: errors }),
        None => errors,
    })
}

fn selection(parts: &Parts, component: &str) -> Selection {
    let headers = &parts.headers;
    let inertia = is_inertia(headers);
    let names = |name: &axum::http::HeaderName| -> std::collections::HashSet<String> {
        list(header(headers, name))
            .unwrap_or_default()
            .into_iter()
            .collect()
    };
    let partial = (inertia && header(headers, &X_INERTIA_PARTIAL_COMPONENT) == Some(component))
        .then(|| Partial {
            only: list(header(headers, &X_INERTIA_PARTIAL_DATA)),
            except: list(header(headers, &X_INERTIA_PARTIAL_EXCEPT)).unwrap_or_default(),
        });
    Selection {
        reset: if partial.is_some() {
            names(&X_INERTIA_RESET)
        } else {
            Default::default()
        },
        partial,
        except_once: if inertia {
            names(&X_INERTIA_EXCEPT_ONCE_PROPS)
        } else {
            Default::default()
        },
        prepend_scroll: header(headers, &X_INERTIA_INFINITE_SCROLL_MERGE_INTENT)
            .is_some_and(|intent| intent.trim().eq_ignore_ascii_case("prepend")),
    }
}

/// Build the page object for `component` and respond with JSON (Inertia request) or the
/// full HTML document.
pub(crate) async fn render(
    config: &InertiaConfig,
    parts: &Parts,
    component: &str,
    props: Props,
    status: StatusCode,
    options: PageOptions,
) -> Result<Response> {
    let mut props = props;
    for key in config.shared.owned_keys() {
        if props.remove(key) {
            tracing::error!(
                component,
                key,
                "a page set a shared prop it does not own; dropped"
            );
        }
    }
    let mut shared_props = props.merge_shared(config.shared.shared_for(parts, component).await?);
    for (key, value) in config.shared.derived(component, &props) {
        props = props.value(key, value);
    }
    let resolved = props.resolve(&selection(parts, component)).await?;
    let mut props = resolved.props;

    let catalogue = parts.extensions.get::<PageCatalogue>();
    let version = page_version(config.version(), catalogue);
    // An Inertia visit from a page shown with other wording (another language, the admin and the
    // public site, a changed override) loads the page in full, like new assets. (A
    // client that names no catalogue — one that predates them — is only held to the assets.)
    // Decided before anything is taken from the session: the page loaded in full shows the
    // messages and carries the order to clear the history (forty-eighth review AO3).
    if is_inertia(&parts.headers) && parts.method == axum::http::Method::GET {
        let sent = header(&parts.headers, &crate::headers::X_INERTIA_VERSION).unwrap_or("");
        if let (Some(catalogue), Some((_, sent_hash))) =
            (catalogue, sent.split_once(CATALOGUE_VERSION_SEPARATOR))
            && sent_hash != catalogue.whole
        {
            return Ok(middleware::version_conflict(config, parts, &version));
        }
    }

    // What waits in the session is for a page somebody looks at. Reading it also renews the
    // session, which a page left open must not.
    let session = parts
        .extensions
        .get::<Session>()
        .filter(|_| !is_refresh(&parts.method, &parts.headers));
    if !props.contains_key("errors") {
        props.insert("errors".to_owned(), errors_prop(parts, session).await?);
        shared_props.push("errors".to_owned());
    }
    let mut flash = None;
    let mut clear_history = options.clear_history;
    if let Some(session) = session {
        clear_history |= session::take_clear_history(session).await?;
        let old = session::take_old_input(session).await?;
        if !old.is_empty() && !props.contains_key("old") {
            props.insert("old".to_owned(), Value::Object(old));
        }
        let messages = session::take_flash(session).await?;
        if !messages.is_empty() {
            // Shown in the language of this page (a message kept its id in the session).
            let shown: Vec<Value> = messages
                .iter()
                .map(|flash| json!({ "level": flash.level, "message": flash.message.current() }))
                .collect();
            flash = Some(json!({ "messages": shown }));
        }
    }
    let signed_in = config.shared.signed_in(parts).await?;
    let encrypt_history = options.encrypt_history.unwrap_or_else(|| {
        config
            .encrypt_history
            .is_some_and(|prefix| signed_in || component.starts_with(prefix))
    });
    let private = signed_in || encrypt_history;
    shared_props.retain(|key| props.contains_key(key));
    shared_props.sort();
    let page = Page {
        component: component.to_owned(),
        props,
        url: request_path(parts),
        version,
        whole_wording: catalogue.is_some_and(|catalogue| catalogue.hash == catalogue.whole),
        encrypt_history,
        clear_history,
        preserve_fragment: options.preserve_fragment,
        deferred_props: resolved.deferred,
        merge_props: resolved.append,
        prepend_props: resolved.prepend,
        deep_merge_props: resolved.deep,
        match_props_on: resolved.match_on,
        once_props: resolved.once,
        scroll_props: resolved.scroll,
        shared_props,
        flash,
    };

    if is_inertia(&parts.headers) {
        let mut response = (status, Json(&page)).into_response();
        response
            .headers_mut()
            .insert(X_INERTIA, HeaderValue::from_static("true"));
        if private {
            response.extensions_mut().insert(PrivatePage);
        }
        return Ok(response);
    }
    let nonce = parts.extensions.get::<CspNonce>().map(CspNonce::as_str);
    let tags = config.vite.tags(&config.entry, nonce)?;
    let json = html::script_json(&page)
        .map_err(|error| Error::internal(format!("page object: {error}")))?;
    let rendered = match (&config.ssr, options.server_render) {
        // Not for an account: its name would be in the markup, which the browser draws before
        // the client can tell whether the page may still be shown (fifty-eighth review AY1).
        (Some(renderer), true) if !private => {
            let error_page = status.is_client_error() || status.is_server_error();
            match config.renders.place(error_page) {
                Some(_place) => match renderer.render(&page, catalogue).await {
                    Ok(output) => Some(output),
                    Err(error) => {
                        tracing::warn!(%error, component, "rendering in the browser instead");
                        None
                    }
                },
                None => {
                    tracing::debug!(
                        component,
                        "enough renders under way: in the browser instead"
                    );
                    None
                }
            }
        }
        _ => None,
    };
    let template = match parts.extensions.get::<DocumentLanguage>() {
        Some(language) => RootTemplate {
            lang: language.lang.clone(),
            ..config.template.clone()
        },
        None => config.template.clone(),
    };
    let rtl = parts
        .extensions
        .get::<DocumentLanguage>()
        .is_some_and(DocumentLanguage::rtl);
    let styles: String = config
        .styles
        .as_ref()
        .map(|styles| styles.stylesheets(&page))
        .unwrap_or_default()
        .into_iter()
        .filter(|href| is_page_style(href))
        .map(|href| {
            format!(
                "<link rel=\"stylesheet\" href=\"{}\" data-theme-style=\"\">\n",
                html::escape(&href)
            )
        })
        .collect();
    let icon = config
        .styles
        .as_ref()
        .and_then(|styles| styles.icon(&page))
        .filter(|href| is_page_style(href))
        .map(|href| format!("<link rel=\"icon\" href=\"{}\">\n", html::escape(&href)))
        .unwrap_or_default();
    let styles = icon + &styles;
    // The catalogue, fetched by the app before it mounts: preloaded with the document.
    let preload = catalogue
        .filter(|catalogue| is_page_style(&catalogue.href))
        .map(|catalogue| {
            format!(
                "<link rel=\"preload\" href=\"{}\" as=\"fetch\" crossorigin=\"anonymous\" data-messages=\"\">\n",
                html::escape(&catalogue.href)
            )
        })
        .unwrap_or_default();
    let mut module_styles = String::new();
    for module in config
        .styles
        .as_ref()
        .map(|styles| styles.modules(&page))
        .unwrap_or_default()
    {
        for href in config.vite.styles(&module) {
            let link = format!(
                "<link rel=\"stylesheet\" href=\"{}\">\n",
                html::escape(&href)
            );
            if !tags.contains(&link) && !module_styles.contains(&link) {
                module_styles.push_str(&link);
            }
        }
    }
    let about = config
        .styles
        .as_ref()
        .map(|styles| structured_data(&styles.structured_data(&page)))
        .unwrap_or_default();
    let tags = format!("{preload}{tags}{module_styles}{styles}{about}");
    let document = document(&template, &tags, &json, rendered.as_ref(), rtl);
    let mut response = (status, Html(document)).into_response();
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    if private {
        response.extensions_mut().insert(PrivatePage);
    }
    Ok(response)
}

/// A text of a page nothing has drawn, escaped, and the attributes of the element it stands in. In a
/// language whose catalogue does not have the text it is English, and says so: the document is
/// marked as in that language, and perhaps as written from right to left (sixty-third review BD7).
fn undrawn(message: corlith_i18n::Message) -> (String, String) {
    let messages = corlith_i18n::current();
    let other = messages
        .language_of(&message.id)
        .filter(|language| *language != messages.language())
        .map(|language| format!(" lang=\"{}\" dir=\"ltr\"", html::escape(language)))
        .unwrap_or_default();
    let text = corlith_i18n::Text::from(message).localized(&messages);
    (other, html::escape(&text).to_string())
}

/// What a browser that runs no scripts shows.
fn without_scripts() -> String {
    let (other, text) = undrawn(corlith_i18n::msg!("app-no-script"));
    format!("<noscript><p{other}>{text}</p></noscript>")
}

/// What is shown when the scripts do not come.
fn not_loaded() -> String {
    let (other, waiting) = undrawn(corlith_i18n::msg!("core-page-waiting"));
    let (_, reload) = undrawn(corlith_i18n::msg!("core-page-reload"));
    format!(
        "<p class=\"page-waiting\" data-nosnippet{other}>{waiting} <a href=\"\">{reload}</a></p>"
    )
}

fn document(
    template: &RootTemplate,
    tags: &str,
    page_json: &str,
    rendered: Option<&SsrOutput>,
    rtl: bool,
) -> String {
    let rendered_head: String = rendered
        .map(|output| {
            output
                .head
                .iter()
                .map(|element| format!("{element}\n"))
                .collect()
        })
        .unwrap_or_default();
    // A server-rendered `<title>` replaces the template's.
    let has_title = rendered.is_some_and(|output| {
        output.head.iter().any(|element| {
            element
                .trim_start()
                .get(..6)
                .is_some_and(|tag| tag.eq_ignore_ascii_case("<title"))
        })
    });
    let title = if has_title {
        String::new()
    } else {
        format!("<title>{}</title>\n", html::escape(&template.title))
    };
    let root = match rendered {
        Some(output) => format!(
            "<div data-server-rendered=\"true\" id=\"app\">{}</div>",
            output.html
        ),
        // Drawn by the scripts alone. Without scripts the page would be blank and say nothing.
        // Should they not arrive, or draw nothing, the stylesheet lets the last line be seen after
        // some seconds; without a stylesheet it is seen at once.
        None => format!(
            "{}\n<div id=\"app\"></div>\n{}",
            without_scripts(),
            not_loaded()
        ),
    };
    format!(
        concat!(
            "<!DOCTYPE html>\n",
            "<html lang=\"{lang}\"{dir}>\n<head>\n",
            "<meta charset=\"utf-8\">\n",
            "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n",
            "{title}{rendered_head}{head}{tags}</head>\n<body>\n",
            "<script data-page=\"app\" type=\"application/json\">{page}</script>\n",
            "{root}\n</body>\n</html>\n",
        ),
        lang = html::escape(&template.lang),
        dir = if rtl { " dir=\"rtl\"" } else { "" },
        title = title,
        rendered_head = rendered_head,
        head = template.head,
        tags = tags,
        page = page_json,
        root = root,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_serializes_optional_fields_only_when_set() {
        let mut page = Page {
            component: "A".into(),
            props: Map::new(),
            url: "/".into(),
            version: "v".into(),
            whole_wording: false,
            encrypt_history: false,
            clear_history: false,
            preserve_fragment: false,
            deferred_props: BTreeMap::new(),
            merge_props: Vec::new(),
            prepend_props: Vec::new(),
            deep_merge_props: Vec::new(),
            match_props_on: Vec::new(),
            once_props: BTreeMap::new(),
            scroll_props: BTreeMap::new(),
            shared_props: Vec::new(),
            flash: None,
        };
        assert_eq!(
            serde_json::to_value(&page).expect("json"),
            json!({ "component": "A", "props": {}, "url": "/", "version": "v" })
        );
        page.whole_wording = true;
        page.encrypt_history = true;
        page.clear_history = true;
        page.deferred_props
            .insert("default".into(), vec!["x".into()]);
        page.flash = Some(json!({ "messages": [] }));
        page.preserve_fragment = true;
        page.merge_props = vec!["a".into()];
        page.prepend_props = vec!["b".into()];
        page.deep_merge_props = vec!["c".into()];
        page.match_props_on = vec!["a.id".into()];
        page.once_props.insert(
            "o".into(),
            OnceProp {
                prop: "o".into(),
                expires_at: Some(5),
            },
        );
        page.scroll_props
            .insert("s".into(), ScrollMeta::new(1, None, Some(2)));
        page.shared_props = vec!["site".into()];
        let value = serde_json::to_value(&page).expect("json");
        assert_eq!(value["preserveFragment"], true);
        assert_eq!(value["mergeProps"], json!(["a"]));
        assert_eq!(value["prependProps"], json!(["b"]));
        assert_eq!(value["deepMergeProps"], json!(["c"]));
        assert_eq!(value["matchPropsOn"], json!(["a.id"]));
        assert_eq!(
            value["onceProps"],
            json!({ "o": { "prop": "o", "expiresAt": 5 } })
        );
        assert_eq!(
            value["scrollProps"]["s"],
            json!({ "pageName": "page", "previousPage": null, "nextPage": 2, "currentPage": 1, "reset": false })
        );
        assert_eq!(value["sharedProps"], json!(["site"]));
        assert_eq!(value["wholeWording"], true);
        assert_eq!(value["encryptHistory"], true);
        assert_eq!(value["clearHistory"], true);
        assert_eq!(value["deferredProps"], json!({ "default": ["x"] }));
        let back: Page = serde_json::from_value(value).expect("round trip");
        assert_eq!(back, page);
    }

    /// Whoever asks is signed in, or nobody is.
    struct Asked {
        signed_in: bool,
    }

    #[async_trait]
    impl SharedProps for Asked {
        async fn shared(&self, _parts: &Parts) -> Result<Map<String, Value>> {
            Ok(Map::new())
        }

        async fn signed_in(&self, _parts: &Parts) -> Result<bool> {
            Ok(self.signed_in)
        }
    }

    /// Fifty-fifth review AV2: a page is kept encrypted for whom it is rendered; those the
    /// configuration names, and a page that says so itself, for anybody; none by itself where
    /// the configuration names none.
    #[tokio::test]
    async fn history_is_encrypted_for_who_is_signed_in() {
        let vite = Arc::new(Vite::dev("http://localhost:5173"));
        let base = BaseUrl::parse("https://site.example").expect("an address");
        let (mut parts, ()) = Request::new(()).into_parts();
        parts
            .headers
            .insert(X_INERTIA, HeaderValue::from_static("true"));
        for (prefix, signed_in, component, asked, encrypted) in [
            (Some("Admin/"), true, "Error", None, true),
            (Some("Admin/"), false, "Error", None, false),
            (Some("Admin/"), false, "Admin/Plugins/Page", None, true),
            (Some("Admin/"), true, "Error", Some(false), false),
            (None, true, "Admin/Plugins/Page", None, false),
            (None, false, "Error", Some(true), true),
        ] {
            let mut config = InertiaConfig::new(base.clone(), Arc::clone(&vite), "src/main.tsx");
            config.encrypt_history = prefix;
            config.shared = Arc::new(Asked { signed_in });
            let options = PageOptions {
                encrypt_history: asked,
                ..PageOptions::default()
            };
            let status = StatusCode::OK;
            let response = render(&config, &parts, component, Props::new(), status, options)
                .await
                .expect("a page");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("a body");
            let page: Page = serde_json::from_slice(&body).expect("a page object");
            assert_eq!(
                page.encrypt_history, encrypted,
                "{component}, signed in: {signed_in}, named: {prefix:?}, asked: {asked:?}"
            );
        }
    }

    #[test]
    fn only_plain_same_site_paths_are_page_stylesheets() {
        assert!(is_page_style(
            "/theme-assets/harbour/0123abcd/css/theme.css"
        ));
        for bad in [
            "https://evil.example/x.css",
            "//evil.example/x.css",
            "/a/../b.css",
            "/x.css\"><script>",
            "/x.css?a=b",
            "javascript:alert(1)",
            "x.css",
            "",
        ] {
            assert!(!is_page_style(bad), "{bad}");
        }
    }

    #[test]
    fn structured_data_is_json_that_cannot_leave_its_element() {
        let given = [
            r#"{"name":"</script><script>alert(1)</script>"}"#,
            "</script><script>alert(1)</script>",
            "\"text\"",
            r#"[{"a":1}]"#,
        ]
        .map(str::to_owned);
        assert_eq!(
            structured_data(&given),
            "<script type=\"application/ld+json\">{\"name\":\"\\u003c/script\\u003e\\u003cscript\\u003ealert(1)\\u003c/script\\u003e\"}</script>\n\
             <script type=\"application/ld+json\">[{\"a\":1}]</script>\n"
        );
    }

    #[test]
    fn document_escapes_template_fields() {
        let template = RootTemplate {
            lang: "en\"".into(),
            title: "<b>T</b>".into(),
            head: "<meta name=\"x\">\n".into(),
        };
        let html = document(&template, "<tags>\n", "{}", None, false);
        assert!(html.contains("<html lang=\"en&quot;\">"));
        assert!(html.contains("<title>&lt;b&gt;T&lt;/b&gt;</title>"));
        assert!(html.contains("<meta name=\"x\">\n<tags>"));
        assert!(html.contains("<script data-page=\"app\" type=\"application/json\">{}</script>\n"));
        assert!(html.contains("\n<div id=\"app\"></div>\n"));
        // Said should the script never draw anything.
        assert!(html.contains("This page has not loaded yet. <a href=\"\">Load it again</a></p>"));

        let rendered = SsrOutput {
            head: vec!["<title>SSR</title>".into(), "<meta name=\"d\">".into()],
            html: "<h1>Hi</h1>".into(),
        };
        let html = document(&template, "", "{}", Some(&rendered), false);
        assert!(
            !html.contains("&lt;b&gt;"),
            "the rendered title replaces the template's"
        );
        assert!(html.contains("<title>SSR</title>\n<meta name=\"d\">\n<meta name=\"x\">"));
        assert!(html.contains(
            "{}</script>\n<div data-server-rendered=\"true\" id=\"app\"><h1>Hi</h1></div>"
        ));
        assert!(!html.contains("page-waiting"), "it is drawn already");
        let untitled = SsrOutput {
            head: vec![],
            html: String::new(),
        };
        assert!(document(&template, "", "{}", Some(&untitled), false).contains("<title>&lt;b&gt;"));
        // A right-to-left document says so on its root; the language is escaped like any field.
        let rtl = document(&template, "", "{}", None, true);
        assert!(
            rtl.contains("<html lang=\"en&quot;\" dir=\"rtl\">"),
            "{rtl}"
        );
        assert!(!html.contains("dir="));
        let language = DocumentLanguage::new("ar", true);
        assert_eq!((language.lang(), language.rtl()), ("ar", true));
    }

    /// Sixtieth review BA7: a page that only scripts draw says so to a browser that runs none, in
    /// the language of the request; one that is there without them does not.
    #[tokio::test]
    async fn a_page_drawn_in_the_browser_says_that_it_needs_scripts() {
        let template = RootTemplate::default();
        let drawn = || document(&template, "", "{}", None, false);
        assert!(
            drawn().contains("<noscript><p>This page needs JavaScript. "),
            "{}",
            drawn()
        );
        let french = corlith_i18n::messages("fr", false, &corlith_i18n::Additions::default());
        let html = corlith_i18n::within(french, async { drawn() }).await;
        assert!(html.contains("<noscript><p>Cette page a besoin"), "{html}");
        // Sixty-third review BD7: English where the language has no such text, marked as English.
        let arabic = corlith_i18n::messages("ar", true, &corlith_i18n::Additions::default());
        let html = corlith_i18n::within(arabic, async { drawn() }).await;
        assert!(
            html.contains("<noscript><p lang=\"en\" dir=\"ltr\">This page needs"),
            "{html}"
        );
        assert!(
            html.contains("data-nosnippet lang=\"en\" dir=\"ltr\">This page has not loaded"),
            "{html}"
        );
        // Sixty-third review BD5: whatever wording a site gives it is text.
        let known = corlith_i18n::overridable(&[]);
        let wording = corlith_i18n::check_override("app-no-script", "Scripts & \"styles\"", &known)
            .expect("an override");
        let additions = corlith_i18n::Additions {
            overrides: vec![("fr".to_owned(), wording)],
            ..corlith_i18n::Additions::default()
        };
        let french = corlith_i18n::messages("fr", false, &additions);
        let html = corlith_i18n::within(french, async { drawn() }).await;
        assert!(
            html.contains("<noscript><p>Scripts &amp; &quot;styles&quot;</p></noscript>"),
            "{html}"
        );
        let rendered = SsrOutput {
            head: Vec::new(),
            html: "<h1>Hi</h1>".into(),
        };
        let html = document(&template, "", "{}", Some(&rendered), false);
        assert!(!html.contains("<noscript>"), "{html}");
    }

    /// Counts the pages it is asked to render.
    #[derive(Default)]
    struct Counting(std::sync::atomic::AtomicUsize);

    #[async_trait]
    impl SsrRenderer for Counting {
        async fn render(
            &self,
            _page: &Page,
            _catalogue: Option<&PageCatalogue>,
        ) -> Result<SsrOutput> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(SsrOutput {
                head: Vec::new(),
                html: "<h1>Rendered</h1>".into(),
            })
        }
    }

    /// Sixtieth review BA3: a page for an account, and one kept encrypted for whoever is shown it,
    /// is marked for the middleware as a document and as a page object, and never rendered on the
    /// server; any other page is neither.
    #[tokio::test]
    async fn a_private_page_is_marked_and_not_rendered_on_the_server() {
        let vite = Arc::new(Vite::dev("http://localhost:5173"));
        let base = BaseUrl::parse("https://site.example").expect("an address");
        for (encrypts, signed_in, component, private) in [
            (Some("Admin/"), true, "Site/Home", true),
            (Some("Admin/"), true, "Admin/Dashboard", true),
            (Some("Admin/"), false, "Admin/Plugins/Page", true),
            (Some("Admin/"), false, "Site/Home", false),
            // Where nothing is kept encrypted, an account's pages are private all the same.
            (None, true, "Site/Home", true),
            (None, false, "Site/Home", false),
        ] {
            for page_object in [true, false] {
                let renderer = Arc::new(Counting::default());
                let mut config =
                    InertiaConfig::new(base.clone(), Arc::clone(&vite), "src/main.tsx")
                        .with_shared(Arc::new(Asked { signed_in }))
                        .with_ssr(Arc::clone(&renderer) as Arc<dyn SsrRenderer>);
                config.encrypt_history = encrypts;
                let (mut parts, ()) = Request::new(()).into_parts();
                if page_object {
                    parts
                        .headers
                        .insert(X_INERTIA, HeaderValue::from_static("true"));
                }
                let options = PageOptions {
                    server_render: true,
                    ..PageOptions::default()
                };
                let status = StatusCode::OK;
                let response = render(&config, &parts, component, Props::new(), status, options)
                    .await
                    .expect("a page");
                let case = format!(
                    "{component}, signed in: {signed_in}, encrypts: {encrypts:?}, as a page object: {page_object}"
                );
                assert_eq!(
                    response.extensions().get::<PrivatePage>().is_some(),
                    private,
                    "{case}"
                );
                let renders = renderer.0.load(std::sync::atomic::Ordering::SeqCst);
                assert_eq!(renders, usize::from(!private && !page_object), "{case}");
            }
        }
    }

    #[test]
    fn config_builders_and_debug() {
        let vite = Arc::new(Vite::dev("http://localhost:5173"));
        let base = BaseUrl::parse("http://x.example").expect("valid");
        let config = InertiaConfig::new(base, vite, "src/main.tsx")
            .with_login_path("/signin")
            .with_template(RootTemplate::default())
            .with_shared(Arc::new(NoSharedProps));
        assert_eq!(config.login_path, "/signin");
        assert_eq!(config.version(), "");
        assert!(format!("{config:?}").contains("signin"));
    }

    #[test]
    fn a_page_status_never_replaces_a_version_conflict() {
        use axum::http::StatusCode;
        use axum::response::IntoResponse;
        let mut page = StatusCode::OK.into_response();
        set_page_status(&mut page, StatusCode::NOT_FOUND);
        assert_eq!(page.status(), StatusCode::NOT_FOUND);
        let mut conflict = StatusCode::CONFLICT.into_response();
        set_page_status(&mut conflict, StatusCode::OK);
        assert_eq!(conflict.status(), StatusCode::CONFLICT);
    }

    #[test]
    fn a_pages_version_names_its_catalogue() {
        assert_eq!(page_version("abc", None), "abc");
        let catalogue = PageCatalogue {
            href: "/interface/fr/public.0123.json".into(),
            hash: "0123".into(),
            whole: "4567".into(),
            json: Arc::from("{}"),
        };
        // The wording it is part of, so that pages with the part and with the whole agree.
        assert_eq!(page_version("abc", Some(&catalogue)), "abc~4567");
    }

    /// A visit between a page with part of the wording and one with the whole goes on without a
    /// full page load, and the page says when it needs the whole. Other wording, or other assets,
    /// never go on; a part's own digest is no version.
    #[tokio::test]
    async fn a_visit_goes_on_within_the_same_whole_wording_only() {
        let vite = Arc::new(Vite::dev("http://localhost:5173"));
        let base = BaseUrl::parse("https://site.example").expect("an address");
        let config = InertiaConfig::new(base, vite, "src/main.tsx");
        for (hash, sent, status, whole) in [
            ("part", "~whole", StatusCode::OK, false),
            ("whole", "~whole", StatusCode::OK, true),
            ("part", "~part", StatusCode::CONFLICT, false),
            ("whole", "~part", StatusCode::CONFLICT, false),
            ("part", "~other", StatusCode::CONFLICT, false),
            ("whole", "~", StatusCode::CONFLICT, false),
        ] {
            let (mut parts, ()) = Request::new(()).into_parts();
            parts
                .headers
                .insert(X_INERTIA, HeaderValue::from_static("true"));
            parts.headers.insert(
                crate::headers::X_INERTIA_VERSION,
                HeaderValue::from_static(sent),
            );
            parts.extensions.insert(PageCatalogue {
                href: format!("/interface/en/public.{hash}.json"),
                hash: hash.to_owned(),
                whole: "whole".to_owned(),
                json: Arc::from("{}"),
            });
            let options = PageOptions::default();
            let response = render(
                &config,
                &parts,
                "Site/Home",
                Props::new(),
                StatusCode::OK,
                options,
            )
            .await
            .expect("an answer");
            assert_eq!(response.status(), status, "{hash}, asked with {sent}");
            if status == StatusCode::OK {
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("a body");
                let page: Page = serde_json::from_slice(&body).expect("a page object");
                assert_eq!(
                    (page.version.as_str(), page.whole_wording),
                    ("~whole", whole)
                );
            }
        }
    }

    #[test]
    fn inertia_header_detection() {
        let mut headers = HeaderMap::new();
        assert!(!is_inertia(&headers));
        headers.insert(X_INERTIA, HeaderValue::from_static("True"));
        assert!(is_inertia(&headers));
        headers.insert(X_INERTIA, HeaderValue::from_static("false"));
        assert!(!is_inertia(&headers));
    }
}
