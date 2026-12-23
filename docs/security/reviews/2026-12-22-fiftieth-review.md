# Fiftieth review — `11bb110`, `236c051...8d1a4f9`, `5981e3f`, `5631cbf`, `0dd53ae`, `386182f` (tree at `783c9b2`)

**This is an agent review. It does not replace the required human review of these security-critical changes.**

## Verdict: go with conditions

No High finding, one Medium (AQ1). Nothing found weakens a sanitiser guarantee, loses data, or reopens an earlier attack. Conditions before this tree goes to public `main`:

1. **AQ1 and AQ2** fixed or accepted by Aaron: the tag limit both still lets one render cost seconds and refuses ordinary long attribute values.
2. **A recorded Linux run** (AP3/AP16, still open): the `cfg(unix)` file store code and tests have been compiled nowhere.
3. **AP6's lock-order fix proven on a row-locking database**: its test returns early on SQLite.

Decisions for Aaron: whether test output in CI is fenced (AQ10), and whether other tabs must lose their history key at sign-out (AQ8; decided 2026-12-22: they must, see the status table).

## How this was done

- **Scope 1 (text crate):** I read it and ran throwaway probes in the test profile and in an optimised build, Windows only.
- **Scope 2 (file store, locking, prune, audit):** a second reviewer agent ran the `corlith-media` and `corlith-entity` tests and its own probes on Windows with SQLite. I read `local.rs` and the `service.rs` diff myself and agree with its reading.
- **Scope 3 (sessions, sign-out, documents, CI):** a third reviewer agent, by reading only. I re-read the code behind AQ6, AQ10 (the scan), and AQ11 and they are as reported; AQ7 I followed only as far as the flag mechanics.
- Nothing ran on Linux, Postgres, MySQL or MariaDB. No guard was reverted to see its test fail (rule 11).
- All throwaway files are removed, `git status` is clean at `783c9b2`, and both target directories are deleted. Nothing was committed, pushed or merged.

"Demonstrated" below means something was run; "read" means the path was followed in the source.

## Findings

### Scope 1: `11bb110`, `crates/corlith-text`

**AQ1 (Medium; demonstrated). Many distinct attributes on many tags still cost seconds per render within the default limits.**
- Where: `src/dom.rs:36` (`MAX_TAG_WORDS = 16_384`), `:903`; cause in html5ever 0.40.1 `tokenizer/mod.rs:548-553` (each attribute compared with all before it).
- Scenario: the limit caps one tag, not the number of tags. Eight tags of 16,000 distinct short names fill 506 KB. One parse takes 0.55 s optimised (3.3 s in the test profile); ordinary text of that size parses in about 6 ms.
- Through whole formats, with `http://x.test ` in front so every stage parses: `rich` 1.6 s and `basic` 1.1 s optimised; 9.5 s and 6.8 s in the test profile. `markdown` is unaffected (9 ms).
- At `Limits::CEILING`, one eighth of the input limit took 3.2 s optimised, so a full 8 MB input is about 25 s.
- The commit cut the worst case by roughly eight times; it did not make it linear. `tests/limits.rs` has no such case: its "many attributes" input repeats one name.
- Fix: a much lower cap (a few hundred attributes), or count attributes across the whole input against a budget, and add this input to `hostile()`.

**AQ2 (Low; demonstrated). Ordinary long attribute values are refused, because the counter counts words inside quoted values.**
- Where: `src/dom.rs:667-679`.
- Refused with `TagTooLong` in `rich` and `basic`:
  - an `alt` or `title` of 17,000 words (85 KB);
  - an `<svg><path d="…">` of 17,000 numbers;
  - a `srcset` of 9,000 candidates;
  - a comment of 17,000 words (documented).
- The message says "tag or comment … words", which will not tell an author that one `alt` text is the cause. Inline SVG is dropped by policy anyway, but here the whole text is refused instead.
- Also refused, hostile or rare: a run of doctypes, CDATA of more than 16,384 words in SVG or MathML, a conditional comment of 18,000 words. A real office paste header is roughly 2,500–4,000 words and passes.
- Fix: do not count inside a quoted value (track the open quote), which also lets the cap in AQ1 be lowered.

**AQ3 (Low; demonstrated). The counter can be evaded by a factor of two.**
- Where: `src/dom.rs:663-666`; the comment "which cannot be many different names" is wrong.
- Scenario: a name made of quotes alone, placed right after a quoted value, is not counted, and there are 2^k such names of length k. `<p a=""'"'"" b=""…>` with 16,000 pairs was accepted with 32,000 attributes on one tag: 1.7 s for one tag in the test profile.
- The bound holds at about twice the stated number, so this is not unbounded. Fix with AQ2 (a real quote state), or count every quote-to-quote transition.

