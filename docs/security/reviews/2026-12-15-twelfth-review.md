# Twelfth-pass security review — 2026-12-15

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading the tree at `f9ef052` (the working copy, or `git show f9ef052:<path>`). A stabilising agent was making small test, spec and format fixes on top, and those were ignored. The reviewer wrote none of this code.

**Scope.**

1. The eleventh review's fixes (commit `584d6ae`, merged in `befd872`): B1, B2, B3, B4, B5, B6, B7, B8, B11, B13, B14, B17 and B20.
2. The content editor (commit `ae20b43`):
   - `crates/corlith-composition/**`;
   - `kernel/src/composition.rs` and `kernel/src/editorial/**`;
   - `admin/src/editor.rs`;
   - `Composer`, `RunEditor`, `CompositionView`, `useAutosave`, `ScheduleFields` and `Site/Preview`.

Labels:

- **Traced:** I followed the code path in the source.
- **Suspected:** plausible from the code, but a link was not followed, or it depends on runtime behaviour.
- Comments, docs, test names and commit messages were treated as claims, not evidence.

Under `docs/AGENTS.md` rule 11, "fixed" below means "fixed by reading". Nothing is fixed until its exploit test has been seen to fail with the guard reverted.

**How the work was split.** Three delegated passes each read one area independently:

- the field-access readers and the B-fixes other than B1, B7 and B8;
- composition values, rendering and embeds;
- working copies and preview.

I read B1 (`hook_introduced`), B7 and B8 (tree save), scheduled publishing and the new permissions myself. I also spot-checked the delegated findings I rate Low or higher:

- C1: `working.rs:133-160`, `media.rs:712-773`;
- C2: `composition.rs:141-186`, `bundle.rs` (no per-type cardinality rule);
- C3: `access.rs:996-1008`, `entity/src/service.rs:578-605`;
- C4: `media.rs:631-659`.

---

## Summary

- **Eleventh-review fixes.**
  - **Fixed by reading:** B1 (for fields), B2, B3, B4, B6, B8, B11, B13, B17.
  - **Fixed for the reported path only:** B14. A different route to the same file exposure remains (C4).
  - **Partly fixed:**
    - B5: revert still writes hidden fields (C3).
    - B7: all-or-nothing by compensation, not by transaction (C5).
    - B20: two residuals, both acknowledged in ROADMAP.
- **One visible-field function.** It exists: `display.rs:480-532` `visible_fields`, which `restrict`, `offer` and `EntityAccess::hidden_fields` delegate to. Every reader I or the delegated pass enumerated uses it, apart from:
  - revert (C3);
  - `media.may_view` through references (C4);
  - the `prepare_form` hook payload (Info);
  - the admin delete message (Info).

  The module doc's claim that "every reader and writer goes through it" (`display.rs:19-24`, `:474-478`) is therefore not yet true.
- **Content editor.**
  - **What holds:** the composition model is closed, bounded and checked before parsing. Links are validated three times (save, presenter, frontend). The DOM is built from fixed tag maps with no data-derived props or HTML. Embeds are view-checked at save and cut per viewer at render.
  - **The main failures are at the edges:**
    - **C1 (Medium):** a working copy is checked only by the field types' pure checks, never by the save-time media writer rule. The live preview then describes any file id the copy names, and signs its style URLs, private files of other accounts included.
    - **C2 (Medium, conditional):** a `composition` field configured multi-valued skips every kernel check: format permission, link rules and the embed view check. It also keeps unviewable embed ids in page and API props.
- **Scheduled publishing.**
  - **What holds:**
    - authority is re-resolved at execution: blocked and deleted accounts, a lost permission and lost edit access all skip the row;
    - the claim is a single compare-and-swap on the database clock;
    - a run is idempotent on state.
  - **The gaps are semantic (C6):**
    - a schedule is bound to the item, not to a revision or a decision, so it publishes whatever the item holds at the due time;
    - a manual unpublish (a takedown) does not cancel a pending publish;
    - a takeover after a lost lease can re-publish after such a takedown.

**Counts:** 2 Medium, 1 Low-Medium, 7 Low, 9 Info.

## Part 1 — eleventh-review fixes: verdicts

