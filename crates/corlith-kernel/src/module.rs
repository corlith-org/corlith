//! The [`Module`] trait, the [`Registrar`] modules register through, and dependency
//! ordering.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::{Error, HookBus, HookHandler, Identifier, Permission, Result};
use corlith_db::schema::Migration;
use corlith_entity::{EntityTypeDef, EntityTypeRegistry, FieldType, FieldTypeRegistry};

use crate::context::AppContext;
use crate::jobs::{Every, Job, JobContext, JobDeclarations, JobError};
use crate::menu::{MenuItem, MenuRegistry};
use crate::routes::Routes;

/// The provider name of the kernel's own hooks, jobs and settings: reserved.
pub const KERNEL_PROVIDER: &str = "kernel";

/// The names only the kernel's own modules and providers may carry (sixth review W8): the
/// `kernel` provider and the modules the builder adds itself. Trust is granted by name (the
/// page cache's rule about who may subscribe to entity read hooks, the job producer minted
/// for `kernel`), so a module added by the application cannot take one: [`reject_reserved`].
pub const RESERVED_NAMES: [&str; 24] = [
    KERNEL_PROVIDER,
    corlith_entity::PROVIDER,
    corlith_auth::PROVIDER,
    crate::system::SYSTEM,
    crate::jobs::JOBS_MODULE,
    crate::mail::MAIL_MODULE,
    crate::pages::CACHE_MODULE,
    crate::text::TEXT_MODULE,
    crate::media::MEDIA_MODULE,
    crate::paths::PATHS_MODULE,
    crate::api::API_MODULE,
    crate::display::DISPLAY_MODULE,
    crate::terms::TERMS_MODULE,
    crate::composition::COMPOSITION_MODULE,
    crate::design::DESIGN_MODULE,
    crate::editorial::EDITORIAL_MODULE,
    crate::language::LANGUAGE_MODULE,
    crate::themes::THEMES_MODULE,
    crate::listings::LISTINGS_MODULE,
    crate::stages::STAGES_MODULE,
    crate::search::SEARCH_MODULE,
    crate::events::EVENTS_MODULE,
    crate::cards::CARDS_MODULE,
    crate::plugin_services::PLUGIN_SERVICES_MODULE,
];

/// The providers the page cache lets subscribe to the entity read hooks of a cached page: the
/// kernel's own (restricting listings to what the visitor may view) and the cache's. Both are
/// reserved names ([`RESERVED_NAMES`]).
pub const TRUSTED_READ_PROVIDERS: [&str; 2] = [KERNEL_PROVIDER, crate::pages::CACHE_MODULE];

/// Whether `name` is reserved for the kernel's own modules and providers.
pub fn is_reserved(name: &str) -> bool {
    RESERVED_NAMES.contains(&name)
}

/// Refuse application modules that carry a reserved name: a build error.
pub(crate) fn reject_reserved(modules: &[Arc<dyn Module>]) -> Result<()> {
    match modules.iter().find(|module| is_reserved(module.name())) {
        None => Ok(()),
        Some(module) => Err(Error::config(format!(
            "module `{}` uses a reserved name: the names {} belong to the kernel's own modules \
             and providers (trust is granted by name)",
            module.name(),
            RESERVED_NAMES.join(", ")
        ))),
    }
}

