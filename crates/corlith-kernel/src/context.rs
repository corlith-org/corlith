//! [`AppContext`]: every service of a running application, cheaply cloneable.

use std::ops::Deref;
use std::sync::Arc;

use corlith_ai::PluginAssistant;
use corlith_auth::{AccessService, RoleService, UserService};
use corlith_core::{
    Error, HookBus, MachineName, PermissionRegistry, Result, Settings, ValidationErrors,
};
use corlith_db::Db;
use corlith_entity::{
    BundleStore, ConfigStore, EntityService, EntityTypeRegistry, FieldTypeRegistry, KvStore,
};
use corlith_plugin::InstallPolicy;
use serde::{Deserialize, Serialize};

use crate::access::EntityAccess;
use crate::governance::Governance;
use crate::menu::MenuRegistry;
use crate::plugins::Plugins;

/// Config document holding [`SiteConfig`].
pub const SITE_CONFIG: &str = "system.site";
/// Longest accepted site name, in characters.
pub const SITE_NAME_MAX_CHARS: usize = 128;

/// Site-wide settings editable in the admin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteConfig {
    pub name: String,
    /// Content bundle listed on the front page; empty for every bundle.
    #[serde(default)]
    pub front_page_bundle: String,
}

/// The services of a running application. Reach them through [`AppContext`].
#[derive(Debug)]
pub struct Services {
    pub settings: Settings,
    pub db: Db,
    pub hooks: Arc<HookBus>,
    pub permissions: Arc<PermissionRegistry>,
    pub field_types: Arc<FieldTypeRegistry>,
    pub entity_types: Arc<EntityTypeRegistry>,
    pub config: ConfigStore,
    pub kv: KvStore,
    pub bundles: BundleStore,
    /// Unchecked entity storage. Request handlers go through [`Services::entity_access`].
    pub entities: EntityService,
    pub users: UserService,
    pub roles: RoleService,
    pub access: AccessService,
    /// Permission-checked entity operations and bundle lifecycle (the one place entity
    /// access is decided).
    pub entity_access: EntityAccess,
    pub menu: Arc<MenuRegistry>,
    /// The plugin-authoring assistant; `None` when no model provider is configured.
    pub assistant: Option<Arc<PluginAssistant>>,
    /// The plugin manager, kept in step with changes made by other processes.
    pub plugins: Arc<Plugins>,
    pub install_policy: InstallPolicy,
    /// The site-wide lock and invariants of administration changes (see
    /// [`crate::governance`]).
    pub governance: Governance,
    /// Durable background jobs: the queue, its workers and schedules, and the producers
    /// minted for each module ([`crate::jobs`]).
    pub jobs: crate::jobs::JobSystem,
    /// Outbound mail and the self-service account requests ([`crate::mail`]).
    pub mail: crate::mail::MailService,
    /// Tag-invalidated cache of the application ([`crate::pages`]).
    pub cache: corlith_cache::Cache,
    /// Cache of the public site's rendered pages.
    pub pages: crate::pages::PageCache,
    /// Largest accepted request body, in bytes.
    pub body_limit: usize,
    /// What this process has noticed about its configuration ([`crate::warnings`]).
    pub warnings: crate::warnings::ConfigWarnings,
    /// Text formats: formatted-text fields, their checks and rendering ([`crate::text`]).
    pub text: crate::text::TextService,
    /// Files and media: uploads, serving, usage ([`crate::media`]).
    pub media: crate::media::MediaService,
    /// Aliases, redirects, menus and page metadata ([`crate::paths`]).
    pub paths: crate::paths::PathsService,
    /// Presentations, entry forms and field access ([`crate::display`]).
    pub display: crate::display::DisplayService,
    /// Working copies, live preview and scheduled publishing ([`crate::editorial`]).
    pub editorial: crate::editorial::EditorialService,
    /// The site's languages ([`crate::language`]).
    pub languages: crate::language::LanguageService,
    /// Review stages: stage sets, moves and the save guard ([`crate::stages`]).
    pub stages: crate::stages::StageService,
    /// Themes: the site's theme, settings, previews and their files.
    pub themes: crate::themes::ThemeService,
    /// Site search: the index and the search budgets ([`crate::search`]).
    pub search: crate::search::SearchService,
    /// Operational events for the admin's events page ([`crate::events`]).
    pub events: crate::events::EventLog,
}

