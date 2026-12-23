# Fifty-eighth review — private history, plans, modes and CI checks

This is an agent review. It does not replace the required human review of these security-critical changes.

Scope: set A (`77d7281`, `0637a4e`) and set B (`691904f`, `924792d`, `aa9383f`, `29a9de0`, `ed12386`, `c36c124`, `6817d07`, `1ee44e1`), read at `c021d5e`. Nothing was fixed, committed or pushed. The worktree is clean; installed packages, build output, scratch files and my target directory are deleted, and the one server I started was stopped by its process id.

## Verdict: no go, for two reasons

1. **AY1.** After a sign-out, Back to an administration page that was loaded as a document shows it again from the browser's cache, in the same tab and in another. It stays until the client's own request is answered, and for good when the server cannot be reached. The cause is older than these commits, but it is the very thing the feature and its documents promise to stop.
2. **AY2.** Two of the new browser tests in `frontend/e2e/auth.spec.ts` fail against the real server, so the browser suite is red.

Nothing else is above Low. With both fixed the verdict would be go with conditions: AY3 and AY4 fixed or written down as accepted limits, the Unix code compiled and run once on Linux, and the plan test run once on MySQL or MariaDB.

## AV1 to AV9 (fifty-fifth review)

| Id | Judgement | Basis |
|---|---|---|
| AV1 | Closed | `corlith-db` tests all pass, the boundary test included and unchanged. No `allow` is left in `lock_order.rs`. The three skipped tests say so on standard error in a passing run. |
| AV2 | Closed on the server; seen in a browser | Server: 404 as a document and as a page object, under a language prefix, inside the administration, 403 for an account without the permission, the CSRF refusal and `/login` all carried the account and `encryptHistory: true`. Chromium against the real server: visitor pages plain, the same pages for an account encrypted. But see AY1: the document itself is still kept by the browser. |
| AV3 | Closed | Author's test passes; removing the question in `render` fails the unit test. |
| AV4 | Reads right; not compiled; one regression | No Linux target is installed here. See AY4. |
| AV5 | Closed | Test passes; removing either new condition fails it. |
| AV6 | Written down correctly | One residue, AY6. |
| AV7 | Written down; read in part | Neither `subtype.rs` nor `stages/config.rs` retries, as the text says. I did not trace which locks each holds. |
| AV8 | Closed, small residue | Five mutations of `xtask` and `ci.yml` each failed a test. Residue: AY7. |
| AV9 | Mostly | PAGES and the guides match the server. Remaining mismatches: AY8. |

## AW1 to AW6 (fifty-sixth review)

| Id | Judgement | Basis |
|---|---|---|
| AW1 | Both reported scenarios closed in unit tests; a related path is open; unproven in a browser | Tests with the real client library pass, and every guard removed alone fails one. Open: AY3. The two browser tests for it do not run against the real server: AY2. |
| AW2 | Closed | Unit test; Chromium against the real server showed both storages empty for a visitor. |
| AW3 | Partly | The mark is no longer a random value, but "not an identifier" overstates it: AY5. |
| AW4 | Closed | Test passes; removing the check at `start` fails two tests. |
| AW5 | Mostly | See AY8. |
| AW6 | Closed for unit tests; not for browser tests | See AY2. |

## New findings

### AY1 — Back shows an administration page again from the browser's cache (Medium; demonstrated in headless Chromium against the real server)

**Place:** `crates/corlith-http/src/inertia/middleware.rs`, `private_pages` (`Cache-Control: private, no-cache` on every page, from the first commit); `frontend/src/app.tsx`, `setup`, which mounts the document's own page before the history is looked at.

**Scenario:**
- Signed in, open `/admin/people`. Go to the site (`/`), which is another document. Sign out there, or in another tab.
- Press Back.
- The browser takes the `/admin/people` document from its cache without asking the server. The app starts and draws the page from the props inside that document.
- Only then does the client find its history key gone and ask the server, which answers with the sign-in page.

