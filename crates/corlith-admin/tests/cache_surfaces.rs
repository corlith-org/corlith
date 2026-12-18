//! The cache harness: every cached surface, each of its inputs, on two instances sharing one
//! database (ROADMAP Phase 2, "Cache with tag invalidation").
//!
//! * **The surfaces** ([`table::SURFACES`]): every value cached through the `corlith-cache` API
//!   — each names the cache calls it covers (the file and the key as written there) — and
//!   every kind of cached page ([`CachedPage`], matched exhaustively by [`page_surface`] and
//!   [`french_page_surface`]: a new kind does not build until it has surfaces).
//!   [`every_cache_call_and_bin_is_a_surface_of_the_harness`] scans the source of every crate
//!   (each file whole, less its inline test modules and the files of declared test modules),
//!   counts every cache call — the computing ones and the plain reads — per file and key, and
//!   every bin made, and fails when one is added, moved or removed without the tables
//!   following (twenty-ninth review V5).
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
//! * **Not here**, each with its reason: a file a page shows made private (no write path makes
//!   a file private) or deleted (a file in use cannot be deleted; the theme's logo, which is
//!   not counted as a use, is here); listing criteria relative to the time (`within_days`: the
//!   listing reads the database's clock, which no test can move); pages of signed-in visitors
//!   (never cached: [`a_signed_in_visitors_page_is_never_served_from_the_cache`]).

mod common;
#[path = "cache_surfaces/table.rs"]
mod table;

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{User, UserStatus};
use corlith_db::Db;
use corlith_entity::{Entity, RevisionMeta};
use corlith_http::testing::TestClient;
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
    display_documents_follow_their_inputs, display_documents_follow_their_inputs_at_the_default_interval => "display documents",
    configuration_translations_follow_their_inputs, configuration_translations_follow_their_inputs_at_the_default_interval => "configuration translations",
    interface_overrides_follow_their_inputs, interface_overrides_follow_their_inputs_at_the_default_interval => "interface overrides",
    language_settings_follow_their_inputs, language_settings_follow_their_inputs_at_the_default_interval => "language settings",
    listing_definitions_follow_their_inputs, listing_definitions_follow_their_inputs_at_the_default_interval => "listing definitions",
    listing_feeds_follow_their_inputs, listing_feeds_follow_their_inputs_at_the_default_interval => "listing feeds",
    card_settings_follow_their_inputs, card_settings_follow_their_inputs_at_the_default_interval => "card settings",
    search_settings_follow_their_inputs, search_settings_follow_their_inputs_at_the_default_interval => "search settings",
    stage_sets_follow_their_inputs, stage_sets_follow_their_inputs_at_the_default_interval => "stage sets",
    text_formats_follow_their_inputs, text_formats_follow_their_inputs_at_the_default_interval => "text formats",
    rendered_text_follows_its_inputs, rendered_text_follows_its_inputs_at_the_default_interval => "rendered text",
    theme_documents_follow_their_inputs, theme_documents_follow_their_inputs_at_the_default_interval => "theme documents",
    the_theme_pages_show_follows_its_inputs, the_theme_pages_show_follows_its_inputs_at_the_default_interval => "the theme pages show",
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
    the_home_page_follows_its_inputs, the_home_page_follows_its_inputs_at_the_default_interval => "home page",
    the_french_home_page_follows_its_inputs, the_french_home_page_follows_its_inputs_at_the_default_interval => "home page in French",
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
        let before = cached_read(&env, surface, &what).await;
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

/// The surface as the first instance serves it, read until a read is served from the
/// surface's own cache entry with nothing computed (twenty-ninth review V5: a surface that does
/// not go through its cache fails here). A read that renders nothing cacheable (a page not
/// shown) is served as it is.
async fn cached_read(env: &Env, surface: &Surface, what: &str) -> String {
    let (bin, prefix) = surface.cached.bin_and_prefix();
    env.one().pages.settle().await;
    let before = (surface.read)(env).await;
    let mut last = None;
    // Read again until the cache answers (a job of the setup that commits between two reads
    // invalidates, and the next read computes anew).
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
        last = Some((again, observed));
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("{what}: a read is never served from its cache ({bin}, {prefix}): {last:?}");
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
}

