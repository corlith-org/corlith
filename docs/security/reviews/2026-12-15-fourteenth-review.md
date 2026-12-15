# Fourteenth-pass security review — 2026-12-15

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading `foundation` at `1b5d054` with `git show`, `git diff 5834abd 1b5d054`, `git grep` and file reads. The reviewer wrote none of this code.

**Scope.**

1. The thirteenth-review fixes claimed in `docs/ROADMAP.md` "Open items": D1–D17, D19–D21, D23–D25 and D29.
2. The integration work in `5834abd..1b5d054`:
   - language-aware placement pieces (`translation::shown`, `localize_in`, `language::resolve::page_path`/`unprefixed`, the pieces cache key);
   - the theme option-class scoping (`.corlith-themed.theme-x`);
   - `APP_COLOURS`/`colour_declarations`;
   - shared-prop ownership;
   - the Playwright axe change.
3. New issues in cache keys, language-prefix stripping, fallbacks and pieces.

Line numbers are at `1b5d054`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** plausible from the code, but it depends on runtime, browser or concurrency behaviour that was not observed.
- Comments, docs, test names and commit messages were treated as claims, not evidence.

Under `docs/AGENTS.md` rule 11, "fixed" here means "fixed by reading". The exploit tests named in the roadmap still have to be seen to fail with each guard reverted.

**How the work was split.** Three delegated passes each read one area independently:

1. translations (D1–D3, D5, D19–D21, D23);
2. themes and packages (D6, D8–D10, D15–D17, D24, D25, D29, and the colour and scoping integration);
3. paths, media, schedules, pieces and prefixes (D4, D7, D11–D14).

I spot-checked these against the source:

- E1: `display.rs:483-504` and `translation.rs:455-476`;
- E4: `tokens.css:24-67` and `app.css:84`, `:557`, `:567-570`;
- E5: `resolve.rs:333-363` and `:411-433`;
- the D8 layer: `app.css:275-284` and `:425-439`;
- E11: `frontend/e2e/themes.spec.ts`.

---

## Summary

- **Thirteenth-review fixes:**
  - **Fixed at the invariant (by reading):** D1, D5, D6, D7, D10, D11, D12, D14, D16, D20, D24, D25, D29.
  - **Fixed for the reported paths, with residuals:**
    - D2 and D3: field access on per-language fields is still decided on the translation alone (E1).
    - D4: the cross-slot check is not enforced by a constraint (E7).
    - D9: fixed for `Auth/*`; D30 is still open, and the state colours are unchecked (E4).
    - D13: the takeover case is fixed; the unpublish symmetry is called "design" without the owner's agreement.
    - D15 and D17: residuals listed under E12.
    - D19: correct when the importer administers languages, but it now over-revokes (E6).
    - D21: `source` only.
    - D23: access decisions are fixed; `view_restriction` still reads the stale owner (E12).
  - **Bypassable:** D8. The focus ring is defeated with `clip-path` or a transition delay, without touching `outline` (E2).
- **Translations:**
  - **What holds:** the core invariant now holds for permissions, access hooks, `restrict_query`, publishing, schedules, previews, the sitemap, hreflang and pieces. A translation is visible, editable, listable and completed only where its original is, for the same principal, and deny wins.
  - **What fails:**
    - Field-access hooks still see only the translation row for per-language fields (E1, Medium, conditional).
    - A translation's language-slot alias is published to everyone, unpublished translations included, so an embargoed title's slug leaks (E3).
- **Themes:**
  - **What holds:** the no-script, no-fetch, no-route and no-data guarantees, and the "credential pages take colours only" change.
    - The option-class scoping does not escape the root.
    - The theme's `--color-*` variables are scoped to `.corlith-site` and never reach the admin.
  - **What fails:**
    - The accessibility guarantee "keyboard focus stays visible whatever a theme does" fails again, through properties the protect layer does not cover (E2).
    - On credential pages the theme sets the background, but Corlith's error and required-field colours are never checked against it (E4).
- **Prefixes and caches:**
  - **What holds:** prefix stripping is exact, case-sensitive and done once. The pieces cache key carries the language, page kind, bundle and path, and it is bypassed for signed-in, preview and error requests.
  - **What fails:** when an account's admin language preference applies, `page_path` keeps the URL prefix, so `/fr/admin/...` is treated as a public, themed path (E5).

**Counts (new findings):** 0 High, 1 Medium, 2 Low-Medium, 4 Low (one suspected), 5 Info.

---

## Part 1 — thirteenth-review fixes: verdicts

