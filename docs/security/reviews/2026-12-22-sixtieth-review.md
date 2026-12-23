# Sixtieth security review

2026-12-22. Private pages after a sign-out, and the other answers to the fifty-eighth review.

This is an agent review. It does not replace the required human review of these security-critical changes.

Scope: `git diff dd69435^1 dd69435` (`4d1f1d7`, `3ead947`, `e40b36f`, `8c60d3b`, `946d406`, `9fb8917`, `1e24d86`, `cb7f6c5`), which answers AY1 to AY8 of the fifty-eighth review, read at `dd69435`. Nothing was fixed, committed or pushed. The worktree is clean. Installed packages, builds, my target directory and scratch files are deleted. The servers, the two containers and the two volumes I started are stopped and removed, each by its own id or name.

How it was tried:
- **Server:** built from this tree without optimisation on Windows, in development mode on SQLite, on a port of its own.
- **Browser:** Chromium 1259 through Playwright, with its back/forward cache on (`channel: "chromium"`).
- **Line:** a small proxy of my own that can delay answers, drop them, answer 502, and rewrite `no-store` to `no-cache`, as the suite's own "kept whole" tests do.

## Verdict: go with conditions

The owner's requirement holds in Chromium against the real server, with the headers the server really sends. After a sign-out in the same or another tab, Back and Forward to an administration document ask the server and end on the sign-in page. Nothing of the account was drawn on a slow line or without one. The scenario AY1 was shown on is closed.

Nothing found is above Low. The conditions:

1. BA1 and BA2 fixed, or written down as limits the owner accepts. Both arise only in a browser that keeps a `no-store` page whole across a sign-out. Chromium did not do that in any run, but the change says it does not rely on that.
2. BA3: a failing test for each guard that has none.
3. BA4 to BA7: the documents corrected where they say more than the code does.

## AY1 to AY8 (fifty-eighth review)

| Id | Judgement | Basis |
|---|---|---|
| AY1 | Closed for Chromium; two residues | The original scenario was replayed: no back/forward cache, document from the HTTP cache, answers 2 s late, sign-out in the same and in another tab. The requests were `GET /admin/people` then `GET /login`, the navigation type was `reload`, and no recorded frame showed the page. Signed in as an administrator, 55 addresses were fetched as document, page object and partial answer: all carried `no-store`, none was rendered on the server. Residues: BA1, BA2. |
| AY2 | Closed | `e2e/auth.spec.ts`: 11 of 11 pass against the real server. `e2e/history.spec.ts`: 9 of 9. |
| AY3 | Closed | Unit tests pass; removing the comparison in `shown()` fails four. |
| AY4 | Closed as far as it goes | Compiled and run on Linux in a container of my own: the storage tests pass, three runs. Removing the mode check fails one test, removing the mode of the temporary file fails another. Residue: BA5. |
| AY5 | Closed | Read. |
| AY6 | Closed | The plan tests pass on MariaDB 11.4 (5 of 5) and on SQLite (three say they skip). Dropping `NULL` again fails the database crate's own test on MariaDB. |
| AY7 | Closed | `xtask`: 57 pass. Removing the fallback, or the `.exe` suffix, fails a test. |
| AY8 | Mostly | The five places are corrected. New mismatches: BA6. |

## Findings

### BA1 — A page kept whole is shown for one frame when it comes back (Low; demonstrated in headless Chromium by recording the frames it presents)

**Place:** `frontend/src/lib/history-key.ts:297` (the page is hidden at `pagehide`); `frontend/e2e/history.spec.ts:104` and `:144` (what the test measures).

**What happens:** hiding at `pagehide` changes the style, but the browser draws no new frame of a page that is leaving. When the page comes back, the first frame presented is the last one drawn before it left.

