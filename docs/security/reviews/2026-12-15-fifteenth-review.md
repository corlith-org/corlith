# Fifteenth-pass security review — 2026-12-15

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading `foundation` at `f1f3027` with `git show`, `git diff 5277d42 f1f3027`, `git grep` and file reads. The reviewer wrote none of this code.

**Scope.**

1. The fourteenth-review fixes claimed in `docs/ROADMAP.md` "Open items": E1–E9, E11, and the E12 residuals D5, D13, D15 and D23.
2. Two-step sign-in (`48a0bba`, merged `e33b7ef`):
   - `corlith-auth` `two_step` and `throttle`;
   - kernel `two_step` and `governance::two_step`, with `site_key`;
   - admin `two_step`;
   - the CLI reset;
   - the frontend `Auth/TwoStep*` pages and `Admin/Account/Security`.
3. The listing builder (`f047437`, `b2bdf63`, `5cb239f`, merged `eaa7728`):
   - `corlith-listing`;
   - kernel `listings`, the router fallback, feeds and the `listing` piece;
   - the web API read;
   - the admin pages and preview.
4. The integration commits `1255561..f1f3027`:
   - listing addresses through `addresses_for`;
   - `listings::shadowed` and `db check-paths`;
   - the pending sign-in read as an anonymous visitor;
   - the security page's `GET` redirects.

Line numbers are at `f1f3027`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** plausible from the code, but it depends on runtime, browser or concurrency behaviour that was not observed.
- Comments, docs, test names and commit messages were treated as claims, not evidence.

Under `docs/AGENTS.md` rule 11, "fixed" here means "fixed by reading". The exploit tests named in the roadmap still have to be seen to fail with each guard reverted.

**How the work was split.** Three delegated passes each read one area independently:

1. the E fixes;
2. two-step sign-in;
3. listings and the integration commits.

I spot-checked these against the source:

- the listing scan, `listings.rs:950-1000`;
- the language-slot redirect branch, `paths/resolve.rs:175-264`;
- the security page's enrolment on `GET`, `admin/two_step.rs:263-306`;
- `site_key`'s regeneration, `governance/mod.rs:280-308`;
- the second-step throttle, `auth/two_step.rs:733-773` and `auth/throttle.rs:137-287`;
- the protect layer and the focus refusal list, `app.css:271-287` and `css.rs:385-396`, `:1323-1357`;
- the role-mark authority check, `governance/mod.rs:2185-2201`.

---

## Summary

- **Fourteenth-review fixes:**
  - **Fixed at the invariant (by reading):** E1, E5, E6, E11, D5, D23.
  - **Fixed at the invariant, with a residual:**
    - E4: non-text colours are still unchecked (F22).
    - E7: listing saves take neither the path lock nor a check below their path (F7).
  - **Reported path only:** E8. Its query can report "no collisions" when collisions exist (F19).
  - **Bypassable:**
    - E2: the ring is clipped by an ancestor, covered by a neighbour, moved by a focus rule, or drawn in a background's colour (F3).
    - E3: a language slot's automatic redirect confirms an unpublished translation's old slug (F9).
  - **Kept and documented:**
    - E9 fails closed, and keeping it needs the owner's agreement under rule 11.
    - D13 waits for the owner's decision; only the content form says the unpublish still stands.
  - **D15:** fixed for the reported path, but the new per-process rate limit can be taken by an attacker (F15).
- **Two-step sign-in:**
  - **What holds:** I found no way past the second step for an account that already has an authenticator.
    - The pending sign-in never sets the user id, so it reads as anonymous everywhere.
    - Session ids are cycled at the password and again at completion.
    - Replay is stopped by a compare-and-swap on the last step.
    - Recovery codes carry 80 bits each, are keyed digests, and are used once by a conditional update.
    - Sealing binds the account id.
    - The second-step budget is its own throttle action, which a correct password does not clear.
    - Only the two-step flow calls `sign_in`.
  - **What fails:**
    - Whoever knows the password first enrols, for any account a role requires two-step of but that has none. Marking a role ends those members' sessions and opens that window for all of them (F2).
    - The pending setup secret is shown again on every `GET`, and confirming it needs no password, so a stolen session can take the account's second factor (F4).
    - Secrets and recovery codes stay in Inertia's unencrypted history state (F5).
    - The site key sits in the database it protects, and a value it cannot parse is silently replaced, which locks out every enrolled account (F6).
- **Listings:**
  - **What holds:** no row, count, total, sort or field value a viewer may not see leaked through any path I followed: pages, the web API, feeds, pieces, the preview, the caches, translations, the time clamp.
  - **What fails:**
    - An anonymous visitor can force an uncached scan of 500 rows, with per-row hook calls, on every listing an access hook guards (F1).
    - A listing silently takes over aliases and redirects one segment below its path and at `<path>/feed`, and its save takes no path lock (F7).

**Counts (new findings):** 0 High, 2 Medium, 5 Low-Medium (one partly suspected), 9 Low, 10 Info.

---

## Part 1 — fourteenth-review fixes: verdicts

