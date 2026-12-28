//! [`AppContext`]: every service of a running application, cheaply cloneable.

use std::ops::Deref;
use std::sync::Arc;

use corlith_ai::PluginAssistant;
use corlith_auth::{AccessService, RoleService, UserService};
use corlith_core::{
    Error, HookBus, Identifier, Opaque, PermissionRegistry, Result, Settings, ValidationErrors,
    WeakOpaque, msg,
};
use corlith_db::Db;
use corlith_entity::{
    ConfigStore, EntityService, EntityTypeRegistry, FieldTypeRegistry, KvStore, SubtypeStore,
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
/// Longest site slogan.
pub const SITE_SLOGAN_MAX_CHARS: usize = 200;

/// Site-wide settings editable in the admin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteConfig {
    pub name: String,
    /// A few words under the name, where a page shows them; empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub slogan: String,
    /// Content subtype listed on the front page; empty for every subtype.
    #[serde(default)]
    pub front_page_subtype: String,
    /// Whether public pages offer visitors who are not signed in the account links ("Log
    /// in"). It hides links only: `/login` works either way.
    #[serde(default = "shown")]
    pub visitor_account_links: bool,
    /// The icon shown in the browser tab: a public raster image of the media library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<uuid::Uuid>,
    /// What `/` shows in place of the list of items ([`crate::home`]); empty for the list.
    #[serde(default)]
    pub home_page: String,
}

/// The default of a setting that shows something: documents made before it keep showing it.
fn shown() -> bool {
    true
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
    pub subtypes: SubtypeStore,
    /// Unchecked entity storage. Request handlers go through [`Services::entity_access`].
    pub entities: EntityService,
    pub users: UserService,
    pub roles: RoleService,
    pub access: AccessService,
    /// Permission-checked entity operations and subtype lifecycle (the one place entity
    /// access is decided).
    pub entity_access: EntityAccess,
    pub menu: Arc<MenuRegistry>,
    /// The plugin-authoring assistant; `None` when no model provider is configured.
    pub assistant: Option<Arc<PluginAssistant>>,
    /// The site-owner assistant ([`crate::site_assistant`]); `None` unless a model provider is
    /// configured and `ai.site_assistant` is on.
    pub site_assistant: Option<Arc<crate::site_assistant::SiteAssistantService>>,
    /// The plugin manager, kept in step with changes made by other processes.
    pub plugins: Arc<Plugins>,
    /// What plugins show to everyone: their addresses and the clients' limits
    /// ([`crate::plugin_public`]).
    pub plugin_public: crate::plugin_public::PluginPublic,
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
    /// The kernel's one clock: the cache's expiry and sync timing, files' times and what
    /// listings count "within the last N days" from. The system clock, or a test's
    /// ([`crate::AppBuilder::clock`]).
    pub clock: Arc<dyn corlith_cache::Clock>,
    /// How requests to other servers leave the site ([`crate::plugin_outside::Outbound`]): the
    /// network, or a test's ([`crate::AppBuilder::outbound`]).
    pub outbound: Arc<dyn crate::plugin_outside::Outbound>,
    /// Cache of the public site's rendered pages.
    pub pages: crate::pages::PageCache,
    /// Largest accepted request body, in bytes.
    pub body_limit: usize,
    /// Whether sessions are kept in the database, where those of an account can be looked for, and
    /// not in the memory of this process.
    pub sessions_in_database: bool,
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
    /// Account cards: the one entity service that writes them and the own-save limit
    /// ([`crate::cards`]).
    pub cards: crate::cards::CardService,
    /// Working copies, live preview and scheduled publishing ([`crate::editorial`]).
    pub editorial: crate::editorial::EditorialService,
    /// The site's languages ([`crate::language`]).
    pub languages: crate::language::LanguageService,
    /// The interface's messages per language: catalogues, packages' and overrides
    /// ([`crate::language::interface`]).
    pub interface: crate::language::interface::InterfaceService,
    /// The overlays translating configuration text per language
    /// ([`crate::language::configuration`]).
    pub config_translations: crate::language::configuration::ConfigTranslations,
    /// Review stages: stage sets, moves and the save guard ([`crate::stages`]).
    pub stages: crate::stages::StageService,
    /// Themes: the site's theme, settings, previews and their files.
    pub themes: crate::themes::ThemeService,
    /// Site search: the index and the search budgets ([`crate::search`]).
    pub search: crate::search::SearchService,
    /// The other events plugins have not been told of yet ([`crate::plugin_events`]).
    pub(crate) happenings: crate::plugin_events::Happenings,
    /// The page views plugins have not been told of yet ([`crate::plugin_visits`]).
    pub(crate) visits: crate::plugin_visits::VisitLog,
    /// The catalogue of plugins as it was last read ([`crate::browse`]).
    pub(crate) browse: crate::browse::Memory,
    /// The requests being answered, as plugins' services ask about them
    /// ([`crate::plugin_visitors`]).
    pub(crate) visitors: crate::plugin_visitors::Visiting,
    /// Operational events for the admin's events page ([`crate::events`]).
    pub events: crate::events::EventLog,
    /// What the application was built from — its modules' migrations and routes — for the
    /// tools that report on the site (`site.status`, `routes.list`: [`crate::tools`]).
    pub facts: crate::tools::SiteFacts,
    /// Maintenance mode as this process follows it ([`crate::maintenance`]).
    pub maintenance: crate::maintenance::MaintenanceMode,
    /// The application's modules, for what a deploy asks of them ([`crate::deploy`]).
    pub(crate) modules: crate::deploy::Modules,
    /// What of a deploy happened while the application was built.
    pub(crate) deploying: crate::deploy::Deploying,
}

