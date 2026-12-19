# Thirty-second security review — 2026-12-20

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `c584419` with `git show`, `git log`, `git diff b6b0a32 c584419`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the thirty-first review, `git diff b6b0a32 c584419`:

- `e6be511` "Keep every file something names; bound HTTP reuse by what is left" (code and tests for X1–X8).
- `bc3b7d0` and `e412ffc`: the status table appended to the thirty-first review, the ROADMAP lines and the record of runs.
- `c584419`: the merge.

The status table, the ROADMAP lines, `ARCHITECTURE.md`, code comments and commit messages were treated as claims from an interested party, not as evidence. Line numbers are at `c584419`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, configuration, deployment or library behaviour that I did not observe.

---

## Summary

- **X3 is closed for the reported cases, and the rule is now one predicate.** `unused()` (`media/src/files.rs:260`) is applied by collection's selection, by its deleting statement (`Guard::Garbage`) and by deletion through the library (`Guard::Unreferenced`). The theme logo, rich text, Markdown, links, renditions, older revisions, working copies, menus, redirects, configuration (sets, imports, renames, removals) and key/value entries all record what they name. The deleting statement re-checks `unused()` and `status = 'temporary'`. `file_references.file_id` has a foreign key to `files`. So a concurrent write that records a use either blocks the delete or fails its own insert. It cannot leave a dangling use of a deleted file.
- **Files can still be lost, in narrower ways:**
  - stale snapshots in the backfill and in the re-record before each collection (Y2);
  - entity recording runs after the commit, on a best-effort hook (Y3);
  - instances on older code during a rolling upgrade (Y4);
  - URL shapes the reader does not parse (Y5).

  None of these is as broad as X3 was.
- **Keeping is now permanent in a way the site owner cannot undo (Y1, Medium).** A file that any revision ever named, or that any item's text names, cannot be deleted through the library by its owner or by an administrator. No override exists. Anyone who can write any item can pin anyone's file by writing its id or address. The account-card revision trimming deletes revisions, but the `~revision` rows outlive them. This needs an owner decision.
- **Naming a file grants no access.** Confirmed by reading every access reader of `file_references` (`may_view`, `page_media`, `previewable`, the field-attach check in the media hooks). The markers cannot collide with field keys.
- **X1, X2, X4 and X5 hold by reading.** Small residues are in Y7.
- **The two flaky tests.** Neither failure, as recorded, shows a page served in the wrong language. My reading is that both are invalidations landing between reads, a test artefact (see "The two flaky tests").

**Counts:** 0 High, 1 Medium (Y1), 4 Low (Y2–Y5), 4 Info (Y6–Y9).

---

## X3, traced

**Writers of each `Recorded` column.**

| Column | Writers found by `grep` | Recorded in the writing transaction? |
|---|---|---|
| `config.data` | `ConfigStore::set` / `delete` / rename / `import_from_dir_deferred` (watched). Also `config::write` / `remove` / `remove_moved` from `entity/src/subtype.rs:389`, `:433`, `:455` and `:568` (subtype definitions) | Yes for the store's own methods. **No for subtype documents** (recorded as open item (b)). They are caught only by the re-record before each collection. |
| `kv.value` | `KvNamespace::set` / `delete`, `KvStore::delete_namespace` (and `clear`, which calls it). The plugin host's store (`app.rs`: `plugin_kv.watch`). The governance uninstall path uses `kv.on(lock.db())`, which carries the watch. | Yes |
| `entities.fields` / `entity_revisions.fields` | `EntityService` saves (hooks), `strip_removed_fields` (`subtype.rs:936`, removes keys only), stage updates (`stages/config.rs:163`, no values) | **No.** `entity.saved` runs after the commit and `sync_entity` opens its own transaction (`files.rs:870`). See Y3. |
| `working_copies.data` | `editorial::working::save` (in its transaction). Deletions are released only by `forget_orphans`. | Yes |
| `path_redirects.target` | `paths::save_redirect` / `delete_redirect` (in their transaction). `insert_redirect` for automatic redirects, whose target is an item, not a file. `record_hits` changes counters only. | Yes |

**Ordering of concurrent entity saves.** Suppose two saves commit and their `entity.saved` hooks run in the opposite order. The later hook's stale payload makes the newer file "leave", and `sync_entity` turns it into a `~revision` row, so it is kept. The revision rule makes reordering safe. This is a good property.

**Selection, then deletion.** On PostgreSQL the delete takes the row lock. A concurrent `add_in` updates `files.status` to `permanent` and inserts a reference under the foreign key. Whichever runs second either waits and re-checks `status = 'temporary'`, which now fails, or fails its foreign key. On SQLite there is a single writer. I found no interleaving that deletes a file a committed write recorded.

**The reader (`media/src/named.rs`, `text/src/extract.rs`).** It recognises:

- a string that is a UUID in any form `Uuid::parse_str` accepts;
- `/files/<id>` and `/files/renditions/<r>/<id>`, absolute with any scheme and host, protocol-relative, with a query or fragment, trimmed;
- `href`, `src`, `poster`, `cite`, `action`, `data` and `srcset` candidates in markup;
- formatted text as its format renders it, so Markdown reference links and autolinks are read through the renderer.

The format table is compiled at start (`text.rs:508`, called from `app.rs:1232`), so a fresh process (the CLI, a worker) knows the formats. CSS `url()` does not matter: `style` and `<style>` are outside the sanitiser's universe (`text/src/policy.rs:137`, `:787`). For the shapes it misses, see Y5.

**Places that are not columns.**

