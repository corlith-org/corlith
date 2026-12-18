# Twenty-eighth security review — 2026-12-18

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `28567e8` with `git show`, `git log`, `git diff c68dc9a 28567e8`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the twenty-seventh review's T1–T8: merge `28567e8` (`9ffba18`, `1d7e585`). The status table appended to the twenty-seventh review, the ROADMAP lines, `ARCHITECTURE.md`, `PAGES.md`, code comments and commit messages were read as claims to test, not as evidence. Line numbers are at `28567e8`. Paths are relative to `crates/` unless they start with `docs/` or `frontend/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, library or server behaviour that I did not observe.

---

## Summary

- **T1: the mechanism holds, but the classification is still prefix-based.** Every audit action is now a constant of one table (`kernel/src/governance/audit/actions.rs`). `AuditAction` has private fields and is built only by that table's macro. `GovernanceLock::record`, `RecordLock::record` and every `run_*_action` take an `AuditAction`. There is exactly one insert into `authority_audit` (`governance/audit.rs:310`). No plugin host function, CLI path or migration writes audit rows. No stored action name changed: every removed literal is in the table, and the search job's unique key still uses `REBUILD.name()`. Unknown stored names fail closed for the rows, the search, the count and the paging.
  - **But the table's own test turns the old deny-list into a rule.** A `paths.`/`redirect.`/`menu.` prefix must be `Addresses`, and anything else must be `Auditors` (`actions.rs:198`–`:214`). Two actions outside those prefixes carry the same kind of hidden data and are readable by every auditor: configuration translations of menus (U1) and media records (U2). The test forbids fixing either by reclassifying it (U3).
- **T2 holds.** The timer is gone. The hooks' waits are bounded on the server. The restore runs on the success path, and the error path rolls back. The restore has no test (see Tests).
- **T3 holds, by reading.** The MySQL/MariaDB hand-out reset covers every pooled acquisition. A failing reset discards the connection. The scheduled carry-out runs detached and stops between batches. No test goes through the job system's handler (see Tests).
- **T5 holds,** with a fairness residue (U4).
- **T7 holds.** `redacted` is set server-side and rendered without stale props. Both catalogues have the new strings.
- **Test-only switches** (`without_follow_up_runner`, the `MEET` barrier) are `#[cfg(test)]` and cannot be reached from a release build or a plugin.

**Counts:** 0 High, 0 Medium, 3 Low (U1–U3), 4 Info (U4–U7).

---

## Findings

### U1 (Low; confirmed by reading). A configuration translation of a menu shows the link titles that `menu.*` records hide, to every `audit.view` holder

- `menu.*` records are hidden from readers without `paths.`/`redirects.`/`menus.administer` (`actions.rs:158`–`:161`). Their summaries hold the menu document: link paths, and link titles.
- A menu is a translatable configuration document. Its label and every link's title are translatable members (`kernel/src/paths/mod.rs:1324`–`:1356`, `:1374`).
- A translation is recorded as `config.translation.update`, with the document as target and the whole overlay as `before`/`after` (`kernel/src/language/configuration.rs:292`–`:297`). That action is `Auditors` (`actions.rs:88`).
- A link to an item the visitor may not see is left out of the rendered menu, with the links below it (`kernel/src/paths/layout.rs:150`). So its title, and every translation of it, is hidden from visitors in the same way as the path that S1 hides.
- **Attack.** An editor adds a menu link to an embargoed item, titled "Acquisition of Falcon Corp", and a translator saves its French title "Rachat de Falcon Corp". An `audit.view`-only reader:
  - cannot read the `menu.update` record (redacted);
  - can read the `config.translation.update` record's summary;
  - finds it by searching `menu.main`, the target, which the search looks into because the action is `Auditors`.
- The secret is a title rather than a path, and it reaches the reader through a second action that records the same document.

**Fix at the invariant.** Readers must follow the data recorded, not the verb:

- Either give configuration-translation records the readers of the document they translate (a `config.translation.update` of a `menu.*` document is classified as `MENU_READERS`, for example a separate `menu.translation.update` action, or `Readers` chosen at record time from the document's namespace);
- or record a translation's summary as member keys only, without text.

Add a matrix case for a translated menu link title.

### U2 (Low; confirmed by reading). Media records show private files' names to every `audit.view` holder

- `media.upload` records `filename`, `declared_type` and `visibility` in its intent (`kernel/src/media.rs:506`–`:510`). `media.delete` records `filename`, `mime`, `size`, `sha256` and `owner` (`:891`–`:897`). Both are `Auditors` (`actions.rs:144`–`:145`).
- Outside the log, a private file is managed only by its owner or by `media.administer` (`may_manage`, `media.rs:912`). The library and the file are not shown to others.
- **Attack.** A press officer uploads a private `falcon-corp-acquisition-term-sheet.pdf` for an embargoed item. An `audit.view`-only reader reads the name in the `media.upload` summary.
- The searched `target` is only `upload` or the file id, so the name cannot be searched. It is shown in full in the details.
- This is the same class of secret S1 protects (a hidden item's title, carried in a name). The table's doc comment lists "files" among the data "nothing that names an address a visitor could be kept from", which is true of URLs only.

**Fix.** Classify `media.*` as readable by `media.administer` (a `Readers` class for "names of private things", not only "addresses"). Or leave the filename out of the summary for private files. Rename `Readers::Addresses`, which no longer describes the class.

### U3 (Low; confirmed by reading). The classification test enforces the prefix rule instead of reviewing the classification: T1's own failure scenario still passes every test, and the fixes for U1 and U2 are forbidden by it

- `every_audit_action_is_classified_once` (`actions.rs:184`) asserts two things:
  - every `Auditors` action has none of the three prefixes;
  - every `Addresses` action has one of them (`:208`: "hidden for no reason").
- T1's failure scenario was "a later change adds, for example, `stage.` records whose summary carries the item's current path". The author must now write `Auditors` or `Addresses` on the new line, which is an improvement: the choice is explicit and in one place. But writing `Auditors` passes every test, as before.
- Classifying `config.translation.update` or `media.*` as hidden fails the test.
- So the T1 invariant ("visibility fails closed for new families") holds only for names that were never put in the table. A misclassified new action fails open, as before.

**Fix.**

- Drop the "hidden for no reason" assertion.
- Replace the prefix check with a reviewed list in the test: the exact set of `Auditors` names, each with a one-line reason. Adding any action to that class then fails until someone edits the list, which makes the decision visible in review.
- Optionally make `Addresses` the macro's default, so that `Auditors` must be written out.

### U4 (Info; confirmed by reading for the code, suspected for tokio's queueing). `gate_idle` gives up its place in the gate mutex's queue every second; under sustained gate traffic the runner can starve

- `gate_idle` (`kernel/src/paths/follow_ups.rs:593`–`:607`) wraps `governance.idle()` (`drop(self.local.lock().await)`, `governance/mod.rs:1713`) in a one-second timeout and makes a new `lock()` future on each turn.
- `tokio::sync::Mutex` queues waiters in order. A cancelled `lock()` leaves the queue, and the next one joins at the back.
- When the wait for the gate stays above one second (a stream of gate changes, or one change waiting for another instance), the runner never reaches the front. Follow-ups then wait for the minutely job.
- There is no busy loop (one wake per second) and no loss (twenty-sixth review S8: visibility does not depend on the carry-out). Eviction audit records arrive later.

**Fix.** Keep one pinned `idle()` future across the checks: `select!` it against a one-second tick that re-checks `weak.upgrade()`.

### U5 (Info; confirmed by reading). The change hooks lose their overall bound

- Before T2, a 10 s timer bounded all hooks together. Now only each lock wait is bounded (`governance/mod.rs:1471`–`:1476`).
- A hook statement that is slow without waiting for a lock (I/O, a large insert, a stalled server) holds this process's gate mutex and the gate row for as long as it lasts. Every authority change, revocations included, waits behind it. Before, such a change failed after 10 s.
- The status table and `Changed`'s documentation say so. Today the one hook is a single insert (`follow_ups.rs:140`).
- The trade was deliberate and is recorded. It is listed so that the next hook is reviewed against it.

### U6 (Info; confirmed by reading, suspected for runtime shutdown). Residue of the detached carry-out

- **Panics after an abort.** While the handler is alive, a panic in the detached task comes back as `JoinError` and is reported (`follow_ups.rs:271`). After the job system aborts the handler, nothing holds the `JoinHandle`, so a panic reaches only the panic hook, not `tracing`.
- **A stopped job reports success.** `carry_out_while` returns `Ok(())` when `hold` gives none (`:213`–`:215`), so a cancelled or lease-lost run is recorded as succeeded.
- **Overlap.** After a lease loss, the batch under way may overlap the next claim's run on another instance. That case is safe, as reviewed in the twenty-sixth and twenty-seventh reviews: the evictions are re-read under the gate, and the follows are deduplicated by unique job keys.
- **No pile-up.** Each stopped run leaves at most one batch in flight, whose waits are each bounded by `CARRY_OUT_LIMIT`. Repeated retry or cancel by a `jobs.administer` holder adds at most one batch per run.
- **Process exit.** When the process exits, the runtime drops the task at any await point. The connection closes with it, and the server rolls back. This is not the pooled-connection hazard of S2.
- **Attribution (S3) is unaffected.** The eviction's actor comes from the stored summary. The job worker sets no task-local that the carry-out reads (`acting_as` has no non-test caller).

### U7 (Info). Classification decisions that need the owner's agreement

Docs/AGENTS.md rule 11 asks for the owner's agreement before something reported is called intended. Three choices in the table are policy, not engineering:

- **`listing.*`.** Readable by every auditor. The twenty-seventh review raised it as evidence, not as an attack. The reasoning ("routes the listing answers for every visitor once saved") is sound for the page path. The summary is the whole listing document, so any filter value it holds (for example a title fragment) is shown too.
- **Email addresses.** Readable by every auditor in `user.*` summaries (`account_summary`, `governance/mod.rs:2252`–`:2258`) and in `mail.*` targets (`Target::mail`, `:1859`).
- **Unknown names.** Readable only with `paths.administer`.

Record the owner's decision in `ARCHITECTURE.md`.

### Checked and found sound

- **No second way to write a record.**
  - `AuditAction { name, readers }` is built only inside `audit.rs` and its child `actions` module. The macro emits `ALL` from the same constants, so nothing is listed twice or left out.
  - `record` is `pub(crate)`.
  - The plugin crate and `kernel/src/plugins` do not reference the audit table.
  - The only raw insert outside the kernel is in the admin integration test (`unclassified_record`, `tests/term_paths.rs`).
  - `run_*_action` are `pub` and accept any table constant with any target string. The callers are workspace crates, and any constant they pass carries its own readers.
- **Stored names.** Every literal removed in `c68dc9a..28567e8` is a name in `ALL`. The `actions` list that hooks see is still the names. Chain verification hashes the stored `action` string, which is unchanged.
- **Search, count, paging.**
  - **One filter for both queries.** `Searched::by` (`audit.rs:436`) partitions `ALL` by the reader. The same expression feeds `select` and `count`.
  - **Only.** A reader without `paths.administer` gets `action IN (readable)`. That list always holds the `Auditors` actions, so it is never empty. sea-query binds the values as parameters (about 95), which is well within every backend's limit. There is no string formatting, so there is no injection.
  - **All.** A reader with `paths.administer` gets `All`, because every `Addresses` class contains `paths.administer` (asserted by the unit test).
  - **Except (`NOT IN`)** is unreachable today and has no test. A NULL `action` would make the condition NULL and exclude the row (fail closed).
  - The action filter accepts only the 15 families (`admin/src/audit.rs:25`).
- **T2 paths.**
  - The bound is set on the base transaction, not a savepoint. `Scope::bound_lock_waits` goes through `enter()` (poison check, dropped savepoints undone) and refuses while a savepoint is live (`db/src/scope.rs:110`).
  - A failure anywhere in `prepared` rolls back explicitly (`governance/mod.rs:1502`). On PostgreSQL, `SET LOCAL` ends with the transaction. On MySQL/MariaDB, the pool's reset clears a bound left by the error path.
  - The hook's statement runs in its own savepoint. Its lock-timeout error is an ordinary error.
  - **Revocations.** Before, they could already fail at 10 s. Now each wait fails at 10 s, and nothing else is newly refused.
- **T3 pool.**
  - `SET SESSION innodb_lock_wait_timeout = DEFAULT` is valid on MySQL 8.4 and MariaDB.
  - `before_acquire` runs for every idle connection the pool hands out: plain queries, `begin`, scopes, and the migrator's `acquire().detach()` (`db/src/migrator.rs:112`). New connections start at the default.
  - **Fails closed (suspected for sqlx 0.9).** An `Err` from `before_acquire` closes the connection and the pool tries another. No other pool is built (`db.rs:164`, `:182`, `:214` are the only ones).
- **T3 drop flag.** `StopOnDrop` sets the flag with `Release` and `hold` reads it with `Acquire`. A drop between a `hold()` that returned `Some` and the batch lets that one batch finish, which is the contract.
- **T7.**
  - `redacted` is set only in `audit_log_for`, and the target and summary are cleared there, on the server.
  - The React page reads `row.redacted` from the same props and shows no summary for a redacted row.
  - `admin-audit-hidden` and `admin-audit-hidden-detail` are in the English and French catalogues and the test catalogue.
  - **Residue.** A redacted row still shows `action`, `target_kind`, actor, time, `ip` and session. An `audit.view` reader can learn that someone's write pushed an address out at a given time. That was accepted under S1. For an unknown action, the stored `target_kind` is shown, which is attacker-free data written by the application.
- **Test-only switches.** `AppBuilder::without_follow_up_runner` is `#[cfg(test)] pub(crate)` (`kernel/src/app.rs:317`). The field defaults to `true` and nothing else sets it. The `MEET` task-local and `between_read_and_gate` exist only under `#[cfg(test)]` (`follow_ups.rs:482`, `:620`).
- **Rules.**
  - No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` added.
  - Every new `expect` is in `#[cfg(test)]` or `tests/`.
  - None of the prohibited terms were added.
  - `9ffba18`, `1d7e585` and `28567e8` carry DCO sign-off and no AI attribution or session trailer.

---

## Tests

| Test | Assessment |
|---|---|
| `every_audit_action_is_classified_once` | **Does not prove T1's claim.** It checks uniqueness and the three-prefix rule, and that unknown names fail closed. It would pass with a new `Auditors` action that carries addresses outside the three prefixes (T1's own scenario), and it fails on the correct fix for U1 and U2 (U3). It has no counterpart on the pre-fix code, so "fails on the vulnerable code" does not apply. |
| `attack_each_reader_reads_exactly_the_address_records_it_administers` | Discriminates for the four readers against `redirect.`, `paths.`, `menu.` and an unknown action. It covers `redacted`, target, summary, search and count (M1–M3 are plausible kills). It does not cover a non-prefixed action that carries hidden data (U1, U2). |
| `a_change_hook_held_back_by_a_lock_fails_the_change_and_leaves_nothing` | Discriminates on PostgreSQL, MySQL and MariaDB: the pre-fix timer leaves the rollback behind the cancelled statement past the 20 s guard. **It does not check the restore.** Delete `scope.bound_lock_waits(limit)` (`governance/mod.rs:1476`) and every test passes. Yet on PostgreSQL that leaves a revocation's last writes (the cache's sequence row, the decision-epoch bump) bounded at 10 s, so a revocation could fail where before it could not. On SQLite it shows only that the hook runs. |
| `a_bound_on_lock_waits_ends_with_its_transaction` | Discriminates for the removed per-transaction reset (the drop case on MySQL/MariaDB) and for `SET` vs `SET LOCAL` on PostgreSQL. "Dropped" means dropped while idle, not cancelled mid-statement. It does not cover `Scope::bound_lock_waits(None)` or its savepoint refusal, which no test covers. |
| `a_stopped_job_finishes_the_batch_under_way_and_begins_no_other` | Discriminates for `carry_out_detached` against running in the caller's task (K1). **It does not prove the job is wired to it.** It calls `carry_out_detached(…, \|\| false)` directly, so reverting the handler in `kernel/src/paths/mod.rs:313`–`:320` to `follow_ups::carry_out(&app)` passes every test, as does breaking the `context.is_cancelled()` path (cancel and lease loss). |
| `a_carry_out_stops_between_batches_once_let_go` | Discriminates (K3). It relies on the `follow` kind taking exactly one `hold()` (nothing waits to follow). |
| `the_runner_ends_soon_after_its_application_is_gone` (rewritten) | The parked half discriminates against the unbounded `idle()` (K2). It does not cover U4. |
| `two_instances_carrying_out_at_once_audit_each_eviction_once` (barrier) | Now deterministic. Both carry-outs run under one `tokio::join!` in one task, so the task-local reaches both, and neither can pass the barrier before the other has read. It closes the twenty-seventh review's concern. |
| Vitest "marks a record hidden from the reader…" | Discriminates for the rendering of `redacted` against `target: ""`. |

