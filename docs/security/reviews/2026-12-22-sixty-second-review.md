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

## Status of the findings (added by the author of the fixes)

"Fix written" means awaiting independent verification. Each guard was removed once, on SQLite, and the
tests named in the second table failed without it. Tests are in
`crates/corlith-kernel/tests/file_uses.rs` unless said otherwise.

| Finding | Status |
|---|---|
| BC1 | Fix written, by a form of the second suggestion. A stopped reading keeps what it saw in at most 128 parts that lie one behind the other (how many revisions, and their ids combined), and reads again only the parts that differ, each once. A removed revision costs one part, which holds a few batches or about a sixty-fourth of what was read. The first suggestion (start again an hour before the reading began) rests on no save staying open for more than an hour. That is the documented residue, but the comparison as it was also found a save open for longer that appeared behind the place of a stopped reading; starting an hour before would have given that up, and would still have started over with each removal. All ids by themselves would not fit in a key/value entry (64 KiB). A place stored by the build before is taken over as one part. The warning and `corlith db check-file-uses` now say that a place cannot be read, where that is the reason, and otherwise that no run got to the end in its time |
| BC2, set back | Fix written, with a residue in the ROADMAP. Each run of the job first compares the database's clock with the moment the last run began, also one that was stopped early, and with `since`. If it is behind, the items are read from the start, once, over as many runs as that takes: nothing stored says since when saves carry earlier times. Not noticed: a clock set back with no run beginning within about an hour after it. A latest `recorded_at` ahead of the clock is no sign to act on: one revision with a wrong time would have every run read everything until that time came |
| BC2, set forward | Open, in the ROADMAP and in the module documentation. Nothing stored tells the jump from an hour without a run. Always reading from an hour before the last reading but one would cover most of it, but costs a site under steady load up to twice the reading, and so brings nearer the state in which nothing is collected. On SQLite it can happen as well, for the moment a save is open (corrected after the sixty-seventh review, BH5) |
| BC3 | Tests written for both guards. `ax1_no_save_is_passed_over` asserts the stored place right after the run in which the save failed, and fails again when progress is kept past it |
| BC4 | Fix written. The pause is made before each transaction of a pass begins, whatever the last one did, so no path can leave it out. The wait for the lock no longer counts as time it was held. Late saves with nothing to record take no write lock any more: they are read before the transaction, which is sound because no revision is ever changed |
| BC5 | Fix written. How far a run got is stored after each of its first ten batches and then once a second. No index: 20,000 revisions on one item or spread over 200 took the same within the noise of a shared machine (table below), and every save would pay for it. The guide states the cost |
| BC6 | Nothing built. I read it as the review does: a state that cannot be taken over makes the items be read once more, and nothing is collected before |
| BC7 | Fix written. On each instance one call of `/healthz` at a time asks for the stored warnings, and none waits longer than a second; the others, and one that waited in vain, show the last answer. The question itself ends after 30 seconds. The status is that of the ping, as before. The count of waiting password resets, older than this, is still made for each call |
| BC8 | Corrected: the module documentation on whose clock decides, and "500 transactions after the one that failed". Revisions without a time are read up to the last there is, looked for twice, as those with one are. The sort on MySQL stays: they are few. That a run of 500 slow transactions can come near the job's time limit stays: what fails is stored at once. The ROADMAP item on configuration and key/value entries says that no agreement of the owner is recorded |

| Guard removed | Tests that failed |
|---|---|
| The comparison after a stopped reading | `az1_a_save_that_appears_behind_a_stopped_reading_is_read`, `bc1_a_save_that_appears_among_removed_ones_is_read`, `ax1_no_save_is_passed_over` |
| Only the parts that differ are read again (instead: from the start) | `bc1_revisions_removed_between_runs_do_not_keep_a_reading_from_ending` |
| A part read again is kept as read | `bc1_a_save_that_appears_among_removed_ones_is_read` |
| Parts are joined | unit test `a_reading_of_late_saves_is_kept_in_few_parts` |
| The warning names a place that fails | `bc1_the_warning_gives_the_cause` |
| The clock is compared at all | `bc2_a_save_long_after_the_clock_was_set_back_is_read`, `bc2_a_run_stopped_early_still_shows_that_the_clock_was_set_back` |
| The moment the last run began counts | `bc2_a_run_stopped_early_still_shows_that_the_clock_was_set_back` |
| A clock set back is noticed once | `bc2_after_the_clock_was_set_back_the_reading_goes_on_from_run_to_run` |
| `min(since, now)` for a clock set back during a run | `bc2_a_clock_set_back_during_a_run_hides_no_save` |
| The first late save of a transaction is read however large | `bc3_late_saves_larger_than_a_transaction_are_read` |
| A stopped first recording goes on only with the same formats | `bc3_a_first_recording_is_whole_only_with_one_set_of_formats` |
| No place kept past a late save that fails | `ax1_no_save_is_passed_over`, `az2_a_late_save_that_fails_holds_the_reading` |
| The pause after a transaction that recorded nothing | `bc4_a_transaction_that_records_nothing_gives_way` |
| The pause itself | `az4_a_save_beside_a_reading_gets_its_turn` |
| No lock where there is nothing to record | `bc4_late_saves_with_nothing_to_record_take_no_lock` |
| The place is stored now and then | unit test `how_far_a_run_got_is_stored_now_and_then` |
| One question at a time for `/healthz`; no long wait for it | `bc7_the_health_check_does_not_wait_for_the_stored_warnings`, unit test `stored_warnings_are_asked_for_once_at_a_time_and_not_waited_for_long` (in `warnings.rs`) for each |
| The question ends after 30 seconds | the same unit test |
| An upper end for revisions without a time | `bc8_saves_without_a_time_do_not_keep_a_reading_from_ending` |
| `corlith db check-file-uses` names a place that fails | `the_file_uses_record_is_checked_against_this_code` (`crates/corlith-cli/tests/cli.rs`) |

