//! The application's cache: one [`corlith_cache::Cache`] built from `[cache]`, tag
//! invalidation on the hook bus, and the cache of the public site's rendered pages.
//!
//! # What the kernel does with `corlith-cache`
//!
//! * **Only the closure-style writes are used** (`get_or_compute_json`, `get_or_render`): the
//!   cache takes its invalidation snapshot itself, before the closure reads any data. The
//!   `testing` feature (raw writes) is never enabled.
//! * **Invalidation.** [`corlith_cache::invalidation::register`] puts the entity and subtype
//!   handlers on the hook bus (after-commit, cross-instance through the database). Changes
//!   that must never leave a stale page record their invalidation *inside the committing
//!   transaction* ([`corlith_cache::Cache::invalidate_in`]): every change that passes the
//!   authority gate (accounts, roles, grants, subtypes, plugins, configuration import) tags
//!   [`AUTHORITY_TAG`] in [`crate::governance::GovernanceLock::release`], and
//!   [`AppContext::save_site`](crate::AppContext::save_site) tags the site document.
//!   Entity writes run in `corlith-entity`'s own transaction, which only accepts a fixed
//!   marker statement: they move the shared change counter there (the *decision epoch*,
//!   which every entity write and every gate change increments inside its transaction), and
//!   pages carry that epoch in their cache key, so a page rendered before any such change is
//!   never found after it, on any instance, whatever happens to the after-commit
//!   invalidation.
//! * **Pages** ([`PageCache`]). The cached unit is the page's *props*: the part of the
//!   response that depends only on the data and the URL. The envelope around it — shared
//!   props (`auth`, `menu`), flash messages, form errors, the CSP nonce, the session cookie —
//!   belongs to the visitor and is built for every response, never cached. Only anonymous
//!   visitors' pages are cached: everyone who is signed in is rendered fresh (and is
//!   reported to HTTP caches as varying by user and permissions). Cache keys vary only by
//!   what the URL says; entries carry the tags of the data they were built from.
//! * **HTTP headers** come from the page's [`CacheMetadata`], merged with the envelope's
//!   (which varies by user and session): never `public`, `Vary: cookie`, and `max-age`
//!   capped by `cache.page_http_max_age_secs` (0: no HTTP cache may reuse it).
//! * **Not cached, on purpose:** principal resolution (role grants) and subtype definitions
//!   live in `corlith-auth` and `corlith-entity`, which cannot take an invalidation inside
//!   their transactions; a stale grant is a stale revocation, so they are read every time.

use std::collections::BTreeSet;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::http::HeaderValue;
use axum::http::header::{CACHE_CONTROL, VARY};
use axum::response::Response;
use corlith_cache::{Cache, CacheBin, ContextValues, HttpCachePolicy, MaxAge};
use corlith_core::settings::{CacheBackendSetting, CacheSettings};
use corlith_core::{Error, HookBus, HookHandler, Identifier, Result};
use corlith_db::Db;
use serde_json::{Map, Value};

pub use corlith_cache::{CacheMetadata, Computed, Context, Tag};

use crate::module::Module;

/// The tag every cached entry depending on authority (accounts, roles, grants, subtypes,
/// plugins, imported configuration) carries; the authority gate invalidates it inside every
/// change's transaction.
pub const AUTHORITY_TAG: &str = "kernel:authority";
/// The bin holding rendered pages.
pub const PAGES_BIN: &str = "pages";
/// The bin holding the kernel's small computed values (the site settings).
pub const KERNEL_BIN: &str = "kernel";
/// The module whose migrations create the cache tables.
pub const CACHE_MODULE: &str = corlith_cache::PROVIDER;

/// The tag of [`AUTHORITY_TAG`].
pub fn authority_tag() -> Result<Tag> {
    Tag::new(AUTHORITY_TAG)
}

