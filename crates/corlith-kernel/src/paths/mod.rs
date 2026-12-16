//! Human-friendly URLs and navigation, wired from `corlith-paths`: aliases, redirects,
//! menus, page metadata, `sitemap.xml` and `robots.txt`.
//!
//! * **Resolution** ([`resolve`]). A request no route matches is resolved by the router's
//!   fallback: an alias (the item's page is rendered by re-dispatching to `/content/<id>`,
//!   whose own access check applies, and a refused view answers exactly like an unknown path),
//!   then a redirect (an item target the visitor may not view is not found too), then 404.
//!   Paths are looked up only in their canonical form (`corlith_paths::canonical`); another
//!   spelling of a stored path answers 301 to it. Lookups are cached in the `paths` bin
//!   (positive entries only, so unknown paths make no entries), tagged [`ALIASES_TAG`] and
//!   [`REDIRECTS_TAG`]; every write records that invalidation inside its own transaction.
//!   The page cache keys pages by the internal path, so a changed alias cannot leave a stale
//!   page behind at the old path: the old path is resolved again, and redirects.
//! * **Reserved prefixes** come from the routes every module declares
//!   ([`corlith_paths::Reserved::from_routes`]), plus the asset and health paths.
//! * **Writes.** Changes in the admin (aliases, redirects, patterns, settings, menus) go
//!   through the authority gate ([`changes`]): under its lock, with an audit record in the same
//!   transaction. An item's alias and metadata are content: written with the item, from the
//!   content form or (generated from the content type's pattern) after any save.
//! * **Configuration and content.** `paths.settings`, `paths.pattern.<type>.<subtype>` and
//!   `menu.<name>` are configuration (exported and imported, owned by `paths.administer` and
//!   `menus.administer`); aliases, redirects and page metadata are content (never exported).
//! * **Hooks** ([`HOOK_ALIAS_GENERATE`], [`HOOK_PATH_RESOLVED`], [`HOOK_MENU_LINKS`]): see each
//!   constant for its class and failure semantics; the plugin hook policy classifies them.

mod changes;
mod layout;
mod resolve;

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_cache::{Cache, CacheBin, Computed, Tag};
use corlith_core::{
    Error, HookBus, MachineName, Permission, Result, ValidationErrors, handler_fn, msg,
};
use corlith_db::{Db, Tx};
use corlith_entity::{ConfigSchema, ConfigStore, Entity, EntityHook, SubtypeStore, hook_depth};
use corlith_jobs::Producer;
use corlith_paths::config::{
    ItemMeta, PATTERN_PREFIX, PathSettings, SETTINGS_DOCUMENT, SubtypePatterns, pattern_document,
};
use corlith_paths::menu::{MENU_PREFIX, Menu};
use corlith_paths::pattern::TokenValues;
use corlith_paths::slug::{AliasError, clean_alias, clean_segment, fit_alias};
use corlith_paths::store::{self, Alias, AliasRequest, PathStore, Redirect};
use corlith_paths::{NO_LANGUAGE, Reserved};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::context::AppContext;
use crate::jobs::{Job, JobError};
use crate::module::{Module, Registrar};
use crate::routes::Routes;

pub use changes::{
    FormPaths, MenuPlacement, RegenerateAliases, apply_form, check_held, create_menu, delete_alias,
    delete_menu, delete_redirect, enqueue_regenerate, held_with_review, item_link, item_link_id,
    parse_form, prune_redirects, regenerate, regenerate_status, save_menu, save_pattern,
    save_redirect, save_settings, set_alias,
};
pub use layout::{LayoutPage, home_urls, layout, resolved_menus};
pub(crate) use resolve::fallback;
pub use resolve::{Resolved, Via, internal_redirect, moved_to};

/// The module's name (reserved), provider of its permissions, hooks and tables.
pub const PATHS_MODULE: &str = corlith_paths::PROVIDER;
/// Who administers aliases, patterns, the sitemap and `robots.txt`.
pub const PATHS_ADMINISTER: &str = "paths.administer";
/// Who administers redirects to paths on this site.
pub const REDIRECTS_ADMINISTER: &str = "redirects.administer";
/// Who may make a redirect to another site (restricted: an open-redirect risk).
pub const REDIRECTS_EXTERNAL: &str = "redirects.external";
/// Who administers menus (and the "add to menu" control of the content form).
pub const MENUS_ADMINISTER: &str = "menus.administer";

/// Filter, **alter** (`Data::Entity(content)`): `{entity_type, subtype, id, title, pattern,
/// alias}` → the same with `alias` changed; any other change is refused. Fired when an alias
/// is generated from a pattern. The reply is cleaned and checked like any alias (reserved
/// prefixes refused). Fails closed: if a handler fails, or its alias is refused, no alias is
/// generated (an existing one is kept) and the failure is logged; the save itself stands.
pub const HOOK_ALIAS_GENERATE: &str = "path_alias.generate";
/// Notification, **observe** (`Data::Entity(content)`, reply ignored): `{entity_type, id,
/// path}` after a request was answered with the page of the item at alias `path`. Fired only
/// once the page was rendered (never for an item the visitor may not view). Nothing a handler
/// returns changes the response: no handler can redirect visitors or shadow a route. Failures
/// are ignored.
pub const HOOK_PATH_RESOLVED: &str = "path.resolved";
/// Filter, **alter** (`Data::Entity(content)`): `{entity_type, menu, links: [{id, title,
/// href, item}]}` (the visible links of one menu, flattened) → the same with `title`s changed;
/// anything else (ids, hrefs, the number or order of links) refuses the reply. Titles are
/// cleaned as text (never markup) and bounded. Fails closed: a failing handler or a refused
/// reply leaves that menu out of the page (empty), logged.
pub const HOOK_MENU_LINKS: &str = "menu_link.prepare";
/// Namespaces of those hooks, reserved for the kernel (no plugin can claim them as its own).
pub const HOOK_NAMESPACES: [&str; 3] = ["path", "path_alias", "menu_link"];

