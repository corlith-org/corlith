# Review 46 — cookieless public pages and the `visitor_account_links` setting

Scope: `git diff d63bbda..11ab1be` (commits `7d0fa57`, `1cf703c`, `98dc795`), branch `foundation`.
Method: reading only (source, tests, docs, and the `tower-sessions` 0.15 / `tower-sessions-sqlx-store` 0.16
sources in the cargo registry). Nothing was built or run.

**This is an agent review. Human review of security-critical kernel changes remains outstanding.**

## Summary

The central invariant holds: an unsafe request cannot pass the check without a token bound to the session its
own cookie names. `csrf::verify` (`crates/corlith-http/src/csrf.rs:149-166`) passes only when the session loaded
from the request's cookie holds a token and the header equals it; no session, no token, an empty header, a planted
`XSRF-TOKEN` cookie, or a forged/dead session id all give `false`. No route was exempted; the web API's
cookie-authenticated writes use the same function. I found no High or Medium issue and no weakened assertion in
the six changed tests. I found no page that now breaks with a 403 on first submit in ordinary use.

What I did find is five Low items (two pre-existing ones that this change re-decided or documents, one new cookie
leftover, one proof gap under rule 11, one new race) and five Info items, mostly about the accuracy of the cookie
documentation.

## Findings

### AM1 — Low — a cross-site form post signs the visitor out (pre-existing, re-decided here)
- Where: `crates/corlith-http/src/csrf.rs:131-135` (`ensure(&session)` on refusal).
- Scenario: any other site auto-submits `<form method="post" action="https://site/anything">` as a top-level
  navigation. `corlith_session` is `SameSite=Lax`, so it is not sent; the server sees no session, refuses (403),
  and `ensure` starts a new one. The session layer then sets a new `corlith_session` on that response, which a
  browser accepts on a top-level navigation, replacing the signed-in cookie. The victim is signed out (unsaved
  editor work is at risk). The attacker cannot read or use the token handed out, and cannot choose the id.
- Before the change the same happened (`finish` -> `ensure`); it is not a regression, but the line was rewritten
  with the stated intent "the refusal carries a token", so the decision is this change's.
- Fix at the invariant: a refusal starts a session only for a request that is not visibly cross-site: when
  `Origin` is present and is not the site's (or `Sec-Fetch-Site: cross-site`), refuse without `ensure`. A
  same-origin retry still gets its token.
- Status: server behaviour confirmed by reading; browser acceptance of the cookie is plausible (standard
  behaviour, not exercised).

### AM2 — Low — `XSRF-TOKEN` outlives its session and is never cleared (new)
- Where: `crates/corlith-http/src/csrf.rs:185` (`Ok(None) if sent.session && sent.token.is_some()`),
  asserted as intended in `crates/corlith-http/tests/security.rs` (`a_dead_session_cookie_takes_its_token_with_it`).
- Scenario: `corlith_session` has `Max-Age` two hours; `XSRF-TOKEN` has none (kept until the browser closes, which
  with tab restore can be weeks). After two idle hours the browser drops the session cookie and keeps the token.
  From then on every request carries a stale random value, `sent.session` is false, and nothing removes it. The
  same leftover arises when the session layer removes the session cookie after the CSRF layer has run (an error
  page rendered by the Inertia layer ends the session of a blocked account), and on web API routes, which have the
  session layer but no CSRF mirror (`crates/corlith-kernel/src/api/mod.rs:289`).
- Effect: no security effect (the value matches nothing). It contradicts ARCHITECTURE "only together with a
  stored session", and it is a long-lived per-browser value sent on every request for someone the documents
  describe as holding no cookie.
- Fix at the invariant: the token cookie never outlives the session. Either give it the session's `Max-Age` and
  renew it with the session cookie, or remove it whenever a token cookie arrives and no session is kept
  (drop the `sent.session` condition). Otherwise correct the documents.
- Status: confirmed by reading.

### AM3 — Low — sign-out keeps the session id; one code path relies on the opposite (pre-existing)
- Where: `crates/corlith-http/src/session.rs:284-287`; `crates/corlith-kernel/src/two_step.rs:153-159`.
- Confirmed in the library: `Session::flush` clears the data, deletes the row and sets the id to `None` but keeps
  `record.id`; the next write is saved by `create`, which keeps that id when it is free. So the emptied session
  lives under the id it had while signed in. ROADMAP says so; ARCHITECTURE and the guide say "emptied".