/// Shared application state handed to every handler (`State<AppContext>`).
///
/// # Ownership of hook handlers
///
/// Hook handlers capture services, and those services hold the hook bus the handlers are
/// registered on: left alone, that cycle would keep every dropped application — its pool
/// included — in memory. The cycle is broken structurally, in one place: every
/// `AppContext` shares one [`HookOwner`], and when the last context is dropped the owner
/// closes the bus ([`HookBus::close`]), dropping every handler. A closed bus vetoes
/// whatever needs a handler's approval, so nothing runs unchecked afterwards. Nothing
/// inside the services may hold an `AppContext` (that would be a cycle the owner cannot
/// break); `tests/lifecycle.rs` builds and drops applications and fails if anything —
/// context, pool or bus — survives.
#[derive(Debug, Clone)]
pub struct AppContext(Arc<Handle>);

#[derive(Debug)]
struct Handle {
    services: Arc<Services>,
    _hooks: HookOwner,
}

/// Closes the hook bus when dropped (see [`AppContext`]). Created with the bus, before
/// anything registers, so a build that fails half way closes it too.
#[derive(Debug)]
pub(crate) struct HookOwner(Arc<HookBus>);

impl HookOwner {
    pub(crate) fn new(hooks: Arc<HookBus>) -> Self {
        Self(hooks)
    }
}

impl Drop for HookOwner {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Reports whether an application's services still exist (see [`AppContext::watch`]).
#[derive(Debug, Clone)]
pub struct ContextWatch(std::sync::Weak<Services>);

impl ContextWatch {
    pub fn alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

/// A reference to an application that does not keep it alive: what job handlers capture
/// (the jobs system lives inside the services, so a strong reference would be a cycle).
#[derive(Debug, Clone)]
pub struct WeakContext(std::sync::Weak<Handle>);

impl WeakContext {
    /// The application, unless it was dropped.
    pub fn upgrade(&self) -> Option<AppContext> {
        self.0.upgrade().map(AppContext)
    }
}

impl AppContext {
    pub(crate) fn new(services: Services, hooks: HookOwner) -> Self {
        Self(Arc::new(Handle {
            services: Arc::new(services),
            _hooks: hooks,
        }))
    }

    /// A reference that does not keep the application alive ([`WeakContext`]).
    pub fn downgrade(&self) -> WeakContext {
        WeakContext(Arc::downgrade(&self.0))
    }

    /// Watch for the services being freed (tests prove dropped applications are freed).
    pub fn watch(&self) -> ContextWatch {
        ContextWatch(Arc::downgrade(&self.0.services))
    }

    /// The site settings (cached until the document is invalidated: [`save_site`](Self::save_site)
    /// and configuration imports do, inside their transactions).
    pub async fn site(&self) -> Result<SiteConfig> {
        let tags = || -> Result<Vec<corlith_cache::Tag>> {
            Ok(vec![
                corlith_cache::Tag::config(SITE_CONFIG)?,
                crate::pages::authority_tag()?,
            ])
        };
        let cached = self
            .pages
            .kernel_bin()
            .get_or_compute_json("site", || async {
                Ok(corlith_cache::Computed::value(
                    self.load_site().await?,
                    tags()?,
                ))
            })
            .await;
        match cached {
            Ok(Some(site)) => Ok(site),
            Ok(None) => self.load_site().await,
            Err(error) => {
                tracing::warn!(%error, "the cache failed; reading the site settings directly");
                self.load_site().await
            }
        }
    }