| ID | Verdict | Evidence | Bypass / what remains |
|---|---|---|---|
| B1 | **Fixed by reading, for fields (traced)** | `prepare` keeps `submitted = entity.fields` before `presave` (`entity/src/service.rs:802-803`). After presave and `normalize_field`, `hook_introduced` (`:1303-1348`) flags every field whose type has `load_may_rewrite() == false` (formatted text, file, image, **composition**: `composition/src/field.rs:32`) and whose value is not item-for-item a sub-multiset of submitted ∪ stored. Items are compared whole after `normalize`, per field. | **I tried:** reorder (allowed, harmless); duplicate (bounded by the multiplicity in submitted + stored); split or merge (a new item → flagged); a changed format with the same text (a new item → flagged); a swapped embed or file inside a composition part (whole value differs → flagged); a stored item moved from field A or another item into field B (`known` is per field → flagged); nested saves (depth +2 → `Nobody`); `validate` (collect, additions only); `inserted`/`updated` (notify after commit, so a re-save is nested). Revert, `set_null` detach, the schedule runner and the plugin host all go through `prepare`. **Residual (Info, C11):** presave may still change `status`, `owner_id` and `title` (`entity.rs:157-163`) under the principal's save. A plugin holding `entity:write` can already set all three through its host write (`host.rs:331`), so this adds no authority, but it is undocumented. **Residual (C2):** for a multi-valued composition, B1's rule holds but the author checks it relies on do not run. |
| B2 | **Fixed (traced, delegated + spot)** | `present` returns restricted entities, and `expanded` reads only those (`api/handlers.rs:550-626`, `:772`, `:803`). Expanded items are presented again (`:703`). | — |
| B3 | **Fixed (traced, delegated)** | `items_query` skips bundles with field-access hooks (`terms.rs:939-945`). The count and the listing share it (`admin/terms.rs:247`, `:299`). API filters and sorts are refused on hooked bundles (`handlers.rs:752-757`). | Info: the References page shows the *count* of referrers through hidden fields or unviewable referrers (`admin/content.rs:658`, `:684`). |
| B4 | **Fixed (traced, delegated)** | Users endpoints need `admin.access` + `user.view` (`handlers.rs:343-355`, `:420-422`). `email` is given only to self or `user.administer`, and `q` needs `user.administer` (`:349-372`). API content writes need `admin.access` (`may_write`, `:1093-1102`). | Reads through the API stay open to view permissions alone (ROADMAP:286). The owner must confirm this decision. |
| B5 | **Partly fixed (traced)** | The offer is visible ∩ offered (`display.rs:630-633`). An API write naming a hidden field gets 422 (`handlers.rs:729-742`). `apply_offer` keeps stored values. `EntityAccess::create` drops hidden fields, and `update` restores them (`access.rs:891-903`, `:933-957`). The edit form's entity and media are restricted. Working copies store offered fields only. | **Revert** copies `revision.fields` wholesale (`entity/src/service.rs:595-600`) → **C3**. |
| B6 | **Fixed by reading (traced, delegated)** | Page values are cut to the fields the tree shows, and media to those fields (`presented.rs:59-81`). `formatted` and `teasers` are gone. Reference values are cut to the items shown (`:87-131`). | Info (C17): the `plain` presenter's `max_chars` trims only the tree, so the full value is in `entity.fields`. Every style of a shown image is signed, not just the one shown. |
| B7 | **Partly fixed (traced)** | The plan is authorised up front: `allows(Update)` for every changed entry (`terms.rs:615-632`). It runs under a per-process set lock (`:375-387`, `:565`). Moves go shallowest first, and a failed move triggers an undo of the moves already saved (`:641-671`, `:694-735`). | All-or-nothing by **compensation, not transaction** → **C5**: a crash leaves a partial tree; the undo writes as the site from a stale snapshot over concurrent edits; and the lock is per process. |
| B8 | **Fixed (traced)** | An edit permission on the set is required first (`terms.rs:553-555`). Unknown, foreign and unlistable ids get one message (`:572`, `:584-592`). Titles are named only for listable terms (`:601-606`). | Info: `ctx.bundles.get(set)` runs before the permission check (`:545`), so an unknown set is 404 and a known one 403. Set names are configuration, not content. |
| B11 | **Fixed (traced, delegated)** | The key is hashed with the token id or `session` (`handlers.rs:858-869`). Only `{"id"}` is stored (`:1050-1055`). A replay re-reads through `viewable` and `item_response` for the current caller (`:1070-1088`). `may_write` and `offered_fields` run before the claim. | — |
| B13 | **Fixed (traced, delegated)** | Only a document that does not parse is fatal (`display.rs:277-279`). Unknown presenters and styles are logged and skipped (`:290-313`). | — |
| B14 | **Fixed for the owner path (traced)** | The owner also needs `media.upload` (`media.rs:640-645`). | The reference path ignores field access → **C4**. |
| B17 | **Fixed (traced, delegated)** | Import counts documents per kind and bundle against `MAX_DOCUMENTS_PER_BUNDLE` (`display.rs:1132-1156`). | — |
| B20 | **Partly fixed (traced)** | `stored_items_only` counts multiplicity (`entity/src/service.rs:1283-1289`). | `existing_term` beyond `MAX_LIMIT`, typed-in terms created before the save, and the `stored_places` truncation all remain (ROADMAP:295). |

