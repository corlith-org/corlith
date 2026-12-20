# Thirty-sixth security review — 2026-12-22

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `e30f8cb` with `git diff 3d10060 e30f8cb`, `git show`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the thirty-fifth review:

- `9a21299` "Make the stored-object hold protocol one state machine and close the thirty-fifth review's findings" (code, tests, catalogues, `ARCHITECTURE.md`, `PAGES.md`, `ROADMAP.md`, the self-hosting guide, the status table appended to the thirty-fifth review and the correction to the thirty-fourth).
- `e30f8cb`: the merge.

The status table, the ROADMAP lines, the "Holds" state machine in `ARCHITECTURE.md`, code comments and commit messages were treated as claims from an interested party, not as evidence. Line numbers are at `e30f8cb`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, configuration, deployment or library behaviour that I did not observe.

---

## Summary

- **Outcome (A), a live original's bytes removed: none found.** The remover deletes only after `claim_removal` has locked the record, found it due (no live hold, no live claim) and found no `files` row naming the key (`media/src/files.rs:1973`–`:2037`). An original's key comes from a fresh id, and its hold is taken in the transaction that inserts its row (`files.rs:1533`–`:1613`). So no remover can delete it while its row exists.
- **Outcome (A), a live rendition's bytes removed: one residual remains, wider than recorded** (AC1, Low). When a store deletion times out, the claim is released at once, not left to run out. Cancelling the future does not cancel the deletion: on the local store the unlink runs on tokio's blocking pool and completes anyway, and on S3 a request already sent may still be carried out. A renderer can therefore take the key one minute into a slow deletion, not five. It heals on the next request.
- **Outcome (B), bytes named by nothing after `erased`: none found beyond the acknowledged residual.** The residual is a writer that lands bytes more than `FINAL_PASS_AFTER` after losing its hold and then dies.
  - `erased` is now recorded only by the job, once every record of the file has `verified_at` (`files.rs:2042`–`:2081`).
  - A late give-up during a live claim re-arms the record (`next_attempt_at = claimed_until`, `:2936`–`:2946`), and the remover then leaves it due (`:1929`–`:1944`).
- **`usable()` is applied by every reader that serves, lists, finds, deduplicates, claims or records a file.** All reads of `files` are in `media/src/files.rs`. Three readers do not apply it, each acceptably:
  - `collect_garbage`, which relies on renewal refreshing `updated_at` every 15 minutes against a grace of at least one hour.
  - `owners_in`, whose result is used only for rows that the usable-filtered lock then admits.
  - `delete_where`, which works by id.

  Stuck `storing_since` rows are collected after the grace period, and their quota is held until then.
- **AB4's "one sorted lock pass" holds inside `write_rows`, but not across every path that locks file rows** (AC3, Low): `keep_for_entity_in`, `forget_orphans` and `renew`.
- **AB5's rights lookup takes a second pool connection inside the save's write transaction** (AC2, Low).
- The migration is safe from earlier data by reading. Its five columns are nullable `AddColumn`s, and the two id columns are classified in the file-use tripwire.

**Counts:** 0 High, 0 Medium, 3 Low (AC1–AC3), 6 Info (AC4–AC9).

---

## The state machine against the code

