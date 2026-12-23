# Sixty-second review — letting the reading of stored values for used files always finish

**This is an agent review. It does not replace the required human review of this security-critical change.**

Date: 2026-12-22. Tree reviewed: `foundation` at `cea2a94`, the change `dfa98b9^1..dfa98b9`, which answers AZ1 to AZ9 of the fifty-ninth review. Windows only. Nothing was fixed, committed or pushed.

"Demonstrated" means I ran it; "read" means I followed the source. Everything ran in an unoptimised build. Unless a database is named, a demonstration ran on SQLite, PostgreSQL, MySQL and MariaDB. Line numbers are those of `crates/corlith-kernel/src/file_uses.rs` unless another file is named.

## Verdict: go with conditions

I found no order of events in which the code as it stands deletes a file in use, beyond the residue the ROADMAP names and one clock case (BC2). The state machine of the late saves holds as far as I could read and run it. The weak side is again a site that stops collecting: one order of events gets there, and the warning that appears after a day gives the wrong reason (BC1).

Conditions:
1. **BC1**: let a revision that was removed not send a reading of several runs back to its start, or name the stall in the ROADMAP and the self-hosting guide with the owner's agreement.
2. **BC3**: add tests for the two guards that can be removed today without a test failing. Without one of them a file in use is deleted.
3. **BC2**: name the clock cases in the ROADMAP, or close them.

## AZ1 to AZ9

| Finding | Judgement |
|---|---|
| AZ1 | **Closed for the case reported (demonstrated); one new stall (BC1).** A burst is read over several runs, and steady saves do not keep a run from ending. |
| AZ2 | **Closed (demonstrated by the suite and three guards).** The open item for a value that cannot be decoded stands. |
| AZ3 | **Closed (demonstrated by two guards).** |
| AZ4 | **Closed for memory and for the length of a transaction (read; the unit and `az4_…` tests pass). The pause on SQLite is missing where a transaction records nothing (BC4).** I measured no memory. |
| AZ5 | **Closed (demonstrated by the suite).** I did not remove these four guards again. |
| AZ6 | **Not re-checked.** `renderer_revision` passes (2 tests). I made none of the changes of output again. |
| AZ7 | **Closed (demonstrated by the suite, and read).** Cost and exposure under BC7. |
| AZ8 | **Closed, with a clock residue (BC2).** The plans use the new index on all four databases. |
| AZ9 | **Corrected (read).** Smaller points under BC8. |

**The change to `ax1_no_save_is_passed_over`** is right in substance. `since` no longer means what the removed assertion measured, and the new assertions are stronger for the half "never past the present". For the other half it no longer tells anything: with progress kept past a late save that fails, the test passes (demonstrated), where the fifty-ninth review saw it fail for that guard. The save it adds behind the place makes the last run read everything again, which hides the failure. `az2_a_late_save_that_fails_holds_the_reading` fails for that guard, so the suite is not weaker. Suggested: assert the stored place right after the first run, before the save is added.

## New findings

### BC1 (Low to Medium; demonstrated). A revision removed between two runs sends a reading of several runs back to its start, each time

- **Where:** lines 1099-1104 (`read_late_saves`) and `seen_between`, lines 1208-1235.
- **Cause:** a reading that took more than one run compares the revisions it saw with those there are. A revision that is gone counts as a difference like one that appeared, though a removed revision cannot hide a use. The reading then starts again an hour before `since`, which has not moved. If that takes more than one run, it is compared again at its end.
- **Evidence:** a throwaway kernel test. 130 notes, 40 of them revised once, each run stopped after three batches, and between two runs the first revision of one note deleted, as a trim does.

| | Runs | `since` | Unused file collected |
|---|---|---|---|
| No revision removed | 4 | moved in run 4 | yes |
| One removed between runs | 40, then I stopped | never moved | no |

