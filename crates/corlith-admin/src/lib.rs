//! The admin module: every page and action of docs/PAGES.md (admin area, login, public
//! site pages and plugin pages), as an `corlith_kernel::Module`.
//!
//! Handlers stay thin: gates come from [`support`], props from [`view`], entity access
//! from the kernel's `EntityAccess`, errors and redirects from `corlith-http`.

pub mod account;
pub mod account_area;
pub mod address;
pub mod agents;
pub mod api_tokens;
pub mod approvals;
mod assistant;
mod audit;
mod auth;
mod browse;
mod caches;
mod cards;
mod config;
mod config_translation;
mod content;
mod content_paths;
mod dashboard;
mod design;
mod design_starters;
mod display;
mod editor;
mod events;
mod imports;
mod interface;
mod jobs;
mod languages;
mod listings;
mod mail;
mod media;
mod menus;
mod paths;
mod people;
pub mod permissions;
mod personal;
mod placements;
mod plugin_addresses;
mod plugin_parts;
mod plugin_site;
mod plugins;
mod presented;
mod previews;
mod redirects;
mod renditions;
mod roles;
mod search;
mod share_links;
mod shared_preview;
mod site;
mod site_assistant;
mod stages;
mod structure;
pub mod support;
mod terms;
mod text_formats;
mod themes;
mod translations;
pub mod two_step;
pub mod view;

use axum::extract::DefaultBodyLimit;
use axum::handler::Handler;
use corlith_core::{Permission, Result, msg};
use corlith_kernel::{AppContext, MenuGroup, MenuItem, Module, Registrar, Routes};

pub use crate::auth::{failed as login_failed, throttled as login_throttled};
pub use crate::config::wrong_password as config_wrong_password;
pub use crate::content::stale as stale_revision;
use crate::permissions::{
    ADMIN_ACCESS, ASSISTANT_USE, AUDIT_VIEW, CACHE_ADMINISTER, CONFIG_ADMINISTER, JOBS_ADMINISTER,
    MAIL_ADMINISTER, PLUGIN_ADMINISTER, ROLE_ADMINISTER, STRUCTURE_ADMINISTER, USER_VIEW,
};
pub use crate::plugins::MULTIPART_OVERHEAD as PLUGIN_MULTIPART_OVERHEAD;

/// Module and provider name.
pub const PROVIDER: &str = "admin";

/// The admin module.
#[derive(Debug, Clone, Copy, Default)]
pub struct AdminModule;