/// After a committed change of something entries tagged [`AUTHORITY_TAG`] are made of: this
/// process's memory tier forgets them at once, the other instances' within
/// `cache.sync_interval_ms`. A failure stays pending in `cache`, is retried, and until it
/// lands reads miss; it is logged, never returned (the change stands).
pub(crate) async fn authority_changed(cache: &corlith_cache::Cache) {
    let invalidated = match authority_tag() {
        Ok(tag) => cache.invalidate_tags(&[tag]).await,
        Err(error) => Err(error),
    };
    if let Err(error) = invalidated {
        tracing::warn!(%error, "the cache invalidation after an authority change failed; it stays pending");
    }
}

/// The cache tables, applied like any module's schema.
#[derive(Debug, Clone, Copy, Default)]
pub struct CacheModule;

impl Module for CacheModule {
    fn name(&self) -> &'static str {
        CACHE_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn migrations(&self) -> &'static [corlith_db::schema::Migration] {
        corlith_cache::SCHEMA
    }
}

/// `[cache]` as the crate's settings.
pub fn cache_settings_from(settings: &CacheSettings) -> corlith_cache::CacheSettings {
    corlith_cache::CacheSettings {
        backend: match settings.backend {
            CacheBackendSetting::None => corlith_cache::BackendKind::None,
            CacheBackendSetting::Memory => corlith_cache::BackendKind::Memory,
            CacheBackendSetting::Database => corlith_cache::BackendKind::Database,
            CacheBackendSetting::Chain => corlith_cache::BackendKind::Chain,
        },
        memory: corlith_cache::MemoryLimits {
            max_entries: settings.memory_max_entries,
            max_bytes: settings.memory_max_bytes,
            max_entry_bytes: settings.memory_max_entry_bytes,
            ..corlith_cache::MemoryLimits::default()
        },
        sync_interval_ms: settings.sync_interval_ms,
        flight_timeout_ms: settings.flight_timeout_ms,
        tag_retention_secs: settings.tag_retention_secs,
    }
}

/// Whether the configured backend keeps state in the database.
pub fn uses_database(settings: &CacheSettings) -> bool {
    matches!(
        settings.backend,
        CacheBackendSetting::Database | CacheBackendSetting::Chain
    )
}

/// The cache of an application: built from `[cache]`, with the entity and subtype
/// invalidation handlers registered on `hooks`.
pub(crate) fn build(
    settings: &CacheSettings,
    db: &Db,
    hooks: &HookBus,
    clock: &Arc<dyn corlith_cache::Clock>,
) -> Result<(Cache, Settling)> {
    let cache = cache_settings_from(settings).build(Some(db), Arc::clone(clock))?;
    let settling = Settling::default();
    // The crate's own handlers, one per hook it listens to (`invalidation::register`).
    for (hook, handler) in corlith_cache::invalidation::hook_handlers(&cache) {
        let handler = if hook.starts_with("subtype.") {
            Arc::new(Deferred {
                handler,
                tasks: settling.clone(),
            }) as Arc<dyn HookHandler>
        } else {
            handler
        };
        hooks.register(
            hook,
            corlith_cache::invalidation::PROVIDER,
            HookBus::DEFAULT_PRIORITY,
            handler,
        );
    }
    Ok((cache, settling))
}

/// The invalidations running on tasks of their own ([`Deferred`]), so a caller can wait for
/// them to land (the application does, once it is assembled: what its installation
/// invalidated must not land in the middle of the first requests).
#[derive(Debug, Clone, Default)]
pub(crate) struct Settling(Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>);

impl Settling {
    fn track(&self, task: tokio::task::JoinHandle<()>) {
        let mut tasks = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tasks.retain(|task| !task.is_finished());
        tasks.push(task);
    }

