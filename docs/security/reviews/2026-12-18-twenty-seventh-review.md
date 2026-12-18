# Twenty-seventh security review — 2026-12-18

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `d5ee717` with `git show`, `git log`, `git diff 71ff731 d5ee717`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the twenty-sixth review's S1–S8: merge `d5ee717` (`6d1bb15`, `6cd0852`). The status table appended to the twenty-sixth review, the ROADMAP lines, `ARCHITECTURE.md`, `PAGES.md`, code comments and commit messages were read as claims to test, not as evidence. Line numbers are at `d5ee717`. Paths are relative to `crates/` unless they start with `docs/` or `frontend/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, library or server behaviour that I did not observe.

---

## Summary

- **S1 holds for the families it names.** `governance::audit_log_for` (`kernel/src/governance/audit.rs:386`) blanks `target` and replaces `summary` for `paths.`, `redirect.` and `menu.` records, and the `q` search excludes those records' `target` in the same SQL filter that the count query uses (`:421`–`:443`), so neither the rows, the total nor the paging reveal a match. The admin page is the only caller (`admin/src/audit.rs:53`). The other reader of the table, `governance/plugins.rs:1350`, is an internal lookup that shows nothing to a person. The CLI only verifies the chain. I found no other door. The rule is a deny-list by action prefix, decided at read time, so it fails open for any future record that carries an address outside the three families (T1).
- **S2 is fixed for the carry-out's own waits.** PostgreSQL `SET LOCAL lock_timeout` and MySQL/MariaDB `innodb_lock_wait_timeout` are set on the base transaction before any savepoint (`db/src/db.rs:419`), every early return in `Governance::take` and the carry-outs rolls back explicitly, and the runner no longer cancels anything. Two doors still cancel inside an open transaction: the job system's abort paths for the scheduled carry-out (T3, recorded by the author) and the gate commit's change-hook timeout (T2).
- **S3 holds.** Attribution is decided by entity nesting depth in `paths::cause()` (`kernel/src/paths/mod.rs:414`). `entity_save` and `entity_delete` are the only plugin host functions that write, and both run inside `as_plugin`. I found no way for a plugin to be recorded as an account, or for an account to be recorded as a plugin. Work deferred to jobs is recorded as the system (T6).
- **S5 and S6 hold, with an overstatement each** (T5, T7).
- **Tests.** Four of the new or rewritten tests discriminate as claimed on the backends they name. The S1 test covers an `audit.view`-only reader and no other reader. The S2 test does not cover the MySQL session reset or the `follow` batch's bound. The two-instance test has no barrier, so whether it discriminates depends on scheduling (see Tests).

**Counts:** 0 High, 0 Medium, 3 Low (T1–T3), 5 Info (T4–T8).

---

## Findings

### T1 (Low; confirmed by reading). The redaction is a deny-list of three action prefixes, decided at read time: an address recorded under any other action is shown to every `audit.view` holder

- `governance/audit.rs:340` `ADDRESS_FAMILIES` lists `paths.`, `redirect.` and `menu.`. `audit_log_for` (`:386`) hides only records whose `action` starts with one of them. Every other action is shown whole, and its `target` stays searchable.
- Today, these are the record sites I checked for addresses: `paths/changes.rs` (alias, redirect, menu, pattern and settings records), `paths/follow_ups.rs:436`, `paths/generated.rs:743`, `editorial/schedule.rs:220`, `stages/items.rs:1058`, `config.import` (`governance/mod.rs:3399`, document names only), cache, mail and job actions (`governance/mod.rs:634`, `:661`, `:689`), and listings. I found no address of a hidden **item** outside the three families.
- I did find path data in another family. `listing.update` and `listing.delete` (`kernel/src/listings.rs:491`, `:519`) record the whole listing document as `before`/`after`, including the page path it claims (`claim_paths`, `:482`). That path is a route claim, not an item's address. It is shown to every `audit.view` holder, and it shows that path data in summaries is not confined to the three families.
- **Failure scenario.** A later change adds, for example, `stage.` records whose summary carries the item's current path, or a `paths`-related action under a new prefix such as `alias.`. Nothing fails. The record is listed and searchable by an `audit.view`-only reader. The S1 tests use only the three known families, so they would not notice.