/// A compiled-in, fully trusted extension. Core functionality is built from modules.
///
/// Everything except [`name`](Self::name) and [`version`](Self::version) has a do-nothing
/// default. The kernel calls, in dependency order: [`migrations`](Self::migrations) (all
/// modules' concatenated into one run), [`register`](Self::register),
/// [`permissions`](Self::permissions), then [`install`](Self::install) the first time the
/// module is seen, and finally assembles every module's [`routes`](Self::routes). Two
/// modules declaring the same route, menu item id or permission id fail the build with an
/// error naming both.
#[async_trait]
pub trait Module: Send + Sync + 'static {
    /// Unique identifier; also the provider name of everything the module registers.
    fn name(&self) -> &'static str;

    fn version(&self) -> &'static str;

    /// Names of modules that must be set up before this one.
    fn dependencies(&self) -> &'static [&'static str] {
        &[]
    }

    /// Schema changes, oldest first. Released migrations are immutable.
    fn migrations(&self) -> &'static [Migration] {
        &[]
    }

    fn permissions(&self) -> Vec<Permission> {
        Vec::new()
    }

    /// Register hooks, field types, entity types and menu items.
    fn register(&self, _registrar: &mut Registrar) {}

    fn routes(&self) -> Routes {
        Routes::new()
    }

    /// The entity types this module owns whose items have public pages (aliases, patterns,
    /// sitemap entries, menu links: [`crate::paths::routed`]). A closed entity type, or a type
    /// or prefix another module declared, fails the build.
    fn routed_types(&self) -> Vec<crate::paths::RoutedType> {
        Vec::new()
    }

    /// The producer minted for this module, which may enqueue exactly the job types (and queues)
    /// the module declared: handed over once, while the application is assembled and before
    /// [`install`](Self::install), and only to a module that declared job types. Keep it; nothing
    /// on the shared context looks one up (fifth review V11).
    fn job_producer(&self, _producer: corlith_jobs::Producer) {}

    /// Work a site that already has this module needs once when it is brought to a version that
    /// has it, beyond its [`migrations`](Self::migrations): a deploy runs each step this site has
    /// not done ([`crate::deploy`]). Never remove the name of a step from use: what is recorded as
    /// done is the name.
    fn upgrade_steps(&self) -> Vec<crate::deploy::UpgradeStep> {
        Vec::new()
    }

    /// Render what visitors ask this module for most into the caches (`corlith cache warm`, and
    /// the end of a deploy). An error is reported and stops nothing else.
    async fn warm(&self, _ctx: &AppContext) -> Result<crate::deploy::Warmed> {
        Ok(crate::deploy::Warmed::default())
    }

    /// Create default data. Runs once per site (the kernel records installed modules) but
    /// must also be safe to run again.
    async fn install(&self, _ctx: &AppContext) -> Result<()> {
        Ok(())
    }
}

/// What a module may register during [`Module::register`]. Every registration is tagged
/// with the module's name as provider; failures are collected and fail the build.
#[derive(Debug)]
pub struct Registrar {
    provider: &'static str,
    hooks: Arc<HookBus>,
    field_types: Arc<FieldTypeRegistry>,
    entity_types: Arc<EntityTypeRegistry>,
    menu: Arc<MenuRegistry>,
    jobs: JobDeclarations,
    errors: Vec<Error>,
}

impl Registrar {
    pub(crate) fn new(
        provider: &'static str,
        hooks: Arc<HookBus>,
        field_types: Arc<FieldTypeRegistry>,
        entity_types: Arc<EntityTypeRegistry>,
        menu: Arc<MenuRegistry>,
    ) -> Self {
        Self {
            provider,
            hooks,
            field_types,
            entity_types,
            menu,
            jobs: JobDeclarations::default(),
            errors: Vec::new(),
        }
    }

