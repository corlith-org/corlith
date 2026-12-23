# Sixty-fourth review

2026-12-22. Closing a MySQL or MariaDB connection whose statement was cut off, giving up a transaction with such a statement, and running the session store through the database layer.

This is an agent review. It does not replace the required human review of this change.

Scope: `git diff 08363d2^1 08363d2` (the merge "Merge closing a MySQL connection whose statement was cut off"), which answers BB1 to BB6 of the sixty-first review. Read at `08363d2` against the sqlx 0.9.1, tokio and tower-sessions-sqlx-store 0.16.0 sources in the cargo registry. Core: `crates/corlith-db/src/progress.rs`, `db.rs`, `exec.rs`, `scope.rs`, `migrator.rs`; `crates/corlith-http/src/session.rs`; their tests and the documents.

Nothing was fixed, committed or pushed. The worktree is clean; my target directory and scratch files are deleted. No container was started or stopped and no server setting was changed. Runs that I made fail on purpose ended in a panic before dropping their throwaway `corlith_test_*` databases, about seven in all on the MariaDB and PostgreSQL test servers. I did not drop them by hand; the harness's sweep removes them by age.

How it was tried:
- **Servers:** the shared local MariaDB, MySQL and PostgreSQL test servers, and SQLite. A build without debug information on Windows, on a busy machine.
- **Baseline:** `corlith-db` (`cut_off`, `connection`, `scope`, unit tests) and `corlith-http` `sessions`, on all four databases: all pass.
- **Removal runs:** six guards of my choosing taken out one at a time, the tests run, the source restored (table under answer 1).
- **Scratch tests** (deleted): a transaction dropped on a runtime that then ends, on current-thread and multi-thread runtimes; a transaction dropped outside any runtime; one statement cut off while it waits for a lock, with a count of the server's sessions.
- **Delegated:** the search for answer 4 was a read-only pass by a second agent. I spot-checked only the two functions behind BE6.

## Verdict: go with conditions

BB1 to BB4 and BB6 are closed in the code, and BB5 is documented as accepted. In every run no statement after a cut got another statement's answer, no transaction with a cut statement was committed, and the pool's place was free within milliseconds. Four of the six guards I removed fail a test.

Nothing found is above Medium. The conditions:

1. BE1: tell the person who runs a site, in the operator guide, that the database server can hold more sessions than `database.max_connections`, and that every cut opens a new connection. Decide whether the bound that the ROADMAP names as "not built" is needed before release.
2. BE2 and BE3: one guard has no effect that a test can show and one has no test. Add the test that is possible and say so for the other.
3. BE4: correct the sentence in ARCHITECTURE that says every statement is marked.

## Answers to the eight questions

| # | Question | Answer | Basis |
|---|---|---|---|
| 1 | Is each finding closed? Are the test changes right? | Yes, and yes | Run |
| 2 | A statement without the mark? | Several, all named in the code or harmless; the documents list fewer (BE4) | Read |
| 3 | Dropping a connection with an open transaction | Sound. The builder's claim is right and can be tested, but the guard it names is not what does it (BE2) | Run and read |
| 4 | Does the refusal break something that worked? | No site within one task; one remote cross-task path (BE6) | Read, delegated |
| 5 | Session store through the database layer | Sound | Run and read |
| 6 | A closed connection's statement goes on at the server | Demonstrated for one statement; the ROADMAP says it, the operator guide does not (BE1) | Run (one statement) and read |
| 7 | Cost | Two writes of a mark per statement; a new connection per cut; one `info` line per closure | Read; not measured by me |
| 8 | Do the documents say what the code does? | Yes, except BE1 and BE4 | Read |

### 1. The findings (run)

- **BB1, BB2:** on MariaDB and MySQL the connection's number at the server differed after every cut in nine shapes of work, and the next statement was answered within 48 ms at most. Only the raw-pool shape still took five seconds.
- **BB3:** the cases are in `cut_off.rs`. The whole file ran in 2 to 8 s.
- **BB4:** the tests pass on all four databases and fail without the commit check on PostgreSQL and SQLite.
- **BB5:** accepted and in the ROADMAP.
- **BB6:** follows from BB1.