| Transition | Code | Lock that makes it atomic | Holds on each backend? |
|---|---|---|---|
| (1) no record → held by W | `Hold::take_in` (`files.rs:604`–`:656`): an ignored insert, then `SELECT … FOR UPDATE` on the record, then `UPDATE … WHERE no_live_hold(now) AND no_live_claim(now)` | The record's row lock, plus the conditional update re-evaluated on the latest version | **PostgreSQL RC:** `ON CONFLICT DO NOTHING` does not wait on a committed row's lock, but the following `FOR UPDATE` does, and the `UPDATE`'s quals are re-checked on the new version. Yes. **MySQL/MariaDB:** the pool sets `READ COMMITTED` (`db/src/db.rs:138`), so locking reads and `UPDATE` read the latest committed row. Yes. **SQLite:** `BEGIN IMMEDIATE` (`db.rs:324`) serialises writers. Yes. The code also takes from *settled*, and from a record in back-off whose hold and claim are lapsed. That is broader than "no record, due or removed" (record accuracy), but harmless: `hold_write` needs the file's row (`:2683`), so it never applies to a deleted file |
| (2) held → renewed | `renew` (`:2737`): `UPDATE … WHERE holder = W` | Single statement | Yes |
| (2) held → confirmed | `confirm_write` (`:2767`): locks the file row, then the record `FOR UPDATE`, then checks `holder == W` | File row, then record | Yes. A claim clears `holder` under the record lock, so a confirm after a claim returns `HoldLost` |
| (2) held → given up | `release_hold` (`:2896`): record `FOR UPDATE`. Another writer's live hold is left alone; during a live claim, re-armed; otherwise made due | Record lock | Yes |
| (3) due → claimed / Kept | `claim_removal` (`:1973`): `SELECT … WHERE removal_due(now) FOR UPDATE`, then plain reads of `files` and `file_derivatives` | Record lock. The plain reads cannot miss a new name: an original's row precedes its record, and a rendition's row is inserted only by a confirm that needs W's token, which the claim clears | Yes on all three. The plain reads run after the lock under read committed (MySQL is RC, not RR, here), so they see the latest commit |
| (4) claimed → removed | `attempt_removal` (`:1871`–`:1966`): `UPDATE … WHERE claimed_by = R AND next_attempt_at < until` | Single statement | Yes, for a deletion that finishes. **Not for a timed-out one (AC1):** the `Err` arm releases the claim at once (`:1957`–`:1962`) |
| (5) removed → settled → cleared | Last pass through the same claim (`last_pass`), `settle` (`:2042`), `clear_removals` (`:2092`, only `verified_at IS NOT NULL`) | Statement-level | Yes. `settle`'s unlocked read can race a take on a settled record, but the delete re-checks `verified_at` per row, and a fresh hold's record has it null |
| Clock | `database_clock` (`:360`): `CURRENT_TIMESTAMP` on PostgreSQL, `UTC_TIMESTAMP(6)` on MySQL, `strftime(…,'now')` on SQLite | — | **PostgreSQL:** transaction start time (AC5). Every liveness test (`held_until <= now`, `claimed_until <= now`, `next_attempt_at <= now`) then judges more conservatively, never less. Only the length of a new lease or claim is shortened, by the time between `BEGIN` and the read. **MySQL** (statement time) and **SQLite** (per step): no issue |

---

## Findings

### AC1 (Low; confirmed by reading, store timing suspected). A timed-out deletion releases its claim at once, and the deletion is not actually stopped

- **Code.**
  - `attempt_removal` wraps the store call in `tokio::time::timeout(REMOVAL_DELETE_TIMEOUT, storage.delete(&key))` (`media/src/files.rs:1900`). On a timeout it takes the `Err` arm, which runs `release()`, clearing `claimed_by`/`claimed_until`, and sets `next_attempt_at = now + 30 s` (`:1957`–`:1962`).
  - Once the claim is cleared, `no_live_claim` is true, so `Hold::take_in` succeeds immediately (`:650`–`:651`), even though the record is not yet due.
  - `LocalStorage::delete` is `tokio::fs::remove_file` (`media/src/storage/local.rs:16`, `:144`–`:150`). It runs on tokio's blocking pool, and dropping the future does not stop it: the unlink completes whenever the filesystem answers (a hung NFS mount, for example).
  - `S3Storage::delete` (`storage/s3.rs:203`) sends a `DELETE`. Dropping the future after the request has gone out does not withdraw it.
- **Scenario.**
  1. The job claims a rendition's key K: a record left due by an earlier give-up.
  2. Its deletion stalls past one minute. The job treats this as a failure and releases the claim.
  3. A visitor asks for the rendition. `hold_write` takes K, renders, writes and confirms: the derivative row is inserted and the record deleted.
  4. The stalled unlink (or the queued S3 `DELETE`) then completes. The recorded rendition has no bytes.
  5. `existing` re-renders it on the next request.
