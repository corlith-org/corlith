//! [`App`] and [`AppBuilder`]: assemble modules, services and the HTTP stack.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use corlith_ai::{AssistantConfig, ModelGateway, ModelProvider, PluginAssistant};
use corlith_auth::{
    AccessService, AuthConfig, GateMint, PasswordHashing, RoleService, ThrottleConfig, UserService,
};
use corlith_core::settings::ModelUser;
use corlith_core::{Error, HookBus, PermissionRegistry, Result, Settings};
use corlith_db::Db;
use corlith_db::schema::Migration;
use corlith_entity::{
    ConfigStore, DbEntityStorage, EntityService, EntityTypeRegistry, FieldTypeRegistry, KvStore,
    SubtypeStore,
};
use corlith_http::inertia::RootTemplate;
use corlith_http::session::{self, MemoryStore, SessionConfig};
use corlith_http::vite::Vite;
use corlith_http::{BaseUrl, HttpError, InertiaConfig, SecurityConfig, static_assets};
use corlith_plugin::InstallPolicy;
use serde_json::json;
use tokio::task::JoinHandle;

use crate::access::EntityAccess;
use crate::body_limit::{self, BodyLimits};
use crate::context::{AppContext, HookOwner, Services};
use crate::governance::{self, Governance};
use crate::host::KernelHost;
use crate::jobs::{self, JobDeclarations, JobSystem, JobsModule, KERNEL_PRODUCER};
use crate::mail::{self, MailModule, MailService, MailWiring};
use crate::menu::MenuRegistry;
use crate::module::{Module, Registrar, order_modules};
use crate::pages::{self, CacheModule, PageCache};
use crate::plugins::{DEFAULT_WATCH_INTERVAL, PluginWiring, Plugins};
use crate::principal;
use crate::routes;
use crate::shared::KernelSharedProps;
use crate::ssr::{self, ServerRendering};
use crate::system::{AuthModule, EntityModule, SystemModule};

/// Vite entry point of the admin frontend.
pub const FRONTEND_ENTRY: &str = "src/main.tsx";
/// URL prefix the frontend build is served under.
pub const ASSET_PATH: &str = "/build";
/// The assistant's references: the plugin author guide and the manifest reference
/// (`docs/plugins/`).
pub fn default_assistant_config() -> AssistantConfig {
    AssistantConfig::new(
        crate::docs::AUTHORING_GUIDE,
        crate::docs::MANIFEST_REFERENCE,
    )
}

/// The plugin assistant as the application configures it from `ai` settings (default
/// references), or `None` when the provider it asks is not configured. Needs no database, and
/// counts no tokens: it is the operator's, on the command line.
pub fn assistant_from_settings(settings: &Settings) -> Result<Option<PluginAssistant>> {
    let models = ModelGateway::open(
        &settings.ai,
        ModelUser::PluginAssistant,
        None,
        Arc::new(corlith_ai::Unmetered),
    )?;
    Ok(models.map(|models| crate::assistant::plugin_assistant(models, default_assistant_config())))
}

/// Path of the health check: 200 when the database answers, 503 otherwise. Served outside
/// the session and CSRF layers so probes never create sessions.
pub const HEALTH_PATH: &str = "/healthz";

/// What [`AppBuilder::setup`] (and therefore [`AppBuilder::build`]) changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupReport {
    /// Migrations applied by this run, in order.
    pub migrations: Vec<Migration>,
    /// Modules installed for the first time by this run, in dependency order.
    pub installed_modules: Vec<&'static str>,
    /// Reference index rows written, when this run had to build the index (a site
    /// upgraded from before the index existed, or a new one); `None` when it was current.
    pub reference_index: Option<u64>,
}

/// Key/value namespace and key recording that the reference index was built.
const REFERENCE_INDEX_MARKER: (&str, &str) = ("kernel", "reference_index");
/// Bump to rebuild the index everywhere once (when what it records changes).
const REFERENCE_INDEX_VERSION: u64 = 1;

/// Build the entity reference index unless this site already has (idempotent; the
/// marker is written only after a complete rebuild).
async fn ensure_reference_index(ctx: &AppContext) -> Result<Option<u64>> {
    let kv = ctx
        .kv
        .namespace(corlith_core::Identifier::new(REFERENCE_INDEX_MARKER.0)?);
    if kv.get(REFERENCE_INDEX_MARKER.1).await? == Some(json!(REFERENCE_INDEX_VERSION)) {
        return Ok(None);
    }
    let written = ctx.entities.rebuild_reference_index().await?;
    kv.set(REFERENCE_INDEX_MARKER.1, &json!(REFERENCE_INDEX_VERSION))
        .await?;
    tracing::info!(written, "built the entity reference index");
    Ok(Some(written))
}

/// A migrated and installed application without its HTTP stack: what command-line tools
/// need. Created by [`AppBuilder::setup`].
#[derive(Debug)]
pub struct Setup {
    ctx: AppContext,
    report: SetupReport,
    #[cfg(feature = "testing")]
    _plugin_dir: Option<tempfile::TempDir>,
}

impl Setup {
    pub fn context(&self) -> &AppContext {
        &self.ctx
    }

    pub fn report(&self) -> &SetupReport {
        &self.report
    }
}

/// A built application: its context and its router.
#[derive(Debug)]
pub struct App {
    ctx: AppContext,
    router: Router,
    report: SetupReport,
    worker: Option<corlith_jobs::Worker>,
    plugin_watch: Option<JoinHandle<()>>,
    cache_retry: Option<JoinHandle<()>>,
    #[cfg(feature = "testing")]
    _plugin_dir: Option<tempfile::TempDir>,
}

/// How long a server that stops waits for changes whose clients left. With
/// `jobs.shutdown_grace_secs` after it, it stays well below the 90 seconds that
/// `docs/guide/self-hosting.md` has process managers wait.
const FINISHING: std::time::Duration = std::time::Duration::from_secs(20);

impl App {
    pub fn builder(settings: Settings) -> AppBuilder {
        AppBuilder::new(settings)
    }

    pub fn context(&self) -> &AppContext {
        &self.ctx
    }

    /// What building this application migrated and installed.
    pub fn report(&self) -> &SetupReport {
        &self.report
    }

    /// The complete router (cheap to clone).
    pub fn router(&self) -> Router {
        self.router.clone()
    }

    /// Serve on `listener` until the process ends. Client addresses are passed to
    /// handlers (login throttling uses them).
    pub async fn serve(self, listener: tokio::net::TcpListener) -> Result<()> {
        self.serve_with_shutdown(listener, std::future::pending())
            .await
    }

    /// Serve on `listener` until `shutdown` completes, then stop accepting connections
    /// and wait for in-flight requests to finish (graceful shutdown).
    pub async fn serve_with_shutdown<F>(
        mut self,
        listener: tokio::net::TcpListener,
        shutdown: F,
    ) -> Result<()>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        // Around everything else: what was begun is carried out when its client leaves.
        let trusted = self.ctx.settings.http.trusted_proxy_networks();
        let unfinished = corlith_http::finish::Unfinished::new(move |request| {
            let axum::extract::ConnectInfo(peer) = request
                .extensions()
                .get::<axum::extract::ConnectInfo<SocketAddr>>(
            )?;
            let client = crate::client::client_ip(&trusted, peer.ip(), request.headers());
            // Of an IPv6 address its /64, which is one customer's.
            match corlith_media::ClientKey::from_ip(client) {
                corlith_media::ClientKey::Ip(client) => Some(client),
                corlith_media::ClientKey::Unknown => None,
            }
        });
        let served = axum::serve(
            listener,
            self.router
                .clone()
                .layer(axum::middleware::from_fn_with_state(
                    unfinished.clone(),
                    corlith_http::finish::run_to_end,
                ))
                .into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown)
        .await
        .map_err(|error| Error::internal(format!("server: {error}")));
        if tokio::time::timeout(FINISHING, unfinished.finished())
            .await
            .is_err()
        {
            tracing::warn!("requests whose clients left were still running at the stop; cut off");
        }
        // Requests are done: running jobs finish (up to the grace period) or are handed back.
        self.shutdown_workers().await;
        served
    }

    /// Stop this application's job workers and scheduler gracefully: running jobs finish
    /// within `jobs.shutdown_grace_secs`, the rest are handed back (pending again, the
    /// attempt not counted). `None` when no worker was running.
    pub async fn shutdown_workers(&mut self) -> Option<corlith_jobs::ShutdownReport> {
        let worker = self.worker.take()?;
        Some(worker.shutdown().await)
    }

    /// Whether this application runs job workers.
    pub fn has_workers(&self) -> bool {
        self.worker.is_some()
    }
}

impl Drop for App {
    /// An application dropped with its workers running (not shut down first, as `serve` and
    /// `jobs work` do) stops them at once: every running job handler is stopped and its job
    /// handed back, so no handler goes on working with the application's hooks gone
    /// (forty-fourth review AK2).
    fn drop(&mut self) {
        if let Some(worker) = &self.worker {
            worker.cancel();
        }
        for task in [self.cache_retry.take(), self.plugin_watch.take()]
            .into_iter()
            .flatten()
        {
            task.abort();
        }
    }
}

