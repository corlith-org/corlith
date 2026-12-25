//! What plugins show to everyone (interface 0.3): public routes under their own address or a
//! mount an administrator chose, webhooks, pieces, page metadata, and the calendars, feeds,
//! files and redirects they answer with.
//!
//! Three ways in, each called in one place:
//!
//! * [`respond`]: a request below `/plugins/<id>/`, before the administration's routes;
//! * [`mounted`]: a `GET` no page, alias or redirect of the site answers;
//! * [`webhooks`]: outside the session and the CSRF check, since a webhook has neither.
//!
//! A public page is drawn in the site's theme, on the server, and needs neither a cookie nor a
//! script: its forms are sent as any HTML form is, each with a [ticket](tickets) that stands in
//! for the CSRF token and holds what the plugin asked. What arrives is [checked](forms) against
//! it before the plugin hears of it. A visitor gets a session only when an answer has to be
//! carried to the next page (a field to correct).
//!
//! Every way in is limited per client ([`VIEWS_PER_MINUTE`], [`FILES_PER_MINUTE`],
//! [`REFRESHES_PER_MINUTE`], [`POSTS_PER_MINUTE`], [`WEBHOOKS_PER_MINUTE`]).

pub mod account;
pub mod addresses;
pub mod bodies;
pub mod documents;
mod files;
mod formats;
mod forms;
pub(crate) mod head;
mod json_form;
pub mod pieces;
pub mod secrets;
pub mod tickets;
mod words;

pub use files::FILES_PER_MINUTE;
pub use words::with_words;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{FromRequestParts, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, REFERER, REFRESH, RETRY_AFTER,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use corlith_api::limits::Buckets;
use corlith_core::{Error, Identifier, Message, Result, ValidationErrors, msg};
use corlith_http::csrf::HandlerChecks;
use corlith_http::error::ErrorReport;
use corlith_http::pace::Pace;
use corlith_http::{HttpError, Inertia, Props, session};
use corlith_media::ClientKey;
use corlith_plugin::hook_policy::Failure;
use corlith_plugin::manifest::{Method, Route, mount_for};
use corlith_plugin::response::PluginResponse;
use corlith_plugin::ui::UiDocument;
use corlith_plugin::{Capability, PluginRequest, TypedReply};
use corlith_theme::PageKind;
use corlith_theme::placements::PageContext;
use serde_json::{Value, json};

use self::documents::Shown;
use self::forms::{FORM_ERROR, Sent};
use self::tickets::{Refusal, Ticket};
use crate::Principal;
use crate::boxed::Boxed;
use crate::context::AppContext;
use crate::language::RequestLanguage;
use crate::paths::LayoutPage;
use crate::plugin_visitors::{self, Submission, challenge, uploads};

/// Public pages of plugins one client may ask for in a minute.
pub const VIEWS_PER_MINUTE: u32 = 120;
/// Regions of open pages that ask for themselves again, for one client in a minute. Apart from
/// [`VIEWS_PER_MINUTE`]: pages left open must not use up what people behind the same address may
/// look at.
pub const REFRESHES_PER_MINUTE: u32 = 240;
/// Forms and actions one client may send in a minute.
pub const POSTS_PER_MINUTE: u32 = 20;
/// How often one client's pages may tell what they counted in a minute.
pub const MEASURED_PER_MINUTE: u32 = 60;
/// Webhook calls one client may make in a minute, to one plugin.
pub const WEBHOOKS_PER_MINUTE: u32 = 300;
/// Largest body of a webhook call.
pub const MAX_WEBHOOK_BYTES: usize = 1024 * 1024;

const COMPONENT: &str = "Site/Plugin";
/// The frontend's module that draws plugins' documents, loaded only where one is shown.
pub(crate) const DOCUMENT_VIEW: &str = "src/components/UiDocumentView.tsx";
const PLUGINS: &str = "/plugins/";

/// Whether `page` shows a plugin's document: as itself, in a zone or inside its content.
pub(crate) fn shows_document(page: &corlith_http::inertia::Page) -> bool {
    if matches!(page.component.as_str(), COMPONENT | "Admin/Plugins/Page") {
        return true;
    }
    let holds = |piece: &Value| piece.get("document").is_some();
    let layout = page.props.get("layout");
    let in_zones = |zones: Option<&Value>| {
        zones
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|zones| zones.values())
            .filter_map(Value::as_array)
            .flatten()
            .any(holds)
    };
    in_zones(layout.and_then(|layout| layout.get("zones")))
        || in_zones(
            page.props
                .get("theme")
                .and_then(|theme| theme.get("pieces")),
        )
        || layout
            .and_then(|layout| layout.get("parts"))
            .and_then(Value::as_object)
            .is_some_and(|parts| parts.values().any(holds))
        || ["display", "displays"]
            .iter()
            .filter_map(|key| page.props.get(*key))
            .any(designed_document)
}

/// Whether a designed page's parts have one of a plugin's document among them.
fn designed_document(shown: &Value) -> bool {
    match shown {
        Value::Object(map) => {
            (map.get("part").and_then(Value::as_str) == Some("piece")
                && map.contains_key("document"))
                || map.values().any(designed_document)
        }
        Value::Array(items) => items.iter().any(designed_document),
        _ => false,
    }
}

/// The state of this module in an application.
#[derive(Debug)]
pub struct PluginPublic {
    in_use: addresses::InUseCache,
    views: Buckets<ClientKey>,
    files: files::Files,
    refreshes: Buckets<ClientKey>,
    posts: Buckets<ClientKey>,
    webhooks: Buckets<(ClientKey, Identifier)>,
    measured: Buckets<ClientKey>,
    bodies: bodies::Bodies,
}

impl Default for PluginPublic {
    fn default() -> Self {
        Self {
            in_use: addresses::InUseCache::default(),
            views: Buckets::per_minute(VIEWS_PER_MINUTE),
            files: files::Files::default(),
            refreshes: Buckets::per_minute(REFRESHES_PER_MINUTE),
            posts: Buckets::per_minute(POSTS_PER_MINUTE),
            webhooks: Buckets::per_minute(WEBHOOKS_PER_MINUTE),
            measured: Buckets::per_minute(MEASURED_PER_MINUTE),
            bodies: bodies::Bodies::default(),
        }
    }
}

