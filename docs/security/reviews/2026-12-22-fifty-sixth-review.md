# Fifty-sixth review — forgetting the history of every tab

This is an agent review. It does not replace the required human review.

Scope: commits d895d61 and e46c134 on `foundation` (both confirmed in history after the reset). Nothing was fixed, committed or pushed. The worktree is clean and `node_modules` is deleted.

## Verdict: go with conditions

The main promise holds. After a sign-out in one tab, Back in another tab asked the server in every ordinary sequence I tried, including in headless Chromium. Two conditions:

1. Fix AW1, or write it into the documents as a limit the owner accepts.
2. Fix AW2, or correct the self-hosting guide: an entry is written for every visitor.

The two Playwright tests have still not run against the real server; that remains open as the roadmap says.

## Findings

### AW1 — The tab stops being stale when the answer arrives, not when the page is shown (low to medium; demonstrated)

**Place:** `frontend/src/lib/history-key.ts`, `settle()` called from the `beforeUpdate` listener.

`told` is cleared before the library loads the next page's code and saves it. Until that page is committed, the old private page is still on the screen and no longer protected.

**Scenario (a), the limit the author named.**
- A told tab shows a private page.
- The person clicks a link; the answer (the sign-in page) arrives and `told` becomes false.
- While that page's code loads, the skip link (`href="#main"`, in both layouts) is pressed.
- The library saves the private page again under a new key, then saves the sign-in page under the same key.
- Back now shows the private page without asking the server.

Evidence: a throwaway test with the real library, and headless Chromium with a 600 ms code load. After Back the address was `/admin/b#main`, the private text was on the screen, and the server log showed no request. The control run without the skip link asked the server.

**Scenario (b), wider.**
- The next page's code fails to load (a deploy, a network fault).
- The library reports a network error; `handleNetworkError` replaces the page with `Error`, carrying the old page's props.
- That is a client-side visit: no `beforeUpdate`, and `told` is already false, so the entry is saved under a key that stays.
- No later event forgets it.

Evidence: a throwaway test with the real library and a stand-in for the app's handler. After moving on and pressing Back, the entry decrypted with the private props and nothing was asked. In the real app the `Error` component would render it, so what is visible is mainly the shared props (account, menu); the page's own data sits decryptable in the history.

**Limit of the harm:** only the page that was on the screen of that tab at the sign-out is exposed, never the other history entries. Their key is gone for good.

**Suggested fix:** keep the tab stale until the visit that brought the server's page has committed (its `navigate` or `success` event). If the page on the screen was saved in between, forget once more and have the new page saved again. Add tests for both scenarios. At the least, state both in ARCHITECTURE under "Not covered".

### AW2 — An empty entry is written to session storage for every visitor (low, privacy; demonstrated)

**Place:** `settle()`, called from `watchHistoryKey()`, from `setup`, and before every server page.

For a visitor who never signed in, `corlith.history` = `""` is written to session storage three times in my unit test, and was present in Chromium after one visit to a public page. Local storage stays empty. Before this change such a visitor had nothing in session storage, since public pages are not encrypted.

The self-hosting guide says the browser stores a value "new whenever someone signs in or out" and "a copy of it in each tab's session storage". That does not tell an operator that anonymous visitors get an entry.

**Suggested fix:** write the session mark only when it differs from the local one, so nothing is written where there is no mark. Add a test that a never-signed-in visit writes nothing.

### AW3 — The mark is a lasting value unique to the browser (low, privacy; read, partly demonstrated)

**Place:** `tellOtherTabs()`.

- The mark is 10–11 random base-36 characters in local storage, never removed.
- It is written at the sign-out click, at the sign-out's end, and by every page that orders a clear (sign-in, sign-out landing, session found ended). One sign-out wrote two or three values in Chromium.
- Core never sends it anywhere and it names no person or session, as the guide says. But it is unique per browser and readable by any script on the origin, so it could link visits if such a script existed.
- The guide's "new whenever someone signs in or out" omits the session-found-ended case.
- If `Math.random()` returns 0 the mark is the empty string, which equals "no mark" (demonstrated with a stub; practically never happens).

**Suggested fix:** a small counter serves the same purpose and identifies nobody. Otherwise say in the guide that the value is unique to the browser.

### AW4 — A tab that only has the mark treats the first page after the sign-out as an old one (low; demonstrated)

**Place:** the `start` listener does not call `check()`.

Without a message (no `BroadcastChannel`, or a tab that slept), the tab notices the mark at `beforeUpdate`, when its own visit is already under way and so counted as late. That page is forgotten too, and one Back asks the server needlessly. It is harmless and errs on the safe side.

Likewise the tab that signed out is left stale on the sign-in page (in Chromium: no key, session mark differing from local). Also harmless.

**Suggested fix:** call `check()` at `start`, before the visit is added to `underway`.

### AW5 — The documents do not say exactly what the code does (low; read)

- **ARCHITECTURE** omits both AW1 scenarios. "Until a whole page the server was asked for afterwards takes that page's place" should read "until its answer arrives".
- **ARCHITECTURE** says a tab compares marks "when it is loaded, shown again, or goes through its history"; it also does so before every server page.
- **ARCHITECTURE** covers "where the browser refuses storage" only for a tab that did not hear. A tab that did hear, with local storage refused, forgets that it was told when it moves to another document (read, not demonstrated).
- **Self-hosting guide:** see AW2 and AW3.
- **Site-builders guide:** "in that tab or in any other tab of the same browser" has no exception. Private windows and other profiles are separate, and the storage-refused case is missing.
- **ROADMAP and the review notes** are honest about what was written and not run.

### AW6 — What the tests prove (informational; demonstrated)

