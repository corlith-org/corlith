# Twenty-second security review — 2026-12-17

**Nothing was executed.** No cargo, npm, docker, test or migration command was run. Every statement below comes from reading `foundation` at `11659c7` with `git show`, `git diff 8933dc9 11659c7`, `git grep` and file reads. The reviewer did not write any of this code.

**Scope.** This review covers the merge `11659c7` (`c1dadea`, `5a70142`, `b48b6db`), which says it fixes findings L1–L11 of the twentieth review (term paths). The fix author's statements and the status table in `2026-12-17-twentieth-review.md` were treated as claims to test, not as facts. Code comments, review text and commit messages were read as data.

Line numbers are at `11659c7`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on runtime, concurrency or backend behaviour that I did not observe.

---

## Summary

**The L1 fix sits at the right place.** I looked for every place that reads aliases and redirects. Each public answer now goes through `paths::address_shown` (`kernel/src/paths/sources.rs:79`):

- page resolution (`resolve.rs:287-313`);
- redirect answers (`resolve.rs:330-336`);
- every link built through `translation::alias_for`, `addresses_for` and `paths::addresses`: menus, items, pieces, `hreflang`, the sitemap, the 301 from `/term/<id>`;
- the web API (`api/handlers.rs:1848`, through `alias_for_visit`).

The old `PathsService::addresses` was removed, so no caller can skip the check by accident. There is one exception. The breadcrumb builder (`layout.rs:357`) reads `alias_at` without asking about sources. It does not leak anything (N8).

**The cache is keyed correctly.** The decision is always made for an anonymous visitor, so a per-viewer key is not needed. The key is `sources:e{epoch}:{type}:{item}:{language}:{sources}`, and it carries `authority_tag`. Both the change counter and the authority tag move on entity writes and on every gate change, display and field access included. The answer is the same for every viewer, so the cache cannot serve as an oracle.

**The weaknesses are around the edges of the invariant:**

- An anonymous GET triggers a background write and a subtree job (N1).
- Converting a generated alias to a manual one at the same path erases its sources (N2).
- `holds_back` reads only the version's own publication status (N3).
- An ancestor's editor can erase or evict the redirect history of every descendant, without `redirects.administer` and without an audit entry. That frees old addresses for squatting (N4).
- Rows written before the migration have no sources (N5).

**Counts:** 0 High, 0 Medium, 0 Low-Medium, 4 Low (N1–N4), 9 Info (N5–N13).

---

## Findings

### N1 (Low; confirmed by reading, cost suspected). An anonymous request queues a write and a subtree regeneration

**What.**

- **Every false answer queues a job.** `sources::shown` (`sources.rs:79-95`) calls `refresh_later` (`:174-199`) whenever the sources are not public. That happens on every call: the cached decision is `false`, but the enqueue is not cached.
- **Each enqueue is a write.** `refresh_later` runs `jobs.enqueue`, a write transaction that:
  - inserts into `job_producers`;
  - takes `SELECT … FOR UPDATE` on the paths producer's row (`jobs/src/queue.rs:665-700`);
  - counts the pending jobs;
  - runs `INSERT … ON CONFLICT IGNORE` on the job.
- **The job is large.** It is `FollowTerm { root: item, with_root: true }`, so `follow_term` (`generated.rs:529`) reads the whole set (`set_parents`, up to 5000 rows) and refreshes the item *and every descendant and translation*.
- **It skips the L4 guards.** This route bypasses both the `names_parents` check and the "something changed" check.

**Who can trigger it.** Any visitor who is not signed in, through any reader:

- a GET of the stale address (`alias_for_visit` asks before any view check);
- a sitemap page, which queues one job per stale term (up to `MAX_TERMS`);
- menus and listings, on their uncached path (plugins or read hooks present).

`release_unique_key` (`paths/mod.rs:263`) lets one more job queue while one runs. On SQLite every such GET takes the database write lock.

**How long it lasts.** The window lasts until the job removes the stale addresses. I found no stable state where `decide` stays false and the job never removes the address. Normally, then, the window is bounded. It is not bounded on a site whose workers are down or failing: every GET of a stale address is then a write transaction.

**Attack.**

1. A role change hides a parent with many descendants. This is a visibility change that is not a save, so nothing is queued.
2. An attacker fetches `/sitemap.xml?page=N` and then each stale address in a loop.
3. The paths producer's row lock is contended for every paths enqueue on the site, and up to N subtree jobs run.