**Fix at the invariant.** Decide visibility where the record is written, not by matching its name when it is read:

- Give each audit action constant its reader permissions (or a "carries addresses" flag) in one table that both the writer and `audit_log_for` use.
- Make an action absent from the table fail closed: redact it for readers without `paths.administer`.
- Add a unit test that enumerates every action constant (the two-step coverage test `governance/two_step.rs:693` already walks the families) and fails when one is unclassified.

### T2 (Low; suspected, sqlx and server behaviour). The gate commit still cancels its change hooks mid-statement with `tokio::time::timeout` inside the open transaction; the explicit rollback that follows cannot be sent until the cancelled statement finishes on the server

- `governance/mod.rs:1458`–`:1475` wraps the change hooks in `tokio::time::timeout(CHANGE_HOOK_LIMIT, …)` (10 s) and then calls `scope.rollback()` on failure.
- The transaction comes from `Governance::lock()` (`take(None)`, `:1725`), which sets **no** server-side bound.
- When the timeout fires during a statement, the statement keeps running or waiting on the server. sqlx must read the pending responses before the `ROLLBACK` can go out. So the "explicit" rollback waits for the cancelled statement, holding this process's `local` mutex (`_local` is dropped only after `rolled_back` returns). On PostgreSQL that wait is unbounded when the statement is waiting for a lock.
- The status table's "never left to whenever the connection is next used" is therefore true for the connection but not for the time it takes.
- **Practical reach today: nil.** The only registered change hook (`paths/follow_ups.rs:140`) is one insert with a fresh UUID key into `path_follow_ups`, which waits for no row lock. The hazard comes back with the first hook that updates a shared row.

**Fix at the invariant.** Bound the hooks' waits on the server, as S2 did for the carry-out: `SET LOCAL lock_timeout` (PostgreSQL) / `innodb_lock_wait_timeout` (MySQL) for the hooks, restored afterwards. Or drop the tokio timeout and document that hooks must not wait for locks, enforced by keeping `on_change` crate-private (it is) and reviewed per hook.

### T3 (Low; confirmed by reading for the code path, suspected for sqlx's pool behaviour). The scheduled carry-out can still be aborted inside a bounded transaction, and on MySQL/MariaDB that leaves the 30 s session bound on a pooled connection

**The door.** `CarryOutFollowUps` runs `follow_ups::carry_out` as a job handler (`paths/mod.rs:303`). The job queue aborts handler tasks:

- on lease loss (`jobs/src/queue.rs:974`);
- after the cancel grace (`:984`–`:988`);
- on a hung renewal or at shutdown (`stop_within`, `:1015`–`:1027`).

An abort drops the future at its current await point. That is the S2 cancellation, reached through the job system instead of `tokio::time::timeout`.

**The leak.** `BaseTx::MySql { bounded }` (`db/src/db.rs:95`) is reset only in `commit`/`rollback` (`:397`, `:407`). A dropped bounded transaction returns its connection to the pool with `innodb_lock_wait_timeout = 30` for the session.

**Severity.**

- The leaked value is always `CARRY_OUT_LIMIT` (30 s). It is the only limit used in production (`grep` of `carry_out_within`/`lock_within`; the 300 ms value is test-only). It is shorter than the server default of 50 s.
- An attacker cannot choose the value or cause the abort. Lease loss needs a database or heartbeat failure, and the cancel request is administrative.
- On that one connection, a later transaction (including a revocation through the gate) that waits more than 30 s for a row lock fails instead of waiting 50 s. That is a fail-closed error, not a silent drop: the gate's callers return the error and nothing is committed.
- **No pool-wide denial of service.** At most one connection per aborted carry-out is affected, and only its lock-wait ceiling changes.
- The author records this in the ROADMAP "Twenty-sixth review (rest)" line, and the record is accurate.

**Fix at the invariant.** Make the reset independent of the transaction's fate:

- Reset the session in the pool's `after_release`/`before_acquire` hook for MySQL (or run `SET SESSION innodb_lock_wait_timeout = DEFAULT` in `after_connect` and on each acquire).
- Or, on MariaDB, use `SET STATEMENT innodb_lock_wait_timeout = N FOR <statement>`, which cannot outlive the statement.
- Give the job handler a cooperative stop: check the cancel signal between batches, never mid-batch.

