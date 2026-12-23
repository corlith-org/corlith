# Sixty-third review

2026-12-22. No page of an old account to come back: the answers to the sixtieth review.

This is an agent review. It does not replace the required human review of these security-critical changes.

Scope: `git diff bef33a0^1 bef33a0`, which answers BA1 to BA7 of the sixtieth review, read and built at `cea2a94` (the branch tip, which contains it). Nothing was fixed, committed or pushed. The worktree is clean. Installed packages, client builds, my target directory and scratch files are deleted. The servers I started are stopped, each by its own process id. I started no container.

How it was tried:
- **Server:** built from this tree on Windows, unoptimised and optimised, in production mode on SQLite, on a port of its own.
- **Browser:** Chromium 1259 through Playwright 1.66, with its back/forward cache on (`channel: "chromium"`, `--disable-back-forward-cache` dropped).
- **Line:** a proxy of my own that can delay all answers or one tab's, and rewrite `no-store` to `no-cache` ("kept whole"), as `e2e/line.ts` does.
- **Frames:** recorded through the browser's screencast with a patch of another colour and a reader of my own, and judged as "page as it was left", "something drawn" or "empty".

## Verdict: go with conditions

The owner's requirement holds in Chromium against the real server with its own headers. After a sign-out in the same or another tab, with the page left before or after it, Back asked the server and ended on the sign-in page in 18 of 18 recordings. No frame showed the page and no document came back whole.

Nobody still signed in was left with a hidden page or a reload loop in any run. Typing is kept where it was kept before, with one exception that the documents name: where a browser keeps the page, a sign-in or sign-out anywhere in the browser now throws it out.

Nothing found is above Low. The conditions:

1. BD1 fixed, or written down as a limit beside the one already named, with a browser test either way.
2. BD2: the browser tests made to notice a page that came back whole every time, not in some runs.
3. BD3 entered as an open item for the session layer, for the owner to decide.
4. BD4 to BD7: corrected, or the documents made to say what the code does.

## BA1 to BA7 (sixtieth review)

| Id | Judgement | Basis |
|---|---|---|
| BA1 | Closed for a browser that throws a kept page out; two residues | Ran. Kept-whole line with channels: 9 recordings after a sign-out (same tab, other tab, page on the screen during the sign-out), none restored, no frame of the page. A message sent within 0 to 50 ms of leaving threw the page out in 12 of 12. Without channels the page came back in 9 of 9 and its picture was the first frame in 8 (17 to 26 ms), which is the written limit. New residue: BD1. |
| BA2 | Closed | Ran. 24 cases (kept-whole and own headers, with and without channels, three pages, next account or nobody): nothing typed was carried over, in the page or in the frame's question for a password. For the same account signed in again, the page and its text came back where it was kept. Removing the check in `unveil` fails 3 unit and 2 browser tests. |
| BA3 | Closed for the guards named | Ran. Each of the seven markers and policies in `corlith-http` removed alone fails a unit test there. The notice rule has its style test. With the `back_forward` check removed, `history-stored.spec.ts` fails 2 of 3 and `history.spec.ts` 5 more. Others remain: BD5. |
| BA4 | Closed | Ran. Both storages refused, 8 runs: the page is loaded again once, with no loop and nothing left hidden. Removing the key check fails 2 browser and 2 unit tests. |
| BA5 | Closed as written | Ran the helper's test; read the rest. The call itself has no test (BD5), which ROADMAP says. |
| BA6 | Corrected | Read against what was seen. New mismatches: BD7. |
| BA7 | Closed | Ran. `<noscript>` text seen with scripts off in English and French, for a visitor and for an account, with no policy violation. The optimised server served 400 pages. `xtask`: 57 pass, and three guards of the workflow check each fail a test. |

**Changes to existing tests.** None weakens a test.
- `tests/inertia.rs`, `tests/ssr.rs` and the unit test of `document` now expect the `<noscript>` element between the page object and the root; each still pins both ends.
- `history-key.test.ts`: the test that a channel is closed in the back/forward cache is now about a visitor's page, and a new one holds the opposite for a private page. `preserveState: true` gave way to a test of the function that decides it. "Gives way to a visitor's page" now expects a reload, with a new test for a page that was a visitor's itself.
- `history.spec.ts`: the assertions of the old "kept whole" row (held back, notice, try again) moved to the row without channels. The Chromium row now expects the document to be loaded anew. `expect.poll` in place of a single look changes nothing, since the count only grows within a document.

