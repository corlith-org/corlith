# Twentieth-pass security review — 2026-12-17

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading `foundation` at `606b428` with `git show`, `git diff bcd2a23..606b428`, `git diff c357709..944cd4d`, `git diff 944cd4d..bcd2a23`, `git grep` and file reads. The reviewer wrote none of this code.

**Scope.**

1. **(Main) Term paths**, `bcd2a23..606b428` (`e69b8c5`, `71793da`, `606b428`):
   - the routed-types registry (`paths/routed.rs`, `Module::routed_types`);
   - aliases, redirects, claims and per-language aliases generalised to every routed type;
   - the `{parents}` and `{language}` pattern tokens (`paths/generated.rs`) and the `paths.follow_term` job;
   - term pages on the item layout, with a 301 from `/term/<id>`;
   - terms in the sitemap;
   - menu links to terms (`LinkTarget::Term`, `check_new_targets`);
   - API path resolution of terms;
   - the typed hooks (`path_alias.<type>.generate`, `path.<type>.resolved`, `menu_link.<type>.prepare`);
   - `PUT /admin/paths/patterns/{entity_type}/{subtype}`;
   - the tests in `crates/corlith-admin/tests/term_paths.rs`.
2. **(Lighter) The terminology renames** in `c357709..944cd4d` and `944cd4d..bcd2a23` ("subtype", `language`, `before_save`/`before_delete`, `Identifier`, "image rendition", "position"). I hunted for strings renamed on one side only. I did not read every line.