| ID | Verdict | Evidence (`f1f3027`) | Bypass / what remains |
|---|---|---|---|
| E1 | **Fixed at the invariant** | For a translation, `display.rs:502-526` loads the original with `get_raw` and intersects the visible sets of the original and the translation; a missing original shows no field. `hooked_fields` (`:530-575`) passes `original`. `load` hooks get `originals` (`entity/service.rs:978-1004`), frozen against plugin replies (`plugin/hook_policy.rs:283-285`). Every reader goes through it: `completed` (`translation.rs:461-469`), API item and list (`api/handlers.rs:594`), revisions (`:1366-1370`), `media.may_view` (`media.rs:670`), `previewable` (`:698`), the edit form (`admin/content.rs:401`), saves (`access.rs:1346`). Listings, feeds and pieces go through `translation::shown` and then `presented::present`. | None found. The kernel `e1_…` test drives `shown`, `visible_fields`, the API and `may_view`, so it fails with the intersection reverted. |
| E2 | **Fixed for the reported payloads; bypassable** | The protect layer sets `clip-path`, `filter`, `opacity`, `visibility` and `transition` on the focused element (`app.css:278-287`). Reduced motion covers every allowed pseudo-element and resets the delays (`:434-454`). `FOCUS_HIDING` (`css.rs:389-396`) applies when a selector contains `:focus` (`:2093-2096`). `mask` is not an allowed property at all. | **F3.** The protection is per element: ancestors, neighbours, a focus rule's movement, and the ring's colour against a theme-painted box are not covered. The test only checks text in `app.css` and the filter's refusals; nothing checks the rendered ring. |
| E3 | **Fixed for addresses; bypassable as an existence oracle** | Every address is built by `slot_shown`, `alias_for` or `addresses_for` (`translation.rs:524-614`). The callers are: switcher and hreflang (`layout.rs:625-631`), menus (`:86`), the page's own path (`:419`), front-page links (`:684`), pieces (`placements.rs:410`, `:596`), the sitemap (`resolve.rs:530`), `internal_redirect` (`:303`), listings and feeds (`listings.rs:704-713`, `:1324`). A slot alias answers 404 to a visitor who may not see that version (`resolve.rs:178-187`). `address_in`, `addresses_in` and `alias_at_in` are gone. | **F9:** a slot *redirect* (`resolve.rs:250-264`) checks only that the original is visible. Info: hidden slot aliases still steer site-wide alias suffixes (F20). |
| E4 | **Fixed at the invariant for text** | `state_colours` (`theme/settings.rs:294-330`) chooses the light or dark set from the background, and danger and success text fall back to `text` below 4.5:1. `("link", "surface")` is a text pair (`:33`). | F22 (Info): border, primary and danger fills are not held to 3:1. |
| E5 | **Fixed at the invariant** | `RoutedPath` is recorded before anything else runs (`language/resolve.rs:309-316`), and `page_path` prefers it (`:372-375`). | — |
| E6 | **Fixed at the invariant** | `staged()` (`config_transfer.rs:472-483`) feeds both `check_import` and `retired_by_import` (`governance/mod.rs:2556-2557`, `:2631`). | The listing import check still uses the archive alone (F14). |
| E7 | **Fixed for alias and redirect writers; listings open** | `lock_writes` (`paths/store.rs:676-692`) is a row `UPDATE` on `path_write_lock`, held in the database, so it serialises writes across server instances. It is taken first by `assign_alias` (`:809`), which every alias writer goes through, and by `save_redirect` (`:1051`). | **F7:** `listings::save` checks `path_problems` outside the lock and never takes `path_write_lock` (`listings.rs:232-277`, `:339-352`), and `taken()` (`store.rs:696-724`) never consults listings. There is no alias-against-redirect race test. |
| E8 | **Reported path only** | `collisions` (`store.rs:339-433`); `corlith db check-paths` (`cli/db.rs:55-108`). | **F19:** `GROUP BY path HAVING COUNT(id) > 1 … LIMIT 2000` also counts one item's own aliases in two slots, so a real collision past the limit gets an all-clear and exit code 0. |
| E9 | **Kept (fails closed), documented** | The `Restriction` docs in `entity/query.rs`; test `e9_…`. | Rule 11: keeping the behaviour needs the owner's agreement. |
| E11 | **Fixed** | `themes.spec.ts` adds a whole-page `color-contrast` scan with no exclusion. | — |
| D5 | **Fixed at the invariant** | `access.rs:660-676`: the cascade asks the original's Update hooks before Delete. | — |
| D13 | **Not fixed (owner decision), now stated** | `pending_unpublish_notice` exists only in `admin/content.rs:490-498`. | Saves through the API, translation saves and plugin host saves are not told (Info). |
| D15 | **Fixed for the reported path; new residual** | Read failures expire after 30 s. Token misses are computed at most once a second per process (`themes/serve.rs:104-110`). | **F15:** random fingerprints use up that one slot. |
| D23 | **Fixed at the invariant** | `access.rs:403-415`: `AnyOf(AllOf(Translation(false), Owner), Original(Owner))`. | — |

---

## Part 2 — new findings

