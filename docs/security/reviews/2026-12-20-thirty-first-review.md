# Thirty-first security review — 2026-12-20

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `7dd9bfb` with `git show`, `git log`, `git diff 7140627 7dd9bfb`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the thirtieth review, `git diff 7140627 7dd9bfb` (ten commits, `d006ecd` … `9e1db2c`, and the merge `7dd9bfb`):

- `d006ecd` "Make each cache sync complete and time it on a monotonic clock" (W1, W2).
- `68eba3e` "Bound cached values by time-relative inputs and widen the cache harness" (the kernel clock, `corlith_cache::valid_until`, W4).
- `afb4a83` "Make the cache tripwire see wrapper callers, qualified calls and macros" (W3).
- `6dfa139` "Keep failed operations' error text for administrators; prove the failure tests" (W6, the reworked tests).
- `8ee8c59` "Drop a removed package's interface catalogue after the last uninstall".
- `c5ad99c` "Set the workspace's rust-version to what its dependencies need".
- `04ec503`, `1218da8`, `4cddfa7`, `9e1db2c`: the status table, the step-up coverage table, the ROADMAP tick and the record of runs.

The status table appended to the thirtieth review, the ROADMAP lines, `ARCHITECTURE.md`, code comments and commit messages were treated as claims from an interested party, not as evidence. Line numbers are at `7dd9bfb`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, configuration, library or server behaviour that I did not observe.

---

## Summary

- **W1 is fixed, and the argument for it holds on every backend.** The question that matters is whether an invalidation committed late with a lower version can be skipped for good (commit order differing from version order). It cannot. Versions do not come from a database sequence: `bump` (`cache/src/database.rs:150`–`:169`) is `UPDATE cache_state SET seq = seq + 1` followed by a read inside the invalidating transaction. The `UPDATE` holds the row lock until commit on PostgreSQL, MySQL and MariaDB, and SQLite has one writer. So version `V + 1` cannot be assigned until the transaction holding `V` has committed or rolled back, and any version at or below a committed `seq` was committed before that `seq` was read. With the upper bound gone (`:229`–`:239`), the tag read returns that version or a newer one. The sync is complete up to the `seq` it applies. Rows above `seq` only make the view stricter: values stamped `seq` that carry such a tag are invalid until a later sync. That costs hit rate only. Row growth is bounded by `limit + 1` per sync, and truncation still falls back to `floor = seq`. The proviso the thirtieth review attached to the stamp fix is now met.
- **W2 is fixed** for sync scheduling (`chain.rs:109`–`:118`, `clock.rs:35`–`:38`). Expiry, and therefore the new lifetime bounds, still follow the wall clock (X5).
- **The new lifetime mechanism is sound where values are stored.** It is task-local (`tokio::task_local!`), and its scope exists only inside `lifetime::bounded`, so nothing leaks between requests or tasks. It propagates through:
  - a nested compute: `pass_on` after `compute_with`;
  - a cache hit inside a compute: `read`, `cache.rs:521`–`:530`;
  - a single-flight follower: it re-reads the stored entry and inherits its `expires_at`;
  - the database tier and a second instance: `expires_at` is stored.

  No `spawn` or `spawn_blocking` site on a render path carries listing work. **It is not applied where pages leave the server.** On a page-cache hit the HTTP `max-age` is the lifetime that was left at render time, not what is left now. Feeds, sitemaps and uncached renders carry no bound at all (X1). This is not a disclosure: aging out is not an access decision.
- **The catalogue fix closes the reported case**, but the sync is a check-then-act across two locks. Two requests that race a package change can leave the removed package's wording in place until the next change (X2).
- **Garbage collection can delete files in use, beyond the recorded logo case.** "In use" means a row in `file_references`, which only entity file and image fields (and compositions) write. A file named by URL in formatted text, or by a placement, is collected after the grace period (X3, data loss, suspected for the text case).
- **W6 holds for confidentiality.** Only `is_admin` principals read the detail, the search never matches it, and the record is written after the operation, under the governance lock. But it writes error text from plugins and users, up to 1 000 characters, into an append-only table that cannot be pruned or corrected. That text is not redacted (X4).
- **W3 and W4 are real improvements, and the records now say what the tripwire is.** I can still construct cache uses it does not see (see "W3"). That is acceptable now that the records describe it as a textual, one-level heuristic.
- **The Phase 2 tick.** The four conditions the thirtieth review set are met in the code and the records, except independent verification of the runs, which reading cannot give. See "The Phase 2 tick".

**Counts:** 0 High, 1 Medium (X3, pre-existing, data loss), 3 Low (X1, X2, X4), 4 Info (X5–X8).

---

## W1 and W2, worked through

**Model.**

- **Invalidation.** `invalidate_with` (`database.rs:172`–`:191`) runs `bump`, then upserts each tag row to `version = seq`, all in one transaction. An authority change does this inside its own transaction (`invalidate_in`).
- **Sync.** `changes` (`:223`–`:248`) reads `seq`, then every tag row with `version > since` (no upper bound, `limit + 1` rows), then the floor.

**Interleavings checked.**

1. **Late commit with a lower version.**
   - T1 bumps to V and is still open. T2's `bump` blocks on the row lock until T1 commits, then takes V + 1.
   - A sync that reads `seq = V + 1` (committed) runs after T1 committed. Its tag read sees T1's row, at V or newer.
   - A sync that reads `seq = V - 1` before T1 commits does not need T1. The next sync reads a `seq` of at least V, and finds T1's row then. **No version below a read `seq` can commit after that read.** On MySQL and MariaDB the `UPDATE` is a locking current read, so `seq + 1` is computed from the latest committed value even under REPEATABLE READ.
2. **Re-invalidation between the two reads (the reported case).** The row then holds V + 1 > `since`, and it is returned. This is fixed.
3. **A long authority transaction.** `invalidate_in` holds the `cache_state` row lock for the rest of the authority transaction. This is correct, because the lock is what gives the ordering, but every cache invalidation in the process (entity saves included) queues behind authority changes. This is pre-existing and not new here.
4. **Truncation.** If more than `limit` rows are above `since`, nothing is applied except `floor = seq`. Without the bound slightly more rows qualify, but only those written during the sync. This is safe.
5. **Statement visibility.** The three reads run as separate autocommit statements, each with its own snapshot. The argument above needs nothing more.