### T4 (Info; confirmed by reading). `ARCHITECTURE.md` overstates S2

`docs/ARCHITECTURE.md:1172`–`:1176` says every wait of a carry-out is bounded on the server and "never cancelled half way". Three cases contradict it:

- **The job system can still cancel half way (T3).** The ROADMAP rest line says so, and the architecture text does not.
- **SQLite's bound is at least the busy timeout.** `Db::begin_locked_within` (`db.rs:332`) makes one `BEGIN IMMEDIATE` try that waits up to `SQLITE_BUSY_TIMEOUT` (5 s), and `carry_out_follows` uses plain `begin_write` (5 s), so a 300 ms limit is about 5 s on SQLite. The ROADMAP rest line says so.
- **The pool's acquire wait (30 s, `db.rs:376`) is not a lock wait and is not bounded by `limit`.**

**Fix.** Align the paragraph with the ROADMAP rest line.

### T5 (Info; confirmed by reading). S5 "within a second when idle" excludes a runner waiting in `governance.idle()`, and a runner at work processes the whole backlog

- After a wake, the runner awaits `governance.idle()` (`follow_ups.rs:495`). That is an unbounded wait for this process's gate mutex, and the application is not checked during it. If a gate change in this process is itself waiting (unbounded `lock()`) for another instance's row lock, a runner whose application is gone stays parked until that change ends. It holds a `Governance` clone (and so the pool), not the context.
- `carry_out_follows` and `carry_out_evictions` loop while batches are full (`:317`, `:402`). A large backlog is many batches, each with its own 30 s bounds, all under one strong context. "Ends after the try under way" is true, but the try has no overall bound.

**Fix.** Wait for idle with `tokio::time::timeout(RUNNER_CHECK, …)` in a loop that re-checks `weak.upgrade()`. Re-check the application between batches.

### T6 (Info; confirmed by reading). S3 attribution boundaries that are not recorded

- **Deferred work is the system's.** A plugin's or an account's term save that queues `paths.follow_term` or `paths.regenerate` has its descendants' evictions recorded inside `paths.alias.follow` as `Actor::system()` (`paths/generated.rs:743`). That is not a misattribution to an account, but the cause is lost.
- **A plugin's `save_unattended` on a staged item** (`host.rs:378`) writes no address. The later approval is recorded as the approving editor, which is correct, but the plugin is then not named at all.
- **A plugin `before_save`-style handler that rewrites the title** of an account's own save changes the address inside the account's operation at the account's depth. The eviction is recorded as the account (`by`), not the plugin.
- **I found no forgery path.** `by_plugin` comes only from the `PLUGIN` task-local, which only `as_plugin` sets, and only `host.rs:345` and `:421` call it. The pending row's fields remain under the runtime role's control (S4, recorded).

**Fix.** Document the three cases next to the S3 paragraph in `ARCHITECTURE.md`. Optionally, carry `by`/`by_plugin` into the `FollowTerm` job payload.

### T7 (Info; confirmed by reading). A redacted record is not marked as redacted

- `audit_log_for` sets `target = ""` and `summary = {"redacted": true}` (`audit.rs:395`–`:396`). The page contract (`docs/PAGES.md`) has no entry-level flag. `frontend/src/pages/Admin/Audit/Index.tsx:130` renders the empty target as blank, so a reader cannot tell "hidden from you" from "recorded without a target".
- This does not weaken chain verification, which reads the stored rows (`verify_on`, `audit.rs:477`). A stored summary that happens to equal `{"redacted": true}` cannot be told apart either.

**Fix.** Add `redacted: bool` to `AuditEntry` and render a localised "hidden" marker.

### T8 (Info; confirmed by reading). Two clocks in one eviction record; SQLite precision

- An eviction record's summary `at` now comes from the database clock (`created_at`, `follow_ups.rs:434`). The record's own `at` comes from `Timestamp::now()` (`governance/audit.rs:230`, the application clock). With skewed clocks, `summary.at` can be later than the record's `at`. That is harmless, but worth one sentence where `ARCHITECTURE.md` says to read by `at`.
- SQLite's `strftime('%…%f')` gives milliseconds, padded to the 27-character text form with `000`. Ordering stays correct (ties fall back to the UUIDv7 `id`).
- PostgreSQL `clock_timestamp()` into `TIMESTAMPTZ` and MySQL `UTC_TIMESTAMP(6)` into `DATETIME(6)` (session `time_zone='+00:00'`) are consistent with `Timestamp`.
- The SQL is static strings, guarded by a compile-time assertion on `STUCK_AFTER`. No value is formatted in.

