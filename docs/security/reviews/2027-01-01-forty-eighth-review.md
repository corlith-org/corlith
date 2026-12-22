# Review 48 — the token cookie paired with its session, sign-out with a new id, the client's single retry

Scope: `git diff ac966b9..59617aa` (commits `c6ac1d1`, `034787f`, `59617aa`), closing review 46 (AM1–AM10).
Method: reading only — source, tests, docs, `tower-sessions` 0.15 / `tower-sessions-core` 0.15 /
`tower-sessions-sqlx-store` 0.16 / memory store 0.15 in the cargo registry, and `@inertiajs/core` 3.11.0 in
`frontend/node_modules`. Nothing was built, run, edited or committed.

**This is an agent review. Human review of security-critical changes remains outstanding.**

## Summary

The check itself is unchanged: `verify` (`crates/corlith-http/src/csrf.rs:271-280`) accepts exactly what it did
(`!wrong_origin` is the old `origin_ok`; a missing `Origin` passes, an unparsable one fails, the token must equal the
session's). `foreign` only decides whether a refusal starts a session. No route was exempted. The layer order is
security > access log > `pair_cookies` > session layer > `hand_over` > Inertia > CSRF > handler for pages, and the
same pairing around the web API's session layer; `with_sessions` is the only installer (`lib.rs:63`,
`api/mod.rs:290`). I found no way to pass an unsafe request without the session's token, no cacheable answer
carrying `Set-Cookie` (the outermost `default_cache_control`, `security.rs:45-61`, still turns it into `no-store`),
and no loop or wrong-target resend in the client retry.

One Medium item (not introduced here, but the new text and comments claim the opposite), five Low, seven Info.

## Findings

### AO1 — Medium — a signed-out session can be saved again under its old id, signed in; a holder of the old id can force it (pre-existing; widened slightly by `repeat`)
- Where: `crates/corlith-http/src/session.rs:285-291` (`logout`), `session.rs:197-204` (`DbSessionStore::save`),
  the stores' upserts (`postgres_store.rs:152`, `mysql_store.rs:140`, `sqlite_store.rs:106`, memory store `save` =
  `insert`), `tower-sessions` `service.rs:251-277`; `csrf.rs:260-266` (`repeat`).
- Scenario, accidental: a request loads the session, the sign-out deletes the row, the first request then answers
  with the session modified (every page render takes the flash keys, which marks it modified; so does `repeat` when
  the token cookie is missing or different). The library calls `save`, every store writes the row anew, and the
  answer sets `corlith_session=<old id>` and the old token for two more hours. If that answer reaches the browser
  after the sign-out's, the browser is signed in again without anyone noticing; otherwise the old row is live for
  two hours for whoever knows the id. Needs an overlapping page request (a slow page, a second tab, a reload):
  uncommon, but not rare on a busy admin.
- Scenario, deliberate: someone who holds a copied session id sends overlapping page requests continuously (each
  has a few milliseconds between its load and its save). The victim's sign-out falls inside one of them, the row
  comes back under the id the attacker holds, and the attacker keeps renewing it. Sign-out therefore does not end
  a stolen session, which is the case it exists for. The credential epoch is not changed by a sign-out, so the
  revived row is accepted. (Blocking an account or changing its password is not affected: the epoch check refuses
  a revived row.)
- `repeat` adds one more way to be "modified": before this change a non-page request never saved the session.
- Seriousness: Medium. Precondition is a known session id (the cookie is `HttpOnly`, so this means a copied
  cookie, a shared machine, or a network position). Not a regression; ROADMAP lists it. But `session.rs:281-283`
  ("whoever knew the old one knows nothing of it"), ARCHITECTURE "the old id names nothing afterwards" and the
  status table's "Fixed" read as if the old id were dead.
- Fix: make `save` update-only. `Session::save` calls `create` for a new id and `save` only for an id that was
  loaded, so `DbSessionStore::save` can run `UPDATE … WHERE id = ?` (or check existence in one transaction) and
  write nothing when the row is gone; wrap the memory store the same way. Test: load in request A, sign out in B,
  finish A, assert the old id loads nothing — on the four databases and in memory, with the revert check.
- Status: confirmed by reading for the accidental path; the deliberate path is plausible (no rate limit on pages
  was looked for; not exercised).

### AO2 — Low — when the store's delete fails during sign-out, the browser is signed out but the row stays signed in (new)
- Where: `session.rs:289` with `tower-sessions-core` `session.rs:845-863` (`cycle_id` sets the id to `None` before
  it deletes).