    pub(crate) async fn settle(&self) {
        loop {
            let tasks = std::mem::take(
                &mut *self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            if tasks.is_empty() {
                return;
            }
            for task in tasks {
                let _ = task.await;
            }
        }
    }
}

/// Runs a handler on a task of its own. Subtype events fire inside the authority gate's
/// transaction (its one connection is held until the change commits), where a handler that
/// needs a connection would wait for the very transaction that is waiting for it: with a
/// small pool, forever. The invalidation therefore runs once a connection is free; the
/// gate tags [`AUTHORITY_TAG`] inside the transaction itself, which is what makes the change
/// visible to the cache atomically.
struct Deferred {
    handler: Arc<dyn HookHandler>,
    tasks: Settling,
}

#[async_trait::async_trait]
impl HookHandler for Deferred {
    async fn call(&self, hook: &str, payload: Value) -> Result<Value> {
        let handler = Arc::clone(&self.handler);
        let hook = hook.to_owned();
        self.tasks.track(tokio::spawn(async move {
            if let Err(error) = handler.call(&hook, payload).await {
                tracing::warn!(%error, hook, "cache invalidation after a subtype change failed");
            }
        }));
        Ok(Value::Null)
    }
}

/// The events of the entity hooks that shape what a visitor sees of an entity (whether, and how):
/// a handler of any of them may decide by state the page cache is not invalidated by.
const READ_EVENTS: [&str; 5] = [
    "access",
    "load",
    "restrict_query",
    crate::display::VIEW_FIELDS_EVENT,
    crate::display::PRESENT_EVENT,
];

/// Whether `hook` is one of those at any scope (fifth review V7): `entity.<event>`,
/// `entity.<type>.<event>` or `entity.<type>.<subtype>.<event>`, for any entity type.
fn is_read_hook(hook: &str) -> bool {
    let mut parts = hook.split('.');
    if parts.next() != Some("entity") {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    (1..=3).contains(&rest.len()) && rest.last().is_some_and(|event| READ_EVENTS.contains(event))
}

/// Whether `hook` lets a plugin change the menus, which are kept with every page. `page.props`
/// is none: it runs for each response, around the cached page and never inside it
/// (`crate::shared`), so a page keeps being cached and still shows what the hook says now.
fn is_menu_hook(hook: &str) -> bool {
    hook.starts_with("menu_link.") && hook.ends_with(".prepare")
}

/// What the page cache has done since the process started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct PageStats {
    /// Pages served from the cache.
    pub hits: u64,
    /// Pages rendered and offered to the cache.
    pub misses: u64,
    /// Pages rendered without consulting the cache (signed-in visitors, a plugin deciding what
    /// is seen, caching off).
    pub bypassed: u64,
}

#[derive(Debug, Default)]
struct Counters {
    hits: AtomicU64,
    misses: AtomicU64,
    bypassed: AtomicU64,
}

/// Declares [`CachedPage`] and its list together, so neither can leave a kind out.
macro_rules! cached_pages {
    ($($(#[$doc:meta])* $variant:ident = $name:literal,)*) => {
        /// Every kind of page the page cache holds: each is a surface of the cache harness
        /// (`crates/corlith-admin/tests/cache_surfaces.rs`), which matches on this type
        /// exhaustively, so a new kind does not build until the harness checks its inputs
        /// (twenty-ninth review V5).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum CachedPage {
            $($(#[$doc])* $variant,)*
        }

        impl CachedPage {
            /// Every kind.
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];

            /// Its name, the first part of its cache key.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }
        }
    };
}

cached_pages! {
    /// `Site/Home`.
    Home = "site.home",
    /// `Site/Entity`: an item's page.
    Entity = "site.entity",
    /// `Site/Term`.
    Term = "site.term",
    /// `Site/Listing`.
    Listing = "site.listing",
    /// `Site/Search`.
    Search = "site.search",
    /// `Site/Card`: an account's card.
    Card = "site.card",
}

/// What a page request asks for, in the terms the cache keys on.
#[derive(Debug, Clone)]
pub struct PageRequest {
    /// The kind of page: part of the key.
    pub page: CachedPage,
    /// The canonical path (identifiers normalised): the `url.path` context.
    pub path: String,
    /// The canonical query: only the parameters the page reads, in a fixed form: the
    /// `url.query` context.
    pub query: String,
}

impl ContextValues for PageRequest {
    fn value(&self, context: &Context) -> Option<String> {
        match context.as_str() {
            Context::URL_PATH => Some(self.path.clone()),
            Context::URL_QUERY => Some(self.query.clone()),
            Context::URL => Some(format!("{}?{}", self.path, self.query)),
            // Anything else (user, session, cookies, headers) is not answered: output
            // varying by it is not cached.
            _ => None,
        }
    }
}

/// A [`PageRequest`] in a language: the page cache's own key, which answers the language
/// contexts (`language@url`, `language@header:accept-language`) with the request's language
/// as resolved, and nothing else beyond the URL.
struct InLanguage<'a> {
    request: &'a PageRequest,
    language: Option<crate::language::RequestLanguage>,
}

impl ContextValues for InLanguage<'_> {
    fn value(&self, context: &Context) -> Option<String> {
        match (&self.language, context.as_str()) {
            (Some(language), name) if name == language.source.cache_context() => {
                Some(language.code.clone())
            }
            (None, "language@url") => Some(String::new()),
            _ => self.request.value(context),
        }
    }
}

/// A page's props with the HTTP policy of its response.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub props: Map<String, Value>,
    /// `Cache-Control` and `Vary`; apply with [`apply_policy`].
    pub policy: HttpCachePolicy,
    /// Served from the cache.
    pub hit: bool,
}

