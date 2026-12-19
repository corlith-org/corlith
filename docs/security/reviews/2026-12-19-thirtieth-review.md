# Thirtieth security review — 2026-12-19

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `c0ef893` with `git show`, `git log`, `git diff a28683b c0ef893`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the twenty-ninth review, `git diff a28683b c0ef893`:

- `68a2e1b` "Close the twenty-ninth review's findings in code and tests".
- `d5b0167` "Record the twenty-ninth review's fixes and what remains" (status table, ROADMAP, ARCHITECTURE).

The status table appended to the twenty-ninth review, the ROADMAP lines, `ARCHITECTURE.md`, code comments and commit messages were treated as claims to test, not as evidence. Line numbers are at `c0ef893`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, library or server behaviour that I did not observe.

---

## Summary

- **The cache fix is correct for the bug it names, and it is the right invariant.** `ChainBackend::snapshot` (`cache/src/chain.rs:130`–`:135`) now stamps with the sequence the instance's tag-version view was synced at. Every memory-tier read made during a computation is validated against a view at least that new, so the stored value reflects every invalidation up to its stamp. Any later invalidation of one of its tags makes it invalid in the database tier at once, and on the computing instance at its next sync. I enumerated the interleavings below and found no path by which a value computed from pre-change state is stored as valid after the change, **provided the view itself is complete up to its sequence**. That proviso does not always hold (W1, pre-existing).
- **The bug is in the public `main` branch.** `origin/main` has one commit touching `chain.rs` (`0b4db33`, the initial commit), and there `snapshot` returns `self.back.snapshot()`, the database's sequence now. Its defaults are the ones that expose it: chain backend, `sync_interval_ms = 1_000`. See "The cache fix" for its reach and duration. It should be disclosed.
- **The audit changes (V1–V3) hold** for what I traced. A crafted target cannot evade V3's rule, because targets are derived from validated original names. Search, count and rows agree.
- **V7 holds.** The `ETag` is a digest of the body, so a `304` confirms only the current body (W5 is a cosmetic `Vary` gap).
- **V8 and V9 hold,** and their new tests discriminate.
- **The harness is much stronger.** It asserts absence and status, a hit of the surface's own key, and the default interval, on instance one. Two problems remain:
  - its tripwire still cannot see a new caller of a caching wrapper (W3);
  - several security-relevant inputs are still not exercised (W4).

  The ROADMAP line correctly stays unticked, but "everything else is written and passing" overstates.

**Counts:** 0 High, 0 Medium, 4 Low (W1–W4), 4 Info (W5–W8).

---

## The cache fix, worked through

**Model.**

- Each instance holds `TagVersions { seq, floor, versions }`.
- A sync reads `(seq, tags with since < version <= seq, floor)` (`cache/src/database.rs:169`–`:191`).
- A memory hit is valid if `stamp >= floor` and no known tag version exceeds the stamp (`backend.rs` `is_valid`).
- The database tier checks the **current** maximum version of the entry's tags and the floor on every read (`database.rs:195`–`:213`).
- Writes happen only through `get_or_compute*` and `get_or_render`, with the snapshot taken by the crate before the closure runs (`cache.rs:705`, `:802`). `put*` exists only under `cfg(test)` or feature `testing`, which no production crate enables (`grep` of every `Cargo.toml`).

**Interleavings checked (two or three instances, A, B and C).**

1. **A reads stale memory, B invalidates T at V, A computes, A writes.**
   - A's view seq is S < V, because A has not synced past V. The value is stamped S and tagged T.
   - Database tier: `V > S`, so it is invalid at once, for every instance.
   - A's memory: it is valid until A's next sync learns V, then invalid. This is within the documented bound.
   - Under the old code the stamp was the database seq (≥ V), so the entry was valid everywhere. That is the bug, and it is fixed.
2. **A's own invalidation racing its own compute.**
   - Snapshot S is taken. A's write commits and its after-commit `invalidate_tags` applies T→V locally (V > S). The compute stores stamp S.
   - The value is invalid locally and in the database. This is conservative.
   - `ahead` only avoids stamping *after* an own invalidation below it, which would only cost hit rate (see W4(f)).
3. **A compute that spans a sync.** Memory reads after the sync are validated against a newer view, which is at least S. The stamp S is lower than what the data reflects, so this is conservative.
4. **Database-tier read versus write ordering.**
   - `set` stores the entry with stamp S. A later read checks `max(version)` at read time.
   - An invalidation committed between A's compute and A's `set` has a version above S, so it is caught.
   - `is_valid` reads versions, then the floor. That ordering is still right against `prune`.
5. **Truncated sync and tracker overflow.**
   - A truncated sync sets `floor = seq = changes.seq`. Entries stamped at the floor stay valid, and everything older is invalid.
   - On overflow, `apply` can raise the local floor above `seq` (to the newest local version). Stamps at `seq` are then invalid locally until the next sync.
   - `ahead` forces that sync at the next snapshot. This is safe.