/// In a request's extensions: it asks for a public page of a plugin, which shows the site's theme
/// although its address is below `/plugins/`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PublicPage;

tokio::task_local! {
    static REUSE_FORBIDDEN: Arc<AtomicBool>;
}

/// Whether the response being made may be used again by a browser or a proxy.
pub(crate) struct Reuse;

impl Reuse {
    /// It may not: it shows something made for this one request.
    pub fn forbid() {
        // Outside a request (a test, a command) there is no response to mark.
        let _ = REUSE_FORBIDDEN.try_with(|flag| flag.store(true, Ordering::Relaxed));
    }

    async fn watched(next: impl Future<Output = Response>) -> Response {
        let flag = Arc::new(AtomicBool::new(false));
        let mut response = REUSE_FORBIDDEN.scope(Arc::clone(&flag), next).await;
        let stricter = response
            .headers()
            .get(CACHE_CONTROL)
            .is_some_and(|value| value.as_bytes().windows(8).any(|part| part == b"no-store"));
        if flag.load(Ordering::Relaxed) && !stricter {
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
        }
        response
    }
}

fn plain(error: HttpError) -> Error {
    match error {
        HttpError::App(error) => error,
        HttpError::Csrf => Error::access_denied("the request was not trusted"),
    }
}

fn client(ctx: &AppContext, parts: &Parts) -> ClientKey {
    ClientKey::from(crate::client::request_client_ip(
        ctx,
        &parts.extensions,
        &parts.headers,
    ))
}

/// Whether this client's pages may tell what they counted once more.
pub(crate) fn may_measure(ctx: &AppContext, parts: &Parts) -> bool {
    let (key, now) = (client(ctx, parts), ctx.clock.monotonic());
    ctx.plugin_public.measured.admit(&key, now).is_ok()
}

/// What to say to whoever asked for something that `error` kept a plugin from doing or finishing:
/// what became of it, and after how many seconds to try again. `None`: another failure. Nothing of
/// a refused call was done; one that ran out of time may have done a part.
fn hindered(error: &Error) -> Option<(Message, u64)> {
    match Failure::of(error)? {
        Failure::Busy => Some((msg!("kernel-plugin-busy"), 10)),
        Failure::Suspended => Some((msg!("kernel-plugin-paused"), 60)),
        Failure::Timeout | Failure::Behind => Some((msg!("kernel-plugin-unfinished"), 10)),
        Failure::Trap | Failure::Denied => None,
    }
}

/// The administration's answer in place of a server error when a plugin had no time for what was
/// asked, or ran out of it: beside the form that was sent, with what was filled in, or a page of
/// its own. `Err`: another failure.
pub fn try_again(plugin: &Identifier, inertia: &Inertia, error: Error) -> Result<Response> {
    let Some((message, wait)) = hindered(&error) else {
        return Err(error);
    };
    tracing::warn!(%plugin, %error, "a request of the administration was not carried out");
    let sends = inertia.parts().method == axum::http::Method::POST;
    let report = ErrorReport {
        status: StatusCode::SERVICE_UNAVAILABLE,
        code: "busy",
        message: corlith_i18n::Text::from(message.clone()).current(),
        validation: sends.then(|| {
            let mut errors = ValidationErrors::new();
            errors.add(corlith_plugin::FORM_ERROR_FIELD, message);
            errors
        }),
    };
    let mut response = report.json_response();
    response.headers_mut().insert(RETRY_AFTER, wait.into());
    response.extensions_mut().insert(report);
    Ok(response)
}

fn seconds(wait: Duration) -> u64 {
    wait.as_secs() + u64::from(wait.subsec_nanos() > 0)
}

/// The route of `routes` that serves `method` on `path`, `HEAD` as `GET`.
fn serving<'a>(
    routes: &'a [Route],
    method: &str,
    path: &str,
    serves: impl Fn(&Route) -> bool,
) -> Option<&'a Route> {
    let method = Method::parse(if method == "HEAD" { "GET" } else { method })?;
    routes
        .iter()
        .find(|route| serves(route) && route.matches(method, path))
}

fn is_public(route: &Route) -> bool {
    !route.audience.is_admin() && !route.webhook
}

/// A public page being answered.
struct Page<'a> {
    ctx: &'a AppContext,
    plugin: &'a Identifier,
    name: String,
    /// The path the visitor sees, without the language's prefix.
    path: String,
    inertia: Inertia,
    principal: corlith_auth::Principal,
    language: RequestLanguage,
}

