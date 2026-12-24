# Seventy-third security review: the first-run setup (2026-12-24)

## Scope and method

**Scope.** `git diff 284645d~1 343f4c4` and the merge commit `01cadad` at the tip of `foundation`:

- `corlith setup` in the browser and with `--non-interactive` (`crates/corlith-cli/src/setup/*`)
- `crates/corlith-kernel/src/governance/first_run.rs` and `create_user` split in two in `governance/mod.rs`
- `Given` and `answers` in `crates/corlith-core/src/settings.rs`, and `CORLITH_SETTINGS_FILE`
- `corlith_backup::in_use`, `serve.rs`, the dashboard's `first_steps`, `Setup/Index.tsx`
- the two `compose.e2e` files, ARCHITECTURE, PAGES, ROADMAP and the self-hosting guide

**Read in full.** `docs/AGENTS.md`; ARCHITECTURE "Setting up a new site"; all six files of `setup/`; `first_run.rs`; `crates/corlith-cli/tests/setup.rs`; the diffs of every other Rust file in scope; the documentation diffs; the combined diff of the merge.

**Read in part, to settle a question.**
- `corlith_kernel::client::client_ip`
- `corlith_backup::tables::TELL_OF_USE` and `has_rows`
- `corlith_db::Db::connect` for SQLite
- `Settings::validate`
- `create_user_locked` and `prepare_password`
- `issue_sign_in_link`
- `App::serve_with_shutdown`
- the access log
- `corlith_http::cookie`
- the image's `ENV` lines
- `docs/guide/installing.md`
- figment 0.10.19's parser for environment values
- `Setup/Index.tsx`, by search only

**Run.** Nothing. No test was built or run, so every finding is by reading. I did not compile the merged tree. No target folder and no scratch file was made, so there is nothing to delete. No container was touched and no host was contacted.

**Not done.**
- No load or slow-request testing.
- `frontend/e2e/setup.spec.ts` and `Index.test.tsx` were not read line by line.
- The French catalogue was not checked against the English.
- What `Development` relaxes outside `Settings::validate` was not traced (BN8).

## Verdict per area

| Area | Verdict |
|---|---|
| A finished site opened to setup again | **Go.** I found no state that reopens a site that has an account |
| Who may take the site before its owner | **Go with conditions**: BN3, BN4, BN5, BN10 |
| What the form lets its holder make the server do | **Go with conditions**: BN6, BN8 |
| The first administrator | **Go**; BN13 is hardening only |
| From setup to server in one process | **Go with conditions**: BN1, because the path has no Rust test |
| The non-interactive way | **Go with conditions**: BN2, BN7 |
| Tests and documents | **Go with conditions**: BN1, BN11, BN12 |
| The merge commit | **Go by reading**; not compiled by me |

No Critical or High finding. The main design decision is sound: `serve` never offers setup, so no state a stranger can cause opens it.

## What is right (one line each)