    /// The site settings, falling back to `app.name` when none were saved. A stored
    /// document that does not fit [`SiteConfig`] (imports are checked by [`SiteSchema`], so
    /// only a direct database edit can store one) is logged and replaced by the defaults
    /// rather than failing every page.
    async fn load_site(&self) -> Result<SiteConfig> {
        let defaults = || SiteConfig {
            name: self.settings.app.name.clone(),
            front_page_bundle: String::new(),
        };
        Ok(match self.config.get_as::<SiteConfig>(SITE_CONFIG).await {
            Ok(site) => site.unwrap_or_else(defaults),
            Err(Error::Config(message)) => {
                tracing::error!(%message, "the stored site settings are malformed; using the defaults");
                defaults()
            }
            Err(error) => return Err(error),
        })
    }

    /// Validate and store the site settings. Errors are keyed `name` and
    /// `front_page_bundle`.
    pub async fn save_site(&self, site: SiteConfig) -> Result<SiteConfig> {
        let site = SiteConfig {
            name: site.name.trim().to_owned(),
            front_page_bundle: site.front_page_bundle.trim().to_owned(),
        };
        let mut errors = site_problems(&site);
        if !site.front_page_bundle.is_empty() && errors.get("front_page_bundle").is_empty() {
            let known = match MachineName::new(site.front_page_bundle.as_str()) {
                Ok(bundle) => match self
                    .bundles
                    .get(&MachineName::new(crate::CONTENT)?, &bundle)
                    .await
                {
                    Ok(_) => true,
                    Err(Error::NotFound(_)) => false,
                    Err(error) => return Err(error),
                },
                Err(_) => false,
            };
            if !known {
                errors.add("front_page_bundle", "is not a content bundle");
            }
        }
        errors.into_result()?;
        // Under the authority gate's lock: the write moves the decision epoch and records the
        // invalidation of what was cached from it in its own transaction.
        crate::governance::write_site(self, &site).await?;
        let tag = corlith_cache::Tag::config(SITE_CONFIG)?;
        if let Err(error) = self.cache.invalidate_tags(&[tag]).await {
            tracing::warn!(%error, "the cache invalidation after saving the site settings failed; it stays pending");
        }
        Ok(site)
    }
}

impl Deref for AppContext {
    type Target = Services;

    fn deref(&self) -> &Services {
        &self.0.services
    }
}

/// Problems with site settings `site` (shared by the settings form and imports): errors
/// keyed `name` and `front_page_bundle` (the bundle's existence is checked by the form).
pub fn site_problems(site: &SiteConfig) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    let length = site.name.trim().chars().count();
    if length == 0 || length > SITE_NAME_MAX_CHARS {
        errors.add(
            "name",
            format!("must be 1 to {SITE_NAME_MAX_CHARS} characters"),
        );
    }
    let bundle = site.front_page_bundle.trim();
    if !bundle.is_empty() && MachineName::new(bundle).is_err() {
        errors.add("front_page_bundle", "is not a content bundle");
    }
    errors
}

/// The schema of the `system.site` document, checked on import: exactly a [`SiteConfig`]
/// with valid values.
#[derive(Debug, Clone, Copy, Default)]
pub struct SiteSchema;

impl corlith_entity::ConfigSchema for SiteSchema {
    fn prefix(&self) -> &str {
        SITE_CONFIG
    }

    fn validate(
        &self,
        name: &str,
        data: &serde_json::Value,
        _current: Option<&serde_json::Value>,
    ) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if name != SITE_CONFIG {
            errors.add("", "is not a configuration document this site knows");
            return errors;
        }
        match serde_json::from_value::<StrictSite>(data.clone()) {
            Ok(site) => site_problems(&SiteConfig {
                name: site.name,
                front_page_bundle: site.front_page_bundle,
            }),
            Err(error) => {
                errors.add("", format!("is not valid site settings: {error}"));
                errors
            }
        }
    }
}

/// [`SiteConfig`] with no other keys allowed (for imports).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictSite {
    name: String,
    #[serde(default)]
    front_page_bundle: String,
}