| ID | Title | Severity | Basis |
|---|---|---|---|
| F1 | Anonymous visitors can force an uncached 500-row scan, with per-row hook calls, on any listing an access hook guards | Medium (availability) | confirmed by reading |
| F2 | Whoever knows the password first enrols the authenticator for a required, un-enrolled account; marking a role opens that window for all its members | Medium | confirmed by reading |
| F3 | E2 bypass: the focus ring is clipped by an ancestor, covered by a neighbour, moved by a focus rule, or the same colour as a theme-painted box | Low-Medium | filter acceptance confirmed by reading; browser effect suspected |
| F4 | The pending setup secret is shown again on every `GET` for ten minutes, and confirming needs no password, so a stolen session gets the second factor and the recovery codes | Low-Medium | confirmed by reading |
| F5 | Recovery codes and the setup secret are kept in unencrypted Inertia history state after sign-out | Low-Medium | server side confirmed; client restore suspected |
| F6 | The two-step key lives in the database it protects; a value it cannot parse is silently replaced, locking out every enrolled account | Low-Medium | confirmed by reading |
| F7 | A listing takes over aliases and redirects one segment below its path and at `<path>/feed`; its save takes no path lock (E7 residual) | Low-Medium | confirmed by reading |
| F8 | The second-step budget has no hard lockout, no audit of failures and no notice to the owner | Low | confirmed by reading |
| F9 | E3 residual: an automatic redirect in a language slot confirms an unpublished translation's old slug | Low | confirmed by reading |
| F10 | With a stolen session, the password alone removes or replaces the authenticator, makes new recovery codes or creates API tokens | Low | confirmed by reading |
| F11 | A limited role administrator can mark or unmark `authenticated`, which governs administrators | Low | confirmed by reading |
| F12 | A listing parameter segment such as `%3C` makes the internal re-dispatch address fail to parse: a 500 | Low | confirmed by reading |
| F13 | Visitor filters on references accept a hidden item's id and confirm which visible items link to it | Low | confirmed by reading |
| F14 | A config import checks stored listings against the archive, not against what is staged (the E6 pattern) | Low | confirmed by reading |
| F15 | D15 residual: the once-a-second token-miss slot is shared, so random fingerprints use it up | Low | confirmed by reading |
| F16 | The ring colour is checked only against the token background and surface | Low | confirmed by reading |
| F17–F26 | See Info | Info | confirmed by reading |

### F1 (Medium, availability; confirmed by reading). Anonymous visitors can force an uncached 500-row scan on any listing an access hook guards.

- **What:** when access hooks decide (`prepared.checked`), rows are checked one by one from the start (`crates/corlith-kernel/src/listings.rs:973-994`).
  - The loop runs until `wanted = offset + size + 1` rows are shown, or `MAX_SCANNED` (500) rows are read.
  - The page number is accepted up to `MAX_PAGES - 1` (49, `:950`). It is clamped to the last page only when there is a total (`admin/listings.rs:426-438`), and there is none in this mode.
  - Every row goes through `get_many_raw`, then `translation::shown`. That means `translations_of`, an access-hook dispatch and the load hooks.
  - `bypass_reason` (`pages.rs:402-424`) skips the page cache whenever plugins or read hooks exist, which is exactly when `checked` is true.
  - The API cursor is unsigned JSON (`api/cursor.rs:60-71`), so `o=49` can be forged.
- **Exploit:**
  1. Take a listing with 50 results a page on a site with an `entity.access` module.
  2. Repeat `GET /news?page=49`, or `/api/v1/listings/news/items` with a forged cursor. Each request reads 500 rows and makes at least 500 hook calls, then returns an empty page.
  3. A visitor filter that matches mostly hidden rows forces the full scan on page 1 too.
  4. Anonymous `contains` text (unindexed `instr`/`strpos`), and the extra count when `page > 1`, add to the cost.
- **Fix (invariant: a request never reads rows it cannot return):**
  - When `offset >= MAX_SCANNED`, answer an empty page without querying.
  - Cap `wanted` at `MAX_SCANNED`.
  - Sign the API cursor, or clamp it like the page.
  - Give public listing renders with non-default input a per-client budget, the rate limiter that already guards credentials being the model.
- **Exploit test (`crates/corlith-admin/tests/listings.rs`):** an access hook that counts its calls, and a listing with page size 50. `GET ?page=49` makes zero hook calls and zero entity queries. The API with a forged `o=49` cursor is refused, or answers without scanning.

### F2 (Medium; confirmed by reading). Whoever knows the password first enrols the authenticator.

- **What:**
  - `after_password` (`crates/corlith-kernel/src/two_step.rs:127-154`) sends an account that a role requires two-step of, and that has no authenticator, to `Need::Setup`. The password just typed is the only proof (`governance/two_step.rs:241`, `start_at_sign_in`).
  - Marking a role calls `end_sessions_without_two_step` (`governance/two_step.rs:293-299`, `auth/two_step.rs:696-727`). That ends every un-enrolled member's sessions, administrators included, and sends them all into this window together.
  - `remove` (`kernel/two_step.rs:409-426`) and the admin or CLI reset (`governance/two_step.rs:195`) put an account back into the same state.
  - The owner gets no notice; there are only the audit entries `user.two_step.begin` and `enrol`.
- **Exploit:**
  1. An administrator who has not enrolled has a leaked password. Another administrator marks the `administrator` role, or `authenticated`.
  2. The attacker signs in first, scans their own QR code, confirms, and receives the recovery codes.
  3. The confirmation moves the credential epoch, so from then on the real owner cannot sign in without the attacker's authenticator. Two-step has turned a leaked password into a takeover the owner cannot undo themselves.