**Fix at the invariant.**

- Do not queue work from the read path. Record the stale item in an idempotent "stale" set (in memory and rate-limited per instance), or queue a job that refreshes only that item and slot, without descendants.
- Better: when an authority or field-access change is made, have the gate queue one regeneration of the term sets whose pattern uses `{parents}`. This also closes the known limit.

### N2 (Low; confirmed by reading). A generated alias made manual at the same path loses its sources

**What.**

- `set_alias` (`paths/changes.rs:70-91`) and the item form's manual branch (`changes.rs:1027-1041`) always send `sources: Vec::new()`.
- In `store::assign_alias`, when `current.path == request.path`, the row is updated whenever `manual` or `sources` differ (`paths/src/store.rs`, the same-path branch at the top of `assign_alias`, around `:1395-1416`). The sources are overwritten with `""`.

**Attack.**

1. `/project-falcon/specs` was generated with sources `[Falcon]`.
2. An administrator opens the alias editor, or an editor unticks "follow the pattern" while the form shows the current path, and saves the same path.
3. The alias is now manual and names nobody.
4. Falcon is unpublished. `/project-falcon/specs` keeps answering 200 to everyone, and its redirect history keeps the name.

L1's invariant ("no public answer carries a token value the anonymous visitor may not know now") no longer holds for that address. Nobody chose to accept that.

**Fix.** Treat sources as a property of the path text, not of how it was made:

- keep `current.sources` when a manual request keeps the current path; or
- when a manual alias equals or starts with a path the pattern would have generated, record that path's sources.

Add a test: convert to manual at the same path, hide the parent, and expect a 404.

### N3 (Low; confirmed by reading). `holds_back` reads the version's own status, not whether a visitor can see it

**What.**