- Scenario: the delete returns an error. `logout` fails (500). The session now has no id and no data, so the
  session layer removes the cookie (`service.rs:236-249`, whatever the status) and `pair_cookies` removes the
  token. The visitor sees an error and no longer holds a cookie; the old row, with the account in it, stays valid
  until two hours without use. With `flush` the id stayed, the cookie stayed, and the visitor could see they were
  still signed in and try again.
- Fix: delete first and change the id only after it succeeded (own helper: `store.delete(old)` then cycle), or on
  failure restore what was there; add a test with a store whose delete fails.
- Status: confirmed by reading.

### AO3 — Low — a late answer to a request sent with the old cookie removes the new pair, and with it the order to clear the history (new with the new id)
- Where: `session.rs:285-291`, `csrf.rs:155-157`, `service.rs:236-249`.
- Scenario: a request that left the browser before the sign-out's answer (another tab, a reload in progress)
  carries the old id. Processed after the sign-out it finds no session and its answer removes both cookies. If it
  lands after the sign-out's answer, the browser has no session, so the next page does not carry `clearHistory`
  (the flag lived in the session just removed) and the goodbye message is lost. Pages with secrets kept in the
  browser's encrypted history stay restorable (fifteenth review F5). With `flush` the emptied session was stored
  again under the same id, so such a request found it.
- Fix: send the clear-history order with the sign-out's own answer (or its redirect target as a full page) rather
  than through the session; or keep it but accept and document the race.
- Status: plausible (ordering in a browser not exercised).

### AO4 — Low — AM1 stays open for a browser that sends neither `Origin` nor `Sec-Fetch-Site`; rule 11 needs the owner's agreement
- Where: `csrf.rs:244-256`; status table "A missing `Origin` is not foreign".
- A cross-site form post from such a browser (old ones; some privacy tools remove both headers) is still answered
  with a new session, which replaces the signed-in cookie. The reasoning in the comment is sound for current
  browsers (all send `Origin` on a cross-origin post, `null` under `no-referrer`), and the alternative would break
  the retry for the same old browsers. It is a narrowing of a reported attack, flagged in bold by the author; rule
  11 asks that the owner agrees to it.
- Other cases checked: `null` is foreign; `same-site` is foreign (such a request does bring the Lax cookies, so
  nothing is replaced, and it gets no token: fine); `none` is not foreign (user-started, cookies are sent); a site
  reached under a second host name or through a proxy that changes scheme or host has every write refused by
  `verify` as before, now also without a token on the refusal, and the client spends one extra request.
- A cross-site `GET` of a form page inside a frame or as an image also arrives without cookies and is answered
  with a new pair; browsers reject a `SameSite=Lax` cookie set by a cross-site answer that is not a top-level
  navigation, so nothing is replaced, but a session row is written each time (AM8).
- Status: confirmed by reading; browser behaviour plausible.

### AO5 — Low — a 5xx answer can split the pair
- Where: `csrf.rs:155-157` with `service.rs:236-277`.
- Scenario: a browser sends a dead session cookie and a token cookie; the handler writes to the session and the
  answer is a 5xx. The session is not empty, so its cookie is not removed, and it is not saved because of the
  status; its id is `None`, so the token cookie is removed. The browser keeps a dead session cookie without token
  until the next answer. Likewise a 5xx page does not renew either cookie and drops what was written. No security
  effect; it contradicts "an answer that sets one sets the other … gone with it" only at the edge.
- Fix: none needed in code; say in the documents that answers with a server error neither save nor renew.
- Status: confirmed by reading.

### AO6 — Low — proof gaps (rule 11)
- `logout_ends_the_id` (`session.rs:526-548`) and `signing_out_ends_the_session_id` use the memory store only.
  That the old row is deleted on Postgres, MySQL, MariaDB and SQLite rests on `two_step.rs`
  `signing_in_as_someone_else_ends_the_current_session_first` (one path, signed-in-then-password) and on reading:
  `DbSessionStore::load` restores the real id (`session.rs:214`), so `cycle_id` deletes the digest of the right
  one; `clear` on a session never loaded builds a record with the cookie's id, so the delete is issued then too.
  By reading it is right on all five stores. A direct test per database that the old row is gone (loaded and not
  loaded) is missing.
- No test for a failing delete (AO2), none for the save-after-sign-out race (AO1), none asserting `Cache-Control`
  on a public file answered with cookies because of `repeat`.
- `a_form_whose_cookies_a_late_removal_took_works_the_second_time` would pass on the code before this change
  except for its `code` assertion; it pins the prop, not a server guard (the table says so, correctly).