/// The cache of the public site's pages and of the kernel's small computed values.
#[derive(Debug, Clone)]
pub struct PageCache {
    pages: CacheBin,
    kernel: CacheBin,
    db: Db,
    hooks: Arc<HookBus>,
    settling: Settling,
    enabled: bool,
    ttl: u32,
    http_max_age: u32,
    counters: Arc<Counters>,
    evict_interval: Duration,
    pacing: Arc<std::sync::Mutex<Pacing>>,
}

/// The most variants of one page (one name and path, different queries) cached per epoch and
/// process: past it a page is rendered without being stored, so no client multiplies entries
/// by the query it sends (fifth review V8).
pub const MAX_VARIANTS_PER_PATH: usize = 64;
/// The most paths with query variants tracked per epoch (a path without a query has one variant
/// and is not tracked).
const MAX_TRACKED_PATHS: usize = 256;

/// What bounds and cleans the cached pages of this process.
#[derive(Debug)]
struct Pacing {
    /// The epoch the variants below were counted in, and the epoch whose predecessors were last
    /// evicted.
    epoch: i64,
    evicted_epoch: i64,
    evicted_at: Option<std::time::Instant>,
    variants: std::collections::HashMap<(CachedPage, String), BTreeSet<String>>,
}

impl Default for Pacing {
    fn default() -> Self {
        Self {
            epoch: i64::MIN,
            evicted_epoch: i64::MIN,
            evicted_at: None,
            variants: std::collections::HashMap::new(),
        }
    }
}

impl PageCache {
    pub(crate) fn new(
        cache: &Cache,
        settings: &CacheSettings,
        db: Db,
        hooks: Arc<HookBus>,
        settling: Settling,
    ) -> Result<Self> {
        let bin = |name: &str| Identifier::new(name).map(|name| cache.bin(name));
        Ok(Self {
            pages: bin(PAGES_BIN)?,
            kernel: bin(KERNEL_BIN)?,
            db,
            hooks,
            settling,
            enabled: settings.pages && settings.backend != CacheBackendSetting::None,
            ttl: settings.page_ttl_secs,
            http_max_age: settings.page_http_max_age_secs,
            counters: Arc::default(),
            evict_interval: Duration::from_secs(settings.page_evict_interval_secs),
            pacing: Arc::default(),
        })
    }

    /// Wait until the invalidations that subtype events started (on tasks of their own) have
    /// landed.
    pub async fn settle(&self) {
        self.settling.settle().await;
    }