- Theme package assets and settings defaults name package paths, not library files.
- Rendition derivatives are rows of `file_derivatives`, removed with their file by cascade. A kept original keeps them.
- Job payloads (`media.derive`, by file id) end harmlessly if the file is gone.
- Scheduled changes store no values.
- Translations are entity rows.
- No mail-attachment queue exists, by `grep`.
- An upload attached through the web API after the grace period is lost, as before. That is by design and pre-existing.
- A plugin page's own markup is not read: recorded as open item (c).

**Backfill.**

- `MediaService::collect_garbage` refuses until the `media:file_uses_recorded` mark is at least `USES_VERSION` (`kernel/src/media.rs:619`–`:639`).
- `record_existing` sets the mark last, after every batch succeeded, so a failed backfill leaves it unset.
- Entities use `keep_for_entity`, which only adds. Key/value entries, working copies, redirects and configuration use `record_held`, which **replaces** (Y2).
- Plugins cannot write the mark: their namespaces are `plugin_<id>` (`kernel/src/host.rs:26`).

**Why configuration is recorded again before each collection.** Not every configuration writer passes the store: subtype definitions are written with `config::write` inside the subtype store's transaction. The re-record is therefore not only defence in depth. It covers a real writer that does not record. Subtype documents name no file today (`FileFieldSettings` has no default image), so nothing is lost now. But the fail-safe replaces rows (Y2).

---

## Findings

### Y1 (Medium; confirmed by reading; needs an owner decision). Kept files cannot be deleted by their owner or an administrator, any writer can pin anyone's file, and trimmed card revisions keep their files forever

- **What the code does.**
  - `MediaService::delete` (`kernel/src/media.rs:929`) deletes only through `delete_unreferenced` (`media/src/files.rs:689`), which applies `unused()`.
  - `FileStore::delete` (`Guard::None`, `files.rs:678`) has no caller outside the crate (by `grep`). No CLI command, administrator path or step-up override deletes a file that a row names.
  - The admin page sets `can_delete: references.is_empty()` (`admin/src/media.rs`, `show`).
- **Pinning by others.**
  - `validate` claims every file the payload's values name, without the writer check (`media/src/hooks.rs:218`, documented as intended).
  - `saved` then records `~named` rows, and `add_in` makes the files permanent.
  - Public file ids are in every page that shows them. Any account that may write any item (its own account card, for example) can paste `/files/<id>` of someone else's file into its text, then remove the text. The file is kept by a `~revision` row for as long as the writer's item exists.
  - The file's owner cannot delete it, and the usage list does not name the item to them: they cannot view it, so `entity` is `None`.
  - An administrator can find the item and must delete the **whole item with its history** to release the file. No revision can be removed on its own.
- **Card trimming.**
  - `cards::prune_revisions` (`kernel/src/cards.rs:1510`) keeps 5 revisions.
  - `~revision` rows are removed only by `forget_entity` (`files.rs:870`, `sync_entity` doc). An avatar replaced six saves ago is kept, and refused deletion, until the account is deleted, although no revision names it any more.
  - The ROADMAP open item (a) says "no revision is ever pruned". That is false.
- **Consequence.**
  - A person who asks for their photo to be removed cannot have it removed through the product while any item, or any revision of an item, has ever named it.
  - This is a privacy and erasure problem, not only an operational one. It was introduced by this pass as a behaviour change ("a file removed from an item stays in use while the item exists").
  - It is recorded as open item (a), not as an owner decision, and AGENTS rule 11 forbids reclassifying the consequence without the owner.
  - Storage growth is bounded by per-user quotas, because pinning creates no bytes.
- **Fix at the invariant.**
  1. Give `media.administer`, behind step-up, an audited purge through the gate. It deletes the file whatever names it, and leaves the names dangling or rewrites them. This is the owner's call.
  2. Tie `~revision` rows to revisions, not to the item: record the revision id, or recompute when revisions are deleted, so trimming releases what only trimmed revisions named.
  3. Decide whether a `~named` row written by a writer who could not attach the file should keep it beyond its owner's wish to delete it.
  4. Move (a) to "Owner decisions" with the erasure consequence stated.

### Y2 (Low; confirmed by reading; reach depends on timing and `media.gc_grace_secs`). The backfill and the re-record before collection replace rows from stale snapshots, which can release a file a concurrent write just recorded

- **Code.**
  - `record_configuration` (`kernel/src/file_uses.rs:290`) reads every document with `config.list("")`, then calls `record_held` once per document, each in its own transaction (`:296`).
  - `record_existing` does the same for key/value entries (`:241`), working copies (`:261`) and redirects (`:276`).
  - `record_held` calls `record_in` (`media/src/files.rs:317`). It **deletes every row of the holder and inserts what the snapshot names**, then releases the difference.
- **Interleaving.**
  1. Collection lists configuration while the logo is F1.
  2. An administrator sets the logo to F2. `ConfigStore::set` records F2 in its transaction and commits.
  3. Collection's `record_held("config:theme.settings.x", [F1])` runs. F2's row is deleted and F2 becomes temporary, with `updated_at = now`.
  4. For configuration, the next hourly run re-reads and restores F2, so it is lost only if `gc_grace_secs` is shorter than the time to the next run. The setting has no lower bound (`media/src/settings.rs:45`), and at 0 the same run can collect it.
  5. For key/value entries, working copies and redirects, the backfill runs **once** and nothing re-records them. An entry written during the backfill keeps the stale rows until it is written again, and the file is collected after the grace period.