/// Configures and builds an [`App`].
pub struct AppBuilder {
    settings: Settings,
    keep_ledger_key: bool,
    modules: Vec<Arc<dyn Module>>,
    db: Option<Db>,
    memory_sessions: bool,
    cheap_hashing: bool,
    temporary_plugin_dir: bool,
    /// Keep uploaded files in a temporary directory unless one is chosen (`storage.files_dir`);
    /// [`plugins_dir`](Self::plugins_dir) leaves it on.
    temporary_files_dir: bool,
    throttle: ThrottleConfig,
    provider: Option<Arc<dyn ModelProvider>>,
    site_assistant_only: bool,
    assistant_config: Option<AssistantConfig>,
    vite: Option<Vite>,
    body_limit: usize,
    plugin_watch: Option<Duration>,
    plugin_kv_limits: corlith_entity::KvLimits,
    plugin_limits: Option<corlith_plugin::Limits>,
    plugin_clock: Option<Arc<dyn corlith_plugin::Clock>>,
    clock: Option<Arc<dyn corlith_cache::Clock>>,
    outbound: Option<Arc<dyn crate::plugin_outside::Outbound>>,
    search_index: Option<Arc<dyn corlith_search::index::SearchIndex>>,
    plugin_host: Option<HostWrapper>,
    jobs_workers: bool,
    /// Start this process's runner of address and gate follow-ups (tests of the runner and of
    /// carry-outs turn it off, so it cannot take their rows: [`Self::without_follow_up_runner`]).
    follow_up_runner: bool,
    worker_adjust: Option<WorkerAdjust>,
    mail_transport: Option<Arc<dyn corlith_mail::Transport>>,
    /// The deploy to begin before the migrations ([`Self::deploying`]).
    deploying: Option<(governance::Actor, crate::deploy::Begin)>,
    /// A new site's `article` and `page` have a plain body ([`Self::testing`]).
    plain_bodies: bool,
    /// Open a database that says it is a preview's ([`Self::adopting_preview`]).
    adopting_preview: bool,
}

/// Adjusts the job worker's configuration before it starts.
type WorkerAdjust = Box<dyn FnOnce(&mut corlith_jobs::WorkerConfig) + Send>;

/// Wraps the kernel's plugin host (tests: to observe or charge host calls).
type HostWrapper =
    Box<dyn FnOnce(Arc<dyn corlith_plugin::Host>) -> Arc<dyn corlith_plugin::Host> + Send>;

impl std::fmt::Debug for AppBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppBuilder")
            .field(
                "modules",
                &self.modules.iter().map(|m| m.name()).collect::<Vec<_>>(),
            )
            .field("memory_sessions", &self.memory_sessions)
            .finish_non_exhaustive()
    }
}

