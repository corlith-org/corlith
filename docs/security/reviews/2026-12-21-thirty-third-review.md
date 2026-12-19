# Thirty-third security review — 2026-12-21

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `0d5ca4e` with `git show`, `git log`, `git diff 794a4eb 0d5ca4e`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the thirty-second review, `git diff 794a4eb 0d5ca4e`:

- `631cd0f` "Release kept files with their revisions and let administrators erase files" (code, tests, frontend, catalogues, `ARCHITECTURE.md`, `PAGES.md`, `ROADMAP.md`, the self-hosting guide).
- `0151d64`: the status table appended to the thirty-second review and the record of runs.
- `0d5ca4e`: the merge.

The status table, the ROADMAP lines, `ARCHITECTURE.md`, code comments and commit messages were treated as claims from an interested party, not as evidence. Line numbers are at `0d5ca4e`. Paths are relative to `crates/` unless they start with `docs/` or `frontend/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, configuration, deployment or library behaviour that I did not observe.

---

## Summary

- **Y3 holds by reading: no entity storage lost its recording.** Only two `DbEntityStorage`s exist outside tests: the kernel's item storage (`kernel/src/app.rs:836`) and the card service's (`kernel/src/cards.rs:1026`). Both carry `EntityUses`. Every `EntityTransaction` write (`insert`, `update`, `promote`, `insert_pending`) pushes a `Written`, and `delete` runs `BeforeCommit::deleting` first (`entity/src/storage.rs:505`–`:660`). Terms, plugin-defined types, translations and account cards all go through these two storages. The raw `UPDATE entities` statements left in the codebase change no values that can name a file: subtype rename, the stage column, `strip_removed_fields`. The last of these is pre-existing and leaves stale field rows; see Z12. The removal of the after-commit hooks therefore created no unrecorded writer. The remaining hazard is in the API (Z11).
- **The deletion rule is coherent as written, but who counts as the writer makes it unstable (Z1, Medium).** The decision between "in use" (`~named`) and "kept only" (`~cited`) is made again at every save, against whoever saves last. A cited name is promoted to a pinning name, for good, when a moderator with `media.administer` publishes the item, or when an administrator edits it for an unrelated reason. The reverse also holds: an editor who embeds a colleague's image in a published article writes a `~cited` row, so the uploader can break that page without anyone being told.
- **A purge does not reliably erase (Z2, Medium).** The row is deleted and committed first. The bytes and renditions are then deleted best-effort: a failure is logged at `warn`, the failure count is discarded, the audit says `{"purged": true}` and the flash says "Erased". Nothing retries, and nothing records where the left-over objects are. Public bytes also stay in shared caches for up to a day (Z3).
- **Purge access holds.** The service checks the step-up first and `media.purge` second (`kernel/src/media.rs:1286`–`:1287`). There is one route and no CLI, API or job path, and CSRF applies as to every admin POST. The library-page gate is a lockout, not a bypass (Z9).
- **`restoring` cannot bypass validation.** It only lets a *missing* file through. It does leak into nested saves (Z10), and no test discriminates it (see "Tests").
- **Y2, Y4–Y9 hold by reading, with residues** in Z4–Z8.

**Counts:** 0 High, 2 Medium (Z1, Z2), 5 Low (Z3–Z7), 6 Info (Z8–Z13).

---

## The deletion rule, stated

A file is kept from collection while any row names it. Deletion through the library (owner with `media.upload`, or `media.administer`) is refused only while a *live* row names it:

- a field of an item's row or of its pending version;
- configuration, a key/value entry or a redirect;
- a name in an item's values that is `~named`.

A name is `~named` if the account saving the item at that moment may attach the file (`hooks::may_newly_reference`: `media.administer`, or the file's owner with `media.upload`; the site), or if the item already held it as `~named`. Otherwise it is `~cited`.

Revisions (`~revision`), cited names and working copies (`~draft`) never refuse. A purge (`media.purge` plus a step-up) deletes whatever names the file.

**Is it coherent?** As a predicate, yes: one deleting statement applies it (`not_in_live_use`, `media/src/files.rs:274`). As a policy, it is unstable. "Could attach" is a property of the *latest saver*, re-decided at each save. It is sticky upward (`already`), and nothing records who introduced the name. So the same text pins or does not pin depending on who last pressed Save (Z1). Deletion by an owner can also make earlier revisions unrestorable as written: they are restored naming nothing. That is audited only as a `media.delete` of the file, with no list of what named it.

---

## Findings

### Z1 (Medium; confirmed by reading; Y1 partly reopened). "The writer could attach it" is decided again at every save, against the latest saver: cited names become pins through ordinary workflows, and owners can break pages others wrote

- **Code.**
  - `FileStore::record_entity_in` (`media/src/files.rs:969`): `marker = if already.contains(&file) || may_attach(owner) { NAMED } else { CITED }` for every name the row holds, not only for names the save introduced.
  - `may_attach` is built from `(self.writer)()` in `Recorder::run` (`media/src/hooks.rs:362`). That is `current_author()`, the principal of the operation now committing.
- **Pin by a trusted second writer.**
  1. Mallory, with no right to attach, writes `/files/<victim's file>` into a draft. The row is `~cited`, as intended.
  2. A moderator holding `media.administer` publishes the draft. Stage moves save `as_author(principal, …)` (`kernel/src/stages/items.rs:731`). A scheduled publish behaves the same, since it runs with the scheduler's rights.
  3. The recorder re-decides with the moderator as writer, and the row becomes `~named`. From then on `already` keeps it `~named` for as long as the text names the file.
  4. The victim's library deletion is refused again, which is exactly the Y1 pin.

  An administrator fixing a typo has the same effect. Thirty-second Y1 fix item 3 ("whether a `~named` row written by a writer who could not attach the file should keep it") is therefore answered only for items that no privileged account ever saves.
