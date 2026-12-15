# Thirteenth-pass security review — 2026-12-15

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading fixed commits with `git show <commit>:<path>`, `git diff`, `git grep` and `git ls-tree`. The working tree was not read: another agent was merging and building in it. The reviewer wrote none of this code.

**Commits read.**

| Area | Commit | Compared against |
|---|---|---|
| Twelfth-review fixes | `ebaab86` | `f9ef052` |
| Languages and content translation | `21bce09` | `3d3ef4c` |
| Merge of the translations | `b1c3ee8` | — |
| Themes, pieces and placements | `b690ff6` | `3d3ef4c` |

- The translations merge, `b1c3ee8`, changes only a fuzz `Cargo.toml` and one test under `crates/` relative to `21bce09`. The C-fix interactions were therefore judged on `21bce09` plus `ebaab86`.
- `b690ff6` is not yet an ancestor of `b1c3ee8`.

Line numbers are at the commit named in each finding.

**Labels.**

- **Traced:** I followed the code path in the source.
- **Suspected:** plausible from the code, but a link was not followed, or it depends on runtime behaviour.
- Comments, docs, test names and commit messages were treated as claims, not evidence. Theme, plugin and example-package text was treated as data.

Under `docs/AGENTS.md` rule 11, "fixed" means "fixed by reading". Nothing is fixed until its exploit test has been seen to fail with the guard reverted.

**How the work was split.** Four delegated passes each read one area independently:

1. the C-fixes;
2. translations;
3. the theme CSS filter and how stylesheets are served;
4. theme packages, assets, settings, preview, activation, placements and pieces.

I spot-checked every finding rated Low-Medium or higher against the source:

- D1: `translation.rs:370-422`;
- D4: `paths/src/store.rs:518-552`;
- D5: `access.rs:1056-1072`;
- D6: `plugin/src/manager.rs:1977-1986`, `:2869`, `:3958` and `kernel/src/plugins.rs:150-158`;
- D7: `media/src/hooks.rs:196-226`;
- D8: `theme/src/css.rs:64`, `:372-377`, `:1349-1363`, `:1444-1503` and `frontend/src/styles/app.css:270-275`, `:418-428`.

---

## Summary

- **Twelfth-review fixes.**
  - **Fixed by reading:** C1, C2, C7 (by a different design), C8, C9, C10, C14, C15, and the parts of C12 that were fixed.
  - **Fixed for the reported path, with a residual:**
    - C3: revert still writes visible fields that are not offered (D14).
    - C4: bypassed by moving the file into a visible field (D7).
    - C5: the per-process lock remains (documented).
  - **Partly fixed:** C6. The schedule is bound to the revision current when the request arrives, not to the one its author saw (D11). The history walk trusts application clocks (D12). An *unpublish* schedule taken over after a crash can still undo a manual republish. Translations are outside both the binding and the cancel.
- **Translations.**
  - **What holds:**
    - Routing: language prefixes are stripped once, outermost and exactly, so CSRF checks, guards and rate limits all see the stripped path.
    - The page cache keys on the language code.
    - Codes, names, prefixes and domains are strictly typed, so nothing can be injected into `lang`, `dir`, hreflang or the sitemap.
    - Shared fields cannot be written through a translation.
    - The author rules (`as_author`, the media writer rule, the format permission and `hook_introduced`) all apply.
  - **What fails:** the core invariant, that *a translation is visible, editable and completed only where its original is, for the same principal*, does not hold:
    - Unpublishing an original leaves its published translations live. A translator can publish shared values that the original's owner has not published (D1, High).
    - Access hooks and query restrictions decide on the translation row, which carries no shared values and has its own id (D2, High, conditional).
    - Translator previews show an unpublished original's shared values (D3).
    - A translation's alias in a language can take another item's address (D4).
    - Creating a translation ignores the original's own per-item Update hooks (D5).
- **Themes.**
  - **What holds:** the central claim holds by reading. A theme cannot run script, fetch from another origin, reach any application route, read form values, inject through token values, or weaken the page CSP. The CSS filter rebuilds every output token from allow-lists, and no tokeniser bypass was found.
  - **What fails:**
    - **Package bookkeeping (D6, Medium, with a precondition):** a package's kind can change while its record keeps the old kind. A plugin recorded as a theme keeps the anonymous page cache on while its hooks run.
    - **Credential pages:** themes are said not to restyle them, but theme fonts reach them (D9). The site chrome on them is editable without a restricted permission (D10).
    - **Accessibility protections:** themes are said to be unable to beat Corlith's `!important` focus and reduced-motion rules. `all: … !important` and the root element beat both (D8).

**Counts (new findings):** 2 High, 4 Medium, 2 Low-Medium, 18 Low, 8 Info.

---

## Part 1 — twelfth-review fixes: verdicts