impl<'a> Page<'a> {
    /// [`drawn`](Self::drawn), on the heap ([`crate::boxed`]).
    fn draw<'b>(
        self,
        title: &'b str,
        document: Value,
        status: StatusCode,
    ) -> Boxed<'b, Result<Response>>
    where
        'a: 'b,
    {
        Box::pin(self.drawn(title, document, status))
    }

    /// `document`, ready to be drawn, in the site's theme.
    async fn drawn(self, title: &str, document: Value, status: StatusCode) -> Result<Response> {
        let page = LayoutPage::Page {
            path: &self.path,
            title,
        };
        let layout = crate::paths::layout(self.ctx, &self.principal, page).await?;
        let mut response = self
            .inertia
            .server_rendered()
            // They carry tickets: no session is started for them.
            .without_forms()
            .render(
                COMPONENT,
                Props::new()
                    .value("plugin", json!({ "id": self.plugin, "name": self.name }))
                    .value("layout", layout)
                    .value("document", document),
            )
            .await
            .map_err(plain)?;
        corlith_http::inertia::set_page_status(&mut response, status);
        Ok(response)
    }

    /// A page of the host itself that says `text`.
    async fn say(self, title: Message, text: Message, status: StatusCode) -> Result<Response> {
        let title = corlith_i18n::Text::from(title).current();
        let text = corlith_i18n::Text::from(text).current();
        let document = json!({
            "version": corlith_plugin::ui::UI_VERSION,
            "title": title,
            "body": [{ "type": "notice", "level": "warning", "text": text }],
        });
        self.draw(&title, document, status).await
    }

    /// Ask before an action is done: what the plugin wants confirmed, the route's challenge, or
    /// both. `message`: what was wrong with the answer before.
    async fn question(
        self,
        ticket: &Ticket,
        values: &[(String, String)],
        message: Option<Message>,
    ) -> Result<Response> {
        let said = |message: Message| corlith_i18n::Text::from(message).current();
        let asks = ticket.confirm.clone();
        let mut confirm = asks.unwrap_or_else(|| tickets::Confirm {
            text: String::new(),
            label: said(msg!("kernel-plugin-challenge-continue")),
            danger: false,
        });
        if let Some(message) = message {
            confirm.text = format!("{} {}", said(message), confirm.text)
                .trim()
                .to_owned();
        }
        let asked = challenge::ask(self.ctx, self.plugin, &ticket.action, ticket.name()).await?;
        let action = format!("{}{}", mount_for(self.plugin), ticket.action);
        let languages = self.ctx.languages.settings().await?;
        let sealed = values
            .iter()
            .find(|(name, _)| name == tickets::TICKET_FIELD)
            .map_or("", |(_, value)| value.as_str());
        let action = languages.localized_path(&self.language.code, &action);
        let referer = self.inertia.parts().headers.get(REFERER);
        let referer = referer.and_then(|value| value.to_str().ok());
        let document = documents::confirmation(
            &confirm,
            &action,
            sealed,
            values,
            asked.as_ref(),
            &back(self.ctx, self.plugin, values, referer).unwrap_or_else(|| "/".to_owned()),
        );
        self.draw(&confirm.label, document, StatusCode::OK).await
    }

    /// Back to the form with what is wrong and what was filled in.
    async fn correct(
        self,
        ticket: &Ticket,
        values: &[(String, String)],
        errors: ValidationErrors,
    ) -> Result<Response> {
        let session = self
            .inertia
            .session()
            .ok_or_else(|| Error::internal("a public form needs the session layer"))?;
        let earlier = forms::earlier(ticket, values);
        session::flash_old_input(session, earlier).await?;
        session::flash_errors(session, &errors, None).await?;
        let mut response = self.inertia.back();
        *response.status_mut() = StatusCode::SEE_OTHER;
        Ok(response)
    }
}

/// The status of a page drawn from a plugin's document: the plugin's own when it is a success or
/// an error, otherwise 200 (an informational status or a redirect cannot describe a page).
pub fn document_status(status: u16) -> StatusCode {
    StatusCode::from_u16(status)
        .ok()
        .filter(|status| {
            status.is_success() || status.is_client_error() || status.is_server_error()
        })
        .unwrap_or(StatusCode::OK)
}

/// A reply that is no document, as the plugin crate hardened it.
pub fn raw(response: PluginResponse) -> Response {
    let mut raw = Response::new(Body::from(response.body));
    *raw.status_mut() = StatusCode::from_u16(response.status).unwrap_or(StatusCode::OK);
    // Allow-listed and unique by name (`corlith_plugin::response`), so each is set, never
    // appended beside another value.
    for (name, value) in response.headers {
        if let (Ok(name), Ok(value)) = (HeaderName::try_from(name), HeaderValue::from_str(&value)) {
            raw.headers_mut().insert(name, value);
        }
    }
    raw
}

/// The page of this site that a question leads back to: the one it was asked on. A question that
/// is asked again was sent by the question itself, which says where it came from.
fn back(
    ctx: &AppContext,
    plugin: &Identifier,
    values: &[(String, String)],
    referer: Option<&str>,
) -> Option<String> {
    let base = corlith_http::BaseUrl::parse(&ctx.settings.app.base_url).ok()?;
    let manifest = ctx.plugins.manager().running_manifest(plugin)?;
    let said = values.iter().find(|(name, _)| name == tickets::BACK_FIELD);
    said.map(|(_, value)| value.as_str())
        .into_iter()
        .chain(referer)
        .filter_map(|page| base.local_target(page))
        .chain([mount_for(plugin)])
        .find_map(|page| {
            let shows = |path: &str| manifest.route(Method::Get, path).is_some();
            shown_at(&page, &mount_for(plugin), shows)
        })
}

/// `page`, or the nearest page above it that can be looked at. What is below `mount` may be the
/// answer to a form, whose address shows nothing to those who only follow a link to it.
fn shown_at(page: &str, mount: &str, shows: impl Fn(&str) -> bool) -> Option<String> {
    let address = page.split(['?', '#']).next().unwrap_or_default();
    // The language may stand before it.
    let Some((language, mut below)) = address
        .split_once(mount)
        .filter(|(before, _)| before.is_empty() || before.rfind('/') == Some(0))
    else {
        return Some(page.to_owned());
    };
    if shows(below) {
        return Some(page.to_owned());
    }
    while !below.is_empty() {
        below = below.rsplit_once('/').map_or("", |(above, _)| above);
        if shows(below) {
            return Some(format!("{language}{mount}{below}"));
        }
    }
    None
}

fn content_type(headers: &[(String, String)]) -> &str {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(CONTENT_TYPE.as_str()))
        .map_or("", |(_, value)| value.as_str())
}

