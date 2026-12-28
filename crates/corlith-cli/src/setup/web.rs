//! The setup in the browser: who is let in ([`Front`]), its steps, and handing the finished site
//! over. Its pages hold no authority: they collect answers, and [`Open::work`], which the command
//! runs, sets the site up as the operator.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Body;
use axum::extract::{ConnectInfo, Form, FromRequest, Path, Query, Request, State};
use axum::http::header::{
    ACCEPT_LANGUAGE, CACHE_CONTROL, CONNECTION, CONTENT_TYPE, COOKIE, HOST, LOCATION, ORIGIN,
    REFERER, SET_COOKIE,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router, middleware};
use corlith_core::{Error, Result, msg};
use corlith_http::cookie::{self, CookieSpec};
use corlith_http::csrf::constant_time_eq;
use corlith_http::headers::{X_INERTIA, X_INERTIA_LOCATION, X_XSRF_TOKEN, XSRF_COOKIE};
use corlith_http::session::{self, MemoryStore, SessionConfig};
use corlith_http::url::Origin;
use corlith_http::vite::Vite;
use corlith_http::{
    BaseUrl, DocumentLanguage, HttpError, Inertia, InertiaConfig, PageCatalogue, Props,
    SecurityConfig, SharedProps, static_assets,
};
use corlith_i18n::{Additions, Messages, Scope};
use corlith_kernel::governance::{Actor, accounts};
use corlith_kernel::tools::OperatorKey;
use corlith_kernel::{ASSET_PATH, App, FRONTEND_ENTRY, Input};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot};
use tower::ServiceExt as _;
use tower_sessions::cookie::SameSite;

use super::answers::{
    self, Administrator, Answers, DATABASE_FILE, DATABASE_URL, LANGUAGES, MAIL_TRANSPORT,
};
use super::code::{Caller, Codes, Verdict};
use super::door::{self, Again, Hosts};
use super::{Begun, work};
use crate::Environment;

/// The cookie of the browser that gave the code.
pub const HOLDER_COOKIE: &str = "corlith_setup";
/// Where the setup is.
const SETUP: &str = "/setup";
/// The largest body it reads.
const BODY_LIMIT: usize = 64 * 1024;
/// What the page stack takes for its own address. The real one differs from browser to browser,
/// and [`Front`] has compared it before.
const INSIDE: &str = "http://localhost";

/// How long the browser that sets the site up is silent before another may take over without it.
pub const SILENCE: Duration = Duration::from_secs(15 * 60);
/// How often it is looked whether anybody still sets the site up.
const LOOK: Duration = Duration::from_secs(30);

/// The steps, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Language,
    Database,
    Site,
    Mail,
    Start,
    Administrator,
}

impl Step {
    const ALL: [Self; 6] = [
        Self::Language,
        Self::Database,
        Self::Site,
        Self::Mail,
        Self::Start,
        Self::Administrator,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Language => "language",
            Self::Database => "database",
            Self::Site => "site",
            Self::Mail => "mail",
            Self::Start => "start",
            Self::Administrator => "administrator",
        }
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|step| step.name() == name)
    }

    /// Whether it is asked, or given already.
    fn is_asked(self, begun: &Begun) -> bool {
        match self {
            Self::Database => !begun.given.has(DATABASE_URL),
            Self::Mail => !begun.given.has(MAIL_TRANSPORT),
            _ => true,
        }
    }
}

/// The answers so far. They are nowhere but here, and a password never leaves again.
#[derive(Default)]
struct Draft {
    answers: Answers,
    done: Vec<Step>,
}

/// What the interface needs of one language.
struct Interface {
    code: &'static str,
    messages: Messages,
    catalogue: PageCatalogue,
}

/// The finished site's address and the cookies that sign its administrator in.
#[derive(Clone)]
struct HandOver {
    location: String,
    cookies: Vec<HeaderValue>,
}

/// What a page asks the command for.
struct Job {
    answers: Box<Answers>,
    /// Where the browser is.
    origin: Origin,
    peer: SocketAddr,
    reply: oneshot::Sender<Result<HandOver>>,
}

/// Where the browser that sent a request is.
#[derive(Clone)]
struct Sender {
    origin: Option<Origin>,
    peer: SocketAddr,
    /// It came through a proxy.
    forwarded: bool,
}

/// Everything the requests share.
struct Front {
    begun: Begun,
    hosts: Hosts,
    trusted: Vec<corlith_core::settings::IpNetwork>,
    codes: Mutex<Codes>,
    /// The cookie of the one browser that sets the site up.
    holder: Mutex<Option<String>>,
    /// When it was let in or last heard of; before, when the setup opened.
    touched: Mutex<Instant>,
    /// [`SILENCE`], in tests less.
    silence: Duration,
    draft: Mutex<Draft>,
    interfaces: Vec<Interface>,
    jobs: mpsc::Sender<Job>,
    busy: AtomicBool,
    /// There is an account: no code opens anything any more.
    over: AtomicBool,
    /// The pages, for that browser only.
    stack: OnceLock<Router>,
    /// The finished site: whatever still arrives here is its.
    site: OnceLock<Router>,
}

/// The setup, open.
pub struct Open {
    front: Arc<Front>,
    jobs: mpsc::Receiver<Job>,
}