- **Fix at the invariant.** A reader that is not the writer must never remove what a writer recorded.
  - Make the backfill and the re-record add-only (as `keep_for_entity` already is), leaving removal to the writers and to `forget_orphans`.
  - Or read the value with `FOR UPDATE` inside the recording transaction.

### Y3 (Low; confirmed by reading; pre-existing for field references, now extended to every name). Entity uses are recorded after the commit, by a hook whose failure is only logged

- `EntityService` fires `entity.saved` after the save commits (`entity/src/service.rs:1621`–`:1622`). `hooks::notify` returns nothing, so a failing handler is logged and the save stands.
- `sync_entity` opens its own transaction (`media/src/files.rs:870`).
- If the handler fails (a database error, the process stopping between commit and hook), the files that save newly named are only *claimed*: their `updated_at` was moved in `validate`. They are collected after the grace period although the item shows them.
- What the save stopped naming keeps its old rows, so that part fails safe.
- **Record.** The status table and `file_uses.rs`'s module documentation say every place records "at write time, in the writing transaction where it has one". Entities have one and do not use it. Subtype documents do not either (open item (b)).
- **Fix.** Record inside the entity's write transaction: the save already holds `tx`, and the hook could receive it. Or add an outbox row in the save's transaction that a job drains. At least, correct the record.

### Y4 (Low; suspected, deployment-dependent). Mixed versions during a rolling upgrade