- **Breakage by an owner.**
  - An editor without `media.administer` embeds a colleague's public image in a published article. The row is `~cited`.
  - The uploader, who cannot edit that article, deletes the image from the library. The `media.delete` audit intent (`kernel/src/media.rs:1255`) records the file but not what named it, and nobody is told. The page shows a broken image.
  - This is no worse than the public `a445e14`, which recorded no text names at all. But it is a change from the thirty-second review's tree, and it is not stated in `ROADMAP` as an owner decision.
- **Fix at the invariant.**
  - Decide `~named`/`~cited` only for names the save *introduces*: compare with the previous row's named set, as the field rule does with `original`. Carry the existing marker forward unchanged for names the save did not add, so a later save by someone else neither promotes nor demotes.
  - Record `named_by` (by kind, as the purge does) in the `media.delete` audit intent.
  - Put "an uploader may delete a file that content others wrote names" under Owner decisions, with its consequence: published pages lose the file without notice.
  - Tests: a publish by an administrator does not promote a cited name; an owner's own later edit does.

### Z2 (Medium; confirmed by reading). A purge commits "erased" before the bytes are gone, and a failure to delete them is only logged

- **Code.**
  - `FileStore::delete_where` (`media/src/files.rs:809`–`:884`) deletes the row in a transaction and commits.
  - It then deletes the original and each derivative object. Each failure is logged (`:880`) and counted.
  - `FileStore::delete` keeps only `.is_some()` (`:728`), which drops the count.
  - `MediaService::purge` audits `completed` with `{"purged": true}` (`kernel/src/media.rs:1306`) and the page flashes "Erased".
- **Failure scenarios.**
  - The object store returns an error, for example an S3 timeout or a permission error on a local directory. The process stops between the commit and the deletes. Or a `media.derive` render is in flight and writes its derivative after the row is gone: `derivatives.rs:262` then tries a delete and ignores its error (`let _ =`).
  - In each case the bytes remain. The only row that described them is deleted, and no sweep of the store exists (`grep` finds none).
  - The audit and the flash state an erasure that did not happen. That is the failure an erasure request cares about.
- **Fix at the invariant.**
  - In the row-deleting transaction, insert one durable "object to delete" record per key (original and derivatives).
  - A job deletes the objects and removes each record only on success, retrying with backoff.
  - The audit records `completed` with `objects_pending` (or a second record when the bytes are gone), and the flash does not say "erased for good" while any object remains.
  - A derive that loses its race enqueues the same record instead of `let _ =`.
  - Tests: a storage whose `delete` fails leaves a pending record that a later run clears, and the audit says so.

### Z3 (Low; confirmed by reading for headers; CDN behaviour suspected). Erased public bytes stay in shared caches

- Public files are served `public, max-age=86400` by default (`media/src/serve.rs:329`; `serve.public_max_age`).
- Browsers and any CDN or reverse proxy keep the erased file for up to a day. The confirmation text says "erased for good" (`admin/media.ftl`, `admin-media-purge-message`), and the guide does not mention caches under erasure.
- **Fix.**
  - Document it in the self-hosting guide and the dialog.
  - Optionally add a purge hook for a configured CDN.
  - Lower the default `max-age` with revalidation for files that can be erased.

### Z4 (Low; confirmed by reading for the unbounded lists; the backend limits are suspected). Candidate lists are unbounded: a value with very many ids fails its save, and one stored row can stop every collection

- **Unbounded `IN` lists.** Every candidate a value names goes into an unchunked `IN (…)`:
  - `claim_for_save` (`media/src/files.rs:1192`);
  - the owners query (`:962`);
  - `add_in` (`:417`, `:457`);
  - `keep_for_entity_in` (`:1026`).
- **Parameter limits.** SQLite's default bound-parameter limit is 32 766. PostgreSQL and MySQL/MariaDB allow 65 535.
- **Consequences.**
  - A save whose values hold more distinct id spellings than that fails with an internal error instead of a validation message.
  - Y5 widens what counts: 32-hex runs, which include every MD5 digest in a technical article, and percent-decoded copies.
  - A stored row that already exceeds the limit (content from `a445e14`, where text names were not recorded) makes `record_existing` fail on every run. The mark is never set, and collection never runs site-wide. Each `before_collection` pass aborts in the same way on such a key/value entry, working copy or redirect.
  - Fail-safe (nothing is deleted), but silent apart from the logs.
