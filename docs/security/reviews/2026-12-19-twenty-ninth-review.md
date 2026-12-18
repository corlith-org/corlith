# Twenty-ninth security review — 2026-12-19

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `cdbebd4` with `git show`, `git log`, `git diff fe41866 cdbebd4`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** Merge `cdbebd4`:

- `300fb45` "Close the twenty-eighth review's findings" (U1–U7 and missing tests 3, 4, 5 and 6).
- `543acd3` "Check every cached surface against its inputs": the harness `crates/corlith-admin/tests/cache_surfaces.rs`, the removal of `card_pages_and_bylines_follow_changes_made_on_another_instance` from `tests/cards.rs`, and the Phase 2 ROADMAP line "Cache with tag invalidation", now ticked.

The status table appended to the twenty-eighth review, the ROADMAP lines, `ARCHITECTURE.md`, code comments and commit messages were treated as claims to test, not as evidence. Line numbers are at `cdbebd4`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, library or server behaviour that I did not observe.

---

## Summary

- **U1 holds for the documents that exist today.** `translation_update(original)` (`kernel/src/governance/audit/actions.rs:187`) is chosen from the original's name, which the caller passes and which `save` checks exists (`kernel/src/language/configuration.rs:245`, `:263`). A caller cannot record a menu's overlay under the open action, because a menu document always starts with `MENU_PREFIX`. The translatable documents today are the site, subtypes, display documents, listings, stage sets, menus and the placements. Each now lands under an action whose readers match the original's own records.
  - **But the dispatch fails open (V2).** A new translatable document class falls through to `config.translation.update`, which every auditor reads, and no test notices. U3's principle was not applied here.
- **U2 holds.** File records are `media.administer` only. The rename to `Holders` is complete. Search, count and paging share one filter. `Searched::Except` is now reachable and covered by the matrix tests.
- **U3 holds as a mechanism, but the reviewed list contains entries whose reasons contradict the stated criterion (V1).** `content.stage.move` and `content.schedule.*` disclose the stage and embargo time of items that the reader may not view.
- **U4 holds.** The test discriminates (worked through below).
- **U5 is inert today, and it fails closed for revocations (V8).**
- **U6 holds.** The cancel test goes through the real handler and the job system. There is wiring residue (V9).
- **The cache harness is real evidence for what it covers.** It uses two `App`s, each with its own `Cache`, on one database, with real write paths. That coverage is narrower than the ROADMAP line and `ARCHITECTURE.md` now claim:
  - the assertion is "something differs", not "the protected content is gone" (V4);
  - it replaced a test that asserted 404 and a null byline (V4);
  - the tripwire has blind spots, including 3,620 lines of `governance/mod.rs` (V5);
  - security-relevant inputs and HTTP-level caching are outside it (V6, V7).

  **The Phase 2 line should not stay ticked as written** (see "Record accuracy").

**Counts:** 0 High, 0 Medium, 7 Low (V1–V7), 3 Info (V8–V10).

---

## Findings

### V1 (Low; confirmed by reading). The reviewed list keeps item-level records open that disclose what the item's own pages hide

The module's criterion (`actions.rs:9`–`:15`) is "only actions whose target and summary carry nothing a visitor or another account is kept from elsewhere". Three entries of `READ_BY_EVERY_AUDITOR` fail it.

- **`content.stage.move`** (`actions.rs:330`).
  - **What is recorded.** The target is the item id, which is searchable. The summary holds the stage set, the move, `from`, `to`, the version and the revision (`kernel/src/stages/items.rs:926`–`:934`).
  - **What is hidden elsewhere.** The same module documents that an item's stage, its pending versions and the review queue are shown "only [to] whoever may view the item unpublished" (`stages/items.rs:24`–`:31`).
  - **What leaks.** An `audit.view`-only reader learns that item X has a pending version and has moved to, for example, `legal-hold` or `embargoed`. The stage names are site-defined labels. When X is published, its title is one click away at `/content/{id}`.
- **`content.schedule.set`, `.cancel`, `.run` and `.skip`** (`actions.rs:333`ff).
  - **What is recorded.** The item id and the action, plus `run_at` and the revision (`kernel/src/editorial/schedule.rs:368`).
  - **What is hidden elsewhere.** The schedule list shows schedules only for items the principal may view (`schedule.rs:479`–`:484`).
  - **What leaks.** An auditor learns that an unpublished item exists and the exact time its embargo lifts.
  - **The `outcome` free text is already an open item** (`docs/ROADMAP.md`, "Audit records: a failed record…"). On MySQL/MariaDB, a "the save failed: {error}" outcome (`schedule.rs:763`) built from a unique-key violation would carry the duplicate value, which can be an alias path. This is suspected: it needs a race to reach that insert.
- **`api.token.create`, `.revoke`.** The token's `name` is free text that the creator chooses (`kernel/src/governance/api_tokens.rs:394`). Outside the log, a token is listed to its owner and to token administrators. This is a smaller instance of the same class (Info-level on its own).