/// The hook policy's classification of the module's hooks (see each constant).
pub(crate) fn hook_classes() -> Vec<(&'static str, corlith_plugin::hook_policy::HookClass)> {
    use corlith_plugin::hook_policy::{Data, Effect, HookClass};
    let Ok(content) = content() else {
        return Vec::new();
    };
    vec![
        (
            HOOK_ALIAS_GENERATE,
            HookClass::new(Data::Entity(content.clone()), Effect::Alter),
        ),
        (
            HOOK_PATH_RESOLVED,
            HookClass::new(Data::Entity(content.clone()), Effect::Notify),
        ),
        (
            HOOK_MENU_LINKS,
            HookClass::new(Data::Entity(content), Effect::Alter),
        ),
    ]
}

/// Audit actions.
pub const ALIAS_UPDATE: &str = "paths.alias.update";
pub const ALIAS_DELETE: &str = "paths.alias.delete";
pub const ALIAS_REGENERATE: &str = "paths.alias.regenerate";
pub const PATTERN_UPDATE: &str = "paths.pattern.update";
pub const SETTINGS_UPDATE: &str = "paths.settings.update";
pub const REDIRECT_CREATE: &str = "redirect.create";
pub const REDIRECT_UPDATE: &str = "redirect.update";
pub const REDIRECT_DELETE: &str = "redirect.delete";
pub const REDIRECT_PRUNE: &str = "redirect.prune";
pub const MENU_CREATE: &str = "menu.create";
pub const MENU_UPDATE: &str = "menu.update";
pub const MENU_DELETE: &str = "menu.delete";
pub const MENU_INSTALL: &str = "menu.install";

/// Tags of what is read from the paths tables.
pub const ALIASES_TAG: &str = "paths:aliases";
pub const REDIRECTS_TAG: &str = "paths:redirects";
pub const META_TAG: &str = "paths:meta";
/// Tag of the menus as stored (every menu change also moves the authority tag).
pub const MENUS_TAG: &str = "paths:menus";
/// The bin lookups are cached in.
const BIN: &str = "paths";
/// How often counted redirect uses are written (per process).
pub const HIT_FLUSH_PERIOD: Duration = Duration::from_secs(30);
/// Most redirects counted between flushes (more flushes at once).
const HIT_BATCH: usize = 1000;

/// The `content` type: the only one with public pages.
fn content() -> Result<MachineName> {
    MachineName::new(crate::CONTENT)
}

fn tag(name: &str) -> Result<Tag> {
    Tag::new(name)
}

/// The prefixes the site's own routes own: the first segment of every route every module
/// declares, plus what is mounted beside the routes (the frontend assets, the health check).
/// Derived from the routes, so a new route reserves its prefix by existing.
pub(crate) fn reserved_prefixes(modules: &[Arc<dyn Module>]) -> Reserved {
    let mut reserved = Reserved::default();
    for module in modules {
        for (_, path) in module.routes().declared() {
            reserved.add(&path);
        }
    }
    reserved.add(crate::ASSET_PATH);
    reserved.add(crate::HEALTH_PATH);
    // The web API is mounted beside the routes, not declared by a module.
    reserved.add(crate::api::API_PREFIX);
    // Theme files are mounted beside the routes too.
    reserved.add(corlith_theme::ASSETS_MOUNT.trim_end_matches('/'));
    reserved.add(crate::themes::TOKENS_MOUNT.trim_end_matches('/'));
    reserved
}

/// The query context of the site itself (compiled-in maintenance: every item).
pub(crate) fn site_context() -> Value {
    json!({ "kind": "principal", "account": null, "roles": [], "admin": true, "permissions": [] })
}

// ---------------------------------------------------------------------------------------
// The module
// ---------------------------------------------------------------------------------------

/// Declares the permissions, applies the schema, installs the built-in menus, serves
/// `/robots.txt` and the sitemap, and runs alias regeneration as a background job.
#[derive(Debug, Clone, Default)]
pub struct PathsModule {
    producer: Arc<OnceLock<Producer>>,
}

impl PathsModule {
    pub(crate) fn new(producer: Arc<OnceLock<Producer>>) -> Self {
        Self { producer }
    }
}

#[async_trait]
impl Module for PathsModule {
    fn name(&self) -> &'static str {
        PATHS_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM, crate::jobs::JOBS_MODULE]
    }

    fn migrations(&self) -> &'static [corlith_db::schema::Migration] {
        corlith_paths::SCHEMA
    }

    fn permissions(&self) -> Vec<Permission> {
        permissions()
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.job::<RegenerateAliases, _, _>(|job, context, app| async move {
            regenerate(&app, &job, &context)
                .await
                .map(drop)
                .map_err(JobError::retry)
        });
    }

    fn routes(&self) -> Routes {
        Routes::new()
            .get("/robots.txt", resolve::robots)
            .get("/sitemap.xml", resolve::sitemap_index)
            .get("/sitemap/{page}", resolve::sitemap_page)
    }

    fn job_producer(&self, producer: Producer) {
        let _ = self.producer.set(producer);
    }

    async fn install(&self, ctx: &AppContext) -> Result<()> {
        changes::install_menus(ctx).await
    }
}

