# Eleventh-pass security review — 2026-12-14

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading the tree at `9a6703f`, either the working copy or `git show 9a6703f:<path>`. A stabilising agent was making small test and spec fixes on top, and those were ignored. The reviewer wrote none of this code.

**Scope.** Everything added in `9a6703f` ("WIP: web API, display layer, taxonomy, tenth-review fixes"):

1. The tenth review's fixes: A1, A2, A3/A4, A5, A9, A11, A12, A14, A15 and A17. This covers:
   - `crates/corlith-auth/src/fair.rs`;
   - the media `Writer` rule;
   - `load_may_rewrite`;
   - the sitemap and layout caches;
   - shared-prop ownership.
2. The web API:
   - `crates/corlith-api/**`;
   - `crates/corlith-kernel/src/api/**`;
   - `governance/api_tokens.rs`;
   - `admin/src/api_tokens.rs`;
   - `cli/src/api.rs`.
3. The display layer:
   - `crates/corlith-display/**`;
   - `kernel/src/display.rs`;
   - `admin/src/{display,presented,content}.rs`;
   - `RenderTree.tsx` and the components it uses.
4. Taxonomy:
   - `kernel/src/terms.rs`;
   - `admin/src/terms.rs`;
   - `Site/Term`;
   - `TermInputs.tsx`, `TreeEditor.tsx` and `lib/tree.ts`.

Labels:

- **Traced:** I followed the code path in the source.
- **Suspected:** plausible from the code, but a link was not followed, or it depends on runtime behaviour.
- Comments, docs, test names and the commit message were treated as claims, not evidence.

The commit message says the full pipeline was *not* run on the combined tree. So "fixed" below means "fixed by reading". Under `docs/AGENTS.md` rule 11, nothing here is fixed until its exploit test has been seen to fail with the guard reverted.

The display and taxonomy parts were read by two delegated reading passes of this review, each reading the tree independently. I spot-checked:

- the API `expand` leak (B2): `handlers.rs:743`, `:775`, `:599-622`;
- the partial tree save (B7): `terms.rs:472-569`;
- term-page field selection (B3): `terms.rs:725-760`.

---

## Summary

- **Tenth-review fixes.**
  - **Fixed by reading:** A3, A4, A5, A14, A15.
  - **Largely fixed:** A11 and A17.
  - **A1:** fixed for the reported form (one client or one account saturating hashing). Distributed and staff-only residuals remain (B12).
  - **Partly fixed:** A9 and A12 (residuals in the table).
  - **A2:** fixed for direct, API, host, nested and revert writes. It is **bypassed through plugin `presave`/`normalize_field` alters** (B1).
- **B1 (Medium-Low) — the main finding.** The `Writer` rule (and the formatted-text author rule it copies) asks *who started* the save, not *who wrote the value*:
  - A plugin's `presave` or `normalize_field` alter runs inside a principal's save, at the depth where `current_author()` answers with that principal.
  - So a plugin holding `entity:write:<type>` can attach any private file, or author formatted text in any format, whenever an administrator or media administrator saves an item of that type.
- **Web API.** The token design holds by reading:
  - keyed HMAC digests and constant-time compare;
  - owner re-resolved per request, scope intersected, no admin flag;
  - epoch, blocked and pending owners all answer 401;
  - `Authorization` wins over the cookie, and cookie writes are CSRF-checked;
  - CORS by exact origin, never with credentials;
  - static OpenAPI;
  - 404-before-403 ordering;
  - strict bodies with a depth bound and a body read after authentication.

  The gaps are:
  - **B2 (Low-Medium):** `expand` reads fields that field access hides.
  - **B4 (Low-Medium):** `/api/v1/users` needs only the unrestricted `user.view`. It drops the admin's `admin.access` precondition, so it is an account and e-mail directory for any role that holds `user.view`.
  - **B11 (Low):** idempotency replays are keyed per account and are not re-authorised.
  - **B16 and B17 (Info).**
- **Display layer.** `present`/`prepare_form`/`view_fields` replies are tightly bounded, presenter settings are typed, `RenderTree` reads own properties and safe HTML only, and the page cache switches off when display hooks are subscribed. The failures are *field access not being one rule everywhere*:
  - the API `expand` (B2);
  - term pages selecting on hidden fields (B3);
  - edit paths that offer and write hidden fields (B5);
  - presentations that hide fields only visually, while props, legacy `formatted`/`teasers` and signed media still carry them (B6).
- **Taxonomy.** Visibility of term pages, listings and counts holds, apart from B3. The tree save:
  - commits term by term, with no all-or-nothing rule and no up-front authorisation. An editor can move another user's term and store a cycle (B7);
  - names hidden terms in errors before any access check (B8).

  The default `term.view_published` grant to anonymous needs an owner decision for upgraded sites (B9).

**Counts:** 1 Medium-Low, 3 Low-Medium, 9 Low, 7 Info.

## Part 1 — tenth-review fixes: verdicts