**Evidence:**
- Setup: People page with text typed in its field, then the site, sign-out, Back, on the "kept whole" line with answers 2 s late. Frames were recorded through the browser's screencast.
- In 7 of 8 recordings the first frame after Back, at 16 to 21 ms, was the whole People page: "Signed in as admin", both e-mail addresses, the typed text, the focus ring still on the field.
- The next frame, at 25 to 33 ms, was empty, and the notice followed at about 330 ms.
- With the processor slowed twenty times the page stayed from about 50 ms to 135 and 236 ms.
- It happened after a sign-out in the same tab and in another.

**Why the suite does not see it:** it counts frames in which the sign-out button is visible by `checkVisibility`. That reads the style, which is already hidden, not what was presented. `drawn: 0` therefore proves less than the test names say.

**Reach:** only where the browser restores the document. With the server's real headers Chromium never did (`restored` was false in every run, signed in or not), because the session cookie changes.

**Consequence:** in such a browser the page of the account that signed out is on the screen for a frame, and longer on a slow device. That is long enough for a recording, and for an eye on a slow machine.

**Suggested fix:** one of these.
- Hide the page when the navigation away begins, so that a hidden frame is presented before the page freezes, and show it again if the navigation does not happen.
- Make the sign-out throw kept documents out, where a browser offers a way.
- Write it down as a limit.

In every case record frames in the browser test, and correct the sentence in ARCHITECTURE (BA6).

### BA2 — What one account typed is shown to the next account (Low; demonstrated in Chromium on the "kept whole" line)

**Place:** `frontend/src/lib/history-key.ts:216`: `router.get(…, { preserveState: true, … })` for a page that is held back.

**Scenario:**
- Account A types into the People page, goes to the site, and signs out in another tab.
- Account B signs in there.
- Back in the first tab.

**Evidence:**
- The page came back from the back/forward cache and was held; one request went out, `GET /admin/people` as a page object.
- It was then shown under "Signed in as bob" with the field still holding "typed by admin, secret".
- With the server's real headers the document was loaded again and the field was empty.

**Consequence:** anything typed and not sent in a kept page (a filter, the unsaved body of an entry) is shown to the next account that may open the same page. The check for "the same account" exists for a document loaded by Back (`mayBeShown`), but not here.

**Suggested fix:** keep the state only if the answer is for the account the held page was made for. Otherwise visit without it, or load the document again. Add the two-account case to `history.spec.ts`.

### BA3 — Guards that can be removed without a test failing (Low; demonstrated)

- **`crates/corlith-http/src/inertia/mod.rs:511`**, `let private = signed_in || encrypt_history`. With `|| encrypt_history` removed, `fifty_eighth_review`, `caching` and `cache_surfaces` of `corlith-admin` all pass (131 tests). Nothing shows that a page kept encrypted for a visitor (an `Admin/*` page a package draws, for one) is `no-store`.
- **The HTTP crate itself.** Its own 24 page tests pass with each of seven guards removed alone: the marker on the document, on the page object, the check in the middleware, the server-rendering guard. The only tests are two crates away. The two I rebuilt against those were caught there ("whatever the handler said" by `cache_surfaces`, server rendering by `fifty_eighth_review`).
- **`frontend/src/styles/app.css:969`**, `.held-page { display: block !important }`, which keeps the notice on the screen after Escape. Removed: all 99 unit tests pass. With it in place I saw it work: after Escape the dialog is closed but visible, and Tab reaches the button.
- **`history-key.ts:242`**, the `back_forward` check in `drawArrived`. Removed, with the client rebuilt and the server restarted: `history.spec.ts` passes 9 of 9. No browser test loads an account's document from the HTTP cache, which is the scenario AY1 was found on. Only jsdom tests hold it (five fail there).
- **`crates/corlith-entity/tests/lock_order.rs`**, the new failure on a missing column. Reverted to the default, the test passes on MariaDB. It is test code, so only a test of the helper could hold it.

For comparison: of 24 client guards removed one at a time, 23 failed a unit test. Hiding at `pagehide` and the `told` check on return each failed four or five browser tests.

