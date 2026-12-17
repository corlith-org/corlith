//! Human-friendly URLs and navigation, wired from `corlith-paths`: aliases, redirects,
//! menus, page metadata, `sitemap.xml` and `robots.txt`.
//!
//! * **Routed types** ([`routed`]). The entity types with public pages — `content` at
//!   `/content/<id>`, `term` at `/term/<id>` — are declared by the modules that own them;
//!   everything here asks that registry instead of naming a type. Aliases, redirects and
//!   claims are one namespace for every type: one path names one item, whatever its type.
//! * **Resolution** ([`resolve`]). A request no route matches is resolved by the router's
//!   fallback: an alias (the item's page is rendered by re-dispatching to its internal path,
//!   `/<prefix>/<id>`, whose own access check applies, and a refused view answers exactly like
//!   an unknown path), then a redirect (an item target the visitor may not view is not found
//!   too), then 404.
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
//!   item form or (generated from its subtype's pattern: [`generated`]) after any save.
//! * **Configuration and content.** `paths.settings`, `paths.pattern.<type>.<subtype>` and
//!   `menu.<name>` are configuration (exported and imported, owned by `paths.administer` and
//!   `menus.administer`); aliases, redirects and page metadata are content (never exported).
//! * **Hooks** ([`hook_alias_generate`], [`hook_path_resolved`], [`hook_menu_links`]): typed
//!   per routed type like the entity hooks (`path_alias.<type>.generate`, …), so a plugin
//!   receives only the types its capabilities name; see each function for the class and
//!   failure semantics; the plugin hook policy classifies them ([`hook_classes`]).

mod changes;
mod generated;
mod layout;
mod resolve;
pub mod routed;
mod sources;

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_cache::{Cache, CacheBin, Computed, Tag};
use corlith_core::{Error, Identifier, Permission, Result, ValidationErrors, msg};
use corlith_db::{Db, Tx};
use corlith_entity::{ConfigSchema, ConfigStore, Entity, hook_depth};
use corlith_jobs::Producer;
use corlith_paths::config::{
    ItemMeta, PATTERN_PREFIX, PathSettings, SETTINGS_DOCUMENT, SubtypePatterns, pattern_document,
};
use corlith_paths::menu::{MENU_PREFIX, Menu};
use corlith_paths::slug::{AliasError, clean_alias};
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
pub use generated::{FollowTerm, by_tree, refresh_generated};
pub(crate) use generated::{follow_unknown_sources, register_hooks, token_values};
pub use layout::{LayoutPage, home_urls, layout, resolved_menus};
pub(crate) use resolve::fallback;
pub(crate) use resolve::{AliasFound, alias_for_visit, redirect_location};
pub use resolve::{Resolved, Via, internal_redirect, moved_to};
pub use routed::{RoutedType, RoutedTypes};
pub(crate) use sources::shown as address_shown;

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

/// `path_alias.<type>.generate` — filter, **alter** (`Data::Entity(<type>)`):
/// `{entity_type, subtype, id, title, pattern, alias}` → the same with `alias` changed; any
/// other change is refused. Fired when an alias is generated from a pattern for an item of
/// `entity_type`. The reply is cleaned and checked like any alias (reserved prefixes refused).
/// Fails closed: if a handler fails, or its alias is refused, no alias is generated (an
/// existing one is kept) and the failure is logged; the save itself stands.
pub fn hook_alias_generate(entity_type: &str) -> String {
    format!("path_alias.{entity_type}.generate")
}

/// `path.<type>.resolved` — notification, **observe** (`Data::Entity(<type>)`, reply
/// ignored): `{entity_type, id, path}` after a request was answered with the page of the item
/// at alias `path`. Fired only once the page was rendered (never for an item the visitor may
/// not view). Nothing a handler returns changes the response: no handler can redirect
/// visitors or shadow a route. Failures are ignored.
pub fn hook_path_resolved(entity_type: &str) -> String {
    format!("path.{entity_type}.resolved")
}