- The revert checks claimed in the table could not be verified here.

### AO7 — Info — the retry in `frontend/src/lib/csrf.ts`
- Cannot repeat a request that had an effect: `HttpError::Csrf` is produced in one place (`csrf.rs:226`), before
  any handler; the web API's refusal is JSON without `X-Inertia`, and a refusal answered as JSON
  (`Accept: application/json`) is not repeated. A plugin cannot fake it: its pages have another component (tested),
  and page props win over shared props, so a `page.props` handler cannot set `code` on the `Error` page.
- Cannot loop: the second attempt calls `super.doRequest` directly (tested: never a third request). An aborted
  visit is not resent (`doRequest` checks the signal first).
- Resends the same config to the same URL, same origin only (the token header is added for same-origin URLs only).
  A password or a file goes twice to the place it was meant for.
- Does not hide a refusal: a second 403 is shown. A refusal for a wrong `Origin` (misconfigured base URL, proxy)
  carries the same code, so every write then costs two requests before the error shows.
- `refusedForToken` trusts any 403 `Error` page with `code: "csrf"` from the same origin; only the server makes it.
- Not covered: `stream.ts`, `upload.ts`, the `fetch` calls (ROADMAP), and Inertia's precognition client.
- Status: confirmed by reading.

### AO8 — Info — the `code` prop
- `inertia/middleware.rs:316`. The `Error` page now carries the error class for every failure, 500s included:
  `storage`, `plugin`, `config`, `internal` (`corlith-core/src/error.rs:70-80`). The message stays generic and the
  JSON errors already said the same, so the only news for a visitor is which part failed. `Error.tsx` does not
  show it. If that is unwanted, send `code` only for 4xx.

