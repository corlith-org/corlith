//! The cache harness: every cached surface, each of its inputs, on two instances sharing one
//! database (ROADMAP Phase 2, "Cache with tag invalidation").
//!
//! * **The surfaces** ([`table::SURFACES`]): every value cached through the `corlith-cache` API
//!   — each names the cache calls it covers (the file and the key as written there) — and
//!   every kind of cached page ([`CachedPage`], matched exhaustively by [`page_surface`] and
//!   [`french_page_surface`]: a new kind does not build until it has surfaces).
//!   [`every_cache_call_and_bin_is_a_surface_of_the_harness`] scans the source of every crate
//!   (each file whole, less its inline test modules and the files of declared test modules)
//!   and counts, per file and key as written, the **textual call sites** of the cache: the
//!   computing calls and the plain reads (method calls on a bin, and fully qualified
//!   `CacheBin::…(&bin, key, …)` calls), every bin made, and — one level out (thirtieth review
//!   W3) — every call of a function whose cache key is made from one of its parameters
//!   (directly or through a local bound from one: `PathService::found`, `cached_sitemap`,
//!   `PageCache::render`, …) with the arguments the key is made from, and every invocation of a
//!   macro holding a cache call. It fails when one is added, moved or removed without the
//!   tables following. What it does not see: a call through a function pointer, a trait
//!   object or a closure handed elsewhere; a caller of a caller (a wrapper of a wrapper is
//!   seen only where it calls the inner one); a method called through a name its type is not
//!   held under in the source (a type alias, a binding without a written type); and a cache
//!   kept outside `corlith-cache` (listed in ARCHITECTURE "Caching", each with its test).
//! * **The inputs** ([`Input`]): for each surface, each thing its value is made of, changed
//!   through the normal write path on the *second* instance. The surface is first read on the
//!   first instance twice; the second read must be served from the cache — a hit of the
//!   surface's own bin and key, and nothing computed ([`corlith_cache::observe`]) — so a surface
//!   that stopped caching fails. Then the change is made, and the first instance's read must
//!   meet the input's expectation ([`Expect`], twenty-ninth review V4): for a change that hides
//!   something (an item unpublished, a view revoked, an account blocked or deleted, a card
//!   turned off, a field made private, a translation unpublished, a file deleted), what was
//!   shown is **absent** and the status is the access rule's; for a change of a value, the new
//!   value is shown and the old one is not; for an unrelated change, the read is still the
//!   same and served from the cache.
//! * **Two sync intervals.** Every surface runs at `cache.sync_interval_ms = 0` (every read asks
//!   the database) and at the production default: there the expectation must hold once the
//!   interval has passed after the change — the cache's documented bound on staleness
//!   (twenty-ninth review V5).
//! * One test per surface and interval ([`surfaces!`]); a surface without one fails
//!   [`every_surface_has_its_test`].
//! * **Inputs with tests of their own:** listing criteria relative to now (`within_days`), on
//!   the kernel's clock ([`a_listing_relative_to_now_drops_an_item_as_it_ages`]); pages of
//!   signed-in visitors, of every kind (never cached:
//!   [`a_signed_in_visitors_page_is_never_served_from_the_cache`]).
//! * **Not here**, each with its reason: a file a page shows made private (no write path makes
//!   a file private); a file in use deleted through the library (refused — the theme's logo
//!   included, a use of its file since the thirty-first review, X3: in `themes.rs`
//!   `a_themes_logo_is_kept_by_garbage_collection`); its erasure by an administrator is here
//!   ("the logo's file erased", thirty-second review); the anonymous view revoked on a card page (a card's
//!   visibility is the site's card mode, the account's consent and status, never the anonymous
//!   role's permissions: ARCHITECTURE "Account cards"); pages decided by an installed plugin
//!   (rendered without the cache, `PageCache::bypass_reason`). The anonymous view revoked is an
//!   input of the home, item, listing, term and search pages, feeds and the sitemap; the
//!   anonymous menus and pieces rest on the same mechanism (the change counter in their keys and
//!   the authority tag) without an input of their own.

mod common;
#[path = "cache_surfaces/table.rs"]
mod table;

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{User, UserStatus};
use corlith_db::Db;
use corlith_entity::{Entity, FieldDefinition, RevisionMeta, Subtype};
use corlith_http::testing::{TestClient, TestResponse, inertia_get};
use corlith_kernel::cards::{self, Audience, CardSettings, Pages};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::language::translation;
use corlith_kernel::language::{Direction, Language};
use corlith_kernel::pages::CachedPage;
use corlith_kernel::{App, AppContext, EntityEdit, SiteConfig, listings, paths};
use corlith_paths::menu::{LinkTarget, MenuLink};
use corlith_plugin::{Package, generate_keypair};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use tokio::sync::{Mutex, OnceCell};
use uuid::Uuid;

use table::SURFACES;

type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;
type Read = for<'a> fn(&'a Env) -> Fut<'a, String>;
type Change = for<'a> fn(&'a Env, usize) -> Fut<'a, ()>;

/// One cached surface.
pub(crate) struct Surface {
    name: &'static str,
    /// The cache calls it covers: the file, and the first argument (the key) as written. A page
    /// names its kind instead ([`Cached::Page`]); the page cache's one call is [`PAGE_CALL`].
    calls: &'static [(&'static str, &'static str)],
    /// What the first instance serves (its cached value, or what a visitor is shown).
    read: Read,
    /// Each input, its change made on the second instance, and what must follow.
    inputs: &'static [Input],
    /// Where its second read is served from.
    cached: Cached,
    /// What the surface needs beyond the shared fixtures, made on the first instance.
    setup: Option<Change>,
}

/// Where a surface's second read must be a hit.
#[derive(Clone, Copy)]
pub(crate) enum Cached {
    /// A key of this bin starting with this.
    In(&'static str, &'static str),
    /// A page of this kind, in the site language.
    Page(CachedPage),
    /// A page of this kind, in this language.
    PageIn(CachedPage, &'static str),
    /// Rendered text: served from this process's memory of it (`TextService`'s, outside
    /// `corlith-cache`, keyed by the format's own cache key), else from the `text` bin.
    TextMemory,
}

impl Cached {
    fn bin_and_prefix(self) -> (&'static str, String) {
        match self {
            Self::In(bin, prefix) => (bin, prefix.to_owned()),
            Self::Page(page) => ("pages", format!("{}:", page.name())),
            Self::PageIn(page, code) => ("pages", format!("{}:{code}:", page.name())),
            Self::TextMemory => ("text", String::new()),
        }
    }

    fn page(self) -> Option<CachedPage> {
        match self {
            Self::In(..) | Self::TextMemory => None,
            Self::Page(page) | Self::PageIn(page, _) => Some(page),
        }
    }
}

/// One input of a surface.
pub(crate) struct Input {
    name: &'static str,
    change: Change,
    expect: Expect,
}

/// What the first instance must serve after an input changed (twenty-ninth review V4).
#[derive(Clone, Copy)]
pub(crate) enum Expect {
    /// Something is hidden: each text, shown before, is absent after; and the read shows
    /// `status` (the access rule's answer), when given.
    Hidden {
        gone: fn(usize) -> Vec<String>,
        status: Option<&'static str>,
    },
    /// A value changed: `new` is shown after and was not before; `old`, shown before, is not
    /// after.
    Changed {
        new: fn(usize) -> String,
        old: fn(usize) -> String,
    },
    /// Something is hidden and the item's own object says so (thirty-first review): each of
    /// `gone`, shown before, is absent after; on the item page the value at `pointer` of its
    /// props (`/entity/owner`: the main item's own object, not any object of the page) was not
    /// `null` before and is `null` after.
    Cleared {
        gone: fn(usize) -> Vec<String>,
        pointer: &'static str,
    },
    /// A value appeared where there was none: shown after, not before.
    Added { new: fn(usize) -> String },
    /// Nothing the surface is made of changed: the same, from the cache.
    Kept,
}

/// The page cache's one call; every [`CachedPage`] goes through it.
const PAGE_CALL: (&str, &str) = ("pages.rs", "&base");

/// Every bin the source makes, by file and argument as written.
const BINS: &[(&str, &str)] = &[
    ("pages.rs", "name"),
    ("pages.rs", "PAGES_BIN"),
    ("pages.rs", "KERNEL_BIN"),
    ("paths/mod.rs", "Identifier::new(BIN)?"),
    ("text.rs", "Identifier::new(RENDER_BIN)?"),
];

/// The bins surfaces are cached in, by name.
const BIN_NAMES: &[&str] = &["pages", "kernel", "paths", "text"];

const KERNEL: &str = "crates/corlith-kernel/src/";

/// The surface of each kind of cached page: exhaustive, so a new kind does not build without
/// one (twenty-ninth review V5).
fn page_surface(page: CachedPage) -> &'static str {
    match page {
        CachedPage::Home => "home page",
        CachedPage::Entity => "item page",
        CachedPage::Term => "term page",
        CachedPage::Listing => "listing page",
        CachedPage::Search => "search page",
        CachedPage::Card => "card page",
    }
}

/// The French surface of each kind of cached page (twenty-ninth review V6).
fn french_page_surface(page: CachedPage) -> &'static str {
    match page {
        CachedPage::Home => "home page in French",
        CachedPage::Entity => "item page in French",
        CachedPage::Term => "term page in French",
        CachedPage::Listing => "listing page in French",
        CachedPage::Search => "search page in French",
        CachedPage::Card => "card page in French",
    }
}

/// `text` with its quotes, as JSON and debug output show a string: `"Notes"` is not found
/// inside `"Notes, revised 2"`.
fn q(text: &str) -> String {
    format!("\"{text}\"")
}

/// The sync interval a test runs at.
#[derive(Debug, Clone, Copy)]
enum Sync {
    /// Every read asks the database.
    Zero,
    /// Production's default.
    Default,
}

impl Sync {
    fn millis(self) -> u64 {
        match self {
            Self::Zero => 0,
            Self::Default => corlith_core::settings::CacheSettings::default().sync_interval_ms,
        }
    }
}

/// Two tests per surface — at sync interval 0 and at the default — and the list of surfaces.
macro_rules! surfaces {
    ($($zero:ident, $default:ident => $name:literal,)*) => {
        $(
            #[corlith_db::test]
            async fn $zero(db: Db) {
                check(db, $name, Sync::Zero).await;
            }

            #[corlith_db::test]
            async fn $default(db: Db) {
                check(db, $name, Sync::Default).await;
            }
        )*
        const TESTED: &[&str] = &[$($name),*];
    };
}

