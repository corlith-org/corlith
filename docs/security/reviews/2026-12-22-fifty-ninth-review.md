# Fifty-ninth security review — reading items again when a text format changes

**This is an agent review. It does not replace the required human review of this security-critical change.**

Date: 2026-12-22. Tree reviewed: `foundation` at `9a56231`, the change `9a56231^1..9a56231`, which answers AX1 to AX7 of the fifty-seventh review. Windows only. Nothing was fixed, committed or pushed.

"Demonstrated" means I ran it; "read" means I followed the source. Site runs used an unoptimised build, on SQLite, PostgreSQL, MySQL and MariaDB as stated. Probes of `ids_in`, `urls_in` and rendering used an optimised build with a counting allocator.

## Verdict: go with conditions

I found no new way to delete a file that is in use beyond the residue the ROADMAP already names, apart from one wider window (AZ3). The digest, the "last writer wins" state and the lock order hold as far as I could read and run them. The weak side is the other outcome the brief names: a site that stops collecting. Two orders of events get there without telling the administrator why (AZ1, AZ2).

Conditions:
1. **AZ1**: let the reading of late saves make progress under the job's time limit, or name the stall in the ROADMAP and the self-hosting guide with the owner's agreement.
2. **AZ2**: stop the reading at the first place that fails and list it, also when the run does not end.
3. **AZ5**: add tests for the four guards that can be removed today without a test failing.
4. **AZ3**: read the late saves after a first recording too, or widen the open item.

## AX1 to AX7

| Finding | Judgement |
|---|---|
| AX1, reading again | **Holds, with gaps (demonstrated).** Nine of thirteen guards I removed fail a test; four do not (AZ5). The reading stalls in two orders of events (AZ1, AZ2). |
| AX1, further spelling | **Holds (demonstrated).** `ids_in` stays linear and within four copies. What it newly joins only keeps files. |
| AX2 | **Not re-checked.** I did not remove that guard again. |
| AX3 | **Confirmed (demonstrated).** 44.1, 88.2 and 92.5 MB for 256 KiB, 512 KiB and 1,000,000 bytes of `x<!>`; 126.0 MB when a grown list stands beside its old place. The README and the comment say the same. |
| AX4 | **Fixed for the six cases named; the class stays open (AZ6).** |
| AX5, AX7 | **Documented (read).** |
| AX6 | **Fixed (demonstrated by the suite).** `ax6_a_site_recorded_at_version_3_is_recorded_again` passes on four databases. I did not lower `USES_VERSION` to see it fail. |

## New findings

### AZ1 (Low to Medium; demonstrated). The reading of late saves cannot get past an hour of revisions that takes longer than one run

- **Where:** `crates/corlith-kernel/src/file_uses.rs:709-729`, `read_items`.
- **Cause:** each run starts an hour before `since` and keeps how far it got only as `since`. A run that is stopped before it has read one hour's worth of revisions past `since` starts at the same place next time, reads the same revisions and stops at the same place.
- **Evidence:** a throwaway kernel test. 120 notes with formatted text saved within two seconds, then a run stopped after five batches (100 revisions), six times over, as the job's time limit stops it.

| Database | `since` after each of six stopped runs (ms after the start) | Unused file collected | One run without a limit |
|---|---|---|---|
| SQLite | 1,710 six times | no | 43 to 55 ms |
| PostgreSQL | 28,548 six times | no | 0.74 to 1.6 s |
| MariaDB | 7,740 six times | no | 0.64 to 0.73 s |

- **When it happens:** more revisions fall into one hour than a run reads in `jobs.timeout_secs` (five minutes). That is an import, a migration or a bulk edit.
- **How many (estimate, not measured on a site):** from the run times above and the read times under AZ4, about 50,000 revisions with short texts on a database server, 3,000 to 15,000 at 128 KB a text, and under 5,000 at 500 KB.
- **Consequence:** nothing is collected again. The job times out and is tried again (five attempts by default, read), each holding write transactions for five minutes, every hour. No warning stands: the formats are "recorded", so `corlith db check-file-uses` says collection runs.
- **Way out today:** `corlith db record-file-uses`, run more than an hour after the burst, sets `since` to its own start (read).
- **Suggested fix:** keep the last revision read as a cursor of its own, beside `since`, and go on from it. Move `since` forward only when a run has reached the end.

