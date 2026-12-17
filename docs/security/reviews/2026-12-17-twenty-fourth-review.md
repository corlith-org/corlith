# Twenty-fourth security review — 2026-12-17

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Every statement below comes from reading `foundation` at `0ac995b` with `git show`, `git diff bd3c67c 0ac995b`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the twenty-third review's P1–P13 (merge `0ac995b`: `96ae288`, `7c31f99`). The status table, ROADMAP lines, code comments and commit messages were read as claims to test, not as evidence. Line numbers are at `0ac995b`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, concurrency or backend behaviour that I did not observe.

---

## Summary

The pass closes the answer-level issues it set out to close. I found no High or Medium issue.

- **P1.** A caller refused by `authorize_versions` causes no read of the slot, no decision on a translation and no hook call about one. The per-slot decision still follows on every write: `change` checks `allows(Update)` on the stored translation, and `delete` checks `allows(Delete)`. A right judged on the original therefore never replaces the right on an existing translation.
- **P2.** Every HTTP 404 now has one body.
- **P3.** Evictions are recorded in the gate's transaction, and the redo re-validates everything under the lock.
- **P4.** The "already in line" decision and the item read are now made under the lock.
- **P8.** `held` reads as unknown and fails closed.
- **P9.** The statement counter is not compiled into shipped binaries.

The main new issue is a design choice in P6. A gate change now fails if the paths follow job cannot be queued within 10 s, and gate changes include **revocations**. Failing closed on what follows a change makes the revocation itself fail. That is the wrong direction for a security control (Q1). P5 swaps a sound revision check for a list of inputs, and that list misses field-access and hook inputs (Q4). The other findings are Low or Info.

**Counts:** 0 High, 0 Medium, 1 Low-Medium (Q1), 2 Low (Q2, Q4), 7 Info (Q3, Q5–Q10).

---

## Findings

### Q1 (Low-Medium; coupling confirmed by reading, triggers suspected). A revocation fails when the address follow-up cannot be queued

**What.**

- `GovernanceLock::release` runs every `Changed` callback inside the change's transaction, bounded by `CHANGE_HOOK_LIMIT` = 10 s. Any error or timeout fails the whole change (`governance/mod.rs:1452-1468`).
- The paths callback, `after_gate_change` (`paths/generated.rs:773`), runs for every action in `VISIBILITY_CHANGES`. That includes `role.*`, `plugin.*`/`plugins.*`, `subtype.*` and `language.*`, so it covers a role's permission removal, a plugin revocation, a subtype deletion's `revoke_retired`, and the boot-time `revoke_forbidden_grants` (`app.rs:1216`).
- On a site with any `{parents}` pattern, the callback calls `Jobs::enqueue_in`. That call can fail for reasons unrelated to the revocation:
  - the paths producer has 100,000 unfinished jobs (`Quota::MODULE`, `corlith-jobs/src/job.rs:385`; `check_pending`, `queue.rs:665`);
  - the producer row (`job_producers`, row-locked `FOR UPDATE` by every paths enqueue) or the unique key is held by another transaction for more than 10 s;
  - there is no producer (`generated.rs:814`);
  - a storage error occurs.

**Why it matters.** The follow job is not a security control. An address naming a now-hidden title already answers like an unknown path at answer time (`paths/sources.rs` `decide`). Its regeneration is cosmetic. Making it a precondition of the change inverts priorities:

- an administrator's emergency revocation of a role permission or a plugin fails, and the grant stays;
- at boot, `revoke_forbidden_grants` failing stops the start (that part does fail closed).

Before this pass, a failed follow was logged and the revocation stood.

**Attack scenario (suspected; needs load or a degraded jobs table).** An operator revokes `content.view_unpublished` from a role after a leak while job workers are down or backlogged (P8 notes deployments without workers). The paths producer is at quota, or its row is locked by a long transaction. The revocation answers with an error, and the role keeps the permission until the queue recovers.