| ID | Verdict | Evidence (`ebaab86`) | Bypass / what remains |
|---|---|---|---|
| C1 | **Fixed (traced)** | `working.rs:140-200`: `checked` → `EntityAccess::check_draft` (`access.rs:~1040-1075`). It runs under `as_author` and `hooks::nested` → `EntityService::check_draft` (`entity/service.rs:989`) → `validate_values` (`:946`), the same function `prepare` uses. That covers `check_entity`, reference existence, and the `validate` hook: the media writer rule, the format rule, the composition author and embed checks, and the term hierarchy. `usable` (`working.rs:183`) re-checks a stored copy on every `find`, restore and preview, and drops fields that now fail. So a permission lost after autosave does not come back on restore. Preview media is filtered by `previewable` (`media.rs:~690-720`, `admin/editor.rs:209-219`): a file is kept only if a *visible* field of the stored item holds it, or if `may_view` allows it. | **The draft path skips** `presave`, `normalize_field`, `hook_introduced`, `required`, the title-required rule and the in-transaction `recheck`. None of these narrows authority: with no presave, nothing is introduced. **`"draft": true`** is set by the service (`service.rs:1072`). It cannot be spoofed, because the payload keys come from the entity struct. The media hook does not claim files for drafts (`media/hooks.rs:204`). Plugins now see drafts on every autosave, edit-form GET and 4 s preview poll (D27). **Residual:** the writer rule's "already referenced" exemption covers hidden fields (D7). |
| C2 | **Fixed (traced)** | `composition.rs:146-159` (`compositions`, `has_parts`). `:192-229` checks every list item not stored as-is. `keep_embeds` (`:317-351`) and `viewable_embeds` (`:355-384`) iterate the list items. `held_embeds` (`service.rs:1284`) handles arrays. | — |
| C3 | **Fixed for hidden fields (traced)** | `access.rs:987-1005` → `revert_keeping` (`service.rs:669-708`) keeps the current value of each hidden field, including fields the revision predates. Revert's only caller is the admin (`admin/content.rs:601`); the API has no revert route. | **D14:** a visible field the principal is *not offered* is still rewritten. Info: the hidden set is computed from one read and applied to a fresh reload, with no compare-and-swap between them. |
| C4 | **Fixed for direct access (traced)** | `media.rs:645-677`: `allows(View)` and then `visible_fields(...).contains(reference.field_name)`. `/files/<id>` (`:741`) and `/api/v1/files/{id}` (`handlers.rs:1295`) both use it. Image parts index under the composition field. | **D7** moves a hidden-field file into a visible field, after which `may_view` allows it. Info: there is no per-request cache. Already-signed style URLs stay valid for `PAGE_URL_LIFETIME`, because `serve_style` checks only the signature (`media.rs:748-768`). |
| C5 | **Fixed for atomicity (traced); per-process lock remains (documented)** | `service.rs:193-247` `update_many` works in two phases. **Outside the transaction:** every entity is prepared, which runs its hooks and `validate`. **Inside one transaction:** `recheck` and a compare-and-swap `tx.update(.., current.revision_id)` per entity, then the commit. Notifications fire after the commit, in the same task. `terms.rs:647-676` builds the moves from the locked snapshot's revision ids, so any concurrent edit makes the batch stale and nothing is written. The undo-as-site is gone. Nested saves are judged against storage (`terms.rs:480`, depth check). | Every relational backend shares this one path. No hook runs while the transaction is open, so a hook writing on another connection cannot deadlock SQLite. Info: a very large tree holds the bundle locks for the length of the transaction. |
| C6 | **Partly fixed (traced)** | `base_revision` is stored at `set` (`schedule.rs:263`, `:289`). `unconfirmed_change` (`:548-590`) skips the run if a newer revision is by someone else, or if the item went from published to unpublished. `cancel_on_unpublish` (`:599-675`) runs on every `entity.updated` from true to false outside `RUNNING`. That covers the form, the API, revert, `update_many`, `set_null` detach and plugin host writes. Legacy rows with no base are skipped, so they fail closed. A cancelled row cannot be claimed again (`:434-455`). | **D11:** the binding is to the revision current when the request arrives. **D12:** the history walk is ordered by application-clock `created_at`. **Residuals:** `finish` is still not atomic with the save (`:686-706`). An **unpublish** schedule taken over after a crash re-unpublishes over a manual republish, because there is no history check for unpublish (`:495-497`). Cancels of saves made with no author are audited as `Actor::system`, which hides the plugin (Info). Schedules and cancels never cover **translations** (D1). |
| C7 | **Fixed, by a different design (traced)** | References inside structured values have no policy (`service.rs:526-553`), so embeds neither block a delete nor are detached (`:381-389`, `:483-486`). Nothing writes as the site. | **Dangling embeds** are removed at render (`retain_nodes`), from props (`keep_embeds`) and from the API for non-editors (`viewable_embeds`). Editors still receive the raw dangling ids (C13). A re-save keeps a dangling embed only when the stored value held it in the same field (`service.rs:966-976`). Suspected, Info: the reference-index rows keep pointing at the deleted id. Ids are UUIDv7 and never reused. |
| C8 | **Fixed (traced)** | `text.rs:674-680`: `is_preview()` sanitises without the cache. `admin/editor.rs:183-186` wraps the whole preview. | — |
| C9 | **Fixed (traced)** | Copies are discarded on update, block and delete (`governance/mod.rs:1715-1717`, `:1763-1766`, `:1846`; `working.rs:481`). Pruning removes copies of missing accounts. | Info: a failure is only logged. An autosave admitted before a block can insert its copy after the discard. |
| C10 | **Fixed (traced)** | `display.rs:583-602`: `"preview": true`, `revision_id: null`. | The real id is still sent, by design. |
| C12 (fixed parts) | **Fixed on the admin surface (traced)** | `editor.rs:430-449` refuses an unpublish time at or before the publish time. The permission text is fixed (`editorial/mod.rs:53`, `:242`). | The ordering check is in the handler, not in `schedule::set` (`schedule.rs:210`), so any future caller (an API or the CLI) skips it. The 500-row pre-filter and the run-time `admin.access` check are still open. |
| C14 | **Fixed (traced)** | `admin/content.rs:465-471` shows a generic flash. `display.rs:653-666` gives `prepare_form` only the visible fields. | — |
| C15 | **Fixed (traced)** | `frontend/src/lib/composition.ts:406` blocks 0x7f–0x9f, which matches `check.rs:79-96`. | Info: `MARK_TAGS[mark]` still has no guard, but only validated data reaches it. |

---

## Part 2 — new findings

### D1 (High, traced). Unpublishing an original leaves its published translations live, and a translator can publish what the original's owner has not.

- **Where (`21bce09`):**
  - `crates/corlith-kernel/src/language/translation.rs:394-411` (`shown`) checks `View` on the *translation* only. It then reads the original with `ctx.entities.get(original.id)` (`:410`) with no access or status check. `complete()` (`:339-355`) copies every shared value of the original into the page.
  - `paths/resolve.rs:136-195` routes an alias to the item without checking the original's visibility.
  - The sitemap (`paths/resolve.rs:367-375`: `every_row().langcodes().status(true)`) and `paths/layout.rs` `language_links` list the translation by its own status.
  - `access.rs:1278-1279` (`merge_edit`): a translator sets `status` on the translation.
  - At `b1c3ee8`, `editorial/schedule.rs:622-651` `cancel_on_unpublish` cancels only rows whose `entity_id` is the original.
- **Exploit A (a takedown that does not take down):**
  1. An editor unpublishes original X for legal reasons, or to restore an embargo.
  2. X's published `fr` translation still renders for anonymous visitors at `/fr/<X alias>` and `/fr/content/<X id>`. The page carries X's shared fields: images, attachments, references and structured values.
  3. The `fr` sitemap and hreflang still advertise it.
  4. A pending publish schedule on the translation is not cancelled.
- **Exploit B (a translator publishes):**
  1. An editor creates a translation stub of an embargoed draft.
  2. A translator holds `translate_any` and `language.fr.translate`, but no edit right and no publish decision on the original. They save the translation with `published = true`.
  3. The embargoed original's shared values become public in French.
- **Fix (invariant: a version of an item is shown to a principal only if that principal may view the original):**
  - In `shown`, `translation_page`, `language_links` and the sitemap query, require `allows(principal, View, original)` before any translation is considered. For anonymous visitors this means the original is published.
  - `complete()` must never read an original the principal may not view.
  - `cancel_on_unpublish` also cancels publish schedules on `translations_of(original)`.
- **Test sketch** (`crates/corlith-kernel/tests/thirteenth_review.rs`):

```rust
#[corlith_db::test]
async fn d1_unpublished_original_hides_its_published_translations(db: Db) {
    let app = app(db).await; let ctx = app.context(); configure_fr(ctx).await; stories(ctx).await;
    let ed = editor(ctx, "ed").await;
    let x = ctx.entity_access.create(&ed, story_edit("X", true, json!({"code": "SECRET"}))).await.unwrap();
    translation::add(ctx, &ed, x.id, "fr", None, edit("FR", true, json!({}))).await.unwrap();
    let x = ctx.entities.get_raw(x.id).await.unwrap();
    ctx.entity_access.update(&ed, x.id, x.revision_id, edit("X", false, json!({"code": "SECRET"}))).await.unwrap();
    let anon = anonymous(ctx).await;
    let x = ctx.entities.get_raw(x.id).await.unwrap();
    assert!(translation::shown(ctx, &anon, &x, Some("fr")).await.unwrap().is_none());
    assert_eq!(get(&app, &format!("/fr/content/{}", x.id)).await.status(), 404);
    assert!(!get_text(&app, "/sitemap.xml").await.contains(&x.id.to_string()));
}

#[corlith_db::test]
async fn d1_translator_cannot_publish_shared_values_of_an_unpublished_original(db: Db) {
    // editor creates unpublished X + unpublished fr stub; translator (translate_any + language.fr.translate)
    // saves the stub with published=true; anonymous GET /fr/content/<X> → 404, and shown(anon,X,"fr") is None.
}
```

