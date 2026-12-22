# Forty-seventh security review — `git diff 74beae8..7ccaa55` (branch `foundation`)

**This is an agent review.** It was made by an automated reviewer that wrote none of this code. Human review of these security-critical kernel changes (the strict reader for content files, the import and prune rules, the hook bus on a closed application, job cancellation, the operator's carry of a stuck record, the build sandbox's own time limit) remains outstanding and is not replaced by this document.

**Nothing was executed.** No cargo, test, build, migration or Docker command was run; no file in the repository was written. Everything is from reading the tree at `7ccaa55` (the files reviewed are byte-identical in the working tree at `bbd4e93`), the three commits `d63bbda`, `3b0f1d2`, `7ccaa55`, and the YAML library's source in the cargo registry (`serde_yaml_ng-0.10.0/src/de.rs`). "Would fail without the guard" is judged by reading each test against the code. The builder's status table, commit messages and comments were treated as claims. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.** *Confirmed*: the path was followed in the source. *Plausible*: the path exists; whether it happens depends on behaviour not observed.

## Summary

- The forty-fifth review's Medium (AL1) is closed at the invariant: an import now changes only what a file gives, and a same-site export-then-import is a no-op in the plan (`corlith-kernel/src/tools/files.rs:800-876`, `content_files.rs:403-412`). I found no path by which an export followed by an import on the same site loses or changes a value.
- The strict reader (`content_files.rs:529-541`) is sound as far as I could attack it: no bypass of the duplicate, finiteness, element, text or depth checks was found, and no document was found that the strict pass and the later typed parse read differently in a way that matters. Residue is Info only (AN11).
- No High or Medium finding. Ten Low findings: four are fixes that stop short of the invariant their status line claims (AL2, AL3, AL8, AL9 → AN4, AN3, AN2, AN1), one is a consequence of the new import rule that needs the owner's decision (AN5), two are about the queue and notification changes (AN7, AN8), one about the build sandbox (AN6), one about `carry-unknown` (AN10), and one is that the Unix half of the disk code has never been compiled (AN15).
- No test was removed. No assertion about access or refusal was weakened. One test check became slightly narrower (AN9). `f10_a_retagged_image_is_refused` is unchanged but for a tag unique to the run.
- `d63bbda` changes no order of checks or writes (AN-none; see "The build fix").
- Wording and attribution: no added line uses another system's name or the terms listed in the brief; the three commits carry a sign-off and no AI or session trailer.

**Counts:** 0 High, 0 Medium, 10 Low (AN1–AN8, AN10, AN15), 8 Info (AN9, AN11–AN14, AN16–AN18).

## Findings

### AN1 (Low; confirmed). AL9 is not closed at the invariant: the upload scan still reads the flag before the registrations
`corlith-media/src/scan.rs:79-85`: `if hooks.is_closed() { refuse }` then `if hooks.providers(HOOK_SCAN).is_empty() { return Ok(()) }`. `HookBus::providers` (`corlith-core/src/hooks.rs:244-249`) is an unchecked `snapshot`.
Scenario: the bus closes (`close` on another thread) between the two statements. `providers` is empty, the function answers `Ok(())`, and an upload is accepted with no scanner having seen it. The window has no await, exactly as the `try_filter`/`idle` window AL9 asked to be reordered; the status line says "One mechanism: `HookBus::checked_snapshot` … behind `try_filter`, `idle` and `dispatch_checked`", and this fourth reader was left with the wrong order.
Related, not followed to an effect (Info within this finding): `corlith-kernel/src/access.rs:754-772` (`access_hooked`) and `pages.rs:471` (`bypass_reason`) read `registrations_matching` unchecked, so on a closed bus they answer "no hooks"; `shared.rs:142` uses the unchecked `filter` for page props (a closed bus leaves the props unfiltered).
Fix at the invariant: `scan::run` asks `hooks.idle([HOOK_SCAN])?` (error → "the scanner is unavailable"); make `providers` and `registrations_matching` either private to non-deciding callers or give them checked forms, and have `access_hooked` answer "yes" (its documented "Unknown: yes") on a closed bus. Test: the unit test in `hooks.rs` extended to `providers`-based deciders, or a scan on a closed bus through each reader.