/// `menu_link.<type>.prepare` — filter, **alter** (`Data::Entity(<type>)`): `{entity_type,
/// menu, links: [{id, title, href, item}]}` → the same with `title`s changed; anything else
/// (ids, hrefs, the number or order of links) refuses the reply. The links are the visible
/// links of one menu, flattened, that point at items of `entity_type` (`item` is the item's
/// id); `menu_link.content.prepare` also gets the links to paths and URLs (`item` null).
/// Titles are cleaned as text (never markup) and bounded. Fails closed: a failing handler or a
/// refused reply leaves that menu out of the page (empty), logged.
pub fn hook_menu_links(entity_type: &str) -> String {
    format!("menu_link.{entity_type}.prepare")
}

/// Namespaces of those hooks, reserved for the kernel (no plugin can claim them as its own).
pub const HOOK_NAMESPACES: [&str; 3] = ["path", "path_alias", "menu_link"];

/// The hook policy's classification of the module's hooks for each of `routed` (see each
/// hook's function): a plugin receives a type's hooks only with `entity:read:<type>`.
pub(crate) fn hook_classes(
    routed: &RoutedTypes,
) -> Vec<(String, corlith_plugin::hook_policy::HookClass)> {
    use corlith_plugin::hook_policy::{Data, Effect, HookClass};
    let mut classes = Vec::new();
    for routed in routed.iter() {
        let Ok(entity_type) = Identifier::new(routed.entity_type) else {
            continue;
        };
        let data = Data::Entity(entity_type);
        classes.push((
            hook_alias_generate(routed.entity_type),
            HookClass::new(data.clone(), Effect::Alter),
        ));
        classes.push((
            hook_path_resolved(routed.entity_type),
            HookClass::new(data.clone(), Effect::Notify),
        ));
        classes.push((
            hook_menu_links(routed.entity_type),
            HookClass::new(data, Effect::Alter),
        ));
    }
    classes
}

