# Fifty-second review — sign-out, lock order and CI output

**This is an agent review. It does not replace the required human review of these security-critical changes.**

Reviewed: the six commits `343ea5d`, `c98c3e0`, `ecd38c2`, `56bff2c`, `07e0e63`, `351786e` (second parent of merge `e198160` on `foundation`). Nothing was fixed, committed, pushed or merged.

## Verdict: go with conditions

No High or Medium finding. Nothing I found loses data, weakens CSRF, or reopens an earlier attack. Conditions before this tree goes to public `main`:

1. **AQ12 run on a row-locking database.** `crates/corlith-entity/tests/lock_order.rs` must pass on PostgreSQL, MySQL and MariaDB. Its two interleaved tests have never run anywhere, and the third only checks which ids are asked for.
2. **AQ11 run once.** Build `corlith-test-shell:latest` and run its three tests (Docker was off here).
3. **AQ8 seen in a browser.** One run of the browser suite, which serves from `http://127.0.0.1`, so every admin page is now encrypted in history there.
4. **AS1 fixed or accepted by Aaron.** Test output can still become a public annotation in two jobs.

Decisions for Aaron remain as the authors listed them: other tabs' history keys, and expired sessions (AQ8). (Other tabs: decided 2026-12-22, they forget their keys too; written, awaiting independent verification, see the status table of the fiftieth review.)

## AQ6 to AQ14

| Id | Judgement | Basis |
|---|---|---|
| AQ6 | Closed on the server; client retry read only | Author's tests pass in memory and on SQLite (`corlith-http` `tests/sessions.rs`, `corlith-admin` `tests/fiftieth_review.rs`). The refusal sets no cookie; a repeat with the newer cookies ends the newer session. The client retries once, cannot loop, and reads the token cookie afresh per attempt. Residue: AS2. Frontend tests not run |
| AQ7 | Closed | Demonstrated in memory and on SQLite. A page that ends its session and keeps nothing removes both cookies. A second parallel request on the same ended session still leaves the cookies alone (read) |
| AQ8 | Partly, as the authors say | Classification is sound and errs toward not encrypting (unit test and admin test pass). A history entry the client cannot decrypt is fetched again from the server (read in the client library). Not seen in a browser. One more gap: AS3 |
| AQ9 | Closed, with three small mismatches | See AS8 |
| AQ10 | Partly | Commands are fenced: 51 xtask tests pass, and the runner's source confirms the token must be the whole command name and is then masked. Annotations made by problem matchers are not stopped: AS1. Not seen on a runner |
| AQ11 | Closed by reading; never run | No registry can serve the name, since a bare name resolves to the registry's reserved namespace. The cli unit test asserts the self-test message, so a missing image should fail it, not pass it (read) |
| AQ12 | Not proven | The order reads correct, including self-references, translations and a vanished own row. Only the ids asked for are tested, on SQLite. MySQL and MariaDB depend on the query plan: AS4 |
| AQ13 | Closed | Author's test passes: every default-ignorable code point of Unicode 16 and every space but U+0020 is escaped, and the output parses back to the same value. I checked the format-character list by hand and found none missing. Residue: AS7 |
| AQ14 | Closed for the missing `.tmp`; the other three unchanged, as stated | Demonstrated on Windows: 8 local-store tests pass. The 2 failures are the S3 conformance tests, which need the object store container |

## New findings

**AS1 (Low; read, runner behaviour confirmed in its public source). Fenced test output can still become a public annotation.**
- Where: `.github/workflows/ci.yml:27-31` and the `e2e-sqlite` job (`actions/setup-node`); the comment at `ci.yml:83-85`; `xtask/src/failures.rs:15-19`.
- Scenario: `setup-node` registers three problem matchers (`tsc`, `eslint-stylish`, `eslint-compact`). The runner applies matchers to every line it did not obey as a command, so `::stop-commands::` does not switch them off. A test that prints `x(1,1): error TS1: the token is hunter2` produces an annotation with that text, readable without signing in.
- This contradicts "only `cargo xtask annotate-log` decides what of the log goes into one". The `db` and `hostile-images` jobs do not use `setup-node` and are unaffected.
- Fix: print `::remove-matcher owner=tsc::`, `owner=eslint-stylish` and `owner=eslint-compact` after `setup-node` in both jobs, outside any fence. Add an xtask test that every job using `setup-node` does so.

**AS2 (Low; demonstrated on the server, browser side read). A second sign-out can now end in a 403 page for someone who is signed out.**
- Where: `crates/corlith-http/src/session.rs:449-455`, `frontend/src/lib/csrf.ts` (one retry), `frontend/src/lib/session.ts`.
- Scenario: two sign-outs overlap (a double click, or two tabs). The second read the session before the first deleted it, and is refused with `csrf`. If the first answer's cookies did not reach the browser (the client cancels the earlier visit on a second click), the retry carries the dead cookies and is refused again.
- Throwaway test, in memory: first 302; late one 403 with no cookie; retry with old cookies 403 with a new pair; third 302. Before this change the late one answered 302. With the first answer's cookies the retry is 302.
- The window is narrow: both requests must be in flight together. ARCHITECTURE mentions "a second click" and the error, so this is documented but is a regression in what the person sees.
- Fix: disable the sign-out buttons while the visit runs, and have the client go to `/` when `POST /logout` is refused twice.