- **Reopening.** `serve` has no setup path; `taken()` refuses on `.set-up`, on a database in use, and on a named database that does not answer; an unreadable record counts as done (`place.rs:121-126`).
- **Lost settings file and record.** If both are gone and the database is not named by the environment, setup opens for a new site, but the old database cannot be taken: the Database step and `perform` both refuse `Found::Site`.
- **Changed working directory.** It gives a new site beside the old one, never the old one's data.
- **Restore.** Hidden files stay out of backups; a restored database has accounts, so it is `Site`.
- **Crash at each step.** I followed all five: nothing looks finished before the account exists. After the account, `look` says `Site` and `serve` writes the record.
- **Two processes.** Same folder means the same run id, and `nobody_yet` under the lock lets one win. Different folders means a different run, and `begin` refuses.
- **The code.** 80 bits from `rand::fill`, no modulo bias, constant-time compare after normalising, used once, 20 guesses per code at most, bounded memory.
- **Before the code.** One script-free page, 503 everywhere else, `no-store`, no cookie, no version; an unknown `Host` gets the same 503.
- **DNS rebinding.** `Host` must be an address, `localhost` or a known name; two `Host` headers are refused.
- **Holder cookie.** 256 random bits, `HttpOnly`, `SameSite=Strict`, `Secure` over https, compared in constant time; an empty cookie does not match an unset holder.
- **CSRF.** A change needs an own `Origin`, and past the code the session token as well (tested, four refusals).
- **Settings file.** Serialised by `toml`, fixed keys, so no injection through values; written whole, never over a foreign file, mode 0600 on Unix; the database URL parts are percent-escaped and the host has a strict alphabet.
- **Secrets.** Passwords never go back to the page (`has_password` only); driver errors are logged and shown without the password; the administrator's password is not kept in the draft; the access log has paths only, so the sign-in token used inside the process is not logged.
- **Stored passwords.** A database or mail password left empty is reused only for the same kind, host, port and user.
- **`create_user`.** The split keeps `require_step_up`, the plan, authority, the role checks, the Pending refusal and the audit record in the same transaction; an error still rolls back by dropping the lock.
- **`create_administrator`.** Operator only, step-up first, `nobody_yet` and the run check under the lock; account, role, `done_at` and both audit records commit together; password rules are `validate_password`, as elsewhere.
- **One piece of work.** `busy` is swapped atomically with no await before the send; a browser that leaves does not stop the work.
- **Handover.** The same socket (cloned listener), `over` set before the site is built, `Connection: close`, the holder cookie removed; a lingering connection reaches the site router or the 503, never the steps.
- **Merge.** The four hand-joined lists (command count `1 + 8`, both `kernel-system.ftl`, `state.rs` entries and its count of 3, ROADMAP) are consistent; `first_run.rs` does use the kernel namespace three times.
- **Dashboard.** `first_steps` is for administrators only and leaks nothing.
- **Compose.** The `setup` service is published on loopback only.

## Findings

### BN1 — Medium — The test named for the handover does not test it
- **Where.** `crates/corlith-cli/tests/setup.rs:1008-1050` (`the_port_goes_over_to_the_site`); also `web.rs:1037-1061`.
- **What happens.** The test asks `/healthz`, gives the code, stops the command and checks that the port is closed. No site is ever made. The success branch of `serve_on` (`mod.rs:268-284`: grace, abort, `drop(open)`, `serve_app` on the original listener) runs in no Rust test. `a_site_is_set_up_in_the_browser` covers only the in-process forwarding through `open.router()`.
- **Also.** `no_code_is_taken_once_there_is_an_account` sets the flag and sends a GET; it never posts a code.
- **Why it matters.** The change from setup to server is the newest concurrency in this work. Only the Playwright spec exercises it, against a container.
- **How sure.** Certain, by reading.
- **Fix.** Extend the wire test: answer the steps, post the administrator, then on the same address assert the 409 with site cookies, `/healthz` 200, `/setup` 404 and a second connection served. Rename the present test for what it shows. Post the right code in the `over` test.

### BN2 — Low — `--non-interactive` judges "set up already" by other evidence than the setup itself
- **Where.** `mod.rs:100-126` and `181-185`; `work.rs:82-84`; guide lines 102-103.
- **Case (a).** `Found::Site` means rows in `users`, `entities`, `files` or a non-system audit record. The `begun` audit record is the operator's. So a setup interrupted after `first_run::begin`, whose `.setup-run` is lost (plugin directory not kept, external database), is reported as "set up already, nothing was changed" with exit 0. `corlith serve` then starts a site with no account and advises `corlith setup` (`serve.rs:30-35`), which refuses again.
- **Case (b).** If the database is named only in the answers and `.set-up` is lost, `taken()` looks at the default SQLite file, finds nothing, and `perform` fails with "in use already" and a non-zero exit. The guide promises "changes nothing and succeeds, so a container can run it at every start".
- **Why it matters.** Both fail closed, since no setup is offered. But automation gets the wrong signal, and (a) leaves a site nobody can sign in to.
- **How sure.** High, by reading. The audit record's actor kind is "operator" (`audit.rs:385`).
- **Fix.** In `non_interactive`, look at the database the answers name. Say "set up already" with exit 0 only when it has an account. For a database in use without an account, exit non-zero and name `corlith user create`. Correct the `serve` warning for that case.