### Checked and found sound

- **Search and count.** For hidden families the `q` filter is `instr(actor_name) OR (instr(target) AND NOT starts_with(action, family)…)`. The same filter feeds `select` and `count` (`audit.rs:440`–`:443`). The summary is never searched. The action filter accepts only the 15 listed families (`admin/src/audit.rs:57`). Ordering is by `at` and `id` (UUIDv7), which reveal only time. A NULL `action` makes the exclusion NULL, so the row is excluded (fail closed).
- **Permission per family.** `redirects.administer` unlocks `paths.` records, and `menus.administer` unlocks only `menu.` records, which matches the twenty-sixth review's accepted rule (holders already list those addresses in their own pages).
- **Bound statements.** PostgreSQL `'{n}ms'` with `max(1)`, so `0` (no limit) cannot be produced. MySQL `div_ceil(1000).max(1)`, so sub-second limits round up to 1 s. Both are formatted from an integer, so there is no injection. `SET LOCAL` runs on the base transaction before the first savepoint, so no savepoint rollback can undo it.
- **Early returns.** `Scope::begin_within` rolls back when the bound fails (`scope.rs:80`). `Governance::take` rolls back on a failed lock row or `declare` (`governance/mod.rs:1773`). `carry_out_follows` rolls back on `None` and on error (`follow_ups.rs:326`, `:338`). `carry_out_evictions` calls `RecordLock::abandon` (`:415`). `follow_term` abandons on a failed record (`generated.rs:753`). `abandon` drops `_local` only after the rollback.
- **No security write is dropped.** Only the carry-out uses the bounded path. Revocations and every other gate change use the unbounded `lock()`. A failed carry-out keeps its rows: the runner retries five times, then the minutely job and the next start take over. Visibility never depends on the carry-out (twenty-sixth review S8).
- **No cache flush or epoch bump is bypassed.** `lock_within` returns the same `GovernanceLock`. `RecordLock::release` still goes through `commit(false)`, and the authority path (`commit(true)`) still invalidates and bumps the epoch inside the transaction, now inside `prepared`, with the same order.
- **Tripwire.** `Scope::begin_within` is counted as `Scope::begin` both by the token scanner and by the syntax visitor (`kernel/tests/scope_begin.rs:75`, `:116`). Its only kernel caller is `Governance::take`. `Scope::begin` itself delegates to it inside `corlith-db`, outside the scanned tree. No second way to open a scope was added.

### Rules

- No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` in `71ff731..d5ee717`. Every new `expect` is in `#[cfg(test)]` or `tests/`. The new non-test `unwrap_or_default` calls are on JSON strings and are not panics.
- None of the prohibited terms were added.
- `6d1bb15`, `6cd0852` and `d5ee717` carry DCO sign-off and no AI attribution or session trailer.

---

## Tests