    /// The bin of the kernel's small computed values.
    pub fn kernel_bin(&self) -> &CacheBin {
        &self.kernel
    }

    /// How long a cached page may be reused, as the metadata's max-age.
    pub fn max_age(&self) -> MaxAge {
        MaxAge::Seconds(self.ttl)
    }

    pub fn stats(&self) -> PageStats {
        PageStats {
            hits: self.counters.hits.load(Ordering::Relaxed),
            misses: self.counters.misses.load(Ordering::Relaxed),
            bypassed: self.counters.bypassed.load(Ordering::Relaxed),
        }
    }

    /// Why the page of `principal` is rendered without the cache, if it is. Anything that
    /// makes the page depend on more than the data and the URL means no caching.
    pub fn bypass_reason(&self, principal: &corlith_auth::Principal) -> Option<String> {
        if !self.enabled {
            return Some("page caching is off".to_owned());
        }
        if principal.is_authenticated() {
            return Some("the visitor is signed in".to_owned());
        }
        self.outside_decision()
    }

    /// Which hook decides what a visitor sees, or what menus hold, if one does, or whether a
    /// plugin's gate does: nothing that shows content may then be kept, whoever it is for.
    pub fn outside_decision(&self) -> Option<String> {
        if crate::plugin_visitors::is_gated() {
            return Some("a plugin closes parts of the site".to_owned());
        }
        // A hook may decide what a visitor sees by state outside the data this cache is
        // invalidated by (a plugin's own storage, the clock). That a plugin is installed is no
        // reason by itself: only what it subscribes to is. (Its pieces and page metadata are kept
        // apart, under its own tag: `crate::plugin_public`.)
        //
        // Evaluated for every request, over whatever is registered now: a hook at any scope
        // for any entity type counts (the type-level `content` hooks alone were not enough).
        // On a closed bus there is no telling who subscribed: not cached (forty-seventh review
        // AN1).
        let Ok(mut found) = self
            .hooks
            .registrations_matching(|hook| is_read_hook(hook) || is_menu_hook(hook))
        else {
            return Some("the application has stopped".to_owned());
        };
        found.sort();
        found
            .into_iter()
            .find(|(hook, provider)| {
                if is_menu_hook(hook) {
                    provider.starts_with(corlith_plugin::manifest::PROVIDER_PREFIX)
                } else {
                    !crate::module::TRUSTED_READ_PROVIDERS.contains(&provider.as_str())
                }
            })
            .map(|(hook, provider)| format!("`{provider}` subscribes to `{hook}`"))
    }