impl std::fmt::Debug for Open {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Open").finish_non_exhaustive()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Open {
    /// Open the setup for whoever gives its code, reached under `hosts` besides addresses.
    pub fn new(begun: Begun, hosts: &[String]) -> Result<Self> {
        Self::with_silence(begun, hosts, SILENCE)
    }

    /// [`Self::new`], where another browser may take over after `silence`.
    pub fn with_silence(begun: Begun, hosts: &[String], silence: Duration) -> Result<Self> {
        let base = begun.given.has("app.base_url");
        let base = base.then_some(begun.draft.app.base_url.as_str());
        let assets = &begun.draft.assets;
        let vite = Vite::from_settings(assets, ASSET_PATH)?;
        let build = static_assets::service(&assets.build_dir);
        let dev_server = assets.dev_server_url.clone();
        let codes = Codes::new();
        begun
            .place
            .write_code(codes.current(Instant::now()).unwrap_or_default())?;
        let bind = begun.draft.http.bind.parse::<SocketAddr>();
        let port = bind.map_or(0, |bind| bind.port());
        let (send, jobs) = mpsc::channel(1);
        let front = Arc::new(Front {
            hosts: Hosts::new(hosts, base, port),
            trusted: begun.draft.http.trusted_proxy_networks(),
            codes: Mutex::new(codes),
            holder: Mutex::default(),
            touched: Mutex::new(Instant::now()),
            silence,
            draft: Mutex::default(),
            interfaces: interfaces(),
            jobs: send,
            busy: AtomicBool::new(false),
            over: AtomicBool::new(false),
            stack: OnceLock::new(),
            site: OnceLock::new(),
            begun,
        });
        let base = BaseUrl::parse(INSIDE)?;
        let inertia = InertiaConfig::new(base.clone(), Arc::new(vite), FRONTEND_ENTRY)
            .with_shared(Arc::new(Shared(Arc::downgrade(&front))));
        let mut security = SecurityConfig::new(base.clone(), dev_server.as_deref());
        security.body_limit = BODY_LIMIT;
        let sessions = session::layer(MemoryStore::default(), &SessionConfig::new(base));
        let routes = Router::new()
            .route(SETUP, get(show))
            .route("/setup/state", get(state))
            .route("/setup/take-over", post(let_another))
            .route("/setup/administrator", post(finish))
            .route("/setup/{step}", post(answer))
            .with_state(Arc::downgrade(&front));
        let pages = corlith_http::stack(routes, Arc::new(inertia), sessions, security.clone())
            .merge(
                Router::new()
                    .route("/interface/{code}/{file}", get(catalogue))
                    .with_state(Arc::downgrade(&front)),
            )
            .nest_service(ASSET_PATH, corlith_http::security::apply(build, security));
        // Set once, here.
        let _ = front.stack.set(pages);
        Ok(Self { front, jobs })
    }

    /// All the port answers with.
    pub fn router(&self) -> Router {
        Router::new()
            .fallback(enter)
            .with_state(Arc::clone(&self.front))
            .layer(middleware::from_fn(corlith_http::pace::keep_pace))
    }

    /// Ends once nobody was let in, and the browser that was did nothing, for `limit`. A site that
    /// is being made is waited for.
    pub fn forgotten(&self, limit: Duration) -> impl Future<Output = ()> + Send + use<> {
        let front = Arc::clone(&self.front);
        async move {
            loop {
                tokio::time::sleep(limit.min(LOOK)).await;
                if front.busy.load(Ordering::Acquire) || front.over.load(Ordering::Acquire) {
                    front.touch();
                }
                if front.untouched() >= limit {
                    return;
                }
                front.withdraw_code(false);
            }
        }
    }

    /// Say in the log where the setup is and what its code is.
    pub fn announce(&self, address: SocketAddr) {
        let ip = address.ip();
        let place = if ip.is_unspecified() {
            format!("port {} of this machine, {SETUP}", address.port())
        } else {
            format!("http://{address}{SETUP}")
        };
        tracing::info!("The site is not set up yet. Open {place} and give the code below.");
        if !ip.is_loopback() {
            tracing::warn!(
                "Other machines can reach the setup. Over plain http the code and the passwords \
                 can be read on the way: use https, an SSH tunnel or a network of your own"
            );
        }
        self.front.tell_code();
    }

    /// Take the code away: nobody is asked for it any more.
    pub fn close(&self) {
        self.front.begun.place.forget_code();
    }

    /// Set the site up when the browser asks for it; ends with the running site, once the browser
    /// was sent there.
    pub async fn work(&mut self, env: &Environment, operator: &OperatorKey) -> Result<App> {
        while let Some(job) = self.jobs.recv().await {
            let begun = &self.front.begun;
            let done = match Box::pin(work::perform(begun, &job.answers, env, operator)).await {
                Ok(done) => done,
                Err(error) => {
                    // Whoever asked may be gone; the log has what went wrong.
                    self.front.busy.store(false, Ordering::Release);
                    let _ = job.reply.send(Err(error));
                    continue;
                }
            };
            tracing::info!(administrator = %done.administrator.username, "the site is set up");
            // No code opens anything from here on, whatever becomes of the rest.
            self.front.over.store(true, Ordering::Release);
            let begun = Box::pin(start(&done, operator, &job)).await;
            return match begun {
                Ok((app, over)) => {
                    let _ = self.front.site.set(app.router());
                    let _ = job.reply.send(Ok(over));
                    Ok(app)
                }
                Err(error) => {
                    let why = Error::invalid("form", msg!("first-run-not-started"));
                    let _ = job.reply.send(Err(why));
                    Err(error)
                }
            };
        }
        Err(Error::internal("the setup was closed"))
    }
}