**AQ4 (Low; demonstrated). The attribute budget counts bytes, not attributes.**
- Where: `src/dom.rs:758-765`.
- Scenario: an unclosed `<b>` with 16,000 short empty attributes, then `<p>x` repeated. Each attribute counts about 3 bytes but holds a 40-byte struct.
- Default limits: a 63 KB input was accepted holding 656,000 attributes, about 25 MB. Ceiling limits: a 66 KB input held 11.2 million, about 427 MB, before the output check refuses it.
- Fix: charge `size_of::<Attribute>()` per attribute as well.

**AQ5 (Info). The timing tests are not flaky, but they are weak on a busy machine.**
- `growth.rs` passes as soon as one of four ratios is under 48, against the slowest of five small runs. One stalled small run therefore hides a quadratic step. It is a detector on a quiet machine only.
- 25 repeated runs while another agent was building: 0 failures.
- `hostile_input_ends_quickly_in_every_format`: slowest case 3.1 s against the 20 s bound, 158 s in total. AQ1's input would take 9.5 s there.

### Scope 2: `236c051...8d1a4f9`

| Id | Judgement | Basis |
|---|---|---|
| AP1 | Closed | `.tmp` must be a real directory of the root in `put`, `discard` and the sweep; junction tests pass on Windows |
| AP2 | Closed as narrowed | Still by path; the residue in the module comment and ROADMAP is accurate. A hard link to an outside file is read, as admitted (demonstrated) |
| AP3 | Partly | Junction tests are sound. No Linux run; by reading, no type error, missing import or dead code in the `cfg(unix)` parts |
| AP6 | Partly | The reported edge is gone. The deletion is retried at most three times, hooks once (demonstrated on SQLite with injected errors). Unproven on any row-locking database; another edge remains (AQ12) |
| AP7 | Closed | Current and latest both compared (demonstrated in `stages.rs`; the kernel half read) |
| AP8 | Closed | The comparison stands alone and has a test (read; kernel tests not run) |
| AP9 | Closed | Named per element by position with `.get`, so nothing can index out of range (read) |
| AP17 | Partly | Bidi, C0/C1 and tag characters are escaped and the output round-trips as JSON (demonstrated). "Every character that is not seen" is false (AQ13) |

**AQ12 (Low; read). A deletion still deadlocks with saves through the rows it rewrites.**
- Where: `crates/corlith-entity/src/service.rs:932-945`.
- Scenario (not SQLite): the deletion locks its set in id order, then `tx.update` locks each rewritten referrer outside that order. D references O with a lower id; a save that share-locks D and waits for O meets the deletion of O waiting for D.
- Effect: both sides retry, or it is a conflict after three losses. No data is lost. `ARCHITECTURE.md` reads as if the order were complete.
- Fix: lock the deleted and the rewritten ids in the one ordered statement, and add an interleaved test on Postgres.

**AQ13 (Low/Info; demonstrated). `carry-unknown` still shows some invisible characters as they are.**
- Where: `crates/corlith-cli/src/audit.rs:86-102`; predicate in `crates/corlith-i18n/src/catalogue.rs:209`.
- Not escaped: U+17B4–17B5, U+180B–180D, U+180F, U+2065, U+FFF0–FFF8, parts of U+E0000–E0FFF, U+2800, U+FFFC, and every space but U+0020.
- Fix: escape the whole default-ignorable set and all spaces but U+0020, or use an allow-list, and correct the comment.

**AQ14 (Info).**
- A missing `<root>/.tmp` makes `put` and the sweep answer "not found" (demonstrated; predates the change).
- `get` now costs two opens and a path resolution per read (read).
- An unheld deletion applies a plan made before its transaction (read; predates the change). The retry adds no new case.
- On Windows the sweep may judge a long upload's file old (plausible; predates the change).

### Scope 3: `5981e3f`, `5631cbf`, `0dd53ae`, `386182f`

`5981e3f` is sound. `save` is a bare `UPDATE … WHERE id`, so an ended session is never written again, on every store and across instances. The store fails closed, and there are no tombstones to grow.