/// [`answered`], on the heap ([`crate::boxed`]): it holds every step of a form.
fn serve(page: Page<'_>, request: PluginRequest, incoming: Body) -> Boxed<'_, Result<Response>> {
    Box::pin(answered(page, request, incoming))
}

/// The route a browser asks at for something to look at, by which its files are known
/// ([`files`]). The app itself (Inertia) never asks for a file.
fn looked_at(page: &Page<'_>, request: &PluginRequest) -> Option<files::RouteKey> {
    let manifest = page
        .ctx
        .plugins
        .manager()
        .running_manifest(page.plugin)
        .filter(|_| !page.inertia.is_inertia())?;
    let route = serving(&manifest.routes, &request.method, &request.path, is_public)?;
    Some((page.plugin.clone(), route.path.clone()))
}

/// The short answer in place of a file, or of what a route of files answered instead.
fn too_often(wait: Duration) -> Response {
    let mut response = answer(
        StatusCode::TOO_MANY_REQUESTS,
        "too many requests".to_owned(),
    );
    let headers = response.headers_mut();
    headers.insert(RETRY_AFTER, seconds(wait).into());
    response
}

/// Answer `request` for a public route, within what its client may ask for. `incoming` is its
/// body, not read yet.
async fn answered(page: Page<'_>, mut request: PluginRequest, incoming: Body) -> Result<Response> {
    let ctx = page.ctx;
    let posts = !matches!(request.method.as_str(), "GET" | "HEAD");
    if request.method == "HEAD" {
        request.method = Method::Get.as_str().to_owned();
    }
    let key = client(ctx, page.inertia.parts());
    let public = &ctx.plugin_public;
    let parts = page.inertia.parts();
    let refreshes = corlith_http::headers::is_refresh(&parts.method, &parts.headers);
    let route = if posts || refreshes {
        None
    } else {
        looked_at(&page, &request)
    };
    let now = || ctx.clock.monotonic();
    if let Some(route) = route.as_ref().filter(|route| public.files.serves(route)) {
        if let Err(wait) = public.files.attempt(&key, now()) {
            return Ok(too_often(wait));
        }
        let done = handled(page, request, incoming, posts, key).await;
        if done.as_ref().is_ok_and(files::is_file) {
            public.files.hit(&key);
            return done;
        }
        if done.as_ref().is_ok_and(files::never_ran) {
            public.files.hit(&key);
            return done;
        }
        if done.as_ref().is_ok_and(|other| other.status().is_success()) {
            public.files.forget(route);
        }
        return match public.views.admit(&key, now()) {
            Ok(()) => done,
            Err(wait) => Ok(too_often(wait)),
        };
    }
    let buckets = if posts {
        &public.posts
    } else if refreshes {
        &public.refreshes
    } else {
        &public.views
    };
    if let Err(wait) = buckets.admit(&key, now()) {
        let wait = seconds(wait);
        let mut response = page
            .say(
                msg!("kernel-plugin-page-busy-title"),
                msg!("kernel-plugin-page-busy", seconds = wait),
                StatusCode::TOO_MANY_REQUESTS,
            )
            .await?;
        response.headers_mut().insert(RETRY_AFTER, wait.into());
        return Ok(response);
    }
    let done = handled(page, request, incoming, posts, key).await;
    if let Some(route) = route
        && done.as_ref().is_ok_and(files::is_file)
    {
        public.files.learn(route);
        if public.files.admit(&key, now()).is_ok() {
            public.views.give_back(&key);
        }
    }
    done
}

/// [`handle`], on the heap ([`crate::boxed`]): [`answered`] has it in two places.
fn handled(
    page: Page<'_>,
    request: PluginRequest,
    incoming: Body,
    posts: bool,
    key: ClientKey,
) -> Boxed<'_, Result<Response>> {
    Box::pin(handle(page, request, incoming, posts, key))
}