Line numbers are at `606b428`. Paths are relative to `crates/` unless they start with `docs/` or `frontend/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** plausible from the code, but it depends on runtime, database, configuration or concurrency behaviour that was not observed.
- Comments, docs, test names and commit messages were treated as claims, not evidence.

Under `docs/AGENTS.md` rule 11, an exploit test has to be seen to fail with its guard reverted. None of the three commits records a mutation run for any `attack_…` test in `term_paths.rs`. I could not check this either way.

---

## Summary

**The enumeration doors the brief lists answer alike for an unknown and a hidden term.** I checked:

- the alias, and its other spellings (the variant 301 checks view first);
- `/term/<id>`, and the new 301 to the alias, which is sent only after the page rendered;
- old-alias redirects (view checked);
- translation ids (`translation_page` authorises the translation, which requires the original);
- the sitemap (built as an anonymous visitor);
- menus, including the cached anonymous menus;
- breadcrumbs (`visible_items`);
- canonical and `hreflang` links (`address` for the viewer and for an anonymous visitor);
- the web API.

I found no redirect that names a hidden term's alias in `Location`.

**Each subsystem holds its invariant:**

- **One namespace:** every alias writer goes through `store::assign_alias` → `taken` under the global path write lock.
- **Registry:** closed types are refused when the registry is built, and only compiled-in modules can declare a routed type.
- **Typed hooks:** they are classified per routed type. Untyped names and names of types without public pages are unclassified in reserved namespaces.
- **Admin pattern route:** gated by `paths.administer`, with a routed-type check.

**The weak points are in time, not in place.** Token values are computed once, when an alias is generated. Several things are not re-checked afterwards:

- **Revocation:** a parent that is later hidden, deleted or retracted leaves its slug publicly answering in the redirect history. A visibility change that is not a save (role permissions, field access) does not regenerate anything (L1).
- **Drafts:** an unpublished term holds its title's slug in the one namespace (L2).
- **Squatting:** generated aliases of terms, which content authors can create through autocomplete, take over automatic redirects of other items (L3).
- **Job cost:** the follow job has a large amplification factor and grows the redirect table without bound (L4).
- **Language prefixes:** the new `{language}` token and parent titles produce aliases that start with a language URL prefix, which nothing refuses (L5).

**Renames:** no security-relevant string was found renamed on one side only. The old names are gone from all code, catalogues and frontend sources. The signing purpose is one constant used for both signing and verifying. `[media] renditions` is under `deny_unknown_fields`, so an old `styles` key fails at start. Hook-policy event names, frozen keys, captured log fields, cache contexts and config prefixes all moved together. Two contract notes are Info (L11).

**Counts (new findings): 0 High, 0 Medium, 0 Low-Medium, 5 Low (L1–L5; L5 suspected), 6 Info (L6–L11).**

---

## Part 1 — what was checked and holds

| Area (brief item) | Verdict | Evidence (`606b428`) |
|---|---|---|
| 1. Unknown vs hidden: alias, spellings, `/term/<id>`, 301 | **Holds** | `kernel/src/paths/resolve.rs:117-308`. The alias is re-dispatched, and a 404 maps to `not_found()` (`:232`). A spelling variant checks `visible` before its 301 (`:199-207`). An item redirect checks `slot_shown`, `routed().contains` and `visible` (`:262-279`). `admin/src/terms.rs:263` runs `may_view` before anything else. `:270-274`: a translation id answers only after `authorize(View, translation)` (`language/translation.rs:622-648`, and D1's `allows_version` requires the original). `:351-355`: `internal_redirect` runs after the render. `with_query` only appends `?offset=N`. |
| 1. Sitemap, menus, breadcrumbs, canonical/alternate, API | **Holds** | Sitemap: the principal is anonymous (`resolve.rs:365-367`, `:435`, `:529`), each routed type is queried through `entity_access.query` with `.status(true)`, and addresses go through `addresses_for` with `slot_shown`. Menus: `visible_items` per type (`layout.rs` `resolve_links`, `resolved_menus:279-344`). Breadcrumbs: `path_crumbs:352` → `visible_items`. Alternates: `language_links:662` (`address` for the viewer and for an anonymous visitor). API: `api/handlers.rs:1739-1746` and `:1769-1775` (routed check, then `load(View)` mapped to `not_found`). |
| 2. One namespace across types, concurrency | **Holds (by reading)** | `paths/src/store.rs:731-761` `taken`: aliases of any type in every reaching slot, manual redirects, and listing claims. `:1122-1123`: `assign_alias` takes `lock_writes` first. `kernel/src/paths/mod.rs:800-819` retries on a unique violation. Reserved prefixes are checked by `check_alias` (`mod.rs:772-783`) and by `generate` (`generated.rs:201`). Every writer reaches one of those two: the form, the pattern on save, the follow job, regeneration and the admin alias edit. Aliases are not exported or imported, and neither the API nor the CLI writes them. A gap the namespace does not model is L5 (language prefixes). |
| 3. Pending version, translation titles | **Holds** | `refresh_generated` re-reads the row (`generated.rs:218-222`), so a pending title never names an address. A translation is named only when `allows(anon, View, translation)` holds (`:136-145`). Gaps: L1 (revocation), and field access is evaluated on the *original*'s `parent` field even for a translation's alias (`:101-108`, Info within L1; admitted untested in the roadmap). |
| 5. Menu links | **Holds for new links** | `paths/changes.rs:530-581`. "Kept" is keyed by (type, id) of the *same* menu's previous state, so: moving a link within a menu changes nothing; moving it to another menu or retargeting it to a new (type, id) is checked; switching `item`↔`term` on a kept id is refused (type mismatch). The editor's `items` map is built from `entity_access.query(principal)` (`admin/src/menus.rs`), and refusals give one answer. Rendering is per viewer and cached only for anonymous visitors, per epoch. The item and term form's "add to menu" is unchecked: Info L7. |
| 6. Typed hooks, registry | **Holds** | `paths/mod.rs:126-150` classifies per routed type as `Data::Entity(<type>)`. `plugins.rs:1660-1666` reserves `path`, `path_alias` and `menu_link`, so `menu_link.card.prepare` is unclassified in a reserved namespace (unit test `mod.rs:1162-1219`). `RoutedTypes::new` refuses closed types (`routed.rs:55-87`). It runs at build (`app.rs:861`), and its only source is `Module::routed_types`, which only compiled-in modules implement. Neither plugins nor configuration can add one. `page.props` carries no layout (`shared.rs:120-136`). |
| 7. `PUT /admin/paths/patterns/{entity_type}/{subtype}` | **Holds** | `admin/src/paths.rs:271-290` (`admin(PATHS_ADMINISTER)` first), and `kernel/src/paths/changes.rs:340-353` (not routed → not found). One permission (`paths.administer`) governs every routed type. There is no per-type split, so "term-set administrator vs content patterns" does not arise (Info L8). A subtype named alone means content in regeneration (`changes.rs:1126`): see L10. |
| 8. Sitemap | **Holds** | Bounded: `MAX_URLS` per page, a page number of at most 6 digits, and a page past the last refused before caching. Cached per epoch and per language. Only terms an anonymous visitor may view are listed, so a term visible only to authenticated users is absent. Scope note: L9. |
| 9. Layout cache on term pages | **Holds** | `layout.rs:413-483`: only when `bypass_reason` is none, which means anonymous, no plugins and no untrusted read hooks. The key is `layout:anonymous:e{epoch}:{code}:{id}`, and the epoch moves on every entity write and authority change. So a parent hidden or a menu link changed cannot serve a stale trail, breadcrumb or `{parents}` page title. The page title's `{parents}` is computed for the viewer (`Audience::Viewer`, `layout.rs` in `build_layout`), so a signed-in editor's view is never cached. |

---

## Part 2 — new findings

| ID | Title | Severity | Basis |
|---|---|---|---|
| L1 | `{parents}` (and every token) is decided only when the alias is generated. A retracted, hidden or deleted parent's slug stays public in the redirect history, and visibility changes that are not saves never regenerate | Low | confirmed by reading |
| L2 | An unpublished term (or item) gets a generated alias from its title, which holds the path: the `-2` suffix oracle F20 closed for translations remains for originals, now terms too | Low | confirmed by reading |
| L3 | Generated term aliases take over automatic redirects of other items. Anyone with `term.<set>.create`, including content authors through autocomplete, can hijack an old URL | Low | confirmed by reading |
| L4 | `paths.follow_term` amplification and unbounded redirect growth driven by a term editor | Low | confirmed by reading (cost suspected) |
| L5 | Aliases that start with a language URL prefix (`{language}`, parent titles) are not refused. They are unreachable, and their links resolve to *another* item's alias | Low | suspected (needs URL-prefix language resolution) |
| L6 | The follow job stops at the first descendant whose alias fails, so the rest keep the old address | Info | confirmed by reading |
| L7 | "Add to menu" on the item or term form bypasses `check_new_targets` | Info | confirmed by reading |
| L8 | `paths.administer` covers every routed type, and its alias list shows the slugs of hidden terms | Info | confirmed by reading (pre-existing for content) |
| L9 | Every published, anonymously viewable term of every set is now advertised in the sitemap. There is no per-set opt-out | Info | confirmed by reading (design) |
| L10 | Regeneration and pattern-document edges: a queued pre-upgrade job, patterns for closed types on import | Info | confirmed by reading |
| L11 | Renames: plugin interface version not bumped; migrations edited in place; rendition URLs re-signed; namespace `bundle` no longer reserved | Info | confirmed by reading |

### L1 (Low; confirmed by reading). Token values are decided once, and revocation does not reach the history

**What.**

- `generated.rs:45-78` computes `{parents}` for an anonymous visitor *at generation time*. `term_parents` (`:83-151`) stops at a parent the visitor may not view or a hidden `parent` field. That is correct at that moment.
- When a parent later becomes hidden, the parent's save queues `FollowTerm` (`:279-295`). Each child's alias is regenerated without the parent. But `store::assign_alias` turns the old path into an **automatic redirect** to the child (`paths/src/store.rs:1203-1210`). That redirect answers 301 to everyone who may view the child (`resolve.rs:262-305`).
- The same happens when the parent is **deleted**. `set_null` saves each child, which fires `saved` (`entity/src/hooks.rs:37-38`). `forget(parent)` removes only redirects *to the parent* (`mod.rs:866-875`), not the children's redirects that carry its slug.
- **Nothing regenerates when visibility changes without a save of the term or its parent.** This covers:
  - a role losing `term.view_published`;
  - a field-access change on `parent`;
  - a plugin access decision;
  - a translation of the parent losing visibility through its original.

  The live aliases keep naming the parent until the next save or a manual regeneration.
- `term_parents` checks field access on the original row `at` even when it is building a translation's alias (`:101-108`). If field access hides `parent` per language, the original's decision is used.

**Attack.** This is an embargo slip.

1. A parent term "Project Falcon" is published by mistake for a few minutes, under a set whose pattern is `{parents}/{title}`.
2. The editor unpublishes it.
3. `/project-falcon/specs` still answers 301 → `/specs` for every visitor, and keeps doing so until an administrator prunes redirects (`prune_automatic`, by age only).

Crawlers that saw the first alias keep confirming it, and anyone who guesses the slug can confirm the codename exists. If the parent was hidden by a permission change rather than a save, the child's *live* alias still contains it.

**Invariant a fix should establish.** No public answer — alias, redirect or sitemap entry — carries a token value the anonymous visitor may not know *now*. Either:

- an automatic redirect is dropped, rather than kept, when the old path contained a token value that is no longer public (the follow job knows which parent changed); or
- such redirects answer only while every named parent stays viewable.

And either of these, for changes that are not saves:

- visibility-affecting changes (permissions, field-access configuration) queue a regeneration of the affected routed types; or
- the docs state plainly that `{parents}` reflects visibility at the last save.

### L2 (Low; confirmed by reading). An unpublished original holds its title's slug

**What.** `awaits_publication` (`paths/mod.rs:1133-1135`) holds back only *translations* that were never published. An unpublished original gets its generated alias at once (`generated.rs:238-256`). The test `attack_a_hidden_term_is_not_found_through_any_door` asserts exactly this: `/secret-plan` for an unpublished term (`term_paths.rs:245-249`). `taken` (`store.rs:731-761`) then refuses that path to every other writer, which gets `-2` instead.

**Attack.**

1. A draft term "Acme acquisition" exists, under a pattern `{title}` or `topics/{title}`.
2. A public content item or term with the same title is published.
3. It gets `/acme-acquisition-2`, visibly. Anyone reading public URLs learns that a hidden item holds `/acme-acquisition`.

This is the fifteenth review's F20 suffix oracle, closed for translations and still open for originals. It is pre-existing for content, but terms widen it: typed-in terms and term sets with "secret" vocabularies are common.

**Invariant.** A path held only by items no anonymous visitor may view must not change what a public writer gets. Two ways to get there:

- generate no alias for an original until it is first published (mirroring F20); or
- let a public alias take precedence and move the hidden holder.

### L3 (Low; confirmed by reading). Term creators squat automatic redirects

**What.** `taken` deliberately ignores *automatic* redirects (`store.rs:745-750`). `assign_alias` deletes the redirect at the chosen path (`:1182-1190`). That was a known content-editor issue for manual aliases (tenth review A13, still open). Term sets now have patterns, and new terms can be typed in from a content form by anyone with `term.<set>.create` (`admin/src/terms.rs:213-215`; such terms are created published, ROADMAP "typed-in terms"). So the set of people who can claim site-wide paths through *generated* aliases grows to every content author who may tag.

**Attack.**

1. A popular article moved from `/old-offer` to `/new-offer`, so `/old-offer` is an automatic redirect to it.
2. An author types the tag "Old offer" into an article form. The tags set has the pattern `{title}`.
3. The new published term takes `/old-offer`, and the redirect row is deleted.
4. Old links and search results now land on the author's term page, which lists whatever the author tagged with it.

With a prefixed pattern (`tags/{title}`), only that prefix is reachable.

**Invariant.** A generated alias never displaces a redirect to another item. At least, an actor without `paths.administer` cannot. This is the A13 fix, applied in `assign_alias` for every writer rather than in the content form.

### L4 (Low; confirmed by reading, cost suspected). `paths.follow_term` amplification and redirect growth

**What.**

- **Queued on every save of a parent.** `follow_term_later` (`generated.rs:279-295`) queues a job for *every* save of a term that has children. It does not check whether the set has an alias pattern at all.
- **Each job is expensive:**
  - it reads the whole set (`terms::set_parents` → `stored_places`, up to `MAX_TERMS` = 5000 rows, `kernel/src/terms.rs:56`, `:230`);
  - it walks every descendant and that descendant's translations, at up to 3 passes (`:325-360`);
  - each descendant costs at least a raw read, an alias read, a translations query and, with a pattern, a parent walk of up to 7 levels with access and field-access decisions.
- **Tree saves fan out:** a tree save that moves *k* internal terms queues *k* jobs (one unique key per term). Each reads the whole set and refreshes overlapping subtrees.
- **Redirect growth:** renaming a subtree root with a fresh title each time adds one automatic redirect per descendant per language (`store.rs:1203-1210`). That is up to 5000 × (1 + translations) rows per save, with no cap. Pruning is manual and by age (`store.rs:1481`).
- **Lock contention:** every alias write takes the single path write lock (`store.rs:710-724`), so a large follow job contends with every alias, redirect and listing write on the site.
- **Who:** the actor needs only `term.<set>.edit_any`. No paths permission is required, and none of these writes is audited.

**Invariant.**

- Queue a follow job only when the set has an alias pattern that uses `{parents}`, and only when the saved term's title, parent or visibility changed.
- Coalesce one job per *set*, not per term.
- Cap automatic redirects per item (keep the last N), or record them per item so they can be bounded.

### L5 (Low; suspected). Aliases that start with a language URL prefix

**What.**

- Reserved prefixes come from routes only (`paths/mod.rs:187-202`). Neither `check_alias` nor `generate` refuses a first segment equal to a language's URL prefix. The prefix is the language code by default (`language/mod.rs:220-226`).
- The new `{language}` token gives an *original* written in a non-default language (say `fr`) a site-wide alias `/fr/<title>` (`generated.rs:76`; `original_language`).
- `{parents}` does the same for a parent titled `fr`.
- With URL-prefix resolution on, a request for `/fr/x` is read as language `fr` with path `/x` (`language/resolve.rs:210-255`). So the item's own alias is unreachable, and its links resolve to whatever holds `/x`. Those links are the 301 from `/term/<id>`, menu links, the canonical URL and the sitemap entry (`resolve.rs:615-622`).
- `taken` treats `/fr/x` and `/x` as different paths, so both are granted.

**Attack.** With a term pattern `{language}/{title}`:

1. A term "Pomme", originally French, gets `/fr/pomme`.
2. An author publishes a content item titled "Pomme" in the default language, which gets `/pomme`.
3. Every link to the French term, and its sitemap entry, now shows the author's item, in French where it is translated.

**Invariant.** An alias whose first segment is any configured language prefix is refused, or `{language}` is rendered only into the language slot it names. Every alias writer must keep this, and the check must be repeated when a language or prefix is added.

### L6 (Info; confirmed by reading). One failing descendant stops the follow job

`follow_term` propagates `refresh_generated` errors with `?` (`generated.rs:344`, `:348`). A descendant whose candidates are all taken returns `paths-alias-exhausted` (`store.rs:1179-1181`). That happens, for example, when a listing claims the parent's path with a parameter, so every `-n` suffix is covered too. The job then fails and retries up to its attempt cap, and every descendant after that one keeps its old address. This matters for L1. Fix: log the error and skip that descendant.

### L7 (Info; confirmed by reading). The form's "add to menu" is not checked like the menu editor

`place_item` (`changes.rs:697-781`) writes the link through `write_documents` without `check_new_targets`. The target is the item being saved, and placing it needs `menus.administer` (`parse_form:853-872`), so the person can edit the item. But they are never asked whether they may *view* it. Rendering is per viewer, so no visitor sees more. This only departs from the documented "a link a person adds must point at something they may view".

### L8 (Info; confirmed by reading). One permission for every routed type

`paths.administer` sets and regenerates patterns for every content type and term set. The alias list (`admin/src/paths.rs:46-75`, `:104-128`) shows every alias path. That includes the slugs of hidden terms, whose titles are withheld but whose paths derive from them. This is pre-existing for content. A paths administrator who may not view a term set learns its draft terms' slugs.

### L9 (Info; confirmed by reading). Sitemap scope

`sitemap_page` lists every routed type. `terms::install` grants term view to anonymous and authenticated (`kernel/src/terms.rs`, `install`). So every published term of every set, including internal classification vocabularies, is now advertised with its `/term/<id>` or alias address. The only opt-out is per-item `noindex`. This is not a confidentiality leak, since the pages were already public, but it is a change operators may not expect.

### L10 (Info; confirmed by reading). Edges of regeneration and pattern documents

- `RegenerateAliases` deserialises with `entity_type: None` (`#[serde(default)]`). A job queued before the upgrade with `subtype: "x"` would therefore apply `x` to every routed type (`changes.rs:1197-1208`). This is harmless, but differs from the new "a subtype alone means content" (`:1126`).
- `PathsSchema::validate` (`paths/mod.rs:1005-1023`) accepts `paths.pattern.<closed type>.<x>` on import. Such a document is dead, because `refresh_generated` ignores types that are not routed. It is better refused.