**Suggested fix:**
- A unit test in `corlith-http` for the middleware and for both markers.
- One assertion for a visitor on an encrypted page.
- A style test for the notice rule.
- One browser test without the back/forward cache on the rewritten line.

### BA4 — Where the browser refuses storage, a held page stays hidden for good (Info; demonstrated with storage made to throw)

**Place:** `history-key.ts:260` and ARCHITECTURE ("or storage cannot be read, the page stays hidden while the server is asked").

**Evidence:**
- With `localStorage` alone refused, all is as written: a kept page asks the server each time, with no loop.
- With `sessionStorage` refused too, a visit inside the administration fires `start` and never ends. The client library cannot save an encrypted page there. This is older than the change.
- So a held page stays hidden with its notice, also while still signed in. Eight seconds after `GET /admin/people` and `GET /login` had been answered it was still hidden, and "Try again" changes nothing.
- Loading the document again works there.

**Reach:** small. Mainstream browsers that refuse storage refuse cookies too.

**Suggested fix:** in `ask()`, load the document again where storage cannot be read. Say in the documents that client-side visits to encrypted pages need session storage.

### BA5 — AY4: the write still fails where the server does not own an object's directory (Info; read only)

**Place:** `crates/corlith-media/src/storage/local.rs:148` (`restrict(parent, 0o750)`, still an error) and `:218` (`.tmp`, now a warning).

- A process that may write to a directory it does not own finds a mode other than `0750` there, since `0750` lets only the owner write. So the check that was added never spares it the `chmod`.
- For `.tmp` it now gets the warning at every write. For an existing directory of the object the write fails as before.
- The guide's new sentence (the server must own the store) is the real answer. The status "the write goes on" holds for `.tmp` alone.

**Suggested fix:** say so in the status table. Warn once, not per write.

### BA6 — Documents (Info; read against what was seen)

- **ARCHITECTURE** ("A page of an account is hidden as it is left"), **site-builders guide** ("asks the server before it shows any of them"): BA1.
- **ARCHITECTURE** on storage that cannot be read: BA4.
- **ROADMAP**, the AQ8 line: the tests "with the back/forward cache … have run in Chromium against the real server". They ran through a proxy that rewrites the server's `no-store`. With the real headers Chromium restored no such page in any run, so the kept-whole path is proven for an assumed browser only. Say that.
- **Fifty-eighth review's status table**, AY1: "Fixed" needs the residues BA1 and BA2. Its tests list should say that the HTTP-cache path has unit tests only.
- The open items added for AY1 (what plugins answer themselves, typed text lost across the boundary) and for AY4 are honest. I saw the second: with the real headers every Back across the boundary loads the document again, and loads it twice when the history entry cannot be opened.

### BA7 — Smaller points (Info)

- **Without scripts** (read): a signed-in account now gets an empty `<div id="app">` on public pages too, and the document has no `<noscript>` text. A script that fails to load leaves the same empty page. PAGES says the first, the guides do not.
- **Title and address** of a held page stay (seen: "People · Corlith" while the notice was up). A title can name an unpublished item. The browser's own history lists them anyway.
- **Stacks** (`crates/corlith-cli/src/lib.rs:847`; read, and probed):
  - The 16 MiB applies to every thread of the runtime, the blocking pool included, and in optimised builds that do not need it.
  - I found no recursion a visitor can reach: depth limits exist for the web API body, compositions, menus, terms and listings.
  - The unoptimised server answered search queries nested 3,000 deep, 6,000 negations, 3,500 path segments, 5,000 query parameters and JSON nested 200,000 deep (refused before parsing), and went on serving.
  - The size hides nothing I could find. It could be tied to unoptimised builds.
- **Workflow check** (read): `cargo.EXE` and `Cargo` are not seen, which matters only on a runner with a file system that ignores case (all jobs run on Linux). A program whose name merely ends in `bash` in front of the fence script passes as fenced. Both are slips, not attacks.