- Risk of the emptied session itself: low. Someone who captured the id while it was signed in shares an anonymous
  session with the next user of that browser for up to two hours of use: they can read flashed non-secret input
  (a typed username or email; passwords are scrubbed), and plant the address to return to after sign-in (local
  paths only). A plain sign-in cycles the id, so no signed-in session ever has it.
- The exception: `after_password` calls `session::logout` when someone is signed in and comments "(Logging out
  starts a new session; otherwise the id is replaced.)". That is false. A pending two-step sign-in (password
  already verified) is then stored under the old, possibly known id. An attacker who left their own session in a
  browser, or planted it, holds the victim's password-verified pending state until the victim completes the
  second step (which does cycle the id). They still need the code, so this removes one factor for a short window.
- Also: a request in flight that loaded the session before the sign-out can save it again under the same id,
  undoing the sign-out in the browser (generic to the library; same id makes it invisible).
- Fix at the invariant: `session::logout` ends with a new id (cycle after the write), so every change of who a
  session belongs to changes its id; then correct the comment in `two_step.rs`.
- Status: confirmed by reading (Postgres store and session source read; MySQL/SQLite/memory stores assumed alike).

### AM4 — Low — the plugin "no form, no cookie" branch is not proven by a test (rule 11)
- Where: `crates/corlith-admin/src/plugins.rs:1301-1305`; `crates/corlith-admin/tests/anonymous_cookies.rs:532-540`.
- The test visits `/plugins/hello` (not the document route), `/plugins/hello/raw` (the guest answers not found)
  and `/plugins/none/`. None of them is a UI document without a posting form. Replacing the `else` branch with
  plain `inertia` would pass every test; only the unit test of `posts()` covers the decision.
- The decision itself is sound by reading: the `match` is exhaustive without a wildcard, `Form` is the only element
  that submits, the method defaults to `POST` on the server and the client posts for anything but `"GET"`,
  documents are parsed with `deny_unknown_fields`, and a page that is the answer to a `POST` already has a session.
- Fix: an integration test with a document that holds only text, a link and a `GET` form, asserting no cookie
  and no stored session, then revert the guard to see it fail.
- Status: confirmed by reading.

### AM5 — Low — a removal can race the start of a session, and the client does not retry (new)
- Where: `crates/corlith-http/src/csrf.rs:185` with the session layer's removal; `frontend/src/app.tsx:62-66`.
- Scenario: the browser holds a dead session cookie (memory sessions after a restart, a purged table, a session
  ended elsewhere) and sends two requests at once, a form page and a public page or file. The form page's answer
  sets a new pair; the other answer removes both. If the removal is applied last, the form is shown with no
  cookies and its first submit is refused. Before the change both answers set a consistent pair.
- The refusal hands out a token, but the frontend shows the `Error` page (403) and the typed input is lost; the
  visitor must go back and submit again. Nothing retries automatically.
- Fix: do not remove on answers that are not pages (files, JSON), or retry once in the client on error code
  `csrf` after the refusal has set the cookie; at least keep the form and show a "send again" message.
- Status: plausible (not exercised).

### AM6 — Info — cookie documentation: points to correct before a privacy statement relies on it
- `docs/ARCHITECTURE.md` "Cookies": "only together with a stored session" is not true for `XSRF-TOKEN` (AM2).
  "gets them from exactly these answers ... a redirect to the sign-in page" sets only `corlith_session`
  (`crates/corlith-http/src/inertia/middleware.rs:304-312` runs after the CSRF layer); the guide says this
  correctly. "a refused input" cannot be a visitor's first cookie (the post needed a session already).