- **Fix.**
  - Deduplicate and chunk the `IN` lists, as `INSERT_CHUNK` does in `entity/src/storage.rs`.
  - Bound the candidates per value, with a validation error at save time.
  - Let a pass record a failing holder and continue, and report it in `db check-file-uses`.

### Z5 (Low; suspected, backend- and timing-dependent). Recording inside the write transaction lengthens it and adds lock-upgrade deadlocks that now fail the user's save

- **Work inside the save transaction.** `Recorder::record` reads the row, its pending version and its revision. It renders formatted text through the text pipeline (`Namer::urls` → `format.render`). It then inserts and updates, all inside the save's write transaction.
- **SQLite.** The single write lock is held while text renders, so concurrent writers see more `SQLITE_BUSY`.
- **MySQL/MariaDB (READ COMMITTED, `corlith-db/src/db.rs:111`).**
  - Two saves naming the same *temporary* file each take the foreign key's shared lock on the `files` row (the `file_references` insert), then each need an exclusive lock for `UPDATE files SET status = 'permanent'`. That is a classic upgrade deadlock.
  - Before Y3 this pattern failed only the after-commit hook. Now it fails the editor's save, and deadlocks are not retried (`corlith-db/src/error.rs:17`).
- **The passes (Y2).**
  - They share-lock 200 configuration, key/value or working-copy rows per batch.
  - A multi-document writer (an import, a rename) that locks in another order can deadlock with them.
  - The database aborts one of the two: either the import fails, or the pass fails and runs again next hour.
- PostgreSQL is not affected by the upgrade pattern (`KEY SHARE` against `NO KEY UPDATE`).
- **Fix.**
  - Compute what is named before the transaction where the values are known.
  - Lock the named `files` rows `FOR UPDATE` in id order before inserting references.
  - Retry a save on a serialization or deadlock error once.

### Z6 (Low; confirmed by reading). The purge record keeps identifiers of the erased content for good

- The `media.purge` intent records `filename`, `sha256`, `owner`, `mime` and `size` (`kernel/src/media.rs:1298`) in the append-only log, readable by `FILE_READERS`. `media.delete` records similarly (pre-existing).
- A filename is often personal data, for example `jane-doe-passport.jpg`.
- A SHA-256 of the bytes lets any later holder of the image confirm that it was on the site.
- After an erasure requested by the person, the identifier of the content outlives it.
- **Fix (owner decision).**
  - Record the file id and a keyed digest, or none.
  - Keep the filename only in a record subject to the audit's retention.
  - State the residue in the erasure documentation.

### Z7 (Low; confirmed by reading). Per-owner deduplication and identical copies: what a purge erases is one row

- Duplicate uploads by one owner return the same record (`media/src/upload.rs:420`–`:436`), so one purge removes the file from every use by that owner. That is correct.
- Identical bytes uploaded by another account are a separate row with separate bytes. They survive the purge, and nothing finds them: no search by digest exists in the library.
- For a removal request about an image, that is an incomplete erasure the administrator cannot see.
- **Fix.**
  - On the purge confirmation, list the other files with the same `sha256`, to `media.purge` holders only.
  - Or offer "erase every copy".

### Z8 (Info; confirmed by reading). Rows grow with every save, and the usage page does several queries per row

- Every save adds one `~revision` row per file the revision names.
- `MediaService::usage` (`kernel/src/media.rs:1023`) runs, per row:
  - a revision load, an entity load, an access check and the visible fields;
  - and, for each `~config` row, a full `config.list("")` (`configuration_name`, `:1319`).
- A logo named by an item saved a few thousand times makes its library page slow. Hidden places show their count and liveness to the file's manager (accepted under Y9).
- **Fix.** Group revision rows by item, and resolve configuration names once per request.

### Z9 (Info; confirmed by reading). Purge ordering and gates

- **Ordering.** The step-up is checked before the permission. An account without `media.purge` is asked for its password, then refused. Checking `principal.require(MEDIA_PURGE)` first is allowed by the coverage rule, which forbids only writes before the gate.
- **Gates.**
  - The library page's `gate` (`admin/src/media.rs:47`) and `manageable` require `media.upload` or `media.administer`. A role holding only `media.purge` cannot reach the page.
  - That is a lockout, not a bypass (recorded as open item (e)).
  - No CLI, web API or job calls `purge`. `Bearer::Unattended` is exempt from the step-up (`governance/mod.rs:1357`), but no unattended path reaches `purge` today.
- **Test.** The admin test asserts `403` for an uploader (`admin/tests/media.rs:742`). By my reading the uploader, who has no recorded step-up, should receive the step-up error (a 303) first. See "What could not be determined".