    /// The props of a page: from the cache when `principal` is anonymous and the page is
    /// cacheable, otherwise rendered by `render` (which reads *all* its data inside, and
    /// returns the metadata of what it read: tags and the contexts the output varies by).
    ///
    /// Every page varies by the request's language (the task's current language, set by the
    /// language resolution): it is part of the key and declared as a context with its source,
    /// so no page is ever served in another language, and the response's `Vary` names the
    /// `Accept-Language` header when that header chose the language.
    pub async fn render<F, Fut>(
        &self,
        principal: &corlith_auth::Principal,
        request: &PageRequest,
        render: F,
    ) -> Result<Rendered>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<(Map<String, Value>, CacheMetadata)>>,
    {
        let language = crate::language::translation::current();
        let language_context = Context::new(
            language
                .as_ref()
                .map_or("language@url", |language| language.source.cache_context()),
        )?;
        let render = || async {
            let (props, metadata) = render().await?;
            Ok::<_, Error>((props, metadata.with_context(language_context.clone())))
        };
        let keyed = InLanguage {
            request,
            language: language.clone(),
        };
        let request = &keyed;
        // Rendered without the cache, a page is bounded as a cached one is: its max-age is no
        // longer than what it was made of holds (thirty-first review X1).
        let uncached = || async {
            let (rendered, bound) = corlith_cache::lifetime::bounded(render()).await;
            let (props, metadata) = rendered?;
            Ok::<_, Error>((
                props,
                corlith_cache::lifetime::capped(metadata, &bound, self.pages.now()),
            ))
        };
        if self.bypass_reason(principal).is_some() {
            self.counters.bypassed.fetch_add(1, Ordering::Relaxed);
            let (props, metadata) = uncached().await?;
            // Rendered for this visitor: it varies by who they are.
            let metadata = metadata
                .with_context(Context::user())
                .with_context(Context::user_permissions());
            return Ok(self.rendered(props, &metadata, false));
        }
        // The change counter first, then the data: a page rendered before a change is keyed
        // by the old counter, one rendered after it by the new one, and a render that
        // overlaps a change is at worst stored under the older key (read by nobody after).
        let epoch = crate::plugins::decision_epoch(&self.db).await?;
        self.evict_superseded(epoch).await;
        if !self.admit_variant(epoch, request.request) {
            // Too many variants of this page this epoch: rendered for this visitor, not stored.
            self.counters.bypassed.fetch_add(1, Ordering::Relaxed);
            let (props, metadata) = uncached().await?;
            let metadata = metadata.with_context(Context::user());
            return Ok(self.rendered(props, &metadata, false));
        }
        let code = language
            .as_ref()
            .map_or("", |language| language.code.as_str());
        let base = format!("{}:{code}:e{epoch}", request.request.page.name());
        let started = std::sync::atomic::AtomicBool::new(false);
        let cached = self
            .pages
            .get_or_render(&base, request, || async {
                started.store(true, Ordering::Relaxed);
                let (props, metadata) = render().await?;
                let output = serde_json::to_vec(&Value::Object(props)).map_err(Error::internal)?;
                Ok((output, metadata))
            })
            .await;
        match cached {
            Ok(page) => {
                let counter = if page.hit {
                    &self.counters.hits
                } else {
                    &self.counters.misses
                };
                counter.fetch_add(1, Ordering::Relaxed);
                let Value::Object(props) =
                    serde_json::from_slice(&page.output).map_err(Error::internal)?
                else {
                    return Err(Error::internal("a cached page is not an object"));
                };
                Ok(self.rendered(props, &page.metadata, page.hit))
            }
            Err(error) if !started.load(Ordering::Relaxed) => {
                // The cache failed before anything ran: serve the page without it.
                tracing::warn!(%error, "the page cache failed; rendering without it");
                self.counters.bypassed.fetch_add(1, Ordering::Relaxed);
                let (props, metadata) = uncached().await?;
                let metadata = metadata.with_context(Context::user());
                Ok(self.rendered(props, &metadata, false))
            }
            Err(error) => Err(error),
        }
    }

    /// Whether this page may be stored: at most [`MAX_VARIANTS_PER_PATH`] different queries per
    /// page and path in an epoch (a request without a query is the page itself). The counts
    /// start again when the epoch moves, as the entries they bound become unreachable.
    fn admit_variant(&self, epoch: i64, request: &PageRequest) -> bool {
        if request.query.is_empty() {
            return true;
        }
        let mut pacing = self
            .pacing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pacing.epoch != epoch {
            pacing.epoch = epoch;
            pacing.variants.clear();
        }
        let key = (request.page, request.path.clone());
        if pacing.variants.len() >= MAX_TRACKED_PATHS && !pacing.variants.contains_key(&key) {
            return false;
        }
        let seen = pacing.variants.entry(key).or_default();
        seen.contains(&request.query)
            || (seen.len() < MAX_VARIANTS_PER_PATH && seen.insert(request.query.clone()))
    }