## Checked and found sound

- **In Chromium, the server's real headers.**
  - Back and Forward after a sign-out in the same and in another tab, late answers and none: the server is asked, the sign-in page follows or the browser's own error page shows, and nothing of the account is drawn.
  - The sign-in document does not come back with the password in it: both fields were empty after Back, on either line.
  - Back to a document as another account loads it twice and shows the new account's page, empty of typed text.
- **Pages kept whole (rewritten line).**
  - Signed in, the page is back at once with what was typed, nothing asked.
  - After a sign-out it is held, with the notice at about 330 ms.
  - Without a connection the browser retried five times and then stopped. No further request came in 12 s, and each "Try again" made one.
  - On a 502 answer the notice stays and "Try again" works once the line does.
  - Forward behaves as Back.
- **The notice.** A modal dialog labelled by its text, focus on the button, nothing else in the accessibility tree, the page's own text not readable. Escape, Tab and Enter behave.
- **No `BroadcastChannel`.** The mark alone does it, in both modes.
- **Server.**
  - Signed in, the only answers without `no-store` were `/sitemap.xml` and `/robots.txt` (`no-cache`, the same for everybody, no account in them).
  - A visitor's pages keep their policy and their server rendering (tests; visitor headers seen).
  - The page cache stores props for visitors only and is bypassed for an account (read; `caching` passes).
  - `signed_in` reads the principal cached with the request (read).
- **Tests run, all passing.** Frontend history, held-page, app and style tests (99); `corlith-http` page tests (24); `fifty_eighth_review` and `caching` on PostgreSQL and on SQLite, `cache_surfaces` on SQLite; `lock_order` on MariaDB and SQLite; `xtask` (57); `corlith-media` storage tests on Linux.
- **Beside the scope.** `corlith migrate` and `serve` in a new directory took the default relative plugin directory. The unoptimised server on Windows served every page of this review without a stack overflow.

## Not checked

- Other browser engines, and a real back/forward cache holding these pages under the server's own headers.
- Duplicated, restored and discarded tabs, and private windows: read only.
- A site over plain http from another machine: read only. The double load it causes was seen in the equivalent case of a history entry that cannot be opened.
- Session expiry and sessions ended from elsewhere, which the documents list as not covered.
- What plugins answer themselves.
- Server rendering in a browser, production mode and the container stack as CI runs it.
- The plan test on MySQL and PostgreSQL (MariaDB only).
- The warning path of AY4 with a directory of another user (BA5 is by reading).
- The kernel's and the command line's own new unit tests; I saw their effect instead.
- The full workspace suite, clippy, and the frontend lint and type check.
- BA1 in a headed browser. The frames are those the headless browser hands to a recording.

Findings by reading only: BA5, BA6, and in BA7 the points on pages without scripts and on the workflow check.

## Status of the findings (added by the author of the fixes)

"Fix written" means written and tested by the author, awaiting independent verification.

