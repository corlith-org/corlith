# Twenty-sixth security review — 2026-12-18

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `4bf6ef4` with `git show`, `git diff 6d6dfa5 4bf6ef4`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the twenty-fifth review's R1–R9: merge `4bf6ef4` (`aeab802`, `e74df4b`). The status table, the ROADMAP lines, code comments and commit messages were read as claims to test, not as evidence. Line numbers are at `4bf6ef4`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, library or backend behaviour that I did not observe.

---

## Summary

- **R1 is fixed at the invariant**, within its documented boundary. The key is `corlith_auth::Principal` (user, roles, permissions, admin flag), the decision name, the operation, the target's type, subtype, owner and published flag, the language, and the whole `Entity` by derived `PartialEq`. No hash is involved, so there are no collisions. A difference in field order or number form can only cause a miss, never a false hit. `decide_item` takes the `corlith_auth` principal, so the origin, bearer and step-up state cannot influence it. The cache is task-local and is dropped on unwind. `deciding_once_for_tests` is behind a feature that only `[dev-dependencies]` enable, and the Dockerfile builds `--package corlith-cli` without features.
- **R2 and R4 hold.**
- **R8 is incomplete (S1).** `redirect.create`, `redirect.update` and `redirect.delete` records use the redirect's **source path** as their audit `target`. That column is neither redacted nor excluded from the `q` search.
- **R5 introduces cancellation at arbitrary await points (S2, suspected).** That includes cancelling inside open transactions and inside the gate's row-lock wait. The only test cancels before any transaction is open.
- **R3's attribution (S3).** It ignores entity-hook depth, so a plugin's host save inside a user's save is audited as that user. It also reads the actor from the mutable pending row (Info).

**Counts:** 0 High, 0 Medium, 2 Low-Medium (S1, S2), 1 Low (S3), 5 Info (S4–S8).

---

## Findings

### S1 (Low-Medium; confirmed by reading). R8 redacts the summary but not the target: redirect records name their source path in `target`, listed and searchable

- `paths/changes.rs:242` (`redirect.create`/`redirect.update`) and `:264` (`redirect.delete`) record `Target::of("redirect", saved.source)`. The audit `target` column is the redirect's source path.
- `admin/src/audit.rs:47` `redact_paths` replaces only `entry.summary`. `target` is still sent in `Admin/Audit/Index`'s props.
- `governance/audit.rs:355` searches `q` as a substring of `target`. Search works as an oracle as well, although the value is already shown.