/// Shared application state handed to every handler (`State<AppContext>`).
///
/// # Ownership of hook handlers
///
/// Hook handlers capture services, and those services hold the hook bus the handlers are
/// registered on: left alone, that cycle would keep every dropped application — its pool
/// included — in memory. The cycle is broken structurally, in one place: every
/// `AppContext` shares one [`HookOwner`], and when the last context is dropped the owner
/// closes the bus ([`HookBus::close`]), dropping every handler. What a closed bus does to each
/// kind of call (forty-fourth review AK2): a save, a restricted query and every question that
/// needs a handler's answer — an access decision, field access, a file scan, an address a
/// handler alters — fail with an error (never an ordinary "no", "none" or "nothing objects"),
/// so background work meeting it fails and is tried again; a save already past its before-save
/// hooks commits whole, with every before-commit step (content records, keys, file uses), but
/// its after-commit notifications reach no one and are lost — each is logged as an error, and
/// what a handler would have done then (a cache invalidated, the search index queued, an address
/// generated, a plugin told) is not done; a menu whose handlers are gone is not shown. Dropping
/// the application also stops its job workers' running handlers at once, handing their jobs
/// back, so no handler works on past its hooks. Nothing
/// inside the services may hold an `AppContext` (that would be a cycle the owner cannot
/// break); `tests/lifecycle.rs` builds and drops applications and fails if anything —
/// context, pool or bus — survives.
///
/// Only the application's own contexts own the bus. What background work gets from a
/// [`WeakContext`] is **detached**: it reaches the services but never the owner, so a runner
/// holding one for a batch when the application is dropped does not keep the bus open — the bus
/// closes as the last owning context goes, deterministically, and the batch under way meets a
/// closed bus (an error for whatever needs a handler, as above) instead of outliving its
/// application with its handlers live.
#[derive(Debug, Clone)]
pub struct AppContext(Arc<Handle>);

#[derive(Debug)]
struct Handle {
    services: Opaque<Services>,
    owner: Owner,
}

/// Whether a context owns the hook bus (the application's own) or is detached from it (made by
/// [`WeakContext::upgrade`] for background work).
#[derive(Debug)]
enum Owner {
    Owning(Arc<HookOwner>),
    Detached(std::sync::Weak<HookOwner>),
}