| Finding | Status | What was done | Tests |
| --- | --- | --- | --- |
| BA1 | Fix written, awaiting independent verification; a limit written down for browsers that do not throw a page out | A page of an account is left with its message channel open. Chromium throws a kept page out when a message for it comes, so a sign-out or sign-in anywhere in the browser leaves none to come back, and Back loads the document. A page that was on the screen during the sign-out and is left later had its message too early, and came back with its picture; the next document of the tab now sends it another one (not yet when that came out of the back/forward cache: sixty-third review BD1). Hiding when the navigation begins was tried and not taken: see below | `history-key.test.ts`; `e2e/history.spec.ts` records the frames presented |
| BA2 | Fix written, awaiting independent verification | A held page keeps its state only if the answer is for the account it was made for. For anybody else, nobody included, the document is loaded again as well: the frame around the page outlives a page of the client library, and holds a search box and the question for a password. The same for a page out of the history. Found beside it: an answer overtaken by a sign-in or sign-out left the page held with nothing on its way; it is now asked for once more | `history-key.test.ts`; `e2e/history.spec.ts` (two accounts; account, then visitor; the same account again). That the state is kept only for the same account, and the second question, were held by the unit tests alone (sixty-third review BD5) |
| BA3 | Fix written, awaiting independent verification | A test for each guard named | `corlith-http` unit tests (`inertia/mod.rs`: both markers, the visitor on an encrypted page, server rendering; `inertia/middleware.rs`: the policy); `protections.test.ts` (the notice); `e2e/history-stored.spec.ts` (no back/forward cache, the document from the HTTP cache); `lock_order.rs` (its check of a plan is a function with tests of its own) |
| BA4 | Fix written, awaiting independent verification | Where the tab's own storage cannot be written, a held page is loaded again as a document. Documents say that visits inside the administration need that storage | `history-key.test.ts`, `e2e/history.spec.ts` (both storages refused, signed in and signed out: asked once, no loop) |
| BA5 | Fix written, awaiting independent verification | One warning for a store, not one for each write. The status of AY4 in the fifty-eighth review, and the comment in the code, say that only `.tmp` is spared and that the server must own the store | `local.rs` (the function that gives it once; that a write calls it is read only); a directory of another user still has no test (ROADMAP) |
| BA6 | Corrected | ARCHITECTURE, site-builders guide, ROADMAP (AQ8), and the fifty-eighth review's status table; what was proven only through a proxy that rewrites headers is said to be | read |
| BA7 | Decided point by point, awaiting independent verification | **Without scripts:** a document that is not rendered on the server says in a `<noscript>` text, in the request's language, that it needs JavaScript. A script that fails to load still leaves a blank page (ARCHITECTURE). **Title and address** of a held page stay, written down. **Stacks:** the threads that serve have 16 MiB only in unoptimised builds, as optimised ones had none before `9fb8917`; the thread commands run on keeps them. **Workflow check:** cargo is seen in any case, and the fence only behind `bash` itself | `corlith-http` unit test; `corlith-cli` unit test (unoptimised); `xtask` unit test |

How BA1 was measured: Chromium 1259 (`channel: "chromium"`, back/forward cache on), an unoptimised
server from this tree in production mode on SQLite, the "kept whole" line, answers late, a patch of
one colour on the People page, and every frame of the browser's screencast after Back searched for
it. Half of the recordings of each row have the sign-out in the same tab and half in another,
but for the rows with the page on the screen (another tab).

| Client | The page came back whole | Recordings with a frame of it |
| --- | --- | --- |
| as reviewed | yes | 6 of 6 (the first frame, at 5 to 8 ms) |
| as reviewed, page on the screen during the sign-out and left after it | yes | 5 of 5 (at 5 to 6 ms) |
| as reviewed, but hidden at `beforeunload` | yes | 0 of 6 |
| changed | no | 0 of 8 |
| changed, page on the screen during the sign-out and left after it | no | 0 of 10 |
| changed, message channels taken away (a browser that does not throw a page out) | yes | 2 of 4 (at 6 to 7 ms) |
| as reviewed, and changed, with the server's own headers | no | 0 of 4, 0 of 4 |

While still signed in, the page came back whole with what was typed in 6 of 6 recordings of the
changed client, as before. With the server's own headers it was loaded anew in 4 of 4.

Hiding at `beforeunload` was not taken because nothing tells a page that the navigation did not
happen. After an answer 204, a download and a `mailto:` link the page saw `navigate` and
`beforeunload` and then nothing, and stayed hidden; only a stopped load was reported
(`navigateerror`). Shown again after a fixed time it blinks at each of these, and on a slow line it
is back on the screen before it is left.

Guards removed one at a time: 21 in the client's code and its style rule, and 13 in the server,
the media store and the checks of plans and workflow steps, each failed at least one unit test.
Five of the client's were also removed in the browser, and each failed at least one browser test.