surfaces! {
    site_settings_follow_their_inputs, site_settings_follow_their_inputs_at_the_default_interval => "site settings",
    the_clock_follows_its_inputs, the_clock_follows_its_inputs_at_the_default_interval => "the site's clock",
    display_documents_follow_their_inputs, display_documents_follow_their_inputs_at_the_default_interval => "display documents",
    configuration_translations_follow_their_inputs, configuration_translations_follow_their_inputs_at_the_default_interval => "configuration translations",
    interface_overrides_follow_their_inputs, interface_overrides_follow_their_inputs_at_the_default_interval => "interface overrides",
    language_settings_follow_their_inputs, language_settings_follow_their_inputs_at_the_default_interval => "language settings",
    listing_definitions_follow_their_inputs, listing_definitions_follow_their_inputs_at_the_default_interval => "listing definitions",
    listing_feeds_follow_their_inputs, listing_feeds_follow_their_inputs_at_the_default_interval => "listing feeds",
    card_settings_follow_their_inputs, card_settings_follow_their_inputs_at_the_default_interval => "card settings",
    image_renditions_follow_their_inputs, image_renditions_follow_their_inputs_at_the_default_interval => "image renditions",
    a_page_with_a_picture_follows_the_renditions, a_page_with_a_picture_follows_the_renditions_at_the_default_interval => "item page with a picture",
    search_settings_follow_their_inputs, search_settings_follow_their_inputs_at_the_default_interval => "search settings",
    stage_sets_follow_their_inputs, stage_sets_follow_their_inputs_at_the_default_interval => "stage sets",
    text_formats_follow_their_inputs, text_formats_follow_their_inputs_at_the_default_interval => "text formats",
    rendered_text_follows_its_inputs, rendered_text_follows_its_inputs_at_the_default_interval => "rendered text",
    theme_documents_follow_their_inputs, theme_documents_follow_their_inputs_at_the_default_interval => "theme documents",
    the_theme_pages_show_follows_its_inputs, the_theme_pages_show_follows_its_inputs_at_the_default_interval => "the theme pages show",
    the_sites_icon_follows_its_inputs, the_sites_icon_follows_its_inputs_at_the_default_interval => "the site's icon",
    designs_sheets_follow_their_inputs, designs_sheets_follow_their_inputs_at_the_default_interval => "designs' sheets",
    package_cards_follow_their_inputs, package_cards_follow_their_inputs_at_the_default_interval => "package cards",
    paths_documents_follow_their_inputs, paths_documents_follow_their_inputs_at_the_default_interval => "paths documents",
    menus_follow_their_inputs, menus_follow_their_inputs_at_the_default_interval => "menus",
    path_lookups_follow_their_inputs, path_lookups_follow_their_inputs_at_the_default_interval => "path lookups",
    evicted_addresses_follow_their_inputs, evicted_addresses_follow_their_inputs_at_the_default_interval => "evicted addresses",
    alias_records_follow_their_inputs, alias_records_follow_their_inputs_at_the_default_interval => "alias records",
    item_metadata_follows_its_inputs, item_metadata_follows_its_inputs_at_the_default_interval => "item metadata",
    anonymous_menus_follow_their_inputs, anonymous_menus_follow_their_inputs_at_the_default_interval => "anonymous menus",
    anonymous_menus_in_french_follow_their_inputs, anonymous_menus_in_french_follow_their_inputs_at_the_default_interval => "anonymous menus in French",
    anonymous_layouts_follow_their_inputs, anonymous_layouts_follow_their_inputs_at_the_default_interval => "anonymous layouts",
    the_sitemap_follows_its_inputs, the_sitemap_follows_its_inputs_at_the_default_interval => "sitemap",
    address_sources_follow_their_inputs, address_sources_follow_their_inputs_at_the_default_interval => "address sources",
    pieces_follow_their_inputs, pieces_follow_their_inputs_at_the_default_interval => "pieces",
    a_plugins_pieces_follow_their_inputs, a_plugins_pieces_follow_their_inputs_at_the_default_interval => "a plugin's pieces",
    what_plugins_say_about_a_page_follows_its_inputs, what_plugins_say_about_a_page_follows_its_inputs_at_the_default_interval => "what plugins say about a page",
    the_home_page_follows_its_inputs, the_home_page_follows_its_inputs_at_the_default_interval => "home page",
    the_french_home_page_follows_its_inputs, the_french_home_page_follows_its_inputs_at_the_default_interval => "home page in French",
    the_home_page_choice_is_followed, the_home_page_choice_is_followed_at_the_default_interval => "home page choice",
    a_home_item_follows_its_inputs, a_home_item_follows_its_inputs_at_the_default_interval => "home page showing an item",
    a_home_listing_follows_its_inputs, a_home_listing_follows_its_inputs_at_the_default_interval => "home page showing a listing",
    an_item_page_follows_its_inputs, an_item_page_follows_its_inputs_at_the_default_interval => "item page",
    an_item_page_follows_its_access, an_item_page_follows_its_access_at_the_default_interval => "item page access",
    a_referencing_item_page_follows_its_inputs, a_referencing_item_page_follows_its_inputs_at_the_default_interval => "item page of a referencing item",
    a_french_item_page_follows_its_inputs, a_french_item_page_follows_its_inputs_at_the_default_interval => "item page in French",
    a_term_page_follows_its_inputs, a_term_page_follows_its_inputs_at_the_default_interval => "term page",
    a_french_term_page_follows_its_inputs, a_french_term_page_follows_its_inputs_at_the_default_interval => "term page in French",
    a_listing_page_follows_its_inputs, a_listing_page_follows_its_inputs_at_the_default_interval => "listing page",
    a_french_listing_page_follows_its_inputs, a_french_listing_page_follows_its_inputs_at_the_default_interval => "listing page in French",
    the_search_page_follows_its_inputs, the_search_page_follows_its_inputs_at_the_default_interval => "search page",
    the_french_search_page_follows_its_inputs, the_french_search_page_follows_its_inputs_at_the_default_interval => "search page in French",
    a_card_page_follows_its_inputs, a_card_page_follows_its_inputs_at_the_default_interval => "card page",
    a_deleted_accounts_card_page_follows, a_deleted_accounts_card_page_follows_at_the_default_interval => "card page of a deleted account",
    a_french_card_page_follows_its_inputs, a_french_card_page_follows_its_inputs_at_the_default_interval => "card page in French",
    an_item_page_follows_its_presentation, an_item_page_follows_its_presentation_at_the_default_interval => "item page through its presentation",
    home_page_summaries_follow_their_presentation, home_page_summaries_follow_their_presentation_at_the_default_interval => "summaries on the home page",
    listing_page_summaries_follow_their_presentation, listing_page_summaries_follow_their_presentation_at_the_default_interval => "summaries on a listing page",
    term_page_summaries_follow_their_presentation, term_page_summaries_follow_their_presentation_at_the_default_interval => "summaries on a term page",
    an_item_page_follows_its_schedules, an_item_page_follows_its_schedules_at_the_default_interval => "item page on its schedules",
    a_listing_page_follows_its_access, a_listing_page_follows_its_access_at_the_default_interval => "listing page access",
    a_term_page_follows_its_access, a_term_page_follows_its_access_at_the_default_interval => "term page access",
    the_search_page_follows_its_access, the_search_page_follows_its_access_at_the_default_interval => "search page access",
    the_sitemap_follows_its_access, the_sitemap_follows_its_access_at_the_default_interval => "sitemap access",
    the_sitemap_follows_addresses_and_indexing, the_sitemap_follows_addresses_and_indexing_at_the_default_interval => "sitemap of an item's address and indexing",
    the_french_sitemap_follows_its_inputs, the_french_sitemap_follows_its_inputs_at_the_default_interval => "sitemap in French",
    french_listing_feeds_follow_their_inputs, french_listing_feeds_follow_their_inputs_at_the_default_interval => "listing feeds in French",
}

/// Read `surface` on the first instance until a second read is served from its cache, change
/// each input on the second, and require the first to serve what the input's expectation says
/// (at the default sync interval: once the interval has passed after the change).
async fn check(db: Db, surface: &str, sync: Sync) {
    let surface = SURFACES
        .iter()
        .find(|candidate| candidate.name == surface)
        .unwrap_or_else(|| panic!("{surface} is a surface"));
    let env = Env::new(db, sync).await;
    if let Some(setup) = surface.setup {
        setup(&env, 0).await;
    }
    for (round, input) in surface.inputs.iter().enumerate() {
        let round = round + 1;
        let what = format!("{} ({sync:?}): \"{}\"", surface.name, input.name);
        let before = cached_read(&env, surface, sync, &what).await;
        if let Expect::Cleared { pointer, .. } = input.expect {
            let props = env.item_props().await;
            assert!(
                props.pointer(pointer).is_some_and(|value| !value.is_null()),
                "{what}: {pointer} was not set before: {props}"
            );
        }
        (input.change)(&env, round).await;
        if sync.millis() > 0 {
            // Within the interval the first instance may serve what it held — and a visitor
            // asking meanwhile has what they are served computed from it: whatever that stores
            // must not outlive the interval either.
            drop((surface.read)(&env).await);
            // The documented bound: an invalidation committed before the change returned is
            // not served once the interval has passed.
            tokio::time::sleep(std::time::Duration::from_millis(sync.millis())).await;
        }
        let (after, observed) = corlith_cache::observe::observe((surface.read)(&env)).await;
        match input.expect {
            Expect::Hidden { gone, status } => {
                for text in gone(round) {
                    assert!(
                        before.contains(&text),
                        "{what}: {text} was not shown before: {before}"
                    );
                    assert!(
                        !after.contains(&text),
                        "{what}: {text} is still shown on the other instance: {after}"
                    );
                }
                if let Some(status) = status {
                    assert!(
                        after.starts_with(status) || after.contains(&format!(" {status} ")),
                        "{what}: not {status}: {after}"
                    );
                }
            }
            Expect::Changed { new, old } => {
                let (new, old) = (new(round), old(round));
                assert!(
                    !before.contains(&new),
                    "{what}: {new} was shown before: {before}"
                );
                assert!(
                    after.contains(&new),
                    "{what}: {new} is not shown on the other instance: {after}"
                );
                assert!(
                    before.contains(&old),
                    "{what}: {old} was not shown before: {before}"
                );
                assert!(
                    !after.contains(&old),
                    "{what}: {old} is still shown on the other instance: {after}"
                );
            }
            Expect::Cleared { gone, pointer } => {
                for text in gone(round) {
                    assert!(
                        before.contains(&text),
                        "{what}: {text} was not shown before: {before}"
                    );
                    assert!(
                        !after.contains(&text),
                        "{what}: {text} is still shown on the other instance: {after}"
                    );
                }
                let props = env.item_props().await;
                assert_eq!(
                    props.pointer(pointer),
                    Some(&Value::Null),
                    "{what}: {pointer} is not null on the other instance: {props}"
                );
            }
            Expect::Added { new } => {
                let new = new(round);
                assert!(
                    !before.contains(&new),
                    "{what}: {new} was shown before: {before}"
                );
                assert!(
                    after.contains(&new),
                    "{what}: {new} is not shown on the other instance: {after}"
                );
            }
            Expect::Kept => {
                assert_eq!(
                    after, before,
                    "{what}: an unrelated change changed the surface"
                );
                let (bin, prefix) = surface.cached.bin_and_prefix();
                assert!(
                    observed.hit(bin, &prefix) && observed.computed.is_empty(),
                    "{what}: an unrelated change left the surface uncached: {observed:?}"
                );
            }
        }
    }
}

/// Wait until what the setup and the earlier rounds started has landed where the first instance
/// sees it: both instances' invalidations running on tasks of their own, every job due (the
/// follow-ups of a write: search indexing, aliases), and at a sync interval above 0 one interval
/// more, after which the first instance's next read syncs past every invalidation committed so
/// far (the cache's documented bound). Otherwise such an invalidation lands after the read that
/// found the surface cached and before the round's last read, which then computes anew for a
/// reason that is not the round's change.
async fn settled(env: &Env, sync: Sync, what: &str) {
    use corlith_jobs::{JobFilter, JobState};
    for _ in 0..200 {
        env.one().pages.settle().await;
        env.two().pages.settle().await;
        let mut busy = Vec::new();
        for state in [JobState::Running, JobState::Pending] {
            let jobs = env
                .one()
                .jobs
                .jobs()
                .list(&JobFilter {
                    state: Some(state),
                    limit: JobFilter::MAX_LIMIT,
                    ..JobFilter::default()
                })
                .await
                .expect("jobs");
            let now = chrono::Utc::now();
            busy.extend(
                jobs.into_iter()
                    .filter(|job| job.state == JobState::Running || job.run_at <= now)
                    .map(|job| job.job_type),
            );
        }
        if busy.is_empty() {
            if sync.millis() > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(sync.millis())).await;
            }
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("{what}: the jobs the setup and earlier rounds queued never finished");
}