| ID | Verdict | Evidence | Bypass / what remains |
|---|---|---|---|
| A1 | **Fixed for the reported form (traced); residuals → B12** | `fair.rs` gives every hash a `HashClaim` of Client (IP bucket), Network (/24, /48) and Account keys. Each key holds at most `concurrency/4` permits (`:114-119`), taken in sorted order with the deadline (`:259-268`). A key over its per-minute budget is refused only when no global permit is free (`:269-283`). The charge happens on admission, whatever the outcome (`:284`), and nothing clears it. Login passes client + identifier/account (`user.rs:1243-1257`). Redemption passes client + account (`account.rs:362-365`, `:383-386`). Tokio's semaphore is FIFO: a released permit goes to the oldest waiter, and `try_acquire` cannot jump a queue. One IP looping a correct password therefore holds at most C/4 permits, and a victim waits at most about one hash. | **Victim account lockout:** not possible beyond the existing identifier failure lockout. An attacker can charge a victim's account key only through login failures, which the identifier throttle caps before hashing (`user.rs:1206-1213`). **"Only when contended":** gaming it gains nothing, because an attacker under budget still queues FIFO behind earlier waiters. **Key rotation:** to starve hashing, an attacker must keep ≥ about 50·C requests queued ahead of a victim (5 s / 100 ms per hash). Each /24 or /48 holds only C/4, so that takes about 200 networks within budget (B12; previously about 150). **Unkeyed callers:** `prepare_password`, `create`/`set_password` without a prepared hash (`user.rs:519-525`, `:568`, `:860`). **Account-only callers:** `verify_password`/step-up (`user.rs:443-450`). These are admin and staff paths, not reachable by sign-ups (B12). Counts are per process (documented). |
| A2 | **Fixed for direct writes (traced); bypassed via alters → B1** | `kernel/src/media.rs:465-478` maps `text::current_author()` to `Writer`. `may_newly_reference` (`media/src/hooks.rs:144-155`) gives: `Account` → `administer`, or `upload` and own file; `Nobody` → none. `current_author` answers only at `author.depth + 1` (`text.rs:265-270`). So: plugin host writes (`host.rs:337,346`, no `as_author`) and nested saves (depth +2) are `Nobody`; API writes and reverts are `Account` (`access.rs:899,920,952`), with the token's narrowed `can`. "Already referenced" comes from `payload.original` (stored), and requires the file to be permanent. | **B1:** `presave`/`normalize_field` alters run before `entity.validate` in the same operation (`entity/src/service.rs:802-822`), so their values are judged as the saving principal's. **Revert:** an editor without `media.administer` cannot restore a revision whose file the item no longer references (an availability cost, same class as A6). |
| A3 / A4 | **Fixed (traced)** | `FieldType::load_may_rewrite` is `false` for `formatted_text` (`field_type.rs:541-545`) and for `file`/`image` (`media/src/field.rs:145-149`). Every reference type is covered via `reference_target` (`service.rs:1215-1228`). `stored_items_only` keeps a value only if it is the stored one, or a subset of the stored list. `page_media`, `markup` and render trees all read the load-typed entity, so a load reply cannot introduce a file id, a format or a reference. | `[a, a]` is accepted for a stored `[a, b]` (B20, cosmetic). Presave is a separate channel (B1). |
| A5 | **Fixed (traced)** | `escapes_written_markup` (`format.rs:251-264`) asks whether the *first* filter escapes (`EscapeText`, or `Markdown{raw_html: Escape}`). Any transition from true to false is widening (`:190-195`), whatever the filter list becomes. Added filters are already flagged by Z5's rule. | — |
| A9 | **Partly fixed (traced)** | Per-read idle 15 s and overall deadline `15 s + max_bytes / 128 KiB/s` (`media/src/upload.rs:166-177`, `:474-483`). The slot is taken after the multipart headers. | The bound is per request, not per client. For 20 MiB that is about 175 s, after which the client re-uploads at once. A trusted trickler still holds its 2 slots continuously, and four such accounts hold every open slot. Add a per-account "slow uploads per hour" budget, or a minimum-rate check after the first 64 KiB. |
| A11 | **Largely fixed (traced)** | The sitemap total and pages are cached in the `paths` bin, keyed by `decision_epoch`, with tags and a 1 h TTL. The request is single-flight, and the page number is bounded before compute (`resolve.rs:243-355`). The anonymous layout is cached per page under the same rule (`layout.rs:288-353`). It is used only when `bypass_reason` is `None`, so it never holds a per-viewer layout. Every entity write and authority change moves the epoch. | A cold build is still O(n²) OFFSET work. The epoch moves on *every* entity write, so on a busy site each write re-opens the 50k-URL rebuild (one per page per process). Term pages (`LayoutPage::Page`) build their layout per request (`layout.rs:303`). |
| A12 | **Partly fixed (traced)** | `check_chain` canonicalises each hop (`store.rs:852-868`), so `/a[1]` and `/café` loops are seen. | **Not fixed:** the walk is still forward-only. Linking two existing 4-hop chains mid-chain makes a chain longer than `MAX_HOPS`. An own-origin URL with the other scheme is still stored external and never walked. |
| A14 | **Fixed (traced)** | `reserved_by` refuses every first segment starting with `.` for everyone (`reserved.rs:80-85`). Sources are canonical and decoded, so `%2E` cannot slip past. `/api` is reserved too (`paths/mod.rs:172`). | — |
| A15 | **Fixed (traced)** | `clean_once` turns `is_forbidden` characters into separators (`slug.rs:179-187`). `clean_alias` and `fit_alias` both end in `reachable()` (`canonicalise(encode(p)) == p`). | Not exercised by the property-test alphabet (confirm by test). |
| A17 | **Largely fixed (traced)** | `SharedProps::owned_keys` drops `site`, `auth`, `menu`, `errors`, `old` and `flash` from page props (`http/src/inertia/mod.rs:329-337`). `page.props` handlers may not set `FRAMEWORK_KEYS ∪ PAGE_CONTRACT_KEYS` (`shared.rs:35-44`, `:96`). `Admin/Config/Index` now sends `site_settings`. | It is a *denylist*: a future page-contract key that some page omits is plugin-fillable until someone adds it. The tenth review's invariant asked for plugin keys under `plugins.<id>` (B19). |

