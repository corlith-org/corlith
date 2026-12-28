//! Interface translation on a running site: the framework's catalogues (`corlith-i18n`), the
//! packages' and the site's own overrides, put together per language.
//!
//! * [`InterfaceService::built`] gives, per language, the server's [`Messages`] and the
//!   browser's catalogues (public and admin, each also without the wording only some pages
//!   show), built
//!   once per state of the overrides and packages and kept in memory.
//! * [`enter`] runs a request with its language's messages as the task's current ones (every
//!   [`corlith_core::Text`] serialised in the request is written in that language) and gives
//!   the page its catalogue ([`PageCatalogue`]: the admin's under `/admin`, else the public one;
//!   what only some pages show, as the designer's wording or that of an account's sign-in
//!   security, goes to those pages only: [`wants_whole`]; the page's version names the whole
//!   for every page, so visits between the two go on without a full page load).
//! * [`router`] serves `/interface/<language>/<public|admin>.<hash>.json`, content-addressed
//!   and cached for a year (an address whose hash is no longer current is answered with the
//!   current catalogue, whole, not stored).
//! * **Overrides** are configuration (`interface.overrides.<language key>`, [`OverridesSchema`]),
//!   changed through the authority gate by holders of the restricted [`INTERFACE_OVERRIDE`]
//!   ([`save_overrides`], audited [`OVERRIDES_UPDATE`]); each is checked as hostile input
//!   (`corlith_i18n::check_override`).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use corlith_cache::CacheBin;
use corlith_core::{Error, Result, ValidationErrors, msg};
use corlith_entity::{ConfigSchema, ConfigStore};
use corlith_http::PageCatalogue;
use corlith_i18n::{Additions, Checked, ClientCatalogue, Messages, Scope};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::context::AppContext;
use crate::governance::{Actor, Target as AuditTarget};

/// Who may override the interface's wording (restricted: the wording of warnings and
/// confirmations is part of what keeps people safe).
pub const INTERFACE_OVERRIDE: &str = "interface.override";
/// The audit action of a change of overrides.
pub const OVERRIDES_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::INTERFACE_OVERRIDES_UPDATE;
/// The configuration documents of overrides: `interface.overrides.<language key>`.
pub const OVERRIDES_PREFIX: &str = "interface.overrides.";
/// Where the browser's catalogues are served.
pub const CATALOGUE_PATH: &str = "/interface";

/// The overrides of one language: message id → its text (Fluent pattern syntax).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overrides {
    #[serde(default)]
    pub messages: BTreeMap<String, String>,
}

/// The configuration document holding `code`'s overrides.
pub fn overrides_document(code: &str) -> String {
    format!("{OVERRIDES_PREFIX}{}", code.replace('-', "_"))
}

/// What one language's interface is built from and gives.
#[derive(Debug)]
pub struct Built {
    pub messages: Messages,
    /// The public one, whole.
    pub public: ClientCatalogue,
    /// The public one without what only some pages show
    /// ([`corlith_i18n::PUBLIC_PAGE_PREFIXES`]).
    pub public_pages: ClientCatalogue,
    /// The admin's, whole.
    pub admin: ClientCatalogue,
    /// The admin's without what only some pages show ([`corlith_i18n::ADMIN_PAGE_PREFIXES`]).
    pub admin_pages: ClientCatalogue,
    public_json: Arc<str>,
    public_pages_json: Arc<str>,
    admin_json: Arc<str>,
    admin_pages_json: Arc<str>,
}

impl Built {
    /// The browser's catalogue of `scope` (admin, or public for anything else).
    pub fn catalogue(&self, scope: Scope) -> (&ClientCatalogue, &Arc<str>) {
        match scope {
            Scope::Admin => (&self.admin, &self.admin_json),
            _ => (&self.public, &self.public_json),
        }
    }

    /// The catalogue of `scope` without what only some pages show.
    fn without_own(&self, scope: Scope) -> (&ClientCatalogue, &Arc<str>) {
        match scope {
            Scope::Admin => (&self.admin_pages, &self.admin_pages_json),
            _ => (&self.public_pages, &self.public_pages_json),
        }
    }