/// The surface as the first instance serves it, read until a read is served from the
/// surface's own cache entry with nothing computed (twenty-ninth review V5: a surface that does
/// not go through its cache fails here). A read that renders nothing cacheable (a page not
/// shown) is served as it is. Read once what came before has [`settled`].
async fn cached_read(env: &Env, surface: &Surface, sync: Sync, what: &str) -> String {
    let (bin, prefix) = surface.cached.bin_and_prefix();
    settled(env, sync, what).await;
    let mut before = (surface.read)(env).await;
    let mut last = None;
    // Read again until the cache answers what the read before it was given (a job of the setup that
    // commits between two reads invalidates, and the next read computes anew: a surface that says
    // how often it was computed then says something else from there on).
    for _ in 0..30 {
        let remembered = env.one().text.stats().memory_hits;
        let (again, observed) = corlith_cache::observe::observe((surface.read)(env)).await;
        let not_shown = surface.cached.page().is_some() && !again.contains("Site/");
        let hit = match surface.cached {
            Cached::TextMemory => env.one().text.stats().memory_hits > remembered,
            _ => observed.hit(bin, &prefix),
        };
        if again == before && (not_shown || (hit && observed.computed.is_empty())) {
            return before;
        }
        last = Some((again.clone(), observed));
        before = again;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("{what}: a read is never served from its cache ({bin}, {prefix}): {last:?}");
}

/// The page at `path` for `visitor`, each time from another address: a round reads the search page
/// more often than one address may search in a minute, the more so the longer the index takes.
async fn from_anywhere(visitor: &mut TestClient, path: &str) -> TestResponse {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let address = Ipv4Addr::from(0x0a00_0000 + NEXT.fetch_add(1, Ordering::Relaxed));
    let request = inertia_get(path, visitor.version())
        .extension(ConnectInfo(SocketAddr::from((address, 4000))))
        .body(Body::empty())
        .expect("a request");
    visitor.send(request).await
}

/// The two instances and what every surface reads.
pub(crate) struct Env {
    one: App,
    two: App,
    _plugins: tempfile::TempDir,
    key: SigningKey,
    /// An anonymous visitor of the first instance.
    visitor: Mutex<TestClient>,
    ada: User,
    /// "Notes", by Ada, published, at `/notes`, linked from the main menu; in French "Notes en
    /// français".
    item: Uuid,
    /// Ada's card (on; bylines on; her biography public), and its French translation.
    card: Uuid,
    /// The term "Languages" (`/topics/languages`, in French "Langages") and its child "Rust".
    parent: Uuid,
    child: Uuid,
    /// The redirect from `/old-notes`.
    redirect: Uuid,
    /// Made by the setups that need them.
    brief: OnceCell<(Uuid, Uuid)>,
    grace: OnceCell<(Uuid, Uuid)>,
    /// The item with a design.
    designed: OnceCell<Uuid>,
    /// The item with a picture.
    pictured: OnceCell<Uuid>,
}

impl Env {
    async fn new(db: Db, sync: Sync) -> Self {
        Self::with_clock(db, sync, None).await
    }

    /// [`new`](Self::new), both instances on `clock` (the kernel's clock: the cache's, files'
    /// and listings').
    async fn with_clock(
        db: Db,
        sync: Sync,
        clock: Option<std::sync::Arc<corlith_cache::ManualClock>>,
    ) -> Self {
        let plugins = tempfile::tempdir().expect("dir");
        let (key, public) = generate_keypair();
        let manual = clock.is_some();
        let build = |db: Db| {
            let dir = plugins.path().to_owned();
            let public = public.clone();
            let clock = clock.clone();
            async move {
                app_with(db, move |builder| {
                    let builder = match clock {
                        Some(clock) => builder.clock(clock),
                        None => builder,
                    };
                    builder
                        .plugins_dir(dir)
                        .jobs_workers(true)
                        .worker_config(|config| {
                            config.poll_interval = std::time::Duration::from_millis(50);
                        })
                        .settings(move |settings| {
                            settings.plugins.trusted_keys = vec![public];
                            // A busy machine is no fault of the package's.
                            settings.plugins.call_timeout_ms = 60_000;
                            settings.cache.sync_interval_ms = sync.millis();
                            // On a manual clock (time-relative inputs), HTTP reuse is allowed
                            // too, so what it says can be checked against the bound.
                            if manual {
                                settings.cache.page_http_max_age_secs = 300;
                            }
                        })
                })
                .await
            }
        };
        let one = build(db.clone()).await;
        let two = build(db).await;
        let ctx = one.context();
        admin(ctx).await;
        site_name(ctx, "Harness".to_owned()).await;
        governance::grant(
            ctx,
            &Actor::testing_operator(),
            corlith_auth::AUTHENTICATED_ROLE,
            cards::CARDS_PUBLISH_OWN,
            false,
        )
        .await
        .expect("grants");
        let mut languages = ctx.languages.settings().await.expect("languages");
        languages.languages.push(Language {
            code: "fr".into(),
            name: "Français".into(),
            direction: Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        });
        corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), languages)
            .await
            .expect("languages");
        paths::save_pattern(
            ctx,
            &Actor::testing_operator(),
            "content",
            "article",
            "{title}",
            "",
            "",
        )
        .await
        .expect("pattern");
        corlith_kernel::terms::create_set(
            ctx,
            &Actor::testing_operator(),
            name("topics"),
            "Topics",
            "",
        )
        .await
        .expect("set");
        paths::save_pattern(
            ctx,
            &Actor::testing_operator(),
            "term",
            "topics",
            "topics/{parents}/{title}",
            "",
            "",
        )
        .await
        .expect("pattern");
        let parent = term(ctx, "Languages", None).await;
        let child = term(ctx, "Rust", Some(parent)).await;
        let ada = user(ctx, "ada", &[]).await;
        user(ctx, "bob", &[]).await;
        let item = article(ctx, "Notes", true, Some(&ada)).await.id;
        let root = root_principal(ctx).await;
        for (original, title) in [(item, "Notes en français"), (parent, "Langages")] {
            translation::add(ctx, &root, original, "fr", None, edit(title, true))
                .await
                .expect("translated");
        }
        save_news(ctx, "News".to_owned(), 10).await;
        main_menu(ctx, item, "Notes".to_owned()).await;
        card_settings(ctx, true, Audience::Public).await;
        let card = card(ctx, &ada, true, "Ada Lovelace".to_owned()).await;
        let redirect = paths::save_redirect(
            ctx,
            &Actor::testing_operator(),
            None,
            "/old-notes",
            "/",
            301,
        )
        .await
        .expect("redirect")
        .id;
        placements(ctx, "Hello".to_owned(), &[]).await;
        let visitor = Mutex::new(visitor(&one).await);
        let env = Self {
            one,
            two,
            _plugins: plugins,
            key,
            visitor,
            ada,
            item,
            card,
            parent,
            child,
            redirect,
            brief: OnceCell::new(),
            grace: OnceCell::new(),
            designed: OnceCell::new(),
            pictured: OnceCell::new(),
        };
        // What the setup queued (the term set's follow-up, aliases) is done before reading.
        for _ in 0..200 {
            if env
                .one()
                .paths
                .alias_of("term", parent)
                .await
                .expect("alias")
                .as_deref()
                == Some("/topics/languages")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        env
    }

    /// The id of the item's alias.
    async fn alias(&self) -> Uuid {
        self.two()
            .paths
            .store()
            .alias_of("content", self.item, corlith_paths::schema::NO_LANGUAGE)
            .await
            .expect("read")
            .expect("an alias")
            .id
    }

    fn one(&self) -> &AppContext {
        self.one.context()
    }

    fn two(&self) -> &AppContext {
        self.two.context()
    }

    /// The status and component of `path` for the first instance's visitor, and its props at
    /// `pointer` (all of them for `""`).
    async fn shown(&self, path: &str, pointer: &str) -> String {
        let mut visitor = self.visitor.lock().await;
        let mut response = from_anywhere(&mut visitor, path).await;
        let mut moved = String::new();
        if response.status.is_redirection() {
            let location = response.location().unwrap_or_default().to_owned();
            moved = format!("{} {location} ", response.status);
            response = from_anywhere(&mut visitor, &location).await;
        }
        if response.status != StatusCode::OK {
            return format!("{moved}{} {}", response.status, response.text());
        }
        let page = response.page();
        let props = Value::Object(page.props.clone());
        format!(
            "{moved}{} {}",
            page.component,
            props.pointer(pointer).cloned().unwrap_or(Value::Null)
        )
    }

    /// The status and body of the public document at `path` (a sitemap, a feed) for the first
    /// instance's visitor.
    async fn document(&self, path: &str) -> String {
        let mut visitor = self.visitor.lock().await;
        let response = visitor.get(path).await;
        format!("{} {}", response.status, response.text())
    }

    /// The props of the item's page as the first instance's visitor is served them.
    async fn item_props(&self) -> Value {
        let mut visitor = self.visitor.lock().await;
        let mut response = visitor
            .inertia_get(&format!("/content/{}", self.item))
            .await;
        if response.status.is_redirection() {
            let location = response.location().unwrap_or_default().to_owned();
            response = visitor.inertia_get(&location).await;
        }
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        Value::Object(response.page().props.clone())
    }

    /// The item's page (under `prefix`, a language's): the item, and its page metadata.
    async fn shown_item(&self, prefix: &str) -> String {
        let path = format!("{prefix}/content/{}", self.item);
        format!(
            "{} {}",
            self.shown(&path, "/entity").await,
            self.shown(&path, "/layout/meta").await
        )
    }

    /// Save the item through the admin's item form on the second instance, with `extra`.
    async fn edit_on_two(&self, extra: Value) {
        let ctx = self.two();
        let entity = ctx.entities.get_raw(self.item).await.expect("stored");
        let mut body = json!({
            "title": entity.title, "published": entity.status, "fields": entity.fields,
            "revision_id": entity.revision_id,
        });
        if let (Value::Object(body), Value::Object(extra)) = (&mut body, extra) {
            body.extend(extra);
        }
        let mut root = login(&self.two, "root").await;
        let path = format!("/admin/content/content/{}", self.item);
        let response = send(&mut root, Method::PUT, &path, body, &format!("{path}/edit")).await;
        assert!(response.status.is_redirection(), "{}", response.text());
    }

    /// Wait until the first instance's visitor finds `title` at `path` (the index is updated by
    /// a job).
    async fn searchable(&self, path: &str, title: &str) {
        for _ in 0..200 {
            let mut visitor = self.visitor.lock().await;
            let response = from_anywhere(&mut visitor, path).await;
            if response.status == StatusCode::OK
                && response.page().props["found"].to_string().contains(title)
            {
                return;
            }
            drop(visitor);
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("{title} was never indexed");
    }

    /// Wait until the search index (its own job, on either instance) finds `title`: what the
    /// second instance's own search answers, read without any cache.
    async fn indexed_on_two(&self, title: &str) {
        let principal = self
            .two()
            .access
            .principal_for(None)
            .await
            .expect("anonymous");
        for _ in 0..200 {
            let found = corlith_kernel::search::run(
                self.two(),
                &principal,
                &corlith_kernel::search::Request {
                    text: title,
                    page: 0,
                    page_size: None,
                    languages: corlith_kernel::search::Languages::Every,
                    entity_type: None,
                    subtype: None,
                    status: None,
                    restriction: None,
                },
            )
            .await
            .expect("search");
            if found.hits.iter().any(|hit| hit.row.title == title) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("{title} was never indexed");
    }

    /// Install the default theme on the first instance (through the admin) and use it, its
    /// header not banded; the second instance reloads the plugin state (the plugin manager's
    /// business, not the cache's).
    async fn with_harbour(&self) {
        let source =
            Package::from_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/harbour"))
                .expect("the default theme reads");
        let mut package =
            Package::new(source.manifest_bytes().to_vec(), Vec::new()).expect("valid theme");
        for (path, bytes) in source.assets() {
            package.insert_asset(path, bytes.clone()).expect("asset");
        }
        package.sign(&self.key);
        let archive = package.to_archive().expect("archive");
        let mut root = login(&self.one, "root").await;
        const BOUNDARY: &str = "corlith-theme-boundary";
        let mut body = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"package\"; filename=\"theme.tar.gz\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(&archive);
        body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        let request =
            corlith_http::testing::inertia(Method::POST, "/admin/plugins", root.version())
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={BOUNDARY}"),
                )
                .header("referer", "http://localhost:8080/admin/themes")
                .body(Body::from(body))
                .expect("request");
        let response = root.send(request).await;
        assert_redirect(&response, 302, "/admin/themes");
        let listed = page(&mut root, "/admin/themes", "Admin/Themes/Index").await;
        let consent = listed.props["themes"]
            .as_array()
            .expect("themes")
            .iter()
            .find(|theme| theme["package"]["id"] == json!("harbour"))
            .expect("listed")["package"]["consent_sha256"]
            .clone();
        let response = send(
            &mut root,
            Method::POST,
            "/admin/plugins/harbour/enable",
            json!({ "capabilities": [], "consent_sha256": consent, "password": PASSWORD }),
            "/admin/themes",
        )
        .await;
        assert_redirect(&response, 302, "/admin/themes");
        let response = send(
            &mut root,
            Method::PUT,
            "/admin/themes/site",
            json!({ "theme": "harbour" }),
            "/admin/themes",
        )
        .await;
        assert_redirect(&response, 303, "/admin/themes");
        self.two().plugins.refresh().await.expect("refreshed");
        banded_header(self.one(), false).await;
    }

    /// Run `examples/plugins/fairs` on both instances, its piece `next` on every page.
    async fn with_fairs(&self) {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins/fairs");
        let manifest = std::fs::read(folder.join("plugin.toml")).expect("the example's manifest");
        let granted = corlith_plugin::Manifest::parse(&manifest)
            .expect("a manifest")
            .capabilities;
        let wasm =
            corlith_plugin::testing::example_guest("fairs").unwrap_or_else(|e| panic!("{e}"));
        let mut package = Package::new(manifest, wasm).expect("valid package");
        package.sign(&self.key);
        let archive = package.to_archive().expect("archive");
        let (ctx, operator, id) = (self.one(), Actor::testing_operator(), name("fairs"));
        governance::plugins::install(ctx, &operator, &archive)
            .await
            .expect("installed");
        let review = ctx.plugins.review(&id).await.expect("review");
        governance::plugins::enable(
            ctx,
            &operator,
            None,
            &id,
            granted.into_iter().collect(),
            &review.consent_sha256,
            &[],
        )
        .await
        .expect("enabled");
        self.two().plugins.refresh().await.expect("refreshed");
        let placed = serde_json::from_value(json!({ "placements": [
            { "id": "next", "zone": "footer", "title": "",
              "piece": { "kind": "plugin", "plugin": "fairs", "name": "next", "settings": {} } },
        ]}))
        .expect("placements");
        corlith_kernel::themes::placements::save(ctx, &operator, placed)
            .await
            .expect("placed");
    }

    /// The plugin stores `news`, told by its payment service on the second instance.
    async fn fairs_news(&self, news: String) {
        let request = corlith_http::testing::request(Method::POST, "/plugins/fairs/paid")
            .header("content-type", "text/plain")
            .header("x-pay-signature", "right")
            .body(Body::from(news))
            .expect("request");
        let response = TestClient::new(self.two.router())
            .send_without_xsrf(request)
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    }

    /// The `scribe` fixture on both instances, with its card's unit set.
    async fn with_scribe(&self) {
        let dir = corlith_plugin::testing::examples_dir().join("scribe");
        let manifest = std::fs::read(dir.join("plugin.toml")).expect("manifest");
        let wasm = corlith_plugin::testing::example_guest("scribe")
            .unwrap_or_else(|error| panic!("{error}"));
        let mut package = Package::new(manifest, wasm).expect("a package");
        package.sign(&self.key);
        let archive = package.to_archive().expect("archive");
        let (ctx, operator) = (self.one(), Actor::testing_operator());
        let installed = governance::plugins::install(ctx, &operator, &archive).await;
        let installed = installed.expect("installs");
        let granted = installed.manifest.capabilities.iter().cloned().collect();
        let (id, consent) = (name("scribe"), &installed.consent_sha256);
        governance::plugins::enable(ctx, &operator, None, &id, granted, consent, &[])
            .await
            .expect("enables");
        scribe_unit(ctx, "points".to_owned()).await;
        self.two().plugins.refresh().await.expect("refreshed");
    }

    /// A public image of the media library, uploaded on the first instance.
    async fn picture(&self) -> corlith_media::FileRecord {
        let ctx = self.one();
        let root = root_principal(ctx).await;
        ctx.media
            .upload(
                ctx,
                &root,
                &Actor::principal(&root),
                None,
                corlith_kernel::media::NewUpload {
                    filename: "logo.png".to_owned(),
                    declared_type: Some("image/png".to_owned()),
                    visibility: corlith_media::Visibility::Public,
                },
                png().as_slice(),
            )
            .await
            .expect("uploaded")
    }

    /// A published item of a type of its own whose field holds a picture.
    async fn with_pictured(&self) {
        self.pictured
            .get_or_init(|| async {
                let ctx = self.one();
                ctx.entity_access
                    .create_subtype(
                        &Actor::testing_operator(),
                        Subtype::new(name("content"), name("album"), "Album").with_field(
                            FieldDefinition::new(name("cover"), "Cover", name("image")),
                        ),
                    )
                    .await
                    .expect("subtype");
                let picture = self.picture().await;
                corlith_kernel::text::as_site(
                    ctx.entities.create(
                        corlith_entity::NewEntity::new(
                            name("content"),
                            name("album"),
                            corlith_entity::EntityData::new("Holiday")
                                .published(true)
                                .field("cover", json!({ "file_id": picture.id, "alt": "A beach" })),
                        ),
                        RevisionMeta::default(),
                    ),
                )
                .await
                .expect("created")
                .id
            })
            .await;
    }

    /// An item of a type of its own whose text is red on a phone.
    async fn with_designed(&self) {
        self.designed
            .get_or_init(|| async {
                let ctx = self.one();
                ctx.entity_access
                    .create_subtype(
                        &Actor::testing_operator(),
                        Subtype::new(name("content"), name("feature"), "Feature").with_field(
                            FieldDefinition::new(name("body"), "Body", name("composition"))
                                .settings(json!({ "design": true })),
                        ),
                    )
                    .await
                    .expect("subtype");
                let Value::Object(fields) = json!({ "body": {
                    "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": "x" }] }],
                    "design": { "version": 1, "parts": { "p": { "styles": { "self": {
                        "at": { "phone": { "text_colour": { "hex": "#aa0000" } } }
                    } } } } },
                } }) else {
                    unreachable!("an object")
                };
                let edit = EntityEdit {
                    title: "Designed".to_owned(),
                    published: true,
                    fields,
                };
                ctx.entity_access
                    .create(
                        &root_principal(ctx).await,
                        name("content"),
                        name("feature"),
                        edit,
                    )
                    .await
                    .expect("created")
                    .id
            })
            .await;
    }

    /// The current sheet of the designed item, asked for by a name it never had.
    async fn design_sheet(&self) -> String {
        let id = *self.designed.get().expect("made");
        let item = self.one().entities.get_raw(id).await.expect("stored");
        self.document(&format!(
            "/design-styles/{}/0000000000000000.css",
            item.revision_id
        ))
        .await
    }

    async fn unpublish_designed(&self) {
        let id = *self.designed.get().expect("made");
        set_published(self.two(), id, false).await;
    }

    /// A public image of the media library as the icon of the site.
    async fn with_icon(&self) {
        let icon = self.picture().await.id;
        let ctx = self.one();
        let site = ctx.site().await.expect("site");
        ctx.save_site(SiteConfig {
            icon: Some(icon),
            ..site
        })
        .await
        .expect("saved");
    }

    async fn purge_icon(&self) {
        let icon = self
            .two()
            .site()
            .await
            .expect("site")
            .icon
            .expect("an icon");
        self.purge(icon).await;
    }

    /// A public image of the media library as the theme's logo.
    async fn with_logo(&self) {
        let file = self.picture().await;
        let ctx = self.one();
        let harbour = name("harbour");
        let mut settings = ctx.themes.settings(&harbour).await.expect("settings");
        settings.logo = Some(file.id.to_string());
        corlith_kernel::themes::changes::save_settings(
            ctx,
            &Actor::testing_operator(),
            &harbour,
            settings,
        )
        .await
        .expect("saved");
    }

    /// Erase the theme's logo's file on the second instance.
    async fn purge_logo(&self) {
        let logo = self
            .two()
            .themes
            .settings(&name("harbour"))
            .await
            .expect("settings")
            .logo
            .expect("a logo");
        self.purge(Uuid::parse_str(&logo).expect("an id")).await;
    }

    /// Erase `file` on the second instance, as an administrator who has just confirmed who they
    /// are.
    async fn purge(&self, file: Uuid) {
        let ctx = self.two();
        let root = root_principal(ctx).await;
        ctx.media
            .purge(
                ctx,
                &root,
                &Actor::principal(&root).from_origin(
                    governance::Origin::testing(governance::Bearer::Session, true)
                        .with_session("0123456789abcdef".to_owned()),
                ),
                file,
            )
            .await
            .expect("erased");
    }

    /// A subtype `brief` with a reference to another item, and the brief "Brief" referring to
    /// the article "Annex".
    async fn with_brief(&self) {
        self.brief
            .get_or_init(|| async {
                let ctx = self.one();
                ctx.entity_access
                    .create_subtype(
                        &Actor::testing_operator(),
                        corlith_entity::Subtype::new(name("content"), name("brief"), "Brief")
                            .with_field(
                                corlith_entity::FieldDefinition::new(
                                    name("related"),
                                    "Related",
                                    name("entity_reference"),
                                )
                                .settings(json!({ "target_type": "content" })),
                            ),
                    )
                    .await
                    .expect("subtype");
                let annex = article(ctx, "Annex", true, None).await.id;
                let brief = ctx
                    .entities
                    .create(
                        corlith_entity::NewEntity::new(
                            name("content"),
                            name("brief"),
                            corlith_entity::EntityData::new("Brief")
                                .published(true)
                                .field("related", json!(annex.to_string())),
                        ),
                        RevisionMeta::default(),
                    )
                    .await
                    .expect("brief")
                    .id;
                (brief, annex)
            })
            .await;
    }

    async fn brief(&self) -> Uuid {
        self.brief.get().expect("the brief's setup").0
    }

    async fn annex(&self) -> Uuid {
        self.brief.get().expect("the brief's setup").1
    }

    /// Grace and her card ("Grace Hopper", on, her biography public).
    async fn with_grace(&self) {
        self.grace
            .get_or_init(|| async {
                let ctx = self.one();
                let grace = user(ctx, "grace", &[]).await;
                let card = card_saying(
                    ctx,
                    &grace,
                    true,
                    "Grace Hopper".to_owned(),
                    "Wrote the first compiler.",
                )
                .await;
                (grace.id, card)
            })
            .await;
    }

    async fn grace(&self) -> (Uuid, Uuid) {
        *self.grace.get().expect("Grace's setup")
    }

    /// The French translation of the item.
    async fn french_item(&self) -> Uuid {
        french_of(self.two(), self.item).await
    }

    /// The French translation of the term "Languages".
    async fn french_term(&self) -> Uuid {
        french_of(self.two(), self.parent).await
    }

    /// Retitle the French translation of the item on the second instance.
    async fn french_retitled(&self, round: usize) {
        let french = self.french_item().await;
        retitle_as(self.two(), french, format!("Notes FR {round}")).await;
    }

    /// Wait until the second instance's store holds the term "Rust" at `path` (its alias made
    /// again by the follow-up).
    async fn child_at(&self, path: &str) {
        for _ in 0..200 {
            if self
                .two()
                .paths
                .store()
                .alias_of("term", self.child, corlith_paths::schema::NO_LANGUAGE)
                .await
                .expect("read")
                .is_some_and(|alias| alias.path == path)
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the child's address was never made again at {path}");
    }

    /// Unpublish the French translation of the item on the second instance.
    async fn french_unpublished(&self) {
        let french = self.french_item().await;
        set_published(self.two(), french, false).await;
    }

    /// A change no public page shows: Bob's card saved, unpublished (card writes no public
    /// page shows move no change counter).
    async fn unrelated_change(&self) {
        let bob = self
            .two()
            .users
            .find_by_username("bob")
            .await
            .expect("read")
            .expect("bob");
        card(self.two(), &bob, false, "Bob".to_owned()).await;
    }

    /// What the schedules run under the authority gate when there is nothing for them to do: the
    /// watch over newly activated plugin versions (every 15 seconds for ten minutes after a change
    /// of plugins) and the hourly prune of sign-ups. The workers of these instances run both, at
    /// times of the clock that a test does not choose.
    async fn nothing_due(&self) {
        for ctx in [self.one(), self.two()] {
            let done = governance::plugins::maintain(ctx, None).await;
            let done = done.expect("maintains");
            assert!(done.probation.is_empty() && done.promoted.is_empty());
            assert_eq!(governance::prune_sign_ups(ctx).await.expect("prunes"), 0);
        }
    }
}