/// Build the finished site and sign its administrator in.
async fn start(done: &work::Done, operator: &OperatorKey, job: &Job) -> Result<(App, HandOver)> {
    let app = done.env.builder().build().await?;
    let base = BaseUrl::parse(&done.env.settings.app.base_url)?;
    if *base.origin() != job.origin {
        // Cookies of this address are not the site's, and a link would put a token into the
        // history of the browser and the log of whatever answers there.
        return Ok((
            app,
            HandOver::to_login(&base.absolute(corlith_kernel::mail::LOGIN_PATH)),
        ));
    }
    let actor = Actor::operator(operator);
    let id = done.administrator.id;
    let link = accounts::issue_sign_in_link(app.context(), &actor, id, false).await?;
    let signed = sign_in(app.router(), base.origin(), link.token.expose(), job.peer);
    let over = Box::pin(signed).await;
    Ok((app, over))
}

impl HandOver {
    /// To the page `login`: the administrator has just chosen the password.
    fn to_login(login: &str) -> Self {
        Self {
            location: login.to_owned(),
            cookies: Vec::new(),
        }
    }
}

/// Sign in at `site` with the link's `token`; to its login page when that fails.
async fn sign_in(site: Router, origin: &Origin, token: &str, peer: SocketAddr) -> HandOver {
    match Box::pin(use_link(site, origin, token, peer)).await {
        Ok(over) => over,
        Err(error) => {
            tracing::warn!(%error, "could not sign the administrator in");
            HandOver::to_login(corlith_kernel::mail::LOGIN_PATH)
        }
    }
}

/// Use the sign-in link up through the site's own pages, as the browser would.
async fn use_link(
    site: Router,
    origin: &Origin,
    token: &str,
    peer: SocketAddr,
) -> Result<HandOver> {
    let path = format!("{}?token={token}", accounts::SIGN_IN_LINK_PATH);
    let request = |method: Method, path: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, origin.authority())
            .extension(ConnectInfo(peer))
    };
    let page = request(Method::GET, &path)
        .body(Body::empty())
        .map_err(Error::internal)?;
    let page = site.clone().oneshot(page).await.map_err(Error::internal)?;
    let mut sent = HeaderMap::new();
    let cookies = page.headers().get_all(SET_COOKIE).iter();
    let pairs = cookies.filter_map(|cookie| cookie.to_str().ok()?.split(';').next());
    let pairs: Vec<&str> = pairs.collect();
    if let Ok(cookies) = HeaderValue::from_str(&pairs.join("; ")) {
        sent.insert(COOKIE, cookies);
    }
    let xsrf = cookie::get(&sent, XSRF_COOKIE).unwrap_or_default();
    let mut post = request(Method::POST, accounts::SIGN_IN_LINK_PATH)
        .header(ORIGIN, origin.to_string())
        .header(CONTENT_TYPE, "application/json")
        .header(X_XSRF_TOKEN, xsrf);
    if let Some(cookies) = sent.get(COOKIE) {
        post = post.header(COOKIE, cookies);
    }
    let post = post
        .body(Body::from(json!({ "token": token }).to_string()))
        .map_err(Error::internal)?;
    let answer = site.oneshot(post).await.map_err(Error::internal)?;
    let location = answer
        .headers()
        .get(LOCATION)
        .and_then(|location| location.to_str().ok());
    match location {
        Some(location)
            if answer.status().is_redirection()
                && !location.starts_with(accounts::SIGN_IN_LINK_PATH) =>
        {
            Ok(HandOver {
                location: location.to_owned(),
                cookies: answer
                    .headers()
                    .get_all(SET_COOKIE)
                    .iter()
                    .cloned()
                    .collect(),
            })
        }
        _ => Err(Error::internal(format!(
            "the sign-in link was answered with {}",
            answer.status()
        ))),
    }
}

fn interfaces() -> Vec<Interface> {
    let none = Additions::default();
    let build = |(code, _): &(&'static str, &str)| {
        let built = corlith_i18n::client_catalogue(code, false, &none, Scope::Admin);
        Interface {
            code,
            messages: corlith_i18n::messages(code, false, &none),
            catalogue: PageCatalogue {
                href: format!("/interface/{code}/admin.{}.json", built.hash),
                whole: built.hash.clone(),
                hash: built.hash,
                json: Arc::from(built.json),
            },
        }
    };
    LANGUAGES.iter().map(build).collect()
}

/// The language a visitor without a choice gets: the first of theirs the interface has.
fn wanted(headers: &HeaderMap) -> Option<&'static str> {
    let accepted = headers.get(ACCEPT_LANGUAGE)?.to_str().ok()?;
    accepted.split(',').take(16).find_map(|part| {
        let tag = part.split([';', '-']).next()?.trim();
        let known = LANGUAGES
            .iter()
            .find(|(code, _)| code.eq_ignore_ascii_case(tag));
        known.map(|(code, _)| *code)
    })
}

