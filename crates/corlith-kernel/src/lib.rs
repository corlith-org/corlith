//! The application kernel.
//!
//! * [`Module`]: compiled-in extensions, ordered by their dependencies, registering
//!   through a [`Registrar`] into the same registries plugins use.
//! * [`App::builder`] / [`AppBuilder`]: migrations, registries, services, the plugin
//!   manager and the HTTP stack, assembled into one router. With feature `testing`,
//!   [`AppBuilder::testing`] builds the whole app on a provided pool.
//!   [`AppBuilder::setup`] stops before the HTTP stack (command-line tools); both report
//!   what they migrated and installed ([`SetupReport`]). `GET /healthz` checks the database.
//! * [`AppContext`]: every service, cheaply cloneable, as router state.
//! * [`Principal`]: the request's principal as an extractor (`principal.require(..)?`).
//! * [`EntityAccess`]: the one place entity access is decided (single entities, and every
//!   list through the `entity.restrict_query` hook).
//! * [`jobs`]: the application's durable background jobs (`corlith-jobs`): the workers and
//!   scheduler, the producers minted per module, and the kernel's own schedules.
//! * [`pages`]: the application's cache (`corlith-cache`): tag invalidation, the cache of the
//!   public site's pages and the HTTP policy derived from it.
//! * [`subtype_rename`]: renaming a subtype with its permissions and role grants.
//! * [`KernelHost`]: plugins' bridge to entities, config, key/value and HTTP.
//! * [`Plugins`]: the plugin manager, rebuilt when another process changes plugin state.
//! * [`browse`]: the catalogue of plugins an administrator can browse, fetched, checked and kept.
//! * [`governance`]: user, role and grant changes under a site-wide lock, with the
//!   last-administrator, self-lockout and restricted-permission rules.
//! * [`config_transfer`]: configuration export/import archives.
//! * [`body_limit`]: oversized requests answered with a readable 413.
//! * [`client`]: the client address of a request (trusted proxies only).
//! * [`step_up`]: re-authentication of a signed-in user before a sensitive change.
//! * [`ssr`]: server-side rendering of public pages ([`Routes::page`]) through the render
//!   service, with client-rendering fallback and a health probe.
//! * [`docs`]: the plugin author documentation the assistant uses as its reference.
//! * [`assistant`]: the plugin assistant as the application builds it, with the host's
//!   manifest validation and the sandboxed compile check (`corlith ai qualify`).
//! * [`text`]: text formats (`corlith-text`): formatted-text fields, the format
//!   permissions, the checks on save and the cached rendering.
//! * [`paths`]: aliases, redirects, menus, page metadata, the sitemap and `robots.txt`
//!   (`corlith-paths`), and the router's fallback that resolves them.
//! * [`media`]: files and media (`corlith-media`): uploads for trusted roles, file and image
//!   fields, serving, usage and garbage collection.
//! * [`api`]: the web API (`corlith-api`): `/api/v1/…` with API tokens or the session, the
//!   same access rules as the admin.
//! * [`display`]: presentations and entry forms (`corlith-display`): field access, render
//!   trees, the `present` and `prepare_form` hooks, and forms held to what they offer.
//! * [`composition`]: the `composition` field type (`corlith-composition`), its presenter
//!   and editor input, and the save-time checks (author, text format, embedded items).
//! * [`editorial`]: working copies (server-side autosave), live preview and scheduled
//!   publishing.
//! * [`listings`]: listings (`corlith-listing`): saved queries over content with their pages,
//!   feeds, pieces and web API reads, every result through the item's own view decision.
//! * [`two_step`]: the pending sign-in between a password and a session (two-step sign-in)
//!   and a signed-in account's own authenticator changes.
//! * [`events`]: operational events (warnings, errors, failed jobs and mail, plugin faults,
//!   throttled sign-ins) in a bounded store, redacted, for the admin's events page.
//! * [`imports`]: what imports did (`corlith-import`): their runs, the record of every foreign
//!   id and what it became, written with each save, and their messages.
//! * [`search`]: site search (`corlith-search`): the index kept by background jobs, every
//!   result through the item's own view decision and checked on text the searcher may see.
//! * [`language`]: the site's languages, the language of each request (URL prefix, host,
//!   `Accept-Language`, the account's choice) and the translations of items.

pub mod access;
pub mod api;
mod app;
pub mod assistant;
pub mod backup;
pub mod body_limit;
pub(crate) use corlith_core::boxed;
pub mod browse;
pub mod cards;
pub mod client;
pub mod composition;
mod config_keys;
pub mod config_transfer;
pub mod content_files;
mod context;
pub mod deploy;
pub mod describe;
pub mod design;
pub mod display;
pub mod docs;
pub mod doctor;
pub mod editorial;
pub mod events;
pub mod extract;
pub mod file_uses;
pub mod films;
pub mod governance;
pub mod harden;
pub mod home;
pub mod host;
pub mod imports;
pub mod items;
pub mod jobs;
pub mod keys;
pub mod language;
pub mod listings;
pub mod mail;
pub mod maintenance;
pub mod media;
pub mod menu;
mod module;
pub mod pages;
pub mod paths;
pub mod plugin_admin;
pub mod plugin_content;
mod plugin_data;
pub mod plugin_events;
pub mod plugin_kept;
mod plugin_mail;
pub mod plugin_mail_jobs;
mod plugin_media;
mod plugin_meta;
pub mod plugin_outside;
pub mod plugin_packages;
pub mod plugin_personal;
pub mod plugin_public;
pub mod plugin_records;
mod plugin_records_read;
mod plugin_secrets;
pub mod plugin_services;
pub mod plugin_visitors;
pub mod plugin_visits;
pub mod plugins;
pub mod presented;
pub mod preview;
mod principal;
pub mod renditions;
pub mod revisions;
pub mod routes;
pub mod search;
pub mod shared;
pub mod site_assistant;
pub mod ssr;
pub mod stages;
pub mod state;
pub mod step_up;
pub mod subtype_rename;
pub mod system;
pub mod terms;
pub mod text;
pub mod themes;
mod told;
pub mod tools;
pub mod two_step;
pub mod warnings;

pub use crate::access::{EntityAccess, EntityEdit, HOOK_ENTITY_ACCESS, Operation, Target};
pub use crate::app::{
    ASSET_PATH, App, AppBuilder, FRONTEND_ENTRY, HEALTH_PATH, Setup, SetupReport, Waiting,
    assistant_from_settings, default_assistant_config,
};
pub use crate::context::{
    AppContext, ContextWatch, SITE_CONFIG, SITE_NAME_MAX_CHARS, SITE_SLOGAN_MAX_CHARS, Services,
    SiteConfig, SiteSchema, WeakContext, site_problems,
};
pub use crate::extract::{Input, LargeInput};
pub use crate::host::KernelHost;
pub use crate::menu::{MenuGroup, MenuItem, MenuLink, MenuRegistry};
pub use crate::module::{
    KERNEL_PROVIDER, Module, RESERVED_NAMES, Registrar, TRUSTED_READ_PROVIDERS, is_reserved,
    order_modules,
};
pub use crate::plugins::Plugins;
pub(crate) use crate::principal::sign_in;
pub use crate::principal::{
    CREDENTIAL_EPOCH_KEY, Principal, STEP_UP_WINDOW, cache_layer, record_step_up,
    resolve as resolve_principal,
};
pub use crate::routes::{RouteMethod, Routes};
pub use crate::shared::{HOOK_PAGE_PROPS, KernelSharedProps};

/// The `content` entity type.
pub const CONTENT: &str = "content";