| Test | Assessment |
|---|---|
| `attack_an_auditor_finds_no_address_by_any_column_or_search` | Discriminates for an `audit.view`-only reader: every column, every page, every family filter, searches with counts. **Does not cover partial readers.** No reader holds only `menus.administer` or only `redirects.administer`. A mutation that lets `menus.administer` unlock `paths.` and `redirect.` records, or drops `REDIRECTS_ADMINISTER` from the `redirect.` readers, passes every test. Uses only the three known families (T1). |
| `attack_an_auditor_without_path_rights_reads_no_listed_paths` (extended) | Discriminates for the redirect's `target`. |
| `a_carry_out_held_back_by_another_instance_gives_up_and_holds_nothing` | Discriminates on PostgreSQL, MySQL and MariaDB for the gate's row-lock waiter (`lock_waiters`), and on SQLite for nothing beyond "gives up and keeps the row", as recorded. **It does not prove that the bound stays inside its transaction.** Mutations that pass it: PostgreSQL `SET` instead of `SET LOCAL`; the MySQL `unbound()` reset removed. No later transaction on the same pooled connection is inspected. It also never exercises the `follow` batch's bound (`follow_batch`, `follow_ups.rs:355`), only the eviction path. |
| `two_instances_carrying_out_at_once_audit_each_eviction_once` | Two applications with separate gate mutexes, so it can reach the database-level re-read. **Timing-dependent.** No barrier makes both carry-outs read `waiting` before either takes the gate. If the first finishes its batch before the second's outside read, the second returns without taking the gate, and the "read before the gate" mutation would not fire. The author reports the mutation failing on all four backends. I cannot confirm that it does so reliably. Add a barrier, for example a test hook between the outside read and `lock_for_records_within`. |
| `the_runner_ends_soon_after_its_application_is_gone` | The idle half discriminates (the `PERIOD` mutation exceeds the 11 s bound). The busy half would also pass on the pre-fix code, so it shows only that the runner ends after its try. It depends on `drop(one)` releasing every strong context, which I could not confirm by reading. It does not cover a runner parked in `governance.idle()` (T5). |
| `attack_a_plugins_save_inside_an_accounts_save_is_not_audited_as_the_account` | Discriminates for the host function's scope (`by_plugin`, `by: null`, `within`). It calls `KernelHost::entity_save` from a native hook, not through the WebAssembly runtime. `by_plugin` does not depend on that, because the scope is set inside the host function. `within` depends on task-locals reaching the host call through the runtime, which is untested. |
| `an_eviction_is_audited_as_the_account_that_caused_it` (extended) | Its `by_plugin` row is a hand-written summary. It covers the summary-to-actor mapping only. |
| `a_follow_up_waiting_too_long_is_listed_as_stuck` (extended) | Discriminates for `more` and "at least". It does not discriminate on the clock source, as recorded. |
| `scope_begin` tripwire | Sound. The new shapes are in the scanner's self-test. |

## Record accuracy

- **Twenty-sixth review status table, S1.** "No export or web API reads the table": confirmed by searching every reader of `AUDIT_TABLE`, `audit_log` and `AuditEntry`. The remark that existing redirect records are covered by the rule is accurate.
- **S2, "rolled back explicitly … never left to whenever the connection is next used".** True of the connection. For the change-hook timeout, the rollback still waits for the cancelled statement (T2). "The scheduled job now carries out under the same bound" is true, but it can still be aborted mid-batch by the job system (T3). The ROADMAP rest line records that, and `ARCHITECTURE.md` does not (T4).
- **S5, "ends within a second when idle".** True only while it waits for a wake, not while it waits in `idle()` (T5). Same in the ROADMAP S5 line.
- **ROADMAP "Twenty-sixth review (rest)".** Accurate and complete for T3, the SQLite bound and the untested clock source. It should add T2 and T5.
- **Runs.** The status table reports 1,927 tests per backend. I did not run anything and cannot confirm it.
- **Twenty-fifth review corrections.** The rewritten R3, R5 and R8 rows describe the twenty-sixth review's findings accurately.

## Missing tests

1. **S1 permission matrix:** readers with only `menus.administer` and only `redirects.administer`, checking each family's `target`, `summary` and search counts.
2. **S1 fail-closed:** a unit test that every audit action constant is classified (T1).
3. **S2 containment:**
   - PostgreSQL: after a bounded gate, a new transaction on the same connection shows `SHOW lock_timeout` at the default.
   - MySQL/MariaDB: `SELECT @@SESSION.innodb_lock_wait_timeout` on the next acquire equals `@@GLOBAL`.
   - Both: after a bounded transaction commits, after it rolls back, and after it is dropped (the last one documents T3).
4. **S2 `follow` batch:** a `follow` batch held back by another instance's lock on the job queue's rows gives up within its bound and keeps the row.
5. **Two-instance carry-out:** a deterministic barrier.
6. **S5:** a runner parked in `idle()` behind a gate change waiting on another instance.

## Verdicts