#[async_trait::async_trait]
impl Module for AdminModule {
    fn name(&self) -> &'static str {
        PROVIDER
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[corlith_kernel::system::SYSTEM]
    }

    fn permissions(&self) -> Vec<Permission> {
        permissions::declared()
    }

    async fn warm(&self, ctx: &AppContext) -> Result<corlith_kernel::deploy::Warmed> {
        site::warm(ctx).await
    }

    fn register(&self, registrar: &mut Registrar) {
        let items = [
            MenuItem::new("dashboard", msg!("admin-menu-dashboard"), "/admin")
                .icon("gauge")
                .group(MenuGroup::Alone)
                .position(0),
            MenuItem::new(
                "content",
                msg!("admin-menu-content"),
                "/admin/content/content",
            )
            .icon("file-text")
            .group(MenuGroup::Content)
            .position(10),
            MenuItem::new(
                "structure",
                msg!("admin-menu-structure"),
                "/admin/structure",
            )
            .icon("blocks")
            .requires(STRUCTURE_ADMINISTER)
            .group(MenuGroup::Structure)
            .position(20),
            MenuItem::new("people", msg!("admin-menu-people"), "/admin/people")
                .icon("users")
                .requires(USER_VIEW)
                .group(MenuGroup::People)
                .position(30),
            MenuItem::new("cards", msg!("admin-menu-cards"), cards::SETTINGS)
                .requires(corlith_kernel::cards::CARDS_ADMINISTER)
                .position(3)
                .parent("people"),
            MenuItem::new("own_card", msg!("admin-menu-own-card"), cards::OWN)
                .icon("id-card")
                .requires(corlith_kernel::cards::CARDS_EDIT_OWN)
                .group(MenuGroup::Own)
                .position(96),
            MenuItem::new("roles", msg!("admin-menu-roles"), "/admin/people/roles")
                .requires(ROLE_ADMINISTER)
                .parent("people"),
            MenuItem::new(
                "permissions",
                msg!("admin-menu-permissions"),
                "/admin/people/permissions",
            )
            .requires(ROLE_ADMINISTER)
            .parent("people"),
            MenuItem::new(
                "personal_data",
                msg!("admin-menu-personal-data"),
                personal::PAGE,
            )
            .requires(crate::permissions::USER_ADMINISTER)
            .parent("people"),
            MenuItem::new("plugins", msg!("admin-menu-plugins"), "/admin/plugins")
                .icon("puzzle")
                .requires(PLUGIN_ADMINISTER)
                .group(MenuGroup::System)
                .position(40),
            MenuItem::new(
                "browse_plugins",
                msg!("admin-menu-browse-plugins"),
                browse::INDEX,
            )
            .requires(PLUGIN_ADMINISTER)
            .parent("plugins"),
            MenuItem::new(
                "assistant",
                msg!("admin-menu-assistant"),
                "/admin/assistant",
            )
            .icon("sparkles")
            .requires(ASSISTANT_USE)
            .group(MenuGroup::Alone)
            .position(50),
            MenuItem::new("config", msg!("admin-menu-config"), "/admin/config")
                .icon("settings")
                .requires(CONFIG_ADMINISTER)
                .group(MenuGroup::System)
                .position(60),
            MenuItem::new("audit", msg!("admin-menu-audit"), "/admin/audit")
                .icon("scroll-text")
                .requires(AUDIT_VIEW)
                .group(MenuGroup::System)
                .position(70),
            MenuItem::new("events", msg!("admin-menu-events"), events::INDEX)
                .icon("activity")
                .requires(corlith_kernel::events::EVENTS_VIEW)
                .group(MenuGroup::System)
                .position(75),
            MenuItem::new("imports", msg!("admin-menu-imports"), imports::INDEX)
                .icon("import")
                .requires(corlith_kernel::imports::IMPORT_ADMINISTER)
                .group(MenuGroup::System)
                .position(77),
            MenuItem::new("jobs", msg!("admin-menu-jobs"), "/admin/jobs")
                .icon("list-checks")
                .requires(JOBS_ADMINISTER)
                .group(MenuGroup::System)
                .position(80),
            MenuItem::new("mail", msg!("admin-menu-mail"), "/admin/mail")
                .icon("mail")
                .requires(MAIL_ADMINISTER)
                .group(MenuGroup::System)
                .position(85),
            MenuItem::new("caches", msg!("admin-menu-caches"), "/admin/caches")
                .icon("database-zap")
                .requires(CACHE_ADMINISTER)
                .group(MenuGroup::System)
                .position(90),
            MenuItem::new(
                "text_formats",
                msg!("admin-menu-text-formats"),
                "/admin/text-formats",
            )
            .icon("type")
            .requires(corlith_kernel::text::TEXT_ADMINISTER)
            .group(MenuGroup::Structure)
            .position(95),
            MenuItem::new("media", msg!("admin-menu-media"), "/admin/media")
                .icon("image")
                .requires_one_of([
                    corlith_kernel::media::MEDIA_UPLOAD,
                    corlith_kernel::media::MEDIA_ADMINISTER,
                ])
                .group(MenuGroup::Content)
                .position(15),
            MenuItem::new("paths", msg!("admin-menu-paths"), "/admin/paths")
                .icon("link")
                .requires(corlith_kernel::paths::PATHS_ADMINISTER)
                .group(MenuGroup::Structure)
                .position(25),
            MenuItem::new(
                "redirects",
                msg!("admin-menu-redirects"),
                "/admin/redirects",
            )
            .icon("corner-up-right")
            .requires(corlith_kernel::paths::REDIRECTS_ADMINISTER)
            .group(MenuGroup::Structure)
            .position(26),
            MenuItem::new("menus", msg!("admin-menu-menus"), "/admin/menus")
                .icon("menu")
                .requires(corlith_kernel::paths::MENUS_ADMINISTER)
                .group(MenuGroup::Structure)
                .position(27),
            MenuItem::new(
                "scheduled",
                msg!("admin-menu-scheduled"),
                editor::SCHEDULED_URL,
            )
            .parent("content"),
            MenuItem::new("review", msg!("admin-menu-review"), stages::QUEUE).parent("content"),
            MenuItem::new("stages", msg!("admin-menu-stages"), stages::INDEX)
                .icon("git-pull-request")
                .requires(corlith_kernel::stages::STAGES_ADMINISTER)
                .group(MenuGroup::Structure)
                .position(31),
            MenuItem::new("terms", msg!("admin-menu-terms"), "/admin/terms")
                .icon("tags")
                .group(MenuGroup::Content)
                .position(12),
            MenuItem::new("themes", msg!("admin-menu-themes"), themes::INDEX)
                .icon("palette")
                .requires(corlith_kernel::themes::THEMES_ADMINISTER)
                .group(MenuGroup::Appearance)
                .position(28),
            MenuItem::new(
                "placements",
                msg!("admin-menu-placements"),
                placements::INDEX,
            )
            .icon("layout-grid")
            .requires(corlith_kernel::themes::placements::PLACEMENTS_ADMINISTER)
            .group(MenuGroup::Appearance)
            .position(29),
            MenuItem::new("listings", msg!("admin-menu-listings"), listings::INDEX)
                .icon("list")
                .requires(corlith_kernel::listings::LISTINGS_ADMINISTER)
                .group(MenuGroup::Structure)
                .position(30),
            MenuItem::new("search", msg!("admin-menu-search"), search::INDEX)
                .icon("search")
                .requires(corlith_kernel::search::SEARCH_ADMINISTER)
                .group(MenuGroup::System)
                .position(32),
            MenuItem::new("languages", msg!("admin-menu-languages"), languages::INDEX)
                .icon("languages")
                .requires(corlith_kernel::language::LANGUAGES_ADMINISTER)
                .group(MenuGroup::Languages)
                .position(96),
            MenuItem::new(
                "config_translation",
                msg!("admin-menu-config-translation"),
                config_translation::INDEX,
            )
            .icon("languages")
            .requires(ADMIN_ACCESS)
            .requires_any(
                corlith_kernel::language::configuration::PERMISSION_START,
                corlith_kernel::language::configuration::PERMISSION_END,
            )
            .group(MenuGroup::Languages)
            .position(97),
            MenuItem::new("interface", msg!("admin-menu-interface"), interface::INDEX)
                .icon("languages")
                .requires(corlith_kernel::language::interface::INTERFACE_OVERRIDE)
                .group(MenuGroup::Languages)
                .position(97),
            MenuItem::new("security", msg!("admin-menu-security"), two_step::SECURITY)
                .icon("shield")
                .group(MenuGroup::Own)
                .position(98),
            MenuItem::new(
                "api_tokens",
                msg!("admin-menu-api-tokens"),
                api_tokens::INDEX,
            )
            .icon("key")
            .requires(corlith_kernel::governance::api_tokens::API_TOKENS_OWN)
            .group(MenuGroup::Own)
            .position(97),
            MenuItem::new("agents", msg!("admin-menu-agents"), agents::INDEX)
                .icon("key")
                .requires(corlith_kernel::governance::agents::AGENTS_ADMINISTER)
                .group(MenuGroup::People)
                .position(94),
            MenuItem::new("approvals", msg!("admin-menu-approvals"), approvals::INDEX)
                .icon("shield")
                .requires(corlith_kernel::governance::approvals::APPROVALS_DECIDE)
                .group(MenuGroup::System)
                .position(94),
            MenuItem::new("previews", msg!("admin-menu-previews"), previews::INDEX)
                .icon("copy")
                .requires(corlith_kernel::preview::kept::PREVIEWS_VIEW)
                .group(MenuGroup::System)
                .position(98),
            MenuItem::new(
                "site_assistant",
                msg!("admin-menu-site-assistant"),
                site_assistant::INDEX,
            )
            .icon("sparkles")
            .requires(corlith_kernel::site_assistant::SITE_ASSISTANT_USE)
            .group(MenuGroup::Alone)
            .position(89),
        ];
        for item in items {
            registrar.menu_item(item.requires(ADMIN_ACCESS));
        }
    }

    fn routes(&self) -> Routes {
        // The account's own sign-in security, in the administration and on the site.
        let security = two_step::routes::<two_step::Administration>(Routes::new());
        two_step::routes::<two_step::Site>(security)
            .get("/login", auth::page)
            .post("/login", auth::login)
            .post("/logout", auth::logout)
            // Account self-service: the pages exist only when the site enables them (the
            // handlers answer like any unknown URL otherwise).
            .get("/register", account::register_page)
            .post("/register", account::register)
            .get("/verify", account::verify_page)
            .post("/verify", account::verify)
            .get("/forgot-password", account::forgot_page)
            .post("/forgot-password", account::forgot)
            .get("/reset-password", account::reset_page)
            .post("/reset-password", account::reset)
            // A one-time sign-in link the operator made.
            .get("/sign-in-link", account::sign_in_link_page)
            .post("/sign-in-link", account::sign_in_link)
            // The second step of a sign-in, and setting up an authenticator a role requires.
            .get(two_step::CODE, two_step::code_page)
            .post(two_step::CODE, two_step::code)
            .post(two_step::CODE_CANCEL, two_step::cancel_sign_in)
            .get(two_step::SETUP, two_step::setup_page)
            .post(two_step::SETUP, two_step::setup)
            .no_store(two_step::CODE)
            .no_store(two_step::CODE_CANCEL)
            .no_store(two_step::SETUP)
            // Never stored by any cache, whatever the answer (seventh review X9).
            .no_store("/login")
            .no_store("/logout")
            .no_store("/register")
            .no_store("/verify")
            .no_store("/forgot-password")
            .no_store("/reset-password")
            .no_store("/sign-in-link")
            // Public pages: rendered on the server when `ssr` is enabled.
            .page("/", site::home)
            .page("/content/{id}", site::entity)
            .page("/term/{id}", terms::page)
            // A signed-in person's own area.
            .page(account_area::PATH, account_area::page)
            .no_store(account_area::PATH)
            // Their address: confirming and changing it.
            .get(corlith_kernel::mail::ADDRESS_PATH, address::page)
            .post(corlith_kernel::mail::ADDRESS_PATH, address::change)
            .post(address::LINK_AGAIN, address::send_link)
            .post(address::UPDATES, address::updates)
            .get(corlith_kernel::mail::ADDRESS_LINK_PATH, address::link_page)
            .post(corlith_kernel::mail::ADDRESS_LINK_PATH, address::use_link)
            .no_store(corlith_kernel::mail::ADDRESS_PATH)
            .no_store(address::LINK_AGAIN)
            .no_store(address::UPDATES)
            .no_store(corlith_kernel::mail::ADDRESS_LINK_PATH)
            // Account cards: public pages (only for public cards), the card form of one's
            // own account and of others', and the site's card settings.
            .page("/cards/{id}", cards::page)
            .get(cards::OWN, cards::own_form)
            .put(cards::OWN, cards::own_save)
            .delete(cards::OWN, cards::own_delete_translation)
            .post(
                cards::OWN_FILES,
                media::own_card_upload.layer(DefaultBodyLimit::disable()),
            )
            .get(cards::SETTINGS, cards::settings_page)
            .put(cards::SETTINGS, cards::save_settings)
            .get("/admin/people/{id}/card", cards::person_form)
            .put("/admin/people/{id}/card", cards::person_save)
            .delete("/admin/people/{id}/card", cards::person_delete_translation)
            // Listing pages, reached at their own paths through the router's fallback.
            .page("/listing/{name}", listings::page)
            .get("/listing/{name}/feed", listings::feed)
            .page("/listing/{name}/{value}", listings::page_with)
            // The search page and the search settings.
            .page(corlith_kernel::search::PAGE_PATH, search::page)
            .get(events::INDEX, events::index)
            .get("/admin/events/{id}", events::show)
            .get(imports::INDEX, imports::index)
            .get("/admin/imports/{id}", imports::show)
            .post("/admin/imports/{id}/rollback", imports::roll_back)
            .get(search::INDEX, search::index)
            .put(search::INDEX, search::save)
            .post("/admin/search/rebuild", search::rebuild)
            .get("/admin/search/status", search::status)
            .get(listings::INDEX, listings::index)
            .post(listings::INDEX, listings::create)
            .get("/admin/listings/new", listings::create_form)
            .post("/admin/listings/preview", listings::preview)
            .get("/admin/listings/{name}", listings::edit_form)
            .put("/admin/listings/{name}", listings::update)
            .delete("/admin/listings/{name}", listings::delete)
            .get("/admin", dashboard::index)
            // Term sets and their trees (`terms`); terms themselves are edited as items.
            .get("/admin/terms", terms::index)
            .post("/admin/terms", terms::create)
            .get("/admin/terms/{set}", terms::tree)
            .put("/admin/terms/{set}", terms::save_tree)
            .get("/admin/content/{type}", content::index)
            .get("/admin/content/{type}/new/{subtype}", content::create_form)
            .post("/admin/content/{type}/new/{subtype}", content::create)
            .get("/admin/content/{type}/{id}", content::show)
            .put("/admin/content/{type}/{id}", content::update)
            .delete("/admin/content/{type}/{id}", content::delete)
            .get("/admin/content/{type}/{id}/references", content::references)
            .get("/admin/references", content::reference_search)
            .get("/admin/content/{type}/{id}/edit", content::edit_form)
            // An item's translations (adding one; a translation is edited and deleted at its
            // own id like any item).
            .get(
                "/admin/content/{type}/{id}/translations",
                translations::overview,
            )
            .get(
                "/admin/content/{type}/{id}/translations/{lang}/new",
                translations::new_form,
            )
            .post(
                "/admin/content/{type}/{id}/translations/{lang}",
                translations::create,
            )
            // The editor: working copies (autosave), live preview, scheduled publishing.
            .post("/admin/content/{type}/{id}/working-copy", editor::save_item)
            .post(
                "/admin/content/{type}/{id}/working-copy/discard",
                editor::discard_item,
            )
            .post(
                "/admin/content/{type}/new/{subtype}/working-copy",
                editor::save_new,
            )
            .post(
                "/admin/content/{type}/new/{subtype}/working-copy/discard",
                editor::discard_new,
            )
            .get("/admin/content/{type}/{id}/preview", editor::preview_item)
            .get(
                "/admin/content/{type}/new/{subtype}/preview",
                editor::preview_new,
            )
            // The Page Designer: a composition field with `design`, edited on the page itself.
            .get("/admin/content/{type}/{id}/design", design::edit)
            .post("/admin/content/{type}/{id}/design", design::publish)
            .post(
                "/admin/content/{type}/{id}/design/working-copy",
                design::save_draft,
            )
            .get(
                "/admin/content/{type}/{id}/design/working-copy",
                design::draft,
            )
            .post(
                "/admin/content/{type}/{id}/design/working-copy/discard",
                design::discard,
            )
            .get(
                "/admin/content/{type}/{id}/design/revisions",
                design::revisions,
            )
            .get(
                "/admin/content/{type}/{id}/design/revisions/{revision}",
                design::revision,
            )
            .post("/admin/content/{type}/{id}/design/render", design::render)
            .post("/admin/design/site-styles", design::save_site_styles)
            .post("/admin/design/prefs", design::save_prefs)
            .get("/admin/design/survey", design::survey_site)
            .no_store("/admin/design/survey")
            .get("/admin/design/starters", design_starters::list)
            .post("/admin/design/starters", design_starters::keep)
            .get("/admin/design/starters/{id}", design_starters::one)
            .post("/admin/design/starters/{id}", design_starters::rename)
            .post(
                "/admin/design/starters/{id}/delete",
                design_starters::remove,
            )
            .no_store("/admin/design/starters")
            .no_store("/admin/design/starters/{id}")
            .no_store("/admin/content/{type}/{id}/design")
            .no_store("/admin/content/{type}/{id}/design/working-copy")
            .no_store("/admin/content/{type}/{id}/design/revisions")
            .no_store("/admin/content/{type}/{id}/design/revisions/{revision}")
            .no_store("/admin/content/{type}/{id}/preview")
            .post(plugin_parts::PANEL, plugin_parts::panel)
            .get(plugin_parts::CARD, plugin_parts::card)
            .post(plugin_parts::COLUMN, plugin_parts::column)
            .post(plugin_parts::ACTION, plugin_parts::action)
            .no_store(plugin_parts::CARD)
            .get(plugin_parts::ACCOUNTS, plugin_parts::accounts)
            .no_store(plugin_parts::ACCOUNTS)
            .post(plugin_parts::CONNECTION, plugin_parts::connect)
            .delete(plugin_parts::CONNECTION, plugin_parts::disconnect)
            .get(
                corlith_kernel::plugin_outside::connections::CALLBACK,
                plugin_parts::connected,
            )
            .no_store(corlith_kernel::plugin_outside::connections::CALLBACK)
            .page(shared_preview::PAGE, shared_preview::page)
            .get(shared_preview::FILE, shared_preview::file)
            // The links an editor makes: who has one sees the item's latest version.
            .page(shared_preview::ITEM_PAGE, shared_preview::item_page)
            .get(shared_preview::ITEM_FILE, shared_preview::item_file)
            .no_store(shared_preview::ITEM_PAGE)
            .no_store(shared_preview::ITEM_FILE)
            .get(share_links::PAGE, share_links::index)
            .post(share_links::PAGE, share_links::make)
            .delete(share_links::PAGE, share_links::withdraw_all)
            .delete(share_links::LINK, share_links::withdraw_one)
            .no_store(share_links::PAGE)
            .no_store("/admin/content/{type}/new/{subtype}/preview")
            .put("/admin/content/{type}/{id}/schedule", editor::save_schedule)
            .get(editor::SCHEDULED_URL, editor::scheduled)
            .put("/admin/scheduled/settings", editor::save_settings)
            .put(share_links::SETTINGS, share_links::save_settings)
            .get("/admin/content/{type}/{id}/revisions", content::revisions)
            // Review stages: the sets, the queue and moves made without editing.
            .post("/admin/content/{type}/{id}/moves", stages::make_move)
            .get(stages::INDEX, stages::index)
            .post(stages::INDEX, stages::create)
            .get("/admin/stages/new", stages::create_form)
            .get("/admin/stages/{name}", stages::edit_form)
            .put("/admin/stages/{name}", stages::update)
            .delete("/admin/stages/{name}", stages::delete)
            .get(stages::QUEUE, stages::queue)
            .post(
                "/admin/content/{type}/{id}/revisions/{revision}/revert",
                content::revert,
            )
            .get("/admin/structure", structure::index)
            .post(
                "/admin/structure/designed-page",
                structure::add_designed_page,
            )
            .post("/admin/structure/{type}", structure::create)
            .get("/admin/structure/{type}/new", structure::create_form)
            .put("/admin/structure/{type}/{subtype}", structure::update)
            .delete("/admin/structure/{type}/{subtype}", structure::delete)
            .post(
                "/admin/structure/{type}/{subtype}/rename",
                structure::rename,
            )
            .get(
                "/admin/structure/{type}/{subtype}/edit",
                structure::edit_form,
            )
            // Presentations and entry forms of a content type (`display`).
            .get("/admin/structure/{type}/{subtype}/display", display::index)
            .get(
                "/admin/structure/{type}/{subtype}/presentations/{name}",
                display::presentation,
            )
            .put(
                "/admin/structure/{type}/{subtype}/presentations/{name}",
                display::save_presentation,
            )
            .delete(
                "/admin/structure/{type}/{subtype}/presentations/{name}",
                display::reset_presentation,
            )
            .get(
                "/admin/structure/{type}/{subtype}/entry-forms/{name}",
                display::entry_form,
            )
            .put(
                "/admin/structure/{type}/{subtype}/entry-forms/{name}",
                display::save_entry_form,
            )
            .delete(
                "/admin/structure/{type}/{subtype}/entry-forms/{name}",
                display::reset_entry_form,
            )
            .get("/admin/people", people::index)
            .post("/admin/people", people::create)
            .get("/admin/people/new", people::create_form)
            .get("/admin/people/permissions", people::permissions)
            .put("/admin/people/permissions", people::save_permissions)
            .get(personal::PAGE, personal::index)
            .post("/admin/people/personal-data/export", personal::export)
            .no_store("/admin/people/personal-data/export")
            .post("/admin/people/personal-data/erase", personal::erase)
            .get("/admin/people/roles", roles::index)
            .post("/admin/people/roles", roles::create)
            .get("/admin/people/roles/new", roles::create_form)
            .put("/admin/people/roles/{role}", roles::update)
            .delete("/admin/people/roles/{role}", roles::delete)
            .get("/admin/people/roles/{role}/edit", roles::edit_form)
            .post(
                "/admin/people/{id}/resend-verification",
                people::resend_verification,
            )
            .post("/admin/people/{id}/two-step/reset", two_step::reset)
            .no_store("/admin/people/{id}/two-step/reset")
            .get(
                "/admin/people/{id}/two-step/enrolment-code",
                two_step::to_person,
            )
            .post(
                "/admin/people/{id}/two-step/enrolment-code",
                two_step::enrolment_code,
            )
            .no_store("/admin/people/{id}/two-step/enrolment-code")
            .put("/admin/people/{id}", people::update)
            .delete("/admin/people/{id}", people::delete)
            .get("/admin/people/{id}/edit", people::edit_form)
            .get("/admin/config", config::index)
            .put("/admin/config", config::save)
            .get("/admin/config/export", config::export)
            .post("/admin/config/import/preview", config::preview)
            .post("/admin/config/import", config::import)
            .get("/admin/audit", audit::index)
            .get(audit::RECORD, audit::show)
            .post(audit::UNDO, audit::undo)
            .get("/admin/jobs", jobs::index)
            .post("/admin/jobs/purge", jobs::purge)
            .post("/admin/jobs/queues/{queue}/pause", jobs::pause)
            .post("/admin/jobs/queues/{queue}/resume", jobs::resume)
            .get("/admin/jobs/{id}", jobs::show)
            .post("/admin/jobs/{id}/retry", jobs::retry)
            .post("/admin/jobs/{id}/cancel", jobs::cancel)
            .get("/admin/mail", mail::index)
            .post("/admin/mail/suppress", mail::suppress)
            .post("/admin/mail/unsuppress", mail::unsuppress)
            .post("/admin/mail/senders", mail::add_sender)
            .post("/admin/mail/senders/remove", mail::remove_sender)
            .get("/admin/caches", caches::index)
            .post("/admin/caches/clear", caches::clear)
            .get("/admin/text-formats", text_formats::index)
            .get("/admin/text-formats/{name}", text_formats::form)
            .put("/admin/text-formats/{name}", text_formats::save)
            .put("/admin/text-formats/{name}/roles", text_formats::save_roles)
            .post("/admin/text/preview", text_formats::preview)
            .get("/admin/paths", paths::aliases)
            .post("/admin/paths/regenerate", paths::regenerate)
            .get("/admin/paths/patterns", paths::patterns)
            .put(
                "/admin/paths/patterns/{entity_type}/{subtype}",
                paths::save_pattern,
            )
            .get("/admin/paths/plugins", plugin_addresses::index)
            .put("/admin/paths/plugins/{id}", plugin_addresses::save)
            .get("/admin/paths/settings", paths::settings)
            .put("/admin/paths/settings", paths::save_settings)
            .put("/admin/paths/{id}", paths::update_alias)
            .delete("/admin/paths/{id}", paths::delete_alias)
            .get("/admin/redirects", redirects::index)
            .post("/admin/redirects", redirects::create)
            .post("/admin/redirects/prune", redirects::prune)
            .put("/admin/redirects/{id}", redirects::update)
            .delete("/admin/redirects/{id}", redirects::delete)
            .get(languages::INDEX, languages::index)
            .put(languages::INDEX, languages::save)
            .put(languages::PREFERENCE, languages::choose)
            .get(interface::INDEX, interface::index)
            .put(interface::INDEX, interface::save)
            .get(config_translation::INDEX, config_translation::index)
            .put(config_translation::INDEX, config_translation::save)
            .get("/admin/menus", menus::index)
            .post("/admin/menus", menus::create)
            .get("/admin/menus/{name}", menus::form)
            .put("/admin/menus/{name}", menus::save)
            .delete("/admin/menus/{name}", menus::delete)
            // The site's agents; a new token's text is in one response only.
            .get(agents::INDEX, agents::index)
            .post(agents::INDEX, agents::create)
            .post(agents::PAUSE_ALL, agents::pause_all)
            .post(agents::RESUME_ALL, agents::resume_all)
            .get(agents::AGENT, agents::show)
            .put(agents::AGENT, agents::budgets)
            .delete(agents::AGENT, agents::delete)
            .post(agents::PAUSE, agents::pause)
            .post(agents::RESUME, agents::resume)
            .post(agents::TOKENS, agents::create_token)
            .delete(agents::TOKEN, agents::revoke_token)
            .no_store(agents::INDEX)
            .no_store(agents::PAUSE_ALL)
            .no_store(agents::RESUME_ALL)
            .no_store(agents::PAUSE)
            .no_store(agents::RESUME)
            .no_store(agents::AGENT)
            .no_store(agents::TOKENS)
            .no_store(agents::TOKEN)
            // What API tokens asked a person for.
            .get(approvals::INDEX, approvals::index)
            .post(approvals::ENABLE, approvals::enable)
            .post(approvals::DISABLE, approvals::disable)
            .put(approvals::NOTICES, approvals::notices)
            .post(dashboard::BACKUP_NOW, dashboard::backup_now)
            .put(dashboard::BACKUP_NOTICES, dashboard::backup_notices)
            .get(approvals::REQUEST, approvals::show)
            .post(approvals::APPROVE, approvals::approve)
            .post(approvals::REFUSE, approvals::refuse)
            .get(previews::INDEX, previews::index)
            .no_store(previews::INDEX)
            .get(site_assistant::INDEX, site_assistant::index)
            .post(site_assistant::ASK, site_assistant::ask)
            .post(site_assistant::REMOVE, site_assistant::remove)
            .post(site_assistant::MOVE, site_assistant::shift)
            .post(site_assistant::EDIT, site_assistant::edit)
            .post(site_assistant::RUN, site_assistant::run)
            .post(site_assistant::CLEAR, site_assistant::clear)
            .no_store(site_assistant::INDEX)
            .no_store(approvals::INDEX)
            .no_store(approvals::NOTICES)
            .no_store(approvals::REQUEST)
            // The account's API tokens; a new token's text is in one response only.
            .get(api_tokens::INDEX, api_tokens::index)
            .post(api_tokens::INDEX, api_tokens::create)
            .delete("/admin/account/tokens/{id}", api_tokens::revoke)
            .no_store(api_tokens::INDEX)
            // Confirming it is you; the account's sign-in security is `two_step::routes`.
            .post(two_step::STEP_UP, two_step::step_up)
            .no_store(two_step::STEP_UP)
            .no_store("/admin/account/tokens/{id}")
            .get("/admin/media", media::index)
            // The request body limit of the whole stack bounds uploads; axum's smaller
            // default for multipart bodies does not apply here.
            .post(
                "/admin/media",
                media::upload.layer(DefaultBodyLimit::disable()),
            )
            .put("/admin/media/films", media::save_films)
            .get("/admin/media/new-rendition", renditions::new)
            .get("/admin/media/renditions", renditions::index)
            .post("/admin/media/renditions", renditions::create)
            .get("/admin/media/renditions/{name}", renditions::show)
            .put("/admin/media/renditions/{name}", renditions::update)
            .delete("/admin/media/renditions/{name}", renditions::delete)
            .get("/admin/media/{id}", media::show)
            .delete("/admin/media/{id}", media::delete)
            .post("/admin/media/{id}/purge", media::purge)
            .get("/admin/assistant", assistant::index)
            .post("/admin/assistant", assistant::draft)
            .post("/admin/assistant/stream", assistant::stream)
            .get("/admin/plugins", plugins::index)
            .get(plugin_site::INDEX, plugin_site::index)
            .get(plugin_site::LINKS, plugin_site::index)
            .post(plugin_site::LINKS, plugin_site::make_link)
            .delete(plugin_site::LINKS, plugin_site::end_links)
            .no_store(plugin_site::LINKS)
            .post("/admin/plugins", plugins::install)
            .post("/admin/plugins/keys/revoke", plugins::revoke_key)
            .get("/admin/plugins/{id}", plugins::show)
            .delete("/admin/plugins/{id}", plugins::uninstall)
            .post("/admin/plugins/{id}/enable", plugins::enable)
            .post("/admin/plugins/{id}/disable", plugins::disable)
            .post("/admin/plugins/{id}/activate", plugins::activate)
            .post("/admin/plugins/{id}/rollback", plugins::rollback)
            .post("/admin/plugins/{id}/recover", plugins::recover)
            .post("/admin/plugins/{id}/approve", plugins::approve)
            .post("/admin/plugins/{id}/reject", plugins::reject)
            .put("/admin/plugins/{id}/settings", plugins::save_settings)
            .put(
                "/admin/plugins/{id}/text-format",
                plugin_parts::save_text_format,
            )
            .get(browse::INDEX, browse::index)
            // No plugin's id has a hyphen, so none of these is one's page.
            .post("/admin/browse-plugins/look-again", browse::look)
            .post("/admin/browse-plugins/once-a-day", browse::daily)
            .get(
                "/admin/browse-plugins/listed-pictures/{digest}",
                browse::picture,
            )
            .get("/admin/browse-plugins/{id}", browse::show)
            .get("/admin/browse-plugins/{id}/emblem", browse::emblem)
            .post("/admin/browse-plugins/{id}/install", browse::install)
            .get("/admin/themes", themes::index)
            .put("/admin/themes/site", themes::use_theme)
            .delete("/admin/themes/preview", themes::end_preview)
            .post("/admin/themes/{id}/preview", themes::preview)
            .get("/admin/themes/{id}/settings", themes::settings)
            .put("/admin/themes/{id}/settings", themes::save_settings)
            .get("/admin/placements", placements::index)
            .put("/admin/placements", placements::save)
            .get("/plugin-assets/{id}/{version}/{*path}", plugins::asset)
            .get("/plugins/{id}", plugins::mount_redirect)
            .any("/plugins/{id}/", plugins::route)
            .any("/plugins/{id}/{*path}", plugins::route)
    }
}