### BN3 — Low — An origin is taken as the setup's own by host name alone
- **Where.** `door.rs:107-117`, line 116.
- **What happens.** When `Origin` differs from `scheme://Host`, any origin whose host is a `--host` name or the host of `app.base_url` passes, whatever its scheme and port. `http://cms.example.com:9999` and plain `http://cms.example.com` count as the setup's page at `https://cms.example.com`.
- **Why it matters.** ARCHITECTURE says the `Origin` must be "the address it was sent to". `Sec-Fetch-Site` and the strict cookie stop current browsers, and past the code the token applies, so this is a missing layer and not an open door.
- **How sure.** Certain of the code, by reading; no working attack against a current browser.
- **Fix.** Keep whole origins for named hosts (the scheme and port of `app.base_url`; for `--host` accept `https://name` and the listening port), or compare the port as well. Add the two origins above to `a_change_comes_from_the_setups_own_page`.

### BN4 — Low — A stranger can keep the operator out for as long as they like
- **Where.** `code.rs:106-137`; `web.rs:549-566`; ARCHITECTURE line 4151.
- **What happens.**
  - Behind a proxy that `http.trusted_proxies` does not name, all visitors are one client. Five wrong codes every 15 minutes lock everybody out, the right code included (`Wait` is answered before the comparison).
  - With four addresses, or one IPv6 /48, 20 wrong codes replace the code at will, so the operator's code can be stale before it is typed.
  - Every wrong code writes a log line; every replacement rewrites `.setup-code` and logs a code.
- **Why it matters.** Availability of an exposed setup only; no gain towards the code. The document says "for a while, no more"; it is indefinite.
- **How sure.** Certain, by reading.
- **Fix.** Say so in ARCHITECTURE and the guide. Optionally accept the right code from a locked client when it comes from a loopback peer, and limit how often the code is replaced.

### BN5 — Low — A valid code stays in the log and on disk for the whole setup, with no time limit
- **Where.** `web.rs:551-554` (a new code is logged after the right one); `mod.rs:245-267`.
- **What happens.** After the operator is in, a fresh code is logged and written, by design, so another browser can take over. It stays valid until the site exists or the command stops, which can be days. Whoever reads the log or the plugin directory in that time takes the setup over. They get no passwords, but they can finish with the stored database password and their own administrator.
- **Also.** The holder cookie is not bound to a port. Another service on the same host name that the operator visits meanwhile receives it.
- **Why it matters.** Log readers are often more people than those who run the server.
- **How sure.** Certain, by reading.
- **Fix.** Do not issue a take-over code until asked (a restart already gives one), or expire it after some minutes. End a setup nobody has entered or touched for some hours. Say in the guide that the log holds a live code while setup is open.

### BN6 — Low — Looking at a database does change things
- **Where.** `work.rs:49-67`; `place.rs:70-75`; `corlith-db/src/db.rs:825-833`; ARCHITECTURE lines 4164-4165.
- **What happens.**
  - For an SQLite path whose file is missing, `can_write` makes every missing folder of that path and a temporary file. This happens at the Database step, before anything is final.
  - For a file that exists, `Db::connect` opens it with the WAL journal and `create_if_missing`. A database of another program has its journal mode changed and gets `-wal` and `-shm` files before it is refused as "something else".
- **Why it matters.** The comment and ARCHITECTURE say nothing is changed. The holder can create folders anywhere the server's account may write, and alter foreign files.
- **How sure.** High, by reading: `sqlite_options` sets `journal_mode(Wal)` for every connection. Not run.
- **Fix.** Open read-only (`mode=ro`, no journal pragma) in `look`. Test writability only in `perform`, or only when the parent folder exists. Assert the journal mode in the "something else" test.