/// `value` as text: what is compared.
fn debug(value: impl std::fmt::Debug) -> String {
    format!("{value:?}")
}

fn edit(title: &str, published: bool) -> EntityEdit {
    EntityEdit {
        title: title.to_owned(),
        published,
        fields: serde_json::Map::new(),
    }
}

async fn scribe_unit(ctx: &AppContext, unit: String) {
    let values = BTreeMap::from([("unit".to_owned(), json!(unit))]);
    let operator = Actor::testing_operator();
    governance::plugins::save_settings(ctx, &operator, None, &name("scribe"), &values)
        .await
        .expect("saves");
}

async fn root_principal(ctx: &AppContext) -> corlith_auth::Principal {
    let root = ctx
        .users
        .find_by_username("root")
        .await
        .expect("read")
        .expect("root");
    ctx.access
        .principal_for(Some(root.id))
        .await
        .expect("principal")
}

/// The site's phones end at `width` pixels.
async fn phone_width(ctx: &AppContext, width: usize) {
    use corlith_kernel::design::site;
    let styles = serde_json::from_value(json!({
        "version": 1, "devices": [{ "name": "phone", "max": width }],
    }))
    .expect("site styles");
    let before = site::styles(ctx).await;
    site::save(ctx, &Actor::testing_operator(), before, styles)
        .await
        .expect("saved");
}

async fn site_name(ctx: &AppContext, name: String) {
    ctx.save_site(SiteConfig {
        name,
        slogan: String::new(),
        front_page_subtype: String::new(),
        visitor_account_links: true,
        icon: None,
        home_page: String::new(),
    })
    .await
    .expect("saved");
}

async fn home_is(ctx: &AppContext, home_page: String) {
    ctx.save_site(SiteConfig {
        name: "Harness".to_owned(),
        slogan: String::new(),
        front_page_subtype: String::new(),
        visitor_account_links: true,
        icon: None,
        home_page,
    })
    .await
    .expect("saved");
}

async fn term(ctx: &AppContext, title: &str, parent: Option<Uuid>) -> Uuid {
    let mut data = corlith_entity::EntityData::new(title).published(true);
    if let Some(parent) = parent {
        data.fields.insert(
            corlith_kernel::terms::PARENT_FIELD.to_owned(),
            json!(parent.to_string()),
        );
    }
    ctx.entities
        .create(
            corlith_entity::NewEntity::new(name("term"), name("topics"), data),
            RevisionMeta::default(),
        )
        .await
        .expect("term")
        .id
}

/// The French translation of `original`.
async fn french_of(ctx: &AppContext, original: Uuid) -> Uuid {
    let stored = ctx.entities.get_raw(original).await.expect("stored");
    ctx.entities
        .storage()
        .query(
            &corlith_entity::EntityQuery::new(stored.entity_type.clone())
                .translations_of([original]),
        )
        .await
        .expect("query")
        .items
        .into_iter()
        .find(|translation| translation.language == "fr")
        .expect("a French translation")
        .id
}

/// The `news` listing of articles at `/news` (with a feed), labelled and titled `label`.
async fn save_news(ctx: &AppContext, label: String, page_size: u32) {
    let listing = serde_json::from_value(json!({
        "name": "news", "label": label, "entity_type": "content", "subtypes": ["article"],
        "page_size": page_size, "sort": [{ "by": "title" }],
        "page": { "path": "/news", "title": label, "feed": "atom" },
    }))
    .expect("a listing");
    let create = ctx
        .config
        .get("listing.news")
        .await
        .expect("read")
        .is_none();
    listings::save(ctx, &Actor::testing_operator(), listing, create)
        .await
        .expect("listing");
}

async fn main_menu(ctx: &AppContext, item: Uuid, title: String) {
    paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "main",
        "Main",
        vec![MenuLink {
            id: "notes".into(),
            title,
            target: LinkTarget::Item { id: item },
            position: 0,
            enabled: true,
            children: vec![],
        }],
    )
    .await
    .expect("menu");
}

/// The label of the main menu in language `code` (its link's title kept).
async fn menu_label_in(ctx: &AppContext, code: &str, label: String) {
    let mut texts = BTreeMap::new();
    texts.insert("label".to_owned(), label);
    if let Some(stored) = ctx
        .config
        .get(&format!("config_translation.{code}.menu.main"))
        .await
        .expect("read")
        && let Some(title) = stored["texts"]["links.notes.title"].as_str()
    {
        texts.insert("links.notes.title".to_owned(), title.to_owned());
    }
    corlith_kernel::language::configuration::save(
        ctx,
        &Actor::testing_operator(),
        code,
        "menu.main",
        texts,
    )
    .await
    .expect("translated");
}

/// The French title of the main menu's link.
async fn link_title_in_french(ctx: &AppContext, title: String) {
    let mut texts = BTreeMap::new();
    texts.insert("links.notes.title".to_owned(), title);
    corlith_kernel::language::configuration::save(
        ctx,
        &Actor::testing_operator(),
        "fr",
        "menu.main",
        texts,
    )
    .await
    .expect("translated");
}

/// A French override of an interface message.
async fn override_in_french(ctx: &AppContext, round: usize) {
    corlith_kernel::language::interface::change_override(
        ctx,
        &Actor::testing_operator(),
        "fr",
        "admin-audit-hidden",
        Some(format!("Caché {round}")),
    )
    .await
    .expect("overridden");
}

/// The site's time zone.
async fn time_zone(ctx: &AppContext, zone: &str) {
    use corlith_kernel::editorial;
    let settings = editorial::Settings {
        time_zone: zone.to_owned(),
    };
    editorial::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("time zone");
}

/// The card settings: chosen pages, `bylines`, the biography's `audience`.
async fn card_settings(ctx: &AppContext, bylines: bool, audience: Audience) {
    cards::save_settings(
        ctx,
        &Actor::testing_operator(),
        CardSettings {
            pages: Pages::Chosen,
            bylines,
            fields: [("biography".to_owned(), audience)].into(),
        },
    )
    .await
    .expect("card settings");
}

/// The account's own card, saved as the account under the terms its form shows now.
async fn card(ctx: &AppContext, account: &User, published: bool, title: String) -> Uuid {
    card_saying(ctx, account, published, title, "Writes compilers.").await
}

/// [`card`], for a change.
async fn recard(ctx: &AppContext, account: &User, published: bool, title: String) {
    card(ctx, account, published, title).await;
}

async fn card_saying(
    ctx: &AppContext,
    account: &User,
    published: bool,
    title: String,
    biography: &str,
) -> Uuid {
    let principal = ctx
        .access
        .principal_for(Some(account.id))
        .await
        .expect("principal");
    let revision = cards::card_of(ctx, account.id)
        .await
        .expect("reads")
        .map(|card| card.revision_id);
    let Value::Object(fields) = json!({
        "biography": { "value": biography, "format": "plain" },
    }) else {
        unreachable!()
    };
    let agreed = cards::Consent::offered(
        &cards::settings(ctx).await.expect("settings"),
        &cards::subtype(ctx).await.expect("subtype"),
    );
    cards::save(
        ctx,
        &principal,
        &Actor::unattended(account.id),
        account.id,
        revision,
        EntityEdit {
            title,
            published,
            fields,
        },
        Some(agreed),
    )
    .await
    .expect("card saved")
    .id
}

/// The account's card's French translation, titled `title`.
async fn card_in_french(ctx: &AppContext, account: &User, title: String) {
    let principal = ctx
        .access
        .principal_for(Some(account.id))
        .await
        .expect("principal");
    let card = cards::card_of(ctx, account.id)
        .await
        .expect("reads")
        .expect("a card");
    let revision = cards::translation_in(ctx, &card, "fr")
        .await
        .expect("reads")
        .map(|translation| translation.revision_id);
    cards::save_translation(
        ctx,
        &principal,
        &Actor::unattended(account.id),
        account.id,
        "fr",
        revision,
        EntityEdit {
            title,
            published: true,
            fields: serde_json::Map::new(),
        },
    )
    .await
    .expect("translation saved");
}

