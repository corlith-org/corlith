//! Exploit tests for the third security review (T8, T18) and the cache pass that followed
//! it. Each test states the invariant it defends.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use corlith_cache::testing::RawWrites;
use corlith_cache::{
    BinLimits, BinSpec, Cache, CacheBackend, CacheMetadata, ChainBackend, Computed, Context,
    DatabaseBackend, Entry, ManualClock, MemoryBackend, MemoryLimits, SCHEMA, SetOptions, Stamp,
    Tag, invalidation,
};
use corlith_core::{Error, HookBus, MachineName, Result};
use corlith_db::Db;

fn name(value: &str) -> MachineName {
    MachineName::new(value).expect("valid")
}

fn tag(value: &str) -> Tag {
    Tag::new(value).expect("valid")
}

fn memory_cache() -> Cache {
    let clock = ManualClock::fixed();
    Cache::new(
        Arc::new(MemoryBackend::new(MemoryLimits::default(), clock.clone())),
        clock,
    )
}

async fn chain_cache(db: &Db) -> Cache {
    db.migrate(SCHEMA).await.expect("cache schema applies");
    let clock = ManualClock::fixed();
    let back = DatabaseBackend::new(db.clone(), clock.clone());
    Cache::new(
        Arc::new(ChainBackend::new(
            MemoryLimits::default(),
            back,
            std::time::Duration::ZERO,
            clock.clone(),
        )),
        clock,
    )
}

/// T8. Invariant: an entry computed from data older than an invalidation is never stored
/// as valid, on any API path. A page render reads the node (published), the node is
/// unpublished and its tag invalidated, then the render stores its page.
async fn rendered_page_from_before_an_invalidation(cache: &Cache) {
    let pages = cache.bin(name("render"));
    let node = tag("entity:content:1");
    let metadata = CacheMetadata::new().with_tag(node.clone());
    // The render starts: the stamp is taken before reading any data.
    let before = pages.snapshot().await.expect("snapshot");
    let stale = b"published body".to_vec();
    // Meanwhile the node is unpublished and its tag invalidated.
    cache
        .invalidate_tags(std::slice::from_ref(&node))
        .await
        .expect("invalidate");
    // The render finishes and stores what it read before the invalidation.
    pages
        .set_rendered("/node/1", stale, &metadata, &(), &before)
        .await
        .expect("store");
    assert_eq!(
        pages.get_rendered("/node/1", &()).await.expect("read"),
        None,
        "a page rendered before the unpublish is served after it"
    );
}

#[tokio::test]
async fn t8_rendered_output_computed_before_an_invalidation_is_never_valid() {
    rendered_page_from_before_an_invalidation(&memory_cache()).await;
}

#[corlith_db::test]
async fn t8_rendered_output_computed_before_an_invalidation_is_never_valid_on_the_database(db: Db) {
    rendered_page_from_before_an_invalidation(&chain_cache(&db).await).await;
}

/// T8, the plain path: a value computed before an invalidation and stored with `set`.
#[tokio::test]
async fn t8_plain_values_computed_before_an_invalidation_are_never_valid() {
    let cache = memory_cache();
    let bin = cache.bin(name("data"));
    let node = tag("entity:content:1");
    let before = bin.snapshot().await.expect("snapshot");
    let stale = b"old".to_vec();
    cache
        .invalidate_tags(std::slice::from_ref(&node))
        .await
        .expect("invalidate");
    bin.set("node:1", stale, &SetOptions::tags([node]), &before)
        .await
        .expect("store");
    assert_eq!(
        bin.get("node:1").await.expect("read"),
        None,
        "a value computed before the invalidation is served after it"
    );
}

/// T8, forged and borrowed stamps: a caller must not be able to make an entry outlive
/// invalidations. Before the fix `SetOptions::with_stamp(Stamp::MAX)` stored an entry no
/// invalidation could reach; now a `Snapshot` cannot be constructed outside the crate
/// (compile-fail doctest in `cache.rs`), and one taken from another cache is refused.
#[tokio::test]
async fn t8_a_stamp_cannot_be_forged() {
    let cache = memory_cache();
    let bin = cache.bin(name("data"));
    let node = tag("entity:content:1");
    // A cache whose sequence has moved far ahead hands out a large stamp.
    let other = memory_cache();
    for _ in 0..5 {
        other
            .invalidate_tags(&[tag("x")])
            .await
            .expect("invalidate");
    }
    let foreign = other.bin(name("data")).snapshot().await.expect("snapshot");
    assert!(foreign.stamp() > bin.snapshot().await.expect("snapshot").stamp());
    let refused = bin
        .set(
            "node:1",
            b"v".to_vec(),
            &SetOptions::tags([node.clone()]),
            &foreign,
        )
        .await;
    assert!(
        refused.is_err(),
        "a snapshot from another cache is accepted"
    );
    let before = bin.snapshot().await.expect("snapshot");
    assert!(
        bin.set(
            "node:1",
            b"v".to_vec(),
            &SetOptions::tags([node.clone()]),
            &before
        )
        .await
        .expect("store")
    );
    cache
        .invalidate_tags(std::slice::from_ref(&node))
        .await
        .expect("invalidate");
    assert_eq!(
        bin.get("node:1").await.expect("read"),
        None,
        "an entry with a forged stamp survives invalidation"
    );
}

