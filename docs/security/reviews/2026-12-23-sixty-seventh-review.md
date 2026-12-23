# Sixty-seventh security review: the fixes of collecting unused files

**This is an agent review. It does not replace the required human review of this security-critical change.**

Date: 2026-12-23. Tree reviewed: the merge `458323a` ("Merge the fixes of the sixty-second review: collecting unused files"), the change `458323a^1..458323a`. Windows only. I did not write the change. Nothing was fixed, committed or pushed; the source was left as found.

"Demonstrated" means I ran it; "read" means I followed the source. Everything ran in an unoptimised build. Guards were switched off one at a time behind a temporary switch (removed again) and the named tests run on SQLite. My own probe tests were temporary and are not in the tree.

## Verdict: go with conditions

The fixes for BC1 to BC5, BC7 and BC8 do what the status table says for the cases reported, and "nothing to build" is right for BC6. The reading of plugins' records by write number is sound in every order of events I could construct but one: a plugin removed and installed again while a pass is among its records, and read by a second pass before the first goes on. In that order a file a record shows is deleted (BH1, demonstrated). It needs an unlikely coincidence, but it is the harm that matters most, and the fix is small.

On the side of "collection never runs", the cure of BC1 has a limit of its own: a part that takes longer to read again than a run lasts is never done, after a single removed revision (BH2, demonstrated with the limits scaled down).

Conditions:
1. **BH1**: close it (a pass must not go on with numbers of a plugin's earlier life), with the exploit test.
2. **BH4**: add a test for the guard that marks a record as naming files when a pass finds a name in it. Without the guard no test fails, and a deleted record keeps its file for good (rule 11).
3. **BH2**: keep how far a part was read again, or name the limit in the ROADMAP and the self-hosting guide with the owner's agreement.
4. **BH5**: correct the ROADMAP sentence on SQLite, and name the clock case that is missing.

## The suite

`tests/file_uses.rs`, unmodified: 104 tests pass on SQLite, PostgreSQL, MySQL and MariaDB (demonstrated, four test threads). The unit tests of `file_uses.rs` (six) and of `warnings.rs` (one) pass.

## BC1 to BC8 and plugins' records

| Finding | Judgement | Verified how |
|---|---|---|
| BC1 | **Closed for the case reported; a new limit (BH2).** A removed revision makes one part differ, which is read again once and kept. The wrong reason in the warning is corrected for a place that fails now; a place repaired meanwhile is still named (BH3). | Suite. Comparison off: three tests fail (a file in use deleted). "A part read again is kept" off: `bc1_a_save_that_appears_among_removed_ones_is_read` fails. Joins and sizes of parts: unit test, and read. |
| BC2, set back | **Closed as described, residue documented but for one case (BH5).** | Clock comparison off: `bc2_a_save_long_after_…` and `bc2_a_run_stopped_early_…` fail. Arithmetic of what is and is not noticed: read (below). |
| BC2, set forward | **Open, as documented.** The reason given for SQLite no longer holds (BH5). | Read. |
| BC3 | **Closed.** | "First late save however large" off: `bc3_late_saves_larger_than_a_transaction_are_read` fails (file deleted). "No place kept past a late save that fails" off: `ax1_no_save_is_passed_over` (at the stored place, as the sixty-second review asked) and `az2_…` fail. The second guard of BC3 (same formats for a stopped first recording): its test passes; guard not removed by me. |
| BC4 | **Closed (read; tests pass).** The pause is made in `Pass::begin`, so no transaction of a pass begins without it. Late saves with nothing to record are read outside any transaction. That is sound: revisions are never changed, the items are locked and their current revision read inside the transaction that records, and rows added for a revision removed meanwhile are forgotten before the collection. | Read; `bc4_…` and `az4_a_save_beside_a_reading_gets_its_turn` pass. Guards not removed by me. No timing measured. |
| BC5 | **Closed as far as read.** A stopped run reads again at most what it read in the last second. | Read; unit test passes. Nothing measured (no load tests were asked for). |
| BC6 | **"Nothing to build" is right.** A state without `version` does not decode, so the items are read again and nothing is collected before. | Read. |
| BC7 | **Closed.** One question at a time, a wait of one second, the question ends after 30. One detached task at most on each instance, never longer than 30 seconds. A warning is not hidden for good unless every question takes over 30 seconds or fails; then the last answer stands (which may be none) and each call logs. | Wait off, and "one at a time" off: `bc7_…` and the unit test fail, each. Rest read. |
| BC8 | **Corrected.** | Read; `bc8_…` passes. |
| Plugins' records | **Sound but for BH1; one guard untested (BH4); one test shows less than it says (BH4).** | Seven guards off, one at a time: each fails the tests named in the status table (version check of a record; the conflict when numbers are no longer a run's own; no number kept past a failure; what was written since; other formats count as not read; the readings before and after the late saves, each). Orders of events: read (below). |

### Plugins' records: what I followed (read, unless marked)