async fn stage_set(ctx: &AppContext, label: String, create: bool) {
    let set = serde_json::from_value(json!({
        "name": "editorial", "label": label,
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true },
        ],
        "start": "draft",
        "moves": [{ "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" }],
        "subtypes": [],
    }))
    .expect("a stage set");
    corlith_kernel::stages::config::save(ctx, &Actor::testing_operator(), set, create)
        .await
        .expect("stage set");
}

async fn search_page_size(ctx: &AppContext, size: u32) {
    let mut settings = corlith_kernel::search::settings(ctx)
        .await
        .expect("settings");
    settings.page_size = size;
    corlith_kernel::search::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("saved");
}

/// The basic format without `elements`.
async fn narrow_basic(ctx: &AppContext, elements: &[&str]) {
    let mut format = corlith_text::TextFormat::basic().expect("built in");
    for element in elements {
        format.policy.elements.remove(*element);
    }
    corlith_kernel::text::save_format(ctx, &Actor::testing_operator(), format)
        .await
        .expect("narrowed");
}

/// The default theme's header banded or not.
async fn banded_header(ctx: &AppContext, banded: bool) {
    let harbour = name("harbour");
    let mut settings = ctx.themes.settings(&harbour).await.expect("settings");
    settings
        .options
        .insert(name("banded_header"), json!(banded));
    corlith_kernel::themes::changes::save_settings(
        ctx,
        &Actor::testing_operator(),
        &harbour,
        settings,
    )
    .await
    .expect("saved");
}

/// The built-in look instead of a theme.
async fn built_in_look(ctx: &AppContext) {
    corlith_kernel::themes::changes::use_theme(ctx, &Actor::testing_operator(), None)
        .await
        .expect("built-in look");
}

/// A text piece saying `text` in the footer, shown to `roles` (everyone when empty), and the
/// news listing's piece after the content.
async fn placements(ctx: &AppContext, text: String, roles: &[&str]) {
    let placements = serde_json::from_value(json!({ "placements": [
        { "id": "hello", "zone": "footer", "title": "", "piece": { "kind": "text", "text": text },
          "conditions": { "roles": roles } },
        { "id": "latest", "zone": "after_content", "title": "Latest",
          "piece": { "kind": "listing", "listing": "news", "limit": 5 } },
    ]}))
    .expect("placements");
    corlith_kernel::themes::placements::save(ctx, &Actor::testing_operator(), placements)
        .await
        .expect("placements");
}

/// Import `documents` (each replacing what is stored) with the rest of the configuration as
/// it is, through the gate, as the operator.
async fn import(ctx: &AppContext, documents: &[(&str, Value)]) {
    let mut all =
        corlith_kernel::config_transfer::export_documents(ctx, &Actor::testing_operator())
            .await
            .expect("export");
    for (name, value) in documents {
        all.insert((*name).to_owned(), value.clone());
    }
    let dir = tempfile::tempdir().expect("dir");
    for (document, value) in &all {
        // JSON is YAML.
        std::fs::write(
            dir.path().join(format!("{document}.yml")),
            serde_json::to_string_pretty(value).expect("json"),
        )
        .expect("written");
    }
    let documents =
        corlith_kernel::config_transfer::Documents::from_dir(dir.path()).expect("documents");
    governance::import_config(ctx, &Actor::testing_operator(), documents, false)
        .await
        .expect("imported");
}

/// The rendition `card`, `width` pixels wide, whatever the picture's size.
fn card_rendition(width: usize) -> corlith_media::rendition::ImageRendition {
    corlith_media::rendition::ImageRendition::new(
        name("card"),
        vec![corlith_media::rendition::Operation::Scale {
            width: Some(u32::try_from(width).expect("small")),
            height: None,
            upscale: true,
        }],
    )
}

fn card_added(env: &Env, round: usize) -> Fut<'_, ()> {
    Box::pin(rendition_changed(
        env.two(),
        corlith_kernel::renditions::Change::Add(card_rendition(100 + round)),
    ))
}

fn card_changed(env: &Env, round: usize) -> Fut<'_, ()> {
    Box::pin(rendition_changed(
        env.two(),
        corlith_kernel::renditions::Change::Replace(card_rendition(100 + round)),
    ))
}

fn card_removed(env: &Env, _: usize) -> Fut<'_, ()> {
    Box::pin(rendition_changed(
        env.two(),
        corlith_kernel::renditions::Change::Remove(name("card")),
    ))
}

fn card_imported(env: &Env, round: usize) -> Fut<'_, ()> {
    Box::pin(async move {
        let card = card_rendition(100 + round);
        let document = json!({ "renditions": [card] });
        import(env.two(), &[("media.renditions", document)]).await;
    })
}

async fn rendition_changed(ctx: &AppContext, change: corlith_kernel::renditions::Change) {
    corlith_kernel::renditions::change(ctx, &Actor::testing_operator(), change)
        .await
        .expect("changed");
}

async fn set_published(ctx: &AppContext, id: Uuid, published: bool) {
    let stored = ctx.entities.get_raw(id).await.expect("stored");
    ctx.entities
        .edit(id, stored.revision_id, RevisionMeta::default(), |data| {
            data.status = published;
            Ok(())
        })
        .await
        .expect("saved");
}

async fn retitle_as(ctx: &AppContext, id: Uuid, title: String) {
    let stored: Entity = ctx.entities.get_raw(id).await.expect("stored");
    ctx.entities
        .edit(id, stored.revision_id, RevisionMeta::default(), |data| {
            data.title = title;
            Ok(())
        })
        .await
        .expect("retitled");
}

/// An article "`prefix` `round`" published on the second instance.
async fn published(env: &Env, prefix: &str, round: usize) {
    article(env.two(), &format!("{prefix} {round}"), true, None).await;
}

fn retitle(env: &Env, round: usize) -> Fut<'_, ()> {
    Box::pin(retitle_as(
        env.two(),
        env.item,
        format!("Notes, revised {round}"),
    ))
}

fn unpublish(env: &Env, _: usize) -> Fut<'_, ()> {
    Box::pin(set_published(env.two(), env.item, false))
}

fn revoke_anonymous_views(env: &Env, _: usize) -> Fut<'_, ()> {
    Box::pin(async move {
        governance::save_grants(
            env.two(),
            &Actor::testing_operator(),
            [("anonymous".to_owned(), Vec::new())].into(),
            false,
            &[],
        )
        .await
        .expect("revoked through the gate");
    })
}

/// `field` hidden in presentation `presentation` of the content type `subtype`, on the second
/// instance: a page through that presentation sends nothing of the field (thirtieth review
/// W4(a)).
async fn hidden_in_presentation(ctx: &AppContext, subtype: &str, presentation: &str, field: &str) {
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name(subtype))
        .await
        .expect("subtype");
    let mut shown = ctx
        .display
        .presentation(&subtype, presentation)
        .await
        .expect("presentation");
    shown
        .components
        .retain(|component| component.field.as_str() != field);
    shown.hidden.push(name(field));
    corlith_kernel::display::save_presentation(ctx, &Actor::testing_operator(), shown)
        .await
        .expect("saved");
}

fn body_hidden_in_full(env: &Env, _: usize) -> Fut<'_, ()> {
    Box::pin(hidden_in_presentation(env.two(), "article", "full", "body"))
}

fn body_hidden_in_summary(env: &Env, _: usize) -> Fut<'_, ()> {
    Box::pin(hidden_in_presentation(
        env.two(),
        "article",
        "summary",
        "body",
    ))
}

/// A content type `tagged` — a long text `body` and a reference to terms `topics` — and the
/// item "Tagged", about "Languages", saying "Tagged body": what the term page lists.
async fn with_tagged(env: &Env) {
    let ctx = env.one();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            corlith_entity::Subtype::new(name("content"), name("tagged"), "Tagged")
                .with_field(corlith_entity::FieldDefinition::new(
                    name("body"),
                    "Body",
                    name("long_text"),
                ))
                .with_field(
                    corlith_entity::FieldDefinition::new(
                        name("topics"),
                        "Topics",
                        name("entity_reference"),
                    )
                    .settings(json!({ "target_type": "term" })),
                ),
        )
        .await
        .expect("subtype");
    ctx.entities
        .create(
            corlith_entity::NewEntity::new(
                name("content"),
                name("tagged"),
                corlith_entity::EntityData::new("Tagged")
                    .published(true)
                    .field("body", json!("Tagged body"))
                    .field("topics", json!(env.parent.to_string())),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("tagged");
}

/// The item's `action` scheduled on the second instance, its time made to have passed (the
/// schedules follow the database's clock, which no test moves: the row is moved instead), and
/// the due schedules run there, as the job does.
async fn schedule_reached(env: &Env, action: corlith_kernel::editorial::schedule::Action) {
    use corlith_db::sea_query::{Expr, ExprTrait, Query};
    use corlith_kernel::editorial::schedule;
    let ctx = env.two();
    let root = root_principal(ctx).await;
    let stored = ctx.entities.get_raw(env.item).await.expect("stored");
    schedule::set(
        ctx,
        &root,
        &Actor::principal(&root),
        &name("content"),
        env.item,
        action,
        Some(chrono::Utc::now() + chrono::TimeDelta::days(1)),
        Some(stored.revision_id),
    )
    .await
    .expect("scheduled")
    .expect("a schedule");
    ctx.db
        .execute(
            &Query::update()
                .table(corlith_kernel::editorial::SCHEDULES)
                .value(
                    "run_at",
                    corlith_db::Timestamp::saturating(
                        chrono::Utc::now() - chrono::TimeDelta::minutes(1),
                    ),
                )
                .and_where(Expr::col("entity_id").eq(env.item))
                .to_owned(),
        )
        .await
        .expect("due");
    assert_eq!(schedule::run_due(ctx).await.expect("ran"), 1);
}

/// The path of a page of `kind` showing the shared fixtures.
fn page_path(env: &Env, kind: CachedPage) -> String {
    match kind {
        CachedPage::Home => "/".to_owned(),
        CachedPage::Entity => "/notes".to_owned(),
        CachedPage::Term => "/topics/languages".to_owned(),
        CachedPage::Listing => "/news".to_owned(),
        CachedPage::Search => "/search?q=notes".to_owned(),
        CachedPage::Card => cards::page_path(env.card),
    }
}

/// A 2 × 2 grey PNG.
fn png() -> Vec<u8> {
    use std::io::Write;
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffff_u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        let mut typed = kind.to_vec();
        typed.extend_from_slice(data);
        out.extend_from_slice(&typed);
        out.extend_from_slice(&crc32(&typed).to_be_bytes());
    };
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let row = [0u8, 128, 128, 128, 128, 128, 128];
    zlib.write_all(&[row, row].concat()).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A signed-in visitor's pages are rendered for them every time, never from the page cache
/// (the open item's "signed-in renders"), whatever the kind of page (thirtieth review W4(e):
/// every [`CachedPage`]): the cache's counters show no page served or stored for them, and a
/// change made on the other instance is shown at once.
#[corlith_db::test]
async fn a_signed_in_visitors_page_is_never_served_from_the_cache(db: Db) {
    let env = Env::new(db, Sync::Default).await;
    let mut root = login(&env.one, "root").await;
    let before = env.one().pages.stats();
    let mut kinds = 0;
    for kind in CachedPage::ALL {
        let path = page_path(&env, *kind);
        for _ in 0..2 {
            let (shown, observed) = corlith_cache::observe::observe(root.inertia_get(&path)).await;
            assert_eq!(shown.status, StatusCode::OK, "{kind:?} at {path}");
            assert!(
                !observed.hit("pages", "")
                    && !observed.computed.iter().any(|(bin, _)| bin == "pages"),
                "a signed-in {kind:?} page touched the page cache: {observed:?}"
            );
        }
        kinds += 1;
    }
    assert_eq!(kinds, 6, "every kind of cached page");
    retitle(&env, 1).await;
    // The retitled item's address follows its title (once its alias is made again).
    let path = "/notes";
    let mut shown = root.inertia_get(path).await;
    if shown.status.is_redirection() {
        let location = shown.location().unwrap_or_default().to_owned();
        shown = root.inertia_get(&location).await;
    }
    assert_eq!(shown.status, StatusCode::OK);
    assert_eq!(
        shown.page().props["entity"]["title"],
        json!("Notes, revised 1")
    );
    let after = env.one().pages.stats();
    assert_eq!((after.hits, after.misses), (before.hits, before.misses));
    assert!(after.bypassed >= before.bypassed + 2 * kinds);
}

/// Listing criteria relative to now (`within_days`) count from the kernel's clock: an item ages
/// out of a cached listing page, its feed and its piece once its time has passed, though nothing
/// was written — the page, feed and piece are kept no longer than the minute the listing's
/// results hold for (the twenty-ninth review's `within_days` rest).
#[corlith_db::test]
async fn a_listing_relative_to_now_drops_an_item_as_it_ages(db: Db) {
    let clock = corlith_cache::ManualClock::new(chrono::Utc::now());
    let env = Env::with_clock(db, Sync::Default, Some(clock.clone())).await;
    let ctx = env.one();
    let listing = serde_json::from_value(json!({
        "name": "recent", "label": "Recent", "entity_type": "content", "subtypes": ["article"],
        "criteria": { "match": "all", "items": [
            { "kind": "condition", "on": "created", "op": "within_days", "value": 1 },
        ]},
        "page": { "path": "/recent", "title": "Recent", "feed": "atom" },
    }))
    .expect("a listing");
    listings::save(ctx, &Actor::testing_operator(), listing, true)
        .await
        .expect("listing");
    let placements = serde_json::from_value(json!({ "placements": [
        { "id": "recent", "zone": "after_content", "title": "Recent",
          "piece": { "kind": "listing", "listing": "recent", "limit": 5 } },
    ]}))
    .expect("placements");
    corlith_kernel::themes::placements::save(ctx, &Actor::testing_operator(), placements)
        .await
        .expect("placements");
    let created = ctx
        .entities
        .get_raw(env.item)
        .await
        .expect("stored")
        .created_at;
    // Just after the start of the minute in which the item turns a day old: still listed (the
    // listing counts from the start of the minute), and the listing's results hold for the rest
    // of that minute. At the next minute's start the item is out.
    let minute = {
        use chrono::DurationRound;
        (created + chrono::TimeDelta::days(1))
            .duration_trunc(chrono::TimeDelta::minutes(1))
            .expect("rounds")
    };
    clock.set(minute + chrono::TimeDelta::seconds(1));
    let read = || async {
        let page = env.shown("/recent", "/results").await;
        let piece = env.shown("/", "/layout/zones").await;
        let mut visitor = env.visitor.lock().await;
        let feed = visitor.get("/recent/feed").await.text();
        (page, feed, piece)
    };
    // What a response lets a browser or shared cache reuse it for, in seconds.
    let max_age = |response: &corlith_http::testing::TestResponse| -> Option<u64> {
        let control = response
            .headers
            .get(axum::http::header::CACHE_CONTROL)?
            .to_str()
            .ok()?
            .to_owned();
        control
            .split(',')
            .find_map(|part| part.trim().strip_prefix("max-age="))
            .and_then(|seconds| seconds.parse().ok())
    };
    let headers = || async {
        let mut visitor = env.visitor.lock().await;
        let page = visitor.inertia_get("/recent").await;
        let feed = visitor.get("/recent/feed").await;
        (max_age(&page), max_age(&feed))
    };
    let (page, feed, piece) = read().await;
    assert!(page.contains(&q("Notes")), "{page}");
    assert!(feed.contains(">Notes<"), "{feed}");
    assert!(piece.contains(&q("Notes")), "{piece}");
    // The page and feed say how long they hold: the rest of the minute (59 s), never the
    // HTTP cap (thirty-first review X1).
    let (page_age, feed_age) = headers().await;
    for (what, age) in [("page", page_age), ("feed", feed_age)] {
        assert!(age.is_some_and(|age| age <= 59), "{what}: max-age {age:?}");
    }
    // Rendered without the cache (a signed-in visitor): nothing may keep it at all (fifty-eighth
    // review AY1).
    let mut root = login(&env.one, "root").await;
    let signed_in = root.inertia_get("/recent").await;
    assert_eq!(signed_in.status, StatusCode::OK);
    assert_eq!(max_age(&signed_in), None);
    assert_eq!(
        signed_in.header("cache-control"),
        Some("private, no-store"),
        "a page rendered without the cache"
    );
    // Read again: each is served from its cache entry.
    let (again, observed) = corlith_cache::observe::observe(read()).await;
    assert_eq!(again, (page, feed, piece));
    let page = format!("{}:", CachedPage::Listing.name());
    for (bin, prefix) in [
        ("pages", page.as_str()),
        ("kernel", "feed:e"),
        ("paths", "pieces:"),
    ] {
        assert!(observed.hit(bin, prefix), "{bin} {prefix}: {observed:?}");
    }
    // Just under the bound (58 s into the minute, two seconds left): still listed, from the
    // cache, and a hit offers only what is left.
    clock.advance(std::time::Duration::from_secs(57));
    let (page, feed, piece) = read().await;
    assert!(page.contains(&q("Notes")), "{page}");
    assert!(feed.contains(">Notes<"), "{feed}");
    assert!(piece.contains(&q("Notes")), "{piece}");
    let (page_age, feed_age) = headers().await;
    for (what, age) in [("page", page_age), ("feed", feed_age)] {
        assert!(
            age.is_none_or(|age| age <= 2),
            "{what}: a hit offers more than is left: max-age {age:?}"
        );
    }
    // Just over the bound — the minute is over, one second on, well within the page's, the
    // feed's and the piece's own lifetimes (five minutes and an hour) — the item is out.
    clock.advance(std::time::Duration::from_secs(3));
    let (page, feed, piece) = read().await;
    assert!(
        !page.contains(&q("Notes")),
        "an item older than the listing's days is still listed: {page}"
    );
    assert!(!feed.contains(">Notes<"), "still in the feed: {feed}");
    assert!(!piece.contains(&q("Notes")), "still in the piece: {piece}");
}

// ---------------------------------------------------------------------------------------
// The tripwire
// ---------------------------------------------------------------------------------------

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the workspace root")
        .to_path_buf()
}