### AN2 (Low; confirmed). AL8 is closed only for an existing body that already holds formatted text
`corlith-kernel/src/tools/files.rs:784-788` (`format_change` is set only when `stored` exists), `:870-872` (a formatted-text field under `values` is taken as given, never compared for format), `:932-953` (a new item: `changes` from `new_item`, no format named).
Scenarios, each with the dry run saying only `fields.<name>`:
- A contributor adds a new file with `published: true` and `body_format:` set to the site's least filtered format. The dry run prints `created (title, fields.body, key, published)`. This is the most direct form of the scenario AL8 described, and it is not named.
- An existing item whose body is empty gains a body in that format.
- Any other formatted-text field (`values: { summary: { format: …, value: … } }`) changes its format.
The test (`a_dry_run_names_a_format_change_and_refuses_a_crafted_file`) covers only the stored-body case.
Fix: name the format of every formatted-text value a file gives whenever it is new or differs from the stored one — `fields.body (format basic)` for a new value, `(format a → b)` for a change — for the body and for fields under `values`; consider the `--allow-format` list (ROADMAP) before the first release.

### AN3 (Low; confirmed for the plan, plausible for the refusal). A deferred reference is checked in the plan only for its type
`tools/files.rs:664-720` (`resolved_reference`: only `target_subtypes`), `:938-945` and `:958-966` (the plan's `new_item`/`changed_item` are given `given.fields` without the deferred values), `:1374-1391` (the values enter at the commit).
The status line and the comment at `:661-663` say "nothing about a reference is left to the commit but its id". What the plan does not see: how many values the field takes (a list of two created items in a single-value field), `items::capped` (`MAX_FIELD_VALUES`, `items.rs:328-345`), and anything else the save's checks apply to a reference. A file failing one of these passes the dry run and fails at the commit after earlier items were saved — the AL3 defect for every rule but the one tested.
Fix: run the plan's `new_item`/`changed_item` with the deferred values present, each created item standing in under a placeholder the reference check accepts for this run; or apply the count and cap checks explicitly. Test: two created items referenced from a single-value field; nothing written.

### AN4 (Low; confirmed). The prune digest is not compared under the read the deletion uses
`tools/files.rs:1955-1970` (the set and what goes with each item, read in the plan), `:2046-2074` (digest compared, then `remove_item` one by one, then `change_menu`); `tools/site.rs:931-947`; `corlith-entity/src/service.rs:690-766` and `:795-860` (`delete` plans its own cascade again and deletes that).
- `remove_item` holds only the root item to its revision. What goes with it is planned again inside the deletion. An item that gains a `cascade` reference, or a translation added, after the plan and before that item's turn is deleted without being in the digest or the listing; an item listed under "with it" that was edited meanwhile is deleted at its new revision. The window is the length of the run (the items before it), not just plan-to-commit.
- Referrers whose reference is `set_null` are rewritten by the deletion (a new revision each, "Removed references to deleted entity …", `service.rs:691-715`). The dry run does not name them and the digest does not cover them: a prune changes items its dry run did not list.
- Links: the digest holds (menu, key). `change_menu` reads the menu again at the commit and applies `without` (`:1838-1847`), which drops a doomed link with everything below it as stored then; a link is identified by its key alone, so a link repointed since the dry run is removed all the same.
Fix: pass the planned set (ids and revisions of what goes with the item) to the deletion and compare it under the deletion's row locks, a difference being a conflict; list and digest the referrers a deletion rewrites; put each doomed link's stored form (or the menu's stored document hash) in the digest and hold the menu change to the menu the plan read. Test: add a cascading referrer between plan and commit (a hook in the test's write path); the prune is refused.

### AN5 (Low; confirmed; owner's decision). A value removed from a file stays on the site, and the import says "unchanged"
`tools/files.rs:800-876` (`fields_of`), `content_files.rs:337-341` (`kept`), `docs/ARCHITECTURE.md` "A file changes only the fields it gives".
AL1 offered three fixes; the builder took two at once: export marks what it cannot write as `kept`, **and** import never clears a field a file omits. With the second, `kept` has no effect on what an import does (it is validated and then ignored), and the files no longer determine the site: a contributor (or an operator redacting a published value) deletes `values.notice` from a file; the dry run and the run both report the file `unchanged`; the value stays published. An import is idempotent but does not converge, and nothing tells the operator the site holds values its files do not. This replaces the rule "a file is the whole of what it carries", which the forty-fifth review listed among the owner's decisions; I found no record that the owner chose the new rule.
Fix (either): keep "omitted is left" and have the dry run and result name every non-empty carried field the item holds that the file neither gives nor marks `kept` (`fields.notice (left as it is; not in the file)`); or clear omitted carried fields again now that export marks everything it cannot write, naming each `(emptied)`. Test for whichever is chosen.

### AN6 (Low; plausible). The in-container limit can be held by the code it limits
`corlith-kernel/src/assistant.rs:336-345` (`--entrypoint timeout … --kill-after=5 <limit+10> sh -c <script>`, same user `10001:10001` as the build, `--cap-drop ALL`, `no-new-privileges`).
What holds: `timeout` is the container's first process, so when it exits every process in the container is killed — moving to another session or process group, or ignoring `TERM`, does not let build code outlive it; it kills `sh` by id with `KILL` after the grace; `STOP`/`KILL` sent to it from inside are dropped by the kernel; the container cannot set the clock.
What does not: `timeout` runs as the same user as the untrusted build code (a build script or procedural macro), and the default seccomp profile of current Docker allows `ptrace`. Where the host's ptrace restriction permits tracing a non-descendant (scope 0, the default on several distributions), build code can seize process 1 and leave it stopped; the alarm is then never acted on. This matters only in the case the change exists for — the starter died — but in that case the limit is defeated and the container runs until someone removes it (CPU, memory and process limits still hold). Build code can also send `TERM` to process 1 to end its own build early (harmless).
Fix at the invariant: a limit the container cannot touch. Label each container with its deadline and have the kernel process remove expired `corlith-draft-*` containers at start-up and before each build; or run the limiter under a different user than the script (so it is not traceable); or a seccomp profile without `ptrace`/`process_vm_writev`. Test: the orphan test with a script that traces and stops process 1.

### AN7 (Low; confirmed). `stopped` hands a job back while its handler may still run, discards a result that arrived, and has no test that fails without it
`corlith-jobs/src/queue.rs:944-951`, `:972-975`, `:988-991`, `:1042-1047`.
- After `ABORT_WAIT` (10 s) the job is released (made pending, attempt not counted) though the handler has not stopped: the comment's "never while another instance could claim it" does not hold for a handler that does not yield, which is the only case where the wait matters. The job then runs twice at once, fenced only by its token for recorded effects.
- `stopped` awaits the handle and drops what it returns. A handler that finished between the last poll and the abort (the select chose the deadline or release branch first) has returned `Ok(())`; the outcome recorded is still `Released` or `TimedOut`, and a released job runs again though it succeeded. Not new in kind (the old code aborted and released too), but the result is now in hand and thrown away.
- During the wait no heartbeat is sent; the lease may run out and the release's compare-and-swap then changes nothing (safe).
- No deadlock was found: the wait is bounded, and no branch awaits a handle whose result was already taken.
- The builder's admission is accurate: `shutdown_lets_jobs_finish_then_hands_back_the_rest` passes without the wait. A test that fails without it is possible: a handler that, once started, blocks its thread for some hundreds of milliseconds (no await) and records when it stops; raise the release during that; assert the job's row is not pending before the handler's stop was recorded. Rule 11 is not met for this part until such a test exists.
Fix: past `ABORT_WAIT`, do not release — leave the lease to run out (outcome `LeaseLost`), as a dead process would; have `stopped` return the join result and record `Succeeded` when the handler had finished; add the test above.

### AN8 (Low; plausible). A save cancelled inside its commit still loses its notifications without a trace; the new test's assertion is loose
`corlith-entity/src/service.rs:764-767` and `:1686` (`Notifying` is created after `tx.commit().await` has returned), `corlith-entity/src/hooks.rs:351-395`; `corlith-entity/tests/hooks.rs` (`notifications_cut_short_by_a_cancelled_save_are_counted_as_lost`).
- A task aborted while it awaits the commit, after the database has applied it, is dropped before any `Notifying` exists: committed, nothing notified, nothing logged or counted. ARCHITECTURE now says a save "cancelled between its commit and its last notification … loses the rest the same way, logged and counted too".
- The test asserts `lost_notifications() > before` on a process-wide counter. Any other test of the same binary that loses a notification on a closed bus while this one runs makes it pass without the guard. Its comment promises "the other direction: a save that finishes loses none", which is not asserted.
Fix: create the guard before the commit is awaited, armed to log "committed or not unknown; notifications not sent" if dropped, disarmed on a failed commit; make the counter observable per service (or have the test hold a lock the other closed-bus tests take) and assert equality in both directions.

### AN10 (Low; confirmed). `audit carry-unknown` can turn a genuine record into an invalid one at once, cut to 8 KiB, without showing it
`corlith-kernel/src/paths/follow_ups.rs:748-801`, `:807-817` (`bounded`); `corlith-cli/src/audit.rs:21-37`.
The command is the operator's only (checked in the kernel, `:749-753`), needs `--yes`, runs under the record gate, reads the row again under it, refuses a known action, and writes a `content.record_invalid` record made by the operator: it is confirmed and audited, and it cannot be reached by anyone else. What it allows:
- No age is required. During a rolling upgrade or just after a rollback, a row a newer release wrote seconds ago — a genuine record that the newer release would carry properly — can be carried as invalid by an operator on the older binary. The genuine record is then gone for good.
- `by` and `summary` are each cut at 8 KiB; what lay beyond is lost, and the row is removed in the same step.
- `--yes` is asked without showing what the row says (action, item, age); the operator confirms an id.
- Whether `lock.abandon` undoes the audit record when `remove_content_records` fails was not followed; if it does not, a retry writes a second record.
Fix: refuse a row younger than `STUCK_AFTER` (the same bound that makes it "stuck"); print the row's action, item and age and what will be cut before asking; refuse (or require a second flag for) a row whose content would be cut. Test for the age refusal.

### AN15 (Low; confirmed as a gap). The Unix half of `corlith-cli/src/files.rs` has never been compiled or run
`corlith-cli/src/files.rs:183-187` (`O_NOFOLLOW | O_NONBLOCK`), `:199-203`, `:250-254`, the test at `:531-569`, and the Unix branch of `a_write_never_goes_through_a_second_name` (`:452-453`).
By reading, it should compile (`custom_flags` takes the `c_int` the `libc` constants are; `MetadataExt::{dev, ino, nlink}` are in scope where used; `libc` is declared for `cfg(unix)` only), and the logic is right: the open does not follow a final link and does not wait on a pipe, the opened file must be the walked entry by device and file number with one name, a write refuses a file with a second name. But Unix is the platform the server is deployed on, these lines are the read-side and write-side link controls there, and neither the compiler nor a test has seen them. The builder says so plainly; it remains a condition, not a residue.
Fix: build `corlith-cli` and run its tests (and the workspace lint) on Linux before the tree is published; record the run.

### AN9 (Info). `an_endless_compile_is_killed_at_the_limit` now checks only the containers its poll saw
`corlith-kernel/tests/assistant_checks.rs:322-365`. Before: no container with the prefix may exist afterwards. Now: every name a 200 ms poll saw while the check ran must be gone, and at least one was seen (new, stricter). A container of this run that the poll never saw is not checked. The prefix is now unique to the run, so the old whole-prefix check could have been kept as it was without interference from other runs. Add it back beside the new one. Not a weakening of an access or refusal assertion.

### AN11 (Info). The strict reader: what was attacked, and the residue
`corlith-kernel/src/content_files.rs:529-541`, `:544-557`, `:564-587`, `:603-740`.
- Budgets: an alias is replayed through the same visitor, so each repeated element and each repeated text is charged again; a key is charged as text (`:729`); a text is charged before it is copied (`:683-687`). A key is allocated by the library before it is charged, at most one file's size at a time. Tagged values reach `visit_enum`, which the visitor does not accept: refused. 128-bit integers: refused. More than one document, or an empty one: refused by the library on both passes.
- Before any budget: the library loads every event of the document first (`de.rs:123-127`). A 1 MiB file of two-byte flow elements is some hundreds of thousands of events with an allocation each — tens of megabytes, transient, once per pass, three passes per file (two in `strict` when `&` or `*` occurs, one typed). Bounded by the 1 MiB file bound; not by `MAX_ELEMENTS`.
- Strict pass against typed pass: both use the same library on the same text; keys are read as text in both (`1:` and `"1":` collide in both, so the duplicate check sees what the typed parse would merge). The typed parse reads `title: ~` as the text `~` and an empty `values:` as an empty mapping where the strict pass sees null; neither is exploitable. With `serde_json`'s default features (none of its special-key features are enabled in the workspace manifests) no mapping is read as anything but a mapping.
- `names_an_anchor`: every anchor adds at least two characters of text to some scalar or key in the rewritten document, or breaks its parse, and an alias needs an anchor; I could not build a document where the rewritten read equals the original. This is an argument, not a proof: the check is a comparison of two reads. A file that uses all 6,400 private-use characters and one `&` or `*` is always refused (false refusal only).
- Front matter: the first `\n---\n` ends it; a `---` line inside a quoted value ends it early and the YAML then fails to read; `--- ` with a trailing space is a second document, refused. `written()` (`:403-412`) checks every exported file reads back equal, which also covers values YAML would not carry as they are.
- One item whose file would not read back (a `json` value nested deeper than 24, a body over 1 MiB, more than 100,000 elements) makes the whole export fail, by name (`tools/files.rs:309-314`, `:395`): an editor's save can block the operator's export until the item's key is removed. Availability only.

### AN12 (Info). Export applies its total bound after building everything
`tools/files.rs:339-398`: every file is rendered into one map and `placed(&files)` checks 64 MiB at the end. A site with more keyed content than that builds it all in memory and is then refused; it can never export. Count as files are added; say the limit in the guide.

### AN13 (Info). An import cannot be held to the dry run the operator read
`tools/files.rs:1486-1502`, `:1588-1600`. The `started` record carries a digest of the plan, but the dry run does not print it and `content.import` takes no `--expect`. Files changed between the dry run and the run (a pull) are imported as they are then. Prune has the mechanism; import, which publishes, does not. Print the plan digest in the dry run and accept it as `--expect`.

### AN14 (Info). Temporary files left by a crash are never removed
`corlith-cli/src/files.rs:274`, `:312-316`. A `.name.<id>.tmp` left behind is hidden from reads and is not one of the layout's shapes, so no later export removes it. It holds an item's exported text (drafts included) with the default file mode, inside a directory meant for version control. Remove stale `.*.tmp` siblings of the layout's files at the end of a successful export.

### AN16 (Info). A draft in review leaves as a file that says `published: true`
`tools/files.rs:294-301`: the values are the latest version's, `published` is the stored item's. The published version's own text is not exported at all for such an item, and on a site where the type has no stages the file would create or update a published item with unreviewed text. On the same site and on a site with the same stages this is safe (the change becomes a version in review; a new published item of a staged type is refused). `Reads::latest_item` takes the pending version whenever one is recorded, `changed_item` only when the type still has a stage set (`items.rs:459-463`); where they differ the plan fails closed with a stale-revision conflict. Say in the guide that the file of an item under review holds the draft.

### AN17 (Info). The ROADMAP records a test that fails in the parallel suite
`docs/ROADMAP.md` (added line "Timing of one test: `…a_carry_out_job_whose_lease_runs_out_is_tried_again` … fails inside the parallel suite on the server databases (three of three runs)"). I did not run it. A tree whose own notes say a test fails under the normal suite is not shown green; settle it (the longer lease it suggests) before publishing.

### AN18 (Info). `operator_only` can be caught alone
`tools/files.rs:67-73`, `:1515`. The builder says removing `operator_only` from the plans is caught by no test because the reads refuse too. For `content.import` there is an input that reaches no guarded read: a directory holding only the manifest. `placed` succeeds, no item or menu is planned, and the commit writes two `content.import` records for any invoker holding `content.files` (an administrator does). In the shipped binary the command line makes only the operator's invoker (`corlith-cli/src/tool.rs:537`), so this is not reachable; but a test running that input as an administrator on the command-line front would fail without the plan's check and pass with it. Add it; the admission then goes away.

## The build fix (`d63bbda`)

Read side by side with its parent. The loop bodies were moved into `save_item`, `fields_now`, `save_menu` and `save_all` unchanged: deferred references are resolved before the item's save as before, items before menus, the first failure stops the run, the record after. Boxing changes where a future lives, not when it is polled. A cancelled future can leave an import half done at any await, exactly as before; since `3b0f1d2` such a run leaves a `started` record with no `completed` one. No finding.

## Other points attacked, no finding

- **Export then import on the same site.** Empty fields are not written and not touched; a reference with any unkeyed element is `kept` whole; the body is compared without regard to line ends and the stored value is kept when equal (`:764-783`); a staged item's draft is exported, compared and left. `kept` cannot hide a change: it never causes one, and `kept` with a value, or naming no field, is refused (`:820-833`).
- **A file touching what its dry run did not name.** Item changes come from `changes_of` over exactly the fields the file gives plus the title (`items.rs:383-399`), deferred fields are added, publication and key are named; the real run plans again with the same code and each update is held to the revision the plan read. Menu changes are named by link key. Exceptions are AN2 (format) and AN4 (prune's rewritten referrers).
- **Start and end records, partial failure.** `started` is written before any save and its failure stops the run; `completed` is written also on failure with what was done; a save's error is never replaced. Unverified by `audit verify` (ROADMAP, admitted).
- **Wrong-site directory for prune.** The digest holds item ids and revisions, so a digest from another site cannot match; the per-type and empty-directory refusals hold.
- **Disk code.** Temporary file made with `create_new` beside the target and renamed over the name; stale files removed last; links refused before writing; the admitted residue (a directory swapped between check and write; second names on Windows not detected but not written through) is accurately described.
- **Closed bus.** `close` sets the flag under the write lock, so copy-then-check is sound. `collect`, `try_filter`, `idle`, `dispatch_checked` all go through it. `alter_titles` now returns the error; nothing is cached on an error.
- **`timeout` as first process.** See AN6 for what holds.

## AL1–AL15

| Id | Closed at the invariant? | Test fails without the guard? | Judgement |
|---|---|---|---|
| AL1 | Yes | Yes (`an_export_imported_on_its_own_site_changes_nothing`; both directions in `an_import_updates_but_never_takes_down`) | Closed. The rule chosen has a consequence for the owner (AN5) |
| AL2 | Partly | Yes for the digest, the per-type refusal and the menu without its file | The set is named; it is not compared under the deletion's read, rewritten referrers are unnamed, links are identified by key (AN4); one transaction each (admitted) |
| AL3 | Partly | Yes for the type check | Only the type is checked in the plan (AN3); two records with one run id as claimed; no verifier (admitted); the plan digest is not shown to the operator (AN13) |
| AL4 | Yes, with the admitted residue | Yes (the record is asserted) | Record written before the files; file mode and `--published-only` open (ROADMAP) |
| AL5 | Yes | Yes | One version throughout; AN16 for what the file then says |
| AL6 | Yes on Windows by reading and test; Unix unproven | Yes on Windows (`a_write_never_goes_through_a_second_name`, `a_write_cut_short_removes_nothing`) | Unix code never compiled (AN15); residue accurately stated; AN14 |
| AL7 | Yes | Yes for each of the five checks in the unit tests; the integration test not for the anchor check alone (admitted, accurate) | Closed; AN11 residue |
| AL8 | Partly | Yes for the case covered | New items, an empty stored body and other formatted fields unnamed (AN2) |
| AL9 | Partly | Yes for `collect` (by reading; the builder reports it failed before); none can tell the order in `try_filter`/`idle` (admitted, accurate) | The upload scan still reads flag then registrations (AN1) |
| AL10 | Yes | Yes for the operator check, the known-action refusal and the 201 rows | Closed; AN10 for what the command permits |
| AL11 | Partly | Notifications: loosely (AN8). The wait: **no** (admitted) | AN7, AN8 |
| AL12 | Yes | Yes | Closed |
| AL13 | Yes | Yes for size, element bound, link comparison, passed-over files | Closed; AN12 |
| AL14 | Yes | Documents | The ARCHITECTURE sentence on a cancelled save overstates (AN8); "nothing about a reference is left to the commit but its id" overstates (AN3) |
| AL15 | Accurate | — | No test removed; none weakened on access or refusal. See below |

**Tests changed.** `an_import_updates_but_never_takes_down` asserts the new rule in both directions (the old assertion was the rule AL1 replaced). `content_goes_out_and_comes_back_as_the_same_files` asserts two records, the run id and the revision ids (stricter). The prune tests take a digest; a same-size change is added. `every_tool_records_what_its_definition_declares` now obtains the prune digest from a dry run first; the baseline is still taken after it. `an_endless_compile_is_killed_at_the_limit`: AN9. `f10_a_retagged_image_is_refused`: only the tag is unique to the run; assertions unchanged. `shutdown_lets_jobs_finish_then_hands_back_the_rest` gains an assertion that passes with or without the guard (AN7).

**The builder's admissions.** All three are accurate. AL11's wait: a failing test is possible (AN7) and should be written. `operator_only`: it can be caught alone (AN18). The Unix code: reads correct, remains unproven (AN15).

## Verdict: go with conditions

Before this tree goes to the public `main`:
1. **AN15** — build and test `corlith-cli` on Linux (the `cfg(unix)` code and its tests), and record the run.
2. **AN1** — the upload scan through the checked reading (`idle`), with its test; `access_hooked` answering "yes" on a closed bus.
3. **AN2** — the format of every formatted-text value a file gives named in the dry run and the result when new or changed, for new items and for fields under `values`.
4. **AN4** — the planned deletion set compared under the deletion's locks; rewritten referrers listed.
5. **AN3** — deferred references checked in the plan for count and caps, or the two sentences that say nothing is left to the commit withdrawn.
6. **AN5** — the owner's decision on "omitted is left as it is", and whichever is chosen, the dry run saying when an item holds a value its file does not.
7. **AN17** — the test the ROADMAP records as failing in the parallel suite settled, so the tree is shown green.
8. **AN8 (documents)** — the ARCHITECTURE sentence on cancelled saves made true or corrected.

Before the first release: AN6, AN7 (with its test), AN8 (the guard before the commit), AN10, AN12, AN13, AN14, AN18, and the residues the builder already lists in the ROADMAP.

## Not examined

- No build, test, migration or container on any backend or platform; the builder's mutation checks were not repeated. Whether the Unix code compiles is a reading.
- `corlith_display::offer` and `apply_offer` beyond their contract (that a field not named keeps its stored value); `check_draft` line by line (so which reference rules a save applies beyond type, AN3, is inferred); `save_change` for staged items; `create_item`.
- How translations store shared fields, and whether a change of an original through an import touches them.
- `governance::lock`, `lock_for_records_within`, `abandon`, and whether an audit record has a size bound (a `completed` record can name up to some 20,000 revision ids).
- The page-props filter and the callers of `access_hooked` and `bypass_reason` on a closed bus (AN1, noted only).
- The media and mail job handlers against an abort that now waits; `Worker::cancel` and the shutdown path beyond `execute`.
- The ptrace path in AN6 was not tried; it follows from the container's settings and the default seccomp profile.
- `docs/guide/site-builders.md` and the two catalogue files beyond the wording scan; `frontend/`; everything after `7ccaa55` on the branch.
- Whether the YAML emitter can ever write a line that is exactly `---` inside front matter was reasoned (a top-level value is always a mapping member, multi-line texts are indented), not tested; `written()` would refuse such a file in any case.

**This is an agent review; human review of the security-critical kernel changes it covers remains outstanding.**

## AN1–AN18: status after the builder's fixes (2026-12-21)

Written by the builder of the fixes, not by a reviewer: each line is a claim, **written, awaiting
independent verification**. Every finding was confirmed against the code before it was changed.
"Yes" in the last column: with that guard alone switched off, the test named failed. (The guards
were switched off one at a time at run time, by temporary switches in one throwaway build, not by
one build per guard; the switches were never committed.)

| Id | Status | What was done | Test (fails without the guard?) |
|---|---|---|---|
| AN1 | Fixed (claimed) | The upload scan asks the bus once (`idle`); `registrations_matching` is an error on a closed bus, read after its copy as every checked reading is (`HookBus::open`); `access_hooked` then answers yes and `bypass_reason` does not cache; shared props go through a new `filter_checked` and are an error on a closed bus. `providers` keeps its form, documented as for showing and testing; nothing decides on it now. The other plain `dispatch` callers only notify | `a_bus_closing_around_a_scan_never_accepts` (20,000 scans raced against a close on another thread) — yes, on the four databases' runs; `no_checked_reading_answers_on_a_closed_bus`, `a_closed_bus_never_answers_that_nobody_is_subscribed` — yes for each of the four guards |
| AN2 | Fixed (claimed) | Every formatted text a file writes is named with its format, new or changed, in the body, under `values` and in a list: `(format basic)`, `(format plain → basic)`. Found on the way: formatted text without a text, and a body of one empty line, emptied a field unnamed; both are now an emptied field, named so. `--allow-format` stays open (ROADMAP) | `a_dry_run_names_the_format_of_every_formatted_text_a_file_gives` — yes |
| AN3 | Fixed (claimed), residue | A reference naming an item still to be made is checked in the plan with a stand-in id: known field, the entry form's offer, the caps, and the field's own check of its value and count (`items::coming`, `corlith_entity::value_problems`); every element of a mixed list is held to the field's types. Residue: the save's `required` rules and what save handlers refuse are still found at the save (ROADMAP) | `references_to_items_the_import_creates_are_counted_before_anything_is_written` — yes |
| AN4 | Fixed (claimed), residue | Each deletion of a prune is held to its part of the listed set inside its own transaction, with the rows locked (`EntityService::delete_exactly`): exactly the items listed, at the versions listed, rewriting none that was not listed, allowing for what the same run already deleted or rewrote. The dry run lists the items that lose a reference; the digest covers them, both revisions of every item, and each link as stored; a menu is changed only while it is as the plan read it, before any item. A translation created while its original is being deleted is seen under the lock, or refused, never left without its original. Residue: one transaction per item, so a run stopped part way leaves the earlier, listed deletions made (ROADMAP). The comparison of the menu between the plan and the change has no test that reaches it alone | `a_prune_lists_what_loses_a_reference_and_is_held_to_it`, `a_deletion_of_a_prune_touches_nothing_its_dry_run_did_not_list`, `a_translation_and_the_deletion_of_its_original_never_pass_each_other` — yes for each of: removed set, rewritten set, the run's own rewrites, rewritten items in the digest, the link's stored form, the translation seen, the original locked |
| AN5 | Behaviour kept; **the owner's decision is still open** | A field left out of a file stays as it is. The dry run and the run name every value the item holds that its file neither gives nor marks `kept` (`left as it is, not in the file: fields.notice`), for unchanged items too. In the ROADMAP as awaiting the owner's confirmation | `a_value_its_file_does_not_give_is_left_and_named` — yes |
| AN6 | Partly fixed | The container carries its deadline as a label nothing in it can change, and every later build removes the containers past theirs. Not closed: builds are started by the command line only, so between the starter's death and the next build nothing looks; the ROADMAP names the two ways to close it, both needing the image or a seccomp profile changed. The tracing attack itself was not tried | `the_next_build_removes_a_container_past_its_deadline` (a container whose own limit is held) — yes, and sweeping every container fails its other direction |
| AN7 | Fixed (claimed) | A handler that has not stopped within the wait leaves its job to its lease; one that had returned keeps its result | `a_released_job_is_handed_back_only_once_its_handler_has_stopped` — yes without the wait, and with the result thrown away; `an_aborted_handler_is_taken_for_what_it_came_to` — yes |
| AN8 | Fixed (claimed), residue | The guard is made before the commit is awaited, for every write path of an entity; the log says whether the commit was answered; the count is per bus. The ARCHITECTURE sentence says what is covered and what is not (a content type's own events; a commit applied but answered with an error) | `a_change_cancelled_inside_its_commit_is_counted_as_lost` (six write paths) — yes; `notifications_cut_short_by_a_cancelled_save_are_counted_as_lost` now asserts exact counts in both directions |
| AN9 | Fixed (claimed) | The whole-prefix check is back beside the new one | the test itself |
| AN10 | Fixed (claimed) | The command shows the record before it asks; refused under ten minutes by the database's clock, and, without `--cut`, when anything would be cut. `lock.abandon` was followed: it rolls back the transaction the audit record is in, so a retry writes no second record | `al10_the_operator_carries_a_stuck_unknown_record` (its row is now aged before it is carried), `an10_a_record_that_would_be_cut_is_carried_only_when_allowed` — yes for each; `a_record_is_shown_before_it_is_carried` |
| AN11 | Not fixed (Info) | In the ROADMAP | — |
| AN12 | Fixed (claimed) | The export's total is counted as each file is added; the guide names the limit | `an_export_is_bounded_as_its_files_are_added` (a small bound; not run without its guard) |
| AN13 | Fixed (claimed) | The dry run prints a digest over each file's text, what it does and the version it changes; `content import --expect` holds the run to it. Optional | `an_import_can_be_held_to_its_dry_run` — yes |
| AN14 | Fixed (claimed) | A successful export removes the temporary files of the layout older than an hour | `a_temporary_file_left_by_a_crash_goes_with_the_next_export` — yes for the removal and for the age |
| AN15 | Not here | With the builder who repairs the Linux pipeline | — |
| AN16 | Documented | The site-builders guide says the file of an item in review holds the draft, and what loading it elsewhere would do | — |
| AN17 | Fixed (claimed) | Cause: the batch of two hundred records had to be written within the stop's grace, a tenth of the lease, by the real clock; on a busy machine it was not, the job was abandoned to its lease, as it must be, and the test waited for a job nobody would recover. `a_cancelled_carry_out_job…` had the same dependence on its five seconds of grace, and on one second being enough to reach the gate. Both now stop the runtime's clock and move it themselves, and observe the carry-out reaching the gate; every assertion on the outcome is as it was | Each of the two tests 30 times on each of the four databases beside 14 processes that keep a processor busy each, and other builds: 240 runs, 240 passed. Both still fail when the handler is not told to stop, and when it says it was done though it stopped |
| AN18 | Fixed (claimed) | A directory of the manifest alone, by an administrator on the command line's front, is refused | `only_the_operator_may_use_the_file_tools` — yes |