### D2 (High if a per-item access module is installed; traced). Access hooks and query restrictions decide on the translation row, which has its own id and no shared values.

- **Where (`21bce09`):**
  - `access.rs:845-879` `hooks_allow`: the payload's `entity` is the translation.
  - `access.rs:883-890` `restricted_visible`: `every_row`, `Ids([translation.id])`.
  - `entity/src/query.rs:636-671`: a field condition on a missing field reads as false.
  - `translation.rs:400-403`.
  - The feature's own notes admit the first half: "an access hook that denies an original by its id does not deny its translations".
- **Exploit:** a module hides staff-only items, either through `restrict_query` (`NOT audience = "staff"`, where `audience` is a shared field) or by denying `View` for an embargo list of ids.
  - On the `fr` translation `audience` is absent, so the `NOT` holds.
  - The translation's id is not on the list.
  - Anonymous visitors get `/fr/<alias>`, which `complete()` fills with the staff-only original's shared values.
  - This fails open across modules, and it applies to every access decision keyed on shared values or on the item id.
- **Assessment of "by design":** it is not by design. Under `AGENTS.md` rule 11, a reported attack is not reclassified as intended without the owner's agreement, and this one breaks the contract every access module relies on.
- **Fix (invariant: an operation on a translation is allowed only if the same operation is allowed on its original; a deny on either wins):**
  - In `allows`, `hooks_allow` and `restricted_visible`, evaluate the original as well as the translation.
  - For query restrictions, evaluate the predicate on the translation joined with its original's shared values, or AND the two rows' results.
- **Test sketch:**

```rust
#[corlith_db::test]
async fn d2_a_hook_denying_the_original_denies_its_translations(db: Db) {
    // test module: access hook denies View when entity.id == X; restrict_query adds Not(Field audience = "staff")
    // X published, audience = "staff" (shared); fr translation published
    let fr = translation_of(ctx, x.id, "fr").await;
    assert!(!ctx.entity_access.allows(&anon, Operation::View, &Target::entity(&fr)).await.unwrap());
    assert!(translation::shown(ctx, &anon, &x, Some("fr")).await.unwrap().is_none());
}
```

### D3 (Medium, traced). A translator's view right exposes an unpublished original's shared values, and field visibility of shared fields is decided on the translation.

- **Where (`21bce09`):**
  - `access.rs:297-315`: the `translator` flag grants `View` on every translation in the translator's languages, published or not.
  - `translation.rs:405-411`: `complete()` from an unchecked original.
  - `admin/src/editor.rs:207-215`: the preview reads `ctx.entities.get(original)` with no check.
  - `visible_fields` runs on the translation as stored, so a field-access hook keyed on the original's state or ownership never sees it.
- **Exploit:**
  1. An editor creates a `fr` stub of an unpublished original.
  2. A translator without `view_unpublished` opens the translation's preview, or `/fr/content/<id>` while signed in.
  3. They see every shared field of the unpublished original.
  4. A field-access hook that hides `internal_notes` from anyone who is not an editor of the original evaluates on the translation, which this translator may edit, so the field is shown.
- **Fix (invariant: a shared value is visible to a principal only through the original, under `visible_fields(principal, original)`; a per-language value is visible under `visible_fields(principal, translation)`):** `complete()` takes the principal and the original's visible set, and it fills nothing when the original is not viewable.
- **Test sketch:** a translator previews the `fr` stub of an unpublished X. `entity.fields` in the props lacks `code`, and `shown(translator, X, "fr")` either is `None` or holds no shared keys.

### D4 (Medium, traced). A translation's alias in a language can take another item's address in that language.

- **Where:**
  - `crates/corlith-paths/src/store.rs:518-552` (`21bce09`): `taken()` checks uniqueness only within one `langcode` (`:530`, `:540`).
  - `paths/mod.rs` `alias_at_in` resolves the language slot before the site-wide alias.
  - `paths/changes.rs:816-873` `apply_form` writes the `fr` slot for a translation. It needs no paths permission beyond the translation right, and `refresh_generated` writes generated aliases there too.
- **Exploit:**
  1. Item X, which the translator cannot edit, has the site-wide alias `/pricing` and no `fr` alias.
  2. Every `fr` link to X goes to `/fr/pricing`, because `address_in` falls back to X's alias. The switcher, hreflang, menus and the sitemap all use it.
  3. A translator gives *their own* item's `fr` translation the manual alias `/pricing`, and it is accepted.
  4. `/fr/pricing` now serves the translator's page wherever the site links to X in French: phishing or defacement in one language.
  5. A generated `fr` alias can collide the same way by accident. Language aliases are resolved first, so they also shadow manual redirects.
- **Fix (invariant: one path names one item across the site-wide slot and the slot of every language):**
  - When writing a language slot, `taken()` also checks `NO_LANGUAGE`.
  - When writing `NO_LANGUAGE`, it also checks every language slot.
  - Alternatively, a language-slot alias may only reuse a path that the same item holds site-wide.
- **Test sketch:**

```rust
#[corlith_db::test]
async fn d4_a_translation_alias_cannot_take_another_items_address(db: Db) {
    // X: alias "/pricing" (und). Y: fr translation owned by translator; apply_form manual alias "/pricing"
    // → Err(Validation "path.alias") or a suffixed "/pricing-2"
    assert_eq!(ctx.paths.alias_at_in("/pricing", "fr").await.unwrap().map(|a| a.entity_id), Some(x.id));
}
```

### D5 (Medium, traced). Creating a translation ignores the original's per-item Update hooks.

- **Where:** `access.rs:1056-1072` (`21bce09`).
  - `grants.permitted(Update, original)` consults roles only.
  - The hook check is `hooks_allow(Create, Target::new_entity(type, bundle))`, which carries no item identity.
- **Exploit:** a "legal hold" or locking module denies `Update` on item X. An `edit_any` holder, or any `fr` translator, can still add a published `fr` translation of X. It renders under X's identity and address at `/fr/…`, and after D1 it survives X's takedown.
- **Fix (invariant: adding a version of an item is an update of that item):** require `self.allows(principal, Update, &Target::entity(&original))`, with hooks consulted for the original. Alternatively, add a `Translate` operation that hooks receive with the original entity. Do the same for translation *updates* (see D2).
- **Test sketch:** register a hook that denies `Update` on X's id. Then `translation::add(&translator, x.id, "fr", …)` returns `AccessDenied`.

### D6 (Medium, precondition: a theme whose running manifest is unreadable; traced). A package's kind can change while its record keeps the old kind. A plugin recorded as a theme keeps the anonymous page cache on while its hooks run.