**W2.** `synced` now holds a `Duration` from `Clock::monotonic` (`SystemClock`: `Instant` since a process-wide `OnceLock`). A wall-clock step back no longer suspends syncing. `ManualClock::set` moves the monotonic reading only forward, which models a corrected system clock.

**Cost per sync.** It is unchanged: three statements. Rows returned are those changed since the cursor, plus at most the few written during the sync.

---

## The lifetime mechanism, traced

`lifetime.rs`:

- `valid_until(at)` folds `at` into the task-local `UNTIL` if a scope exists, and otherwise does nothing.
- `bounded(work)` runs `work` in a fresh scope and returns the earliest declared time.
- `shorter(ttl, until, now)` returns `ttl` capped by `until - now`, or zero once that time has passed.

| Path | Bound kept? | Where |
|---|---|---|
| Listing declares (`counted_from`, `listings.rs:1027`–`:1036`) inside a compute | Yes: `bounded` captures it, and `options.ttl` is capped by it | `cache.rs:718`–`:724` |
| A compute nested inside a compute | Yes: `pass_on(options.ttl)` declares the inner value's expiry into the outer scope | `cache.rs:724`, `:535`–`:539` |
| A cache hit inside a compute (memory or database tier) | Yes: `read` declares `entry.expires_at` | `cache.rs:521`–`:525` |
| A single-flight follower | Yes: after the lock, it re-reads the entry and inherits its `expires_at`. If the leader stored nothing (lifetime already zero, refused by quota), the follower computes, in its own scope | `cache.rs:709`–`:714` |
| A second instance, the database tier | Yes: `expires_at` is stored with the entry | `store`, `cache.rs:595`–`:602` |
| `get_or_render` on a miss | Yes: stored ttl and `metadata.max_age` both capped; `MaxAge::Seconds(0)` (under 1 s left) means "uncacheable", so it is not stored | `cache.rs:817`–`:826` |
| `get_or_render` on a **hit** | **The stored `max_age` is the lifetime at render time.** HTTP reuse is not shortened as the entry ages | `cache.rs:875`–`:881`; `pages.rs:549`–`:562`, `:634`–`:646` (X1) |
| Bypassed, variant-capped and cache-failure renders | **No scope**, so `valid_until` is a no-op and the page's HTTP max-age carries no listing bound | `pages.rs:514`–`:534`, `:564`–`:571` (X1) |
| Feeds, sitemaps, `robots.txt` (`public_document`) | Server copy bounded (computed through `get_or_compute_json`); **the HTTP header ignores it** (`public, max-age=cap`) | `pages.rs:687`–`:694` (X1) |
| A compute that fails after declaring | The error propagates before `pass_on`. Callers that fall back (`unwrap_or_default`, direct reads) recompute in the outer scope, which declares again | — |
| `spawn` / `spawn_blocking` | Task-locals do not cross them. By `grep`, the render-path sites are text formatting (`text.rs:768`), the theme compiler (`themes/mod.rs:430`) and SSR after props (`ssr.rs:183`). None runs a listing. Plugin pages bypass the cache. **This is an invariant held by convention only:** a future `spawn` around listing work silently drops the bound | — |
| Leaks between requests on a reused task | None. A scope is created per `bounded` call and dropped with it | — |

**Can a lifetime be forced to zero on shared pages (denial of service)?**

- Only listings declare a bound, and only `within_days` criteria or visitor filters trigger it (`definition.rs:384`–`:396`).
- Saving a listing or a placement needs `listings.administer` or theme authority, so an anonymous attacker cannot attach a bound.
- A listing piece placed in a site-wide zone caps **every** page at under 60 s. All those pages expire on the same minute boundary, and a render that finishes in the last second of a minute is not stored.
- That costs throughput (a synchronized recompute each minute, bounded per key by single flight), not correctness. There is no floor, and a floor would reintroduce up to its own length of staleness. Recorded as part of X5.

**Minute rounding.**

- `duration_trunc(1 min)` on UTC, with `valid_until(minute + 1 min)`. Every evaluation within `[minute, minute + 1 min)` uses the same `now`, so the results are constant over exactly the period they are declared valid for.
- There is no off-by-one: at `minute + 1 min` the entry's `expires_at` equals `now`, and the read path treats it as expired, as `a_declared_lifetime_bounds_the_value_and_everything_made_of_it` asserts at 40 s.
- Time zones do not enter.
- The listing counts from the app server's clock, while `created_at` may come from the database's clock. Skew moves the boundary by the skew, as `Utc::now()` did before.

**The settable clock.**

- `AppBuilder::clock` is `#[cfg(feature = "testing")]` (`kernel/src/app.rs:410`–`:414`). The kernel's `testing` feature is enabled only in `[dev-dependencies]` (`admin/Cargo.toml:47`, `cli/Cargo.toml:43`, `kernel/Cargo.toml:69`). Without it the clock is `SystemClock` (`app.rs:874`–`:877`).
- What now follows it: the cache, media (signed-URL expiry, the GC cutoff), listings and the prune job. All were `SystemClock` or `Utc::now()` before, so production is unchanged.
- Sessions, API tokens, two-step codes, step-up and rate limits still read `Utc::now()` or the database clock directly (`principal.rs:88`–`:100`, `two_step.rs:126`, `api_tokens.rs:274`). They were not switched, so no security time check was weakened.
- The claim "the kernel has one clock" is true only for those four consumers.

**Scheduled publish and unpublish.** A cached page is **not** bounded by a schedule's time. It changes when `editorial.publish_due` runs and writes the item, which moves the change counter. A late or stopped job means a late unpublish everywhere, for cached and uncached readers alike, because the item is still published in the database. This is not a cache gap. The record's "a page does not outlive a scheduled unpublish" should say "… the run that performs it" (X6).

---

## Findings

### X1 (Low; confirmed by reading). Declared lifetimes stop at the server: HTTP reuse of a cached page, feed or sitemap is not bounded by them