**Attack.** An editor schedules item `0193…` to publish at `2026-12-21T09:00Z` and moves it to stage `legal-hold`. An `audit.view`-only reader filters by `content.` and reads both facts, which no other page shows them.

**Fix at the invariant.** Item-level records should be readable by those who may view the item unpublished. The log cannot decide that per item cheaply. So either:

- classify `content.stage.*` and `content.schedule.*` as `Holders` of the editorial permissions (for example `publishing.schedule` and the stage-move permissions, or a dedicated `content.audit`); or
- record them without `from`, `to` and `run_at`.

Then correct the reasons in the list. Treat `api.token.*` names under U7.

### V2 (Low; confirmed by reading). `translation_update` falls open for any document it does not name

- `translation_update` (`actions.rs:187`–`:195`) returns `MENU_TRANSLATION_UPDATE` for `menu.*`, `PLACEMENTS_TRANSLATION_UPDATE` for the placements document, and otherwise `CONFIG_TRANSLATION_UPDATE`, which every auditor reads.
- Its test (`actions.rs:420`ff) checks five hand-picked names.
- Overlays carry the original's text as well as the translation (`Overlay.of`, `entity/src/config_translation.rs:175`–`:181`).
- Any schema that later marks members translatable will be recorded under the open action with no test failing. This includes a schema whose own records are `Holders`, a plugin-declared schema, or a role-restricted piece document. This is the exact failure U3 closed for actions: "a misclassified new class fails open".

**Fix.** Derive the action from the original's own record action. Have every `ConfigSchema` that returns translatable members name the `AuditAction` its documents are recorded under, and map that action's readers onto a translation action of the same readers.

Alternatively, keep the function, but add a test that walks every registered schema with non-empty `translatable` output on a sample document and asserts that `translation_update(name).readers() == <that schema's update action>.readers()`. With that test, an unknown class fails the build instead of reaching every auditor.

### V3 (Low; confirmed by reading). Records written before U1 stay disclosed, the stated reason does not prevent a fix, and the record overstates the residue for U2

- Readers are decided from the **stored action name** (`readers_of`, `actions.rs:199`).
- **U1 residue.** Menu and placement overlays were recorded before `300fb45` as `config.translation.update`. They keep that name and stay readable, and searchable by target (`config_translation.<code>.menu.*`), by every auditor.
- **U2, `theme.placements.update` and `plugin.settings`.** These kept their names, so their **old rows are now hidden** as well. The ROADMAP open item ("records written before U1/U2 keep their stored action and stay readable by every auditor") is therefore wrong for U2 and right only for the overlays.
- **"The chain hashes the action" is not a reason to leave the overlays open.** The reader decision is made at read time and the stored row is never rewritten. `audit_log_for` can classify `config.translation.update` rows by their stored `target`: a target under `config_translation.*.menu.` gets `MENU_READERS`, and the placements overlay gets `PLACEMENT_READERS`.
  - The same rule must feed `Searched`. Partitioning by action alone cannot express it, so a target condition is needed in the `IN`/`NOT IN` filter.
  - Without it, every site that translated a menu before this change keeps those titles open to every auditor for as long as the log is retained.

**Fix.**

- Add the target-based read rule for `config.translation.update` (rows, search and count), with a test that inserts a pre-U1-shaped row.
- Correct the ROADMAP item: U2-era rows are now hidden, and the overlay rows stay open until the read rule lands.

### V4 (Low; confirmed by reading). The harness asserts "different", not "gone", and it replaced a test that asserted "gone"

- `check` (`admin/tests/cache_surfaces.rs:969`) requires only `after != before`, comparing debug strings or a props pointer.
- For the hide-type inputs, which the module doc calls the disclosure cases (unpublish, anonymous view revoked, account blocked, card off, bylines off, parent unpublished), nothing asserts that the old title or name is **absent**, or that the status is 404/403.
- A re-render that still shows the protected value but differs anywhere else passes. Examples:
  - another item's title in the same list;
  - the `moved` prefix in `shown` (`:1139`–`:1143`);
  - a meta field;
  - an item published in an earlier round that is still present.
- `cards.rs`'s `card_pages_and_bylines_follow_changes_made_on_another_instance` (removed in `543acd3`) asserted `owner == null` after bylines stopped, and `NOT_FOUND` after the card was turned off and after the account was blocked. The harness entries that replace it ("item page" / "the bylines turned off"; "card page" / "the card turned off", "the account blocked") assert only a difference.
- This weakens a test, which `docs/AGENTS.md` rule 4 forbids. The commit says the test "is now part of the harness", which overstates what moved.