| ID | Verdict | Notes |
|---|---|---|
| S1 | **Fixed for the named families** (by reading) | Correct per record, column, search, count and paging. Deny-list design fails open for new families (T1). Partial-permission readers untested. |
| S2 | **Fixed for the carry-out's own waits** (by reading; server behaviour **cannot be confirmed without running**) | Job-system aborts (T3) and the change-hook timeout (T2) still cancel inside open transactions. MySQL session leak bounded and recorded. |
| S3 | **Fixed** | No forgery or escape found. Deferred and staged cases unrecorded (T6). |
| S4 | **Recorded** | Accurate. |
| S5 | **Fixed for the waiting runner** | Overstated for a runner in `idle()` and for a long backlog (T5). |
| S6 | **Fixed** | Clock source untested, as recorded. Two clocks in one record (T8). |
| S7, S8 | **Recorded** | — |

## Go / no-go for adding this tree to the public main branch

**Go, with conditions. Nothing was executed for this review: no build, test, migration or mutation run.** I found no High or Medium issue, and no way for an `audit.view`-only reader to obtain an address from the three families.

- Correct `ARCHITECTURE.md` on S2 (T4). Add T2 and T5 to the ROADMAP "Twenty-sixth review (rest)" line.
- Record T1 (fail-open classification) as an open item, or make the classification fail closed before more audited actions are added.
- Add the S1 permission-matrix test and the S2 containment test (missing tests 1 and 3), or record them as open items.

**What I could not determine by reading alone:**

- sqlx 0.9's behaviour when a cancelled statement is followed by `ROLLBACK` (T2), and when a dropped MySQL transaction's connection is returned to the pool (T3).
- Whether `drop(App)` releases every strong `AppContext`, which the runner test relies on.
- Whether the WebAssembly runtime runs host calls in the calling task (`within`).
- Whether the two-instance test interleaves reliably.
- Whether the reported runs took place.

---

## Status of the findings (fix pass, 2026-12-18)

Written by the fix pass, not by the reviewer: **written, awaiting independent verification**. "Seen failing" means the test failed against the code before the fix, or against that code's mechanism put back as a mutation; each mutation was undone afterwards and the tree checked against the fixed one. Mutations were run on the databases named in the row; the tests themselves ran on all four (see Runs).