### AZ2 (Low to Medium; demonstrated). An item that cannot be read, in a reading that does not end within a run, is listed nowhere and the reading makes no progress

- **Where:** `file_uses.rs:686-704` (progress is kept only while nothing failed, but the loop goes on to the last item); `before_collection`, where `remember_unreadable` runs only after `read_items` returns.
- **Evidence:** a throwaway kernel test on SQLite, PostgreSQL and MariaDB. 71 notes, a format change, the first item made to fail, each run stopped at its fourth batch. After three runs:
  - the stored state had not moved;
  - `unreadable()` held nothing;
  - the only warning was "the text formats have changed … which each hourly collection run goes on with".
- **Consequence:** on a site whose reading takes longer than a run, one failing item makes every attempt read everything behind it until the time limit, save nothing, and report nothing but a log line. `corlith db check-file-uses` says the items "are being read again", which stays true for ever.
- **Related cost (read):** the same holds for the late saves. While a place fails, `since` stands still and each run reads from there to the present.
- **Suggested fix:** return from the reading at the first failure, so the place is remembered and listed at once. Keep the cursor at the batch before it.

### AZ3 (Low; demonstrated). The run that records a raised version collects without reading late saves

- **Where:** `file_uses.rs:1175-1177`. Below `USES_VERSION`, `before_collection` calls `record_existing` and not `read_items`.
- **Order of events:** `record_existing` reads the items first, then configuration, key/value entries, working copies and redirects. A save with outdated formats that lands in between is not read again before the same run deletes.
- **Evidence:** a throwaway kernel test. A site marked 3; an instance that has not heard of a format change saves a text with an address only the format brings together, while the run reads configuration. The file was collected on SQLite, PostgreSQL and MariaDB.
- **Control:** the same save at the same moment on a site marked 4 is kept, because there the items are read last.
- **Why Low:** it needs an instance behind on formats in the minutes after an upgrade, and an address only parsing brings together. The ROADMAP names the class ("commits while a run is already deleting") but not this window, which is as long as the reading of every other place.
- **Suggested fix:** call `read_items` after `record_existing` as well. It then reads only the last hour's revisions.

### AZ4 (Low; estimated from measurements, and read). A batch holds its locks for as long as 20 items and all their revisions take to render

- **Where:** `file_uses.rs:873-916`. `keep_items` reads every revision of its 20 items in one statement (lines 899-907) and renders them inside the write transaction.
- **Measured, one text read as the kernel reads it (rendered, and as written), optimised build:**

| Text size | Time |
|---|---|
| 16 KB | 2 to 13 ms |
| 128 KB | 15 to 88 ms |
| 500 KB | 58 to 359 ms |

- **Estimate:** 20 items of 500 KB with ten revisions each hold the transaction 12 to 72 s. On SQLite that is the only write lock, and a save waits five seconds for it. With short texts a batch is well under a second.
- **Memory (read):** the revisions of a batch are in memory together, and nothing limits how many revisions an item has. 20 items with 100 revisions of 500 KB are 1 GB of JSON.
- **Not new, but now hourly:** `record_existing` has done the same with 200 items since before this change. After any format change the hourly job does it beside the site's saves.
- **Suggested fix:** read an item's revisions in pages, and end a batch after a number of bytes rather than a number of items.

### AZ5 (Low; demonstrated). Four guards can be removed without a test failing

Each was removed alone and the 53 tests of `tests/file_uses.rs` run on SQLite.