### AO9 — Info — `repeat` writes the session for any page-side request without a matching token cookie
- `csrf.rs:233, 260-266`. A client that holds a session and leaves out `XSRF-TOKEN` causes one session write and
  two `Set-Cookie` per request, also for files, and keeps the session alive without viewing pages (there is no
  absolute lifetime anyway). It cannot revive a session that ended: a dead id loads nothing and `kept` returns
  `None`; an account ended by its epoch is refused again at the next page. Each such save writes the whole record
  as loaded, so it can undo a concurrent change of the same session (the library's last-writer-wins), which is
  the mechanism behind AO1.
- A second `XSRF-TOKEN` cookie planted from a sibling host name makes the first one sent differ on every request:
  every request then writes, and every write is refused twice. That was a refusal before too.

### AO10 — Info — cookie text in `docs/ARCHITECTURE.md` (lines 553-608): inaccuracies
1. "Changed … the old id names nothing afterwards": not when a request in flight saves it again (AO1) or the
   delete fails (AO2). Must be qualified or AO1 fixed.
2. "Set … exactly these answers … an answer whose handler keeps something for the next page (a message)": form
   errors and typed input kept by the error redirect (`inertia/middleware.rs:283-302`) start a session the same
   way, also when a `GET` handler answers with a validation error; say "a message, form errors or typed input".
   No public `GET` that does so was found, but it was not searched exhaustively.
3. "Renewed … by every page shown", "by any answer that changes what the session holds": not by an answer with a
   5xx status (nothing is saved, nothing renewed, the change is dropped). "by any page-side answer to a browser
   whose `XSRF-TOKEN` is missing or another": not a foreign refusal, a 5xx, or an answer given before the check
   (409).
4. "so a session ends two hours after the last page": after its last renewal, which the same paragraph says can
   be something other than a page.
5. "A session whose account was blocked, or whose password changed, is signed out by the next request that brings
   it": by the next request that looks up the account (pages, the web API without a token); a file request need
   not. The guide says "every other browser" for a password change, this text does not; they should agree.
6. "It holds no address of the visitor": ambiguous. The row can hold a typed e-mail address (flashed input of
   sign-in, sign-up, password reset) and the address to return to. Say "no IP address", as the guide does. (True
   as read: the pending sign-in's origin is `#[serde(skip)]`.)
7. "Stored … what it holds": the flag that orders the history cleared is not listed (it is mentioned under
   "Changed"). Typed input is filtered by field name only, so a secret typed into a field with an ordinary name is
   stored until the next page; the text says "named like a secret", which is exact but easy to over-read.
8. "deleted hourly": only while a worker runs (the guide says so); with in-memory sessions (the testing builder)
   nothing is in the database.
9. "Removed. Both, when the session cookie names no live session and the answer starts none": the token only if
   the browser sent it; see AO5 for the 5xx edge; AO3 for the removal that takes a new pair.
10. The cookies are now persistent (a `Max-Age`): they survive closing the browser for up to two hours. Before,
    `XSRF-TOKEN` ended with the browser. Worth one sentence, since a privacy statement distinguishes the two.

### AO11 — Info — cookie text in `docs/guide/self-hosting.md` (lines 506-556): inaccuracies
1. "The browser sends both to your site only": to the host name, on every port, so another service on the same
   name receives them. "over https only when the site uses https": when the configured base URL is https.
2. "not with what another site's page loads from or posts to yours": they are sent when a visitor follows a link
   from another site, and with requests from pages on other host names of the same registrable domain.
3. "Every page viewed renews both": not a page answered with a server error.
4. "By the browser, two hours after the last page viewed": after the last renewal; the same section lists the
   other renewals.
5. "the next request of every other browser signed in to it signs that browser out": for a blocked account it is
   every browser; and it is the next request that looks up the account.
6. "Signing in and signing out replace both with new values": true by code; subject to AO1.
7. "One row for each session …": shorter than ARCHITECTURE's list. Missing: the time of the last step-up, an
   authenticator setup in progress, a theme preview, the credential epoch. A privacy statement written from the
   guide alone would be incomplete.
8. "A row ends with its cookie and is deleted within the hour after": a row can outlive its cookie by up to two
   hours when the cookie was removed without the row (the browser cleared it, AO2, AO5), and a revived row (AO1)
   has no cookie in the visitor's browser at all.
9. "When they are set": a request that says nothing about where it comes from is treated as the site's own; the
   guide's "Not when it comes from another site's page" has that exception (AO4).
10. Not said: both cookies survive closing the browser (see AO10.10); a lone `XSRF-TOKEN` is removed by the next
    answer.
- Confirmed as written: the two-cookie claim (no other `Set-Cookie` in the crates; the frontend writes no cookie
  and uses no storage outside tests), attributes, the hourly schedule (`jobs.rs:575`), the digest at rest
  (`session.rs:150-160`), IP addresses in two tables only (`corlith-auth/src/schema.rs:111`,
  `corlith-kernel/src/system.rs:319`; a column search, not exhaustive), built assets, theme files, catalogues and
  the health check outside the session layer (`app.rs:584-622`).

### AO12 — Info — the two changed assertions
- `first_visit_issues_session_and_readable_xsrf_cookie`: "not sent again" became "sent again, unchanged, with the
  session cookie, exactly two cookies". The old assertion guarded nothing a visitor relies on. No protection lost.
- `a_dead_session_cookie_takes_its_token_with_it`: "a lone token is left" became "a lone token is removed". The
  old reason (a page beside this one may just have been given it) is the AM5 race, now answered by `repeat` on the
  refusal plus the client's retry; streamed and upload requests are not retried (ROADMAP).
- New tests against their guards, by reading: the lifetime, the removal, `foreign` (both halves and the
  missing-`Origin` decision), the new id at sign-out (fails with `flush` on the memory store in both the loaded and
  the unloaded case), the pending sign-in's id, the web API's pairing, the plugin page without a posting form, the
  retry's limits — each would fail without its guard.

### AO13 — Info — wording
- No other system's name or terms in added text, no AI attribution in the diff or the three commit messages (each
  carries a sign-off). The one hit for a listed word is inside the existing Rust type name used by the example
  plugin, as in review 46.

## Counts

High 0, Medium 1 (AO1), Low 5 (AO2–AO6), Info 7 (AO7–AO13).

## AM1–AM10

| Finding | Result |
|---|---|
| AM1 | Partly: closed for any browser that sends `Origin` or `Sec-Fetch-Site`; open by decision for one that sends neither (AO4, owner to agree) |
| AM2 | Closed (5xx edge AO5, no security effect) |
| AM3 | Partly: new id at sign-out and for a pending second step confirmed on all stores by reading; the old id can come back (AO1), a failed delete leaves it (AO2), a late removal loses the history order (AO3) |
| AM4 | Closed (test present and to the point; not run) |
| AM5 | Partly: closed for Inertia requests; streamed, upload and `fetch` requests not repeated (ROADMAP) |
| AM6 | Partly: far more exact than before; AO10 and AO11 list what is still wrong |
| AM7 | Closed by the author's account; `posting.test.tsx` was not examined here |
| AM8 | Not closed (ROADMAP) |
| AM9 | Not closed (ROADMAP; nothing was reported as a defect) |
| AM10 | Closed |

## Verdict for the public `main` branch

**Go with conditions.** Nothing in this diff weakens the CSRF check, and each change is an improvement on what
`main` has. Before it is pushed:
1. AO1: either make the stores' `save` update-only with its test, or — at the least — take "the old id names
   nothing afterwards" and "whoever knew the old one knows nothing of it" out of ARCHITECTURE and `session.rs`
   and state the gap there and in the guide. The fix is small and is the better choice.
2. AO10 items 1, 3, 6 and AO11 items 1, 2, 7: correct the two documents before a privacy statement is written
   from them.
3. AO4: the owner's agreement to "a missing `Origin` is not foreign", recorded in the review file.

Recommended, not blocking: AO2 (delete before changing the id), AO3 (clear the history with the sign-out's own
answer), AO6 (tests on the database stores), AO8 (`code` only for 4xx), the rest of AO10/AO11.

## Not examined

- No build or test was run; none of the claimed runs or revert checks was verified.
- Browser behaviour: cookie acceptance on cross-site answers, the order in which concurrent answers are applied,
  `Origin` on old browsers, what conditional (304) answers with `Set-Cookie` do in a shared cache.
- `frontend/src/pages/Site/posting.test.tsx`, the Playwright tests, `stream.ts` and `upload.ts` beyond their
  mention, Inertia's precognition client.
- Whether a panic inside a handler is caught and where; request and body timeouts (they bound AO1's deliberate
  path); rate limits on pages.
- The password-change handler (whether the changing browser keeps its session), sign-up and address confirmation
  sign-ins, what plugins or modules may keep in a session, language overlays (AM9).
- A complete search for public `GET` handlers that answer with validation errors (AO10.2), and for stored client
  addresses beyond a column search.
- The MySQL/MariaDB and SQLite stores beyond their `save` statements; reverse proxies.

## Status of AO1–AO13 (added by the author of the fixes)

"Fixed" means written and tested by the author, awaiting independent verification. Tests:
`corlith-http` `src/session.rs`, `tests/sessions.rs`, `tests/security.rs`; `corlith-admin`
`tests/forty_eighth_review.rs`.

| Finding | Status |
|---|---|
| AO1 | Confirmed, fixed on Postgres, MySQL, MariaDB, SQLite and in memory: `save` updates a row that exists and never makes one. The answer of a late request is what it would have been, and says nothing about either cookie. The same for a sign-in (a changed id), a second sign-out that began before the first, a page that finds its account's sessions ended, and a change that keeps its browser signed in (it no longer signs in again somebody who signed out meanwhile). Residue in ROADMAP: a request that reaches the server after the id changed |
| AO2 | Confirmed, fixed: the stored session is deleted first; when that fails nothing has changed, the answer is a 500 and trying again works. The same for a sign-in |
| AO3 | Confirmed, fixed for the site's own sign-out, which clears the history in the browser when the sign-out is answered. Beside it, found while testing: the order was also lost whenever the page after the sign-out had another catalogue than the page before (from the administration to the public site), because it was taken from the session by the 409 that has the page loaded in full; that answer now takes nothing. The sign-out sets no message of its own ("the goodbye"), so there is none to lose; the documents no longer mention one. A late removal of the pair itself stays possible (ROADMAP) |
| AO4 | **Awaits the owner's agreement:** "a request with neither `Origin` nor `Sec-Fetch-Site` is not treated as foreign". Not changed (ROADMAP) |
| AO5 | Confirmed; no change in code. Stated in ARCHITECTURE and the guide, and tested, the edge included |
| AO6 | Tests added: the old row is gone after a sign-out on every store, with the session read before and not; a failing delete; the save after a sign-out; `Cache-Control` of a public file answered with cookies |
| AO7 | Nothing to fix (streamed, upload and `fetch` requests stay in ROADMAP under AM5) |
| AO8 | Fixed: `code` is sent only on the refusal for the token |
| AO9 | Not changed (ROADMAP). The part that revived sessions is closed with AO1 |
| AO10 | All ten items corrected in ARCHITECTURE |
| AO11 | All ten items corrected in the guide; item 9 states the exception of AO4 |
| AO12 | Nothing to fix |
| AO13 | Nothing to fix |

Two existing tests put a session into a store with `save`, which no longer creates one. They now
create it; what they assert is unchanged: `logout_ends_the_id` (`corlith-http`) and
`the_kernels_own_jobs_run` (`corlith-kernel` `tests/jobs.rs`).