- **Fix (invariant: a second factor is enrolled only with a proof beyond the password):**
  - Enrol only from a fully signed-in session, or with an out-of-band proof: a one-time enrolment link by mail, or one an administrator issues.
  - When a role is marked, keep members' sessions but limit them to the security page, instead of ending them.
  - While a role requires two-step, refuse `remove`; offer replace only (begin and confirm already replace atomically).
  - Mail the account on enrol, replace, reset, remove and recovery-code use.
  - If the owner keeps first-use enrolment as design, that needs their explicit agreement under rule 11. The guides should then tell administrators to enrol before a role is marked.
- **Exploit test (`crates/corlith-admin/tests/two_step.rs`):** `attack_a_leaked_password_cannot_enrol_after_the_role_is_marked`.
  1. An administrator with no authenticator, and the `administrator` role marked.
  2. A second client signs in with the password and reads `enrolment.secret` from `Auth/TwoStepSetup`.
  3. It posts a valid code. Assert the account is not enrolled and not signed in, or only reaches an "awaiting mailed confirmation" state.

### F3 (Low-Medium; filter acceptance confirmed by reading, browser effect suspected). E2 bypass: the focus ring is still defeated.

- **What:**
  - The protect layer (`frontend/src/styles/app.css:278-287`) guards only the focused element's own properties.
  - `FOCUS_HIDING` (`crates/corlith-theme/src/css.rs:389-396`) does not refuse the movement and layout properties in a focus rule: `transform`, `translate`, `scale`, `rotate`, `position`, the inset properties, `margin`, `z-index`, `overflow`, `contain`.
  - These properties are all allowed on other elements: `overflow`, `clip-path`, `contain`, `position`, `inset`, `z-index`, `border`, `content`, `pointer-events`, `background` and `var()` (`css.rs` `PROPERTIES` and `FUNCTIONS:468`).
- **Payloads, which pass the filter by reading:**

```css
nav li { overflow: hidden }                      /* or clip-path: inset(0), or contain: paint: the ring sits outside the link and is clipped */
li { position: relative }
li::after { content: ""; position: absolute; inset: -6px; border: 5px solid #fff; pointer-events: none }   /* painted over the ring */
a:focus-visible { translate: -200vw 0 }          /* a focus rule that sets nothing on the refusal list */
header { background: var(--corlith-accent) }     /* the ring and the band are the same colour (F16) */
```

- **Fix (invariant: Corlith's focus indicator is painted and visible whatever a theme does):**
  - Paint the ring where no ancestor clips it: an inset ring (`outline-offset: -3px`) plus a protected two-tone `box-shadow` inside the box.
  - In the protect layer, add `transform`, `translate`, `scale` and `rotate: none`, and `position: relative; z-index: <high>`, on `:focus-visible`.
  - Add the movement and layout properties above to `FOCUS_HIDING`.
  - Or narrow the documented guarantee to what is enforced, with the owner's agreement.
- **Exploit test:**
  - Playwright (`frontend/e2e/themes.spec.ts`): inject each payload, tab to a header or nav link, and sample the pixels at the link's box plus 3 px. Expect a colour contrasting 3:1 with its surroundings.
  - A filter unit test: `a:focus-visible { translate: -200vw 0 }` is refused.

### F4 (Low-Medium; confirmed by reading). The pending setup secret is shown again on every `GET`, and confirming needs no password.

- **What:**
  - `security()` (`crates/corlith-admin/src/two_step.rs:263-297`) puts `enrolment` (the base32 secret, the `otpauth` URI and the QR code) into the props on every render, `GET /admin/account/security` included (`security_page`, `:299-306`), for as long as `flow::current_setup` holds it (ten minutes).
  - `f1f3027` now sends every `GET` of a form address to that page (`:338`).
  - `confirm` (`:321-331`) needs only the session's binding and a code: no password, and no throttle on the account's own page.
  - `/login/two-step/setup` re-shows the secret the same way (`:197-223`).
  - The module documentation and `PAGES.md` say secrets are in "one response".
- **Exploit:**
  1. The victim starts a setup or a replacement (`begin` takes the password).
  2. An attacker holding a copy of the session cookie, from XSS elsewhere on the origin or a stolen cookie, `GET`s the security page within ten minutes and reads the secret.
  3. The attacker posts `…/two-step/confirm` with a code computed from it.
  4. The attacker's authenticator is now in force and the attacker receives the new recovery codes. The epoch moves, and the confirming browser (the attacker's copy) stays signed in.
- **Fix (invariant: a secret or recovery code is sent in exactly one response, to the request that proved the password):**
  - Return the secret only in `begin`'s response; a later `GET` shows "setup in progress — start again" without it.
  - Require the password, or bind a nonce returned only by `begin`, on `confirm`.
  - Throttle `confirm` with the second-step budget.
- **Exploit test:** `attack_a_copied_session_cannot_read_the_setup_secret`. Client A begins a setup. Client B, with A's cookie, `GET`s `/admin/account/security`. Assert `props.enrolment` is null and B's confirm is refused.

### F5 (Low-Medium; server side confirmed by reading, client restore suspected). Secrets and recovery codes are kept in the browser's history state.

- **What:**
  - `corlith-http/src/inertia/mod.rs:196` defaults `encrypt_history` to false.
  - No two-step page sets `encrypt_history(true)`, and logout never sets `clear_history()`. A grep finds neither outside `corlith-http`.
  - Inertia keeps each page's props in `history.state` and restores them on Back without asking the server, so `no-store` does not help. This covers `recovery_codes` and `enrolment.secret` on `Admin/Account/Security`, `Auth/TwoStepCodes` and `Auth/TwoStepSetup`.
