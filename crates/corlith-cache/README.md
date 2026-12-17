# corlith-cache

Tagged caching with cross-instance invalidation, and cache metadata for rendered output.
See `docs/ARCHITECTURE.md`, "Caching".

## What the kernel must do

1. Build the cache from `CacheSettings` and write only through `get_or_compute`,
   `get_or_compute_json` and `get_or_render` (the only writes there are; they take the
   invalidation snapshot before running the computation). Never enable the `testing`
   feature, whose `RawWrites` reintroduces the stale-store race.
2. Make every computation pure with respect to the request: read the data *inside* the
   closure, and merge every fragment's `CacheMetadata` into what `get_or_render` receives.
3. Declare every context a fragment branches on, with its true source: `language@url`
   only when the language really comes from the URL, `language@header:accept-language`,
   `theme@cookie:<name>`, `theme@session`; a bare `language`/`theme` is treated as private.
4. Implement `ContextValues` from the request, resolving each context from the source its
   name declares (never answer `language@url` from a cookie); return `None` when unsure.
5. Set the response's `Cache-Control` and `Vary` from `RenderedPage::metadata.http_policy`
   on hits and misses alike.
6. Record security-relevant invalidations (access, roles, unpublish) with
   `Cache::invalidate_in` inside the change's transaction; register
   `invalidation::register` on the hook bus; schedule `DatabaseBackend::prune`; report
   `Cache::pending_invalidations` in health checks.
7. Give a sandboxed package only a `confined_bin`.