    /// Delete the pages of epochs before `epoch` once it has moved (at most once per
    /// `cache.page_evict_interval_secs`): their keys carry the old epoch, so nothing can find
    /// them, and left alone they fill the database tier until the hourly prune, which then
    /// refuses new pages. Removes the bin's other-instance entries of the current epoch too (a
    /// page is rendered again), which is cheaper than tracking keys.
    async fn evict_superseded(&self, epoch: i64) {
        {
            let mut pacing = self
                .pacing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if pacing.evicted_epoch == epoch {
                return;
            }
            if pacing
                .evicted_at
                .is_some_and(|at| at.elapsed() < self.evict_interval)
            {
                return;
            }
            pacing.evicted_epoch = epoch;
            pacing.evicted_at = Some(std::time::Instant::now());
        }
        if let Err(error) = self.pages.clear().await {
            tracing::warn!(%error, "could not evict the superseded cached pages; the prune will");
            self.pacing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .evicted_epoch = i64::MIN;
        }
    }

    /// The response policy: the page's metadata merged with the envelope's, which varies by
    /// who is asking (shared props) and by session (flash messages, form errors).
    fn rendered(&self, props: Map<String, Value>, page: &CacheMetadata, hit: bool) -> Rendered {
        let envelope = CacheMetadata::new()
            .with_context(Context::user())
            .with_context(Context::session());
        Rendered {
            props,
            policy: page
                .clone()
                .merged(&envelope)
                .http_policy(self.http_max_age),
            hit,
        }
    }
}

impl PageCache {
    /// A public document the same for every visitor in a language — a sitemap, `robots.txt`, a
    /// listing's feed — answered under the pages' HTTP policy (twenty-ninth review V7): `public,
    /// max-age=N` with N `cache.page_http_max_age_secs`, and at 0 (the default) `no-cache`, so no
    /// shared cache or browser serves it again without asking the server, which an unpublished
    /// item's title or address must not outlive. An `ETag` (a digest of the body) lets asking
    /// cost a `304 Not Modified` when nothing changed. `bound` is what computing the body
    /// declared ([`corlith_cache::lifetime::bounded`]): N is no more than what it leaves
    /// (thirty-first review X1), and a body with under a second left is `no-cache`.
    pub fn public_document(
        &self,
        request: &axum::http::HeaderMap,
        content_type: &'static str,
        body: Vec<u8>,
        bound: &corlith_cache::lifetime::Bounded,
    ) -> Response {
        use axum::http::header::{CONTENT_TYPE, ETAG, IF_NONE_MATCH};
        use sha2::Digest;
        let digest = sha2::Sha256::digest(&body);
        let tag = format!("\"{}\"", hex::encode(&digest[..16]));
        let unchanged = request
            .get_all(IF_NONE_MATCH)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .any(|candidate| {
                let candidate = candidate.trim();
                candidate == "*" || candidate.trim_start_matches("W/") == tag
            });
        let mut response = if unchanged {
            let mut response = Response::new(axum::body::Body::empty());
            *response.status_mut() = axum::http::StatusCode::NOT_MODIFIED;
            response
        } else {
            let mut response = Response::new(axum::body::Body::from(body));
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
            response
        };
        let headers = response.headers_mut();
        let left = bound
            .left(self.pages.now())
            .map_or(u64::MAX, |left| left.as_secs());
        let max_age = u64::from(self.http_max_age).min(left);
        let policy = if max_age == 0 {
            "no-cache".to_owned()
        } else {
            format!("public, max-age={max_age}")
        };
        if let Ok(value) = HeaderValue::from_str(&policy) {
            headers.insert(CACHE_CONTROL, value);
        }
        if let Ok(value) = HeaderValue::from_str(&tag) {
            headers.insert(ETAG, value);
        }
        response
    }
}

/// Run work whose answer is not cached but must be reused no longer than its inputs hold (a
/// feed): see [`PageCache::public_document`].
pub use corlith_cache::lifetime::{Bounded, bounded};