/// Every `.rs` file of `crates/`, but a crate's own `tests`, `benches`, `examples` and `fuzz`
/// directories (test code), and build output.
fn rust_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            // `crates/<crate>/<this>`: depth 1 is a crate's own directory.
            let test_code =
                depth == 1 && matches!(name.as_str(), "tests" | "benches" | "examples" | "fuzz");
            if !test_code && !matches!(name.as_str(), "target" | "node_modules" | ".git") {
                rust_files(&path, depth + 1, out);
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

/// Skip a string, raw string, character literal or comment starting at `at`, if one does:
/// where it ends.
fn skip_literal(source: &[u8], at: usize) -> Option<usize> {
    let rest = &source[at..];
    if rest.starts_with(b"//") {
        return Some(
            rest.iter()
                .position(|&c| c == b'\n')
                .map_or(source.len(), |end| at + end),
        );
    }
    if rest.starts_with(b"/*") {
        return Some(
            rest.windows(2)
                .skip(2)
                .position(|pair| pair == b"*/")
                .map_or(source.len(), |end| at + end + 4),
        );
    }
    if rest.starts_with(b"r#") || rest.starts_with(b"r\"") {
        let hashes = rest[1..].iter().take_while(|&&c| c == b'#').count();
        if rest.get(1 + hashes) == Some(&b'"') {
            let close: Vec<u8> = std::iter::once(b'"')
                .chain(std::iter::repeat_n(b'#', hashes))
                .collect();
            let body = at + 2 + hashes;
            return Some(
                source[body..]
                    .windows(close.len())
                    .position(|window| window == close.as_slice())
                    .map_or(source.len(), |end| body + end + close.len()),
            );
        }
    }
    if rest.starts_with(b"\"") {
        let mut index = at + 1;
        while index < source.len() {
            match source[index] {
                b'\\' => index += 2,
                b'"' => return Some(index + 1),
                _ => index += 1,
            }
        }
        return Some(source.len());
    }
    if rest.starts_with(b"'") {
        // A character literal (`'{'`, `'\''`), not a lifetime (`'a`).
        if rest.get(1) == Some(&b'\\') {
            return rest[2..]
                .iter()
                .position(|&c| c == b'\'')
                .map(|end| at + 3 + end);
        }
        let width = std::str::from_utf8(&rest[1..rest.len().min(5)])
            .ok()
            .or_else(|| std::str::from_utf8(&rest[1..rest.len().min(4)]).ok())
            .or_else(|| std::str::from_utf8(&rest[1..rest.len().min(3)]).ok())
            .or_else(|| std::str::from_utf8(&rest[1..rest.len().min(2)]).ok())
            .and_then(|text| text.chars().next())
            .map_or(1, char::len_utf8);
        if rest.get(1 + width) == Some(&b'\'') {
            return Some(at + 2 + width);
        }
    }
    None
}

/// The end of the block whose `{` is at `open`: just past its `}`.
fn block_end(source: &[u8], open: usize) -> usize {
    let mut depth = 0_usize;
    let mut index = open;
    while index < source.len() {
        if let Some(end) = skip_literal(source, index) {
            index = end;
            continue;
        }
        match source[index] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return index + 1;
                }
            }
            _ => {}
        }
        index += 1;
    }
    source.len()
}

/// The source compiled into a running application: `source` without the bodies of its inline
/// test modules (`#[cfg(test)] mod name { … }`, cut whole, whatever follows them is kept), and
/// the names of the test modules it only declares (`#[cfg(test)] mod name;`), whose files are
/// test code (twenty-ninth review V5: the first such declaration cut the rest of the file).
fn without_tests(source: &str) -> (String, Vec<String>) {
    const MARK: &str = "#[cfg(test)]";
    let bytes = source.as_bytes();
    let mut kept = String::new();
    let mut declared = Vec::new();
    let mut at = 0;
    while let Some(found) = source[at..].find(MARK) {
        let start = at + found;
        let after = start + MARK.len();
        let rest = source[after..].trim_start();
        let item = source.len() - rest.len();
        let module = rest
            .strip_prefix("pub(crate) mod ")
            .or_else(|| rest.strip_prefix("pub(super) mod "))
            .or_else(|| rest.strip_prefix("pub mod "))
            .or_else(|| rest.strip_prefix("mod "));
        let Some(module) = module else {
            kept.push_str(&source[at..after]);
            at = after;
            continue;
        };
        let name: String = module
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let tail = module[name.len()..].trim_start();
        kept.push_str(&source[at..start]);
        if tail.starts_with(';') {
            declared.push(name);
            at = source.len() - tail.len() + 1;
        } else if tail.starts_with('{') {
            let open = source.len() - tail.len();
            at = block_end(bytes, open);
        } else {
            kept.push_str(&source[start..item]);
            at = item;
        }
    }
    kept.push_str(&source[at..]);
    (kept, declared)
}

/// Just past the bracket closing the one at `open` (any of `()`, `[]`, `{}`).
fn group_end(source: &[u8], open: usize) -> usize {
    let mut depth = 0_usize;
    let mut index = open;
    while index < source.len() {
        if let Some(end) = skip_literal(source, index) {
            index = end;
            continue;
        }
        match source[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index + 1;
                }
            }
            _ => {}
        }
        index += 1;
    }
    source.len()
}

/// The first argument of the call whose `(` ends at `open`, as written (whitespace collapsed).
fn first_argument(source: &str, open: usize) -> String {
    arguments(source, open)
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// The names a `CacheBin` is held under in `source`: fields, parameters and bindings typed
/// `CacheBin`, and methods returning one.
fn bin_names(source: &str) -> BTreeSet<String> {
    holder_names(source, "CacheBin")
}

/// `rest` past a turbofish (`::<T>`) it starts with, if any.
fn turbofish(rest: &str) -> &str {
    rest.strip_prefix("::<").map_or(rest, |turbo| {
        let mut depth = 1_i32;
        turbo
            .char_indices()
            .find(|(_, c)| {
                match c {
                    '<' => depth += 1,
                    '>' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .map_or(turbo, |(index, _)| &turbo[index + 1..])
    })
}

/// The cache call named `call`, as a static name.
fn cache_call(call: &str) -> &'static str {
    match call {
        "get_or_compute_json" => "get_or_compute_json",
        "get_or_compute" => "get_or_compute",
        "get_or_render" => "get_or_render",
        "get_json" => "get_json",
        "get_rendered" => "get_rendered",
        _ => "get",
    }
}

/// The arguments of the call whose `(` ends at `open`, each as written (whitespace collapsed;
/// commas inside literals and nested brackets do not separate).
fn arguments(source: &str, open: usize) -> Vec<String> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0_usize;
    let mut start = open;
    let mut index = open;
    let collapse = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    while index < bytes.len() {
        if let Some(end) = skip_literal(bytes, index) {
            index = end;
            continue;
        }
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => {
                let last = collapse(&source[start..index]);
                if !last.is_empty() {
                    out.push(last);
                }
                return out;
            }
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                out.push(collapse(&source[start..index]));
                start = index + 1;
            }
            _ => {}
        }
        index += 1;
    }
    out
}

/// Each place `needle` occurs in `source` outside literals and comments.
fn code_positions(source: &str, needle: &str) -> Vec<usize> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(end) = skip_literal(bytes, index) {
            index = end;
            continue;
        }
        if bytes[index..].starts_with(needle.as_bytes()) {
            out.push(index);
        }
        index += 1;
    }
    out
}

/// The identifier ending at `end` in `source`.
fn ident_before(source: &str, end: usize) -> &str {
    let start = source[..end]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .last()
        .map_or(end, |(index, _)| index);
    &source[start..end]
}

/// The identifier starting at `start` in `source`.
fn ident_after(source: &str, start: usize) -> &str {
    let end = source[start..]
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
        .map_or(source.len(), |(index, _)| start + index);
    &source[start..end]
}

/// The identifiers of `text`.
fn idents(text: &str) -> BTreeSet<&str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .collect()
}