/// Answer `request`, which was counted; `posts`: it sends something.
async fn handle(
    page: Page<'_>,
    mut request: PluginRequest,
    incoming: Body,
    posts: bool,
    key: ClientKey,
) -> Result<Response> {
    let ctx = page.ctx;
    ctx.plugins.admits_public(page.plugin, &request).await?;
    let is_ticket = {
        let (key, action) = (tickets::key(ctx).await?, asked(&request));
        let (account, now) = (
            request.principal.user_id.clone(),
            ctx.clock.now().timestamp(),
        );
        let plugin = page.plugin;
        move |sealed: &str| {
            tickets::open(&key, sealed, plugin, &action, account.as_deref(), now).is_ok()
        }
    };
    let incoming = (incoming, pace_of(page.inertia.parts()));
    let is_ticket: Option<bodies::IsTicket<'_>> = Some(Box::new(is_ticket));
    let _held = match bodies::read(ctx, key, &mut request, incoming, is_ticket).await {
        Ok(held) => held,
        Err(refused) => return Ok(refused),
    };

    let mut form: Option<(Ticket, forms::Values, Vec<String>)> = None;
    if posts {
        let body = Bytes::from(std::mem::take(&mut request.body));
        let sent = match forms::read(content_type(&request.headers), body).await {
            Ok(sent) => sent,
            Err(Error::Validation(_)) => Sent::default(),
            Err(error) => return Err(error),
        };
        let action = asked(&request);
        let now = ctx.clock.now().timestamp();
        let opened = tickets::open(
            &tickets::key(ctx).await?,
            sent.ticket().unwrap_or_default(),
            page.plugin,
            &action,
            request.principal.user_id.as_deref(),
            now,
        );
        let again = |message: Message| {
            let mut errors = ValidationErrors::new();
            errors.add(FORM_ERROR, message);
            errors
        };
        let ticket = match opened {
            Ok(ticket) => ticket,
            Err(Refusal::Expired(ticket)) if !ticket.key.is_empty() => {
                let errors = again(msg!("kernel-plugin-form-expired"));
                return page.correct(&ticket, &sent.values, errors).await;
            }
            Err(_) => {
                return page
                    .say(
                        msg!("kernel-plugin-form-refused-title"),
                        msg!("kernel-plugin-form-refused"),
                        StatusCode::FORBIDDEN,
                    )
                    .await;
            }
        };
        if sent.trapped() {
            return page
                .say(
                    msg!("kernel-plugin-form-refused-title"),
                    msg!("kernel-plugin-form-trapped"),
                    StatusCode::UNPROCESSABLE_ENTITY,
                )
                .await;
        }
        if ticket.too_fast(now) {
            let errors = again(msg!("kernel-plugin-form-too-fast"));
            return page.correct(&ticket, &sent.values, errors).await;
        }
        // A form has its challenge beside it. An action is a button: its question, like what it
        // asks before it is done, has a page of its own.
        let unasked = ticket.key.is_empty()
            && !sent.has(challenge::TOKEN_FIELD)
            && ctx
                .plugins
                .manager()
                .running_manifest(page.plugin)
                .is_some_and(|manifest| challenge::wanted(&manifest, &action));
        if unasked || (ticket.confirm.is_some() && !sent.confirmed()) {
            return page.question(&ticket, &sent.values, None).await;
        }
        let values = sent.values.clone();
        let with_files = sent.files_of();
        let mut accepted = match forms::accept(&ticket, sent, Shown::ToVisitors) {
            Ok(accepted) => accepted,
            Err(Error::Validation(errors)) if !ticket.key.is_empty() => {
                return page
                    .correct(&ticket, &values, forms::choose_again(errors, &with_files))
                    .await;
            }
            Err(Error::Validation(_)) => {
                return page
                    .say(
                        msg!("kernel-plugin-form-refused-title"),
                        msg!("kernel-plugin-form-none-chosen"),
                        StatusCode::UNPROCESSABLE_ENTITY,
                    )
                    .await;
            }
            Err(error) => return Err(error),
        };
        let submission = Submission {
            path: &action,
            form: ticket.name(),
            values: &values,
        };
        if let Some(message) = plugin_visitors::admit(ctx, page.plugin, &submission).await? {
            if ticket.key.is_empty() {
                return page.question(&ticket, &values, Some(message)).await;
            }
            let mut errors = ValidationErrors::new();
            errors.add(challenge::ANSWER_FIELD, message);
            return page
                .correct(&ticket, &values, forms::choose_again(errors, &with_files))
                .await;
        }
        let holds = holds_uploads(ctx, page.plugin);
        let from = uploads::From::Visitors;
        match accepted
            .take_files(ctx, page.plugin, &ticket, holds, from)
            .await
        {
            Ok(()) => {}
            Err(Error::Validation(errors)) => {
                return page
                    .correct(&ticket, &values, forms::choose_again(errors, &with_files))
                    .await;
            }
            Err(error) => return Err(error),
        }
        let (kind, body) = accepted.passed();
        pass(&mut request, kind, body);
        request.drawn.clone_from(&ticket.drawn);
        form = Some((ticket, values, with_files));
    }

    let answered = ctx
        .plugins
        .handle_public_request(page.plugin, request)
        .await;
    let response = match (answered, form) {
        (Ok(response), _) => response,
        // What the plugin itself found wrong with a form.
        (Err(Error::Validation(errors)), Some((ticket, values, with_files)))
            if !ticket.key.is_empty() =>
        {
            return page
                .correct(&ticket, &values, forms::choose_again(errors, &with_files))
                .await;
        }
        (Err(error), form) => {
            let Some((message, wait)) = hindered(&error) else {
                return Err(error);
            };
            let never_ran = matches!(
                Failure::of(&error),
                Some(Failure::Busy | Failure::Suspended)
            );
            tracing::warn!(plugin = %page.plugin, %error, "a visitor's request was not carried out");
            if let Some((ticket, values, with_files)) = form
                && !ticket.key.is_empty()
            {
                let mut errors = ValidationErrors::new();
                errors.add(FORM_ERROR, message);
                return page
                    .correct(&ticket, &values, forms::choose_again(errors, &with_files))
                    .await;
            }
            let title = msg!("kernel-plugin-page-busy-title");
            let mut response = page
                .say(title, message, StatusCode::SERVICE_UNAVAILABLE)
                .await?;
            response.headers_mut().insert(RETRY_AFTER, wait.into());
            if never_ran {
                response.extensions_mut().insert(files::NeverRan);
            }
            return Ok(response);
        }
    };
    if let Some(location) = &response.location {
        return leave(page, location).await;
    }
    if !posts && response.ui.is_none() && page.inertia.is_inertia() {
        return Ok(alone(&page.inertia));
    }
    if let Some(reply) = response.typed {
        let held = files::conditions(&page.inertia.parts().headers);
        return typed(ctx, &page.principal, page.plugin, reply, &held).await;
    }
    let Some(document) = &response.ui else {
        return Ok(files::raw(response, &page.inertia.parts().headers));
    };
    show(page, document, document_status(response.status)).await
}

/// `document` of the page's plugin, made ready for this visitor, as a page.
fn show<'a>(
    page: Page<'a>,
    document: &'a UiDocument,
    status: StatusCode,
) -> Boxed<'a, Result<Response>> {
    Box::pin(shown(page, document, status))
}

async fn shown(page: Page<'_>, document: &UiDocument, status: StatusCode) -> Result<Response> {
    let ctx = page.ctx;
    let mut ready = documents::prepare(
        ctx,
        page.plugin,
        page.principal.user_id(),
        document,
        Shown::ToVisitors,
    )
    .await?;
    let place = PageContext {
        path: &page.path,
        kind: PageKind::Item,
        subtype: None,
        language: &page.language.code,
        shows: None,
    };
    pieces::place(
        ctx,
        page.plugin,
        &page.principal,
        &place,
        document,
        &mut ready,
    )
    .await?;
    let title = if document.title.trim().is_empty() {
        page.name.clone()
    } else {
        document.title.clone()
    };
    page.draw(&title, ready, status).await
}

/// `document` of `plugin` in place of the page at `path` (`plugin_visitors::gate`).
pub(crate) async fn show_as(
    ctx: &AppContext,
    plugin: &Identifier,
    path: &str,
    inertia: Inertia,
    document: &UiDocument,
    status: StatusCode,
) -> Result<Response> {
    let page = page(ctx, plugin, path.to_owned(), inertia).await?;
    show(page, document, status).await
}

/// The answer when the app asks for what is no page (a file, a calendar): the browser is to ask
/// for it itself.
pub fn alone(inertia: &Inertia) -> Response {
    let uri = &inertia.parts().uri;
    let asked = uri
        .path_and_query()
        .map_or(uri.path(), |asked| asked.as_str());
    inertia.location(asked)
}