### L11 (Info; confirmed by reading). Rename contract notes (Scope B)

- **Plugin interface:** the renames change hook names (`entity.*.presave` → `before_save`, `predelete` → `before_delete`, `bundle.*` → `subtype.*`) and payload keys (`bundle` → `subtype`, `langcode` → `language`). `SUPPORTED_API_VERSIONS` is still `["0.2", "0.1"]` (`plugin/src/manifest.rs:21`).
  - **Old hook names:** a plugin built against the old names is not delivered those hooks (they are unclassified).
  - **Old payload keys:** a `restrict_query` or access handler that keys on `bundle` or `langcode` now reads `undefined`. Depending on the plugin's logic, that fails open.
  - **Exposure:** nothing has been released (commit messages), so no such plugin exists today.
  - **Fix:** bump the interface version at the next release so old components are refused rather than silently miswired.
- **Namespace:** `bundle` was dropped from the reserved hook namespaces in favour of `subtype` (`hook_policy.rs` `RESERVED_NAMESPACES`), so a plugin named `bundle` may now own `bundle.*`. Nothing fires there. Harmless.
- **Migrations** were edited in place (columns `subtype`, `language`, `rendition`, `position`). Correct for an unreleased schema, but a development database created earlier fails at query time rather than at start.
- **Signing purpose:** it changed from `image_style` to `image_rendition` (`media/src/derivatives.rs:29`). Every rendition URL signed earlier, including those inside cached pages, stops verifying. Fail-closed.
- **Checked and consistent:** `FROZEN_ENTITY_KEYS`, `payload_entity_types`, `ENTITY_EVENTS`, `CAPTURED_FIELDS` (`events.rs:79-94`), the cache context names, the config prefix `subtype.` and the plugin host write allow-list (`host.rs:363`). The `[media]` settings keep `deny_unknown_fields`, so a leftover `styles` key refuses to start.