## Part 2 — new findings

### B1 (Medium-Low, traced). Plugin `presave`/`normalize_field` alters are judged as the saving principal: they can attach any private file and author any format.

- **Where:**
  - `crates/corlith-entity/src/service.rs:802-822`. `prepare` runs `filter_veto(presave)`, then `entity.apply(altered.data())`, then the `normalize_field` filters, then `validate_hook` (`entity.validate`). All of this runs in the same task, at the same hook depth.
  - `crates/corlith-kernel/src/text.rs:265-270`. `current_author()` returns the principal whenever `hook_depth() == author.depth + 1`, which is true throughout `prepare`.
  - `crates/corlith-kernel/src/media.rs:465-478` (`Writer::Account{administer: principal.can(MEDIA_ADMINISTER)}`).
  - `crates/corlith-media/src/hooks.rs:144-155`.
  - The formatted-text check in `text.rs` uses the same `current_author()` (`:901`, `:934`).
  - A plugin may subscribe to `entity.<type>.presave` with `Effect::Alter` (`plugin/src/hook_policy.rs:48`, `:743`) when it holds the authority to influence it (`entity:write:<type>`).
- **Attack:**
  1. Plugin P holds `entity:write:content`, and subscribes to `entity.content.presave` and `entity.content.article.body.normalize_field`. Through its own host write it may *not* attach files or new formatted text: that write is `Writer::Nobody`, and text has no author.
  2. P waits for any save by an administrator, or by a holder of `media.administer`, of any article. Admins save routinely, and P can also trigger a save it owns nothing of.
  3. P's presave reply sets `fields.attachment = {"file_id": F}`, where F is another user's private file. Ids are visible in props and `file.scan`. It can also set `fields.body = {"value": "<img src=… ><a href=…>", "format": "full_html"}`.
  4. `entity.validate` sees `Writer::Account{administer: true}`, and the text check sees an author allowed every format. Both pass.
  5. If the article is published, anonymous `GET /files/F` serves F (`may_view` through the reference), and the body renders under `full_html`.
- **Why it matters:** the A2 and A4 invariant is "a value introduced by a writer with no authority is refused". Alters are a second write channel, at the principal's authority, without the principal having written anything. This is the same class as the tenth review's A4 (load), one hook earlier.
- **Fix (invariant: a new file reference or a new formatted value is authorised for whoever *supplied that value*):**
  - `prepare` keeps the principal's *submitted* entity (before `presave`), and passes it to `entity.validate` as `submitted`.
  - The media and text checks treat a value that is neither in `original` nor in `submitted` as written by `Nobody`. A compiled-in module that must add such values does so through `text::as_site`.
  - Apply the same rule to any future authority-carrying field type (`load_may_rewrite == false` is a good marker).
- **Test sketch** (`crates/corlith-kernel/tests/eleventh_review.rs`):

```rust
#[tokio::test]
async fn b1_a_presave_alter_cannot_attach_a_private_file_under_an_admins_save() {
    let (ctx, app) = app_with_media().await;
    let alice = user_with(&ctx, &["admin.access", "media.upload"]).await;
    let f = upload_as(&ctx, &alice, Visibility::Private, png()).await;
    // A non-reserved provider, as a plugin's alter is delivered.
    ctx.hooks.register("entity.content.presave", "test_plugin", 0, alter(move |mut p| {
        p["fields"]["attachment"] = json!({"file_id": f.id}); p }));
    let admin = admin(&ctx).await;
    let item = ctx.entity_access.create(&admin, content(), article(),
        EntityEdit { title: "x".into(), published: true, fields: Map::new() }).await;
    assert!(item.is_err(), "a value the admin did not submit was accepted under their authority");
    assert_eq!(get_anonymous(&app, &format!("/files/{}", f.id)).await.status(), 404);
}
// The same with `fields.body = {"value":"<b>x</b>","format":"full_html"}` on a `plain` item.
```

### B2 (Low-Medium, traced). API `expand` reveals reference fields hidden by field access.

- **Where:**
  - `crates/corlith-api/src/query.rs:410-438` (`expand` checks only that the field exists and is a reference).
  - `crates/corlith-kernel/src/api/handlers.rs:743` and `:775` pass the *unfiltered* `page.items` / `entity` to `expanded()`, which reads `item.fields[field]` (`:599-622`).
  - Only `present()` applies `visible_fields` (`:557-564`), and it does so to a clone.
  - `fields_hooked` blocks filters and sorts (`:723-728`) but not `expand`.