**Fix at the invariant.** What follows a change must never decide whether an authority change is made.

- Make the in-transaction follow-up infallible apart from database errors that would fail the change anyway. For example, insert or update one row per term set in a paths-owned "follow pending" table, with no quota, no shared producer row and no unique-key wait. A worker or the next start turns that row into jobs.
- Alternatively, catch the callback's error for revocation-class actions, log it and set a durable "regenerate" flag.
- Keep the 10 s bound only for work that may legitimately abort.
- Add a test: with the paths producer at quota, removing a permission from a role still commits.

### Q2 (Low; confirmed by reading). Every eviction is a full authority change: gate serialisation, site-wide cache flush and a decision-epoch bump

**What.**

- `PathsService::write` (`paths/mod.rs:947-985`) takes `governance.lock()` for every write that evicts.
- `release()` always invalidates the authority cache tag in the transaction and after the commit (`governance/mod.rs:1471-1494`), and always bumps the decision epoch (`:1485`). This happens whatever the change recorded.

Any editor who renames an item more than `redirects_per_item` times therefore causes, on every further save, all of the following on every instance:

- a site-wide invalidation of authority-dependent cache entries;
- a new decision epoch;
- a wait on the global gate.

A follow job over a set whose descendants are past the cap does this once per evicting descendant, up to 5000 times per job, as well as its own `paths.alias.follow` record. Record-only gate uses, such as stage-move and schedule audit records, already had the same cost, so the class is not new. P3 adds a trigger that a content editor can repeat at will, and a bulk one.

**Fix.** Give record-only gate uses a release that skips the authority invalidation and the epoch bump when no authority table changed. Alternatively, batch a follow job's evictions into one gated transaction.

**Latent hazard (Info).** `write` takes the gate from inside entity after-save handlers. Its `local` guard is a tokio `Mutex`, which is not reentrant. Any future path that saves a routed item while holding the gate, such as content import under `config.import` or a module install under the gate, would deadlock itself on the first evicting save. I found no such caller today. Assert it with a debug-time check, for example a task-local "gate held" marker that makes `write` fail fast.

### Q3 (Info; confirmed by reading). P2 residuals and behaviour changes

1. **Kernel messages still differ for a missing id.** `load_shown` (`language/translation.rs:528`) and `save_moving` (`:955`) still call `ctx.entities.get_raw(id)?`. A missing id therefore gives `not found: entity <id>`, while a hidden item gives `unseen()`. Only `HttpError::public_message` makes the two alike. Every current caller goes through HTTP. A future CLI or plugin-host door would see the difference: the broker's `from_host_error` uses `Error::public_message`. Use `EntityAccess::viewable` there, or map `NotFound` to `unseen()` the way `stored()` does.
2. **The work done still differs.** A missing id costs one `get_raw`. A hidden one costs `get_raw` plus one or two full view decisions with hook dispatch. A refused non-View operation now runs a second `allows(View)` (`access.rs:1347-1352`). This is a timing difference, inherent to deciding on a stored row. It is not a message difference.
3. **Behaviour changes, none weaker.**
   - An anonymous visitor's write to a hidden item is now 404, not a sign-in redirect. A legitimate user with a deep link loses the sign-in prompt.
   - `terms::save_tree` now answers 404 for a hidden term id instead of a `tree` validation error.
   - An access hook that errors during the added view check now gives 500 instead of 403.
   - A 403 now proves only that the caller can view the item, which it already knew. **No new oracle.**
   - Entity access refusals were never audited or logged, so nothing is lost there. Operators do lose the type and id in 4xx messages, which are not logged either way.

### Q4 (Low; confirmed by reading, race suspected). P5's `Named` misses inputs of the decision an address depends on

`Read::named` (`paths/mod.rs:1362-1460`) validates every version other than the address's own by title, status, language and `parent` only. `term_parents` uses more than that to decide whether an ancestor's title may be named:

- `parent_shown(at)`, that is `display.visible_fields` with `view_fields` hooks, which may read any field (`paths/sources.rs:109-120`);
- `allows(View, parent)`, including access hooks and `restrict_query` handlers that may read any field.

A concurrent save of an ancestor that changes only such a field (for example an embargo flag that an access rule reads) no longer invalidates a descendant's write. The L4 trigger compares the same four values (`named_state`, `generated.rs:536`), so it queues no follow job either. Before P5, the revision comparison caught the concurrent case. The answer-time `decide` still hides the address, so it fails closed. What remains is the stored title, the `taken` / `-2` oracle (the N3 class) and a stale alias.

**Fix.** Validate the *decisions*, not their inputs. Record in `Read` the outcome of each `allows(View)` and `parent_shown` made for a named version, and recompute those under the lock. Alternatively, keep the revision comparison and, when retries run out, re-queue through `enqueue_follow` (P5's other proposed fix).

### Q5 (Info; confirmed by reading). P12's word heuristic

`manual_sources` (`generated.rs:419-447`) keeps every source whenever the new path shares any word with the *old* path (`:435`).

- **Kept forever.** `/news/falcon` → `/news/eagle` keeps Falcon as a source through any number of edits that keep "news". The alias then 404s whenever Falcon is hidden. That is availability, and it fails closed.
- **Dropped although still named.** These cases drop a source:
  - joined words (`/falcon/specs` → `/falconspecs`);
  - abbreviations or numerals;
  - a change of the transliteration setting since the path was cleaned (`fálcon` against `falcon`).

Paths are lower-cased and use `-` (`corlith-paths/src/slug.rs:175`), so case is not an attack. The author typed the text, so this is not a disclosure by the system. Document it in the alias editor's help. If tighter behaviour is wanted, keep a source whose title slug is a *substring* of the new path's joined text.

### Q6 (Info; CAS confirmed by reading, test cannot tell). P11

By reading, the compare-and-swap (`corlith-jobs/src/schedule.rs:399-417`, `UPDATE … WHERE next_at = <read>` in a write transaction) is correct on every backend:

- **SQLite:** `BEGIN IMMEDIATE` serialises the updates, and the second one sees the advanced `next_at` and changes 0 rows.
- **PostgreSQL:** `READ COMMITTED` re-evaluates the `WHERE` after the row-lock wait.
- **InnoDB:** `UPDATE` reads the latest committed row.

The test cannot show any of this:

- `schedule.fired` is notified after the commit, so a double fire appears only if both instances read the same `next_at` before either commits. That window is a few statements wide, which is consistent with "CAS removed, three green runs".
- The tick-keyed unique enqueue then hides any double fire from the job rows.

Add a deterministic test: run the advance statement twice for the same read `next_at` in two transactions on each backend, and assert that the second changes 0 rows. Or inject a barrier between the read and the update.

### Q7 (Info; confirmed by reading). The P7 prune frees paths with only a count recorded

`prune_redirects` (`paths/changes.rs:272-296`) records `{ unused_days, deleted: <count> }`. P3 made every eviction list the paths it frees, because a freed path can be taken by another item (L3). A prune frees possibly many such paths, including stale ones whose text names a now-hidden title, and records none of them. List the pruned sources (bounded, like `MAX_AUDITED_EVICTIONS`).

### Q8 (Info; confirmed by reading). P1 residual for callers who pass the item-level decision

The P1 fix covers callers who are refused. Callers who may delete or change versions in the language, but who may not view a hidden translation, still get a full view decision on it:

- hooks are dispatched with the hidden translation;
- more statements run than for an empty slot.

This happens for `DELETE`, whose answer is 404 for both, and for `PUT`, whose answer is "taken" by owner decision. `GET` does the same for every viewer of the item, which is inherent. The status table states this for `GET` but not for `DELETE`. The add's hooks are dispatched three to four times per API add: `authorize_versions` in `put`, then `authorize_translation` in `add`, in `translation::add` and in `create_translation`. The ROADMAP says up to three.

### Q9 (Info; confirmed by reading). Test strength

- `the_batched_translation_decision_is_the_per_item_one` is genuinely broad. It covers four principals, staged and unstaged items, a disabled language, a field hidden by field access, an access hook and a `restrict_query` handler. It still misses the two divergences the twenty-third review named:
  - no principal holds an owner-dependent grant (`view_own_unpublished`) over items owned by different users;
  - the `restrict_query` handler ignores its payload, so a handler that treats a single-id query differently from a multi-id one is not exercised.
- `attack_an_alias_already_in_line_is_decided_under_the_lock` discriminates only on PostgreSQL, as the table says. On SQLite it passes before and after the fix.
- `attack_every_address_the_cap_pushes_out_is_audited` asserts that *some* record lists the path. It does not show that the eviction and its record are atomic. The code makes them atomic (both are in the gate's transaction).
- `attack_a_refused_write_looks_at_no_hidden_translation` fails for the reason its name gives: the hook counter and the statement count. It covers non-adders and non-deleters only.
- `attack_the_kernels_add_tells_nothing_before_it_decides`: the first half is sound. The race half never reaches the unique index, which is honestly recorded.
- `every_admin_page_is_gated` was adjusted by giving the staff role `content.view_unpublished`. This is justified. The hidden-item 404 case is now covered by the extended admin `attack_the_add_form_…` test, not by this one.

### Q10 (Info; confirmed by reading). Status-table and ROADMAP wording

- **P2 row.** It says `load_shown` and `save_moving` use `unseen`. They do only for the hidden and translation-id cases; a missing id keeps `get_raw`'s message (Q3.1).
- **P6 row.** "a crash after the commit loses nothing" is accurate. "failing … fails the change (fail closed)" omits that the changes include revocations (Q1). There is no ROADMAP line for Q1.
- **P5 row.** It presents the four compared values as complete. They are not (Q4).
- **Everything else** matches the code, including the honest "not caught" and "not covered" notes for P10 and P11.

---

## What was checked and holds

| Area | Verdict | Evidence (`0ac995b`) |
|---|---|---|
| P1 ordering | **Holds** | `put` (`api/translations.rs:253-279`): `item`, `may_write`, `path_language`, then `authorize_versions(Update)` before `body::decode` and `visible_translation`. `delete` (`:524-550`): `authorize_versions(Delete)` before `visible_translation`. A refused caller runs no statement on the slot. |
| P1: a write cannot pass on the original's right alone | **Holds** | `change` re-checks `allows(View)` and `allows(Update)` on the stored translation (`:436-454`). `delete` re-checks `allows(Delete)` (`:543-550`). `allows_version` decides on the translation with the original's owner and the original's `update` hooks (`access.rs:1128-1150`), the same owner that `authorize_versions` uses, so the two decisions cannot disagree in the permissive direction. |
| P2 HTTP bodies | **Holds** | `HttpError::public_message` maps every `NotFound` to `page not found` (`corlith-http/src/error.rs:59-65`). The Inertia middleware and the JSON response both use the `ErrorReport` built from it. The API's `ApiError::not_found` was already uniform. |
| P2 `authorize` | **Holds, not weaker** | `access.rs:1338-1378`. Refusals on a hidden entity were 403 before (which proved it existed) and are 404 now. The only AccessDenied-dependent caller I found, `admin/terms.rs:163`, falls through to 404. `media.rs:162` treats both alike. The API's `changeable` already decided view first. |
| P3 coverage | **Holds** | Every alias writer goes through `PathsService::write`, or through `set_alias` / `delete_alias` under the gate with `evicted` in the record. `cap_automatic` is reached only through `insert_automatic_redirect`. The redo re-validates `Read` under the lock in the gate's savepoint and records exactly what it evicted. |
| P3/P4 lock order | **No inversion found by reading** | Non-gated: path lock, then the cache sequence. Gated: gate, then path lock, then cache. Role change: gate, then `job_producers` (paths), then cache, then epoch. `write` releases the path lock before waiting for the gate (`paths/mod.rs:948-953`). No transaction takes the gate after the path lock or a producer row. Cross-instance MySQL/MariaDB gap-lock behaviour **cannot be told without running**. |
| P4 | **Holds** | The early return has been removed. `assign_alias` compares under the lock, and an unchanged result is rolled back. `holds_back` calls `read.named(&original)` (`paths/mod.rs:1351`). The re-read sees the latest committed row on all four backends, as before. |
| P8 `held` | **Holds** | `"held"` parses to `UNKNOWN_SOURCE` (`corlith-paths/src/store.rs:121-127`), so it fails closed. `unknown_sources` lists only `unknown`. `hold_unknown` updates only `sources = 'unknown'`, so it cannot overwrite a fresh write. |
| P9 | **Holds** | Root `resolver = "3"`. `statement-count` is enabled only in `corlith-kernel`'s `[dev-dependencies]`. The shipped binary (`Dockerfile:54`, xtask `RELEASE_BUILD`: `build --release --package corlith-cli --bin corlith`) does not build dev-dependencies, so the feature is off. `--all-features` appears only in clippy, test and coverage. |
| P10 ordering | **Holds** | `translation::add` maps a missing original to `unseen` and authorises before the original-language check (`language/translation.rs:867-884`). |
| Rules | **Clean** | No `unsafe`, `unwrap`, `expect`, `panic!`, `todo!`, `dbg!`, `TODO` or `FIXME` added outside tests. No Drupal terms added to code or docs. No AI attribution or session trailer in `bd3c67c..0ac995b`. All commits carry DCO sign-off. |

---

## Verdicts

| ID | Verdict | Notes |
|---|---|---|
| P1 | **Fixed at the invariant** for refused callers | Callers who pass still cause a view decision on a hidden slot (Q8, Info). |
| P2 | **Fixed** for every HTTP door; **partly** in the kernel | Q3.1 (messages behind non-HTTP doors), Q3.2 (timing). |
| P3 | **Fixed at the invariant** by reading | Cost amplification (Q2). Prune records no paths (Q7). |
| P4 | **Fixed** by reading | The test discriminates on PostgreSQL only. |
| P5 | **Partly** | The idle-save case is fixed. The comparison misses field-access and hook inputs (Q4). |
| P6 | **Partly** | Durability is fixed. Fail-closed blocks revocations (Q1). The startup catch-up is in memory and untested. No classification test. |
| P7 | **Documented; owner decision** | The prune audit lacks paths (Q7). |
| P8 | **Fixed** by reading | |
| P9 | **Fixed** by reading | |
| P10 | **Partly** | Ordering fixed. The unique-index mapping is untested (**cannot tell without running**). |
| P11 | **Cannot tell without running** | The CAS is correct by reading. The test does not catch its removal (Q6). |
| P12 | **Fixed, failing closed**; heuristic | Q5. |
| P13 | **Corrected**, with small new overstatements | Q10. |

## Missing tests

1. Q1: with the paths producer at quota, or its row locked by another transaction, a role permission removal and a plugin revocation still commit. Also the reverse: what is recorded so that the regeneration happens later.
2. P6: classify every gate audit action against `VISIBILITY_CHANGES`, and test the startup catch-up (already open items).
3. Q4: an ancestor saved concurrently, changing only a field an access or `view_fields` hook reads. The descendant's write is invalidated, or its follow job is queued.
4. Q6: a deterministic CAS test per backend.
5. Q9: in the differential test, a `view_own_unpublished` principal over items with mixed owners, and a `restrict_query` handler that varies by query shape.
6. Q8: a deleter in the language who cannot view a hidden translation. Hook calls and statements against a missing one, if the owner wants that closed.
7. Q3.1: a kernel-level assertion that `load_shown`, `save_moving` and `overview` return the identical `Error` for a missing id and for a hidden one.
8. Still open: P10's unique-index race, missing test 4 of the twenty-third review, two instances on MySQL/MariaDB, N8, and N11's failed enqueue.

## Go / no-go for a public pre-release push

**Go, with conditions. Nothing was executed for this review: no build, test, migration or mutation run.** I found no High or Medium issue. The conditions:

- Decide Q1 before recommending Corlith for sites that rely on fast revocation. Either make the gate's follow-up unable to fail a revocation, or record it as an owner decision in the ROADMAP with the failure modes listed.
- Add ROADMAP open items for Q1, Q2 (including the reentrancy hazard), Q4 and Q7. Correct the P2, P5 and P6 wording (Q10).
- Keep the earlier condition: do not run `{parents}` patterns without job workers. After this pass that matters more, because a backlogged paths queue can now refuse gate changes (Q1).

---

## Status of the findings (fix pass, 2026-12-17)

Written by the fix pass, **awaiting independent verification** (`docs/AGENTS.md` rule 11): nothing here is "fixed" until a reviewer who did not write it confirms it. "Seen failing" means the exploit test was run against `78cc7a6` (the code before this pass, in a separate worktree, with only the new tests copied in) and failed. "Mutation" means the guard was removed again, the test failed, and the guard was restored (`git diff` compared with a copy taken before: identical). Mutations were run in batches of independent guards, each test read against its own guard's removal. Backend: PostgreSQL unless stated.

| ID | Status | What changed | Tests (seen failing first / mutation) |
|---|---|---|---|
| Q1 | Fix written | The gate's callback no longer queues jobs. A change that may change what visitors see records one `follow` row in the paths module's new table `path_follow_ups` (migration `0006_follow_ups`) in its own transaction: a plain insert with a fresh key, no quota, no shared row, no unique key, so a full, locked or failing job queue can neither refuse nor delay it. The follow jobs are queued after the commit, from that row, by the process's runner (woken by the record; it waits until the gate is free, then retries a few times with a growing pause), at every start, and every minute by the scheduled job `paths.follow_ups`; the row is removed in the transaction that queues them. The callback is registered when the gate is made, before its first use, so the permissions synchronised while the application is built are recorded too: the in-memory catch-up (`Governance::take_unfollowed`, `paths::follow_unfollowed`) is gone. The callback contract (`governance::Changed`) now says a callback only records. Other paths to the sink: role grants, plugin key revocation, the start's `revoke_forbidden_grants`, subtype retirement and imports all go through the same `release`, which runs only this callback. | `attack_a_revocation_is_made_whatever_the_job_queue_says` (paths producer at its quota: a role's permission removal and a publisher key revocation commit; on PostgreSQL, MySQL and MariaDB also a revocation while another transaction locks every `job_producers` row, within 5 s; the follow-up is recorded, and a later start with room in the queue carries it out and the address is regenerated): seen failing on PostgreSQL and SQLite (the removal refused: "module:paths has 1 unfinished jobs; its quota is 1"). Mutation: the `follow` insert removed → fails ("recorded no follow-up"). |
| Q2 | Fix written | `PathsService::write` never takes the gate. A write that pushes old addresses out records an `evict` row in `path_follow_ups` in its own transaction (atomic with the eviction); the audit record `paths.alias.evict` (with `at`, when it happened) is written from it after the commit under `Governance::lock_for_records` — a `RecordLock` whose release skips the authority cache invalidation, the decision epoch and the plugin decision hook — and the row is removed in the same transaction, so each eviction is audited once across instances. The follow job's own `paths.alias.follow` record uses the same lock. On PostgreSQL, MySQL and MariaDB a save made by a task holding the gate no longer waits for itself (no gate in the path write at all); on SQLite it still does, at the entity layer (one writer). *Corrected by the twenty-fifth review (R4, R9):* the `RecordLock` also offered a raw database handle in the gate's transaction (`db()`), so "only `record`" and "no authority change" held by convention; the next pass narrowed it. | `an_eviction_waits_for_no_gate_and_is_still_audited` (an evicting save in the task that holds the gate completes within 10 s; the record lands afterwards): seen failing on PostgreSQL (the save timed out waiting for the gate). On SQLite the test cannot discriminate (one writer at a time: the gate's open transaction holds back every write there), so it saves after the release and checks only the record. Mutation: the `evict` record removed → fails ("never audited"). |
| Q3 | Fix written | `load_shown` and `save_moving` map a missing id to `access::unseen()`, as a hidden item gets (`stored_or_unseen`). The overview already did. The work done still differs (one read against a view decision with hooks): open item. | `a_missing_id_and_a_hidden_one_are_one_error_in_the_kernel` (`load_shown`, `overview`, `save_moving`, as a reader who may not view the draft): seen failing (`load_shown`). Mutation: `load_shown`'s mapping removed → fails. `save_moving`'s mapping was not mutated separately. |
| Q4 | Fix written | `paths::Named` — what a version other than the address's own is compared by under the path write lock — is now every column of its row but revision and dates (type, subtype, title, publication, owner, language, all fields, original, stage, pending revision), and the follow job's trigger compares the same. A save changing a field an access hook, `restrict_query` handler or field access reads now invalidates the write and queues the follow job; an idle save changes nothing (P5's test still passes). Fail closed: a row that cannot be read back as an entity compares unequal. | `attack_an_ancestor_hidden_by_any_field_is_not_named` (an access hook hiding terms at position 99; the parent saved with only that field changed: the child's address drops its title; a follow job held after computing the child, the parent hidden meanwhile: no address naming it is written): seen failing (address kept). Mutations, separately: the trigger back to the four values → fails; `Read`'s comparison back to the four values → fails. |
| Q5 | Fix written (heuristic, failing closed) | A source is dropped only when none of these is found as a *substring* of the new path's letters and digits (the path as typed and transliterated): a word of the source's title or its initials, or a word or the initials of a segment of the address replaced — each cleaned with and without transliteration. Joined words, initials and a transliteration change keep the source; numerals and other abbreviations are not detected (open item). | `attack_a_manual_alias_keeps_a_source_named_in_another_form`: seen failing (joined words dropped). Mutation: substring matching replaced by exact matching → fails (and so do P12's and N2's tests). Removing either transliteration layer alone, or both, did **not** fail the test: the address replaced was cleaned under the setting current at the time of the test's change, so its own words match (the transliteration handling is not shown necessary by this test). |
| Q6 | Test written | `tick` split into `read_tick` and `fire` (no behaviour change); `Jobs::fire_tick_read_twice` (feature `testing`) has two instances read one due tick before either fires it. | `of_two_instances_that_read_one_tick_exactly_one_fires_it`: passes on all four backends. Mutation: the `next_at` compare-and-swap removed → fails on SQLite, PostgreSQL, MySQL and MariaDB ("tick 1 fired by both"). |
| Q7 | Fix written | `store::prune_automatic` reads and deletes in batches and returns `Pruned { deleted, sources }`; `redirect.prune` records the first 200 freed paths (`pruned`) beside the count. | `redirects_that_answer_nobody_are_pruned`, extended: seen failing. Mutation: `pruned` left out of the record → fails. |
| Q8 | Fix written (partly) | `EntityAccess::deciding_once` scopes a request: an item's own decision (by revision and owner — *corrected by the twenty-fifth review (R1):* this key relied on revision identity, so a modified in-memory copy with the same id and revision, such as `may_view_unpublished`'s, would have been answered from the stored row's decision; no such call was reachable in the three scopes; the next pass keys on everything the decision reads), the consent of its `update` hooks to a change of its versions, and the consent of the hooks for a new version in a language are each made once. The web API's translation `PUT` and `DELETE` and the kernel's `translation::add` run in it. A per-slot decision on the stored translation is still made on every write (P1's invariant). Remaining: a caller who may write in a language still causes a view decision on a hidden translation (timing only; open item). | `an_api_add_asks_each_hook_once`: seen failing (`{"create": 3, "update": 5, "view": 7}`). Mutation: `deciding_once` not scoping → fails. |
| Q9 | Fix written | The single-item restricted-query decision asks exactly the batched query (`restricted_visible` calls `restricted_visible_ids`: same rows, limit and context), so no handler can tell them apart. The differential test gains an owner-dependent grant (`edit_own`, which lets an owner view her own unpublished items — there is no `view_own_unpublished` permission) over items of two owners, and a `restrict_query` handler that hides a translation only from a query with a limit of one. | `the_batched_translation_decision_is_the_per_item_one`, extended: seen failing on SQLite and PostgreSQL (the batch showed anonymous a translation the per-item decision hid). Mutation: the single query's limit of one restored → fails. The P4a test still discriminates on PostgreSQL only: on SQLite the held write transaction blocks the save itself, so the early-return path cannot be reached there (recorded, not changed). |
| Q10 | Corrected | The twenty-third review's P2, P5 and P6 rows annotated; ROADMAP open items updated (P6 rest, P10 rest, L1 rest) and added (this review and its rests). | — |

**Second commit of the pass.** The full SQLite run found three failures caused by this pass, now fixed: the step-up coverage table did not list `RecordLock::record` (now exempt, as an audit record), and the follow-up runner kept a dropped application alive — it was woken by what the build recorded and held the application while it waited and retried. The start now carries out what the build and its own revocations recorded, drops the wake left from then, and only then starts the runner, which holds the application only while it works. *Corrected by the twenty-fifth review (R2): that wake could be for a follow-up recorded after the start's carry-out read the table; the next pass keeps it.* `a_dropped_app_releases_its_hook_bus_and_kernel_handlers_fail_closed` enables a plugin (a gate change) just before the drop, so it now waits up to 5 s for the release.

**Runs.** SQLite, crates db, paths, http, entity, jobs, kernel, admin, api and cli in one `cargo test --no-fail-fast` at the second commit: 1450 passed, 19 failed, 4 ignored. All 19 failures are environmental and unrelated to this pass: 18 need the Docker daemon (assistant build checks, `corlith ai build` and `qualify`: "failed to connect to the docker API"), one needs the S3 object store at 127.0.0.1:39009 (`the_object_store_backend_holds_files_too`). **Not run:** the full suites on PostgreSQL, MySQL and MariaDB — the database containers stopped during the session (connections refused on 54329, 33069 and 33079). Before that, at the first commit: admin `term_paths` passed on all four backends (SQLite four times in a row), kernel `api_languages` on SQLite and PostgreSQL, jobs `schedules` on all four; the runner change of the second commit was run on SQLite only.

**Existing tests changed.** `attack_every_address_the_cap_pushes_out_is_audited` and `a_permission_change_hides_a_stale_address_at_once_and_queues_its_regeneration` now wait (up to 20 s) for the eviction record and the follow job, which are written just after the commit. `the_follow_job_runs_only_when_needed_and_redirects_are_capped` and `attack_a_visitor_queues_no_work` wait for the setup's follow-ups before counting jobs (a late follow-up queues a set job against the patterns current when it is carried out). the decision cache's configuration-writer list no longer has `paths/generated.rs`, which no longer reads configuration through a gate handle. The paths store test reads `Pruned`; the paths schema test counts 13 statements.

**Missing tests of the review.** 1 (Q1, both directions): written. 3 (Q4): written. 4 (Q6): written. 5 (Q9): written. 6 (Q8): written for the add's hook count; the deleter case is recorded (timing). 7 (Q3.1): written. Not written: 2 (the gate-action classification table), and from 8 — P10's unique-index race, the twenty-third review's missing test 4, two instances on MySQL/MariaDB, N8 and N11's failed enqueue. They stay in the ROADMAP's open items.