/// The module's permissions.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(
            PATHS_MODULE,
            PATHS_ADMINISTER,
            msg!("kernel-paths-permission-aliases"),
        )
        .description(msg!("kernel-paths-permission-aliases-description")),
        Permission::new(
            PATHS_MODULE,
            REDIRECTS_ADMINISTER,
            msg!("kernel-paths-permission-redirects"),
        )
        .description(msg!("kernel-paths-permission-redirects-description")),
        Permission::new(
            PATHS_MODULE,
            REDIRECTS_EXTERNAL,
            msg!("kernel-paths-permission-external"),
        )
        .description(msg!("kernel-paths-permission-external-description"))
        .restricted(),
        Permission::new(
            PATHS_MODULE,
            MENUS_ADMINISTER,
            msg!("kernel-paths-permission-menus"),
        )
        .description(msg!("kernel-paths-permission-menus-description")),
    ]
}

// ---------------------------------------------------------------------------------------
// The save that the content form drives
// ---------------------------------------------------------------------------------------

tokio::task_local! {
    /// The depth of an entity operation whose alias the content form sets itself.
    static FORM_SAVE: u32;
}

/// Run the entity operation `work` as the content form's: the alias is set by the form
/// afterwards ([`apply_form`]), so the after-save handler does not generate one for it.
pub async fn by_form<F: Future>(work: F) -> F::Output {
    FORM_SAVE.scope(hook_depth(), work).await
}

fn saved_by_form() -> bool {
    FORM_SAVE
        .try_with(|depth| hook_depth() == depth + 1)
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------------------

/// Counted redirect uses not yet written.
#[derive(Debug)]
struct Hits {
    counts: HashMap<Uuid, (u64, DateTime<Utc>)>,
    flushed: Instant,
}

/// Aliases, redirects and their caches (cheap to clone).
#[derive(Debug, Clone)]
pub struct PathsService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    store: PathStore,
    config: ConfigStore,
    subtypes: SubtypeStore,
    hooks: Arc<HookBus>,
    cache: Cache,
    bin: CacheBin,
    reserved: Reserved,
    /// `app.base_url`'s origin, without a trailing slash.
    origin: String,
    /// `app.name`: the site name when none was saved.
    default_site_name: String,
    producer: Arc<OnceLock<Producer>>,
    hits: Mutex<Hits>,
}

/// What [`PathsService::new`] needs.
pub(crate) struct PathsWiring {
    pub db: Db,
    pub config: ConfigStore,
    pub subtypes: SubtypeStore,
    pub hooks: Arc<HookBus>,
    pub cache: Cache,
    pub reserved: Reserved,
    pub origin: String,
    pub default_site_name: String,
    pub producer: Arc<OnceLock<Producer>>,
}

/// What an alias lookup finds: the item shown at the path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AliasHit {
    pub entity_type: String,
    pub entity_id: Uuid,
    pub path: String,
}

impl PathsService {
    pub(crate) fn new(wiring: PathsWiring) -> Result<Self> {
        let service = Self {
            inner: Arc::new(Inner {
                store: PathStore::new(wiring.db),
                config: wiring.config,
                subtypes: wiring.subtypes,
                hooks: wiring.hooks,
                bin: wiring.cache.bin(MachineName::new(BIN)?),
                cache: wiring.cache,
                reserved: wiring.reserved,
                origin: wiring.origin.trim_end_matches('/').to_owned(),
                default_site_name: wiring.default_site_name,
                producer: wiring.producer,
                hits: Mutex::new(Hits {
                    counts: HashMap::new(),
                    flushed: Instant::now(),
                }),
            }),
        };
        service.inner.config.register_schema(Arc::new(PathsSchema {
            reserved: service.inner.reserved.clone(),
        }));
        service.inner.config.register_schema(Arc::new(MenuSchema));
        Ok(service)
    }

    /// The bin lookups and resolved menus are cached in.
    pub(crate) fn bin(&self) -> &CacheBin {
        &self.inner.bin
    }

    /// The prefixes no alias or redirect may take.
    pub fn reserved(&self) -> &Reserved {
        &self.inner.reserved
    }

    /// The storage (reads).
    pub fn store(&self) -> &PathStore {
        &self.inner.store
    }

    /// `app.base_url`'s origin (no trailing slash): every absolute URL starts with it.
    pub fn origin(&self) -> &str {
        &self.inner.origin
    }

    /// The absolute URL of the canonical path `path` on this site (from `app.base_url`).
    pub fn absolute(&self, path: &str) -> String {
        format!("{}{}", self.inner.origin, corlith_paths::encode(path))
    }

    pub(crate) fn producer(&self) -> Option<&Producer> {
        self.inner.producer.get()
    }

    /// Register the after-save and after-delete handlers of content items.
    pub(crate) fn register_hooks(&self, hooks: &HookBus) -> Result<()> {
        let content = content()?;
        let service = self.clone();
        hooks.register(
            EntityHook::Saved.for_type(&content),
            PATHS_MODULE,
            HookBus::DEFAULT_PRIORITY,
            handler_fn(move |payload: Value| {
                let service = service.clone();
                async move {
                    if !saved_by_form()
                        && let Ok(entity) = serde_json::from_value::<Entity>(payload)
                        && let Err(error) = service.refresh_generated(&entity).await
                    {
                        tracing::warn!(%error, id = %entity.id, "could not generate the alias of a saved item");
                    }
                    Ok(Value::Null)
                }
            }),
        );
        let service = self.clone();
        hooks.register(
            EntityHook::Deleted.for_type(&content),
            PATHS_MODULE,
            HookBus::DEFAULT_PRIORITY,
            handler_fn(move |payload: Value| {
                let service = service.clone();
                async move {
                    // A deleted translation takes its language's alias of the item with it; a
                    // deleted item everything that names it.
                    let translation = serde_json::from_value::<Entity>(payload.clone())
                        .ok()
                        .filter(Entity::is_translation);
                    if let Some(translation) = translation {
                        if let Err(error) = service
                            .remove_alias_in(translation.item_id(), &translation.langcode)
                            .await
                        {
                            tracing::warn!(%error, id = %translation.id, "could not remove the alias of a deleted translation");
                        }
                    } else if let Some(id) = payload
                        .get("id")
                        .and_then(Value::as_str)
                        .and_then(|id| Uuid::parse_str(id).ok())
                        && let Err(error) = service.forget(id).await
                    {
                        tracing::warn!(%error, %id, "could not remove the aliases of a deleted item");
                    }
                    Ok(Value::Null)
                }
            }),
        );
        Ok(())
    }