    /// The registering module's name.
    pub fn provider(&self) -> &'static str {
        self.provider
    }

    /// Subscribe to a hook (lower `priority` runs first).
    pub fn hook(&mut self, hook: &str, priority: i32, handler: Arc<dyn HookHandler>) -> &mut Self {
        self.hooks.register(hook, self.provider, priority, handler);
        self
    }

    pub fn field_type(&mut self, field_type: Arc<dyn FieldType>) -> &mut Self {
        if let Err(error) = self.field_types.register(self.provider, field_type) {
            self.errors.push(error);
        }
        self
    }

    pub fn entity_type(&mut self, name: &str, label: &str) -> &mut Self {
        match Identifier::new(name) {
            Ok(name) => self.entity_type_def(EntityTypeDef::new(name, label)),
            Err(error) => {
                self.errors.push(error);
                self
            }
        }
    }

    /// Register a full entity type definition (one subtype of its own, reserved field names).
    pub fn entity_type_def(&mut self, definition: EntityTypeDef) -> &mut Self {
        if let Err(error) = self.entity_types.register(self.provider, definition) {
            self.errors.push(error);
        }
        self
    }

    /// Add an admin menu item. Its id must be unique across all modules.
    pub fn menu_item(&mut self, item: MenuItem) -> &mut Self {
        if let Err(error) = self.menu.try_add(self.provider, item) {
            self.errors.push(error);
        }
        self
    }

    /// Declare background job type `J` with its handler. The module may enqueue `J` (and
    /// only the types it declares) through the producer it is handed ([`Module::job_producer`]).
    /// The handler gets the job, its [`JobContext`] (stop when [`JobContext::is_cancelled`] or
    /// [`JobContext::cancelled`] say so) and the application. Delivery is at least once: make
    /// handlers idempotent, and perform side effects that must not repeat through
    /// [`JobContext::claim_effect`].
    pub fn job<J, H, Fut>(&mut self, handler: H) -> &mut Self
    where
        J: Job,
        H: Fn(J, JobContext, AppContext) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = std::result::Result<(), JobError>> + Send + 'static,
    {
        self.jobs.job::<J, H, Fut>(handler);
        self
    }

    /// Fire `job` (of a type this module declared with [`job`](Self::job)) on `every`. `name`
    /// identifies the schedule within the module: dot-separated lower-case `snake_case`.
    /// Every instance runs the scheduler; exactly one fires each tick.
    pub fn schedule<J: Job>(&mut self, name: &str, every: Every, job: J) -> &mut Self {
        self.jobs.schedule(name, every, job);
        self
    }

    /// [`schedule`](Self::schedule) for work that takes hours: each job has `limits`, how many
    /// attempts and how long one may take, instead of those of `[jobs]`.
    pub fn long_schedule<J: Job>(
        &mut self,
        name: &str,
        every: Every,
        job: J,
        limits: (u32, std::time::Duration),
    ) -> &mut Self {
        self.jobs.long_schedule(name, every, job, limits);
        self
    }

    pub(crate) fn finish(self) -> Result<JobDeclarations> {
        match self.errors.into_iter().next() {
            None => Ok(self.jobs),
            Some(error) => Err(Error::config(format!(
                "module `{}` failed to register: {error}",
                self.provider
            ))),
        }
    }
}

