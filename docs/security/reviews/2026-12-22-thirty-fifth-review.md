# Thirty-fifth security review — 2026-12-22

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `b447283` with `git diff 0cc7afc b447283`, `git show`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the thirty-fourth review:

- `d037e6f` "Hold every stored object while it is written and close the thirty-fourth review's findings" (code, tests, frontend, `ARCHITECTURE.md`, `PAGES.md`, `ROADMAP.md`, the self-hosting guide).
- `b8dd4d6`: the status table appended to the thirty-fourth review and the corrections to the thirty-third.
- `b447283`: the merge.

The status table, the ROADMAP lines, `ARCHITECTURE.md`, code comments and commit messages were treated as claims from an interested party, not as evidence. Line numbers are at `b447283`. Paths are relative to `crates/` unless they start with `docs/` or `frontend/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, configuration, deployment or library behaviour that I did not observe.

---

## Summary

- **The hold protocol closes AA1, AA2 (both parts) and AA3 as reported.** A deletion or erasure during an upload or a render now leaves the object pending until the writer finishes. The writer then removes it, and `erased` is reported only after that.
- **No interleaving I found removes the bytes of a live original.**
  - The removal job deletes only after `claim_removal` has locked the record and found no `files` row naming the object (`media/src/files.rs:1532`–`:1590`).
  - An original's key comes from a fresh id, and its hold is written in the transaction that inserts its row. So no due record for that key can exist while the row is being created.
  - Exception: a rollback to `7b631ef` with a hold left behind (AB8).
- **A live, recorded rendition can still lose its bytes** (AB1, Low). `Hold::take_in` overwrites any hold, including a removal's claim that is in progress. This is the AA7 residual. It is not limited to "another instance", as ROADMAP says, and it contradicts ROADMAP's "no stored object is removed while its writer's lease runs". It heals itself on the next request.
- **The same overwrite makes concurrent renders of one rendition on two instances both fail** (AB1).
- **Bytes can still outlive "erased"** (AB3, Low). A writer that stalls past its lease, lands its bytes after `erased`, and then stops leaves bytes that no row and no record names. The record says "removed when its writer resumes", but nothing does it if the writer never resumes.
- **An abandoned upload deletes its row whatever names it** (AB2, Low). The row is visible in the library and returned as a duplicate while its bytes are in flight. So a save can reference it, and the abandonment then removes a referenced file without an audit record. This is pre-existing for a failed `put`. It is new for a hold lost after the lease.
- **`lock_named_in` now locks every named row** (AB4, Low). A value naming tens of thousands of existing ids locks them all on every save. The two lock phases of `record_in` are each sorted separately, so their order is not global.
- **`~undecided` lets a cooperating privileged save pin someone else's citation** (AB5, Low). The upgrade change it brings needs the owner's agreement under rule 11 (AB6, Info).
- **The retries are safe by reading.** `ConfigStore::set` and `KvNamespace::set` only write their own rows and record what they name, in one transaction. `Db::retry_transient` is disabled on scoped handles (`db/src/db.rs:372`), so the call inside the governance lock (`mark_recorded_for_this_code`) is not retried.
- **AA6, AA9, AA10 and AA11 hold by reading.** Residues are in AB9 and AB10.

**Counts:** 0 High, 0 Medium, 5 Low (AB1–AB5), 6 Info (AB6–AB11).

---

## The protocol as read

States of one `file_removals` row `(backend, storage_key)`:

| State | Columns | Entered by |
|---|---|---|
| None | no row | `confirm_write` (deletes it), `claim_removal` (Kept: drops it), `settle`/`clear_erased` (once removed) |
| Held by writer W | `holder = W`, `held_until = lease`, cause `collect`, `next_attempt_at = lease` | `FileStore::insert` (original), `hold_write` (rendition); `held` renews `held_until` |
| Held by W, deletion asked | as above, cause `delete`/`purge`, `next_attempt_at = now` | `request_removal_in` (the hold is never replaced) |
| Due | `holder` null or `held_until <= now`, `next_attempt_at <= now`, `removed_at` null | `give_up_write` (holder cleared, due now), an expired lease, a deletion of an unheld object |
| Claimed by R | `holder = R`, `held_until = now` (no lease, deliberately) | `claim_removal` |
| Removed | `removed_at` set | the remover, only while `holder = R` |

The pairs checked:

| Pair | Outcome by reading |
|---|---|
| Uploader vs. delete or purge | The deletion's record keeps W's hold, and `remove_objects_of` finds it not due. W then gets `FileGone`, `give_up_write` makes the record due with the deletion's cause kept, and removes it. `erased` follows only then. Correct |
| Uploader vs. remover | Not due while the lease runs. After it expires, the row names the object, so Kept drops the hold. W then gets `HoldLost` and abandons the upload (AB2) |
| Renderer vs. purge | As for the uploader. The derivative row is cascaded with the file, so the claim does not keep the object. Correct |
| Renderer vs. renderer, same rendition, two instances | The second `take_in` overwrites the first hold. The first gets `HoldLost`, and its `give_up_write` clears the second's hold and removes the object. The second then gets `HoldLost` too. Both fail and nothing is recorded. No loss, but an availability bug (AB1 b) |
| Remover vs. renderer | `claim_removal` and `confirm_write` both lock the record, so a confirm after a claim sees the remover's token and gives up. The reverse order leaves the claim finding nothing. But `hold_write` *after* a claim overwrites the claim, writes, and confirms, and the remover's delete then lands on recorded bytes (AB1 a) |
| Remover vs. remover | Both claim (no lease), both delete (idempotent), and the later token marks the object removed. Correct |
| Upload retry after a failure | A fresh id and key (`upload.rs:438`). A retry *while the first is in flight* is returned the in-flight row as a duplicate (`files.rs:1006`; AB2) |
| Slow writer vs. remover's claim | `confirm_write` locks the file row, then the record, and checks the token, while the claim changes the token under the same record lock. So a confirm never follows a claim. No "row with no bytes" from this pair |

---

## Findings

### AB1 (Low; confirmed by reading, timing suspected). A hold overwrites any other hold: a live rendition's bytes can be deleted, and concurrent renders fail

- **Code.**
  - `Hold::take_in` upserts with `holder` and `held_until` among the replaced columns, "whatever recorded it before" (`media/src/files.rs:504`–`:526`).
  - `give_up_write` upserts `holder = NULL` whoever holds the record (`files.rs:2283`–`:2299`).
  - `claim_removal` takes the record with `held_until = now`, with no lease (`files.rs:1574`–`:1587`).
  - The rendition single-flight is per process (`derivatives.rs:167`), and the removal job is not part of it.
- **(a) Live bytes removed.**
  1. The job claims K, a due record left by an earlier give-up or a failed render, and starts `storage.delete(K)`, for example a slow S3 call.
  2. A renderer, on this instance or another, calls `hold_write`, which overwrites the claim with its own token. It writes K and confirms: the token matches, the derivative row is inserted and the record is deleted.
  3. The job's delete then lands on K. Its release matches no row (`files.rs:1490`).

  The result is a recorded rendition with no bytes, deleted while its writer's lease ran. ROADMAP "Thirty-fourth review (rest)" (a) limits this to "another instance". ROADMAP "Thirty-third review (rest)" (a) says "no stored object is removed while its writer's lease runs". Both are inaccurate. It heals itself: `existing` checks the bytes on each request (`derivatives.rs:205`).
- **(b) Both renders fail.** Two instances render a new rendition at once (two visitors behind a load balancer). As in the table above, the second hold kills the first, and the first's give-up kills the second. Both return `Error::storage("the image derivative took too long to store; try again")` (`derivatives.rs:291`), which is also the wrong message. Anyone who can request a public rendition can make this happen on a multi-instance site.
- **Fix at the invariant.** A hold may be taken only from "no hold, or an expired one":
  - `take_in` for a rendition updates only where `holder IS NULL OR held_until <= now`, and otherwise waits or fails busy.
  - `give_up_write` clears `holder` only where it is null, its own, or expired.
  - The remover's claim gets a short real lease (longer than a bounded store-delete timeout), so that a writer cannot take the object over mid-delete.
- **Tests.** Claim, then hold and confirm, then the delete lands: the rendition keeps its bytes or is not recorded. Two concurrent `generate` calls on two `Derivatives` sharing one database: one succeeds.

### AB2 (Low; confirmed by reading). An abandoned upload deletes its row whatever names it, and the in-flight row is visible and returned as a duplicate

- **Code.**
  - `give_up_write(…, abandon = true)` calls `delete_where(…, Guard::None, RemovalCause::Delete)` (`files.rs:2277`–`:2280`). That is the purge guard: references are ignored.
  - The upload abandons on a failed `put` and on `HoldLost` (`upload.rs:470`–`:486`).
  - While the bytes are in flight, the temporary row is listed (`FileStore::list` has no status filter) and returned by `find_duplicate` (`files.rs:1006`; no status or hold check).
- **Scenario.**
  1. An editor uploads an image. Their client times out and retries. Or they pick the row from the library in another tab.
  2. The retry is answered with the in-flight row (`duplicate: true`), and the form is saved, so `claim_for_save` makes it permanent and referenced.
  3. The first upload's `put` fails, or its lease expires during a stall (Kept drops its hold, then `HoldLost`).
  4. `give_up_write` deletes the referenced row and its references. The item now names nothing, and no `media.delete` or `media.purge` audit record exists.
- **Scope.** The `put`-failure path is pre-existing (`a445e14` called `files.delete`, which is also unguarded). The `HoldLost` path is new: bytes that did land are thrown away, along with the row.
- **Fix at the invariant.**
  - An upload's row should not be usable until it is confirmed. Add a `storing` state, or treat a row whose original is held as not yet stored, in `list`, `find_duplicate` and `claim_for_save`.
  - Abandonment should then use a guard that refuses a row something names: delete only the bytes and leave the row to collection.
- **Test.** A duplicate upload during a held `put`, then a save naming the returned id, then a failed `put`. The item's file is not silently removed, or the duplicate is not returned while in flight.

### AB3 (Low; confirmed by reading, timing suspected). Bytes landing after `erased` are removed only if their writer is still alive

- **The record's guarantee.** ROADMAP (a) says "every object written is either named by a file's row or recorded for removal". The guide says a paused writer "removes its late copy itself when it resumes".
- **Scenario (writer stalled past the lease).**
  1. For an original, the claim finds the row and drops the hold (Kept, `files.rs:1563`–`:1573`).
  2. The file is erased. A new unheld record is written; the object is still missing, so it counts as removed. It is settled, and `erased` is recorded.
  3. The late `put` lands. If the process stops now (a crash, a deploy, or the OOM-killer, which is likely after a long stall), nothing names the bytes: no row, no record.
  4. On S3 this is a whole object, not parts. The sweep reaches only local `.tmp/*.part` files.
- **Fix at the invariant.** Leases cannot fence a store write, so do not let an erasure forget its objects while any writer may still be writing:
  - Keep removed records of a file that had a hold (or of every purge) for at least two leases.
  - Have the job delete their keys once more after that, before `clear_erased`.

  Alternatively, report `erased` only after the leases that existed at deletion time have run out.

### AB4 (Low; confirmed by reading). Every named row is locked on every save, in two separately ordered phases

- **Cost.** `lock_named_in` → `lock_files_in` takes `SELECT … FOR UPDATE` on every candidate id, in slices of 1 000 (`files.rs:806`–`:834`). This includes the over-cap saves that `MAX_PINNING_CANDIDATES` was meant to make harmless (33 003 ids in the Z4 test).
  - File ids are public in `/files/<id>` URLs. An editor can write a text naming every public file.
  - Each later save of that item then exclusively locks all of those rows for its transaction. That blocks their deletions, every `hold_write` and `confirm_write` (renders of those files), and other saves naming them.
  - On PostgreSQL, each row lock also writes the tuple, so every such save produces WAL.
  - Before this pass, only rows read as temporary were locked.
- **Order.** `record_in` locks the named files in id order (`add_in`), then the released files in id order (`release_in`, `files.rs:780`). Holder A naming f2 and releasing f1 deadlocks with holder B naming f1 and releasing f2.
  - Entity, configuration and key/value saves are retried.
  - Working-copy and redirect writes are not (`kernel/src/editorial/working.rs:342`, `kernel/src/paths/changes.rs:238`), and neither is the pre-collection batch. Those fail the user's write.
- **Fix.**
  - Lock only rows whose status this write may change: those read as temporary. Make the permanent-update `WHERE id IN (<locked>)`, so a row released between read and lock is simply not updated by this write, and the next save or the pass fixes it.
  - Lock the union of named and released ids once, in one id order, before either phase.
  - Record the unretried writers as an open item.

### AB5 (Low; confirmed by reading). `~undecided` lets a privileged writer decide a name someone else introduced

- **Code.**
  - An over-cap save records what it introduces as `~undecided`.
  - The next save readable in full decides it for its own writer (`files.rs:1819`–`:1826`). If that writer may attach the file, it becomes `~named`.
  - That is the Z1 attack (a privileged save turning someone else's citation into a pin), by cooperation.
- **Scenario.**
  1. A co-editor pads a shared item over 10 000 candidates and, in the same save, names another account's file. The name is recorded `~undecided`.
  2. A moderator removes the padding and saves. The moderator may attach the file, so it becomes `~named`.
  3. The file's owner can no longer delete it through the library while the co-editor's text names it.
- **Legacy names.** The same applies to names the pre-collection pass records (`files.rs:1873`–`:1878`): the first privileged save after an upgrade pins whatever older text cited.
- **Impact.** A pin grants no access (`kernel/src/media.rs:862`–`:866` compares field names, and `~undecided` is never one). The harm is only a refused deletion.
- **Fix.** Decide an undecided name for the writer who introduced it, not the next one:
  - Store the over-cap saver's id with the marker, or decide it as `~cited` unless the deciding writer is the file's owner.
  - For legacy names, keep the item-owner rule the pass used before.

### AB6 (Info; confirmed by reading). The upgrade behaviour change weakens a refusal and needs the owner's agreement

- Names first recorded by the pass are now `~undecided` and keep only. At `7b631ef`, a name whose item owner may attach the file was `~named` and refused the library deletion.
- On an upgraded site, until each item is saved again, a file's owner (for example a photographer account) can delete a file that another account's published page embeds. Before, they were refused. No new principal gains the power: the file's owner and administrators already held it.
- The author flags this. Rule 11 says a reported protection is not reclassified as intended without the owner, so it belongs under "Owner decisions", next to Z1's.

### AB7 (Info; confirmed by reading). Leases are measured on each instance's own clock

- `lease_end` and `removal_due` use `FileStore::now()`, the application clock (`files.rs:530`, `:446`, `:967`). The database's clock is not used.
- An instance whose clock runs more than 45 minutes ahead sees every hold as expired:
  - It drops every in-flight upload's hold (Kept), and those uploads fail with `HoldLost`, then are abandoned (AB2).
  - It deletes every in-flight rendition.
  - Nothing live is lost, but uploads and renders fail across the site.
- A renewal that fails is only logged (`files.rs:2183`).
- **Fix.** Compute `held_until` and compare it with the database's `CURRENT_TIMESTAMP`, or document the clock requirement in the self-hosting guide.

### AB8 (Info; confirmed by reading). A rollback to `7b631ef` with a hold left behind deletes a live original's bytes

- At `7b631ef`, `attempt_removal` checks ownership only for `render` records. It deletes a `collect` record's object unconditionally once `next_attempt_at` passes.
- This tree writes every hold as `collect`, with `next_attempt_at` set to the lease end.
- A hold is left behind when:
  - an upload is interrupted between its insert and its confirm (as a stop-first upgrade or rollback does);
  - `confirm_write` fails (`upload.rs:470` returns through `?`, skipping the give-up).
- After a rollback, the older job removes that original's bytes while its row stays. The row is temporary and its upload never reported success, so the impact is small.
- The same holds for an older instance running beside this one. The guide's upgrade notes do not mention removals or holds.
- **Fix.** Say in the guide: before a rollback, run until `file_removals` has no row with `holder` set. Or have `0003_holds`' down note say so.

### AB9 (Info; confirmed by reading). The sweep

- **What it deletes.** `LocalStorage::sweep_abandoned` deletes `<root>/.tmp/*.part` files whose mtime is older than `HOLD_LEASE` (`storage/local.rs:167`–`:191`). Nothing else is deleted. Objects and other names are skipped.
- **An in-flight write is safe, and the cases that are not lose no data.**
  - An in-flight local `put` streams from a local staged file and updates the mtime, so it is not swept.
  - A write that stops writing for an hour is swept, and its rename then fails. The upload fails; nothing is lost.
  - On a shared directory, the mtime is the file server's clock, compared with this instance's clock (as in AB7).
- **Errors.** `?` at `kernel/src/media.rs:1481` turns any sweep error into a job failure, after the removals but before the stuck-removal warning is refreshed. One unremovable file therefore keeps the job failing every run.
  - **Fix:** log and continue.
- **Object stores.** On S3 nothing is swept (by design, documented).

### AB10 (Info; confirmed by reading). The catalogue wait refuses any change to overrides while a load runs

- `update_overrides` validates the whole set against the core wording only, when it is not current (`kernel/src/language/interface.rs:712`).
- Any stored override of a package message is then "unknown", so every change is refused until the load finishes.
- This is fail-closed. It is only a nit.

### AB11 (Info; confirmed by reading). Rules

- No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` added.
- No `unwrap` or `expect` in added runtime code. The `expect`s are inside `#[cfg(test)]`.
- **Prohibited term.** "weight" appears in test probe names: `entity/tests/retry.rs:61`, `:112`, `:114` (`probe.weight{n}`). Rename them.
- **Build warning.** ROADMAP (d) admits a warning in builds without `testing`, including the release build: two unused imports in `entity/src/service.rs`. Rule 6's gate (clippy with every feature) cannot see it, but it is a known warning in a shipped build. Gate the imports with the same `#[cfg]`.
- The commits carry a DCO sign-off and no AI attribution.

---

## Tests that do not prove their claim

| Test or claim | Assessment |
|---|---|
| Lease renewal (`FileStore::held`) | **Untested.** Renewal ticks on tokio's real-time interval (`files.rs:2164`), while the tests move a simulated clock (`removals.rs:243`). No test ever renews. Deleting the renewal, or making it renew another row, would pass every test by reading. `aa2_a_live_hold_is_never_removed_under_its_writer` stays at 3 000 s, inside the first lease |
| Kept: "drops the record if a file's row names the object" (`files.rs:1559`–`:1573`) | **Untested in the direction that matters.** No test lets an upload's hold expire while its row exists and then runs the job. Removing the `files` check would delete an in-flight original's bytes (later given up by the writer). By reading, no test fails |
| AB1 (claim overwritten by a later hold; two renderers) | **No test.** ROADMAP (a) admits the first case, but only for "another instance" |
| AB3 (writer dies after a late landing) | No test; it cannot be tested without fencing |
| `aa1_an_upload_deleted_while_its_bytes_are_written_leaves_no_bytes` | The author says M1 or M2 alone still passes: the test shows the writer's re-check, not the deletion's respect for the hold. `aa1_an_erasure_during_an_upload…` covers M1 and M2 |
| `aa7_a_renderer_whose_hold_was_taken…` | The assertion is `recorded.is_none() \|\| stored`. It holds by construction if the renderer simply never records. It is adequate together with `rendered.is_err()` |
| media `deadlock.rs` `aa5_a_file_released_between…` | Discriminates on MySQL and MariaDB (deadlock) and on PostgreSQL (the `release_in` assertion), by the author's record. SQLite passes either way (admitted) |
| kernel `save_deadlock.rs` | Passes with the lock removed, because the retry rescues it (admitted). It proves the retry, not the lock |
| entity `retry.rs` | The key/value retry was never mutated on its own (admitted). The configuration and entity retries were removed together |
| media `storage.rs` `local_storage_sweeps…` | Against the store, not through the job (admitted). AB9's `?` is not covered |
| AA8 tests | They show an undecided name decided for the *owner's* later save. Nothing tests that a *different* privileged writer's save decides it (AB5); that path is the attack |
| AA11 `aa11_a_removed_packages_wording…` | Covers pages. The override refusal (AB10) is untested |
| AA10 cli test | Checks one audit record. Nothing calls `mark_recorded_for_this_code` with a non-operator actor or without a step-up to see it refused |

The remaining new tests (AA1 erasure and loop, AA2 regenerated and resuming, AA3, AA9, the memo unit test, the cli audit, the Vitest count) discriminate what they claim, by reading and by the author's mutation record.

---

## Record accuracy

- **ROADMAP "Thirty-third review (rest)" (a):**
  - "No stored object is removed while its writer's lease runs" is false (AB1 a).
  - "Every object written is either named by a file's row or recorded for removal" is false for a writer that dies after a late landing (AB3).
- **ROADMAP "Thirty-fourth review (rest)" (a):** the residual is not limited to "another instance". The removal job takes no render flight (AB1 a).
- **Status table, AA1/AA2/AA7:**
  - "A deletion's record … never its hold" is accurate.
  - "nothing removes a held object while its lease runs" holds only for holds taken before the claim (AB1).
  - The table does not mention that a hold overwrites other holds.
- **Status table, AA5:** "every named file locked" is accurate. It does not mention the cost (AB4), or that working-copy and redirect writes are still not retried.
- **Status table, AA8:** "decided … for its writer" is accurate. It is presented as a fix, but it reopens Z1 by cooperation (AB5).
- **Status table, AA4:** "a fresh one and other files kept": accurate.
- **Guide.** "A writer paused for over an hour … removes its late copy itself when it resumes" is accurate as worded. It says nothing about a writer that does not resume (AB3).
- **Thirty-third review corrections.** These are accurate, and they are marked as corrections, not rewrites.

---

## What could not be determined by reading

- Whether any test ran and passed, and whether the stated mutations were run.
- How `Type::Timestamp` maps on MySQL for a nullable added column. If it is `TIMESTAMP`, `explicit_defaults_for_timestamp` must be on, which is the default from MySQL 8.0. The migration is two nullable `ADD COLUMN`s through the shared DSL and has the same effect on the four backends. It is safe from `a445e14`, `9ba8a2c` and `7b631ef`: existing rows have null holds, and `render` rows are read as `collect` and kept if a derivative names them.
- Whether `begin_write` on SQLite is `BEGIN IMMEDIATE`. The single-writer reasoning above assumes it is.
- How long a slow S3 delete can run, which sets the width of AB1 (a). There is no store-side timeout in the code read.
- Whether operators run instances with clock skew (AB7).

---

## Verdict

**Go, with conditions, for adding this tree to the main branch.** Nothing was executed for this review.

The hold protocol closes AA1, AA2 and AA3 as reported. By reading, no interleaving removes a live original's bytes on this code. A live rendition's bytes can be removed (AB1 a), but only within one file, and it heals on the next request. Against `7b631ef` and the public `a445e14`, this tree leaves fewer bytes behind and loses no original.

Conditions before the release is described as supporting erasure:

1. **AB1:** a hold may be taken only from no hold or an expired one. `give_up_write` must not clear another live holder. The remover's claim needs a short real lease. Add the two tests.
2. **AB2:** do not expose, deduplicate to, or let saves claim an upload's row before it is confirmed. An abandonment must not delete a row something names.
3. **AB3:** re-delete an erased file's keys once after two leases before clearing its records, or correct ROADMAP (a) and the guide to say what a dead late writer leaves.
4. **AB4:** lock only rows whose status may change, in one global order, or record the cost and the unretried writers as open items.
5. **AB5/AB6:** take the owner's decision on deciding undecided names, and on the upgrade change.
6. **Tests:** renewal (with tokio's paused time, or a renewal interval driven by the clock) and the Kept path.

---

## Status of the fixes (fix author's record, not a verification)

Fixes for AB1–AB11 and the "Tests that do not prove their claim" list, on `foundation` at `3d10060`. Every row is written, awaiting independent verification. "Failed first" means the test was run against the code before its fix (the fix set aside, the test unchanged) and failed at the assertion named; the media exploit tests ran first on MySQL, the kernel's on MySQL. Mutations were applied one at a time to the fixed code and reverted (a script restored each file); each failed the tests named, on MySQL.

### The protocol, written down first

ARCHITECTURE "Holds: the state machine of one stored object" now names the states (no record, held by a writer, due, claimed by a remover, removed, settled), who may make each transition and under which lock. `media` `0004_claims` adds `file_removals.claimed_by`, `claimed_until`, `verified_at`, `files.storing_since` and `file_references.introduced_by` (the DSL's `AddColumn`, all four backends; the two id columns classified in the column tripwire, which passes). The findings below are the code made to match it.

| Finding | What changed | Test | Failed first | Mutations (each failed the tests named) |
|---|---|---|---|---|
| AB1 a | A hold is taken only from no record, due or removed: `Hold::take_in` inserts or updates only where no other writer's hold and no removal's claim is live. The removal's claim is its own pair of columns, a real lease (`REMOVAL_CLAIM_LEASE`, five minutes) longer than the bound on its store deletion (`REMOVAL_DELETE_TIMEOUT`, one minute). A renderer that finds the object held waits for the result or for the object, within the rendition wait. | media `removals.rs` `ab1_a_renderer_never_takes_an_object_the_removal_job_is_deleting` (both store backends; the job is paused inside its deletion) | Yes: "a recorded rendition has its bytes" | M1 `take_in` without the live-hold and live-claim conditions; M3 a claim with no lease (`until = now`) |
| AB1 b | The same rule: the second instance finds the rendition held, waits and reuses the first's result. `give_up_write` clears only its own (or a lapsed) hold, leaves another writer's live hold alone, and during a live claim marks the record to be removed again (`next_attempt_at = claimed_until`), which the remover then leaves due instead of removed. The lapsed-hold error now says the hold lapsed. | media `ab1_two_instances_rendering_one_rendition_at_once_both_succeed` (two `Derivatives` on one database and store) | Yes: the first render failed ("took too long to store") | M1 |
| AB1 record | ROADMAP "Thirty-third review (rest)" (a) and "Thirty-fourth review (rest)" (a) corrected (the earlier sentences are named as untrue there). | — | — | — |
| AB2 | `files.storing_since` from the insert until the write is confirmed; `usable()` is the one predicate applied by `find` (and `get`), `find_duplicate`, `same_content`, `list` (and its count), `claim_for_save` and the recording's lock (a row in flight cannot be named). An abandoned upload deletes its row only while nothing names it (`Guard::Abandoned`); otherwise the row is kept, made usable, and the upload's error says its bytes are missing (audited as the upload's failure, with the text in `audit.failure_detail`). A running write's renewal also keeps its row's `updated_at` fresh, so collection never takes the row of an upload still being written. | media `ab2_an_upload_in_flight_cannot_be_named_and_then_silently_removed` (the library, a second upload of the same content, a holder naming the in-flight id, then a failed write); `ab2_an_abandoned_upload_something_names_keeps_its_row` | The first, yes: "an upload in flight is listed" (the duplicate and the silent removal followed); the second is new (a reference an earlier release could have recorded) | M4 `usable()` admitting rows in flight; M5 `Guard::Abandoned` without its condition |
| AB3 | The first confirmed removal leaves the record removed, its last pass due `FINAL_PASS_AFTER` (two leases) later; the last pass goes through the same claim (kept if a row names the key again) and settles the record (`verified_at`). Records are cleared, and an erasure reported `erased`, only once every record of the file is settled. The purge no longer records `erased` itself. The "Erased …" flash says the last pass follows (English and French). | media `ab3_bytes_a_writer_lands_after_an_erasure_and_then_dies_are_removed` (the renderer stalls past its lease, the file is erased, the late bytes land and the writer task is dropped; the manual and database clocks moved two leases); kernel `file_uses.rs` erasure tests now pass the last pass before finding `erased` | Yes: "bytes a dead writer landed after the erasure stay" | M6 no last pass |
| AB4 | `files::write_rows`, one function for every recording: only rows that change are written; one lock pass in file id order for every holder of the write (an entity and its new revision together; the pass before collection likewise; a deletion's holders likewise): exclusive for a newly named temporary file and a released file, shared for a newly named permanent one; the lock reads the status again and a file released meanwhile is locked exclusively a second time and made permanent. Working copies and each place of the pass before collection run in `retry_transient`. Redirect writes, inside the gate's scope, are not retried (ROADMAP open item). | media `deadlock.rs` `ab4_two_holders_swapping_files_do_not_deadlock` (two connections, held after their first lock); `ab4_a_text_naming_thousands_of_files_saves_within_a_bound` (5 000 files; not discriminating, ROADMAP) | Yes on MySQL: `1213 Deadlock found` | M10 two lock passes (named, then released) |
| AB5 | An undecided name records the account that introduced it (`introduced_by`; the nil id when no account wrote; null for a name the pass recorded). The next save that can be read in full decides it with that account's rights as they are then (`hooks::RightsOf`: the kernel resolves the account through `AccessService::principal_for`; an account gone or blocked leaves it undecided). | kernel `file_uses.rs` `ab5_an_undecided_name_is_decided_for_whoever_introduced_it` (a co-editor pads and names the writer's file; a moderator holding `media.administer` trims and saves; the owner deletes her file) | Yes: the marker was `~named` | K1 deciding for the saving writer |
| AB6 | Not decided by the fix author: ROADMAP "Owner decisions" (thirty-fifth review AB6) records today's behaviour, kept. | — | — | — |
| AB7 | Every lease, claim, due time and stuck check is computed and compared on the database's clock (`FileStore::database_now` / `database_now_in`, one statement per dialect). Tests move it with `advance_database_clock` (`testing` feature). | media `ab7_an_instance_whose_clock_runs_ahead_takes_no_live_hold` (only the instance's clock moves two hours) | Yes: the upload failed ("took too long to store") | M7 the instance's clock |
| AB8 | Self-hosting guide "Upgrade": wait for `outstanding: 0 …` before rolling back or running an earlier release beside this one, and what an earlier release does otherwise. `corlith db check-file-uses` prints the outstanding holds, unsettled removals and uploads in flight (`FileStore::outstanding`). | cli `cli.rs` `the_file_uses_record_is_checked_against_this_code` (zero, then one unsettled removal) | New output | — |
| AB9 | `StorageRegistry::sweep_abandoned` logs a backend's failure and goes on; the job no longer fails on it and still refreshes the stuck-removal warning. | kernel `file_uses.rs` `ab9_the_removal_job_sweeps_and_a_failing_sweep_does_not_stop_it` (through the job: a stale temporary file swept; then the temporary directory made a file, and a stuck removal) | Written with the fix (the earlier `?` is K3) | K3 the job failing on a failed sweep |
| AB10 | While the packages' catalogues still load after the one-second wait, only the overrides a change adds or alters are checked (against the core wording); an unchanged stored override of a package's message no longer refuses every change. Documented at `update_overrides`. | kernel `language::interface` unit test `while_a_load_runs_only_what_a_change_alters_is_checked` | Not run first (a unit of the new function) | — |
| AB11 | `probe.weight{n}` renamed `probe.position{n}`; `corlith-entity`'s release-build warning gone (the test constructor names its types in full). | entity `retry.rs`; `cargo check -p corlith-entity` without features: no warning | — | — |

### The "Tests that do not prove their claim" list

| Item | Now |
|---|---|
| Lease renewal | The renewal ticks on the injected clock (`Clock::monotonic`, looked at every second); media `a_write_renews_its_lease_while_it_runs` moves both clocks 40 minutes three times past the lease and runs the job each time. M8 (no renewal) fails it. Tests of a writer that stalls past its lease stall its renewals (`FileStore::stall_writers`). |
| Kept, where an upload's hold lapses while its row exists | media `a_lapsed_uploads_hold_is_dropped_while_its_row_exists` (the record is dropped, the row kept; the writer then abandons) and `a_stale_record_of_a_stored_original_never_removes_its_bytes` (a record an earlier release left for a stored original). M9 (the file-row check removed) fails both. |
| AB1, AB3 | Tested above. AB3's residual (a writer landing bytes more than two leases after losing its hold, then stopping) cannot be tested without fencing: ROADMAP. |
| Key/value retry alone | E1 (the key/value retry removed alone) — see the record below. |
| The sweep through the job | kernel `ab9_…` above. |
| kernel `save_deadlock.rs` proved the retry, not the lock | It now counts the recordings that ran (`files::testing::recordings`): two, one per save; a save run again after a lock conflict counts three. K2 (the exclusive lock made shared) fails it on MySQL with the retry still present. |
| AA8 tests with a different privileged writer | kernel `ab5_…` above. |
| AA11 override refusal | The unit test above. |

### Mutations run (each on MySQL, one at a time, reverted after)

M1 `take_in` without the live-hold and live-claim conditions: both AB1 tests fail. M3 the removal's claim without a lease: AB1 a fails. M4 `usable()` admitting rows in flight: AB2's exploit fails. M5 `Guard::Abandoned` without its condition: `ab2_an_abandoned_upload_something_names_keeps_its_row` fails. M6 no last pass: AB3 fails. M7 the instance's clock for leases: AB7 fails. M8 no renewal: `a_write_renews_its_lease_while_it_runs` fails. M9 the file-row check of the removal job removed: both Kept tests fail. M10 two lock passes (named, then released): AB4's deadlock test fails (1213). K1 undecided names decided for the saving writer: AB5 fails (`~named`). K2 the exclusive lock made shared: kernel `save_deadlock.rs` fails on its attempt count (three recordings where two are expected) with the retry present. K3 the job failing on a failed sweep: AB9 fails. E1 the key/value retry removed alone: entity `aa5_configuration_and_key_value_saves_that_lose_a_deadlock_are_run_again` fails (the entity-save test still passes).

### Further bugs found

None beyond the review's findings.

### What ran

After the last change: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean; `cargo check -p corlith-entity -p corlith-media` without features: no warning; the English test catalogues regenerated (`cargo xtask catalogues`' step). The complete suites of the crates this pass touched (`corlith-media`, `corlith-entity`, `corlith-kernel`, `corlith-cli`, `corlith-admin`, `corlith-i18n`), all features:

| Database | Passed | Failed |
|---|---|---|
| SQLite | 1 514 | 0 |
| PostgreSQL | 1 514 | 0 |
| MySQL | 1 514 | 0 |
| MariaDB | 1 514 | 0 |

The media tests ran on the filesystem backend and the S3-compatible store (the compose `objectstore` service).

**Not run:** Playwright, the fuzz targets, the GitHub workflows, Vitest (no frontend code changed; only the generated test catalogue), and the suites of crates this pass did not touch. The exploit tests were run unfixed on MySQL only (media and kernel), not on all four databases.