**Evidence:**
- With three seconds of latency on the line, the People page stayed on the screen for over 3.6 seconds after Back, in the same tab and in another. It showed "Signed in as admin" and the e-mail addresses.
- The server log showed no request for the document, only the client's own request (302) afterwards.
- With the browser offline, the page stayed for the whole run. The server was asked nothing, and no Error page appeared because its code could not be fetched either.
- On a fast local line the page showed for under half a second.
- It was a new document from the HTTP cache (navigation type `back_forward`, a marker set on the old window was gone). The test browser runs with the back/forward cache off; an ordinary browser would restore the same page from there too.

**Why it matters here:** the administration and the site are separate documents, so this boundary is crossed in ordinary use. The site-builders guide says going back "does not show them again, in that tab or in any other tab". The fifty-sixth review assumed the real server sends `no-store` for pages; it does so only for redirects and a few routes.

**Suggested fix:**
- Answer every page rendered for a signed-in account with `no-store`, by the same decision as `SharedProps::signed_in`.
- In the client, do not draw the document's page on a back or forward load, or on a restore from the back/forward cache, while the history entry cannot be decrypted; wait for the server's answer.
- Add a browser test against the real server with a slowed line.

### AY2 — Two new browser tests fail against the real server (Medium; demonstrated)

**Place:** `frontend/e2e/auth.spec.ts`, "a page saved again while the sign-in page loads…" and "a sign-in page that does not load…".

**Evidence:** run against the real server (SQLite, development mode), 5 of the 7 tests for this feature pass and these two fail. The first times out waiting for the skip link; the second never finds `.error-page`.

**Cause:** from an administration page the sign-in page has another catalogue, so the server answers the visit with a full page load (the server log shows `GET /admin/people 302`, then `/login` as a document). There is no client-side visit whose code can be held back, so the window the tests exercise does not arise there. The author's mock served the sign-in page as a client-side visit.

**Suggested fix:** start these tests from a page of the site shown to a signed-in account, where the sign-in page does arrive client-side, and run the suite on the real stack before calling it written. I saw that route work in Chromium without holding the code: told tab on `/`, skip link, link to the administration, sign-in page shown, Back asked the server.

### AY3 — A visit whose page was never shown can end the stale state (Low; demonstrated with the real client library in jsdom)

**Place:** `frontend/src/lib/history-key.ts`, `shown()`.

`shown()` takes any `success` or `error` of a visit begun after the tab was told as proof that this visit's page is on the screen. The library also fires `success` when the page was not applied because another page was set meanwhile.

