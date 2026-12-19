# Thirty-fourth security review — 2026-12-21

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `7b631ef` with `git show`, `git log`, `git diff 6f50de7 7b631ef`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the thirty-third review:

- `07616eb` "Make file removal durable and close the thirty-third review's findings" (code, tests, frontend, catalogues, `ARCHITECTURE.md`, `PAGES.md`, `ROADMAP.md`, the self-hosting guide).
- `351d26e`: the step-up coverage table.
- `0d9301e`, `e718d1b`: the status table appended to the thirty-third review.
- `7b631ef`: the merge.

`0dd0df1` (a Phase 3 roadmap section about the operator command line) is in the range but out of scope.

The status table, the ROADMAP lines, `ARCHITECTURE.md`, code comments and commit messages were treated as claims from an interested party, not as evidence. Line numbers are at `7b631ef`. Paths are relative to `crates/` unless they start with `docs/` or `frontend/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, configuration, deployment or library behaviour that I did not observe.

---

## Summary

- **No removal can destroy another live file's bytes.**
  - Object keys come from the file's own id, never from its content. An original is `files/<2 hex>/<id>` (`media/src/key.rs:41`). A rendition is `renditions/<rendition>/<definition digest>/<id>.<ext>` (`key.rs:48`).
  - The id is a fresh `Uuid::now_v7()` per stored upload (`media/src/upload.rs:438`). A duplicate upload by the same owner returns the existing record and writes nothing (`upload.rs:428`). Identical content from another account gets its own id and its own key.
  - `file_removals` is keyed by `(backend, storage_key)`. Every record names a key derived from the deleted file's id. The worst cross-object effect is within one file: see AA7.
- **Z2 is fixed for the paths the author traced, but not for the original's upload (AA1, Medium).** The upload inserts the file's row *before* it writes the bytes (`upload.rs:456`–`:460`). A deletion or erasure in that window records the original for removal, finds nothing to delete ("missing counts as gone"), and clears the record. The put then lands, leaving bytes with no row, no record and no quota. The file's owner can do this on purpose. This is pre-existing, but it is the same sink that the rendition path now guards.
- **The rendition guard has two gaps** (AA2, Low).
  - The file's deletion overwrites a rendition's hold when the rendition's key is already recorded.
  - A hold whose one-hour lease expires is cleared before a late write.
  - In both cases, bytes can outlive the file after `erased` is recorded. The ROADMAP's "no byte outlives its file" is therefore not true as written.
- **The save retry repeats no side effect, by reading.** Every retried closure (`entity/src/service.rs:187`, `:296`, `:395`, `:525`, `:589`) only:
  - begins a storage transaction;
  - re-checks the subtype and references under lock;
  - writes;
  - runs the `BeforeCommit` work: the media recorder, the card `SaveStep` and the epoch bump, all database writes in the same transaction, plus a pure `Namer` reading;
  - commits.

  `validate`, `before_save` and plugin hooks run in `prepare`, before the closure. `after_save` (events, mail, jobs, cache) runs after it. A real concurrent save is still caught by the `expected_revision` check (`stale`), and unique violations are not retried. Nothing tests any of this (AA5).
- **The `Namer` memo is content-only.** It is keyed by the SHA-256 of the value's JSON (`kernel/src/file_uses.rs:121`). It holds no account data, so one account's reading cannot leak to another. Staleness after a text-format change is recorded as ROADMAP (c). See AA6.
- **Z1, Z3, Z4, Z6, Z9–Z13 hold by reading.** Residues are noted in AA3, AA4 and AA8–AA11.

**Counts:** 0 High, 1 Medium (AA1), 3 Low (AA2–AA4), 7 Info (AA5–AA11).

---

## Findings

### AA1 (Medium; confirmed by reading, the window's length suspected). An upload's bytes are written after its row: a deletion in between leaves unaccounted bytes forever, and an erasure in between is audited `erased` while the bytes remain

- **Code.**
  - `MediaService::upload` inserts the row (temporary, `updated_at == created_at`) and the quota (`media/src/upload.rs:456`). Only after that does it `put` the bytes (`:457`–`:462`).
  - `FileStore::delete_unreferenced` admits a file whose `updated_at` equals `created_at` at once (`media/src/files.rs:1150`). `FileStore::delete` admits anything.
  - `delete_where` (`files.rs:1107`) records the original for removal and removes it at once.
  - Both stores report a missing object as removed: local `storage/local.rs:147`; S3 `storage/s3.rs:205`, and an S3 multipart object is not visible until it completes. The local `put` writes a temporary file and renames it (`local.rs:94`–`:110`).
  - `settle` then clears the record of a `delete` or `collect` at once (`files.rs:1376`), and of a `purge` after `erased` is recorded.
- **Scenario (low privilege).**
  1. An uploader with `media.upload` starts a large upload.
  2. As soon as the row appears in the library (`FileStore::list` has no status filter), they delete it from a second tab. They own the file, nothing names it, and the claim guard passes.
  3. The row and quota go. The original is "removed" (missing), marked, and cleared.
  4. The `put` completes. The bytes are stored under a key that no row and no removal record names, and they are counted in no quota. `Upload` still returns the deleted record.

  Repeating this fills the store without limit. Nothing ever finds the bytes: there is no sweep of the store.
- **Scenario (erasure).** An administrator erases a file that is still being stored. The audit records `completed` with `objects_pending: 0`, then `erased`, and the flash says "its stored copies are gone". The bytes then arrive.
- **Rule 11.** The rendition path received exactly this guard: a hold before the write, and a re-check after it. The original's write is the other path to the same sink and was not checked. Present at the public `a445e14` (same order).
- **Fix at the invariant.** Before any object is written, record it for removal in the transaction that inserts its row: an `upload` hold, as for `render`, due after a lease. Lift the hold only in a transaction that re-reads the row after the `put`; if the row is gone, remove the object. A deletion must not *replace* such a hold (see AA2), and the hold must not be cleared while its lease runs. Alternatively, insert the row only after the `put`, with the hold written first, so that the id is not visible while the bytes are in flight. Test: delete the file between the insert and a held `put` (both backends); the bytes must be gone and the quota consistent afterwards.

### AA2 (Low; confirmed by reading, the timing suspected). Two ways a rendition's bytes outlive their file after the erasure is recorded as complete

- **(a) The file's deletion overwrites the hold.**
  - The precondition: a rendition whose row exists but whose bytes are missing is generated again (`derivatives.rs:207`). This happens after storage loss or a partial restore.
  - The renderer's hold (`hold_rendition`, `files.rs:1871`) is a `render` record for key K.
  - `delete_where` then reads K from `file_derivatives` and writes its own record for K. That write is an upsert on `(backend, storage_key)` (`request_removal_in`, `files.rs:390`), so it *replaces* the hold: cause `purge`, due now.
  - The immediate removal finds K missing, marks it, and the erasure completes: `erased` is recorded and the records are cleared.
  - The renderer, which passed its `find` before the deletion committed, then writes K. `record_derivative` fails on the foreign key. `rendition_lost` is an `UPDATE` (`files.rs:1924`) and finds no row, and `remove_lost_rendition` finds no record. K's bytes are orphaned.
- **(b) The lease expires.**
  - A renderer that stalls for more than `RENDER_LEASE` (an hour) between its hold and `record_derivative`, for example on a slow S3 `put` or a paused VM, finds its hold removed and cleared by the job (cause `render`, not owned, object missing).
  - If the file is deleted before the late write, the write lands with no record, for the same reason as in (a).
  - ROADMAP "Thirty-third review (rest)" (a) says "no byte outlives its file". That holds only when the file outlives the renderer.
- **Fix at the invariant.**
  - A removal record written by a deletion must not replace a `render` hold. Keep the hold's row (key the table by `(backend, storage_key, cause)`, or leave the hold's due time alone), and do not clear a file's records while any hold's lease runs.
  - `rendition_lost` must *insert* a removal record for its own key (an upsert, due now), not update one that may be gone.
  - Tests: a regenerated rendition racing an erasure; a renderer that resumes after the lease with its file deleted.

### AA3 (Low; confirmed by reading). A failed upload's clean-up is recorded as an erasure that nobody asked for

- When the `put` fails, the upload calls `let _ = self.files.delete(record.id, …)` (`upload.rs:465`). `FileStore::delete` uses `RemovalCause::Purge` (`files.rs:1019`).
- `settle` treats every file with a `purge` record as an erasure (`files.rs:1362`–`:1374`) and leaves its records for `clear_erased`. The upload never calls that.
- So the next `media.remove_objects` run records `media.purge`, phase `erased`, as the system (`kernel/src/media.rs:1466`). The log gets an erasure completion with no `attempted` or `completed` record before it.
- The `let _ =` also hides a failed clean-up. The row then stays temporary and is collected later, which is fail-safe.
- **Fix.** Give the upload's clean-up its own cause (`delete`, or a new `abandoned`) through a non-purge entry point. Make `settle` report erasures only for files whose purge was audited, by keying on the `attempted` record or by storing the audit's id in the removal record.

### AA4 (Low; confirmed by reading for the text, the storage behaviour suspected). "Its stored copies are gone" is stated where storage may keep them

- The flash `admin-media-purged` ("Erased …: its stored copies are gone", `i18n/catalogues/en/admin/media.ftl:78`), the `erased` audit phase and `PAGES.md` treat a successful `delete` call as erasure. That is not true on every store:
  - On an S3 bucket with versioning enabled, `DeleteObject` adds a delete marker and the earlier version keeps the bytes.
  - An aborted S3 multipart upload leaves parts that no key names.
  - A local `put` that stops before its rename leaves a temporary file.
- The self-hosting guide mentions backups (`docs/guide/self-hosting.md:398`) and CDNs, but not bucket versioning or lifecycle rules.
- **Fix.** Document in the guide that erasure needs an unversioned bucket, or a lifecycle rule that expires non-current versions and incomplete multipart uploads. Optionally, the S3 backend can refuse to start, or warn, when versioning is enabled.

### AA5 (Info; confirmed by reading). The save retry is safe as written, but untested and narrow

- **Transient errors.** By reading (`db/src/error.rs:47`–`:63`), a transient error is SQLSTATE `40001` or `40P01`, or MySQL `1213`.
  - Under READ COMMITTED (the default on PostgreSQL, and set for MySQL/MariaDB), PostgreSQL does not raise `40001`.
  - MySQL rolls the whole transaction back on `1213`, so re-running from `begin` is sound.
  - A lock-wait timeout (`1205`), which rolls back only the statement, is not retried. That is correct.
- **Where it applies.** Configuration, key/value, working-copy and redirect saves that record held files (`record_held_in` → `lock_named_in`) are not retried, so a deadlock there still fails the user's save.
- **Remaining deadlock.** `lock_named_in` (`files.rs:661`) reads every file's status without a lock and then locks only the temporary ones. A file released to temporary between those two reads is updated to permanent without having been locked first, which is the Z5 upgrade pattern on a narrower window.
- **No test.** Nothing makes a save lose a lock conflict and checks that it is retried, and nothing checks that the save's hooks fire once (admitted). The deadlock test (`media/tests/deadlock.rs`) drives `record_held_in`, not an entity save. It discriminates only on MySQL and MariaDB.

### AA6 (Info; confirmed by reading). The `Namer` memo

- **Keying.** The key is the value's JSON digest only, with no format version (`kernel/src/file_uses.rs:121`–`:152`). For up to a minute after a text format changes, a save of an unchanged value can be read as before. That is recorded as ROADMAP (c). It is fail-safe for collection: the pre-collection passes read again after the minute, and the grace period is at least an hour. It can still shift which names a save *introduces*, and so the Z1 marker.
- **Sharing.** The memo is shared by every request of the process. It is content-derived, so no account's reading reaches another.
- **Size.** It keeps 32 readings, process-wide. Under concurrent saves, the validation's reading is evicted before the recorder needs it, so Z5's "rendered outside the lock, and only once" holds only at low concurrency. The recorder also reads the stored row as the database returns it. On MySQL, the JSON normalisation can change numbers, so the digest can differ and the reading is a miss: correct, but slower.
- **No test.** Nothing tests the memo (admitted).

### AA7 (Info; confirmed by reading). The `render` removal checks ownership without a lock

- `attempt_removal` for a `render` record reads `file_derivatives` (`files.rs:1256`), then deletes the object (`:1284`).
- In between, a concurrent renderer of the same rendition can write and record the same key. The job then deletes a recorded rendition's bytes.
- This stays within one file (the key carries its id), and it self-heals: `existing` re-renders a recorded rendition whose bytes are missing (`derivatives.rs:207`).
- Fix if wanted: lock or re-check the record in a transaction that also confirms the hold still exists before the delete.

### AA8 (Info; confirmed by reading). Z1 and Z4 residues

- **Marker scope.** The carried-forward marker is per `(item, file)`. It is read from the item's `~named`/`~cited` rows, row and pending version together (`files.rs:1527`).
  - Removing a name and adding it back in a later save decides it again, for that saver.
  - Translations, if they are separate items, carry their own markers. I could not determine how translations are stored.
  - Working copies are `~draft` and never pin.
- **Pins by introduction.** A pin can still be obtained by having a privileged account *introduce* the name (social engineering). It then lasts for as long as the text names the file. That is by design.
- **Oversized saves.**
  - A name introduced in a save over `MAX_PINNING_CANDIDATES` (10 000) is recorded `~cited` and then *keeps* `~cited` after the value shrinks.
  - A co-editor who pads a shared item therefore makes the file owner's own later embed non-pinning for good. An owner or an administrator can then delete the file without refusal.
  - Nothing is collected because of this: every candidate is still recorded. So this is not file loss, only a lost refusal.
- **Owner check.** `may_attach` is decided against the account saving. A name that the pre-collection pass adds (`keep_for_entity_in`, `files.rs:1600`) is decided against the pass's own `may_attach`, not the writer who introduced it. It is carried forward from then on.

### AA9 (Info; confirmed by reading). The delete dialog's count and `named_by`

- The "places you may not see" count only counts `hidden` among the first `USAGE_LISTED` (100) places (`frontend/src/pages/Admin/Media/Show.tsx:47`). Hidden places in `usage_more` are not counted.
- `named_by` in `media.delete` is read before the deleting transaction (`kernel/src/media.rs:1347`), so it can be one save stale. Both are informational texts.

### AA10 (Info; confirmed by reading). The recovery command is not audited

- `corlith db record-file-uses --as-this-version --yes` can cause files that only newer code knows to be named to be collected. The refusal text and the success message say so correctly (`cli/src/db.rs:206`, `:235`).
- It runs `record_existing` first, which only adds. It then lowers the mark with only a `tracing::warn!` (`kernel/src/file_uses.rs:571`), and writes no audit record.
- `db site-key-reset` is audited as `Actor::operator()` (`cli/src/db.rs:91`). This command should be too.

### AA11 (Info; confirmed by reading). Upgrade, rollback and the catalogue wait

- **Migration `media` `0002_removals`.**
  - It is one additive `CREATE TABLE` plus two indexes through the shared `Table` DSL, so it has the same effect on the four backends by reading.
  - The primary key is `(backend VARCHAR(64), storage_key VARCHAR(512))`: 2 304 bytes in `utf8mb4`, under InnoDB's 3 072.
  - The `CHECK` is enforced on MySQL 8.0.16+ and MariaDB 10.2+.
  - It is safe from `a445e14` and from `9ba8a2c`.
- **Rollback.** After a rollback the table stays and older code ignores it. Pending removals are not processed and erasures stay "requested" until the site is upgraded again. An older instance running beside this one deletes bytes without records and writes renditions without holds. The stop-first upgrade order covers this, but the guide does not mention removals.
- **Catalogue wait (Z13).** `sync_packages_for_request` (`kernel/src/language/interface.rs:292`) now lets a request render with the stored catalogue while a slow load finishes.
  - The catalogue route is still consistent, because its address is the content hash and `immutable` is set only when the hashes match (`:535`).
  - Pages can show a removed package's wording for up to `LOAD_TIMEOUT`.
  - `update_overrides` validates overrides against possibly stale package catalogues (`:642`).

---

## The questions asked, answered

| Question | Answer |
|---|---|
| Bytes with no row and no record | Yes: the upload window (AA1), and the rendition hold being overwritten or expiring (AA2). Not otherwise found: a deletion locks the row first (`files.rs:1118`), and a rendition recorded after that lock fails on the foreign key and removes its own hold. Several instances are idempotent: the deletes are idempotent, and `erased` may be recorded twice (admitted) |
| A removal destroying another live file | No: keys are derived from the file's id, never from its content (Summary). Within one file, the only case is a self-healing rendition re-render (AA7) |
| Does the job give up? | Never. It retries every six hours at most, and the record stays listed as stuck (`stuck_removals`) |
| Growth | Bounded by deletions times renditions. A low-privilege user creates rows only by uploading and deleting, which is quota-bound, apart from AA1's bypass. `settle(None)` scans the table each run without a limit: a cost, not a risk |
| `erased` by the system | It records the system as the actor. The purger is in the `completed` record for the same target, so nothing is hidden. It can repeat (admitted), and it can appear without any request (AA3) |
| Error text | The storage error goes only to `tracing::warn!` (`files.rs:1305`). Nothing is stored, and the status warning is generic |
| Retry side effects | None, by reading (Summary, AA5) |
| Memo | Content-only, no cross-account leak, and staleness is fail-safe for collection (AA6) |
| Z3 | Revalidation looks the row up first, so an erased file or rendition answers 404, never 304 (`serve.rs`; renditions through `resolve` → `get`). Private files are `private, no-store`. A range response carries the same headers |
| Z9 | `media.purge` is checked before the step-up, and the file is looked up only after both, so there is no existence oracle (`kernel/src/media.rs:1399`) |
| Z11 | The `testing` feature is enabled only by `[dev-dependencies]` and `--all-features` (test, clippy and coverage steps in `xtask`). The `Dockerfile` release build passes no feature. `EntityStorage` remains a public trait that an embedding could implement without a recorder |
| Z13 | Not audited (AA10). The warning is accurate |

---

## Tests that do not prove their claim

| Test | Assessment |
|---|---|
| Save retry (`retry_transient` around entity saves) | **No test** (admitted). Nothing shows that a transient error is retried, that a non-transient one is not, or that hooks fire once per save |
| `Namer` memo | **No test** (admitted) |
| media `deadlock.rs` `z5_two_saves_naming_one_new_file_at_once_both_succeed` | Drives `record_held_in` directly, not an entity save. It discriminates only on MySQL and MariaDB (M4 there). On SQLite and PostgreSQL it passes with or without the lock |
| media `z2_a_rendition_racing_its_files_deletion_leaves_no_bytes` | Covers a rendition that is not yet recorded. It does not cover a regenerated, already-recorded rendition (AA2 a) or an expired lease (AA2 b) |
| Upload racing a deletion | **No test** (AA1) |
| Failed upload's clean-up | No test that it writes no `media.purge` record (AA3) |
| kernel `z2_an_erasure_the_store_refuses_…` | On Unix it relies on a read-only directory, which root ignores (admitted). It would then fail rather than pass falsely |
| Z1 and Z2 "failed first" | Run on SQLite only (admitted). The Z1 marker logic is not backend-specific. Z2's row lock (the extra bug) matters only on PostgreSQL, MySQL and MariaDB, and no test shows it there before the fix |
| entity `no_runtime_code_builds_a_storage_without_a_recorder` | Reads source text. A re-export or alias under another name would pass. Compilation (`#[cfg]`) is the real guard |
| cli `the_file_uses_record_is_checked_against_this_code` (stuck removal) | Inserts the record by hand. It shows the listing, not that the job leaves a failing removal stuck (`removals.rs` covers that) |
| M14 | The removal of `pages::authority_changed` is shown by one cached-page assertion. By reading, `GovernanceLock::commit` forgets the authority tag (`governance/mod.rs:1748`), which is adequate |