**Fix.** Give each input an expected after-state. For a hide input, the protected string (the round's title, "Ada", the link title) must be absent and the status must be what the access rule says. For other inputs, the new value must be present. Restore the removed assertions, either in the harness or by putting the test back.

### V5 (Low; confirmed by reading). The tripwire cannot see everything it claims to see

`every_cache_call_and_bin_is_a_surface_of_the_harness` (`:1583`) is called a guarantee that "a new cached surface cannot be added unchecked". Its scan has these blind spots:

1. **It truncates whole files.**
   - `without_tests` (`:1490`) cuts each file at the **first** `#[cfg(test)]` followed by `mod `.
   - `kernel/src/governance/mod.rs` declares `#[cfg(test)] mod step_up_coverage;` at line 114. Everything after it is invisible to the scan: 3,620 lines, including the authority gate, which is the most likely home for a future authority cache.
   - No cache call is there today, which I checked with grep.
2. **Page kinds are not surfaces.** All seven page surfaces share one call, `("pages.rs", "&base")`. A new public page kind rendered through `PageCache::render`, for example a new route, adds no call and trips nothing, and the harness then has no entry for its inputs.
3. **The comparison is set-based.** It compares sets of `(file, key text)`. A second call with the same key text in the same file (a second `get_or_compute_json(&key, …)` in `paths/sources.rs`, `text.rs` or `placements.rs`) is invisible.
4. **Only three method names are scanned,** and bins only when the argument is an UPPERCASE constant (`:1572`). The following are skipped:
   - `cache.bin(name)` with a variable, which is exactly the shape at `kernel/src/pages.rs:359`, where it is caught only because the two call sites pass constants;
   - `confined_bin(…)`, because `_` precedes `bin(`;
   - reads through `get`, `get_json` or `get_rendered`.
5. **Only `crates/` is scanned.** Directories named `tests`, `benches` or `fuzz` are skipped at any depth.
6. **Process-local caches outside `corlith-cache` are not in scope.** The ROADMAP open item names three. The full list I found:

| Cache | Where | Invalidation test anywhere? |
|---|---|---|
| Plugin decision cache (`DecisionCache`, per site admission) | `plugin/src/admission.rs:466` | Yes: epoch tests in `admission.rs`, `invoker.rs` `key_value_writes_forget_cached_decisions_and_nothing_else_does`, `kernel/src/plugins.rs:682`ff |
| Compiled themes, tokens, `tokens_known` | `kernel/src/themes/mod.rs:287`–`:296` | Partly (`known_at` with epoch); not in the harness |
| Theme logo lookup, 60 s TTL per process | `themes/mod.rs:595`–`:627` | **None found.** A logo file made private or deleted on instance two keeps its URL on instance one's pages for up to `LOGO_TTL` |
| Rendered text memory (`Memory`) | `kernel/src/text.rs:354` | Indirectly, by the "rendered text" surface (the format's `cache_key` changes) |
| Interface package catalogues (`packages`) | `kernel/src/language/interface.rs:92` | Not in the harness |
| Per-request principal (`PrincipalCache`, `OnceCell`) | `kernel/src/principal.rs:137` | Per request only; acceptable |
| Plugin runtime / site admission registry (`static RUNTIMES`) | `kernel/src/plugins.rs:1678`, `plugin/src/runtime/mod.rs:340` | Shared **between the harness's two instances** (same plugins directory, process-wide static), so plugin-side state is not two instances in this harness |
| SSR breaker state | `http/src/inertia/ssr.rs:248` | Not a cache of content |
| Browser catalogue, theme assets, Inertia version | content-addressed, `immutable` | By construction (hash in the URL) |

7. **Caching of non-page surfaces is never shown.** For the 17 non-page surfaces, nothing checks that the second read was a cache hit (`:957` breaks at once when `!surface.page`). A surface whose `read` does not go through the cached function passes vacuously. I checked by reading that each `read` calls the function that holds the cache call (for example `listings::stored`, `search::settings`, `LanguageService::settings`). The test does not enforce it.
8. **The harness never exercises production staleness.** It runs at `sync_interval_ms = 0` (`kernel/src/app.rs:311`). With the production default (1 s), instance one's memory tier may serve kernel documents for up to a second after a change on instance two, revocations and blocks included. That bound is the cache crate's documented contract and is tested there (`cache/tests/database.rs:411`). The harness does not exercise it, and `ARCHITECTURE.md`'s harness paragraph does not say so.

**Fix.**

- Cut only the `#[cfg(test)] mod name {…}` block, and skip `mod name;` declarations.
- Count calls as a multiset.
- Make page kinds explicit surfaces: register each `PageRequest::name` in one table that `PageCache::render` checks in debug builds and the harness reads.
- Scan any `.bin(` or `confined_bin(` argument.
- Assert a hit for every surface. The cache crate exposes counters, or a test hook can count closure runs.
- State the sync interval in `ARCHITECTURE.md`.

### V6 (Low; confirmed by reading). Security-relevant inputs the harness does not exercise, beyond those the open item lists

The ROADMAP open item lists: per-language variants, signed-in renders, `within_days`, the search job, piece conditions, configuration import, and "unrelated change". Also missing, by surface:

- **Every page surface.** Per-language variants are the item most likely to hide a disclosure:
  - a French translation unpublished, its French page served from cache, or the French overlay of a menu link title;
  - `/fr/…` pages are keyed `:{code}:` (`pages.rs:483`) but never read;
  - only the site language is read.
- **Item page.** Two inputs are missing:
  - a referenced item (an embedded item in a composition) unpublished;
  - a file the page shows deleted or made private.

  Both move the epoch by design (entity commit marker, `kernel/src/app.rs:812`–`:817`). No test shows it for media writes.
- **Anonymous menus and pieces.** A piece's role condition changed so that anonymous visitors lose it, which would be a stale disclosure if missed, is not exercised. Only the text changes.
- **Pages after a theme change.** "The site's theme changed" is exercised on the kernel document only, not on pages.
- **Path lookups.** These inputs are not exercised:
  - an alias removed by unpublishing (the S1 path);
  - a redirect deleted;
  - a follow-up eviction.

  Only `set_alias`, `delete_alias` and `save_redirect` are exercised.
- **Card page.** Its inputs are the card's title and state and the account's status. These are not exercised:
  - the card settings' field audience narrowed (a public field made private);
  - the account deleted.
- **Configuration translations.** The overlay is read on `menu.main` only. Nothing exercises the site name, a listing or the placements overlay feeding the pages that use them.

**Fix.** At minimum, add: a per-language page read with a translation unpublished; a field audience narrowed on the card page; a piece's role condition; and a media deletion or visibility change on a page that shows it. Give each the "absent" assertion of V4.

### V7 (Low; confirmed by reading; pre-existing, outside the diff). Sitemaps and listing feeds are shareable for five minutes, outside every invalidation

- These responses carry a fixed `Cache-Control: public, max-age=300`:
  - sitemaps and the sitemap index (`kernel/src/paths/resolve.rs:376`–`:386`, used at `:486` and `:578`);
  - listing feeds (`admin/src/listings.rs:607`–`:610`).
- `page_http_max_age_secs` documents that pages are never reused without asking the server, "so an unpublished page cannot linger in a browser" (`core/src/settings.rs:999`–`:1002`). That setting does not govern these responses.
- **Scenario.** An item is published by mistake and unpublished a minute later. A CDN or shared proxy keeps serving its title and alias in the feed and the sitemap for up to five minutes. An alias can carry an embargoed title (the S1 class).
- The harness checks the server-side caches of these surfaces only. This is the HTTP layer of the "every cached surface" claim.

**Fix.** Use `page_http_max_age_secs` for these responses too (default 0, `no-cache`), or document the five-minute window next to the page setting and in ARCHITECTURE "Caching".

### V8 (Info; confirmed by reading). U5's deadline is inert today and, when it fires, refuses revocations

- `run_change_hooks` (`kernel/src/governance/mod.rs:1404`) checks the elapsed time **before** each hook.
- There is one production hook (`paths/follow_ups.rs:141`). The check before it sees about 0 s, so the deadline can never fire today. With several hooks, the bound is "no hook begins after 10 s", not "the hooks together take at most 10 s": the last hook is still unbounded except for its lock waits. "The change hooks together are bounded" (the status table) overstates it. ARCHITECTURE's "looked at between two hooks" is accurate.
- When it fires, the whole change rolls back. That includes a revocation or an account block, which is fail-open for authority reduction. A slow database then keeps a revoked permission in force.
- **The test does not cover the wiring.** `change_hooks_past_their_deadline_fail_the_change_between_two_hooks` calls `run_change_hooks` directly. Reverting `mod.rs:1501` to the plain loop passes every test.
- **Suggest:**
  - For authority-reducing changes, let the hooks run to completion (they only record), or record the follow-ups after commit through the existing runner.
  - Add a test through `GovernanceLock` with two registered hooks.

### V9 (Info; confirmed by reading). U6 residue

- **The watcher's wiring is untested.** `a_detached_carry_outs_panic_is_logged_after_its_job_is_gone` tests `detached` directly. Changing `carry_out_detached` (`follow_ups.rs:274`) back to `tokio::spawn` passes it, and the cancel test does not panic.
- **A non-panic error after an abort is not logged.** A carry-out that returns `Err` after its handler was aborted is dropped by the watcher (`follow_ups.rs:296`–`:302`, the `send` fails). Before this change it was lost as well. `report_stuck` still runs inside `carry_out_while`.
- **The retry path on lease expiry.** `Ended::Stopped` becomes `JobError::retry` (`paths/mod.rs:321`).
  - On cancel, the job system records `Cancelled` whatever the result (`jobs/src/queue.rs:984`–`:989`), so a `jobs.administer` holder cannot drive retries by cancelling.
  - On the expiry and hung-renewal path (`stop_within`, `queue.rs:1015`–`:1029`), a stopped run within the grace becomes `Failed`. It then retries with back-off and is dead-lettered after the maximum attempts.
  - That is reasonable and not attacker-driven. It is not mentioned in the status table.
- **No leak.** The watcher ends when the work ends.

### V10 (Info). Reader semantics checked and the residue noted

- `Holders` is any-of.
  - `PLACEMENT_READERS` admits `paths.administer`. That holder then reads the titles and texts of pieces shown to some roles only, which `paths.administer` does not show them elsewhere.
  - `MENU_READERS` admits `redirects.administer`, which predates this change.
  - These are policy choices; record them under the owner decisions (U7).
- `PLUGIN_SETTINGS_READERS` is sound. Secret settings are recorded as `REDACTED` (`kernel/src/governance/plugins.rs:1010`–`:1015`).

### Checked and found sound

- **U1 caller control.** `save` rejects overlay names and names that fail `validate_config_name`, then requires the original to exist (`configuration.rs:245`, `:263`). `original` decides the action and the target is derived from it, so a caller cannot pair a menu target with the open action.
- **Other configuration records.**
  - `config.import` records names only (`governance/mod.rs:3441`–`:3451`).
  - `subtype.rename` records document names.
  - `theme.activate` and `theme.settings.update` carry no hidden data.
  - Interface overrides are public text.
  - Roles, grants and two-step records carry permission names, booleans and counts.
- **Old rows of `media.*`, `theme.placements.update` and `plugin.settings`** are hidden by name (see V3).
- **Search, count and paging.**
  - `Searched::by` partitions `ALL` by `admit`.
  - The same expression feeds `select` and `count` (`audit.rs:455`–`:501`).
  - The lists are bound parameters: about 100 names in `IN`, at most about 20 in `NOT IN`.
  - A NULL action fails closed in both.
  - The admin family filter still lists `menu.` and `media.`. `theme.*` has no family filter, which predates this change.
- **U4.** I traced the test under the old shape. Hand-overs fall at 2.3 s × k and checks at whole seconds. The old waiter rejoins the back at every check and is never at the front at a hand-over, so it starves past `hold * 6`. The pinned wait is at the front after the first hand-over. Tokio's `Mutex` is FIFO over its semaphore, and a dropped `Acquire` leaves the queue (suspected for tokio internals, as in the twenty-eighth review).
  - `tokio` `test-util` is a dev-dependency feature only (`kernel/Cargo.toml:79`). With resolver 2 it does not reach release builds.
- **U6 cancel test.** The test discriminates M6–M8: with `CANCEL_GRACE` at 5 s and the gate released about 0.8 s after the cancel is seen, a handler returning `Ok` would be recorded `Succeeded`.
- **Missing test 3.** The probe is `#[cfg(test)]` and reads nothing outside its task-local.
- **Missing test 4.** It asserts refusal inside a savepoint, and that `None` restores.
- **The harness's two instances.** `Env::new` builds two `App`s with `AppBuilder::testing`, each with its own `Cache` and memory tier, on one `Db` pool. `#[corlith_db::test]` runs it on the backend the environment selects. I could not confirm that it ran on all four.
- **Rules.**
  - No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` added.
  - Every added `expect` and `panic!` is in `#[cfg(test)]` or `tests/`.
  - No prohibited product term added.
  - `300fb45`, `543acd3` and `cdbebd4` carry DCO sign-off and no AI attribution.

---

## Tests

| Test | Assessment |
|---|---|
| `attack_an_auditor_reads_no_translated_menu_title_and_no_private_file_name` | Discriminates for U1 and U2 (M1 and M2 are plausible kills): it covers rows, `redacted`, the search by target and four readers. It does not cover `theme.placements.update`, `theme.placements.translation.update` or `plugin.settings` (moved in the same pass), nor pre-U1 rows (V3). |
| `a_translation_is_read_by_the_readers_of_its_original` | It pins five names. It would pass with a new translatable class falling through to the open action (V2). |
| `every_audit_action_is_classified_once` | A sound process check (M3 is a kill). It cannot judge the reasons, and three listed reasons are false against the module's criterion (V1). |
| `a_runner_waiting_for_the_gate_keeps_its_place_in_the_queue` | Discriminates (traced above). It tests `until_idle`, not `gate_idle`'s use of it. |
| `change_hooks_past_their_deadline_fail_the_change_between_two_hooks` | **Does not prove the wiring.** It calls `run_change_hooks` directly, so reverting the call site passes. It does not show the rollback (V8). |
| `the_bound_on_lock_waits_is_restored_after_the_change_hooks` | Discriminates on PostgreSQL and MySQL/MariaDB (M10). On SQLite it returns at once. |
| `a_cancelled_carry_out_job_finishes_its_batch_and_is_recorded_as_cancelled` | Discriminates M6–M8 (timing-dependent, suspected). It does not cover the expiry path, where `Stopped` becomes a retry. |
| `a_detached_carry_outs_panic_is_logged_after_its_job_is_gone` | **Does not prove `carry_out_detached` uses the watcher** (V9). |
| `a_bounded_transaction_cancelled_mid_statement_leaves_no_bound` | **Does not discriminate T3's reset.** As the author notes, it passes whether the pool resets or discards the connection. It is not evidence that the `before_acquire` reset works. |
| `a_scopes_bound_on_lock_waits_is_set_on_the_transaction_and_set_back` | Discriminates on servers. On SQLite it checks only the refusals. |
| `cache_surfaces.rs`, 30 surface tests | Each would fail on a surface that is never invalidated on instance one. **None proves that hidden content is gone** (V4). Non-page surfaces never show that they were cached (V5.7). Production's sync interval is not exercised (V5.8). |
| `every_cache_call_and_bin_is_a_surface_of_the_harness` | Blind to most of `governance/mod.rs`, to new page kinds, to repeated keys and to non-constant bins (V5). |
| Removed `card_pages_and_bylines_follow_changes_made_on_another_instance` | Its 404 and null-byline assertions are gone (V4). |

## Record accuracy

- **ROADMAP Phase 2 "Cache with tag invalidation", now `[x]`.** It should not stay ticked as written.
  - The line's own previous criterion was "a test harness that checks for *every* cached surface that each input is in its key or a tag and that each change invalidates it".
  - The new text says the harness "covers every cached surface … each with its inputs changed". It exercises a chosen subset of inputs, by its own open item and by V6. It asserts difference, not invalidation of the protected value (V4). Its tripwire does not see every surface (V5). HTTP-level caching is outside it (V7).
  - Either restore `[ ]` with the harness listed as done, or keep `[x]` only if the line itself says "partial: inputs exercised are …; not exercised: per-language variants, signed-in renders, imports, piece conditions, media; assertions are 'differs'". Fixing V4, V5.1–V5.2 and the per-language case of V6 would make the tick defensible.
- **`ARCHITECTURE.md` "The harness".** It says "requires the first to stop serving what it served". That is accurate for "differs", but it reads as "stops serving the old content". It should state `sync_interval_ms = 0` and list the process-local caches outside the tripwire.
- **The commit message "The card pages' two-instance test is now part of the harness".** It overstates (V4).
- **The ROADMAP open item from the twenty-eighth review: "records written before U1/U2 keep their stored action and stay readable by every auditor".** It is wrong for U2 and for the moved `theme.placements.update` and `plugin.settings` rows, which are now hidden. It is right for menu and placement overlays (V3).
- **The twenty-eighth review's status table.**
  - The U3 row: "The whole table was walked … besides U1 and U2, `theme.placements.update` and `plugin.settings` were moved". It misses V1.
  - The U5 row: "the change hooks together are bounded". It overstates (V8).
- **The reasons in `READ_BY_EVERY_AUDITOR`** for `content.stage.move` and `content.schedule.*` are false against the module's own criterion (V1).
- **Runs and mutations** (M1–M10, "passes on PostgreSQL, MySQL, MariaDB and SQLite"). I did not run anything and cannot confirm them.

## What could not be determined by reading

- Whether the harness and the new tests ran and passed on each backend, and whether the mutations were run.
- Whether each non-page surface's second read is in fact served from instance one's memory tier (no counter is asserted).
- tokio's queue behaviour for a cancelled `Mutex::lock` (FIFO via `batch_semaphore`), on which U4 relies.
- Whether sqlx 0.9 discards or reuses a connection whose statement was cancelled mid-flight (missing test 6).
- Whether any MySQL/MariaDB error message reachable from a scheduled save carries an alias value into an `outcome` (V1, suspected).
- Whether media deletion or visibility changes move the decision epoch, which pages showing that file depend on.

## Verdict

**Go, with conditions, for the security fixes (`300fb45`). No-go for the ROADMAP tick in `543acd3` as written. Nothing was executed for this review: no build, test, migration or mutation run.**

I found no High or Medium issue. Every disclosure above is to `audit.view` holders (V1–V3) or is a test or record gap (V4–V6), plus a pre-existing five-minute HTTP window (V7).

Conditions:

1. Reclassify `content.stage.*` and `content.schedule.*`, or strip their stage and time fields, and correct the list's reasons (V1). If not, record them as an open item under U7.
2. Make `translation_update` fail closed, or add the schema-walking test (V2).
3. Correct the ROADMAP item on pre-U1/U2 rows. Add the target-based read rule for old overlay rows, or record it as an open item (V3).
4. Restore the 404 and null-byline assertions of the removed card test, and add "absent" assertions for every hide-type input (V4).
5. Fix the `without_tests` truncation (V5.1). It is a one-line class of blind spot in the most security-sensitive file.
6. Untick the Phase 2 cache line, or reword it as partial, as above.

---

## Status of the findings (fix pass)

Written by the author of the fixes: every row is "written, awaiting independent verification". Mutations were run on PostgreSQL (`127.0.0.1:54329`) unless the row says otherwise; each reverted change was restored before the next.

| ID | Status | What changed | Test, and whether it failed first / mutations |
|---|---|---|---|
| V1 | Fix written | `content.stage.move` is recorded without the move, `from` and `to` (the item, its stage set, the version and revision only); `content.schedule.*` without `run_at`; a schedule's outcome is one of the module's fixed texts (an error's text is logged, never recorded: `schedule::failed`). `api.token.*` records are read by `api.tokens.administer` only. Every reason on `READ_BY_EVERY_AUDITOR` was re-read against its record sites: a failed operation's record (`run_action`, `run_account_action`) now names the error's kind (`Error::code`), never its text (`governance::failure`: `mail.test` carried the transport's reply, `user.card` a field's validation message); `plugin.key_revoked`, `plugin.recover`, `plugin.probation_failed` and `plugin.install_refused` (free text, the plugin manager's messages) moved to `plugin.administer`; the reasons of `user.self_service_summary`, `user.resend_verification`, `user.card`, `language.settings.update`, `stage_set.update`, `plugin.enable`, `plugin.approve`, `plugin.disable`, `job.retry`, `cache.clear` and `mail.*` corrected. What stays open to every auditor for moves and schedules (the item's id, publish or unpublish) is owner decision (d). | Admin `term_paths.rs` `attack_an_auditor_reads_no_stage_no_embargo_time_and_no_token_name`: **failed first** against the previous `stages/items.rs` and `editorial/schedule.rs` (the auditor read `quarantined_by_counsel`); mutation (token records back to every auditor) → fails. Kernel `governance::tests::a_failed_operations_record_names_the_errors_kind_only`, `editorial::schedule::tests::a_failed_run_records_a_fixed_text_only` (unit tests of the helpers, written after the fix). Kernel `stages.rs` `moves_need_their_permission_their_stage_and_their_note` asserted the old record (`"move": "retire"`); it now asserts the record of that move exists, says a note was given, and carries neither the move nor a stage. |
| V2 | Fix written | `actions::DOCUMENTS` classifies every kind of configuration document by prefix with the readers of its own records; `translation_update` picks the translation action of the same readers, and a document it does not classify (or whose readers no translation action has) is recorded under the new `config.translation.unclassified`, read as an unknown action's records. `ConfigStore::schema_prefixes` lists the registered schemas. | Kernel `config_translation.rs` `every_translatable_document_kind_is_read_by_its_originals_readers` (every registered schema prefix must be classified as the test's own table says; every translatable document of the site is translated through the gate and its record's readers checked) and `actions::tests::a_translation_of_an_unclassified_document_fails_closed`. Cannot fail first (the function it tests is new). Mutations: the fallback back to `config.translation.update` → the unit test fails; the `menu.` entry removed → the walking test fails. |
| V3 | Fix written | `readers_of(action, target)`: a `config.translation.update` record is decided by the original its stored target names, as a record written today; a target naming no overlay fails closed. The search reads the distinct targets of those records and leaves out the ones the reader may not read (`Searched::condition`), so rows, search and count agree. ROADMAP corrected: U2-era rows were hidden by their unchanged names already. | Admin `term_paths.rs` `attack_older_translation_records_are_hidden_as_newer_ones_are` (three rows written as the old release wrote them, read by four readers) and `actions::tests::older_translation_records_are_read_by_their_originals_readers`. Mutations: the target rule disabled → fails; the search's target condition disabled → fails. |
| V4 | Fix written | The harness gives every input an expectation (`Expect`): hidden text absent (and present before) with the access rule's status, a changed value shown and the old one gone, an added value shown, an unrelated change kept and served from the cache. The removed card assertions are back inside the harness: "card page" `the card turned off` and `the account blocked` expect `404` and the name gone, "item page" `the bylines turned off` expects the byline gone. Every surface's second read must be a hit of its own bin and key with nothing computed (`corlith_cache::observe`, a feature for tests only; rendered text through `TextService`'s memory counter). | `crates/corlith-admin/tests/cache_surfaces.rs` (41 surfaces × 2 intervals). |
| V5 | Fix written | The tripwire keeps whole files, cutting only inline test module bodies (brace-matched, strings and comments skipped) and leaving out the files of declared test modules; counts calls as a multiset per file and key; reads `get`, `get_json` and `get_rendered` on bins (one was there: `PathService::found` reads with `get_json` first); records every `bin(…)` and `confined_bin(…)` whatever the argument; skips only a crate's own `tests`, `benches`, `examples` and `fuzz` directories. Page kinds are `pages::CachedPage` (declared with its list by one macro), matched exhaustively by the harness in the site language and in French. Every surface runs at sync interval 0 and at the default, with a read inside the window. The theme logo lookup is now a `corlith-cache` entry tagged with the authority tag (file writes pass the gate). | `the_cache_scanner_sees_every_call_shape` (a `#[cfg(test)] mod step_up_coverage;` declaration followed by production code, a test module with braces in strings, a call written twice), `the_scan_reads_whole_files_and_leaves_out_declared_test_files` (`governance/mod.rs` scanned whole), `every_cache_call_and_bin_is_a_surface_of_the_harness`, `every_surface_has_its_test`. |
| V6 | Fix written | New inputs: French pages of every kind (translation retitled and unpublished; the menu's French link title; the term's and the card's translations), a referenced item retitled and unpublished, a piece's role condition, a card field made private and the account deleted, the theme the pages show (settings, the logo's file deleted, the site's theme changed), a redirect deleted, an address evicted by the cap, documents changed by a configuration import (a translation, a listing, a menu), the search index's own job, an unrelated change on every page surface, and signed-in pages shown never to be cached. **Two staleness bugs found and fixed**, see below. Not exercised: `within_days` (ROADMAP open item); a file a page shows made private or deleted is not reachable. | The harness; admin `caching.rs` `a_search_page_follows_the_index_job`. |
| V7 | Fix written | `PageCache::public_document`: sitemaps, the sitemap index, `robots.txt` and listing feeds carry `public, max-age=N` with N `cache.page_http_max_age_secs`, and `no-cache` with an `ETag` (and `304` on a match) at 0. Other fixed shareable headers checked: `/api/v1/openapi.json` (`public, max-age=300`) is the same static document for everyone and holds no content; theme, plugin, interface catalogue and static assets are content-addressed. | Admin `caching.rs` `public_documents_follow_the_pages_http_policy` (at 0 and 60 s). Mutation (the fixed five minutes back) → fails. |
| V8 | Fix written (decision recorded) | The deadline is read through `change_hooks_deadline()` at the gate's call site (a test can shorten it for its task). Whether a fired deadline should roll back a revocation is owner decision (e); kept as it is meanwhile. | Kernel `governance::tests::a_change_whose_hooks_pass_their_deadline_is_rolled_back_by_the_gate` (two hooks registered on the application, a change released past the deadline: the second hook not begun, the change rolled back, its record absent). Mutation (the call site back to a plain loop) → fails. |
| V9 | Fix written | `carry_out_detached` takes a test probe from its caller's task, so the test runs the function the job's handler calls; the watcher logs an error the carry-out ends with once its job is gone (a panic is logged once). | Kernel `a_detached_carry_outs_panic_is_logged_after_its_job_is_gone` (now through `carry_out_detached`), `a_detached_carry_outs_error_is_logged_after_its_job_is_gone`, `a_carry_out_job_whose_lease_runs_out_is_tried_again` (the job's row locked so its renewal waits past the lease: the batch under way finished, no other begun, the job recorded failed and pending again after one attempt). Mutations: `carry_out_detached` spawning without the watcher → both logging tests fail; the error log removed → the error test fails. |
| V10 | Recorded | Owner decision (f). | — |

### Staleness bugs the stronger harness found (both fixed; rule 11)

1. **A value computed within the sync window outlived it (disclosure).** At the production default (`sync_interval_ms = 1000`), a page rendered on instance one shortly after a change on instance two was built from the memory tier's still-valid copy of the changed document (allowed within the window), but stamped with the database's sequence *now*; it was then valid on every instance and in the database tier until its lifetime ended or one of its tags was next invalidated — for a page, its `page_ttl_secs` (300 s by default) or the next move of the change counter, whichever came first; for an entry without a lifetime, the next invalidation of one of its tags (corrected by the thirtieth review: "valid for good" overstated it). Seen by the harness: a card field made private and bylines turned off stayed shown; a menu, the site name, the placements and the search settings stayed old. Fix at the invariant: the chain backend stamps with the sequence its view was synced at (`ChainBackend::snapshot`, syncing first when its own invalidation is ahead of that view). Test: cache `database.rs` `a_value_computed_from_a_stale_memory_read_does_not_outlive_the_window` — **failed first** on SQLite ("the stale page is served through the database tier"); the harness's eight failing default-interval surfaces failed first on SQLite and pass after.
2. **A search page cached before the index job ran kept its old results** (not a disclosure: every hit is decided per viewer). Fix: `search::INDEX_TAG` on search pages, invalidated by the index job and the rebuild. Test: admin `caching.rs` `a_search_page_follows_the_index_job`; mutation (the invalidation removed) → fails (SQLite).

### Tests that did not prove their claim (from the review's table)

- `change_hooks_past_their_deadline_fail_the_change_between_two_hooks` is kept; the gate test above proves the wiring (V8).
- `a_detached_carry_outs_panic_is_logged_after_its_job_is_gone` now goes through `carry_out_detached` (V9).
- `a_translation_is_read_by_the_readers_of_its_original` is kept; the schema-walking test proves the dispatch (V2).
- `every_audit_action_is_classified_once` cannot judge reasons; the reasons were re-read against the record sites (V1).
- `cache_surfaces.rs` now proves absence, caching and the default interval (V4, V5).
- `a_bounded_transaction_cancelled_mid_statement_leaves_no_bound` still does not discriminate the pool's reset (unchanged; out of scope).

### Record accuracy

- ROADMAP Phase 2 "Cache with tag invalidation": left unticked; the line now names what remains (`within_days`, the interface package catalogues' own invalidation test).
- ROADMAP twenty-eighth review item and the U3, U5 and U6 rows of the twenty-eighth review's status table corrected; the "audit records carry an error's text" open item removed (fixed and tested).

### Runs

After the last code change, `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` are clean. The full tests of the crates touched (`corlith-cache`, `corlith-entity`, `corlith-kernel` with `testing`, `corlith-admin`): MariaDB 1,268 passed and SQLite 1,268 passed after the last change; PostgreSQL and MySQL 1,267 passed and one failed each in the full run (PostgreSQL: the stage-move audit assertion above, before it was updated; MySQL: the signed-in page test, which read the item at its old address before its alias followed the retitle, fixed by following the redirect), and after those two test files changed, their binaries (`cache_surfaces` 87, `stages` 18) were run again and pass on both. The harness alone (87 tests) passes on all four. Not run: Playwright, fuzz targets, GitHub workflows, the other crates' suites.