**Scenario:**
- A told tab shows private page P. The person clicks a link; the next page's code is loading.
- A background request of P (the preview page's poll, a reload after an upload) gets no response. The app's handler puts the Error page in.
- The click's code arrives. Its page is dropped, yet `success` fires.

**Evidence:**
- The Error page, holding the earlier account's e-mail address, was saved under a key that stays. After going elsewhere and pressing Back it was shown with nothing asked.
- When the Error page's code also failed to load, P itself was saved again whole, and Back showed it with nothing asked.

**Suggested fix:** note at `beforeUpdate` which page arrived for the visit, and settle only if that page is the one on the screen (same props object, or component and address). Add both sequences as tests.

### AY4 — A write now fails where the server does not own `.tmp` (Low; read, Unix only, not compiled)

**Place:** `crates/corlith-media/src/storage/local.rs`, `put`: `restrict(&temp, 0o750)` on every write.

- `chmod` is called even when the mode is already right. A process that may write to `.tmp` but does not own it (a group-writable store, a store restored by another user) gets "not permitted", and every upload fails. It worked before this commit.
- On a file system without modes the same call can be refused. There the earlier `restrict` on the object's directory already fails, so that part is not new.
- Under a mask of `077` the call widens `.tmp` from `0700` to `0750`; files were already set to `0640` on purpose.
- The link swap between the check of `.tmp` and the `chmod` is the residue the module text already lists ("a directory's mode set").
- As a compiler would read it: `tokio::fs::OpenOptions::mode` is an inherent method on Unix, so no import is missing, and both new tests look valid.

**Suggested fix:** read the mode first and change it only when it differs; when that is refused, warn and go on (the temporary file is `0640` from the start), or fail with a message naming the directory. Say in the self-hosting guide that the server must own the store.

### AY5 — The mark says roughly how often somebody signed in (Info; read, values seen in Chromium)

- One sign-in and sign-out raised the mark from 76 to 216 in my run. It only grows, so it shows about how many times that happened in this browser, and after some use few browsers share a value.
- The self-hosting guide says it "names no person, session or time" and "is not an identifier". The first is true; the second holds only for a new browser.
- Repeats: without the shared storage being cleared I found no way for a sleeping tab to meet its own number again. After such a clearing the chance is one to three in a hundred, as ARCHITECTURE says.
- Nothing is stored for a visitor who never signed in, also on plain http (read, unit test, and seen in Chromium).

**Suggested fix:** say in the guide that the number grows with each sign-in and sign-out.

### AY6 — The plan test passes if the `extra` column cannot be read (Info; read)

**Place:** `crates/corlith-entity/tests/lock_order.rs`. A missing column reads as empty, so "no filesort" holds by default; the earlier version failed on a missing column. `explain` leaves out `NULL` and unreadable columns alike. Suggested fix: keep `NULL` as an empty text so absence means unreadable, and fail on it.

### AY7 — Ways of running cargo the workflow test does not see (Info; demonstrated)

Adding any of these steps to `ci.yml` left `cargo_outside_xtask_is_fenced` green: `${CARGO:-cargo} test`, `cargo.exe test`, a full path ending in `cargo.exe`. Programs that run cargo themselves are unseen as documented.

### AY8 — Documents (Info; read)

- **Site-builders guide and ARCHITECTURE** do not name AY1; "going back does not show them again" is too strong.
- **ARCHITECTURE** says the new page is "saved again under a new one, which stays". That holds only for a page kept encrypted; a visitor's sign-in page is not saved again and no key exists.
- **ARCHITECTURE** says the Error page takes "the props of its frame alone" without saying that these include the account's name, e-mail address and menu.
- **ROADMAP** contradicts itself after the merge: the AQ8 line says the two-tab browser test "has not been run", the fifty-sixth line says the browser tests ran against a mock.
- **Fifty-sixth review's status table** lists `e2e/auth.spec.ts` as a test of AW1; see AY2.

### Beside the scope (demonstrated, not judged)

- A server built without optimisation on Windows overflowed a worker's stack at the first page request and died. With the workspace crates lightly optimised it ran.
- `corlith migrate` from a fresh directory on Windows refused the default relative plugin directory ("cache directory path has to be absolute").

## Checked and found sound

- **Tests run, all passing:** `corlith-db` (all), `corlith-http` page tests (24), `corlith-media` storage (10), `corlith-cli` audit, `corlith-entity` lock order (5), three `corlith-admin` review files (7), `xtask` (57); frontend history-key, session, app, layout and shell tests (105).
- **Guards removed alone:** 24 in `history-key.ts` and `app.tsx`, 13 in the server, `xtask` and `ci.yml`. Every removal failed a test.
- **Set A state machine (read in the client library, 3.11.0).**
  - A cancelled or replaced visit fires `finish`, so nothing is left counted as under way.
  - A visit ended by Back is cancelled before the history page is set.
  - A page fetched ahead is used without a `start`, so it cannot end the stale state.
  - A told tab cannot stay stale for ever: Back to a forgotten entry is itself a whole visit.
  - Tabs cannot set each other off; a told tab posts nothing.
  - The second save (`router.remember`) does not redraw, so typed text stays. The app uses no remembered form state. The extra key in the remembered state is harmless on later visits.
  - A hash click during the save of an unencrypted next page cannot slip in between; for an encrypted one the last save wins.
- **Error page props.** `SiteShell` reads only `site`, `auth`, `menu`, `language` and `theme`; no page or layout reads a prop it now lacks.
- **Set B, who is asked.**
  - The principal is cached per request by the outermost layer, so the new question costs no statement and cannot fail once the shared props were built.
  - If resolving the account fails, the shared props fail first and the error falls back to JSON, as before.
  - A visitor's pages are unchanged.
  - Redirects carry no page. The page after a sign-out is plain and orders the history cleared.
- **Plan helper.** It takes a typed `SELECT`, refuses a guarded handle and a scope, and adds no exception to the boundary test. It lives in the same always-compiled `testing` module as `execute_raw`, which is far stronger, so it adds no new reach.
- **Changed assertions** in `fiftieth_review.rs` and `fifty_second_review.rs` are right for the new rule and no weaker.
- **Audit escape** walks JSON's own escapes correctly, `\\` and `\u` included.

## Not checked

- Anything on Linux, PostgreSQL, MySQL or MariaDB; the Unix code was read only.
- The browser stack as CI runs it (containers, production mode, server-side rendering). My server was a development-mode build on Windows with SQLite.
- Other browser engines, and a real back/forward cache.
- AY3 in a browser.
- A body over the limit (my attempt did not reach it); panics and 500 pages were read, not triggered.
- Removing the kernel's `signed_in` alone; only the HTTP layer's use of it was removed.
- The full workspace suite, clippy and the frontend lint and type check.

## Status of the findings (added by the author of the fixes)

"Fixed" means written and tested by the author, awaiting independent verification. AY1 and AY2 were
confirmed first in Chromium against the real server, with the client build of the code reviewed.

| Finding | Status | What was done | Tests |
| --- | --- | --- | --- |
| AY1 | Fixed, but for what plugins answer themselves (ROADMAP) and for what the sixtieth review found in a browser that keeps a `no-store` page whole across a sign-out, which Chromium does not (BA1: one frame of it; BA2: what was typed, shown to the next account; their fixes are in that review's status table) | Server: every page rendered for a signed-in account, or kept encrypted, is `private, no-store`, whatever the handler or the page cache said, and is not rendered on the server. Client: such a page is hidden when it is left, and comes back out of the back/forward cache only while the mark is the one its document last acted on; a document loaded by Back or Forward is drawn only if its history entry opens with the tab's key and is the same account's. Otherwise the server is asked, with a notice in the page's place. Cost: across the boundary to the site, typed text is lost where the browser does not keep a `no-store` page whole | `crates/corlith-admin/tests/fifty_eighth_review.rs`, `caching.rs`, `cache_surfaces.rs`; `history-key.test.ts`, `history-key.library.test.tsx`, `held-page.test.ts`, `app.test.tsx`, `protections.test.ts`; `e2e/history.spec.ts` (back/forward cache on; slow line, no connection; same and other tab; pages kept whole only through a proxy that rewrites `no-store`). The document from the HTTP cache had unit tests only, until the sixtieth review's `e2e/history-stored.spec.ts` |
| AY2 | Fixed | Both tests begin on the site, from where the sign-in page arrives in the same document. With the guards of AW1 taken out both fail | `e2e/auth.spec.ts` |
| AY3 | Fixed | A visit ends the stale state only if the page it brought is the one on the screen | `history-key.library.test.tsx` (both sequences, the real library), `history-key.test.ts` |
| AY4 | Fixed for `.tmp` alone (sixtieth review BA5) | The mode is changed only if it differs; for `.tmp` a failure is a warning and the write goes on. For the directory of an object that another user owns the write still fails: a process that may write there never finds `0750`, which lets only the owner write. The guide says that the server must own the store | `local.rs` (Unix only, run on Linux); that the write goes on has no test |
| AY5 | Fixed | Guide, ARCHITECTURE and the comment say that the number grows with each sign-in and sign-out | read |
| AY6 | Fixed | `NULL` is kept as empty text, and a column that is missing or cannot be read fails the test | `lock_order.rs`, `corlith-db` unit test |
| AY7 | Fixed | `cargo.exe`, with or without a path, and `${CARGO:-cargo}` are seen | `xtask` unit test |
| AY8 | Fixed | All five places corrected | read |

Beside the scope, both fixed: the threads that serve have a stack of 16 MiB (`corlith-cli`), and the
plugin runtime's compile cache gets an absolute path (`corlith-kernel`).