- **Unit tests:** `history-key.test.ts` fakes the library's events, the key and the channel. `history-key.library.test.tsx` uses the real library with a fake channel. No unit test uses a real `BroadcastChannel`.
- **Guard removal:** I removed 27 guards one at a time across `history-key.ts`, `session.ts` and `app.tsx`. Every removal failed at least one test.
- **Existing tests:** none is weaker. `session.test.ts` is unchanged; `app.test.tsx` only gained a test.
- **Playwright tests:** not run. Read against the helpers, they look correct and would fail without the feature, at `expect.poll(holdsKey).toBe(false)`. They cover only the message path, not the mark, the back/forward cache, or AW1.

## Checked and found sound

- **Real browser.** A small build of the real `history-key.ts`, `session.ts` and client library, against my own mock server, in headless Chromium:
  - Message path: the other tab lost its key, kept its page and typed text, asked nothing; Back then asked the server and landed on sign-in.
  - Mark path, with `BroadcastChannel` removed: Back asked the server.
  - Back/forward cache: `pageshow` with `persisted: true` was seen, and the server was asked.
  - A told tab that pressed the skip link and then Back: the server was asked.
  - A sign-out from another document in the same tab, then Back twice: the server was asked.
  - No page errors in any run.
- **Listener order** (read). The `popstate` and `pageshow` checks must run before the library's, because the library reads the key synchronously. `boot()` ensures this and `app.test.tsx` asserts the order.
- **Asynchronous encryption** (read). A page encrypted under a key that is forgotten meanwhile cannot be decrypted. A key written after the forgetting is forgotten again at the next check, which precedes any Back.
- **Scroll saves** reuse the old ciphertext (read).
- **State machine** (read).
  - `finish` fires for every `start`, including cancelled, interrupted and failed visits. The only exception is a throwing request interceptor, and the app has none.
  - Polls (only on the preview page, partial) do not leak ids. Prefetch is not used; the cache is dropped anyway.
  - A hung request keeps the tab stale only until it ends.
  - The tab cannot stay stale for ever: the first whole server page ends it, and each old entry costs one request, once.
- **No ping-pong** (read). A told tab posts nothing. Only a server order posts, and that order is taken once per session.
- **Nothing typed is lost by being told.** Back in a told tab leaves the form as any Back does. An error appears only if the server cannot be reached.
- **Abuse** (read). The channel and local storage are same-origin and partitioned, so another origin or an embedded page cannot reach them. A same-origin script could make every tab forget (a nuisance) or restore the old mark so a sleeping tab misses it. That is far less than such a script can do already.
- **Degraded environments** (read; unit tests cover the storage and channel cases).
  - Refused storage and a missing channel fall back as documented.
  - On plain http nothing is encrypted; marks and messages are still written, harmlessly.
  - Nothing runs during server-side rendering.

## Not checked

- The two Playwright tests against the real server (no Rust build was made).
- Other browser engines.
- Frozen, discarded, duplicated and session-restored tabs in a real browser.
- The back/forward cache with the real server's `no-store` header (my mock had to drop it).
- Hydration of a server-rendered page in a browser.
- Whether any handler sends once, merged or deferred props, which the library would carry from the old page into a new one.
- The full frontend suite, lint and type check. I ran only the history-key, session, app, component and layout tests.

One departure from the brief: the throwaway tests and the probe entry had to sit inside the frontend directory to resolve its packages. They were copies of the scratch files and were removed afterwards.

## Status of the findings (added by the author of the fixes)

"Fixed" means written and tested by the author, awaiting independent verification. All findings
were confirmed first: AW1 (both scenarios), AW2 and the lasting value of AW3 also in headless
Chromium, with the client build of the code reviewed.

| Finding | Status | What was done | Tests |
| --- | --- | --- | --- |
| AW1 | Fixed | A told tab stays stale until the page of a whole visit begun afterwards is on the screen and in the history (the library's `success` or `error` event for that visit, while it is still running). The key is then forgotten once more, and the new page saved again under a new one. The same holds for the tab the server orders to clear its history. The client-side `Error` page takes only the props of its frame (`site`, `auth`, `menu`, `language`, `theme`) from the page it replaces | `history-key.test.ts`, `history-key.library.test.tsx` (the real library, both scenarios), `app.test.tsx`; `e2e/auth.spec.ts` only since the fifty-eighth review (AY2): its two tests for this did not reach it against the real server before |
| AW2 | Fixed | No mark is the absence of an entry, never an empty one: a visitor of a browser where nobody signed in gets nothing in either storage | `history-key.test.ts`, `e2e/auth.spec.ts` |
| AW3 | Fixed | The mark is a count raised by a random step of 1 to 100 from the highest one known, so it is never empty and never the one before. A plain count is as private, but two tabs raising it at once, or a count begun again after the storage was cleared, could give a sleeping tab its own number again; a value that never repeats would tell the browser apart. The rest of that chance is stated in ARCHITECTURE | `history-key.test.ts` |
| AW4 | Fixed | The mark is compared at `start`, before the visit counts as running. The tab that signed out still stays stale on the page it lands on: its sign-out forgets once more when it ends | `history-key.test.ts` |
| AW5 | Fixed | ARCHITECTURE and both guides corrected, with the exceptions | read |
| AW6 | Fixed | Two tests over a real `BroadcastChannel` (Node's); browser tests for the mark alone, AW1 and AW2 | `history-key.test.ts`, `e2e/auth.spec.ts` |

The tests of `e2e/auth.spec.ts` for this feature first ran in headless Chromium against a mock
server with the real client build. Since the fifty-eighth review they have run against the real
server, where the two for AW1 had to be changed to reach it (AY2).