**AS3 (Low; read). The preview of unsaved work is not encrypted in history.**
- Where: `crates/corlith-admin/src/editor.rs:265-267` (component `Site/Preview`); `crates/corlith-kernel/src/app.rs:555` (prefix `Admin/`).
- Scenario: an editor previews an unpublished item, signs out, and someone presses Back in that tab. The page object with the working copy is in plain history state and is shown without asking the server.
- The guide (`docs/guide/site-builders.md:127-131`) says "the pages of the administration"; an editor would count the preview among them.
- Fix: `.encrypt_history(true)` on the preview, and on any public-path page rendered with content only a signed-in account may see; or say so in the guide.

**AS4 (Low; read, could not be run). On MySQL and MariaDB the lock order is the query plan's, and nothing pins the plan.**
- Where: `crates/corlith-entity/src/storage.rs:282-289` (`kinds_statement`), `:343-348` (`by_ids`); index `entities_type_subtype` in `schema.rs:139-143`.
- InnoDB locks rows as the scan reads them, before any sort. `lock_targets` selects `id, entity_type, subtype`, which that secondary index covers. If the optimiser ever prefers scanning it and sorting, rows are locked in `(entity_type, subtype, id)` order, not id order. I expect a primary-key range in practice, but did not see a plan.
- PostgreSQL is sound by design: it sorts first and locks afterwards. Ids compare bytewise in Rust, in PostgreSQL `uuid` and in `BINARY(16)`, so the below/above split agrees with the database.
- Sessions run at READ COMMITTED on MySQL, so a vanished own row takes no gap lock.
- Fix: `FORCE INDEX (PRIMARY)` on both statements for MySQL and MariaDB, or a test there that asserts the plan.

**AS5 (Info; read). One lock is taken out of order and is not in ARCHITECTURE's list.**
- Where: `service.rs:942` → `:1849`.
- A deletion share-locks the content type's configuration row after its entity rows; a save takes it before. With a content-type change waiting between them, InnoDB's queue can close a three-way circle. It predates this change, and the retry covers it.

**AS6 (Info; read). Limits of the fence worth writing down.**
- The token is safe from what a test prints, not from code a test runs: the step runs as the runner's user with sudo. That matches the stated threat (no secret in reach).
- The runner's stop state belongs to the job. A step killed inside a fence leaves commands off for the steps after it.
- Unfenced paths remain: `cargo test --no-run` in the `hostile-images` job, the build of xtask itself, and what xtask prints from captured output (`perf`, `release-features` errors; `xtask/src/main.rs:1004-1060`).
- A failed doc test of a trait implementation (name with a space) is no longer named; cargo's own failure line still is.

**AS7 (Info; read). `unseen_char` is a deny-list.**
- Where: `crates/corlith-i18n/src/catalogue.rs:254-277`.
- Shown as they are: combining marks placed on the closing quote, U+13440, unassigned code points, and right-to-left letters, which reorder their neighbours without any control character. An allow-list per script would be sturdier.

**AS8 (Info). Documents that do not say exactly what the code does.**
- `frontend/src/lib/csrf.ts`: "The refusal reached no handler, and it set the cookies a second attempt needs" is no longer true of a refused sign-out.
- `crates/corlith-entity/src/storage.rs:13-17` says a transaction's rows are taken in id order without the exceptions ARCHITECTURE names.
- `local.rs` promises directories `0750`; the re-made `.tmp` (`:168-175`) gets the process's default mode, as the original one does.

## Checked and found sound

- **Other callers of `logout`** (`principal.rs:195`, `two_step.rs:157`) ignore the new result and behave as before; only `/logout` uses `sign_out` (read).
- **Cross-site abuse of the retry:** the handler's refusal is reachable only after the CSRF check passes (read).
- **Proxy misclassification:** a post from an origin other than `app.base_url` is refused, so the address the browser uses and the one classified agree where the administration is usable (read).
- **The clear at the click:** scroll saving reuses the already encrypted state and makes no new key (read).
- **Own-row lock:** no lost update, since the write still compares the revision. A vanished own row is "stale". A self-reference is locked for writing first. Deleted plus rewritten ids are at most 1,000, so the one statement stays within every backend's parameter limit (read).
- **`.tmp` re-creation:** a link there, dangling or not, answers "already exists" and is then refused by the existing check. No new path is followed (read; tests pass on Windows).
- **Fence mechanics:** partial last lines are ended, both streams go through one lock line by line, nothing is written after the end, and the token is in no argument or environment. The shell step behaves under `-e -o pipefail`, and the end marker is on its own line (read; xtask tests pass).

## Not checked

- Anything on Linux, PostgreSQL, MySQL, MariaDB, or a GitHub runner; Docker was off.
- Any browser; the frontend unit tests (no `node_modules` in my worktree).
- Reverting guards to see their tests fail (rule 11). The authors say they did.
- Safari's treatment of `*.localhost`.
- Clippy and the full workspace suite.

