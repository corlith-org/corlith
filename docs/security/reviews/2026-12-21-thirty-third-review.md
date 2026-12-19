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