### BN7 — Low — Answers from the environment are parsed, and some passwords stop the setup
- **Where.** `settings.rs:1767-1779`; `mod.rs:151-164`; `answers.rs:26-41`.
- **What happens.** figment reads each `CORLITH_SETUP__…` value as loose TOML. The three passwords are read again raw, which repairs values that were changed. It does not repair a failure: a password that is wholly `[…]` or `{k=v}` becomes an array or a table, and extraction fails before the raw read. Other answers are changed silently: a database name `0123` becomes `123`, and `2024.10` becomes `2024.1`.
- **Why it matters.** Fails closed with an unhelpful error, or connects to another database name than was written.
- **How sure.** High, by reading figment 0.10.19 `value/parse.rs`. Not run.
- **Fix.** Read every answer raw from the environment (all are text but `site.insecure`), or leave the three password keys out of the figment provider. Test `run()` with such values.

### BN8 — Low — A site whose address is this machine's own is written as a development site
- **Where.** `answers.rs:566-574` and `522-530`.
- **What happens.** With a loopback address and no `app.environment` given, nothing about the environment is written, so the site runs as `Development` (the default). The step suggests the browser's address, which over the SSH tunnel the guide recommends is `http://127.0.0.1:8080`. The production checks of `Settings::validate` (unsigned plugins, dev server, proxy decision, https) then never apply, even when a proxy is later put in front.
- **Why it matters.** An operator who accepts the suggestion has a site that will not refuse unsafe settings.
- **How sure.** Certain of the mechanism, by reading. The image is not affected: it sets production.
- **Fix.** Always write `environment = "production"` unless the environment gives another, with `allow_insecure_base_url` for loopback; or ask.

### BN9 — Low — The sign-in token goes into a URL when the site's address is not the browser's
- **Where.** `web.rs:328-333`.
- **What happens.** The browser is sent to `<address>/sign-in-link?token=…`. This is the guide's own tunnel path. The token lands in browser history and in the logs of whatever proxy answers there. If the address was accepted as plain http, it crosses the network readable.
- **Why it matters.** The token is one-time and short-lived, as for `corlith user sign-in-link`. But here the address is one somebody has just typed, and it may not be served yet.
- **How sure.** Certain, by reading.
- **Fix.** For another origin, send the browser to `/login` there and make no link. The administrator has just chosen a password.

### BN10 — Low — Behind a proxy that rewrites `Host`, the code is refused without a hint
- **Where.** `door.rs:107-117`; `web.rs:531-536`; guide line 60.
- **What happens.** With `Host: 127.0.0.1:8080` and `Origin: https://cms.example.com`, the page shows, but posting the code answers 403 "not sent from the setup page itself". Nothing is logged; the hint in `tell` is given only for an unknown `Host`. The guide names `--host` only for a proxy that passes the name on.
- **How sure.** Certain, by reading.
- **Fix.** Log the same hint for an unknown `Origin` host (bounded, as `tell` is) and correct the guide's sentence.

### BN11 — Low — Paths that no test reaches
- **Where.** `crates/corlith-cli/tests/setup.rs`.
- **What is untested.**
  - `setup::run` with `--answers` and the environment, the raw passwords, the `CORLITH_PASSWORD` fallback and `Environment::unfinished`.
  - `--host` and a trusted proxy's `X-Forwarded-For` at the code.
  - The handover to another origin, and the fallback when the in-process sign-in fails.
  - That the administrator's password is not echoed after a refused last step in the browser.
- **Loose assertions.** `one_piece_of_work_runs_at_a_time` promises "with the first answers" and does not assert the language. `a_site_never_falls_back_into_setup` says "whatever is lost", yet after losing both files it names the database through the environment, the one case where `taken()` can see it.
- **How sure.** Certain, by reading.
- **Fix.** Add these tests; assert the language; rename or extend the second test.

### BN12 — Low — Documents that say other than the code
- `docs/guide/installing.md:172-192` (from the other branch of the merge) still starts a site with `user create` and `serve`, and never mentions `corlith setup`. The two guides now disagree on the first start.
- ARCHITECTURE line 4136 says the command refuses when the default SQLite file has "tables of something else". The code refuses that only for a named database (`mod.rs:120-123`); otherwise setup opens and the step refuses the file.
- ARCHITECTURE line 4152: see BN3. Line 4151: see BN4. Lines 4164-4165: see BN6.
- The guide's container commands do not say that the image is production, so `http://127.0.0.1:8080` needs the plain-http box ticked.
- ROADMAP lines 317 and 1069 say what is so.