#[derive(Deserialize)]
struct CodeInput {
    #[serde(default)]
    code: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Shown {
    language: String,
    step: String,
}

impl Shown {
    fn of(request: &Request) -> Self {
        let query = Query::<Self>::try_from_uri(request.uri());
        query.map(|Query(shown)| shown).unwrap_or_default()
    }
}

/// Everything that arrives.
async fn enter(State(front): State<Arc<Front>>, request: Request) -> Response {
    if let Some(site) = front.site.get() {
        let Ok(response) = site.clone().oneshot(request).await;
        return response;
    }
    if front.over.load(Ordering::Acquire) {
        return door::not_yet();
    }
    // A name somebody else made point here gets the same as every address without an answer.
    if !front.hosts.knows(request.headers()) {
        return door::not_yet();
    }
    let holds = front.holds(request.headers());
    let is_page = request.uri().path() == SETUP;
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    if request.uri().path() == "/setup/code" && request.method() == Method::POST {
        return front.take_code(request).await;
    }
    if holds {
        return front.serve(request).await;
    }
    if request.headers().contains_key(X_INERTIA) && request.uri().path().starts_with(SETUP) {
        // Another browser has taken over: this one is asked for the code again.
        let mut response = door::plain(StatusCode::CONFLICT, door::NOT_YET);
        let headers = response.headers_mut();
        headers.insert(X_INERTIA_LOCATION, HeaderValue::from_static(SETUP));
        return response;
    }
    if is_page && reads {
        front.let_another_if_silent();
        let interface = front.interface(front.language_of(&request));
        return front.ask(interface, None).await;
    }
    door::not_yet()
}

impl Front {
    fn touch(&self) {
        *locked(&self.touched) = Instant::now();
    }

    fn untouched(&self) -> Duration {
        locked(&self.touched).elapsed()
    }

    /// Make a code for another browser when the one that sets the site up is silent. Not before
    /// somebody asks for the page: until then nobody needs one, and it would only lie in the log.
    fn let_another_if_silent(&self) {
        let silent = locked(&self.holder).is_some()
            && !self.busy.load(Ordering::Acquire)
            && self.untouched() >= self.silence;
        if silent && locked(&self.codes).let_another(false, Instant::now()) {
            tracing::info!("the browser that sets the site up is silent; another may take over");
            self.tell_code();
        }
    }

    /// Take away a code that is over, or with `back` one that is not needed any more.
    fn withdraw_code(&self, back: bool) {
        if locked(&self.codes).withdraw(back, Instant::now()) {
            self.begun.place.forget_code();
        }
    }

    fn tell_code(&self) {
        let code = locked(&self.codes)
            .current(Instant::now())
            .map(str::to_owned);
        let Some(code) = code else {
            return;
        };
        match self.begun.place.write_code(&code) {
            Ok(file) => tracing::info!(file = %file.display(), "Setup code: {code}"),
            Err(error) => {
                tracing::error!(%error, "could not write the setup code");
                tracing::info!("Setup code: {code}");
            }
        }
    }

    /// Whether the request is from the browser that gave the code.
    fn holds(&self, headers: &HeaderMap) -> bool {
        let sent = cookie::get(headers, HOLDER_COOKIE).unwrap_or_default();
        let holds = locked(&self.holder)
            .as_ref()
            .is_some_and(|holder| constant_time_eq(holder.as_bytes(), sent.as_bytes()));
        if holds {
            self.touch();
            self.withdraw_code(true);
        }
        holds
    }

    fn interface(&self, code: &str) -> Option<&Interface> {
        let named = self.interfaces.iter().find(|known| known.code == code);
        named.or_else(|| self.interfaces.first())
    }

    fn language_of(&self, request: &Request) -> &'static str {
        let shown = Shown::of(request).language;
        let named = LANGUAGES.iter().find(|(code, _)| *code == shown);
        let named = named.map(|(code, _)| *code);
        named.or_else(|| wanted(request.headers())).unwrap_or("en")
    }

    /// The page that asks for the code.
    async fn ask(&self, interface: Option<&Interface>, again: Option<Again>) -> Response {
        let Some(interface) = interface else {
            return door::not_yet();
        };
        let there_is_one = locked(&self.codes).current(Instant::now()).is_some();
        let page = async { door::page(LANGUAGES, interface.code, again, there_is_one) };
        corlith_i18n::within(interface.messages.clone(), page).await
    }

    /// Judge a code; whoever has the right one sets the site up from here on.
    async fn take_code(&self, request: Request) -> Response {
        let Some(origin) = self.hosts.own_origin(request.headers()) else {
            return door::not_ours();
        };
        let peer = peer_of(&request).ip();
        let ip = corlith_kernel::client::client_ip(&self.trusted, peer, request.headers());
        let caller = Caller {
            ip,
            local: peer.to_canonical().is_loopback() && !was_handed_on(request.headers()),
        };
        let language = self.language_of(&request);
        let (parts, body) = request.into_parts();
        let Ok(bytes) = axum::body::to_bytes(body, 1024).await else {
            return door::plain(StatusCode::PAYLOAD_TOO_LARGE, "Too long.\n");
        };
        let form = Request::from_parts(parts, Body::from(bytes));
        let code = match Form::<CodeInput>::from_request(form, &()).await {
            Ok(Form(input)) => input.code,
            Err(_) => String::new(),
        };
        let now = Instant::now();
        let verdict = locked(&self.codes).judge(&code, caller, now);
        let again = match verdict {
            Verdict::Right => {
                tracing::info!(client = %ip, "the setup code was given, and is used up");
                self.begun.place.forget_code();
                return self.let_in(language, &origin);
            }
            Verdict::Wrong => Again::Wrong,
            Verdict::WrongAndNew => {
                tracing::warn!("too many wrong setup codes; there is a new one");
                self.tell_code();
                Again::New
            }
            Verdict::Wait(wait) => Again::Wait(wait),
        };
        if !matches!(verdict, Verdict::Wait(_)) {
            let untold = locked(&self.codes).tell(now);
            if let Some(untold) = untold {
                tracing::warn!(client = %ip, untold, "a wrong setup code");
            }
        }
        self.ask(self.interface(language), Some(again)).await
    }