- The recorded mark is site-wide. Once a new instance sets it, an instance still on older code keeps writing item text, key/value entries, working copies and redirects without recording what they name.
- Only configuration is read again before collection. The others are never recorded, and their newly uploaded files are collected after the grace period.
- An old instance's own collection job neither checks the mark nor knows the new uses. During the rollout it deletes files named only by configuration or text, as before this pass.
- **Fix.**
  - Document "stop every older instance, then run `corlith db record-file-uses`", or make the collection job refuse while instances of an older version have been seen recently (the cache's instance bookkeeping may already know them).
  - Re-run `record_existing` once more after the rollout: raise `USES_VERSION` at the next release.

### Y5 (Low; confirmed by reading for the shapes; real-world frequency suspected). The reader recognises one URL shape; any other shape that reaches the file is collected

`file_in_url` (`media/src/named.rs:37`) requires the path to start with `/files/`. These shapes reach the file but are not recognised:

- **Relative paths.** `../files/<id>` and `../../files/<id>` resolve to `/files/<id>` in a browser from an item at `/content/<x>`. The text policy keeps relative URLs when the format allows relative links (thirty-first review X3, `text/src/policy.rs`).
- **Percent-encoded ids.** `/files/%30190…` is not recognised, but axum decodes the path parameter, so the router serves it.
- **Tab or newline inside the URL.** The WHATWG URL parser strips these, so the browser loads the file. This applies only in raw-HTML formats that keep such attributes.
- **A deployment under a base path** (`https://host/site/files/<id>`), if `base_url` may carry a path. I did not check this; it is suspected.

**Fix at the invariant.** For *keeping*, over-matching is safe and under-matching is data loss. Treat any substring of any string that parses as a UUID (all four textual forms, after percent-decoding) as a candidate, and keep those that exist. Keep the URL parser only for showing. Add negative tests for the shapes above.

### Y6 (Info; confirmed by reading). Rows are replaced by `entity_id` alone

- `record_in`, `sync_entity`'s `before` and `keep_for_entity`'s `recorded` select and delete `WHERE entity_id = ?` without `entity_type` (`files.rs:317`–`:340`).
- Holder ids are:
  - row ids (`working_copy:<v7>`, `redirect:<v7>`);
  - SHA-256 of the name (configuration, key/value entries).
- `holder_id` returns `Uuid::parse_str` of the part after the first `:` when it parses (`files.rs:300`), and that function also accepts `urn:uuid:<id>`. A key/value namespace named `urn` with key `uuid:<item id>` would map onto an item's id. Its next write would delete that item's field rows: `shows` rows (access) are lost and the files are released.
- Today this is unreachable: plugin namespaces are `plugin_<id>`, kernel namespaces are fixed, and configuration names are dot-separated identifiers.
- **Fix.** Scope every select and delete by `(entity_type, entity_id)`, and use the `<kind>:<uuid>` shortcut only for kinds known to carry a row id.

### Y7 (Info; confirmed by reading). Residues of X1, X2, X4 and X5

- **X1.**
  - `with_max_age` takes the minimum (`cache/src/metadata.rs:350`), so `left_of` and `capped` only shorten.
  - Seconds are floored, so reuse is never longer than what is left.
  - A hit with under a second left emits `no-store` (`http_policy`).
  - No `s-maxage` or `Age` header is emitted, so the arithmetic is the response's own.
  - Correct.
- **X2.**
  - The fast path compares without the lock.
  - During a package change, every request that finds the identities changed waits on one `tokio::sync::Mutex` while `plugins.catalogues()` runs, with no timeout. A slow or hung load stalls all page renders on that instance.
  - A tokio mutex has no poisoning. A cancelled holder releases it and the next sync compares again.
  - `set_packages` does not take the lock. A concurrent call stores `identities: None`, which only causes one more load.
  - Bound the wait, or serve the previous catalogues while one task loads.
- **X4.**
  - `admit_detail` keys the bucket by `format!("{:?}", actor.kind)` (`governance/mod.rs:893`), which includes the user id (`ActorKind::User(id)`), so the budget really is per actor.
  - Errors not mapped to `Conflict` can still carry personal data from database messages, for example a constraint's key value. The redaction targets secrets, not personal data, and the row is append-only.
  - `"origin":"plugin"` is set only for `Error::Plugin`. A package's text wrapped in another variant is labelled `server`.
  - The admin pages render audit summaries as text. `dangerouslySetInnerHTML` appears only in `FormattedText.tsx`.
- **X5.**
  - The monotonic deadline is computed from `expires_at - now` at insert (`memory.rs`, `deadline`), so a wall clock stepped back after insert no longer lengthens a memory entry. Correct.
  - The database tier still follows the wall clock (recorded).
  - The tripwire `listing_work_never_leaves_its_task` searches for the text `spawn` in two places only: `kernel/src/listings.rs` and `corlith-listing/src`. A `spawn` around listing work in `pages.rs` or `display.rs` passes.

### Y8 (Info; confirmed by reading). Tripwire blind spots

`stored_columns` (`kernel/src/file_uses.rs:555`):

- It considers only `Type::Text` and `Type::Json` (`:561`). A `Type::Uuid` column holding a file id (a future `logo_id`, for example) is invisible. Today no such column exists (by `grep` of `Column::new(…, Type::Uuid)`).
- Raw DDL is detected by the substrings `CREATE TABLE` and `ADD COLUMN` (`:582`). It misses `ALTER TABLE t ADD c TEXT` (`COLUMN` is optional on PostgreSQL, MySQL and SQLite), `CREATE` followed by a newline and `TABLE`, and a type change of an existing column.
- A JSON column classified `NotAUse` (`jobs.payload`, `api_idempotency.response`, `plugin_state.state`) can gain a file-bearing key without notice.
- Only migrations of modules registered in the test `Site` are read.

### Y9 (Info; confirmed by reading). The usage list shows holder kinds

- `admin/src/media.rs` `show` pushes every row with its raw `entity_type` and `field_name`.
- For `~kept` rows it shows `~working_copy`, `~kv`, `~config` or `~redirect` to the file's manager, which includes the file's owner with `media.upload`. That tells an owner that *someone's* private autosave or a plugin's entry names their file. It names no holder.
- `~named` rows of an item the viewer may see are listed even when the naming field is hidden from them by field access. The same is true of field rows (pre-existing).
- Low sensitivity; recorded as open item (f).

---

## Naming and access

Every reader of `file_references` that decides access:

- **`MediaService::may_view`** (`kernel/src/media.rs:692`–`:731`) filters `shows()` before anything else. A marker can never be in `visible_fields`: field names are `Identifier`s, and `Identifier::new` requires `[a-z][a-z0-9_]*` (`core/src/identifier.rs:21`). So the filter is a second guard, as the author says. Removing it would change nothing observable, which is why no test discriminates it.
- **`page_media`** (`:868`) and **`previewable`** take files from `field_files` (field values only), never from markers.
- **The field-attach check** (`media/src/hooks.rs`, `already`) compares `(field, id)` pairs, so a marker never makes a later attachment look "already held".
- **Rendition and file serving** go through `may_view`.
- **`holder_type`** is `~` plus the kind, and no entity type can start with `~` (an `Identifier`).

So writing a private file's id or address in one's own content grants no access to it, no signed URL, and no existence oracle. Recording ignores ids that do not exist, without an error. **Not confirmed:** the web API's file endpoints beyond `serve` and `may_view`, which I did not read in full.

---

## The two flaky tests

**`the_page_cache_never_serves_one_language_for_another`** (`admin/tests/translations.rs:128`).

- The test asserts the titles of the English and French pages twice (`:134`–`:137`), and only then asserts `ctx.pages.stats().hits >= 2` (`:138`).
- The recorded failure is "page-cache hits fewer than counted", the second assertion. In the failing runs, every title assertion before it had passed, so no page was served in the wrong language.
- The failure means that one page of the second round was rendered again instead of hit. That direction is fail-safe.
- Most likely cause, suspected: an invalidation landing between the rounds. Candidates:
  - a background job from `site()`'s writes (search indexing, path follow-ups) committing late;
  - on SQLite, a busy write failing an invalidation, so `retry_pending` makes reads miss until the retry.
- Either way, this is a **test artefact, not a correctness or disclosure defect**. The author's run on the base commit supports this.
- **Fix the test:** settle (drain jobs, wait one sync) before the second round, and assert hits per key.

**`the_search_page_follows_its_inputs_at_the_default_interval`** ("an unrelated change left the surface uncached", `admin/tests/cache_surfaces.rs:419`–`:423`).

- `Expect::Kept` requires a pure hit after an unrelated change.
- At the default interval, a search-index job triggered by the unrelated write can commit and invalidate the search tag after the change's settle and before the read. The search surface is the one surface whose inputs are updated asynchronously by a job.
- That is either correct over-invalidation (fresher, not staler) or a harness that does not wait for the index job. In both cases it is fail-safe.
- It was not run on the base commit. I cannot exclude that the new hourly `file_uses::collect` running in-process contributes: `collect_garbage` calls `pages::authority_changed` (a full invalidation) whenever it removes a file, and the harness advances clocks.
- **Fix the test:** wait for queued jobs before reading. Separately, run it on `b6b0a32` to settle whether it is new.

---

## Tests that do not prove their claim

| Test | Assessment |
|---|---|
| admin `a_themes_logo_is_kept_by_garbage_collection` | Runs `file_uses::collect`, which re-reads configuration first. **It passes without `ConfigStore::watch`.** It proves the logo is kept, not that the write records it. (`files_configuration_and_key_value_entries_name_are_kept` and `a_file_an_imported_document_names_is_kept` use `collect_recorded_only` and do discriminate the watch.) |
| `existing_uses_are_recorded_before_anything_is_collected` | Covers an item's rich text and one configuration document. Not covered: revisions, key/value entries, working copies, redirects, Markdown, a backfill concurrent with writes (Y2), or a partial or failed backfill leaving the mark unset. |
| `an_image_in_markdown_is_kept` | Discriminates the rendering path. It does not cover reference-style links or autolinks, though both go through the same renderer. |
| URL shapes (`named::tests`) | Positive and negative cases only for the `/files/` shape. Nothing for the shapes in Y5. |
| `a_single_flight_follower_inherits_the_leaders_lifetime` | The thirtieth review found the follower already inherited `expires_at`, so this test would pass on `b6b0a32` as well. It is a regression guard, not an exploit test. Its timing rests on a 50 ms sleep. |
| `x2_syncs_racing_a_removal_never_keep_the_removed_wording` | Discriminates the single-value store, not the lock (as recorded). |
| `listing_work_never_leaves_its_task` | Textual and limited to two locations (Y7). |
| Access: naming grants nothing | No test writes a private file's address into another user's item and checks `serve` with a third principal. The guarantee holds structurally (see "Naming and access"), but it is untested. |
| Pinning, erasure, card trimming (Y1) | No test. |
| The removed harness input "the logo's file deleted" | Removed because no path can now delete a logo's file. The page-follows-a-collection property (W8) is now covered only by the synthetic `collected_files_invalidate_what_names_them`. This is in tension with AGENTS rule 4, though it is justified by the behaviour change. Say so in the status table. |

---

## Record accuracy

- **"Every place records what it names at write time, in the writing transaction where it has one."** Overstated. Entities record after the commit, best-effort (Y3). Subtype documents do not record at all (open item (b)), which is why the re-record before collection exists.
- **Open item (a), "no revision is ever pruned".** False: account-card revisions are trimmed to five (`cards.rs:1510`), and the `~revision` rows outlive them (Y1).
- **"Before each collection configuration is read and recorded again … when in doubt a file is kept."** The re-record *replaces* rows, so it can also release (Y2).
- **Access ("only a row of a field showing the file may let a viewer … see a private file").** Accurate.
- **Tripwire ("refuses raw steps that create a table or add a column").** The refusal is by substring (Y8).
- **The flaky tests (open item (g)).** Accurately recorded as unexplained. The first is not a language-correctness failure as recorded (see above).
- **Rules.**
  - No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` added.
  - Every added `expect` is in test code.
  - The one match for a prohibited term, `tree.node(id)`, is the HTML parser's DOM API.
  - The test hooks (`pause_syncs_at`, `SyncPoint`) are `#[cfg(any(test, feature = "testing"))]`.
  - The commits carry DCO sign-offs and no AI attribution.
- **Migrations.**
  - None added. `file_references` is unchanged, and `entity_type` (`Text { max: 64 }`) fits `~` plus 62 characters.
  - **Upgrade from `a445e14`:** collection is held until the backfill (subject to Y2 and Y4).
  - **Downgrade:** older code reads the marker rows harmlessly. Its `may_view` finds no visible field named `~…` and no entity at a holder id. Its `sync_references` deletes `~revision` rows on the next save, which only releases.

---

## What could not be determined by reading

- Whether any test ran and passed, and whether the stated mutations were run.
- Whether `base_url` may carry a path (Y5) and whether any editor emits relative `../files/` URLs.
- The real cause of the two flaky tests: timing, and the job runner's behaviour in the harness.
- Whether instance bookkeeping exists that could detect older instances (Y4).
- The web API's file endpoints beyond `serve` and `may_view`.

---

## Verdict

**Go, with conditions, for adding this tree to the public `main` branch.** Nothing was executed for this review.

X3 is fixed at the right invariant: one predicate, enforced by the deleting statement, with every known stored place recorded and a tripwire over columns. Naming grants no access. I found no High finding and no disclosure. The remaining loss paths (Y2–Y5) are narrow. Y1 is a consequence of the fix that the project owner must decide on, because it makes some files impossible to erase.

Conditions:

1. **Y1:** move open item (a) to "Owner decisions", stating that neither the owner nor an administrator can delete a file any item or revision ever named, and that card trimming does not release. Before a public release, either build an administrator purge through the gate or tie `~revision` to revisions.
2. **Y2:** make the backfill and the re-record add-only. This is a small change.
3. **Record Y3, Y4 and Y5** as open items, and correct the "in the writing transaction" and "no revision is ever pruned" statements.
4. **Fix the two flaky tests' waits** (settle before counting), or keep them recorded under (g), with the note that the language test's failure is a hit-count shortfall, not a wrong-language page.

---

## Status (fix pass; written, awaiting independent verification)

Fixes for Y1–Y9 and the tests above, on `foundation` at `794a4eb`. Every row is the fix author's record, not a verification. "Failed first" runs were made on `794a4eb`'s sources (`git checkout 794a4eb -- crates/corlith-media crates/corlith-entity crates/corlith-kernel/src`) with the new tests copied in, then the fix restored. Mutations were applied to the fixed code one at a time and reverted. All on SQLite unless stated; the complete suites' runs on the four databases are at the end. None of Y1–Y9 exists at the public commit `a445e14`: names, revisions and other holders were not recorded there (only file fields were), so nothing pinned a file, no pass replaced rows, and the catalogue lock and holder ids did not exist. What `a445e14` does during an upgrade is under Y4.

### Y1 — what keeps a file no longer pins it; an administrator can erase one

**How a kept file is released now.**

- **A revision holds what it names.** Every entity write records, for the revision it wrote, a row per file that revision names (`entity_type` `~revision`, `entity_id` the revision's id, `field_name` `~revision`; `FileStore::record_entity_in`). The item's own rows (fields, names) are replaced at each save; a revision's rows are never replaced. They go with the revision: in the item's delete transaction (`BeforeCommit::deleting`, `FileStore::forget_entities_in`), and for revisions removed another way — an account card's trimmed ones — by `forget_orphans("revision", …)` before the next collection, a statement that checks the revision is gone. A portrait replaced six saves ago is then named by nothing and collected after the grace period.
- **A name its writer could not attach keeps only.** A file an item's values name is `~named` (in use) when the writer may attach it under the existing writer rule (`hooks::may_newly_reference`: the site, an administrator of files, or its owner with `media.upload`) or the item named it so already; otherwise `~cited`, which keeps it from collection and never refuses its deletion. A plugin's or a nested write (no author) adds `~cited` only. *Corrected by the thirty-third review (Z1): overstated — the marker was decided again at every save, for whoever saved last, so a cited name became a pin for good once someone who may attach the file saved the item (a moderator's publish, an administrator's typo fix). Since that pass a name keeps the marker it had whoever saves; only a name a save introduces is decided, for that save's writer.*
- **Deletion through the library is refused only by a live use**: any row but `KEEPS_ONLY` (`~revision`, `~cited`, `~draft` — a working copy's files are kept only now, since anyone who edits can autosave a copy naming any id). So a file's owner gets the ordinary delete back as soon as nothing live names it: history, an unsaved copy or someone else's text never pins it (*corrected by the thirty-third review, Z1: true only until someone who may attach the file saved the item; fixed there*). A revision restored after that is restored without the file.

**The purge.** `MediaService::purge` and `POST /admin/media/<id>/purge`:

- *Permission:* `media.purge`, restricted like `media.upload` and `media.administer`, and in `TRUSTED_ROLES_ONLY` (never granted to `anonymous` or `authenticated`); not implied by `media.administer` — `y1_administering_files_does_not_imply_erasing_them`.
- *Confirmation:* `governance::require_step_up` is its first statement (listed `Held` in the step-up coverage table, which proves it on the syntax tree); the admin route answers the `step_up` error the admin layout's step-up dialog handles. A token has no stepped-up session, and the web API has no file deletion, so no erasure either (recorded).
- *Audit:* `media.purge` in the action table (readers: `FILE_READERS`), `attempted` then `completed` with `{"purged": true}`, the intent naming the file and what named it by kind (`named_by`: fields, named, cited, revisions, working copies, holders).
- *Shown first:* the library page lists every place (`MediaService::usage`, Y9) and the confirmation says how many will show nothing in its place.
- *Readers afterwards:* the file's row goes, with every `file_references` and `file_derivatives` row (foreign keys), then its bytes and renditions (*corrected by the thirty-third review, Z2: overstated — the bytes and renditions were deleted best-effort after the commit, a failure only logged, while the audit said `{"purged": true}`; since that pass they are recorded for removal in the row's transaction and removed until storage confirms each gone, and the audit says "requested" until then. Z3: copies in caches outlived it for up to a day*); `/files/<id>` and its renditions answer "not found"; `page_media` lists only files that exist; every cached page is computed again through `pages::authority_changed`; an item still naming the file is saved again as it is, and a revision naming it is restored without it (the `validate` hook lets a missing file through where the item held it in that field, or while restoring — `corlith_entity::restoring`, which the kernel's staged-item restore uses too).

| Test (kernel `tests/file_uses.rs` unless stated) | What it shows | Failed first | Mutations (SQLite; each failed it) |
|---|---|---|---|
| `y1_naming_someone_elses_file_does_not_pin_it` | An account without the right to attach names someone else's private file, keeps one name and removes another; the owner and an administrator delete both | Yes: `Conflict("The file is in use by content …")` | M1 deletion refused by any row (`unused` for the live-use guard); M2 every name in use |
| `y1_a_name_someone_may_attach_keeps_the_file_until_the_text_drops_it` | The owner's own name refuses deletion while live, and stops once only a revision names it | Yes: the second deletion refused | M1 |
| `y1_a_portrait_no_kept_card_revision_names_is_collected` | Six card saves; no kept revision names the first portrait; two collections later it is gone, the current one kept | Yes: "the file was kept" | M3 revision rows held by the item instead of each revision |
| `y1_an_administrator_erases_a_file_whatever_names_it` | Field, text, two revisions and a document name the file; refused without the step-up and without the permission; erased with both; not served, no rendition; audited with `named_by`; the item loads and lists no file; saved again as it is; the revision that named it restored | New feature (no earlier path) | M4 step-up removed; M5 the missing-file allowance removed. *Corrected by the thirty-third review ("Tests"): the revert went through the `held` allowance, so `restoring` was not discriminated; no rendition existed and the stored bytes were not checked. The test was rewritten in that pass.* |
| `y1_administering_files_does_not_imply_erasing_them` | `media.administer` alone is refused; `media.purge` is trusted-roles-only | New | — |
| admin `media.rs` `y1_a_file_in_use_is_erased_from_the_library_after_a_step_up` | An uploader is refused (403); an administrator without a step-up gets the `step_up` error and nothing is erased; after the password the file is erased, the flash says so, `/files/<id>` is 404 | New | — |
| admin `cache_surfaces.rs` input "the logo's file erased" (surface "the theme pages show") | The page stops naming the logo once its file is erased, on the other instance, at both sync intervals (restores the input the thirty-first pass removed) | — | M14 the purge's own `authority_changed` removed: **still passes** — the purge's audit record goes through the gate, which moves the change counter, so the explicit call is a second path no test discriminates |

Open item (a) of the thirty-first review is corrected and the policy question — whether revisions should keep files at all, and retention defaults — is under "Owner decisions" in the ROADMAP.

### Y2–Y9

| Finding | What changed | Test | Failed first / mutations |
|---|---|---|---|
| Y2 | `record_existing` and the reading before each collection **add only** (`FileStore::keep_held_in`, `keep_for_entity_in`), reading each batch with the rows share-locked inside the recording transaction, so they see what was last committed, never an earlier snapshot. Configuration, key/value entries, working copies and redirects are all read again this way before each collection. `media.gc_grace_secs` must be at least 3 600 (`MIN_GC_GRACE_SECS`; a shorter value stops the start). The old marker conversions (per-item `~revision` rows to per-revision ones, working copies' `~kept` to `~draft`) run inside the same locked transactions; `USES_VERSION` is 2, so a site recorded by the earlier record is recorded again before anything is collected | `y2_a_use_recorded_during_a_pass_survives_it` (a test pause point, `EntityUses::pause_passes_at`, holds the pass after it decided what to read; the logo document changes meanwhile); kernel `media.rs` `media_settings_are_checked_before_anything_starts` (0 and 3 599 refused, 3 600 accepted) | Failed against the pre-fix logic (a snapshot, then a replacing record per document) reinstated behind the same pause point: "the use the write recorded during the pass is gone". The pause point is new, so the literal base could not be run. *Corrected by the thirty-third review ("Tests"): the pause point is before the batch is read, so the test discriminated "no earlier snapshot" only — a replacing record in place of adding, and the share lock, would also pass. Extended in that pass to fail for a replacing record.* |
| Y3 | The media module's recorder is a `BeforeCommit` of every entity storage the kernel builds (items and cards; `file_uses::EntityUses`, bound once media is built — a write before that fails): it records the row's fields and names, its pending version's, and the revision it wrote, in the write's own transaction. `BeforeCommit` gained `deleting` (before a delete, with the revisions) and `Written::pending`; several pieces of work may be attached. The `entity.saved`, `entity.pending_saved` and `entity.deleted` media handlers are gone. The records saying "in the writing transaction" are now true for entities; subtype documents still are not recorded (open item (b)) | `y3_a_save_that_cannot_record_what_it_names_is_not_made` (an injected failure, `EntityUses::fail_next`: the save fails, nothing is stored; a save that records has the row right after it); entity `work_before_the_commit_sees_pending_versions_and_deletes` | Mutation: the recorder's failure only logged — the test fails ("the save stands"). No base run: the injection point is new |
| Y4 | Collection runs only when the site's record is exactly this code's version: refused before it is recorded, and refused by older code once newer code recorded it; `record_existing` never lowers the mark. `corlith db check-file-uses` reports it and the upgrade order; the self-hosting guide says to stop every older server and worker first. **What `a445e14` does, which cannot be changed:** its collection job checks no mark and deletes temporary files with no `file_references` row; its saves delete every row of the item (`WHERE entity_id = ?`) and record field rows only. So during a rollout an `a445e14` server releases what an item's text names (a file named by a revision of the new code stays kept: its rows are the revision's, not the item's), records nothing a new save of its own names, and its collection deletes such files after the grace period | `y4_older_code_collects_nothing_on_a_site_newer_code_recorded`; cli `the_file_uses_record_is_checked_against_this_code` | New behaviour; no base run |
| Y5 | The keeping reader is the reviewer's invariant: any string holding a file's id in any spelling — hyphenated anywhere or a run of exactly 32 hex digits, any case, braced or `urn:uuid:`, after percent-decoding, with tabs and line breaks removed — plus every URL the markup reader finds, read the same way. `file_in_url` stays for telling which file an address shows | unit `named::tests::a_file_is_named_in_any_shape_that_reaches_it` (relative, twice relative, percent-encoded, fully encoded, whitespace inside, another host, a base path, another path, `srcset`, CSS `url()`, a Markdown reference link, 32 hex digits, upper case, braced, urn, bare; negatives: 31 and 33 hex digits, a broken group, a digest, words, a malformed escape), `urls_the_markup_reader_finds_are_read_in_any_spelling_too`; kernel `y5_a_file_any_address_reaches_is_kept` (rich text, Markdown and a key/value entry, through collection) | M6 the reading before the fix (the whole string, or a `/files/` URL): all three fail |
| Y6 | Every select and delete of a holder's rows is by kind and id together (`of_holder`); only `working_copy` and `redirect` holders use the id in their name (`ROW_KINDS`) | `y6_a_holder_never_replaces_another_kinds_rows` (namespace `urn`, key `uuid:<item id>`) | M7 any kind's id, rows by id alone: the item's field row is gone |
| Y7 | Catalogue syncs never wait for another: while one loads, others go on with what is stored (`try_lock`); one load is bounded by `LOAD_TIMEOUT` (30 s), after which what was stored stays. Failure details hide the personal data database errors quote (a PostgreSQL `Key (…)=(value)`, a MySQL/MariaDB `Duplicate entry '…'`, e-mail addresses); `origin` is `plugin` for a plugin error and `unverified` for every other kind (each can carry a package's words; recorded as open item (b)). The listing spawn tripwire reads every source file of the kernel, listing, display, cache, paths, theme, text and entity crates against a table of known spawns with their reasons (its textual limit recorded) | `thirty_second_review.rs` `y7_one_slow_catalogue_load_stalls_no_other_request`, `y7_a_failure_detail_keeps_no_personal_data`; kernel `governance` unit test (origin `unverified`); `thirty_first_review.rs` `listing_work_never_leaves_its_task` | M8 the sync waits on the lock: fails (timeout); M9 no personal-data hiding: fails; M10 a spawn added in the display crate: the tripwire fails |
| Y8 | The tripwire reads text, JSON **and UUID** columns (64 UUID columns classified: 59 row ids, 5 of the media tables' own records); raw steps are read by their words: `CREATE [… ] TABLE` within three words, `ALTER TABLE … ADD` other than an index or constraint (with or without `COLUMN`), and `ALTER`/`MODIFY`/`CHANGE`/`RENAME`/`DROP` in an `ALTER TABLE`; such a step must be acknowledged in `RAW_STEPS`, which must not list a stale one | `y8_raw_steps_that_change_columns_are_seen_in_any_spelling`; `every_stored_column_says_whether_it_can_name_a_file` | M11 the substring reading: fails. **Found while widening it:** SQLite's search index is a `CREATE VIRTUAL TABLE` raw step the substring check never saw (derived, no file use; now acknowledged). Not at `a445e14` (no tripwire there) |
| Y9 | The library's usage list comes from `MediaService::usage`: each place by kind in words, a field by its label, `live` saying whether it refuses deletion, and a place only as its reader may see it (an item when they may view it, a field when they may see it, a name in values when a value they may see holds it, a revision or pending version with `may_view_unpublished`, a working copy to whom may view its item or wrote it, a document's or redirect's name to `media.administer`); anything else `hidden`. React (`Admin/Media/Show`) and the Fluent catalogues (English, French) follow | admin `y9_the_usage_list_names_no_holder_its_reader_may_not_see`, `files_are_deleted_only_when_unused` (the label); Vitest `media.test.tsx` (every kind, the erase dialog's three counts) | M12 a working copy shown to whoever reads: the admin test fails |

### Tests that did not prove their claim

| Test | Now |
|---|---|
| admin `a_themes_logo_is_kept_by_garbage_collection` | Asserts the `~config` row right after the settings save, before any collection, so it fails without the write-time record (M13: `ConfigStore::watch` not attached — fails) |
| `existing_uses_are_recorded_before_anything_is_collected` | Kept; new `the_backfill_records_every_place_and_marks_only_when_complete`: every place written through its real path (text, Markdown, an older revision, a document, a key/value entry, a working copy, a redirect), all records removed and files made temporary, a backfill held part way and abandoned leaves no mark and nothing is collected, a complete one keeps every file |
| `an_image_in_markdown_is_kept` | Reference links: `y5_a_file_any_address_reaches_is_kept` and the unit shapes |
| URL shapes | `named::tests` (above) |
| `a_single_flight_follower_inherits_the_leaders_lifetime` | Relabelled in its documentation as a regression guard that passes on the earlier code too, with what its 50 ms wait decides (the path covered, never the verdict) |
| Access: naming grants nothing | `naming_a_private_file_grants_no_access_to_it`: the naming account and a visitor are not served it, the page lists no file (no signed rendition), the preview list leaves it out, the web API answers 404, and attaching it to a field is refused |
| Pinning, erasure, card trimming | The Y1 tests above |
| "The logo's file deleted" harness input | Restored as "the logo's file erased", through the purge |

`collected_files_invalidate_what_names_them` and sixteenth review `g3_…` used `gc_grace_secs = 0`, which the lower bound now refuses: both run on a manual clock moved past the default grace period instead, so they still collect (and still discriminate).

Admin `seventeenth_review.rs` `h9_a_file_only_a_pending_version_uses_is_not_named_to_those_who_may_not_see_it` asserted that a reader who may not see the pending version is shown the field's name (`cover`); under Y9 that place is `hidden`, field included. The test now asserts every place is hidden to that reader, one of them in use, the item still unnamed, and that the auditor sees the field by its label with the item — stricter, not weaker. Media `library_listing_usage_and_deletion_only_when_unreferenced` and kernel `files_in_use_are_kept_and_every_change_is_audited` count usage: the library's count is now of live uses (`FileStore::reference_counts`), and the kernel test asserts the field row and the revision's row by name instead of a count of one.

**Behaviour that changed with the fix.** Every save now records a row per file for the revision it wrote (rows grow with revisions, as the stored revisions themselves do). The library deletes a file only an earlier revision names; restoring that revision afterwards restores it without the file.

**Runs after the last change.** The complete suites of every crate this pass touched — `corlith-entity`, `corlith-media`, `corlith-kernel`, `corlith-cache`, `corlith-admin`, `corlith-cli` and `corlith-i18n` (`--all-features`, `--no-fail-fast`) — SQLite 1 550 passed, PostgreSQL 1 550 passed, MySQL 1 550 passed, MariaDB 1 550 passed; none failed or ignored (the two SQLite timing failures of open item (g) did not occur in this run). `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean. Frontend: `cargo xtask catalogues`, then Vitest with coverage — 863 tests passed, branch coverage 91.9 % (threshold 90 %), `tsc --noEmit` and ESLint clean on the changed files. Mutations M1–M14 were run on SQLite only. **Not run:** Playwright, fuzz targets, GitHub workflows, the suites of crates not touched here, the mutations on the other three databases.