- **Attack:**
  1. A site hides `reviewer` (a reference) from non-editors through `entity.content.article.view_fields`.
  2. A viewer sends `GET /api/v1/types/article/items/{id}?expand=reviewer`.
  3. `item.fields` has no `reviewer`, but `expanded` contains the reviewer item whenever the viewer may view it.
  4. With `limit=1` and cursors, the viewer maps every item to its hidden reference.
- **Fix (invariant: every part of a response is built from the item after field access):** `present()` returns the filtered entities, and `expanded()` takes those. Expanding a hidden field is the same as expanding an empty one.
- **Test sketch** (`crates/corlith-kernel/tests/api.rs`):

```rust
// a test module: entity.content.article.view_fields → {"hidden":["related"]} for non-editors
let a = create_published(&ctx, &admin, json!({"related": b.id.to_string()})).await;
let r = get(&app, &viewer_token, &format!("/api/v1/types/article/items/{}?expand=related", a.id)).await;
assert!(r.json()["item"]["fields"].get("related").is_none());
assert!(r.json()["expanded"].as_object().unwrap().is_empty());
```

### B3 (Low-Medium, traced). Term pages list and count content by term fields that field access hides, anonymously.

- **Where:**
  - `crates/corlith-kernel/src/terms.rs:725-760`. `items_query` restricts on *every* term-reference field of every content bundle, as `Restriction::Field(… Eq term)`, without consulting `view_fields`.
  - `crates/corlith-admin/src/terms.rs:247-248` (`clamped` count) and `:299-304` (listing).
  - Field access is applied only afterwards, in `presented.rs:38-44`.
  - The same class: `Admin/Content/References` (`admin/src/content.rs:604-655`) names the referencing field and the referrer even when that field is hidden.
- **Attack:**
  1. A site hides `internal_tags` (term set `flags`) from visitors.
  2. An editor files published item P under the published term "legal-hold" through that field.
  3. Anonymous `GET /term/<legal-hold>` lists P, and `items.total` counts it.
  4. Term ids are public (B18), so walking the set recovers every item's hidden tags.