    // -- configuration ----------------------------------------------------------------

    /// A configuration document through the cache (tagged with the document and the
    /// authority tag, which every gate change — configuration import included — moves).
    async fn document<T>(&self, name: &str) -> Result<Option<T>>
    where
        T: Serialize + for<'de> Deserialize<'de>,
    {
        let read = || async {
            match self.inner.config.get_as::<T>(name).await {
                Ok(found) => Ok(found),
                Err(Error::Config(message)) => {
                    tracing::error!(%message, document = name, "a stored paths document is malformed; ignored");
                    Ok(None)
                }
                Err(error) => Err(error),
            }
        };
        let cached = self
            .inner
            .bin
            .get_or_compute_json(&format!("doc:{name}"), || async {
                Ok(Computed::value(
                    read().await?,
                    vec![Tag::config(name)?, crate::pages::authority_tag()?],
                ))
            })
            .await;
        match cached {
            Ok(Some(found)) => Ok(found),
            Ok(None) => read().await,
            Err(error) => {
                tracing::warn!(%error, "the cache failed; reading a paths document directly");
                read().await
            }
        }
    }

    /// The site-wide settings (defaults when none were saved).
    pub async fn settings(&self) -> Result<PathSettings> {
        Ok(self
            .document::<PathSettings>(SETTINGS_DOCUMENT)
            .await?
            .unwrap_or_default())
    }

    /// The patterns of a content type, if it has any.
    pub async fn patterns(
        &self,
        entity_type: &str,
        subtype: &str,
    ) -> Result<Option<SubtypePatterns>> {
        self.document(&pattern_document(entity_type, subtype)).await
    }

    /// Every menu, by name.
    pub async fn menus(&self) -> Result<Vec<Menu>> {
        let read = || async {
            let documents = self.inner.config.list(MENU_PREFIX).await?;
            let mut menus = Vec::new();
            for (name, data) in documents {
                match serde_json::from_value::<Menu>(data) {
                    Ok(menu) => menus.push(menu),
                    Err(error) => {
                        tracing::error!(%error, document = %name, "a stored menu is malformed; ignored");
                    }
                }
            }
            Ok::<_, Error>(menus)
        };
        let cached = self
            .inner
            .bin
            .get_or_compute_json("menus", || async {
                Ok(Computed::value(
                    read().await?,
                    vec![tag(MENUS_TAG)?, crate::pages::authority_tag()?],
                ))
            })
            .await;
        match cached {
            Ok(Some(menus)) => Ok(menus),
            Ok(None) => read().await,
            Err(error) => {
                tracing::warn!(%error, "the cache failed; reading the menus directly");
                read().await
            }
        }
    }

    /// The menu `name`.
    pub async fn menu(&self, name: &str) -> Result<Menu> {
        self.menus()
            .await?
            .into_iter()
            .find(|menu| menu.name.as_str() == name)
            .ok_or_else(|| Error::not_found("menu"))
    }

    // -- lookups ------------------------------------------------------------------------