- `docs/guide/self-hosting.md` "Cookies": does not say that any request that changes something and carries no
  valid token (also from a script, a crawler, or another site's form) is answered with both cookies. "A form is
  refused" reads as a validation refusal.
- Both: the session cookie is renewed by pages only (each page render touches the session); files, JSON and
  redirects do not renew it, so "two hours after the last page viewed" is right and "inactivity" would not be.
- "A session cookie that names no live session is removed ... with the token cookie beside it": not on web API
  routes, and a form page replaces rather than removes.
- The server-side record (what a session row holds, deleted two hours after last use by the cleanup schedule) and
  the audit log's address and session digest are not mentioned; a privacy statement needs them.
- Status: confirmed by reading.

### AM7 — Info — `without_forms` is a promise the server cannot check
- Call sites checked: `site.rs:76` (`Site/Home`, `Site/Entity`, and `Site/Card` through `cards.rs:720`),
  `terms.rs:397`, `listings.rs:579`, `search.rs:179`, `plugins.rs:1304`.
- For a visitor who is not signed in, none of these pages can post today: the search form and the listing filter
  are `GET` visits; the language switcher is links; "Log out", "End preview" (theme preview is kept in an
  account's session) and review moves need an account; `Error`, `Site/Preview` and account pages use the default.
  Formatted text cannot post either way: a native HTML form carries no `X-XSRF-TOKEN` header. Themes were not
  checked for scripts.
- Pages that now break with a 403 on first submit: none found. Residual cases: AM5, and a form page left open
  past two hours (as before).
- A form added later to a `Site/*` page will be refused once, with the input lost, and only an end-to-end test
  would notice. Suggest a frontend test that fails when a `Site/*` page or `SiteShell` posts for `auth.user ===
  null`, beside the note in PAGES.md.
- Status: confirmed by reading.

### AM8 — Info — the session table can still be filled without an account
- One row (two hours) per tokenless unsafe request and per `GET` of a form page without cookies. Strictly less
  than before, when every request did. No rate limit on these was looked for.

### AM9 — Info — the link setting is cosmetic, as claimed
- `site.account_links: false` is a shared prop built per response (`crates/corlith-kernel/src/shared.rs:125-131`),
  never stored with a cached page; the test covers a cache hit after the change and the rendered markup. `/login`
  answers either way. The prop tells everyone, signed in or not, that the link is hidden: nothing sensitive.
  `SiteShell` is the only place that draws the link. Whether a language overlay can change the boolean per
  language was not checked.

### AM10 — Info — wording
- No other system's name or terms in added text (the only hit is a Rust variable name over the existing
  `UiNode` type). No AI attribution in the diff or the five commit messages; the commits carry a sign-off.

## The other questions asked

- Login CSRF: a cross-site post reaches `/login` without the session cookie and without the header: refused.
  A visitor can no longer arrive at the post without a session and pass.
- Token planted without a session: refused (`(None, _) => false`); with a live session it must equal that
  session's token.
- The 403's token: only the visitor's own browser receives it; see AM1 for the side effect.
- Fixation and rotation: a dead or malformed id is never adopted (the library resets it; tested). Sign-in cycles
  the id and rotates the token. See AM3 for sign-out.
- Token after rendering: `extract.rs:143-147` issues it after the page is made; if making the page ended the
  session, the new session gets the token. Tested (`the_form_works_when_its_own_page_ends_the_session`), and the
  test would fail if the order were reversed.
- Concurrent first requests: each answer carries a consistent pair; an interleaved mix is repaired by the next
  page or refusal. See AM5 for the dead-cookie case.
- Paths around the middleware: the version conflict (409) and body errors (413/400) return before the check and
  set nothing; error pages are rendered outside `Inertia::render` and start nothing; a store error fails closed.
- State that needed a session: the address to return to, flash messages, errors, two-step pending state and
  audit origins all still have one when they are written (tested for the first; read for the rest).
- Caching: pages stay `private`/`no-store` with `Vary: Cookie`. Public files, feeds, sitemaps and `robots.txt`
  now keep `public` for a first visit; feeds and sitemaps are built as an anonymous visitor sees them whoever
  asks, and files are `public` only when the file is. Any answer with `Set-Cookie` that is not already `private`
  or `no-store` becomes `no-store` (`security.rs:45-61`, outermost). No cacheable answer with a cookie found.
- Changed tests: none weakened. `inertia.rs` follows the redirect as a browser does; `security.rs`, `media.rs`
  and `eighth_review.rs` keep the "cookie means never shared" assertions with a dead cookie as the trigger and
  add the new behaviour; `kernel.rs` keeps the database-session assertion through a refusal; `sessions.rs` adds.
- New tests against each guard (by reading): `kept` in the middleware, the removal, the token on refusal, the
  order in `Inertia::render`, and `without_forms` for every `CachedPage` kind are each pinned. The plugin branch
  is not (AM4). I could not run the revert checks.

## Counts

High 0, Medium 0, Low 5 (AM1-AM5), Info 5 (AM6-AM10).

## When each cookie is set (for a privacy statement)

`corlith_session` — `HttpOnly`, `SameSite=Lax`, `Path=/`, `Secure` on https, `Max-Age` 2 hours. Holds the id of a
session row in the site's database. Set when:
1. a page that may hold a form opens: sign-in and its second step, sign-up, address confirmation, both
   password-reset pages, a plugin page whose document has a posting form, any module page not declared formless;
2. a page that needs an account sends the visitor to sign-in (this cookie alone, to remember the address);
3. a request that changes something arrives without a valid token and is refused (403);
4. a handler keeps something for the next page (a message, form errors);
5. again on every page shown while the session exists, signed in or not, including after sign-out (same id,
   emptied), which restarts the two hours. Files, feeds and other non-page answers do not renew it.
Removed when a request brings one that names no live session (except on a form page, which replaces it).

`XSRF-TOKEN` — readable by scripts, `SameSite=Lax`, `Path=/`, `Secure` on https, no expiry (until the browser
closes). Holds the session's random CSRF token. Set when:
1. cases 1, 3 and 4 above, with the session cookie;
2. the first page after case 2 (the sign-in page);
3. at sign-in and sign-out (a new value);
4. on any answer inside the page stack when a session exists and the browser's copy is missing or different.
Removed only when it arrives beside a session cookie that names no live session. It is not removed when the
session cookie has already expired in the browser (AM2), so it can stay after the session is gone.

Never set by: the home page, items, terms, listings, search, cards, a plugin page without a posting form, error
pages (other than the 403 above), plain redirects, `robots.txt`, sitemaps, feeds, files, static assets, theme
files, catalogues, the health check — for a visitor who has no session. No other cookie is set by the server
code, and the frontend writes none and uses no local storage (searched, not exhaustive beyond `frontend/src`).

## Verdict

**Go with conditions.** The CSRF protection is not weaker, and nothing here is a regression in security.
Before this goes to `main`:
1. AM2: make the token cookie end with its session, or correct ARCHITECTURE and the guide to say it can outlive
   the session until the browser closes.
2. AM6: correct the cookie text in `docs/ARCHITECTURE.md` and `docs/guide/self-hosting.md` (the refusal case for
   any tokenless request, the redirect setting one cookie, "only together with a stored session").
3. AM4: add the integration test for a plugin document without a posting form and run its revert check.

Recommended, not blocking: AM1 (no session on a visibly cross-site refusal), AM3 (new id at sign-out and the
wrong comment in `two_step.rs`; already an open ROADMAP item), AM5 (client retry or kept form).

## Not examined

- No build or test was run; the claimed revert checks of rule 11 are unverified.
- Browser behaviour (cookie acceptance on a cross-site post, ordering of concurrent answers, history and cache
  restores) was reasoned about, not exercised; the end-to-end test was read only.
- The server renderer, the media handler beyond its cache policy, web API handlers' cache policies, the MySQL,
  SQLite and memory stores' `create`, rate limits, language overlays on the new boolean, themes' own files, the
  plugin `page.props` hook, and anything a reverse proxy adds.
- Whether other session-dependent module state exists beyond what the kernel and admin crates showed in search.

## Status of AM1 to AM10 after the fix pass

Written, awaiting independent verification. Every finding was confirmed against the code first,
and each new test was run against the unfixed code and failed there, except where the table says
it covers code that was already right. Mutations: each guard was reverted alone, in a build of
its own, and its test run (SQLite).

| Finding | Result | Tests | Reverted guards the tests catch |
|---|---|---|---|
| AM1 | Fixed. A refusal starts no session when the request comes from another site: an `Origin` that is not the site's (`null` included), or `Sec-Fetch-Site: cross-site` or `same-site`. **A missing `Origin` is not foreign:** browsers send it with every post across sites, so what has neither header is an old browser on the site's own page, whose retry must work, or a program, which has no session to lose. It decides only whether a session starts; what is refused is unchanged | `security.rs` `a_foreign_refusal_starts_no_session` (both directions) | the rule itself; its `Origin` half; its `Sec-Fetch-Site` half; handing out nothing at all; counting a missing `Origin` as foreign |
| AM2 | Fixed at one place around the session layer, used by the pages and the web API (`csrf::with_sessions`): an answer that sets the session cookie sets the token cookie with the same `Max-Age`; one that keeps no session removes a token cookie that was sent | `security.rs` `the_token_cookie_lives_exactly_as_long_as_the_session_cookie`, `a_token_cookie_without_a_session_is_removed_by_any_answer`; `anonymous_cookies.rs` `a_token_never_outlives_a_session_ended_by_an_error_or_the_web_api` | the lifetime; the token of a session written late; the removal; repeating a lost token; the web API's use of it |
| AM3 | Fixed. `session::logout` gives the emptied session a new id, so the goodbye and a pending second step are never under the id used while signed in; the comment in `two_step.rs` is corrected. Whether signing out ends without cookies is the owner's decision (ROADMAP). Not fixed: a request that read the session before the sign-out can still save it again under the old id (ROADMAP) | `session.rs` `logout_ends_the_id`; `security.rs` `signing_out_ends_the_session_id`; `two_step.rs` `signing_in_as_someone_else_ends_the_current_session_first` | the new id at sign-out; the new id of a pending sign-in |
| AM4 | Test added; the code was already right | `anonymous_cookies.rs` `a_plugins_page_without_a_posting_form_sets_no_cookie` | treating every plugin page as one with forms, and none as one |
| AM5 | Fixed in the client: a request refused with the code `csrf` (now a prop of the `Error` page) is sent once more, as it was, before anything on screen changes. Cookies are still removed by answers that are not pages, because AM2 needs it (the web API's are not pages); the race then costs one repeated request. The admin's streamed and upload requests are not repeated (ROADMAP) | `security.rs` `a_form_whose_cookies_a_late_removal_took_works_the_second_time`; `frontend/src/csrf.test.ts` | the repeat; its limit of one; its limit to the code; its limit to the `Error` page; the code in the answer |
| AM6 | ARCHITECTURE "Cookies" and the self-hosting guide rewritten: when each cookie is set, changed, renewed and removed, how long it lasts, what the server stores | text only | |
| AM7 | Test added; the code was already right. Every `Site/*` page and `Error`, in the site's frame with every kind of piece, is used by a visitor who is not signed in, and the code those pages load is searched for ways to post | `frontend/src/pages/Site/posting.test.tsx` | a button that posts, a native form that posts, a link in the frame that posts |
| AM8 | Not fixed; ROADMAP open item | | |
| AM9 | No defect reported. The question left open (a language overlay changing the setting) is in the ROADMAP | | |
| AM10 | Nothing to fix | | |

Two assertions of existing tests said the opposite of AM2 and were changed to the new rule, not
dropped: `first_visit_issues_session_and_readable_xsrf_cookie` (the token cookie was not sent again
while the browser had it; now it is renewed, unchanged, with the session cookie) and
`a_dead_session_cookie_takes_its_token_with_it` (a token cookie alone was left; now it is removed).

Runs after the last change of code: `cargo fmt --check` and `cargo clippy --all-targets
--all-features -- -D warnings` clean for corlith-http, corlith-kernel and corlith-admin; the
complete corlith-http suite on SQLite, PostgreSQL, MySQL and MariaDB (110 passed on each, 3
documentation examples ignored); the complete corlith-admin suite on SQLite and PostgreSQL (537
passed on each); corlith-kernel's unit tests and its `api`, `api_languages`, `api_stages`,
`kernel`, `ssr`, `fifteenth_review`, `sixteenth_review` and `step_up` tests on SQLite and
PostgreSQL (276 passed on each); the frontend's lint, type check and 902 unit tests (branch
coverage 92.04%). Not run: Playwright, corlith-admin on MySQL and MariaDB, the kernel's other
test files. What browsers do with cookies on a post from another site, or with answers that arrive
out of order, was not exercised in a browser.