- `paths::holds_back` is `!entity.status` (`kernel/src/paths/mod.rs:1134`).
- For a translation, `entity` is the translation row. A translation saved as published under an original that is unpublished therefore gets a generated alias in its language's slot, from its current title.
- The original may never have been published, or may have been published and then hidden. The twentieth review notes that viewing a translation requires the original (D1's `allows_version`).
- The alias also follows later retitles and leaves redirects.
- `taken` treats a translation's slot as reaching the site-wide slot, so the path is held for everyone.

**Attack.**

1. An embargoed item, "Acme acquisition", is unpublished.
2. Its French translation is saved as published: "Rachat Acme".
3. `/rachat-acme` is now held, so a public writer gets `/rachat-acme-2`.

This is the F20 and L2 suffix oracle again, through the translation's status. The old `awaits_publication` also checked only the translation. L2's "a version hidden again keeps the alias it had" holds only when the *translation* is hidden, not when the original is.

**Fix.** Make `holds_back(version)` true when the version *or its original* is unpublished. Better still, decide it from `allows(anonymous, View, version)` for originals and translations alike. The roadmap notes that "viewable by anonymous" for role-restricted sites is an owner decision. Using "the original is published" for translations needs no owner decision.

### N4 (Low; confirmed by reading). An ancestor's editor can erase or evict descendants' redirect history, unaudited, which frees those paths for squatting

**Erasing the history.** Suppose a term editor holds `term.<set>.edit_any` (or can edit one ancestor) and nothing else.

1. They unpublish a parent and republish it.
2. On the hide, the follow job's `drop_stale` (`generated.rs:258-294`) **deletes** every redirect of every descendant that names the parent. Every earlier move's redirect with `[parent]` in its sources goes.
3. On republish, the aliases are regenerated, but the deleted history does not come back.

The follow job's audit entry counts only alias path changes (`generated.rs:595`), so these deletions are not audited. Deleting redirects otherwise needs `redirects.administer`.

**Evicting the history.** Renaming the parent `redirects_per_item` + 1 times (default 11), waiting for each follow job, pushes each descendant's original address out of the cap (`store.rs:1284`, `cap_automatic`).

**Why it matters.** L3 protects only *existing* automatic redirects (`taken`, `store.rs:843`). Once a redirect is deleted, the path is free. A typed-in tag (`term.<set>.create`) then takes the descendant's old public address. That is the L3 hijack, reached by a different route.

**Fix.**

- Do not delete stale redirects. Keep them: the answer-time check already makes them 404 while a source is hidden, and they come back if the source becomes public again. If the title text must not stay in storage, delete them only after a grace period, and audit the deletion.
- For the cap, count eviction as a redirect deletion. Either audit it, or exempt redirects whose source path another writer could then take.

### N5 (Info; confirmed by reading). Rows written before the migration name nobody

**What.**

- Migration `0004_address_sources` (`paths/src/schema.rs`) adds `sources` with default `''` and no backfill. No regeneration is queued.
- Every alias and redirect generated from `{parents}` before the upgrade is therefore treated as naming nobody, so L1 never applies to it.
- Cached `AliasHit` values from before the upgrade deserialise with `sources: []` (`#[serde(default)]`) until they are invalidated.

**Migration itself.**

- It looks correct on all four backends by reading. `Text { max: Some(370) }` renders as `VARCHAR`, so a literal default is valid on MySQL and MariaDB. `ADD COLUMN … NOT NULL DEFAULT` is valid on SQLite. The `below BOOL DEFAULT FALSE` column is equally plain.
- There is no down migration. Old binaries ignore the new columns, and new rows written by an old binary get `''`, which fails open.

Nothing has been released, so this affects only development databases.

**Fix.** Have the migration's first start queue `RegenerateAliases` for each term set whose pattern uses `{parents}`. Alternatively, make the column nullable and treat `NULL` as "unknown: recompute before answering".

### N6 (Info; confirmed by reading). Sources are truncated and parsed in a way that fails open

- `sources_text` stores at most `MAX_SOURCES` (10) ids.
- `parse_sources` silently drops anything that does not parse.
- Today `MAX_DEPTH` is 8, which means at most 7 parents, so nothing is dropped. If `MAX_DEPTH` is raised, or a row is corrupted, a named parent stops being checked.

**Fix.** Add a compile-time assertion that `MAX_DEPTH - 1 <= MAX_SOURCES`, and treat an unparsable entry as "not public".

### N7 (Info; correctness, confirmed by reading). `release_unique_key` allows two concurrent runs for one key

**What.**

- After the key is released (`jobs/src/job.rs`, `release_unique_key`), a second `FollowTerm` for the same term can be queued *and picked up by another worker while the first still runs*.
- `refresh_generated` reads a parent's title in `generate` and writes later in `write_alias`. A slower run can therefore write an alias computed before a newer save, after the newer run wrote the correct one. The result is a lost update until the next save.
- Confidentiality still holds, because the answer-time sources check catches an alias that names a parent hidden in the meantime.
- Other job types are unaffected, since only `FollowTerm` calls the release.

**Fix.** Choose one of:

- write the alias only if the row's `revision_id`/`updated_at` still matches the one read;
- run `FollowTerm` for one term under a per-term lock;
- keep the key and mark the job "dirty", so it re-runs once at the end.

### N8 (Info; confirmed by reading). Breadcrumbs read aliases without asking about sources

`path_crumbs` (`kernel/src/paths/layout.rs:357`) uses `ctx.paths.alias_at(prefix)`.

- **No leak.** The `href` is a prefix of an alias that already passed `address_shown`, and the crumb's title comes from `visible_items`.
- **But** it can link to an address that answers 404, and it is the only alias reader outside the invariant.

**Fix.** Use `alias_for_visit`, or filter the hits with `address_shown`.

### N9 (Info; suspected). Language claims adopted at startup can lose to a listing

**What.**

- At startup, `sync_claims` (`kernel/src/listings.rs`) stores listing claims first, then language claims (`replace_claims(…, false)`, where the first claim wins).
- If a listing's page is at `/fr` or under it, the language `fr` is left without a claim (only a warning is logged).
- From then on, the only refusal of aliases under `/fr` is the settings-level `language_prefix` check (form, alias editor, `generate`).
- Manual redirects (`save_redirect`) rely on the store claim alone, so one under `/fr/…` would be accepted. `corlith db check-paths` reports it afterwards.

**Fix.** Make a lost language claim a startup error. Alternatively, have `save_redirect` also ask `language_prefix`.

### N10 (Info; confirmed by reading). `displace` acts on one slot only

With `displace`, `taken` ignores automatic redirects in *every* reaching slot. However, `assign_alias` deletes the redirect at the chosen path only in `request.language`. A language-slot alias can therefore coexist with another item's automatic redirect at the same path in the site-wide slot. Only actors with `paths.administer` and `redirects.administer` can cause this.

**Fix.** Delete, and report, displaced redirects in every reaching slot.

### N11 (Info; not security). The progress fix inverts the race

`enqueue_regenerate` now records "queued" before enqueueing (`changes.rs` around `:1200`). Two consequences:

- A second request while a regeneration runs (the unique key dedupes to the running job) overwrites the running job's progress with "queued".
- If the enqueue fails, the status stays "queued".

### N12 (Info; confirmed by reading). The plugin interface document contradicts itself

**What the document says.** `docs/plugins/interface-stability.md` gives both of these:

- the interface includes "the JSON shapes of `principal`, hook payloads and results";
- "Hook names and payloads belong to the hooks themselves (core and packages version those), not to this interface".

**What the code has.** No mechanism versions *core* hook names or payloads. The renames (`bundle` → `subtype`, `langcode` → `language`, `presave` → `before_save`) changed payload keys while `SUPPORTED_API_VERSIONS` still accepts `0.2` and `0.1`. An access or `restrict_query` handler keyed on `bundle` reads `undefined`, which can fail open.

**Verdict.** The sentence is not defensible as written. Before a public pre-release invites plugin authors, do one of these:

- bump to `0.3`, so built components are refused;
- or state that core hook names and payload keys are part of the interface version, and freeze them per `api_version`.

Today no plugin exists, so the risk is zero now and grows from the first published plugin.

### N13 (Info). Process and project rules

- **Rule check:**
  - no `unsafe`;
  - no `unwrap`/`expect` outside tests (the four new `expect`s are in `#[cfg(test)]` modules);
  - no `todo!`, `dbg!`, `TODO` or `FIXME` added;
  - no AI attribution in the three commits or the merge (DCO sign-off only).
- **The word `bundle`:** it appears in new code as a reserved hook namespace (`plugin/src/hook_policy.rs`). It is a deliberate legacy reservation, not terminology for a concept. That is acceptable, but it should be named in the originality note so it is not "fixed" away later.
- **Scheduled job firing twice:** the SQLite run of `two_instances_fire_a_scheduled_job_once` firing twice is recorded but not investigated. Job dedupe now carries more weight (L4, N1, N7), so it should be investigated before release.

---

## Answers to the brief's questions

1. **Invariant or call site.** The fix is at the invariant for answers (see the summary). Readers that do *not* ask about sources:

   | Reader | Who sees it | Notes |
   |---|---|---|
   | Admin alias list (`admin/src/paths.rs:104`) | `paths.administer` | L8 |
   | Admin redirect list (`admin/src/redirects.rs:76`) | `redirects.administer` | Shows redirects naming hidden parents |
   | Item form props (`admin/src/content_paths.rs:37-44`) | The item's editor | Shows its stored alias |
   | `db check-paths` | Operator | |
   | Breadcrumbs (`layout.rs:357`) | Everyone | N8, no leak |

   Aliases are not exported. The cache is keyed correctly and is not an oracle. A stale "public" would need a visibility change that moves neither the change counter nor the authority tag. I found none: display and field-access changes go through the gate (`display.rs:393-399`).
2. **New oracle or denial of service.** The "unknown to everyone" answer creates no oracle: the item's own page tells the same story. The denial-of-service and amplification are N1 (anonymous) and N4 (an ancestor's editor).
3. **`holds_back`.**
   - Saves from the API, imports, scheduled moves and reverts all go through the after-save handler, which re-reads the row, so they are covered.
   - Review stages: the item form refuses alias changes outside a publishing move.
   - Drafts' manual aliases still claim their path, as the roadmap says.
   - The gap is N3 (a translation published under an original that is not).
   - "Keeps the alias it had" leaks no new title for originals.