- **Severity.** Originals are not affected: their keys are never rewritten. Low, rendition-only, self-healing.
- **Record.** The defence ("a real five-minute lease longer than the one-minute bound on its deletion") does not hold on this path.
  - ROADMAP "Thirty-fifth review (rest)" (d) says the residual needs a store to carry out the deletion "after the claim lapsed (five minutes)". The window actually opens at one minute.
  - ARCHITECTURE's table says "R's deletion is bounded by `REMOVAL_DELETE_TIMEOUT`". Only the wait is bounded.
- **Fix at the invariant.** No writer may take a key while a deletion of it may still be running.
  - On a timeout, do not release the claim. Leave `claimed_by` set and make the retry due no earlier than `claimed_until`. The claim then runs out on its own, which is the property the lease was meant to give.
  - For the local store, the unlink's `JoinHandle` (or a `spawn_blocking` the code owns) should be awaited to completion. An unlink that outlives the claim should extend the claim instead of being abandoned.
- **Test.** A `Faulty` delete that sleeps past `REMOVAL_DELETE_TIMEOUT` and then deletes, with a render in between: the recorded rendition keeps its bytes. No such test exists.

### AC2 (Low; confirmed by reading). AB5's rights lookup acquires a second database connection inside the save's write transaction

- **Code.** `Recorder::run` runs inside the entity's write transaction (`media/src/hooks.rs:419`–`:420`).
  - It reads the introducers through `tx` (`:382`), then calls `(self.rights)(account)` (`:385`).
  - The kernel's `RightsOf` is `AccessService::new(self.files().db().clone()).principal_for(...)` (`kernel/src/media.rs:612`–`:629`). That is a query on the pool, not on `tx`.
- **Effect.**
  - Each save that decides an undecided name with a known introducer holds one connection and waits for a second. With `max_connections` (default 10, `core/src/settings.rs:1295`) such saves running at once, every one of them waits for a free connection until `acquire_timeout` and then fails.
  - Any co-editor can create undecided names: pad an item past `MAX_PINNING_CANDIDATES` once.
  - On SQLite, the lookup also lengthens the time the `BEGIN IMMEDIATE` write lock is held, by the time the principal resolution takes.
- **The comment overstates.** The comment on `Decision::may_attach` says "whose rights the kernel read before the save recorded". They are read during the save's transaction, on another connection.
- **Fix.** Resolve introducers' rights before the write transaction begins, as the `Namer` does for names, or run the lookup through `tx`. Do not take a second pool connection while holding one.

### AC3 (Low; confirmed by reading). The "one global lock order" claim does not cover every path that locks file rows

`write_rows` (`files.rs:920`–`:1080`) locks once, in id order, with mode runs that stay in id order (`lock_files_in`, `:1138`–`:1169`). Other paths do not follow that order:

| Path | Order | Conflicts with |
|---|---|---|
| `keep_for_entity_in` (`:2386`–`:2456`) | `write_rows`' pass, then deletes the legacy `~revision` rows, then `release_in`: a **second** exclusive pass | Another recording's single pass. A file in the second pass can sort below one locked in the first. Retried now (`kernel/src/file_uses.rs:532`–`:541`), so the cost is availability only |
| `forget_orphans` (`:2530`–`:2564`) | Deletes `file_references` rows, then `release_in` locks the `files` rows | `delete_where` locks the `files` row, then cascades into `file_references`. The orders are reversed. Not retried: a deadlock fails the collection run (`kernel/src/file_uses.rs:900`–`:926`), and the next hourly run tries again |
| `renew` (`:2737`–`:2759`) | `file_removals` record, then `files` row (`updated_at`) | `delete_where`, `hold_write` and `confirm_write` take the file row, then the record. Reachable only for an upload's row deleted by id while in flight: the row is not usable, so the library does not offer it, and GC sees it renewed. A failed renewal is only logged, and the next tick renews |
| `write_rows`' `turned` second pass (`:985`–`:994`) | A shared lock upgraded to exclusive | Admitted in ROADMAP (b) |