/// Send the visitor to `location` on another site (a checkout), as the answer to a form.
///
/// Not with a redirect: the page's own `form-action 'self'` would have the browser stop a form
/// from leading there, and loosening it would let any injected form post elsewhere. The page
/// goes on by itself (`Refresh`), with a link for whoever does not want to wait.
async fn leave(page: Page<'_>, location: &str) -> Result<Response> {
    if page.inertia.is_inertia() {
        return Ok(page.inertia.location(location));
    }
    let host = location
        .trim_start_matches("https://")
        .split(['/', '?'])
        .next()
        .unwrap_or_default()
        .to_owned();
    let title = corlith_i18n::Text::from(msg!(
        "kernel-plugin-page-leaving-title",
        host = host.as_str()
    ))
    .current();
    let document = json!({
        "version": corlith_plugin::ui::UI_VERSION,
        "title": title,
        "body": [
            { "type": "text", "text": corlith_i18n::Text::from(msg!("kernel-plugin-page-leaving", host = host.as_str())).current() },
            {
                "type": "button",
                "text": corlith_i18n::Text::from(msg!("kernel-plugin-page-leaving-link", host = host.as_str())).current(),
                "href": location,
            },
        ],
    });
    let refresh = HeaderValue::from_str(&format!("1;url={location}")).map_err(Error::internal)?;
    let mut response = page.draw(&title, document, StatusCode::OK).await?;
    response.headers_mut().insert(REFRESH, refresh);
    Ok(response)
}

async fn page<'a>(
    ctx: &'a AppContext,
    plugin: &'a Identifier,
    path: String,
    inertia: Inertia,
) -> Result<Page<'a>> {
    let principal = crate::principal::resolve(ctx, inertia.parts()).await?;
    let language = inertia
        .parts()
        .extensions
        .get::<RequestLanguage>()
        .cloned()
        .unwrap_or_default();
    let name = ctx
        .plugins
        .manager()
        .running_manifest(plugin)
        .map_or_else(|| plugin.to_string(), |manifest| manifest.name);
    Ok(Page {
        ctx,
        plugin,
        name,
        path,
        inertia,
        principal,
        language,
    })
}

/// Read `incoming` as the body of `request` to one of the administration's routes, once whoever
/// asks may use it. The first is to be kept as long as the body; an error is the answer.
pub async fn read<'a>(
    ctx: &'a AppContext,
    id: &Identifier,
    request: &mut PluginRequest,
    inertia: &Inertia,
    incoming: Body,
) -> Result<std::result::Result<bodies::Held<'a>, Response>> {
    ctx.plugins.admits(id, request).await?;
    let client = client(ctx, inertia.parts());
    let incoming = (incoming, pace_of(inertia.parts()));
    Ok(bodies::read(ctx, client, request, incoming, None).await)
}

fn pace_of(parts: &Parts) -> Pace {
    parts.extensions.get().cloned().unwrap_or_default()
}

/// Hold a form or action of an administration page, sent with its ticket, to what was drawn, as a
/// public one is (`request` then carries only what passed). The page to show instead when the
/// action asks first. A body without a ticket is refused: the plugin could not tell a fixed value
/// from one the browser made up. A request without a body has nothing to hold.
pub async fn hold(
    ctx: &AppContext,
    id: &Identifier,
    request: &mut PluginRequest,
) -> Result<Option<Value>> {
    if matches!(request.method.as_str(), "GET" | "HEAD") {
        return Ok(None);
    }
    if request.body.is_empty() {
        return Ok(None);
    }
    let kind = content_type(&request.headers).to_owned();
    // Of any type: a plugin may read a form out of whatever it is given. The body is given away, not
    // copied: what passes is written into the request below.
    let body = Bytes::from(std::mem::take(&mut request.body));
    let sent = forms::read(&kind, body).await?;
    let Some(sealed) = sent.ticket().map(str::to_owned) else {
        return Err(Error::invalid(
            FORM_ERROR,
            msg!("kernel-plugin-form-refused"),
        ));
    };
    let action = asked(request);
    let ticket = tickets::open(
        &tickets::key(ctx).await?,
        &sealed,
        id,
        &action,
        request.principal.user_id.as_deref(),
        ctx.clock.now().timestamp(),
    )
    .map_err(|refusal| {
        let message = match refusal {
            Refusal::Unknown => msg!("kernel-plugin-form-refused"),
            Refusal::Expired(_) => msg!("kernel-plugin-form-expired"),
        };
        Error::invalid(FORM_ERROR, message)
    })?;
    if let Some(confirm) = &ticket.confirm
        && !sent.confirmed()
    {
        let action = format!("{}{action}", mount_for(id));
        let mut headers = request.headers.iter();
        let referer = headers.find(|(name, _)| name.eq_ignore_ascii_case(REFERER.as_str()));
        let referer = referer.map(|(_, value)| value.as_str());
        return Ok(Some(documents::confirmation(
            confirm,
            &action,
            &sealed,
            &sent.values,
            None,
            &back(ctx, id, &sent.values, referer).unwrap_or_else(|| "/admin".to_owned()),
        )));
    }
    accounts_may_be_named(ctx, &ticket, &sent, request).await?;
    let mut accepted = forms::accept(&ticket, sent, Shown::InAdministration)?;
    let holds = holds_uploads(ctx, id);
    let from = uploads::From::Administration;
    accepted.take_files(ctx, id, &ticket, holds, from).await?;
    let (kind, body) = accepted.passed();
    pass(request, kind, body);
    request.drawn = ticket.drawn;
    Ok(None)
}

/// Whether the files sent to `plugin` wait in its holding area. A package without the capability
/// `uploads` could not read them there: it gets them with the request.
fn holds_uploads(ctx: &AppContext, plugin: &Identifier) -> bool {
    ctx.plugins
        .manager()
        .running_manifest(plugin)
        .is_some_and(|manifest| manifest.capabilities.contains(&Capability::Uploads))
}