4. **Displacement, the cap and races.**
   - Every writer and claim takes `lock_writes` (a row update, or the database write lock on SQLite) before `taken`, inside the same transaction. The `(language, path)` and `(language, source)` unique constraints back the same-slot case.
   - I found no race by reading. The cross-instance behaviour on MySQL and MariaDB was not observed.
   - Eviction order is per item and slot, newest kept. It can be driven by anyone who can rename the item or an ancestor (N4).
   - Displacement needs both permissions and is audited, but covers one slot only (N10).
5. **`release_unique_key`.** It allows concurrent duplicates and lost updates (N7). It does not weaken other job types.
6. **Migration.** Correct by reading; no backfill (N5); no down migration.
7. **What is not fixed or only partly fixed:**
   - L8 is admin-only.
   - L9 is a product decision; nothing leaks.
   - L11 (N12) is the one to settle before inviting plugin authors.

   Shipping the code as a public pre-release exposes no High or Medium issue that I found.
8. **Tests.** See below.
9. **Rules.** See N13.

---

## Verdicts on L1–L11

| ID | Verdict | Notes |
|---|---|---|
| L1 | **Partly.** At the invariant for every public answer | Breaks for manual-at-same-path (N2) and for rows from before the migration (N5). Non-save changes are handled lazily, with an anonymous-triggered cost (N1). |
| L2 | **Partly** | Translations under a hidden original (N3); manual aliases of drafts; role-restricted items (roadmap, owner decision) |
| L3 | **Fixed at the invariant** (`store::taken`) for existing redirects | Residual N4: an ancestor's editor can delete or evict redirects, after which the path can be squatted. N10 is cross-slot. |
| L4 | **Partly** | The queueing conditions, the dedupe and the cap hold by reading. Requests can trigger follow jobs that skip those conditions (N1), and concurrent runs are possible (N7). |
| L5 | **Fixed at the invariant** (store claims) by reading | N9 residual (suspected) |
| L6 | **Fixed** by reading (validation refusals are skipped) | Other errors still fail the job, as stated |
| L7 | **Fixed** by reading | No dedicated test |
| L8 | **Partly** (as the author states) | |
| L9 | **Not fixed** (as the author states) | |
| L10 | **Fixed** by reading, with unit tests | |
| L11 | **Partly** | See N12 |