**The changed test.** `a_bounded_transaction_cancelled_mid_statement_leaves_no_bound` used to demand the same server session after a cut. That contradicts the new rule, so the change is right and is not a weakening. Its last check, that the next session reads the default lock wait, is now trivially true on MySQL and MariaDB, because the session is new. What it used to show there is still shown by `a_bound_on_lock_waits_ends_with_its_transaction`: I removed the reset from the hand-out statement and that test failed ("the bound outlived a transaction ended by commit", 3 against 50).

**Guards I removed, one at a time:**

| Removed | Database | What failed |
|---|---|---|
| the mark on a statement on the MySQL pool (`exec.rs`, pool arm) | MariaDB | `work_cut_off_at_any_await…` ("Pool cut off at wait 2": same connection number) and `a_session_statement_cut_off_gives_its_place_back_at_once` ("load, cut off at wait 2") |
| the mark on `BEGIN`, `COMMIT`, `ROLLBACK` (`MySqlConn::run`) | MariaDB | `work_cut_off_at_any_await…`, at the `COMMIT` only (wait 4); the cut during `BEGIN` passed |
| the check before a commit (`BaseTx::commit`) | PostgreSQL, SQLite | `a_transaction_with_a_statement_cut_off_is_given_up`, `a_scope_whose_savepoint_was_cut_off_is_given_up` |
| setting the lock wait back at hand-out | MariaDB | `a_bound_on_lock_waits_ends_with_its_transaction` |
| `Progress::Running` on the holder until the rollback task runs (`progress.rs:172`) | MariaDB | nothing, my scratch test included (BE2) |
| the time limit around the spawned `ROLLBACK` (`progress.rs:178`) | MariaDB | nothing (BE3) |

### 2. Statements without the mark (read)

- **Statements on the PostgreSQL and SQLite pools.** Deliberate, and said in the comment on `per_backend!`. `BEGIN` on those pools is sqlx's own.
  - PostgreSQL's driver claims the transaction depth before the round trip and queues a `ROLLBACK` if cut (`sqlx-postgres` `transaction.rs`).
  - SQLite's worker rolls back a `BEGIN` that nobody received (`sqlx-sqlite` `connection/worker.rs`).
  - `what_follows_a_transaction_cut_off_as_it_begins_is_committed` passes on both.
- **The migrator.**
  - PostgreSQL: the advisory lock statement is unmarked and the `Progress` is a temporary. Both are dropped with the transaction.
  - MySQL: `GET_LOCK` and `RELEASE_LOCK` are unmarked, on a connection detached from the pool that is closed or dropped whatever happens. It cannot return to the pool.
- **Connect time.** `SHOW server_version_num` and `SELECT VERSION()` run on the raw pool, with a pool that is dropped if the connect is cut.
- **`roles.rs` (`db harden`).** Raw pool, from the command line.
- **Creating the session table.** Raw pool, at a start.
- **The pool's own hooks** (`after_connect`, the hand-out statement, the check on return). They run inside sqlx's acquire and release, which drop the connection when cut.
- **Savepoints, nested transactions, lock-wait bounds, `table_exists`, `ping`.** All go through `Target::Conn` and are marked. I found no path in `scope.rs` that reaches the connection otherwise.
- **Streams.** None: `Db` and `Tx` offer no stream, and no crate outside `corlith-db` runs sqlx statements. The only use of `Db::sqlx_pool` outside it is `session.rs:174`.

### 3. Dropping a connection with an open transaction (run and read)