- **Exploit:** on a shared computer, the next person presses Back after logout and reads the recovery codes or the secret.
- **Fix (invariant: no credential outlives the session in the browser):** `encrypt_history(true)` on every page that carries a secret, and `clear_history()` on logout, on sign-in completion and on every epoch move this browser sees.
- **Exploit test:** each two-step page's JSON has `encryptHistory: true`, and the logout response has `clearHistory: true`. Playwright: log out, go back, and assert no recovery code text is in the DOM.

### F6 (Low-Medium; confirmed by reading). The two-step key lives in the database it protects, and a value it cannot parse is silently replaced.

- **What:**
  - `governance::site_key` (`crates/corlith-kernel/src/governance/mod.rs:280-308`) keeps the AES-256-GCM key in the kv namespace `auth`, next to the sealed secrets. A read of the database or a backup recovers every TOTP secret. The recovery-code digests can then be tested offline with that key. The roadmap acknowledges the storage.
  - New: when the stored value does not parse, `site_key` generates a new key and overwrites it (`:296-304`). It logs nothing and does not fail.
- **Exploit or accident:** a truncated restore, a manual kv edit, or an encoding change replaces the key. Every `key.open` then fails, so every enrolled account, administrators included, is locked out until a command-line reset, with no log explaining why. Anyone who can write that kv row can do the same deliberately: a denial of service against all two-step accounts.
- **Fix (invariant: a key that protects existing ciphertext is never replaced implicitly):**
  - Generate the key only when no value exists. A present but unparsable value is a loud, fail-closed error.
  - Hold the key outside the database (settings or a key file, with a key id prefix on sealed values for rotation), as the roadmap proposes.
- **Exploit test:** with an enrolled account, set kv `auth/two_step_key` to `"zz"`. `two_step_key` returns an error and the stored value is unchanged.

### F7 (Low-Medium; confirmed by reading). A listing takes over aliases and redirects below its path, outside the path lock.

- **What:**
  - `path_problems` (`crates/corlith-kernel/src/listings.rs:232-277`) checks aliases, redirects and other listings at the exact page path only.
  - `routed()` (`:583-604`) also claims `<path>/<any segment>` when the listing takes a parameter, and `<path>/feed` when it has a feed. Listings resolve before aliases (`paths/resolve.rs:136-174`).
  - Alias, redirect and pattern saves never consult listings (`taken()`, `paths/store.rs:696-724`).
  - The listing save takes no `path_write_lock`, and its check runs before the governance lock (`listings.rs:339-352`).
  - Nested listings (`/news` with a parameter, and `/news/sports`) are not detected; which one answers depends on `find_map`'s order (`:575-580`).
  - `listings::shadowed` and `db check-paths` (`44cebed`) report this only after the fact.