| Guard removed | What it would allow |
|---|---|
| A stored cursor is taken over only when its formats are the present ones (`file_uses.rs:678`); changed so that a cursor of other formats is taken over | Items before the cursor count as read with formats they were not read with: a false "all read" |
| An item whose own values hold no formatted text is still read when one of its revisions does (`file_uses.rs:982`) | A revision or a pending version with formatted text on such an item is never read again |
| `since` of `record_existing` is its start (`file_uses.rs:751-755`); set two hours ahead | Saves with outdated formats after a first or on-demand recording are not read again |
| `since` of a reading that begins is its start (`file_uses.rs:679-683`); set two hours ahead | Saves made while a reading spans several runs are not read again |

Rule 11 is not met for these. Suggested tests: a format changed while a stopped reading has a cursor; a pending version with a link on an item without formatted text; a late save after `record_existing`; a late save between two runs of one reading.

Caught, each by at least one test: progress kept past a failed item; "all read" marked despite a failure; both halves of "stop at a failure" in the late saves; the bound "never past now"; the hour before `since`; the check in `collect_garbage`; the check in `collect`; reading with stored formats, not the instance's.

### AZ6 (Low; demonstrated). `tests/renderer_revision.rs` notices two of ten changes of output

- **Noticed:** images forced to `loading="eager"`; Markdown smart punctuation on.
- **Not noticed (each made alone, the test passes):**
  - `scope="row"` refused;
  - `<ol type="i">` refused;
  - `lang` longer than 20 refused;
  - a closing bracket always cut from a bare address;
  - numbers kept with leading zeros;
  - `target` kept as written;
  - a negative `start` refused;
  - Markdown footnotes on.
- **Why it matters more now:** the revision is also part of the digest that decides whether items are read again. Output that changes under the same revision is followed neither by the cache nor by the record of file uses.
- **Limit of the concern:** none of my eight changes hides an address from the search of the text itself.
- **Suggested fix:** a fixed list will not close this. Either say in the test that it is a sample, or generate texts from the policy's own tables (every allowed attribute with a kept and a refused value).

### AZ7 (Low; read). The warning stands only in the process that noticed

- **Where:** `crates/corlith-kernel/src/warnings.rs:33-34` (warnings are kept in memory, per process); `note_formats_changed` and the `clear` in `collect`.
- The review's status table and the guide say the dashboard and `/healthz` show a warning from the start of the reading to its end. That is true of the instance that ran the job.
- Another instance shows nothing. A site whose job workers are separate from its web servers never shows it on the dashboard.
- An instance that noted the warning keeps it until it runs a collection itself, also after another instance or the command line has finished the reading.
- **Suggested fix:** derive the warning from the stored state (`formats_recorded`) when the status is asked for, as the command line does.

### AZ8 (Info; read). Late saves are found by the time in the revision's id, though the database's clock is stored

- `entity_revisions.recorded_at` holds the database's clock for every revision. Reading by it would close the residue of clocks: the ROADMAP's "more than an hour behind", and its mirror, a collecting instance more than an hour ahead, whose `since` then lies beyond every save of the others.
- The ROADMAP's words "commits while a run is already deleting" are narrower than the code. The window opens when the cursor has passed the revision's id, which can be minutes before the deletions.

### AZ9 (Info; read). Smaller points in documents and messages

- The self-hosting guide says the reading follows "a change of a text format". It also follows a format added or removed, even one no item uses, and an upgrade that changes the renderer's or a filter's revision.
- Every run reads at least the last hour of revisions again, usually two, in transactions of 20, formatted or not. Measured for 400 plain revisions: 17 to 84 ms on SQLite, 0.18 to 0.62 s on the two servers.
- `corlith db record-file-uses` without `--as-this-version` on a site newer code marked ends with "Garbage collection may run." This binary collects nothing there. Older than this change.
- The comment on `assert_collected` in `tests/file_uses.rs` says the site's own schedule may run beside the test. Testing applications start no workers.

## The suite that hung once