/// Refuse an account in `sent` that whoever asks could not have picked: one that is not there, or
/// any but the one the form came with, by someone who may not list accounts.
async fn accounts_may_be_named(
    ctx: &AppContext,
    ticket: &Ticket,
    sent: &Sent,
    request: &PluginRequest,
) -> Result<()> {
    let may_list = request
        .principal
        .permissions
        .contains(crate::governance::USER_ADMINISTER);
    for (name, given, drawn) in forms::accounts(ticket, sent) {
        if drawn == Some(given) {
            continue;
        }
        let known = match uuid::Uuid::parse_str(given) {
            Ok(id) if may_list => match ctx.users.get(id).await {
                Ok(_) => true,
                Err(Error::NotFound(_)) => false,
                Err(error) => return Err(error),
            },
            _ => false,
        };
        if !known {
            return Err(Error::invalid(
                name.to_owned(),
                msg!("kernel-plugin-form-value"),
            ));
        }
    }
    Ok(())
}

/// What `request` asks for below the plugin's own address, with its query.
fn asked(request: &PluginRequest) -> String {
    let path = request.path.trim_start_matches('/');
    if request.query.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{}", request.query)
    }
}

/// Give `request` the body `body` of type `kind`.
fn pass(request: &mut PluginRequest, kind: String, body: Vec<u8>) {
    request
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case(CONTENT_TYPE.as_str()));
    request
        .headers
        .push((CONTENT_TYPE.as_str().to_owned(), kind));
    request.body = body;
}

/// The answer to `request` for plugin `id`, if one of its public routes serves it. `None`: the
/// administration's routes are asked. The body is still `incoming`, and taken from there only
/// for a public route.
pub async fn respond(
    ctx: &AppContext,
    id: &Identifier,
    request: &PluginRequest,
    inertia: &Inertia,
    incoming: &mut Body,
) -> Result<Option<Response>> {
    let mut parts = inertia.parts().clone();
    let expected = parts.extensions.get::<PublicPage>().is_some();
    let path = request.path.trim_start_matches('/').to_owned();
    let served = ctx
        .plugins
        .manager()
        .running_manifest(id)
        .is_some_and(|manifest| {
            serving(&manifest.routes, &request.method, &path, is_public).is_some()
        });
    if !served {
        // It passed the CSRF check, or was shown the site's theme, as a public page: the plugin
        // changed since, and no other route may answer in its place.
        return if expected {
            Err(Error::not_found("page"))
        } else {
            Ok(None)
        };
    }
    let inertia = Inertia::from_request_parts(&mut parts, &())
        .await
        .map_err(plain)?;
    let page = page(ctx, id, format!("{}{path}", mount_for(id)), inertia).await?;
    if matches!(request.method.as_str(), "GET" | "HEAD")
        && let Some(address) = addresses::current(ctx).await?.addresses.address(id, &path)
    {
        let languages = ctx.languages.settings().await?;
        let mut to = languages.localized_path(&page.language.code, &address);
        if !request.query.is_empty() {
            to = format!("{to}?{}", request.query);
        }
        return Ok(Some(page.inertia.redirect(&to)));
    }
    let request = PluginRequest {
        path,
        ..request.clone()
    };
    serve(page, request, std::mem::take(incoming))
        .await
        .map(Some)
}

/// Whether a public page of a plugin answers at `path`, whatever it says there.
pub(crate) async fn answers_at(ctx: &AppContext, path: &str) -> Result<bool> {
    let Some(found) = corlith_paths::canonical::resolve(path) else {
        return Ok(false);
    };
    let in_use = addresses::current(ctx).await?;
    Ok(in_use.addresses.at(&found.canonical).is_some())
}

/// The page of a plugin mounted at `path` (canonical), asked for with `GET`. `None`: the path is
/// unknown.
pub(crate) async fn mounted(
    ctx: &AppContext,
    path: &str,
    request: &Parts,
) -> Result<Option<Response>> {
    let in_use = addresses::current(ctx).await?;
    let Some((found, route)) = in_use.addresses.at(path) else {
        return Ok(None);
    };
    let mut parts = request.clone();
    let inertia = Inertia::from_request_parts(&mut parts, &())
        .await
        .map_err(plain)?;
    let page = page(ctx, &found.plugin, path.to_owned(), inertia).await?;
    let request = PluginRequest {
        method: Method::Get.as_str().to_owned(),
        path: route,
        query: request.uri.query().unwrap_or_default().to_owned(),
        headers: forwarded(&request.headers),
        body: Vec::new(),
        principal: crate::host::plugin_principal(&ctx.permissions, &page.principal),
        mount: Some(path.to_owned()),
        language: page.language.code.clone(),
        drawn: None,
    };
    serve(page, request, Body::empty()).await.map(Some)
}

fn forwarded(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
        })
        .collect()
}

/// Writes the calendar, feed or file plugin `id` answered an administration route with, for the
/// visitor who asked: whoever may use the route may have a file sent to the plugin.
pub async fn write(
    ctx: &AppContext,
    principal: &Principal,
    id: &Identifier,
    reply: TypedReply,
) -> Result<Response> {
    if let TypedReply::File(file) = &reply
        && holds_uploads(ctx, id)
    {
        match uploads::download(ctx, id, &file.media).await {
            Ok(response) => return Ok(response),
            // Not one of those: a file of the library.
            Err(Error::NotFound(_) | Error::Validation(_)) => {}
            Err(error) => return Err(error),
        }
    }
    typed(ctx, principal, id, reply, &HeaderMap::new()).await
}

async fn typed(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    id: &Identifier,
    reply: TypedReply,
    held: &HeaderMap,
) -> Result<Response> {
    let origin = ctx.paths.origin();
    Ok(match reply {
        TypedReply::Calendar(calendar) => formats::document(
            "text/calendar; charset=utf-8",
            formats::calendar(&calendar, origin, id.as_str(), ctx.clock.now()),
        ),
        TypedReply::Feed(feed) => {
            let (language, _) = crate::language::translation::now(ctx).await?;
            formats::document(
                "application/rss+xml; charset=utf-8",
                formats::rss(&feed, origin, id.as_str(), &language),
            )
        }
        TypedReply::File(file) => formats::file(ctx, principal, id, &file, held).await?,
    })
}