- **Exploit:**
  1. A `listings.administer` holder (a restricted permission, but not the same as owning the site's paths) adds a term parameter to the listing at `/blog`.
  2. Every `/blog/<slug>` article alias and redirect now reaches the listing, fails `parse_id`, and answers not found.
  3. Generated aliases keep landing under it. Every article disappears.
- **Fix (invariant: no stored alias, redirect or listing path is a path another listing's `routed()` claims, enforced from both sides under `path_write_lock`):**
  - The listing save and import take the lock, and refuse when an alias, redirect or listing exists at `<path>/<segment>` (with a parameter) or at `<path>/feed`.
  - Alias, redirect and pattern saves refuse paths a listing claims.
  - Prefer an exact listing page to a parameter value.
- **Exploit test:** with an alias `/blog/post`, saving a listing at `/blog` with a parameter is a 422. Saving a listing at `/news/sports` while `/news` takes a parameter is a 422. Saving an alias `/news/feed` while `/news` has a feed is a 422.

### F8 (Low; confirmed by reading). The second-step budget has no hard lockout, no audit of failures and no notice.

- **What:**
  - `check_second_step` (`crates/corlith-auth/src/two_step.rs:733-773`) uses `credential_limit(TWO_STEP)`: by default 5 per account and 50 per address in a sliding 15 minutes, and 500 per network (`user.rs:249-258`).
  - Its action is its own, so a correct password does not reset it. That holds.
  - Each guess covers up to three time steps, about 3×10⁻⁶. Over 480 guesses a day that is about 0.14% a day and about 40% a year, for an attacker who already has the password.
  - Failures write no audit entry and send nothing to the owner, so a password known to an attacker goes unnoticed.
- **Fix:**
  - Audit `user.two_step.failed`, and mail the owner after K failures.
  - After N failures in a day, accept only a recovery code, or require a reset.
- **Exploit test:** simulate 100 windows of password then a wrong code. Assert an audit entry per failure, and a hard refusal of authenticator codes after N.

### F9 (Low; confirmed by reading). E3 residual: a language slot's automatic redirect confirms an unpublished translation's old slug.

- **What:**
  - Changing or deleting a slot alias leaves an automatic redirect in that slot to `Item{original}` (`crates/corlith-paths/src/store.rs:892`, `:964`).
  - Redirect resolution (`crates/corlith-kernel/src/paths/resolve.rs:250-264`) checks only `visible(original)`, then answers a 301.
  - Unpublished translations still get generated aliases (`paths/mod.rs:946-977`), and those follow the title (`changes.rs:829-865`).
- **Exploit:**
  1. An unpublished `fr` translation "Fusion avec Acme" is retitled, which leaves a redirect at `/fusion-avec-acme`.
  2. An anonymous `GET /fr/fusion-avec-acme` answers a 301 to the item's public address, while a wrong guess answers 404.
  3. That confirms the embargoed slug and which item it belongs to.
- **Fix (invariant: a language slot's path, alias or redirect, answers only a principal for whom `slot_shown` holds):**
  - Apply `slot_shown(principal, id, stored.langcode)` to slot redirects whose target is an item; otherwise answer not found.
  - Better: generate no slot alias, and so leave no redirects, until the translation is first published. That also closes F20.
- **Exploit test (admin `fourteenth_review.rs`):**
  1. An unpublished `fr` translation "Fusion secrete" is saved again as "Autre titre".
  2. A visitor's `GET /fr/fusion-secrete` is a 404 with no `location` header.
  3. After publishing the translation, the same request is a 301.

### F10 (Low; confirmed by reading). Changes to two-step take only the password as step-up.

- **What:** `remove`, `begin` (replace) and new recovery codes (`governance/two_step.rs:84-189`), and API token creation, take the password as step-up (`governance/plugins.rs:119-138`), never a current code.
- **Exploit:** an attacker who has both the password and a live session removes or replaces the second factor, or makes a long-lived token, and keeps access after the session ends.
- **Fix:** when an authenticator is in force, step-up for these actions needs a current code or a recovery code as well as the password.
- **Exploit test:** with a session and the password but no code, `DELETE /admin/account/security/two-step` is a 422.

### F11 (Low; confirmed by reading). A limited role administrator can mark or unmark `authenticated`.

- **What:** a limited actor's role update is refused only for an `is_admin` change, or by `beyond` (`governance/mod.rs:2194-2201`, `:1495-1513`). `authenticated` has no admin flag and usually holds nothing the actor lacks.
- **Exploit:**
  - **Unmark:** if administrators rely on the `authenticated` mark, un-enrolled administrators stop being asked to enrol.
  - **Mark:** every un-enrolled account's session ends, administrators included, which opens F2's window site-wide.
- **Fix (invariant: only full authority changes a requirement that applies to an administrator):** refuse a limited actor's change to the mark on any role an administrator holds, `authenticated` included.
- **Exploit test:** a limited actor with `role.administer` sets `two_step_required` on `authenticated` and gets a 403.

### F12 (Low; confirmed by reading). A listing parameter segment can make the internal address fail to parse.

- **What:**
  - `Routed::internal` (`listings.rs:562-569`) formats the decoded segment into `/listing/<name>/<value>` unencoded.
  - `resolve.rs:156-158` parses it as a `Uri` and maps failure to `Error::internal`.
- **Exploit:** `GET /news/%3C` or `/news/%60` answers 500 and logs an internal error. Encoded `%3F` and `%23` become a real query or fragment in the internal address. I found no cache poisoning, because the key comes from the parsed input.
- **Fix:** route a value segment only when it parses as an id, or `encode()` it.
- **Exploit test:** `GET /news/%3C` is a 404.

### F13 (Low; confirmed by reading). Visitor filters on references accept a hidden item's id.

- **What:** the reference and author visitor filters (`crates/corlith-listing/src/input.rs:549`, `:563`) take any id. The term parameter, by contrast, requires a visible term (`listings.rs:1037-1069`).
- **Exploit:** `?tag=<uuid of an unpublished term>` lists the visible items tagged with it. That reveals an association the rendered output hides. It needs the id.
- **Fix:** hold reference filters to the parameter's rule: a target the viewer cannot see matches nothing.
- **Exploit test:** a filter on a hidden term's id gives the same result as an unknown id.

### F14 (Low; confirmed by reading). Imports check listings against the archive alone.

- **What:** `governance/mod.rs:2559` checks the listings in `documents.0` (the archive), whereas the language checks use `staged`.
- **Effect:** a structure-only importer removes a field a stored listing filters on, and the listing breaks at runtime. It fails closed; there is no leak.
- **Fix:** check every listing in `staged(...)` against the post-import structure.
- **Exploit test:** a structure-only import that removes a field a stored listing uses is refused.

### F15 (Low; confirmed by reading). D15 residual: the token-miss slot is shared.

- **What:** `may_compute_missed_tokens` (`themes/serve.rs:104-110`) allows one miss computation a second per process, whatever the fingerprint.
- **Exploit:** two requests a second for `/theme-tokens/<id>/<random>.css` keep the slot used. Real misses (on another instance, or after a restart behind a page cache) answer 404, and visitors get the site without its theme colours.
- **Fix:** compare the fingerprint with the site theme's current one (cached per settings epoch) before spending the slot; random fingerprints cost nothing.
- **Exploit test:** 100 random-fingerprint misses, then the real fingerprint, answers 200.

### F16 (Low; confirmed by reading). The ring colour is checked only against the token background and surface.

- **What:** the ring is `var(--corlith-accent, var(--color-focus))` (`app.css:280`). `NON_TEXT_PAIRS` pairs `accent` with `background` and `surface` only (`theme/settings.rs:40`).
  - A theme stylesheet may paint any box in any colour, the accent included through `var()`.
  - `--color-focus` is declarable by a theme (only `--corlith-*` is refused, `css.rs:1333`) and is used wherever no token sheet applies.
- **Effect:** with no malice, `header { background: <the accent> }` hides the ring on every header link.
- **Fix:** a two-tone protected ring (accent `outline` plus a `box-shadow` in `accent_text`), which stays visible on any single background. This is part of F3's fix.

### Info

- **F17 (confirmed).** `sign_in` (`kernel/principal.rs:71`) and `session::login` (`corlith-http/session.rs:273`) are `pub`. Today only `kernel/two_step.rs` calls them, but nothing in the types forces the second step. Make them `pub(crate)` and take a proof value that only `after_password` or `complete_*` can produce.
- **F18 (confirmed). Two-step details:**
  - The CSRF token is not rotated at the pending step (it is at `sign_in`); this is not exploitable.
  - Anyone with the password can overwrite a victim's setup in progress at sign-in, so the victim's confirm fails: a minor denial of service. Each such sign-in also takes the governance lock and writes an audit entry.
  - Resets, by the admin or the CLI, are audited but not mailed.
  - Accounts without `admin.access` cannot manage their authenticator (roadmap).
- **F19 (confirmed). E8 false all-clear.** `collisions` (`paths/store.rs:340-351`, `:366`) groups by path with `COUNT(id) > 1 … LIMIT 2000`, which also counts one item's own aliases in two slots. Use `COUNT(DISTINCT entity_id) > 1`, or page through until `MAX_COLLISIONS` real collisions are found.
- **F20 (confirmed). The suffix oracle.** `taken()` counts hidden translations' slot aliases when it chooses a site-wide alias. An editor who may not see an unpublished `fr` translation gets `/fusion-avec-acme-2`. The fix is F9's: no slot alias before the first publication.
- **F21 (confirmed). The MySQL and MariaDB clamp is symmetric** over gt, gte, lt and lte (`entity/query.rs` `time_expr`). It is correct today only because row times are always "now". A migration that writes times outside 1970–2038 would break it. No embargo depends on created or updated times.
- **F22 (confirmed). E4 non-text colours.** Border, primary and danger fills are not held to 3:1 against the theme's background and surface (WCAG 1.4.11).
- **F23 (confirmed). Feed caching.** Feeds send `Cache-Control: public, max-age=300` with `Vary: Accept-Language` only (`admin/listings.rs:562-566`). A cookie or preference language can be served from a shared cache in the wrong language, and a just-unpublished title can stay there for up to five minutes. Feeds hold only what anonymous visitors may see.
- **F24 (confirmed). Reserved keys.** `RESERVED_KEYS` is only `page` and `sort` (`corlith-listing/src/lib.rs:79`), so a visitor filter keyed `cursor` breaks that listing's API read.
- **F25 (suspected). A weak timing signal.** In the hook-checked mode, whether a second scan batch runs reveals roughly whether many hidden rows match a filter.
- **F26 (confirmed). D13 notice.** Only the content form shows the pending-unpublish notice; saves through the API, translation saves and plugin host saves do not.

---

## Part 3 — what holds (confirmed by reading)

- **Pending sign-in:**
  - It is stored in the server-side session under its own key and never sets the user id, so every principal resolution is anonymous: admin, API by cookie, listings (`3235bac`) and the security page.
  - The session id is cycled at the password, and again at completion with the CSRF token.
  - It is single-purpose (`need` is compared), expires after ten minutes (a start in the future counts as expired), and is re-checked against active status and the credential epoch on every use. A password change, block, role change, two-step change or new role mark voids it.
- **Session creation:** `sign_in` is called only from `kernel/two_step.rs`. Password reset, email verification and registration create no session.
- **TOTP:**
  - A 160-bit secret from a CSPRNG.
  - A ±1 step window in which every candidate is computed, and strictly six ASCII digits.
  - Replay is blocked by a compare-and-swap on `last_step` (`auth/two_step.rs:795-811`).
  - The RFC vectors are tested, and the base32 and URI encodings are correct.
- **Recovery codes:**
  - 80 bits each, unbiased.
  - HMAC-SHA-256 keyed digests bound to the account.
  - Used once through a conditional update; regenerating deletes the old ones; accepted only for an enrolled account.
- **Sealing:** AES-256-GCM with a random nonce and the account id as associated data, so a secret moved to another row does not open.
- **Throttle:**
  - Insert-then-count admission, per account, per address (IPv6 /64) and per network (/24, /48).
  - Its own action, not cleared by a correct password.
  - Recovery codes share the budget.
- **Two-step writers:**
  - Changes go through the gate's lock, are audited, move the epoch and are only for oneself.
  - The reset needs the restricted `user.two_step.reset`, follows the takeover rule (`guard_account`), and asks a web actor for their password.
  - `anonymous` cannot be marked, and role marks are not part of config transfer.
  - Every two-step route is `no-store`. The secret never appears in a URL, and `Debug` output is redacted.
- **The security page's `GET` redirects (`f1f3027`):** they are under the admin router, need a signed-in principal for the target page, and carry nothing.
- **Listings, confidentiality:**
  - Values are bound, never SQL text, and `contains` uses `instr`/`strpos`, not `LIKE`.
  - Visitor input is an allow-list, bounded in length and count.
  - Fixed criteria, sorts or parameters on fields `view_fields` can hide are refused, and such visitor filters and sorts are withdrawn (`listings.rs:783-811`), using the same scope as `visible_fields`.
  - Queries read originals only. Every row goes through `translation::shown`.
  - A total is given only when no access hook decides.
  - Term parameters must be visible.
- **Listings, caches:**
  - The page cache is anonymous-only and bypassed when hooks exist. Its key is path, canonical input, language and epoch.
  - Pieces are cached anonymous-only and run as the viewer.
  - Feeds are built as the anonymous principal, with links from `base_url` and the sitemap's escaper.
- **Listings, routing and admin:**
  - Listings are reached only through the fallback, after direct routes, for `GET` and `HEAD`.
  - Reserved prefixes, `/listing` included, are refused, and canonical paths refuse `.`, `..`, `//` and encoded slashes.
  - Every 301 stays under the page path, so there is no open redirect.
  - `listings.administer` is restricted and checked on every handler and again under the lock.
  - The preview is a CSRF-covered `POST` that runs as the editor.
  - Import runs the admin save's checks.
  - The API answers `api: false` the same as not found, parses input strictly and narrows the principal to the token's scopes.

---

## Go / no-go

**(a) Two-step sign-in protecting administrator accounts: conditional go.**

- **Go:** for an administrator who is already enrolled, I found no way past the second step, and session fixation, replay, concurrency and stale pending state are handled.
- **No-go for un-enrolled administrators when their role is marked (F2):** until it is fixed, administrators must enrol from the security page before any role is marked, and that must be stated in the guide.
- **Fix before relying on it:** F4 and F5 (a copied session, or the Back button, reveals the second factor).
- **Should follow:** F6 (silent key replacement), then F8 and F10.
- It gives no protection against a database or backup read until the key leaves the database.

**(b) Listings on a site with access or field-access modules:**

- **Confidentiality: go.** No row, count, total, sort or hidden field value leaked by reading.
- **Availability on public sites with an `entity.access` module: no-go until F1 is fixed.**
- **Before `listings.administer` is given to anyone who does not also own the site's paths:** fix F7.

**(c) Multilingual sites with translators who are not editors: go, with one caveat.**

- **What holds:** E1 is fixed at the invariant, so field access now holds per language. The E3 address paths are closed.
- **Before translators work on embargoed material:** fix F9, together with F20, by generating no slot alias before a translation is first published. A retitled unpublished translation's old slug is otherwise confirmable by anyone.
- E10 still needs its product decision.

---

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| F1 | Listing scan amplification for anonymous visitors | Medium | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F2 | First-use enrolment by whoever holds the password | Medium | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F3 | Focus ring still defeatable (E2) | Low-Medium | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F4 | Setup secret re-shown on `GET`; confirm without password | Low-Medium | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F5 | Secrets in unencrypted Inertia history | Low-Medium | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F6 | Key in the database; unparsable key silently replaced | Low-Medium | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F7 | Listing shadows below its path; no path lock (E7) | Low-Medium | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F8 | No hard lockout, audit or notice for second-step failures | Low | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F9 | Slot redirect oracle (E3) | Low | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F10 | Password-only step-up for two-step changes and tokens | Low | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F11 | Limited actor can (un)mark `authenticated` | Low | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F12 | 500 on an unencoded listing segment | Low | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F13 | Reference filters accept hidden ids | Low | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F14 | Listing import check uses the archive alone | Low | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F15 | Token-miss slot shared (D15) | Low | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F16 | Ring colour unchecked against theme-painted boxes | Low | fix written, awaiting independent verification (see `docs/ROADMAP.md`) |
| F17–F26 | See Info | Info | F17, F19, F20, F24 fix written; the rest open (see `docs/ROADMAP.md`) |

Fourteenth-review items:

- **Fixed (by reading):** E1, E5, E6, E11, D5, D23.
- **Fixed with a residual:** E4 (F22), E7 (F7), D15 (F15).
- **Reported path only:** E8 (F19).
- **Bypassable:** E2 (F3, F16) and E3 (F9, F20).
- **Kept pending the owner:** E9 and D13.

## To run when the machine allows

Use a separate target directory, `CARGO_TARGET_DIR=target/agents/review15`, and run each database-backed test on every backend.

```
cargo test -p corlith-kernel --test fourteenth_review --test translations
cargo test -p corlith-admin  --test fourteenth_review --test two_step --test listings --test placements
cargo test -p corlith-paths  --test fourteenth_review
cargo test -p corlith-theme  --test fourteenth_review
cargo test -p corlith-cli    --test fourteenth_review --test two_step_cli
cargo test -p corlith-auth   --test two_step
cargo test -p corlith-listing
npm --prefix frontend test
cargo xtask e2e     # themes.spec.ts, two-step.spec.ts, listings.spec.ts
```

**Mutation checks** (rule 11). Revert each guard alone and confirm its test fails:

- the E1 intersection in `visible_fields`;
- the `slot_shown` check in alias resolution;
- `RoutedPath`;
- `staged()` in both import checks;
- `lock_writes`;
- the protect-layer declarations;
- `FOCUS_HIDING`;
- `last_step`'s compare-and-swap;
- the recovery code's `used_at IS NULL`;
- the associated data in sealing;
- `need == need` and the epoch re-check on the pending sign-in;
- the throttle action `TWO_STEP`;
- `guard_account` on reset.

**Exploit tests to write first:** F1, F2, F4, F7, F9, then F3 (Playwright), F5, F6 and F11.