/// Audit actions.
pub const ALIAS_UPDATE: &str = "paths.alias.update";
pub const ALIAS_DELETE: &str = "paths.alias.delete";
pub const ALIAS_REGENERATE: &str = "paths.alias.regenerate";
/// A term's descendants' (or a term set's) aliases brought in line after a save, when an
/// address changed (twentieth review L4).
pub const ALIAS_FOLLOW: &str = "paths.alias.follow";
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
/// The first segment of every lookup's key: an entry cached by a version that stored no
/// sources (twenty-second review N5) is never read as one that names nobody.
const LOOKUP: &str = "s1";
/// How often counted redirect uses are written (per process).
pub const HIT_FLUSH_PERIOD: Duration = Duration::from_secs(30);
/// Most redirects counted between flushes (more flushes at once).
const HIT_BATCH: usize = 1000;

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
        registrar.job::<FollowTerm, _, _>(|job, context, app| async move {
            // A save while this runs queues the next job, so no change is lost (L4).
            context.release_unique_key().await?;
            generated::follow_term(&app, &job, &context)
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
    cache: Cache,
    bin: CacheBin,
    reserved: Reserved,
    /// The entity types with public pages.
    routed: RoutedTypes,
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
    pub cache: Cache,
    pub reserved: Reserved,
    pub routed: RoutedTypes,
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
    /// The items whose titles the path names besides the item's own ([`sources`]).
    pub sources: Vec<Uuid>,
}

impl From<Alias> for AliasHit {
    fn from(alias: Alias) -> Self {
        Self {
            entity_type: alias.entity_type,
            entity_id: alias.entity_id,
            path: alias.path,
            sources: alias.sources,
        }
    }
}

impl PathsService {
    pub(crate) fn new(wiring: PathsWiring) -> Result<Self> {
        let service = Self {
            inner: Arc::new(Inner {
                store: PathStore::new(wiring.db),
                config: wiring.config,
                bin: wiring.cache.bin(Identifier::new(BIN)?),
                cache: wiring.cache,
                reserved: wiring.reserved,
                routed: wiring.routed,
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
            routed: service.inner.routed.clone(),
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

    /// The entity types with public pages.
    pub fn routed(&self) -> &RoutedTypes {
        &self.inner.routed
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
        self.found(
            &format!("{LOOKUP}:alias:{path}"),
            &[ALIASES_TAG],
            || async {
                Ok(self
                    .inner
                    .store
                    .alias_at(NO_LANGUAGE, path)
                    .await?
                    .map(AliasHit::from))
            },
        )
        .await
    }

    /// The alias path of item `id` of `entity_type`, if it has one (whatever it names: a
    /// public address is asked of [`crate::language::translation::path_for`]).
    pub async fn alias_of(&self, entity_type: &str, id: Uuid) -> Result<Option<String>> {
        Ok(self
            .alias_record(entity_type, id, NO_LANGUAGE)
            .await?
            .map(|hit| hit.path))
    }

    /// The alias item `id` of `entity_type` has in slot `code` (`und`: the site-wide one), with
    /// its sources.
    pub(crate) async fn alias_record(
        &self,
        entity_type: &str,
        id: Uuid,
        code: &str,
    ) -> Result<Option<AliasHit>> {
        let read = || async {
            Ok(self
                .inner
                .store
                .alias_of(entity_type, id, code)
                .await?
                .map(AliasHit::from))
        };
        let cached = self
            .inner
            .bin
            .get_or_compute_json(
                &format!("{LOOKUP}:record:{entity_type}:{id}:{code}"),
                || async { Ok(Computed::value(read().await?, vec![tag(ALIASES_TAG)?])) },
            )
            .await;
        match cached {
            Ok(Some(found)) => Ok(found),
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
        self.found(
            &format!("{LOOKUP}:alias:{code}:{path}"),
            &[ALIASES_TAG],
            || async {
                Ok(self
                    .inner
                    .store
                    .alias_at(code, path)
                    .await?
                    .map(AliasHit::from))
            },
        )
        .await
    }

    /// The alias item `id` of `entity_type` has in language `code` (a translation's alias
    /// slot), if any.
    pub async fn alias_of_in(
        &self,
        entity_type: &str,
        id: Uuid,
        code: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .alias_record(entity_type, id, code)
            .await?
            .map(|hit| hit.path))
    }

    /// The redirect at the canonical path `source` for a request in language `code`: one in
    /// that language's slot (left when a translation's alias changed), else a site-wide one.
    pub async fn redirect_at_in(&self, source: &str, code: &str) -> Result<Option<Redirect>> {
        if code != NO_LANGUAGE {
            let found = self
                .found(
                    &format!("{LOOKUP}:redirect:{code}:{source}"),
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

    /// The internal page path of item `id` of `entity_type` (`/<prefix>/<id>`), if the type
    /// has public pages.
    pub fn internal_path(&self, entity_type: &str, id: Uuid) -> Option<String> {
        self.inner.routed.internal_path(entity_type, id)
    }

    /// The redirect at the canonical path `source`.
    pub async fn redirect_at(&self, source: &str) -> Result<Option<Redirect>> {
        self.found(
            &format!("{LOOKUP}:redirect:{source}"),
            &[REDIRECTS_TAG],
            || async { self.inner.store.redirect_at(NO_LANGUAGE, source).await },
        )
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
    pub(crate) async fn site_name(&self) -> String {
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

    /// Write `request` in a transaction of its own (with the invalidation of alias lookups
    /// recorded in it), retrying when a concurrent write took the same path.
    pub(crate) async fn write_alias(&self, request: &AliasRequest) -> Result<store::AliasChange> {
        self.write_alias_from(request, &Read::default())
            .await?
            .ok_or_else(|| Error::internal("an alias that read nothing was stale"))
    }

    /// [`write_alias`](Self::write_alias) for an alias computed from the versions `read`: under
    /// the path write lock, written only if each of them is still the one stored — otherwise
    /// `None`, nothing written (twenty-second review N7: a writer that read an
    /// older version never overwrites what a newer one wrote).
    pub(crate) async fn write_alias_from(
        &self,
        request: &AliasRequest,
        read: &Read,
    ) -> Result<Option<store::AliasChange>> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let mut tx = self.inner.store.db().begin_write().await?;
            store::lock_writes(&mut tx).await?;
            if !read.current_in(&mut tx).await? {
                tx.rollback().await?;
                return Ok(None);
            }
            match store::assign_alias(&mut tx, request).await {
                Ok(change) => {
                    self.invalidate_in(&mut tx, &[ALIASES_TAG, REDIRECTS_TAG])
                        .await?;
                    tx.commit().await?;
                    self.invalidated(&[ALIASES_TAG, REDIRECTS_TAG]).await;
                    return Ok(Some(change));
                }
                Err(error) if attempt < 3 && corlith_db::unique_violation(&error).is_some() => {
                    tx.rollback().await?;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Remove item `id`'s alias (its path then redirects to the item).
    pub(crate) async fn remove_alias(&self, entity_type: &str, id: Uuid) -> Result<Option<Alias>> {
        let keep = self.settings().await?.redirects_per_item;
        let mut tx = self.inner.store.db().begin_write().await?;
        let removed =
            store::remove_alias(&mut tx, entity_type, id, NO_LANGUAGE, Some(keep)).await?;
        self.invalidate_in(&mut tx, &[ALIASES_TAG, REDIRECTS_TAG])
            .await?;
        tx.commit().await?;
        self.invalidated(&[ALIASES_TAG, REDIRECTS_TAG]).await;
        Ok(removed)
    }

    /// Remove item `id`'s alias in slot `code`, leaving no redirect: a translation's when the
    /// translation is gone (its path now answers with the item's other versions or not at
    /// all), or one the item form no longer wants.
    pub(crate) async fn remove_alias_in(
        &self,
        entity_type: &str,
        id: Uuid,
        code: &str,
    ) -> Result<Option<Alias>> {
        let mut tx = self.inner.store.db().begin_write().await?;
        let removed = store::remove_alias(&mut tx, entity_type, id, code, None).await?;
        self.invalidate_in(&mut tx, &[ALIASES_TAG, REDIRECTS_TAG])
            .await?;
        tx.commit().await?;
        self.invalidated(&[ALIASES_TAG, REDIRECTS_TAG]).await;
        Ok(removed)
    }

    /// Store the metadata item `id` sets for itself.
    pub(crate) async fn write_meta(
        &self,
        entity_type: &str,
        id: Uuid,
        meta: &ItemMeta,
    ) -> Result<()> {
        let mut tx = self.inner.store.db().begin_write().await?;
        store::set_metadata(&mut tx, entity_type, id, meta).await?;
        self.invalidate_in(&mut tx, &[META_TAG]).await?;
        tx.commit().await?;
        self.invalidated(&[META_TAG]).await;
        Ok(())
    }

    /// Forget a deleted item: its alias, the redirects to it and its metadata.
    pub async fn forget(&self, entity_type: &str, id: Uuid) -> Result<()> {
        let mut tx = self.inner.store.db().begin_write().await?;
        store::forget_item(&mut tx, entity_type, id).await?;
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
    routed: RoutedTypes,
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
                    // Only a type with public pages has patterns (twentieth review L10).
                    if !self.routed.contains(patterns.entity_type.as_str()) {
                        errors.add("", msg!("kernel-paths-not-routed"));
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
        json!({ "entity_type": self.entity_type, "subtype": self.subtype })
    }
}

/// Whether the generated alias of `entity` (a version as stored: an original or a translation)
/// is held where it is: it is not published — or it is a translation whose item is not
/// (twenty-second review N3: nobody is shown a translation without its item) — so it gets
/// none, and one it had (from when it was shown) is not changed (fifteenth review F9, F20;
/// twentieth review L2) — its slug would come from a title under embargo, claim a path in the
/// one namespace (a public writer's `-2` would tell that a hidden item holds it), and every
/// later title would leave a redirect at the slug before it. It gets its alias when it is
/// published (a translation: when its item is saved published, or it is).
pub(crate) async fn holds_back(ctx: &AppContext, entity: &Entity) -> Result<bool> {
    if !entity.status {
        return Ok(true);
    }
    if !entity.is_translation() {
        return Ok(false);
    }
    match ctx.entities.get_raw(entity.item_id()).await {
        Ok(original) => Ok(!original.status),
        Err(Error::NotFound(_)) => Ok(true),
        Err(error) => Err(error),
    }
}

/// The versions (id → revision) a generated address was computed from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Read(BTreeMap<Uuid, Uuid>);

impl Read {
    /// `entity`, as read now.
    pub(crate) fn saw(&mut self, entity: &Entity) {
        self.0.insert(entity.id, entity.revision_id);
    }

    /// Whether every version read is still the one stored, read in `tx` (after the path write
    /// lock: no alias is written meanwhile).
    async fn current_in(&self, tx: &mut Tx) -> Result<bool> {
        use corlith_db::sea_query::{Expr, ExprTrait, Query};
        let ids: Vec<Uuid> = self.0.keys().copied().collect();
        let mut found = 0;
        for chunk in ids.chunks(500) {
            let rows: Vec<(Uuid, Uuid)> = tx
                .fetch_all(
                    &Query::select()
                        .columns(["id", "revision_id"])
                        .from("entities")
                        .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                        .to_owned(),
                )
                .await?;
            for (id, revision) in rows {
                if self.0.get(&id) != Some(&revision) {
                    return Ok(false);
                }
                found += 1;
            }
        }
        Ok(found == ids.len())
    }
}

/// The URL prefix of a configured language that `path` (canonical) is at or under, if any: a
/// request there is read in that language (`/fr/x` is `/x` in French), so no address may start
/// with it (twentieth review L5). The paths store refuses such an address too, through the
/// languages' claims; this is the same rule asked of the settings, for a clear refusal first.
pub(crate) async fn language_prefix(ctx: &AppContext, path: &str) -> Result<Option<String>> {
    let first = path
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default();
    if first.is_empty() {
        return Ok(None);
    }
    let settings = ctx.languages.settings().await?;
    Ok(settings
        .languages
        .iter()
        .map(|language| settings.prefix_of(language))
        .find(|prefix| !prefix.is_empty() && *prefix == first)
        .map(str::to_owned))
}

/// A stored alias or redirect at or under a language's URL prefix (stored before the language
/// claimed it): unreachable, because a request there is read in that language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnderPrefix {
    /// The language whose prefix it is under.
    pub language: String,
    pub path: String,
    /// The slot it is stored in.
    pub slot: String,
    /// The item the alias names; `None` for a redirect.
    pub item: Option<(String, Uuid)>,
}

/// Every stored alias and redirect at or under a configured language's URL prefix, at most
/// [`store::MAX_COLLISIONS`]. Reported by `corlith db check-paths`; nothing is changed.
pub async fn under_language_prefixes(ctx: &AppContext) -> Result<Vec<UnderPrefix>> {
    const PAGE: u64 = 200;
    // As stored (not cached): a check reads what is there now.
    let settings = crate::language::LanguageService::load(&ctx.config).await?;
    let limit = store::MAX_COLLISIONS as usize;
    let mut out = Vec::new();
    for language in &settings.languages {
        let prefix = settings.prefix_of(language);
        if prefix.is_empty() {
            continue;
        }
        let whole = format!("/{prefix}");
        let under = |path: &str| path == whole || path.starts_with(&format!("{whole}/"));
        let mut offset = 0;
        loop {
            let found = ctx.paths.store().list_aliases(&whole, offset, PAGE).await?;
            out.extend(
                found
                    .items
                    .iter()
                    .filter(|alias| under(&alias.path))
                    .map(|alias| UnderPrefix {
                        language: language.code.clone(),
                        path: alias.path.clone(),
                        slot: alias.language.clone(),
                        item: Some((alias.entity_type.clone(), alias.entity_id)),
                    }),
            );
            offset += PAGE;
            if found.items.is_empty() || offset >= found.total || out.len() >= limit {
                break;
            }
        }
        let mut offset = 0;
        loop {
            let found = ctx
                .paths
                .store()
                .list_redirects(&whole, offset, PAGE)
                .await?;
            out.extend(
                found
                    .items
                    .iter()
                    .filter(|redirect| under(&redirect.source))
                    .map(|redirect| UnderPrefix {
                        language: language.code.clone(),
                        path: redirect.source.clone(),
                        slot: redirect.language.clone(),
                        item: None,
                    }),
            );
            offset += PAGE;
            if found.items.is_empty() || offset >= found.total || out.len() >= limit {
                break;
            }
        }
    }
    out.truncate(limit);
    Ok(out)
}

/// `text` as an alias someone asked for (the item form, the alias editor): cleaned, not empty,
/// not starting with a reserved prefix nor a language's URL prefix. Errors keyed `field`.
pub(crate) async fn check_address(ctx: &AppContext, text: &str, field: &str) -> Result<String> {
    let cleaned = ctx.paths.check_alias(text, field).await?;
    if let Some(prefix) = language_prefix(ctx, &cleaned).await? {
        return Err(Error::invalid(
            field,
            msg!("paths-alias-language", prefix = prefix),
        ));
    }
    Ok(cleaned)
}

/// The address of each of `ids` (items of `entity_type`) for a link: its alias, unless that
/// names a title that may no longer be named publicly ([`sources`]), else its internal path
/// (`/<prefix>/<id>`) — spelled for a link. Nothing for a type that is not routed.
pub async fn addresses(
    ctx: &AppContext,
    entity_type: &str,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, String>> {
    let Some(routed) = ctx.paths.routed().get(entity_type).copied() else {
        return Ok(HashMap::new());
    };
    let aliases = ctx
        .paths
        .store()
        .aliases_with_sources(entity_type, ids, NO_LANGUAGE)
        .await?;
    let mut found = HashMap::new();
    for id in ids {
        let path = match aliases.get(id) {
            Some((path, sources))
                if sources::shown(ctx, entity_type, *id, NO_LANGUAGE, sources).await? =>
            {
                path.clone()
            }
            _ => routed.internal_path(*id),
        };
        found.insert(*id, corlith_paths::encode(&path));
    }
    Ok(found)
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
        for hook in [
            hook_alias_generate("term"),
            hook_path_resolved("term"),
            hook_menu_links("term"),
        ] {
            let namespace = hook.split('.').next().expect("namespace");
            assert!(HOOK_NAMESPACES.contains(&namespace), "{hook}");
        }
    }

    #[test]
    fn a_pattern_of_a_type_without_pages_is_refused_on_import() {
        let schema = PathsSchema {
            reserved: Reserved::default(),
            routed: RoutedTypes::new([routed::CONTENT_ROUTE, routed::TERM_ROUTE]).expect("types"),
        };
        let document = |entity_type: &str| json!({ "entity_type": entity_type, "subtype": "x", "alias": "{title}" });
        assert!(
            schema
                .validate("paths.pattern.term.x", &document("term"), None)
                .is_empty()
        );
        assert!(
            !schema
                .validate("paths.pattern.card.x", &document("card"), None)
                .is_empty()
        );
    }

    #[test]
    fn the_hook_policy_classifies_every_hook_and_reserves_its_namespaces() {
        use corlith_plugin::capability::Capability;
        use corlith_plugin::hook_policy::{Classification, Data, Effect};
        let routed = RoutedTypes::new([routed::CONTENT_ROUTE, routed::TERM_ROUTE]).expect("types");
        let policy = crate::plugins::kernel_hook_policy([PATHS_MODULE], &routed);
        let plugin = Identifier::new("probe").expect("name");
        let class = |hook: &str| match policy.classify(&plugin, hook) {
            Classification::Class(class) => Some(class),
            _ => None,
        };
        for entity_type in ["content", "term"] {
            let data = Data::Entity(Identifier::new(entity_type).expect("name"));
            for (hook, effect) in [
                (hook_alias_generate(entity_type), Effect::Alter),
                (hook_path_resolved(entity_type), Effect::Notify),
                (hook_menu_links(entity_type), Effect::Alter),
            ] {
                let found = class(&hook).expect("classified");
                assert_eq!((found.data, found.effect), (data.clone(), effect), "{hook}");
            }
        }
        // The untyped names, and the types without public pages, are never delivered.
        for hook in [
            "path_alias.generate",
            "path.resolved",
            "menu_link.prepare",
            "menu_link.card.prepare",
            "path_alias.card.generate",
            "menu_link.media.prepare",
        ] {
            assert!(class(hook).is_none(), "{hook}");
        }
        // A term link reaches only a plugin that may read terms.
        let content_only = std::collections::BTreeSet::from([Capability::EntityRead(
            Identifier::new("content").expect("name"),
        )]);
        assert!(
            policy
                .problem(&plugin, &hook_menu_links("content"), &content_only)
                .is_none()
        );
        assert!(
            policy
                .problem(&plugin, &hook_menu_links("term"), &content_only)
                .is_some()
        );
        // A plugin named like a namespace cannot claim it as its own.
        for namespace in HOOK_NAMESPACES.into_iter().chain([PATHS_MODULE]) {
            let named = Identifier::new(namespace).expect("name");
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