---

## Test quality

- **No mutation record.** None of the six `attack_…` tests in `term_paths.rs` records a mutation run (rule 11). I could not check whether each fails with its guard reverted.
- **Each test asserts what its name claims, with these gaps.**
- **`attack_a_hidden_term_is_not_found_through_any_door`:** compares the full Inertia shape and `Location` against an unknown path, the sitemap, a menu and the API. It does not cover:
  - a hidden term's *translation id* at `/term/<id>` or `/content/<id>`;
  - breadcrumbs or `hreflang`;
  - a visible child whose old alias names a now-hidden parent (L1).

  It also *asserts* that an unpublished term gets an alias (L2).
- **`attack_terms_and_items_share_one_namespace`:** covers a manual collision, a generated collision, reserved manual aliases and an in-process concurrent save. It does not cover:
  - a pattern whose *rendered* first segment is reserved (a parent titled `admin`; `generate`'s `is_reserved` check is untested for `{parents}`);
  - a listing claim;
  - automatic-redirect squatting (L3);
  - language prefixes (L5).

  The concurrency case runs in one process. It does not show the cross-instance behaviour of the path write lock on MySQL or MariaDB.
- **`attack_hidden_parents_and_fields_never_name_a_public_address`:** tests visibility only at creation. It does not cover a parent hidden afterwards, translations, or a term in review stages with a pending title. Registering a `probe` read hook also puts these pages on the uncached path, so the anonymous layout cache is not exercised for the hidden-field case. The roadmap already says no test observes that cache.
- **`attack_a_limited_editor_changes_no_other_address`:** accepts `403 | 404`, which is fine. It does not cover typed-in terms (L3).
- **`attack_a_menu_links_only_terms_its_editor_may_view`:** covers new links and kept links. It does not cover retargeting a kept link, moving a link to another menu, or the form's "add to menu" (L7).
- **`attack_an_alias_of_a_closed_type_is_not_found`:** good. It writes behind every writer's back and checks pages and the API.
- **Existing tests:** the changes to `paths.rs`, `fourteenth_review.rs`, `fifteenth_review.rs`, `features_together.rs`, `listings.rs` and the CLI tests are signature updates (`save_pattern(…, "content", …)`, `alias_of("content", …)`). I found no assertion removed or weakened.

## Docs honesty

- **ROADMAP line ticked.** The ROADMAP line "Menus, term sets, pieces and layouts" is now `[x]`, with the term-path work "written, awaiting independent verification". That follows the project's convention. However:
  - **Browser spec status:** the tick does not mention that `frontend/e2e/term-paths.spec.ts` was written (`71793da`). Other lines say when a spec was not run. No doc says whether this one ran.
  - **"{parents} naming only what a visitor who is not signed in may see":** true at generation time only (L1). The open item under Terms should say so, and should list L2–L5.
- **ARCHITECTURE.md "Routed types" and "Patterns":** both match the code. A clause is missing: the visibility used is the visibility at the item's (or parent's) last save, and redirects keep old addresses.
- **Tenth review A11:** the roadmap's updated note (term pages now cached like items, no test observes it) is accurate.