**Plugins' records**, which became holders of file uses while these fixes were written, were read again
only when a text format changed. A record that a server wrote with formats that were out of date, once
that reading was over, was never read again, and a file it shows was collected
(`a_plugins_record_saved_with_outdated_formats_is_read_again` failed on that state). They are now read
like late saves, by the number each write of a plugin has, without a clock
(`file_uses::read_plugin_records`; migration `0015_names_read`). The version of the record is raised to
5, so that a server on code that does not know plugins' records stops collecting. Also part of the fix,
and also awaiting verification:

| Guard removed | Tests that failed |
|---|---|
| What was written since is read | `a_plugins_record_saved_with_outdated_formats_is_read_again`, `a_save_while_plugins_records_are_read_is_read_too` |
| Read with other formats counts as not read | `a_format_change_has_plugins_records_read_again` |
| No number kept past a record that fails | `a_plugins_record_that_fails_is_not_passed_over` |
| Read up to the last write there was at the start | `a_plugin_that_writes_all_the_time_does_not_hold_collection`, `a_plugins_record_saved_with_outdated_formats_is_read_again` |
| Nothing recorded for a record written again or deleted since | `a_plugins_record_deleted_while_it_is_read_holds_nothing` |
| A run whose numbers are no longer its own ends | `a_plugin_installed_again_while_its_records_are_read_is_read_again` |
| On demand, from the start | `plugins_records_are_read_once` |
| Read before the items' late saves, and once more after them | `a_save_while_plugins_records_are_read_is_read_too` for each |
| The warning after a day covers them | `plugins_records_never_read_in_full_are_warned_of` |
| A value that is not JSON is listed and does not end the run | `a_plugins_record_that_is_not_json_is_listed` |
| The raised version | `what_plugins_keep_is_part_of_the_record_of_a_site` |

**Measured (BC4, BC5)**, before (`5febdb8`) and after, in an unoptimised build on a shared machine
under changing load. One run of `collect`, late saves that all hold the same value on 200 items; two runs
each, but one after on MySQL.

| Database | 4,000 with formatted text, before → after | 20,000 without, before → after |
|---|---|---|
| SQLite | 7.0–12.1 s → 4.9–7.8 s | 7.9–8.0 s → 4.5–4.6 s |
| PostgreSQL | 11–26 s → 27–37 s | 16–75 s → 10–12 s |
| MariaDB | 20–59 s → 23–68 s | 19–50 s → 6.9–14 s |
| MySQL | 18–19 s → 21 s | 22–27 s → 11 s |

With formatted text the server databases gained nothing that could be told from the load: recording is
what takes the time there. Six more runs of each on PostgreSQL, taken in turn, gave 19–24 s before and
13–27 s after.

On SQLite beside a writer that stores one small value after another without a pause; no write was
refused:

| Late saves | | Run took | Writes beside it | Longest write |
|---|---|---|---|---|
| 4,000 with formatted text | before | 30–54 s | 5,500–10,700 | 0.39–0.73 s |
| | after | 28–32 s | 11,400–12,100 | 0.11–0.15 s |
| 20,000 without | before | 9.1–24 s | 940–1,150 | 2.4–2.6 s |
| | after | 6.3–7.1 s | 1,500–2,900 | 0.04–0.09 s |

`record_existing` over 20,000 revisions without formatted text (one run each, the build that differed
only in BC4): on one item 5.0 s on SQLite, 23 s on PostgreSQL, 23 s on MariaDB, 15 s on MySQL; on 200 items
5.2 s, 22 s, 25 s and 19 s. Before the change: 8.3, 22, 30 and 23 s on one, and 5.1, 21, 20 and 10 s on 200.

**This is an agent review; human review of the security-critical change it covers remains outstanding.**