- **Ordinary drop.** The spawned task runs `ROLLBACK` under five seconds. A time-out cuts the `ROLLBACK`, which leaves the mark, and the holder's own drop then closes the connection. A database error from the `ROLLBACK` is logged and the connection goes back, where the hand-out `ROLLBACK` meets it again. Read.
- **A runtime that ends before the task runs.** Run on all four databases, with a current-thread and a multi-thread runtime. The transaction held a row lock and was dropped as the last act on its runtime; the runtime was dropped with the pool kept alive. A second pool then wrote the same key within 1 to 11 ms, and the first pool's size fell by one. So the builder's statement is right and it can be tested. See BE2 for why the test does not tell the guard apart.
- **No runtime at all.** Run. Dropping a `Tx` outside any runtime panics inside sqlx ("this functionality requires a Tokio context", `sqlx-core` `pool/connection.rs:208`) on all four databases. The connection is closed as the stack unwinds, and the lock was free 2 to 44 ms later. PostgreSQL and SQLite, whose code the change does not touch, do the same, so this is not new. The `try_current` branch in `MySqlConn::drop` only avoids a second panic of our own; the next line still reaches sqlx's. Informational, no finding.
- **`Db::close`.** `a_pool_closes_straight_after_a_cut` passes on all four.

### 4. Callers that go on after a cut (read, delegated)

- No timer, `select!` or abort in non-test code wraps less than the whole life of a `Tx` or `Scope` and then uses it again.
- The one place that opens a `Scope` (`corlith-kernel/src/governance/mod.rs:2817`) checks its deadline between hooks and bounds lock waits on the server.
- Retries (`retry_transient` and the loops in jobs and mail) begin a new transaction each time.
- `is_transient` matches a different message, so a given-up transaction is not retried as a lock conflict.
- No code outside `corlith-db` decides from an error's text that a connection is broken.
- SQLite's busy handling retries only `BEGIN IMMEDIATE`, before a transaction exists.
- One cross-task path is BE6.

`is_broken` also counts sqlx's `Protocol` error, which the driver raises for some faults that are not the connection's. A transaction is then given up where it could have gone on. That is the careful side, and no caller relies on the other.

### 5. The session store (run and read)

- **Creating.** One `INSERT`; a taken key gives the new session another id. `a_new_session_leaves_one_with_its_id_alone` passes on all four. A unique violation maps to `Error::Conflict` on every database without any registration, and the table has no other constraint, so the loop ends.
- **Sharing.** A session is read by the digest of its id and returned under the id asked for. I found nothing that can hand one visitor another's row.
- **Expiry.** Read, written and swept by the application's clock on every database, in one text form on SQLite. Rows written by the library's own store before this change have the same leading form (RFC 3339), so they compare correctly after an upgrade.
- **Errors.** Passed on as backend errors, as before.
- **Handles.** A guarded or scoped handle is refused when the store is built, as before. The store keeps a plain pool handle.
- **Cuts.** A cut `create` or `save` may or may not have taken effect at the server. That cannot be avoided, and it leaves at most a row nobody holds the id of, until it expires.

### 6. The statement that goes on (run for one statement, read for the rest)

One pool of one connection on MariaDB. An `INSERT` waited for a row lock that another pool held and was cut off by a time limit, five times.

- The pool served its next statement after 15 to 153 ms each time.
- The server's sessions on that database went from 3 to 8 and stayed at 8 for as long as the lock was held.
- When the holder let go they fell back to 3, and one of the five given-up inserts had been written. On the pool a statement commits by itself, so this was also true before the change. In a transaction the closing rolls it back.

So the place in the pool no longer limits anything while a cut statement runs. How far it goes: BE1.

### 7. Cost (read)

- **Per statement:** one check and two writes of a small enum. On the MySQL pool also one boxed future for the acquire, where sqlx boxed its own before.
- **Per cut on MySQL and MariaDB:** a `Quit` and a socket shutdown under sqlx's five-second limit, then a new connection with its handshake and one session statement.
- **Logging:** one `info` line per closure and nothing per ordinary statement. It carries the reason and, for a failed connection, the driver's error text; no statement text or values.