/// T18. Invariant: anything varying by credentials, session, user or permissions is
/// never publicly cacheable; only an explicit list of contexts is public-safe.
#[test]
fn t18_credential_varying_output_is_never_public() {
    for context in [
        "header:authorization",
        "header:cookie",
        "header:x-api-key",
        "header:proxy-authorization",
        "user",
        "user.permissions",
        "user.roles",
        "session",
        "cookie:sid",
    ] {
        let metadata = CacheMetadata::new().with_context(Context::new(context).expect("valid"));
        let policy = metadata.http_policy(300);
        assert!(
            !policy.cache_control.starts_with("public"),
            "`{context}` yields `{}`",
            policy.cache_control
        );
        assert!(metadata.is_private(), "{context}");
    }
    // Fourth review F10d: a language or theme is public only when its source is the URL
    // (`langcode@url`); a bare `langcode` or `theme` (source undeclared) is private, see
    // `review4::f10d_language_and_theme_of_unknown_source_are_private`.
    for context in [
        "url",
        "url.query",
        "langcode@url",
        "theme@url",
        "header:accept-language",
    ] {
        let metadata = CacheMetadata::new().with_context(Context::new(context).expect("valid"));
        assert_eq!(
            metadata.http_policy(300).cache_control,
            "public, max-age=300",
            "{context}"
        );
    }
}

/// Own pass: a confined bin is a separate namespace. A sandboxed producer given the bin
/// `render` must neither read nor invalidate the core `render` bin.
async fn confined_bins_are_a_separate_namespace(cache: &Cache) {
    let core = cache.bin(name("render"));
    let own = core.own_tag("front").expect("valid");
    assert!(
        core.set(
            "/front",
            b"core page".to_vec(),
            &SetOptions::tags([own.clone()]),
            &core.snapshot().await.expect("snapshot"),
        )
        .await
        .expect("store")
    );
    let sandbox = cache
        .confined_bin(name("render"), BinLimits::UNLIMITED)
        .expect("valid");
    assert_eq!(
        sandbox.get("/front").await.expect("read"),
        None,
        "a confined bin reads the core bin of the same name"
    );
    let _ = sandbox.invalidate_tags(std::slice::from_ref(&own)).await;
    sandbox.clear().await.expect("clear");
    assert!(
        core.get("/front").await.expect("read").is_some(),
        "a confined bin invalidated or cleared the core bin of the same name"
    );
}

#[tokio::test]
async fn own_pass_confined_bins_cannot_reach_a_trusted_bin_of_the_same_name() {
    confined_bins_are_a_separate_namespace(&memory_cache()).await;
}

#[corlith_db::test]
async fn own_pass_confined_bins_cannot_reach_a_trusted_bin_of_the_same_name_on_the_database(
    db: Db,
) {
    confined_bins_are_a_separate_namespace(&chain_cache(&db).await).await;
}

/// Own pass: plain keys and rendered-output keys never collide. A caller that stores
/// under a key it was handed (say, a path) cannot replace a rendered page.
#[tokio::test]
async fn own_pass_a_plain_key_cannot_replace_rendered_output() {
    let cache = memory_cache();
    let pages = cache.bin(name("render"));
    let metadata = CacheMetadata::new();
    pages
        .set_rendered(
            "/about",
            b"About us".to_vec(),
            &metadata,
            &(),
            &pages.snapshot().await.expect("snapshot"),
        )
        .await
        .expect("store");
    let key = metadata.cache_key("/about", &()).expect("cacheable");
    // Every spelling of the variant and of the context list, past and present.
    for (plain, value) in [
        (key.clone(), &b"defaced"[..]),
        (format!("v:{key}"), b"defaced"),
        (format!("r:{key}"), b"defaced"),
        ("contexts:/about".to_owned(), b"not json"),
        ("c:/about".to_owned(), b"not json"),
        ("r:/about".to_owned(), b"not json"),
    ] {
        pages
            .set(
                &plain,
                value.to_vec(),
                &SetOptions::default(),
                &pages.snapshot().await.expect("snapshot"),
            )
            .await
            .expect("store");
    }
    assert_eq!(
        pages.get_rendered("/about", &()).await.expect("read"),
        Some(b"About us".to_vec()),
        "a plain key replaced rendered output"
    );
}

