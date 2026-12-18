# Twenty-fifth security review — 2026-12-18

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Every statement below comes from reading `foundation` at `1fe2929` with `git show`, `git diff 78cc7a6 1fe2929`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the twenty-fourth review's Q1–Q10 (merge `1fe2929`: `0d904d0`, `2d6fa09`, `d17ef3a`). The status table, ROADMAP lines, code comments and commit messages were read as claims to test, not as evidence. Line numbers are at `1fe2929`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, concurrency or backend behaviour that I did not observe.

---

## Summary

The pass fixes Q1 at the invariant. A gate change now writes one plain insert with a fresh UUIDv7 key into a table that nothing else locks. MySQL and MariaDB sessions run at `READ COMMITTED` (`corlith-db/src/db.rs:105`), so the carry-out's selects and deletes by primary key take no gap locks that could hold back that insert. Queueing the follow jobs, and deleting the rows, happen in one transaction after the commit.

Q2 removes the gate from the address write. Q3, Q6, Q7 and Q9 hold by reading.

The highest-risk change is Q8's per-request decision cache. I found no reachable bypass in the three scopes that use it today, but its key is too coarse: it identifies an entity by id and revision only. `may_view_unpublished` builds a `status = false` copy of a stored item with the same id, revision and owner. Inside a scope, that copy would be answered from the cached decision on the published row. The scope entry point is `pub` (R1).

The other findings are Low or Info.

**Counts:** 0 High, 0 Medium, 3 Low (R1–R3), 6 Info (R4–R9).

---

## Findings

### R1 (Low; collision confirmed by reading, no reachable exploit found today). The per-request decision cache keys an entity by id and revision, not by what is decided on

**What.**

- `once` (`kernel/src/access.rs:138`) keys a decision by `Decided` (`:126`): principal, kind, operation, id, revision, owner and language.
- `allows_item` (`:1203`) uses it for every stored, non-translation target. The key leaves out:
  - `target.published`, which `Grants::permitted` reads (`:435`);
  - the entity's `status`, `fields`, `entity_type` and `subtype`, which the access hooks and `restrict_query` handlers receive.
- The design assumes that "same id and revision" means "same row". That is false for in-memory copies:
  - **`EntityAccess::may_view_unpublished`** (`kernel/src/stages/items.rs:316-324`) clones a stored item, sets `status = false` and calls `allows(View, …)`. The id, revision and owner are unchanged, so the key equals that of `allows(View, &stored)`. In a scope where the stored, published item was already decided `true` (for example for a principal holding only `view_published`), the copy is answered `true` from the cache. The principal is then treated as allowed to see the **pending version** (`item_stage`, `hidden_revisions`, `load_latest`, `stage_save`).
  - `display::unsaved_item` (`kernel/src/display.rs:857`) gives every unsaved item `id = nil` and `revision = nil`. Two unsaved items of different subtypes with the same owner share one key.

**Reachability today (confirmed by reading).** The three scopes are the API's translation `PUT` and `DELETE` and `translation::add`. In them, `may_view_unpublished`, `item_stage` and `load_latest` are called only on translations. A translation takes `allows_version`, whose final decision is not cached, and whose item-level decision is made on a fresh `get_raw` of the original. I found no path in those scopes that hands a modified non-translation copy to `allows`.

**Why it still matters.** `EntityAccess::deciding_once` is `pub` and documented as a general "one request" wrapper. The obvious next users are the admin item form and the item API, and both call `may_view_unpublished` on items (`admin/src/content.rs:881`, `admin/src/media.rs:152`, `stages/items.rs:422,473,487,674`). Wrapping any of them would silently let a `view_published` principal see the pending revisions of published items in review stages: the seventeenth review's H9 class.

**Fix at the invariant.** A cached answer must be keyed by everything the decision reads.

- Add `target.published`, `entity_type` and `subtype` to `Decided`.
- Cache only when `target.entity` is the stored row. Either compare a digest of `Named::of(entity)` (reuse the Q4 type), or refuse to cache when `entity.id.is_nil()` or when the caller passes a copy.
- Make `deciding_once` `pub(crate)` until a second door needs it.

