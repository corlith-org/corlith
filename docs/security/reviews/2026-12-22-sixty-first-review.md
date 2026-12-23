# Sixty-first review

2026-12-22. Giving MySQL and MariaDB connections back when work on them is cut off.

This is an agent review. It does not replace the required human review of this change.

Scope: `git diff 0f361bb^1 0f361bb` (`crates/corlith-db/src/db.rs`, `crates/corlith-db/tests/cut_off.rs`, the ARCHITECTURE paragraph "Work cut off", the ROADMAP item), read at `0f361bb` against the sqlx 0.9.1 sources in the cargo registry. Nothing was fixed, committed or pushed. The worktree is clean; my target directory and scratch files are deleted. No container was started or stopped and no server setting was changed. Test runs that I made fail on purpose (below) ended in a panic before dropping their throwaway `corlith_test_*` databases, about six in all on the MySQL and MariaDB test servers; I did not drop them by hand, because I could not tell them from those of other runs, and the harness's sweep removes them by age.

How it was tried:
- **Servers:** the shared local MariaDB 11.4 and MySQL 8.4 test servers; PostgreSQL and SQLite for the two existing tests only.
- **Method:** a scratch test in the manner of `cut_off.rs` (a pool of one connection, work dropped at its first, second, third … wait, then a read that must return its own number, a write that a second pool must see, a second read, and a look at the session's variables), on eleven more kinds of work. A debug build on Windows, on a busy machine.
- **Removal runs:** each half of the fix taken out in turn, the tests run, the source restored.

## Verdict: go with conditions

The fix does what it says. With it, on both servers, no statement after a cut got another statement's answer, no later write stayed uncommitted, and `Db::close` ended, in 430 cut points over eleven kinds of work and the four of `cut_off.rs`. Each of the two tests fails without the half of the fix it covers.

Nothing found is above Medium. The conditions:

1. BB1: the comments, ARCHITECTURE and the ROADMAP item say where a connection is left waiting more narrowly than the driver behaves. Correct them, and judge the five seconds again in that light.
2. BB3: tests for what the fix now carries and `cut_off.rs` does not exercise.
3. BB2 and BB4 written into the ROADMAP item as limits the owner accepts, or fixed.

## Answers to the eight questions

| # | Question | Answer | Basis |
|---|---|---|---|
| 1 | Is the cause as described? | Yes for both, but incomplete: a third place exists (BB1) | Read (sqlx-mysql `connection/executor.rs`, `connection/stream.rs`, `transaction.rs`; sqlx-core `pool/connection.rs`, `transaction.rs`, `net/socket/buffered.rs`), and BB1 also run |
| 2 | Own answer and committed writes wherever a task is dropped? | Yes in everything tried | Run on MariaDB and MySQL |
| 3 | Other session state on hand-out? | Correct as far as this code base changes it | Run (lock wait, isolation level, autocommit after every cut) and read (the rest) |
| 4 | Connections taken without the hooks? | None that matter | Read |
| 5 | A time limit on one statement inside a `Scope` or `Tx`, then going on? | None found in the core; the ROADMAP's description of the consequence is too mild (BB4) | Read, most of it by a delegated read-only pass that I spot-checked |
| 6 | Does `Db::close` finish after dropped work? | Yes | Run and read |
| 7 | Cost of the extra round trip? | One `COM_PING` per use of the pool; below what I could measure reliably (BB5) | Run and read |
| 8 | Do the tests fail without their part, are the documents accurate? | Tests: yes. Documents: accurate except BB1 and BB4 | Run; upstream numbers looked up |

### 1. The cause (read)

- **Prepare.** `MySqlConnection::run` (`executor.rs:113-114`) notes one answer due (`Waiting::Result`) before anything is sent. On the prepared path it then sends `COM_STMT_PREPARE` and reads the answer to that (`prepare_statement`, `executor.rs:29-74`), which nothing notes. A future dropped there leaves the prepare answer on the stream and an entry for an execute that was never sent. `wait_until_ready` (`stream.rs:73-110`) then reads the prepare answer as if it were a statement's result: depending on how far the read had come it takes it for a finished result with packets left over, or for a result set whose end never arrives. The second waits without limit, in sqlx's own ping as the connection is returned (`pool/connection.rs`, `return_to_pool`). The description in the code ("does not note that an answer is due while a statement is being prepared") is a fair summary.
- **BEGIN.** `Transaction::begin` sets `open` before the statement runs, but `MySqlTransactionManager::start_rollback` (`transaction.rs:60-72`) does nothing while `transaction_depth` is 0, and the depth is raised only after `BEGIN` was answered (`transaction.rs:27-31`). A future dropped in between returns a connection on which the server has an open transaction and the driver believes there is none. As described.
- **A third place, not described:** BB1.

### 2. Own answers, committed writes (run)

Cut points, and how many of them held the connection for the five seconds before it was replaced ("slow"). Failures: 0 everywhere.

| Work | MariaDB cuts / slow | MySQL cuts / slow |
|---|---|---|
| 6 rows of 300 kB, all read, on the pool | 36 / 22 | 32 / 19 |
| the same in a transaction with a write, then commit | 40 / 29 | 35 / 21 |
| the same, first row only | 11 / 0 | 12 / 0 |
| statement that fails when prepared (no such table) | 4 / 0 | 4 / 0 |
| statement that fails when run (duplicate key) | 5 / 0 | 5 / 0 |
| failing statement in a transaction that then writes and commits | 8 / 0 | 8 / 1 |
| statement the connection had prepared before | 5 / 0 | 5 / 0 |
| write, `COMMIT` | 6 / 0 | 7 / 0 |
| write, `ROLLBACK` (the write must never be seen) | 6 / 0 | 6 / 0 |
| `Scope` with a savepoint rolled back, one released, a read, commit (all or nothing; the rolled-back write never seen) | 19 / 2 | 19 / 2 |
| `Scope::begin_within` with bounded lock waits | 9 / 0 | 10 / 0 |

A cut during `COMMIT` leaves the commit either done or not done; the caller cannot know which. That is inherent, and in every run the work was either wholly visible or wholly absent.

### 3. Session state (run and read)

- **Run:** after every cut above, the session's `innodb_lock_wait_timeout` equalled the global value, the isolation level was `READ-COMMITTED` and `autocommit` was 1.
- **Read:** the code base sets the isolation level once per connection (`after_connect`), the lock wait (set back on hand-out), and takes a named lock only in the migrator, on a connection detached from the pool and closed afterwards (`migrator.rs:112-125`). It sets no `sql_mode` or `autocommit` and creates no temporary table (the one `CREATE TEMPORARY TABLE` in the tree is a string in a test of statement classification). `sql_mode` differs from the server's global value on every connection because the driver sets it at connect; that is not a leftover.
- `before_acquire` is not run for a connection just opened; there is nothing to undo on one.
- A caller dropped while the hand-out statement is under way drops the connection, which closes it (`pool/inner.rs`, `acquire`); nothing half-reset is handed on.

### 4. Connections without the hooks (read)

- `Db::connect_mysql` is the only place that builds a MySQL pool; `Db::connect` and the test harness both go through it.
- The session store receives a clone of that pool (`corlith-http/src/session.rs:173-198`): same hooks. `cut_off.rs` covers its shape.
- The migrator acquires from the pool (hooks apply) and detaches.
- The test harness opens single connections for `CREATE`/`DROP DATABASE` and the sweep, and closes them; they are never reused.

### 5. Time limits inside a transaction (read)

Outside `corlith-db`, one place opens a `Scope` (`corlith-kernel/src/governance/mod.rs:2817`). Its change hooks receive the scoped handle, and the deadline is looked at between hooks, never by a timer around one (`governance/mod.rs:2405-2412`, and the comment at 2488-2491). Every other timer, `select!` and `abort` that reaches database work wraps either work on the plain pool or a whole task that owns its transaction and drops it with the future. No hook receives a `Tx`. I read the governance site myself; the remaining sites were classified by a delegated pass, some of them from the surrounding lines only. The ROADMAP's "nothing in the core does this" stands as far as that goes. See BB4 for what happens when a module does.

### 6. `Db::close` (run and read)

A fresh pool, a transaction with a statement not prepared before, cut at each of 12 (MariaDB) and 11 (MySQL) waits, then `close` at once: it returned within 10 ms every time. Once the pool is marked closed, a returning connection is closed without being read from (`pool/connection.rs`, `return_to_pool`); one whose return had begun is bounded by the new five seconds. The long test's final close took 0.02 s after some hundred cuts.

### 7. Cost (run and read)

By the source a use of the pool is now: hand-out (`ROLLBACK; SET …`, one round trip, two statements where there was one), the work, the new ping, and the driver's own ping, which cannot be turned off and follows `after_release`. That is one more round trip per use, after the caller has its result but before the place is free. Measured, 3000 statements one after another, three rounds: through the pool 1.4-2.4 ms each with the fix, 1.4-1.5 ms without the ping, 1.2-1.5 ms without the `ROLLBACK`; the same statement inside one transaction 0.6-1.3 ms. The difference is inside the noise of this machine (BB5).

### 8. Tests and documents (run)

| Removed | `work_cut_off_at_any_await…` | `what_follows_a_transaction…` |
|---|---|---|
| nothing | pass (all four databases) | pass (all four databases) |
| `after_release` | fails on both: "Transaction cut off at wait 3, then: Err(Elapsed(()))" | pass |
| `ROLLBACK` in the hand-out | pass | fails on both: "written after a transaction cut off at wait 1, and never committed" |

The six upstream numbers in the ROADMAP item exist, are open, and are about what the item says. ARCHITECTURE and the item are accurate except where BB1 and BB4 say otherwise.

## Findings

### BB1 — A cut while a result is being read also leaves the connection waiting; the documents name only the prepare (Medium; demonstrated)

**Place:** `crates/corlith-db/src/db.rs:119-125` (comment on `MYSQL_RETURN_LIMIT`); ARCHITECTURE "Work cut off" ("does neither in two places"); the ROADMAP item and its second sub-item ("in the middle of statements not prepared before"). Driver: sqlx-mysql `connection/stream.rs:133-150`.

**What happens:** `recv_packet_part` reads a packet's four-byte header, then waits for its payload. A future dropped between the two has consumed the header; the next read takes the first bytes of the payload for a header. From then on the driver frames the stream wrongly: it meets an error at once, or waits for a packet that is longer than what is left. Any row that does not arrive in one piece has such a point, whether or not its statement was prepared before.

**Evidence:** the table under answer 2. Reading six rows of 300 kB, 19 to 29 of 32 to 40 cut points held the pool's one connection for 5.0-5.3 s before it was replaced. Cuts in the first row (whose leading value is 0) ended at once in an error, cuts in later rows waited: the outcome follows the row's content, as the reading predicts. Upstream pull request 4428 is titled for "cancelled reads and prepares".

**Consequence:** the fix covers this case too, and without it the place would be lost for good, so this is a gain. But the stated limit is wrong in kind: it is not "statements not prepared before" that cost five seconds, it is any read of a large row cut at the wrong moment, and a visitor can choose to leave during one. A few such requests a second keep a small pool full. The comments would also mislead whoever removes the measure once upstream fixes "the prepare".

**Suggested fix:**
- Say in the three places that a cut during a read of a result leaves the connection unusable as well.
- Decide the five seconds with this in mind. A connection that is merely finishing a cut statement answers within the time of that statement; one that is misframed never does. A shorter limit, or a count of such closures in the log that an operator can watch, would bound the loss.
- Add the case to `cut_off.rs` (BB3).

### BB2 — After a cut inside a row, stored content is read as protocol framing; the check on return relies on that failing (Low; read, not demonstrated)

**Place:** as BB1; `db.rs:602-611` (`answers`).

**What happens:** in the state BB1 describes, bytes of the row that was being read decide what the driver takes for packets. The ping on return is what keeps such a connection out of the pool: it must end in an error or in the time limit. In all my runs it did. Nothing in the driver makes that certain for every content.

**Consequence:** if a misread ever ended in something that looks like a valid answer, the connection would go back to the pool out of step, and a later statement could be given an answer that is not its own. I did not try to construct such content and do not know that it can be done through this code base's columns.

**Suggested fix:** record it beside BB1 as the reason the measure is not the final state, and take the upstream change when it is released. If the pool is to stand on its own meanwhile, the sound rule is "a connection whose last statement did not run to its end is closed, not tested"; that needs a mark set by the execution boundary in `exec.rs` when a statement future is dropped unfinished, which the pool hook reads.

### BB3 — `cut_off.rs` does not exercise most of what the fix carries (Low)

**Place:** `crates/corlith-db/tests/cut_off.rs`.

**What is missing:** every statement in it returns one small row and succeeds. Not exercised: results larger than one read (BB1), statements that fail when prepared or when run, a statement prepared before, a cut `COMMIT` or `ROLLBACK` with a check of what others then see, savepoints in a `Scope`, bounded lock waits, `close` straight after a cut. All of these passed in my scratch runs, so this is a gap in the tests, not in the behaviour.

**Suggested fix:** add them. The large-row case costs five seconds per waiting cut point; two rows of about 100 kB keep it short.

### BB4 — The ROADMAP understates what going on after a cut statement in a `Scope` can do (Low; read)

**Place:** ROADMAP sub-item "A caller that sets a time limit on one statement inside a `Scope` or `Tx`…"; `crates/corlith-db/src/exec.rs:243-252`; `crates/corlith-db/src/scope.rs:171-192`.

**What happens:** a statement on a scoped handle runs between `mark` (a savepoint) and `settle`. A future dropped in between leaves the savepoint in `live` and not in `dropped`: only a dropped nested transaction is entered there. Nothing rolls the cut statement back. If it had reached the server it takes effect, and the scope's commit keeps it. The item names only "an error or no answer from the next statement".

**Consequence:** a module's hook that limits one of its statements and carries on can commit a write it believes it gave up. Nothing in the core does this (answer 5).

**Suggested fix:** the one the item already proposes, poisoning the scope when a statement in it is cut (a guard in `on_db!` that poisons on drop unless `settle` ran); and the item's wording extended until then.

### BB5 — The return of a connection now pings twice (Informational)

**Place:** `db.rs:207`; sqlx-core `pool/connection.rs`, `return_to_pool` (the driver's own ping follows `after_release` and has no switch).

**Consequence:** one more round trip while the place is still taken. I could not measure it apart from noise. The ROADMAP's sentence on the cost is right. The second ping has no time limit, which is harmless after the first has just been answered.

### BB6 — A prepare cut early can leave a statement prepared on the server that the cache does not know (Low; read)

**Place:** sqlx-mysql `executor.rs:76-100`, `stream.rs:94-101`.

**What happens:** if the drop comes before the prepare's first packet is read, and the statement has neither parameters nor result columns, that packet is taken for a finished result and nothing is left over: the connection is in step and stays in the pool, with one statement prepared on the server and unknown to the driver's cache. It is freed when the connection closes (the driver's default lifetime of a pooled connection is thirty minutes). Almost every statement of this code base binds a value, and for those the leftover packets make the ping fail and the connection close. The ROADMAP has the like for PostgreSQL and not for MySQL.

**Suggested fix:** one line in the ROADMAP item.

## What is sound

- The diagnosis of the two causes, and the choice to mend them at the pool, where every user of the pool, including the session store, passes.
- `ROLLBACK` on hand-out is the right statement: it is a no-op outside a transaction, and a failure discards the connection.
- The time limit is around the whole ping, so a wait for an answer that never comes ends, and the error path closes the socket without a farewell that could wait again.
- No path hands out a connection without the hooks, and the migrator's named lock cannot return to the pool.
- Both tests fail for the right reason without their half of the fix, on both servers, and pass on PostgreSQL and SQLite.
- The upstream references are real and correctly described.

## Not checked

- PostgreSQL and SQLite beyond running the two existing tests; the two PostgreSQL sub-items of the ROADMAP were not tried.
- TLS connections, connections over a real network, and a server that stops answering: every run was on the local machine.
- Linux: everything ran on Windows.
- Statements that return several result sets, and the text protocol other than the hand-out statement and the savepoint statements.
- Whether a request's work is in fact dropped when a visitor goes away, in the HTTP layer; I took the change's own premise.
- Whether content can be made that defeats the check in BB2.
- Load: the cost was measured with one caller, and pool starvation under BB1 was reasoned from the single-connection runs, not produced with many visitors.
- The delegated pass for answer 5 classified a number of timer sites from their surrounding lines without opening each.

---

## Status of the findings (added by the author of the fixes)

"Fix written" means written and tested by the author, awaiting independent verification
(`docs/AGENTS.md` rule 11). Each finding was checked first; all six are right. BB1 was seen again:
of 10 and 11 cuts in a read of three texts of 150 kB, three on each server held the pool's one
connection for five seconds.

The rule of BB2 is what was built: every statement of `corlith-db` marks its connection before it is
first polled and takes the mark back when it has ended (`crates/corlith-db/src/progress.rs`).
Nothing has to run when a future is dropped, so no cut goes unnoticed. sqlx's pool hooks cannot
read such a mark (they are given the bare connection, without anything to tell it by), so the
connection is closed by the handle that is dropped with it, `MySqlConn`, which takes the place of
sqlx's `Transaction` on MySQL and MariaDB.

| Finding | Status | What was done | Tests |
| --- | --- | --- | --- |
| BB1 | Fix written | On MySQL and MariaDB a connection on which a statement was cut off is closed at once, on the pool, in a `Tx`, a `Scope`, a `BEGIN`, `COMMIT`, `ROLLBACK` or savepoint: 56 ms at most in all runs until the next statement was answered on a new connection, where it was up to 5.0 s. The session store's statements run through `Db`; on the raw pool, where nothing marks them, only its table is created. Each closure is logged at `info`. The comments, ARCHITECTURE and ROADMAP name both places where the driver loses its place | `cut_off.rs` `work_cut_off_at_any_await_gives_its_connection_back` (the server's connection number differs after every cut, and no cut costs five seconds), `corlith-http` `sessions.rs` `a_session_statement_cut_off_gives_its_place_back_at_once` |
| BB2 | Fix written | As BB1: such a connection is not asked. The check on return with its five seconds stays for the raw pool (creating the session table, `db harden`, test helpers), and ROADMAP says that it is no proof | as BB1; its `RawPool` case fails without the check |
| BB3 | Fix written | Added: long rows, all and the first only; statements that fail when prepared and when run, also inside a `Scope`; a statement prepared before; `COMMIT`, `ROLLBACK` and savepoints cut, with what others then see; bounded lock waits; `close` straight after a cut; locks after a drop. The whole file takes 2 to 13 s | `cut_off.rs` |
| BB4 | Fix written | A `Tx` or `Scope` in which a statement was cut off, also in a savepoint or its bookkeeping, refuses every later statement and the commit ("the transaction is given up and nothing of it is kept: a statement was cut off") and is rolled back, on all four databases. Before, the statement after the cut and the commit succeeded on all four | `cut_off.rs` `a_transaction_with_a_statement_cut_off_is_given_up`, `a_scope_whose_savepoint_was_cut_off_is_given_up`, `a_statement_given_up_before_its_turn_harms_no_scope` |
| BB5 | Accepted, documented | The second question is the driver's and has no switch; ours is what bounds the wait. ROADMAP | none |
| BB6 | Fixed by BB1, but for the raw pool (ROADMAP) | A connection whose prepare was cut off is closed, and its prepared statements with it | as BB1 |

One older test had to change with the rule: `connection.rs`
`a_bounded_transaction_cancelled_mid_statement_leaves_no_bound` asked for the same server session
after a cut. It now asks for that on PostgreSQL and for another session on MySQL and MariaDB. What it
showed there, that the pool sets the lock wait back as it hands a session out again, is shown by
`a_bound_on_lock_waits_ends_with_its_transaction` (removed below).

Guards removed one at a time, and what failed (MariaDB unless said):

| Removed | Failed |
| --- | --- |
| closing a marked connection | `work_cut_off_at_any_await…`, `a_transaction_left_open_lets_go_of_its_locks` (MySQL too) |
| setting the mark | PostgreSQL and SQLite: `a_transaction_with_a_statement…`, `a_scope_whose_savepoint…`, the unit test of `progress.rs`; MariaDB: the run did not end and was stopped |
| refusing a statement after a cut | `a_transaction_with_a_statement…`, the unit test (PostgreSQL and SQLite too) |
| refusing the commit after a cut | PostgreSQL and SQLite: both BB4 tests. On MariaDB nothing fails, because `COMMIT` is there a statement like any other and refused as one |
| dropping instead of `ROLLBACK` after a cut | `a_transaction_left_open…`; nothing on PostgreSQL, whose driver recovers |
| `ROLLBACK` of a dropped transaction | `a_transaction_left_open…` |
| treating a failed connection as marked | the unit test |
| setting the lock wait back as a connection is handed out | `connection.rs` `a_bound_on_lock_waits_ends_with_its_transaction` |
| `ROLLBACK` as a connection is handed out | `what_follows_a_transaction_cut_off_as_it_begins_is_committed` (raw pool; MySQL too) |
| the check as a connection comes back | `work_cut_off_at_any_await…` (raw pool; MySQL too) |
| reading sessions through `Db` | `a_session_statement_cut_off_gives_its_place_back_at_once` |

Cost, the old and the new code run in turn, twice on each server, one caller on a busy machine: a
statement on the pool 1.5 to 2.9 ms before and 1.5 to 3.3 ms after, a transaction of one statement
2.2 to 4.5 ms before and 2.2 to 5.7 ms after: no difference that stands out from the noise. The next
statement after a cut, on average: 3 to 4 ms before where the connection recovered, 4 to 5 ms after, for the new
connection. After a cut in a statement that runs for 3 s: 2.8 s before, about 10 ms after, while
that statement goes on at the server outside the pool's count (ROADMAP).