| ID | Verdict | Evidence (`1b5d054`) | Bypass / what remains |
|---|---|---|---|
| D1 | **Fixed at the invariant** | `access.rs:951-1006` `allows_version` requires `allows_item(View, original)` first: permissions, restrictions and hooks. `complete` is private; its only caller is `completed` (`translation.rs:434-476`), which re-checks the original. All of these go through it: `shown`, `load_shown`, `translation_page` (`:536-553`), `language_links` (`paths/layout.rs:570-595`), the admin preview (`admin/editor.rs:210-213`), and the sitemap (`query.rs:645-666` adds the original's clause to `every_row`). `check_version_publish` (`access.rs:1033-1057`) applies to create, update, revert, `update_many` and scheduled runs. `cancel_on_unpublish` cancels the translations' publish schedules (`schedule.rs:707-739`). | Plugin host writes (`host.rs:306-349`) skip the publish rule (Info: plugins are trusted by capability). E10: edits to an already-published translation of an unpublished original go live unreviewed on republish. |
| D2 | **Fixed for access hooks and `restrict_query`; not for field access** | Hooks receive `original` (`access.rs:899-918`, `:1004`, `:653-658`, `:1222`); deny wins. Query restrictions are ANDed on the translation row and its original (`query.rs:636-666`, `:715-725`), and lists, totals and counts share the where-clause. | **E1:** `view_fields` and `load` hooks still decide on the translation row only. E9: allow-list restrictions now hide every translation (fails closed, but contradicts the doc comment). |
| D3 | **Fixed for shared fields** | `completed` checks shared fields against `visible_fields(original)` and per-language fields against `visible_fields(translation)` (`translation.rs:459-475`). Translators need View on the original. | Per-language fields are never intersected with the original's visible set (E1). |
| D4 | **Fixed at the invariant, with a race residual** | `paths/src/store.rs:516-529` (`reaching`/`in_reaching`) widens `taken()` (`:535-563`): a language slot checks itself and `und`, and `und` checks every slot. It is decided by item id (`changes.rs:816-818`). `save_redirect` (`:888-902`) refuses a path held in any slot. Every alias writer goes through `assign_alias`: `set_alias`, `apply_form`, `refresh_generated` and `write_alias`. | **E7 (suspected):** check-then-insert against a `(langcode, path)` unique key, so concurrent writes on PostgreSQL or MySQL can both commit. **E8:** collisions stored before the fix persist and are not reported. |
| D5 | **Fixed at the invariant** | Creating a translation asks the original's Update hooks (`access.rs:1217-1223`), and so does every non-View operation on a version (`:988-994`). | Info: the cascade-delete path (`:637-658`) passes `original` but does not ask its Update hook. Unreachable without a direct delete, which has passed `allows_version`. |
| D6 | **Fixed at the invariant** | `check_same_kind` (`plugin/src/manager.rs:5054-5075`) compares with the record and the running manifest, and an unreadable manifest never passes. It runs again after the compile (`:1992-1994`). Approve (`:2863`) and activate, rollback and recover (`:3952`) take the kind from the package. `code_ids` (`kernel/src/plugins.rs:156-160`) counts any record holding grants or an artifact as code. | — |
| D7 | **Fixed at the invariant** | `media/src/hooks.rs:197-204` keys `before` by `(field, id)`, and `:229` checks it. Hidden fields are always kept from storage (`access.rs:1316`, `:1366-1390`), so "same field" implies "a field the writer could already reach". Composition parts and drafts take the same path. | — |
| D8 | **Fixed for the reported payloads; bypassable** | The rules are `!important` inside `@layer corlith-protect` (`app.css:275-284`, `:425-439`). The root `.corlith-site` and its `::before`/`::after` are covered, and `.corlith-site` is the same element as `.corlith-themed` (`SiteShell.tsx:115`). `outline-offset` is important. `all !important` is refused (`css.rs:372-382`). | **E2:** `clip-path:inset(0)` clips the outline. A transition delay on the `outline-*` properties holds the ring at width 0, because transitions outrank layered importants, under reduced motion too. `::marker` and `::first-letter` are not in the reduced-motion list. |
| D9 | **Fixed for `Auth/*`** | `account_token_stylesheet` (`settings.rs:288-294`) carries colours only; it is chosen by the server (`themes/mod.rs:668-673`) and the client (`theme.ts:64-67`). `RESERVED_FAMILIES` is checked at validation (`spec.rs:403`) and again at output (`settings.rs:246`, `:318`). | D30 is open: errors on `Auth` routes and unknown components get the full theme. **E4:** the state colours on credential pages are not checked against the theme's background. |
| D10 | **Fixed** | `placements.administer` is `.restricted()` (`themes/mod.rs:143`). | — |
| D11 | **Fixed at the invariant** | `schedule.rs:241-257`: `seen_revision == stored.revision_id`, otherwise a 422, and `base = seen`. A missing revision fails closed. `ScheduleFields.tsx:23` sends it; `set` has one caller (`editor.rs:508`). | A save between the read and the insert leaves `base` behind the current revision, and the run is skipped (fails closed). |
| D12 | **Fixed at the invariant** | `unconfirmed_change` (`schedule.rs:621-629`) compares revision ids, not clocks. `follow_own_save` (`:634-662`) is a compare-and-swap limited to the scheduler's own saves on the bound revision. | A lost follow skips the run (an availability cost only). |
| D13 | **Takeover fixed; unpublish symmetry not done** | The run's save carries `run_log` in the same write (`:580-590`). `already_performed` (`:516-524`) skips on takeover. `finish` is a compare-and-swap on the run's own claim (`:795-810`). | A pending unpublish still unpublishes over a manual republish. The module docs (`:27-28`) call this design. Under rule 11 that needs the owner's agreement; until then it is open. |
| D14 | **Fixed at the invariant** | `access.rs:1356-1404`: kept = hidden ∪ (bundle fields − `offer(...).fields()`). It fails closed without the display service. `revert_keeping` checks that the revision belongs to the entity (`entity/src/service.rs:810`). | — |
| D15 | **Fixed for the reported path** | A miss compiles only the site's theme (`serve.rs:80-83`, `:104-107`). Compiles are single-flight, and read failures are remembered. | E12: each rotating-fingerprint miss on `/theme-tokens` still costs a config read, a settings read and a token computation. A transient read error is remembered until the 16-entry flush or a restart. |
| D16 | **Fixed at the invariant** | `file()` and `tokens_file()` require `entry.identity == running_identity(id)`. | — |
| D17 | **Fixed for uninstall and import** | `governance/plugins.rs:678-692` clears `theme.site` on uninstall, through its only caller. The import validator refuses a theme that is not running. | E12: `SiteTheme` is not bound to the publisher. An approved upgrade that changes the signer stays the site's look with no `theme.activate` and no activation audit entry. |
| D19 | **Fixed, but over-revokes** | `governance/mod.rs:2569-2578`, `language/mod.rs:622-640`. | **E6:** computed from the archive alone, so a partial-authority import revokes every language's translate grants, or is refused. |
| D20 | **Fixed at the invariant** | `language/resolve.rs:283-292`: the source is Header whenever `accept_language` is on, so the page carries `Vary: Accept-Language`. | — |
| D21 | **Fixed for `source` only (as stated)** | `translation.rs:695-702` checks it before any write. | The state row is still written outside the transaction (open on the roadmap). |
| D23 | **Fixed for access decisions** | `permitted` uses the original's owner (`access.rs:995-996`, `:648-650`), and `translate_own` uses `Original(Owner)` (`:426`). | E12: `view_restriction`'s `edit_own`/`delete_own` branch (`:400-406`) still matches the stale stored owner. It fails closed for the new owner, and the old owner gains nothing user-visible. |
| D24 | **Fixed at the invariant** | `NON_TEXT_PAIRS` (`settings.rs:38`, checked at `:98-110`) applies in spec validation (`spec.rs:467`) and settings validation (`settings.rs:159`). `effective_tokens` falls back to checked defaults on apply, import and preview. | See E4 for the colours that are still not checked. |
| D25 | **Fixed at the invariant** | `css.rs:1519-1527` refuses `+` and `~` immediately after the root, or after an option-class root. `option_classes` (`css.rs:2081-2092`) accepts only leading `.theme-…` chains with no combinator before them. | — |
| D29 | **Fixed** | `font_stack` writes a family only if `is_family && !is_reserved_family` (`settings.rs:241-251`); `@font-face` families are checked again at output (`:317-320`). | — |

D18, D22, D26 and D27–D34 were not claimed fixed and were not re-reviewed, apart from D30, which is noted under D9.

---

## Part 2 — new findings

| ID | Title | Severity | Basis |
|---|---|---|---|
| E1 | Field-access and `load` hooks decide a translation's per-language fields on the translation row alone | Medium (conditional on a field-access or load module) | confirmed by reading |
| E2 | The focus ring is defeated without touching `outline` (`clip-path`, transition delay); `::marker` escapes reduced motion | Low-Medium | filter acceptance confirmed by reading; browser effect suspected |
| E3 | A translation's language-slot alias is published to everyone, so an unpublished translation's slug leaks | Low-Medium | confirmed by reading |
| E4 | Credential pages: the theme sets the background, but Corlith's error and required colours are not checked against it | Low | confirmed by reading |
| E5 | With an admin language preference, `page_path` keeps the URL prefix: `/fr/admin/...` is treated as a themed public path | Low | confirmed by reading |
| E6 | A partial-authority config import revokes every language's translate grants, or is refused | Low | confirmed by reading |
| E7 | D4's cross-slot uniqueness is check-then-insert, with no constraint | Low | suspected (race) |
| E8 | Alias collisions made before D4 persist unreported | Info | confirmed by reading |
| E9 | Allow-list access restrictions hide every translation (fails closed, contradicts the doc comment) | Info | confirmed by reading |
| E10 | Edits to a published translation of an unpublished original go live unreviewed on republish | Info | confirmed by reading |
| E11 | The axe scan excludes `.formatted-text` entirely, colour contrast included | Info | confirmed by reading |
| E12 | Residuals of the D fixes (D5, D13, D15, D17, D23, plugin host publish rule) | Info | confirmed by reading |

### E1 (Medium, conditional; confirmed by reading). Field-access and `load` hooks decide a translation's per-language fields on the translation row alone.

- **What:** D2 moved access hooks and `restrict_query` onto the original, but field access did not move.
  - `visible_fields` (`crates/corlith-kernel/src/display.rs:483-504`) sends hooks a payload whose `id` and `entity` are the translation's, with no `original`.
  - `completed` (`crates/corlith-kernel/src/language/translation.rs:465-475`) keeps a per-language field when `on_version` contains it, and never intersects that with `on_original`.
  - These readers decide on the translation the same way: the API GET of a translation id, edit forms, signed file URLs, and `media.may_view` for files in per-language fields.
  - The entity a `load` hook sees for a translation is also the bare row (`translation.rs:415`).
- **Exploit:**
  1. A field-access module hides the per-language field `internal_summary`, or a per-language private file field. It hides it on items whose shared `audience` is `"staff"`, or on a list of item ids.
  2. On the `fr` translation the shared value is absent and the id differs, so the module hides nothing.
  3. An anonymous visitor reads the French `internal_summary` at `/fr/<alias>` and through the API by the translation's id. They fetch the per-language private file through `/files/<id>`.
- **Fix (invariant: a field of a translation is visible only if it is visible on the translation and on its original; hide wins):**
  - Give `view_fields` and `load` hooks `original` for a translation, as access hooks already have.
  - Make `visible_fields(principal, translation)` intersect with `visible_fields(principal, original)` for every field, so that `completed`, the API, forms and `may_view` all inherit it.
- **Exploit test (`crates/corlith-kernel/tests/fourteenth_review.rs`):**

```rust
#[corlith_db::test]
async fn e1_field_access_on_the_original_hides_per_language_fields_of_its_translations(db: Db) {
    // test module: view_fields hides "summary" (per_language) when entity.id == X or fields.audience == "staff"
    let app = app(db).await; let ctx = app.context(); configure_fr(ctx).await; stories(ctx).await;
    let x = published_story(ctx, json!({"audience": "staff", "summary": "EN"})).await;
    let fr = add_published_fr(ctx, &x, json!({"summary": "SECRET-FR"})).await;
    let anon = anonymous(ctx).await;
    let shown = translation::shown(ctx, &anon, &x, Some("fr")).await.unwrap().unwrap();
    assert!(!shown.fields.contains_key("summary"));
    assert!(!ctx.display.visible_fields(&anon, &fr, &bundle(ctx).await).await.unwrap().contains("summary"));
    assert!(!get_text(&app, &format!("/api/v1/content/{}", fr.id)).await.contains("SECRET-FR"));
}
```

### E2 (Low-Medium; filter acceptance confirmed by reading, browser effect suspected). The focus ring is defeated without touching `outline`, which breaks the D8 invariant again.

- **What:** the protect layer guarantees the `outline` declarations and the animation and transition *durations*. It does not guarantee that the ring is painted.
  - `clip-path` is allowed (`crates/corlith-theme/src/css.rs:161`, `:408`), and clipping an element also clips its own outline.
  - `transition` and `transition-delay` are allowed without `!important` (`css.rs:345-350`). The reduced-motion rule resets `transition-duration`, never `transition-delay` (`frontend/src/styles/app.css:425-439`). The transition origin outranks every important declaration, layered ones included.
  - The pseudo-elements `::marker` and `::first-letter` are allowed (`css.rs:510-517`) but are not in the reduced-motion selector list.
- **Payloads, which pass the filter by reading:**

```css
a, button, input, select, textarea { clip-path: inset(0) }                 /* ring clipped away */
a, button, input { transition: outline-width 0s 31536000s, outline-color 0s 31536000s }
                                         /* ring held at its before-change value for a year, reduced motion or not */
@keyframes theme-x { to { transform: translateX(2em) } }
li::marker { animation: theme-x 1s infinite }                                /* unprotected motion */
```

- **Impact:** a WCAG 2.4.7 failure on every themed public page, against a guarantee `ARCHITECTURE.md` and `app.css` make. No data is disclosed.
- **Fix (invariant: Corlith's focus indicator is painted whatever a theme does):**
  - In `@layer corlith-protect`, add `.corlith-site :focus-visible { clip-path: none !important; mask: none !important; transition: none !important; opacity: 1 !important; visibility: visible !important }`. An important layered declaration beats the theme's, and `transition: none` there removes the transition origin for that element.
  - Under reduced motion, also reset `animation-delay` and `transition-delay`, and add `*::marker` and `*::first-letter` to the selector list.
  - Add `clip-path`, `mask*`, `opacity` and `visibility` to the properties the filter refuses inside `:focus`/`:focus-visible` selectors, as defence in depth.
- **Exploit test:**
  - `frontend/src/styles/protections.test.ts`: the protect layer sets `clip-path` and `transition` on `:focus-visible`, and covers `::marker`.
  - Playwright (`frontend/e2e/themes.spec.ts`): inject a theme sheet with each payload, tab to a link, and assert that `getComputedStyle(el).clipPath === "none"`, that `outlineWidth === "3px"` immediately after focus, and that the computed animation duration of `li::marker` under reduced motion is `0.01ms`.

### E3 (Low-Medium; confirmed by reading). A translation's language-slot alias is published to everyone, so an unpublished translation's slug leaks.

- **What:** the language slot's address is emitted with no visibility check on the version it names.
  - `PathService::address_in` and `addresses_in` (`crates/corlith-kernel/src/paths/mod.rs:712-735`) return the `fr` slot alias regardless of whether the viewer may see that translation.
  - These consumers use it:
    - the language switcher, which emits an `href` for every enabled language (`paths/layout.rs:600-628`);
    - menu links and menu pieces (`layout.rs:78-83`);
    - the page's own path and trail (`:417`);
    - `internal_redirect`, which sends `/fr/content/<id>` with a 301 to the `fr` alias (`paths/resolve.rs:240-255`);
    - `translation::address` (`translation.rs:527-531`).
  - A generated `fr` alias is written for unpublished translations too, from the translation's title (`paths/changes.rs:845-862`, `paths/mod.rs:984-1006`). `/fr/<that alias>` resolves and serves the original as a 200 fallback, which confirms it.
- **Exploit:**
  1. Original X, "/merger", is published.
  2. A translator saves an unpublished `fr` translation titled "Fusion avec Acme — rachat 2027". It gets the generated alias `/fusion-avec-acme-rachat-2027`.
  3. Every anonymous visitor to X, and every French page whose menu links to X, carries `/fr/fusion-avec-acme-rachat-2027`. Embargoed wording leaks through URLs, search-engine crawls and referrers.
- **Fix (invariant: an address names a version only to a principal who may view that version):**
  - `address_in`/`addresses_in` take the principal and use a language slot only when `allows(principal, View, translation)`; otherwise they fall back to the site-wide alias. Consider not generating a language-slot alias until the translation is first published.
  - `internal_redirect` and alias resolution of a version the principal may not view must not reveal the slot: answer the fallback address or a 404.
- **Exploit test:**

```rust
#[corlith_db::test]
async fn e3_an_unpublished_translations_alias_is_never_shown_to_visitors(db: Db) {
    // X published (alias "/about-x"); fr translation unpublished with manual alias "/secret-fr"
    let page = get_text(&app, "/about-x").await;          // switcher, menus, hreflang
    assert!(!page.contains("secret-fr"));
    let r = get(&app, &format!("/fr/content/{}", x.id)).await;
    assert_ne!(r.headers().get("location").map(|v| v.to_str().unwrap()), Some("/fr/secret-fr"));
}
```

### E4 (Low; confirmed by reading). On credential pages the theme sets the background, but Corlith's error and required-field colours are not checked against it.

- **What:** `APP_COLOURS` (`crates/corlith-theme/src/settings.rs:252-258`) maps only text, muted, background, surface and link onto the frontend's variables.
  - The state colours stay the frontend's defaults, which switch with `prefers-color-scheme` (`frontend/src/styles/tokens.css:24-67`). They are used for:
    - field errors (`app.css:567-570`, `--color-danger-fg`);
    - the required marker (`:557`);
    - invalid input borders (`:584`);
    - `.text-danger` (`:84`);
    - borders and the primary button.
  - `TEXT_PAIRS` and `NON_TEXT_PAIRS` (`settings.rs:25-38`) never include them. `("link", "surface")` is also missing, although links sit on the surface in the header band.
- **Exploit (or plain accident):**
  - A theme sets `background = #f6aea9` (the dark-scheme `--color-danger-fg`) and `text = #000000`. Every check passes.
  - For dark-scheme visitors, sign-in, reset and registration field errors render `#f6aea9` on `#f6aea9`: invisible. The light-scheme variant is `background = #a1221a`, `text = #ffffff`.
  - Even a benign light theme gives dark-scheme visitors error text at about 1.8:1.
  - Hidden "wrong code" or "password too short" errors are a usability problem and an aid to social engineering on the pages the D9 fix meant to keep Corlith's own.
- **Fix (invariant: every colour Corlith paints on a themed background is either derived from the theme's tokens or checked against them):**
  - Either add a `danger_text` token, mapped to `--color-danger-fg` and checked at 4.5:1 on background and surface,
  - or check both schemes' `--color-danger-fg`, `--color-border` and `--color-primary` against the theme's `background` and `surface` (4.5:1 for text, 3:1 for borders).
  - Alternatively, set `color-scheme` on `.corlith-site` from the background's luminance and pick the matching state colours.
  - Add `("link", "surface")` to `TEXT_PAIRS`.
- **Exploit test:** `contrast_problems` for tokens with `background: "#f6aea9", text: "#000000"` is not empty. An axe scan of `/login` showing a field error, in both colour schemes, under such a theme, has no `color-contrast` violation.

### E5 (Low; confirmed by reading). With an admin language preference, `page_path` keeps the URL prefix, so `/fr/admin/...` is treated as a themed public path.

- **What:**
  - `unprefixed` (`crates/corlith-kernel/src/language/resolve.rs:333-350`) strips only when `language.source == Url`.
  - `apply_preference` (`:411-433`) replaces the request language with `source = Preference` on admin paths. `OriginalUri` still holds `/fr/admin/...`, set at `:317`.
  - `page_path` (`:354-363`) therefore returns `/fr/admin/...`. `shared.rs:162` treats it as a themed path and inserts the theme prop.
  - `ThemeStyles` (`themes/mod.rs:659-680`) links the theme's full stylesheets for the `Error` component.
  - The same mismatch arises when the preferred language's prefix differs from the URL's.
- **Exploit:**
  1. An administrator with `languages.choose` and a saved preference follows a link to `/fr/admin/<missing>`, or to a `/fr/admin` page they are refused.
  2. The admin-route error page renders with an untrusted theme's stylesheets and pieces.
  3. Every `Admin/*` page under `/fr/admin` carries the theme prop. Today no styles follow from it.
  4. The "admin is never themed" boundary becomes conditional on the account's preference.
- **Fix (invariant: the themed/admin decision uses the path the router routed):** record the stripped path in its own request extension in `resolve()`, independent of the language's `source`, and have `page_path` use it.
- **Exploit test:** an account with a `fr` preference and `languages.choose` requests `GET /fr/admin/nope`. The props carry no `theme`, and the HTML has no `data-theme-style` link.

### E6 (Low; confirmed by reading). A partial-authority configuration import revokes every language's translate grants, or is refused.

- **What:**
  - `retired_by_import` (`crates/corlith-kernel/src/language/mod.rs:622-640`) computes the post-import language settings from the archive alone.
  - `stage` keeps stored documents the importer does not administer (`config_transfer.rs:470-473`), so `language.settings` is unchanged. A missing document parses as the defaults, so every non-default language counts as removed.
  - `governance/mod.rs:2569-2577` then revokes `language.<code>.translate` from every role, audited as an import.
  - `language::check_import` (`:601-605`) shares the blind spot: if content exists in those languages, it refuses the whole import.
- **Exploit:** an account with config import and only `menus.administer` imports a menus-only archive. Every translator silently loses their language grants, although the languages still exist.
- **Fix (invariant: an import's effects are computed on what is staged, the kept documents plus the imported ones, never on the archive alone):** derive the post-import settings from the staged set, or skip both checks when the importer does not administer `language.settings`.
- **Exploit test:** an importer without `languages.administer`, a stored `fr`, and an archive without `language.settings`. Afterwards `fr` exists and the role still holds `language.fr.translate`. With `fr` content present, the import succeeds.

### E7 (Low; suspected race). D4's cross-slot uniqueness is check-then-insert, with no constraint behind it.

- **What:**
  - `taken()` (`crates/corlith-paths/src/store.rs:535-563`) checks, then `assign_alias` inserts (`:745-764`).
  - The only unique key is `(langcode, path)` (`paths/schema.rs:48`).
  - `begin_write` serialises only on SQLite (`corlith-db/src/db.rs:304-313`), and `write_alias` (`paths/mod.rs:921-940`) takes no governance lock.
- **Exploit:** on PostgreSQL or MySQL, a translator saves a `fr` alias `/pricing` at the same moment an editor writes `/pricing` to `und` for another item. Both commit, and `/fr/pricing` serves the translator's page, which is D4 again.
- **Fix:**
  - A `path_claims(path)` table with a unique key, which every slot inserts into in the same transaction, owned by one item.
  - Or a per-path advisory lock or `SELECT … FOR UPDATE` on a path-keyed row.
- **Exploit test:** 50 concurrent pairs of `und` and `fr` writes of the same path on every backend. Afterwards, no path is held by two items.

### Info

- **E8 (confirmed).** Alias collisions stored before the D4 fix persist. Nothing detects or reports them, and language slots still resolve first (`paths/mod.rs:656-676`). Add a startup or migration check that lists them in the admin.
- **E9 (confirmed).** `query.rs:636-643` still applies access restrictions to the translation row as well as to its original (`:645-666`). An allow-list restriction (`Field(audience = "public")`, `Ids([...])`) is false on a translation row, which has no shared values and its own id, so every translation disappears.
  - This fails closed, but it contradicts the doc comment at `query.rs:241-246` ("decided on the original").
  - For translation rows, apply access restrictions to the original plus language-only predicates on the row, or document the behaviour.
- **E10 (confirmed).** While the original is unpublished, a translator may still edit an already-published translation: `check_version_publish` returns early when the stored status is true (`access.rs:1042`). Those edits go public when an editor republishes the original, and nothing shows them in that flow. Mark such translations for review, or list them in the republish confirmation.
- **E11 (confirmed).** `frontend/e2e/themes.spec.ts` now calls `.exclude(".formatted-text")`. That drops every axe rule for formatted text, colour contrast included, and formatted text is most of an item page's prose, which theme tokens colour. Exclude it only from author-markup rules (`image-alt` and similar), or add a contrast-only scan that includes it.
- **E12 (confirmed). Residuals of the D fixes:**
  - **D5:** the cascade path does not ask the original's Update hook. It is unreachable without a direct delete that already passed it.
  - **D13:** a pending unpublish still overrides a manual republish, and the "design" label needs the owner's agreement (rule 11).
  - **D15:** rotating `/theme-tokens` misses cost a config read, a settings read and a token computation each. A transient read error pins the built-in look until the 16-entry flush or a restart.
  - **D17:** `SiteTheme` is not bound to the publisher key. An approved upgrade with a different signer stays live with no `theme.activate` and no activation audit entry.
  - **D23:** `view_restriction`'s `edit_own`/`delete_own` branch (`access.rs:400-406`) uses the stale stored owner; use `Original(Owner(account))` as at `:426`.
  - **Plugin host writes** (`host.rs:306-349`) skip `check_version_publish`.
  - **`useThemeStyles`** runs in an effect after paint, so for one frame after a client-side visit to `/login` the public token sheet, fonts included, is still linked. The theme's own stylesheets do not match there, because `.corlith-themed` is absent.

---

## Part 3 — what holds (confirmed by reading)

- **Prefix stripping:**
  - `from_prefix` (`resolve.rs:211-241`) is exact and case-sensitive and strips one segment. `/FR/…` and `%2Ffr` are not stripped. `/fr` becomes `/`. `/fr//…` and `/fr/\…` return 404.
  - `/fr/fr/admin` routes as `/fr/admin`, which is not the admin, and `page_path` agrees.
  - `/fr/admin`, `/fr/api`, `/fr/files`, `/fr/plugins`, `/fr/login` and `/fr/theme-assets` reach their handlers with the stripped URI, so sessions, CSRF, rate limits and guards see the same path as an unprefixed request. The only divergence is E5, which is in `page_path`, not in routing.
- **The pieces cache:**
  - The key is `e{epoch}:{kind}:{bundle}:{language}:{path}` (`themes/placements.rs:393-400`), with unambiguous separators and the query excluded.
  - It is used only when `bypass_reason` is `None`, so signed-in, preview and error requests bypass it.
  - Entity writes bump the epoch (`plugins.rs:1897-1905`), translations and visibility changes included. Language settings go through governance.
- **Pieces and visibility:**
  - Content pieces go through `translation::shown` (`translation.rs:380-427`), which runs `allows(View)` on the translation, the original included. `completed` then re-checks the original and applies field visibility; E1 is the per-language gap.
  - Term pieces query with access first, and `localize_in` (`:509-522`) falls back to the already-filtered original.
  - Menu links come from `entity_access.query`; the slug leak is E3.
  - Placement path conditions are not an access boundary.
- **Theme integration:**
  - The option-class scoping (`.corlith-themed.theme-x`) admits only leading `.theme-…` chains and cannot reach siblings or ancestors.
  - The theme's `--color-*` declarations are scoped to `.corlith-site`, not `:root`. The admin never renders `.corlith-site`, and `AdminLayout` removes the theme links, so no theme colour reaches an admin page.
  - Themes still cannot declare `--corlith-*`.
  - `theme` stays an owned shared-prop key (`shared.rs:29-31`). Option classes on account pages match nothing, because `.corlith-themed` is absent there.
- **Credential pages:** the colours-only sheet holds no `@font-face` and no font variables, on full loads and on client-side visits alike.

---

## Go / no-go

**(a) Multilingual sites with translators who are not editors: conditional go.**

- **What holds:** the D1/D2/D3/D5 invariant holds by reading for permissions, access hooks, query restrictions, publishing, schedules, previews, the sitemap, hreflang and pieces.
- **Go:** on sites with no field-access (`view_fields`) or `load` module that keys on shared values or item ids.
- **No-go where such a module guards per-language fields**, until E1 is fixed.
- **Before translators may work on embargoed material:** fix E3 (an unpublished translation's slug, made from its title, is shown to everyone).
- E6 and E7 should follow.

**(b) Themes from untrusted authors: conditional go.**

- **What holds:** no script, no fetch to another origin or to an application route, no data reads, no CSP change, no theme stylesheet on credential pages or in the admin, and no theme colour in the admin.
- **Before relying on the accessibility guarantee "focus stays visible whatever a theme does":** fix E2.
- **Before calling credential pages safe from a hostile theme's colours:** fix E4.
- E5 makes "the admin is never themed" depend on the account's language preference; fix it before an untrusted theme is active on a site whose administrators use one.

---

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| E1 | Field access on translations decided on the translation row | Medium (conditional) | open |
| E2 | Focus ring defeated via `clip-path` / transition delay; `::marker` motion | Low-Medium | open |
| E3 | Unpublished translation's alias published to all | Low-Medium | open |
| E4 | Credential-page state colours unchecked against theme background | Low | open |
| E5 | `page_path` keeps prefix under admin preference | Low | open |
| E6 | Partial-authority import revokes translate grants | Low | open |
| E7 | D4 cross-slot uniqueness race | Low (suspected) | open |
| E8–E12 | See Info | Info | open |

Thirteenth-review items:

- **Fixed (by reading):** D1, D5, D6, D7, D10, D11, D12, D14, D16, D20, D24, D25, D29.
- **Fixed for the reported paths:** D2 and D3 (E1), D4 (E7, E8), D9 (E4, D30), D13 (unpublish symmetry), D15, D17, D19 (E6), D21 (state write), D23.
- **Bypassable:** D8 (E2).

## To run when the machine allows

Use a separate target directory, `CARGO_TARGET_DIR=target/agents/review14`, and run each database-backed test on every backend.

```
cargo test -p corlith-kernel --test thirteenth_review --test translations --test editorial
cargo test -p corlith-admin  --test thirteenth_review --test placements --test themes --test shared_props
cargo test -p corlith-entity --test thirteenth_review
cargo test -p corlith-paths  --test thirteenth_review
cargo test -p corlith-plugin --test thirteenth_review
cargo test -p corlith-theme
npm --prefix frontend test
cargo xtask e2e     # themes.spec.ts, placements.spec.ts, translations.spec.ts
```

**Mutation checks** (rule 11). Revert each guard alone and confirm its test fails:

- `allows_version`'s original check;
- `completed`'s re-check of the original;
- `Restriction::Original` in `query.rs`;
- `check_version_publish`;
- `cancel_on_unpublish` over translations;
- `reaching`/`in_reaching` in `taken()`;
- `check_same_kind` with an unreadable manifest;
- the `(field, id)` key in the media writer rule;
- the `seen_revision` check;
- `follow_own_save`'s compare-and-swap;
- the `corlith-protect` layer, and the `all !important` refusal;
- the root `+`/`~` refusal;
- `account_token_stylesheet` selection;
- `is_reserved_family`;
- `NON_TEXT_PAIRS`.

**Exploit tests to write first:** E1, E3, E2, E5, then E4, E6 and E7.