impl AppBuilder {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            modules: Vec::new(),
            db: None,
            memory_sessions: false,
            cheap_hashing: false,
            keep_ledger_key: false,
            temporary_plugin_dir: false,
            temporary_files_dir: false,
            throttle: ThrottleConfig::default(),
            provider: None,
            site_assistant_only: false,
            assistant_config: None,
            vite: None,
            body_limit: SecurityConfig::DEFAULT_BODY_LIMIT,
            plugin_watch: Some(DEFAULT_WATCH_INTERVAL),
            plugin_kv_limits: crate::host::PLUGIN_KV_LIMITS,
            plugin_limits: None,
            plugin_clock: None,
            clock: None,
            outbound: None,
            search_index: None,
            plugin_host: None,
            jobs_workers: true,
            follow_up_runner: true,
            worker_adjust: None,
            mail_transport: None,
            deploying: None,
            plain_bodies: false,
            adopting_preview: false,
        }
    }

    /// The whole application on `db` (from `#[corlith_db::test]`, any backend): in-memory
    /// sessions, cheap password hashing, a temporary plugin directory, Vite in dev mode and
    /// no AI key. The single entry point of end-to-end tests.
    ///
    /// Its `article` and `page` have a **plain** body (`long_text`), as sites made before
    /// 2026-12-24 have, and tests write strings into it; what a new site gets is
    /// [`Self::new_site_types`].
    #[cfg(feature = "testing")]
    pub fn testing(db: Db) -> Self {
        let mut settings = Settings::default();
        settings.app.environment = corlith_core::Environment::Test;
        // No soak period unless a test asks for one (`plugins.release_age`): upgrades
        // activate at once, as most tests expect.
        settings.plugins.release_age.minimum_hours = 0;
        let mut builder = Self::new(settings).db(db).memory_sessions();
        builder.cheap_hashing = true;
        builder.temporary_plugin_dir = true;
        builder.temporary_files_dir = true;
        builder.vite = Some(Vite::dev("http://localhost:5173"));
        // Tests call `Plugins::refresh` (or set an interval) themselves.
        builder.plugin_watch = None;
        // Tests start workers when they need them (`jobs_workers`), and read the database on
        // every cache read so another instance's invalidation is seen at once.
        builder.jobs_workers = false;
        builder.settings.cache.sync_interval_ms = 0;
        builder.plain_bodies = true;
        builder
    }

    /// The content types a new site gets, in a test: their body holds formatted text.
    #[cfg(feature = "testing")]
    pub fn new_site_types(mut self) -> Self {
        self.plain_bodies = false;
        self
    }

    /// No runner of address and gate follow-ups: what is recorded waits until a test carries
    /// it out itself.
    #[cfg(test)]
    pub(crate) fn without_follow_up_runner(mut self) -> Self {
        self.follow_up_runner = false;
        self
    }

    pub fn module(mut self, module: impl Module) -> Self {
        self.modules.push(Arc::new(module));
        self
    }

    /// Without a `plugins.ledger_key`, use the one kept in the plugin directory; a new site
    /// makes it. What a server and the command line do; off by default.
    pub fn keep_ledger_key(mut self) -> Self {
        self.keep_ledger_key = true;
        self
    }

    /// Use this database instead of connecting with `database` settings.
    pub fn db(mut self, db: Db) -> Self {
        self.db = Some(db);
        self
    }

    /// Keep sessions in memory instead of the database.
    pub fn memory_sessions(mut self) -> Self {
        self.memory_sessions = true;
        self
    }

    /// Keep sessions in the database (the default of [`AppBuilder::new`]; [`testing`](Self::testing)
    /// keeps them in memory). Expired ones are deleted by the `kernel.sessions_cleanup`
    /// schedule.
    pub fn database_sessions(mut self) -> Self {
        self.memory_sessions = false;
        self
    }

    pub fn throttle(mut self, throttle: ThrottleConfig) -> Self {
        self.throttle = throttle;
        self
    }

    /// Whatever model there is, the site-owner assistant alone may ask it: the package assistant
    /// is not there. For a preview that is lent the live site's model (`corlith preview serve
    /// --with-assistant`), whose operator agreed to that one use.
    pub fn model_for_the_site_assistant_only(mut self) -> Self {
        self.site_assistant_only = true;
        self
    }

    /// Model provider for the assistant (overrides `ai.api_key`).
    pub fn model_provider(mut self, provider: Arc<dyn ModelProvider>) -> Self {
        self.provider = Some(provider);
        self
    }

    pub fn assistant_config(mut self, config: AssistantConfig) -> Self {
        self.assistant_config = Some(config);
        self
    }

    /// Keep plugin packages in `dir` (instead of `plugins.dir`, or the temporary directory
    /// of [`testing`](Self::testing)); several instances can share one.
    pub fn plugins_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.settings.plugins.dir = dir.into();
        self.temporary_plugin_dir = false;
        self
    }

    /// Largest accepted request body, in bytes (default
    /// [`SecurityConfig::DEFAULT_BODY_LIMIT`]).
    pub fn body_limit(mut self, bytes: usize) -> Self {
        self.body_limit = bytes;
        self
    }

    /// How often the server checks for plugin changes made by other processes; `None`
    /// checks only before plugin operations and requests.
    pub fn plugin_watch(mut self, interval: Option<Duration>) -> Self {
        self.plugin_watch = interval;
        self
    }

    /// The key/value quota of each plugin (default [`crate::host::PLUGIN_KV_LIMITS`]).
    pub fn plugin_kv_limits(mut self, limits: corlith_entity::KvLimits) -> Self {
        self.plugin_kv_limits = limits;
        self
    }

    /// Plugin admission under test control: these call `limits` and a `clock` (for
    /// example [`corlith_plugin::ManualClock`]) instead of the settings and system time.
    #[cfg(feature = "testing")]
    pub fn plugin_admission(
        mut self,
        limits: corlith_plugin::Limits,
        clock: Arc<dyn corlith_plugin::Clock>,
    ) -> Self {
        self.plugin_limits = Some(limits);
        self.plugin_clock = Some(clock);
        self
    }

    /// Search with `index` in place of the one that fits the database.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn search_index(mut self, index: Arc<dyn corlith_search::index::SearchIndex>) -> Self {
        self.search_index = Some(index);
        self
    }

    /// Requests to other servers under test control: `outbound` in place of the network. The
    /// rules on addresses are checked before it is asked, as always.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn outbound(mut self, outbound: Arc<dyn crate::plugin_outside::Outbound>) -> Self {
        self.outbound = Some(outbound);
        self
    }

    /// The kernel's clock ([`AppContext::clock`]) under test control, for example a
    /// [`corlith_cache::ManualClock`]: the cache's expiry and sync timing, files' times and
    /// listings' times relative to now follow it instead of the system clock.
    #[cfg(feature = "testing")]
    pub fn clock(mut self, clock: Arc<dyn corlith_cache::Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Wrap the plugin host the kernel builds (tests: charge or observe host calls).
    #[cfg(feature = "testing")]
    pub fn plugin_host(
        mut self,
        wrap: impl FnOnce(Arc<dyn corlith_plugin::Host>) -> Arc<dyn corlith_plugin::Host>
        + Send
        + 'static,
    ) -> Self {
        self.plugin_host = Some(Box::new(wrap));
        self
    }

    /// Whether [`build`](Self::build) starts this application's job workers and scheduler
    /// (when `jobs.workers` allows it). On by default; off in [`testing`](Self::testing).
    pub fn jobs_workers(mut self, run: bool) -> Self {
        self.jobs_workers = run;
        self
    }

    /// Adjust the job worker's configuration before it starts (intervals, grace period).
    pub fn worker_config(
        mut self,
        adjust: impl FnOnce(&mut corlith_jobs::WorkerConfig) + Send + 'static,
    ) -> Self {
        self.worker_adjust = Some(Box::new(adjust));
        self
    }

    /// Deliver mail through `transport` instead of the one `[mail]` describes (tests give
    /// the in-memory recorder). Counts as a configured transport: password reset and, when
    /// `accounts.registration` is open, sign-up work.
    pub fn mail_transport(mut self, transport: Arc<dyn corlith_mail::Transport>) -> Self {
        self.mail_transport = Some(transport);
        self
    }

    pub fn vite(mut self, vite: Vite) -> Self {
        self.vite = Some(vite);
        self
    }

    /// Begin a deploy as `actor` before the migrations are applied ([`crate::deploy`]):
    /// maintenance is on before anything of the site changes. On a site that does not have the
    /// tables this needs yet, or whose pending migrations change them, it begins when the deploy
    /// goes on ([`crate::deploy::run`]). A build that fails is recorded as the deploy's failure.
    #[must_use]
    pub fn deploying(mut self, actor: governance::Actor, begin: crate::deploy::Begin) -> Self {
        self.deploying = Some((actor, begin));
        self
    }

    /// Open the site although its database says that it is a preview's, which is otherwise refused:
    /// for the one command that takes that mark off ([`governance::adopt_preview`]).
    pub fn adopting_preview(mut self) -> Self {
        self.adopting_preview = true;
        self
    }

    /// What building this application would do to its database first, changing nothing: what a
    /// check asks before it builds the application, which does it.
    pub async fn waiting(self) -> Result<Waiting> {
        let found: Erased<'_, Result<Waiting>> = Box::pin(self.find_waiting());
        found.await
    }

    async fn find_waiting(self) -> Result<Waiting> {
        let settings = self.settings;
        settings.validate()?;
        let db = match self.db {
            Some(db) => db,
            None => Db::connect(&settings.database).await?,
        };
        let modules = built_in(&Producers::default(), self.plain_bodies, self.modules)?;
        let migrations = migrations_of(&modules);
        db.pending(&migrations).await?;
        let mut waiting = Waiting {
            migrations: pending(&db, &migrations).await?,
            modules: Vec::new(),
        };
        // The table that says which modules are installed may be one of those that wait.
        if waiting.migrations.is_empty() {
            let config = ConfigStore::new(db);
            for module in &modules {
                if config
                    .get(&installed_marker(module.name()))
                    .await?
                    .is_none()
                {
                    waiting.modules.push(module.name().to_owned());
                }
            }
        }
        Ok(waiting)
    }

    /// Adjust the settings before building.
    pub fn settings(mut self, change: impl FnOnce(&mut Settings)) -> Self {
        change(&mut self.settings);
        self
    }

    /// Migrate, register and install, without the HTTP stack (no Vite manifest or session
    /// store needed): for command-line tools.
    pub async fn setup(self) -> Result<Setup> {
        let prepared = self.prepare().await?;
        Ok(Setup {
            ctx: prepared.ctx,
            report: prepared.report,
            #[cfg(feature = "testing")]
            _plugin_dir: prepared.plugin_dir,
        })
    }

    /// Migrate, register, install and assemble the router.
    pub async fn build(mut self) -> Result<App> {
        // Resolve the frontend first: a missing build fails before anything is migrated.
        let vite = match self.vite.take() {
            Some(vite) => vite,
            None => Vite::from_settings(&self.settings.assets, ASSET_PATH)?,
        };
        let memory_sessions = self.memory_sessions;
        let plugin_watch = self.plugin_watch;
        let run_workers = self.jobs_workers;
        let worker_adjust = self.worker_adjust.take();
        let Prepared {
            ctx,
            raw_db,
            owner,
            modules,
            report,
            #[cfg(feature = "testing")]
            plugin_dir,
        } = self.prepare().await?;
        let base_url = BaseUrl::parse(&ctx.settings.app.base_url)?;

        let assembled = routes::assemble(
            modules
                .iter()
                .map(|module| (module.name(), module.routes()))
                .collect(),
        )?;
        // A path no route matches is an alias, a redirect or not found (`crate::paths`); an
        // alias's page is rendered by the routes themselves, re-dispatched without this fallback.
        let direct: Router = assembled
            .clone()
            .fallback(not_found)
            .with_state(ctx.clone());
        let routes = assembled
            .fallback(
                move |State(ctx): State<AppContext>, request: axum::extract::Request| {
                    crate::paths::fallback(ctx, direct.clone(), request)
                },
            )
            .layer(axum::middleware::from_fn_with_state(
                ctx.clone(),
                crate::plugin_data::observe,
            ))
            // What a plugin closed is answered before any page is made.
            .layer(axum::middleware::from_fn_with_state(
                ctx.clone(),
                crate::plugin_visitors::gate::guard,
            ))
            // Inside the session: what plugins may ask about the visitor of this request.
            .layer(axum::middleware::from_fn_with_state(
                ctx.clone(),
                crate::plugin_visitors::receive,
            ))
            // Inside the session: a request that changes something acts as its principal's actor
            // for every service that records without being handed one (thirty-ninth review AF5).
            .layer(axum::middleware::from_fn_with_state(
                ctx.clone(),
                principal::acting_layer,
            ))
            // Inside the session: the admin follows the account's own language choice.
            .layer(axum::middleware::from_fn_with_state(
                ctx.clone(),
                crate::language::resolve::apply_preference,
            ))
            // Inside the session: during maintenance only whoever may use the site then goes on.
            .layer(axum::middleware::from_fn_with_state(
                ctx.clone(),
                crate::maintenance::pages,
            ))
            .layer(axum::middleware::from_fn(body_limit::reject))
            .layer(axum::middleware::from_fn_with_state(
                ctx.clone(),
                crate::client::watch_proxy,
            ))
            .with_state(ctx.clone());

        let mut inertia = InertiaConfig::new(base_url.clone(), Arc::new(vite), FRONTEND_ENTRY)
            .with_template(RootTemplate {
                title: ctx.settings.app.name.clone(),
                ..RootTemplate::default()
            })
            .with_shared(Arc::new(KernelSharedProps::new(ctx.clone())))
            // The site's theme stylesheets on full page loads (`crate::themes::ThemeStyles`).
            .with_styles(Arc::new(crate::themes::ThemeStyles));
        // Every page shown to a signed-in account is kept encrypted in the browser's history, whose
        // key is replaced at every sign-in and sign-out (fiftieth review AQ8, fifty-fifth review
        // AV2). So is a page a package draws (`Admin/Plugins/Page`), whoever is shown it.
        inertia.encrypt_history = base_url.is_secure_context().then_some("Admin/");
        // Server-side rendering of the pages declared with `Routes::page` (public pages
        // only; the admin is never rendered on the server).
        // A preview's pages are rendered in the browser: they are not sent to another service.
        let rendering = if ctx.settings.preview.is_on() {
            None
        } else {
            ServerRendering::from_settings(&ctx.settings.ssr)?
        };
        if let Some(rendering) = &rendering {
            inertia = inertia.with_ssr(rendering.renderer());
        }
        let inertia = Arc::new(inertia);
        let mut security = SecurityConfig::new(
            base_url.clone(),
            ctx.settings.assets.dev_server_url.as_deref(),
        );
        security.body_limit = ctx.body_limit;
        // Images formatted text may show from other hosts (`[text]`, eighth review Y13).
        security.image_hosts = ctx.settings.text.image_hosts.clone();
        let session_config = SessionConfig::new(base_url.clone());
        // The web API shares the session store (cookie access) but none of the page layers.
        let cors = crate::api::plan(&ctx.settings)?;
        // Expired database sessions are deleted by the `kernel.sessions_cleanup` schedule.
        let (router, api) = if memory_sessions {
            let layer = session::layer(MemoryStore::default(), &session_config);
            let api = crate::api::mount(&ctx, cors, layer.clone(), security.clone(), base_url);
            (
                corlith_http::stack(routes, inertia, layer, security.clone()),
                api,
            )
        } else {
            let store = session::store_for_role(&raw_db, owner.as_ref()).await?;
            let layer = session::layer(store, &session_config);
            let api = crate::api::mount(&ctx, cors, layer.clone(), security.clone(), base_url);
            (
                corlith_http::stack(routes, inertia, layer, security.clone()),
                api,
            )
        };
        let assets = corlith_http::security::apply(
            static_assets::service(&ctx.settings.assets.build_dir),
            security.clone(),
        );
        // The interface's catalogues, outside the session layer like the frontend's own assets.
        let catalogues = corlith_http::security::apply(
            crate::language::interface::router(ctx.clone()),
            security.clone(),
        );
        // Theme files, outside the session layer like the frontend's own assets.
        let theme_files = corlith_http::security::apply(
            crate::themes::serve::router(ctx.clone()),
            security.clone(),
        );
        // The sheets of designs, likewise.
        let design_sheets = corlith_http::security::apply(
            crate::design::serve::router(ctx.clone()),
            security.clone(),
        );
        // Where mail programs unsubscribe a reader, and a new sender is confirmed: outside the session and the CSRF check.
        let unsubscribe = corlith_http::security::apply(
            crate::plugin_mail::router(ctx.clone())
                .merge(crate::plugin_outside::senders::router(ctx.clone()))
                .layer(axum::middleware::from_fn_with_state(
                    ctx.clone(),
                    crate::maintenance::outside,
                )),
            security.clone(),
        );
        let health = corlith_http::security::apply(
            Router::new()
                .route(HEALTH_PATH, get(health))
                .with_state(HealthState {
                    db: ctx.db.clone(),
                    cache: ctx.cache.clone(),
                    ctx: ctx.clone(),
                    stored_warnings: crate::warnings::StoredWarnings::default(),
                    rendering,
                    image_work: ctx.media.media().service.image_work().clone(),
                    jobs: ctx.jobs.jobs().clone(),
                }),
            security,
        );
        // Layers apply to the routes present when they are added: the health check and
        // the static assets are merged afterwards so they bypass sessions and CSRF.
        let router = router
            .layer(axum::middleware::from_fn(principal::cache_layer))
            .layer(axum::middleware::from_fn_with_state(
                ctx.clone(),
                crate::plugin_public::webhooks,
            ))
            .merge(api)
            .nest_service(ASSET_PATH, assets)
            .merge(theme_files)
            .merge(design_sheets)
            .merge(catalogues)
            .merge(unsubscribe)
            .merge(health)
            // Outermost: an oversized body is discarded before the limit would reset the
            // connection, and answered with a readable 413 (see `body_limit`).
            .layer(axum::middleware::from_fn_with_state(
                BodyLimits::new(ctx.body_limit),
                body_limit::drain,
            ))
            // Around everything that reads a body, also before anybody knows whether it may be.
            .layer(axum::middleware::from_fn(corlith_http::pace::keep_pace));
        // The request's language is resolved before routing (a `/fr/…` prefix is removed so the
        // routes see `/…`): the router is wrapped as a service, since a router's own layers run
        // after its routing.
        let router = Router::new().fallback_service(
            tower::ServiceBuilder::new()
                .layer(axum::middleware::from_fn_with_state(
                    ctx.clone(),
                    crate::language::resolve::resolve,
                ))
                .service(router),
        );
        let router = if ctx.settings.preview.is_on() {
            let answers = crate::preview::Answers::at(&ctx.settings.app.base_url)?;
            router.layer(axum::middleware::from_fn_with_state(
                answers,
                crate::preview::guard,
            ))
        } else {
            router
        };
        let plugin_watch =
            plugin_watch.map(|period| governance::plugins::spawn_watch(&ctx, period));
        // Pending invalidations are this process's own state: it retries them itself.
        let cache_retry = Some(pages::spawn_pending_retry(
            ctx.cache.clone(),
            pages::PENDING_RETRY_PERIOD,
        ));
        let worker = if run_workers && ctx.settings.jobs.workers {
            Some(ctx.jobs.start_worker_with(|config| {
                if let Some(adjust) = worker_adjust {
                    adjust(config);
                }
            })?)
        } else {
            None
        };

        Ok(App {
            ctx,
            router,
            report,
            worker,
            plugin_watch,
            cache_retry,
            #[cfg(feature = "testing")]
            _plugin_dir: plugin_dir,
        })
    }

    /// The migrations of every module of this application, in the order they are applied, without
    /// a database: the schema this release has.
    pub fn migrations(self) -> Result<Vec<Migration>> {
        Ok(migrations_of(&built_in(
            &Producers::default(),
            self.plain_bodies,
            self.modules,
        )?))
    }

    /// Everything but the HTTP stack. A failure after a deploy began is recorded as the deploy's.
    async fn prepare(self) -> Result<Prepared> {
        let mut unfinished = UnfinishedDeploy::default();
        let prepared: Erased<'_, Result<Prepared>> = Box::pin(self.prepare_after(&mut unfinished));
        match prepared.await {
            Ok(prepared) => Ok(prepared),
            Err(error) => Err(unfinished.failed(error).await),
        }
    }

    async fn prepare_after(self, unfinished: &mut UnfinishedDeploy) -> Result<Prepared> {
        let mut settings = self.settings;
        #[cfg(feature = "testing")]
        let plugin_dir = if self.temporary_plugin_dir || self.temporary_files_dir {
            let dir = tempfile::tempdir().map_err(Error::storage)?;
            if self.temporary_plugin_dir {
                settings.plugins.dir = dir.path().join("plugins");
            }
            // Uploaded files too, unless the test chose a directory: a test that keeps its
            // plugins elsewhere still never writes into the working directory.
            if self.temporary_files_dir
                && settings.storage.files_dir
                    == corlith_core::settings::StorageSettings::default().files_dir
            {
                settings.storage.files_dir = dir.path().join("files");
            }
            Some(dir)
        } else {
            None
        };
        #[cfg(not(feature = "testing"))]
        let _ = (self.temporary_plugin_dir, self.temporary_files_dir);
        settings.validate()?;
        // A bad `[mail]` (plaintext SMTP in production, no host) or sign-up without a way to
        // mail the links stops the start here, before the database is touched.
        mail::plan(&settings, self.mail_transport.is_some())?;
        crate::text::plan(&settings)?;
        // A time that never comes, or a directory the web server serves.
        crate::backup::schedule::plan(&settings)?;
        // `[media]`, and no files directory inside the served static root.
        let mut media_settings = crate::media::plan(&settings)?;
        // `[api] cors_origins` are origins (never `*`).
        crate::api::plan(&settings)?;
        for setting in settings.ignored() {
            tracing::warn!(
                setting,
                "{setting} is set but has no effect (it is not used by Corlith)"
            );
        }

        let explicit = self.db.is_some();
        let db = match self.db {
            Some(db) => db,
            None => Db::connect(&settings.database).await?,
        };
        // Before anything is written: a preview's database is emptied with the preview, so no other
        // site runs on it (seventy-eighth review BS1).
        if !self.adopting_preview {
            crate::preview::refuse_marked(&settings.preview, &db).await?;
        }
        // A hardened site (`database.owner_url`): the schema owner migrates and grants the
        // runtime role its privileges; the application itself runs as `database.url`.
        let owner = match settings.database.owner_url.as_deref() {
            Some(url) if !explicit => {
                let mut owner = settings.database.clone();
                owner.url = url.to_owned();
                owner.max_connections = 2;
                Some(Db::connect(&owner).await?)
            }
            _ => None,
        };
        let producers = Producers::default();
        let modules = built_in(&producers, self.plain_bodies, self.modules)?;
        let migrations = migrations_of(&modules);
        let permissions = Arc::new(PermissionRegistry::new());
        let hashing = if self.cheap_hashing {
            PasswordHashing::with_cost(8, 1, 1)?
        } else {
            PasswordHashing::default()
        };
        // The witness mint of the raw authority layer: made here, bound into the user and
        // role services, and owned by the authority gate (no process-wide claim).
        let mint = GateMint::new();
        let users = mail::with_self_service(UserService::new(
            db.clone(),
            AuthConfig {
                hashing,
                throttle: self.throttle,
            },
        ))
        .bound_to(&mint)?;
        let roles = RoleService::new(db.clone(), Arc::clone(&permissions)).bound_to(&mint)?;
        let access = AccessService::new(db.clone());
        let clock: Arc<dyn corlith_cache::Clock> = self
            .clock
            .clone()
            .unwrap_or_else(|| Arc::new(corlith_cache::SystemClock));
        let governance = Governance::new(
            db.clone(),
            users.clone(),
            roles.clone(),
            access.clone(),
            Arc::clone(&permissions),
            mint,
            Arc::clone(&clock),
        );
        let kv = KvStore::new(db.clone());
        // A deploy begins before anything of the site is changed: with the gate alone, which reads
        // nothing until it is used.
        let deploying = crate::deploy::Deploying {
            asked: self.deploying.is_some(),
            ..crate::deploy::Deploying::default()
        };
        if let Some((actor, begin)) = self.deploying {
            let waiting = pending(&db, &migrations).await?;
            // The tables of the gate and of the key/value store are there as this code knows them.
            let ready = !waiting.iter().any(|migration| {
                [
                    corlith_entity::PROVIDER,
                    corlith_auth::PROVIDER,
                    crate::system::SYSTEM,
                ]
                .iter()
                .any(|provider| {
                    migration
                        .strip_prefix(provider)
                        .is_some_and(|rest| rest.starts_with('/'))
                })
            });
            if ready {
                let deploy = governance::operations::begin_deploy(
                    &governance,
                    &kv,
                    clock.as_ref(),
                    &actor,
                    &begin,
                )
                .await?;
                unfinished.set(Unfinished {
                    governance: governance.clone(),
                    kv: kv.clone(),
                    clock: Arc::clone(&clock),
                    actor: actor.clone(),
                    deploy: deploy.clone(),
                });
                // The other instances have seen it before the first change.
                tokio::time::sleep(crate::maintenance::interval(&settings)).await;
                *deploying
                    .begun
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some(crate::deploy::Begun {
                        actor,
                        deploy,
                        migrations: Vec::new(),
                    });
            }
        }
        let applied = match &owner {
            Some(owner) => {
                let applied = owner.apply(&migrations).await?;
                if let Some(role) = settings.database.runtime_role.as_deref() {
                    owner
                        .harden_runtime_role(&corlith_db::RuntimeRole {
                            name: role,
                            password: None,
                            append_only: crate::harden::APPEND_ONLY,
                        })
                        .await?;
                }
                db.pending(&migrations).await?;
                applied
            }
            // Nothing pending: no DDL at all, so a role without schema privileges starts.
            None if db.pending(&migrations).await? == 0 => Vec::new(),
            None => db.apply(&migrations).await?,
        };
        deploying.applied(&applied);

        let hooks = Arc::new(HookBus::new());
        // Closes the bus if this build fails, or when the application is dropped.
        let hook_owner = HookOwner::new(Arc::clone(&hooks));
        let field_types = Arc::new(FieldTypeRegistry::new());
        let entity_types = Arc::new(EntityTypeRegistry::new());
        let menu = Arc::new(MenuRegistry::default());
        let mut declared: BTreeMap<String, &'static str> = BTreeMap::new();
        let mut declared_jobs: Vec<(&'static str, JobDeclarations)> = Vec::new();
        for module in &modules {
            let mut registrar = Registrar::new(
                module.name(),
                Arc::clone(&hooks),
                Arc::clone(&field_types),
                Arc::clone(&entity_types),
                Arc::clone(&menu),
            );
            module.register(&mut registrar);
            let declarations = registrar.finish()?;
            if !declarations.is_empty() {
                declared_jobs.push((module.name(), declarations));
            }
            for permission in module.permissions() {
                if let Some(owner) = declared.insert(permission.id.clone(), module.name()) {
                    return Err(Error::config(if owner == module.name() {
                        format!(
                            "module `{owner}` declares permission `{}` twice",
                            permission.id
                        )
                    } else {
                        format!(
                            "permission `{}` is declared by both module `{owner}` and module `{}`",
                            permission.id,
                            module.name()
                        )
                    }));
                }
                permissions.register(permission)?;
            }
        }

        let config = ConfigStore::new(db.clone());
        config.register_schema(Arc::new(crate::context::SiteSchema));
        config.register_schema(Arc::new(crate::editorial::SettingsSchema));
        config.register_schema(Arc::new(crate::language::SettingsSchema));
        config.register_schema(Arc::new(crate::listings::ListingSchema));
        config.register_schema(Arc::new(crate::stages::StageSetSchema));
        config.register_schema(Arc::new(crate::search::SettingsSchema));
        config.register_schema(Arc::new(crate::cards::SettingsSchema));
        config.register_schema(Arc::new(crate::films::FilmsSchema));
        config.register_schema(Arc::new(crate::renditions::RenditionsSchema));
        crate::media::start_renditions(&config, &settings, &mut media_settings).await?;
        crate::media::start_films(&config, &settings, &mut media_settings).await?;
        let subtypes = SubtypeStore::new(
            config.clone(),
            Arc::clone(&entity_types),
            Arc::clone(&field_types),
        );
        // What every entity write names is recorded in its own transaction (thirty-second
        // review Y3), by the media module's recorder, bound once media is built below.
        let file_uses = crate::file_uses::EntityUses::default();
        // A subtype change that strips a removed field's values records them as a save would
        // (thirty-third review Z12).
        config.record_entity_writes(Arc::new(file_uses.clone()));
        // What follows a change for the site's addresses, and the content records of every
        // entity write (forty-second review AI3), wait in the change's own transaction and are
        // carried out after it by this process's runner, woken here.
        let follow_ups = crate::paths::FollowUpWake::default();
        let content_records = crate::revisions::ContentRecords {
            wake: follow_ups.clone(),
        };
        // Every entity write moves the shared decision epoch in its own transaction, so no
        // instance serves a plugin decision made before it (fourth review F5).
        let entities = EntityService::with_storage(
            Arc::new(
                DbEntityStorage::recorded(db.clone(), Arc::new(file_uses.clone()))
                    .with_before_commit(Arc::new(content_records.clone()))
                    .with_before_commit(Arc::new(crate::keys::Keys))
                    .with_before_commit(Arc::new(crate::imports::Records))
                    .with_commit_marker(crate::plugins::decision_epoch_bump()),
            ),
            Arc::clone(&hooks),
            subtypes.clone(),
        );
        // Card writes no public page shows move no change counter (`crate::cards`).
        let cards = crate::cards::CardService::new(
            db.clone(),
            Arc::clone(&hooks),
            subtypes.clone(),
            file_uses.clone(),
            content_records,
        );
        users.refold_identifiers().await?;
        // What follows a change through the gate for the site's addresses is recorded with it
        // from the gate's first use on — the permissions synchronised below included — and
        // carried out after it (twenty-fourth review Q1).
        crate::paths::follow_gate_changes(&governance, follow_ups.clone());
        crate::governance::approvals::follow_askers(&governance);
        crate::site_assistant::follow_accounts(&governance);
        crate::editorial::share::follow_makers(
            &governance,
            Arc::clone(&permissions),
            kv.clone(),
            Arc::clone(&clock),
        );
        let entity_access = EntityAccess::new(
            Arc::clone(&hooks),
            Arc::clone(&permissions),
            governance.clone(),
            entities.clone(),
        );
        entity_access.sync_permissions().await?;
        entity_access.register_hooks();

        // The cache, invalidated by entity and subtype changes (hooks, after commit) and by
        // every authority change (inside its transaction).
        let guarded = db.guarded(governance::AUTHORITY_TABLES);
        let (cache, settling) = pages::build(&settings.cache, &guarded, &hooks, &clock)?;
        governance.attach_cache(cache.clone());

        let plugin_kv = KvStore::with_limits(db.clone(), self.plugin_kv_limits);
        let kernel_host = KernelHost::with_access(
            entities.clone(),
            config.clone(),
            plugin_kv.clone(),
            Some(entity_access.clone()),
        );
        let host: Arc<dyn corlith_plugin::Host> = kernel_host.clone();
        let host = match self.plugin_host {
            Some(wrap) => wrap(host),
            None => host,
        };
        // The entity types with public pages, as their modules declare them (a closed type, or
        // one declared twice, fails the build).
        let routed = crate::paths::RoutedTypes::from_modules(&modules)?;
        if self.keep_ledger_key {
            crate::plugins::keep_ledger_key(&mut settings, &db).await?;
            // The same rules as for a key in the settings.
            settings.validate()?;
        }
        // A ledger written before `plugins.ledger_key` was configured is adopted first, once, through
        // the gate (audited); only then is the manager opened with the key.
        let adoption = crate::governance::plugins::adopt_ledger_key_at_startup(
            &governance,
            &db,
            &settings.plugins,
        )
        .await?;
        if settings.database.max_connections < corlith_plugin::Limits::ENOUGH_CONNECTIONS {
            tracing::warn!(
                connections = settings.database.max_connections,
                enough = corlith_plugin::Limits::ENOUGH_CONNECTIONS,
                "database.max_connections is too low to keep a turn at the database for what \
                 administrators ask of plugins: they queue with visitors, though first"
            );
        }
        let plugins = Plugins::open(PluginWiring {
            settings: settings.plugins.clone(),
            db: db.clone(),
            // Compiled code is cached on disk, verified against the plugin state.
            runtime: crate::plugins::cached_runtime(&settings.plugins.dir)?,
            host,
            limits: Some(self.plugin_limits.unwrap_or_else(|| {
                corlith_plugin::Limits::from_settings(&settings.plugins)
                    .sharing_connections(settings.database.max_connections)
            })),
            clock: self.plugin_clock,
            kv_limits: self.plugin_kv_limits,
            hooks: Arc::clone(&hooks),
            permissions: Arc::clone(&permissions),
            hook_policy: crate::plugins::kernel_hook_policy(
                modules.iter().map(|module| module.name()),
                &routed,
            ),
            needs_its_ledger_key: self.keep_ledger_key
                && !settings.plugins.allow_unauthenticated_ledger,
            // Opened under the gate's lock: what an open appends to the ledger is serialized.
            gate: Some(governance.clone()),
        })
        .await?;
        let ledger_adopted = adoption == crate::governance::plugins::StartupAdoption::Adopted;
        // Production without a ledger key and with plugins installed does not start (sixth
        // review W10), unless the operator accepted that explicitly.
        // With a ledger whose key is lost it does start, and the plugins are held: the way out is
        // told in the administration, where an owner looks.
        let key_missing = plugins.ledger_key_missing();
        crate::governance::plugins::check_ledger_key_at_startup(
            &governance,
            &settings,
            plugins.any_package_installed() && !key_missing,
        )
        .await?;

        let assistant_config = self
            .assistant_config
            .unwrap_or_else(default_assistant_config);
        // Each assistant has the way to the provider chosen for it, and to no other.
        let purse = crate::governance::agents::Purse::new(db.clone(), governance.clone());
        let meter: Arc<dyn corlith_ai::TokenMeter> =
            Arc::new(crate::governance::agents::AgentMeter(purse));
        let provider = self.provider;
        let models = |user: ModelUser| {
            ModelGateway::open(&settings.ai, user, provider.clone(), Arc::clone(&meter))
        };
        let site_assistant = if settings.ai.site_assistant {
            models(ModelUser::SiteAssistant)?
        } else {
            None
        }
        .map(|models| Arc::new(crate::site_assistant::SiteAssistantService::new(models)));
        if site_assistant.is_none() {
            // Its page is still there, and says how it is turned on.
            menu.remove_requiring(crate::site_assistant::SITE_ASSISTANT_USE);
        }
        let assistant = if self.site_assistant_only {
            None
        } else {
            models(ModelUser::PluginAssistant)?
        }
        .map(|models| Arc::new(crate::assistant::plugin_assistant(models, assistant_config)));

        let plugins = Arc::new(plugins);
        if ledger_adopted && let Err(error) = crate::plugins::export_ledger_head(&plugins).await {
            tracing::error!(%error, "could not export the publisher ledger head after adopting the key");
        }
        let pages = PageCache::new(
            &cache,
            &settings.cache,
            guarded.clone(),
            Arc::clone(&hooks),
            settling,
        )?;
        // Themes: compiled lazily from the running theme packages (a broken one never stops
        // the start); their configuration documents are checked on import.
        let themes = crate::themes::ThemeService::new(
            config.clone(),
            Arc::clone(&plugins),
            pages.kernel_bin().clone(),
        );
        config.register_schema(Arc::new(crate::themes::DocumentSchema::new(&plugins)));
        config.register_schema(Arc::new(crate::design::site::DocumentSchema));
        // Text formats: checked on every entity save (`entity.validate`), compiled from
        // configuration once the modules are installed.
        let text = crate::text::TextService::new(crate::text::TextWiring {
            settings: settings.text.clone(),
            config: config.clone(),
            subtypes: subtypes.clone(),
            permissions: Arc::clone(&permissions),
            document_cache: pages.kernel_bin().clone(),
            cache: cache.clone(),
            clock: Arc::clone(&clock),
            origin: BaseUrl::parse(&settings.app.base_url)?.origin().to_string(),
            translations: crate::language::configuration::ConfigTranslations::new(
                config.clone(),
                pages.kernel_bin().clone(),
            ),
        })?;
        text.register_hooks(&hooks);
        {
            let text = text.clone();
            governance.on_lock_declare(Arc::new(move |db| {
                let text = text.clone();
                Box::pin(async move { text.declare_from(db).await })
            }));
        }
        // The image renditions in force: the settings file's, else the administration's.
        let renditions = Arc::new(crate::renditions::SiteRenditions::new(
            config.clone(),
            pages.kernel_bin().clone(),
            media_settings.renditions.clone(),
            settings.media.get("renditions").is_some(),
        ));
        // Presentations and entry forms: their documents' schemas, field access and the
        // render trees.
        let display = crate::display::DisplayService::new(crate::display::DisplayWiring {
            config: config.clone(),
            subtypes: subtypes.clone(),
            entities: entities.clone(),
            hooks: Arc::clone(&hooks),
            bin: pages.kernel_bin().clone(),
            renditions: Arc::clone(&renditions),
        });
        // Files and media: file and image fields are checked on every entity save
        // (`entity.validate`), and what each entity write names is recorded in its transaction.
        let media = crate::media::MediaService::build(crate::media::MediaWiring {
            settings: media_settings,
            renditions: Arc::clone(&renditions),
            db: guarded.clone(),
            governance: governance.clone(),
            kv: kv.clone(),
            body_limit: self.body_limit,
            producer: Arc::clone(&producers.media),
            hooks: Arc::clone(&hooks),
            field_types: Arc::clone(&field_types),
            cache: cache.clone(),
            clock: Arc::clone(&clock),
            text: text.clone(),
            uses: file_uses.clone(),
        })
        .await?;
        file_uses.bind(media.register_hooks(&hooks, &subtypes));
        // Whatever configuration and key/value entries name is recorded with each write, so
        // no file they name is collected (thirty-first review X3).
        let recorder: Arc<dyn corlith_entity::NamedValues> = Arc::new(crate::file_uses::Recorder {
            namer: media.namer().clone(),
            files: media.files().clone(),
        });
        config.watch(Arc::clone(&recorder));
        kv.watch(Arc::clone(&recorder));
        plugin_kv.watch(recorder);
        // Compositions: their presenter and input, and the save-time checks of their text
        // format and embedded items.
        crate::composition::register_display(display.registry())?;
        crate::composition::register_hooks(
            &hooks,
            crate::composition::Checks {
                text: text.clone(),
                access: entity_access.clone(),
                entities: entities.clone(),
                subtypes: subtypes.clone(),
                site: kernel_host.site(),
            },
        );
        // Aliases, redirects and menus: the reserved prefixes are every module's routes.
        let paths = crate::paths::PathsService::new(crate::paths::PathsWiring {
            db: guarded.clone(),
            config: config.clone(),
            cache: cache.clone(),
            reserved: crate::paths::reserved_prefixes(&modules),
            routed: routed.clone(),
            origin: BaseUrl::parse(&settings.app.base_url)?.origin().to_string(),
            default_site_name: settings.app.name.clone(),
            producer: Arc::clone(&producers.paths),
            follow_ups: follow_ups.clone(),
        })?;
        // Term hierarchies: no term may become its own ancestor, no set too deep.
        crate::terms::register_hooks(&hooks, entities.clone())?;
        // The site's languages, and the state of translations (outdated, translated from).
        let interface = crate::language::interface::InterfaceService::new(
            config.clone(),
            pages.kernel_bin().clone(),
        );
        config.register_schema(Arc::new(crate::language::interface::OverridesSchema::new(
            &interface,
        )));
        // Configuration translation: the overlays of configuration text per language.
        let config_translations = crate::language::configuration::ConfigTranslations::new(
            config.clone(),
            pages.kernel_bin().clone(),
        );
        let languages = crate::language::LanguageService::new(
            config.clone(),
            pages.kernel_bin().clone(),
            Arc::clone(&permissions),
        );
        {
            let languages = languages.clone();
            governance.on_lock_declare(Arc::new(move |db| {
                let languages = languages.clone();
                Box::pin(async move { languages.declare_from(db).await })
            }));
        }
        entity_access.attach_languages(languages.clone());
        // Review stages: saves of staged content types go through them; the save guard checks
        // every save of one; the move permissions are declared from the stored sets whenever
        // they are read (not under the gate's lock: see the roadmap's open items).
        let stages = crate::stages::StageService::new(
            config.clone(),
            pages.kernel_bin().clone(),
            Arc::clone(&permissions),
        );
        stages.register_hooks(&hooks);
        entity_access.attach_stages(stages.clone());
        entity_access.attach_display(display.clone());
        crate::language::translation::register_hooks(&hooks, guarded.clone(), subtypes.clone());
        // A manual unpublish cancels the item's pending publish schedules (audited).
        crate::editorial::schedule::register_hooks(
            &hooks,
            guarded.clone(),
            governance.clone(),
            entities.clone(),
        );
        // What was published needs no link that shares it (`crate::editorial::share`).
        crate::editorial::share::register_hooks(&hooks, guarded.clone(), entities.clone());
        // The kernel's own periodic work, declared like any module's, and what carries out
        // plugins' jobs.
        let mut kernel_jobs = jobs::kernel_declarations(jobs::KernelJobWiring {
            sessions: (!self.memory_sessions).then(|| (db.clone(), owner.clone())),
            cache_database: pages::uses_database(&settings.cache).then(|| guarded.clone()),
            settings: settings.clone(),
        })?;
        crate::plugin_mail_jobs::declare(&mut kernel_jobs);
        crate::plugin_kept::declare(&mut kernel_jobs);
        declared_jobs.insert(0, (KERNEL_PRODUCER, kernel_jobs));
        let job_system = JobSystem::build(
            &settings.jobs,
            guarded.clone(),
            Arc::clone(&hooks),
            &declared_jobs
                .iter()
                .map(|(module, declarations)| (*module, declarations))
                .collect::<Vec<_>>(),
            vec![(crate::mail::MAIL_MODULE, crate::mail::grants())],
        )?;

        // Site search: the index that fits the database; every save and delete of a searched
        // item queues its update.
        let producer = Arc::clone(&producers.search);
        let search = match self.search_index {
            Some(index) => crate::search::SearchService::with_index(producer, index),
            None => crate::search::SearchService::new(guarded.clone(), producer).await?,
        };
        search.attach_jobs(job_system.jobs().clone());
        search.register_hooks(&hooks)?;
        // Operational events: failed and dead jobs are recorded as they happen.
        let events = crate::events::EventLog::new(guarded.clone());
        crate::events::register_hooks(&hooks, &events);

        let mail = MailService::build(
            &settings,
            MailWiring {
                jobs: job_system.jobs().clone(),
                producer: job_system.mail_producer()?,
                users: users.clone(),
                governance: governance.clone(),
                transport: self.mail_transport,
                languages: crate::mail::MailLanguages {
                    languages: languages.clone(),
                    interface: interface.clone(),
                    kv: kv.clone(),
                },
            },
        )?;

        // Each module is handed its own producer, and no one else's.
        for module in &modules {
            if let Some(producer) = job_system.hand_out(module.name()) {
                module.job_producer(producer);
            }
        }

        let mut install_policy = InstallPolicy::from_settings(&settings.plugins);
        install_policy.gate = crate::plugins::install_gate(settings.plugins.install_gate);
        install_policy.release_age = crate::plugins::release_age_policy(&settings.plugins);
        let warnings = crate::warnings::ConfigWarnings::from_settings(&settings);
        if matches!(
            adoption,
            crate::governance::plugins::StartupAdoption::Pending(_)
        ) {
            warnings.note(
                crate::warnings::LEDGER_ADOPTION_PENDING,
                crate::governance::plugins::LEDGER_ADOPTION_PENDING,
            );
        }
        if key_missing {
            warnings.note(
                crate::warnings::LEDGER_KEY_MISSING,
                crate::warnings::LEDGER_KEY_MISSING_TEXT,
            );
        }
        let site_modules = crate::deploy::Modules(modules.clone());
        site_modules.check_steps()?;
        let maintenance = crate::maintenance::MaintenanceMode::new(
            KvStore::new(db.clone()),
            Arc::clone(&clock),
            crate::maintenance::interval(&settings),
        );
        let ctx = AppContext::new(
            Services {
                happenings: crate::plugin_events::Happenings::default(),
                visits: crate::plugin_visits::VisitLog::default(),
                browse: crate::browse::Memory::default(),
                visitors: crate::plugin_visitors::Visiting::default(),
                outbound: match self.outbound {
                    _ if settings.preview.is_on() => Arc::new(crate::preview::Closed),
                    Some(outbound) => outbound,
                    None => Arc::new(crate::plugin_outside::Network),
                },
                settings,
                // Modules get a handle that cannot write the authority tables.
                db: guarded,
                hooks,
                permissions,
                field_types,
                entity_types,
                config: config.clone(),
                kv,
                subtypes,
                entities,
                users,
                roles,
                access,
                entity_access,
                menu,
                assistant,
                site_assistant,
                plugins,
                install_policy,
                governance,
                body_limit: self.body_limit,
                sessions_in_database: !self.memory_sessions,
                warnings,
                plugin_public: crate::plugin_public::PluginPublic::default(),
                text,
                media,
                paths,
                display,
                cards,
                editorial: crate::editorial::EditorialService::default(),
                languages,
                interface,
                config_translations,
                stages,
                themes,
                search,
                events,
                jobs: job_system,
                mail,
                cache,
                clock,
                pages,
                facts: crate::tools::SiteFacts::of(&modules, &migrations),
                maintenance,
                modules: site_modules,
                deploying,
            },
            hook_owner,
        );

        kernel_host.attach(ctx.downgrade());
        crate::plugins::mark_secret_settings(&ctx).await?;
        // The handlers capture the application weakly: the jobs system lives inside it.
        ctx.jobs
            .register(&ctx.downgrade(), declared_jobs, &ctx.settings.preview)?;
        crate::plugins::invalidate_decisions_on_changes(&ctx);
        crate::plugin_visitors::gate::watch(&ctx);
        ctx.entity_access.attach_plugins(&ctx.plugins);
        // Generated aliases follow every save of an item with a public page.
        crate::paths::register_hooks(&ctx)?;
        let reference_index = ensure_reference_index(&ctx).await?;

        let mut installed_modules = Vec::new();
        // The documents there are, for a deploy: what an installation adds is told apart.
        let mut documents = if ctx.deploying.asked {
            crate::deploy::documents(&ctx).await?
        } else {
            std::collections::BTreeSet::new()
        };
        for module in &modules {
            let marker = installed_marker(module.name());
            if config.get(&marker).await?.is_none() {
                let installed = module.install(&ctx).await;
                if ctx.deploying.asked {
                    // Also when it failed half way: the next deploy installs it again, over what
                    // this one left.
                    crate::deploy::keep_installed(&ctx, &mut documents).await?;
                }
                installed?;
                crate::deploy::installed(&ctx, module.as_ref()).await?;
                config
                    .set(&marker, &json!({ "version": module.version() }))
                    .await?;
                installed_modules.push(module.name());
            }
        }

        // Every stored text format must compile: one that does not stops the start here.
        ctx.text.start().await?;
        // The per-language translate permissions, from the stored languages.
        ctx.languages.settings().await?;
        // The move permissions, from the stored stage sets.
        ctx.stages.sets().await?;
        // Every stored presentation and entry form must be valid on its own (one that is not
        // stops the start here); one that no longer fits its content type is logged.
        ctx.display.start().await?;
        // The paths the stored listings answer, claimed (listings saved before claims existed
        // included; fifteenth review F7).
        crate::listings::adopt_claims(&ctx).await?;
        // The addresses of plugins' public pages, claimed like the listings'.
        crate::plugin_public::addresses::follow(&ctx).await;
        // Terms' addresses stored before they recorded the titles they name answer like an
        // unknown path until regenerated (twenty-second review N5): queued now.
        if let Err(error) = crate::paths::follow_unknown_sources(&ctx).await {
            tracing::warn!(%error, "could not queue the aliases whose sources are unknown");
        }

        let restored = governance::plugins::restore_revocations(&ctx).await?;
        if !restored.is_empty() {
            tracing::error!(
                keys = %restored.join(", "),
                "restored key revocations missing from the publisher ledger"
            );
        }
        let revoked =
            governance::revoke_forbidden_grants(&ctx, &governance::Actor::system()).await?;
        if !revoked.is_empty() {
            tracing::warn!(
                permissions = %revoked.join(", "),
                "revoked permissions the anonymous or authenticated role may not hold"
            );
        }

        // What follows the changes recorded before this point (while the application was built,
        // the revocations just above, by this process before it stopped, or by other instances)
        // is carried out now, then the runner takes over (twenty-fourth review Q1).
        crate::paths::start_follow_ups(&ctx, self.follow_up_runner).await;
        // The content chains' baseline, the first time a version that records their heads
        // starts (forty-second review AI7).
        crate::revisions::anchor_at_start(&ctx).await;

        // What installing the modules invalidated (subtype events run their invalidation on a
        // task of their own) lands before the first request, not in the middle of it.
        ctx.pages.settle().await;

        Ok(Prepared {
            ctx,
            raw_db: db,
            owner,
            modules,
            report: SetupReport {
                migrations: applied,
                installed_modules,
                reference_index,
            },
            #[cfg(feature = "testing")]
            plugin_dir,
        })
    }
}

/// A future on the heap without its type: the futures of the commands that wait for it would
/// otherwise be made of it, deeper than the compiler goes.
type Erased<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The deploy that began while the application is built, until it is.
#[derive(Default)]
struct UnfinishedDeploy(Option<Box<Unfinished>>);

struct Unfinished {
    governance: Governance,
    kv: KvStore,
    clock: Arc<dyn corlith_cache::Clock>,
    actor: governance::Actor,
    deploy: crate::deploy::Deploy,
}

impl UnfinishedDeploy {
    fn set(&mut self, unfinished: Unfinished) {
        self.0 = Some(Box::new(unfinished));
    }

    /// `error`, with which the build failed: recorded as the deploy's failure, if one began.
    async fn failed(self, error: Error) -> Error {
        let Some(mut unfinished) = self.0 else {
            return error;
        };
        let ended = crate::deploy::record_failure(
            &unfinished.governance,
            &unfinished.kv,
            unfinished.clock.as_ref(),
            &unfinished.actor,
            &mut unfinished.deploy,
            &error,
        )
        .await;
        crate::deploy::stopped(&unfinished.deploy, ended, error)
    }
}

/// The job producers some modules share with the services that enqueue for them: the media
/// module's, the paths module's (alias regeneration) and the search module's (index updates and
/// rebuilds).
#[derive(Default)]
struct Producers {
    media: Arc<std::sync::OnceLock<corlith_jobs::Producer>>,
    paths: Arc<std::sync::OnceLock<corlith_jobs::Producer>>,
    search: Arc<std::sync::OnceLock<corlith_jobs::Producer>>,
}

/// The kernel's own modules and `added`, in dependency order.
fn built_in(
    producers: &Producers,
    plain_bodies: bool,
    added: Vec<Arc<dyn Module>>,
) -> Result<Vec<Arc<dyn Module>>> {
    let mut modules: Vec<Arc<dyn Module>> = vec![
        Arc::new(EntityModule),
        Arc::new(AuthModule),
        Arc::new(SystemModule { plain_bodies }),
        Arc::new(JobsModule),
        Arc::new(MailModule),
        Arc::new(CacheModule),
        Arc::new(crate::text::TextModule),
        Arc::new(crate::media::MediaModule::new(Arc::clone(&producers.media))),
        Arc::new(crate::paths::PathsModule::new(Arc::clone(&producers.paths))),
        Arc::new(crate::api::ApiModule),
        Arc::new(crate::display::DisplayModule),
        Arc::new(crate::terms::TermsModule),
        Arc::new(crate::composition::CompositionModule),
        Arc::new(crate::design::DesignModule),
        Arc::new(crate::editorial::EditorialModule),
        Arc::new(crate::language::LanguageModule),
        Arc::new(crate::themes::ThemesModule),
        Arc::new(crate::listings::ListingsModule),
        Arc::new(crate::stages::StagesModule),
        Arc::new(crate::search::SearchModule::new(Arc::clone(
            &producers.search,
        ))),
        Arc::new(crate::events::EventsModule),
        Arc::new(crate::cards::CardsModule),
        Arc::new(crate::plugin_services::PluginServicesModule),
    ];
    crate::module::reject_reserved(&added)?;
    modules.extend(added);
    order_modules(modules)
}

/// The document that says module `name` is installed.
fn installed_marker(name: &str) -> String {
    format!("system.module.{name}")
}

/// What building an application would do to its database first ([`AppBuilder::waiting`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Waiting {
    /// The migrations it would apply, `provider/name`.
    pub migrations: Vec<String>,
    /// The modules it would install; not looked for while a migration waits.
    pub modules: Vec<String>,
}