**AQ6 (Low; read). A sign-out that loses a race to a sign-in from the same browser is dropped silently.**
- Where: `crates/corlith-http/src/session.rs:400-403` (`change_id` ignores `end`'s `false`), `:427-431`.
- Scenario: tab A's sign-in ends session X and stores Y; tab B's sign-out had loaded X, finds nothing and answers with no cookie. The user pressed "Sign out" and the browser is signed in.
- Fix: document it, or leave a short mark that the id-changing request checks.

**AQ7 (Low; read by the third reviewer). A forced sign-out on a page that stores nothing leaves the dead cookies for one more request.**
- Where: `session.rs:408`, `csrf.rs:149-155`.
- No security effect: the row is deleted. It contradicts "the browser holds a new session with nobody in it" in both documents.

**AQ8 (Low; read). "Clears the browser's history at every sign-out" overstates.**
- Other tabs keep their key (`sessionStorage` is per tab): Back in another tab still decrypts recovery codes or a new token with no request.
- An interrupted sign-out visit never runs the clear.
- Session expiry clears nothing.
- Only two pages opt in to encrypted history; every other admin page's props stay in plain history state.
- Fix: clear on a per-session value that every page carries, clear at the click as well, and turn encryption on for the whole administration.

**AQ9 (Info; read). `0dd53ae` matches the code for names, attributes, lifetime and stored keys.** Mismatches:
- "when the store fails nothing has changed" holds for the first delete only;
- a late request "neither sets nor removes a cookie" is not true of a late sign-in (AQ6);
- the claims behind AQ7 and AQ8.

**AQ10 (Low; read). AP10 is closed for the annotation, not for the log.**
- A failing test that prints `::error::…`, `::add-mask::` or `::stop-commands::` is still passed through to the runner (`xtask/src/failures.rs:275`, `.github/workflows/ci.yml:95`).
- Two kept shapes carry free text: `(signal: …)` and `test <anything> ... FAILED` (`failures.rs:181-197`).
- `failed()` scans every failed test for every panic line (`:152-156`), which is superlinear on a huge log. Self-inflicted by a pull request's own run; no secret is in reach.
- Fix: fence passed output with `::stop-commands::<random token>`, check the two shapes, and keep failed names in a set.

**AQ11 (Low; read). AP11 is closed for every registry image but one name.**
- `xtask/src/main.rs:205-216` builds the pinned base and tags it `debian:trixie-slim`; three tests name that tag.
- Under plain `cargo test` Docker pulls it unpinned. On a developer's machine the public tag is rebound to a frozen local build.
- Fix: a project-owned tag.
- That any digest matches its tag could not be checked offline.

AP12 is closed (`set -o pipefail` is present). Info: the digest test demands one digest per name across files, while the update bot works per directory, so updates will need merging by hand.

## Checked and found sound

- **Output equals the library's (demonstrated).** 4,000 generated fragments were parsed and written both ways, byte for byte equal. They covered foreign-namespace attributes, void and raw-text elements, comments, and long runs of `&` and no-break spaces. A 128 KB run of `&` took 7 ms against the library's 316 ms; 2 MB took 102 ms.
- **`find_urls` (read).** At most one address per run, runs searched once, `@` searches disjoint, progress guaranteed, every slice on a character boundary. The `debug_assert` holds. The `mailto:` panic is gone.
- **Ignoring `add_attrs_if_missing` is safe (read).** In fragment parsing its only target is the root `html` element, which is never read or written; a `body` element cannot be on the stack.
- **The counter's assumption (read).** The tokenizer calls the sink only for complete tokens, and the driver loops until the buffer is drained, so the parser never lags the counter. Parse errors do not reset it.
- **No panic (demonstrated).** 25 truncated inputs, each also split across a chunk boundary.
- **No false refusal (demonstrated)** for 400 KB of words as plain text, in `p`, `pre`, table cells, bare table text, `select`, `textarea`, `style`, `script`, `title`, or stray table tags.
- **No sanitiser guarantee weakens.** Escaping is unchanged, and every stage still ends in the sanitiser.
- **File store failure paths (demonstrated on Windows).** A failed body leaves `.tmp` empty; an object can be replaced or deleted while it is being read; missing files answer as before.
- **Deletion retry (read; hooks demonstrated).** The retried closure does database work only, every comparison is made again under the new locks, and `committing` is made per attempt.

## Not checked

- Any Linux, Postgres, MySQL or MariaDB run; clippy; the kernel's tests (`files.rs`, prune end to end).
- Reverting guards to see tests fail.
- The stale depth estimate in `dom.rs` during adoption (predates the change); the markdown library's own worst cases; other parsing stages beyond the timings above.
- Browser behaviour (cookie ordering, back/forward cache, cancelled requests); the runner's exact command parsing.
- Whether image digests match their tags.
- ReFS and network file systems; the S3 store.

## Status of the findings (added by the authors of the fixes)

"Fixed" means written and tested by the author, awaiting independent verification. Tests of
AQ1 to AQ5: `corlith-text` `src/dom.rs`, `src/scan.rs`, `src/growth.rs`, `tests/limits.rs`.

| Finding | Status |
|---|---|
| AQ1 | Confirmed, fixed: the comparisons all tags of one parse cost are charged to one budget before the parser makes them. Two more costs of the same kind, not in the review, were found and are charged to it: a formatting tag (`b`, `a`, `font`, …) makes the tree builder copy and sort the attributes of every open element of its name, and an end tag it cannot carry out copies them for nothing (4 s and 5 s in `rich` at the default limits, optimised). *No longer so (fifty-first review, AR1): that charge was itself quadratic; one budget of steps now pays for these and every other such cost, and running out through formatting tags is `TooComplex`* |
| AQ2 | Confirmed, fixed: attributes are counted, not words, so long values, comments, document types and CDATA are accepted. The error is now `TooManyAttributes`, and its message names the likely cause, a quotation mark missing or left over |
| AQ3 | Confirmed, fixed: the scanner follows the tokenizer's state, held in step by the tokens it passes on. A property test compares it with the library reading the same input in one piece |
| AQ4 | Confirmed, fixed: the number of attributes a tree holds has a budget beside their bytes (131,072 by default, about 5 MB; 2,097,152 at the ceiling, about 84 MB) |
| AQ5 | Fixed: the fastest runs of both sizes, measured in turn, are compared, and the judgement has tests of its own with stalled runs |

**This is an agent review; human review of the security-critical changes it covers remains outstanding.**

## Status of AQ6–AQ14 (added by the author of the fixes)

"Fixed" means written and tested by the author on Windows with SQLite, awaiting independent
verification. Each guard was removed alone and its test seen to fail, but for what the table names.
Tests: `corlith-http` `tests/sessions.rs`, `src/url.rs`; `corlith-admin` `tests/fiftieth_review.rs`;
`corlith-entity` `tests/lock_order.rs`; `corlith-cli` `src/audit.rs`; `corlith-media`
`tests/storage.rs`; `xtask` `src/failures.rs`, `src/main.rs`; `frontend/src/lib/session.test.ts`.

| Finding | Status |
|---|---|
| AQ6 | Confirmed, fixed: a sign-out that finds its session ended by another request is refused with the code `csrf`, the answer it would have had a moment later, and the site's client then sends it once more with the cookies the browser has by then. No mark is stored. What remains is in ARCHITECTURE: when the other answer has not arrived by the second attempt either, the visitor sees the error and may be signed in |
| AQ7 | Confirmed, fixed in code: the request's own second delete of the row was taken for another request's. The page that ends the session now removes both cookies itself; the documents say so |
| AQ8 | Confirmed, partly fixed. The sign-out buttons clear the tab's history at the click as well, and every page of the administration is kept encrypted when the site's address is https or the machine itself (elsewhere the client cannot encrypt and does not finish showing such a page). An existing frontend test asserted that nothing is cleared before the answer; it now asserts the opposite. **Decided by the owner, 2026-12-22:** signing out in one tab must also stop Back in the others. Written, awaiting independent verification: every other tab forgets its key at a sign-out and whenever the server orders one tab to clear its history (`frontend/src/lib/history-key.ts`; tests `history-key.test.ts`, `history-key.library.test.tsx`; the browser test in `e2e/auth.spec.ts` has not been run). A session that merely expires still clears nothing. The documents say what is covered. Not looked at in a browser |
| AQ9 | Corrected in ARCHITECTURE, and in the guides where they said the same |
| AQ10 | Confirmed, fixed for the cargo steps and the memory-limited one: their output stands between `::stop-commands::<random token>` and `::<token>::`, both streams in one, since the runner reads a step's two streams apart. The two shapes hold names and numbers only, and failed names are in a set. Not seen on the runner itself. The output of `npm` and `docker` steps is not fenced (ROADMAP) |
| AQ11 | Confirmed, fixed: the tests use `corlith-test-shell:latest`, built by `cargo xtask` from the pinned base. **Compiled and read only**: the image has not been built, nor the three tests that use it run |
| AQ12 | Confirmed, fixed, with more than the review asked for. Locking the deleted and the rewritten rows in one ordered statement alone makes a new deadlock, with a save of the rewritten item itself: that save held what it references and then waited for its own row. So a save now locks its own row in the same order. The order is tested on every backend; the two interleaved tests return early on SQLite and **have not been run on PostgreSQL, MySQL or MariaDB**. ARCHITECTURE names what is still outside the order |
| AQ13 | Confirmed, fixed: every default-ignorable character, blank ones, and every space but U+0020 are escaped; the list is `corlith_i18n::catalogue::unseen_char` alone, which the interface translation page now uses too |
| AQ14 | The missing `.tmp` is fixed: a write makes it again, and the sweep finds nothing in it. The other three are unchanged |