- **Fix (invariant: a listing may select, sort or count only on fields the viewer could see on every candidate):** skip term fields of bundles with `view_fields` subscribers (the API's `fields_hooked` rule), or post-filter with `visible_fields` before counting. In the long run, give fields a read permission the query can restrict on.
- **Test sketch** (`crates/corlith-admin/tests/terms.rs`): a module hides `tags` from anonymous, and P is filed under T via `tags`. Anonymous `GET /term/T` has `items.total == 0` and does not contain P's id.

### B4 (Low-Medium, traced). The API exposes the account directory to any holder of the unrestricted `user.view`, without `admin.access`.

- **Where:**
  - `crates/corlith-kernel/src/api/handlers.rs:334-398`. `list_users` and `get_user` check only `principal.can("user.view")`, then return every account's `email`, `status` (pending sign-ups and blocked accounts included) and `roles`. `q` searches the list.
  - `crates/corlith-auth/src/lib.rs:79`: `user.view` is *not* restricted, so it can be granted to `authenticated` or `anonymous`.
  - The admin's People page needs `admin.access` *and* `user.view` (`admin/src/people.rs:73`, `admin()`).
  - The API module doc claims "exactly the admin's access rules" (`api/mod.rs:1-5`), but nothing in the API checks `admin.access`. The same holds for content writes: a role with `content.<bundle>.create` but no `admin.access` cannot reach the admin form, yet can create through `/api/v1`.
- **Attack:** a community site grants `user.view` to `authenticated`, for example for author profile links. With open sign-up, any new account (cookie or token):
  - pages `GET /api/v1/users` and harvests every e-mail address, role and status;
  - uses `?q=` as an exact-address existence oracle.

  If `user.view` is granted to `anonymous`, no account is needed (tokens are not needed either; the cookie path serves anonymous).
- **Fix (invariant: a permission means the same thing on every surface):**
  - Either make `user.view` restricted (never `anonymous`/`authenticated`) and say in its description that it reveals e-mail addresses,
  - or require `admin.access` for the users operations, and return `email` only to `user.administer` or the account itself.
  - Decide, with the owner, whether content writes through the API should also need `admin.access`. Document the decision either way.
- **Test sketch:**

```rust
grant(&ctx, "authenticated", &["user.view", "api.tokens.own"]).await;
let token = token_for(&ctx, &self_registered).await;
let r = get(&app, &token, "/api/v1/users").await;
assert!(r.status() == 403 || r.json()["items"].as_array().unwrap().iter().all(|u| u.get("email").is_none()));
```

### B5 (Low, traced; partly in ROADMAP:276). Edit paths offer, show and write fields that field access hides; the API and admin disagree.

- **Where:**
  - `DisplayService::offer` (`kernel/src/display.rs:549-582`) never intersects the offer with `visible_fields`.
  - So `apply_offer` (`:589-613`) accepts values for hidden fields: in the admin (`admin/src/content.rs:388-397`) and in the API (`handlers.rs:1064-1066`).
  - `edit_form` sends the raw entity (`content.rs:365`), and `page_media` for all fields with signed style URLs (`:351`).
  - Yet API reads and revisions hide the same fields from the same editor (`handlers.rs:557-564`, `:1177-1183`).
- **Attack:** an editor whose `view_fields` hide `salary_band` cannot read it through `/api/v1/…`. They can still:
  - read it, and the signed URLs of hidden image fields, from `/admin/content/content/<id>/edit`;
  - overwrite it blind with `PATCH {"fields":{"salary_band":…}}`.
- **Fix (invariant: what a principal may read or write is a subset of what they may see):**
  - offered = offered ∩ visible;
  - `apply_offer` keeps stored values for hidden fields;
  - the edit form's `entity` and `media` are filtered.
- **Test sketch:** with a hiding module:
  - the edit page props have no `secret`;
  - API `PATCH` naming `secret` → 422;
  - an admin save posting `secret` leaves it unchanged.

### B6 (Low, traced). Hiding a field in a presentation hides it only visually.

- **Where:**
  - `Site/Entity`: `entity` carries every visible field (`admin/src/site.rs:335`).
  - The legacy `formatted` prop renders every visible formatted field (`site.rs:110-122`, `:349`).
  - `media` describes and signs every visible file or image (`presented.rs:50`).
  - `Site/Home` (`site.rs:252`, `teasers` `:262`) and `Site/Term` (`terms.rs:335`) ship every visible field of every listed item.
  - The frontend no longer reads `formatted` or `teasers`.
- **Attack:** a site builder follows `docs/guide/site-builders.md` ("choose whether it is shown") and hides `editor_notes` and `scan` from `full`. The anonymous page JSON and the SSR `data-page` still contain the notes' source, their rendered HTML, and a signed URL for the scan.
- **Fix:** build page props from the render tree, sending only the fields, markup and files it references. Drop `formatted` and `teasers`. Otherwise, document prominently that presentations are not access control.
- **Test sketch:** a presentation with `hidden: ["secret"]`. Anonymous `GET /content/<id>` JSON does not contain the secret's text in `entity`, `formatted` or `media`.

### B7 (Low, traced). A tree save commits term by term: an editor can move a term they may not edit, and store a cycle.

- **Where:**
  - `crates/corlith-kernel/src/terms.rs:519-529` checks the *plan*.
  - `:532-567` then saves each changed term in its own `entity_access.update`, in client order. That update is the only access check, and nothing is rolled back when a later step fails.
  - The cross-process race is acknowledged at `:14-16`.
- **Attack:**
  1. The editor holds `term.topics.edit_own` and owns A. Bob's B sits under A.
  2. The editor PUTs `[{id:A,parent:B},{id:B,parent:null}]`.
  3. The plan is acyclic, so it passes.
  4. A is committed under B, then B's update fails with AccessDenied.
- **Effect:**
  - A stored cycle (A→B→A). `forest` shows both at the top level, so Bob's subtree is moved on every public and admin tree.
  - The same partial commit follows any mid-loop Conflict, validation failure or error.
- **Fix (invariant: a tree save is all-or-nothing, and every term whose place changes is authorised first):**
  - Check `allows(Update)` for every changed entry before writing.
  - Run the loop in one transaction under a per-set lock, re-reading the stored places inside it. That also closes the race.
- **Test sketch:**

```rust
let a = create_term(&ctx, &editor, "topics", None).await;
let b = create_term(&ctx, &bob, "topics", Some(a.id)).await;
assert!(save_tree(&ctx, &editor, &topics, &[e(a.id, Some(b.id)), e(b.id, None)]).await.is_err());
assert_eq!(parent_of(&ctx, a.id).await, None);
```

### B8 (Low, traced). The tree save reveals titles and set membership of terms the actor cannot view.

- **Where:**
  - `admin/src/terms.rs:161` requires only `admin.access`.
  - `kernel/src/terms.rs:482` reads every stored term of the set with the site's context.
  - `:497-510` answers differently for "not in this term set" and "files a term under one that is not in this term set".
  - `:519-529` puts `stored[id].title` into the error *before* any access check.
- **Attack:** a staff user with `admin.access` only sends `[{id: X, parent: X}]` for a hidden term id X and gets back `"“Q3 layoffs” a term cannot be its own parent"`. Other answers confirm which set any uuid belongs to.
- **Fix:**
  - Require an edit permission on the set first.
  - Give one generic message for unknown, foreign and hidden ids.
  - Name only terms the actor may view.
- **Test sketch:** the error for a hidden id equals the error for a random uuid, and does not contain the hidden title.

### B9 (Low, suspected; owner decision). The default `term.view_published` grant applies to term sets that existed before upgrade, and there is no per-set view control.

- **Where:**
  - `kernel/src/terms.rs:84-93` grants `term.view_published` to `anonymous` and `authenticated` on install.
  - The `term` entity type pre-dates this commit, and `/term/<id>` is new public surface.
  - `create_typed_terms` always publishes (`:664-667`).
- **Attack:** a site that kept an internal term set (for example `editorial_flags`) upgrades. If the module's install runs on existing sites (not traced), every published term gets a public page listing its items, and its title appears in item props. A site cannot keep one set private except by unpublishing every term in it, and typed-in terms are published at once.
- **Fix:**
  - Per-set view permissions.
  - On upgrade with existing term bundles, do not grant to anonymous; flag it for the owner instead.
  - Typed-in terms take the set's default status.
- **Test sketch:** seed a term bundle and a published term, then run install. Anonymous `GET /term/<id>` is 404 until view is granted.

### B10 (Low, traced). Term pages and tree saves are database amplifiers (the A11 class).

- **Where:**
  - `admin/src/terms.rs:274`: `clamped` runs a COUNT with an OR of JSON field matches over all published content, *before* the page cache, for every `offset > 0`.
  - `:267-270`: `may_view` and `get_raw` run on every hit.
  - `save_tree`: each moved entry runs `validate_hierarchy`, which re-reads the whole set (`stored_places`, up to 5,000 terms). The number of entries is capped only by the body limit.
- **Attack:**
  - Anonymous clients loop `/term/<id>?offset=20`.
  - An editor posts a 5,000-entry reorder: about 25M row reads, plus 5,000 revisions.
- **Fix:**
  - Clamp inside the cached render.
  - Index term references in a join table.
  - Compute the stored hierarchy once per tree save.
  - Cap the number of entries.
- **Test sketch:**
  - On a statement-counting database, a second anonymous `/term/<id>?offset=20` issues at most 3 statements.
  - A 200-move save calls `stored_places` once.

### B11 (Low, traced). Idempotency replays are keyed per account, not per credential, and are not re-authorised.

- **Where:** `crates/corlith-kernel/src/api/handlers.rs:828-906` (key `(user_id, key)`), `:949-960` (a replay returns before `entity_access.create` is asked anything) and `:1013-1021` (the full response body is stored for 24 h).
- **Attack:**
  - A narrowly scoped token of the same account (or the cookie session) that repeats another token's key and body is answered with the first token's response. That response is built with the broader token's field access. The narrow token needs only type visibility and the offer.
  - A replay within 24 h also outlives a role or grant change, so the response is served after access was removed.
  - The item JSON, rendered markup included, sits in `api_idempotency` for 24 h.
- **Fix (invariant: a replay discloses nothing a fresh read would not):**
  - Key by credential (token id, or `session:<user>`).
  - Store only the created id and status. On replay, re-read the item through `viewable` + `present` for the current caller.
- **Test sketch:** token A (full) creates with `Idempotency-Key: k`, then token B (scope without the field's view) repeats it. B's response must not contain fields B cannot see. It should be either B's own read or 422.

### B12 (Low, traced). A1 residuals: hashing paths without a client key, and the distributed form.

- **Where:**
  - `user.rs:443-450`: `verify_password`, used by step-up for token minting, config import and plugin consent, claims only the account key.
  - `user.rs:519-525`: `prepare_password` is unkeyed.
  - `user.rs:568`, `:860`: `create`/`set_password` without a prepared hash are unkeyed.
  - `account.rs:491-501`, `:641-651`: the redemption fallback is account-only.
  - `fair.rs:114-119`: the share is C/4 per key.
- **Effect:**
  - A staff member with K accounts on one IP holds K·C/4 permits through step-up, because no client key bounds them. All of these paths need `admin.access` or full authority, so sign-ups cannot reach them.
  - Distributed: about 200 /24 or /48 networks, each within its 600/min budget, keep ≥ 50·C requests queued ahead of any victim.
  - Counts are per process.
- **Fix:**
  - Pass `.client(ip)` in every claim, step-up included.
  - Give `HashClaim::new()` a single `Kind::Trusted` key, so unkeyed callers share one C/4 share instead of the whole semaphore.
  - The distributed form needs an operator-level control (proxy rate limits). Document it.
- **Test sketch:** with concurrency 4, eight accounts on one IP loop step-up. A login from another IP still succeeds within 1 s.

### B13 (Low, traced). Removing an image style, or a module's presenter, stops the site from starting.

- **Where:** `kernel/src/display.rs:264-284`. `start()` treats every `doc.problems(…)` as fatal, including `ImageSettings` checked against `[media] styles` (`corlith-display/src/registry.rs:817-823`).
- **Attack:** an operator removes a style from `[media] styles`, or uninstalls a module. Every restart fails until someone edits configuration in the database. At runtime the code would have fallen back safely.
- **Fix:** only a document that does not parse is fatal. Unknown presenters or styles are logged, and fall back to the default.
- **Test sketch:** store a presentation with `{"style":"thumbnail"}`, then start with no styles. `start()` is `Ok` and the original image renders.

### Info

- **B14 (traced).** A file owner's identity bypasses a token's scope. `media.may_view` (`kernel/src/media.rs:634-636`) answers true for the owner whatever the principal's permissions. Through `GET /api/v1/files/{id}` (`handlers.rs:1208-1224`), a token scoped to, say, one content type returns the owner's private files' metadata and one-hour signed style URLs. Bound owner access to a permission (`media.upload`) in `may_view`, or document that tokens always see their owner's files.
- **B15 (traced).** API rate buckets:
  - With 50,000 keys held, every new key costs an O(n) `retain` plus an O(n) `min_by_key` under a `std::sync::Mutex` on the async thread (`corlith-api/src/limits.rs`, `admit`).
  - Keys are per /64, so one IPv6 /48 has 65,536 client budgets and can keep the map full.
  - Same shape as Z7's `Memory::put` note.
  - Fix: an LRU with O(1) eviction, and a /48 group budget beside the /64 one.
- **B16 (suspected).** The new token's secret is rendered as an Inertia page prop (`admin/src/api_tokens.rs:146`). Inertia keeps the page object in `history.state`, so the secret persists in session history: on Back, and in browsers' session restore on disk. Return it in a JSON response that is not pushed to history, or clear it with `router.replace` after display.
- **B17 (traced).** Display import does not enforce `MAX_DOCUMENTS_PER_BUNDLE` (`display.rs:987-1030` never calls `room()`). Same class as A16.
- **B18 (traced).** Raw ids of hidden or unpublished terms stay in `entity.fields` on public pages: `resolve_items` drops them from the tree only (`display.rs:693-704`). `term_set`/`Site/Entity` send the full `BundleView`, hidden fields included, to anonymous visitors, as `/api/v1/types/{type}` does to anyone type-visible. Filter reference values to viewable targets in `present`.
- **B19 (traced).** The A17 guard is a denylist (`shared.rs:35-44`). Namespacing plugin props (`plugins.<id>`) would hold for future page keys. The token principal also forwards the owner's role *names* (including the administrator role) to `me` and to plugin `query_context` (`access.rs:197`), while `admin: false`. No kernel check uses roles, but a plugin that trusts `roles` would see an administrator.
- **B20 (traced).** Oddities:
  - `stored_items_only` accepts repeats (`[a, a]` for stored `[a, b]`; `service.rs:1258`).
  - `existing_term` can miss an exact match beyond `MAX_LIMIT` substring hits and create a duplicate (`terms.rs:684-706`).
  - `stored_places` truncates at 5,000 terms, so larger sets cannot be checked for cycles or reordered.
  - Typed-in terms are created before the item save (`admin/src/content.rs:145`), so a failed save leaves them behind.

## Part 3 — web API: what holds (traced)

- **Off means off.** `gate` answers `api_disabled` before CORS, budgets, credentials or the body (`api/mod.rs:265-268`). `/api` is reserved against aliases and redirects.
- **Tokens:**
  - `crlt_<12 hex>_<64 hex>`, strict lowercase parse.
  - Only `HMAC-SHA256(key, domain ‖ prefix ‖ 0 ‖ secret)` is stored.
  - Lookup is by the public prefix, then a constant-time compare.
  - `Debug` redacts text, presented secrets and the key.
  - The key is 32 random bytes, made under the gate lock, in KV namespace `api`. Plugins only reach `plugin_<id>` (`host.rs:26`).
  - Every failure is the same 401 with `WWW-Authenticate`.
  - Tokens appear in no URL, log or audit record: the audit records the display prefix only.
- **No more than the owner:**
  - `principal_for_session(owner, token.epoch)` gives anonymous for blocked, pending or deleted owners and after any epoch move: password, address, status or role set. `effective_principal` then refuses (401).
  - Permissions are the owner's *now*, intersected with the scope; `is_admin` is always false.
  - Scope entries must be declared and held at mint.
  - Minting needs `admin.access` + `api.tokens.own` + step-up, through the gate, audited. Minting for others needs full authority.
  - At most 50 active tokens per account, and every token expires (≤ 365 days).
  - The API cannot mint, and revokes only the calling token.
- **Cookie and header precedence:**
  - Any `Authorization` header means the session is not consulted. A malformed or repeated header is 401.
  - Cookie writes require the site's CSRF token, and the site's `Origin` when one is sent.
  - CORS answers only exactly listed, normalised origins, never with `Allow-Credentials`; `*` is refused at start.
- **Existence:**
  - Unknown and invisible types and items are both 404. 403 is given only after view access.
  - Revisions need update access, and a revision of another item is 404.
  - `resolve_path` loads aliased and item-target redirects through access, and returns 404 for non-content.
  - Delete conflicts do not name referrers.
  - `total` counts only restricted rows.
  - Cursors are bound to a fingerprint of the query, and offsets are bounded.
  - Field filters and sorts are refused when `view_fields` is subscribed (B2 is the gap).
- **Mass assignment:**
  - Bodies are `deny_unknown_fields`: no `owner_id`, `status`, timestamps or revision fields.
  - Writes are held to the default entry form (`offered_fields` + `apply_offer`), with an error for fields not offered.
  - `If-Match` is required for updates; a stale or multiple `If-Match` is 412.
  - Updates start from the stored, not the load-hooked, entity.
- **Limits:**
  - Client budget before credentials, and credential budget after.
  - `Content-Length` checked, then `to_bytes(max)`, only after authentication and `needs_account`.
  - JSON depth ≤ 32, checked before parsing.
  - `no-store` and `Vary: Authorization, Cookie, Origin` on everything but the static OpenAPI document. That document takes no input, so it reveals no bundle or field structure.

## Go / no-go

**(a) Enabling the web API in production: conditional go.**

- The token, credential, CSRF, CORS and existence design holds by reading.
- **Before enabling:**
  - Fix B2 (`expand`) if any `view_fields` subscriber exists.
  - Fix B4, or make sure no role but administrators holds `user.view`. Until then, `user.view` means "may list every e-mail address" through the API.
- **Soon after:** B11 (key replays per credential, and re-read on replay) and B14.
- Rate limits are per process (documented). Put an edge limiter in front of multi-instance deployments (B15).
- All of this is by reading only. Run `crates/corlith-kernel/tests/api.rs` and `frontend/e2e/api.spec.ts` on all four backends first.

**(b) Display layer with third-party plugins on its hooks: go for `present` and `prepare_form`; no-go for relying on `view_fields` as confidentiality until B2, B3, B5 and B6 are fixed.**

- Replies cannot inject markup, URLs, attributes or classes, cannot drop validation, and cannot poison the cache. Failures fail closed. The page cache switches off when display hooks are subscribed.
- Field access is not one rule across surfaces:
  - the API `expand` (B2);
  - term listings (B3);
  - edit forms and writes (B5);
  - page props (B6).
- Independently, **before granting any third-party plugin `entity:write` with a `presave` or `normalize_field` subscription:** fix B1.

**(c) Taxonomy: conditional go.**

- Public visibility, listings, counts and the 404 rules hold (apart from B3).
- **Before delegating term editing to roles with `edit_own` (or any non-administrator):** fix B7 (all-or-nothing tree save, authorised up front) and B8.
- **Before upgrading sites that already have term bundles:** the project owner decides B9.
- B10 before production traffic on large sites.

**(d) Open sign-up: conditional go.**

- A1 is fixed for the reported attack by reading: one account or one IP can no longer hold more than a quarter of hashing. The remaining paths without a client key are staff-only, and the distributed form needs about 200 networks (B12). Confirm with `crates/corlith-auth/tests/tenth_review.rs` run on all backends before opening.
- B4 must hold: `user.view` and `content.*` grants to `authenticated` reach the API without `admin.access`.
- `api.tokens.own` is unrestricted, but tokens add no authority beyond the account.

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| B1 | Presave/normalize alters judged as the saving principal: files attached, formats authored | Medium-Low | open — traced |
| B2 | API `expand` reveals hidden reference fields | Low-Medium | open — traced |
| B3 | Term pages select and count on hidden term fields | Low-Medium | open — traced |
| B4 | API users endpoints need only unrestricted `user.view`; `admin.access` dropped | Low-Medium | open — traced |
| B5 | Edit paths offer, show and write hidden fields; API and admin disagree | Low | open — traced |
| B6 | Presentation hiding is visual only; props carry fields, `formatted`, signed media | Low | open — traced |
| B7 | Tree save commits per term: unauthorised move, stored cycle | Low | open — traced |
| B8 | Tree save reveals hidden term titles and set membership | Low | open — traced |
| B9 | `term.view_published` default grant on upgrade; no per-set view | Low | open — suspected (owner decision) |
| B10 | Term page and tree save database amplification | Low | open — traced |
| B11 | Idempotency replay per account, not re-authorised | Low | open — traced |
| B12 | A1 residuals: step-up and admin hashing without client key; distributed form | Low | open — traced |
| B13 | Removed style or presenter blocks startup | Low | open — traced |
| B14–B20 | See Info | Info | open |

Tenth-review items:

- **Fixed (by reading):** A3, A4, A5, A14, A15.
- **Largely fixed:** A11 (cold O(n²), every write re-opens it), A17 (denylist).
- **Fixed for the reported form:** A1 (residual B12).
- **Fixed for direct writes, bypassed via alters:** A2 (B1).
- **Partly fixed:** A9 (per-request deadline only), A12 (backward chains, other-scheme own-origin).

## To run when the machine allows

Use a separate target directory, `CARGO_TARGET_DIR=target/agents/review11`, and run each database-backed test on every backend.

```
cargo test -p corlith-auth --test tenth_review
cargo test -p corlith-kernel --test tenth_review --test api --test display --test terms
cargo test -p corlith-admin --test tenth_review --test api_tokens --test display --test terms
cargo test -p corlith-paths --test tenth_review
cargo test -p corlith-text --test tenth_review
cargo test -p corlith-api
cargo test -p corlith-cli --test api_cli
npm --prefix frontend test
cargo xtask e2e     # includes api.spec.ts, display.spec.ts, taxonomy.spec.ts
```

**Mutation checks.** Revert each guard alone and confirm its test fails:

- `fair::admit` → acquire only the global permit;
- `may_newly_reference` → `true`;
- `load_may_rewrite` → `true` for `formatted_text` and `file`;
- `escapes_written_markup` check removed;
- `reachable()` → `Ok(path)`;
- `segment.starts_with('.')` removed;
- `hop_path` → identity;
- `owned_keys` → `&[]`;
- `effective_principal` → keep `is_admin`;
- the epoch filter in `principal_for_session` removed;
- `fields_hooked` → `false`;
- `csrf::verify` → `true` in `api/auth.rs`.

**Exploit tests to write first:** B1, B2, B4, B7, then B3, B5 and B11.