- **What happens.**
  - **A page-cache hit returns the metadata stored at render time** (`cache.rs:875`–`:881`), and `PageCache::rendered` derives `Cache-Control` from it (`pages.rs:634`–`:646`). A page rendered at `t0` with 58 s left and served from the cache at `t0 + 57 s` still says `max-age=min(58, cap)`, so a browser may keep it until `t0 + 115 s`.
  - **Uncached renders run outside any `bounded` scope** (signed-in visitors, `pages.rs:514`–`:521`; the variant cap, `:528`–`:534`; a cache failure, `:564`–`:571`). The listing's `valid_until` is a no-op there, so their `private, max-age` is the page's ordinary one.
  - **`public_document` (feeds, sitemaps) sends `public, max-age=cap`** whatever the listing declared (`pages.rs:687`–`:694`).
- **Reach.** Only when an operator sets `cache.page_http_max_age_secs > 0`. At the default 0, every one of these responses is `no-cache` and is revalidated.
- **Consequence.** An item that aged out of a `within_days` listing stays in a browser's or shared cache's copy for up to about twice the declared bound, or up to the cap. This is not a disclosure.
- **The record overstates.** ARCHITECTURE says "a rendered page's max-age says so too" (Caching, "Lifetimes from inputs") and the status table says the bound reaches "a rendered page's max-age". Both are true for the response that rendered it, not for hits.
- **Fix at the invariant.** Derive HTTP freshness from what is left, not from what was stored:
  - keep `expires_at` with the rendered entry, and on a hit emit `max-age = min(cap, expires_at - now)`;
  - run the bypass renders inside `lifetime::bounded` and apply the result as `get_or_render` does;
  - let `public_document` take the bound of the value it serves.

### X2 (Low; confirmed by reading; the race timing is suspected). The catalogue sync is check-then-act across two locks, so the removed package's wording can come back for good

- **The code.** `InterfaceService::sync_packages` (`kernel/src/language/interface.rs:133`–`:148`):
  1. reads `running_identities()`;
  2. compares them with `package_identities`;
  3. awaits `plugins.catalogues()`;
  4. stores the packages under `self.packages` (`set_packages`, `:110`–`:130`);
  5. stores the identities under the separate `package_identities` mutex.
- **Interleaving.** Two requests straddle a refresh that removes the last package:
  - A reads identities X (package present) and loads catalogues X.
  - B reads identities Y (none) and loads catalogues Y.
  - B `set_packages(Y)`, then A `set_packages(X)`, then A writes identities X, then B writes identities Y.
  - Final state: packages X, identities Y.
  - Every later request compares Y with Y and reads nothing. The removed package's wording is served on that instance until the next package change or a restart. That is the bug this pass fixed, reintroduced by a race.
- **Reach.** A busy instance receiving concurrent requests in the moment its refresh loop applies a package change. It does not cause a disclosure of private data: a package catalogue is public interface text.
- **Related (Info).** The browser catalogue route (`catalogue`, `:332`–`:377`) calls `built` without syncing. It can answer an old hash with `immutable` on an instance that has not handled a page since the change. The content still matches its hash, so the only effect is that the route serves wording the site no longer uses, at its old address. The re-check in `enter` and `within` costs a string join of running identities and a mutex per request; `built` already hashed every package source per request before this change.
- **Fix.** Make compare, load and store one step:
  - hold a `tokio::sync::Mutex` across the sync;
  - or store `(identities, packages)` as one value, and store it only if the identities are still current after loading.

  Add a concurrency test that interleaves two syncs around a removal.

### X3 (Medium; confirmed by reading for the theme logo; suspected for formatted text and placements; pre-existing). Garbage collection deletes files that are in use but not counted

- **How "in use" is decided.**
  - `FileStore::collect_garbage` (`media/src/files.rs:811`–`:852`) deletes every file that is `temporary`, unchanged for `gc_grace_secs` (6 h by default) and absent from `file_references`.
  - `file_references` is written only by the `entity.saved` hook (`media/src/hooks.rs:7`, `:275`). It covers file and image fields and values a field type reports through `FieldType::embedded` (compositions).
  - The kernel's `MediaService::collect_garbage` (`kernel/src/media.rs:600`–`:630`) only loops it.
- **What is named but not counted.**
  1. **The theme's logo** (`ThemeSettings.logo`, `kernel/src/themes/mod.rs:585`–`:630`). The author recorded this: the logo is deleted once the grace period has passed.
  2. **Images in formatted text.** The text policy keeps `<img src>` with a relative URL whenever the format allows relative links (`text/src/policy.rs:590`–`:607`, `:645`–`:647`). An editor who uploads through the media library and writes the file's `/files/…` address into a body field or a text piece has a file that nothing counts. Its storage object is deleted after the grace period, and the page shows a broken image. *Suspected:* I did not confirm that the shipped formats allow relative image URLs, nor that the editor offers library files by address.
  3. **Placement text pieces, interface overrides, mail texts:** the same class wherever formatted text is stored outside an entity field.
  4. **Card fields are entities,** so they are counted. Site settings hold no file id, by `grep`.
- **Why Medium.** The deletion removes the stored object (`delete_where`), so it is silent, delayed by hours and irreversible. The recorded open item names the logo only.
- **Fix at the invariant.** One rule for "in use", fed by every place that names a file:
  - record references from theme settings and from formatted text (parse `/files/<id>` addresses on save, as compositions report embedded files);
  - or never collect a file once it has been named outside an upload form, for example by making library uploads permanent until deleted through the gate.

  Add a test per kind of namer. Widen the ROADMAP open item to the class.

### X4 (Low; confirmed by reading; the content of real errors is suspected). `audit.failure_detail` writes unredacted, partly hostile text into a log that can never be corrected or pruned

- **Who reads it.** `Readers::Administrators` admits `principal.is_admin` only (`governance/audit.rs:91`), the holders of a role marked administrator.
- **It does not leak to other readers.**
  - The search matches `actor_name` and `target` only, and `Searched::by` excludes hidden actions from the target match (`audit.rs:465`–`:521`, `:543`–`:547`). It never matches the detail's summary.
  - The redacted row shows that a detail exists, which the failed record already says.
  - The detail is written after the operation, under the governance lock, in the lock's own transaction (`governance/mod.rs:895`–`:916`; `schedule.rs:1009`–`:1017`). It is not rolled back with the failed operation.
  - Truncation is by `char`, so it cannot split a code point (`:921`–`:929`).