6. **Instance that only writes.** It never calls `get`, so it never syncs on its own. `ahead > seq` forces a sync before its next snapshot. Without `ahead` it would only produce entries that are invalid at once, which is not a disclosure.
7. **Failed sync.** `snapshot` and `get` return `Err`.
   - `synced` is not advanced, so the next call retries.
   - `PageCache::render` renders without the cache when nothing ran (`kernel/src/pages.rs:550`–`:557`).
   - No entry is stored with a stale stamp. This fails closed.
8. **Sequence wrap.** `i64` with `saturating_add` cannot wrap in practice. Not a concern.
9. **Plain reads (`get`, `get_json`, `get_rendered`).** They store nothing, and their staleness is the bound's. `PathService::found` reads with `get_json`, then writes through `get_or_compute_json` with a re-read under the snapshot (`kernel/src/paths/mod.rs:756`–`:791`). This is sound.

**Remaining stale window.**

- **What is stale.** Within `sync_interval` (1 s by default), another instance's memory tier serves:
  - configuration documents (card field audience, bylines, menus, site name, placements, search settings, theme documents);
  - values computed from them.
- **What is not stale.**
  - Item visibility, unpublishing and grants are read fresh: entities and principals are not cached (`pages.rs:32`–`:34`).
  - Pages are keyed by the decision epoch, which is read from the database for every request.

  So an unpublished or revoked item is not shown from a stale page. Configuration-driven hiding (a field made private, bylines off, a piece's role condition) can be served for up to the interval.
- **Is the bound documented?** ARCHITECTURE "Caching" states it as a property with its bound, "never served … at or after `T + sync_interval`". **That bound is not unconditional** (W1, W2).

**Cost.**

- **Hit path (page cache hit).** It is unchanged: `get` still syncs only when due.
- **Miss path.**
  - Previously one `SELECT` of the sequence per snapshot.
  - Now nothing at the default interval unless a sync is due or an own invalidation is ahead.
  - At interval 0, it is a full sync of three statements instead of one.
- **Forced syncs.** They happen at most once per own invalidation, and each invalidation already costs a write transaction. There is no amplification.
- **Not new.** The `synced` mutex serialises concurrent readers during a sync.

**Reach and duration of the bug on public `main` (for the disclosure).**

- **Reach.** It needs two processes with the chain backend on one database: two app servers, or presumably a command-line process writing configuration while a server runs. I did not confirm that the command line builds a chain cache.
- **Duration.** A page rendered within the window was stored valid. It lived until the first of:
  - its TTL (`page_ttl_secs`, default 300 s, applied through `CacheMetadata::max_age`, `cache.rs:144`–`:149`);
  - the next decision-epoch move (any entity write or gate change);
  - the next invalidation of one of its tags.
- **"Valid for good"** in the status table overstates this for pages. For an entry without a TTL, it holds until the next invalidation of one of its tags.
- **What leaked.** What the status table lists: a card field made private and bylines turned off, still shown to anonymous visitors, plus old menus, site name, placements and search settings.

---

## Findings

### W1 (Low; confirmed by reading; the race timing is suspected; pre-existing). A sync can miss an invalidation, so the staleness bound and the fix's argument do not hold unconditionally

- **The cause.** `DatabaseBackend::changes` (`cache/src/database.rs:169`–`:191`) runs three statements:
  1. it reads `seq`;
  2. it reads tag rows with `version > since AND version <= seq` (`:177`–`:178`);
  3. it reads the floor.
- `cache_tags` keeps **one row per tag**, upserted with the newest version (`:141`).
- **Scenario.**
  - B invalidates T at 6. A's sync reads `seq = 6`.
  - Before A's tag read, C invalidates T again, so the row now holds 7.
  - A's tag read (`5 < version <= 6`) does not return T. A applies `seq = 6` without T, and its cursor moves past 6.
  - A's memory entries tagged T with stamps below 6 remain valid in A's view until a later sync sees `T@7`. That is at least one further interval after the sync that "began after T".
  - If T is re-invalidated inside the gap of each sync, the miss repeats. Hot tags make this plausible on a busy site: `entity_list:<type>` on every save of that type, and `kernel:authority`.
- **What still holds.** The new stamp keeps the database tier and the other instances safe here: the overwriting version is above any stamp A takes from seq 6. The exposure is A's own memory tier, for longer than documented. ARCHITECTURE ("never served by any instance at or after `T + sync_interval`") and the module documentation (`chain.rs:11`–`:15`) claim more than this.
- **Fix at the invariant.**
  - Make a sync complete up to the sequence it applies. Drop the upper bound and apply every tag row with `version > since`: rows above `seq` are committed and only make the view stricter.
  - Or read the sequence and the tags in one snapshot (a `REPEATABLE READ`/serialisable read transaction on servers).
  - Test it with a hook between the two reads (feature `testing`): invalidate T twice around it, and assert that the first sync invalidates T's entries.

### W2 (Low; confirmed by reading; pre-existing). The sync schedule follows the wall clock, so stepping the clock back suspends syncing

- `sync_if` decides `due` as `after(last, interval) <= started` with `started = self.clock.now()` (`chain.rs:100`–`:105`). In production that is `SystemClock` = `Utc::now()` (`cache/src/clock.rs`).
- If the system clock steps back by Δ (an NTP correction, or a VM restore), every read sees `started < last + interval` until the clock catches up. The memory tier is not synced for up to Δ + `sync_interval`.
- **What is stale meanwhile.** Revoked configuration-driven visibility (W1's class) is served for that long on that instance.
- **Fix.**
  - Treat `started < last` as due.
  - Or schedule syncs from a monotonic `Instant` kept beside the injectable clock. Expiry can stay on wall time.
  - State the dependency in the bound.

### W3 (Low; confirmed by reading). The tripwire still cannot see a new caller of a caching wrapper, a fully qualified call, or a hand-rolled cache

`every_cache_call_and_bin_is_a_surface_of_the_harness` (`admin/tests/cache_surfaces.rs:1757`) counts textual call sites of six method names. Each of the following adds a cached surface without failing it:

1. **A new caller of an existing wrapper.**
   - `PathService::found` (`kernel/src/paths/mod.rs:756`) is the cache call `("paths/mod.rs", "key")`, counted twice (`get_json` and `get_or_compute_json`). Its four callers (`:796`, `:862`, `:896`, `:917`) are invisible to the scan. A fifth `self.found(&format!("{LOOKUP}:…"), …)` with new inputs adds a surface with no table entry and no failure.
   - The same applies to `cached_sitemap` (`kernel/src/paths/resolve.rs:417`, callers `:529`, `:582`).
2. **A fully qualified call.** `CacheBin::get_or_compute_json(&bin, key, f)` is not preceded by `.` (`cache_surfaces.rs:1640`).
3. **A call generated by a `macro_rules!`** in another file.
4. **A process-local cache** (`Mutex<HashMap<…>>` or `OnceLock`) holding content. The tripwire does not look for these. My `grep` found none new besides those ARCHITECTURE lists; see the table below.

The harness module documentation and ROADMAP say the tripwire covers "every cache call".

**Fix at the invariant.** Register surfaces at run time rather than by text:

- each `get_or_compute*` or `get_or_render` key must begin with a prefix from one table in the kernel, checked by a debug assertion in `CacheBin` (or under `observe`);
- the harness reads that table and requires a surface per prefix.

Failing that, also count calls of the known wrappers, and say "textual call sites" in the record.

**Process-local caches (grep of `OnceLock`, `LazyLock`, `Mutex<HashMap`, `RwLock<HashMap`, `BTreeMap`, `moka`, `lru`, `static`):**

| Cache | Holds content needing invalidation? | Covered by |
|---|---|---|
| Plugin decision cache (`plugin/src/admission.rs:466`) | Yes (decisions) | Epoch tests in the plugin and kernel crates |
| Compiled themes, tokens, `tokens_known` (`kernel/src/themes/mod.rs:283`–`:291`) | Theme output only, keyed by identity and epoch | Theme surfaces of the harness (indirectly) |
| Rendered text `Memory` (`kernel/src/text.rs:354`) | Yes | Harness "rendered text", checked through `memory_hits` |
| Interface package catalogues (`kernel/src/language/interface.rs:92`) | Yes (public interface text) | **None.** This is an open item, as the ROADMAP states |
| Plugin state, hook registrations (`Plugins`, `HookBus`) | Decides `bypass_reason` | Refresh loop. Not a cache question, but instance one serves pages without a newly installed plugin's decisions until its refresh |
| Theme logo (formerly `logos`) | — | Now in `corlith-cache` (W8) |
| Rate-limit buckets (`api/src/limits.rs:23`, `kernel/src/host.rs:83`, `text.rs:310`), flight locks, SSR breaker, `UNIQUES`, permission and display registries, i18n statics, `terms.rs` `LOCKS`, `events.rs` `CAPTURED` | No content | — |

### W4 (Low; confirmed by reading). Security-relevant inputs the harness still does not exercise, and one assertion weaker than the test it replaced

- **(a) A presentation that hides a field, read on the item page.**
  - The "display documents" surface changes only the presentation's label, and only on the kernel document (`admin/tests/cache_surfaces/table.rs:22`–`:68`).
  - A field removed from the public `full` presentation is the exact class the stamp bug produced: a configuration document stale in memory, and a page built from it. It is not exercised on any page.
- **(b) Per-language sitemaps and feeds.**
  - `sitemap:e{epoch}:{code}:{n}` (`resolve.rs:448`, `:582`) and `feed:e{epoch}:{name}:{code}` (`kernel/src/listings.rs:1798`) are read only in the site language.
  - Not exercised on the sitemap: an item marked not to be indexed, and an alias changed (the alias can carry an embargoed title, the S1 class).
- **(c) Anonymous view revoked.** It is exercised on the home page, the item page and feeds only. Listing, term, search, card, sitemap and anonymous-menu surfaces rely on the epoch and authority tag without a per-surface check. This is acceptable by mechanism, but it is not "each input".
- **(d) Bylines turned off** (`table.rs:1060`–`:1067`).
  - The harness asserts that `"Ada Lovelace"` is absent.
  - The removed test asserted `props.entity.owner == null` (`543acd3^:crates/corlith-admin/tests/cards.rs:421`).
  - A regression that falls back to the account's username passes the harness. Rule 4 (`docs/AGENTS.md`) asks for the stronger assertion.
- **(e) Signed-in pages.** `a_signed_in_visitors_page_is_never_served_from_the_cache` (`cache_surfaces.rs:1358`) covers the item page only. By reading, all six handlers pass the visitor's own principal to `PageCache::render` (`admin/src/site.rs:144`, `:260`; `terms.rs:283`; `listings.rs:481`; `search.rs:82`; `cards.rs:651`), and `bypass_reason` is generic. The record's "signed-in pages shown never to be cached" is proved for one kind of six.
- **(f) The `ahead` forced sync** (`chain.rs:131`–`:133`) has no test. It affects hit rate only (see the worked cases), but it is new code.

**Fix.** Add (a), (b) and (d) with "absent" assertions. Loop (e) over `CachedPage::ALL`. List (c) as a mechanism-covered input in the harness module documentation.

### W5 (Info; confirmed by reading; the language resolution is suspected). `public_document` is sound; sitemap pages lack `Vary` when the language comes from a header

`PageCache::public_document` (`kernel/src/pages.rs:642`–`:685`):

- **The `ETag`.** It is strong: the first 16 bytes of the body's SHA-256. It varies wherever the body varies (language, host, data).
- **What a `304` can confirm.** It is sent only when the client's tag equals the current body's, so it cannot confirm hidden content. `W/` is stripped, which is correct for `If-None-Match`'s weak comparison. `*` gives `304`, which is permitted for an existing resource.
- **`Vary`.** Listing feeds add `Vary: accept-language` (`admin/src/listings.rs:609`). Sitemap pages (`resolve.rs:554`) take a `RequestLanguage`, which can be resolved from `Accept-Language` (`kernel/src/language/resolve.rs:57`), and they send no `Vary`.
  - With `page_http_max_age_secs > 0`, a shared cache may serve one language's sitemap to another.
  - At 0 (`no-cache`) revalidation corrects it.
  - This is public anonymous data, so there is no disclosure.

**Fix.** Add `Vary: accept-language` when the language source is the header.

### W6 (Info; confirmed by reading). V1's "kind only" drops the error text from the tamper-evident record

`governance::failure` (`kernel/src/governance/mod.rs:884`–`:887`) and `schedule::failed` (`kernel/src/editorial/schedule.rs:771`–`:774`) now log the text through `tracing::warn!` and record only `Error::code()`.

- **The disclosure fix is right.** But investigators with full rights lose the text from the hash-chained log. It survives only in process logs, whose retention and integrity the project does not control.
- **Log noise.** Every failed audited operation, ordinary validation failures included, is now a `warn`.

**Suggest.** Keep a truncated text in a field read only by a narrow holder set (for example `UNCLASSIFIED_READERS` or a dedicated audit permission), or record that operators must retain logs for this. Log validation failures at `debug`.

### W7 (Info; confirmed by reading). Remaining audit residue after V1–V3

- **`content.stage.move` still records `version` (`live` or `latest`) and `set`.** It still tells an `audit.view`-only reader that an item they may not view exists and is in a workflow. This is owner decision (d) and is recorded.
- **`Searched::by` reads `SELECT DISTINCT target … WHERE action = 'config.translation.update'` for every search** (`kernel/src/governance/audit.rs:473`–`:484`).
  - It is correct: rows, search and count agree.
  - A NULL action or target is excluded by the `NOT (… AND … IN …)` form, which fails closed.
  - Its cost depends on an index on `action`, which I did not check.
- **A crafted target cannot reach `readers_of`'s target rule.** Targets come from `save`'s validated original names. A target that parses as no overlay fails closed.
- **Prefix classification (`actions::DOCUMENTS`) uses `starts_with`.** A future document named, for example, `menu.something_else` would take `MENU_READERS`, which still fails toward fewer readers than open.

### W8 (Info; confirmed by reading; reach suspected). The theme logo's invalidation rests on "every file write passes the gate"

The logo is now `logo:{id}` in the kernel bin, tagged only `kernel:authority` (`kernel/src/themes/mod.rs:614`–`:624`). Upload and delete do go through `run_media_action` (`kernel/src/media.rs:511`, `:885`). `MediaService::collect_garbage` (`media.rs:595`) deletes files without the gate.

- **Whether a logo file can be collected** (it is not counted as a use) could not be determined by reading the kernel alone.
- **The consequence is a broken image URL, not a disclosure.** The value holds only a public file's URL and size.

**Suggest.** Tag the value with the file's own tag, or invalidate the authority tag after a collection run that removed files.

---

## Tests that do not prove their claim

| Test | Assessment |
|---|---|
| `a_value_computed_from_a_stale_memory_read_does_not_outlive_the_window` (`cache/tests/database.rs:750`) | **Discriminates.** Under the old `snapshot` the page is stamped with seq 1 and `outer_b.get_json` returns it. It does not cover `ahead` (W4(f)) or W1's missed-row case. |
| `cache_surfaces.rs`, 41 surfaces × 2 intervals | Real absence and status assertions on instance one after a change on instance two, with a hit of the surface's own key. The default-interval run reads within the window, then after it, which is what exposed the bug. Gaps: W4 (a)–(e). Default-interval tests sleep 1 s in real time, so the suite is slow and timing-bound. |
| `every_cache_call_and_bin_is_a_surface_of_the_harness`, `the_cache_scanner_sees_every_call_shape` | **Do not prove "every cache call":** wrapper callers, fully qualified calls and macros are not seen (W3). The scanner test has no wrapper or fully qualified case. |
| `a_signed_in_visitors_page_is_never_served_from_the_cache` | One page kind of six (W4(e)). |
| "item page" / "the bylines turned off" | Weaker than the removed `owner == null` (W4(d)). |
| `a_failed_operations_record_names_the_errors_kind_only`, `a_failed_run_records_a_fixed_text_only` | Unit tests of the helpers. **They do not prove the record sites use them.** Reverting `run_action`'s `Err` arm (`governance/mod.rs:785`) to the old `json!({ "error": truncate(...) })` passes both. No integration test records a failed operation and reads it as an auditor. |
| `attack_an_auditor_reads_no_stage_no_embargo_time_and_no_token_name` | Discriminates (by its construction and the author's run, which I did not see). It does not cover a failed run's outcome. |
| `attack_older_translation_records_are_hidden_as_newer_ones_are`, `older_translation_records_are_read_by_their_originals_readers` | Discriminate V3: rows, redaction and search counts for four readers. |
| `a_translation_of_an_unclassified_document_fails_closed`, `every_translatable_document_kind_is_read_by_its_originals_readers` | Discriminate V2. The walking test fails for a schema prefix missing from its own table. |
| `a_change_whose_hooks_pass_their_deadline_is_rolled_back_by_the_gate` | **Discriminates V8's wiring:** with the call site back to the constant, the late change stands. |
| `a_detached_carry_outs_panic_is_logged_after_its_job_is_gone`, `…_error_is_logged_…` | Discriminate V9: they go through `carry_out_detached`. They rely on the current-thread test runtime running the spawned job during `yield_now`; on a multi-threaded runtime the probe could be missed, which would fail and not pass falsely. |
| `a_carry_out_job_whose_lease_runs_out_is_tried_again` | A characterisation test (no code changed on this path). It is timing-dependent: an 8.3 s hold against a 10 s lease and a 5 s heartbeat, so it may be flaky on a slow runner (suspected). |
| `public_documents_follow_the_pages_http_policy` | Discriminates V7's headers and the `304`. It does not check `Vary` (W5). It shows a tag change on publish, not on unpublish (the same mechanism). |
| `a_search_page_follows_the_index_job` | Discriminates the `INDEX_TAG` fix. |
| `a_bounded_transaction_cancelled_mid_statement_leaves_no_bound` | **Still does not discriminate** the pool's reset (author's admission, unchanged). |

## Record accuracy

- **ARCHITECTURE "Caching", the chain paragraph, and `chain.rs:11`–`:25`.** The bound "never served by any instance at or after `T + sync_interval`" is stated unconditionally. W1 (a missed tag row) and W2 (the wall clock stepping back) break it. Restate the bound with its conditions, or fix both.
- **ARCHITECTURE "The harness" and ROADMAP Phase 2.**
  - "counts every cache call" overstates (W3).
  - "Everything else is written and passing" overstates: W4 (a)–(e) are not exercised.
  - "Signed-in pages are shown never to be cached" is shown for one page kind.
  - Keeping the line unticked is right.
- **Twenty-ninth review status table, "Staleness bugs" 1.** "Then valid for good" overstates for pages: they were bounded by `page_ttl_secs` (300 s) and the next epoch move. For entries without a TTL, they lasted until the next invalidation of one of their tags. "Seen by the harness … stayed shown" is consistent with this.
- **ARCHITECTURE "Who may read an audit record".** It is accurate against the code read.
- **ROADMAP open items.** The `within_days` and interface-catalogue rests are accurate. Add W1, W2 and W4 (a), (b) and (d).
- **The ROADMAP edits to the twenty-eighth review's open item** (U2-era rows hidden by name; overlays now decided by target) match the code.
- **Rules.**
  - No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` added.
  - Every added `expect` and `panic!` is in `#[cfg(test)]` code or `tests/`.
  - `#[cfg(test)]` hooks inside production functions (`carry_out_detached`'s probe, `change_hooks_deadline`) compile out of release builds.
  - No prohibited product term added.
  - All three commits carry DCO sign-off and no AI attribution.
- **The `observe` feature.**
  - It is declared in `cache/Cargo.toml:19` and enabled only by `corlith-admin`'s `[dev-dependencies]` (`admin/Cargo.toml:45`).
  - With resolver 3, dev-dependency features are not unified into non-test builds.
  - The Dockerfile builds `--package corlith-cli --bin corlith`, and cargo-chef cooks the same.
  - `deny.toml`'s `all-features` and CI clippy's `--all-features` do not produce shipped artefacts.
  - Plugins (WebAssembly) have no path to it.
  - It holds only task-local lists, read by the task that opened the scope.

## What could not be determined by reading

- Whether the tests ran and passed on each backend, and whether the mutations listed in the status table were run.
- How often W1's gap is hit in practice: it depends on the read-committed visibility between the two statements and on the invalidation rate.
- Whether the command line builds a chain cache, and so whether a single server plus command-line configuration changes reached the bug on public `main`.
- Whether `collect_garbage` can remove a file used as the theme's logo (W8).
- Whether `audit_log` has an index on `action` (W7's cost).
- Whether the lease-expiry test is stable on slow runners.

## Can the Phase 2 cache line be ticked once the two stated rests close?

Not on those two alone. In addition:

1. Fix W1, and W2 or restate the bound. The bound is the documented security property the stale window rests on.
2. Exercise W4 (a), (b) and (d), and loop W4(e) over every page kind.
3. Make the tripwire see wrapper callers (W3), or reword "every cache call".
4. Get independent verification of the runs.

With those, the line is defensible.

## Verdict

**Go, with conditions, for adding this tree to the public `main` branch.** Nothing was executed for this review: no build, test, migration or mutation run.

The fix pass closes a real disclosure that exists on public `main` today, and it closes it at the right invariant. I found no High or Medium issue in the new code. W1 and W2 are pre-existing weaknesses of the bound that the fix relies on. They are limited to one instance's memory tier, and their consequence is staleness beyond the documented window, not stale data stored as valid everywhere.

Conditions:

1. **Disclose the chain-backend stamping bug** in the release notes or an advisory. Include:
   - its reach: two or more processes on the chain backend;
   - its duration: up to the entry's TTL (pages 300 s by default) or the next write;
   - what leaked: configuration-driven hiding, such as a card field made private or bylines turned off.
2. **Record W1 and W2 as open items**, and qualify the staleness bound in ARCHITECTURE and `chain.rs`. Better, fix W1: drop `version <= seq` from `changes`.
3. **Restore the `owner == null` assertion** for bylines turned off (W4(d), rule 4).
4. **Keep the Phase 2 line unticked**, and correct "everything else is written and passing" and "every cache call" (W3, W4).

---

## Status after the fix pass (author's record, awaiting independent verification)

Written by the author of the fixes, not by the reviewer. "Failed first" means the test was run against the code before the fix (or with the fix reverted) and failed; "mutation" names the change made to the fixed code and the databases it was run on. Every security fix here is **written, awaiting independent verification**.

| Finding | What changed | Tests | Failed first / mutations |
|---|---|---|---|
| W1 (sync misses an invalidation) | `DatabaseBackend::changes` reads every tag row above its cursor, no upper bound: a sync is complete up to the sequence it applies; a test-only pause between the sync's two reads (`DatabaseBackend::between_sync_reads`, feature `testing`) | cache `database.rs` `a_sync_between_two_invalidations_of_a_tag_sees_them` | Failed first on SQLite against the unfixed code ("still serves the old menu"). Mutation: the `version <= seq` bound put back — fails on PostgreSQL, MySQL, MariaDB and SQLite. Present at `a445e14` |
| W2 (wall clock stepped back) | `Clock::monotonic` (system: `Instant`; `ManualClock`: moved by `advance` and forward `set` only); the chain backend measures its sync interval on it | cache `database.rs` `a_wall_clock_stepped_back_does_not_suspend_syncing`; `clock.rs` unit test | Failed first on SQLite. Mutation: the interval measured on the wall clock again — fails on all four databases. Present at `a445e14` |
| The bound | Restated in `chain.rs`, `lib.rs` and ARCHITECTURE "Caching" as a security property with its number (1 s by default, on the instance's monotonic clock) and what it rests on | — | — |
| W3 (tripwire) | The scan also counts, one level out, every call of a function whose cache key is made from one of its parameters (directly or through a local bound from one) with the arguments the key is made from, every invocation of a macro holding a cache call, and fully qualified `CacheBin::…` calls; methods matched through `self` in an `impl` of their type, a name their type is held under, or a qualified call; free functions through a module path, in their own file, or where imported. Each such call site is an entry of the tables. The records now say "textual call sites", and what is not seen | admin `cache_surfaces.rs` `every_cache_call_and_bin_is_a_surface_of_the_harness`, `the_scanner_sees_wrapper_callers_qualified_calls_and_macros` (a shape each: self, field, qualified method, module path, bare, macro, `CacheBin::…`, and two that must not count) | The self-test passed at its first run against the new scanner (no earlier scanner had these shapes). Mutation: a method's calls through a name its type is held under no longer matched — the self-test and the tripwire both fail (SQLite). Not mutation-checked shape by shape |
| W4(a) | Surfaces "item page through its presentation" (`full` hides a field: absent from the item, its tree and its text), "summaries on the home page", "… on a listing page", "… on a term page" (a content type referencing terms) | admin harness, ×2 intervals each | New inputs; passed at their first run |
| W4(b) | Surfaces "sitemap in French", "listing feeds in French" (retitled, unpublished, unrelated), "sitemap of an item's address and indexing" (alias changed, then `noindex`) | admin harness | New inputs; passed at their first run |
| W4(c) | Surfaces "listing page access", "term page access" (404), "search page access", "sitemap access". Not an input of card pages: a card's visibility does not follow the anonymous role's permissions (ARCHITECTURE "Account cards"); first written as one, it failed as such, and was taken out with that reason recorded in the harness | admin harness | — |
| W4(d) | Bylines turned off: `Expect::Replaced` — "Ada Lovelace" absent **and** `"owner":null` shown (rule 4) | admin harness "item page" | — |
| W4(e) | The signed-in test loops over `CachedPage::ALL` (six kinds) | admin `a_signed_in_visitors_page_is_never_served_from_the_cache` | — |
| W4(f) | `ahead` | cache `database.rs` `a_value_computed_after_an_own_invalidation_is_kept` | Mutation: `behind` forced false — fails on all four databases |
| W5 | `RequestLanguage::vary` adds `Vary: Accept-Language` when the header chose the language (also when it named nothing usable while it may choose); sitemap pages and feeds use it (the feed's unconditional `Vary` replaced by it) | admin `caching.rs` `public_documents_vary_by_the_language_header_when_it_chooses` | Mutation: the sitemap's call removed — fails on SQLite. Present at `a445e14` (sitemap pages; feeds had an unconditional `Vary`) |
| W6 | A failed audited operation (`run_action`, `run_account_action`) and a failed scheduled change also write `audit.failure_detail` on the same target: the action, the error's kind and its text (1 000 characters at most). Readers: `Readers::Administrators` (new) — every other reader sees it redacted. Refusals (validation, not found) are logged at `debug` *(corrected by the thirty-first review, X4: refusals wrote a detail too, the text was not redacted, and `run_account_action`'s failure arm was not tested; changed there)* | kernel `governance` `a_failed_operations_record_names_the_errors_kind_only`; kernel `editorial.rs` `a_failed_run_records_a_fixed_text_only` | See the tests row below |
| W7 | Recorded (ROADMAP open item of this review). `authority_audit` has the index `authority_audit_action` (`action`, `at`), which `Searched::by` uses: answered by reading | — | — |
| W8 | `MediaService::collect_garbage` invalidates the authority tag after removing files, through the same after-commit invalidation as the gate (`pages::authority_changed`, now shared) | kernel `media.rs` `collected_files_invalidate_what_names_them` | Mutation: the invalidation removed — fails on SQLite; passes on all four with it |

**Tests that did not prove their claim.**

| Test | Now |
|---|---|
| `a_failed_operations_record_names_the_errors_kind_only` | A database test through `run_media_action` (so `run_action`'s error arm): reads the records as a holder of `media.administer` and as an administrator. Mutation: the error arm reverted to recording the error's text — fails (SQLite) |
| `a_failed_run_records_a_fixed_text_only` | An integration test through `schedule::run_due` (a `before_save` hook fails the save with a text naming the item). Mutation: the save's error arm records the error's text — fails (SQLite). The unit test of the fixed texts stays, renamed `each_failure_is_said_in_a_fixed_text` |
| `a_carry_out_job_whose_lease_runs_out_is_tried_again` | Waits for the job system to tell the handler to stop (a test-only watcher of the job's cancellation, by job id) instead of sleeping 8.3 s; what is left of timing is the job system's own: the batch finishes within the stop's grace (a tenth of the lease, one second). Run 20 times on each of the four databases: 80 passes |
| `a_bounded_transaction_cancelled_mid_statement_leaves_no_bound` | Now asserts that the pool hands back the same server session (`CONNECTION_ID()`, `pg_backend_pid()`). It **does** discriminate on MySQL and MariaDB: with the pool's reset removed it fails ("3" ≠ "50"). On PostgreSQL the abandoned transaction's rollback undoes `SET LOCAL` and a plain `SET` alike, so there it shows the outcome, not which of the two the code uses (recorded in the test) |

**The two stated rests of the Phase 2 line.**

- *Listing criteria relative to now.* The kernel has one clock (`AppContext::clock`, the cache's `Clock`, settable with `AppBuilder::clock`; the cache, files and listings follow it — no second mechanism). A listing relative to now counts from it rounded down to the minute and declares its results valid until the next minute (`corlith_cache::valid_until`, new `lifetime` module); the cache stores the value no longer, and the bound travels outwards to whatever is computed from it, read from the cache or computed, and to a rendered page's max-age. *(Corrected by the thirty-first review, X1: the max-age was bounded on the response that rendered the page only — not on page-cache hits, uncached renders, feeds or sitemaps. Fixed there.)* Tests: admin harness `a_listing_relative_to_now_drops_an_item_as_it_ages` (page, feed and piece on a manual clock; mutation: the declaration removed — fails on SQLite); cache `a_declared_lifetime_bounds_the_value_and_everything_made_of_it`. **This was a real staleness, present at `a445e14`** (`now: Utc::now()`): an item aged out of a listing stayed on a cached page for up to `page_ttl_secs` (300 s) and in a cached piece or feed for up to an hour. Not a disclosure (aging out is not an access decision).
- *Other time-dependent inputs.* Schedules: a page does not outlive the run that performs a scheduled unpublish or publish *(corrected by the thirty-first review, X6: not the schedule's time — a late or stopped job delays the change for every reader, cached or not, because the item is unchanged until the run writes it)* — the run writes the item, which moves the change counter (harness surface "item page on its schedules": unpublish → 404, publish → shown). Embargo is a scheduled publish (the same). The "outdated" flag of translations is set by a write. A `relative` date presenter is formatted by the browser from the stored time. No other cached surface reads the time.
- *Interface package catalogues.* Test admin `interface.rs` `package_catalogues_follow_installs_upgrades_removals_and_overrides`: a package with a catalogue installed, overridden, upgraded and removed on one instance, read on the other after its plugin state refresh. **It found a real staleness, present at `a445e14`:** the request path read the catalogues again only while some package was installed, so after the **last** package was removed its wording was served until the process restarted (failed first on SQLite). Fixed: the catalogues are compared with the running versions on every request, in `within` (web API, mail), and before overrides are checked.

**Also found.** The theme's logo is not counted as a use of its file, so garbage collection deletes a logo uploaded through the media library and named by no item after `media.gc_grace_secs` (six hours by default); with W8 pages stop naming it, but the file is gone. Not fixed here (an open item: counting the theme's settings as a use).

**Record corrections.** The twenty-ninth review's "valid for good" (staleness bug 1) is corrected there: valid until its lifetime ended or one of its tags was next invalidated (pages: `page_ttl_secs`, 300 s, or the next move of the change counter). ARCHITECTURE "The harness" and the ROADMAP no longer say "every cache call"; they say what the tripwire counts and what it does not see.

**Workspace `rust-version`.** 1.97 — the highest `rust-version` among the resolved dependencies (`cargo metadata`: wasmtime 51.0.2 and its parts); README, the from-source guide and CI (stable) agree. Built and tested with rustc 1.98.1 only: no 1.97 toolchain was installed to try it.

**Runs after the last change** (commit "List the failure recorder in the step-up coverage table"): the complete suites of `corlith-cache`, `corlith-listing`, `corlith-db`, `corlith-kernel` and `corlith-admin` (`--all-features`) on SQLite, PostgreSQL, MySQL and MariaDB — 1 261 tests passed on each, none failed or ignored. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean after it. Not run: Playwright, fuzz targets, GitHub workflows, the other crates' suites, a build with Rust 1.97. The ROADMAP Phase 2 line is ticked on this record; its verification is the independent reviewer's.