- **Fix.**
  - `forget_orphans`: lock the files (id order) before deleting the references.
  - `keep_for_entity_in`: fold the legacy release into the `write_rows` pass, as a released set of a `HolderWrite`.
  - `renew`: touch the `files` row first, or in its own statement outside the record's transaction.
  - Then the record's claim of one order will be true.

### AC4 (Info; confirmed by reading). A renderer that dies holding a rendition blocks it site-wide for up to a lease, and waiting renderers poll with write transactions

- `derivatives.rs:262`–`:269` loops `hold_write` every 100 ms until the rendition wait runs out. Each iteration is a write transaction that locks the file row exclusively, and on SQLite takes the database write lock.
- A process that crashes mid-render leaves a live hold. Until `HOLD_LEASE` (an hour) passes, every request for that rendition, on every instance, answers "still being generated" after its wait, while polling with exclusive locks.
- Before this pass, the second render overwrote the hold, so a dead renderer cost nothing.
- **Fix (optional).** Poll with a plain read of the record and call `hold_write` only once it looks free. Consider a shorter lease for renditions, which are re-renderable.

### AC5 (Info; confirmed by reading). PostgreSQL's transaction-start clock

- On PostgreSQL, `CURRENT_TIMESTAMP` is the transaction's start time. Every comparison made with it (`no_live_hold`, `no_live_claim`, `removal_due`, `live` in `release_hold`) treats a stale value as earlier, which makes a hold or claim look live for longer. That is the safe direction.
- What shrinks:
  - the new hold's lease (renewed every 15 minutes, so harmless);
  - the claim's lease in `claim_removal`, by the time the claim's `FOR UPDATE` waited (`files.rs:1975`–`:2015`).
- Record locks are held for milliseconds by every path, so this is theoretical. It compounds AC1 only if a claim waited minutes for a lock.
- ROADMAP (e) is accurate.
- **Fix (cheap).** Use `statement_timestamp()` on PostgreSQL.

### AC6 (Info; confirmed by reading). AB5 semantics and the new account column

- **Rights as they are now.** An introducer who later gains `media.upload` or `media.administer` (or ownership of the file) turns their old over-cap names into `~named` on the next full save of the item. That is consistent with the rule that a name is decided by its introducer. It is not "as of the time it was written", which could not be computed. Acceptable, but it belongs in the AB6 owner decision.
- **Blocked or deleted introducer.** `principal_for` resolves only `status = 'active'` accounts (`auth/src/access.rs:136`), so such a name stays `~undecided` for good. It is keep-only (it never refuses a deletion), and there is one row per name, so it is not unbounded growth. A nil introducer (no account wrote) behaves the same.
- **Privacy.** `file_references.introduced_by` holds an account id.
  - It is never returned to readers: `references_of` selects only entity id, type and marker (`files.rs:1268`).
  - It is classified `NotAUse` in the file-use tripwire (`kernel/src/file_uses.rs:1103`–`:1107`).
  - The project has no account-erasure path that anonymises account ids in other tables either (`files.owner_id` is the same), so this adds no new gap. When account erasure is built, this column must be in its list.

### AC7 (Info; confirmed by reading). Erasure wording between the first removal and `erased`

- **What each surface says.**
  - The admin flash (`pending == 0`) says "Erased …: its stored copies are gone. A last pass in 2 hours removes anything a write still running leaves, and the erasure is then recorded complete." (`i18n/catalogues/en/admin/media.ftl`, French alike).
  - The audit log has `completed` with `"erasure": "requested"`, and `erased` only after the last pass.
  - `check-file-uses` counts the record among "removal(s) not settled", and lists it as stuck only if the last pass is overdue by an hour.
  - Nothing claims more than is true. `pending_removals` counts `removed_at IS NULL`, so a live hold keeps the flash at "Erasure requested".
- **Two nits.**
  - "in 2 hours" is a lower bound. The last pass runs at the first `media.remove_objects` run after it falls due, and later after back-off if the store refuses.
  - Every ordinary deletion now also leaves records for two hours. A busy site will rarely show `outstanding: … 0 removal(s) not settled`, which the guide's rollback precondition asks for. The guide does say to stop uploads and wait about two hours.