## Part 2 — new findings

### C1 (Medium, traced). A working copy can name any file, and the live preview then describes it and signs its style URLs: another account's private image is readable.

- **Where:**
  - `crates/corlith-kernel/src/editorial/working.rs:133-160`. `checked` runs only `check_draft_fields` (`entity/src/service.rs:1354-1381`), the field types' pure checks. The media writer rule (`may_newly_reference`, `corlith-media/src/hooks.rs:143-176`) runs only on `entity.validate`, so it never sees a draft.
  - `working.rs:381-418`. `preview_item` folds the copy into the item.
  - `admin/src/editor.rs:183-239` → `presented.rs:76` → `MediaService::page_media` (`kernel/src/media.rs:755-773`). This calls `files().find(ids)` with no owner, usage or `may_view` check.
  - `MediaService::view` (`:712-750`) signs every style URL of a private raster file for `PAGE_URL_LIFETIME`, and returns filename, mime, size, dimensions and `created_at`.
  - `field_files` reaches image parts inside compositions too (`media.rs:862-887`).
- **Attack:**
  1. An editor holds `admin.access` and may create any content type, or edit any one item.
  2. They autosave `POST …/working-copy` with `fields.image = {"file_id": F}`, or a composition part `{"kind":"image","file":F,…}`. F is the id of another account's private image: unattached, attached to an item they cannot view, or in a field hidden from them.
  3. `GET …/preview` returns `media[F]` with signed `/files/styles/<style>/<F>?…` URLs. Those URLs serve resized copies without any further check.
  4. The same request is an existence oracle for file ids.

  File ids are UUIDv7 and not guessable. They do leak, though: through revisions, old page props of items once viewable, API output and exports. This is the A2/B1 invariant ("a file reference is authorised for whoever supplied it") broken through a path that never saves.
- **Secondary, same root (traced):** the preview also skips the other validate-time author rules:
  - formats: a draft in a format the author may not use is rendered by `TextService::render` (`text.rs:662-699`), whereas `/admin/text/preview` refuses it (`:865-870`);
  - the composition format permission and link rules.

  Unviewable embeds are still removed per viewer at render, and the output is sanitised by its format and seen only by the author. So the exposure is C1's file disclosure plus markup the author's role should not produce.
- **Fix (invariant: a value is described or rendered only after the same authority checks a save would apply to the same author):**
  - `checked` runs the storage-aware validate rules without the `required` rule, under `text::as_author(principal, …)` and against `stored` as `original`: the media writer rule, the text format rule, and the composition author and embed checks. One way is an `EntityService::check_draft` that runs `entity.validate` with a `draft: true` flag.
  - Independently, `page_media` should take `(principal, original)`, and describe only files that are already referenced by `original` or that pass `may_view`.
- **Test sketch** (`crates/corlith-kernel/tests/twelfth_review.rs`):

```rust
#[corlith_db::test]
async fn c1_preview_does_not_describe_or_sign_anothers_private_file(db: Db) {
    let (ctx, owner, author) = two_uploaders(&db).await; // author: admin.access + media.upload + create story
    let f = upload_private_png(&ctx, &owner).await;
    let r = working::save(&ctx, &author, &new_story(), "default", None,
        draft(json!({"image": {"file_id": f.id}}))).await;
    assert!(r.is_err(), "a draft may not newly reference a file its author may not use");
    // Defence in depth: insert the row directly, then preview.
    insert_copy_raw(&ctx, &author, &new_story(), json!({"image": {"file_id": f.id}})).await;
    let page = preview_props(&ctx, &author, &new_story()).await;
    assert!(page["media"].get(f.id.to_string()).is_none());
}
// Same with a composition image part, and with {"body":{"value":"<iframe…>","format":"full"}}
// for an author without text.format.full.use: the save is refused.
```

### C2 (Medium, conditional on configuration; traced). A multi-valued `composition` field skips every kernel check and keeps unviewable embeds in props.