I did not measure times. The status table's "56 ms at most" is of the builder's runs; the 153 ms above includes a new connection on a loaded machine.

### 8. Documents

ARCHITECTURE "Work cut off", the ROADMAP item and the status table describe the code, with two exceptions: BE4, and the operator guide (BE1). The status table's row "setting the mark … MariaDB: the run did not end and was stopped" stands as written; I did not repeat that removal.

## Findings

### BE1 — Every cut costs the server a session that the pool no longer counts and the site a new connection; the operator guide says neither (Medium; one statement demonstrated, the rest read)

**Place:** `crates/corlith-db/src/progress.rs:159-164`; `docs/guide/self-hosting.md:108` ("Keep it below your server's own connection limit…") and the settings table at line 161; the ROADMAP sub-item "Accepted for now, the price of closing".

**What happens:** on MySQL and MariaDB a statement that is cut off has its connection closed and the pool opens another.
- Until the cut statement ends at the server, the old session stays there. The server reads the `Quit` only after the statement.
- For a statement waiting for a lock, that is up to `innodb_lock_wait_timeout`: fifty seconds by default, or the bound a gate sets.
- Before the change such a session held its place in the pool for up to five seconds. Now it holds it for none.
- Apart from that, every cut now costs a connect, also where the driver would have recovered.

**Evidence:** answer 6: five cuts, five sessions beyond a pool of one, for as long as the lock was held. By reading: nothing in `corlith-db` limits how many connections are closed while their statements may still run, or how often a new one is opened. I did not produce load, as instructed.

**Consequence:**
- The server's own connection limit (151 by default on both) is shared with every other user of that server. A site that reaches it fails for everybody with "Too many connections".
- That takes visitors who can leave during statements that wait. Ordinary statements end in milliseconds and add almost nothing.
- Connection churn is the nearer cost. A visitor who opens requests and leaves at once turns each into a connect at the server. With TCP to another host each also leaves a closed socket in its waiting state on the application's side.
- The guide's sizing advice is no longer the whole truth on these two databases, and an operator reading it has no way to know.

**Suggested fix:**
- In the operator guide, say for MySQL and MariaDB that sessions at the server can exceed the pool for as long as cut statements run, and that the server's limit needs room for it. Name the log line to watch ("closing a database connection instead of giving it back").
- Decide the bound before release. Three ways:
  - the ROADMAP's `KILL QUERY`;
  - a count of closures in flight, with the place kept for a short time once the count is high;
  - running each statement of these two databases in a task of its own that the caller only waits for. A caller that goes away then cuts nothing, the connection returns by the ordinary way and the pool counts it again. This removes the cause, at the cost of a spawn per statement.
- A counter of closures in `/healthz` or the metrics would let an operator see it.

### BE2 — The mark on the holder that waits for its `ROLLBACK` task changes nothing a test can see (Low; run)

**Place:** `crates/corlith-db/src/progress.rs:168-176` and its comment ("one that a runtime coming to its end never runs closes the connection").

**What happens:** I replaced `Progress::Running` there with `Progress::Ended`. Every test passed, and so did my scratch test of exactly this case: the lock was free and the pool smaller after the runtime ended, on both kinds of runtime. The reason is in sqlx. `PoolConnection::return_to_pool` takes the connection out and floats it before the future is spawned, "in case the returned `Future` isn't executed, like if it's spawned into a dying runtime". A task that is never run therefore drops the connection either way.

**Consequence:** the behaviour is right. But the comment credits the guard with it, the guard cannot fail a test (rule 11 of the working agreement), and the builder's note that the case "has no test" is half right: a test can be written, and it will not tell the guard from its absence.

**Suggested fix:**
- Add the behaviour test. Shape: a pool kept alive; a transaction that holds a row lock, dropped as the last act of a runtime; the runtime dropped; a second pool writes the same key within a short limit and the first pool's size has fallen.
- Then either take the placeholder mark out and correct the comment, or keep it and say in the comment that it is a second line behind sqlx's own.