- **Written, rewritten, deleted, expired.** Every write, deletion, expiry and removal of a plugin takes the plugin's row first, and so does each transaction of a pass. A write number is given under that lock and committed with it, so no record can appear behind the place of a reading, unlike a revision. A pass reads up to the count of writes at its first transaction; a record rewritten meanwhile gets a higher number and is read by the reading after the late saves or by the next run. A record deleted between a reading and its recording is caught by the version check under the lock (demonstrated by the guard).
- **Holder rows of a record that is gone.** A pass sets `names_files` in the transaction that adds the rows; deletion, expiry and removal go by that flag. Sound, but untested (BH4).
- **A failing record in the middle.** The number is stored only while nothing failed in the run, and a batch that fails is rolled back with its number. Later batches and later plugins store nothing in that run. A batch that fails as a whole and then succeeds place by place stores nothing either, and the next batch's number then covers it truthfully.
- **Several instances.** Two passes with the same formats may lower `names_read`, never raise it past what one of them read, as long as the numbers count the same records. With different formats one of them ends with a conflict and reads again at its next run.
- **Version 4 to 5.** Migration `0015_names_read` adds two nullable columns and an index; every existing plugin row has no number and is read from the start by the first recording (suite: `what_plugins_keep_is_part_of_the_record_of_a_site`). A server on the code before writes with explicit column lists, so its writes work after the migration and still count; its removal of a plugin deletes the row. It does not know the mark 5 and collects nothing once it is set. Before the mark is set it collects on the old record, and it and the new code overwrite each other's reading of the items, which costs readings. Both are what the self-hosting guide says under "Upgrade".
- **Removed and installed again between runs:** the new row has no number, everything is read (suite).

### The parts of a late-save reading (read; unit tests pass)

- Parts lie one behind the other by (time, id); a part is closed after at least 20 revisions; at 128 parts they are joined two by two and the least size doubles. Stored, they stay below 32 KiB (unit test).
- A reading stored by the build before decodes as one part.
- The comparison is by count and XOR of ids. Two sets that differ and compare equal would need a removed and an appeared revision with the same id, or a chance of about 2^-74. Revision ids are made by the server in one place (`new_revision_id`); no import path sets them. So no saver can arrange it.
- Edges: a part that ends at the artificial place between revisions without a time and those with one; a part that spans both; revisions with the same time as a part's last one (read but not counted); an empty open part. I found no wrong join.

### Clock (read)

- With hourly runs, a set-back of more than an hour is always noticed while the clock is still behind when the next run begins. A set-back of an hour or less needs no notice: the reading starts an hour before `since`, which covers it.
- Not noticed, beyond what is documented: BH5.

## New findings

### BH1 (Low; demonstrated on SQLite, PostgreSQL and MariaDB). A plugin installed again while a pass reads its records, and read by another pass meanwhile, has later records passed over: a file a record shows is deleted

- **Where:** `keep_plugin_records`. A pass that has stored its place ends with a conflict when the row is no longer marked with its formats. A row that another pass marked meanwhile, for the plugin's new life, passes that check.
- **Scenario:** a pass has read the first 200 of a plugin's 250 records. The plugin is removed with its data and installed again and writes one record. A second pass (a recording on demand beside the job, or a second run of the job) reads it and stores 1 with the same formats. The first pass goes on with its old numbers: nothing lies between 200 and 250, and it stores `names_read = 250` beside `writes = 1`. The next 249 writes of the plugin do not count as new.
- **Evidence:** a temporary test built on `between_two_readings_of_records`. After the outer run: `writes = 1, names_read = 250`. A record then written by an instance with outdated formats, showing a file only through parsing, was not read; the file was collected.
- **Also (read):** a pass whose first batch was rolled back and recorded place by place has not "stored" its place, makes no check at all, and stores its old number over a plugin installed again.
- **Why Low:** removal, installation, a write and a whole second pass must fall between two transactions of the first pass, and then a save with outdated formats and a parse-only address.
- **Suggested fix:** give the plugin's row an identity that changes when it is created again (a random value or a creation time), remember it with the place, and end the run when it differs. At the least: end the run when `writes < until` or the stored number is below the pass's own place, never store a number above `writes`, and treat `names_read > writes` as "to read".

### BH2 (Low; demonstrated with reduced limits on SQLite, PostgreSQL and MariaDB). A part that takes longer to read again than a run lasts is never done, after one removed revision

- **Where:** `read_what_changed`: what was read again of a part is kept only when the whole part is done.
- **Evidence:** a temporary test. 45 notes, one revision a transaction, runs stopped after 12 batches, so a part of 20 takes more than a run. Nothing removed: the reading ends in 5 runs and the unused file is collected. One revision removed once, after it was read: 40 runs, then I stopped; `late` still stored, nothing collected.
- **In production (estimated, not measured):** a part holds between a 128th and a 64th of the reading. It outlasts a run only where the whole reading takes more than about 64 runs of pure reading: with the rates the status table reports, some millions of late saves with formatted text on a slow database, fewer if configuration and key/value entries take much of each run (the open AZ4 item). Then one removed revision in a part holds collection for good, where BC1 needed one in every round.
- **Way out today:** `corlith db record-file-uses`.
- **Suggested fix:** keep the place and what was seen so far of the part being read again; or split a part that differs before reading it again.