    /// The catalogue of `language` the page at `path` is answered with. The address alone decides,
    /// never what the browser already has: so a page kept by a cache is right for everybody.
    fn for_page(&self, language: &str, admin: bool, path: &str) -> PageCatalogue {
        let scope = if admin { Scope::Admin } else { Scope::Public };
        let (whole, whole_json) = self.catalogue(scope);
        let (catalogue, json) = if wants_whole(path) {
            (whole, whole_json)
        } else {
            self.without_own(scope)
        };
        PageCatalogue {
            href: format!(
                "{CATALOGUE_PATH}/{language}/{}.{}.json",
                scope.as_str(),
                catalogue.hash
            ),
            hash: catalogue.hash.clone(),
            whole: whole.hash.clone(),
            json: Arc::clone(json),
        }
    }

    /// The catalogue of `scope` named by `hash`; the whole current one for any other hash.
    fn named(&self, scope: Scope, hash: &str) -> (&ClientCatalogue, &Arc<str>) {
        let without = self.without_own(scope);
        if without.0.hash == hash {
            return without;
        }
        self.catalogue(scope)
    }
}

/// Per language: the fingerprint of what it was built from, and what was built.
type BuiltByLanguage = HashMap<String, (String, Arc<Built>)>;

/// The site's interface: what is built per language, kept until what it is built from changes.
#[derive(Debug, Clone)]
pub struct InterfaceService {
    config: ConfigStore,
    bin: CacheBin,
    built: Arc<Mutex<BuiltByLanguage>>,
    /// The packages' catalogues and the running versions they were read from: one value,
    /// replaced whole (thirty-first review X2).
    packages: Arc<Mutex<PackageState>>,
    /// Held across a whole sync — compare, load, store — so two syncs never interleave.
    syncing: Arc<tokio::sync::Mutex<()>>,
    /// The longest one load of the packages' catalogues may take, in milliseconds
    /// ([`LOAD_TIMEOUT`]; a test may shorten it).
    load_timeout_ms: Arc<std::sync::atomic::AtomicU64>,
    #[cfg(any(test, feature = "testing"))]
    pause: Pause,
}

/// The longest one load of the packages' catalogues may take before the sync gives up and keeps
/// what it had (thirty-second review Y7): a hung load never holds the next sync back for good.
pub const LOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// The longest a request waits for a load of the packages' catalogues it started
/// ([`InterfaceService::sync_packages_for_request`]).
pub const REQUEST_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// The packages' checked catalogues, `(language, catalogue)`, and the running package
/// versions they were read from (`None`: set directly, compared with nothing).
#[derive(Debug, Default)]
struct PackageState {
    identities: Option<String>,
    catalogues: Vec<(String, Checked)>,
}

/// Where the packages' catalogues come from: the plugin manager, or a test's own.
#[async_trait::async_trait]
pub trait PackageSource: Send + Sync {
    /// The running package versions, as one string that changes whenever they do.
    fn running_identities(&self) -> String;
    /// The running packages' catalogues, `(package, language, source)`.
    async fn catalogues(&self) -> Vec<(String, String, String)>;
}

#[async_trait::async_trait]
impl PackageSource for crate::plugins::Plugins {
    fn running_identities(&self) -> String {
        crate::plugins::Plugins::running_identities(self)
    }

    async fn catalogues(&self) -> Vec<(String, String, String)> {
        crate::plugins::Plugins::catalogues(self).await
    }
}

/// The points of a catalogue sync a test may hold it at.
#[cfg(any(test, feature = "testing"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPoint {
    /// The catalogues were read, nothing is stored yet.
    Loaded,
    /// The catalogues were stored.
    Stored,
}

/// A test's hold on catalogue syncs: called at each [`SyncPoint`].
#[cfg(any(test, feature = "testing"))]
pub type PauseAt = Arc<
    dyn Fn(SyncPoint) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

#[cfg(any(test, feature = "testing"))]
#[derive(Clone, Default)]
struct Pause(Arc<std::sync::OnceLock<PauseAt>>);

#[cfg(any(test, feature = "testing"))]
impl std::fmt::Debug for Pause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pause")
    }
}

#[cfg(any(test, feature = "testing"))]
async fn pause(at: &Pause, point: SyncPoint) {
    if let Some(hold) = at.0.get() {
        hold(point).await;
    }
}

