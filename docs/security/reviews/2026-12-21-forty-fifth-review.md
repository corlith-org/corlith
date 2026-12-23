# Forty-fifth security review — `git diff fe139f1..c78ed7a` (branch `foundation`)

**This is an agent review.** It was made by an automated reviewer that wrote none of this code. Human review of these security-critical kernel changes (the hook bus on a closed application, job cancellation, the content outbox, stable keys, the content file commands) remains outstanding and is not replaced by this document.

**Nothing was executed.** No cargo, test, build, migration or Docker command was run and no file in the repository was written. Everything is from reading the tree at `c78ed7a` and the YAML library's source in the cargo registry (`serde_yaml_ng-0.10.0`). "Would fail without the guard" is judged by reading each test against the code. The builder's tables, mutation notes, commit messages and comments were treated as claims. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.** *Confirmed*: the path was followed in the source. *Plausible*: the path exists, but whether it happens depends on runtime behaviour not observed.

## Summary

- **Reachability of the file commands is sound.** No path was found from the web API, the agent front, a token, a plugin, a job or a schedule to `content.export`, `content.import` or `content.prune`. Three independent guards hold: `not_on` for the API and agent fronts (`corlith-tools/src/lib.rs:633-636`, answered as "not found"), `operator_only` in every plan (`corlith-kernel/src/tools/files.rs:56-62`), and the past-view reads refusing any other invoker themselves (`tools/site.rs:427-436`, `:975-980`). Each of the first two is sufficient alone in the shipped binary: the only operator invoker is made from the process's `OperatorKey` (`corlith-cli/src/lib.rs:849`, `tool.rs:537`). The permission `content.files` is not itself a guard against a site administrator (an `is_admin` principal holds every permission); the documents should not imply it is.
- **Path handling is sound.** Every segment is an `Identifier` (ASCII lower case, digits, `_`, at most 64 bytes), so `..`, separators, drive letters, UNC, alternate data streams, trailing dots and spaces, case folding and Unicode normalisation cannot produce a second name or an outside path; reserved device stems are rewritten; the directory is canonicalised (on Windows to a `\\?\` path, which disables device-name and trailing-dot parsing).
- **The main defect is in the product rule, not the perimeter:** export silently leaves out values it cannot name by key, and import empties every carried field its file does not give. An export followed by an import on the same site destroys those values (AL1). Prune's `--expect` is a count, checked after a confirmation that shows nothing (AL2).
- **AK1 is closed at three callers but not at the invariant:** `corlith_entity::hooks::collect` still checks the bus and then dispatches unchecked, scope by scope (AL9).
- No test was removed. No assertion about access or refusal was weakened. One admin test gained a warm-up read (AL15).

**Counts:** 0 High, 1 Medium (AL1), 10 Low (AL2–AL11), 4 Info (AL12–AL15).

## Findings — content files

### AL1 (Medium; confirmed). Export then import on the same site empties references export could not write
`corlith-kernel/src/tools/files.rs:107-131` (`exported_value` answers `None` when any element names an item without a key), `:187-195` (the value is left out and only listed under `skipped`), `:675-687` (`fields_of`: every carried field the file does not give and the item holds becomes `null`); `content_files.rs:60-74` (`entity_reference` is a carried type).
Scenario: article A has `topic` → term T; T has no key. `corlith content export ./content` writes A without `topic` and prints one "Not written" line. Later the operator edits another file and runs `corlith content import ./content`. A's plan is `Update` with `fields.topic`; the commit saves A with `topic` emptied, on a published item. A multi-value reference with one unkeyed element loses every element. The revision is kept, so a person can restore it, but nothing in the run says a value was destroyed: the dry run prints `fields.topic` exactly as it would for an edit. The round-trip test goes to a fresh site only (`corlith-cli/tests/content_files.rs:213-218`), so it cannot see this.
Fix at the invariant: a file must be able to say everything import will act on. Either export writes an explicit marker for a carried value it cannot express and import leaves that field alone, or export fails for the item, or import never clears a reference field unless the file names it explicitly as empty. Whichever is chosen, the dry run and the result must list emptied fields as emptied, per item. Test: export and import on one site with a reference to an unkeyed item; the value survives.

### AL2 (Low; confirmed). `--expect` holds a count, and the confirmation shows nothing
`tools/files.rs:1588-1605` (the count compared), `:1505-1586` (the plan computed again in the real run); `corlith-cli/src/tool.rs:501-519`, `:566-573` (confirmation gathered in `prepare`, before the plan, printing only the tool's summary).
Between the dry run and the real run the set can change and keep its size: a `git pull` removes one file and restores another, or an item gains a key while another is deleted. Different items are then deleted, their translations and revisions with them, and `--yes --expect N` passes. Related weaknesses in the same guard:
- "No item files" (`:1535-1540`) is satisfied by one item file of any type, parsed or not, whether or not the manifest lists its type. A directory with one stray file and a manifest listing every type dooms everything keyed.
- A menu the manifest lists with no menu file loses every link export would write (`:1567-1580`: `kept` is empty); the empty-directory refusal looks at item files only.
- Deletions run one by one (`:1606-1616`); a refusal part way (a `restrict` reference) leaves the earlier ones made. What a `cascade` reference removes is not in the count.
Fix: the dry run prints a digest over the sorted set (kind, type, key, item id, revision; menu and link key) and the real run takes that digest; refuse when no file of a listed type is present for that type; require a menu's file to be present before its links are pruned.

### AL3 (Low; confirmed). "Every file is checked before anything is written" is not what the commit guarantees
`tools/files.rs:1129-1193` (item by item, each save its own transaction), `:1136-1145` (deferred references resolved and validated only now), `:1304-1325`.
- A reference to an item the same import creates is checked against the field's rules only at the commit. A failure there (a target of a type the field does not allow) leaves every earlier save made. ROADMAP records this; the site-builders guide and the tool summary say "writes nothing if any file fails" without the exception.
- The `content.import` record is written after the saves, outside any transaction and not through the outbox (`revisions.rs:299-353`). A crash between the last save and the record leaves revisions attributed to `content.import` with no run record. If `record_import` fails, its error replaces the save's error (`files.rs:1311-1323`).
- The digest covers (item, revision, hash) of each revision written, read back after the saves. The record holds the digest and counts but neither the list nor a run identifier, and no verifier reads it (`corlith.content-import.1` is referenced only where it is written). It cannot be recomputed from the record. It does not cover menu changes, and on a failed run its counts are the plan's, not what was done.
Fix: one transaction is not available across saves, so state the guarantee as it is; write the run record through the same outbox as content records, or first (as "started") and completed after; carry the list of revision ids (bounded) or a run id stamped on each revision; have `audit verify --content` check it.

### AL4 (Low; confirmed). Export writes unpublished and access-restricted content into a directory meant for version control
`tools/files.rs:264-300` (every keyed item through `stored_item`, no filter on `status`, no field access), `corlith-cli/src/files.rs:282` (`std::fs::write`: default permissions).
Unpublished items, items a plugin's access hooks hide, and fields a `view_fields` handler hides are all written, with the process's default file mode (world-readable under a common umask), and nothing is recorded in the audit log (`audit: None`). The guides say "no ids, accounts, dates or secrets"; they do not say drafts and hidden fields are included. An item's pending version (a staged type) is not exported; the published one is.
Fix: say it in the guide and the command's help; write files and directories with owner-only permissions on Unix; consider `--published-only`; record an export as an audit record (a bulk read past every view check).

### AL5 (Low; plausible). For an item of a staged type, the file is compared with one version and applied to another
`tools/files.rs:744-749` (`stored_item` → `get_raw`, used for what to clear); `items.rs:456-476` (`changed_item` applies to `load_latest`, the pending version).
With a pending version in review: export writes the published version; an import of that export sees the pending version differ and writes a new latest version carrying the published values, undoing the reviewer's draft (shown only as `fields.<name>`). Conversely a field held only by the pending version is not cleared, so "a file is the whole of what it carries" does not hold. Depends on `get_raw` answering the current rather than the pending version, which was not followed to the storage.
Fix: plan and clear against the same version the save applies to; refuse (or say plainly) an import over an item with a pending version.

### AL6 (Low; confirmed for the code, local attacker needed). Disk handling: writing through a second name, check-then-use, a mirror that removes first
`corlith-cli/src/files.rs`.
- **Write through a hard link** (`:277-283`). `no_link` sees only symbolic links and reparse points. A file at a layout path that is a second name of a file elsewhere is truncated and overwritten by export. The reading side refuses a second name on Unix (`:171`); the writing side refuses none on any platform.
- **Check, then write** (`:258-283`). Every place is checked for links, then stale files are removed and files written by path; a link swapped in between is followed (`std::fs::write`, `create_dir_all`, `remove_file` of a path below a swapped directory).
- **Mirror order** (`:273-283`). Stale files are removed before the new ones are written, each in place. An export interrupted part way leaves a directory missing files; a later `prune --dry-run` over it lists real content, and the operator copies the count.
- **Read side.** Windows does not refuse a second name (documented; no stable API for the link count). On Unix a FIFO or device swapped in after the walk is opened without `O_NONBLOCK`/`O_NOFOLLOW` (`:154-165`): the open of a FIFO blocks. The 64 MiB total is taken from the walk's metadata (`:131-134`); files that grow before they are read are each held only to 1 MiB, so up to 10,000 MiB can be read. Directories are not counted.
All need write access to the content directory by someone other than the operator. Fix: write each file to a temporary name in its directory and rename it over the target, remove stale files last; create with `create_new` on the temporary; add the bytes actually read to the total; open with `O_NOFOLLOW | O_NONBLOCK` on Unix.

### AL7 (Low; confirmed for duplicate keys, plausible for the blow-up). YAML: what "parsed strictly" does not cover
`content_files.rs:386-387`, `:322-323` (`values: BTreeMap<String, serde_json::Value>`); `serde_yaml_ng-0.10.0/src/mapping.rs:840` (the only duplicate check, in the library's own `Mapping`), `src/de.rs:478-479` (alias budget: 100 jumps per event of the document).
- Duplicate keys are refused for the front matter's own members (the derived struct) but not inside `values` or any object below it: the last one wins. ARCHITECTURE says duplicate keys are refused. A reviewer of a file reads the first, the import takes the last.
- Anchors and aliases are accepted. The library bounds the number of alias jumps, not what they expand to. In `values` (any shape allowed) a 1 MiB file can hold a long anchored list and some hundred thousand aliases of it and aliases of those: by the library's own bound that allows on the order of 10^7 jumps over a list of 10^5 scalars. The dry run parses too. The claim "the YAML library bounds depth and alias expansion within the 1 MiB" is true of jumps only. Effect: the operator's command exhausts memory or runs for hours on a file from a contributor.
- `.inf` and `.nan` become `null` without an error (a JSON number cannot hold them).
Type confusion was otherwise not found: unknown members, a non-mapping document, tagged scalars and wrong types are refused; a path's type and key must equal the file's.
Fix: refuse a document that uses an anchor or alias (content files need neither), or deserialise `values` through a visitor with an element budget and a duplicate-key check at every depth; refuse non-finite numbers.

### AL8 (Low; confirmed). An imported text takes any format the operator may use, and the dry run does not show it
`tools/files.rs:634-639` (`body_format` straight from the file), `:670-672` (a formatted-text value in `values` as given); the checks run as the operator (`items.rs:420-429`, `:457-475`), who may use every format.
This is the same path as `content.update`, so there is no escalation relative to the operator. The files, however, are written by whoever contributes to the content repository. A file that changes `body_format` to the site's least filtered format is reported as `fields.body`, like a typo fix, and published at once on a type without stages.
Fix: the dry run and result name a format change as such (`fields.body: format markdown → raw`); consider an `--allow-format` list for imports, off the least filtered format by default; say in the guide that the operator's import lends the operator's authority to the files' authors.

## Findings — the forty-fourth review's fixes

### AL9 (Low; mechanism confirmed, trigger plausible). AK1 is not closed at the invariant: `collect` and `try_filter` still read the flag before the handlers
`corlith-entity/src/hooks.rs:351-368` (`collect`: `is_closed()` once, then `bus.dispatch(name, …)` per scope); callers `corlith-entity/src/service.rs:1286` (a restricted query's restrictions) and `:1623` (the `validate` hooks, three scopes); `corlith-core/src/hooks.rs:258-266` (`try_filter`: flag read, then `snapshot`).
`collect` is the function its own comment names as the one that "would let a restricted query through". With three scopes and an await between them it has exactly the gap AK1 described: the bus closes while the first scope's handler runs, the later scopes dispatch to no one, and a save passes validation without its subtype's validator. For a single scope, and for `try_filter` (before-save filters, `normalize_field`, menu titles), the window is between two statements with no await: narrow, but the order is the wrong one (`dispatch_checked` copies first, then reads the flag, for this reason). The builder's table lists three callers of the primitive; AGENTS rule 11 asks for "the other paths to the same sink".
Fix: `collect` uses `dispatch_checked`; `try_filter` and `idle` take the snapshot before reading the flag. Test: the AK1 test's closing handler on the first `validate` scope, a refusing validator on the third: the save fails.

### AL10 (Low; confirmed). AK4: a record of an unknown action now fails the content check for ever, with no way out
`corlith-kernel/src/paths/follow_ups.rs:641-649` (not selected), `:757-783` (still counted, stuck after ten minutes); `corlith-cli/src/audit.rs:81-88`.
After a rollback that is not followed by the newer release, or one row written by anyone who can write the database, `corlith audit verify --content` fails and `corlith db check-paths` lists the row on every run. No command carries, quarantines or acknowledges it. It blocks nothing behind it (the query filters it out; the empty-queue pre-check uses the same query, so there is no busy loop). The detection control is then permanently red, which trains operators to ignore it. The builder notes that the filter has no test of its own.
The bounded "unverified" copy: up to 8 KiB each of `by` and `summary` chosen by a database writer enters the audit log. The admin view prints the summary as JSON text in a `<pre>` through React (`frontend/src/pages/admin/Audit/Index.tsx:144`), so no markup runs; no tool offers audit records to an agent. No injection path was found. The table of what each action's summary may carry still says "no title or value" for `content.record_invalid` (`governance/audit/actions.rs:497-499`), which is no longer true.
Fix: an operator command that carries a named stuck row as `content.record_invalid` with its bounded content, recorded; a test that a batch of unknown rows does not starve known ones; correct the table.

### AL11 (Low; plausible). Cancelling a handler can drop a committed save's notifications without a trace, and hands the job back before the handler has stopped
`corlith-jobs/src/queue.rs:948-951` (`task.abort(); break Outcome::Released`), `:1101-1110` (pending again at once, attempt not counted); `corlith-entity/src/service.rs:208`, `:431` (`after_save` awaited in the save's own future); `corlith-kernel/src/app.rs:215-218`.
- A handler aborted between a save's commit and its `after_save` loses every notification with no log line: the "each lost one is logged" of AK2 covers a closed bus, not a dropped future. The job is retried, but a retry that finds its work done saves nothing and notifies no one, so the search queue, a generated address and plugin `saved` handlers stay unserved. The page cache is not affected: pages carry the decision epoch, moved inside the write's transaction (`pages.rs:16-21`, `:536-548`).
- The job is made pending before the aborted task has reached an await and stopped; another instance may claim it meanwhile. Work a handler spawned or put on the blocking pool is not stopped. The job's token fences its own recorded effects.
- Neither is new in kind: a timeout and a shutdown past its grace period abort the same way. What is new is that dropping an application does it with no grace. Against the media "Holds" state machine (ARCHITECTURE:903-932) an abort behaves as a process death, which the leases are built for: a hold or claim runs out and the object becomes due. No held lease that never expires and no job retried without bound was found (a release needs a drop each time).
Fix: await the aborted task before recording the release; make after-commit work durable (the AK2 residue already on the ROADMAP) or have the retry path reconcile; state in ARCHITECTURE that a cancelled handler's lost notifications are not logged.

## Info

### AL12 (Info). One closed-bus branch still answers successfully, into a cache
`corlith-kernel/src/paths/layout.rs:214-222`, `:286-340`. On a closed bus `alter_titles` empties the menu and returns; `resolved_menus` then stores the result for anonymous visitors (`menus:anonymous:e<epoch>`, `LAYOUT_TTL`). Its callers today are web requests, which hold owning contexts, so the bus cannot be closed under them. No field was found cached as visible and no access decision mapped back to "allowed": the remaining `Ok(true)`-only readings (`display.rs:548`, `listings.rs:963`, `search.rs:588`) treat a closed bus as "handlers exist". Make `alter_titles` return the error so the rule has no exception.

### AL13 (Info). Idempotence and round-trip edges
- A body stored with `\r\n` (what a browser's text area submits) is exported as it is and read with `\n` (`content_files.rs:329-332`, `:368`): the first import onto its own site reports every such item as updated and rewrites it.
- A menu link's title is cleaned at the save (`corlith-paths/src/menu.rs:198`) but compared raw (`tools/files.rs:979-985`): an unclean title in a file is a change on every run.
- Export has no size bound per file; an item over 1 MiB exports and cannot be imported.
- Export keeps unrelated files in the directory; import refuses any file not of the layout (`tools/files.rs:426-433`). A README beside the content breaks the import. The two guide paragraphs contradict each other in effect.
- `com0` and `lpt0` are not in the reserved list (`content_files.rs:86-89`); current platform documentation lists them. The command itself is unaffected (`\\?\` paths); a checkout on Windows may be.

### AL14 (Info). Statements that do not match the code
- ARCHITECTURE "A closed bus" and the ROADMAP residue say a database-backed page cache can serve the old page after a lost notification; `pages.rs:16-21` says pages are keyed by an epoch moved in the write's transaction, so they cannot. One of the two is wrong; the code read supports `pages.rs`.
- "Unknown fields and duplicate keys refused" (AL7). "Writes nothing if any file fails" (AL3).
- The permission text says "whoever holds it reads every item and writes any": true of the operator, and it is stated that per-item access is not applied.

### AL15 (Info). The test changes, and the unproven failure
- `055d0c3`: `listings.rs` and `display.rs` wait for deferred invalidations before the visitor's first read; no assertion changed. `terms.rs` adds a settle and a warm-up read before the cache-hit assertion, so it no longer asserts that the page read earlier in the test was stored; it still asserts a hit. Not a weakening of a security assertion.
- `Site::settle` now carries waiting content records (`corlith-cli/tests/tools.rs:704-710`). It does not hide a plan that writes a content record: the baseline (`before`, `records`) is taken after a settle, so a row a plan wrote is carried by the next settle and appears both as a changed `audit` table and as a new record count, which the test asserts equal (`:2740-2760`). A plan cannot reach the runner by any other way that was found.
- **Ordering.** A visitor cannot be served a stale page after a save's response because of a detached invalidation: the page key carries the decision epoch read from the database on every request, and every entity write and gate change moves it in its own transaction. Gate changes also tag `kernel:authority` in their transaction. The deferred tasks (`pages.rs:203-220`) are redundancy for pages. Other bins on another instance are stale for at most `cache.sync_interval_ms`, as documented.
- **`the_home_page_follows_its_inputs_at_the_default_interval`.** Not reproduced. Reading `cache_surfaces.rs:337-347`: the test's bound holds only for "an invalidation committed before the change returned", and it sleeps exactly one interval with no margin. Three paths in the code break that precondition: a deferred subtype invalidation (a spawned task waiting for a connection); an after-commit invalidation that failed to write and is left pending for the retry task (`pages.rs:72-83`; on SQLite under load a busy database makes this likely, and until it lands only the writing instance misses); and an invalidation made by a job the change enqueued (a generated address), which no epoch move accompanies. The second is the most likely on a loaded machine. To prove it: on failure print the pending invalidation count, the observed cache events and the tags of the stale entry.

## AK1–AK14

| Id | Status | Test fails without guard? | Judgement |
|---|---|---|---|
| AK1 | Partly | Yes (a first-scope handler closes the bus; unchecked dispatch would answer "allowed" / every field) | Closed in `hooks_allow`, `hooked_fields`, media scan; `collect` and `try_filter` left (AL9) |
| AK2 | Partly | Yes for the error and for the drop | Access errors propagate everywhere read; menu branch (AL12); aborted handler's notifications unlogged, release before stop (AL11) |
| AK3 | Open, documented | — | Accurately described in both guides |
| AK4 | Partly; new residue | Yes for the kept content; the filter has no test | Permanent check failure with no remedy (AL10) |
| AK5 | Open, designed | — | Design reads sound; not built |
| AK6 | Closed | Yes | Compared as parsed menus; an unparseable stored document is a conflict (fails closed) |
| AK7 | Closed | Yes | Refusal in the step under the row lock; `replace` set only by the re-key tools |
| AK8 | Partly | Likely | Admission accurate; plan errors are ignored in the test, so a sample that fails early exercises nothing |
| AK9 | Closed | Yes | Compared in `delete_inner` with rows locked; `keep_status` untied |
| AK10 | Partly | As listed | AJ5 retry still unprovoked; admission accurate |
| AK11 | Open (Info) | — | Recorded |
| AK12 | Open (Info) | — | Recorded |
| AK13 | Closed | Yes | `former_item` in the record |
| AK14 | Closed | No test | One clock reading; every break listed before the error |

**Tests changed.** None removed. `a_closed_bus_denies_access_decisions` is stricter (an error, not a denial). `aj4_…` was rewritten to the new behaviour and still asserts that records behind a bad row are carried. `terms.rs`: see AL15.

**Vocabulary and attribution.** No added line uses another system's name or the terms listed in the brief; the four commits carry a sign-off and no AI or session trailer.

## Verdict: go with conditions

Before this tree goes to the public `main` (which today holds only the first tool slice, tokens refused the tools declared destructive):
1. **AL1** — an import must not empty a value export could not write; emptied fields named as such in the dry run and result; a same-site round-trip test.
2. **AL2** — `--expect` takes a digest of the set the dry run listed, not a count; a menu's links are pruned only with its file present.
3. **AL9** — `collect` through the checked dispatch; snapshot before flag in `try_filter` and `idle`; with its test.
4. **AL7** — anchors and aliases refused (or an element budget) and duplicate keys refused at every depth, or the ARCHITECTURE claim withdrawn.
5. **AL3, AL4, AL14** — the guides say what the commit does on a failure part way, that export includes unpublished and hidden content, and the page-cache statement is made consistent.

Before the first release: AL5, AL6 (temporary file and rename, stale files last), AL8, AL10's operator command, AL11, AL12, AL13.

## The owner decisions

- **Lost notifications on a closed bus: logged, not durable.** Acceptable for the interim, because pages are protected by the epoch in their key rather than by the notification. It is not acceptable as the final state for the search queue and generated addresses, and the log does not cover a handler aborted between commit and notification (AL11). Decide with that in view.
- **Permission `content.files`, action `content.import`.** Agree with both. The permission is nominal against administrators; the real guards are the front and the operator check, and the text should say so. The record should carry something a verifier can recompute (AL3), and an export deserves a record too (AL4).
- **Import emptying fields its file omits.** A sound rule only if export is lossless for every carried field. Today it is not (AL1, AL5). Until it is, do not clear what export may skip, and make the dry run say "emptied".
- **Prune needing `--expect`.** The right mechanism with the wrong token: a count does not identify what the operator saw. Use a digest (AL2).

## Not examined

- No build, test or migration on any backend; no behaviour was observed. The builder's mutation checks were not repeated. The YAML blow-up in AL7 is computed from the library's bound, not run.
- Whether `get_raw` answers the published or the pending version of a staged item (AL5); `offered_fields`, `checked` and `check_draft` beyond their signatures; how translations store shared fields, so whether clearing a field on an original touches its translations.
- `governance::authoring` and that each import revision names the operator, the command line and `content.import` (asserted by the builder's test, not followed).
- The search query path and what a lost `saved` notification leaves searchable; the editorial scheduler.
- The media job handlers line by line against the Holds table: the abort was judged as a process death in general, not per handler. Mail handlers were not read.
- `Invoker::caller` call sites, the agent route and `api/tools.rs` (unchanged in this range); whether any kernel code can pass `Front::Cli` for a request.
- `tests/lifecycle.rs`; the Windows behaviour of `canonicalize` on unusual volumes; `config_transfer::write_dir`.
- The French catalogue beyond a vocabulary scan; `docs/guide` beyond the diff.

**This is an agent review; human review of the security-critical kernel changes it covers remains outstanding.**

## AL1–AL15: status after the builder's fixes (2026-12-21)

Written by the builder of the fixes, not by a reviewer: each line is a claim, **written, awaiting
independent verification**. "Mutation" names the guard removed alone and the test that then
failed; tests ran on Postgres unless the run totals in the commit say more.

| Id | Status | What was done | Test (fails without the guard?) |
|---|---|---|---|
| AL1 | Fixed (claimed) | Export names every value it cannot write under `kept` (a reference any element of which names an unkeyed item, a file, an image, a composition); import changes only the fields a file gives — an omitted or `kept` field is left as it is — and empties a field only when the file gives it empty (`null`, `""`, `[]`; for the body `body: null` — a file without text leaves it); the dry run and the result say `(emptied)` per field | `an_export_imported_on_its_own_site_changes_nothing` (a single and a multi-value reference to unkeyed items survive, no revision written) — yes: the old clearing put back alone fails it; `an_import_updates_but_never_takes_down` (omitted kept, explicit `null` emptied and named) |
| AL2 | Fixed (claimed), residue | `--expect` takes a digest of the sorted set (kind, type, key, id, revision of each item; id and revision of what goes with it; menu and link key), compared at the commit with the set planned again in the same run; a menu's links are pruned only with its file present; refused for a listed type with keyed items and no file; item files parsed and checked against their path and the manifest; what deleting each item removes besides (translations, `cascade` referrers) listed and counted. Residue: deletions are still one transaction each (ROADMAP) | `a_prune_deletes_only_what_its_dry_run_listed` (a set changed to one of the same size is refused) — yes, accepting any `expect` fails it; `a_prune_refuses_a_type_without_files_and_counts_what_goes_with_each` — yes for the per-type refusal and for the menu without its file, each alone; `a_prune_digest_names_the_set_not_its_size` (unit) |
| AL3 | Fixed (claimed), residue | A reference to an item the same import creates is checked in the plan against the types the field takes; the run is recorded `started` before anything is written and `completed` after (also on a failure), one run id, the completed record carrying the revision ids, the menus changed and the digest; a save's error is never replaced by a recording error. The guarantee is stated as it is (saves one by one). Residue: `audit verify --content` does not yet recompute the digest (ROADMAP) | `a_reference_to_an_item_the_import_creates_is_checked_before_anything_is_written` — yes; the round trip checks both records and the ids |
| AL4 | Fixed (claimed), residue | Export is a write recorded as `content.export` (counts only); the guides, the tool's summary and the permission text say it is the operator's full copy, unpublished and access-hidden content included. Residue: owner-only file mode on Unix, `--published-only` (ROADMAP) | round trip asserts the record — yes |
| AL5 | Fixed (claimed) | Export, the plan's comparison and the change all use the item's latest version (the draft in review when there is one); an import of an export leaves the draft as it is | `an_export_imported_on_its_own_site_changes_nothing` — yes: exporting the published version alone fails it |
| AL6 | Fixed (claimed), residue | Each file is written to a new hidden temporary file beside it, flushed and renamed over its place; stale files are removed last; on Unix a file with a second name is refused, and reading opens with `O_NOFOLLOW` and `O_NONBLOCK`; the read bound counts the bytes actually read. Residue: the link checks precede the writes (a directory swapped meanwhile), Windows second names undetected but not written through (ROADMAP). The Unix code was not compiled or run here (Windows machine) | `a_write_never_goes_through_a_second_name` (Windows: the file elsewhere keeps its content) — yes, writing in place fails it; `a_write_cut_short_removes_nothing` — yes |
| AL7 | Fixed (claimed) | Every document (front matter, menu file, manifest) read first through one visitor refusing a name twice at any depth, non-finite numbers, more than 100,000 elements, 40 levels or twice the file's bytes of text, aliases counted for what they repeat; then anchors and aliases refused by reading the document again with `&` and `*` written as unused characters and comparing. A first version scanned the text; `{"b":&x 1}` passed it, so it was replaced | `anchors_and_aliases_are_refused_and_only_they`, `values_are_read_strictly_and_within_a_budget` (unit) — yes for the anchor check, the duplicate check, the element budget and the depth, each alone; for the byte budget, its removal sent the test process to 77 GB before it was stopped by hand (the sample has been made small since); `a_dry_run_names_a_format_change_and_refuses_a_crafted_file` — not for the anchor check alone: the budgets refuse the crafted file too |
| AL8 | Fixed (claimed), residue | A change of a body's format is named `fields.body (format a → b)` in the dry run and the result; the guide says the import lends the operator's authority. Residue: no `--allow-format` (ROADMAP) | `a_dry_run_names_a_format_change_and_refuses_a_crafted_file` — yes |
| AL9 | Fixed (claimed) | One mechanism: `HookBus::checked_snapshot` (copy, then read the flag) behind `try_filter`, `idle` and `dispatch_checked`; `collect` dispatches each scope through `dispatch_checked` | `a_bus_closing_during_validation_vetoes_the_save` (entity) — failed against the unchanged code (the save passed), passes now. The order inside `try_filter`/`idle` (flag after copy) has no test that can tell it apart: the window had no await |
| AL10 | Fixed (claimed) | `corlith audit carry-unknown <ROW> --yes`: the operator carries a stuck row of an unknown action as `content.record_invalid`, made by the operator, with what it said (bounded, unverified), and the row is removed; refused for anyone else and for a known action; the table in `governance/audit/actions.rs` corrected | `al10_the_operator_carries_a_stuck_unknown_record` (also: 201 unknown rows do not hold back a known one) — yes for the operator check |
| AL11 | Fixed (claimed), partly unproven | A job's aborted handler is awaited (bounded at ten seconds, logged past it) before the job is handed back — only a handler whose result was not taken (a first version awaited a finished one again in the cancel branch and panicked; `cancelling_a_running_job_stops_it` and `a_cancelled_carry_out_job_finishes_its_batch_and_is_recorded_as_cancelled` caught it); a save cancelled between its commit and its last notification logs and counts the notifications it loses | `notifications_cut_short_by_a_cancelled_save_are_counted_as_lost` — yes; `shutdown_lets_jobs_finish_then_hands_back_the_rest` asserts the released handler has stopped — **no: it passed 3 of 3 runs with the wait removed** (the runtime drops an aborted task at its next poll, which the release's own database write lets happen first) |
| AL12 | Fixed (claimed) | `alter_titles` returns the closed bus's error; a handler's refusal still leaves the menu out | `a_menu_read_on_a_closed_bus_is_an_error_not_an_empty_menu` — yes (the old code answered an empty menu) |
| AL13 | Fixed (claimed) | A body is written with `\n` and compared ignoring line ends; links compared as the menu stores them (normalised); an item or menu an import would not read back as the same file is refused at export by name; files outside `content/`, `term/`, `menu/` are passed over (listed by the tool, not read by the command line), inside them refused; `com0` and `lpt0` reserved | round trip (a `\r\n` body unchanged); `export_writes_only_what_an_import_reads_back` (yes for the size and for the element bound), `a_link_is_compared_as_the_menu_stores_it`, `what_lies_beside_the_content_is_not_read`, `a_place_reads_back_from_its_path` (unit) |
| AL14 | Fixed (claimed) | ARCHITECTURE and the ROADMAP residue now say pages are not served stale for a lost notification (the epoch in their key); the guides state the import's guarantee as it is and drop "duplicate keys refused" as a claim of the library; the permission text says the operator check, not the permission, is the guard | documents |
| AL15 | Noted | No test was weakened. Changed: `an_import_updates_but_never_takes_down` asserted that an omitted field is emptied, the rule AL1 replaces; it now asserts both directions (omitted kept, explicit empty emptied and named). `content_goes_out_and_comes_back_as_the_same_files` asserts two run records instead of one. The prune tests take a digest instead of a count, with a same-size change added | — |