Cannot tell without running: whether the path write lock serialises across instances on MySQL and MariaDB, and whether a running job's key release interacts with lease recovery.

---

## Tests

**What the `attack_…` tests check, by reading.**

- `attack_a_parent_hidden_later_names_no_public_address` checks what its name says. However, its "hidden without a save" case registers a read hook, `entity.term.topics.view_fields`. That puts the anonymous visitor on the uncached path, so the **cached** branch of `sources_public` is never exercised by a change that is not a save.
- `attack_a_draft_claims_no_address` and `attack_a_new_alias_never_takes_another_items_redirect` assert what they claim. The author records mutation runs for both.
- `attack_an_address_never_starts_with_a_language_prefix` uses `is_none_or`, so it would also pass if the term got no alias for an unrelated reason. Its later assertions (the form, `set_alias`, the redirect, the language save) are discriminating.
- `the_follow_job_runs_only_when_needed_and_redirects_are_capped` does not test `release_unique_key`: no change is made while a run is in progress.
- The author records that `attack_a_limited_editor_changes_no_other_address` and `attack_a_pending_title_names_no_address` did not fail under mutation. I agree that neither is shown to test a single guard. Rename them, or give each a mutation-proven guard.

**Missing tests:**

1. Revoke `term.view_published` (or change field access through the gate) with the page and decision caches active and no read hooks. Expect the stale address to answer 404 and then be removed.
2. N2: convert a generated alias to manual at the same path, hide the parent, expect a 404.
3. N3: a published translation of an unpublished original holds no path (no `-2` for a public writer).
4. N4: hide and republish a parent, and check that descendants' earlier redirects still exist (or that the deletion is audited); rename an ancestor past the cap, then check that a typed-in tag cannot take a descendant's original address.
5. N1: repeated anonymous GETs of a stale address queue at most one job, and do not walk descendants.
6. `release_unique_key`: a save during a run is followed, and two runs never write out of order.
7. A migration test that fills `0003` rows generated with `{parents}`, applies `0004`, and checks that L1 applies to them.
8. Cross-instance `lock_writes` on MySQL and MariaDB, with two app instances racing a generated alias against a language-prefix save.
9. L7 (an editor who may edit but not view an item uses "add to menu").

---

## Go / no-go for a public pre-release push

**Go, with conditions.** Nothing was executed for this review. I found no High, Medium or Low-Medium issue. The conditions:

- Mark L1, L2 and L4 as **partly fixed**, not fixed. Record N1–N4 as open items in `docs/ROADMAP.md`.
- Before the pre-release invites plugin authors, settle N12 (bump the interface version or correct the stability document).
- Do not recommend `{parents}` patterns for term sets with confidential parent titles until N2 and N4 are fixed. Do not run without job workers while `{parents}` is used (N1).