fn migrations_of(modules: &[Arc<dyn Module>]) -> Vec<Migration> {
    modules
        .iter()
        .flat_map(|module| module.migrations().iter().copied())
        .collect()
}

/// Those of `migrations` not completely applied to `db`, `provider/name`.
pub(crate) async fn pending(db: &Db, migrations: &[Migration]) -> Result<Vec<String>> {
    let applied = db.applied_steps().await?;
    Ok(migrations
        .iter()
        .filter(|migration| {
            let done = applied
                .iter()
                .filter(|(provider, name, _)| {
                    provider == migration.provider && name == migration.name
                })
                .count();
            done < migration.steps.len()
        })
        .map(|migration| format!("{}/{}", migration.provider, migration.name))
        .collect())
}

/// The result of [`AppBuilder::prepare`].
struct Prepared {
    ctx: AppContext,
    /// The unguarded pool (the session store needs it).
    raw_db: Db,
    /// The schema owner's connection of a hardened site.
    owner: Option<Db>,
    modules: Vec<Arc<dyn Module>>,
    report: SetupReport,
    #[cfg(feature = "testing")]
    plugin_dir: Option<tempfile::TempDir>,
}

/// Fallback for unknown routes: the `Error` page with 404.
async fn not_found() -> HttpError {
    Error::not_found("page").into()
}

