# Fifty-fifth review — overlapping sign-outs, private history, lock plans and CI output

**This is an agent review. It does not replace the required human review of these security-critical changes.**

Reviewed: the seven commits `1965edc`, `cd2928c`, `f1be4c3`, `39e8dcb`, `c86a7e7`, `1dcbc55`, `34ef4e3`, at `foundation` `8ed7b76`. Nothing was fixed, committed or pushed. The worktree is clean, and my target directory, scratch files and installed frontend packages are removed.

## Verdict: no go, for one reason

**The tree is red.** `corlith-db`'s test `no_other_crate_runs_sql_directly` fails because of the new plan test (AV1). It needs no database, so `cargo xtask ci` fails on every system.

Nothing else I found is above Low. Once AV1 is fixed the verdict is go with conditions:

1. The fifty-second review's open conditions stand (AQ12 on a row-locking database, AQ11 run once, AQ8 seen in a browser).
2. The plan test (AS4) and the Unix code (AS8) are run once on Linux CI.
3. AV2 is fixed, or the guide is corrected to say what is not encrypted.

## AS1 to AS8

| Id | Judgement | Basis |
|---|---|---|
| AS1 | Closed by reading; not seen on a runner | The three owners (`tsc`, `eslint-stylish`, `eslint-compact`) match the matcher files of `actions/setup-node` at the pinned commit `49933ea`, read from its public source. The runner keeps matchers on the root context, so removal lasts for the job. Removing one `remove-matcher` line makes `no_problem_matcher_reads_the_output_of_a_job` fail (demonstrated) |
| AS2 | Closed | Frontend: 31 tests pass in the two files; typecheck and lint are clean. With the count set to 1, the third-attempt test fails. With the button never disabled, or never enabled again, the two layout tests fail (demonstrated). Server tests pass in memory and on SQLite |
| AS3 | Partly | The guards work, and each removed alone fails the author's test (demonstrated). But the account's own details stay in plain history on the pages left out: AV2, AV3 |
| AS4 | Text closed; plan unproven; breaks the tree | Statements printed and read (below). Without the hint the text test fails (demonstrated). The plan test returns early on SQLite and has never run: AV1, AV6 |
| AS5 | Unchanged, as stated | ARCHITECTURE and ROADMAP name it |
| AS6 | Closed; the author's correction is right | Runner source, `main` on 2026-12-22: `Handler.Initialize` calls `CreateService<IActionCommandManager>()`, and the stopped flag and token are fields of that instance. A step killed inside a fence leaves nothing off for the next. Four guards removed alone each fail a test (demonstrated) |
| AS7 | Partly, as stated; one mismatch | Author's test passes. With accents never escaped it fails (demonstrated). Residue: AV5 |
| AS8 | Reads correct; not compiled for Unix | No Linux target is installed here. Windows: clippy `-D warnings` is clean on `corlith-media`, and 8 local-store tests pass (the 2 failures are the S3 tests, which need a container). Residue: AV4 |

## New findings

**AV1 (Medium; demonstrated). The new plan test breaks the SQL trust boundary's own test.**
- Where: `crates/corlith-entity/tests/lock_order.rs:344-345`; `crates/corlith-db/tests/trust_boundary.rs` (`no_other_crate_runs_sql_directly`).
- The plan test builds `EXPLAIN …` with `corlith_db::sqlx::AssertSqlSafe` and runs it with `corlith_db::sqlx::query`, behind `#[allow(clippy::disallowed_types, clippy::disallowed_methods)]`. The boundary test scans every other crate's `src`, `tests`, `benches` and `examples` for those names.
- Evidence: `cargo test -p corlith-db --test trust_boundary` gives 4 passed, 1 failed, naming those two lines.
- The status table says the fixes were tested on Windows with SQLite. This test needs no database, so the workspace suite was not run after this commit (rule 4).
- Fix: put the EXPLAIN inside `corlith-db`, for example a testing helper that takes a sea-query statement and returns the plan's rows. Do not add an exception to the boundary test, and drop the `allow`.