### BE3 — The time limit on the `ROLLBACK` of a dropped transaction has no test (Low; run)

**Place:** `crates/corlith-db/src/progress.rs:178`.

**What happens:** with the limit removed, all of `corlith-db`'s tests pass on MariaDB. Only a server that stops answering makes the difference. A connection with a cut statement never reaches this line, since it is closed first.

**Consequence:** a later change can drop the limit unnoticed. A transaction dropped while the server is unreachable would then hold its place until the operating system gives the connection up.

**Suggested fix:** a test with a listener that accepts the connection, plays the handshake through a real server, then stops forwarding. Or record it in the ROADMAP item beside the PostgreSQL point of the same kind.

### BE4 — ARCHITECTURE says every statement is marked; the list of those that are not is short of four (Low; read)

**Place:** `docs/ARCHITECTURE.md`, "Work cut off": "Every statement of `corlith-db` marks its connection before it is sent", and the "Second line" entry (creating the session table, `db harden`, the test helpers). The ROADMAP item has the same words.

**What is missing:**
- statements on the PostgreSQL and SQLite pools, which is deliberate and said only in a code comment;
- the migrator's lock statements on all three servers;
- the version question at connect;
- `BEGIN` on PostgreSQL and SQLite, which is the driver's.

None of them is a defect (answer 2).

**Consequence:** a reader takes the mark for a rule without exceptions. Whoever adds a statement beside those will not know which side it belongs on.

**Suggested fix:** say "every statement on a transaction, and every statement on the MySQL and MariaDB pool", and name the four exceptions with the reason each is safe.

### BE5 — A cut `BEGIN` is not what the tests catch when its mark is missing (Informational; run)

**Place:** `MySqlConn::run`, `crates/corlith-db/src/progress.rs:146-151`.

**What happens:** with the mark taken out of `BEGIN`, `COMMIT` and `ROLLBACK`, the failure came at the `COMMIT` (wait 4). The cut during `BEGIN` passed. I did not find out why the connection's number still differed there. Without the mark a cut `BEGIN` is followed by the spawned `ROLLBACK`, and the hand-out `ROLLBACK` stands behind that, so I see no harm.

**Suggested fix:** none needed. A line in the test saying which waits it relies on would help the next removal run.

### BE6 — A read outside the plugin gate can run inside another change's transaction, and a cut there now ends that change (Low; read, not demonstrated)

**Place:** `crates/corlith-kernel/src/plugins.rs:126-137` (`PluginStateTable::db`, `join`); `crates/corlith-kernel/src/governance/plugins.rs:330-340` (`settle`, which calls `export_ledger_head` after the gate is released).

**What happens:** the shared plugin state store hands out the gate's scoped handle while a change is joined. `settle` for change A releases the gate and then reads the ledger head through that store. If change B has joined by then, A's read runs in B's transaction. If A's request is then cut off during that read, B's later statements and its commit fail with "a statement was cut off". Before the change B would have gone on.

**Consequence:** a plugin change fails and is rolled back, with a message that names the cause. Nothing is lost or wrongly kept. It needs B to take the gate and begin between two lines of A with no await between them, and then a cut. That A can read B's uncommitted ledger in that window is older than this change.

**Suggested fix:** read the ledger head through a store on the pool, as the overview already does, or export before the gate is released.

## What is sound

- The mark is set before the first poll and cleared only by the statement's own end, so nothing has to run when a future is dropped. I found no path that returns between the two without clearing it, and none that clears it early.
- Closing takes the place of asking. After a cut the next statement had its own answer in every run, and the old five-second wait is gone except on the raw pool, where it is still needed and still tested.
- A transaction with a cut statement is never committed on any of the four databases, savepoints and their bookkeeping included. The refusal says why.
- Giving up the wait for a scope's turn cuts nothing, and a test shows it.
- The session store's move to `Db` is small. It keeps the digest of the id, the rule that a save never brings back an ended session, and the table the library defines.
- The change to the older test is forced by the new rule, and the property it used to show is held by another test that fails without its guard.
- Four of six guards I chose fail a test for the right reason.

