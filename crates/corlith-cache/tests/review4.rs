//! Exploit tests for the fourth security review (F10c, F10d) and the cache crate's own
//! adversarial pass. Each test states the invariant it defends.
//!
//! F10c (the raw `snapshot` + `set` pair was public) is also proven at the type level by
//! the `compile_fail` examples in `src/cache.rs` ("Stamps are taken before computing").

use corlith_cache::{CacheMetadata, Context, MaxAge};

fn policy(context: &str) -> corlith_cache::HttpCachePolicy {
    CacheMetadata::new()
        .with_context(Context::new(context).expect("a known context"))
        .with_max_age(MaxAge::Seconds(600))
        .http_policy(300)
}

/// F10d. Invariant: output varying by a context whose value a shared cache cannot see in
/// the URL is never `public` without a matching `Vary`. `langcode` and `theme` with no
/// declared source may come from a cookie or the session, so they are private.
#[test]
fn f10d_language_and_theme_of_unknown_source_are_private() {
    for context in [Context::LANGCODE, Context::THEME] {
        let policy = policy(context);
        assert!(
            policy.cache_control.starts_with("private"),
            "{context}: {policy:?}"
        );
        assert!(
            policy.vary.contains(&"cookie".to_owned()),
            "{context}: {policy:?}"
        );
    }
}

/// F10d. A language or theme taken from the URL is public and needs no `Vary` (the URL is
/// the shared cache's key).
#[test]
fn f10d_url_derived_language_and_theme_are_public() {
    for context in ["langcode@url", "theme@url"] {
        let policy = policy(context);
        assert_eq!(policy.cache_control, "public, max-age=300", "{context}");
        assert!(policy.vary.is_empty(), "{context}: {policy:?}");
    }
}

/// F10d. A language negotiated from `Accept-Language` is public only with `Vary:
/// accept-language`; one from a cookie or the session is private.
#[test]
fn f10d_header_cookie_and_session_sources_set_the_headers() {
    let header = policy("langcode@header:accept-language");
    assert_eq!(header.cache_control, "public, max-age=300");
    assert_eq!(header.vary, ["accept-language"]);
    for context in [
        "langcode@cookie:lang",
        "theme@cookie:theme",
        "theme@session",
    ] {
        let policy = policy(context);
        assert!(
            policy.cache_control.starts_with("private"),
            "{context}: {policy:?}"
        );
        assert!(
            policy.vary.contains(&"cookie".to_owned()),
            "{context}: {policy:?}"
        );
    }
    // A source that is itself private stays private however it is spelled.
    assert!(Context::new("langcode@header:authorization").is_ok());
    assert!(
        policy("langcode@header:authorization")
            .cache_control
            .starts_with("private")
    );
}

/// F10d. The cache key is derived from the same declaration: one language context per
/// source, so a value read from a cookie never answers for the URL-derived context.
#[test]
fn f10d_sources_are_distinct_contexts_in_the_key() {
    let url = CacheMetadata::new().with_context(Context::new("langcode@url").expect("valid"));
    let cookie =
        CacheMetadata::new().with_context(Context::new("langcode@cookie:lang").expect("valid"));
    let values = [("langcode@url", "fr"), ("langcode@cookie:lang", "fr")];
    assert_ne!(url.cache_key("/", &values), cookie.cache_key("/", &values));
    // A resolver that only knows the URL language cannot satisfy the cookie context:
    // that output is not cached at all.
    assert_eq!(cookie.cache_key("/", &[("langcode@url", "fr")]), None);
    for bad in [
        "langcode@",
        "langcode@url@url",
        "user@url",
        "theme@query",
        "langcode@header:",
    ] {
        assert!(Context::new(bad).is_err(), "{bad}");
    }
}

mod rendering {
    use std::sync::Arc;

    use corlith_cache::{
        Cache, CacheMetadata, Context, ManualClock, MemoryBackend, MemoryLimits, Tag,
    };
    use corlith_core::MachineName;

    fn cache() -> Cache {
        let clock = ManualClock::fixed();
        Cache::new(
            Arc::new(MemoryBackend::new(MemoryLimits::default(), clock.clone())),
            clock,
        )
    }

    /// F10c. Invariant: a page whose data changed while it was being rendered is never
    /// served from the cache. The only write path takes the snapshot before it runs the
    /// render, so the invalidation (bumped above the snapshot) makes the stored page stale.
    #[tokio::test]
    async fn f10c_a_page_rendered_across_an_invalidation_is_not_served() {
        let cache = cache();
        let pages = cache.bin(MachineName::new("render").expect("valid"));
        let node = Tag::new("entity:content:1").expect("valid");
        let values = [("url", "/node/1")];
        let page = pages
            .get_or_render("/node/1", &values, || async {
                // The render reads the node (published)…
                let body = b"published body".to_vec();
                // …which is unpublished and invalidated before the render stores its page.
                cache.invalidate_tags(std::slice::from_ref(&node)).await?;
                let metadata = CacheMetadata::new()
                    .with_tag(node.clone())
                    .with_context(Context::new("url").expect("valid"));
                Ok((body, metadata))
            })
            .await
            .expect("renders");
        assert!(!page.hit);
        assert_eq!(
            pages.get_rendered("/node/1", &values).await.expect("reads"),
            None,
            "a page rendered from data older than its invalidation was served"
        );
    }

    /// F10c. A hit carries the metadata the output was stored with, so the response's
    /// `Cache-Control` and `Vary` are derived from it on a hit too, and output varying by a
    /// context nobody can answer is rendered but never stored.
    #[tokio::test]
    async fn f10c_a_hit_carries_its_metadata_and_unanswerable_contexts_are_not_stored() {
        let cache = cache();
        let pages = cache.bin(MachineName::new("render").expect("valid"));
        let metadata =
            CacheMetadata::new().with_context(Context::new("langcode@cookie:lang").expect("valid"));
        let values = [("langcode@cookie:lang", "fr")];
        let render = || async { Ok((b"bonjour".to_vec(), metadata.clone())) };
        let first = pages
            .get_or_render("/", &values, render)
            .await
            .expect("renders");
        let second = pages
            .get_or_render("/", &values, || async {
                unreachable!("served from the cache")
            })
            .await
            .expect("hits");
        assert!(!first.hit && second.hit);
        assert_eq!(second.output, b"bonjour");
        assert_eq!(second.metadata, metadata);
        assert!(
            second
                .metadata
                .http_policy(300)
                .cache_control
                .starts_with("private")
        );
        let renders = std::sync::atomic::AtomicUsize::new(0);
        for _ in 0..2 {
            pages
                .get_or_render("/other", &(), || async {
                    renders.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok((b"x".to_vec(), metadata.clone()))
                })
                .await
                .expect("renders");
        }
        assert_eq!(
            renders.into_inner(),
            2,
            "not stored without a value for its context"
        );
    }
}