- **Where (`b690ff6`):**
  - `crates/corlith-kernel/src/plugins.rs:150-158`: `code_ids` is built from `PluginRecord.kind`. `any_installed()` (`:518`) uses it, and `pages.rs:391` `bypass_reason` turns the page cache off only when `any_installed()` is true.
  - `crates/corlith-plugin/src/manager.rs:1977-1986`: "one id is one kind for ever" is checked as `if let Ok(old) = self.read_manifest(previous)`. If the running manifest is missing or does not parse, the check is skipped (it fails open), and the upgrade is staged with the reason "running manifest is unreadable" (`:2149`).
  - `approve` (`:2869`) and `activate`, rollback and recover (`:3958`) write `kind: record.kind`, the old kind. Only a direct upgrade (`:2185`) and a new install (`:2109`) take `package.manifest.kind`.
  - `theme_files` (`:4129`) decides by `manifest.is_theme()`. The code now has two sources of truth for a package's kind.
  - **Race:** the kind check runs under the first state lock. The lock is dropped to compile (`:1995`), and `previous` is read again at `:2001` without re-checking the kind. Two concurrent installs of the same new id as different kinds can both pass.
- **Exploit:**
  1. Theme `t` is installed. Its running manifest becomes unreadable: tampering on disk, a failed write, or a stricter manifest parser after a core upgrade.
  2. The same publisher ships `t` 2.0 as a plugin with a `page.props`, menu-link or display hook. It is staged, and an administrator approves it.
  3. The record still says `Theme`, so `any_installed()` is false and the anonymous page cache stays on.
  4. The plugin's per-request output (for example, anything it derives from `visitor:read` or from the request) is cached and served to other anonymous visitors, unless it subscribes to one of the read hooks `bypass_reason` scans for.
- **Fix (invariant: a record's kind equals the running manifest's kind at every record write; a mismatch is treated as code):**
  - Set `kind` from `package.manifest.kind` in `approve` and `activate`.
  - When the old manifest is unreadable, compare against `previous.kind`, so the check fails closed.
  - Check the kind again after re-locking.
  - `set_ids` and `any_installed` treat any record whose stored manifest is a plugin as code.
- **Test sketch:**

```rust
#[corlith_db::test]
async fn d6_approving_a_kind_change_never_keeps_the_page_cache_on(db: Db) {
    // install + enable theme `t`; remove <plugins>/t/<v>/plugin.toml
    // install plugin `t` 2.0 with a page.props hook → staged (or refused: preferred)
    // approve
    assert!(ctx.plugins.any_installed());
    assert!(ctx.pages.bypass_reason(&anonymous(ctx).await).is_some());
    assert_eq!(state(ctx).plugins[&id("t")].kind, PackageKind::Plugin);
}
```

### D7 (Low-Medium, traced). The writer rule's "already referenced" exemption covers hidden fields, so an editor can copy a hidden-field file into a visible field (this bypasses C4).

- **Where:** `crates/corlith-media/src/hooks.rs:196-199` (`ebaab86`).
  - `before` collects file references from *every* field of `original`, hidden ones and compositions included.
  - Then `:224-226`: `already = before.contains(id) && Permanent` skips `may_newly_reference`.
- **Exploit:**
  1. `scan`, a private image, is in a field hidden from editors. The editor knows its id F, from an old page, an export, or a time when the field was visible.
  2. The editor saves `image: {file_id: F}`, or a composition image part naming F, in a visible field. The writer rule passes.
  3. `sync_references` records F under `image`. `may_view` now allows anyone who may view the item, which means anonymous visitors once it is published.
  4. The draft check passes the same way. The preview hides F (`previewable`), but the real save exposes it.
- **Fix (invariant: an existing reference authorises its file only in the same field, and only in a field visible to the writer):** make `before` a set of `(field, id)` pairs restricted to the writer's visible fields, mirroring `hook_introduced`'s per-field `known`. The kernel passes the writer's hidden set in the payload.
- **Test sketch:**

```rust
#[corlith_db::test]
async fn d7_a_hidden_fields_file_cannot_be_moved_into_a_visible_field(db: Db) {
    let ctx = app(db).await.context().clone(); stories(&ctx).await; hide(&ctx, &["scan"]);
    let admin = administrator(&ctx, "hr").await; let editor = writer(&ctx, "ed").await;
    let f = upload(&ctx, &admin, Visibility::Private).await;
    let item = ctx.entity_access.create(&admin, name("content"), name("story"),
        edit("S", true, json!({"scan": {"file_id": f.id}}))).await.unwrap();
    let r = ctx.entity_access.update(&editor, item.id, item.revision_id,
        edit("S", true, json!({"image": {"file_id": f.id}}))).await;
    assert!(refused_on(&r, "fields.image"));
    assert!(!ctx.media.may_view(&ctx, &principal(&ctx, None).await, &f).await.unwrap());
}
```

### D8 (Low-Medium, traced). Corlith's focus-outline and reduced-motion protections lose to theme rules.

- **Where (`b690ff6`):**
  - **Root not covered:** `frontend/src/styles/app.css:418-428` applies reduced motion to `.corlith-site *`, `::before` and `::after`. Those are descendants only, never the themed root itself. `html`, `body` and `:root` all map to `.corlith-themed` (`css.rs:1533-1557`).
  - **`all` not protected:** `all` is allowed (`css.rs:64`) but is not in `PROTECTED_PROPERTIES` (`css.rs:372-377`), which is matched by name prefix (`:1354-1356`). `all` resets `outline` and every `animation-*` and `transition-*` longhand.
  - **Order decides ties:** Corlith's protective rules are unlayered (`app.css:272-275`, `:420-426`), so they win only by specificity and order. Theme sheets are linked after Corlith's own.
  - **Unprotected offset:** `outline-offset` is not `!important` (`app.css:274`).
- **Payloads, which pass the filter by reading:**

```css
@keyframes theme-spin { to { transform: rotate(360deg) } }
html { animation: theme-spin .5s linear infinite }       /* the whole page spins under reduced motion */
html * { all: inherit !important }                       /* (0,1,0) tie, later wins: every element inherits it */
:root :focus-visible { all: unset !important }           /* (0,2,0) tie with Corlith's rule: no focus ring */
a:focus-visible { outline-offset: -999px }               /* explicitly allowed by a test at css.rs:2272 */
```