## Not checked

- Load of any kind. BE1's reach is reasoned from one statement and from the source.
- Times per statement and per new connection: not measured by me.
- TLS connections, a real network, a server that stops answering (BE3), Linux. Everything ran on one Windows machine against local servers.
- Whether a request's future is in fact dropped when a visitor goes away, in the HTTP layer. I took the change's premise.
- The removals in the builder's table that I did not repeat: closing a marked connection, setting the mark on transactions, refusing a statement after a cut, the rollback of a dropped transaction, treating a failed connection as marked, the hand-out `ROLLBACK`, the check on return, reading sessions through `Db`.
- PostgreSQL after a cut statement that waits for a lock: its return to the pool has no limit and holds the place until the statement ends. Older than this change, and not tried.
- The delegated search for answer 4: I read its report and the two functions behind BE6, not each of its sites. It names a few it classified from the matching line only.
- The upstream issue and pull request numbers in the ROADMAP: not looked up again.

## Status of the findings (added by the author of the fixes)

"Fix written" means written and tested by the author, awaiting independent verification
(`docs/AGENTS.md` rule 11). Each finding was checked first; none is refuted.

| Finding | Status | What was done | Tests |
| --- | --- | --- | --- |
| BE1 | Fix written | On MySQL and MariaDB each statement of `corlith-db`, on the pool, in a transaction and in the migrator, runs to its end in a task of its own that owns the connection. A caller that goes away cuts nothing off, and the place in the pool is held until the statement has ended. The operator guide says what to allow for and which log line to watch; `/healthz` counts the closures | `cut_off.rs` `statements_given_up_while_they_wait_stay_within_the_pool`, `a_statement_ended_by_the_server_costs_no_connection`, `work_cut_off_at_any_await_gives_its_connection_back`, `a_pool_closes_while_a_statement_given_up_waits`, `a_migration_cut_off_leaves_no_lock`; `progress.rs` `a_statement_given_up_holds_its_place_no_longer_than_its_limit`, `a_statement_given_up_outlasts_the_longest_wait_it_was_allowed`; `connection.rs` `a_bounded_transaction_cancelled_mid_statement_leaves_no_bound`; `corlith-http` `sessions.rs` `a_session_statement_cut_off_gives_its_place_back_at_once`; `corlith-kernel` `the_health_check_counts_connections_closed_under_a_statement` |
| BE2 | Fix written | The placeholder mark is gone, since sqlx alone does what it was credited with, and the comment says so. The behaviour has its test, on a current-thread and a multi-thread runtime, also for a statement that still waits as its runtime ends | `cut_off.rs` `a_transaction_that_ends_with_its_runtime_is_closed` |
| BE3 | Fix written | The `ROLLBACK` has the limit of any statement nobody waits for. The test puts a forwarder before the server that stops forwarding with both ends open | `progress.rs` `a_dropped_transaction_gives_up_on_a_server_that_does_not_answer` |
| BE4 | Fix written | ARCHITECTURE and the ROADMAP say which statements are marked, and name those that are not, each with the reason it is safe. The migrator's on MySQL and MariaDB now are | none (documents) |
| BE5 | Fix written | The test says which waits it relies on, and that none shows a cut `BEGIN` | comment on `work_cut_off_at_any_await_gives_its_connection_back` |
| BE6 | Open | In plugin code that is being worked on elsewhere: a sub-item in the ROADMAP with the suggested fix | none |