- **The problems.**
  1. **Unredacted.** `failure_detail` records `error.to_string()` as is. Mail errors are passed through `redact_values` at their source (`kernel/src/mail.rs:111`). Storage (S3), database, plugin-host and hook errors are not. A secret that reaches an error message lands in a table that is append-only by trigger (`harden.rs:15`; `system.rs:176`–`:191`), so it can never be removed. Examples: a presigned URL's signature, a token value in a unique-constraint message the kernel rewrites as `Error::conflict` (the project's own test uses `"duplicate key value (path)=(/embargoed-merger)"`).
  2. **Hostile text.** A package's `before_save` hook chooses the text of a failed scheduled save (the test does exactly that), up to 1 000 characters, into the record administrators read during an investigation. It is data, not markup, provided the admin page escapes it (not checked here).
  3. **Growth.** Every failed audited operation now writes two rows, refusals (`validation`, `not_found`) included, the second carrying up to 1 000 characters. Any holder of an audited permission (for example `media.upload` through `run_media_action`) can grow the append-only table by repeating failing operations. The rate is bounded only by the operation's own limits.
- **Fix.**
  - Pass the text through the events redaction (`events::secrets_never_survive_redaction`'s rules) before recording.
  - Write details only for errors that are not refusals: their own text is the user's input, which the operation's record already classifies.
  - Cap details per actor per window.

### X5 (Info; confirmed by reading). Limits of the lifetime bound that the records do not state

- **Wall clock.** Expiry, and therefore every `valid_until` bound, is on the wall clock (`store`, `cache.rs:599`–`:601`). A system clock stepped back by Δ extends every bound by Δ. Clock skew between instances shifts the bound on each one.
- **Synchronized expiry.** All values bounded by one listing expire on the same minute boundary. A site-wide listing piece therefore caps every page at under 60 s and makes the whole page cache recompute at once each minute. A render finishing in a minute's last second is not stored.
- **Task-local by convention.** A `spawn` added around listing work would drop the bound without failing any test except, possibly, the harness's single listing test.
- **Record.** State these in ARCHITECTURE "Lifetimes from inputs".

### X6 (Info; confirmed by reading). Schedules are write-driven, not time-bounded

A cached page follows a scheduled unpublish when the run writes the item, not at the schedule's time. The harness surface "item page on its schedules" moves the schedule row and calls `schedule::run_due` (`admin/tests/cache_surfaces.rs:1480`–`:1515`). It shows the write path, which is correct. The status table's "a page does not outlive a scheduled unpublish or publish" is accurate only read as "… the run that performs it": a late job delays the change for everyone, cached or not.

### X7 (Info; confirmed by reading). The tripwire still has constructible blind spots, now recorded

By reading `wrappers` (`cache_surfaces.rs:2199`–`:2282`), `wrapper_calls` (`:2288`–`:2368`) and `cache_uses` (`:2375`–`:2454`):

1. **A caller of a caller.** A function passes its parameter through to `PathService::found`. Recorded.
2. **Keys bound outside `let`.** A key made from a `for` loop variable or a closure argument, for example `for id in ids { bin.get_or_compute_json(&format!("x:{id}"), …) }`, is not traced to the parameter `ids`. The function is not a wrapper, and its callers' inputs are not counted. The inner call itself is counted.
3. **A method through an inferred binding.** `let p = &ctx.paths; p.found(…)`: `p` is not a name the type is held under. Also `<PathService>::found(…)`, and calls inside `.map(|p| p.found(…))`. Recorded in general terms.
4. **A plain `get` on an inferred local bin.** `let b = cache.bin(n); b.get(k)` is not counted.
5. **Code generated by a procedural macro or `include!`.**

The scanner's self-test passed at its first run and was not mutation-checked shape by shape (author's record). The records now say "textual call sites, one level out" and list most of these. I count this as resolved as a records issue. A run-time registry of key prefixes, the thirtieth review's preferred fix, would remove the class.

### X8 (Info; confirmed by reading). Smaller observations