## Record accuracy

- **`ARCHITECTURE.md`, "Who may read an audit record's target and summary is decided where its action is defined … no action can be recorded unclassified".** True as stated. But "classified" means "has a prefix-consistent class" (U3), and two classified actions disclose hidden data (U1, U2). "Most are readable by every `audit.view` holder" should name the criterion and its limits.
- **`ARCHITECTURE.md` and the status table, T3: "the scheduled job's carry-out runs in a task of its own that the job system's abort … does not reach".** True by reading. The status row's test column gives the impression that the job path is covered, but the test bypasses the handler.
- **The status table's T2 row.** "Seen failing on PostgreSQL and MySQL with the pre-fix timer put back" is plausible from the test's shape. The row does not mention that the restore is untested.
- **The actions table's doc comment** lists "files" among what "names nothing a visitor could be kept from" (`actions.rs:11`–`:13`). That is not so for private files (U2).
- **ROADMAP "Twenty-sixth review (rest)" and "Twenty-seventh security review" lines.** Accurate, including that other job handlers can still be aborted inside a transaction. They should add U1–U4.
- **Runs** (1,489 per backend, mutations M1–M5, K1–K7). I did not run anything and cannot confirm them.

## Missing tests

1. A translated menu link title, and a private file's name, read by an `audit.view`-only reader (U1, U2).
2. A reviewed list of `Auditors` actions, in place of the prefix rule (U3).
3. The hooks' restore: after a change whose hooks ran, the transaction's lock wait reads the default (PostgreSQL `current_setting('lock_timeout')`, MySQL `@@SESSION.innodb_lock_wait_timeout`) before the commit.
4. `Scope::bound_lock_waits` refused while a savepoint is open, and `None` restoring the default.
5. The scheduled job through the job system: a `CarryOutFollowUps` job cancelled (`is_cancelled`), and one aborted after its grace, each finishing the batch under way.
6. A mid-statement drop on MySQL/MariaDB: a bounded statement waiting on a row lock, its task aborted, then the next acquire reads the default.