impl InterfaceService {
    pub(crate) fn new(config: ConfigStore, bin: CacheBin) -> Self {
        Self {
            config,
            bin,
            built: Arc::default(),
            packages: Arc::default(),
            syncing: Arc::default(),
            load_timeout_ms: Arc::new(std::sync::atomic::AtomicU64::new(
                u64::try_from(LOAD_TIMEOUT.as_millis()).unwrap_or(u64::MAX),
            )),
            #[cfg(any(test, feature = "testing"))]
            pause: Pause::default(),
        }
    }

    /// Shorten the longest a load of the packages' catalogues may take (tests only).
    #[cfg(any(test, feature = "testing"))]
    pub fn set_load_timeout(&self, timeout: std::time::Duration) {
        self.load_timeout_ms.store(
            u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
            std::sync::atomic::Ordering::SeqCst,
        );
    }

    /// Hold every later catalogue sync at its [`SyncPoint`]s with `at` (tests only).
    #[cfg(any(test, feature = "testing"))]
    pub fn pause_syncs_at(&self, at: PauseAt) {
        let _ = self.pause.0.set(at);
    }

    /// Replace the packages' catalogues (checked when the packages were installed, and again
    /// here: `(language, source)` per package id). The next sync reads them again.
    pub fn set_packages(&self, catalogues: &[(String, String, String)]) {
        self.store(None, catalogues);
    }