- **Not reproduced.** With `failed.total == failures &&` removed from the late saves (line 720), 16 runs: 7 on SQLite, 6 on MySQL, 3 on PostgreSQL. With the final condition removed (line 725), one run on SQLite. Every run ended in 6 to 37 s with one clean failure, `ax1_no_save_is_passed_over`, at "the file was collected". None hung.
- **Product code (read):** I found no loop without an end and no wait without a limit.
  - Both loops move a cursor strictly forward.
  - A write transaction on SQLite waits five seconds, a connection from the pool 30 seconds, and a lost lock conflict is tried three times.
  - No transaction is open at either point where a test may hold a pass.
  - One caveat: the late saves are read to the last revision there is, not to the run's start, so a site that saves faster than the pass reads is ended only by the job's time limit.
- **Tests (read):** `reached` waits 60 s. A pass the test awaits directly cannot reach a hold, because each hold fires once and only in the spawned pass. The waits without a limit are in the harness: after a test fails, the pool's close waits for every connection to come back, and MySQL's `DROP DATABASE` waits for metadata locks. A detached task that held a connection for ever would stall there. I found none.

## Checked and found sound

- **Two passes at once (read).** Each write of the state is whole and made from one pass's memory. I followed a stale pass, formats changed and changed back, and a cursor taken over. In every order either the formats differ from the stored ones, or the claim is true because `since` is no later than the start of the reading it belongs to and the late saves are read from an hour before it.
- **Saves without a new revision id (read).** Every write of the entity service takes a new version 7 id, pending versions and promotions included. The three bulk updates rename or remove; they add no name. Configuration, key/value entries and working copies are read again in full before each collection, with stored formats.
- **The digest (read, and observed).** It is made from a struct serialised in field order with ordered sets, the filters' revisions and the renderer's. The stored value was identical in separate processes on SQLite, PostgreSQL and MariaDB.
- **What collection compares (read).** The formats and the state are read from the database each time, not from a cache: in `before_collection`, in `collect` and again in `collect_garbage`.
- **Order of ids (read).** Ids are `UUID`, `BINARY(16)` and `BLOB`: compared byte by byte on every backend.
- **Lock order (read).** Items in id order, then files, then references, as saves take them.
- **`ids_in` (demonstrated).** Twelve shapes at 1 to 8 MiB: 2 to 29 ns a byte, flat. At most 2.93 copies allocated beside the text. The new spelling also joins hex runs across a quoted, indented or blank line, which only keeps a file.
- **The suite (demonstrated).** 53 tests pass on SQLite, PostgreSQL, MySQL and MariaDB.
- **Command-line messages (read).** They say what the code does, apart from AZ9.

## Not checked

- Linux, CI, clippy, `cargo fmt`, a browser.
- An optimised build of the kernel: the site timings above are from an unoptimised one.
- Two real processes at once, and the job runner's own time limit: both were simulated in one process by stopping a pass.
- My throwaway tests on MySQL (they ran on SQLite, PostgreSQL and MariaDB).
- Lock conflicts between a pass and concurrent saves on the servers. The passes are not run again when they lose one (read); the run fails and the next goes on.
- The suites of `corlith-text` (other than `renderer_revision`), `corlith-media` and `corlith-cli`, and the 400,000 generated spellings of the fifty-seventh review.
- Filters of plugins, and an old build beside a new one.

## Status of the findings (added by the author of the fixes)

"Fix written" means written and tested by the author, awaiting independent verification. Each finding
was checked against the code first; all hold. Each guard was removed alone, and at least one of the
tests named failed without it. Tests are in `crates/corlith-kernel/tests/file_uses.rs` unless said
otherwise.