    /// Through the cache, storing only what was found: a key is computed (and stored) only
    /// after the database said it exists, so unknown paths never make cache entries.
    async fn found<T, F, Fut>(&self, key: &str, tags: &[&str], read: F) -> Result<Option<T>>
    where
        T: Serialize + for<'de> Deserialize<'de> + Clone,
        F: Fn() -> Fut,
        Fut: Future<Output = Result<Option<T>>>,
    {
        match self.inner.bin.get_json::<T>(key).await {
            Ok(Some(hit)) => return Ok(Some(hit)),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "the paths cache failed; reading directly");
                return read().await;
            }
        }
        let Some(found) = read().await? else {
            return Ok(None);
        };
        let tags: Vec<Tag> = tags.iter().map(|name| tag(name)).collect::<Result<_>>()?;
        let stored = self
            .inner
            .bin
            .get_or_compute_json(key, || async {
                // Read again under the cache's snapshot: what is stored is never older.
                match read().await? {
                    Some(value) => Ok(Computed::value(value, tags)),
                    None => Ok(Computed::absent(Duration::from_secs(1), tags)),
                }
            })
            .await;
        match stored {
            Ok(value) => Ok(value),
            Err(error) => {
                tracing::warn!(%error, "could not cache a paths lookup");
                Ok(Some(found))
            }
        }
    }

    /// The alias at the canonical path `path`.
    pub async fn alias_at(&self, path: &str) -> Result<Option<AliasHit>> {
        self.found(&format!("alias:{path}"), &[ALIASES_TAG], || async {
            Ok(self
                .inner
                .store
                .alias_at(NO_LANGUAGE, path)
                .await?
                .map(|alias| AliasHit {
                    entity_type: alias.entity_type,
                    entity_id: alias.entity_id,
                    path: alias.path,
                }))
        })
        .await
    }

    /// The alias path of item `id` (of the `content` type), if it has one.
    pub async fn alias_of(&self, id: Uuid) -> Result<Option<String>> {
        let read = || async {
            Ok(self
                .inner
                .store
                .alias_of(crate::CONTENT, id, NO_LANGUAGE)
                .await?
                .map(|alias| alias.path))
        };
        let tags = || -> Result<Vec<Tag>> { Ok(vec![tag(ALIASES_TAG)?]) };
        let cached = self
            .inner
            .bin
            .get_or_compute_json(&format!("item:{id}"), || async {
                Ok(Computed::value(read().await?, tags()?))
            })
            .await;
        match cached {
            Ok(Some(path)) => Ok(path),
            Ok(None) => read().await,
            Err(error) => {
                tracing::warn!(%error, "the paths cache failed; reading directly");
                read().await
            }
        }
    }

    /// The alias at the canonical path `path` in language `code`'s own slot (a translation's
    /// alias), if any; `None` for the site-wide slot. It names a version that may be hidden:
    /// a request resolves it only for a principal `translation::slot_shown` allows
    /// (fourteenth review E3).
    pub async fn alias_in_slot(&self, path: &str, code: &str) -> Result<Option<AliasHit>> {
        if code == NO_LANGUAGE {
            return Ok(None);
        }
        self.found(&format!("alias:{code}:{path}"), &[ALIASES_TAG], || async {
            Ok(self
                .inner
                .store
                .alias_at(code, path)
                .await?
                .map(|alias| AliasHit {
                    entity_type: alias.entity_type,
                    entity_id: alias.entity_id,
                    path: alias.path,
                }))
        })
        .await
    }

    /// The alias item `id` has in language `code` (a translation's alias slot), if any.
    pub async fn alias_of_in(&self, id: Uuid, code: &str) -> Result<Option<String>> {
        if code == NO_LANGUAGE {
            return self.alias_of(id).await;
        }
        let read = || async {
            Ok(self
                .inner
                .store
                .alias_of(crate::CONTENT, id, code)
                .await?
                .map(|alias| alias.path))
        };
        let cached = self
            .inner
            .bin
            .get_or_compute_json(&format!("item:{id}:{code}"), || async {
                Ok(Computed::value(read().await?, vec![tag(ALIASES_TAG)?]))
            })
            .await;
        match cached {
            Ok(Some(path)) => Ok(path),
            Ok(None) => read().await,
            Err(error) => {
                tracing::warn!(%error, "the paths cache failed; reading directly");
                read().await
            }
        }
    }

    /// The redirect at the canonical path `source` for a request in language `code`: one in
    /// that language's slot (left when a translation's alias changed), else a site-wide one.
    pub async fn redirect_at_in(&self, source: &str, code: &str) -> Result<Option<Redirect>> {
        if code != NO_LANGUAGE {
            let found = self
                .found(
                    &format!("redirect:{code}:{source}"),
                    &[REDIRECTS_TAG],
                    || async { self.inner.store.redirect_at(code, source).await },
                )
                .await?;
            if found.is_some() {
                return Ok(found);
            }
        }
        self.redirect_at(source).await
    }

    /// The address of each of `ids` (items of the `content` type): its alias, else
    /// `/content/<id>` — both spelled for a link.
    pub async fn addresses(&self, ids: &[Uuid]) -> Result<HashMap<Uuid, String>> {
        let aliases = self
            .inner
            .store
            .aliases_of(crate::CONTENT, ids, NO_LANGUAGE)
            .await?;
        Ok(ids
            .iter()
            .map(|id| {
                let path = aliases
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| format!("/content/{}", id.hyphenated()));
                (*id, corlith_paths::encode(&path))
            })
            .collect())
    }

    /// The redirect at the canonical path `source`.
    pub async fn redirect_at(&self, source: &str) -> Result<Option<Redirect>> {
        self.found(&format!("redirect:{source}"), &[REDIRECTS_TAG], || async {
            self.inner.store.redirect_at(NO_LANGUAGE, source).await
        })
        .await
    }

    /// The page metadata item `id` sets for itself (empty when none).
    pub async fn item_meta(&self, id: Uuid) -> Result<ItemMeta> {
        let read = || async { Ok(self.inner.store.metadata(id).await?.unwrap_or_default()) };
        let cached = self
            .inner
            .bin
            .get_or_compute_json(&format!("meta:{id}"), || async {
                Ok(Computed::value(read().await?, vec![tag(META_TAG)?]))
            })
            .await;
        match cached {
            Ok(Some(meta)) => Ok(meta),
            Ok(None) => read().await,
            Err(error) => {
                tracing::warn!(%error, "the paths cache failed; reading directly");
                read().await
            }
        }
    }

    // -- aliases ------------------------------------------------------------------------

    /// `text` as an alias: cleaned, not empty, not starting with a reserved prefix. Errors
    /// keyed `field`.
    pub async fn check_alias(&self, text: &str, field: &str) -> Result<String> {
        let settings = self.settings().await?;
        let cleaned = clean_alias(text, settings.transliterate)
            .map_err(|error| Error::invalid(field, error.message()))?;
        if let Some(prefix) = self.inner.reserved.reserved_by(&cleaned) {
            return Err(Error::invalid(
                field,
                AliasError::Reserved(prefix).message(),
            ));
        }
        Ok(cleaned)
    }

    /// The site's name (the saved one, else `app.name`).
    async fn site_name(&self) -> String {
        match self
            .inner
            .config
            .get_as::<crate::SiteConfig>(crate::SITE_CONFIG)
            .await
        {
            Ok(Some(site)) => site.name,
            _ => self.inner.default_site_name.clone(),
        }
    }

    /// The token values of `entity`.
    pub(crate) async fn token_values(&self, entity: &Entity) -> TokenValues {
        let label = match self
            .inner
            .subtypes
            .get(&entity.entity_type, &entity.subtype)
            .await
        {
            Ok(subtype) => subtype.label,
            Err(_) => entity.subtype.to_string(),
        };
        TokenValues {
            title: entity.title.clone(),
            subtype: entity.subtype.to_string(),
            subtype_label: label,
            id: entity.id.hyphenated().to_string(),
            created: entity.created_at,
            site: self.site_name().await,
        }
    }

    /// The alias `entity`'s content type pattern gives it, after the
    /// [`HOOK_ALIAS_GENERATE`] handlers; `None` when there is no pattern or it gives nothing
    /// usable (see the hook's failure semantics).
    pub async fn generate(&self, entity: &Entity) -> Result<Option<String>> {
        let Some(patterns) = self
            .patterns(entity.entity_type.as_str(), entity.subtype.as_str())
            .await?
        else {
            return Ok(None);
        };
        if patterns.alias.is_empty() {
            return Ok(None);
        }
        let settings = self.settings().await?;
        let values = self.token_values(entity).await;
        let rendered = patterns.alias.render(&values, |value| {
            clean_segment(value, settings.transliterate)
        });
        let Ok(mut alias) = fit_alias(&rendered, settings.transliterate) else {
            return Ok(None);
        };
        if self
            .inner
            .hooks
            .idle([HOOK_ALIAS_GENERATE])
            .is_ok_and(|idle| !idle)
        {
            let payload = json!({
                "entity_type": entity.entity_type,
                "subtype": entity.subtype,
                "id": entity.id,
                "title": entity.title,
                "pattern": patterns.alias,
                "alias": alias,
            });
            let reply = match self
                .inner
                .hooks
                .try_filter(HOOK_ALIAS_GENERATE, payload)
                .await
            {
                Ok(reply) => reply,
                Err(error) => {
                    tracing::warn!(%error, id = %entity.id, "{HOOK_ALIAS_GENERATE} failed; no alias generated");
                    return Ok(None);
                }
            };
            let Some(altered) = reply.get("alias").and_then(Value::as_str) else {
                tracing::warn!(id = %entity.id, "{HOOK_ALIAS_GENERATE} returned no alias; none generated");
                return Ok(None);
            };
            match fit_alias(altered, settings.transliterate) {
                Ok(cleaned) => alias = cleaned,
                Err(_) => return Ok(None),
            }
        }
        if self.inner.reserved.is_reserved(&alias) {
            tracing::warn!(id = %entity.id, %alias, "a generated alias starts with a reserved prefix; none generated");
            return Ok(None);
        }
        Ok(Some(alias))
    }

    /// Write `request` in a transaction of its own (with the invalidation of alias lookups
    /// recorded in it), retrying when a concurrent write took the same path.
    pub(crate) async fn write_alias(&self, request: &AliasRequest) -> Result<store::AliasChange> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let mut tx = self.inner.store.db().begin_write().await?;
            match store::assign_alias(&mut tx, request).await {
                Ok(change) => {
                    self.invalidate_in(&mut tx, &[ALIASES_TAG, REDIRECTS_TAG])
                        .await?;
                    tx.commit().await?;
                    self.invalidated(&[ALIASES_TAG, REDIRECTS_TAG]).await;
                    return Ok(change);
                }
                Err(error) if attempt < 3 && corlith_db::unique_violation(&error).is_some() => {
                    tx.rollback().await?;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Remove item `id`'s alias (its path then redirects to the item).
    pub(crate) async fn remove_alias(&self, id: Uuid) -> Result<Option<Alias>> {
        let mut tx = self.inner.store.db().begin_write().await?;
        let removed = store::remove_alias(&mut tx, crate::CONTENT, id, NO_LANGUAGE, true).await?;
        self.invalidate_in(&mut tx, &[ALIASES_TAG, REDIRECTS_TAG])
            .await?;
        tx.commit().await?;
        self.invalidated(&[ALIASES_TAG, REDIRECTS_TAG]).await;
        Ok(removed)
    }

    /// Remove item `id`'s alias in language `code` (a translation's), leaving no redirect: the
    /// translation is gone, and its path now answers with the item's other versions or not at
    /// all.
    pub(crate) async fn remove_alias_in(&self, id: Uuid, code: &str) -> Result<Option<Alias>> {
        let mut tx = self.inner.store.db().begin_write().await?;
        let removed = store::remove_alias(&mut tx, crate::CONTENT, id, code, false).await?;
        self.invalidate_in(&mut tx, &[ALIASES_TAG, REDIRECTS_TAG])
            .await?;
        tx.commit().await?;
        self.invalidated(&[ALIASES_TAG, REDIRECTS_TAG]).await;
        Ok(removed)
    }

    /// Store the metadata item `id` sets for itself.
    pub(crate) async fn write_meta(&self, id: Uuid, meta: &ItemMeta) -> Result<()> {
        let mut tx = self.inner.store.db().begin_write().await?;
        store::set_metadata(&mut tx, crate::CONTENT, id, meta).await?;
        self.invalidate_in(&mut tx, &[META_TAG]).await?;
        tx.commit().await?;
        self.invalidated(&[META_TAG]).await;
        Ok(())
    }

    /// After any save not made by the content form: a generated (not manual) alias follows
    /// the pattern and the title; an item without an alias gets one when its type has a
    /// pattern (a translation only once it is published).
    pub async fn refresh_generated(&self, entity: &Entity) -> Result<()> {
        if entity.entity_type.as_str() != crate::CONTENT {
            return Ok(());
        }
        // A translation's alias is its item's alias in the translation's language.
        let (item, langcode) = if entity.is_translation() {
            (entity.item_id(), entity.langcode.as_str())
        } else {
            (entity.id, NO_LANGUAGE)
        };
        let current = self
            .inner
            .store
            .alias_of(crate::CONTENT, item, langcode)
            .await?;
        if current.as_ref().is_some_and(|alias| alias.manual) {
            return Ok(());
        }
        if awaits_publication(entity, current.as_ref()) {
            return Ok(());
        }
        let Some(wanted) = self.generate(entity).await? else {
            return Ok(());
        };
        if current.as_ref().is_some_and(|alias| alias.path == wanted) {
            return Ok(());
        }
        self.write_alias(&AliasRequest {
            entity_type: crate::CONTENT.to_owned(),
            entity_id: item,
            langcode: langcode.to_owned(),
            path: wanted,
            manual: false,
        })
        .await
        .map(drop)
    }

    /// Forget a deleted item: its alias, the redirects to it and its metadata.
    pub async fn forget(&self, id: Uuid) -> Result<()> {
        let mut tx = self.inner.store.db().begin_write().await?;
        store::forget_item(&mut tx, crate::CONTENT, id).await?;
        self.invalidate_in(&mut tx, &[ALIASES_TAG, REDIRECTS_TAG, META_TAG])
            .await?;
        tx.commit().await?;
        self.invalidated(&[ALIASES_TAG, REDIRECTS_TAG, META_TAG])
            .await;
        Ok(())
    }

    // -- cache --------------------------------------------------------------------------

    /// Record the invalidation of `tags` in `tx` (it lands with the change, or not at all).
    pub(crate) async fn invalidate_in(&self, tx: &mut Tx, tags: &[&str]) -> Result<()> {
        let tags: Vec<Tag> = tags.iter().map(|name| tag(name)).collect::<Result<_>>()?;
        self.inner.cache.invalidate_in(tx, &tags).await.map(drop)
    }

    /// After the commit: this process forgets at once (the recorded invalidation reaches the
    /// other instances' memory tiers within the sync interval).
    pub(crate) async fn invalidated(&self, tags: &[&str]) {
        let Ok(tags) = tags
            .iter()
            .map(|name| tag(name))
            .collect::<Result<Vec<Tag>>>()
        else {
            return;
        };
        if let Err(error) = self.inner.cache.invalidate_tags(&tags).await {
            tracing::warn!(%error, "the paths cache invalidation failed; it stays pending");
        }
    }

    // -- redirect use -------------------------------------------------------------------

    /// Count one use of redirect `id`. Uses are written in batches (at most every
    /// [`HIT_FLUSH_PERIOD`], or when many redirects were used), never per request.
    pub(crate) fn count_hit(&self, id: Uuid) {
        let due = {
            let mut hits = self
                .inner
                .hits
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let entry = hits.counts.entry(id).or_insert((0, Utc::now()));
            entry.0 = entry.0.saturating_add(1);
            entry.1 = Utc::now();
            hits.counts.len() >= HIT_BATCH || hits.flushed.elapsed() >= HIT_FLUSH_PERIOD
        };
        if due {
            let service = self.clone();
            tokio::spawn(async move {
                if let Err(error) = service.flush_hits().await {
                    tracing::warn!(%error, "could not record redirect uses");
                }
            });
        }
    }

    /// Write the counted redirect uses now.
    pub async fn flush_hits(&self) -> Result<()> {
        let counts: Vec<(Uuid, u64, DateTime<Utc>)> = {
            let mut hits = self
                .inner
                .hits
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            hits.flushed = Instant::now();
            hits.counts
                .drain()
                .map(|(id, (count, at))| (id, count, at))
                .collect()
        };
        if counts.is_empty() {
            return Ok(());
        }
        self.inner.store.record_hits(&counts).await
    }
}

/// The documents of `paths.*`, checked on import: settings ([`PathSettings`]) and patterns
/// ([`SubtypePatterns`], named like their document; alias patterns whose literal start is a
/// reserved prefix are refused).
#[derive(Debug)]
struct PathsSchema {
    reserved: Reserved,
}

impl ConfigSchema for PathsSchema {
    fn prefix(&self) -> &str {
        "paths."
    }

    /// A subtype's patterns: named like the subtype, which they also hold.
    fn rename_subtype(
        &self,
        name: &str,
        data: &Value,
        rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        let old = pattern_document(rename.entity_type.as_str(), rename.from.as_str());
        (name == old).then(|| {
            let mut data = data.clone();
            if data.get("subtype").is_some() {
                data["subtype"] = Value::String(rename.to.to_string());
            }
            (
                pattern_document(rename.entity_type.as_str(), rename.to.as_str()),
                data,
            )
        })
    }

    /// Patterns, the sitemap's and robots.txt's settings: tokens and addresses, no text to translate.
    fn translatable(&self, _name: &str, _data: &Value) -> Vec<corlith_entity::TranslatableText> {
        Vec::new()
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if name == SETTINGS_DOCUMENT {
            match serde_json::from_value::<PathSettings>(data.clone()) {
                Ok(settings) => {
                    if let Err(problems) = settings.checked() {
                        for (field, messages) in problems.iter() {
                            for message in messages {
                                errors.add(field, message.clone());
                            }
                        }
                    }
                }
                Err(error) => {
                    errors.add(
                        "",
                        msg!("kernel-paths-not-settings", error = error.to_string()),
                    );
                }
            }
        } else if name.starts_with(PATTERN_PREFIX) {
            match serde_json::from_value::<SubtypePatterns>(data.clone()) {
                Ok(patterns) => {
                    if pattern_document(patterns.entity_type.as_str(), patterns.subtype.as_str())
                        != name
                    {
                        errors.add("", msg!("kernel-paths-other-type"));
                    }
                    if let Some(problem) = changes::pattern_problem(&self.reserved, &patterns) {
                        errors.add("alias", problem);
                    }
                }
                Err(error) => {
                    errors.add(
                        "",
                        msg!("kernel-paths-not-patterns", error = error.to_string()),
                    );
                }
            }
        } else {
            errors.add("", msg!("kernel-language-unknown-document"));
        }
        errors
    }
}

/// The schema of `menu.*` documents: a menu named like its document that passes every
/// check of the menu editor.
#[derive(Debug)]
struct MenuSchema;

/// The translatable members of a menu document: its label and each link's title (keyed by
/// the link's id, at any depth).
fn menu_translatable(data: &Value) -> Vec<corlith_entity::TranslatableText> {
    use corlith_entity::config_translation::pointer;
    fn visit(
        members: &mut corlith_entity::Members<'_>,
        at: &mut Vec<String>,
        links: &[(usize, String)],
    ) {
        for (index, id) in links {
            at.push(index.to_string());
            let mut title = at.clone();
            title.push("title".to_owned());
            members.line(
                format!("links.{id}.title"),
                pointer(&title),
                corlith_paths::menu::MAX_TITLE_CHARS,
            );
            at.push("children".to_owned());
            let children = members.named(&pointer(at.as_slice()), "id");
            visit(members, at, &children);
            at.pop();
            at.pop();
        }
    }
    let mut members = corlith_entity::Members::new(data);
    members.line(
        "label",
        pointer(&["label"]),
        corlith_paths::menu::MAX_TITLE_CHARS,
    );
    let mut at = vec!["links".to_owned()];
    let links = members.named("/links", "id");
    visit(&mut members, &mut at, &links);
    members.finish()
}

impl ConfigSchema for MenuSchema {
    fn prefix(&self) -> &str {
        MENU_PREFIX
    }

    /// Menus link items by id and paths by address: they name no subtype.
    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    fn translatable(&self, _name: &str, data: &Value) -> Vec<corlith_entity::TranslatableText> {
        menu_translatable(data)
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        match serde_json::from_value::<Menu>(data.clone()) {
            Ok(menu) => {
                if corlith_paths::menu::document(menu.name.as_str()) != name {
                    errors.add("", msg!("kernel-paths-other-menu"));
                }
                if let Err(problems) = menu.normalised() {
                    for (field, messages) in problems.iter() {
                        for message in messages {
                            errors.add(field, message.clone());
                        }
                    }
                }
            }
            Err(error) => {
                errors.add(
                    "",
                    msg!(
                        "kernel-paths-not-a-menu-document",
                        error = error.to_string()
                    ),
                );
            }
        }
        errors
    }
}

impl Job for RegenerateAliases {
    const TYPE: &'static str = "paths.regenerate";

    fn summary(&self) -> Value {
        json!({ "subtype": self.subtype })
    }
}

/// Whether `entity` is a translation that was never published and has no alias (`current`):
/// it gets no generated alias yet (fifteenth review F9, F20) — its slug would come from a
/// title under embargo, and every later title would leave a redirect at the slug before it.
/// It gets one when it is first published.
pub(crate) fn awaits_publication(entity: &Entity, current: Option<&store::Alias>) -> bool {
    entity.is_translation() && !entity.status && current.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_and_hooks() {
        let permissions = permissions();
        let restricted: Vec<&str> = permissions
            .iter()
            .filter(|p| p.restricted)
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(restricted, [REDIRECTS_EXTERNAL]);
        assert_eq!(permissions.len(), 4);
        for hook in [HOOK_ALIAS_GENERATE, HOOK_PATH_RESOLVED, HOOK_MENU_LINKS] {
            let namespace = hook.split('.').next().expect("namespace");
            assert!(HOOK_NAMESPACES.contains(&namespace), "{hook}");
        }
    }

    #[test]
    fn the_hook_policy_classifies_every_hook_and_reserves_its_namespaces() {
        use corlith_plugin::hook_policy::{Classification, Data, Effect};
        let policy = crate::plugins::kernel_hook_policy([PATHS_MODULE]);
        let plugin = MachineName::new("probe").expect("name");
        let class = |hook: &str| match policy.classify(&plugin, hook) {
            Classification::Class(class) => Some(class),
            _ => None,
        };
        let content = Data::Entity(MachineName::new("content").expect("name"));
        for (hook, effect) in [
            (HOOK_ALIAS_GENERATE, Effect::Alter),
            (HOOK_PATH_RESOLVED, Effect::Notify),
            (HOOK_MENU_LINKS, Effect::Alter),
        ] {
            let found = class(hook).expect(hook);
            assert_eq!(
                (found.data, found.effect),
                (content.clone(), effect),
                "{hook}"
            );
        }
        // A plugin named like a namespace cannot claim it as its own.
        for namespace in HOOK_NAMESPACES.into_iter().chain([PATHS_MODULE]) {
            let named = MachineName::new(namespace).expect("name");
            assert!(
                !matches!(
                    policy.classify(&named, &format!("{namespace}.anything")),
                    Classification::Class(_)
                ),
                "{namespace}"
            );
        }
    }
}