**AV2 (Low; demonstrated). Pages left out of encryption still hold the account's name, e-mail address and the administration's menu.**
- Where: `crates/corlith-kernel/src/shared.rs:137-146` (`may_show_private`).
- Every page carries the shared props `auth.user` (`id`, `username`, `email`) and `menu`. These pages, shown to a signed-in administrator on an https site, answered `encryptHistory: false`:
  - the front page that lists nothing (29 menu entries, the e-mail address);
  - `Error` on the site without pieces (`/no-such-page`, an unknown item);
  - `Error` inside the administration (`/admin/no-such-page`), which also contradicts "every page of the administration" (AQ8);
  - `Auth/Login`, which answers 200 to an account already signed in.
- Scenario: on a shared computer, after signing out, Back to such an entry shows the earlier account's user name and e-mail without asking the server.
- "A front page that shows nothing has nothing to keep" (the author's test) is therefore not quite true.
- Fix: decide by who is asked, not by what the page lists. Encrypt every page rendered for an authenticated principal when the site is a secure context. That removes the `Site/Home` and pieces special cases and the partial-reload gap (AV3). The cost is one request when going back after sign-out, already accepted for `Site/…`.

**AV3 (Info; demonstrated on the server, client read). A partial reload of a page encrypted for its pieces is answered unencrypted.**
- Where: `shared.rs:146`. `theme` is a shared prop, and a partial answer leaves it out.
- Evidence: `Error` with a piece only administrators see gives `encryptHistory: true` in full, and `false` with `X-Inertia-Partial-Data: status`. The client merges the kept props into the answer and writes the whole page to history under the answer's flag.
- No page of this kind makes a partial reload today (only `Site/Preview` and admin pages do, and `Site/…` errs toward encrypting). It is a trap for later; AV2's fix removes it.

**AV4 (Low; read, Unix only). The new modes do not reach existing installations.**
- Where: `crates/corlith-media/src/storage/local.rs:57-69`, `:150-168`.
- `.tmp` and the first-level directories are `0750` only when this version creates them. An installation made before keeps the mode of its process, usually `0755`. Only an object's own directory is set at each write.
- Why it matters for `.tmp`: a temporary file is created with the process's mode and set to `0640` just after. In a `.tmp` others can enter, another local user can open it in that window and read the upload as it is written.
- The module text ("are created … `0750`") is literally true but reads as a property of the store.
- Fix: set `.tmp` to `0750` in `new` when it already exists, as `parent_inside` does for the object's directory, and create the temporary file `0640` from the start. Or say in the self-hosting guide to `chmod` once.
- Splitting the creation changes nothing else: a link to a directory is accepted at the start and refused at use, as before; a file or dangling link fails, as before; two processes starting together both succeed.

**AV5 (Info; demonstrated). An accent after one of JSON's own escapes is shown, though the text says it is escaped.**
- Where: `crates/corlith-cli/src/audit.rs:96-102`.
- `carries` is false after `"`, `\` and this function's own escapes. It is true after the letter that ends `\n`, `\t` or `\u001b`.
- Evidence: `"a\n" + U+0301` is shown as `"a\n` followed by the raw accent, drawn on the `n` of the escape. The same holds after `\t` and `\u001b`.
- Also shown as they are, and unnamed in the guide: any number of accents on one letter, an enclosing mark (U+20DD), a stroke through a digit (`1` + U+0338). These are the same kind as look-alike letters, which the guide does name.
- Ordinary text is not made less readable than before. The one case I found: a virama after a zero-width joiner (the Bengali form of ya after ra) is now escaped as well; the joiner already was. Persian with zero-width non-joiners and the Sinhala conjunct are unchanged by this commit.
- Fix: track "inside an escape" while walking the JSON text, or escape on the string's characters before serialising.

**AV6 (Info; read). What the plan test can and cannot show.**
- With `FORCE INDEX` the `key` column can only be `PRIMARY`, or empty for a full scan. The test proves the hint is accepted and no filesort is added. It does not prove the hint was needed: without it, 20 rows would most likely get the same plan. The text test is the real guard, and the status table says so.
- On SQLite it reports `ok` after returning early, so a green run says nothing.
- Its first run may show a defect of the test itself, for example the type the server gives the `key` column. Unverifiable here.

**AV7 (Info; read). Writes that lock entity rows by another index are not in ARCHITECTURE's list.**
- Every locking read of `entities` goes through the two statements. The other locking reads in the workspace are on configuration, key-value and cache rows.
- Three bulk updates lock entity rows in the order of `entities_type_subtype`: a content type's rename and field removal (`subtype.rs:436`, `:954`), and the settling of stages (`corlith-kernel/src/stages/config.rs:163`).
- The first two hold the type's configuration row, which is AS5's circle. The third is named nowhere under "Lock conflicts". All are left to the retry at best.

**AV8 (Info; read). Small things in CI and xtask.**
- Nothing ties the three owner names to the pinned `setup-node` commit. A version bump that adds or renames a matcher reopens AS1 with a green test. Fix: assert the pinned commit in the same test, so a bump forces a look.
- `cargo_outside_xtask_is_fenced` sees only lines that begin with `cargo `. `cd x && cargo …` or `sudo cargo …` would pass.
- Off GitHub, `cargo xtask perf` now prints its report to standard error (`failures::show`), not standard output. Redirecting it to a file no longer works.
- `failures.rs` does not repeat that `npm` and `docker` steps are unfenced; ROADMAP (AQ10 residue) does.

**AV9 (Info). Documents.**
- `docs/guide/site-builders.md`: "what the site itself shows you while you are signed in … are kept encrypted" is more than the code does (AV2).
- `docs/PAGES.md` names only the empty front page as the exception. `Error` and `Auth/*` pages are encrypted only when they carry pieces.
- ROADMAP is honest about AS4, AS5, AS6, AS7, AS8 and the runner. Missing: that AS2 and AS3 have not been seen in a browser, and AV1.

## Checked and found sound

- **Third sign-out attempt (read, tests run).**
  - Bounded at three, sequential, and reads the token cookie afresh each time.
  - It runs only after a refusal with code `csrf` and only for `POST /logout`.
  - It cannot be driven from another site: a cross-site post never goes through the site's client, and the server's CSRF check is unchanged.
  - It ends no session the first attempt could not already end. Cookies are the browser's, so a stale tab's first attempt already names whatever session the browser holds; the documents say so.
  - A session that expired is signed out on the second attempt.
  - Nobody is told "signed out" while signed in: the page after an accepted sign-out comes from the server.
- **Button state (read in the client library, 3.11.0).** `onFinish` fires on success, error, network failure, cancel and interrupt. It is skipped only when a `before` listener refuses the visit, and the app registers none. A set-state after unmount is a no-op in this React version.
- **AS3 cost and sharing (read).** The principal is cached per request and already resolved for the shared props, so there is no extra query for a visitor. The flag is computed per answer, after the props cache. No server-side rendering cache exists. On plain http `encrypt_history` is `None`, so the new code never runs (the author's test covers this). The pages that always ask for encryption are a known open item (ROADMAP, AQ8).
- **Other pages (read).** Two-step setup and codes and the API tokens page set encryption themselves. Package routes answer under `/plugins/`, not as pages of the site. Deferred props are used nowhere outside the HTTP crate.
- **`fiftieth_review.rs`.** Only the comment changed; the assertions are the same, so the test is not weaker.
- **Lock statements (demonstrated by printing).** Both are valid on MySQL and MariaDB; PostgreSQL and SQLite get no hint. The hint follows the alias. sea-query writes `LOCK IN SHARE MODE`, which both servers accept.
  - `` SELECT … FROM `entities` FORCE INDEX (`PRIMARY`) WHERE `id` IN (?, ?) ORDER BY `id` ASC LOCK IN SHARE MODE ``
  - `` … FROM `entities` AS `e` FORCE INDEX (`PRIMARY`) WHERE `e`.`id` IN (?, ?) ORDER BY `e`.`id` ASC FOR UPDATE ``
- **`fenced.sh` (demonstrated under Git Bash).**
  - The exit status is passed on (7 stays 7), and a failure under `bash -eo pipefail` stops the step.
  - Both streams go to standard output.
  - The end marker is on its own line after output without a newline.
  - A missing `openssl` exits 1 before anything runs.
  - The token is not in the child's environment or arguments.
- **Jobs (read).** `cargo xtask` is an alias of `run --package xtask --`, so the fenced build is the one the next step reuses: no extra build. What is lost is the TypeScript and ESLint annotations, as documented. `actions/checkout` removes its own matcher.
- **xtask.** 55 tests pass.
- **Unix reading of `local.rs` and its test.** The fully qualified `DirBuilderExt::mode` call needs no import and returns nothing that must be used. `allow(unused_mut)` is harmless on Unix. The nested `closed` function and the `cfg` on statements are valid. The test's key is `files/<xx>/<id>`, so `root/files` exists. Directory creation runs in `spawn_blocking`; `new` was synchronous before.
- **Formatting.** `rustfmt --check` is clean on every changed Rust file.

## Not checked

- Anything on Linux, PostgreSQL, MySQL, MariaDB or a GitHub runner. Docker was off, and no Linux target is installed, so the Unix code was read, not compiled.
- Any browser. The client library's behaviour was read in its built source.
- The full workspace suite and clippy on the whole workspace. Clippy ran on `corlith-media`, `corlith-entity`, `xtask` and `corlith-i18n` only.
- The kernel's unit tests.
- Removal of the "unknown character" guard alone, and of the Unix mode alone.
- Whether `EXPLAIN` columns decode as text on both servers.

## Status of the findings (added by the author of the fixes)

"Fixed" means written and tested by the author on Windows with SQLite, awaiting independent
verification. Each guard was removed alone and its test seen to fail, but those for Unix (AV4),
which were neither compiled nor run. Every finding was confirmed in the source.

| Finding | Status |
|---|---|
| AV1 | Fixed: `corlith_db::testing::explain` takes a sea-query `SELECT` and returns the text columns of its plan, by their names in lower case, whether the server calls them text or bytes. No exception in the boundary test, no `allow`. The tests of `lock_order.rs` that check nothing on SQLite say so on standard error, past the capture (`testing::skipped`). Tests: `no_other_crate_runs_sql_directly` (unchanged, passes again); `corlith-db` `a_plan_is_read_whatever_the_type_of_its_columns`, `a_statement_is_explained`, `a_skipped_test_is_seen_in_the_output_of_a_run_that_passes`. The plan test itself **has not been run on MySQL or MariaDB** |
| AV2 | Fixed: every page rendered for a signed-in account is encrypted when the site's address is a secure context (`SharedProps::signed_in`); the special cases for `Site/Home` and pieces are gone. The prefix `Admin/` stays, because a package's page (`Admin/Plugins/Page`) can be shown to a visitor and was encrypted before. A visitor's pages are as before, at no statement more. Two tests asserted the old exception for an empty front page and now assert the opposite, by decision: `fifty_second_review.rs` `what_an_account_is_shown_is_encrypted_in_history` and `fiftieth_review.rs` `the_administration_is_encrypted_in_history`. Tests: `corlith-admin` `tests/fifty_fifth_review.rs`. Not seen in a browser |
| AV3 | Fixed by AV2. Test: `a_partial_answer_is_encrypted_like_the_page` |
| AV4 | Fixed, for Unix only and **neither compiled nor run**: each write sets `.tmp` to `0750` before it makes its temporary file, which is created `0640`. Not at the start of the server, where a store that can only be read would then fail. The directories above an object's own keep the mode an earlier version gave them; the module says so. Tests: `the_directory_of_temporary_files_of_an_older_installation_is_closed`, `a_temporary_file_is_closed_to_others_from_the_start` |
| AV5 | Fixed: the letter or digit that ends an escape of JSON's own carries no accent. The guide names look-alike letters and the accents and strokes that are shown. Test: `unknown_characters_and_stray_accents_are_escaped` |
| AV6 | Written at the test and here: it shows that the servers take the hint, read by the primary key and sort nothing afterwards; that the hint is sent is guarded by the test of the text |
| AV7 | Named in ARCHITECTURE "Lock conflicts", not ordered: to lock all items of a type by the primary key first would read, and on MySQL and MariaDB lock while reading, the whole table |
| AV8 | Fixed: the test of the matchers names the commit of `setup-node` they were read at; the test of the fence sees cargo anywhere in a command, by any path; `cargo xtask perf` prints its report to standard output again off GitHub, since it is the result the task is run for; `failures.rs` names what is not fenced. Tests: `xtask` `no_problem_matcher_reads_the_output_of_a_job`, `an_unfenced_cargo_is_seen_anywhere_in_a_command`, `the_perf_report_is_printed_to_standard_output` |
| AV9 | Fixed: the guide and PAGES say what the code now does; ROADMAP names what has not been seen in a browser |

**This is an agent review; human review of the security-critical changes it covers remains outstanding.**