    /// Store `catalogues`, read when the running versions were `identities`, as one value.
    fn store(&self, identities: Option<String>, catalogues: &[(String, String, String)]) {
        let mut checked = Vec::new();
        for (package, language, source) in catalogues {
            match corlith_i18n::check_package(package, source) {
                Ok(catalogue) => checked.push((language.clone(), catalogue)),
                Err(problems) => {
                    tracing::warn!(
                        package,
                        language,
                        ?problems,
                        "a package's catalogue is not used"
                    );
                }
            }
        }
        *self.packages.lock().unwrap_or_else(PoisonError::into_inner) = PackageState {
            identities,
            catalogues: checked,
        };
        self.built
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// The running versions the stored catalogues were read from.
    pub fn known(&self) -> Option<String> {
        self.packages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .identities
            .clone()
    }

    /// Read the running packages' catalogues again when the running versions changed.
    ///
    /// Compare, load and store are one step (thirty-first review X2): a sync holds
    /// [`syncing`](Self::syncing) throughout, compares again under it, and stores the
    /// catalogues together with the versions read before loading them; catalogues newer than
    /// their recorded versions are only read once more.
    ///
    /// **Never waits for another sync** (thirty-second review Y7): while one loads, every other
    /// request goes on with the catalogues already stored (the change shows on a later
    /// request), so one slow load does not stall every page. A load that takes longer than
    /// [`LOAD_TIMEOUT`] is given up: what was stored stays, and the next request tries again.
    pub async fn sync_packages(&self, plugins: &dyn PackageSource) {
        if self.known().as_deref() == Some(plugins.running_identities().as_str()) {
            return;
        }
        let Ok(_one) = self.syncing.try_lock() else {
            return;
        };
        let identities = plugins.running_identities();
        if self.known().as_deref() == Some(identities.as_str()) {
            return;
        }
        let timeout = std::time::Duration::from_millis(
            self.load_timeout_ms
                .load(std::sync::atomic::Ordering::SeqCst),
        );
        let Ok(catalogues) = tokio::time::timeout(timeout, plugins.catalogues()).await else {
            tracing::warn!(
                ?timeout,
                "loading the packages' catalogues took too long; the stored ones stay"
            );
            return;
        };
        #[cfg(any(test, feature = "testing"))]
        pause(&self.pause, SyncPoint::Loaded).await;
        self.store(Some(identities), &catalogues);
        #[cfg(any(test, feature = "testing"))]
        pause(&self.pause, SyncPoint::Stored).await;
    }

    /// [`sync_packages`](Self::sync_packages) for a request (thirty-third review Z13): the
    /// sync runs in a task of its own, and the request waits for it at most [`REQUEST_WAIT`],
    /// then goes on while the load finishes (within [`LOAD_TIMEOUT`]). One slow load no longer
    /// holds the request that started it. Whether the stored catalogues are then the running
    /// packages' (`false`: the request uses the core wording only, never a removed package's,
    /// and checks nothing against them: thirty-fourth review AA11; see
    /// [`packages_for_request`](Self::packages_for_request)).
    pub async fn sync_packages_for_request(&self, plugins: Arc<dyn PackageSource>) -> bool {
        let running = plugins.running_identities();
        if self.known().as_deref() == Some(running.as_str()) {
            return true;
        }
        let this = self.clone();
        let sync = tokio::spawn(async move { this.sync_packages(plugins.as_ref()).await });
        if tokio::time::timeout(REQUEST_WAIT, sync).await.is_err() {
            tracing::debug!(
                "the packages' catalogues are still loading; this request uses the core wording"
            );
        }
        self.current(&running)
    }

    /// Whether the stored catalogues were read from `running`, or were never read from any
    /// running packages (none yet, or set directly): either way they hold no removed package's
    /// wording.
    fn current(&self, running: &str) -> bool {
        self.known().is_none_or(|known| known == running)
    }

    /// The packages' catalogues a request may use: the stored ones when they are the running
    /// packages' (`current`, from [`sync_packages_for_request`](Self::sync_packages_for_request)),
    /// none otherwise (thirty-fourth review AA11).
    pub fn packages_for_request(&self, current: bool) -> Vec<(String, Checked)> {
        if current { self.packages() } else { Vec::new() }
    }

    /// The stored catalogues if they are those of the packages `plugins` runs now, none
    /// otherwise (for a page listing the packages' wording after the request's sync).
    pub fn packages_running(&self, plugins: &dyn PackageSource) -> Vec<(String, Checked)> {
        self.packages_for_request(self.current(&plugins.running_identities()))
    }

    /// The packages' checked catalogues, `(language, catalogue)`.
    pub fn packages(&self) -> Vec<(String, Checked)> {
        self.packages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .catalogues
            .clone()
    }

    /// The overrides of `code` as stored (none when the document is missing or malformed).
    async fn load(config: &ConfigStore, code: &str) -> Result<Overrides> {
        Ok(match config.get(&overrides_document(code)).await? {
            Some(value) => serde_json::from_value(value).unwrap_or_else(|error| {
                tracing::error!(%error, code, "the stored interface overrides are malformed");
                Overrides::default()
            }),
            None => Overrides::default(),
        })
    }

    /// The overrides of `code`, cached until their document changes.
    pub async fn overrides(&self, code: &str) -> Result<Overrides> {
        let document = overrides_document(code);
        let cached = self
            .bin
            .get_or_compute_json(&document, || async {
                Ok(corlith_cache::Computed::value(
                    Self::load(&self.config, code).await?,
                    vec![corlith_cache::Tag::config(&document)?],
                ))
            })
            .await;
        match cached {
            Ok(Some(overrides)) => Ok(overrides),
            Ok(None) => Self::load(&self.config, code).await,
            Err(error) => {
                tracing::warn!(%error, "the cache failed; reading the overrides directly");
                Self::load(&self.config, code).await
            }
        }
    }

    /// `code`'s interface (written right to left when `rtl`).
    pub async fn built(&self, code: &str, rtl: bool) -> Result<Arc<Built>> {
        self.build(code, rtl, self.packages()).await
    }

    /// `code`'s interface for a request: with the packages' wording only when the stored
    /// catalogues are the running packages' (`current`), the core wording otherwise
    /// (thirty-fourth review AA11).
    pub async fn built_for_request(
        &self,
        code: &str,
        rtl: bool,
        current: bool,
    ) -> Result<Arc<Built>> {
        self.build(code, rtl, self.packages_for_request(current))
            .await
    }

    async fn build(
        &self,
        code: &str,
        rtl: bool,
        packages: Vec<(String, Checked)>,
    ) -> Result<Arc<Built>> {
        let own = self.overrides(code).await?;
        let english = if code == corlith_i18n::ENGLISH {
            Overrides::default()
        } else {
            self.overrides(corlith_i18n::ENGLISH).await?
        };
        let fingerprint = {
            let mut digest = Sha256::new();
            digest.update(serde_json::to_vec(&(&own, &english, rtl)).unwrap_or_default());
            for (language, checked) in &packages {
                digest.update(language.as_bytes());
                digest.update(checked.resource.source().as_bytes());
            }
            hex::encode(digest.finalize())
        };
        if let Some((known, built)) = self
            .built
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(code)
            && *known == fingerprint
        {
            return Ok(Arc::clone(built));
        }
        let known = corlith_i18n::overridable(&packages);
        let mut overrides = Vec::new();
        for (language, set) in [(corlith_i18n::ENGLISH, &english), (code, &own)] {
            for (id, text) in &set.messages {
                match corlith_i18n::check_override(id, text, &known) {
                    Ok(checked) => overrides.push((language.to_owned(), checked)),
                    Err(problems) => {
                        tracing::warn!(id, language, ?problems, "an override is not used");
                    }
                }
            }
        }
        let additions = Additions {
            packages,
            overrides,
        };
        let public = corlith_i18n::client_catalogue(code, rtl, &additions, Scope::Public);
        let admin = corlith_i18n::client_catalogue(code, rtl, &additions, Scope::Admin);
        let public_pages = public.without(corlith_i18n::PUBLIC_PAGE_PREFIXES);
        let admin_pages = admin.without(corlith_i18n::ADMIN_PAGE_PREFIXES);
        let built = Arc::new(Built {
            messages: corlith_i18n::messages(code, rtl, &additions),
            public_json: Arc::from(public.json.as_str()),
            public_pages_json: Arc::from(public_pages.json.as_str()),
            admin_json: Arc::from(admin.json.as_str()),
            admin_pages_json: Arc::from(admin_pages.json.as_str()),
            public,
            public_pages,
            admin,
            admin_pages,
        });
        self.built
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(code.to_owned(), (fingerprint, Arc::clone(&built)));
        Ok(built)
    }
}

impl InterfaceService {
    /// The server's messages of `code` (written right to left when `rtl`): English when they
    /// cannot be built (logged).
    pub async fn messages(&self, code: &str, rtl: bool) -> Messages {
        match self.built(code, rtl).await {
            Ok(built) => built.messages.clone(),
            Err(error) => {
                tracing::warn!(%error, "could not build the interface's messages; using English");
                corlith_i18n::english().clone()
            }
        }
    }
}

/// Run `work` in `language` without a page: its messages are the task's current ones and the
/// language itself is [`super::translation::current`] (what [`enter`] does for a page, without
/// the page's catalogue). The web API answers inside it once it has decided its language.
pub async fn within<F: std::future::Future>(
    ctx: &AppContext,
    language: super::RequestLanguage,
    work: F,
) -> F::Output {
    let current = ctx
        .interface
        .sync_packages_for_request(Arc::clone(&ctx.plugins) as Arc<dyn PackageSource>)
        .await;
    let rtl = language.direction == super::Direction::Rtl;
    let messages = match ctx
        .interface
        .built_for_request(&language.code, rtl, current)
        .await
    {
        Ok(built) => built.messages.clone(),
        Err(error) => {
            tracing::warn!(%error, "could not build the interface's messages; using English");
            corlith_i18n::english().clone()
        }
    };
    corlith_i18n::within(messages, super::translation::within(language, work)).await
}

/// Whether `path` (without a language prefix) is an admin page: it is shown with the admin's
/// catalogue. A plugin's pages (`/plugins/<id>/…`) are admin pages served outside `/admin`
/// (their component, `Admin/Plugins/Page`, is shown in the admin's shell).
pub fn admin_path(path: &str) -> bool {
    path == "/admin" || path.starts_with("/admin/") || path.starts_with("/plugins/")
}

/// Whether the page at `path` may be the Page Designer's: `design` is a part of its address.
fn designer_path(path: &str) -> bool {
    path.starts_with("/admin/") && path.split('/').any(|part| part == "design")
}

/// Whether the page at `path` (without a language prefix) shows wording its scope's other pages
/// do not, so that it is sent the whole catalogue: the Page Designer, an account's sign-in
/// security on the site and in the administration, image renditions, a listing's form and the
/// links to a preview.
pub fn wants_whole(path: &str) -> bool {
    let under = |page: &str| {
        path.strip_prefix(page)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    designer_path(path)
        || under("/account/security")
        || under("/admin/account/security")
        || under("/admin/media/renditions")
        || path.starts_with("/admin/listings/")
        || (path.starts_with("/admin/content/")
            && path.split('/').any(|part| part == "share-links"))
}

/// Run `request` (the rest of it, `next`) in `language`: its messages are the task's current
/// ones (with the language itself as [`super::translation::current`]), and the page gets its
/// catalogue ([`PageCatalogue`]: the admin's for `admin` pages).
pub async fn enter(
    ctx: &AppContext,
    language: super::RequestLanguage,
    admin: bool,
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let rtl = language.direction == super::Direction::Rtl;
    // Whether or not a package is installed now: after the last one is removed, its
    // catalogues must go too (thirtieth review; the running versions are compared first, so
    // this reads nothing while they are unchanged).
    let current = ctx
        .interface
        .sync_packages_for_request(Arc::clone(&ctx.plugins) as Arc<dyn PackageSource>)
        .await;
    let messages = match ctx
        .interface
        .built_for_request(&language.code, rtl, current)
        .await
    {
        Ok(built) => {
            let catalogue = built.for_page(&language.code, admin, request.uri().path());
            request.extensions_mut().insert(catalogue);
            built.messages.clone()
        }
        Err(error) => {
            tracing::warn!(%error, "could not build the interface's messages; using English");
            corlith_i18n::english().clone()
        }
    };
    corlith_i18n::within(
        messages,
        super::translation::within(language, next.run(request)),
    )
    .await
}

/// `GET /interface/<language>/<scope>.<hash>.json`.
async fn catalogue(
    State(ctx): State<AppContext>,
    Path((code, file)): Path<(String, String)>,
) -> Response {
    let Some((scope, hash)) = file
        .strip_suffix(".json")
        .and_then(|stem| stem.split_once('.'))
        .and_then(|(scope, hash)| Some((Scope::parse(scope)?, hash)))
        .filter(|(scope, _)| *scope != Scope::Server)
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(settings) = ctx.languages.settings().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Some(language) = settings.enabled().find(|language| language.code == code) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // As every page does: never an old package's wording at its old address, `immutable`
    // (thirty-first review X2).
    let current = ctx
        .interface
        .sync_packages_for_request(Arc::clone(&ctx.plugins) as Arc<dyn PackageSource>)
        .await;
    let built = match ctx
        .interface
        .built_for_request(
            &language.code,
            language.direction == super::Direction::Rtl,
            current,
        )
        .await
    {
        Ok(built) => built,
        Err(error) => {
            tracing::warn!(%error, "could not build a catalogue");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let (current, json) = built.named(scope, hash);
    let mut response = (StatusCode::OK, json.to_string()).into_response();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static(if current.hash == hash {
            "public, max-age=31536000, immutable"
        } else {
            "no-store"
        }),
    );
    response
}

/// The catalogues' routes (outside the session layer, like the frontend's own assets).
pub fn router(ctx: AppContext) -> Router {
    Router::new()
        .route(
            &format!("{CATALOGUE_PATH}/{{code}}/{{file}}"),
            get(catalogue),
        )
        .with_state(ctx)
}

/// Problems of `overrides` (keyed `messages.<id>`).
pub fn problems(ctx_packages: &[(String, Checked)], overrides: &Overrides) -> ValidationErrors {
    let known = corlith_i18n::overridable(ctx_packages);
    let mut errors = ValidationErrors::new();
    if overrides.messages.len() > corlith_i18n::MAX_OVERRIDES {
        errors.add(
            "messages",
            msg!(
                "interface-too-many-overrides",
                limit = corlith_i18n::MAX_OVERRIDES
            ),
        );
    }
    for (id, text) in &overrides.messages {
        if let Err(found) = corlith_i18n::check_override(id, text, &known) {
            for problem in found {
                errors.add(format!("messages.{id}"), problem);
            }
        }
    }
    errors
}

/// What a change of overrides from `stored` to `changed` must have checked: all of them while
/// the running packages' catalogues are `current`; otherwise (a load still running) the
/// overrides it adds or alters only, with the count of the whole set — an override it leaves as
/// it was was checked when it was stored (thirty-fifth review AB10).
fn to_check(stored: &Overrides, changed: &Overrides, current: bool) -> Overrides {
    if current {
        return changed.clone();
    }
    let mut checked = Overrides {
        messages: changed
            .messages
            .iter()
            .filter(|(id, text)| stored.messages.get(*id) != Some(*text))
            .map(|(id, text)| (id.clone(), text.clone()))
            .collect(),
    };
    // The cap on how many there may be is the whole set's.
    if changed.messages.len() > corlith_i18n::MAX_OVERRIDES {
        checked = changed.clone();
    }
    checked
}

/// Store `code`'s overrides as `actor` (who needs [`INTERFACE_OVERRIDE`] and a step-up), under
/// the authority gate's lock, audited [`OVERRIDES_UPDATE`] with the overrides before and after.
/// An empty set removes the document.
pub async fn save_overrides(
    ctx: &AppContext,
    actor: &Actor,
    code: &str,
    overrides: Overrides,
) -> Result<()> {
    update_overrides(ctx, actor, code, |stored| *stored = overrides).await
}

/// Change one of `code`'s overrides as `actor`, like [`save_overrides`]: message `id` gets
/// `text`, or loses its override when `text` is `None`. The stored set is read under the lock,
/// so a change made meanwhile (on this instance or another) is neither lost nor restored
/// (seventeenth review H13).
pub async fn change_override(
    ctx: &AppContext,
    actor: &Actor,
    code: &str,
    id: &str,
    text: Option<String>,
) -> Result<()> {
    update_overrides(ctx, actor, code, |stored| match text {
        Some(text) => {
            stored.messages.insert(id.to_owned(), text);
        }
        None => {
            stored.messages.remove(id);
        }
    })
    .await
}

/// Read `code`'s overrides under the gate's lock, apply `change`, check and store the result.
pub(super) async fn update_overrides(
    ctx: &AppContext,
    actor: &Actor,
    code: &str,
    change: impl FnOnce(&mut Overrides),
) -> Result<()> {
    // The wording of sign-in, step-up and account mail is what keeps people safe: not on a
    // session alone (seventeenth review H3).
    crate::governance::require_step_up(actor)?;
    let document = overrides_document(code);
    let lock = ctx.governance.lock().await?;
    lock.require(actor, INTERFACE_OVERRIDE).await?;
    // The languages are read under the lock too (from the store, not this process's cache):
    // one removed meanwhile gets no overrides.
    let config = ctx.config.on(lock.db());
    let settings = super::LanguageService::load(&config).await?;
    if settings.language(code).is_none() {
        return Err(Error::invalid(
            "language",
            msg!("interface-unknown-language"),
        ));
    }
    let before = config.get(&document).await?;
    let mut overrides = match &before {
        Some(value) => serde_json::from_value(value.clone()).map_err(Error::internal)?,
        None => Overrides::default(),
    };
    let stored = overrides.clone();
    change(&mut overrides);
    // Checked against the packages running now (this process may not have read them since
    // another instance changed them); while their catalogues are still loading after the
    // one-second wait (`REQUEST_WAIT`), against the core wording only — never a removed
    // package's (thirty-fourth review AA11) — and then only what this change adds or alters, so
    // a stored override of a package's message does not refuse every other change until the
    // load ends (thirty-fifth review AB10).
    let current = ctx
        .interface
        .sync_packages_for_request(Arc::clone(&ctx.plugins) as Arc<dyn PackageSource>)
        .await;
    problems(
        &ctx.interface.packages_for_request(current),
        &to_check(&stored, &overrides, current),
    )
    .into_result()?;
    let after = if overrides.messages.is_empty() {
        config.delete(&document).await?;
        Value::Null
    } else {
        let value = serde_json::to_value(&overrides).map_err(Error::internal)?;
        config.set(&document, &value).await?;
        value
    };
    drop(config);
    lock.record(
        actor,
        OVERRIDES_UPDATE,
        AuditTarget::config(&document),
        json!({ "before": before, "after": after }),
    )
    .await?;
    lock.release().await?;
    if let Err(error) = ctx
        .cache
        .invalidate_tags(&[corlith_cache::Tag::config(&document)?])
        .await
    {
        tracing::warn!(%error, "could not invalidate the cached overrides");
    }
    Ok(())
}

/// The schema of `interface.overrides.<language key>`, checked on import: exactly
/// [`Overrides`], every override passing the checks of a typed one.
///
/// It holds the packages' catalogues only, never the service: the configuration store holds its
/// schemas, and a schema holding the store back would keep both alive after the application.
#[derive(Debug, Clone, Default)]
pub struct OverridesSchema {
    packages: Arc<Mutex<PackageState>>,
}

impl OverridesSchema {
    pub(crate) fn new(service: &InterfaceService) -> Self {
        Self {
            packages: Arc::clone(&service.packages),
        }
    }
}

impl ConfigSchema for OverridesSchema {
    fn prefix(&self) -> &str {
        "interface."
    }

    /// Overrides name message ids, never a subtype.
    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    /// Overrides are already the wording of one language: nothing in them is translated again.
    fn translatable(&self, _name: &str, _data: &Value) -> Vec<corlith_entity::TranslatableText> {
        Vec::new()
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        let key = name.strip_prefix(OVERRIDES_PREFIX).unwrap_or_default();
        if key.is_empty() || key.contains('.') {
            errors.add("", msg!("config-unknown-document"));
            return errors;
        }
        match serde_json::from_value::<Overrides>(data.clone()) {
            Ok(overrides) => {
                let packages = self
                    .packages
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .catalogues
                    .clone();
                problems(&packages, &overrides)
            }
            Err(error) => {
                errors.add("", format!("{error}"));
                errors
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thirty-fifth review AB10: while a load of the packages' catalogues runs, a stored
    /// override of a package's message (unknown to the core wording) refused every change. Only
    /// what a change adds or alters is checked then; everything once the load is done.
    #[test]
    fn while_a_load_runs_only_what_a_change_alters_is_checked() {
        let set = |pairs: &[(&str, &str)]| Overrides {
            messages: pairs
                .iter()
                .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
                .collect(),
        };
        let stored = set(&[("pkg-acme-hello", "Hi")]);
        let changed = set(&[("pkg-acme-hello", "Hi"), ("common-save", "Keep")]);
        assert!(
            !problems(&[], &changed).is_empty(),
            "the package message is unknown"
        );
        let checked = to_check(&stored, &changed, false);
        assert_eq!(checked, set(&[("common-save", "Keep")]));
        assert!(problems(&[], &checked).is_empty(), "the change is accepted");
        assert_eq!(to_check(&stored, &changed, true), changed);
        // A changed override of the package's message is still checked (and refused).
        let altered = set(&[("pkg-acme-hello", "Hello")]);
        assert!(!problems(&[], &to_check(&stored, &altered, false)).is_empty());
    }

    #[test]
    fn documents_and_admin_paths() {
        assert_eq!(overrides_document("pt-br"), "interface.overrides.pt_br");
        assert!(admin_path("/admin") && admin_path("/admin/content"));
        assert!(!admin_path("/administrator") && !admin_path("/"));
        assert!(admin_path("/plugins/hello/") && admin_path("/plugins/hello/page"));
        assert!(!admin_path("/pluginsx") && !admin_path("/plugins"));
    }

    #[test]
    fn the_schema_checks_overrides_as_typed_ones() {
        let schema = OverridesSchema::default();
        let good = json!({ "messages": { "common-save": "Keep" } });
        assert!(
            schema
                .validate("interface.overrides.fr", &good, None)
                .is_empty()
        );
        for bad in [
            json!({ "messages": { "common-save": "<b>Keep</b>" } }),
            json!({ "messages": { "common-save": "Keep\u{202e}" } }),
            json!({ "messages": { "nope": "x" } }),
            json!({ "messages": { "common-save": "{ common-cancel }" } }),
            json!({ "messages": {}, "path": "/x" }),
        ] {
            assert!(
                !schema
                    .validate("interface.overrides.fr", &bad, None)
                    .is_empty(),
                "{bad}"
            );
        }
        assert!(!schema.validate("interface.other", &good, None).is_empty());
        assert!(
            !schema
                .validate("interface.overrides.a.b", &good, None)
                .is_empty()
        );
    }
}