## Go / no-go

**(a) Enabling term aliases and menu links on a site with non-public terms: conditional go.**

- **Menu links, resolution, the sitemap, the API and the layout cache:** go. They hide non-public terms from every viewer.
- **Alias patterns:** no-go for term sets whose *titles* are confidential while unpublished (L2), or whose parents may be retracted (L1), until L1 and L2 are fixed. Until then, either:
  - avoid `{parents}` on such sets, and prune redirects after any retraction; or
  - give such sets no pattern.
- **Patterns without a fixed prefix:** do not give a term set a pattern without a fixed first segment (`{title}` alone) while typed-in terms are allowed (L3).
- **`{language}`:** do not use it with URL-prefix language resolution (L5).

**(b) The renames: go.** No security-relevant mismatch was found. Bump the plugin interface version before the first release (L11).

---

## Status of the findings (fix pass, 2026-12-17)

Fixes written by the fix pass on branch `worktree-agent-a138a34f55a42317b`, **awaiting independent verification** (`docs/AGENTS.md` rule 11: a finding is fixed only when an independent reviewer confirms it). "Seen failing" means the exploit test was run against the code this review read and failed; "mutation" means the guard was then removed, the named test failed, and the guard was restored. Tests are in `crates/corlith-admin/tests/term_paths.rs` unless named otherwise.