/// Order `modules` so every module comes after its dependencies, otherwise keeping the
/// given order. Fails on invalid or duplicate names, missing dependencies and cycles.
pub fn order_modules(modules: Vec<Arc<dyn Module>>) -> Result<Vec<Arc<dyn Module>>> {
    let mut by_name: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (index, module) in modules.iter().enumerate() {
        Identifier::new(module.name()).map_err(|_| {
            Error::config(format!("`{}` is not a valid module name", module.name()))
        })?;
        if by_name.insert(module.name(), index).is_some() {
            return Err(Error::config(format!(
                "module `{}` is added more than once",
                module.name()
            )));
        }
    }
    for module in &modules {
        for dependency in module.dependencies() {
            if !by_name.contains_key(dependency) {
                return Err(Error::config(format!(
                    "module `{}` depends on `{dependency}`, which is not added",
                    module.name()
                )));
            }
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        New,
        Visiting,
        Done,
    }
    fn visit(
        index: usize,
        modules: &[Arc<dyn Module>],
        by_name: &BTreeMap<&'static str, usize>,
        marks: &mut [Mark],
        path: &mut Vec<&'static str>,
        ordered: &mut Vec<usize>,
    ) -> Result<()> {
        match marks[index] {
            Mark::Done => return Ok(()),
            Mark::Visiting => {
                path.push(modules[index].name());
                return Err(Error::config(format!(
                    "module dependency cycle: {}",
                    path.join(" -> ")
                )));
            }
            Mark::New => {}
        }
        marks[index] = Mark::Visiting;
        path.push(modules[index].name());
        for dependency in modules[index].dependencies() {
            if let Some(&next) = by_name.get(dependency) {
                visit(next, modules, by_name, marks, path, ordered)?;
            }
        }
        path.pop();
        marks[index] = Mark::Done;
        ordered.push(index);
        Ok(())
    }

    let mut marks = vec![Mark::New; modules.len()];
    let mut ordered = Vec::with_capacity(modules.len());
    for index in 0..modules.len() {
        visit(
            index,
            &modules,
            &by_name,
            &mut marks,
            &mut Vec::new(),
            &mut ordered,
        )?;
    }
    Ok(ordered
        .into_iter()
        .map(|index| Arc::clone(&modules[index]))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(&'static str, &'static [&'static str]);

    impl Module for Fake {
        fn name(&self) -> &'static str {
            self.0
        }
        fn version(&self) -> &'static str {
            "1.0.0"
        }
        fn dependencies(&self) -> &'static [&'static str] {
            self.1
        }
    }

    fn names(modules: Vec<Arc<dyn Module>>) -> Result<Vec<&'static str>> {
        Ok(order_modules(modules)?.iter().map(|m| m.name()).collect())
    }

    fn m(name: &'static str, deps: &'static [&'static str]) -> Arc<dyn Module> {
        Arc::new(Fake(name, deps))
    }

    #[test]
    fn dependencies_come_first_and_order_is_otherwise_kept() {
        let ordered = names(vec![
            m("admin", &["system", "auth"]),
            m("blog", &[]),
            m("system", &["auth"]),
            m("auth", &[]),
        ])
        .expect("orders");
        assert_eq!(ordered, ["auth", "system", "admin", "blog"]);
    }

    #[test]
    fn rejects_missing_duplicate_invalid_and_cyclic() {
        let missing = names(vec![m("a", &["ghost"])]).expect_err("missing");
        assert!(missing.to_string().contains("`ghost`"), "{missing}");

        let duplicate = names(vec![m("a", &[]), m("a", &[])]).expect_err("duplicate");
        assert!(duplicate.to_string().contains("more than once"));

        let invalid = names(vec![m("Not-Valid", &[])]).expect_err("invalid");
        assert!(invalid.to_string().contains("valid module name"));

        let cycle = names(vec![m("a", &["b"]), m("b", &["c"]), m("c", &["a"])]).expect_err("cycle");
        assert!(cycle.to_string().contains("a -> b -> c -> a"), "{cycle}");

        let self_cycle = names(vec![m("a", &["a"])]).expect_err("self");
        assert!(self_cycle.to_string().contains("a -> a"));
    }

    #[tokio::test]
    async fn defaults_do_nothing() {
        let fake = Fake("x", &[]);
        assert!(fake.migrations().is_empty());
        assert!(fake.permissions().is_empty());
        assert!(fake.routes().is_empty());
        assert_eq!(fake.version(), "1.0.0");
    }

    #[test]
    fn registrar_collects_failures() {
        let mut registrar = Registrar::new(
            "demo",
            Arc::new(HookBus::new()),
            Arc::new(FieldTypeRegistry::new()),
            Arc::new(EntityTypeRegistry::new()),
            Arc::new(MenuRegistry::default()),
        );
        assert_eq!(registrar.provider(), "demo");
        registrar.entity_type("product", "Product");
        assert!(registrar.errors.is_empty());
        registrar.entity_type("content", "Duplicate");
        registrar.entity_type("Bad Name", "Bad");
        registrar.menu_item(MenuItem::new("home", "Home", "/"));
        assert_eq!(registrar.errors.len(), 2);
        registrar.menu_item(MenuItem::new("home", "Again", "/again"));
        assert_eq!(registrar.errors.len(), 3);
        let error = registrar.finish().expect_err("fails");
        assert!(
            error
                .to_string()
                .contains("module `demo` failed to register")
        );
    }
}