/// The names a value of type `ty` is held under in `source`: fields, parameters and bindings
/// typed `ty` (or a path ending in it, behind `&`, `&mut` or `Arc<…>`), and methods returning
/// one.
fn holder_names(source: &str, ty: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for index in code_positions(source, ty) {
        let end = index + ty.len();
        if !ident_before(source, index).is_empty()
            || source[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        // Back over the type's path and wrappers: `&mut crate::pages::`, `Arc<`.
        let mut before = &source[..index];
        loop {
            let trimmed = before.trim_end();
            if let Some(rest) = trimmed.strip_suffix("::") {
                before = &rest[..rest.len() - ident_before(rest, rest.len()).len()];
            } else if let Some(rest) = trimmed.strip_suffix('&') {
                before = rest;
            } else if let Some(rest) = trimmed.strip_suffix("mut") {
                before = rest;
            } else if let Some(rest) = trimmed.strip_suffix("Arc<") {
                before = rest;
            } else {
                before = trimmed;
                break;
            }
        }
        if let Some(typed) = before.strip_suffix(':') {
            let name = ident_before(typed.trim_end(), typed.trim_end().len());
            if !name.is_empty() {
                names.insert(name.to_owned());
            }
        } else if let Some(returned) = before.strip_suffix("->") {
            // `fn name(&self) -> &Type`.
            let signature = returned.trim_end().trim_end_matches(')');
            if let Some(open) = signature.rfind('(') {
                let name = ident_before(signature, signature[..open].trim_end().len());
                if !name.is_empty() {
                    names.insert(name.to_owned());
                }
            }
        }
    }
    names
}

/// One function of the running source: where it is, its name, its parameters (after `self`),
/// whether it takes `self`, the type of the `impl` around it, and its body.
#[derive(Debug, Clone)]
struct Function {
    name: String,
    params: Vec<String>,
    receiver: bool,
    owner: Option<String>,
    body: std::ops::Range<usize>,
}

/// The `impl` blocks of `source`: each one's span and the type it is for.
fn impl_blocks(source: &str) -> Vec<(std::ops::Range<usize>, String)> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    for at in code_positions(source, "impl") {
        // An item: nothing before it on its line (not `-> impl Trait`, `x: impl Trait`).
        let line = source[..at].rsplit('\n').next().unwrap_or("");
        let next = bytes.get(at + 4).copied();
        if !line.trim().is_empty() || !matches!(next, Some(b' ' | b'<')) {
            continue;
        }
        let Some(open) = source[at..].find('{').map(|open| at + open) else {
            continue;
        };
        let header = source[at + 4..open].split(" where ").next().unwrap_or("");
        let header = header.rsplit(" for ").next().unwrap_or(header).trim();
        // Past the `impl`'s own generics, the type's last path segment.
        let header = if header.starts_with('<') {
            let mut depth = 0_i32;
            let close = header
                .char_indices()
                .find(|(_, c)| {
                    match c {
                        '<' => depth += 1,
                        '>' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                })
                .map_or(header.len(), |(index, _)| index + 1);
            header[close..].trim()
        } else {
            header
        };
        let path = header.split(['<', ' ']).next().unwrap_or("");
        let ty = path.rsplit("::").next().unwrap_or(path);
        if !ty.is_empty() {
            out.push((open..block_end(bytes, open), ty.to_owned()));
        }
    }
    out
}

/// Every function with a body in `source`.
fn functions(source: &str) -> Vec<Function> {
    let bytes = source.as_bytes();
    let impls = impl_blocks(source);
    let mut out = Vec::new();
    for at in code_positions(source, "fn ") {
        if at > 0 && !ident_before(source, at).is_empty() {
            continue;
        }
        let name = ident_after(source, at + 3).to_owned();
        if name.is_empty() {
            continue;
        }
        // Past the generics, to the parameters.
        let mut index = at + 3 + name.len();
        let mut depth = 0_i32;
        while index < bytes.len() {
            match bytes[index] {
                b'<' => depth += 1,
                b'>' => depth -= 1,
                b'(' if depth == 0 => break,
                _ => {}
            }
            index += 1;
        }
        let params = arguments(source, index + 1);
        let receiver = params
            .first()
            .is_some_and(|first| first.ends_with("self") && !first.contains(':'));
        let params: Vec<String> = params
            .iter()
            .skip(usize::from(receiver))
            .map(|param| {
                let name = param.split(':').next().unwrap_or("").trim();
                name.trim_start_matches('&')
                    .trim_start_matches("mut ")
                    .trim()
                    .to_owned()
            })
            .collect();
        // The body: the first `{` before any `;` after the parameters.
        let close = group_end(bytes, index);
        let rest = &source[close..];
        let (Some(open), semi) = (rest.find('{'), rest.find(';')) else {
            continue;
        };
        if semi.is_some_and(|semi| semi < open) {
            continue;
        }
        let open = close + open;
        let owner = impls
            .iter()
            .filter(|(span, _)| span.contains(&at))
            .min_by_key(|(span, _)| span.len())
            .map(|(_, ty)| ty.clone());
        out.push(Function {
            name,
            params,
            receiver,
            owner,
            body: open..block_end(bytes, open),
        });
    }
    out
}

/// A function of the running source that reaches the cache with a key its caller chooses (a
/// cache call's key is made from one of its parameters, directly or through a local bound from
/// one), or a macro holding a cache call: every call of it is a cache call (thirtieth review
/// W3). `keys`: the parameters the key is made from, by position (after `self`); a macro's is
/// its first argument.
#[derive(Debug, Clone)]
struct Wrapper {
    file: String,
    name: String,
    receiver: bool,
    owner: Option<String>,
    keys: Vec<usize>,
    is_macro: bool,
}

/// Whether a `use` declaration of `source` names `name`.
fn imports(source: &str, name: &str) -> bool {
    code_positions(source, "use ").into_iter().any(|at| {
        (at == 0 || ident_before(source, at).is_empty())
            && source[at..]
                .find(';')
                .is_some_and(|end| idents(&source[at..at + end]).contains(name))
    })
}

/// The wrappers of `source` (in `file`), `fields` the bin names of every file.
fn wrappers(file: &str, source: &str, fields: &BTreeSet<String>) -> Vec<Wrapper> {
    let locals = bin_names(source);
    let mut out = Vec::new();
    for function in functions(source) {
        let body = &source[function.body.clone()];
        // Each binding, with the parameters it is made from.
        let mut made: BTreeMap<String, BTreeSet<usize>> = function
            .params
            .iter()
            .enumerate()
            .map(|(index, name)| (name.clone(), BTreeSet::from([index])))
            .collect();
        let lets = code_positions(body, "let ");
        for _ in 0..3 {
            for &at in &lets {
                let Some(equals) = body[at..].find('=').map(|equals| at + equals) else {
                    continue;
                };
                let Some(end) = body[equals..].find(';').map(|end| equals + end) else {
                    continue;
                };
                let from: BTreeSet<usize> = idents(&body[equals + 1..end])
                    .into_iter()
                    .filter_map(|word| made.get(word))
                    .flatten()
                    .copied()
                    .collect();
                if from.is_empty() {
                    continue;
                }
                for bound in idents(&body[at + 4..equals]) {
                    if bound != "mut" {
                        made.entry(bound.to_owned()).or_default().extend(&from);
                    }
                }
            }
        }
        let keys: BTreeSet<usize> = cache_uses(body, fields, &locals)
            .into_iter()
            .filter(|(call, _)| *call != "bin" && *call != "confined_bin")
            .flat_map(|(_, key)| {
                idents(&key)
                    .into_iter()
                    .filter_map(|word| made.get(word).cloned())
                    .flatten()
                    .collect::<Vec<_>>()
            })
            .collect();
        if !keys.is_empty() {
            out.push(Wrapper {
                file: file.to_owned(),
                name: function.name.clone(),
                receiver: function.receiver,
                owner: function.owner.clone(),
                keys: keys.into_iter().collect(),
                is_macro: false,
            });
        }
    }
    for at in code_positions(source, "macro_rules!") {
        let name_start = at + "macro_rules!".len();
        let name_start =
            name_start + (source[name_start..].len() - source[name_start..].trim_start().len());
        let name = ident_after(source, name_start).to_owned();
        let Some(open) = source[name_start..].find('{').map(|open| name_start + open) else {
            continue;
        };
        let body = &source[open..block_end(source.as_bytes(), open)];
        if cache_uses(body, fields, &locals)
            .iter()
            .any(|(call, _)| *call != "bin" && *call != "confined_bin")
        {
            out.push(Wrapper {
                file: file.to_owned(),
                name,
                receiver: false,
                owner: None,
                keys: vec![0],
                is_macro: true,
            });
        }
    }
    out
}

/// Every call of `wrapper` in `source`: the arguments its key is made from, as written. A
/// method's calls are those through `self` inside an `impl` of its type, through a name its
/// type is held under (`holders`), or fully qualified (`Type::name(&value, …)`); a free
/// function's, its bare or path calls; a macro's, its invocations.
fn wrapper_calls(
    file: &str,
    source: &str,
    wrapper: &Wrapper,
    holders: &BTreeSet<String>,
) -> Vec<String> {
    let impls = impl_blocks(source);
    let owner_at = |at: usize| {
        impls
            .iter()
            .filter(|(span, _)| span.contains(&at))
            .min_by_key(|(span, _)| span.len())
            .map(|(_, ty)| ty.as_str())
    };
    let needle = if wrapper.is_macro {
        format!("{}!", wrapper.name)
    } else {
        wrapper.name.clone()
    };
    let mut out = Vec::new();
    for at in code_positions(source, &needle) {
        let end = at + needle.len();
        if !ident_before(source, at).is_empty()
            || !wrapper.is_macro
                && source[end..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '!')
            || source[..at].trim_end().ends_with("fn")
            || source[..at].trim_end().ends_with("macro_rules!")
        {
            continue;
        }
        let rest = turbofish(&source[end..]);
        let opened = if wrapper.is_macro {
            rest.trim_start().strip_prefix(['(', '[', '{'])
        } else {
            rest.strip_prefix('(')
        };
        let Some(stripped) = opened else {
            continue;
        };
        let args = arguments(source, source.len() - stripped.len());
        let before = source[..at].trim_end();
        let shift = if wrapper.is_macro {
            Some(0)
        } else if let Some(receiver) = before.strip_suffix('.') {
            let receiver = receiver.trim_end();
            let receiver = receiver.strip_suffix("()").unwrap_or(receiver);
            let name = ident_before(receiver, receiver.len());
            let through_self = name == "self" && owner_at(at) == wrapper.owner.as_deref();
            (wrapper.receiver && (through_self || holders.contains(name))).then_some(0)
        } else if let Some(path) = before.strip_suffix("::") {
            let segment = ident_before(path, path.len());
            if wrapper.receiver {
                let own = Some(segment) == wrapper.owner.as_deref()
                    || segment == "Self" && owner_at(at) == wrapper.owner.as_deref();
                own.then_some(1)
            } else {
                // Through a module (`listings::feed(…)`, `crate::paths::resolved_menus(…)`
                // re-exported): a lower-case segment, never a type's.
                segment
                    .starts_with(|c: char| c.is_ascii_lowercase())
                    .then_some(0)
            }
        } else {
            // A bare call: in its own file, or where it is imported.
            (!wrapper.receiver && (file == wrapper.file || imports(source, &wrapper.name)))
                .then_some(0)
        };
        if let Some(shift) = shift {
            let keys: Vec<&str> = wrapper
                .keys
                .iter()
                .filter_map(|key| args.get(key + shift).map(String::as_str))
                .collect();
            out.push(format!("{needle}({})", keys.join(", ")));
        }
    }
    out
}

/// Every cache use in `source`: `(call, argument)` for the computing calls
/// (`get_or_compute`, `get_or_compute_json`, `get_or_render`) and the plain reads (`get_json`,
/// `get_rendered`, and `get` on a bin: a field or method of one of `fields` — `x.bin.get(`,
/// `x.bin().get(` — or a binding of one of `locals`, this file's — `bin.get(`), each counted;
/// and every bin made (`bin(…)`, `confined_bin(…)`, whatever the argument).
fn cache_uses(
    source: &str,
    fields: &BTreeSet<String>,
    locals: &BTreeSet<String>,
) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    for call in [
        "get_or_compute_json",
        "get_or_compute",
        "get_or_render",
        "get_json",
        "get_rendered",
        "get",
    ] {
        let needle = format!(".{call}");
        let mut at = 0;
        while let Some(index) = source[at..].find(&needle) {
            let start = at + index;
            let after = start + needle.len();
            at = after;
            // Not a longer name (`get_or_compute` inside `get_or_compute_json`).
            let rest = turbofish(&source[after..]);
            let Some(stripped) = rest.strip_prefix('(') else {
                continue;
            };
            if call == "get" {
                // Only a read of a bin: `bin.get(`, `.bin().get(`.
                let receiver = source[..start].trim_end();
                let receiver = receiver.strip_suffix("()").unwrap_or(receiver);
                let name: String = receiver
                    .chars()
                    .rev()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                let dotted = receiver[..receiver.len() - name.len()].ends_with('.');
                if !(if dotted { fields } else { locals }).contains(&name) {
                    continue;
                }
            }
            let open = source.len() - stripped.len();
            found.push((cache_call(call), first_argument(source, open)));
        }
        // Fully qualified (thirtieth review W3): `CacheBin::get_or_compute_json(&bin, key, f)`,
        // the key second.
        let qualified = format!("CacheBin::{call}");
        let mut at = 0;
        while let Some(index) = source[at..].find(&qualified) {
            let after = at + index + qualified.len();
            at = after;
            let rest = turbofish(&source[after..]);
            if let Some(stripped) = rest.strip_prefix('(')
                && let Some(key) = arguments(source, source.len() - stripped.len()).get(1)
            {
                found.push((cache_call(call), key.clone()));
            }
        }
    }
    for (call, needle) in [("confined_bin", "confined_bin("), ("bin", "bin(")] {
        let mut at = 0;
        while let Some(index) = source[at..].find(needle) {
            let start = at + index;
            at = start + needle.len();
            let before = source[..start].chars().next_back();
            // Not a longer name, and not a method's definition (`fn bin(&self)`).
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_')
                || source[..start].trim_end().ends_with("fn")
            {
                continue;
            }
            let argument = first_argument(source, at);
            if !argument.is_empty() {
                found.push((call, argument));
            }
        }
    }
    found
}

/// Each running source file of the workspace (path relative to the workspace, less the kernel's
/// `src/`) without its tests, but the cache crate's own (it defines the API).
fn running_sources() -> Vec<(String, String)> {
    let root = workspace();
    let mut files = Vec::new();
    rust_files(&root.join("crates"), 0, &mut files);
    assert!(files.len() > 50, "the scan must see the workspace");
    let mut sources: Vec<(PathBuf, String, Vec<String>)> = files
        .iter()
        .map(|path| {
            let (kept, declared) = without_tests(&std::fs::read_to_string(path).expect("readable"));
            (path.clone(), kept, declared)
        })
        .collect();
    // The files of declared test modules are test code.
    let test_files: BTreeSet<PathBuf> = sources
        .iter()
        .flat_map(|(path, _, declared)| {
            let file = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            let dir = match file.as_deref() {
                Some("mod.rs" | "lib.rs" | "main.rs") => path.parent().map(Path::to_path_buf),
                _ => path.with_extension("").into(),
            };
            declared.iter().filter_map(move |module| {
                let dir = dir.clone()?;
                Some([
                    dir.join(format!("{module}.rs")),
                    dir.join(module).join("mod.rs"),
                ])
            })
        })
        .flatten()
        .collect();
    sources.retain(|(path, _, _)| !test_files.contains(path));
    sources
        .into_iter()
        .filter_map(|(path, kept, _)| {
            let name = path
                .strip_prefix(&root)
                .expect("inside")
                .to_string_lossy()
                .replace('\\', "/");
            (!name.starts_with("crates/corlith-cache/"))
                .then(|| (name.strip_prefix(KERNEL).unwrap_or(&name).to_owned(), kept))
        })
        .collect()
}

/// Every call of every wrapper ([`wrappers`]) in `sources`, by file: `name(keys)`.
fn wrapper_uses(sources: &[(String, String)], fields: &BTreeSet<String>) -> Vec<(String, String)> {
    let found: Vec<Wrapper> = sources
        .iter()
        .flat_map(|(file, source)| wrappers(file, source, fields))
        .collect();
    let mut out = Vec::new();
    for wrapper in &found {
        let holders: BTreeSet<String> = wrapper
            .owner
            .iter()
            .flat_map(|owner| {
                sources
                    .iter()
                    .flat_map(|(_, source)| holder_names(source, owner))
                    .collect::<Vec<_>>()
            })
            .collect();
        for (file, source) in sources {
            for call in wrapper_calls(file, source, wrapper, &holders) {
                out.push((file.clone(), call));
            }
        }
    }
    out
}