    /// Make the browser at `origin` the one that sets the site up.
    fn let_in(&self, language: &str, origin: &Origin) -> Response {
        let mut secret = [0_u8; 32];
        rand::fill(&mut secret);
        let secret = hex::encode(secret);
        *locked(&self.holder) = Some(secret.clone());
        self.touch();
        let mut draft = locked(&self.draft);
        if draft.answers.language.is_empty() {
            language.clone_into(&mut draft.answers.language);
        }
        drop(draft);
        let spec = CookieSpec {
            secure: origin.is_https(),
            http_only: true,
        };
        let mut holder = cookie::build(HOLDER_COOKIE, &secret, spec);
        holder.set_same_site(SameSite::Strict);
        let mut response = door::plain(StatusCode::SEE_OTHER, "");
        let headers = response.headers_mut();
        headers.insert(LOCATION, HeaderValue::from_static(SETUP));
        cookie::set(headers, &holder);
        response
    }

    /// The pages, for the browser that gave the code.
    async fn serve(&self, mut request: Request) -> Response {
        let path = request.uri().path();
        let ours = path == SETUP
            || path.starts_with("/setup/")
            || path.starts_with("/interface/")
            || path.starts_with(&format!("{ASSET_PATH}/"));
        let (Some(pages), true) = (self.stack.get(), ours) else {
            return door::not_yet();
        };
        let origin = self.hosts.own_origin(request.headers());
        let reads = matches!(*request.method(), Method::GET | Method::HEAD);
        if !reads && origin.is_none() {
            return door::not_ours();
        }
        let peer = peer_of(&request);
        let forwarded = was_handed_on(request.headers());
        request.extensions_mut().insert(Sender {
            origin,
            peer,
            forwarded,
        });
        // Compared above; inside, every browser is at the one address the pages know.
        let step = back(request.headers());
        let headers = request.headers_mut();
        if headers.remove(ORIGIN).is_some() {
            headers.insert(ORIGIN, HeaderValue::from_static(INSIDE));
        }
        headers.remove(REFERER);
        if let Ok(step) = HeaderValue::from_str(&format!("{INSIDE}{step}")) {
            headers.insert(REFERER, step);
        }
        let code = locked(&self.draft).answers.language.clone();
        let Some(interface) = self.interface(&code) else {
            return door::not_yet();
        };
        request.extensions_mut().insert(interface.catalogue.clone());
        request
            .extensions_mut()
            .insert(DocumentLanguage::new(interface.code, false));
        let served = pages.clone().oneshot(request);
        let Ok(mut response) = corlith_i18n::within(interface.messages.clone(), served).await;
        if !response.headers().contains_key(CACHE_CONTROL) {
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        }
        if let Some(over) = response.extensions_mut().remove::<HandOver>() {
            leave(&mut response, over);
        }
        response
    }

    /// The step to show: `wanted` when everything before it is answered, else the first that is
    /// not.
    fn step(&self, wanted: &str) -> Step {
        let draft = locked(&self.draft);
        let asked = Step::ALL
            .into_iter()
            .filter(|step| step.is_asked(&self.begun));
        let mut last = Step::Administrator;
        for step in asked {
            last = step;
            if step.name() == wanted || !draft.done.contains(&step) {
                break;
            }
        }
        last
    }
}

/// The site's cookies in the place of the setup's own.
fn leave(response: &mut Response, over: HandOver) {
    let headers = response.headers_mut();
    headers.remove(SET_COOKIE);
    for site in over.cookies {
        headers.append(SET_COOKIE, site);
    }
    let spec = CookieSpec {
        secure: false,
        http_only: true,
    };
    cookie::set(headers, &cookie::removal(HOLDER_COOKIE, spec));
    // The next request is the site's, which listens on the same port.
    headers.insert(CONNECTION, HeaderValue::from_static("close"));
}

/// Whether a proxy says that it handed the request on.
fn was_handed_on(headers: &HeaderMap) -> bool {
    let signs = [
        corlith_kernel::client::FORWARDED_FOR,
        corlith_kernel::client::FORWARDED,
        "x-forwarded-proto",
        "x-forwarded-host",
        "x-real-ip",
        "via",
    ];
    signs.iter().any(|name| headers.contains_key(*name))
}

fn peer_of(request: &Request) -> SocketAddr {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>();
    peer.map_or((Ipv4Addr::UNSPECIFIED, 0).into(), |ConnectInfo(peer)| *peer)
}