---

## Status of the findings (fix pass, 2026-12-17)

Fixes written by the fix pass on branch `worktree-agent-a4a16e3922a9c4f04`, **awaiting independent verification** (`docs/AGENTS.md` rule 11: a finding is fixed only when an independent reviewer confirms it). "Seen failing" means the exploit test was run against `0df4c3e` (the code before this pass) and failed; "mutation" means the named guard was then removed or reverted, the test failed, the guard was restored and `git diff` was clean. Mutation runs were made on PostgreSQL. Admin tests are in `crates/corlith-admin/tests/term_paths.rs`, store tests in `crates/corlith-paths/tests/store.rs`.

| ID | Status | What changed | Tests (seen failing first / mutation) |
|---|---|---|---|
| N1 | Fix written | Answering an address writes nothing: `paths::sources::shown` only decides (the regeneration it queued is gone). The authority gate now runs callbacks after a committed change with the audit actions it recorded (`Governance::on_change`); the paths module's callback queues one `paths.follow_term` per term set whose pattern uses `{parents}` (unique key per set, so changes coalesce) when an action may change what a visitor who is not signed in sees (`role.`, `plugin.`, `plugins.`, `config.import`, `subtype.`, `display.`, `stage_set.`, `language.`). The answer-time check stays the boundary. | `attack_a_visitor_queues_no_work` (seen failing: jobs queued by GETs; mutation: `sources.rs` as before the fix → fails); `a_permission_change_hides_a_stale_address_at_once_and_queues_its_regeneration` (passes on the old code, where the visitor's GET queued the job; mutation: the gate callback ignoring every action → fails; the decision cache keyed without the change counter and tagged without the authority tag → fails) |
| N2 | Fix written | Sources belong to the path text. `store::assign_alias`: a manual request that keeps the path with no sources keeps the stored ones (every writer). `paths::generated::manual_sources`: the alias editor and the item form's manual branch pass the current address's sources the new path still names (same path: all; another path: each source whose title's segment is still one of its segments, or whose row is gone — kept, failing closed). | store `a_manual_alias_at_the_same_path_keeps_its_sources` (seen failing; mutation: the store's keep removed → fails); `attack_a_manual_alias_keeps_the_titles_it_names` (seen failing: 200 at `/project-falcon/specs`; mutation: `manual_sources` returning nothing → fails on the changed-segment case) |
| N3 | Partly fixed (twenty-third review P4b: the item was not part of what the write checked); the race fixed in its fix pass, awaiting verification | `paths::holds_back` is asynchronous and holds a translation back while its item is unpublished (or gone). An item's save (after-save handler) brings its translations' aliases in line too, so a translation gets its address when the item is published. The roadmap's owner decision ("published", not "viewable by a visitor who is not signed in") is unchanged. | `attack_a_translation_of_a_hidden_item_claims_no_address` (seen failing: the translation held `/rachat-acme`; mutation: the translation check removed → fails) |
| N4 | Partly fixed (twenty-third review P3: evictions were audited only by the follow job; P7: kept redirects hold their paths with no end); P3 fixed and P7 given an end in its fix pass, awaiting verification | Stale redirects are no longer deleted: the follow job, regeneration and item saves move an alias leaving a redirect that keeps the old sources, so it answers like an unknown path while a source is hidden, answers again when it is public, and holds its path (`taken`) meanwhile. A stale alias is replaced by regeneration (leaving such a redirect), never removed without trace (`drop_stale` and `PathsService::delete_redirects` are gone). The cap reports what it pushes out (`AliasChange::evicted`); the follow job's audit entry `paths.alias.follow` lists those paths (at most 200, with the count) and is written whenever anything was pushed out. | `attack_an_ancestors_editor_erases_no_history` (seen failing: the history was `[]` after hide; mutations: no redirect left on a move → fails; the audit entry without the pushed-out paths → fails) |
| N5 | Fix written (fail closed) | Paths migration `0005_unknown_sources` marks terms' generated aliases and automatic redirects with empty sources `unknown` (all four backends: plain `UPDATE`s). The store reads an entry that is not an id as `UNKNOWN_SOURCE` (the nil id), which no visitor may be shown. At startup the term sets with such aliases are queued for regeneration (`paths::follow_unknown_sources`); redirects marked unknown stay hidden (their sources cannot be recomputed) but hold their paths. Lookups are cached under new keys (`s1:` prefix) and `AliasHit::sources` has no default, so an entry cached without sources is never read. | store `addresses_from_before_sources_are_unknown` (seen failing; mutation: the migration's `UPDATE` matching nothing → fails); `an_address_with_unknown_sources_is_hidden_until_regenerated` (seen failing: 200; mutation: no startup regeneration → fails) |
| N6 | Fix written | `sources_text` refuses more than `MAX_SOURCES` ids (an internal error) instead of cutting; `parse_sources` reads an unparsable entry as unknown; a compile-time assertion `MAX_DEPTH - 1 <= MAX_SOURCES` (kernel `paths::sources`). | store `sources_fail_closed` (seen failing on both halves; mutations: truncation as before → fails; parsing that skips → fails. Removing the refusal alone does not fail on PostgreSQL, where the column's length refuses 11 ids anyway) |
| N7 | Partly fixed (twenty-third review P4a, P5: the "already in line" return outside the lock; an ancestor's idle saves made writers give up); fixed in its fix pass, awaiting verification | A generated alias records the versions it was computed from (`paths::Read`: the version, its item, each parent and parent translation read). `PathsService::write_alias_from` takes the path write lock, re-reads their revisions in the transaction and writes only if all are unchanged; otherwise the alias is computed again (up to five times, then left to the change that keeps moving it). Every generated writer goes through it (the after-save handler, the item form, the follow job, regeneration). `release_unique_key` is unchanged: concurrent runs no longer overwrite each other. | `a_change_made_while_the_follow_job_runs_is_not_lost` (seen failing: the held job wrote `/beta/child` over `/beta/kid`; mutation: the revision check removed → fails). Its second half (a parent renamed while the job is held is followed by the next job) covers `release_unique_key` |
| N8 | Fix written | Breadcrumbs link only aliases `address_shown` allows. | No dedicated test |
| N9 | Confirmed and fix written | Confirmed by a test: with a listing at `/fr` and French added behind the gate's back, the next start left `fr` without a claim and `/fr/old` was stored as a redirect. The kernel's `save_redirect` now refuses a source under a language's URL prefix from the settings (as the alias writers do); a language left without its claim at startup is logged. The reviewer's reading (listing claims first) holds only when no language claim was stored before: a language claim already stored wins. | `a_language_prefix_lost_at_startup_still_refuses_redirects` (seen failing; mutation: the settings check removed → fails) |
| N10 | Fix written | With `displace`, `assign_alias` deletes (and reports in `AliasChange::displaced`, now a list) other items' automatic redirects at the chosen path in every slot the path reaches. | store `displacing_removes_the_redirect_in_every_reaching_slot` (seen failing; mutation: own slot only → fails) |
| N11 | Fix written | `enqueue_regenerate` enqueues the job, writes "queued" and records its audit entry in the gate's one transaction, and writes "queued" only when the job is new: a request that finds a job waiting or running leaves its progress alone; a failed enqueue writes nothing. | `a_second_regeneration_request_keeps_the_progress` (seen failing; mutation: written whatever the dedupe → fails). The failed-enqueue case has no test |
| N12 | Document corrected; decision open | `docs/plugins/interface-stability.md` no longer says hook payloads are both inside and outside the interface: it states that core hook names and payload keys are not versioned today, that they changed while `0.2` and `0.1` were accepted, and points at the ROADMAP item. The interface version is **not** bumped (owner decision). | — |
| N13 | Investigated | SQLite `two_instances_fire_a_scheduled_job_once`: not reproduced in 30 isolated runs on SQLite before the change, 10 runs of the whole kernel `jobs` test binary on SQLite, and 30 isolated runs after. By reading, the tick's compare-and-swap (`UPDATE … WHERE next_at = <due>` in a write transaction, the job enqueued in the same one with a tick key) fires each tick once. The test's bound assumed at most five ticks while it measured only the 4.2 s sleep, but ticks start when the *first* instance runs its scheduler, before the second one is built: a slow build (a loaded machine) gives a sixth tick and fails `ran.len() <= 5` with no tick fired twice. The test now bounds the count by the time measured from before the first instance starts and asserts that the ticks the instances report firing (`schedule.fired`) are distinct. The original failure's message was not kept, so the cause is the most likely one, not a proven one. | Not a security fix |

Tests the review listed as missing: 1 (`a_permission_change_hides_…`, cached branch, no read hooks), 2 (N2), 3 (N3), 4 (N4), 5 (N1; descendants are not walked because nothing is queued), 6 (N7 / `release_unique_key`), 7 (store migration test and the admin startup test), 9 (L7: `attack_the_forms_menu_placement_links_only_what_its_author_may_view`) are written. **8 (two application instances racing a generated alias against a language-prefix save on MySQL and MariaDB) is not written** (ROADMAP open item).

Existing tests changed: `attack_a_parent_hidden_later_names_no_public_address` and `attack_a_hidden_parent_translation_names_no_public_address` asserted that redirects naming a hidden parent are deleted (the N4 weakness); they now assert they are kept and answer 404 to everyone. The first one's field-access case relied on the visitor's request queueing the regeneration (N1); it now asserts the internal path answers 200 and the alias follows at the term's next save. `attack_a_new_alias_never_takes_another_items_redirect` reads `displaced` as a list (N10). Store `a_changed_alias_redirects_to_the_item` likewise. Kernel `jobs.rs` `two_instances_fire_a_scheduled_job_once` as described under N13. No assertion was removed without a stronger one in its place.

**Mutation record (PostgreSQL; each guard restored and `git diff` clean afterwards).** Store: N2 keep removed → `a_manual_alias_at_the_same_path_keeps_its_sources` fails; N10 own slot only → `displacing_removes_the_redirect_in_every_reaching_slot` fails; N6 truncation as before → `sources_fail_closed` fails (removing the refusal alone does not: PostgreSQL refuses the longer value); unparsable entries skipped → `sources_fail_closed` and `addresses_from_before_sources_are_unknown` fail; the migration's `UPDATE` matching nothing → `addresses_from_before_sources_are_unknown` fails. Kernel, admin tests: `manual_sources` returning nothing → `attack_a_manual_alias_keeps_the_titles_it_names` fails; the translation check of `holds_back` removed → `attack_a_translation_of_a_hidden_item_claims_no_address` fails; no redirect left by a follow move → `attack_an_ancestors_editor_erases_no_history` fails; the pushed-out paths left out of the audit entry → the same test fails; the gate callback ignoring every action → `a_permission_change_hides_…` fails; the decision cache keyed without the change counter and without the authority tag → the same test fails (200 after the revocation); `sources.rs` as before this pass (a visitor's answer queues the regeneration) → `attack_a_visitor_queues_no_work` fails; the revision check of `write_alias_from` removed → `a_change_made_while_the_follow_job_runs_is_not_lost` fails; the settings check in `save_redirect` removed → `a_language_prefix_lost_at_startup_still_refuses_redirects` fails; "queued" written whatever the dedupe → `a_second_regeneration_request_keeps_the_progress` fails; no startup regeneration → `an_address_with_unknown_sources_is_hidden_until_regenerated` fails; the item form's `check_new_targets` replaced by success → `attack_the_forms_menu_placement_links_only_what_its_author_may_view` fails (an access handler denies the editor view while edit is allowed; a first version without it passed under the same mutation and was rewritten).

The two tests the review named: `attack_a_limited_editor_changes_no_other_address` **fails** with both layers of the alias editor removed (the admin route's `paths.administer` and the kernel's `lock.require(PATHS_ADMINISTER)` in `set_alias`, each replaced by `admin.access`): the limited editor's `PUT /admin/paths/{id}` answers 303 instead of 403. Its other refusals (another set's term, content, patterns, regeneration) were not mutated one by one. `attack_a_pending_title_names_no_address` does **not** fail with both re-reads of the row removed (the item form's in `apply_form` and `follow_pattern`'s): a pending version reaches no alias writer at all (the save hands over the row, and the paths module does not listen to pending saves). It is renamed `a_pending_title_never_reaches_an_alias_writer` and documented as a regression check of the whole path, not of one guard.

Suites after the last change (crates paths, jobs, kernel, admin, cli, `--all-features`, `--no-fail-fast`): PostgreSQL, MySQL, MariaDB and SQLite each 1101 passed, 0 failed, 1 ignored (the `no_run` doc example in `corlith-jobs/src/testing.rs`). `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings` and `cargo xtask catalogues` pass. Frontend: only two comments of `frontend/e2e/term-paths.spec.ts` changed; typecheck, lint and Vitest were not run (no `node_modules` in the worktree), and Playwright was not run.