### BH3 (Low; demonstrated). A place that failed once and was repaired is named as the cause while runs are stopped before their end

- **Where:** the list of places that fail is replaced when a run gets to the end of its readings, or when another place fails. A run stopped in the late saves leaves it.
- **Evidence:** an item fails in one run and is repaired; three runs stopped after two batches; a day passes. `unreadable` still lists the item, the warning says "a stored place cannot be read, which holds it", and `corlith db check-file-uses` would list it and fail (read).
- **Consequence:** the reverse of the wrong reason BC1 reported. Nothing is deleted.
- **Suggested fix:** drop a listed place once a pass has read it; or store with the list the run that found it, and name it as the cause only if the last run to read places found it.

### BH4 (Low; demonstrated). One guard of plugins' records has no test, and one test does not show what it says

- **The guard:** a pass that finds a name in a record sets `names_files` on its row (`Stored::record`). Without it, all 104 tests pass on SQLite, and a temporary test shows the harm: a record written by an instance with outdated formats, read by a pass, then deleted, still holds its file, which is never collected. The status table does not list this guard. Rule 11 is not met for it.
- **The test:** `a_format_change_has_plugins_records_read_again` writes its record on the instance that just stored the narrower format. That instance has not looked at the formats again when a plugin writes, so it reads the text with the wider one: the file is recorded at the write (a probe showed one reference and `names_files` true before any pass). The assertions on the file "a format shows by now" and on its release at deletion therefore hold without any reading. The test still fails when records are not read again after a format change, through its assertion on a place that fails.
- **Suggested:** the test of the temporary probe (written with outdated formats, no reference, pass, one reference, delete, none); and in the existing test assert that no reference exists before the format changes, writing the record through an instance that holds the narrow format.

### BH5 (Info; read). Two statements about the clock are not true as written

- **ROADMAP, BC2 set forward:** "It cannot happen on SQLite, where a reading and a save are never open at once." Since the fix of BC4 the late saves are read outside the write transaction, and SQLite runs in WAL mode with several connections: a reading can pass a revision whose save has not committed. The window is the length of one save, so the risk is next to none, but the sentence is wrong and the item should not exclude SQLite.
- **ROADMAP and module documentation, BC2 set back:** named as open only when no run begins within about an hour. Also open: a clock set back by more than an hour and put right again before the next run begins (a failover to a server whose clock is behind, and back). The run sees a clock that is not behind, and saves made in between lie more than an hour before `since`. The state is the same as a transaction open for over an hour, and no stored value tells them apart.
- The condition "within about an hour" is more cautious than the code: the set-back is noticed whenever the next run begins less than the size of the jump after the last one began.

### BH6 (Info; read). Smaller points

- The health check shows the last answer also when a question fails or runs out of time, so a warning that no longer stands can stay shown, and a new one stay unseen, until a question succeeds. Each call logs. Before, the stored warnings were left out in that case.
- An instance reads a plugin's write with the formats it last looked at, and a plugin's write does not make it look. The reading by write number covers this in full; it is why the test under BH4 does not show what it says.
- A server on code from before plugins' records held files would not release rows a pass added for a record it deletes. The guide already says to stop such servers first.

## ARCHITECTURE, guides and ROADMAP

True to the code as far as I compared them (the paragraph on late saves and plugins' records in ARCHITECTURE; "Upgrade" and the points on collection in the self-hosting guide; `db check-file-uses` in the command-line guide; the four new ROADMAP items), with these exceptions: the SQLite sentence and the missing clock case (BH5), and BH1 to BH3, which no document names.

## Not checked

- Linux, CI, clippy, `cargo fmt`, a browser.
- The suite of the command-line crate, including `the_file_uses_record_is_checked_against_this_code`; the messages of `db check-file-uses` were read only.
- Guards not removed by me: the pause and "no lock" guards of BC4, how often a place is stored (BC5), the upper end for revisions without a time (BC8), the second guard of BC3, "noticed once" and `min(since, now)` of BC2, "read up to the last write at the start", "on demand, from the start", the warning after a day for records, the non-JSON record, the raised version.
- Guards were switched off on SQLite only.
- Any timing, memory or load: BC4 and BC5 were read, and the figures in the status table were not repeated.
- Two real processes, a real server on the code before, a real jump of a database's clock, and the job runner's own time limit: all simulated in one process by stopping a pass or setting stored state.
- The migration on a large table, and what it does while it waits for a lock.
- BH2 in production sizes: the threshold is an estimate from the rates in the status table.
- An optimised build.

**This is an agent review; human review of the security-critical change it covers remains outstanding.**