/// The page of the setup a request came from: where a mistake is shown.
fn back(headers: &HeaderMap) -> String {
    let referer = headers.get(REFERER).and_then(|value| value.to_str().ok());
    let step = referer
        .and_then(|referer| referer.split_once("?step="))
        .and_then(|(_, step)| Step::named(step));
    step.map_or_else(
        || SETUP.to_owned(),
        |step| format!("{SETUP}?step={}", step.name()),
    )
}

type Pages = State<std::sync::Weak<Front>>;

/// What every page shares; there is no account and no site yet.
struct Shared(std::sync::Weak<Front>);

#[async_trait]
impl SharedProps for Shared {
    async fn shared(&self, _parts: &Parts) -> Result<Map<String, Value>> {
        let front = open(&self.0)?;
        let draft = locked(&front.draft);
        let code = draft.answers.language.as_str();
        let language =
            |(code, name): &(&str, &str)| json!({ "code": code, "name": name, "dir": "ltr" });
        let enabled: Vec<Value> = LANGUAGES.iter().map(language).collect();
        let name = LANGUAGES.iter().find(|(known, _)| *known == code);
        let shared = json!({
            "site": { "name": corlith_core::brand::NAME, "account_links": false },
            "auth": { "user": null, "roles": [], "permissions": [], "is_admin": false },
            "menu": [],
            "language": {
                "code": code,
                "name": name.map(|(_, name)| *name),
                "dir": "ltr",
                "source": "default",
                "default": code,
                "enabled": enabled,
            },
        });
        match shared {
            Value::Object(shared) => Ok(shared),
            _ => Ok(Map::new()),
        }
    }
}

fn open(front: &std::sync::Weak<Front>) -> Result<Arc<Front>> {
    front
        .upgrade()
        .ok_or_else(|| Error::internal("the setup is over"))
}

/// `GET /setup`: one step.
async fn show(
    State(front): Pages,
    Extension(sender): Extension<Sender>,
    Query(shown): Query<Shown>,
    inertia: Inertia,
) -> std::result::Result<Response, HttpError> {
    let front = open(&front)?;
    let step = front.step(&shown.step);
    let browser = browser_origin(inertia.parts());
    let (steps, answers) = {
        let draft = locked(&front.draft);
        let asked = Step::ALL
            .into_iter()
            .filter(|step| step.is_asked(&front.begun));
        let steps: Vec<Value> = asked
            .map(|step| json!({ "name": step.name(), "done": draft.done.contains(&step) }))
            .collect();
        (steps, front.said(&draft, step, &sender, browser.as_ref()))
    };
    let exposed = browser.is_some_and(|browser| {
        let authority = browser.authority();
        let host = authority
            .rsplit_once(':')
            .map_or(authority.as_str(), |(host, _)| host);
        !browser.is_https()
            && !corlith_core::settings::is_loopback_host(host.trim_matches(['[', ']']))
    });
    let props = Props::new()
        .value("step", step.name())
        .value("steps", steps)
        .value("answers", answers)
        .value("busy", front.busy.load(Ordering::Acquire))
        .value("exposed", exposed)
        .value("take_over", locked(&front.codes).is_asked(Instant::now()));
    inertia.render("Setup/Index", props).await
}

/// Where the browser is, of a page it opened: `Origin` comes only with a change.
fn browser_origin(parts: &Parts) -> Option<Origin> {
    let host = parts.headers.get(HOST)?.to_str().ok()?;
    let https = parts
        .headers
        .get("x-forwarded-proto")
        .is_some_and(|scheme| scheme == "https");
    Origin::parse(&format!(
        "{}://{host}",
        if https { "https" } else { "http" }
    ))
}

impl Front {
    /// The answers of `step` as the form shows them, or what is suggested. Never a password: only
    /// whether there is one.
    fn said(&self, draft: &Draft, step: Step, sender: &Sender, browser: Option<&Origin>) -> Value {
        let or = |answer: &str, ordinary: &str| {
            if answer.is_empty() { ordinary } else { answer }.to_owned()
        };
        let answers = &draft.answers;
        match step {
            Step::Language => json!({ "language": or(&answers.language, "en") }),
            Step::Database => {
                let database = &answers.database;
                json!({
                    "kind": or(&database.kind, "sqlite"),
                    "path": or(&database.path, DATABASE_FILE),
                    "host": or(&database.host, "localhost"),
                    "port": database.port,
                    "name": database.name,
                    "user": database.user,
                    "has_password": !database.password.is_empty(),
                })
            }
            Step::Site => {
                let site = &answers.site;
                let here = browser.map(ToString::to_string).unwrap_or_default();
                let reached = if sender.forwarded { "proxy" } else { "direct" };
                let proxy = if sender.forwarded {
                    sender.peer.ip().to_canonical().to_string()
                } else {
                    String::new()
                };
                let asked = |key| !self.begun.given.has(key);
                json!({
                    "name": site.name,
                    "address": or(&site.address, &here),
                    "insecure": site.insecure,
                    "time_zone": site.time_zone,
                    "reached": or(&site.reached, reached),
                    "proxy": or(&site.proxy, &proxy),
                    "asks": {
                        "name": asked("app.name"),
                        "address": asked("app.base_url"),
                        "proxy": self.begun.asks_for_proxy(),
                    },
                })
            }
            Step::Mail => {
                let mail = &answers.mail;
                json!({
                    "transport": or(&mail.transport, "later"),
                    "host": mail.host,
                    "port": mail.port,
                    "tls": or(&mail.tls, "start_tls"),
                    "username": mail.username,
                    "from": mail.from,
                    "has_password": !mail.password.is_empty(),
                })
            }
            Step::Start => json!({ "start": or(&answers.start, "empty") }),
            Step::Administrator => json!({
                "username": answers.administrator.username,
                "email": answers.administrator.email,
            }),
        }
    }