- **Where:**
  - `crates/corlith-kernel/src/composition.rs:142-145`. The guard `fields.values().any(|v| v.get("parts").is_some())` is false for a JSON array.
  - `:181-186`. `Composition::from_value(array)` is `None` → `continue`, so an array also skips `problems` (format permission, `check_links` under the format's policy) and `embed_problems` (the author may view a newly embedded item).
  - `keep_embeds` (`:293-316`) and `viewable_embeds` (`:320-349`) use the same `from_value`, so an array value keeps every embed id and type in page props and API answers.
  - Nothing limits a `composition` field to cardinality 1: there is no rule in `CompositionField::validate_settings` (`composition/src/field.rs:36-40`) or in `bundle.rs`.
  - The field type's own `validate_value` still runs per item, so shape, kinds and the format-independent link checks hold. The kernel's author-dependent checks do not.
- **Attack** (precondition: a site builder set `body` to `unlimited`, which the UI permits):
  1. An author without `text.format.full.use` writes text in the field's restricted format. Only the format-*independent* link checks run; the format's narrower scheme and mark policy does not.
  2. The author embeds `{"kind":"embed","entity_type":"content","item":D}`, where D is someone else's unpublished draft. The save succeeds for an existing hidden item and fails for a missing one, which is an existence oracle.
  3. The embed places a `restrict` deletion lock on D, and D's id and type appear to anonymous visitors in `entity.fields`. `retain_nodes` still removes its title.
  4. A plugin host write (`Writer::Nobody`) is also not refused the composition for want of an author.
- **Fix (invariant: a field value is turned into its items in one place, and every rule iterates those items):** use one helper, as `check_field` and `index_rows` already do, in `validate`, `keep_embeds` and `viewable_embeds`. Also refuse cardinality other than 1 for `composition` in `validate_settings`, and do both.
- **Test sketch:**

```rust
// bundle: body = composition, cardinality unlimited
let d = create_draft(&ctx, &owner).await;                     // author may not view d
let r = ctx.entity_access.create(&author, content(), page(), edit(json!({
    "body": [{"parts":[{"kind":"embed","id":"e","entity_type":"content","item": d.id}]}]}))).await;
assert_invalid(r, "fields.body", "must reference an existing `content` entity");
// or: creating such a bundle field is refused.
```

### C3 (Low-Medium, traced). Revert restores fields the reverting user cannot see (B5 residual).

- **Where:**
  - `crates/corlith-kernel/src/access.rs:996-1008`. Revert checks `Update` access, then calls `revert_to_revision`.
  - `crates/corlith-entity/src/service.rs:595-600` copies `revision.fields` wholesale.
  - There is no `hidden_fields` merge, unlike `update` (`access.rs:933-957`).
  - Reached from the admin revision revert route and the API.
- **Attack:** `salary_band` is hidden from editors. HR sets it to "C". An editor who may edit the item reverts to an older revision, and `salary_band` silently becomes "A". If the revision predates the field, it is removed.

  The editor cannot read the field, but can roll it back blind. Combined with the revision list, they can also tell from the revision log *that* a hidden field changed.
- **Fix (invariant: no write by a principal changes a field hidden from that principal):** `EntityAccess::revert` passes the hidden set, and the restored data keeps the current stored value of each hidden field. That is the `update` merge, applied in an `edit`-style closure instead of a wholesale replace.
- **Test sketch:** hide `secret` from the editor; the admin saves `secret` v1, then v2; the editor reverts to the v1 revision; assert `secret == v2`.

### C4 (Low, traced). A private file referenced only through a hidden field is served to anyone who may view the item.

- **Where:** `crates/corlith-kernel/src/media.rs:646-657`. `may_view` accepts any viewable referencing entity, whatever field holds the reference. Reached through `/files/<id>` and `/api/v1/files/{id}` (`handlers.rs:1288-1303`, which also returns one-hour signed style URLs).
- **Attack:**
  1. A published item has a private `scan` image in a field hidden from anonymous visitors.
  2. B6's fix keeps the id out of page props, but anyone who has the id fetches the file anonymously. The id can come from an old cached page, an export, a former editor or a log.
- **Fix (invariant: access to a file through a reference requires that the reference's field is visible to the principal on that entity):** in `may_view`, use `visible_fields(principal, raw, bundle).contains(reference.field)`. Cache this per request.
- **Test sketch:** with a hiding module, anonymous `GET /files/<id>` and `GET /api/v1/files/<id>` both return 404, while an editor who sees the field gets 200.

### C5 (Low, traced). The tree save is all-or-nothing only by compensation (B7 residual).

- **Where:** `crates/corlith-kernel/src/terms.rs:641-671` (moves saved one by one), `:694-735` (`undo`), `:375-387` (per-process lock).
- **Effects:**
  - **Crash or cancellation mid-loop** (process kill, request future dropped on client disconnect if the handler is not spawned; suspected): the moves already committed stay, and no undo runs.
  - **The undo writes as the site from the snapshot taken at lock time.** It uses `ctx.entities.edit` with the *current* revision id, so there is no conflict check. A single-term edit made meanwhile through the term form changes a term's parent or weight. That edit does not take `set_lock`, so it can land between a move and the undo, and the undo silently reverts it without any access check on the undo itself. The undo's hierarchy check is judged against the stale `original` plan (`PLANNED` task-local, `:473-489`), so it can store a cycle relative to the real state. Reads tolerate cycles (`forest`).
  - **The lock is per process.** Documented.
  - **Nested saves inherit the plan.** A save that a notification hook makes in the same task, for a term of the same set, is validated against the plan instead of storage (`PLANNED.try_with`).
- **Fix (invariant: a tree save commits in one transaction or not at all):** run all moves in one storage transaction. This needs an `EntityService::update_many` that prepares every entity first and commits together. Lock the set's rows (`SELECT … FOR UPDATE` on the term rows, or a set-level advisory lock) so the lock works across processes. Failing that, make the undo conditional on each term still holding the value this save wrote.
- **Test sketch:** a move of A succeeds and B's move fails. Between them, a `validate` test hook runs on B and moves A's weight through `entity_access.update` as the admin. After the failed save, A keeps the admin's weight, not the pre-save snapshot.

### C6 (Low, traced). A schedule is bound to the item, not to a revision or a decision.

- **Where:** `crates/corlith-kernel/src/editorial/schedule.rs:429-483` (`perform` saves `get_raw` as it is at the due time); `:392-426` (claim with a lease); `set` (`:171-273`) records no revision.
- **Effects:**
  1. **It publishes content the scheduler never saw.** A schedules publish at 09:00. At 08:55, editor B saves draft text into the item, such as an embargoed figure or a placeholder. At 09:00 B's text is published, audited as A's `content.schedule.run`. Publishing needs no permission beyond `Update` here, so this is not an escalation, but the audit names the wrong decision-maker.
  2. **A manual status change does not cancel a pending schedule.** An administrator unpublishes an item as a takedown. A pending publish by an editor, set earlier, fires and republishes it. The admin form shows the pending schedule (`editor.rs:306-331`), but nothing warns on save.
  3. **A lost lease re-runs the schedule.** If an instance publishes and then dies before `finish`, the row stays `running`. After the 300 s lease, another instance takes it over. If someone unpublished the item in between, the takeover publishes it again. The same happens if `perform` takes more than 300 s, for example under slow plugin hooks: two instances then perform at once. The state check and the revision CAS make that benign apart from effect 3.
- **Fix (invariant: a scheduled change carries out a decision about a known state):**
  - Store `base_revision` at `set`. At run time, if the item's revision differs, skip with "changed since it was scheduled", or require the scheduler's re-confirmation. This could be a site setting.
  - A manual status change through the form, the API or a revert cancels pending schedules of the opposite action, or at least warns.
  - `finish` records `done` in the same transaction as the save. Alternatively, `perform` checks that the item's latest revision is not newer than the claim before re-saving.
- **Test sketch:** schedule a publish; another editor saves a change; run due; the item is not published and the row is `skipped`. Then: schedule a publish, unpublish manually after scheduling, run due; the item stays unpublished, or the manual unpublish cancelled the row.

### C7 (Low, traced). Any author can pin any item they can view against deletion.

- **Where:** `crates/corlith-composition/src/settings.rs:16-17`: the embed policy is always `restrict`, and embeds are indexed by `references::index_rows`. The default embeddable type is `content`.
- **Attack:** user B embeds A's published page in B's own draft, which may never be published. A can no longer delete the page and may not be able to see what blocks the deletion (the API sanitises the referrer, and the admin flashes the raw conflict: Info C14).
- **Fix:** on delete, detach embeds: run `retain_embeds` over referencing compositions as a `set_null` would, through the pipeline as the site. Alternatively, apply `restrict` only to embeds whose author may update the target.
- **Test sketch:** B embeds A's page; A's delete succeeds; B's composition no longer has that part, and a revision records it.

### C8 (Low, traced). Previews fill the shared render cache.

- **Where:** `text.rs:694-697`: `rendered.get_or_compute`, keyed by a content hash, in a bin with `BinLimits::UNLIMITED` (`corlith-cache/src/cache.rs:271`). `Site/Preview` polls every 4 s (`Preview.tsx:19`).
- **Effect:** every edit leaves a dead entry. One account can write about 1 MiB/s per instance, at the preview rate of a burst of 10, then 1/s. Unpublished draft text also persists in a shared store.
- **Fix:** render previews uncached, as `/admin/text/preview` does, or give the bin a byte cap.
- **Test sketch:** two previews with different bodies; the `rendered` bin's entry count is unchanged.

### C9 (Low, traced). Working copies outlive their account.

- **Where:** `working.rs:422-479`. `prune` removes rows only by age (30 days) or a missing item. Account deletion and blocking leave up to 25 × 1 MiB of drafts. Reads re-authorise, so this is about retention and privacy, not access.
- **Fix:** delete an account's copies on delete and on block, and prune copies whose account is gone.
- **Test sketch:** delete the user; `count(working_copies where account_id = u) == 0`.

### C10 (Low, traced). `present` hooks get draft content as the stored item.

- **Where:** `display.rs:568-588`. A preview's `present` payload carries the real `id` and the draft entity, with no preview flag.
- **Effect:** a plugin that caches, indexes or posts by id publishes unsaved text. The B1 class asks "who supplied the value"; this is the read-side twin, "is this value the stored one".
- **Fix:** add `"preview": true` and `revision_id: null` to the payload, and document that it is not cacheable.
- **Test sketch:** a recording handler sees `preview == true` for `…/preview` and `false` for `/content/<id>`.

### Info

- **C11 (traced).** Presave may change `status`, `owner_id` and `title` (`entity.rs:157-163`); `hook_introduced` covers fields only. This adds no authority over the plugin host write, which sets the same keys (`host.rs:331`). Document it in the hook table (`entity/src/hooks.rs:33`), or hold presave to fields only.
- **C12 (traced). Permissions and schedule administration.**
  - `publishing.schedule` and `publishing.administer` are unrestricted and have no default grants. `administer` is described as "see every schedule", but `pending_list` filters by view for everyone (`schedule.rs:294-346`), so the permission only sets the time zone.
  - `pending_list` reads the soonest 500 pending rows *before* filtering, so a user can see an empty list while their own schedules exist.
  - `perform` does not require `admin.access`, which `save_schedule` does (`editor.rs:379`). The B4 principle ("a permission means the same on every surface") suggests checking it at run time too.
  - There is no check that unpublish-at falls after publish-at. Ties run in an arbitrary order.
  - Any holder of `publishing.schedule` with edit access may cancel or replace another account's schedule. This is audited and probably intended; confirm with the owner.
  - Schedules are not API-reachable, so token scope does not arise. If an API is added, record the credential and run as the token's narrowed principal.
- **C13 (traced).** Editors receive stored embed ids they cannot view: the API's editable caller gets the raw value (`handlers.rs:596-602`), and so does the admin form. These are ids only, a consequence of "write back unchanged". Consider opaque placeholders that are kept on write.
- **C14 (traced).**
  - The admin delete flash passes the entity crate's conflict text verbatim, including referrer ids (`admin/content.rs:465-471`). The API sanitises the same message.
  - `prepare_form` payloads carry hidden fields (`display.rs:639-647`).
- **C15 (traced).** Frontend parity: `unsafeInAddress` (`lib/composition.ts:401-412`) misses C1 controls, which the server refuses. `MARK_TAGS[mark]` would call `createElement(undefined)` for an unknown mark, but only validated data reaches it.
- **C16 (traced). Working-copy edges.**
  - `working::find` (via `editor::form_props`) returns stored draft fields without re-holding them to the *current* offer. A field hidden after the copy was made is still named in the props. Its value is only what the author typed earlier.
  - Concurrent first saves race on the unique key (a 500), and on the 25-copy cap (count-then-insert).
  - Inertia `encrypt_history` is off, so draft and preview props stay in `history.state` after sign-out. Edit forms already have the same exposure.
- **C17 (traced).** B6 residuals: `plain` `max_chars` trims the tree only, and every style of a shown private image is signed.
- **C18 (traced).** Rate limits for autosave and preview are per process (documented). There is no audit of autosave, discard or preview, which is acceptable.
- **C19 (traced).** "The writers registry" named in the brief does not exist in the editorial code. Working copies have no such indirection: every query is keyed on `account_id = principal.user_id()` plus a subject derived from the URL. No copy id is ever accepted.

## Part 3 — content editor: what holds (traced)

- **Composition shape.**
  - `deny_unknown_fields` on `Composition`, `Column`, the tagged `Part`, `Run`, `ShownPart` and `Mark`. Unknown kinds, attributes and marks are refused.
  - JSON depth ≤ 48, checked without recursion before parsing (`composition/src/model.rs:240`).
  - Limits on parts, depth, bytes, runs, ids and per-kind settings are enforced in `check.rs:188-329`, through the field type on every save, working copies included (`check_draft_fields`).
- **Links.**
  - `check.rs:91-126` refuses empty links, ASCII and Unicode whitespace, controls, invisible characters, `\`, `//`, and every scheme other than `http`, `https` and `mailto`. A relative link must start with `/`.
  - The comparison is lowercased, so `JavaScript:`, ` javascript:`, `java\tscript:`, `data:`, `vbscript:` and percent-encoded forms all fail.
  - Links are re-checked by the presenter (`present.rs:60-72`) and in `CompositionView.tsx:26-41` (`safeExternalUrl`, `rel="noopener noreferrer nofollow"`). The kernel narrows the schemes further to the format's policy (`composition.rs:86-108`).
- **DOM and SSR.**
  - There is no `dangerouslySetInnerHTML`.
  - Tag names come from fixed maps: headings are clamped to h2–h6, and marks go through `MARK_ELEMENTS` with `Object.hasOwn`.
  - There is no `style` attribute, class names are constant, `data-language` is a `MachineName`, and DOM ids are prefixed.
  - The editor builds its region with `createElement` and `textContent`. Links inside it are inert spans. Paste and drop read plain text only (`RunEditor.tsx:238-252`).
- **Save path (single-valued).** Format permission; inline rules from the format; the embed view check, with the same message as a missing item; a "kept as stored" exemption compared against the trusted `original`. Plugin host writes have no author, so a changed composition is refused. The scheduled publish saves raw stored fields, so the value is kept.
- **Files in compositions.** Writer rule, raster check, usage via `sync_references` and deletion protection. Exception: working copies (C1).
- **Render.** `retain_nodes` removes unviewable embeds at any depth. Page props go through `keep_embeds`, and the API through `viewable_embeds` for non-editors.
- **Page cache.** Only anonymous pages are cached, keyed by the decision epoch. A private file makes a page uncacheable.
- **Working copies.**
  - Every query is scoped to the caller's account.
  - Every read, write and preview re-authorises `Update` (or `Create`), with a type mismatch answering 404 (`working.rs:92-124`). A lost edit right, or a deleted item, answers 404.
  - The routes are CSRF-checked and need `admin.access`.
  - Copies hold offered (visible) fields only. Restore goes through the form and `apply_offer`, so hidden fields are kept. A conflict is reported, and overwriting is an explicit choice (`Form.tsx:103-114`, `:192-200`).
- **Preview.**
  - Author only. `Cache-Control: no-store` from both the layer and the handler. `X-Robots-Tag: noindex, nofollow` and meta `noindex`.
  - Never goes through `pages.render`, the page cache or an SSR cache.
  - Opened with `noopener`, and the CSP is unchanged.
  - Other items' unpublished data does not leak: embeds, references and terms are resolved per viewer.
- **Schedules.**
  - Authority is resolved at run time: `principal_for` gives anonymous for blocked or deleted accounts → skipped. Losing `publishing.schedule` → skipped. The save goes through `EntityAccess::update` with `as_author`, so lost edit access, or an item moved to a type the user may not edit, → skipped.
  - The claim is a compare-and-swap on the database clock (`db_now`), which avoids clock skew between instances.
  - Times must be in the future and within ten years. DST gaps are refused, and repeated times take the earlier instant.
  - Set, cancel, run and skip are all audited. The time-zone document goes through the authority gate and is schema-checked on import.

## Go / no-go

**(a) The content editor for trusted editors: conditional go.**

- The composition model, link handling, DOM rendering, embed resolution and owner isolation of working copies hold by reading.
- **Before giving `admin.access` to editors who must not see each other's private files:** fix C1. It is reachable by any editor who may create one content type.
- **Before any site configures a multi-valued `composition` field:** fix C2. Until then, refuse that cardinality.
- C7, C8 and C9 can follow.

**(b) Scheduled publishing: go for sites where every holder of `publishing.schedule` may already publish (no publish permission exists today).**

- Authority at execution, the claim CAS and the audit hold by reading.
- C6 changes what a schedule *means*. Fix it before relying on schedules for embargoes, or alongside takedowns:
  - bind the schedule to a revision;
  - cancel or warn on a manual status change;
  - make the finish atomic.

**(c) Field access as a confidentiality boundary: no-go.**

- One function now decides visibility, and the API, pages, terms, offers and working copies use it.
- Two paths still disclose or modify what it hides:
  - revert writes hidden fields (C3);
  - file access through references ignores field visibility (C4).
- C1 also bypasses it for files.
- Fix C3, C4 and C1. Until then, document that hidden fields are hidden from display, not protected.

**(d) Third-party plugins with save hooks (`presave`, `normalize_field`): conditional go.**

- B1's `hook_introduced` holds by reading for every authority-carrying field type, compositions included. I found no reorder, duplicate, split, merge, format-swap, cross-field or cross-item route, and no route through nested saves, `validate` or notifications.
- Presave can still set `status` and `owner_id` (C11). That is no more than the plugin's own host write, but it should be documented.
- **Before granting `present` subscriptions to plugins that cache or index:** fix C10.
- Confirm by running the B1 exploit tests with `hook_introduced` reverted.

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| C1 | Working copy names any file; preview describes and signs it (and skips format and embed author rules) | Medium | fix written, awaiting independent verification (`c1_…`, kernel and admin) |
| C2 | Multi-valued composition skips kernel author checks; unviewable embeds kept in props | Medium (conditional) | fix written, awaiting independent verification (`c2_…`) |
| C3 | Revert writes fields hidden from the reverter | Low-Medium | fix written, awaiting independent verification (`c3_…`) |
| C4 | Private file served through a reference in a hidden field | Low | fix written, awaiting independent verification (`c4_…`) |
| C5 | Tree save all-or-nothing by compensation: crash, stale undo as site, per-process lock | Low | fix written, awaiting independent verification (`c5_…`): one transaction; per-process set lock remains (ROADMAP) |
| C6 | Schedule bound to item, not revision or decision; takedown not respected; lease takeover | Low | fix written, awaiting independent verification (`c6_…`) |
| C7 | Any author pins any viewable item against deletion via embeds | Low | fix written, awaiting independent verification (`c7_…`) |
| C8 | Previews fill the unlimited render cache | Low | fix written, awaiting independent verification (`c8_…`) |
| C9 | Working copies outlive deleted or blocked accounts | Low | fix written, awaiting independent verification (`c9_…`) |
| C10 | `present` hooks get drafts as the stored item | Low | fix written, awaiting independent verification (`c10_…`) |
| C11–C19 | See Info | Info | C11 documented; C14 and C15 fix written, awaiting independent verification (`c14_…`, `lib/composition.test.ts`); C12 publish-after check and permission text fixed; the rest open (ROADMAP) |

Eleventh-review items:

- **Fixed (by reading):** B1 (for fields), B2, B3, B4 (owner to confirm read policy), B6, B8, B11, B13, B17.
- **Fixed for the reported path:** B14 (residual C4).
- **Partly fixed:**
  - B5: revert (C3).
  - B7: compensation, not transaction (C5).
  - B20: `existing_term`, typed-in terms, `stored_places` truncation.

## To run when the machine allows

Use a separate target directory, `CARGO_TARGET_DIR=target/agents/review12`, and run each database-backed test on every backend.

```
cargo test -p corlith-kernel --test eleventh_review --test composition --test editorial --test api --test display --test terms
cargo test -p corlith-admin --test eleventh_review --test editor --test display --test terms
cargo test -p corlith-entity
cargo test -p corlith-composition
npm --prefix frontend test
cargo xtask e2e     # includes editor.spec.ts
```

**Mutation checks.** Revert each guard alone and confirm its test fails:

- `hook_introduced` → `Vec::new()`;
- `visible_fields` → every field (API, terms, offers, pages, `EntityAccess::update`);
- the `retain` in `EntityAccess::create`;
- `may_write` → `true`;
- the idempotency re-read → return the stored body;
- `allows(Update)` loop in `save_tree` removed;
- `undo` → no-op;
- `embed_problems` → empty;
- `check_links` → empty;
- the `principal.user_id() != scheduled_by` check in `perform`;
- the claim's `state` condition removed;
- the `account_id` filter in `working::find`.

**Exploit tests to write first:** C1, C2, C3, C4, then C6 and C5.