/// Every cache call and bin of the workspace's running code is covered by a surface of the
/// harness — each call counted, per file and key — and every surface names calls that exist; a
/// cache added, moved or removed fails here until the tables follow.
#[test]
fn every_cache_call_and_bin_is_a_surface_of_the_harness() {
    let sources = running_sources();
    let fields: BTreeSet<String> = sources
        .iter()
        .flat_map(|(_, source)| bin_names(source))
        .collect();
    let mut calls: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut bins: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (file, source) in &sources {
        for (call, argument) in cache_uses(source, &fields, &bin_names(source)) {
            let entry = if call == "bin" || call == "confined_bin" {
                bins.entry((file.clone(), argument))
            } else {
                calls.entry((file.clone(), argument))
            };
            *entry.or_default() += 1;
        }
    }
    // Each call of a function or macro that reaches the cache with a key its caller chooses
    // is a cache call too (thirtieth review W3).
    for (file, call) in wrapper_uses(&sources, &fields) {
        *calls.entry((file, call)).or_default() += 1;
    }
    let mut covered: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (file, key) in SURFACES
        .iter()
        .flat_map(|surface| surface.calls.iter())
        .chain([&PAGE_CALL])
    {
        *covered
            .entry(((*file).to_owned(), (*key).to_owned()))
            .or_default() += 1;
    }
    let differing = |from: &BTreeMap<(String, String), usize>,
                     to: &BTreeMap<(String, String), usize>| {
        from.iter()
            .filter(|(call, count)| to.get(*call) != Some(*count))
            .map(|((file, call), count)| format!("  ({file:?}, {call:?}) × {count}"))
            .collect::<Vec<_>>()
    };
    let (uncovered, gone) = (differing(&calls, &covered), differing(&covered, &calls));
    assert!(
        uncovered.is_empty() && gone.is_empty(),
        "the cache calls of the source and those the surfaces cover differ: add each new call, \
         with its inputs, to SURFACES\nin the source, not covered:\n{}\ncovered, not in the \
         source:\n{}",
        uncovered.join("\n"),
        gone.join("\n")
    );
    let named: BTreeMap<(String, String), usize> = BINS
        .iter()
        .map(|(file, argument)| (((*file).to_owned(), (*argument).to_owned()), 1))
        .collect();
    assert_eq!(
        bins, named,
        "the bins the source makes (left) and BINS (right) differ"
    );
}

/// Every surface has its tests, every page kind its surfaces in the site language and in
/// French, and every surface's cache is a bin the source makes.
#[test]
fn every_surface_has_its_test() {
    let names: BTreeSet<&str> = SURFACES.iter().map(|surface| surface.name).collect();
    assert_eq!(names.len(), SURFACES.len(), "a surface is listed twice");
    let tested: BTreeSet<&str> = TESTED.iter().copied().collect();
    assert_eq!(
        names, tested,
        "surfaces without a test, or tests without a surface"
    );
    for surface in SURFACES {
        assert!(!surface.inputs.is_empty(), "{} has no input", surface.name);
        let (bin, _) = surface.cached.bin_and_prefix();
        assert!(
            BIN_NAMES.contains(&bin),
            "{}: {bin} is no bin",
            surface.name
        );
        // A surface naming no call reads a page, reads the cache call another surface names
        // (the same bin and key) through other inputs, or is the evicted addresses' (read
        // through the path lookups' call, keyed apart).
        let shared = SURFACES.iter().any(|other| {
            !other.calls.is_empty()
                && other.cached.bin_and_prefix() == surface.cached.bin_and_prefix()
        });
        assert!(
            !surface.calls.is_empty()
                || surface.cached.page().is_some()
                || shared
                || surface.name == "evicted addresses",
            "{} covers no cache call",
            surface.name
        );
    }
    for page in CachedPage::ALL {
        for (surface, french) in [
            (page_surface(*page), false),
            (french_page_surface(*page), true),
        ] {
            let found = SURFACES
                .iter()
                .find(|candidate| candidate.name == surface)
                .unwrap_or_else(|| panic!("{page:?} has no surface {surface}"));
            let expected = if french {
                matches!(found.cached, Cached::PageIn(kind, "fr") if kind == *page)
            } else {
                matches!(found.cached, Cached::Page(kind) if kind == *page)
            };
            assert!(expected, "{surface} is not read as a {page:?} page");
        }
    }
}

/// The scanner sees each shape of call and bin the source uses, cuts only the bodies of inline
/// test modules, and counts a call written twice twice.
#[test]
fn the_cache_scanner_sees_every_call_shape() {
    let source = r#"
        #[cfg(test)]
        mod step_up_coverage;
        fn a() {
            bin.get_or_compute_json("site", || async {});
            bin.get_or_compute_json::<u64, _, _>(&format!("x:{a}", b), || c);
            self.bin().get_or_compute(&key, || d);
            pages.get_or_render(&base, request, || e);
            let bin = |name: &str| Identifier::new(name).map(|name| cache.bin(name));
            bin(PAGES_BIN)?;
            wiring.cache.bin(Identifier::new(BIN)?);
            cache.confined_bin(plugin_name, limits)?;
            pub(crate) fn bin(&self) -> &CacheBin { &self.bin }
            self.get_or_compute_jsonish(1);
        }
        #[cfg(test)]
        mod tests { fn b() { let s = "}"; let c = '}'; bin.get_or_compute_json(PROBE, || f); } }
        #[cfg(test)]
        pub(super) mod probes { fn p() { bin.get_or_compute_json(PROBE, || f); } }
        fn after_the_tests(kernel: &CacheBin) {
            kernel.get_json::<Value>("k");
            kernel.get(&key);
            map.get(&key);
            pages.get_rendered(&base, &values);
            bin.get_or_compute_json("site", || async {});
        }
    "#;
    let (kept, declared) = without_tests(source);
    assert_eq!(declared, ["step_up_coverage"]);
    assert!(
        kept.contains("fn after_the_tests"),
        "V5: the source after a test module was cut"
    );
    assert!(
        !kept.contains("PROBE"),
        "an inline test module's body was kept"
    );
    let bins = bin_names(&kept);
    assert!(bins.contains("kernel"), "{bins:?}");
    let found = cache_uses(&kept, &bins, &bins);
    // A binding of another file's name is not a bin.
    let elsewhere = cache_uses("fn c() { kernel.get(&key); }", &bins, &BTreeSet::new());
    assert!(elsewhere.is_empty(), "{elsewhere:?}");
    let count = |call: &str, argument: &str| {
        found
            .iter()
            .filter(|(c, a)| *c == call && a == argument)
            .count()
    };
    assert_eq!(count("get_or_compute_json", "\"site\""), 2, "{found:?}");
    assert_eq!(count("get_or_compute_json", "&format!(\"x:{a}\", b)"), 1);
    assert_eq!(count("get_or_compute", "&key"), 1);
    assert_eq!(count("get_or_render", "&base"), 1);
    assert_eq!(count("get_json", "\"k\""), 1);
    assert_eq!(count("get", "&key"), 1, "only the bin's `get`: {found:?}");
    assert_eq!(count("get_rendered", "&base"), 1);
    assert_eq!(count("bin", "name"), 1);
    assert_eq!(count("bin", "PAGES_BIN"), 1);
    assert_eq!(count("bin", "Identifier::new(BIN)?"), 1);
    assert_eq!(count("confined_bin", "plugin_name"), 1);
    assert!(
        !found.iter().any(|(_, a)| a == "1" || a == "PROBE"),
        "{found:?}"
    );
}

/// Thirtieth review W3: the scanner sees each shape of a cache call made through something
/// else — a caller of a method or free function whose cache key its caller chooses (through
/// `self`, through a field of its type, fully qualified, through a module path, bare), a
/// macro's invocation, and a fully qualified cache call — and not a method of the same name on
/// another type, nor a wrapper whose key is fixed.
#[test]
fn the_scanner_sees_wrapper_callers_qualified_calls_and_macros() {
    let source = r#"
        impl Lookups {
            async fn found(&self, key: &str, read: F) -> Result<T> {
                let full = format!("s1:{key}");
                self.bin.get_or_compute_json(&full, || read()).await
            }
            async fn fixed(&self) -> Result<T> {
                self.bin.get_or_compute_json("fixed", f).await
            }
            async fn alias(&self, path: &str) {
                self.found(&format!("alias:{path}"), r).await
            }
        }
        async fn cached_sitemap(ctx: &AppContext, name: &str) -> Result<T> {
            ctx.bin.get_or_compute_json(&format!("sitemap:{name}"), f).await
        }
        macro_rules! cached {
            ($key:expr) => { kernel.get_or_compute_json($key, f) };
        }
        struct Holder { lookups: crate::paths::Lookups }
        fn callers(holder: &Holder, other: &Other) {
            holder.lookups.found("by-field", r);
            Lookups::found(&holder.lookups, "qualified", r);
            other.found("not-a-lookup", r);
            crate::paths::cached_sitemap(ctx, "via-module");
            cached_sitemap(ctx, "bare");
            cached!("by-macro");
            CacheBin::get_or_compute_json(&kernel, "fully-qualified", f);
            holder.lookups.fixed();
        }
    "#;
    let fields = bin_names(source);
    let found = wrappers("paths.rs", source, &fields);
    let names: Vec<&str> = found.iter().map(|wrapper| wrapper.name.as_str()).collect();
    assert_eq!(names, ["found", "cached_sitemap", "cached"], "{found:?}");
    let sources = vec![("paths.rs".to_owned(), source.to_owned())];
    let mut calls: Vec<String> = wrapper_uses(&sources, &fields)
        .into_iter()
        .map(|(_, call)| call)
        .collect();
    calls.sort();
    assert_eq!(
        calls,
        [
            "cached!(\"by-macro\")",
            "cached_sitemap(\"bare\")",
            "cached_sitemap(\"via-module\")",
            "found(\"by-field\")",
            "found(\"qualified\")",
            "found(&format!(\"alias:{path}\"))",
        ]
    );
    let direct = cache_uses(source, &fields, &fields);
    assert!(
        direct.contains(&("get_or_compute_json", "\"fully-qualified\"".to_owned())),
        "{direct:?}"
    );
}

/// Thirty-first review X7: the tripwire's blind spots, each a known miss. Every shape here makes
/// a cache use the scan does not count; if the scan learns one, this test fails, and the
/// shape moves to the test above (and out of the records' list of what is not seen).
#[test]
fn the_scanners_known_blind_spots_are_misses() {
    let source = r#"
        impl Lookups {
            async fn found(&self, key: &str, read: F) -> Result<T> {
                self.bin.get_or_compute_json(&format!("s1:{key}"), || read()).await
            }
            // 1. A caller of a caller: `alias` is a wrapper, `outer` calls it.
            async fn alias(&self, path: &str) {
                self.found(&format!("alias:{path}"), r).await
            }
            async fn outer(&self, path: &str) {
                self.alias(path).await
            }
        }
        // 2. A key bound outside `let`: a loop variable. `many` is not a wrapper.
        async fn many(ids: &[Uuid]) {
            for id in ids {
                kernel.get_or_compute_json(&format!("many:{id}"), f).await;
            }
        }
        struct Holder { lookups: crate::paths::Lookups }
        fn callers(holder: &Holder, items: &[Lookups]) {
            holder.lookups.outer("caller-of-caller");
            many(&ids_of_callers);
            // 3. A method through an inferred binding, an angle-bracketed path, a closure.
            let inferred = &holder.lookups;
            inferred.found("inferred", r);
            <Lookups>::found(&holder.lookups, "angle", r);
            items.iter().map(|each| each.found("closure", r));
            // 4. A plain read on an inferred local bin.
            let local = cache.bin(name);
            local.get("local-get");
            // 5. Generated code.
            include!("generated.rs");
        }
    "#;
    let fields = bin_names(source);
    let sources = vec![("paths.rs".to_owned(), source.to_owned())];
    let calls: Vec<String> = wrapper_uses(&sources, &fields)
        .into_iter()
        .map(|(_, call)| call)
        .collect();
    for missed in [
        "caller-of-caller",
        "ids_of_callers",
        "inferred",
        "angle",
        "closure",
    ] {
        assert!(
            !calls.iter().any(|call| call.contains(missed)),
            "the scan now sees `{missed}`: move it to the shapes it sees, and out of the \
             records' list of blind spots ({calls:?})"
        );
    }
    let names: Vec<String> = wrappers("paths.rs", source, &fields)
        .into_iter()
        .map(|wrapper| wrapper.name)
        .collect();
    assert!(!names.contains(&"outer".to_owned()), "{names:?}");
    assert!(!names.contains(&"many".to_owned()), "{names:?}");
    let direct = cache_uses(source, &fields, &fields);
    assert!(
        !direct.iter().any(|(_, key)| key.contains("local-get")),
        "the scan now sees a read on an inferred local bin: {direct:?}"
    );
    assert!(
        !direct.iter().any(|(_, key)| key.contains("generated")),
        "{direct:?}"
    );
    // The inner calls themselves are counted (what is missed is who calls them).
    assert!(
        direct
            .iter()
            .any(|(_, key)| key == "&format!(\"many:{id}\")"),
        "{direct:?}"
    );
}

/// The files the scan reads include those after a declared test module in the same directory,
/// and leave out the declared module's own file: the kernel's governance module is scanned
/// whole, its step-up coverage file is not.
#[test]
fn the_scan_reads_whole_files_and_leaves_out_declared_test_files() {
    let sources = running_sources();
    let governance = sources
        .iter()
        .find(|(file, _)| file == "governance/mod.rs")
        .expect("the governance module is scanned");
    assert!(
        governance.1.contains("pub async fn import_config"),
        "V5: the governance module is cut at its first declared test module"
    );
    assert!(
        !sources
            .iter()
            .any(|(file, _)| file == "governance/step_up_coverage.rs"),
        "a declared test module's file is scanned as running code"
    );
}