    /// Take the answers of one step, checked.
    async fn take(&self, step: Step, input: &Input) -> Result<()> {
        let mut answers = locked(&self.draft).answers.clone();
        match step {
            Step::Language => {
                let input: LanguageInput = input.parse()?;
                answers::language_problems(&input.language).into_result()?;
                answers.language = input.language;
            }
            Step::Database => {
                let mut input: answers::Database = input.parse()?;
                let before = &answers.database;
                // Kept for the server it was given for, and never sent to another.
                let same = (&input.kind, &input.host, &input.port, &input.user)
                    == (&before.kind, &before.host, &before.port, &before.user);
                if input.password.is_empty() && same {
                    input.password.clone_from(&before.password);
                }
                let mut settings = self.begun.draft.database.clone();
                settings.url = input.url()?;
                let run = self.begun.place.run()?;
                work::free(work::look(&settings, run.as_deref()).await?)?;
                answers.database = input;
            }
            Step::Site => {
                let input: answers::Site = input.parse()?;
                input.problems(&self.begun).into_result()?;
                answers.site = input;
            }
            Step::Mail => {
                let mut input: answers::Mail = input.parse()?;
                let before = &answers.mail;
                let same = (&input.host, &input.port, &input.username)
                    == (&before.host, &before.port, &before.username);
                if input.password.is_empty() && same {
                    input.password.clone_from(&before.password);
                }
                input.problems().into_result()?;
                answers.mail = input;
            }
            Step::Start => {
                let input: StartInput = input.parse()?;
                answers::start_problems(&input.start).into_result()?;
                answers.start = input.start;
            }
            // Taken by `finish`.
            Step::Administrator => return Err(Error::not_found("page")),
        }
        let mut draft = locked(&self.draft);
        draft.answers = answers;
        if !draft.done.contains(&step) {
            draft.done.push(step);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct LanguageInput {
    language: String,
}

#[derive(Deserialize)]
struct StartInput {
    start: String,
}

/// `POST /setup/{step}`.
async fn answer(
    State(front): Pages,
    Path(step): Path<String>,
    inertia: Inertia,
    input: Input,
) -> std::result::Result<Response, HttpError> {
    let front = open(&front)?;
    let step = Step::named(&step)
        .filter(|step| step.is_asked(&front.begun))
        .ok_or_else(|| Error::not_found("page"))?;
    refuse_busy(front.busy.load(Ordering::Acquire))?;
    front.take(step, &input).await?;
    Ok(inertia.redirect(SETUP))
}

fn refuse_busy(busy: bool) -> Result<()> {
    if busy {
        return Err(Error::invalid("form", msg!("first-run-busy")));
    }
    Ok(())
}

/// `POST /setup/administrator`: the last step, and setting the site up.
async fn finish(
    State(front): Pages,
    Extension(sender): Extension<Sender>,
    inertia: Inertia,
    input: Input,
) -> std::result::Result<Response, HttpError> {
    let front = open(&front)?;
    let administrator: Administrator = input.parse()?;
    administrator.problems().into_result()?;
    let Some(origin) = sender.origin else {
        return Err(HttpError::Csrf);
    };
    if front.step(Step::Administrator.name()) != Step::Administrator {
        return Ok(inertia.redirect(SETUP));
    }
    let answers = {
        let mut draft = locked(&front.draft);
        draft.answers.administrator = Administrator {
            password: String::new(),
            ..administrator.clone()
        };
        Answers {
            administrator,
            ..draft.answers.clone()
        }
    };
    refuse_busy(front.busy.swap(true, Ordering::AcqRel))?;
    let (reply, answered) = oneshot::channel();
    let job = Job {
        answers: Box::new(answers),
        origin,
        peer: sender.peer,
        reply,
    };
    if front.jobs.try_send(job).is_err() {
        front.busy.store(false, Ordering::Release);
        return Err(Error::internal("nobody sets the site up").into());
    }
    // Whether or not this browser waits, the work goes on to its end.
    let over = answered
        .await
        .map_err(|_| Error::internal("the setup was stopped"))??;
    let mut response = inertia.location(&over.location);
    response.extensions_mut().insert(over);
    Ok(response)
}

/// `POST /setup/take-over`: a code for another browser, on the server as the first one was. It is
/// not shown here: whoever has it must be able to read the server's log or files.
async fn let_another(
    State(front): Pages,
    headers: HeaderMap,
    inertia: Inertia,
) -> std::result::Result<Response, HttpError> {
    let front = open(&front)?;
    refuse_busy(front.busy.load(Ordering::Acquire))?;
    if locked(&front.codes).let_another(true, Instant::now()) {
        tracing::info!("another browser may take over the setup, for some minutes");
        front.tell_code();
    }
    Ok(inertia.redirect(&back(&headers)))
}

/// `GET /setup/state`: whether the site is still being set up, for a page that waits.
async fn state(State(front): Pages) -> std::result::Result<Response, HttpError> {
    let front = open(&front)?;
    let busy = front.busy.load(Ordering::Acquire);
    Ok(Json(json!({ "busy": busy })).into_response())
}

/// The interface's messages, as the site serves them.
async fn catalogue(State(front): Pages, Path((code, file)): Path<(String, String)>) -> Response {
    let Some(front) = front.upgrade() else {
        return door::not_yet();
    };
    let asked = format!("/interface/{code}/{file}");
    let found = front
        .interfaces
        .iter()
        .find(|known| known.catalogue.href == asked);
    let Some(interface) = found else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let json = interface.catalogue.json.to_string();
    let mut response = (StatusCode::OK, json).into_response();
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use corlith_core::settings::Given;

    fn opened(dir: &std::path::Path) -> Open {
        let build = dir.join("build");
        std::fs::create_dir_all(build.join(".vite")).expect("a folder");
        let manifest = r#"{"src/main.tsx":{"file":"main.js","src":"src/main.tsx","isEntry":true}}"#;
        std::fs::write(build.join(".vite/manifest.json"), manifest).expect("a manifest");
        let path = |path: &std::path::Path| toml::Value::String(path.display().to_string());
        let given = Given::text(&format!(
            "[plugins]\ndir = {}\n[assets]\nbuild_dir = {}\n",
            path(&dir.join("plugins")),
            path(&build)
        ));
        let begun = Begun::new(given, &dir.join("corlith.toml")).expect("begins");
        Open::new(begun, &[]).expect("opens")
    }

    fn code_of(open: &Open) -> String {
        let codes = locked(&open.front.codes);
        codes.current(Instant::now()).expect("a code").to_owned()
    }

    async fn ask(open: &Open) -> Response {
        let request = Request::builder().uri(SETUP).header(HOST, "127.0.0.1");
        let request = request.body(Body::empty()).expect("a request");
        let Ok(answer) = open.router().oneshot(request).await;
        answer
    }

    async fn give(open: &Open, code: &str) -> Response {
        let request = Request::builder()
            .method(Method::POST)
            .uri("/setup/code")
            .header(HOST, "127.0.0.1")
            .header(ORIGIN, "http://127.0.0.1")
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(format!("code={code}")))
            .expect("a request");
        let Ok(answer) = open.router().oneshot(request).await;
        answer
    }

    /// Between the first account and the site's own answers, and when the site does not start.
    #[tokio::test]
    async fn no_code_is_taken_once_there_is_an_account() {
        let dir = tempfile::tempdir().expect("a folder");
        let open = opened(dir.path());
        assert_eq!(ask(&open).await.status(), StatusCode::OK);
        open.front.over.store(true, Ordering::Release);
        let asked = ask(&open).await;
        assert_eq!(asked.status(), StatusCode::SERVICE_UNAVAILABLE);
        let code = code_of(&open);
        let given = give(&open, &code).await;
        assert_eq!(given.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(given.headers().get(SET_COOKIE).is_none());
        assert!(locked(&open.front.holder).is_none());
        // It was the right one: only the account is in its way.
        open.front.over.store(false, Ordering::Release);
        let given = give(&open, &code).await;
        assert_eq!(given.status(), StatusCode::SEE_OTHER);
    }

    #[tokio::test]
    async fn a_site_that_does_not_take_the_link_is_signed_in_to_by_hand() {
        let origin = Origin::parse("http://127.0.0.1").expect("an origin");
        let peer = (Ipv4Addr::LOCALHOST, 1).into();
        let over = sign_in(Router::new(), &origin, "token", peer).await;
        assert_eq!(over.location, "/login");
        assert!(over.cookies.is_empty());
    }

    /// BN5: strangers who ask for the page do not keep it open, the browser that was let in does,
    /// and so does a site that is being made.
    #[tokio::test]
    async fn a_setup_nobody_touches_ends() {
        let dir = tempfile::tempdir().expect("a folder");
        let open = opened(dir.path());
        let limit = Duration::from_millis(400);
        let stranger = async {
            give(&open, "wrong").await;
            loop {
                ask(&open).await;
                tokio::time::sleep(limit / 8).await;
            }
        };
        tokio::select! {
            () = stranger => {}
            ended = tokio::time::timeout(limit * 20, open.forgotten(limit)) => {
                ended.expect("it ends");
            }
        }

        let entered = give(&open, &code_of(&open)).await;
        let cookie = entered.headers().get(SET_COOKIE).expect("a cookie");
        let cookie = cookie.to_str().expect("text").split(';').next();
        let cookie = HeaderValue::from_str(cookie.expect("a pair")).expect("a value");
        let headers = HeaderMap::from_iter([(COOKIE, cookie)]);
        let holder = async {
            loop {
                assert!(open.front.holds(&headers));
                tokio::time::sleep(limit / 8).await;
            }
        };
        tokio::select! {
            () = holder => {}
            () = open.forgotten(limit) => panic!("it is in use"),
            () = tokio::time::sleep(limit * 4) => {}
        }
        open.front.busy.store(true, Ordering::Release);
        let working = tokio::time::timeout(limit * 4, open.forgotten(limit)).await;
        working.expect_err("a site is being made");
    }
}