- **`run_account_action`'s failure arm** (`governance/mod.rs:782`–`:786`) now calls `record_failure`. No test drives a failed account action: both failure tests go through `run_media_action` and `run_due`.
- **The re-checks in `within` (web API, mail) and in `update_overrides`** (`interface.rs:273`, `:577`) are not exercised. The catalogue test reads through pages (`enter`) only.
- **`RequestLanguage::vary` appends the header** (`language/resolve.rs:83`–`:89`). It is set exactly when the header chose, or could have chosen, the language (`:290`–`:312`). Correct.
- **`rust-version = "1.97"`.** No 1.97 toolchain was used (author's record), so whether the workspace builds on 1.97 is unverified. The README, the from-source guide and CI agree with the number.

---

## W3 and W4 as evidence for the Phase 2 tick

**W4, compared with what the code computes.**

| Surface or input | Assessment |
|---|---|
| "item page through its presentation" (`table.rs:1666`–`:1692`) | Reads `/entity`, `/display` and `/markup` and requires "Body text" absent. Discriminates a stale presentation on instance one. |
| Summaries on home, listing and term pages (`:1693`–`:1744`) | The same, on the summary presentation. Discriminates. |
| "item page on its schedules" (`:1745`–`:1778`) | Write-driven (X6). Discriminates a page that would ignore the epoch move. |
| Listing, term, search and sitemap access (`:1779`–`:1838`) | Anonymous `view` revoked. Absence asserted, `404` on the term page. Discriminates. |
| Sitemap alias change and `noindex` (`:1839`–`:1878`) | Discriminates. The `noindex` expectation hard-codes `/notes-moved-1<`, so it depends on the alias input running first in round 1. |
| French sitemap and feeds | Discriminate. |
| Bylines off, `Expect::Replaced` with `"owner":null` (`:1192`–`:1196`) | Stronger than before, but it is a substring of the whole page. A regression that falls back to a username on the main item still passes if any other node on the page has `"owner":null` after the change. Asserting at the item's own JSON pointer (`/entity/owner`) would close this. |
| Signed-in test over `CachedPage::ALL` (`cache_surfaces.rs:1568`–`:1604`) | Asserts no page-cache hit or compute for all six kinds, and `kinds == 6`. Discriminates. |

**Security-relevant inputs still not exercised.**

- Field access decided per field (`view_fields` hooks: plugin pages bypass the cache, so out of reach), and E1's "hidden on the original, hidden on its translation" on a cached French item page.
- A composition's embedded item becoming unpublished on the embedding page. The reference surface covers a reference field, not an embed.
- The anonymous menus and pieces after the anonymous view is revoked. Recorded as covered by mechanism.
- HTTP reuse of anything carrying a declared lifetime (X1).

**The tick.** See "The Phase 2 tick" below.

---

## Tests that do not prove their claim

| Test | Assessment |
|---|---|
| `a_sync_between_two_invalidations_of_a_tag_sees_them` (`cache/tests/database.rs:806`–`:857`) | **Discriminates.** With `version <= seq` restored, the menu row at S + 1 is not returned, A applies `seq = S` without the tag, and the old menu is served. |
| `a_wall_clock_stepped_back_does_not_suspend_syncing` | **Discriminates.** On the wall clock, `T0 - 1h + 5s < T0 + 5s`, so there is no sync. |
| `a_value_computed_after_an_own_invalidation_is_kept` | **Discriminates** `ahead`. With it disabled, the post-invalidation value is stamped below V and recomputed on each read, so `computed != 2`. |
| `a_declared_lifetime_bounds_the_value_and_everything_made_of_it` (`cache.rs:960`–`:1027`) | **Discriminates** propagation through compute, cache hit and render. It checks the stored max-age, not the HTTP max-age on a hit (X1), the single-flight follower, or the error path. |
| `a_listing_relative_to_now_drops_an_item_as_it_ages` (`admin/tests/cache_surfaces.rs:1610`–`:1681`) | **Discriminates** "no declaration": 120 s is less than the 300 s and 3 600 s own lifetimes. It does not check how tight the bound is (a bound up to 119 s also passes), the minute boundary, or headers. |
| `the_scanner_sees_wrapper_callers_qualified_calls_and_macros` | Covers the shapes it lists. It passed at its first run and was not mutation-checked per shape. The blind spots in X7 have no negative case. |
| `a_failed_operations_record_names_the_errors_kind_only` (kernel `governance`) | **Discriminates V1 at the record site** (through `run_media_action`) and W6 for an administrator. It does not cover `run_account_action` (X8). |
| `a_failed_run_records_a_fixed_text_only` (kernel `tests/editorial.rs`) | **Discriminates** through `run_due`. |
| `collected_files_invalidate_what_names_them` (kernel `tests/media.rs`) | **Proves that a collection invalidates the authority tag, using a synthetic key `w8-logo`.** It does not show that the theme's logo is cached under that tag. That is pre-existing (`themes/mod.rs:614`–`:624`, read by the thirtieth review), so it holds by reading, not by this test. |
| `package_catalogues_follow_installs_upgrades_removals_and_overrides` (admin `tests/interface.rs`) | **Discriminates** the last-uninstall fix through pages. It does not cover `within`, the catalogue route, or concurrent syncs (X2). |
| `a_carry_out_job_whose_lease_runs_out_is_tried_again` | The sleep is replaced by a watcher of the job's cancellation. The hook is `#[cfg(test)]` in the production handler (`paths/mod.rs:314`–`:315`) and compiles out. It is less timing-bound. |
| `a_bounded_transaction_cancelled_mid_statement_leaves_no_bound` | It discriminates on MySQL and MariaDB only, as the record now says. |

## Record accuracy

- **ARCHITECTURE "Caching", the security property.**
  - The 1 s bound with its three supports is accurate by reading for the memory tier.
  - The bound covers invalidations, not declared lifetimes. Lifetimes are on wall time (X5).
- **ARCHITECTURE "Lifetimes from inputs" and the status table.** "A rendered page's max-age says so too" holds at render, not on hits, and not for feeds, sitemaps or uncached renders (X1).
- **"The kernel has one clock."** It is the clock of the cache, media, listings and pruning. Security time checks (sessions, tokens, two-step, step-up, rate limits) and schedules use other clocks, correctly. The phrase should say which consumers follow it.
- **Status table, "a page does not outlive a scheduled unpublish or publish".** Read it as "the run that performs it" (X6).
- **ROADMAP open item for the logo.** Accurate for the logo, but it understates the class (X3).
- **ROADMAP H20 line.** "stale package catalogues after the last uninstall" is removed. The fix and its test exist; X2 is a residual race, not the reported case.
- **Status table, W7.** The index `authority_audit_action (action, at)` was taken from the author's reading. I did not re-check the migration.
- **Rules.**
  - No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` added (`grep` of the added lines).
  - No prohibited product term added. The one match, "Node.js", is the runtime's name.
  - Every added `expect` and `panic!` is in `#[cfg(test)]` code or `tests/`.
  - The test-only hooks are `#[cfg(feature = "testing")]` (`between_sync_reads`, `AppBuilder::clock`) or `#[cfg(test)]` (`watch_stop`), and only `[dev-dependencies]` enable `testing` and `observe`.
  - All eleven commits carry a DCO sign-off and no AI attribution.

## The Phase 2 tick

The thirtieth review set four conditions:

1. **W1 fixed, W2 fixed or the bound restated.** Both are fixed, and the bound is restated with its supports.
2. **W4 (a), (b) and (d) exercised, and (e) looped.** Done. (d) is weaker than a pointer assertion; see the W4 table.
3. **The tripwire sees wrapper callers, or the records stop saying "every cache call".** Both are done, as far as one level goes.
4. **Independent verification of the runs.** Not possible by reading.

The two stated rests are closed in code: time-relative listings and the catalogues. What remains is X1, an HTTP-side gap with no disclosure, at a non-default setting; X2, a narrow race; and items outside the cache line (X3, X4).

**Opinion.** The tick is justified under the project's convention for ticked lines: "written and passing, awaiting independent verification", as other ticked Phase 2 lines are. It is **not** a verified line until someone other than the author runs the cache, kernel and admin suites on the four databases at `7dd9bfb` or later, including both harness intervals. Before calling the line verified, I would also fix X1's hit-path `max-age` (small) and X2's race (small), or record both as open items.

## What could not be determined by reading

- Whether any test ran and passed on any backend, and whether the stated mutations were run.
- Whether the shipped text formats allow relative image URLs, and whether the editor offers library files by address (X3's reach beyond the logo).
- Whether real storage, database or hook errors carry secrets in their `Display` text (X4).
- Whether the admin's audit page escapes the detail text.
- Whether the workspace builds with Rust 1.97 exactly.
- How often X2's interleaving occurs: it depends on the refresh loop and request concurrency.

## Verdict

**Go, with conditions, for adding this tree to the public `main` branch.** Nothing was executed for this review: no build, test, migration or mutation run.

The fix pass closes W1 and W2 at the right invariant. The W1 argument holds against the late-commit gap on all four databases, because versions come from a row lock held to commit, not from a sequence. The new lifetime mechanism is correct for everything the server stores. I found no High finding and no disclosure in the new code. The one Medium finding (X3) is pre-existing data loss that the author partly recorded.

Conditions:

1. **Widen the GC open item to the class (X3)**: any file named outside an entity file field, the logo and formatted-text images included. Better, count those names as uses before more sites rely on the media library.
2. **Redact `audit.failure_detail` text** with the events redaction before it enters the append-only log, and skip refusals (X4). Once written, it cannot be taken back.
3. **Fix or record X1** (HTTP `max-age` on hits and on public documents) **and X2** (the catalogue sync race) as open items, and correct the two record overstatements (the max-age claim and "one clock").
4. **Keep the Phase 2 line's "awaiting independent verification" wording** until someone other than the author runs the suites.

---

## Status (fix pass; written, awaiting independent verification)

Fixes for X1–X8 and the tests above, on the review's base `foundation` at `b6b0a32`. Every row is the fix author's record, not a verification. "Unfixed" runs were made on a separate checkout of `b6b0a32` with the new test copied in (the collection call spelled as that code spells it); mutations were applied to the fixed code one group at a time and reverted. All on SQLite unless stated; the complete suites' runs on the four databases are at the end.

### X3 — every place a stored file can be named

**The rule.** A file is in use while a row of `file_references` names it (`corlith_media::files::unused`, the one predicate collection's selection, its deleting statement and deletion through the library apply). Each place that can name a file records what it names, at write time, in the writing transaction where it has one; a tripwire classifies every stored text and JSON column; collection keeps whatever it cannot decide about.

| Place | Real data loss at `b6b0a32`? | At `a445e14`? | How it is recorded now | Test (kernel `tests/file_uses.rs` unless stated) | Unfixed |
|---|---|---|---|---|---|
| Theme settings: the logo | **Yes** | Yes (same code) | `ConfigStore::watch` on every write of `theme.settings.<id>`; configuration read again before each collection | admin `themes.rs` `a_themes_logo_is_kept_by_garbage_collection` (the real settings route, the real logo path, the page and `/files/<id>`) | Failed: logo `null`, file gone |
| Other theme options | No (choices and booleans only; no file option exists) | — | Covered by the same watcher if one is added | — | — |
| Site settings, placements and pieces, listings, mail texts, stage sets, search and card settings, presentations, entry forms, interface overrides, text formats | Possible wherever a document holds a file's id, address or markup naming one | Yes | `ConfigStore::watch` (every set, removal, rename, import), all documents alike | `files_configuration_and_key_value_entries_name_are_kept` (a document naming a file by id) | Failed |
| Menus (a link to a file) | **Yes** | Yes | The same | `a_file_a_menu_links_to_is_kept` | Failed |
| Configuration translations (overlay documents) | Possible (they are documents) | Yes | The same | covered by the watcher; no test of its own | — |
| Configuration import (an export archive applied) | **Yes** | Yes | The import's transaction records each written document | `a_file_an_imported_document_names_is_kept` | Failed |
| Formatted text in item fields (rich HTML) — images and links, renditions | **Yes** | Yes | Media entity hooks read every value through `Namer` (the text pipeline's parser, and the format's own rendering) | `an_image_in_rich_text_is_kept`, `a_link_and_a_rendition_in_rich_text_are_kept` | Failed |
| Formatted text in Markdown | **Yes** | Yes | The same (the format renders it, then its URLs are read) | `an_image_in_markdown_is_kept` | Failed |
| Other item values (links, URLs, JSON, a bare id) | Possible | Yes | The same walk (`corlith_media::named_files`) | unit `named::tests` | — |
| Account cards, terms, translations | Cards, terms and translations are entities: their fields were counted; their text was not | Yes | The entity hooks (each translation is a row of its own) | covered by the entity path | — |
| Revisions (an older revision still names a file; restoring it) | **Yes** | Yes | A file a save stops naming is kept for the revision that named it (`~revision`, `FileStore::sync_entity`), while the item exists; `record_existing` for older revisions | `a_file_an_older_revision_names_is_kept_and_the_revision_restores` (the revert succeeds with its file) | Failed: file collected |
| Pending versions | No (recorded since the sixteenth review) | — | Unchanged | sixteenth review `g3_…` | — |
| Working copies (autosaved edits) | **Yes** | Yes | `editorial::working::save` records in its transaction; copies removed are forgotten before each collection | `a_file_a_working_copy_names_is_kept` (kept, then released and collected once discarded) | Failed |
| Unsaved previews | No: nothing is stored | — | — | — | — |
| Scheduled changes | No: a schedule stores the item, action and time, no values | — | Classified | tripwire | — |
| Redirects (a target that is a file's address) | **Yes** | Yes | `save_redirect` / `delete_redirect` in their transaction; removed ones forgotten before each collection | `a_file_a_redirect_leads_to_is_kept` | Failed |
| Key/value entries: plugins' data and settings | **Yes** (by address or id) | Yes | `KvStore::watch` on every set and removal (both stores the kernel builds) | `files_configuration_and_key_value_entries_name_are_kept` | Failed |
| Plugin-owned files | None exist: no plugin capability stores a file | — | — | — | — |
| A plugin page's own markup | Not stored by the site | — | Not read (open item) | — | — |
| Audit records, operational events, jobs' payloads, mail deliveries, caches, search index, idempotency copies, secrets | No: history, queued work or derived copies | — | Classified `NotAUse` with the reason | tripwire | — |

**Fail safe.** Before each collection (`file_uses::collect`, the hourly job's path) configuration is read and recorded again, and working copies and redirects that are gone are forgotten by a statement that checks they are gone (`FileStore::forget_orphans`). What a holder recorded is forgotten only when the holder is gone; when in doubt a file is kept (open item (b)).

**Existing sites.** `file_uses::record_existing` (run by the collection job when needed, or `corlith db record-file-uses`) records what every item and revision, configuration document, key/value entry, working copy and redirect names, then marks the site recorded (`USES_VERSION`). `MediaService::collect_garbage` collects nothing until the mark is there. Test `existing_uses_are_recorded_before_anything_is_collected` (rows written past the stores, as an older version stored them; the collector refuses, then the job records and keeps both).

**Changed behaviour, and the tests changed with it.** A file removed from an item is no longer released: it stays in use while the item exists (open item (a)). Three earlier tests asserted the release and now assert the new rule, each more strictly than before: media `references_make_files_permanent_and_garbage_is_collected` (the dropped photo is kept by one `~revision` row that shows nothing, collection takes only the orphan, deleting the item releases all three), kernel `composition.rs` `files_in_parts_follow_the_writer_rule_and_are_tracked` (the removed image's rows show nothing; deleting the page releases it), and the cache harness's theme input "the logo's file deleted" is gone: no write path can delete a file while it is the logo (a refused deletion still passes through the gate, which moves the change counter, so it is no "unrelated change" either); the refusal is asserted in admin `a_themes_logo_is_kept_by_garbage_collection`, and the harness's module documentation says so. `FileStore::sync_references` (the crate's own API, without revisions) still releases.

**Access.** Only a row of a field showing the file may let a viewer of the item see a private file (`FileReference::shows`, applied in `MediaService::may_view`); `~named`, `~revision` and `~kept` rows keep a file only. The media library's usage list names an item through a `~revision` row only to those who may view it unpublished (as for pending versions, seventeenth review H9).

**Tripwire.** `every_stored_column_says_whether_it_can_name_a_file` compares `file_uses::PLACES` (145 columns, each `Recorded(how)` or `NotAUse(why)`) with every text and JSON column the migrations create, and refuses raw steps that create a table or add a column.

**Reversible collection.** Not built; recorded under "Owner decisions" in the ROADMAP (a third file state on four databases, a restore path through the gate and a purge job).

**Mutations (SQLite; each made the named tests fail, then reverted):** values not read for named files (rich text, link and rendition, Markdown); what left an item not kept for its revisions (revision); working copy not recorded (working copy); redirect not recorded (redirect); key/value writes not recorded (configuration and key/value); configuration sets not recorded (configuration and key/value, menu); imports not recorded (import); collection not gated (existing sites). Not discriminated by a test: `FileReference::shows` in `may_view` — `visible_fields` never contains a `~` marker, so removing the filter changes nothing observable; it is kept as a second guard.

### The other findings

| Finding | What changed | Test | Unfixed / mutation |
|---|---|---|---|
| X1 | A page-cache hit's metadata is capped by the time its entry has left (`lifetime::left_of`); pages rendered without the cache (signed-in, over the variant cap, after a cache failure) run in `lifetime::bounded` and are capped (`lifetime::capped`); `public_document` takes the bound of the body it sends (feeds, sitemap index and pages; `robots.txt` has none). The "max-age says so too" wording is corrected in ARCHITECTURE and in the thirtieth review | cache `a_declared_lifetime_bounds_the_value_and_everything_made_of_it` (the hit 30 s later: `max-age=10`), `a_single_flight_follower_inherits_the_leaders_lifetime`; admin `a_listing_relative_to_now_drops_an_item_as_it_ages` (page and feed headers ≤ 59 s, a signed-in render ≤ 59 s, a hit just under the bound ≤ 1 s, out just over it) | Unfixed: the hit test fails (`Seconds(40)` ≠ `Seconds(10)`). Mutations: hits keep their stored max-age — cache test fails; a cache read declares nothing — both cache tests fail; public documents ignore their bound — listing test fails |
| X2 | The catalogues and the running versions they were read from are one value (`PackageState`), stored whole; a sync holds one async lock across compare, load and store and compares again under it; the catalogue route syncs | kernel `thirty_first_review.rs` `x2_syncs_racing_a_removal_never_keep_the_removed_wording` (pause points between load and store, `SyncPoint`, test-only) | Unfixed (the two-lock code with the same pause points): fails — the removed package's `fr` catalogue kept. Not discriminated: the lock alone (with the single-value store the final state is right without it; the lock saves the redundant load) |
| X4 | No `audit.failure_detail` for refusals (validation, not found, access denied, unauthenticated, conflict); the text through `governance::detail_text` (the events redaction, then 1 000 characters); `"origin": "plugin"` for a package's words; at most `FAILURE_DETAILS_PER_MINUTE` (10) details per actor per minute per process (token buckets of `corlith_api::limits`), past which the failure is recorded and the text logged; the schedule path the same | `x4_a_failure_detail_keeps_no_secret_shape` (connection strings, credentials in URLs, presigned signatures, bearer tokens, key material, named secrets, invisible characters, the length bound); `x4_details_are_marked_skipped_for_refusals_and_bounded_per_actor` (a refusal writes exactly the attempt and the failure, as before the thirtieth review); kernel `governance` `a_failed_operations_record_names_the_errors_kind_only` (refusals now two rows) | Mutations: refusals write details — both tests fail; details not bounded — the flood test fails; text not redacted — the secret test and `x8_a_failed_account_action_is_recorded` fail |
| X5 | The memory and chain backends' memory tiers keep each entry's deadline on the clock's monotonic reading as well as its wall-clock expiry, and drop it at whichever comes first (`memory::deadline`): a wall clock stepped back no longer lengthens what a process serves from memory (the database tier, compared across instances, still follows the wall clock: recorded); no floor or jitter (a floor re-introduces staleness of its length; recorded in ARCHITECTURE with the wall-clock and synchronized-expiry limits); the no-spawn rule enforced by a tripwire | kernel `listing_work_never_leaves_its_task`; cache `memory::tests::backend_expires_and_invalidates` (the wall clock stepped back an hour, the entry still expires on time), `a_declaration_on_a_spawned_task_is_not_seen`, `a_bound_caps_max_age_and_a_hit_offers_what_is_left` | Mutation: a `spawn` in the listings module — the tripwire fails. A type that cannot cross a spawn was tried (`Bounded` not `Send`) and dropped: the cache's own futures hold it across awaits and must be `Send` |
| X6 | "a page does not outlive a scheduled unpublish" corrected to "… the run that performs it" in the thirtieth review | — | — |
| X7 | The scanner's blind spots are a self-test of known misses; the record lists them | admin `the_scanners_known_blind_spots_are_misses`; the shapes it sees, mutation-checked one by one (below) | See below |
| X8 | `run_account_action`'s failure arm and the catalogue re-checks of `within`, `update_overrides` and the catalogue route tested | `x8_a_failed_account_action_is_recorded`, `x8_within_overrides_and_the_catalogue_route_sync_the_packages` | Mutations: `within` does not sync — fails; the catalogue route does not sync — fails. Rust 1.97: no 1.97 toolchain is installed (`rustup toolchain list`: stable only); `cargo +1.97 check` was **not tried** |

### Tests that did not prove their claim

| Test | Now |
|---|---|
| `a_declared_lifetime_bounds_the_value_and_everything_made_of_it` | Asserts the HTTP header on a hit after time advanced (`max-age=10` 30 s on); the follower is its own test |
| `a_listing_relative_to_now_drops_an_item_as_it_ages` | The clock starts in the minute the item turns a day old; 58 s on it is still listed (from the cache, a hit offering ≤ 1 s), one second past the bound it is out; page, feed and signed-in headers asserted |
| `collected_files_invalidate_what_names_them` | Kept for what it shows (W8, the invalidation); the theme's real logo path is `a_themes_logo_is_kept_by_garbage_collection` |
| Bylines off | `Expect::Cleared`: `/entity/owner` of the item page's own props is `null` after and was set before; the page-wide substring check (`Expect::Replaced`) is gone |
| `the_scanner_sees_wrapper_callers_qualified_calls_and_macros` | Mutation-checked shape by shape (below) |
| `package_catalogues_follow_installs_upgrades_removals_and_overrides` | Kept; `within`, the catalogue route and the race are the two kernel tests above |

**The scanner's self-test, shape by shape (admin `cache_surfaces.rs`, SQLite).** Each mutation of the scanner made `the_scanner_sees_wrapper_callers_qualified_calls_and_macros` fail: a method called through a name its type is held under no longer followed; `Type::method(&value, …)` no longer followed; a call through a module path no longer followed; a bare call no longer followed; macros no longer read; `CacheBin::…(&bin, key)` no longer read; keys bound by `let` no longer traced. Counting a method call through any receiver made both it (`other.found` counted) and `the_scanners_known_blind_spots_are_misses` fail. Uncached renders left unbounded made `a_listing_relative_to_now_drops_an_item_as_it_ages` fail (the signed-in page's header).

**Also found.** Two test uploads of the same bytes by one owner are one file (deduplication), so the first version of the configuration and key/value test kept "both" files through one record — a weaker test than it looked; each upload of the new tests now has bytes of its own. Not a product defect.

**Runs after the last change** (commit "Keep every file something names; bound HTTP reuse by what is left"): the complete suites of `corlith-text`, `corlith-entity`, `corlith-media`, `corlith-cache`, `corlith-kernel`, `corlith-admin` and `corlith-cli` (`--all-features`) — PostgreSQL 1 587 passed, MySQL 1 587 passed, MariaDB 1 587 passed, none failed or ignored; SQLite 1 585 passed and 2 failed: admin `translations.rs` `the_page_cache_never_serves_one_language_for_another` (page-cache hits fewer than counted) and `cache_surfaces.rs` `the_search_page_follows_its_inputs_at_the_default_interval` ("an unrelated change left the surface uncached"). Both passed when run again on their own (three times each, but the first once more failed one run in three); the first also fails one run in six on the base commit `b6b0a32` (run for this record), so it is a pre-existing timing dependence on SQLite, recorded as an open item; the second was not run on the base commit. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean. Not run: Playwright, fuzz targets, GitHub workflows, the suites of crates not touched here, a build with Rust 1.97 (not installed). React and the Fluent catalogues were not changed.

**Corrected by the thirty-second review** (its status table has the evidence). These rows of this record were overstated:

- "Each place … records what it names, at write time, **in the writing transaction where it has one**": entities recorded after the commit, by a handler whose failure was only logged (Y3), and subtype documents do not record at all (open item (b)). Since the thirty-second review's fix pass, entity writes record in their own transaction; subtype documents still do not.
- Revisions row, "kept … while the item exists": it was kept by the item, not by the revisions, so account-card revisions trimmed to five kept their files until the account was deleted, and nothing a revision named could be deleted through the library (Y1). Open item (a), "no revision is ever pruned", was false.
- "Fail safe … configuration is read and recorded again … when in doubt a file is kept": the reading replaced rows from a snapshot, so it could release a file a concurrent write had just recorded (Y2).
- Tripwire, "refuses raw steps that create a table or add a column": by substring, which missed `ALTER TABLE … ADD c` and `CREATE VIRTUAL TABLE` (the search index's, on SQLite), and it read no UUID column (Y8).
- `a_single_flight_follower_inherits_the_leaders_lifetime` was listed as an X1 test: it is a regression guard that passes on `b6b0a32` too (relabelled in its documentation).