- **Impact:** an accessibility guarantee that `ARCHITECTURE.md` and the comments in `app.css` make ("always win") is broken. It is a safety issue for vestibular disorders and a WCAG 2.4.7 failure. It discloses no data.
- **Fix (invariant: Corlith's protective declarations are in a cascade layer a theme cannot reach):**
  - Put them in `@layer corlith.protect`. Important declarations in a layer beat every unlayered important declaration, and themes cannot declare `@layer` (`css.rs:2028`).
  - Include the root: `.corlith-site, .corlith-site *, …`.
  - Make `outline-offset` important in that layer.
  - Refuse `all` with `!important`.
- **Test sketch:**

```rust
#[test] fn d8_protections_cannot_be_reset() {
    assert!(filter(b":root :focus-visible{all:unset!important}", &local).is_err());
    assert!(filter(b"a{all:inherit!important}", &local).is_err());
}
// and a frontend test: the computed `animation-duration` of `.corlith-themed` under reduced motion is 0.01ms.
```

### D9 (Low, traced). Theme fonts render the credential pages, and a theme font may take a system family's name.

- **Where (`b690ff6`):**
  - `crates/corlith-theme/src/settings.rs:234-276`: the token stylesheet, including the theme's `@font-face` rules, is linked on `Auth/*` pages (`kernel/src/themes/mod.rs:578-601`).
  - Fonts are checked only by their 4-byte magic number (`compile.rs:209-216`).
  - `is_family` (`spec.rs:265-273`) accepts `Arial`, `Segoe UI`, `Cascadia Code` and similar. Corlith's own stacks fall back to these names (`tokens.css:6`, `spec.rs:115-123`).
- **Exploit:**
  - A theme font whose GSUB ligatures or glyph substitutions rewrite chosen words can change what the sign-in, reset and verification pages *say*, or blank out a warning. No CSS rule is involved.
  - Naming the font after a system family makes it replace that family in Corlith's own stacks while the token sheet is loaded.
  - The browser's font parser is also exposed to theme bytes on credential pages.
- **Fix (invariant: credential pages use only Corlith's fonts and styles):**
  - On `PageKind::Account`, emit a token sheet with colours and the generic stacks only, with no `@font-face`.
  - Emit `@font-face` under namespaced families (`corlith-<theme>-<n>`) so a theme font can never shadow a system name.
  - Optionally, check fonts structurally with an OTS-style sanitiser.
- **Test sketch:** the token stylesheet for an Account page contains no `@font-face`. A spec with `family = "Cascadia Code"` fails validation, or is emitted under a namespaced name.

### D10 (Low, traced). `placements.administer` is not restricted, but it controls the chrome on every public page, the sign-in pages included.

- **Where:** `kernel/src/themes/mod.rs:130-140` (`b690ff6`). `themes.administer` is `.restricted()`; `placements.administer` is not. Pieces reach `Auth/*` through `theme.pieces` (`shared.rs:134-151`).
- **Exploit:** a holder places 2000 characters of text, or a plugin piece's `https://` links, on the sign-in page. For example: "Your session expired — sign in at https://…".
- **Fix:** mark the permission restricted, and exclude the `account` page kind from placements unless a restricted permission allows it.
- **Test sketch:** granting `placements.administer` goes through the restricted-grant flow. A placement with empty `page_kinds` is not resolved on `Auth/Login`.

### D11 (Low, traced). A schedule binds to the revision current when the request arrives, not to the revision its author saw (C6 residual).

- **Where (`ebaab86`):** `ScheduleInput` carries no revision (`admin/editor.rs:389-396`). `save_schedule` binds to `get_raw(id).revision_id` (`:454-466`), and `schedule::set` stores `stored.revision_id` (`schedule.rs:263`).
- **Exploit:**
  1. A opens the edit page at revision R1.
  2. B saves R2 with embargoed text.
  3. A clicks "Save schedule". The row binds to R2, which A never saw, and it publishes at the due time, audited as A's decision.
- **Fix:** the form posts the `revision_id` it rendered. `set` refuses with a 422 ("changed since you opened it") unless the stored revision equals it.
- **Test sketch:** load the schedule props; B saves; A posts with the old `revision_id`; expect a 422 and no row whose `base_revision` is R2.

### D12 (Low; depends on clock skew; traced). The schedule's history walk trusts application-clock ordering.

- **Where:** `schedule.rs:565-572` (`ebaab86`) walks `revisions()` newest first and stops at `base`. The order is `created_at DESC, id DESC` (`entity/src/entity.rs:78-79`), and `created_at` comes from the saving instance's clock.
- **Exploit:** two instances have skewed clocks, or one steps backwards. B's revision R2, written on a lagging instance, sorts below the base R1. The walk sees nothing newer, and B's content is published.
- **Fix:** require `stored.revision_id == base_revision`. In an `entity.updated` handler, re-bind pending rows with a compare-and-swap when the scheduler's own save follows the base. Alternatively, order by a sequence the database assigns.
- **Test sketch:** schedule at R1; insert another user's revision with `created_at = R1.created_at - 10s` and make it current through raw storage; run the due schedules; the row is `skipped`.

### D13 (Low, traced). An unpublish schedule taken over after a crash re-unpublishes over a manual republish (C6 residual).

- **Where:** `schedule.rs:495-497` and `:686-706` (`ebaab86`).
  - The history check (`unconfirmed_change`) covers publish rows only.
  - `finish` is not in the save's transaction.
  - `finish` matches `state = 'running'`, so two runners can both write and both audit.
- **Fix:**
  - Record `done` in the same transaction as the save.
  - Apply the same "a manual change after the base cancels the row" rule to unpublish rows, so a manual republish cancels a pending unpublish.
- **Test sketch:**
  1. Schedule an unpublish.
  2. Claim the row and perform it, without `finish`.
  3. Republish manually.
  4. Expire the lease and run due again.
  5. Expect the item to stay published.

### D14 (Low, traced). Revert ignores the entry-form offer (C3 residual).

- **Where:** `access.rs:987-1005` and `entity/src/service.rs:669-708` (`ebaab86`). `revert_keeping` keeps only `hidden`. A field that is visible but not offered to this principal is rewritten: one removed by `prepare_form` or by form configuration. The form (`apply_offer`) and the API (422) both refuse that write.
- **Fix:** `keep = hidden ∪ (bundle fields − offer.fields())`.
- **Test sketch:** the form configuration omits `seo_notes` for editors. The admin saves v1 and then v2. An editor reverts to v1. `seo_notes` is still v2.

### D15 (Low, traced). Unauthenticated requests can force repeated full theme compiles.

- **Where (`b690ff6`):**
  - `kernel/src/themes/serve.rs:77-81` and `:98-101`: an unknown fingerprint for any running theme calls `compiled()`/`applied()`.
  - `themes/mod.rs:73`: `MAX_COMPILED = 4`.
  - `:326`: I/O errors and digest failures are never stored in `failures`, so a broken active theme is re-read on every page view (`:487`).
  - There is no single-flight: concurrent cold requests each compile.
- **Exploit:** with five or more enabled themes, rotating `/theme-assets/<id>/0000000000000000/x.css` recompiles on each request. Each compile reads and hashes up to 16 MiB and runs the filter on a blocking thread.
- **Fix:**
  - Compile on a miss only when the fingerprint matches the current identity.
  - Return 404 without compiling for a theme that is neither the site's nor previewed.
  - Cache every kind of failure with a TTL, and single-flight compiles per identity.
- **Test sketch:** 6 running themes and 50 rotating misses compile at most 6 times. A corrupted active theme compiles once over 10 page views.

### D16 (Low, traced). Theme files stay served after the theme is disabled, uninstalled or its signer revoked.

- **Where:** `themes/mod.rs:396-409` (`file`, `tokens_file`) look only in the in-memory LRU and never compare with `running_identity(id)` (`b690ff6`).
- **Effect:** a theme disabled for a hostile SVG or font keeps serving until it is evicted or the process restarts, on every instance. The sandbox CSP and `nosniff` on assets limit the impact.
- **Fix:** require `entry.identity == running_identity(id)`, or purge the LRU on every plugin state change.
- **Test sketch:** fetch an asset (200); disable the theme; the same URL is 404.

### D17 (Low, traced). The site's theme choice outlives the package, so a reinstalled or pre-named id goes live without `theme.activate`.

- **Where (`b690ff6`):**
  - Nothing clears `theme.site` on disable or uninstall; its only writer is `themes/changes.rs:67`.
  - `DocumentSchema` (`themes/mod.rs:640-645`) imports a `theme.site` naming any well-formed id.
- **Exploit:** a plugin administrator later installs id `x`, from any publisher, "to preview" it. It is live at once, with the stored `theme.settings.x`, and no activation audit entry is written.
- **Fix:**
  - Bind `SiteTheme` to `id@publisher-key`.
  - Show the built-in look when the bound identity no longer matches.
  - Refuse imports that name a theme that is not running.
- **Test sketch:**
  1. `use_theme(t)`.
  2. Uninstall `t`.
  3. Install a `t` signed by another key.
  4. `prop()` is the built-in look.

### D18 (Low, traced). Error pages resolve every placement on every request, uncached.

- **Where:** `themes/placements.rs:357-358` (`b690ff6`). On `PageKind::Error`, up to 100 placements are computed per request: content pieces, menus, terms and plugin hook calls in series.
- **Exploit:** an anonymous flood of unknown URLs amplifies into rendering work and plugin calls.
- **Fix:** cache error-page pieces under a key built from the set of matching placements, and bound concurrent plugin piece calls.
- **Test sketch:** 100 distinct 404 paths with no path conditions run `compute` at most once.

### D19 (Low, traced). Removing a language by config import does not retire its `language.<code>.translate` grants.

- **Where:** `save_settings` revokes them (`language/mod.rs:566-581`), but `import_config` (`governance/mod.rs:2497-2598`) does not (`21bce09`). If the language is added again later, its former translators are silently restored.
- **Fix:** in the import, compute the removed codes and call `revoke_retired` under the same lock.
- **Test sketch:** import a configuration without `fr`; no role holds `language.fr.translate`.

### D20 (Low, traced). `Vary` follows what chose the language, not the settings.

- **Where:** `pages.rs:445` (`21bce09`). With `accept_language` on and the header absent or unmatched, the source is `Default`, so the page carries no `Vary: Accept-Language`. Domain resolution never sends `Vary: Host`.
- **Effect:** a shared cache or CDN stores the site-language page unvaried and serves it to every language. That is language confusion, not a data leak. The internal page cache is safe, because its key includes the code.
- **Fix:** while `resolution.accept_language` is on, every page declares `header:accept-language`.
- **Test sketch:** with `accept_language` on, `GET /about` without the header has a `Vary` containing `accept-language`.

### D21 (Low, traced). Translation state is not written with the translation.

- **Where (`21bce09`):**
  - `source` is never validated (`admin/translations.rs:210`, `translation.rs:628`). It goes into `source_langcode`, a 12-character text column: PostgreSQL and MySQL error after the translation has committed, and SQLite stores any string.
  - `record()` runs after the create (`translation.rs:633`).
  - `forget()` runs after commit, and its errors are only logged (`:264-282`), which leaves orphan state rows.
- **Fix:**
  - `source` must be the original's language or the language of an existing translation.
  - Write the state in the save's transaction.
- **Test sketch:** adding a translation with `source = "x".repeat(40)` is a 422, and no translation row exists afterwards.

### D22 (Low, suspected race). Orphan translations.

- **Where:** `translation_of` has no foreign key (`entity/src/schema.rs`, `0002_translations`). The original's existence is checked outside any lock (`service.rs` `language_errors`), and the delete plan reads the translations before deleting (`:442-452`).
- **Effect:** a translation created concurrently with its original's delete points at nothing. Its language can then never be removed, and the API still serves it by id. A translation created while `save_settings` removes its language is the same, because that path is not under the gate lock.
- **Fix:** use `ON DELETE CASCADE` where the backend supports it, or lock the original's row during the translation insert. Take the gate lock in `save_settings`.
- **Test sketch:** delete X and add X's `fr` translation concurrently; afterwards, no translation row references X.

### D23 (Low, suspected). A translation's owner goes stale when the original's owner changes.

- **Where:** the owner is copied at creation (`access.rs:1091`, `21bce09`). Plugins can change the original's `owner_id` (`host.rs:331`).
- **Effect:** the former owner keeps `edit_own`, `delete_own` and `translate_own` on every translation, including publishing them (D1-B).
- **Fix:** decide "own" on a translation by the original's current owner.
- **Test sketch:** change X's owner from A to B; A's update of X's `fr` translation is refused.

### D24 (Low, traced). The accent token, which colours the focus ring, is never checked for contrast against the background, on credential pages included.

- **Where:** `settings.rs:26-33` `TEXT_PAIRS` checks `accent` only against `accent_text`. The focus ring is `var(--corlith-accent)` (`app.css:273`), and the token sheet is loaded on `Auth/*` (`b690ff6`).
- **Effect:** `accent = background = #ffffff` gives a white-on-white focus ring on the sign-in page.
- **Fix:** add non-text pairs (3:1) for `accent`/`background` and `accent`/`surface`, checked in both `ThemeSpec::validate` and `ThemeSettings::validate`.
- **Test sketch:** `contrast_problems(&Tokens { accent: "#ffffff", background: "#ffffff", .. })` is not empty.

### D25 (Low, latent, traced). A root selector followed by `~` or `+` reaches siblings of the themed root.

- **Where:** `css.rs:1444-1503` (`b690ff6`). After a `Compound::Root`, `first` is false, so any combinator is accepted. `html ~ *` becomes `.corlith-themed ~ *`.
- **Effect:** today the shell is the only child of `#app`, so this matches nothing. A future portal, toolbar or consent banner placed beside it would be styled by the theme. The property test (`:2347-2356`) checks only `starts_with`, so it cannot catch this.
- **Fix:** after a root compound, allow only the descendant combinator or `>`. Change the property test to "every subject is a descendant-or-self of the scope".
- **Test sketch:** `filter("html ~ *{color:red}")`, `filter("body + div{…}")` and `filter(":root~*{…}")` are all errors.

### D26 (Low, traced). File-metadata oracle through the writer rule, now free of side effects via autosave.

- **Where:** `media/src/hooks.rs:139-165` (`ebaab86`). After "belongs to someone else", the writer rule still reports the exact MIME type and the size and dimension thresholds. It also tells a missing file from one the writer may not use. Autosave (`working::save`) returns these errors without writing anything.
- **Fix:** when `may_newly_reference` fails, give one generic message: "references a file that does not exist".
- **Test sketch:** an autosave naming another account's private PDF in an image field gets exactly the "does not exist" message.

### Info

- **D27 (traced).** Plugin `validate` subscribers now receive unsaved drafts (`"draft": true`) on every autosave, every edit-form GET (`usable`, run up to twice) and every preview poll (`entity/src/service.rs:989-1006`, `:1072`). This is the read-side twin of C10. Document it in the hook table, and consider delivering drafts only on autosave.
- **D28 (traced).** Themes may use `position: fixed`, `z-index`, `pointer-events`, `opacity` and `content` with `!important` inside the themed root. A theme can therefore:
  - hide the preview notice and its "End preview" button (`SiteShell.tsx:118`);
  - hide the "unsaved draft" notice on `Site/Preview`, which is themed although it lives under `/admin/content/…/preview` (`themes/mod.rs:572-576`);
  - turn the Log out button into an invisible full-page click target.

  It cannot add links, markup or another origin. Render Corlith's notices outside `.corlith-themed`, or protect them in the D8 layer.
- **D29 (traced).** `token_stylesheet` writes `font.family` and `font_stack(name)` without escaping (`settings.rs:222-225`, `:271-272`). Today this is safe only because of upstream validation. Assert `is_family`, or `css::quote` at output.
- **D30 (traced; one link suspected).**
  - The frontend sends every component it does not recognise to `SiteLayout` and treats it as an `error` page, which gets the theme's stylesheets. The server gives such components no stylesheets. A future credential page outside `Auth/` would be themed after a client-side visit.
  - Error renders on token URLs (`/reset-password?token=…` when reset is off) are themed while `page.url` holds the token. The only reachable sink is the theme's own same-origin files.

  Map unknown components, and errors on `Auth` routes, to `account`.
- **D31 (traced).** Theme upgrade review (`spec.rs:476-505`, `added_since`) covers declarations only. New SVGs and images, and changed stylesheet bytes, go live from the pinned key without review. The documentation presents "adds a stylesheet → waits for review" as a control. Say exactly what is reviewed.
- **D32 (traced).**
  - The `theme` prop tells anonymous visitors the theme id and version.
  - Plugin piece hooks holding `visitor:read` get the `PrincipalClass` (`invoker.rs:197-210`), which qualifies the "plugin pieces never see the viewer" claim.
- **D33 (traced).** Translation miscellany:
  - `overview` reveals that a hidden translation exists (`translation.rs:586`, `:594`).
  - The API still serves translations in a disabled language by id.
  - Domain resolution ignores HTTP/2 `:authority`.
  - A new prefix silently shadows existing aliases such as `/blog/…`; only `languages.administer` can set one.
  - `resolve` reads the settings on every request and logs once per request during a database outage.
- **D34 (traced). C-fix residuals:**
  - C3: the revert's hidden set is computed with no compare-and-swap against the reload.
  - C4: no per-request cache, and signed style URLs outlive access changes.
  - C9: an autosave admitted before a block can insert after the discard.
  - C12: the ordering check is handler-only.
  - C7: reference-index rows keep pointing at deleted ids.
  - Copies that fail `usable` still count toward the 25-copy cap.
  - Drafts no longer claim temporary files, so garbage collection can drop an upload that only a working copy names. This is a UX issue.

---

## Part 3 — what holds (traced)

### Translations (`21bce09`)

- **Prefixes.**
  - `from_prefix` (`resolve.rs:212-241`) strips exactly one segment, by an exact lower-case match. `/FR/` and `/%66r/` are not stripped.
  - `/fr//x` and `/fr/\x` are refused. `/fr/fr/x` routes as `/fr/x`, which reaches the alias lookup or a 404.
  - A prefix cannot be a reserved segment (`language/mod.rs:520-535`), on save or on import.
- **Guards.** The language layer is the outermost service (`app.rs:577-584`). Sessions, CSRF, the body limit, `apply_preference`, the API and the rate limits all see the stripped path, and no path-keyed guard sits outside it.
- **Caches and `Host`.**
  - The page, layout and menu caches key on the language code (`pages.rs:483`).
  - Signed-in pages are never cached, so the account's own language choice never is either.
  - `Host` only chooses among exact configured domains (`resolve.rs:196-204`). Canonical and sitemap URLs use the configured base URL, not `Host`.
- **`Accept-Language`.** At most 512 bytes and 16 ranges, with strict q-values. Only enabled languages are chosen.
- **Injection.**
  - Codes are lower-case BCP 47, at most 12 characters of `[a-z0-9-]` (`code.rs:20-65`). Prefixes are `[a-z0-9-]`. Domains are validated. Names are plain text, with no bidi or control characters.
  - `<html lang>` is escaped and `dir` is a constant (`inertia/mod.rs:486-497`).
  - The frontend has no `dangerouslySetInnerHTML`, and `language` is an owned shared-prop key.
- **Shared fields and author rules.**
  - `check_entity` refuses a shared value on a translation, and `complete()` overwrites shared keys.
  - `translation_of` and `langcode` cannot change.
  - Create and update go through `as_author`, so the format permission, the media writer rule and `hook_introduced` apply.
  - Hidden fields are kept on update, `revert_keeping` and `update_many`, and dropped on add.
- **Integrity and lifecycle.**
  - A unique index on `(translation_of, langcode)` stops duplicates.
  - Default queries read originals only.
  - Deleting an original cascades through the same `predelete` plan, with the cascade cap. Deleting a translation never reaches its original.
  - A language that still has content cannot be removed, on save or on import.
  - Scheduled runs re-check the scheduler's current rights.

### Themes (`b690ff6`)

- **No code.**
  - The manifest refuses capabilities, hooks, routes, permissions, config, dependencies and `security_critical` in a theme, and refuses a `[theme]` table in a plugin (`manifest.rs:388-411`).
  - A component in a theme is refused (`package.rs:311`).
  - `compile_checked` returns `None`, and `Invoker::code()` errors.
- **The CSS filter.**
  - **Functions:** allow-listed. `attr`, `image-set`, `-webkit-image-set`, `image`, `cross-fade`, `element`, `paint`, `src`, `env` and `expression` are all absent.
  - **URLs:** both `url()` forms resolve to package files only. `resolve_path` refuses `: ? # \ % space` and a leading `/`, and does not let `..` climb out of the package (`compile.rs:109-135`). Only images and fonts can be referenced, so no application route and no query string is reachable.
  - **At-rules:** `@import`, `@font-face`, `@namespace`, `@layer`, `@scope` and `@container` are refused. Only `@media`, `@supports` and `@keyframes theme-*` are allowed, and `@charset` is dropped.
  - **Custom properties:** they are checked like any other value, so `--x:url(https://…)` is refused.
  - **Attribute selectors:** allow-listed, with no `value`, `name`, `type` or `href`.
  - **Rebuilt output:** identifiers are plain ASCII, and strings are re-escaped, including `< > & " \`, control characters and U+2028/2029.
  - **Comments and markup:** comments become whitespace. `<!--`, `-->`, `/*` and `</` are refused in the output.
  - **Nesting:** neither nesting nor `&` is allowed.
- **Serving.**
  - Assets are looked up in an exact map, never by filesystem path. `is_plain_path` refuses `..`, `\`, `%`, `:`, NUL and leading dots.
  - Fingerprints are 16 hex characters. Extensions are allow-listed and the content is sniffed. SVGs pass a strict check.
  - Responses carry `nosniff`, `default-src 'none'; sandbox` and CORP `same-origin`.
  - Archives with case-insensitive name collisions are refused. Size limits: 2 MiB per file, 256 files, 16 MiB in all.
- **The CSP** is unchanged by this commit. Production allows `style-src 'self'`.
- **Tokens and settings.**
  - Colours are `#rrggbb`, checked again at output.
  - Fonts are declared families or fixed stacks only. The weight is a u16 from 100 to 900, the style an enum, and classes are machine names.
  - Imports are validated again on apply.
  - The logo must be a public raster image, on save and again at render, so no private file is exposed.
- **Credential pages and the admin.**
  - Theme stylesheets are never linked on `Auth/*` (`vocabulary.rs:188-190`, `themes/mod.rs:596`, `theme.ts` `wantedStyles`).
  - Neither the admin nor `/plugins/` is themed.
  - `AdminLayout` removes leftover links.
  - The fonts and colours that do reach credential pages are D9 and D24.
- **Preview.**
  - It needs `themes.administer`, checked again on every request, and a running theme that compiles.
  - It is scoped to one session, so it cannot be forced on another user.
  - It never reaches the page cache.
  - Its routes are POST and DELETE under the CSRF-checked admin router.
- **Activation and settings** go through the governance lock with an audit record. A failed compile falls back to the built-in look.
- **Pieces.**
  - Conditions are evaluated on the server.
  - Content pieces use `entity_access.load(View)` and `present`, which means `visible_fields`.
  - Terms and menus are resolved per principal.
  - The anonymous pieces cache is used only when `bypass_reason` is `None`, and its keys carry the epoch.
  - Plugin replies are strictly shaped (`check_plugin_reply`: at most 20 items, no `<` or control characters, local or `https` links). They receive the path only, never the query, so reset and verify tokens never reach plugins. They are never shared across viewers.
- **The `theme` prop** is an owned key that plugins cannot set, and page handlers' `theme` keys are dropped.
- **Themes-only installs keep the page cache on safely**, apart from D6.

---

## Go / no-go

**(a) Installing a theme from an untrusted author: conditional go.**

- **What holds:** no script, no fetch to another origin or to an application route, no data reads, no CSP change, and no stylesheets on credential pages or the admin. All hold by reading.
- **Before calling credential pages "unrestyled":** fix D9 (theme fonts on account pages) and D24 (focus contrast).
- **Before relying on the accessibility guarantees:** fix D8.
- **Before letting an untrusted publisher reuse an id, or approving upgrades whose running manifest is unreadable:** fix D6 (kind recorded from the old record). Until then, refuse any upgrade whose old manifest is unreadable.
- D15–D17 can follow.

**(b) Multilingual sites with translators who are not editors: no-go.**

- D1: a translator can publish an unpublished original's shared values, and a takedown does not take down translations.
- D3: translators see unpublished originals' shared values.
- D4: an alias hijack in a language.
- D5: lock and hold hooks are bypassed.
- D2 is a no-go on any site with a per-item or query-restricting access module.
- Fix the one invariant behind D1, D2, D3, D5 and D23 (a translation is visible, editable and completed only where its original is, for the same principal), then D4.

**(c) Field access as a confidentiality boundary after the C-fixes: no-go, narrowly.**

- **What holds:** C1, C3 (for hidden fields) and C4 (for direct access).
- **What still discloses:**
  - D7 moves a hidden-field file into a visible field and serves it to anyone who may view the item.
  - On multilingual sites, D3 decides shared-field visibility on the translation.
- **Go:** after D7 for single-language sites, after D7 and D3 for multilingual ones.
- D14 (writes to non-offered fields on revert) and D26 (metadata oracle) should follow.

**(d) Scheduled publishing for embargoes: conditional go.**

- **Go conditions:** single-language sites with synchronised clocks, where only accounts trusted with the embargo may edit scheduled items.
- **What holds:** binding to a base revision, cancel-on-unpublish across every save path, and fail-closed legacy rows.
- **Before relying on it:**
  - D11: bind to the revision the scheduler saw.
  - D12: no reliance on clock ordering.
  - D13: an atomic `finish` and unpublish symmetry.
- **No-go with translations:** schedules and cancels never cover translations, and a published translation survives its original's takedown (D1).

---

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| D1 | Unpublished original's translations stay live; translator publishes original's shared values | High | fix written, awaiting independent verification |
| D2 | Access hooks / query restrictions decide on the translation row | High (conditional) | fix written, awaiting independent verification |
| D3 | Translator view and preview expose unpublished original's shared values; shared-field visibility decided on translation | Medium | fix written, awaiting independent verification |
| D4 | Language-slot alias takes another item's address | Medium | fix written, awaiting independent verification |
| D5 | Translation create ignores original's per-item Update hooks | Medium | fix written, awaiting independent verification |
| D6 | Package kind can change while the record keeps the old kind; plugin recorded as theme keeps page cache on | Medium (precondition) | fix written, awaiting independent verification |
| D7 | Writer-rule exemption covers hidden fields; file moved into visible field (bypasses C4) | Low-Medium | fix written, awaiting independent verification |
| D8 | `all: …!important` and the root element beat focus and reduced-motion protections | Low-Medium | fix written, awaiting independent verification |
| D9 | Theme fonts on credential pages; system-name shadowing | Low | fix written, awaiting independent verification |
| D10 | `placements.administer` unrestricted, reaches sign-in chrome | Low | fix written, awaiting independent verification |
| D11 | Schedule binds at request time, not to the revision seen | Low | fix written, awaiting independent verification |
| D12 | Schedule history walk trusts app clocks | Low | fix written, awaiting independent verification |
| D13 | Unpublish takeover overrides manual republish; `finish` not atomic | Low | fix written, awaiting independent verification |
| D14 | Revert writes visible but non-offered fields | Low | fix written, awaiting independent verification |
| D15 | Unauthenticated compile amplification | Low | fix written, awaiting independent verification |
| D16 | Theme files served after disable | Low | fix written, awaiting independent verification |
| D17 | Site theme choice outlives the package | Low | fix written, awaiting independent verification |
| D18 | Error pages compute placements uncached | Low | open |
| D19 | Language removal by import keeps translate grants | Low | fix written, awaiting independent verification |
| D20 | `Vary` follows source, not settings | Low | fix written, awaiting independent verification |
| D21 | Translation state written outside the save; `source` unvalidated | Low | part fixed (source checked), state write open |
| D22 | Orphan translations (race) | Low (suspected) | open |
| D23 | Stale translation owner | Low (suspected) | fix written, awaiting independent verification |
| D24 | Accent / background contrast unchecked (focus ring) | Low | fix written, awaiting independent verification |
| D25 | Root + sibling combinator escapes scope (latent) | Low | fix written, awaiting independent verification |
| D26 | Writer-rule metadata oracle via autosave | Low | open |
| D27–D34 | See Info | Info | open |

Twelfth-review items:

- **Fixed (by reading):** C1, C2, C7, C8, C9, C10, C14, C15, and C12 (the parts fixed).
- **Fixed for the reported path:**
  - C3: residual D14.
  - C4: bypass D7.
  - C5: the per-process lock remains (documented).
- **Partly fixed:** C6 (D11, D12, D13, and translations under D1).

## To run when the machine allows

Use a separate target directory, `CARGO_TARGET_DIR=target/agents/review13`, and run each database-backed test on every backend.

```
cargo test -p corlith-kernel --test twelfth_review --test translations --test editorial --test composition
cargo test -p corlith-admin  --test twelfth_review --test translations --test themes --test placements
cargo test -p corlith-entity --test translations
cargo test -p corlith-theme
cargo test -p corlith-plugin --test themes
npm --prefix frontend test
cargo xtask e2e     # translations.spec.ts, themes.spec.ts, placements.spec.ts
```

**Mutation checks** (rule 11). Revert each guard alone and confirm its test fails:

- `EntityAccess::check_draft` → `Ok(())`;
- `previewable` → keep every file;
- the `visible_fields` check in `media.may_view`;
- `revert_keeping`'s hidden merge;
- `update_many`'s compare-and-swap → plain update;
- `unconfirmed_change` → `Ok(None)`;
- `cancel_on_unpublish` unregistered;
- `check_entity`'s shared-value refusal on translations;
- `PROTECTED_PROPERTIES` emptied;
- `resolve_path` → accept any string;
- the manifest's theme-capability refusal;
- `bypass_reason` ignoring `any_installed`.

**Exploit tests to write first:** D1, D2, D7, D4, D6, D5, then D3, D8 and D11.