### BN13 — Info — The gate does not look at `done_at`
- **Where.** `first_run.rs:73` and `118`.
- **What happens.** `begin` and `create_administrator` accept a run that has already ended, provided there is no account. Reaching it takes the operator, the same run id (the file is removed at the end) and a site with all accounts gone. `look` refuses earlier in practice.
- **Fix.** Refuse when `done_at` is set.

### BN14 — Info — What the holder of the code can make the server do, by design
- Connect to any host and port, 8 seconds each, with answers that tell login refused from no such database, silence and unknown host.
- See a Corlith-written configuration error verbatim (`work.rs:142-144`).
- Put the SQLite file anywhere writable, including a served folder.
- This is acceptable while the holder is the operator. It is what BN5 gives to a log reader.

### BN15 — Info — The first password outlives the setup in scripts
- A container that runs `setup --non-interactive` at every start keeps `CORLITH_SETUP__ADMINISTRATOR__PASSWORD` in its environment for good.
- An answers file with passwords is neither checked for its mode nor mentioned afterwards.
- **Fix.** Say in the guide to remove both and to change the password after the first sign-in.

## What a person should read before release, in order

1. `crates/corlith-cli/src/setup/mod.rs:100-126` and `174-200`: what counts as "set up already" (BN2).
2. `crates/corlith-cli/src/setup/mod.rs:224-290`: the handover on one socket, then `crates/corlith-cli/tests/setup.rs:1008-1050` (BN1).
3. `crates/corlith-cli/src/setup/door.rs:75-117`: the `Host` and `Origin` checks (BN3, BN10).
4. `crates/corlith-cli/src/setup/web.rs:452-485` and `530-592`: the door, the code, the holder (BN4, BN5).
5. `crates/corlith-cli/src/setup/code.rs:106-138`: the lockouts.
6. `crates/corlith-cli/src/setup/web.rs:299-336`: signing in and the token in a URL (BN9).
7. `crates/corlith-cli/src/setup/work.rs:49-96` and `199-254`, with `crates/corlith-db/src/db.rs:825-833` and `crates/corlith-cli/src/setup/place.rs:70-75` (BN6).
8. `crates/corlith-cli/src/setup/answers.rs:507-574`: the settings file and the kind of site (BN8).
9. `crates/corlith-kernel/src/governance/first_run.rs:44-138` and `crates/corlith-kernel/src/governance/mod.rs:3495-3546` (BN13).
10. `crates/corlith-core/src/settings.rs:1728-1779` and `crates/corlith-cli/src/setup/mod.rs:149-169` (BN7).
11. `crates/corlith-cli/src/setup/place.rs:119-233`: the files and their order.
12. `docs/ARCHITECTURE.md:4121-4191`, `docs/guide/self-hosting.md:28-117` and `docs/guide/installing.md:172-192` (BN12).
13. `crates/corlith-cli/tests/setup.rs:704-744` and `395-425` (BN11).
14. The merge: `crates/corlith-cli/src/lib.rs:1413-1425`, `crates/corlith-kernel/src/state.rs:123-135` and `270-280`.

## Status of the findings (added by the author of the fixes)

"Fix written" means fix written, awaiting independent verification. Each finding was checked against
the code first; none was wrong. Paths without a folder are in `crates/corlith-cli/src/setup/`; tests
without a file are in `crates/corlith-cli/tests/setup.rs`.