**Scenario.** An administrator adds a redirect from `/acquisition-of-falcon-corp` (a hidden, embargoed item's old address) to `/news`. A user holding only `admin.access` and `audit.view` opens `/admin/audit?action=redirect.` and reads the path in the target column. This is the class R8 meant to close.

**Related (Info).**

- `menu.*` summaries carry link paths (a menu may link to an item's path) and are not redacted.
- `paths.alias.evict` still shows the actor and the evicted item's id as target. That is the same as before.

**Fix at the invariant.** Decide redaction per record, covering both summary and target: every field that may carry a path. The simplest option is to record redirects by id (`Target::of("redirect", id)`) with the source only in the summary. Also redact or search-exclude the `target` of path families for such readers. Add the case to `attack_an_auditor_without_path_rights_reads_no_listed_paths`: create a manual redirect, then assert that the `target` and a `q=` search reveal nothing.

**On the rule.** "Neither `paths.administer` nor `redirects.administer`" is defensible: those holders can already list every alias and redirect in their own pages. A rule based on viewing hidden content would be stricter but no more correct. Keep it, and apply it to every column.

### S2 (Low-Medium; suspected, cancellation and library behaviour). `carry_out_within` cancels the carry-out at any await point, including inside open transactions and the gate's row-lock wait. The test never exercises that

`paths/follow_ups.rs:154` wraps `carry_out` in `tokio::time::timeout`. When the limit passes, the future is dropped wherever it is:

- in `carry_out_follows` after `begin_write` (`:258` onwards), with the write transaction open;
- in `Governance::lock` (`governance/mod.rs:1695`) after `Scope::begin`, **while its `UPDATE governance_lock … WHERE id = 1` waits for another instance's row lock**. That is exactly the case R5 targets.

**Atomicity holds.** Each batch commits or rolls back whole, so the claim "nothing done is lost" is right. **When the abandoned transaction and lock wait are released is not shown.**

- `Scope::drop` (`db/src/scope.rs:128`) only takes the transaction "if it can". Its own comment says that with a statement in flight "the transaction goes when the last handle does".
- `carry_out_follows` explicitly calls `tx.rollback()` before returning an error (`:280`, `:286`). Its comment says why: a dropped transaction is "released … when the connection is next used (SQLite has one writer)".
- The timeout bypasses those explicit rollbacks. On PostgreSQL the abandoned `UPDATE` stays in the row-lock queue. Once it acquires the lock, the transaction stays open until sqlx's return-to-pool ping or the next use of that pooled connection flushes the rollback. No `lock_timeout` is configured. In the worst case, every later gate user (including revocations) on every instance waits behind a connection nobody is using.
- On SQLite, a dropped write transaction may hold the single writer until that connection is reused.

I did not verify sqlx 0.9.1's return-to-pool behaviour. If it pings and flushes promptly, the window is short.

**Test gap (confirmed by reading).** `a_carry_out_held_back_gives_up_in_time_and_loses_nothing` holds the gate with `ctx.governance.lock()` **in the same process**. `Governance::lock` takes the in-process `local` mutex first (`governance/mod.rs:1696`), so the cancelled carry-out never opens a transaction or reaches the row lock. The test shows only that waiting on a tokio mutex is cancel-safe.

**Starvation (no new finding).** Progress is kept per committed batch, and the scheduled job runs without the limit. A gate held for more than 30 s by another instance starves the runner but not the job, and the rows age into `stuck`.

**Fix at the invariant.**

- Bound the waits, not the future. Use a server-side `lock_timeout` / `innodb_lock_wait_timeout` (or `SELECT … FOR UPDATE NOWAIT` plus retry) on the gate's row-lock statement, and SQLite's `busy_timeout`, so that a give-up is an ordinary error with an explicit rollback.
- Or, if the timeout stays, make it cancel only before `lock()`/`begin_write` returns. For example, apply the timeout to acquiring the gate and the transaction, then run the batch to completion.
- Add a two-process (or two-pool) test on PostgreSQL. Instance B holds the gate's row lock while A's carry-out times out. After B releases, a gate change by a third party must complete within a second.

### S3 (Low; confirmed by reading for the code path, suspected for which hooks trigger it). The eviction is attributed to the outermost entity operation's account at any depth, including a plugin's own save

- `text::acting_account` (`text.rs:265`) returns the `AUTHOR` task-local's principal at any depth. In contrast, `current_author` (`:256`) deliberately accepts only `depth + 1`: "only the operation started there … is theirs, not saves its hook handlers make".
- The plugin host's `entity_save` (`host.rs:337`) writes through `entities.update`/`create` with the plugin's meta and sets no author scope. Plugin calls run as async wasmtime calls in the same future, so they inherit the task-locals.

**Scenario.** User U saves an article. A plugin's `entity.after_save` handler saves another item whose new title pushes an address out of that item's history. That plugin-caused `paths.alias.evict` record is written as U (`actor_kind = user`, `actor_id = U`). Similarly, a kernel hook handler's nested save is attributed to U. That is arguably correct ("caused by"), but it differs from the text-format rule.

I found no way for an editor to make an administrator appear as the actor. Attribution comes only from the current task's own scopes. The runner and jobs run in separate tasks, which fall back to `system`.

**Fix.** Use the depth-limited author, or record the plugin when the write is under a plugin host call (`Actor::plugin`). Write `by` with its kind (`user` or `plugin`), not as a bare account id.

### S4 (Info; confirmed by reading). The eviction's actor is read back from the pending, mutable row

`eviction_actor` (`paths/follow_ups.rs:301`) trusts `summary.by` from `path_follow_ups`. Under the fourth review's F6 model, the hardened runtime role can change that row and so choose the actor, which can be any account. It can already insert audit records itself, so this adds no capability. The ROADMAP's owner-decision line covers deleting pending rows. It should also say that the actor, `at` and `evicted` of a pending record are under the same control.

### S5 (Info; confirmed by reading). R5's "the runner ends within a minute"

- The runner checks for its application only between wakes (`:375`).
- A run in progress can take up to `RUNNER_ATTEMPTS × CARRY_OUT_LIMIT` plus pauses, about 2.5 minutes, holding the context strongly for up to 30 s at a time.
- "Within a minute" holds only for an idle runner. The ROADMAP line states it unqualified, and nothing tests it.

### S6 (Info). Stuck listing

`stuck` (`:202`) compares the application clock with `created_at`, which each instance's own clock writes. Instances with skewed clocks give false positives or misses. The count is capped at `BATCH` (200), and `check-paths` prints that capped number as the total.

Errors are logged only after a failed try. When a recorded follow-up is never tried (the recording process died, no workers), nothing logs until the next start, and that start carries it out. An attacker cannot keep a row "fresh": `created_at` is never refreshed, and creating new rows does not hide old ones (oldest first). Flooding `check-paths` is bounded by `BATCH`.

### S7 (Info; confirmed by reading). R1 boundary and cost

- What a decision reads outside its inputs is still read once per request: the time, other tables (for example a hook that counts an item's translations), and plugin state. This is documented on `Decided`.
- Inside the three scopes, a translation `PUT` that adds a translation and is then asked a hook question that depends on the translation count would get the pre-save answer. I found no such check today.
- Cost: every in-scope `once` call clones the entity (up to the request body limit) and scans a `Vec` linearly. With a handful of decisions per request this is negligible against JSON parsing, and comparison fails early on the principal and identifiers. It is not a practical denial of service.

### S8 (Info; confirmed by reading). The term-paths helper wait hides no production race

`topics` now waits until the set creation's `follow` row is carried out. The window it closes is from that gate change's commit until the runner enqueues `FollowTerm` for the set, normally under a second. If the pattern is changed inside that window, the follow job is queued by the earlier follow-up instead of the later one.

In production this is harmless:

- `FollowTerm` reads its state when it runs and calls `release_unique_key` first (`paths/mod.rs:294`), so a change after it starts queues a new job.
- Visibility never depends on the regeneration. `sources_public` decides on every answer.
- The anonymous-page cache is keyed by decision epoch, and a gate change moves the epoch at commit.
- With a job quota of 1, an early queued job fills the quota. Later changes deduplicate against it or leave their `follow` row waiting, which fails closed.

The helper matches the tests' premise. It does not weaken an assertion.

### Rules

- No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` in `6d6dfa5..4bf6ef4`. All new `expect`s are inside `#[cfg(test)]` or `tests/`.
- No Drupal terms were added.
- Commits `aeab802`, `e74df4b` and `4bf6ef4` carry DCO sign-off and no AI attribution or session trailer.

---

## Tests

| Test | Assessment |
|---|---|
| `attack_a_decision_on_the_published_row_is_not_reused_for_its_unpublished_copy` | Discriminates on every backend (no backend-specific path). |
| `attack_unsaved_items_of_two_subtypes_are_decided_separately` | Discriminates. As recorded, it is held by the nil-id rule as well as by the subtype in the key, so each guard alone passes it. |
| `a_decision_is_made_again_after_the_item_changes_in_the_same_request` | Sound. The `status = false` copy half is the one that discriminates on the key. The retire half also changes the revision. |
| `a_decision_never_crosses_principals_or_tasks` | A property test, as recorded. |
| `a_follow_up_recorded_before_the_runner_starts_is_carried_out` | Discriminates. The old `timeout(ZERO, notified())` consumed the stored `notify_one` permit. The application's own runner is not woken by the test's `Wake`, and test apps have no workers. |
| `an_eviction_moves_no_decision_epoch_and_flushes_no_authority_cache` | Sound, with a control. |
| `an_eviction_is_audited_as_the_account_that_caused_it` | Covers the summary-to-actor mapping only. It does not cover where `by` comes from; `term_paths` does that. |
| `attack_every_address_the_cap_pushes_out_is_audited` (extended) | Sound for the form, an account's update and a raw save. No plugin or nested-hook case (S3). |
| `two_carry_outs_at_once_audit_each_eviction_once` | In one process the in-process `local` mutex serialises the two, so it never reaches the database-level re-read race. It does not discriminate for two instances on any backend. |
| `a_carry_out_held_back_gives_up_in_time_and_loses_nothing` | Cancels on the in-process mutex only. It never cancels a transaction or a row-lock wait (S2). |
| `a_follow_up_waiting_too_long_is_listed_as_stuck` | Sound. |
| `attack_an_auditor_without_path_rights_reads_no_listed_paths` | Discriminates for the summary. It misses the `target` of redirect records (S1). |

**Runs.** All of the above were run on SQLite only (status table "Runs"). The status table is honest about that. The ROADMAP line for the twenty-fifth review lists the tests but does not say that the pass ran on SQLite only. It should, next to R9's rest line.

## Verdicts

| ID | Verdict | Notes |
|---|---|---|
| R1 | **Fixed at the invariant** (by reading) | Complete for caller-supplied inputs. Outside inputs are documented (S7). Feature gating is sound for shipped builds. |
| R2 | **Fixed** | Test discriminates. |
| R3 | **Partly** | Attribution exists but ignores depth (S3) and is read from the mutable row (S4). Stuck rows are reported (S6). Append-only remains an owner decision. |
| R4 | **Fixed by construction** | `release` still runs the kernel change hooks; `paths.` is not a visibility action, so no follow-up is recorded. |
| R5 | **Partly** | The bound exists. Cancelling inside transactions and lock waits is unproven (S2). "Within a minute" is overstated (S5). Server-database behaviour **cannot tell without running**. |
| R6, R7 | **Documented** | Accurate. |
| R8 | **Partly** | Summaries are redacted; redirect `target` paths are not (S1). |
| R9 | **Corrected** | Accurate. Add "SQLite only" to the ROADMAP line. |

## Missing tests

1. S1: an `audit.view`-only reader and a manual redirect. Neither the `target` nor a `q=<path>` search may reveal the source path.
2. S2: two pools or processes on PostgreSQL and MySQL. One holds the gate row lock past the limit, and after the timeout a third party's gate change completes promptly. Also the SQLite equivalent: no writer is left blocked after a cancelled `carry_out_follows`.
3. S3: a plugin, or a kernel hook's nested save, evicting inside a user's save. The record names the plugin, or at least not the user.
4. S5: the runner task ends after its application is dropped (`JoinHandle` finished within `PERIOD` plus a small margin).
5. Still open: two processes carrying out the same `evict` rows on PostgreSQL and MySQL, a `follow` carry-out under a persistent enqueue failure, and the earlier reviews' open items.

## Go / no-go for publishing this tree

**Go, with conditions. Nothing was executed for this review: no build, test, migration or mutation run.** I found no High or Medium issue.

- Fix S1 (redirect source paths in the audit `target`) or record it in ROADMAP "Open items" before publishing. R8 is claimed fixed and is not, for that column.
- Record S2 as an open item and run the server-database suites. Prefer bounding the lock wait over cancelling the future.
- Record S3 and S5, and add "SQLite only" to the twenty-fifth review's ROADMAP line.

---

## Status of the findings (fix pass, 2026-12-18)

Written by the fix pass, not by the reviewer: **written, awaiting independent verification**. "Seen failing" means the test failed against the code before the fix, or against that code's mechanism put back as a mutation; each mutation was undone afterwards and the tree compared with the fixed one.

| ID | Status | What changed | Test, and mutation record |
|---|---|---|---|
| S1 | Fix written | Redaction is decided in the kernel, once, per reader and per record: `governance::audit_log_for(ctx, principal, query)`. A record of an address family (`paths.`, `redirect.`, and now `menu.`) that the reader may not read (`paths.administer` or `redirects.administer`; `menus.administer` too for `menu.`) is listed with actor, time, origin and action, but `target` is `""` and `summary` is `{ "redacted": true }`; and the `q` search never matches such a record's target, so the results, their count and the paging reveal nothing. `audit_log` (everything) is left for the operator's code and tests. The admin page's own `redact_paths` is gone; it calls `audit_log_for`. Other doors: none serves records — the command line only verifies the chain (`corlith audit verify`, operator-only), no export or web API reads the table (checked by searching every reader of `AUDIT_TABLE` and `audit_log`). Redirect records still use the source path as `target` (hidden by the rule rather than changed, so existing records are covered too). | Admin `term_paths.rs` `attack_an_auditor_finds_no_address_by_any_column_or_search` (an `audit.view`-only reader; a manual redirect from `/acquisition-of-falcon-corp`, an address the cap pushed out, a menu link to a path; every page of the listing with and without family filters, and `q=` searches for each path and fragments) — seen failing before the fix (the redirect's source in `target`, the menu summary). Admin `governance.rs` `attack_an_auditor_without_path_rights_reads_no_listed_paths` extended with a manual redirect's target. Mutations: (1) the search exclusion removed → the new test fails (a `q=` search finds the redirect); (2) the target not blanked → both tests fail; (3) `menu.` not hidden → the new test fails. |
| S2 | Fix written | Waits are bounded on the database server, not by cancelling the future. `corlith_db::Tx::bound_lock_waits(limit)`: PostgreSQL `SET LOCAL lock_timeout` (ends with the transaction), MySQL/MariaDB the session's `innodb_lock_wait_timeout` (whole seconds, set back to the server default at commit or rollback), SQLite its busy timeout; `Db::begin_locked_within(limit)` bounds taking SQLite's write lock. `Governance::lock_within(limit)` (used by `lock_for_records_within`; it opens its scope with `Scope::begin_within`, which the `scope_begin` tripwire now counts as `Scope::begin`, so the gate is still the one place a scope is opened) bounds the process mutex wait (safe to give up: it holds nothing), SQLite's lock, and every lock wait in the gate's transaction, and rolls back explicitly on any failure while taking the gate. The carry-out (`carry_out_within`) no longer uses `tokio::time::timeout`: `follow` batches bound their transaction's waits and roll back explicitly on every error; `evict` batches take the bounded gate and `RecordLock::abandon` rolls back explicitly on every error. The scheduled job now carries out under the same bound. The same pattern elsewhere: the gate's commit wrapped its change hooks in a timeout inside the open transaction — it now rolls back explicitly when they fail or run out of time, and so does every failure before the commit; `follow_term`'s record write abandons the gate explicitly on failure. | Kernel `paths::follow_ups::tests::a_carry_out_held_back_by_another_instance_gives_up_and_holds_nothing` (two applications on one database, each with its own gate mutex: one holds the gate; the other's carry-out with a 300 ms bound gives up; while the gate is still held, the server shows no statement of this database waiting for a lock — `pg_stat_activity` / `innodb_trx` joined with the process list; after release, the next gate change completes within 2 s; the row is kept and carried out once). Written with the fix. Mutation: the server bound removed and the old `tokio::time::timeout` around the carry-out put back (the code before the fix) → fails on PostgreSQL, MySQL and MariaDB ("still waits for the gate's row lock on the server"); passes on SQLite, which has no server-side waiter to see. |
| S3 | Fix written | Attribution is decided at the current entity nesting depth (`paths::cause`): under a plugin host call (`entity_save`, `entity_delete` now run inside `paths::as_plugin`), at any depth below it, the plugin (`by_plugin`, and `within`: the account whose operation the plugin's handler ran in); else the request's account (`acting_for`, now depth-limited to the request's own writes and the operations it starts); else the author of the operation at this very depth (`text::author_account`, as `current_author`); else nobody (the system — which now includes a kernel hook handler's nested save inside an account's save, with `within` naming the account). The record's actor is `Actor::plugin` for `by_plugin`. | Admin `term_paths.rs` `attack_a_plugins_save_inside_an_accounts_save_is_not_audited_as_the_account` (an `entity.content.article.saved` handler saves another item through `KernelHost::entity_save` inside root's `EntityAccess::update`; the evicted address's record is the plugin's, `within` root; root's own eviction stays root's). Kernel `an_eviction_is_audited_as_the_account_that_caused_it` extended with a `by_plugin` row. Mutation: the plugin scope removed and the any-depth author put back (the code before the fix) → fails (audited as `user`). |
| S4 | Recorded, no code change | The ROADMAP owner-decision line (twenty-fourth review Q2 rest, R3) now says that a pending record's actor, `at` and paths are under the same control as its deletion. | — |
| S5 | Fix written | The idle runner looks for its application every second (`RUNNER_CHECK`), not every minute; a runner at work ends when the try under way ends (its waits now bounded by the server, S2) and does not try again; `follow_ups::start` returns the task's handle. Documentation states the bound honestly. | Kernel `the_runner_ends_soon_after_its_application_is_gone` (an idle runner, and one whose carry-out is held back by another instance's gate, both end within 11 s of the application being dropped). Mutation: the check back to `PERIOD` → fails. (A first version derived its bound from the check period and did not discriminate; corrected.) |
| S6 | Fix written | Follow-ups are recorded with the database's clock (`created_at` from `clock_timestamp()`, `UTC_TIMESTAMP(6)`, or SQLite's `strftime` in the fixed-width text form), and "stuck" compares with the database's clock. `stuck` returns `Stuck { listed, more }` (it reads one more than `BATCH`); `corlith db check-paths` and the error log say "at least 200" when more wait. | Kernel `a_follow_up_waiting_too_long_is_listed_as_stuck` extended (201 old rows: 200 listed, `more`, "at least 200"); it no longer races the application's runner (the application is dropped first). Mutation: `more` computed wrongly → fails. Not tested discriminatingly: the clock source (the test databases and the tests share one machine's clock). |
| S7, S8 | Recorded | Info; nothing to change. | — |
| Tests | Rewritten | `two_carry_outs_at_once_audit_each_eviction_once` → `two_instances_carrying_out_at_once_audit_each_eviction_once` (two applications, three rows). Mutation: the rows read before the gate is taken instead of under it → fails on all four backends. The R5 test → the S2 test above. The R8 test → extended with the target (S1). | |

**Runs.** `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean; the tests of db, paths, http, entity, jobs, plugin, kernel, admin, api and cli, one full run per backend after the last change: PostgreSQL, MySQL, MariaDB and SQLite each 1,927 passed, 0 failed, 4 ignored. Not run: Playwright, fuzz targets, workflows, the other crates' tests (not touched).

**Corrections from the twenty-seventh review** (added by its fix pass; the rows above are left as written):

- **S1** held only for the three families it named, by a deny-list of action prefixes decided at read time: a record under any other action was shown whole (twenty-seventh review T1). Its test covered an `audit.view`-only reader and no partial reader.
- **S2** "the gate's commit … rolls back explicitly when they fail or run out of time": the change hooks were still cancelled by a timer mid-statement, and the rollback then waited for the cancelled statement (T2). "The scheduled job now carries out under the same bound": true, but the job system could still abort it inside a transaction, and a MySQL/MariaDB transaction dropped that way left the session's bound on a pooled connection (T3). Its test did not show that the bound stays inside its transaction.
- **S5** "ends within a second when idle": not while the runner waited for this process's gate, which a change waiting for another instance's gate could hold without bound, and a try under way had no overall bound (T5). The busy half of its test would also have passed before the fix.
- **Tests row**: the two-instance test had no barrier, so whether the "read before the gate" mutation failed it depended on scheduling.