The other new tests (Z1 promote and demote, Z4 33 003 ids and the unreadable place, Z10 nested restore, Z12 stripped field, Z13 bounded wait, `y1_…` restoring and renditions on disk, `y2_…` add-only, the admin CSRF-negative case) discriminate what they claim, by reading.

---

## Record accuracy

- **ROADMAP "Thirty-third review (rest)" (a)**, "no byte outlives its file": false (AA2 b), and also by AA2 a.
- **Status table Z2**, "the one path …; a rendition … not written if its file is gone": accurate for renditions not yet recorded. It is silent on the original's upload (AA1).
- **"Erased …: its stored copies are gone"** (flash, `PAGES.md`, `ARCHITECTURE.md`): true of the store's answer, not of versioned buckets (AA4), nor of AA1 and AA2.
- **Status table Z5**, "the formatted text is rendered outside the lock, and only once": true only at low concurrency (AA6).
- **Status table Z13**: the command is "documented" but not audited (AA10).
- **Rules.**
  - No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` added.
  - No `unwrap` or `expect` in added non-test code. `unwrap_or` and `unwrap_or_else(PoisonError::into_inner)` only.
  - No prohibited product term in added lines.
  - The test hooks are behind `testing` features.
  - The commits carry a DCO sign-off and no AI attribution.
- **Frontend.**
  - The erasing page lists same-content files to `media.purge` holders only, filtered by `may_manage`.
  - The delete dialog joins two translated sentences with a space (an i18n nit).
  - AA9's count.

---

## What could not be determined by reading

- Whether any test ran and passed, and whether the stated mutations were run.
- How long the upload window lasts in practice on each store, and whether upload rate limits make AA1's storage growth material.
- Whether translations are separate items for the Z1 marker (AA8).
- Whether any deployment enables S3 bucket versioning (AA4).
- Whether `stage_save`, the staged-item restore path (`kernel/src/access.rs:2100`), makes its save exactly one entity level below `restoring`. If it nests deeper, `reverting` is silently not sent: a lockout for that restore, not a bypass.

---

## Verdict

**Go, with conditions, for keeping this tree on the main branch.** Nothing was executed for this review.

No removal can destroy another live file's bytes, and the save retry repeats no side effect. Z1, Z3–Z13 hold by reading. Against the public `a445e14`, this tree loses no file and leaves fewer bytes behind. AA1 is pre-existing.

Conditions before the release is described as supporting erasure:

1. **AA1:** hold the original's object before it is written, as renditions now are, and remove it if its row is gone after the `put`. Add a test that deletes a file during a held `put`.
2. **AA2:** a deletion must not replace a `render` hold, a lost rendition must insert its own removal record, and no hold may be cleared while its lease runs. Correct ROADMAP (a).
3. **AA3:** the upload's clean-up must not be recorded as an erasure.
4. **AA4:** document bucket versioning and incomplete multipart uploads in the self-hosting guide.
5. **Tests:** the save retry (a transient error injected once; hooks counted) and the memo, or record both as open items.

---

## Status of the fixes (fix author's record, not a verification)

Fixes for AA1–AA11 and the "unproven by test" list, on `foundation` at `0cc7afc`. Every row is written, awaiting independent verification. "Failed first" means the test was run against the code before its fix (the fix set aside, the test unchanged) and failed at the assertion named. Mutations were applied one at a time to the fixed code and reverted; each named failed the tests listed and passed again once reverted.

### AA1, AA2, AA7 — one hold on every stored object

**The mechanism** (`files::Hold`; `media` `0003_holds` adds `file_removals.holder` and `held_until`, all four backends, `holder` classified in the column tripwire). No object — an upload's original or a rendition — is written, and no recorded object removed, without first holding its removal record under a fresh token:

- An original is held in the transaction that inserts its row (`FileStore::insert`), a rendition in one that locks its file's row (`hold_write`; `NotFound`, nothing written, once the file is gone).
- A deletion's record (`request_removal_in`) replaces the cause and due time of an existing record but never its hold, and nothing removes a held object while its lease runs (`removal_due`). So a deletion or erasure during a write leaves the object pending, and the erasure is not reported `erased` until it is gone.
- The writer renews its lease every quarter of `HOLD_LEASE` (an hour; renamed from `RENDER_LEASE`) while it writes (`held`), then confirms in a transaction that locks the file's row and the record, only while the file exists and the hold is still its own (`confirm_write`). Otherwise it gives the object up (`give_up_write`): the record — written if there is none (AA2's lost rendition) — becomes a removal due now and nobody's, and the object is removed at once. An upload that does not complete also loses its row and quota, as a deletion (`RemovalCause::Delete`), never an erasure (AA3).
- The removal job takes a record — an expired lease included — in a transaction that locks it (`claim_removal`, AA7), drops it instead if a file's row (`files` or `file_derivatives`) names the object, and marks the object removed or backs off only while the record is still its own. A writer that gave the object up meanwhile has made it due again, so a deletion that ran before the bytes landed runs again.

ROADMAP "Thirty-third review (rest)" (a) now states exactly what is guaranteed (including that a writer paused past its lease can land bytes after `erased`, and removes them itself when it resumes). The AA7 residual (a renderer on another instance re-holding just after the job took the record) is an open item.

| Test | What it shows | Failed first | Mutations (each failed the tests named) |
|---|---|---|---|
| media `removals.rs` `aa1_an_upload_deleted_while_its_bytes_are_written_leaves_no_bytes` | Both backends: the owner deletes the file from the library while its write is held in the store; the upload reports the file gone, the bytes are not stored, the quota is zero, nothing is pending | Yes, all four databases: the bytes were stored (filesystem backend, the first in the loop) | M5; with M1 or M2 alone it still passes (the writer's re-check removes the bytes), and with M7 the upload fails before anything is kept |
| media `aa1_an_erasure_during_an_upload_is_complete_only_once_its_bytes_are_gone` | Both backends: an erasure during the held write leaves the original pending; a removal run reports nothing erased; after the write the bytes are gone and the run reports the erasure | Yes, all four: `erased` was reported while the bytes were in flight | M1 (a deletion replaces the hold), M2 (removals ignore holds), M5 (giving up does not reset an existing record), M7 |
| media `aa1_looping_upload_and_delete_does_not_grow_the_store` | Both backends: five rounds of upload-and-delete-while-writing leave no object, no pending record, zero quota | Yes, all four: the first round's bytes were stored | M5 |
| media `aa2_a_regenerated_rendition_racing_an_erasure_leaves_no_bytes` | Both backends: a recorded rendition whose bytes went missing is rendered again while the file is erased; not erased until the renderer, finding the file gone, removes the bytes | Yes, all four: `erased` was reported early | M1, M2, M5, M7 |
| media `aa2_a_renderer_resuming_after_its_lease_with_its_file_erased_leaves_no_bytes` | Both backends: the job takes an expired hold, the file is erased, then the late write lands; the renderer records its own object and removes it | Yes, all four: the late bytes stayed | M7 |
| media `aa2_a_live_hold_is_never_removed_under_its_writer` | Both backends: a run within the lease removes nothing; the rendition is confirmed and kept | Passes on the earlier code too (a guard against regressions, not an exploit) | M7 |
| media `aa7_a_renderer_whose_hold_was_taken_never_records_a_rendition_without_bytes` | Both backends: the job has taken the expired hold and is about to delete when the write lands; the renderer does not record it | New store hook (a held deletion) | M3 (confirming without checking the hold), M7 |
| media `aa7_a_removal_never_marks_gone_an_object_given_up_after_it_deleted` | Both backends: the job's deletion ran before the bytes landed; the writer gives them up and its own removal fails; the job does not mark the record removed, and a later run removes the bytes | New store hook | M3, M4 (marking removed without checking the hold), M7 |
| media `aa3_a_failed_uploads_clean_up_is_not_an_erasure` (AA3) | Both backends: a failed write leaves no row, zero quota, and no erasure reported | Yes, all four: the clean-up was reported erased | M6 (the clean-up as `purge`) |
| media `z2_*` (four, unchanged) | Still pass; `z2_a_stop_between_the_row_and_the_bytes_is_recovered_after_a_restart` made the removal's own hold lease-less (a restarted process takes it over at once) | — | M7 fails all four; M5 fails `z2_a_rendition_racing_its_files_deletion_leaves_no_bytes` |

Mutations (each on SQLite and PostgreSQL): M1 a deletion's record replaces the hold (`holder`, `held_until` among its upsert's columns); M2 removals ignore holds (`removal_due` without the hold condition); M3 `confirm_write` does not check the hold is the writer's; M4 the removal marks the object removed without checking its own hold; M5 giving up only inserts a missing record (an existing one is not made due and nobody's); M6 the upload's clean-up as an erasure (`purge`); M7 no hold taken at insert. The exploit tests ran on all four databases, unfixed and fixed.

### AA4 — what an erasure reaches

- Self-hosting guide: what `erased` means and does not; bucket versioning (unversioned, or a lifecycle rule expiring non-current versions; object lock); incomplete multipart uploads (Corlith aborts a failing one; a crash's parts need an `AbortIncompleteMultipartUpload` rule — the object store client cannot list them, an open item); local temporary files.
- `Storage::sweep_abandoned` (local: `<root>/.tmp/*.part` untouched for the lease) through `StorageRegistry::sweep_abandoned`, called by `media.remove_objects`. Test: media `storage.rs` `local_storage_sweeps_the_temporary_files_of_writes_that_stopped` (an old one removed, a fresh one and other files kept, objects untouched). The call from the job is not tested on its own (open item).

### AA5 — the retry, the lock and the release

| Change | Test | Failed first | Mutations |
|---|---|---|---|
| `ConfigStore::set` and `KvNamespace::set` run in `retry_transient` (each is one transaction that only reads and writes its rows and records what it names, so running it again is safe) | entity `retry.rs` `aa5_configuration_and_key_value_saves_that_lose_a_deadlock_are_run_again` (a real deadlock: the recording locks `probe.a`, another transaction that wrote 200 rows locks `probe.b` and then asks for `probe.a`; PostgreSQL, MySQL and MariaDB abort the save) | Yes: without the retry, PostgreSQL, MySQL and MariaDB fail with the deadlock | Retry removed from config, kv and entity saves together (one run): both `retry.rs` tests fail on PostgreSQL, MySQL and MariaDB. The key/value retry was not mutated on its own |
| Entity saves (already retried, untested) | entity `aa5_an_entity_save_that_loses_a_deadlock_is_run_again_with_its_hooks_once`: the save's `BeforeCommit` loses the deadlock once; it runs twice, `before_save`, `validate`, `inserted` and `saved` once each, one entity and one revision | Not an exploit (no bug) | Retry disabled: fails on the three |
| `lock_named_in` locks every named file's row in id order, not only those read as temporary | media `deadlock.rs` `aa5_a_file_released_between_the_read_and_the_lock_does_not_deadlock` (a third save releases the file between the two saves' read and their references) | Yes, MySQL and MariaDB: `1213 Deadlock found` | The earlier lock restored: same failure |
| **Further bug found:** `release_in` updated "nothing names it" without locking the rows first; on PostgreSQL the update's subquery reads as of its own start, so a release that waited for a save naming the file still saw it unnamed and made a named file temporary. Now the rows are locked first | the same test (final assertion: the file is permanent) | Yes, PostgreSQL (three runs) | The lock in `release_in` removed: fails on PostgreSQL, three of three |
| Unproven list: the deadlock through an entity save | kernel `save_deadlock.rs` `z5_two_notes_naming_one_new_file_saved_at_once_both_succeed` (two notes naming one new file, held after their references) | — | Lock removed alone: passes (the retry recovers); lock and retry removed: fails on MySQL and MariaDB |

The SQLite runs of the deadlock tests pass with or without the fix (one writer). The release bug exists at `a445e14` and `9ba8a2c` (the same unlocked `UPDATE … WHERE id NOT IN (references)`); it does not lose files — collection checks the references again when it deletes — but leaves a named file marked temporary.

### AA6 — the `Namer`'s memo

Keyed by SHA-256 of the formats' version (`FormatsNow::version`, the digest of the format documents compiled) and the value; 256 readings and at most 65 536 names held in all, a minute each. The doc comment says what "rendered outside the lock" guarantees: unless more than that was read in between, or the database returns the value in another form. Test: kernel unit `file_uses::tests::the_memo_is_keyed_by_content_and_formats_version_and_bounded`. Mutation: the version left out of the key — fails. ROADMAP "Thirty-third review (rest)" (c) removed (fixed, tested).

### AA8 — undecided names

New marker `~undecided` (`corlith_media::UNDECIDED`, in `KEEPS_ONLY`, shown as "cited"): a name introduced by a save over `MAX_PINNING_CANDIDATES`, and every name the pre-collection pass first records (`keep_for_entity_in` no longer decides by the item's owner). The next save that names it and can be read in full decides it for its writer. Tests: kernel `aa8_a_name_an_oversized_save_introduced_is_decided_once_the_value_fits` (the owner's later embed is `~named` and the library refuses the deletion), `aa8_a_name_the_pass_recorded_is_decided_by_the_next_save`; `z4_a_value_naming_more_ids_than_a_backend_binds_saves_and_keeps_its_file` now expects `~undecided` (still kept only). Failed first: the mutation restoring the earlier rule (an undecided name kept for good, `~cited` over the cap) fails both on SQLite.

### AA9, AA10, AA11

| Finding | Change | Test | Mutations |
|---|---|---|---|
| AA9 | The delete dialog counts the places past the listed ones (`usage_more`) among those the user may not see. `Deleted::named_by` is read in the deleting transaction after the row lock (`delete_where`); `media.delete` and `media.purge` record it in `completed` (`attempted` keeps what named it when asked) | Vitest `counts the places past those listed among those the deleter may not see`; media `aa9_a_deletion_says_what_named_the_file_as_it_was_deleted`; kernel `z1_a_privileged_save…` reads `named_by.cited` from `completed` | — |
| AA10 | `mark_recorded_for_this_code(ctx, actor)` asks for a step-up (classified `Held` in the step-up coverage table) and refuses anyone but the operator and records `site.file_uses.mark` (`{previous, now}`, readable by auditors) in the gate's transaction that lowers the mark | cli `the_file_uses_record_is_checked_against_this_code` (extended: one audit record naming the previous mark) | — |
| AA11 | `sync_packages_for_request` says whether the stored catalogues are the running packages'; when not (a load still running after the wait), pages, the catalogue route and `within` are built from the core wording only (`built_for_request`), overrides are checked against it, and the overrides page lists no package's messages | kernel `aa11_a_removed_packages_wording_is_never_used_while_the_load_runs` | Requests always given the stored catalogues: fails |

### The unproven list

- **Z1 and Z2 on the earlier code** (`6f50de7`, exported with `git archive` to a scratch directory outside the worktree and removed afterwards; the tests of `07616eb` appended to its `file_uses.rs` with the helpers they use, the `thumb` rendition added to its site settings, and the Z2 test cut before its recovery part, which calls the new removal API). On SQLite, PostgreSQL, MySQL and MariaDB alike: kernel `z1_a_privileged_save_does_not_turn_someone_elses_citation_into_a_pin` failed (`["~named"]` after the moderator's save) and `z2_an_erasure_the_store_refuses_is_requested_until_the_bytes_are_gone` failed (`completed` said `"purged": true`, no `"erasure": "requested"`, while the bytes remained); `z1_a_save_by_someone_who_may_not_attach_does_not_demote_a_name_in_use` passed (the reverse case is a guard, not an exploit, on that code).
- **The deadlock test through an entity save:** kernel `save_deadlock.rs` (above).
- **The Z11 tripwire:** reads sources with white space removed and catches calls split over lines, function paths, imports and re-exports under another name, and type aliases (each checked on a sample inside the test); asserts both constructors are `#[cfg(any(test, feature = "testing"))]` and that `lib.rs` renames neither type. Checked by hand: the line `pub use corlith_entity::DbEntityStorage as Plain;` added to `corlith-media`'s `lib.rs` fails it (the earlier tripwire passed it).

### What ran

After the last change: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean; the complete suites of the crates this pass touched (`corlith-media`, `corlith-entity`, `corlith-kernel`, `corlith-cli`, `corlith-admin`) on each database:

| Database | Passed | Failed |
|---|---|---|
| SQLite | 1 467 | 0 |
| PostgreSQL | 1 467 | 0 |
| MySQL | 1 466 | 1: admin `search.rs` `searches_are_limited_per_client_and_account` (a per-minute throttle: 200 where 429 was expected); not touched by this pass, it passed three runs of three on MySQL immediately afterwards |
| MariaDB | 1 467 | 0 |

Vitest: 868 tests, branch coverage 91.91 % (`Show.tsx` 96.07 %). The media tests ran on the filesystem backend and the S3-compatible store (the compose `objectstore` service).

**Not run:** Playwright, the fuzz targets, the GitHub workflows, and the suites of crates this pass did not touch. No admin string changed, so the catalogues were not regenerated. The AA4 sweep is tested against the store, not through the job.

### Corrections (thirty-fifth review, 2026-12-22)

Added after the thirty-fifth review; the rows above are left as written.

- **AA1, AA2, AA7:** "nothing removes a held object while its lease runs" held only for holds taken before the removal job's claim: a hold overwrote any other hold, a removal's claim included, so a renderer could take an object the job was deleting (thirty-fifth review AB1 a), and two renderers of one rendition made each other fail (AB1 b). The AA7 residual was not limited to another instance. A late write whose writer then stopped was named by nothing (AB3). Fixes: the thirty-fifth review's status table.
- **AA5:** "every named file locked" was accurate but locked every id a long text names on every save, in two separately ordered phases (AB4); working-copy, redirect and pre-collection writes were not retried.
- **AA8:** deciding an undecided name for the next writer let a privileged save pin a name someone else introduced (AB5); it is now decided with the introducer's rights.