## Verdicts

| ID | Verdict | Notes |
|---|---|---|
| T1 | **Mechanism fixed; classification not** | One table, writer bound to it, unknown names fail closed in rows, search, count and paging. Classification is the old prefix rule, enforced by its test. `config.translation.update` (menus) and `media.*` disclose hidden data (U1–U3). |
| T2 | **Fixed** (by reading; server behaviour **cannot be confirmed without running**) | Restore untested. Hooks lose their overall time bound (U5). |
| T3 | **Fixed** (by reading; sqlx 0.9 pool behaviour suspected) | Job wiring and the cancel path untested. Detached-task residue (U6). |
| T4 | **Fixed** | — |
| T5 | **Fixed** | Queue-fairness starvation (U4). |
| T6 | **Recorded** | Accurate. |
| T7 | **Fixed** | — |
| T8 | **Recorded** | Accurate. |

## Go / no-go for adding this tree to the public main branch

**Go, with conditions. Nothing was executed for this review: no build, test, migration or mutation run.** I found no High or Medium issue. U1 and U2 disclose hidden titles and names to `audit.view` holders only, which is a restricted permission. They are the same class of data S1 protects, through doors S1's rule did not name.

- Fix U1 and U2, or record them in the ROADMAP "Open items" as known disclosures to `audit.view` holders.
- Replace the prefix assertion in `every_audit_action_is_classified_once` with a reviewed `Auditors` list (U3), so that the next misclassification is caught in review.
- Add missing tests 3 and 5 (the hooks' restore, and the job wiring), or record them as open items. Correct the T2 and T3 status rows to say what their tests do not cover.
- Get the owner's decision on U7 (listings, email addresses) and record it.

**What I could not determine by reading alone:**

- sqlx 0.9's pool behaviour:
  - that an `Err` from `before_acquire` discards the connection and retries;
  - that `before_acquire` runs with `test_before_acquire(false)`;
  - that a dropped transaction's connection is pinged and its rollback flushed on release.
- Whether tokio's `Mutex` keeps FIFO order across cancelled waiters as U4 assumes (it is documented as fair).
- Whether `Governance::lock()` on SQLite waits without bound for the write lock, which the parked-runner test relies on there.
- Whether the reported runs and mutations took place.

---

## Status of the findings (fix pass)

Written by the author of the fixes; each fix awaits independent verification (docs/AGENTS.md rule 11). "Mutation" means the guard was put back to its unfixed shape (or broken) and the named test was run against it; all mutation runs were on PostgreSQL. The exploit tests for U1 and U2 were written after the fix; they were seen failing with the classification put back as it was (mutations M1, M2), which is the unfixed code for the data they read.

| ID | Status | What changed | Test, and mutation record |
|---|---|---|---|
| U1 | Fix written (corrected by the twenty-ninth review: the dispatch failed open for a document it did not name — V2 — and records written before it stayed open, V3) | A configuration translation is recorded under the action whose readers are those of its original's own records (`actions::translation_update`): a menu's overlay under the new `menu.translation.update` (`menu.*` readers), the placements' overlay under the new `theme.placements.translation.update` (the placements' readers, below), every other one under `config.translation.update` (its originals' own records are read by every auditor). Every other configuration record was checked for the same pattern: `config.import` records document names only; `theme.placements.update` carried path conditions and the titles and texts of pieces shown to some roles only, so it is now readable by `paths.administer` or `placements.administer`; `plugin.settings` (any plugin setting value) by `plugin.administer`. Records written before this change keep their stored action (the hash chain covers it). | Admin `term_paths.rs` `attack_an_auditor_reads_no_translated_menu_title_and_no_private_file_name` (an `audit.view`-only reader, and readers with `paths.administer`, `menus.administer`, `media.administer`: the translated link title, the original title and the file name are read exactly by their readers, the records are `redacted` otherwise, and the translation is found by its target only by the menu's readers). Kernel `actions::tests::a_translation_is_read_by_the_readers_of_its_original`. Mutation M1 (a menu's translation recorded as `config.translation.update`) → the attack test fails ("auditor reading Rachat de Falcon Corp"). |
| U2 | Fix written | `media.upload` and `media.delete` are readable by `media.administer` only (outside the log a private file is shown to its owner and to `media.administer`; the log cannot tell the owner apart, so it shows them to the latter). `Readers::Addresses` is renamed `Readers::Holders`. With this, a reader holding `paths.administer` but not every class reads through `Searched::Except` (until now unreachable): the attack tests above and `attack_each_reader_reads_exactly_the_address_records_it_administers` go through it. | The same attack test. Mutation M2 (`media.*` back to every auditor) → fails ("auditor reading falcon-corp-term-sheet"). |
| U3 | Fix written (overstated: the twenty-ninth review's V1 found three listed reasons false — stage moves, schedules, tokens — and more reasons incomplete; corrected there) | `every_audit_action_is_classified_once` no longer checks prefixes: it holds the reviewed list of the actions every auditor reads (`READ_BY_EVERY_AUDITOR`), each with a one-line reason; every other action must name its readers; a new action, or one moved to every auditor, fails until it is put on the list deliberately; a listed name that is not an action fails too. The whole table was walked (every record site's target and summary): besides U1 and U2, `theme.placements.update` and `plugin.settings` were moved (U1 row). Left on the list pending the owner (U7): `listing.*`, and the email addresses in `user.*` and `mail.*`. Not moved, recorded: a `failed` record's error text (at most 200 characters) and a schedule run's outcome text are free text from an error message (ROADMAP open item). | Kernel `governance::audit::actions::tests::every_audit_action_is_classified_once`. Mutation M3 (`media.upload` back to every auditor, the list unchanged) → fails ("media.upload is read by every auditor but is not in the reviewed list"). |
| U4 | Fix written | The runner's wait for the gate begins one wait in the mutex's queue and keeps it across its once-a-second checks (`until_idle`: the wait pinned, `select!` against the check). | Kernel `follow_ups::tests::a_runner_waiting_for_the_gate_keeps_its_place_in_the_queue` (tokio's paused clock: two changes hand the gate to each other, each holding it 2.3 checks and queueing again before letting go; the runner must get it within six holds). Mutation M4 (a new wait begun at each check, the old shape) → fails ("the runner lost its place in the gate's queue and starved"). |
| U5 | Fix written (overstated: the deadline bounds when the last hook *begins*, not the hooks together, and the test did not go through the gate; twenty-ninth review V8) | `CHANGE_HOOKS_DEADLINE` (10 s): the change hooks together are bounded between two hooks — once it has passed, the next hook is not begun and the change fails and is rolled back; no hook is cancelled mid-statement. One hook statement that is slow without waiting for a lock is still not bounded (documented on `Changed`). | Kernel `governance::tests::change_hooks_past_their_deadline_fail_the_change_between_two_hooks`. Mutation M5 (the deadline check disabled) → fails. |
| U6 | Fix written (the watcher's wiring and the lease path were untested; twenty-ninth review V9) | A stopped carry-out (let go between batches: cancelled, lease lost, the application gone) returns `Ended::Stopped`; the job handler reports it as an error, so a cancelled run is recorded `cancelled` (a stopped one after a lost lease is not recorded as succeeded). A panic of the detached carry-out is logged through `tracing` by a watcher task that holds its `JoinHandle` and outlives the aborted handler. | Kernel `follow_ups::tests::a_cancelled_carry_out_job_finishes_its_batch_and_is_recorded_as_cancelled` (missing test 5, through the job system: the real `CarryOutFollowUps` handler, cancelled with `Jobs::cancel` while its first batch waits for the gate; the batch is finished whole, 5 are left, the job is `cancelled`). Mutations: M6 the handler reverted to the inline `follow_ups::carry_out` → fails; M7 the cancel path broken (`|| false` for `is_cancelled`) → fails; M8 a stop reported as done → fails. Kernel `a_detached_carry_outs_panic_is_logged_after_its_job_is_gone`; mutation M9 (the watcher does not log) → fails. `a_carry_out_stops_between_batches_once_let_go` now also asserts `Ended::Stopped`. Not covered: the lease-loss path itself (`Beat::Lost` aborts at once; it shares `is_cancelled` with the cancel tested here). |
| U7 | Recorded for the owner | Nothing decided: ROADMAP "Open items", "Owner decisions (twenty-eighth review U7)": listing records readable by every auditor; email addresses in `user.*` and `mail.*` readable by every auditor; unknown actions readable with `paths.administer` only. The current behaviour is kept. | — |
| Missing test 3 | Written | — | Kernel `governance::tests::the_bound_on_lock_waits_is_restored_after_the_change_hooks` (a test-only probe reads the transaction's bound after the hooks and the restore, before the commit). Mutation M10 (the restore deleted) → fails on PostgreSQL (`Some("10s")`). On SQLite it returns at once (no setting). |
| Missing test 4 | Written | — | Db `connection.rs` `a_scopes_bound_on_lock_waits_is_set_on_the_transaction_and_set_back` (bounding and setting back refused while a savepoint is open, allowed after; `None` reads the default inside the transaction). |
| Missing test 6 | Written | — | Db `connection.rs` `a_bounded_transaction_cancelled_mid_statement_leaves_no_bound` (a one-connection pool; the bounded statement waits on a row lock another connection holds, its task is aborted, the lock let go; the next use reads the default). Deterministic in its outcome (either the pool discards the connection or resets it); it was not run against the pre-T3 code. |