**Missing test.** Inside `deciding_once`, decide `View` on a published staged item as a `view_published` principal, then call `may_view_unpublished`. It must be `false`.

### R2 (Low; suspected, timing). The runner drops a wake that may be for a follow-up recorded after the start's own carry-out

`start_follow_ups` (`kernel/src/paths/mod.rs:84-92`) runs `carry_out`, then `follow_ups::start` (`kernel/src/paths/follow_ups.rs:254-287`). That function discards any stored permit with `timeout(Duration::ZERO, notify.notified())` (`:257`).

A gate change or an evicting save made by another task in the gap would have its wake discarded. Examples are a subtype event's own task, or a plugin watch. The follow-up or eviction audit then waits for the next wake in this process, the minutely `paths.follow_ups` job (which needs workers), or the next start.

The comment's premise, "what it was for is carried out already", holds only for wakes stored before `carry_out` read the table.

**Fix.** Do not discard the permit. One spurious carry-out at start costs two `SELECT`s.

### R3 (Low; confirmed by reading). Pending eviction audits sit outside the append-only protection, are written as `system`, and can be delayed without bound

- The `evict` row (`paths/mod.rs:1027`) is durable and atomic with the eviction. A crash after the commit loses nothing: the row is carried out at the next start or by the minutely job.
- Until it is carried out, the row is in `path_follow_ups`. That table is not in `harden::APPEND_ONLY`, so the hardened runtime role (fourth review F6) may `UPDATE` or `DELETE` it. Committed audit records cannot be changed that way. Under F6's threat model, a compromised runtime credential can now **suppress or rewrite** eviction audits that are still pending. Before this pass, it could not: the record was in the append-only table in the same transaction.
- The window is normally under a second. It is unbounded while `carry_out_evictions` fails (gate unavailable, storage errors) and no workers run the minutely job. It is up to a minute when workers run.
- An attacker cannot widen the window without database access. While the window is open, though, another item can take a freed path, and that item's audit record lands in the chain **before** the eviction record. The `at` field preserves the true time, but a reader of the chain in `seq` order sees "taken" before "freed".
- The record's actor is `Actor::system()`. The summary does not name the account whose save caused the eviction. This was the same before this pass (P3), but an audit rebuilt from the row cannot recover it either.

**Fix.** Pick one:

- record the acting account (id and source) in the `evict` summary and write it as the record's actor;
- or add `path_follow_ups` to the hardening grants as insert, select and delete only, with no `UPDATE`.

The fix author flags the "after commit" ordering as an owner decision. The ROADMAP's Q2 rest line says it, but not the hardened-role aspect.

### R4 (Info; confirmed by reading). `RecordLock` is "no authority change" by convention, not by construction

`RecordLock` (`governance/mod.rs:1589-1612`) offers `record`, `release` and `db()`. `db()` is a raw handle in the gate's transaction. Crate code holding a `RecordLock` could write role or permission rows, and the release would skip the cache invalidation, the decision epoch and the plugin decision hook (`:1465-1469`).

Today the only users are `carry_out_evictions` and `follow_term`. Both only read and delete `path_follow_ups` and write audit records. The step-up coverage exemption (`step_up_coverage.rs:116-120`, `AUDIT`) is justified for `record` itself: it is `pub(crate)`, takes an `Actor` only to name it, and writes one audit row, exactly like `GovernanceLock::record`.

**Fix.**

- Replace `db()` with a narrow `remove_follow_ups(ids)` method.
- Or, in debug builds, assert at `commit(false)` that the governance lock row's `changes` counter and the authority tables are untouched.
- Add a test that an eviction does not move `decision_epoch`. Nothing tests the claimed cost saving.

### R5 (Info; suspected). The start now waits, without a bound, on the gate and on the job producer row

`start_follow_ups` runs `carry_out` inline in `AppBuilder::build`:

- `carry_out_follows` holds a write transaction and `enqueue_in` locks `job_producers`;
- `carry_out_evictions` takes the gate.

If another instance holds either for a long time, the start waits. PostgreSQL and MySQL have no lock timeout configured here. A failure is only logged.

This is mostly pre-existing: `follow_unfollowed` enqueued at start, and `revoke_forbidden_grants` takes the gate. It does **not** hold back revocations, which was the Q1 concern.

The runner holds the `AppContext` strongly for as long as such a wait lasts, so "holds the application only while working" can mean a long time. The `plugin_security` test now polls up to 5 s for the release (an accommodation, not a weakening). The spawned runner task is never woken after the application is gone, so it stays parked forever: a small leak per built application, visible in test binaries.

### R6 (Info; confirmed by reading). Q4's "every column but revision and dates"

- **Rows only.** `Named` (`paths/mod.rs:1371-1400`) covers the `entities` row. It excludes `created_at` and `updated_at`, and the derived `title_folded` and `fields_search`. A hook that decides on `updated_at` or `created_at` ("hide items older than…") is missed. Inputs outside the row are missed too (the time, another table, the owner's account, plugin state), as the ROADMAP's Q4 rest line says. Answer-time `decide` still fails closed.
- **Pending revisions.** `pending` is included. On a term set with review stages, every draft save of a parent changes `pending.revision_id`, so it invalidates concurrent descendant writes and queues a follow job (deduplicated per term). That is cost, not exposure.
- **Plugin `entity.before_save` hooks.** Such a hook may stamp a field on every save. On such a site, every save, including an idle one, invalidates and re-queues, which reintroduces P5's give-up. The follow job the trigger queues now compensates for the give-up.
- **Position.** `position` is in `fields`, so a tree reorder invalidates concurrent descendant writes. Within `TREE_SAVE`, one job per set is queued.

I found no column that changes on every save without a hook doing it.

### R7 (Info; confirmed by reading). Q5's substring heuristic

`manual_sources` (`paths/generated.rs:425-475`) keeps **every** source if any form of **any** segment of the old path is a substring of the new path (`:458`). That includes the item's own title segment (`/falcon/specs` → `/specs-v2` keeps Falcon) and two-letter initials (`pf`). A title with a one-character word (`A`, `X`, `9`) keeps its source for almost any path. All of this fails closed: the alias answers nobody while the source is hidden, and its path stays held. There is no squatting by others.

Still missed:

- abbreviations other than initials (`/falc/…`, `/f/…`: a single-word title gets no initials, so `f` is not a form);
- spelled-out numerals;
- a translation of the title;
- reordered fragments and deliberate misspellings.

The author typed the text, as the twenty-fourth review said. The test's transliteration case passes through the old-path rule, so neither transliteration layer is shown necessary, which the status table honestly records.

### R8 (Info; confirmed by reading). Q7's pruned-path list

`redirect.prune` now lists up to 200 freed source paths. `audit.view` holders who lack `redirects.administer` or `paths.administer` can read paths that may name hidden titles (stale redirects). P3's `paths.alias.evict` records already do this, so the class is not new. If the owner considers `audit.view` narrower than path administration, both records should be filtered on read, not just this one.

### R9 (Info; confirmed by reading). Tests and records

| Test | Assessment |
|---|---|
| `attack_a_revocation_is_made_whatever_the_job_queue_says` | Discriminates on quota on every backend. The lock half (`job_producers … FOR UPDATE`) runs on PostgreSQL, MySQL and MariaDB only, and was run there only at the first commit. The runner change of `2d6fa09` was run on SQLite only. |
| `an_eviction_waits_for_no_gate_and_is_still_audited` | Discriminates on PostgreSQL, MySQL and MariaDB only, as recorded. On SQLite, a save by a task holding the gate still cannot complete: the entity write's `BEGIN IMMEDIATE` waits behind the gate's own transaction. The twenty-fourth review's reentrancy hazard therefore remains on SQLite, at the entity layer. The "cannot wait for itself" wording in `follow_ups.rs:24-25` and the status table should say "on server databases". |
| `attack_an_ancestor_hidden_by_any_field_is_not_named` | Sound. Both halves were mutated separately. |
| `an_api_add_asks_each_hook_once` | Counts calls with an allowing hook only. Nothing shows that a cached decision is **not** reused when it must not be (R1's case, a revision change in the request, or another principal in the same task). |
| `of_two_instances_that_read_one_tick_exactly_one_fires_it` | Deterministic and discriminating on every backend. `fire_tick_read_twice` is behind `corlith-jobs/testing`, which only `[dev-dependencies]` enable. No `[features]` entry forwards it, and `resolver = "3"`, so it is absent from shipped builds. Splitting `tick` into `read_tick` and `fire` keeps the compare-and-swap in `fire`'s write transaction, so production atomicity is unchanged. |
| `a_missing_id_and_a_hidden_one_are_one_error_in_the_kernel` | Sound. `save_moving` was not mutated separately (recorded). |

**Not tested:**

- an eviction moves no decision epoch and flushes no cache (R4);
- the runner's start-time wake (R2);
- carry-out under persistent failure (rows kept, nothing lost, nothing done twice);
- two instances carrying out the same `evict` rows (audited once).

**Rules: clean.** In `78cc7a6..1fe2929` there is no `unsafe`, `unwrap`, `expect`, `panic!`, `todo!`, `dbg!`, `TODO` or `FIXME` outside tests (the one `expect` is in `paths/schema.rs`'s `#[cfg(test)]`). No Drupal terms were added. The commits carry no AI attribution or session trailer, and all three carry DCO sign-off.

**Records.**

- The status table and "Runs" paragraph are honest about what was not run: the full suites on PostgreSQL, MySQL and MariaDB, and the second commit's runner change on SQLite only. The ROADMAP gains Q1, Q2, Q3.2/Q8, Q4 and Q5 rest lines. The P6 and P10 lines are updated accurately.
- Overstatements:
  - Q2's "a save made by a task holding the gate can no longer wait for itself" (SQLite: R9);
  - the RecordLock doc's "nothing it makes can be an authority change" (R4);
  - the Q8 row does not mention that the key relies on revision identity (R1).

---

## Verdicts

| ID | Verdict | Notes |
|---|---|---|
| Q1 | **Fixed at the invariant** by reading | Insert is non-blocking on all four backends (`READ COMMITTED` on MySQL and MariaDB, fresh UUIDv7 primary key, no other locker). The 10 s bound remains, and only a storage error fails the change. Rows are deleted atomically with the enqueue. A double carry-out is harmless (unique keys, idempotent follow). No poison row. R2 and R5 are minor. The full PostgreSQL, MySQL and MariaDB runs at `1fe2929`: **cannot tell without running**. |
| Q2 | **Fixed**, with a weaker audit guarantee | The gate is gone from `write`, and evictions are recorded atomically. The audit lands after the commit, is pending outside append-only protection, and has `system` as actor (R3). `RecordLock` safety is by convention (R4). The SQLite reentrancy remains (R9). |
| Q3 | **Fixed** by reading | `stored_or_unseen` in `load_shown` and `save_moving`. Timing remains (open item). |
| Q4 | **Fixed at the row level** | Inputs outside the row are documented (R6). |
| Q5 | **Fixed, failing closed**; heuristic | R7. |
| Q6 | **Fixed** (test) | The feature is absent from shipped builds. Atomicity is unchanged. |
| Q7 | **Fixed** | Batched prune. 200 paths audited. R8 (Info). |
| Q8 | **Partly** | Hook calls are made once, and I found no reachable bypass today. The cache key is too coarse (R1). It must be fixed before `deciding_once` gets another caller. |
| Q9 | **Fixed** by reading | The single-item query is now stricter: `contains(id)` instead of `total > 0`, so a handler that rewrites the restriction can no longer make another row count. No widening. |
| Q10 | **Corrected**, small new overstatements | R9 "Records". |

## Missing tests

1. R1: inside `deciding_once`, `may_view_unpublished` on a published staged item after `allows(View)` returns `false` for a `view_published` principal. Also: a decision after a save in the same scope is made again.
2. R4: an eviction or a `paths.alias.follow` record moves no `decision_epoch` and flushes no authority tag.
3. R2: a follow-up recorded between the start's carry-out and the runner's start is carried out without a further wake.
4. Q2: two instances carrying out the same `evict` rows produce exactly one audit record each, on PostgreSQL and MySQL.
5. Carry-out under persistent enqueue failure: the rows are kept and later carried out once.
6. Still open from earlier reviews: the gate-action classification table, P10's unique-index race, the twenty-third review's missing test 4, two instances on MySQL/MariaDB, N8, and N11's failed enqueue.

## Go / no-go for a public pre-release push

**Go, with conditions. Nothing was executed for this review: no build, test, migration or mutation run.** I found no High or Medium issue.

- Run the full suites on PostgreSQL, MySQL and MariaDB at `1fe2929` before calling Q1/Q2 verified. The fix pass could not, and the second commit's runner change has run on SQLite only.
- Narrow the `deciding_once` key, or make it `pub(crate)`, before any further door adopts it (R1). Add the R1 test.
- Record R3 (pending eviction audits outside append-only, actor lost) next to the Q2 rest line as an owner decision.

---

## Status of the findings (fix pass, 2026-12-18)

Written by the fix pass, not by the reviewer: **fixes written, awaiting independent verification** (`docs/AGENTS.md` rule 11). "Seen failing" means the test was run against the code before the fix and failed. "Mutation" means the guard was removed, the test seen failing, and the guard restored (`git diff` clean against the fix).

| ID | Status | What changed | Test, and mutation record |
|---|---|---|---|
| R1 | Fix written | `Decided` (`kernel/src/access.rs`) now holds everything a cached decision reads from its caller: the principal, which decision, the target's facts as given (type, subtype, owner, published) and a clone of the whole entity; reuse needs equality of all of it, so a copy differing in status, fields, subtype, dates or pending version is decided again. An entity with a nil id (never saved) is never cached. `deciding_once` is `pub(crate)`; tests outside the crate use `deciding_once_for_tests` (feature `testing` only, a dev-dependency feature). The scope is a task-local, so a spawned task decides anew (tested). What a decision reads outside its input (the time, other tables, plugin state) is still read once per request (documented on `Decided`). | Kernel `stages.rs`: `attack_a_decision_on_the_published_row_is_not_reused_for_its_unpublished_copy` (a `view_published`-only reader: `allows(View)` on the published row, then `may_view_unpublished` and `item_stage`, in one scope) — seen failing (`!unpublished`). `attack_unsaved_items_of_two_subtypes_are_decided_separately` (a writer who may create reports, not memos) — seen failing (`!memo_allowed`). `a_decision_is_made_again_after_the_item_changes_in_the_same_request` (retired in the scope; and a `status = false` copy of the same revision) — seen failing. `a_decision_never_crosses_principals_or_tasks` (hook calls counted: once per principal, again in a spawned task) — passed before and after (a property, not an exploit). Mutations: (1) the comparison back to principal, decision, id, revision, owner and language → the published-row and changed-item tests fail; the unsaved-item test still passes (held by the nil-id rule); (2) that plus the nil-id rule removed → all three fail; (3) the principal left out of the comparison → `a_decision_never_crosses_principals_or_tasks` fails. |
| R2 | Fix written | `follow_ups::start` no longer discards a stored wake; a spurious one costs one read. | Kernel `paths::follow_ups::tests::a_follow_up_recorded_before_the_runner_starts_is_carried_out` (an `evict` row recorded and its wake given before the runner starts; carried out within 10 s with no further wake) — seen failing. Mutation: the discard restored → fails. |
| R3 | Partly fixed; owner decision recorded. **Corrected by the twenty-sixth review (S3, S4, S6):** the attribution ignored entity-hook depth, so a plugin's host save, or a hook handler's nested save, inside an account's save was audited as that account; the actor is read back from the mutable pending row; the stuck listing used each instance's clock and `check-paths` printed its 200 cap as the total. See the twenty-sixth review's status table | The `evict` summary records `by`, the account whose write caused the eviction: the request's (`paths::acting_for`, used by the item form's `apply_form`), else the author of the entity operation it follows (`text::acting_account`), else none. The record's actor is that account (`Actor::unattended(id)` via source `system`), or the system for a job or the start. Ordering: the record carries `at`, the eviction's time; the module documentation and `ARCHITECTURE.md` say `seq` is when it was carried out and to read by `at`. Stuck follow-ups: `paths::stuck_follow_ups` lists those waiting over `STUCK_AFTER` (10 min); each failed carry-out logs them as an error; `corlith db check-paths` lists them and fails. Not changed: the pending row is outside append-only protection — writing the record in the eviction's transaction (undoing Q2) or restricting grants is an owner decision, recorded in ROADMAP next to the Q2 rest line. | Admin `term_paths.rs` `attack_every_address_the_cap_pushes_out_is_audited`, extended: the item form's eviction audited as the saving account, an account's own rename (`EntityAccess::update`) as that account, a raw entity-service save as the system. Mutations: the form's `acting_for` given no account → fails ("the item form's eviction was not audited as the account that saved"); the fallback to the entity operation's author removed → fails ("an account's save was audited as the system"). Kernel `an_eviction_is_audited_as_the_account_that_caused_it` — mutation: actor always system → fails. Kernel `a_follow_up_waiting_too_long_is_listed_as_stuck` (written with the fix; the listing is new). Not tested: the listing in `corlith db check-paths`' output (the command's start carries out any row a test can store; the table's `kind` check admits only `follow` and `evict`). |
| R4 | Fix written | `RecordLock::db()` is gone. The lock offers `fetch_all` (a select), `remove_follow_ups(ids)` (deletes `path_follow_ups` rows only), `record` and `release`; `carry_out_evictions` uses only these. `follow_term` used only `record`. | Kernel `an_eviction_moves_no_decision_epoch_and_flushes_no_authority_cache` (an authority-tagged cache entry and the decision epoch, unchanged by a carried-out eviction; a plain gate release then moves both, so the test discriminates). Mutation: `RecordLock::release` committing as an authority change → fails. The narrowing itself is by construction (no handle to misuse), not by test. |
| R5 | Fix written. **Corrected by the twenty-sixth review (S2, S5):** `carry_out_within` cancelled the carry-out at any await point, including inside an open transaction and while waiting on the gate's row lock (on PostgreSQL, MySQL and MariaDB the abandoned statement stayed queued on the server: shown by `a_carry_out_held_back_by_another_instance_gives_up_and_holds_nothing` with this mechanism restored); the test below cancelled on the in-process mutex before any transaction opened, so it proved neither; "within a minute" held for an idle runner only, untested. See the twenty-sixth review's status table | The start's and the runner's carry-outs run under `carry_out_within(CARRY_OUT_LIMIT)` (30 s): past it, the stuck follow-ups are reported and an error is logged at error level; what is waiting stays (each batch commits or rolls back whole). The runner now wakes every `PERIOD` to see whether its application is gone and then ends, instead of staying parked. The scheduled job is unchanged (the job system bounds it). | Kernel `a_carry_out_held_back_gives_up_in_time_and_loses_nothing` (the gate held: the carry-out fails within its 300 ms limit; the row is kept; after release it is carried out and audited once). Written with the fix (the function is new). Not tested: the runner's end within a minute of its application. |
| R6 | Recorded, no code change | The comparison is unchanged. A decision reading dates or data outside the row cannot be told from the row; the answer-time check on every address (`sources_public`) is the fail-closed boundary, but its cached result for anonymous visitors is kept per decision epoch for up to an hour, so a decision changing with the time alone can lag until the next write or authority change. Re-queueing by a hook that stamps a field on every save is bounded by the follow job's unique key (one waiting job per term). Recorded in ROADMAP (Q4 rest). | — |
| R7 | Recorded, no code change | The missed forms (other abbreviations, a one-word title's initial, spelled-out numerals, translated titles, reordered or misspelt fragments) are listed in ROADMAP (Q5 rest), `ARCHITECTURE.md` and the site builders' guide ("Patterns"). The admin form's own help text is unchanged. | — |
| R8 | Fix written; **incomplete (twenty-sixth review S1):** the `target` of `redirect.create`, `redirect.update` and `redirect.delete` records is the redirect's source path, which stayed listed and searchable, and `menu.*` summaries (link paths) were not redacted; the test below did not look at the target. See the twenty-sixth review's status table | The admin audit page shows the summary of `paths.*` and `redirect.*` records as `{ "redacted": true }` to a reader who holds neither `paths.administer` nor `redirects.administer`; action, actor, time and target stay listed; the chain is verified on the stored records. `ARCHITECTURE.md` and `PAGES.md` say who may read listed paths. | Admin `governance.rs` `attack_an_auditor_without_path_rights_reads_no_listed_paths` (an `audit.view`-only reader and a `redirect.prune` record) — seen failing. Removing the redaction is the code before the fix. |
| R9 | Corrected | The twenty-fourth review's Q2 row (SQLite reentrancy, `RecordLock`), Q8 row (revision-keyed cache) and second-commit paragraph (dropped wake) are annotated. The follow-ups module documentation now says "on PostgreSQL, MySQL and MariaDB" and that SQLite still waits. `an_eviction_waits_for_no_gate_and_is_still_audited` already documents that it discriminates on server databases only and branches on SQLite; it was left as it is. Missing tests written: 1 (R1), 2 (R4), 3 (R2), 4 within one process (`two_carry_outs_at_once_audit_each_eviction_once`; two processes on PostgreSQL and MySQL not), 5 for an eviction held back by the gate (a `follow` under a persistent enqueue failure not). | — |

**Runs (SQLite only).** PostgreSQL, MySQL and MariaDB were unreachable (Docker was down), so nothing ran on them: `an_eviction_waits_for_no_gate_and_is_still_audited` and the lock half of `attack_a_revocation_is_made_whatever_the_job_queue_says` did not discriminate in this pass. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings`: clean. On SQLite: db, paths, http, entity and jobs 441 passed, 0 failed; kernel 535 passed, 15 failed — the 14 `assistant_checks` tests that need the Docker daemon and `media::the_object_store_backend_holds_files_too`, which needs the object store; admin 392 passed, 1 failed (`attack_a_revocation_is_made_whatever_the_job_queue_says`), then `term_paths` 37 passed four times in a row after the fix below; api and cli 92 passed, 4 failed, all needing the Docker daemon (`ai::tests::f10_ai_build_self_tests_the_image_first`, `ai_build_and_qualify_take_an_image_digest_and_refuse_another_image`, `ai_build_compiles_in_the_sandbox_and_never_overwrites`, `ai_qualify_verifies_the_compile_sandbox_first`). Not run: Playwright, fuzz targets, workflows.

**Existing tests changed.** `term_paths.rs`'s `topics` helper now waits until the follow-up of the set's creation (a gate change) is carried out. Two tests (`attack_a_revocation_is_made_whatever_the_job_queue_says`, `a_permission_change_hides_a_stale_address_at_once_and_queues_its_regeneration`) assumed it would be carried out before they gave the set a `{parents}` pattern; carried out later, it queues the set's follow job early (filling the quota of 1, or taking the unique key the test expects a later change to use). R2's kept wake made the runner's first carry-out start at once, which made that late order more frequent. The test helper's wait matches the tests' premise and weakens no assertion. `attack_every_address_the_cap_pushes_out_is_audited` gains the R3 actor assertions and an account's rename.