impl Owner {
    fn weak(&self) -> std::sync::Weak<HookOwner> {
        match self {
            Self::Owning(owner) => Arc::downgrade(owner),
            Self::Detached(owner) => owner.clone(),
        }
    }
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
pub struct ContextWatch(WeakOpaque<Services>);

impl ContextWatch {
    pub fn alive(&self) -> bool {
        self.0.alive()
    }
}

/// A reference to an application that does not keep it alive: what job handlers capture
/// (the jobs system lives inside the services, so a strong reference would be a cycle).
#[derive(Debug, Clone)]
pub struct WeakContext {
    services: WeakOpaque<Services>,
    owner: std::sync::Weak<HookOwner>,
}

impl WeakContext {
    /// The application, unless it was dropped: a context **detached** from the hook bus's owner
    /// (see [`AppContext`]), so holding it never keeps the application's bus open once the
    /// application is gone. Whether it is gone is read without taking a reference to the owner.
    pub fn upgrade(&self) -> Option<AppContext> {
        if self.owner.strong_count() == 0 {
            return None;
        }
        let services = self.services.upgrade()?;
        Some(AppContext(Arc::new(Handle {
            services,
            owner: Owner::Detached(self.owner.clone()),
        })))
    }

    /// One whose application is already gone (tests of what holds one).
    #[cfg(test)]
    pub(crate) fn gone() -> Self {
        Self {
            services: WeakOpaque::gone(),
            owner: std::sync::Weak::new(),
        }
    }
}

impl AppContext {
    pub(crate) fn new(services: Services, hooks: HookOwner) -> Self {
        Self(Arc::new(Handle {
            services: Opaque::new(services),
            owner: Owner::Owning(Arc::new(hooks)),
        }))
    }

    /// A reference that does not keep the application alive ([`WeakContext`]).
    pub fn downgrade(&self) -> WeakContext {
        WeakContext {
            services: self.0.services.downgrade(),
            owner: self.0.owner.weak(),
        }
    }