### Z10 (Info; confirmed by reading). `restoring` reaches nested saves

- `RESTORING` is a task-local around the whole restore (`entity/src/service.rs:1788`–`:1797`). Every entity operation a hook handler makes in the same task during the restore also sends `"reverting": true`, so it too may store a reference to a missing file.
- Only *missing* files pass (`media/src/hooks.rs:264`). Attach rules, the writer rule, required fields and type checks still apply to existing files. Spawned tasks do not inherit the task-local.
- No bypass, but the allowance is wider than "the restored revision".
- **Fix.** Set the flag only at the depth of the restoring operation, as `current_author` does.

### Z11 (Info; confirmed by reading). The recorder is easy to drop

- `corlith_media::hooks::register` and `register_with` return the recorder (`media/src/hooks.rs:422`) without `#[must_use]`.
- `EntityService::new` (`entity/src/service.rs:99`) still builds a storage with no recorder.
- An embedding that registers the hooks but does not attach the recorder records nothing, while `validate` still claims files. Those files are collected after the grace period.
- **Fix.** Add `#[must_use]`, or have `EntityService::new` take the recorder.

### Z12 (Info; confirmed by reading; pre-existing). Writes past the storage

- `strip_removed_fields` (`entity/src/subtype.rs:935`) removes a field's values without recording. The field rows for the removed field stay live: they refuse deletion, and `shows` rows remain for a field that no longer exists, until the item is next saved.
- This is fail-safe and pre-existing, but it is not listed as an open item.

### Z13 (Info; confirmed by reading). Residues of Y4 and Y7

- **Y4.**
  - The mark is never lowered, and there is no recovery command. After a rollback, or after a newer build is pointed at the database once (staging), the running code collects nothing indefinitely.
  - This is visible only through a `warn` per run and `db check-file-uses`'s exit code.
  - Document the recovery, or add a confirmed `record-file-uses --as-this-version`.
- **Y7.**
  - The `try_lock` winner itself awaits the load for up to `LOAD_TIMEOUT` (30 s) inside a request (`language/interface.rs:259`–`:270`). When loads keep timing out, one request per instance waits 30 s each time.
  - `personal_data_hidden` (`governance/mod.rs:985`) hides keys, duplicate entries and e-mail addresses. It does not hide PostgreSQL's `Failing row contains (…)` (names, addresses) if details reach the text, nor personal data that is not an e-mail.

---

## Tests that do not prove their claim

| Test | Assessment |
|---|---|
| kernel `y1_an_administrator_erases_a_file_whatever_names_it` (`tests/file_uses.rs:839`) | **The `restoring` path is not discriminated.** The item is first saved again with `cover` still naming the purged file (`:1015`), so the revert at `:1020` passes through the `held` allowance (`hooks.rs:264`) whether or not `reverting` is set. Removing `restoring` from both revert paths would pass. A discriminating test restores a revision naming a purged file into a row that no longer names it. The test also does not show that the bytes and rendition objects left the store: it checks the row and `serve` only, and does not show that any rendition existed before. Its doc comment mentions a working copy that the test never creates. |
| kernel `y2_a_use_recorded_during_a_pass_survives_it` | The pause point is *before* the batch is read (`file_uses.rs:381`), so the pass reads after the write. A replacing record (`record_held_in`) in place of `keep_held_in` would also pass. The test discriminates "no earlier snapshot", not "adds only" and not the share lock. |
| admin `y1_a_file_in_use_is_erased_from_the_library_after_a_step_up` | The uploader's `403` is not explained by my reading (Z9). The test has no CSRF-negative case for the purge route. |
| admin cache surface "the logo's file erased" | M14 survives, as admitted. The purge's explicit `pages::authority_changed` is unproven. |
| `y1_naming_someone_elses_file_does_not_pin_it` | Covers a single writer only. Nothing covers a later privileged save promoting a cited name (Z1). |
| Purge byte deletion | No test with a failing storage (Z2). |
| Y5 | Nothing covers a value with more candidates than a backend's parameter limit (Z4). |
| Y3 card storage | Proven only indirectly, by `y1_a_portrait_no_kept_card_revision_names_is_collected`: the current portrait is kept. That is adequate. |

The remaining new tests (Y3 injection, Y4, Y6, Y8, Y9, the backfill test, `naming_a_private_file_grants_no_access_to_it`, the grace-period bound) discriminate what they claim, by reading.

---

## Record accuracy