### AC8 (Info; confirmed by reading). The migration and earlier data

- `0004_claims` is five nullable `AddColumn`s through the shared DSL: the same effect on the four backends.
- **From `a445e14`, `9ba8a2c` and `7b631ef` data.** Holds are null, and `render` causes are read as collect, as in the thirty-fifth review. All existing `files` rows have `storing_since` null, so they are usable, which is correct for stored files.
- **From `3d10060` data.**
  - Claims written then (`holder = R`, `held_until = now`) read as lapsed holds and become due. Correct.
  - A record that `3d10060` marked `removed_at` but had not cleared (an erasure whose completion was being recorded) has `verified_at` null. It gets a last pass and a possibly duplicate `erased` audit record. That is within ROADMAP "Thirty-third review (rest)" (b), "recorded at least once".
- **Mixed versions.** An older instance beside this one overwrites claims and lists in-flight rows. The guide's "running one beside this one" paragraph covers that.
- **Tripwires.** `file_removals.claimed_by` and `file_references.introduced_by` are classified (`kernel/src/file_uses.rs:1103`–`:1110`). The timestamp columns are not text or id columns, so the tripwire does not need them.
- MySQL's mapping of nullable `Type::Timestamp` is as undetermined as in the thirty-fifth review.

### AC9 (Info; confirmed by reading). Rules

