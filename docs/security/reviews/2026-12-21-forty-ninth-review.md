# Forty-ninth security review — `0c4b02a..9df5e7f` and `bbd4e93..e1d1f7b`

**This is an agent review.** It was made by an automated reviewer that wrote none of this code. Human review of these security-critical changes (the hook bus on a closed application, deletion held to a listed set, the content file tools, job cancellation, the build sandbox's sweep, the local file store, the CI pipeline) remains outstanding and is not replaced by this document.

**Nothing was executed.** No cargo, test, build or Docker command was run and no file in the repository was written. Everything is from reading the two diffs and the tree at `24eec2a` (the merge of both ranges). "Closed" below always means "closed by reading". Status tables, commit messages and comments were treated as claims.

Labels: *confirmed* = the path was followed in the source; *plausible* = the path exists, whether it happens depends on behaviour not observed.

## Summary

- No High or Medium finding. 7 Low, 10 Info.
- The hook bus: I found no remaining reading that takes a closed bus for "nobody subscribed". Every decider goes through `idle`, `dispatch_checked`, `try_filter`, `filter_checked` or the now-failing `registrations_matching`; `providers`, `len`, `is_empty` and plain `filter` have no deciding caller outside tests.
- `delete_exactly` holds as claimed for the removed set, the rewritten set and a translation made meanwhile. Residue: a lock-order edge (AP6), only the latest version compared (AP7).
- The local file store's new checks are real but its module comment overstates them: `.tmp` is unchecked (AP1) and every operation is check-then-use (AP2).
- `remove_overdue` trusts a label and the local wall clock (AP5).
- CI: no secret, read-only token, `pull_request` trigger, actions pinned by commit; no workflow-command injection through the annotation was found. Container images are tags, not digests (AP11), and annotation text is less filtered than the module says (AP10).
- No test removed, none ignored, no assertion on access or refusal weakened. Added text uses no other system's name or the listed terms; all ten commits carry a sign-off and no AI or session trailer.

## Findings

### AP1 (Low; confirmed). The file store's `.tmp` directory is never checked for a link
`crates/corlith-media/src/storage/local.rs:112-122` (`put` creates `<root>/.tmp/<id>.part`), `:204-221` (`sweep_abandoned` lists `<root>/.tmp` and removes old `*.part` files), module comment `:4-6`.
Scenario: `<root>/.tmp` is replaced by a link to a directory outside the root (someone with write access to the root). Every upload's bytes are then first written outside the root (`create_new` there; the rename back fails across file systems and the copy is removed, or succeeds on the same one), and the hourly sweep deletes any file named `*.part` older than its bound in that outside directory. The comment says "nothing outside the root is created, read or removed through a link". Also `parent_inside` (`:76-84`) creates the first segment in the root before anything is checked ("each is checked … before anything is created in it" is true from the second segment on).
Fix: `check_inside(<root>/.tmp)` plus `symlink_metadata` says it is a directory, in `put` and `sweep_abandoned`; a Unix test with `.tmp` linked outside (nothing created or removed there).

### AP2 (Low; confirmed). Every operation of the file store checks, then uses the path again
`local.rs:149-150` (`get`: `canonicalize` then `File::open`), `:168-171` (`delete`), `:183-184` (`metadata`), `:79-84` and `:128` (`put`: directory checked, next one created, later the rename).
Scenario: a directory (or the file) is swapped for a link between `check_inside` and the open, remove or rename; the link is followed. Needs local write access to the store and a race, so Low. Hard links to outside files are not looked at at all. The module comment claims the absolute, and the ROADMAP has no residue line for the file store (its AL6 line is about the content directory).
Fix: open without following links relative to a held directory handle (per-component no-follow opens), or open first and compare the opened handle with the checked path (device and file number); otherwise say the residue in the comment and the ROADMAP.

### AP3 (Info; confirmed). The store's link tests are Unix-only and no Linux run is recorded
`crates/corlith-media/tests/storage.rs:139-181` (both tests `#[cfg(unix)]`). On Windows (junctions, directory links, `\\?\` forms) the behaviour is by reading only: `new` stores the canonical root (`local.rs:44`), so both sides of `starts_with` are in the same form, and a root that is itself a link is resolved once; a later swap of the root or a parent makes every operation fail closed. Missing-file answers are unchanged by reading (`NotFound` from `canonicalize` maps as the open's did; `delete` of a missing parent is still `Ok`).

### AP4 (Info). Cost per read
One `canonicalize` (a blocking-pool call, one lookup per path component) is added to every `get`, `metadata` and `delete`; `put` makes two calls per key segment even when the directories exist. Bounded and small; worth knowing on the file-serving path.

### AP5 (Low; confirmed by reading, effect plausible). `remove_overdue` kills by label and local wall clock alone
`crates/corlith-kernel/src/assistant.rs:316-326` (deadline = starter's wall clock + limit + 30 s), `:399-408`, `:1056-1090`.
- Several machines on one Docker daemon, or one machine whose clock is stepped forward: a sweeping process whose clock is more than about 30 s ahead of the starter's kills builds still within their time. The build then fails (closed), reported as the draft's failure.
- Ownership is not checked: any running container on the daemon carrying `org.corlith.sandbox.deadline` with a past number is killed, whatever its name, image or installation (another site, another test run).
- Label spoofing by build code: none found. The label is set by `docker run`, overrides an image's own label, cannot be changed from inside, and no Docker socket is mounted (`:1459`). A non-numeric label is left alone; ids are checked to be hexadecimal.
- Every build waits up to 20 s for the sweep when Docker is slow (`:1109`).
Fix: carry the allowed duration and compare with the daemon's own start time and clock (`docker inspect` `.State.StartedAt` against `docker info` `.SystemTime`), add an owner label (installation id) and filter on both; tests for a skewed clock and for a foreign container.

### AP6 (Low; plausible). A new lock edge between a translation's creation and a deletion
`crates/corlith-entity/src/service.rs:233-247` (creation: `recheck` share-locks referenced targets, then a second statement share-locks the original), `:802-803` (deletion: one exclusive lock over the set in id order, `storage.rs:341-345`), `:745-893` (the deletion's transaction is not under `write`'s retry).
Scenario (Postgres, MySQL, MariaDB): a translation of O that references X, where X is in O's deletion set and has the higher id (a later-made item that goes with O). Creation holds share(X) and waits for share(O); the deletion holds exclusive(O) and waits for exclusive(X). The database ends one of them. The creation is retried; a deletion chosen as victim surfaces a storage error, not a conflict, and a prune stops there. No data is lost or deleted unlisted. SQLite: one writer, no edge.
Fix: lock the original together with the reference targets in one ordered statement; map a deadlock in `delete_inner` to a conflict or run its transaction under `retry_transient`; a test with the two interleaved.

### AP7 (Info; confirmed). `delete_exactly` compares only the latest version of what it removes
`service.rs:817-824`; `tools/files.rs` `Doomed::hold`. The digest lists both the current revision and the latest; the hold compares `latest_revision_id()` only. An item with a version in review whose current revision is rewritten meanwhile (a reference taken out by another deletion) while its pending version stays is deleted at a current revision nobody listed. Narrow, and the item is one the dry run listed for deletion. Compare both, as the digest does.

### AP8 (Info; confirmed). Prune: the menu comparison has no test, and links go first
`tools/files.rs:2385-2396`. The builder admits no test reaches the `*stored != links.stored` comparison alone (rule 11 is not met for it; `save_menu_over` holds the write to the menu read, `paths/changes.rs:588-599`). A run stopped by an item's conflict has already removed the links; the ROADMAP residue speaks of deletions only.

### AP9 (Info; confirmed). Formats of a list are named as a set
`tools/files.rs:815-841`. `[ {plain, A}, {full, B} ]` changed to `[ {full, A}, {plain, B} ]` reads `(format full, plain)`, the same as a change of text alone: which text moved into the less filtered format is not shown as a change. Every format written is still named. An element that does not parse as formatted text is left out of the names (the save's own check is what refuses it). Name per element, or show the arrow whenever any element's format differs.

### AP10 (Low; confirmed). Annotation text is wider than the module says
`xtask/src/failures.rs:7-8` against `:66-99`; `.github/workflows/ci.yml:98-100`.
- `failures.rs` promises "never the text of a panic or of a test's output", but any output line of the right shape is kept, and a failing test's captured output is printed back line by line: a line a test printed that starts with `error: `, `SUMMARY: `, `Diff in `, or `thread '…' panicked at <anything>` becomes public annotation text.
- The cgroup step copies whole log lines matching `^error`, `^Failed` or `signal: ` anywhere, and does not escape a carriage return.
No workflow command can be injected through either (one line; `%`, CR, LF escaped in xtask; `:` and `,` in the title). No secret is in reach today. The log itself is passed through to the step's output as before, so a test that prints a workflow command is still read by the runner (unchanged, and a pull request's own code could do so anyway).
Fix: keep `error:` lines only outside a test's output block (after `---- … stdout ----` until `failures:`), require the place after `panicked at ` to look like `path:line:col`, escape CR in the workflow step, or correct the comment.

### AP11 (Low; confirmed). Images are built from and pulled by tag, not digest
`xtask/src/main.rs:189-200` (new in this range: every test task and CI now builds the sandbox image and runs `debian:trixie-slim`), `docker/dev.Dockerfile:17,19`, `compose.yaml:13,36,54,75,101,115`. Actions are pinned by commit; the images that CI runs, and the image untrusted drafts are confined by, are not. The job token is read-only and no secret is present, so the exposure in CI is a poisoned build; on a developer's machine it is code run by Docker.
Fix: `@sha256:` digests for every base and service image, updated by a scheduled job.

### AP12 (Info). The cgroup step relies on `pipefail` implicitly
`ci.yml:85-97`: `if … | tee "$log"` reports the test's status only because `shell: bash` makes the runner pass `-o pipefail`. Remove that line and the step always passes. Add `set -o pipefail` in the script.

### AP13 (Info; confirmed). The AN17 clock changes are test-only, and remove a real-time bound from the tests
`paths/follow_ups.rs:585` and `governance/mod.rs:2769-2775` are `cfg(test)`; nothing in production changed. The two tests now stand the runtime's clock still, so they no longer show that a batch of 200 records finishes within the stop's grace (a tenth of the lease) in real time, which is the relation that failed on a busy machine. Outcome assertions are unchanged, and the first test is stricter (a job seen pending now fails it). Record the production relation (batch size against lease) as an open item or test it apart.

### AP14 (Info). A handler that never yields now ends "lease lost" on timeout and on cancellation too
`crates/corlith-jobs/src/queue.rs:945`, `:987-991`, `:1054-1062`. As a dead process would: the job is recovered when the lease runs out (`recover_expired` honours a requested cancellation, `:1278-1292`) while the old handler may still occupy a thread. By design, and safer than before; whether each such recovery counts toward `max_attempts` was not followed.

### AP15 (Info). The raised count in `listing_work_never_leaves_its_task`
`crates/corlith-kernel/tests/thirty_first_review.rs:183-188`: 13 to 15. The file has exactly 15 matching lines; the two new ones are `spawn_blocking` in the tests' clock (`follow_ups.rs:1118`, `:1128`). Not a weakening. The check is a per-file ceiling that cannot tell test lines from production ones (as before).

### AP16 (Low; process). AN15 and AN5 are still open
- AN15: nothing in `bbd4e93..e1d1f7b` records that `corlith-cli`'s `cfg(unix)` code compiled and its tests ran on Linux; the ROADMAP says the fuzz targets ran in a Linux container and CI was "not yet seen green".
- AN5: "a field left out stays" is still without the owner's recorded decision (now named in the dry run and the ROADMAP).

### AP17 (Info). What `carry-unknown` shows escapes control characters only
`crates/corlith-cli/src/audit.rs:43-63`: JSON escaping stops escape sequences; direction-changing and other format characters in a row's `action`, `by` or `summary` reach the operator's terminal as they are. The writer of such a row can already write the database.

## Attacked, no finding

- **Closed bus.** `registrations_matching` copies under the read lock, then reads the flag (`corlith-core/src/hooks.rs:246-262`, `:335-340`). `access_hooked` answering "yes" only moves anonymous searches into the hooked share of the rate limit (`search.rs:294-304`). `bypass_reason` then never caches. Shared props are an error: a page fails, none is served without its handlers; nothing is exposed. `field_access_hooked`, `present_hooks`, listings and search already read `idle` with "error is yes" or clear the tree. The remaining plain `dispatch` callers (`queue.rs:1271`, `paths/resolve.rs:223-228`, cache invalidation) only notify.
- **Deletion.** New referrers are caught in the transaction (`service.rs:844-855`); rewrites are written only over the compared revision; a translation is seen (`translations_of`, read at READ COMMITTED on MySQL and MariaDB) or refused under the original's lock; `EntityService::create` is the only insert of a translation. `Doomed::hold` allows only for what the same run removed or rewrote. `remove_listed` keeps the operator check, the type and delete-access checks and the recording.
- **Import.** The digest covers each file's text, outcome, changes, what is left, and the id and revision it writes over; the manifest only refuses. `--expect` is compared before the `started` record. Stand-in ids are never saved. `left` is in the digest.
- **`committing`.** Made before the commit is awaited on all six entity write paths; a failed commit disarms it; the one plain commit left (`service.rs:1208`) notifies nothing.
- **TLS test.** Each case accepts only its own reason, in either wording, and still asserts no request reached the server; the accepted texts name the host or the expiry.
- **Tests.** No test function removed, no `#[ignore]` added; removed assertions were replaced by exact ones.

## AN1–AN18

| Id | Judgement (by reading) |
|---|---|
| AN1 | Closed |
| AN2 | Closed (AP9 residue) |
| AN3 | Closed for count, caps and offer; `required` and save handlers admitted open |
| AN4 | Closed at the deletion; partly for the menu comparison (no test, AP8); AP6, AP7 |
| AN5 | Not closed: owner's decision open (the value left is now named) |
| AN6 | Partly, as claimed; AP5 new |
| AN7 | Closed |
| AN8 | Closed, with the admitted residue |
| AN9 | Closed |
| AN10 | Closed (AP17) |
| AN11 | Not fixed (Info, admitted) |
| AN12 | Closed (its test was not run without the guard, admitted) |
| AN13 | Closed |
| AN14 | Closed |
| AN15 | Not closed: no recorded Linux run |
| AN16 | Closed as documentation |
| AN17 | Closed by reading (test-only; AP13) |
| AN18 | Closed |

## Counts

0 High, 0 Medium, 7 Low (AP1, AP2, AP5, AP6, AP10, AP11, AP16), 10 Info (AP3, AP4, AP7, AP8, AP9, AP12, AP13, AP14, AP15, AP17).

## Verdict for the public `main`: go with conditions

Before this tree goes to `main`:
1. **AN15 / AP16** — the whole workspace built and tested on Linux (the `cfg(unix)` code of `corlith-cli` and the new `cfg(unix)` file store tests among it), the run recorded green.
2. **AN5** — the owner's decision on "a field left out of a file stays".
3. **AP1** — `.tmp` checked in `put` and `sweep_abandoned`, with its test.
4. **AP2** — the file store's module comment made true or corrected, and the residue in the ROADMAP.

Before the first release: AP5, AP6, AP10, AP11, and the Info items worth a line of code (AP7, AP8's test, AP12).

## Not examined

- No build, test or container run on any platform or database; the builder's "fails without the guard" claims were not repeated. Whether `try_update` exists on the pinned toolchain is a reading.
- `plan_delete`'s `policy`, `references::detach`, `prepare_as` and `recheck` line by line; how a rewrite treats an item's pending version (inferred).
- `save_menu_in` / `write_documents_over` beyond their comments; `items::offered_fields`; `content_files.rs`; the command line's `--expect` wiring.
- `lock.abandon`, `governance::lock_for_records_within`; whether a lease recovery counts an attempt.
- `.github/workflows/fuzz.yml` and any workflow but `ci.yml`; the Dockerfiles beyond their `FROM` lines; `frontend/`.
- The ptrace path of AN6; Docker's behaviour for paused or restarting containers under `docker ps`.
- Windows behaviour of `canonicalize` under sharing violations and of rename over an open file.
- The guides beyond a wording scan; everything on the branch outside the two ranges.

**This is an agent review; human review of the security-critical changes it covers remains outstanding.**

## Status of AP1–AP17 (added by the author of the fixes)

"Fixed" means written and tested by the author, awaiting independent verification. Tests:
`corlith-media` `tests/storage.rs`; `corlith-entity` `tests/translations.rs`, `tests/retry.rs`,
`tests/stages.rs`; `corlith-kernel` `src/tools/files.rs`; `corlith-cli` `src/audit.rs`,
`tests/content_files.rs`.

| Finding | Status |
|---|---|
| AP1 | Confirmed, fixed: `.tmp` must be a directory of the root itself, never a link, for a write, for the sweep and for removing the file of a failed write; the root is checked before the first directory of a key is made |
| AP2 | Confirmed, narrowed. A file is opened first and then compared with the one its path leads to inside the root; a write compares its temporary file when it is made and again after the body was received, and checks the object's directory again before the rename. Every call is still by path: what remains is in the module comment and ROADMAP. Two checks have no test of their own, because only a swap in the moment between two calls reaches them: the comparison as soon as the temporary file is made, and the sweep's check before each removal |
| AP3 | The tests with linked directories run on Windows with junctions, which need no administrator right. A link to a file needs one there, so that test stays Unix-only. No Linux run was made for these fixes (ROADMAP) |
| AP4 | Nothing to fix. The cost changed: `get` opens the file, resolves its path and opens it once more to compare; `put` compares twice |
| AP5 | **Not fixed.** It belongs to the owner of the plugin build area; ROADMAP open item |
| AP6 | Confirmed, fixed: a new translation locks its original and what it references in one statement, in id order. A deletion that loses a lock conflict is run again, its hooks once, and is a conflict with nothing deleted when it loses every time |
| AP7 | Confirmed, fixed: a held deletion compares the current revision and the latest one |
| AP8 | Test added for the menu comparison alone. The order stays, links first: the other way round, a stopped run leaves links to deleted items that no later prune would remove. The run's error, ROADMAP and the guide now say that the links are already gone |
| AP9 | Confirmed, fixed: a list whose elements differ in format is named element by element, each against the stored one at its place |
| AP10 | Not in this change: handled apart, with AP11 and AP12 (`xtask`, the workflows and the Docker files) |
| AP11 | Not in this change: see AP10 |
| AP12 | Not in this change: see AP10 |
| AP13 | Not in this change: ROADMAP open item |
| AP14 | Not in this change: by design, as the review says |
| AP15 | Nothing to fix |
| AP16 | Not in this change: AN15 needs a recorded Linux run, AN5 the owner's decision (ROADMAP) |
| AP17 | Confirmed, fixed: control characters JSON leaves as they are, characters that are not seen and those that change the direction of text are written as `\u` escapes |