- **"The file's row goes … then its bytes and renditions" / "erased for good"** (status table, `ARCHITECTURE.md`, the dialog text). Overstated: the bytes are deleted best-effort and the audit says `purged: true` regardless (Z2). Copies may also remain in caches (Z3).
- **"A name its writer could not attach keeps only" / "someone else's text never pins it".** True only until someone who may attach the file saves the item (Z1).
- **"A revision naming it is restored without it (`corlith_entity::restoring`)".** True by reading, but untested; M5 removed both allowances together.
- **"Mutations … each failed it" for Y2.** Accurate for the reinstated snapshot logic. Add-only and the lock are not discriminated.
- **The confirmation's "will show nothing in its place".** Text that embedded the image shows a broken image, and a link leads to a 404.
- **`PAGES.md`.** The `Admin/Media/Index` row still says `usage` is "how many entity fields reference it". It is now the count of live uses.
- **`file_uses.rs`.** `ENTITY_HOOKS` and `REVISIONS` (`:600`–`:602`) still say "the media entity hooks".
- **Rules.**
  - No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` added.
  - No `unwrap` or `expect` in added non-test code.
  - No prohibited product term in added lines.
  - The new test hooks (`fail_next`, `pause_passes_at`, `set_load_timeout`) are `#[cfg(any(test, feature = "testing"))]`.
  - The commits carry no AI attribution.
- **Migrations.**
  - None added. `USES_VERSION` 2 converts the earlier marker rows inside locked transactions.
  - **From `a445e14`:** collection is held until the backfill. The stop-first upgrade order is documented, and an already-running `a445e14` instance cannot be stopped by anything stored (recorded).
  - Identical in effect on the four backends by reading; `lock_shared` is used as before in `entity/src/storage.rs`.
- **Frontend.**
  - The erase dialog is the existing native-`<dialog>` `ConfirmAction`: Cancel first and focused, focus returned on close.
  - It is shown only with `can_purge`.
  - It names the count of places but not the cached-copy residue.

---

## What could not be determined by reading

- Whether any test ran and passed, and whether the stated mutations were run.
- Why the admin test's uploader receives `403` rather than the step-up error. `require_step_up` runs first, and no recorded step-up exists for that client.
- Whether the database error text that reaches failure details includes PostgreSQL's `DETAIL` lines (Z13).
- The size limits on entity values, key/value entries and working copies, which decide whether Z4 is reachable through the web interface or only through older stored content.
- CDN and reverse-proxy behaviour in real deployments (Z3), and backups of the object store, which no purge reaches.

---

## Verdict

**Go, with conditions, for adding this tree to the public `main` branch.** Nothing was executed for this review.

Y3 is fixed at the right place and no storage lost its recording. Y2 and Y4–Y9 hold by reading. The purge is gated correctly. Against the public `a445e14`, this tree loses no file that the public release keeps.

The two Medium findings concern the honesty of erasure and the stability of the pin rule. Neither discloses data, but both should be settled or recorded before the release is described as supporting erasure.

Conditions:

1. **Z2:** make object deletion durable (a pending-deletion record in the row's transaction, retried by a job), or at least make the audit and the flash truthful when any object remains. Add a test with a failing store.
2. **Z1:** decide `~named`/`~cited` only for names a save introduces, and carry the marker forward otherwise. Record `named_by` in `media.delete`. Move "owners may delete files others' text embeds" to Owner decisions.
3. **Tests:** a revert of a revision naming a purged file into a row that no longer names it (`restoring`); a cited name not promoted by an administrator's publish.
4. **Record** Z3–Z7 as open items. Correct the "erased for good", `PAGES.md` and `PLACES` texts.

---

## Status of the fixes (fix author's record, not a verification)

Fixes for Z1–Z13, the tests above and the record, on `foundation` at `6f50de7`. Every row is written, awaiting independent verification. "Failed first" for Z1 and Z2 means the exploit test was run, unchanged but for the parts that call the new API, against `6f50de7`'s sources in a separate checkout (SQLite). Mutations were applied one or a few at a time to the fixed code and reverted; each named test failed under it.

### Z2 — erasure is true only when it is

- **Durable removal.** `FileStore::delete_where` (the one path of a purge, a library deletion and garbage collection) locks the file's row first, then, in the transaction that deletes it, writes one `file_removals` record per stored object — the original and every rendition, with the backend holding it (`RemovalCause`: `purge`, `delete`, `collect`). After the commit the objects are removed at once; `media.remove_objects` (every five minutes, `FileStore::remove_pending`) retries what storage did not confirm, waiting 30 s after the first failure and doubling up to six hours. A record is marked removed only when storage confirms the object gone (a missing object is gone); a file's records are cleared once all are. New table through the migration mechanism (`media` `0002_removals`, all four backends), classified in the column tripwire.
- **Audit and page.** `media.purge`: `attempted`, then `completed` with `"erasure": "requested"`, `objects` and `objects_pending`; a second record, phase `erased`, once every object is confirmed gone — by the purger at once when storage confirms, otherwise by the job as the system (recorded before the file's records are cleared: at least once). The flash says "Erased …: its stored copies are gone" only then, "Erasure of … requested" otherwise.
- **Renditions.** A rendition is recorded for removal (`render`, held an hour) before its object is written and is not written if its file is gone; recording the rendition lifts the hold in one transaction. If the file was deleted meanwhile the hold becomes a removal due now and is removed by the renderer; a failure there is logged and left to the job (the `let _ =` is gone).
- *Corrected by the thirty-fourth review:* "the one path" above was overstated — an upload's original was written after its row, unheld, so a deletion or erasure in between left its bytes behind (AA1); a deletion replaced a rendition's hold and an expired hold was cleared before a late write (AA2); and a failed upload's clean-up was recorded as an erasure (AA3). See that review's status table.
- **Stuck removals.** `corlith db check-file-uses` lists removals not confirmed after an hour and fails; `/healthz` and the dashboard carry a warning while any stands.

| Test | What it shows | Failed first | Mutations (each failed it) |
|---|---|---|---|
| kernel `z2_an_erasure_the_store_refuses_is_requested_until_the_bytes_are_gone` | A stored original that cannot be deleted (a held handle on Windows, a read-only directory on Unix): the audit says "requested" with one object pending, no `erased` record, the bytes remain; after storage recovers and the retry wait passes, the job removes them and records `erased` as the system | Yes, on `6f50de7`: the `completed` record said `{"purged": true, "filename": …, "sha256": …}` while the bytes remained | M12 (completion not recorded when nothing is pending) fails `y1_an_administrator_erases_a_file_whatever_names_it` |
| media `removals.rs` `z2_a_failing_store_leaves_a_pending_removal_that_a_later_run_clears` | Filesystem and S3-compatible store: a failing store leaves both objects (original and a real rendition) recorded; a run before the wait does nothing, a failing run backs off (the second wait twice the first), a run after recovery removes both and reports the erasure until it is cleared | New API | M1 (no removal record in the deleting transaction) |
| media `z2_a_stop_between_the_row_and_the_bytes_is_recovered_after_a_restart` | Both backends: the deletion is cut off after the commit (a store whose deletion never returns); a new `FileStore` on the same database and objects removes both | New API | M1 |
| media `z2_a_rendition_racing_its_files_deletion_leaves_no_bytes` | Both backends: a rendition's write is held while its file is deleted and the store then refuses the clean-up; the rendition is recorded for removal and a later run removes it | New API | M10 (the hold before the write removed) |
| media `z2_a_removal_that_keeps_failing_is_listed_as_stuck` | Listed only after the hour, at most the limit asked | New API | M1 |
| cli `the_file_uses_record_is_checked_against_this_code` (extended) | A stuck removal is listed by `db check-file-uses`, which fails | — | — |

### Z1 — a name keeps the marker it had

**The rule.** `FileStore::record_entity_in` decides `~named` against `~cited` only for a name the save *introduces* — one the item's recorded rows did not hold — and decides it for the account making that save (`may_newly_reference`). A name already recorded for the item keeps the marker it had, whoever saves (a moderator's publish, an administrator's typo fix, a nested or plugin write), so neither a later privileged save promotes a citation into a pin nor a later unprivileged save demotes a name in use. A name both ways in older records keeps `~named`. `media.delete`'s audit intent now has `named_by` (counts by kind, as the purge). The delete dialog says how many places the deleter may not see name the file ("they will be left without it"). The policy question — may an uploader delete a file someone else's published text embeds — is under "Owner decisions" in the ROADMAP; today's behaviour is kept.

| Test | What it shows | Failed first | Mutations |
|---|---|---|---|
| kernel `z1_a_privileged_save_does_not_turn_someone_elses_citation_into_a_pin` | Mallory cites the writer's file in an unpublished note; a moderator administering files publishes it and an administrator fixes its title; the row stays `~cited`, the owner deletes her file, and `media.delete` records `named_by.cited = 1` | Yes, on `6f50de7`: `["~named"]` after the moderator's save | M2 (a cited name decided again for the saver), M2b (every recorded name decided again) |
| kernel `z1_a_save_by_someone_who_may_not_attach_does_not_demote_a_name_in_use` | The writer names her own file; an editor who may attach nothing fixes the title; the name stays `~named` and the deletion is refused | Passed on `6f50de7` too (the old `already` kept `~named`): a regression guard | M2b |
| Vitest `tells the deleter how many places they may not see name the file`, `… of one place …` | The delete dialog's count | — | — |

### Z3–Z13

| Finding | What changed | Test | Failed first / mutations |
|---|---|---|---|
| Z3 | Public files `public, max-age=<n>, must-revalidate` with their `ETag`; `media.serve.public_max_age` default 300 s (was 86 400). Private files stay `private, no-store`. The self-hosting guide says what a CDN must do (honour the origin's lifetime, no stale serving, or purge `/files/<id>` and its renditions) and that backups are not reached; the purge dialog and flash say copies cached elsewhere may be shown for up to the configured minutes (Fluent, English and French; `cargo xtask catalogues`) | media `serve::tests` (`cache_control`), `serve.rs` header assertion; Vitest `erases after confirmation, saying what is left without it and how long caches keep it`, `says when nothing names the file it erases`; admin `y1_a_file_in_use_is_erased_from_the_library_after_a_step_up` (the flash) | Not an exploit test (a default) |
| Z4 | One helper, `corlith_db::in_chunks` (`IN_LIST_MAX` = 1 000), for every `IN` list built from a list of ids in `corlith-media` (`find`, `claim_for_save`, `reference_counts`, the owners of named files, `add_in`'s insert and update, `release_in`, removal clearing) and the kernel's usage list. A save whose values name more than `MAX_PINNING_CANDIDATES` (10 000) candidates is recorded in full (slice by slice) but what it newly names is `~cited`. A pass that cannot record one place rolls back its batch, records the others one by one, lists the failing place (`file_uses::unreadable`, `db check-file-uses`, a status warning), does not mark the site recorded and collects nothing that run | kernel `z4_a_value_naming_more_ids_than_a_backend_binds_saves_and_keeps_its_file` (a document and an item naming 33 003 ids), `z4_a_place_that_cannot_be_recorded_holds_collection_and_is_listed` | M6 (`IN_LIST_MAX` unbounded): `too many SQL variables` on SQLite. Other `IN` lists in the workspace were read: those bound by a batch or a page (`keep_entities`' 200 items, library pages of 50, card and listing pages) were left as they are |
| Z5 | `corlith_db::retry_transient` (and `Db::retry_transient`): a write transaction that fails with SQLSTATE 40001/40P01 or MySQL 1213 runs again, three times in all, only where the closure begins and commits its own transaction (not on a scoped handle); used by every entity save path (create, update, promote, pending version, several items at once). Recording locks the temporary files it makes permanent first, in id order (`lock_named_in`). The kernel's `Namer` remembers a reading for a minute, so a save's validation (before the transaction) renders its text and the recorder (inside it, under SQLite's write lock) reads the remembered result | media `deadlock.rs` `z5_two_saves_naming_one_new_file_at_once_both_succeed` (two connections, held between adding the reference and making the file permanent) | M4 (no lock): `1213 Deadlock found when trying to get lock` on MySQL; passes on MySQL and MariaDB with the lock. The retry and the remembered reading have no test of their own *Corrected by the thirty-fourth review:* only the files read as temporary were locked (AA5), and the remembered reading held only at low concurrency, keyed by content alone (AA6) |
| Z6 | `media.purge` records only the file's id (the target), the time, the actor and `named_by`; never the name, digest, owner, type or size. "Should erasure records keep the file's name or digest" is under Owner decisions with this stricter default | kernel `y1_an_administrator_erases_a_file_whatever_names_it` (no record of the purge has `filename`, `sha256`, `owner`, `mime`) | — |
| Z7 | The erasing page lists, to `media.purge` holders, other files with the same digest that they may manage (at most 20), each linked to its own page where its own erasure is checked and audited | admin `z9_erasing_needs_the_library_as_well` (another account's identical upload listed; an uploader is told of none); Vitest `lists identical files to erase each from its own page` | — |
| Z8 | `MediaService::usage`: live places first, an item's revisions one place (their items read in slices), configuration names read once per request, at most 100 places described and `usage_more` counting the rest (shown, and counted in the purge dialog) | kernel `y1_an_administrator_erases_a_file_whatever_names_it` (two revisions are one hidden place); Vitest `says how many more places name the file than are listed …` | — |
| Z9 | `purge` checks `media.purge` before the step-up. Why the admin test's uploader got 403: `editor()` signs in through `login()`, which steps up, so the step-up passed and the permission refused; an uploader who has not stepped up now gets the same 403. Decided: erasing is reached through the library, so a purging role holds `media.administer` too (documented, ROADMAP item (e) of the thirty-second review updated). A CSRF-negative case for the purge route | admin `y1_a_file_in_use_is_erased_from_the_library_after_a_step_up` (both uploaders 403; a stepped-up administrator's request without the CSRF header is 403 and erases nothing), `z9_erasing_needs_the_library_as_well`; kernel `y1_an_administrator_erases_…` | M7 (step-up first) fails the kernel test |
| Z10 | `restoring` records the entity depth it is entered at; only the operation one level below it is told `"reverting": true`. `revert_keeping` enters it around its own operation | entity `hooks.rs` `only_the_restoring_save_is_told_it_restores` (an item a hook handler saves during the restore is not told) | M11 (the flag task-wide, as before) |
| Z11 | `#[must_use]` on `hooks::register`, `register_with` and `recorder`. `DbEntityStorage::recorded(db, recorder)` is the only constructor outside tests; `DbEntityStorage::new` and `EntityService::new` exist only with corlith-entity's new `testing` feature | entity `entities.rs` `no_runtime_code_builds_a_storage_without_a_recorder` (reads every other crate's sources) | Compile-enforced *Thirty-fourth review:* the tripwire read plain source text, so a re-export or alias passed; strengthened |
| Z12 | A subtype change that strips a removed field's values (an update or an import) runs the entity recorder (`ConfigStore::record_entity_writes`, wired by the kernel) for the items it changed, after the new subtype is written, in the same transaction | kernel `z12_removing_a_field_releases_the_files_its_values_showed` | M8 (not recorded): the field row stays |
| Z13 | `corlith db record-file-uses --as-this-version --yes` (refused without `--yes`, with the warning) marks a site newer code recorded for this code, for a rollback; documented. A request starts a catalogue load in its own task and waits at most `REQUEST_WAIT` (1 s), the load finishing and storing on its own (classified in the spawn tripwire). The personal-data filter hides PostgreSQL's `Failing row contains (…)` | cli `the_file_uses_record_is_checked_against_this_code` (extended); kernel `z13_a_request_waits_a_bounded_time_for_the_catalogue_load_it_started`, `y7_a_failure_detail_keeps_no_personal_data` (a failing row added) | — *Corrected by the thirty-fourth review:* the command was documented but not audited (AA10) |

### Tests that did not prove their claim

| Test | Now |
|---|---|
| kernel `y1_an_administrator_erases_a_file_whatever_names_it` | Makes a real rendition and checks the original's and the rendition's files are on disk before and gone after; takes the file out of the item's current revision before the purge, then restores the first revision into the item that no longer names it — saved, showing no file, recording nothing (M3, the restoring allowance removed: `references a file that does not exist`); its comment no longer mentions a working copy. It also checks the permission before the step-up, both audit records and Z6 |
| kernel `y2_a_use_recorded_during_a_pass_survives_it` | Extended: a use the writer recorded that the pass cannot read from the stored value (as for a format only another instance renders) survives the pass (M13, the pass replacing instead of adding: fails) |
| admin `y1_a_file_in_use_is_erased_from_the_library_after_a_step_up` | Explains the uploader's 403 (above); CSRF-negative case added; a visitor's page cached before the erasure no longer lists the file after it |
| M14: the purge's explicit `pages::authority_changed` | Redundant, and removed: the gate's release after the `completed` record (which follows the row's deletion) forgets every page tagged with the authority tag (`GovernanceLock::commit`). With the call removed (M5) the cached-page assertion above still passed, which is what showed it |
| `y1_naming_someone_elses_file_does_not_pin_it` | Kept; the later privileged save is `z1_a_privileged_save_…` |
| Purge byte deletion, Y5 beyond the limit | The Z2 and Z4 tests above |

### Records corrected

- "Erased for good", "the bytes and renditions go", "will show nothing in its place": the dialog, the flash, the permission's description, `ARCHITECTURE.md`, the kernel's and the admin's comments, and the thirty-second review's status rows (marked "Corrected by the thirty-third review").
- "Someone else's text never pins": `ARCHITECTURE.md`, `files.rs` (`NAMED`, `CITED`, `delete_unreferenced`, `record_entity_in`), `hooks.rs`, `file_uses.rs`, the admin's comment, the thirty-second review's rows.
- `PAGES.md`: the `Admin/Media/Index` row's `usage` (live uses), the `Admin/Media/Show` props and the purge's audit and flash, the public files' `Cache-Control`.
- `file_uses.rs` `ENTITY_HOOKS` and `REVISIONS`: the media recorder, in each write's own transaction.

### Bugs found beyond the review

- **The Z2 race was wider than the review said.** `delete_where` read a file's renditions before deleting its row without locking the row: on MySQL, MariaDB and PostgreSQL (READ COMMITTED) a rendition recorded between that read and the delete was removed by the foreign key's cascade without being in the list, so its bytes stayed even when every deletion succeeded. The row is now locked first. Present at public `a445e14` (`git show a445e14:crates/corlith-media/src/files.rs`: the same unlocked read).
- **The purge's audit record kept the file's name, digest and owner** (Z6) — reported by the review; fixed as above.

### Runs after the last change

The complete suites of every crate this pass touched — `corlith-db`, `corlith-entity`, `corlith-media`, `corlith-kernel`, `corlith-admin`, `corlith-cli` and `corlith-i18n` (`--all-features --no-fail-fast`) — on each backend, with the compose object store up for the S3-compatible tests:

| Backend | Passed | Failed |
|---|---|---|
| SQLite | 1 565 | 0 (the step-up coverage table missed two new functions taking an actor in the first run; classified, and the kernel's library tests run again: 167 passed) |
| PostgreSQL | 1 565 | 0 |
| MySQL | 1 565 | 0 |
| MariaDB | 1 565 | 0 |

Also run: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings` (clean), `cargo xtask catalogues`, Vitest (93 files, 867 tests; the media pages' branch coverage 94.66 %), `tsc --noEmit`. The mutations above ran on SQLite, M4 on MySQL; the Z5 test passes on MySQL and MariaDB.

**Not run:** Playwright, the fuzz targets, the GitHub workflows, and the suites of crates this pass did not touch. The Z1 and Z2 exploit tests on `6f50de7` ran on SQLite only; the other findings' "failed first" is shown by mutations that restore the earlier behaviour (M3, M4, M6, M7, M8, M11, M13).
