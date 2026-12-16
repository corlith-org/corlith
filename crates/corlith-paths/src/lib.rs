//! Human-friendly URLs and navigation.
//!
//! The pieces a site needs to give content clean addresses and to be navigated and indexed,
//! each small and checked on its own; the kernel (`corlith_kernel::paths`) wires them into
//! requests, the cache, the authority gate and the admin.
//!
//! * [`slug`]: Unicode-aware slug cleaning and transliteration; alias paths, bounded.
//! * [`canonical`]: the one canonical form of a request path (decoded once, normalised, no
//!   traversal) and its one encoded spelling.
//! * [`pattern`]: `{token}` patterns filled from an item, with a fixed list of tokens.
//! * [`reserved`]: the path prefixes the site's own routes own, derived from the router.
//! * [`target`]: redirect and menu link targets, refusing every open-redirect shape.
//! * [`redirect`]: redirect statuses and the loop and chain check.
//! * [`menu`]: menu trees (bounded), their checks and the active trail.
//! * [`sitemap`], [`robots`]: `sitemap.xml` (escaped) and `robots.txt`.
//! * [`config`]: what is configuration (settings, patterns, menus) and what is content.
//! * [`schema`], [`store`]: the tables of aliases, redirects and page metadata, and the
//!   rules every write keeps (uniqueness with suffixes, redirects left behind, no loops).

pub mod canonical;
pub mod config;
pub mod menu;
pub mod pattern;
pub mod redirect;
pub mod reserved;
pub mod robots;
pub mod schema;
pub mod sitemap;
pub mod slug;
pub mod store;
pub mod target;

/// The provider of the paths tables (and the kernel module's name).
pub const PROVIDER: &str = "paths";

pub use crate::canonical::{canonicalise, encode};
pub use crate::config::{CasePolicy, ItemMeta, PathSettings, SubtypePatterns};
pub use crate::menu::{LinkTarget, Menu, MenuLink, ResolvedLink};
pub use crate::pattern::{Pattern, Token, TokenValues};
pub use crate::redirect::Status;
pub use crate::reserved::Reserved;
pub use crate::schema::{NO_LANGUAGE, SCHEMA};
pub use crate::store::{Alias, PathStore, Redirect, StoredTarget};
pub use crate::target::{Target, parse_target};