- **When it happens:** a reading of late saves takes more than one run (an import, a bulk edit: AZ1's case), and in each cycle at least one revision in its range is removed. Items deleted do that, and so does the trim of account cards on every save of a card (`crates/corlith-kernel/src/cards.rs:1573-1588`).
- **Consequence:** nothing is collected. For a day no warning stands. Then the one for late saves does, and `corlith db check-file-uses` says more is saved than the runs read and to raise `jobs.timeout_secs`, which is not the cause.
- **Way out today:** `corlith db record-file-uses` (read).
- **Suggested fix:** on a difference, read again only from an hour before the reading began: nothing older can have committed behind its place (a save stays open for less than an hour). Or keep the ids a stopped reading saw, so that only revisions that appeared count.

### BC2 (Low; one case demonstrated, one read). A database clock that jumps by more than an hour can put a late save out of reach

- **Where:** line 1087, `from = min(since, now) - 1 hour`.
- **Set back (demonstrated):** the stored `since` an hour ahead of the clock, a save recorded ninety minutes ago, no reading in between. The file was deleted. That is a clock set back by more than an hour, a save after it, and the next reading beginning more than an hour after that save: a run skipped, a server down, or a run stopped before it got to the late saves. `az1_saves_after_the_databases_clock_was_set_back_are_read` covers only a save within the last hour.
- **Set forward (read):** a save recorded just before the clock jumps ahead by more than an hour, and still uncommitted when a reading passes its place, lies more than an hour before that reading's `began` on the new clock. The next reading starts after it.
- **Why Low:** as for all late saves, it needs a save by an instance behind on a format change and an address only parsing brings together.
- **The documents:** the ROADMAP names the open transaction of over an hour, not a clock. The comment at line 1086 reads as if a clock set back were handled in full.
- **Suggested fix:** when `now < since`, or the latest `recorded_at` lies ahead of `now`, read everything since the last reading by another order (a sequence, or the times in the ids as well). Otherwise name both cases in the ROADMAP.

### BC3 (Low; demonstrated). Two guards can be removed without a test failing

Each of sixteen guards was put behind a switch and switched off alone; the 79 tests of `tests/file_uses.rs` ran on SQLite each time. The status table of the fifty-ninth review says each guard removed failed a test. These two do not:

| Guard removed | What it allows |
|---|---|
| The first late save of a transaction is read however large it is (line 1592, the `true`) | A revision larger than the byte limit ends the reading as if there were no more. `since` moves, the run collects. With the limit at 10 bytes and two late saves, the file the second names was deleted on SQLite. With the guard it is kept on all four databases. |
| A stopped first recording is taken up only with the same formats (line 1262, `read.is_with(&formats)`) | The items before the place count as read with formats they were not read with. The check in `collect` still holds while the formats differ, which is why `az3_a_first_recording_starts_over_with_other_formats_and_on_demand` passes: it asserts only that a file is kept, in a run that collects nothing. If the formats change back, the record is whole and wrong. |

Rule 11 is not met for these. Suggested tests: two late saves over the byte limit, the second naming a file; and in the `az3` test an unused file that must be collected by the run that ends the recording, with the formats changed back.

Caught, each by at least one test: progress kept past a late save that fails; the comparison of seen revisions; `since` set to the end of a reading; `min(since, now)`; the end fixed while saves go on; an item passed before its last revision; no late saves after a first recording; formatted text only in those; revisions without a time; a recording on demand that stores its place on a whole site; a failed place not stored at once; no place kept after a batch; no pause on SQLite; a recording on demand that goes on where the job stopped.

### BC4 (Low; demonstrated on SQLite). The pause on SQLite is skipped where a transaction of late saves records nothing

- **Where:** lines 1613-1615 return before `Pass::record`, which is where `give_way` is called (lines 705-710). The place is then stored in a write transaction of its own (lines 1133-1135). So late saves without formatted text make two write transactions a batch with no pause.
- **Evidence:** one hourly run beside a writer that stores one small value after another, SQLite:

| Late saves | Run took | Writes made beside it | Longest write |
|---|---|---|---|
| 4,000 with formatted text | 8.2 s | 255 | 0.09 s |
| 20,000 without | 4.4 s | 27 | 1.0 s |

- **Consequence:** this is the state AZ4 was to end, for revisions without formatted text (cards, structured items). No write was refused here. A write gives up after five seconds, and the run lasts as long as the burst is large.
- **Suggested fix:** call `give_way` after every transaction of a pass, also one that is dropped.

### BC5 (Low; demonstrated). An hourly run costs several times what it did where there is much to read

One run of `collect` over late saves that all hold the same value, so rendering costs nothing; before is `dfa98b9^1`. One run each, on a shared machine.

| Database | 4,000 with formatted text, before → after | 20,000 without, before → after |
|---|---|---|
| SQLite | 0.53 s → 8.2 s | 0.52 s → 4.4 s |
| PostgreSQL | 9.1 s → 9.2 s | 3.7 s → 18.4 s |
| MariaDB | 4.9 s → 16.9 s | 3.9 s → 34.1 s |

- **Cause (read):** a transaction asks for sizes before values, the place is stored in a transaction of its own after every batch of 20, and SQLite pauses.
- **Consequence:** a quiet site does not notice. A run reads fewer revisions within `jobs.timeout_secs` than before, so a burst takes more runs; they now add up.
- **Also (plans demonstrated):** the list of an item's revisions (lines 1439-1450) is ordered by item and id, and no index holds that order. MariaDB and MySQL sort it (`filesort`), SQLite uses a temporary B-tree, each transaction anew. An item with very many revisions is read in time that grows with their square.
- **Suggested:** store the place every few batches or seconds, and say in the guide that a first recording takes longer than before.

### BC6 (Info; demonstrated). A site that a build from before this change marked 4 reads every item with formatted text once more

- The stored state of such a build has no `version` and no `recording`, so it is not taken over. `formats_recorded` is false, the warning says the text formats have changed, and the next run reads the items and collects (PostgreSQL and SQLite).
- That is the safe direction. No release stored that shape, as far as the brief says.
- **Read:** such a build running beside this one cannot read a place stored by this code, and this code cannot read its state. Each starts over when the other has written. That costs readings and loses nothing.
- Sites marked 1, 2 or 3 take the first recording, which now goes on after a stop (the suite, for 2 and 3). I ran no site with records of version 1.

### BC7 (Info; read). `/healthz` asks the database three to five more questions for each call, and tells an anonymous caller a little more

- **Where:** `crates/corlith-kernel/src/app.rs:1429-1435`, lines 573-616.
- **Cost:** three key/value reads, a look at the formats, and the database's clock while a reading of late saves is stopped. Nothing is cached, and I found no limit on calls of the path. The check already counted waiting jobs in the database for each call.
- **A slow database:** only a ping that fails skips these. A database that answers slowly makes the check wait for each in turn, with no limit but the pool's. An error is logged at each call and the stored warnings are left out; the status stays what the ping said.
- **What is shown:** the lines were on `/healthz` before, from the process that noticed. New for an anonymous caller is the time since when saves have not been read, and that a first recording is under way. No name of a place is shown.
- **Suggested:** keep the answer for a few seconds, or one time limit over the stored warnings.

### BC8 (Info; read). Smaller points in documents and code

- The module documentation says no instance's clock decides whether a save is seen. For revisions without a time the id's clock still does; the same text says so further down.
- The revisions without a time are read with no upper end (lines 1173-1176), unlike those with one. Only an earlier release saving faster than they are read could keep that from ending.
- MySQL sorts the revisions without a time (`filesort` over a range of the new index). They are the few with an id of the last hours.
- "For 500 transactions" is 500 after the one that failed. With large values and the pause on SQLite that can come near the job's five minutes.
- The fifty-ninth review said a reading that cannot get on should be made to, or be named with the owner's agreement. The new open item for configuration and key/value entries that alone take longer than a run is such a case, without a warning. It is named in the ROADMAP; I cannot see the agreement.

## Checked and found sound

- **No false "everything was read" (read; pieces demonstrated).** I followed saves, format changes there and back, stopped runs, two passes at once, a recording on demand beside the job, and a stale pass that writes last. Every stored state is written whole from one pass's memory. `since` moves only to where a reading that reached the end began, and a place is kept only before the first failure. The exceptions are BC2 and the guards of BC3 if they were lost.
- **A reading ends (read, and the suite).** Both loops move a place strictly forward. The end of the late saves is fixed after one second look. A transaction reads at least one value. Failing places end a run of the job after 20 or 500 transactions.
- **Edges of the comparison (read).** A reading stopped before its first batch stores no place and begins anew. A place in the revisions without a time sorts before every time. A clock set back between two runs changes the range, so the reading is done once more.
- **The migration (demonstrated).** The index was dropped and made again on a table with 60,000 revisions, a quarter of them without a time: 0.05 to 0.13 s on the four databases. The rate suggests tens of seconds for ten million. It is a plain `CREATE INDEX`: PostgreSQL holds writes for its length, SQLite the whole database, and MariaDB and MySQL build it beside writes (read). The schema test passes.
- **The plans (demonstrated).** Late saves with and without a time and the latest time are found through `entity_revisions_recorded` on all four.
- **The suite (demonstrated).** 79 tests of `tests/file_uses.rs` pass on SQLite, PostgreSQL, MySQL and MariaDB.
- **Command messages and guides (read).** They say what the code does, apart from the reason given under BC1 and the clock under BC2.

## Not checked

- Linux, CI, clippy, `cargo fmt`, a browser.
- An optimised build, and memory: I measured none.
- The unit tests in `file_uses.rs` (I did not build them) and the suite of `corlith-cli`.
- Two real processes, and the job runner's own time limit: both were simulated in one process by stopping a pass.
- A real jump of a database's clock: BC2 set the stored state instead.
- The index on a table of millions of rows, and what a migration does when it waits for a lock.
- AZ6: the changes of output of the fifty-ninth review, and that the output of revision 4 is unchanged (its digest changed with the texts).
- Sites with records of version 1, and a released build running beside this one.
- BC4 and BC5 are one run each on a shared machine.

**This is an agent review; human review of the security-critical change it covers remains outstanding.**