impl Env {
    async fn new(db: Db, sync: Sync) -> Self {
        let plugins = tempfile::tempdir().expect("dir");
        let (key, public) = generate_keypair();
        let build = |db: Db| {
            let dir = plugins.path().to_owned();
            let public = public.clone();
            async move {
                app_with(db, move |builder| {
                    builder
                        .plugins_dir(dir)
                        .jobs_workers(true)
                        .worker_config(|config| {
                            config.poll_interval = std::time::Duration::from_millis(50);
                        })
                        .settings(move |settings| {
                            settings.plugins.trusted_keys = vec![public];
                            settings.cache.sync_interval_ms = sync.millis();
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
            &Actor::operator(),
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
        corlith_kernel::language::save_settings(ctx, &Actor::operator(), languages)
            .await
            .expect("languages");
        paths::save_pattern(
            ctx,
            &Actor::operator(),
            "content",
            "article",
            "{title}",
            "",
            "",
        )
        .await
        .expect("pattern");
        corlith_kernel::terms::create_set(ctx, &Actor::operator(), name("topics"), "Topics", "")
            .await
            .expect("set");
        paths::save_pattern(
            ctx,
            &Actor::operator(),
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
        let redirect = paths::save_redirect(ctx, &Actor::operator(), None, "/old-notes", "/", 301)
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
        let mut response = visitor.inertia_get(path).await;
        let mut moved = String::new();
        if response.status.is_redirection() {
            let location = response.location().unwrap_or_default().to_owned();
            moved = format!("{} {location} ", response.status);
            response = visitor.inertia_get(&location).await;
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
            let response = visitor.inertia_get(path).await;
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

    /// A public image of the media library as the theme's logo.
    async fn with_logo(&self) {
        let ctx = self.one();
        let root = root_principal(ctx).await;
        let file = ctx
            .media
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
            .expect("uploaded");
        let harbour = name("harbour");
        let mut settings = ctx.themes.settings(&harbour).await.expect("settings");
        settings.logo = Some(file.id.to_string());
        corlith_kernel::themes::changes::save_settings(ctx, &Actor::operator(), &harbour, settings)
            .await
            .expect("saved");
    }

    /// Delete the theme's logo's file on the second instance.
    async fn delete_logo(&self) {
        let ctx = self.two();
        let root = root_principal(ctx).await;
        let logo = ctx
            .themes
            .settings(&name("harbour"))
            .await
            .expect("settings")
            .logo
            .expect("a logo");
        ctx.media
            .delete(
                ctx,
                &root,
                &Actor::principal(&root),
                Uuid::parse_str(&logo).expect("an id"),
            )
            .await
            .expect("deleted");
    }

    /// A subtype `brief` with a reference to another item, and the brief "Brief" referring to
    /// the article "Annex".
    async fn with_brief(&self) {
        self.brief
            .get_or_init(|| async {
                let ctx = self.one();
                ctx.entity_access
                    .create_subtype(
                        &Actor::operator(),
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

async fn site_name(ctx: &AppContext, name: String) {
    ctx.save_site(SiteConfig {
        name,
        front_page_subtype: String::new(),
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
    listings::save(ctx, &Actor::operator(), listing, create)
        .await
        .expect("listing");
}

async fn main_menu(ctx: &AppContext, item: Uuid, title: String) {
    paths::save_menu(
        ctx,
        &Actor::operator(),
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
        &Actor::operator(),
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
        &Actor::operator(),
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
        &Actor::operator(),
        "fr",
        "admin-audit-hidden",
        Some(format!("Caché {round}")),
    )
    .await
    .expect("overridden");
}

/// The card settings: chosen pages, `bylines`, the biography's `audience`.
async fn card_settings(ctx: &AppContext, bylines: bool, audience: Audience) {
    cards::save_settings(
        ctx,
        &Actor::operator(),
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
    corlith_kernel::stages::config::save(ctx, &Actor::operator(), set, create)
        .await
        .expect("stage set");
}

async fn search_page_size(ctx: &AppContext, size: u32) {
    let mut settings = corlith_kernel::search::settings(ctx)
        .await
        .expect("settings");
    settings.page_size = size;
    corlith_kernel::search::save_settings(ctx, &Actor::operator(), settings)
        .await
        .expect("saved");
}

/// The basic format without `elements`.
async fn narrow_basic(ctx: &AppContext, elements: &[&str]) {
    let mut format = corlith_text::TextFormat::basic().expect("built in");
    for element in elements {
        format.policy.elements.remove(*element);
    }
    corlith_kernel::text::save_format(ctx, &Actor::operator(), format)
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
    corlith_kernel::themes::changes::save_settings(ctx, &Actor::operator(), &harbour, settings)
        .await
        .expect("saved");
}

/// The built-in look instead of a theme.
async fn built_in_look(ctx: &AppContext) {
    corlith_kernel::themes::changes::use_theme(ctx, &Actor::operator(), None)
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
    corlith_kernel::themes::placements::save(ctx, &Actor::operator(), placements)
        .await
        .expect("placements");
}

/// Import `documents` (each replacing what is stored) with the rest of the configuration as
/// it is, through the gate, as the operator.
async fn import(ctx: &AppContext, documents: &[(&str, Value)]) {
    let mut all = corlith_kernel::config_transfer::export_documents(ctx, &Actor::operator())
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
    governance::import_config(ctx, &Actor::operator(), documents, false)
        .await
        .expect("imported");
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
            &Actor::operator(),
            [("anonymous".to_owned(), Vec::new())].into(),
            false,
            &[],
        )
        .await
        .expect("revoked through the gate");
    })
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
/// (the open item's "signed-in renders"): a change made on the other instance is shown at
/// once, and the cache's counters show no page served or stored for them.
#[corlith_db::test]
async fn a_signed_in_visitors_page_is_never_served_from_the_cache(db: Db) {
    let env = Env::new(db, Sync::Default).await;
    let mut root = login(&env.one, "root").await;
    let path = "/notes";
    let before = env.one().pages.stats();
    for _ in 0..2 {
        let (shown, observed) = corlith_cache::observe::observe(root.inertia_get(path)).await;
        assert_eq!(shown.status, StatusCode::OK);
        assert!(
            !observed.hit("pages", "") && !observed.computed.iter().any(|(bin, _)| bin == "pages"),
            "a signed-in page touched the page cache: {observed:?}"
        );
    }
    retitle(&env, 1).await;
    // The retitled item's address follows its title (once its alias is made again).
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
    assert!(after.bypassed > before.bypassed);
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

/// The first argument of the call whose `(` ends at `open`, as written (whitespace collapsed).
fn first_argument(source: &str, open: usize) -> String {
    let mut depth = 0_usize;
    let mut end = source.len();
    for (index, c) in source[open..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => {
                end = open + index;
                break;
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                end = open + index;
                break;
            }
            _ => {}
        }
    }
    source[open..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The names a `CacheBin` is held under in `source`: fields, parameters and bindings typed
/// `CacheBin`, and methods returning one.
fn bin_names(source: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut at = 0;
    while let Some(found) = source[at..].find("CacheBin") {
        let index = at + found;
        at = index + "CacheBin".len();
        let before = source[..index].trim_end_matches(['&', ' ']);
        let ident = |text: &str| -> String {
            text.chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        };
        if let Some(typed) = before.strip_suffix(':') {
            let name = ident(typed.trim_end());
            if !name.is_empty() {
                names.insert(name);
            }
        } else if let Some(returned) = before.strip_suffix("->") {
            // `fn name(&self) -> &CacheBin`.
            let signature = returned.trim_end().trim_end_matches(')');
            if let Some(open) = signature.rfind('(') {
                let name = ident(signature[..open].trim_end());
                if !name.is_empty() {
                    names.insert(name);
                }
            }
        }
    }
    names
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
            let rest = &source[after..];
            // Not a longer name (`get_or_compute` inside `get_or_compute_json`).
            let rest = rest.strip_prefix("::").map_or(rest, |turbo| {
                turbo.find('(').map_or(turbo, |open| &turbo[open..])
            });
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
            let call = match call {
                "get_or_compute_json" => "get_or_compute_json",
                "get_or_compute" => "get_or_compute",
                "get_or_render" => "get_or_render",
                "get_json" => "get_json",
                "get_rendered" => "get_rendered",
                _ => "get",
            };
            found.push((call, first_argument(source, open)));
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
    assert_eq!(
        calls, covered,
        "the cache calls of the source (left) and those the surfaces cover (right) differ: add \
         each new call, with its inputs, to SURFACES"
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
        assert!(
            !surface.calls.is_empty()
                || surface.cached.page().is_some()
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