| ID | Status | What changed | Tests (seen failing first / mutation) |
|---|---|---|---|
| L1 | Partly (twenty-second review: N1, N2, N5); second fix pass written, awaiting verification — rest in the ROADMAP | A generated alias records the items whose titles it names besides its own item's (`sources`, kept by the redirects it leaves; paths migration `0004_address_sources`). An alias or redirect answers — page, redirect, links, sitemap, web API — only while each source may still be named to a visitor who is not signed in (`paths::sources`, asked on every answer, cached per change counter); otherwise it answers like an unknown path for everyone and the item's regeneration is queued. Regeneration removes (leaves no redirect at) every address of the item naming a hidden title. A term's `{parents}` also asks field access on a translation's own version. Content aliases name no other item, so they do not have this weakness. | `attack_a_parent_hidden_later_names_no_public_address` (unpublished, deleted, field access changed without a save), `attack_a_hidden_parent_translation_names_no_public_address`; both seen failing (301 at the old address); mutation: sources decided always public → both fail; stale addresses not removed → the first fails |
| L2 | Partly (twenty-second review N3; second fix pass written, awaiting verification); manual aliases of drafts and role-restricted items remain (owner decision, ROADMAP) | Only published versions claim addresses: an unpublished item or translation gets no generated alias, and one hidden again keeps the alias it had whatever its title becomes (`paths::holds_back`, both generators: the after-save handler and the item form). | `attack_a_draft_claims_no_address` (seen failing; mutation: `holds_back` false → fails); `attack_a_hidden_term_is_not_found_through_any_door` changed (see below) |
| L3 | Fix written | `store::taken` counts another item's automatic redirects as taken for every writer; the item's own old addresses stay its own. Only the alias editor of an actor who also holds `redirects.administer` may take one over (`AliasRequest::displace`), audited with the redirect displaced. The item form never displaces. | `attack_a_new_alias_never_takes_another_items_redirect` (seen failing: the tag took `/old-offer`; mutation: other items' automatic redirects free → fails); paths `store.rs` `a_changed_alias_redirects_to_the_item` changed (see below) |
| L4 | Partly (twenty-second review N1, N7; second fix pass written, awaiting verification) | `paths.follow_term` is queued by a term *update* only when the set's pattern uses `{parents}` and the title, publication, parent or language changed, and the term has children; one job waits per term (a tree save queues one for the set, `paths::by_tree`); the job gives up its unique key when it starts (`JobContext::release_unique_key`, jobs crate), so a change during the run queues the next job (the admitted dedupe window is closed); automatic redirects are capped per item and slot (`paths.settings` `redirects_per_item`, default 10, 1–1000, on the settings page); the job's changes are audited `paths.alias.follow` (system actor). Found on the way: `enqueue_regenerate` recorded "queued" after queueing, so a fast worker's "done" was overwritten — now recorded first. | `the_follow_job_runs_only_when_needed_and_redirects_are_capped` (seen failing: a job was queued without any pattern; mutations: queued whatever the pattern → fails; redirects not capped → fails); paths `store.rs` `automatic_redirects_are_capped_and_keep_their_sources` |
| L5 | Confirmed and fix written | Confirmed by a test: a French term under `{language}/{title}` got `/fr/pomme`, unreachable (the visitor at `/fr/pomme` gets the article `/pomme` in French). Each configured language's URL prefix is now a claim covering every path under it (`Claim::below`, owner `language.<code>`), so the store's one "is this path taken" check refuses an alias (any suffix), a redirect source or a listing page there for every writer; the item form and the alias editor refuse, and generation avoids, such an alias first from the language settings; saving or importing languages is refused when an address already starts with a prefix; startup adopts the claims and `corlith db check-paths` reports addresses under a prefix (`paths::under_language_prefixes`). | `attack_an_address_never_starts_with_a_language_prefix` (seen failing; mutation: the settings check and the store's claim check both removed → fails — they are two layers of one rule, so neither alone fails it); paths `store.rs` `a_claim_below_a_prefix_holds_every_path_under_it` |
| L6 | Fix written | The follow job and the regeneration log and skip a version whose alias cannot be made (a validation refusal: every suffix taken, or under a language prefix) instead of failing; other errors still fail the job. | `attack_a_parent_title_never_takes_a_claimed_or_reserved_path` (seen failing: the descendant after the failing one kept its old address; mutation: a refusal stops the job again → fails) |
| L7 | Fix written | The item form's "add to menu" runs the menu editor's check (`check_new_targets`): a new link must point at an item its author may view. | `attack_the_forms_menu_placement_links_only_what_its_author_may_view`, written in the twenty-second review's fix pass (see its mutation record); before it: no dedicated test (an editor who may edit but not view an item was not constructed); the shared check is covered by `attack_a_menu_links_only_terms_its_editor_may_view` |
| L8 | Partly | Since L2 a draft has no generated alias, so the alias list no longer shows draft slugs. It still shows the paths of hidden items that were published once and of drafts' manual aliases, and its search matches them. | ROADMAP open item |
| L9 | Not fixed | No per-set sitemap opt-out (a feature and an owner decision). | ROADMAP open item |
| L10 | Fix written | A queued regeneration naming a subtype alone means content (as when it is queued); a pattern document of a type without public pages is refused on import (`PathsSchema`). | kernel unit tests in `paths` |
| L11 | Partly | `bundle` is reserved again as a hook namespace. The plugin interface version is **not** bumped: see the ROADMAP open item. | ROADMAP open item |

Tests changed: `attack_a_hidden_term_is_not_found_through_any_door` asserted that an unpublished term gets `/secret-plan` (the L2 weakness); it now asserts a never-published term has no alias and tests the same doors on a term that was published, renamed (leaving a redirect) and then hidden. Paths `store.rs` `a_changed_alias_redirects_to_the_item` asserted that another item takes a path an automatic redirect holds (L3); it now asserts the next free suffix, and that only `displace` takes it. Admin `fifteenth_review.rs` `attack_a_slot_redirect_cannot_confirm_a_hidden_translations_slug` retitled a hidden translation and expected its alias to follow (L2 now holds it); it now retitles while published, then hides, so the hidden slot redirect is still tested.

Mutation checks of the tests that existed before this pass (none had a recorded run): `attack_a_hidden_term_is_not_found_through_any_door` fails with the visibility check of item redirects removed; `attack_terms_and_items_share_one_namespace` fails with the reserved-prefix check of explicit aliases removed; `attack_hidden_parents_and_fields_never_name_a_public_address` fails with the view check of `{parents}` removed; `attack_a_menu_links_only_terms_its_editor_may_view` fails with the menu editor's view check removed. `attack_a_limited_editor_changes_no_other_address` did **not** fail with `paths.administer` replaced by `admin.access` in the alias editor and its admin route check removed (other layers still refuse the limited editor; not traced further). `attack_an_alias_of_a_closed_type_is_not_found` was not mutation-checked (its guards are layered: the routed check, then the closed-type refusal of every generic load). The new `attack_a_pending_title_names_no_address` holds on the code this review read (by reading, as Part 1 says); it did **not** fail with the item form's re-read of the row removed (the save already hands the form the row), so no single guard is shown to be what it tests. Each mutation was restored and the tree checked clean.

Suites after the last change (crates paths, jobs, plugin, kernel, admin, cli, `--all-features`): PostgreSQL 1523 passed, MySQL 1523 passed, MariaDB 1523 passed, SQLite 1522 passed and 1 failed (`two_instances_fire_a_scheduled_job_once`, a schedule fired twice; passed in three reruns; recorded in the ROADMAP). Frontend typecheck, lint and Vitest (857 tests) pass. Playwright specs were not run.

**Update after the twenty-second review (2026-12-17).** That review found L1, L2 and L4 only partly fixed (N1–N5, N7). The second fix pass (status table in `2026-12-17-twenty-second-review.md`) changes the statuses above accordingly; what each of L1, L2 and L4 still lacks is in `docs/ROADMAP.md` "Open items". Since that pass the "What changed" of L1 is partly superseded: the regeneration is no longer queued by a visitor's request (it is queued by the parent's save and by gate changes of who may see what), and addresses naming a hidden title are kept as redirects that answer nobody instead of being removed.