**The bound of BE1.** The server has at most `database.max_connections` sessions of a pool, for each
process, however many statements are given up while they wait. A statement nobody waits for may go on
for `innodb_lock_wait_timeout` plus ten seconds, a minute at least (which it is with the default of
fifty seconds) and ten at most; ten seconds longer than any longer wait its work was allowed, by the
time it said it may take or by a bound on its transaction. Past that its connection is closed and the place is free, so that no
place is lost to a server that does not answer. Only a statement that outlives the limit can add a
session beyond the pool: one for each place and each further limit it runs. A caller that goes away
in the moment in which the pool hands a connection out still costs that connection; its session ends
with the hand-out statement.

**Why this way of the three:**
- `KILL QUERY` needs a further connection at the moment connections are short, says nothing when it
  does not arrive, and does not tell when the statement has ended.
- Keeping the place while a cut statement may still run needs to know when it has ended, which the
  driver that lost its place cannot say. It would take a second connection that asks, or a guess.
- In a task of its own the driver is never cut off, so the end of the statement is known, the
  connection stays good and no new one is opened. No statement is ended from outside, so none can be
  hit by mistake, and the account needs no further rights.

The price: a place is held for as long as a visitor who stays would hold it, where for a short time
it was free at once. Many who leave while their statements wait for a lock can fill the pool.

**Tests that changed with the rule.** `work_cut_off_at_any_await…` and
`a_session_statement_cut_off…` asked for another connection after a cut. They now ask that no
connection is closed under a statement. `a_bounded_transaction_cancelled…` asks for the same session
on every database, as it did before the sixty-first review. That a connection whose driver was cut
off is not used again is shown by the two tests in `progress.rs`.

Guards removed one at a time on MariaDB, and what failed:

| Removed | Failed |
| --- | --- |
| the task of its own (the statement runs in its caller's again) | `statements_given_up_while_they_wait…`, `work_cut_off_at_any_await…`, `a_bounded_transaction_cancelled…`, `a_statement_given_up_holds…`; `a_session_statement_cut_off…` |
| the limit of a statement given up | `a_statement_given_up_holds…`, `a_dropped_transaction_gives_up…` |
| the limit of the `ROLLBACK` alone (BE3) | `a_dropped_transaction_gives_up…` |
| the shorter limit while the pool closes | `a_pool_closes_while…` |
| closing a marked connection | `a_statement_given_up_holds…`, `a_dropped_transaction_gives_up…`, `a_pool_closes_while…` |
| closing the migrator's connection after its use | `a_migration_cut_off_leaves_no_lock` |
| the `ROLLBACK` of a dropped transaction | `a_transaction_left_open_lets_go_of_its_locks`, `a_dropped_transaction_gives_up…` |
| refusing what follows a cut | `a_transaction_with_a_statement_cut_off…`, `a_scope_whose_savepoint…`, `a_transaction_left_open…` |
| the ten seconds beyond the lock wait | `a_statement_given_up_may_outlast_a_lock_wait` |
| following a longer time of the work; following a longer bound of a transaction | `a_statement_given_up_outlasts_the_longest_wait_it_was_allowed`, for each |
| counting a closure | `a_statement_given_up_holds…`, `a_dropped_transaction_gives_up…`, `a_pool_closes_while…` |
| the line on `/healthz` | `the_health_check_counts_connections_closed_under_a_statement` |
| noting the transaction before its `BEGIN`, not after | nothing: a cut `BEGIN` holds no lock, and the hand-out `ROLLBACK` ends it (BE5) |
| giving the connection back when a runtime ends (BE2) | no guard of ours to remove. With the connection leaked there instead, `a_transaction_that_ends_with_its_runtime_is_closed` fails |

**The ordinary statement**, before and after, one after another on the local test servers, in an
optimised build, best of six runs of seven rounds of 1,000 (the machine was busy, and medians of the
same build differed by a factor of two):

| | On the pool | In a transaction |
| --- | --- | --- |
| MySQL | 724 and 754 µs | 320 and 341 µs |
| MariaDB | 873 and 897 µs | 419 and 401 µs |

So a statement costs some 20 to 30 µs more, which is a few per cent on a local server, less over a
network, and below what these runs vary by.