/// Own pass: a confined bin cannot flush every other bin by overflowing the tag-version
/// tracker with invalidations of its own tags.
#[tokio::test]
async fn own_pass_a_confined_bin_cannot_flush_other_bins() {
    let clock = ManualClock::fixed();
    let limits = MemoryLimits {
        max_tracked_tags: 10,
        ..MemoryLimits::default()
    };
    let cache = Cache::new(Arc::new(MemoryBackend::new(limits, clock.clone())), clock);
    let core = cache.bin(name("render"));
    assert!(
        core.set(
            "/front",
            b"page".to_vec(),
            &SetOptions::default(),
            &core.snapshot().await.expect("snapshot"),
        )
        .await
        .expect("store")
    );
    let quota = BinLimits {
        max_invalidations_per_minute: 5,
        ..BinLimits::CONFINED
    };
    let sandbox = cache.confined_bin(name("plugin_x"), quota).expect("valid");
    for i in 0..20 {
        let own = sandbox.own_tag(&format!("t{i}")).expect("valid");
        let _ = sandbox.invalidate_tags(&[own]).await;
    }
    assert!(
        core.get("/front").await.expect("read").is_some(),
        "a confined bin flushed the core bin"
    );
}

/// A backend that fails invalidations while `failing` is set.
#[derive(Debug)]
struct Flaky {
    inner: MemoryBackend,
    failing: AtomicBool,
}

#[async_trait]
impl CacheBackend for Flaky {
    async fn snapshot(&self) -> Result<Stamp> {
        self.inner.snapshot().await
    }

    async fn get(&self, bin: &BinSpec, key: &str) -> Result<Option<Entry>> {
        self.inner.get(bin, key).await
    }

    async fn set(&self, bin: &BinSpec, key: &str, entry: Entry) -> Result<bool> {
        self.inner.set(bin, key, entry).await
    }

    async fn delete(&self, bin: &BinSpec, key: &str) -> Result<()> {
        self.inner.delete(bin, key).await
    }

    async fn clear(&self, bin: &BinSpec) -> Result<()> {
        self.inner.clear(bin).await
    }

    async fn invalidate_tags(&self, tags: &[Tag]) -> Result<()> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(Error::storage("database unreachable"));
        }
        self.inner.invalidate_tags(tags).await
    }
}

/// Own pass (roadmap open item): a failed invalidation is not retried, so an access
/// revocation whose invalidation failed leaves the page cached for ever. Invariant: a
/// failed invalidation never leaves a stale entry served; it is retried until it lands.
#[tokio::test]
async fn own_pass_a_failed_invalidation_never_leaves_stale_entries_served() {
    let clock = ManualClock::fixed();
    let backend = Arc::new(Flaky {
        inner: MemoryBackend::new(MemoryLimits::default(), clock.clone()),
        failing: AtomicBool::new(false),
    });
    let cache = Cache::new(backend.clone(), clock.clone());
    let pages = cache.bin(name("render"));
    let id = "0190f2a0-0000-7000-8000-000000000001";
    let node = tag(&format!("entity:content:{id}"));
    assert!(
        pages
            .set(
                "/node/1",
                b"secret".to_vec(),
                &SetOptions::tags([node.clone()]),
                &pages.snapshot().await.expect("snapshot"),
            )
            .await
            .expect("store")
    );
    let bus = HookBus::new();
    invalidation::register(&bus, &cache);
    backend.failing.store(true, Ordering::SeqCst);
    // The after-commit notification of the unpublish fails.
    let outcomes = bus
        .dispatch(
            "entity.saved",
            &serde_json::json!({"id": id, "entity_type": "content", "subtype": "page"}),
        )
        .await;
    assert!(outcomes.iter().any(|outcome| outcome.result.is_err()));
    assert_eq!(
        pages.get("/node/1").await.expect("read"),
        None,
        "the page is still served after its invalidation failed"
    );
    // Once the backend recovers the invalidation lands, and the page stays gone.
    backend.failing.store(false, Ordering::SeqCst);
    assert_eq!(pages.get("/node/1").await.expect("read"), None);
    // A cache with no memory of the failure (another process) sees it too.
    let fresh = Cache::new(backend.clone(), clock).bin(name("render"));
    assert_eq!(
        fresh.get("/node/1").await.expect("read"),
        None,
        "the retried invalidation reached the backend"
    );
    assert_eq!(cache.pending_invalidations(), 0);
}

/// Own pass: a cached value written by an older version of a type is a miss, not an
/// error that breaks every request until the entry expires (permanent entries never do).
#[tokio::test]
async fn own_pass_a_value_of_an_older_shape_is_recomputed() {
    let cache = memory_cache();
    let bin = cache.bin(name("data"));
    bin.set_json(
        "settings",
        &vec![1, 2, 3],
        &SetOptions::default(),
        &bin.snapshot().await.expect("snapshot"),
    )
    .await
    .expect("store");
    let value = bin
        .get_or_compute_json("settings", || async {
            Ok(Computed::value("new shape".to_owned(), Vec::new()))
        })
        .await;
    assert_eq!(
        value.ok().flatten().as_deref(),
        Some("new shape"),
        "an old cached shape breaks the computation"
    );
    assert_eq!(
        bin.get_json::<String>("settings").await.ok().flatten(),
        Some("new shape".to_owned())
    );
}