/// A webhook's answer: a status and a short text, for a program.
fn answer(status: StatusCode, text: String) -> Response {
    (
        status,
        [
            (
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            ),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
            (
                CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("default-src 'none'; sandbox"),
            ),
        ],
        text,
    )
        .into_response()
}

async fn webhook(ctx: &AppContext, id: &Identifier, path: String, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let client = client(ctx, &parts);
    let key = (client, id.clone());
    if let Err(wait) = ctx
        .plugin_public
        .webhooks
        .admit(&key, ctx.clock.monotonic())
    {
        let mut response = answer(
            StatusCode::TOO_MANY_REQUESTS,
            "too many requests".to_owned(),
        );
        response
            .headers_mut()
            .insert(RETRY_AFTER, seconds(wait).into());
        return response;
    }
    let headers = forwarded(&parts.headers);
    let (body, _held) = match bodies::of_webhook(ctx, client, &headers, body).await {
        Ok(received) => received,
        Err(refused) => {
            let status = refused.status();
            let text = status.canonical_reason().unwrap_or_default().to_lowercase();
            let mut response = answer(status, text);
            refused.say_when(&mut response);
            return response;
        }
    };
    let request = PluginRequest {
        method: parts.method.as_str().to_owned(),
        path,
        query: parts.uri.query().unwrap_or_default().to_owned(),
        headers,
        body,
        ..PluginRequest::default()
    };
    match ctx.plugins.handle_webhook(id, request).await {
        Ok(reply) => answer(
            StatusCode::from_u16(reply.status).unwrap_or(StatusCode::OK),
            reply.text,
        ),
        Err(error) => {
            tracing::warn!(%error, plugin = %id, "a webhook failed");
            let status = StatusCode::from_u16(error.status());
            answer(
                status.unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                "not accepted".to_owned(),
            )
        }
    }
}

/// Answers the requests that are webhooks of a running plugin and passes on every other, those
/// for a public page marked as such: they show the site's theme and words, and what they send is
/// checked by its ticket instead of the session's CSRF token.
pub(crate) async fn webhooks(
    State(ctx): State<AppContext>,
    mut request: Request,
    next: Next,
) -> Response {
    if request.uri().path() == crate::plugin_events::MEASURED {
        // Sent by the site's own script as a page is left, without a token: that the browser says
        // it comes from this site is asked instead, and it changes nothing.
        request.extensions_mut().insert(HandlerChecks);
        return next.run(request).await;
    }
    let asked = request
        .uri()
        .path()
        .strip_prefix(PLUGINS)
        .and_then(|rest| rest.split_once('/'))
        .and_then(|(id, path)| Some((Identifier::new(id).ok()?, path.to_owned())));
    let running = asked.and_then(|(id, path)| {
        let manifest = ctx.plugins.manager().running_manifest(&id)?;
        Some((id, path, manifest))
    });
    let Some((id, path, manifest)) = running else {
        return Reuse::watched(next.run(request)).await;
    };
    let method = request.method().as_str().to_owned();
    if serving(&manifest.routes, &method, &path, |route| route.webhook).is_some() {
        if let Some(state) = ctx.maintenance.now().await {
            return crate::maintenance::answer(&state, request.headers(), None);
        }
        return webhook(&ctx, &id, path, request).await;
    }
    if serving(&manifest.routes, &method, &path, is_public).is_none() {
        return Reuse::watched(next.run(request)).await;
    }
    request.extensions_mut().insert(PublicPage);
    request.extensions_mut().insert(HandlerChecks);
    let language = request
        .extensions()
        .get::<RequestLanguage>()
        .cloned()
        .unwrap_or_default();
    // Resolved as an administration page by its address: the public words instead.
    Reuse::watched(crate::language::interface::enter(
        &ctx, language, false, request, next,
    ))
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only what the host itself says of a call: a package's own error stays a failure, whatever
    /// its words are.
    #[test]
    fn a_package_that_had_no_time_is_no_server_error() {
        let key = |text: &str| hindered(&Error::plugin(text)).map(|(message, _)| message.id);
        let is = |id: &str| Some(id.to_owned());
        let busy = is("kernel-plugin-busy");
        assert_eq!(key("busy: too many plugin calls"), busy);
        assert_eq!(key("budget: plugin `a` used its 4000 ms"), busy);
        assert_eq!(key("suspended: x"), is("kernel-plugin-paused"));
        let unfinished = is("kernel-plugin-unfinished");
        assert_eq!(key("deadline exceeded: x"), unfinished);
        assert_eq!(key("behind: x"), unfinished);
        for other in ["trap: x", "plugin returned an error: busy: x"] {
            assert_eq!(key(other), None, "{other}");
        }
        assert!(hindered(&Error::storage("busy: x")).is_none());
    }

    #[test]
    fn a_question_leads_back_to_a_page_that_can_be_looked_at() {
        let shows = |path: &str| ["", "desk", "item/7"].contains(&path);
        for (page, back) in [
            (
                "/plugins/shop/desk?page=2",
                Some("/plugins/shop/desk?page=2"),
            ),
            ("/plugins/shop/item/7", Some("/plugins/shop/item/7")),
            // The answers to forms, which have no page of their own.
            ("/plugins/shop/desk/up?id=1", Some("/plugins/shop/desk")),
            ("/fr/plugins/shop/desk/up", Some("/fr/plugins/shop/desk")),
            ("/plugins/shop/item/8/up", Some("/plugins/shop/")),
            // The site's own pages, and one that only has the words in it.
            ("/news", Some("/news")),
            ("/a/b/plugins/shop/x", Some("/a/b/plugins/shop/x")),
        ] {
            assert_eq!(
                shown_at(page, "/plugins/shop/", shows).as_deref(),
                back,
                "{page}"
            );
        }
        assert_eq!(
            shown_at("/plugins/shop/x/y", "/plugins/shop/", |_| false),
            None
        );
    }
}