| Finding | Status | Where | Test |
|---|---|---|---|
| BN1 | Fix written. The change from setup to server runs over a socket: the steps, the 409 with the site's cookies, then on the same address the dashboard, `/healthz` 200, `/setup` 404, the used code refused, and the end. The old test is split and named for what it shows. The right code is posted while there is an account, and works once that is taken back | none (only tests) | `the_port_goes_over_to_the_site`, `a_setup_that_is_stopped_closes_its_port`, `no_code_is_taken_once_there_is_an_account` (`web.rs`) |
| BN2 | Fix written. `--non-interactive` looks into the database the answers (or the settings) name. An account there: nothing is changed, exit 0. In use without an account: an error that names `corlith user create`. The record `.set-up` without an account in the database is an error too, and so is a site in the default file while the answers name another database. The warning of `serve` tells the two cases apart | `mod.rs` (`Taken`, `non_interactive`), `work.rs` (`Found::Used`, `advice`), `corlith-backup/src/lib.rs` (`has_account`) | `a_database_in_use_without_an_account_is_no_success`, `a_site_never_falls_back_into_setup` |
| BN3 | Fix written. Whole origins: that of `app.base_url`, `https://` for a `--host`, both schemes at the port it listens on; `--host` also takes a whole origin. The address the request was sent to counts by itself only when it is one in numbers or `localhost` | `door.rs` (`Hosts`) | `a_change_comes_from_the_setups_own_page` (`door.rs`), `a_named_proxy_and_a_named_host_are_believed` |
| BN4 | Fix written. The right code from a loopback peer without a forwarding header counts also while that client is shut out; the code is replaced once in 15 minutes at most; the log gets five lines about wrong codes in 15 minutes and then their number. What remains is in ARCHITECTURE and the guide: behind a proxy nobody named everybody else is kept out, and a container never sees a loopback peer | `code.rs` (`Caller`, `judge`, `tell`), `web.rs` (`was_handed_on`) | `whoever_is_on_the_server_is_never_shut_out`, and four in `code.rs` |
| BN5 | Fix written. No code after the first until the browser that was let in asks for one, or has been silent for 15 minutes and somebody opens the page; such a code works for 15 minutes, and goes when the silent browser is back. A setup nobody has entered or touched for four hours ends (`--end-after`); requests of strangers do not count. The cookie cannot be bound to a port: ARCHITECTURE says so | `code.rs`, `web.rs` (`let_another`, `forgotten`), `Setup/Index.tsx` | `only_the_code_from_the_setups_own_page_lets_in`, `another_browser_takes_over_from_a_silent_one`, `a_setup_nobody_uses_closes_its_port`, `a_setup_nobody_touches_ends` (`web.rs`), `a_code_to_take_over_ends_by_itself` (`code.rs`) |
| BN6 | Fix written. An SQLite file is opened read-only, without a journal mode, and as unchangeable where nothing lies beside it. A folder is made by the last step only. Where a `-wal` lies there already, SQLite may add the `-shm` it reads that by | `corlith-db/src/db.rs` (`connect_to_look`), `work.rs` (`look`) | `looking_changes_nothing_of_an_sqlite_file` (`db.rs`), `what_cannot_be_done_is_said_and_leaves_nothing` |
| BN7 | Fix written. Every answer from the environment is text as it stands there. In the answers file a fraction without quotes is refused, since it could lose zeros | `corlith-core/src/settings.rs` (`answers`), `answers.rs` (`text`, `truth`) | `a_script_answers_with_any_text`, with the program itself |
| BN8 | Fix written. The file always says `environment = "production"`, unless the environment names a kind; plain http is allowed in it for an address of this machine alone. The default address, `http://localhost:8080`, was refused in production as "not set"; that is now asked by whether it was given | `answers.rs` (`file`, `kind`), `settings.rs` (`checked`) | `a_site_is_set_up_in_the_browser`, `production_is_told_its_address_even_if_it_is_the_default` (`settings.rs`) |
| BN9 | Fix written. At another origin the browser goes to `/login` there and no link is made | `web.rs` (`start`) | `at_another_address_the_administrator_logs_in` |
| BN10 | Fix written. An unknown origin is named in the log with the option that allows it, five at most together with unknown names, and not when the browser says that another site sent the request. The guide is corrected | `door.rs` (`own_origin`) | `an_origin_nobody_named_is_told_a_few_times` (`door.rs`) |
| BN11 | Tests written: the program with a file of answers and the environment, `--host`, a trusted proxy, another origin, a sign-in that fails, no password after a refused last step. The language is asserted; the comment of the second test says which case the command cannot know | | those above, `a_site_that_does_not_take_the_link_is_signed_in_to_by_hand` (`web.rs`), `one_piece_of_work_runs_at_a_time` |
| BN12 | Fixed. Both guides and the README of the release archives begin with `corlith setup`. For that the program also looks for the administration's files beside itself. ARCHITECTURE is corrected in the places named | `docs/guide`, `xtask/src/release.rs`, `settings.rs` (`default_build_dir`) | `a_release_is_built_for_five_systems` (`release.rs`), `the_program_finds_the_files_beside_it` |
| BN13 | Fix written. A setup that has ended is refused, in both functions | `corlith-kernel/src/governance/first_run.rs` | `one_setup_has_the_site_until_there_is_an_account` |
| BN14 | By design, unchanged; ARCHITECTURE lists it. BN5 shortens the time in which a reader of the log could be that holder | | |
| BN15 | Fixed in the guide; the command also says to delete the file of answers | `mod.rs` (`run`) | `a_script_answers_with_any_text` |