/// Set `Cache-Control` and `Vary` of `response` from `policy`. (The Inertia layer adds
/// `Vary: X-Inertia` itself.)
pub fn apply_policy(response: &mut Response, policy: &HttpCachePolicy) {
    if let Ok(value) = HeaderValue::from_str(&policy.cache_control) {
        response.headers_mut().insert(CACHE_CONTROL, value);
    }
    let names: BTreeSet<&str> = policy.vary.iter().map(String::as_str).collect();
    if !names.is_empty()
        && let Ok(value) = HeaderValue::from_str(&names.into_iter().collect::<Vec<_>>().join(", "))
    {
        response.headers_mut().append(VARY, value);
    }
}

/// Delete every cached entry on every instance (`corlith cache clear`, the admin action).
pub async fn clear_all(cache: &Cache) -> Result<()> {
    cache.invalidate_all().await
}

/// How often a process retries the invalidations that failed (they stay pending in this
/// process; reads retry them too, this covers an idle process).
pub const PENDING_RETRY_PERIOD: Duration = Duration::from_secs(5);

/// Keep retrying pending invalidations of this process until the handle is aborted.
pub(crate) fn spawn_pending_retry(cache: Cache, period: Duration) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(period);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            if cache.pending_invalidations() > 0 {
                cache.retry_pending().await;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use axum::response::IntoResponse;

    use super::*;

    fn context(text: &str) -> Context {
        Context::new(text).expect("a known context")
    }

    #[test]
    fn a_request_answers_only_the_contexts_the_url_decides() {
        let request = PageRequest {
            page: CachedPage::Home,
            path: "/".to_owned(),
            query: "offset=10".to_owned(),
        };
        assert_eq!(request.value(&context("url.path")).as_deref(), Some("/"));
        assert_eq!(
            request.value(&context("url.query")).as_deref(),
            Some("offset=10")
        );
        assert_eq!(
            request.value(&context("url")).as_deref(),
            Some("/?offset=10")
        );
        // Whoever asks, and whatever they carry, is not the URL: no answer, so output that
        // varies by it is not cached.
        for other in [
            "user",
            "user.permissions",
            "session",
            "cookie:theme",
            "header:accept-language",
            "language@url",
            "language@header:accept-language",
            "theme@cookie:theme",
        ] {
            assert_eq!(request.value(&context(other)), None, "{other}");
        }
    }

    #[test]
    fn the_policy_is_applied_to_the_response_and_is_never_public_for_a_visitor() {
        let policy = CacheMetadata::new()
            .with_max_age(MaxAge::Seconds(300))
            .with_context(context("url.path"))
            .merged(
                &CacheMetadata::new()
                    .with_context(Context::user())
                    .with_context(Context::session()),
            )
            .http_policy(60);
        let mut response = ().into_response();
        apply_policy(&mut response, &policy);
        assert_eq!(
            response.headers().get(CACHE_CONTROL).expect("set"),
            "private, max-age=60"
        );
        assert_eq!(response.headers().get(VARY).expect("set"), "cookie");
        // Nothing to vary by: no `Vary` at all.
        let mut plain = ().into_response();
        apply_policy(&mut plain, &CacheMetadata::new().http_policy(0));
        assert_eq!(plain.headers().get(CACHE_CONTROL).expect("set"), "no-store");
        assert!(plain.headers().get(VARY).is_none());
    }

    #[test]
    fn cache_settings_map_onto_the_crates_backends() {
        use corlith_core::settings::CacheSettings as Settings;
        let mut settings = Settings {
            memory_max_entries: 5,
            backend: CacheBackendSetting::Memory,
            ..Settings::default()
        };
        let mapped = cache_settings_from(&settings);
        assert_eq!(mapped.backend, corlith_cache::BackendKind::Memory);
        assert_eq!(mapped.memory.max_entries, 5);
        assert!(!uses_database(&settings));
        for backend in [CacheBackendSetting::Database, CacheBackendSetting::Chain] {
            settings.backend = backend;
            assert!(uses_database(&settings));
        }
        settings.backend = CacheBackendSetting::None;
        assert!(!uses_database(&settings));
    }
}