    /// Watch for the services being freed (tests prove dropped applications are freed).
    pub fn watch(&self) -> ContextWatch {
        ContextWatch(self.0.services.downgrade())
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

    /// The content item whose one address `/` is now ([`crate::home::item`]).
    pub async fn home_item(&self) -> Result<Option<uuid::Uuid>> {
        crate::home::item(self).await
    }

    /// The site settings as shown in the task's language (the site name translated by the
    /// language's overlay: `crate::language::configuration`). For pages; never save it.
    pub async fn site_shown(&self) -> Result<SiteConfig> {
        let site = self.site().await?;
        Ok(self.config_translations.shown(SITE_CONFIG, site).await)
    }

    /// The site settings, falling back to `app.name` when none were saved. A stored
    /// document that does not fit [`SiteConfig`] (imports are checked by [`SiteSchema`], so
    /// only a direct database edit can store one) is logged and replaced by the defaults
    /// rather than failing every page.
    async fn load_site(&self) -> Result<SiteConfig> {
        let defaults = || SiteConfig {
            name: self.settings.app.name.clone(),
            slogan: String::new(),
            front_page_subtype: String::new(),
            visitor_account_links: true,
            icon: None,
            home_page: String::new(),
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

    /// Validate and store the site settings. Errors are keyed `name`, `slogan`,
    /// `front_page_subtype`, `home_page` and `icon`.
    pub async fn save_site(&self, site: SiteConfig) -> Result<SiteConfig> {
        let site = SiteConfig {
            name: site.name.trim().to_owned(),
            slogan: site.slogan.trim().to_owned(),
            front_page_subtype: site.front_page_subtype.trim().to_owned(),
            visitor_account_links: site.visitor_account_links,
            icon: site.icon,
            home_page: site.home_page.trim().to_owned(),
        };
        let mut errors = site_problems(&site);
        if !site.front_page_subtype.is_empty() && errors.get("front_page_subtype").is_empty() {
            let known = match Identifier::new(site.front_page_subtype.as_str()) {
                Ok(subtype) => match self
                    .subtypes
                    .get(&Identifier::new(crate::CONTENT)?, &subtype)
                    .await
                {
                    Ok(_) => true,
                    Err(Error::NotFound(_)) => false,
                    Err(error) => return Err(error),
                },
                Err(_) => false,
            };
            if !known {
                errors.add("front_page_subtype", msg!("kernel-site-front-page-subtype"));
            }
        }
        // A choice kept as it is stored is not judged again: an item unpublished since shows
        // the list, and the other settings can still be saved.
        if !site.home_page.is_empty()
            && site.home_page != self.load_site().await?.home_page
            && errors.get("home_page").is_empty()
            && let Some(problem) = crate::home::problem(self, &site.home_page).await?
        {
            errors.add("home_page", problem);
        }
        if let Some(icon) = site.icon
            && self
                .themes
                .public_picture(&self.media, &icon.to_string())
                .await?
                .is_null()
        {
            errors.add("icon", msg!("kernel-themes-logo"));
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
/// keyed `name`, `slogan` and `front_page_subtype` (the subtype's existence is checked by the form).
pub fn site_problems(site: &SiteConfig) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    let length = site.name.trim().chars().count();
    if length == 0 || length > SITE_NAME_MAX_CHARS {
        errors.add(
            "name",
            msg!("kernel-site-name-length", max = SITE_NAME_MAX_CHARS),
        );
    }
    let slogan = site.slogan.trim();
    if slogan.chars().count() > SITE_SLOGAN_MAX_CHARS || slogan.chars().any(char::is_control) {
        errors.add(
            "slogan",
            msg!("kernel-site-slogan-length", max = SITE_SLOGAN_MAX_CHARS),
        );
    }
    let subtype = site.front_page_subtype.trim();
    if !subtype.is_empty() && Identifier::new(subtype).is_err() {
        errors.add("front_page_subtype", msg!("kernel-site-front-page-subtype"));
    }
    if crate::home::Named::parse(site.home_page.trim()).is_none() {
        errors.add("home_page", msg!("kernel-site-home-page-form"));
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

    /// The content type the front page lists, and the home item's type in `key:<type>/<key>`.
    fn rename_subtype(
        &self,
        name: &str,
        data: &serde_json::Value,
        rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, serde_json::Value)> {
        if rename.entity_type.as_str() != crate::CONTENT {
            return None;
        }
        let text = |key: &str| data.get(key).and_then(serde_json::Value::as_str);
        let listed = text("front_page_subtype") == Some(rename.from.as_str());
        let home = text("home_page")
            .and_then(|home| {
                home.strip_prefix(&format!("{}{}/", crate::keys::KEY_PREFIX, rename.from))
            })
            .map(|key| format!("{}{}/{key}", crate::keys::KEY_PREFIX, rename.to));
        if !listed && home.is_none() {
            return None;
        }
        let mut data = data.clone();
        if listed {
            data["front_page_subtype"] = serde_json::Value::String(rename.to.to_string());
        }
        if let Some(home) = home {
            data["home_page"] = serde_json::Value::String(home);
        }
        Some((name.to_owned(), data))
    }

    fn validate(
        &self,
        name: &str,
        data: &serde_json::Value,
        _current: Option<&serde_json::Value>,
    ) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if name != SITE_CONFIG {
            errors.add("", msg!("kernel-site-unknown-document"));
            return errors;
        }
        match serde_json::from_value::<StrictSite>(data.clone()) {
            Ok(site) => site_problems(&SiteConfig {
                name: site.name,
                slogan: site.slogan,
                front_page_subtype: site.front_page_subtype,
                visitor_account_links: site.visitor_account_links,
                icon: site.icon,
                home_page: site.home_page,
            }),
            Err(error) => {
                errors.add(
                    "",
                    msg!("kernel-site-invalid-settings", error = error.to_string()),
                );
                errors
            }
        }
    }

    /// The site's name and slogan.
    fn translatable(
        &self,
        _name: &str,
        data: &serde_json::Value,
    ) -> Vec<corlith_entity::TranslatableText> {
        let mut members = corlith_entity::Members::new(data);
        members.line(
            "name",
            corlith_entity::config_translation::pointer(&["name"]),
            SITE_NAME_MAX_CHARS,
        );
        members.line(
            "slogan",
            corlith_entity::config_translation::pointer(&["slogan"]),
            SITE_SLOGAN_MAX_CHARS,
        );
        members.finish()
    }
}

/// [`SiteConfig`] with no other keys allowed (for imports).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictSite {
    name: String,
    #[serde(default)]
    slogan: String,
    #[serde(default)]
    front_page_subtype: String,
    #[serde(default = "shown")]
    visitor_account_links: bool,
    #[serde(default)]
    icon: Option<uuid::Uuid>,
    #[serde(default)]
    home_page: String,
}