Not a finding, done with these: the image names a settings file in its volume, and a site that has
its own `corlith.toml` in the working directory goes on with that; a missing folder of the SQLite file
is named by every command (`a_settings_file_that_is_named_and_not_there_changes_nothing`,
`a_missing_folder_is_named`, `the_image_keeps_its_settings_file_in_its_volume` in `xtask`). No
container was started for it.

Each guard was removed once and the tests run (rule 11), on SQLite. Those that different tests, or
different places in one, show were removed together, in three builds.

| Removed | Fails |
|---|---|
| BN1: the site is not served after the setup | `the_port_goes_over_to_the_site` |
| BN1: a code counts although there is an account | `no_code_is_taken_once_there_is_an_account` |
| BN2: a database in use without an account counts as set up | `a_database_in_use_without_an_account_is_no_success` |
| BN2: the record alone is not told apart | the same |
| BN3: the name of an origin is enough | `a_change_comes_from_the_setups_own_page`, `a_named_proxy_and_a_named_host_are_believed` |
| BN4: the right code of a loopback peer does not count while it is shut out | `whoever_is_on_the_machine_itself_is_not_shut_out`, `whoever_is_on_the_server_is_never_shut_out` |
| BN4: `Via` does not say that a request was handed on | `whoever_is_on_the_server_is_never_shut_out` |
| BN4: the code is replaced as often as strangers like | `too_many_wrong_ones_from_all_sides_bring_a_new_code` |
| BN4: every wrong code is a line in the log | `the_log_is_not_filled_with_wrong_codes` |
| BN5: a new code is made as soon as the first is used | `only_the_code_from_the_setups_own_page_lets_in`, `another_browser_takes_over_from_a_silent_one` |
| BN5: the code stays when the silent browser is back | `another_browser_takes_over_from_a_silent_one`, `a_code_to_take_over_ends_by_itself` |
| BN5: such a code has no end | `a_code_to_take_over_ends_by_itself` |
| BN5: the setup never ends; it ends while a site is being made | `a_setup_nobody_uses_closes_its_port`, `a_setup_nobody_touches_ends` |
| BN6: the file is opened as the site opens it | `looking_changes_nothing_of_an_sqlite_file` |
| BN6: a file with a `-wal` beside it is taken as unchangeable | the same, and `a_site_never_falls_back_into_setup` |
| BN6: looking makes the folder | `what_cannot_be_done_is_said_and_leaves_nothing` |
| BN7: the environment is parsed | `a_script_answers_with_any_text` |
| BN8: no kind is written for an address of this machine | `a_site_is_set_up_in_the_browser` |
| BN8: an address that was not given passes with the allowance | `production_is_told_its_address_even_if_it_is_the_default` |
| BN9: a link is made for another origin | `at_another_address_the_administrator_logs_in` |
| BN10: the log says nothing of the origin | `an_origin_nobody_named_is_told_a_few_times` |
| BN12: the program does not look beside itself | `the_program_finds_the_files_beside_it` |
| BN13: `done_at` is not looked at, in either function | `one_setup_has_the_site_until_there_is_an_account` |
| The usual settings file is not read where the named one is missing | `a_settings_file_that_is_named_and_not_there_changes_nothing` |
| The missing folder is not named | `a_missing_folder_is_named` |