## Findings

### BD1 — A page told on the screen is not thrown out when the tab leaves it for a document out of the back/forward cache (Low; demonstrated on the kept-whole line)

**Place:** `frontend/src/lib/history-key.ts:398` (`throwOutTheOneLeft` runs only when a document's scripts start) and `:416` (a restored document only closes its own channel and removes the name).

**Scenario:**
- A visitor's page, then the sign-in page, then after the sign-in the administration, which is a new document.
- Another tab signs out while the administration is on the screen.
- Back in the first tab: the sign-in document comes out of the back/forward cache.
- Forward.

**Evidence:**
- Kept-whole line, channels on: the administration page came back whole in 3 of 3 runs. Its picture was the first frame at 14 to 24 ms, then empty, then the sign-in page.
- With the server's own headers: not restored, no frame, 3 of 3.
- A trace of the channels and of `sessionStorage` shows why. The restored document's `pageshow` runs before the `pagehide` of the page being left has written the channel's name, and nothing looks again.

**Consequence:** the same one frame as BA1, in the browser BA1 was closed for. ARCHITECTURE and ROADMAP name only "left for another site" as the case without a following document.

**Two fixes I tried did not work:**
- Calling `throwOutTheOneLeft` at the `pageshow` of a restored document: the name is not there yet (3 of 3 still showed the page).
- A Web Lock taken when told: Chromium kept the page all the same.

**Suggested fix (not tried):**
- Open the channel and write its name when the page is told, not when it is left.
- Let a restored document send once at `pageshow` and once more shortly after.
- Or write the case down as a limit.
- In either case add a browser test of this sequence.

### BD2 — The browser tests notice a page that came back whole only in some runs (Low; demonstrated)

**Place:** `frontend/e2e/history.spec.ts:118` (`expectNeverPresented`), `:42` and `:46` (the count and `restored` start again with each document), `frontend/e2e/line.ts:112`.

**Evidence:**
- With `throwOutTheOneLeft()` removed, the client rebuilt and the server restarted, the page does come back whole (trace). The test "Back shows no picture of a page that was on the screen during the sign-out" in the Chromium row passed 1 of 1, then 4 of 6.
- The picture is not presented, or not recorded, every time. The author's own table has 2 of 4 for a page that came back.
- `restored: false` is asked of the last document, which is the sign-in page by then. So nothing else in the test knows that the earlier document was restored.

**What the method can do:**
- It does see the failure it is for. The suite's control passes ("So the recording does see a page that comes back"), and my own recording agrees.
- It sees only the picture of the very document that was left, since the patch is put into that one. A page drawn anew by a later document is judged by the style count, which is reset at each `pageshow`. Only `history-stored.spec.ts` carries a document's record across a reload, and only without the back/forward cache.
- In the row without channels the pattern allows any number of frames of the page at the start, so a page that stays up for seconds passes.

**Suggested fix:**
- Record each `pageshow` with `persisted` outside the document (an exposed function, or `sessionStorage` as `history-stored.spec.ts` does), and assert in the rows that throw out that none was restored after Back.
- Add the patch by an init script to every document at that address.
- Bound the frames allowed in the row without channels.

### BD3 — A request in flight across a sign-in ends the sign-in (Low; demonstrated; older than the change and beside its scope)

**Place:** the session layer (`crates/corlith-http/src/session.rs`). Seen in the cookies, not read to its source.

**Scenario:** a held page is asked for in one tab while the person signs in again in another. All answers are 700 ms late and arrive in order.

**Evidence (cookies recorded at the proxy):**
- The held tab's follow-up request left with the old session cookie, before the answer to the sign-in had arrived.
- The server no longer knew that session and answered with a new, empty one.
- That answer arrived after the sign-in's and replaced its cookie. The next request was a visitor's, and the sign-in page came again.
- 6 of 6 sequences on the even line. Also seen with only one tab's answers late.

**Consequence:** the person signs in and is signed out again without a word. It needs two tabs busy within one round trip, so it is rare on a fast line. The question a held page asks is one more request that can be under way just then. Nothing of an account is shown.

**Suggested fix:** an open item for the session layer. For a short while after a sign-in, answer a request that names the session just replaced without setting a session cookie.

### BD4 — After an answer that was overtaken, the tab asks for the address that answer led to (Info; demonstrated)

**Place:** `frontend/src/lib/history-key.ts:267` (`ask` uses `window.location.href`) and `:441`.

**Evidence:**
- A page held back after a sign-out, then a sign-in in the other tab while it is asked for.
- The first answer is the redirect to the sign-in page. It is not shown, but it has taken the address and the page's place under the cover.
- The second question is for `/login`. The tab ended on the sign-in page while signed in, for the same account and for another one.
- The typed text was gone also for the same account, which would have kept it had the answer not been overtaken.
- No loop and nothing left hidden. Requests for the page: 3 to 5 in all.
- The other direction is sound: an answer made for the account before a sign-out and arriving after it was not shown in 3 of 3 runs, and the second question ended on the sign-in page.

**Suggested fix:** remember the address of the page held back and ask for that. Or say in ARCHITECTURE that the second question may end on the sign-in page.

### BD5 — Guards that can be removed without a test failing (Low; demonstrated)

- **`crates/corlith-http/src/inertia/mod.rs:645`**, `html::escape` around the `<noscript>` text. Removed: 27 unit tests and both integration files pass. It is a second line: an override of `app-no-script` holding markup was refused by the catalogue check, and a plain one was shown (seen).
- **`crates/corlith-media/src/storage/local.rs:234`**, `&& self.first_warning()`. Removed: the store's test passes. Only the helper is tested. ROADMAP says so.
- **`crates/corlith-cli/src/lib.rs:854`**. The only test of the stacks is compiled in unoptimised builds alone (`:930`). Nothing fails if an optimised build is given large stacks again, or has too little room.
- **`history-key.ts:356`**, `exit.onmessage`. Removed: all unit tests pass, and the browser test passes too. Chromium threw the page out without a listener. Either it is not needed, or the browser it is for has no test.
- **The second question and `preserveState`** are held by unit tests only: the whole browser suite passes without either (29 of 29). That is enough, but the status table reads as if more were seen in the browser.

For comparison: of 19 client guards removed one at a time, 18 failed a unit test. Of 16 in the server, the store and the workflow check, 14 failed one.

### BD6 — What the open channel costs somebody still signed in (Info; demonstrated on the kept-whole line)

- **Nothing with the server's own headers:** Chromium kept no page of an account in any run, as before. While signed in, Back loaded the document once and the typed text was gone, as before.
- **Kept-whole line, three tabs each with a kept page:**
  - Nothing happened, ordinary work in another tab, a step-up through the dialog, opening the security page: all pages came back at once with their text, and no message was sent.
  - A sign-out and sign-in as the same account in another tab: every kept page in every tab was thrown out, and the text was gone. Without channels the same pages came back with their text after one question. The change gives that up, and ARCHITECTURE says so.
  - A sign-in form left open in another tab and sent while already signed in as the same account does the same.
- A visitor's page keeps its channel closed and came back with its text.
- **Storage refused, own headers, signed in:** each Back loads the document twice.
- **Outlook:** if the session cookies are renewed less often (the open item of AY1), Chromium will start to keep these pages. The paths proven only through the proxy then become the ordinary ones, BD1 included.

### BD7 — Documents and smaller points (Info; read against what was seen)

- **ARCHITECTURE**, "gets its message from the next document of the tab": not when that document comes out of the back/forward cache (BD1). The same for the BA1 residue line in ROADMAP.
- **ARCHITECTURE**, "it is asked once more": BD4.
- **Sixtieth review's status table**, BA5 "that it is given once": the helper only.
- **`<noscript>`** in a language without a catalogue: the English sentence stands in a document marked `lang="ar" dir="rtl"`, without a `lang` of its own (seen).
- **Workflow check** (read): `before.ends_with('{') && before.contains('$')` also takes `{cargo,} test` after any `$` in the line for a variable. A slip, not an attack.
- The other new sentences match what I saw: the guide's lines on typed text and on storage refused, PAGES on documents not rendered on the server, ROADMAP on the proxy.

## Checked and found sound

- **Frames after Back, 48 recordings.**
  - Own headers: no frame of the page after a sign-out. The page was left before or after the sign-out, in the same or another tab, with or without channels.
  - Kept-whole line with channels: no such frame either.
  - While signed in on the kept-whole line the page was there at once with its text, and nothing was asked.
- **Reload paths.** 30 sequences of signing out and in, in another tab, before and during the question, up to five steps, with and without channels: none ended hidden, none went on asking after it settled. `unveil` reloads once, and the document loaded by a reload is drawn, not held again.
- **No `BroadcastChannel`:** the mark alone does it in every row.
- **Scripts off:** the text is visible and there is no policy violation. With scripts off and an account's cookies there is no server-rendered markup.
- **Other browsers** (read): a private page is `no-store`, which keeps it out of the back/forward cache where an open channel would also do so. So the channel costs nothing there.
- **Optimised server:**
  - 400 pages opened as document and as page object. That is everything reachable from the administration and the site after the suite's content, listing, placement, term, display, reference and path tests had filled it.
  - Search queries nested 3,000 deep, 6,000 negations, 2,000 terms, 3,500 path segments and 5,000 query parameters were answered.
  - No stack overflow, and it went on serving. The history tests pass against it, 29 of 29.
- **Tests run, all passing:**
  - Frontend unit tests: 1002.
  - `corlith-http` page tests: 27 unit, 20 and 4 in `tests/inertia.rs` and `tests/ssr.rs`.
  - `xtask`: 57.
  - The stack test of `corlith-cli`; with the setting removed it ends the test process.
  - The store's warning test, and the four plan tests of `lock_order.rs`.
  - `history.spec.ts` and `history-stored.spec.ts`: 29 of 29, on both builds.
  - `auth.spec.ts`: 11 of 11.

## Not checked

- Other browser engines, a headed browser, and a real back/forward cache holding these pages under the server's own headers.
- The render service was off, so a visitor's server-rendered page without `<noscript>` rests on the unit test.
- Linux. The store's Unix tests and a directory of another user (BA5) are by reading.
- `lock_order` against MySQL or MariaDB: only its four tests of the helper ran.
- A search box in the frame: the site as installed has none there, so "the frame" was the question for a password.
- Discarded and duplicated tabs, private windows, session expiry, what plugins answer themselves.
- The full workspace suite, clippy, the frontend lint and type check, the container stacks.
- One test of `cards.spec.ts` failed in my run, after `interface.spec.ts` had changed the languages. It is outside the subject and I did not examine it.

Findings by reading only: in BD7 the workflow check and the status table. BD3 was seen at the proxy, not traced in the session code.

## Status after the fix (added by its author; to be verified independently)

| Finding | Status | What was done | Tests |
| --- | --- | --- | --- |
| BD1 | Fix written, awaiting independent verification; the limit that is left written down | The suggestion works. A page that is told opens its channel and writes the channel's name at once, not when it is left; up to date again, it takes both back, so that it stays kept. The document that follows, new or out of the back/forward cache, sends there at once and once more after 100 ms. With the name there early, the first message was enough in every run; the second is a margin for a slow device, held by the unit tests alone | `history-key.test.ts` (six tests); `e2e/history.spec.ts` "Forward shows no picture …" in each of the three rows |
| BD2 | Fix written, awaiting independent verification | Each `pageshow` is recorded with its address and `persisted` in the tab's storage, where later documents do not wipe it out, and the tests ask that the page never came back whole (or once, where channels are missing). The patch is put into every document at the address for as long as it shows the account. Without channels the picture may last three frames, not any number | see the runs below |
| BD3 | Fix written, awaiting independent verification; a residue in the ROADMAP | The source: the sign-in deletes the old session's row, and the later request, which names it, is then like one with a dead cookie: it starts an empty session or removes the cookies. A session replaced by a sign-in, the second step or a change of security settings is now remembered for ten seconds, in the session table as an empty row of its own. An answer to a request that names it sets and removes no cookie. The old id still names nobody (fixation), a request that needs a token is refused, a sign-out is not remembered, so its cookies are dropped as before, and a sign-in always sets its own. Not covered: an answer made before the sign-in and arriving after it | `session.rs` (memory and database, also cut off at each wait), `tests/sessions.rs`; `e2e/history.spec.ts` "a request under way in another tab …" |
| BD4 | Fix written, awaiting independent verification | Two causes. The question was for the tab's address, and is now for the page's own (held by unit tests: with the pages of the site as installed, the browser goes the second way). And the answer that leads from the administration to the sign-in page is one that loads another document: it was followed although it did not count. It is now refused while a page is held back and somebody signed in or out meanwhile. In the browser what was typed is kept too | `history-key.test.ts` (two tests); `e2e/history.spec.ts` "a page held back is asked for once more …" |
| BD5 | Fix written, awaiting independent verification | A test for the escaping, for the single warning and for the stacks of an optimised build (each asks the function that decides; no optimised build is made by the tests). `exit.onmessage` is removed: Chromium throws the page out without a listener in every run below. The second question now has a browser test; that the state is kept for the same account only is still held by unit tests, and the sixtieth review's table says so | `inertia/mod.rs`, `local.rs`, `corlith-cli` `lib.rs`; `e2e/history.spec.ts` |
| BD6 | Nothing to build | The cost is as described and in ARCHITECTURE. BD1's fix does not add to it: a page that is up to date again gives its channel up | — |
| BD7 | Corrected | ARCHITECTURE, ROADMAP and the sixtieth review's table. The `<noscript>` text has `lang="en" dir="ltr"` where the document's language does not have it. The workflow check sees `{cargo,} test` after a variable | `inertia/mod.rs`, `bundle.rs`, `xtask` |
| `cards.spec.ts` | Corrected | A fault of the test: it looked for the only "(not translated)" of the page, and after `interface.spec.ts` the site has Arabic too, so there are two. It now asks in the row of the language it translates into | run after `interface.spec.ts` |

Browser runs: Chromium 1259 with its back/forward cache on, an unoptimised server from this tree in
production mode on SQLite, the "kept whole" line, other work running on the machine. One guard of
`history-key.ts` removed at a time, the client built anew for each:

| Removed | "Back shows no picture …", page on the screen | "Forward shows no picture …" (BD1) |
| --- | --- | --- |
| nothing | 10 of 10 pass | 10 of 10 pass |
| the message to the document that was left (BD2's proof) | 10 of 10 fail | 10 of 10 fail |
| the message from a document out of the back/forward cache | 10 of 10 pass | 10 of 10 fail |
| the name written when told (written when left, as before) | 10 of 10 pass | 10 of 10 fail |
| the second message | 10 of 10 pass | 10 of 10 pass |
| the first message | 10 of 10 fail | 10 of 10 pass |

The BD4 test passed 10 of 10, and failed 3 of 3 when an answer that does not count is followed to
another document. The BD3 test passed 10 of 10, and failed 10 of 10 against a server
that does not remember a replaced session: the person signed in is shown the sign-in page. Its first
two versions passed there too, once because the requests came in another order than meant, once
because any page with a heading satisfied it; both are now asserted.

Guards removed one at a time, and the tests that failed:

| Removed | Failed |
| --- | --- |
| `history-key.ts`: each of 22 changes to what BD1 and BD4 added (the five above, and: up to date again, a private page that came later, shown again, while asked, for a visitor, one channel only, the name left in storage, the address from Back or Forward, an answer in time, a part of a page, the mark read first) | at least one test of `history-key.test.ts` each |
| `session.rs`: remembering a replaced session | `a_request_that_a_sign_in_overtook…`, both `a_session_replaced_in…`, `sessions_persist_in_the_database` |
| leaving the cookies alone | `a_request_that_a_sign_in_overtook…`, both `a_session_replaced_in…` |
| a sign-in with a replaced id sets its own cookies | both `a_session_replaced_in…` |
| remembering before deleting | `a_session_replaced_in_the_database…` |
| not remembering a sign-out | `signing_out_ends_the_session_id`, both `an_overlapping_sign_out…`, and three more |
| the end of the ten seconds (memory) | `a_session_replaced_in_memory…` |
| `inertia/mod.rs`: escaping, `lang`, only where it differs, `dir` | `a_page_drawn_in_the_browser_says_that_it_needs_scripts`, each |
| `local.rs`: one warning | `a_store_warns_once_about_its_temporary_directory` |
| `corlith-cli`: small stacks when optimised | `an_optimised_build_serves_from_small_stacks` (4 MiB since; the runtime's own 2 MiB when written) |
| `xtask`: a brace is not a variable | `an_unfenced_cargo_is_seen_anywhere_in_a_command` |

Not proven: a real device slow enough for the second message, other browser engines, a headed
browser, and an optimised server. In the full browser run the test that stops the render service was
left out, and two tests of plugin upgrades skipped themselves for want of a built component.