| Finding | Status |
|---|---|
| AZ1 | Fix written. The late saves have a place of their own, kept after each batch; `since` moves only when a reading reached the end, and then to where that reading *began*. A save that committed behind the place of a stopped reading is found by comparing which revisions the reading saw with those there are; if they differ, they are read once more before anything is deleted. The end is the last revision there is when the reading gets to where the last one was as it began, so steady saves do not keep it from ending. A reading a day behind stands as a warning and in `corlith db check-file-uses`. Tests: the six named `az1_…` |
| AZ2 | Fix written. A place that fails is stored the moment it fails, and the reading stays before it. The run goes on past it, only to list others, until 20 failed or for 500 transactions. Stopping at the first would show an administrator one place an hour; going on without a bound would take the job's whole time, every hour, for nothing. Tests: the three named `az2_…` |
| AZ3 | Fix written. The recording of a raised version ends with the late saves, every value of them. It also keeps how far it got and goes on there (the ROADMAP item beside AX1); `corlith db record-file-uses` starts over, because that is what it is needed for. Tests: the three named `az3_…` |
| AZ4 | Fix written. A transaction reads at most 512 KiB of stored values, or one larger value, and 200 revisions; an item's revisions are read in as many as they take, and the item counts as read with the last. The same for configuration, key/value entries, working copies and redirects. On SQLite a transaction is followed by a pause as long as itself, 0.12 s at most: a save waits there by asking for the write lock again and again, and transactions one right behind the other kept it out however short they were. Figures below. Tests: the five named `az4_…`; unit tests `items_are_read_in_parts_and_never_passed_early`, `a_transaction_reads_what_fits` |
| AZ5 | Fix written: `az5_a_reading_stopped_with_other_formats_starts_over`, `az5_a_revision_with_text_is_read_although_its_item_has_none`, `az5_a_save_after_a_recording_on_demand_is_read_again`, `az5_a_save_between_two_runs_of_a_reading_is_read_again` (and `…_of_a_first_recording_is_read`). Each fails without its guard |
| AZ6 | Fix written for what the policy lists: texts are generated from its tables, every element with every attribute and values on both sides of each rule. All eight changes of this review and seven more are noticed now. What no table lists (where bare addresses end, Markdown, how the parser repairs markup, filters of plugins) stays a sample, and the test says so. The output of revision 4 is unchanged |
| AZ7 | Fix written. The warnings are made from stored state when they are asked for (`warnings::standing`), so every instance shows and drops them; so is the one about places that fail, which had the same fault. New: one while a first recording takes several runs. Test: `az7_every_instance_shows_and_drops_the_warnings` |
| AZ8 | Done: late saves are found by `recorded_at`, with an index of its own (migration `0008_revision_time`). That is simpler to reason about: only a late commit can put a revision behind the place, not a clock. Revisions without a time (a release from before it was stored, running beside this one) are still found by their ids. The ROADMAP names the window as it is. Tests: the three named `az8_…`, one of which checks the plan |
| AZ9 | Corrected: the guide, the message of `corlith db record-file-uses` on a site newer code marked, the comment on `assert_collected`. The command-line guide did not list the two commands at all; it does now |

**Before and after (AZ4).** `record_existing` in an unoptimised build, with a writer beside it that saves one
small value after another (SQLite, one or two runs of each; "refused" is a write that gave up after
five seconds):

| Site | | Took | Longest write beside it | Refused | Peak memory |
|---|---|---|---|---|---|
| 20 items, 8 revisions each of 64 KiB | before | 38–61 s | the whole of it | 1 | 53.5 → 66 MB |
| | after | 57 s | 2.5 s | 0 | 53.9 → 55.9 MB |
| 600 items, 1 revision each of 600 bytes | before | 0.16–0.42 s | 0.14–0.46 s | 0 | 46.6 → 49.5 MB |
| | after | 2.3 s | 0.03 s | 0 | 47.2 → 47.9 MB |

An optimised build was not measured. On PostgreSQL the second site took 2.5 s before and 5.5 s after
(one run each, on a shared machine): a transaction asks for sizes before values.

**This is an agent review; human review of the security-critical change it covers remains outstanding.**