/// What [`HEALTH_PATH`] checks.
#[derive(Clone)]
struct HealthState {
    db: Db,
    cache: corlith_cache::Cache,
    /// For the warnings that stand ([`crate::warnings::standing`]).
    ctx: AppContext,
    stored_warnings: crate::warnings::StoredWarnings,
    rendering: Option<ServerRendering>,
    /// Image work that outran its deadline is reported (never fails the check).
    image_work: corlith_media::ImageWork,
    /// Password-reset requests nobody has picked up are reported (ninth review Z2).
    jobs: corlith_jobs::Jobs,
}

/// How long a password-reset request may wait before `/healthz` reports it: past this, most
/// likely no worker serves `mail_resets` (ninth review Z2).
pub const RESET_WAIT_REPORTED: Duration = Duration::from_secs(5 * 60);

/// [`HEALTH_PATH`]: whether the database answers a trivial query (200 `ok`, else 503).
/// When server-side rendering is enabled a second line reports the render service
/// (`ssr: ok` or `ssr: unavailable`); it never fails the check, because pages then render
/// in the browser.
async fn health(State(state): State<HealthState>) -> (StatusCode, String) {
    let (database, rendering) =
        tokio::join!(state.db.ping(), ssr::status(state.rendering.as_ref()),);
    let mut ssr_line = match rendering {
        ssr::SsrStatus::Disabled => String::new(),
        status => format!("\nssr: {}", status.as_str()),
    };
    // Failed cache invalidations make every read of the cache miss until they land: say so
    // (the site stays correct, and the status stays what the database says).
    let pending = state.cache.pending_invalidations();
    if pending > 0 {
        if pending == usize::MAX {
            ssr_line.push_str("\ncache: pending invalidation of everything");
        } else {
            ssr_line.push_str(&format!("\ncache: {pending} pending invalidation(s)"));
        }
    }
    // Connections closed under a statement: a few say that a server went away, a growing number
    // that statements given up run for minutes, and may have more sessions at the server than the
    // pool has places (sixty-fourth review BE1). Reported, never failing the check.
    let closed = state.db.closed_connections();
    if closed > 0 {
        ssr_line.push_str(&format!(
            "\ndatabase: {closed} connection(s) closed under an unfinished statement since the start"
        ));
    }
    // An image job past its deadline still holds its slot: the cost model under-estimated
    // it (the media crate's `throughput_percent`); reported, never failing the check.
    let abandoned = state.image_work.abandoned();
    if abandoned > 0 {
        ssr_line.push_str(&format!(
            "\nmedia: {abandoned} image job(s) outran their deadline"
        ));
    }
    // Password-reset requests waiting past their due time: no worker serves their queue, or
    // too few do (ninth review Z2). Reported, never failing the check.
    match state
        .jobs
        .overdue(corlith_mail::RESET_QUEUE, RESET_WAIT_REPORTED)
        .await
    {
        Ok(0) => {}
        Ok(waiting) => {
            tracing::warn!(
                waiting,
                "password-reset requests are waiting: does a worker serve `mail_resets`?"
            );
            ssr_line.push_str(&format!(
                "\nmail: {waiting} password-reset request(s) waiting over {} minutes; no \
                 worker may serve the `{}` queue",
                RESET_WAIT_REPORTED.as_secs() / 60,
                corlith_mail::RESET_QUEUE
            ));
        }
        Err(error) => tracing::warn!(%error, "health check: could not count waiting resets"),
    }
    // Configuration warnings never fail the check either (sixth review W6): one line each.
    // Those from stored state are not asked for while the database does not answer, nor waited for
    // long where it is slow.
    let warnings = if database.is_ok() {
        state.stored_warnings.standing(&state.ctx).await
    } else {
        state.ctx.warnings.list()
    };
    for warning in warnings {
        ssr_line.push_str(&format!("\nwarning: {warning}"));
    }
    match database {
        Ok(_) => (StatusCode::OK, format!("ok{ssr_line}")),
        Err(error) => {
            tracing::warn!(%error, "health check: database unreachable");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                format!("database unavailable{ssr_line}"),
            )
        }
    }
}