| ID | Status | What changed | Test, and mutation record |
|---|---|---|---|
| T1 | Fix written | Every audit action is one constant of one table, `governance::actions` (`kernel/src/governance/audit/actions.rs`), each with its readers (`Readers::Auditors`, or `Readers::Addresses(permissions)`). `GovernanceLock::record`, `RecordLock::record` and every `run_*_action` take an `AuditAction`, which only that table can make (private fields), so nothing can be recorded under an unclassified action; the modules' own constants are aliases of the table's. `audit_log_for` looks each stored action up in the table; a name the table does not know (one since retired, or written outside the application) is hidden from every reader without `paths.administer` (`UNCLASSIFIED_READERS`): visibility fails closed. The search looks into the targets of the actions the reader may read only (`action IN (…)` when unknown actions are hidden from the reader, `NOT IN (…)` otherwise), in the filter the count shares. **`listing.*` decision:** readable by every `audit.view` holder — the summary is the listing's definition, and the paths in it are routes the listing answers for every visitor once saved, not an item's address; recorded in `ARCHITECTURE.md` and the table's documentation. | Kernel `governance::audit::actions::tests::every_audit_action_is_classified_once` (walks `ALL`, which the table's macro generates from every constant: unique names, every `paths.`/`redirect.`/`menu.` action classified as carrying addresses and readable by `paths.administer`, unknown names fail closed). Admin `term_paths.rs` `attack_each_reader_reads_exactly_the_address_records_it_administers` (missing tests 1 and 2: `audit.view` alone, + `paths.administer`, + `redirects.administer`, + `menus.administer`, against the `redirect.`, `paths.` and `menu.` records and a record stored under an unknown action: `redacted`, `target`, `summary`, the listing and the searches with counts). Not run against the pre-fix tree; the pre-fix rule for unknown actions was put back as mutation M1. Mutations, PostgreSQL: M1 an unknown action readable by every auditor (the old fail-open) → the matrix test fails; M2 `menus.administer` added to the path readers → fails; M3 `redirects.administer` dropped from the path readers → fails; M4 the `redacted` flag not set → both S1 tests fail; M5 the search not restricted → both S1 tests fail. |
| T2 | Fix written | The gate's commit no longer wraps its change hooks in `tokio::time::timeout`. Before the hooks it bounds the transaction's lock waits on the server (`Scope::bound_lock_waits(Some(CHANGE_HOOK_LIMIT))`, or the lock's own tighter bound), and afterwards sets the transaction's own bound back (`None`: the server's default; or the bound it was taken with). A hook's statement that waits too long fails on the server, the change rolls back explicitly, and nothing is left running. `Scope::bound_lock_waits` runs on the transaction itself and refuses while a savepoint is open (a savepoint rollback could undo it). Nothing bounds a hook statement that is slow without waiting for a lock (documented on `Changed`). | Kernel `paths::follow_ups::tests::a_change_hook_held_back_by_a_lock_fails_the_change_and_leaves_nothing` (a hook updates a row another connection holds locked; the change fails within the bound, no statement of the database waits on the server afterwards, the next change through the gate completes). Seen failing on PostgreSQL and MySQL with the pre-fix timer put back ("the change waited behind its hook past the hooks' bound", 20 s). Mutation K5 (the server bound removed, no timer) → fails on PostgreSQL. SQLite: the gate holds the one write lock, so a hook waits for nothing; the test only checks the hook runs. **Not covered by this row's test** (twenty-eighth review): the restore of the transaction's own bound after the hooks (deleting it passed every test) and `Scope::bound_lock_waits(None)` and its refusal inside a savepoint; tests for both were added in the twenty-eighth review's fix pass (see its status table). |
| T3 | Fix written | **The session leak:** MySQL/MariaDB connections are handed out by the pool only after `SET SESSION innodb_lock_wait_timeout = DEFAULT` (`before_acquire`; it replaces the pool's ping as the liveness check, so it costs no extra round trip), so a bound never outlives its use however the transaction ended; the per-transaction `bounded` flag and its reset at commit and rollback are gone (one mechanism). PostgreSQL keeps `SET LOCAL`. **The abort:** the scheduled job's carry-out (`follow_ups::carry_out_detached`) runs in a task of its own that the job system's abort does not reach; it holds the application only for each batch (a weak handle otherwise), and once the job is stopped (cancel or lost lease through `JobContext::is_cancelled`, or the handler dropped — timeout, release, shutdown — through a drop flag) or the application is gone, it finishes the batch under way and begins no other. | Db `connection.rs` `a_bound_on_lock_waits_ends_with_its_transaction` (missing test 3: a one-connection pool; after a bounded transaction commits, rolls back or is dropped, and after a bounded scope commits or is dropped, the next use of the connection reads the server's default). Seen failing on MySQL against the pre-fix `db.rs`/`scope.rs` ("outlived a transaction ended by drop": 3 against 50); passed on PostgreSQL there (already `SET LOCAL`). Mutations: K6 PostgreSQL `SET` instead of `SET LOCAL` → fails on PostgreSQL; K7 the pool's reset replaced by a plain `SELECT 1` → fails on MySQL. Kernel `a_stopped_job_finishes_the_batch_under_way_and_begins_no_other` (205 evictions; the job's carry-out waits for another instance's gate inside its first batch — given a second to get there, since the server's view of lock waiters on MySQL did not show this wait reliably; the job task is aborted; once the gate is free exactly 200 are audited and 5 wait). Mutation K1 (the carry-out run in the job's own task, as before) → fails on PostgreSQL, MySQL and SQLite ("the batch under way was dropped with the job"). **Not covered by this row's tests** (twenty-eighth review): the test calls `carry_out_detached` directly, so neither the job handler's wiring nor the cancel and lease-loss path (`is_cancelled`) was tested, and a stopped run was recorded as succeeded; a test through the job system was added in the twenty-eighth review's fix pass (see its status table). |
| T4 | Fixed in the documentation | `ARCHITECTURE.md` now says: lock waits bounded on the server (PostgreSQL `SET LOCAL`; MySQL/MariaDB the session's value, set back by the pool), SQLite one try waits up to the busy timeout whatever the bound, the pool's acquire wait (30 s) is no lock wait, and nothing cancels a carry-out inside a transaction (batch by batch, stopping only between batches). The `CARRY_OUT_LIMIT` documentation says the same. | — |
| T5 | Fix written | The runner waits for the gate with `gate_idle`: `governance.idle()` under a one-second timeout in a loop that upgrades the weak application each time, holding the gate's handle, not the application. A carry-out takes the application before each batch through `carry_out_while(limit, hold)` and lets it go after it; the runner's `hold` is `weak.upgrade()`, so it stops between batches once the application is gone, and ends. | Kernel `the_runner_ends_soon_after_its_application_is_gone` rewritten: the busy half is replaced by a runner parked in `idle()` behind a change of its own instance that waits for the other instance's gate (missing test 6). Mutation K2 (the unbounded `idle()` put back) → fails on PostgreSQL. Kernel `a_carry_out_stops_between_batches_once_let_go` (205 evictions, the application given for one batch: 200 audited, 5 wait). Mutation K3 (the application taken once per kind instead of per batch) → fails on PostgreSQL (205 against 200). |
| T6 | Recorded | `ARCHITECTURE.md` records the three boundaries: deferred work is the system's, a plugin's unattended save of a staged item is not named, a plugin handler's title change inside an account's save is the account's. The plugin cause is **not** carried into `paths.follow_term` / `paths.regenerate`: such a job is unique per term or set, so saves by several actors while it waits are carried out by one job and one cause cannot be named truthfully. Not done for held changes either. Both are an open item in `ROADMAP.md`. | — |
| T7 | Fix written | `AuditEntry.redacted` (`true` only for a record hidden from this reader, whose `target` is then `""` and `summary` `null`); the page contract (`PAGES.md`, `contract.ts`) and `Admin/Audit/Index` show "Hidden" in the target column and a localised sentence instead of the details (English and French catalogues). | Admin tests above (`redacted` checked per reader; M4). Vitest `audit.test.tsx` "marks a record hidden from the reader, unlike one recorded without a target". |
| T8 | Documented | Two clocks kept on purpose: the summary's `at` is the event's time by the database's clock (what every instance shares, S6); the record's own `at` is when it was written, by the writing instance's clock, like every audit record (one rule for the whole log). `ARCHITECTURE.md` says so and that the summary's `at` may read later than the record's. | — |
| Tests | Rewritten | The carry-out tests now build their applications without the application's own runner (`AppBuilder::without_follow_up_runner`, test-only): in a full parallel run on MySQL the runner, woken by what the build recorded, took the tests' rows and waited for the gate, so the server showed a waiter the test did not make (this also affected the twenty-sixth review's `a_carry_out_held_back_by_another_instance_gives_up_and_holds_nothing`). The T2 test's hook acts only on the test's own change. Two-instance carry-out: a barrier (a test-only task-local, `between_read_and_gate`, between the outside read and taking the gate) makes both instances read the rows before either takes the gate. Mutation K4 (the rows read before the gate used under it) → fails on PostgreSQL and MySQL (2 records against 1), every run. Plugin attribution through the WebAssembly runtime: **not done** — no example guest saves an existing item by key (the hostile guest's `entity_save` creates a new item titled "pwned", which has no old address to push out), so the scenario needs a new fixture behaviour; recorded as an open item. Missing test 4 (`follow` batch held back by another instance's lock on the job queue's rows) not written. | |

**Earlier rows corrected.** The twenty-sixth review's status table has a "Corrections from the twenty-seventh review" note under it (S1, S2, S5 and the tests row), and the ROADMAP lines of the twenty-sixth review are marked where they overstated.

**Runs, after the last change.** `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean. `cargo test --no-fail-fast --all-features` of corlith-db, -paths, -entity, -jobs, -http, -kernel, -admin, -api and -cli, one full run per backend: PostgreSQL, MySQL, MariaDB and SQLite each 1,489 passed, 0 failed, 4 ignored (the twenty-sixth pass's 1,927 included corlith-plugin, not run here). corlith-i18n: 33 passed (no database). Frontend: Vitest 93 files, 859 tests passed, branch coverage 91.86 % overall (`Admin/Audit` 88 %: its uncovered branches predate this pass), `tsc --noEmit` and ESLint clean; `cargo xtask catalogues` run. Mutations as listed in the rows (M1–M5 on PostgreSQL; K1 on PostgreSQL, MySQL and SQLite; K2, K3, K5, K6 on PostgreSQL; K4 on PostgreSQL and MySQL; K7 on MySQL), not on every backend. Not run: Playwright, fuzz targets, workflows, the other crates' tests, MariaDB mutations, the matrix test against the pre-fix tree (M1 stands in for it).