- No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` added.
- No `unwrap`/`expect`/`values_panic` in added runtime code. The test files use `expect("…")` and `values_panic`.
- **Prohibited product vocabulary.** None in code, tests or catalogues. "weight" appears only in the status table's record of its renaming. ROADMAP's "AB11 vocabulary" uses the word in its plain sense.
- The commit carries no AI attribution.

---

## Tests that do not prove their claim

| Test or claim | Assessment |
|---|---|
| AB1's "claim longer than the deletion" | **Untested on the path that matters** (AC1). `ab1_a_renderer_never_takes_an_object_the_removal_job_is_deleting` holds a deletion that then *succeeds*. No test has a deletion that times out and completes later |
| Give-up during a live claim (`next_attempt_at = claimed_until`, `files.rs:2936`–`:2946`) and the remover leaving the record due (`:1930`, `:1940`–`:1944`) | **No test found and no mutation listed.** Removing the `next_attempt_at < until` condition would mark removed an object whose late bytes landed after the deletion. The last pass would still catch that two hours later, so AB3's test would likely still pass |
| AB7 / database clock | `advance_database_clock` adds a uniform offset in Rust (`files.rs:1349`–`:1371`). It proves the code reads the database's clock and not the instance's. It cannot show PostgreSQL's transaction-start behaviour (AC5) |
| `ab2_an_upload_in_flight_cannot_be_named_and_then_silently_removed` | On fixed code, the last assertion (`!named \|\| row_exists`) holds vacuously, because `named` is false. The test discriminates through the "listed" and "duplicate" assertions, which M4 fails. Adequate together |
| AB5 | `ab5_an_undecided_name_is_decided_for_whoever_introduced_it` discriminates (K1). Nothing tests that a blocked or deleted introducer, or a nil one, leaves the name undecided, or that the decision uses the introducer's *current* rights |
| AB4 | The deadlock test covers the named/released swap only. `keep_for_entity_in`'s second pass, `forget_orphans` and the `turned` upgrade are untested (AC3). The cost test does not discriminate (admitted) |
| Exploit tests run unfixed | MySQL only (admitted). By reading, the AB1 tests would discriminate on PostgreSQL too. SQLite serialises writers, so the AB1 a race may not reproduce there |
| Rule 4: kernel erasure tests and z2 | **Legitimate adaptations, not weakenings.** Every changed test keeps its `erased` assertion, moved after `last_pass()`, and *adds* a negative assertion that `erased` is absent before it. z2's `removed` counts are split across two runs (1 + 1 = the earlier 2) because of the claim lease, and the test still asserts every key is gone |

The other new tests (AB1 b, AB3, AB7, renewal, the two Kept tests, AB2 kept-row, AB9 through the job, AB10 unit, the cli `outstanding` line, save_deadlock's recording count) discriminate what they claim, by reading and by the author's mutation record.

---

## Record accuracy

- **ROADMAP "Thirty-fifth review (rest)" (d).** "after the claim lapsed (five minutes)" is inaccurate. The claim is released when the one-minute wait ends (AC1).
- **ARCHITECTURE "Holds" table.**
  - "R's deletion is bounded by `REMOVAL_DELETE_TIMEOUT` … shorter than its claim": the wait is bounded, not the deletion, and the claim does not outlast a timed-out wait.
  - "Held by writer W … only from *no record*, *due* or *removed*": the code also takes from *settled* and from a record in back-off whose hold and claim are lapsed. This is harmless, but it is not what the table says.
- **ARCHITECTURE "Lock conflicts" and the AB4 status row.** "one pass in file id order for every holder the write records" is true of `write_rows`. It is not true of `keep_for_entity_in`, `forget_orphans` or `renew` (AC3).
- **`Decision::may_attach` doc comment.** "read before the save recorded": the rights are read inside the save's transaction, on another connection (AC2).
- **ROADMAP "Thirty-third review (rest)" (a) as corrected.** Accurate, except for AC1's window. The corrections are marked as corrections.
- **Status table.** "Failed first" and the mutation list are plausible by reading; none were observed. AB2's "an abandoned upload deletes its row only while nothing names it" is accurate (`Guard::Abandoned` = `unused()`, `files.rs:1777`–`:1779`).
- **Guide.** "What 'erased' means" and "Clocks" are accurate. The rollback paragraph is accurate but optimistic (AC7).

---

## What could not be determined by reading

- Whether any test ran and passed, and whether the listed mutations were run.
- Whether an S3-compatible store carries out a `DELETE` whose client connection was dropped, and how long after. This sets the width of AC1 on S3.
- How long a hung local unlink can last on the network filesystems operators use.
- MySQL's mapping of a nullable `Type::Timestamp`, and whether `UTC_TIMESTAMP(6)` and the stored values compare at the same precision on MariaDB.
- Whether MySQL takes shared locks on `file_references` rows read by `make_temporary_in`'s `NOT IN` subquery under `READ COMMITTED`. This affects how often two releasing saves conflict. It is pre-existing.
- Whether other `BeforeCommit` hooks already acquire a second pool connection. If so, AC2 is a pattern, not a one-off.

---

## Verdict

**Go, with conditions, for adding this tree to the main branch.** Nothing was executed for this review.

By reading, no interleaving removes a live original's bytes, and none leaves bytes unnamed after `erased` beyond the acknowledged residual of a writer that dies more than two leases late. The state machine is now written down, and the code follows it transition by transition under locks that hold on PostgreSQL, MySQL/MariaDB (read committed) and SQLite.

Conditions:

1. **AC1:** on a timed-out deletion, keep the claim until it runs out, and do not abandon a local unlink. Alternatively, correct ROADMAP (d) and ARCHITECTURE to say the window opens at one minute. Add the delayed-deletion test.
2. **AC2:** resolve introducers' rights without a second connection inside the write transaction, or record it as an open item.
3. **Records:** correct the ARCHITECTURE table (deletion bound; the states a hold may be taken from), the lock-order claim (AC3), and the `Decision` doc comment.

**Has the removal path reached diminishing returns?** In my judgement, yes. This round found no path to the harmful outcome for originals. For renditions it found one, and it is the same residual the author already recorded, only wider than stated. It needs a few lines (do not release a claim on timeout), not a redesign. The other findings concern availability, lock order and wording. The protocol now has a single written state machine, one clock and one usability predicate, and the remaining items (AC3–AC8, the PostgreSQL clock, the `turned` upgrade, unretried redirect writes, the two-lease fencing limit) can be carried as recorded open items. Nothing structural still needs a fix before moving on. Further full review rounds on this path are likely to yield only low-value findings. A targeted check of the AC1 fix is enough.

---

## Status of the findings (fix pass, written by the fixing author)

Every fix below is **written, awaiting independent verification** (`docs/AGENTS.md` rule 11). "Failed first" and the mutations were run on PostgreSQL; the complete suites of the crates touched were then run on the four databases (counts in the commit's report).

| Finding | What changed | Test | Failed first / mutation |
|---|---|---|---|
| AC1 (Low) | A deletion that does not answer within `REMOVAL_DELETE_TIMEOUT` keeps its claim: its retry is due no earlier than the claim's end, the deletion runs as a task of its own (`tokio::spawn`, so no longer waiting for it never cancels it), and `FileStore::claim_while` renews the claim every quarter of `REMOVAL_CLAIM_LEASE` while it runs and releases it once it has ended. A definite store refusal still releases at once. ROADMAP "Thirty-fifth review (rest)" (d) and the ARCHITECTURE "Holds" table corrected (the wait is bounded, not the deletion) | media `removals.rs` `ac1_a_deletion_that_outlives_its_wait_never_removes_a_rendition_written_after` (a store whose deletion carries on after the job stops waiting, a render in between: the recorded rendition keeps its bytes; both backends) | Failed with the claim released at once (the earlier code's behaviour) and passes with the fix |
| AC2 (Low) | The recorder's `Rights` are read through the save's own transaction: `hooks::Rights::now_in(tx, account)`; the kernel's implementation calls `AccessService::principal_in(tx, …)` (the principal resolution, one function, now able to run on a transaction's connection). The `Decision::may_attach` comment corrected | kernel `file_uses.rs` `ac2_deciding_an_undecided_name_needs_no_second_connection` (the whole site on a pool of **one** connection; a moderator's save decides an undecided name) | With the lookup on the pool restored, the save waited for a connection it held and failed after the pool's 30 s timeout |
| AC3 (Low) | One lock order: `keep_for_entity_in` releases the legacy per-entity `REVISION` rows inside `write_rows`' one pass (the entity's write is a `replace` keeping every other row); `forget_orphans` locks the files (id order, exclusive) before deleting their references, and is retried on a transient failure; `renew` touches the file's row before the record. `release_in` (the second pass) is gone. The lock-order claim in ARCHITECTURE "Lock conflicts" says what is true, naming the remaining `turned` exception | The existing media and kernel suites (`deadlock.rs`, `file_uses.rs`, `removals.rs`) | No new race test: a deadlock between these paths was not reproduced deterministically (recorded) |
| AC4 (Info) | A rendition's hold lasts `RENDITION_HOLD_LEASE` (five minutes, renewed every quarter) instead of an hour, so a renderer that died blocks its rendition that long; a waiting renderer polls with a plain read (`FileStore::looks_free`), backing off from 100 ms to 2 s, and takes the hold (a write transaction) only once the object looks free | `aa2_a_live_hold_is_never_removed_under_its_writer` now waits within the rendition's lease (its premise: a live lease); the AB1 tests cover the wait | — |
| AC5 (Info) | The database clock on PostgreSQL is `statement_timestamp()` | The existing clock tests (`ab7_…`) | Not observable through the test's uniform skew (as the review says) |
| AC6 (Info) | Added to the AB6 owner decision in ROADMAP: names are decided with the introducer's rights as they are when a save decides them; a blocked or deleted introducer's names stay undecided; `file_references.introduced_by` belongs in a future account erasure | kernel `file_uses.rs` `ac6_a_blocked_or_deleted_introducers_name_stays_undecided`, `ac6_an_undecided_name_is_decided_with_its_introducers_rights_as_they_are_now` | — (they record behaviour) |
| AC7–AC9 (Info) | Not changed | — | — |
| Missing test: a writer giving up during a live claim | — | media `removals.rs` `a_give_up_during_a_live_claim_leaves_the_object_due_at_once` (the next run removes the late bytes, without waiting for a last pass) | Fails with the remover's `next_attempt_at < until` condition removed, and fails with the give-up marking the record due now instead of at the claim's end |
| Record accuracy | ROADMAP (d) and (e), the "Holds" table (the deletion bound; the states a hold may be taken from), the lock-order claim, the `Decision` comment | — | — |