## Status of the findings (added by the author of the fixes)

"Fixed" means written and tested by the author on Windows with SQLite, awaiting independent
verification. Each guard was removed alone and its test seen to fail, but where the table says
otherwise (for AS4 that is the test of the text, not of the plan). The runner's behaviour was read in the source of `actions/runner` (`main`,
2026-12-22), not seen on a runner.

| Finding | Status |
|---|---|
| AS1 | Confirmed, fixed: the three jobs that use `actions/setup-node` (`ci`, `e2e-sqlite` and `audit`, which the review does not name) remove its matchers in the step after it. The runner removes a matcher by its owner for the rest of the job (`ExecutionContext.RemoveMatchers`). What is lost is an annotation for each error of TypeScript and ESLint: the log still names them, and the annotation of the task still says which command failed. That is accepted, because the runner cannot apply a matcher to some steps only. Test: `xtask` `no_problem_matcher_reads_the_output_of_a_job` |
| AS2 | Confirmed, fixed: the buttons are disabled while their sign-out runs. Refused twice, the client does not go to `/`, which could show "signed out" to somebody who is not; it sends the sign-out a third time, with the cookies the second refusal set. That ends whatever session the browser names, a newer sign-in's included, and leads to `/`; refused again, the error is shown. AQ6's refusal is unchanged. Tests: `frontend/src/csrf.test.ts`, `layouts/layouts.test.tsx`; `corlith-http` `tests/sessions.rs` `an_overlapping_sign_out_…` (the server's side, which needed no change) |
| AS3 | Confirmed, fixed for more than the preview: every page of the site shown to a signed-in account, but a front page that lists nothing, and any page with pieces in its zones. Not a setting of the preview page alone, which would also have asked for encryption on a plain http site, where the client does not finish showing such a page. Tests: `corlith-admin` `tests/fifty_second_review.rs`. Not seen in a browser |
| AS4 | Confirmed by reading, fixed: `FORCE INDEX (PRIMARY)` on both statements, for MySQL and MariaDB alone. The text of the statements is tested for every database; the test of the plan (`the_locking_statements_read_through_the_primary_key`) returns early elsewhere and **has not been run on MySQL or MariaDB** |
| AS5 | Confirmed, not changed: named in ARCHITECTURE. Locking those rows first is a small change, but the interleaved test of AQ12 holds the deletion at exactly that row, after its entity rows, and could be neither run nor replaced without a database that locks rows |
| AS6 | Partly wrong. *The runner's stop state does not belong to the job:* each step's handler makes a command manager of its own (`Handler.Initialize`: `CreateService<IActionCommandManager>`), which holds the stopped state and the token, so a step killed inside a fence leaves nothing off for the next one. Nothing to do there. The remaining paths are fenced: the `--no-run` build and the build of xtask itself (`.github/fenced.sh`), and what xtask prints again of a captured output, of which an annotation now holds the findings alone. Written down: code a test runs is not held by the fence, and a doc test with a space in its name is not named. Tests: `xtask` `cargo_outside_xtask_is_fenced`, `the_runner_obeys_nothing_in_a_text_shown_again`, `a_captured_output_is_not_repeated_in_the_error` |
| AS7 | Partly fixed: a code point that is no character known to `unicode-properties` (already in the dependency tree, Unicode 18) is escaped, so an unknown one is hidden by default; so are U+13440, and a combining mark on a quotation mark or an escape. Right-to-left letters stay as they are, since escaping them would make Hebrew and Arabic text unreadable; the guide says so. Test: `corlith-cli` `src/audit.rs` `unknown_characters_and_stray_accents_are_escaped` |
| AS8 | Corrected. `.tmp` is made `0750` on Unix, by a write and at the start, and so are the directories above an object's own (`files`), which also had the process's mode; the module now says that a missing root is made with the process's mode. That code and its test are for Unix only and **have been neither compiled nor run** |

**Corrections, after the fifty-fifth review** (`2026-12-22-fifty-fifth-review.md`, whose status
table says what was done):

- AS3 was fixed in part only. An empty front page, error pages without pieces and the sign-in page
  also hold the account's name, e-mail address and menu, and were left in plain history (AV2), as
  was a partial answer to a page encrypted for its pieces (AV3).
- AS4's test of the plan broke the test of the SQL trust boundary, so the tree was red and the
  workspace suite had not been run after it (AV1). Run on MySQL and MariaDB it shows that the hint
  is taken, not that it was needed (AV6).
- AS5 is not the only lock outside the order: three bulk updates were not named (AV7).
- AS6 leaves more unfenced than its row says: every step of `cargo xtask` that is not cargo, and
  the steps of the workflows that run neither (AV8).
- AS7 did not escape an accent after an escape of JSON's own, such as `\n` (AV5).
- AS8 reached new directories only: a `.tmp` made by an earlier version kept its mode (AV4).

**This is an agent review; human review of the security-critical changes it covers remains outstanding.**
