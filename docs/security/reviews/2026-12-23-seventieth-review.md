# Seventieth security review: fixes of the operator tools, backup and pages (2026-12-23)

## Scope and method

Reviewed `git diff 05137fc 3e7a567` (67 files, about 2,800 lines added) in a worktree reset to `3e7a567`. Nothing was changed, committed or pushed.

**Read:**
- `docs/AGENTS.md`, both reviews with their status tables, and the whole diff of source, tests, ARCHITECTURE, ROADMAP and the guides.
- Around the diff, in the tree:
  - `corlith-backup`: `plugins.rs`, `sanitise.rs`, `restore.rs`, `archive.rs`, `rows.rs`, `tables.rs` (ledger tables).
  - `corlith-kernel`: `plugins.rs` (ledger key, anchors, head export), `governance/plugins.rs` (startup adoption), `maintenance.rs`, `state.rs`, `deploy.rs`, `config_transfer.rs` (`staged`), `two_step.rs`, `home.rs`, `paths/resolve.rs`, `language/translation.rs` (`path_for`).
  - `corlith-plugin/src/state.rs` (adoption rules), `corlith-http/src/session.rs`, `corlith-jobs` (unique keys), `corlith-tools/src/render.rs` (`printable`).

**Ran:** nothing. No build, no test, no target directory (`target/agents/r70` was never made). Scratch files are removed. Every finding below is from reading.

**Not done:**
- The merged tree was not compiled or tested by me. Both fix sets changed `corlith-http/src/session.rs`, two test files and four documents; I found no caller left on an old signature and no source check that lists the session functions by name. Nothing I read shows that the source checks or any test ran on `3e7a567` itself.
- Nothing on PostgreSQL, MySQL or MariaDB; no browser tests.
- `Documents::from_dir` (BI10) was taken from the author's test, not re-read.
- How a keyed plugin manager treats a `plugin_state` that names publishers with an empty ledger: taken from the earlier reviews of that mechanism.
- Load questions are reasoning only.

## Verdict per area

| Area | Verdict | Conditions |
|---|---|---|
| Accounts, sessions, sign-in link (BI1, BI5, BI6, BI8, BI11, BJ9) | **Go** | None. |
| Maintenance, deploy, doctor, state (BI3, BI4, BI7, BI9, BI10, BI12 to BI17) | **Go** | BK4 into the ROADMAP. |
| Renditions (BI2) | **Go** | None. |
| Backup and restore (BJ1 to BJ5, BJ8, BJ11) | **Go with conditions** | BK1 and BK2 fixed, or written into the ROADMAP and the guide, before the guide's "awaiting independent verification" mark comes off. |
| Pages and bounded rendering (BJ6, BJ7, BJ12) | **Go** | None. |
| Database time limits (BJ10, BJ13) | **Go** | The new test must run once on the three servers; I only read it. |
| The batch as a whole | **Go with conditions** | One build and the batch's test run on the merged tree `3e7a567`, including the kernel's source checks (`step_up_coverage`, `tools/scan.rs`, the key/value uses in `state.rs`). |

No Critical, High or Medium finding.

## Findings

### BK1 — Low — A copy made by `backup sanitise` counts as the site's own, and carries a foreign archive's `.ledger-head`
- **Where:** `crates/corlith-backup/src/sanitise.rs:107-116` (every plugin part but `.revoked-keys` is copied as it is); `crates/corlith-backup/src/tables.rs:191-209` (`plugin_state` and `plugin_ledger` are copied); `crates/corlith-cli/src/backup.rs:38-47` (`own_key`), `:184-200` (`--out-key-file`).
- **What happens:** BJ1's rule is "the head comes from an archive only if the site's `backup.key` opened it". `sanitise` reads a foreign archive (plain with `--unencrypted`, or under `--key-file`) and writes its ledger rows and its `.ledger-head` into a new archive. If that copy is written under the site's key, it is then "opened by the site's own key".
- **Case:** `corlith backup sanitise theirs --unencrypted --out copy --out-key-file <file with backup.key>`, then `corlith restore copy --replace --sanitised` on a server with a ledger key. The head is taken and `adopt_ledger_key_at_startup` adopts the foreign ledger as the system, with no decision. The ledger's entries pass the address replacement unchanged if they hold no `@`.
- **Beside it (Info):** `own_key` opens the file a second time by its path when `--key-file` is given. The archive that is restored is the first handle, so a file swapped between the two opens is judged by the wrong one.
- **Weight:** it takes two deliberate steps by the operator, and without `--out-key-file` the copy is not encrypted, so the route is closed by default.
- **Confirmed:** by reading; not run. Fairly sure.
- **Fix:** `sanitise` leaves `.ledger-head` out unless the site's own key opened the source (the same test as restore), or always. Decide `own_key` on the handle that is restored: try the site's key first, then the named one. Add the case to `a_backup_does_not_vouch_for_its_own_ledger`.

### BK2 — Low — On a server without a ledger key the restore says the plugins are held when they may not be
- **Where:** `crates/corlith-backup/src/restore.rs:164-166` (`needs_ledger_key` asks only whether the archive has plugin files and the server no key); `crates/corlith-cli/src/backup.rs` (the messages after a restore); `crates/corlith-kernel/src/plugins.rs:1796-1843` (`keep_ledger_key`: no key is made once a ledger, a plugin record or a head is there).
- **What happens:** a restore into a server that was never started (a new machine after a loss) runs before the first start, so no `.ledger-key` was made. After it `keep_ledger_key` finds a ledger and makes none. For a foreign plain archive whose ledger was written without a key, the command prints "`.ledger-head` was not taken: … nothing proves who wrote the record" and "Until then the plugins are held".
  - **Outside production mode** nothing holds them: the ledger runs as it is.
  - **In production** plugins are refused until a key is set, and the adoption then waits, unless a gated plugin change exported a head for the whole ledger first.
- **ROADMAP:** this is the remainder the ROADMAP states honestly ("BJ1 (rest)"). What is not said is that the command's own output claims the opposite, and that a blank machine is the usual place for a restore.
- **Confirmed:** by reading; not run. Fairly sure of the flow, less sure how often a non-production server holds a foreign archive's plugins.
- **Fix:** when the head was passed over and the server has no key, make the key before the site is first opened (a restored foreign site is new as far as the key goes), so the adoption waits for `ledger-adopt`. At the least, print what is true for each case.

### BK3 — Info — A legitimate site can hold a row that `backup create` now refuses
- **Where:** `crates/corlith-backup/src/rows.rs:28-30, 166-172`; `crates/corlith-backup/src/create.rs:157-162`.
- **What happens:** the estimate is about 16 bytes of memory per byte of text for an array of short numbers. A row whose JSON is about 32 MiB of such text weighs 512 MiB and stops the whole backup; the message names the table, not the row.
- **Reach:** with the default `api.max_body_bytes` (1 MiB) this is far out of reach. With the setting raised to 16 MiB or more, someone who may save content could store such a document. I did not check whether field validation lets one through.
- **Confirmed:** by reading and arithmetic.
- **Fix:** name the row's key in the error and say it in the guide beside `max_body_bytes`; or skip the row with a loud line.

### BK4 — Info — What "this deploy installed" means is wider than installation
- **Where:** `crates/corlith-kernel/src/deploy.rs:426-439` (`keep_installed`), `crates/corlith-kernel/src/governance/operations.rs:196-204`.
- **What happens:** the set is "documents that are there after a module's installation and were not before". A document that somebody else stores in that moment (an administrator let through maintenance, a server still running) is taken for installed and survives the import. Names from a deploy that failed stay with the record until some deploy ends well, however much later.
- **What it cannot do:** keep a grant. Roles and permissions are not configuration documents, and `Keeping` goes through the same `after` set and the same checks as a full import (`governance/mod.rs:4578-4584`, `4635`, `4667`). Only compiled-in modules can steer it. The warning names every document kept; the audit record of `config.import` does not (`"only": null`).
- **Confirmed:** by reading.
- **Fix:** put the kept names into the audit record; one ROADMAP line.

### BK5 — Info — Smaller points
- **Sign-in stamp:** `redeem_sign_in` stamps `last_login_at` with `Timestamp::now()`, the password path with the service's clock (`crates/corlith-auth/src/account.rs:741, 757`). Harmless, except in a test with a set clock.
- **Remainders not in the ROADMAP:** two that the status tables admit are not there, as rule 3 of the working agreement asks: BI13 (maintenance turned off and on again during a deploy is not noticed) and BJ9 (`stay_signed_in` has no test).
- **Render test:** the last step of `renders_under_way_are_bounded_and_error_pages_go_without_first` ("every place is free again") would still pass with up to three places lost, since an error page is rendered while fewer than four are under way. The earlier steps do prove that a cancelled render and a refused one give their places back.
- **Plugin directory:** `installed()` in `crates/corlith-backup/src/plugins.rs:142-147` takes every entry with an identifier's name, files and links too. A link is moved and removed as a link, never followed. Not new.

## Answers to the places named for closest reading

**An unencrypted backup and plugin trust.**
- The head is passed over in `Staged::add` and the server's own head is removed in `settle_head`.
- `.ledger-key` and every other hidden name are refused by `acceptable` (exact names, so no variant in other letter case).
- `--key-file` with another key gives `own_key = false`.
- `--replace` changes nothing here.
- Leftover `.restore-…` and `.replaced-…` directories are removed at the next restore and nothing reads a head inside them.
- A restore killed between the commit and `settle` leaves the server's old head, which vouches only for the genuine ledger it was exported from.
- Revocations are merged by union, so an archive can add revoked keys and cannot remove any.
- The routes left are BK1, BK2 and the ROADMAP's "BJ1 (rest)".
- **Moving plugins:** one that cannot be moved stops no other, and both sides are kept and named. No link is followed when reading, writing, moving or removing (`symlink_metadata`, `create_new` into a fresh directory, `remove_dir_all`).

**Limits on made-up archives.**
- The JSON of a row is weighed by a streaming visitor before `serde_json::from_slice` builds anything.
- The manifest is weighed after its text is read, at most 32 MiB.
- The same weighing is in `encode` and `decode`, on the same text.
- A restore holds a batch of at most about 1 MiB of encoded rows plus one row.
- `check_size` runs before the first pass and the first pass holds the manifest's figures against the contents.
- Not bounded: the time `verify`, `sanitise` and the first pass take, and free space (both in the ROADMAP).
- The manifest is not weighed when it is written, which no attacker reaches.

**`ImportScope::Keeping`.** See BK4. It cannot keep a grant.

**Maintenance failing closed.**
- An unreadable entry can only be written by the gate; `state` refuses the key.
- A visitor cannot cause the first read to fail except by the database being unreachable, and the next read after the interval corrects it.
- A cancelled request gives the turn back, and a later waiter asks in its place.
- The owner always has `corlith maintenance off`, which removes what it cannot read, and signing in stays open.
- I found no lock-out.

**`RecordLock::kv` and the decision epoch.** The entries open to the operator are `language/admin:*`, `link_check/after`, `paths/regenerate`, `search/rebuild` and `kernel/reference_index`. No permission and no cached page reads any of them. Maintenance, deploy and step records stay refused.

**`may_see_sessions`, `user.show`.**
- `user.list` gives nothing the people list does not.
- `account_facts` is the only reader for tools, and decides by `require_now` (narrowed to a token's scope).
- The audit log is behind `audit.view`.
- `user.sessions` is off the web API and the agent interface, and asks the takeover rule.
- I found no other door.

**Sign-in link.** Only `active` accounts; pending sign-ups are refused when the link is made and when it is used. The stamp is written after the token is consumed, and no decision rests on it.

**`start_over`, `change_id`, `end_replaced`.**
- The id is always new before a pending or new sign-in is stored.
- `session.clear()` leaves nothing of the earlier account, and the history is cleared.
- The marker row holds nothing and loads as no session.
- A marker is written only for an id the request really held.
- I found no session that survives.

**Renders under way.** One counter in the one `Arc<InertiaConfig>`; every server render goes through `place`. The place is dropped on success, on failure, on cancellation and when refused.

## Do the tests prove what they claim

Yes for every guard I checked by reading: BI1, BI2, BI3, BI4, BI7, BI8, BI10, BI13, BI15, BI17, BJ1, BJ2, BJ3, BJ4, BJ5, BJ6, BJ8, BJ9 and BJ10. Each would fail without its guard, with the one weak step named in BK5. Not covered by any test: BK1's route, a first maintenance read that fails at the HTTP level (unit test only), and `stay_signed_in`.

## Do the guides and command help say what the code does

Yes, with one exception: the restore's own messages in BK2. `--sanitised`, `--any-size`, the 1 GiB and hundred-times rule, the sixteen and four renders, `user sessions` on the command line only, the doctor's behaviour, the deploy's kept documents and the sign-in link's limits all match the code.

## Status of the earlier findings

| Finding | Status | Note |
|---|---|---|
| BI1 | Closed | |
| BI2 | Closed | The key is held until the job ends; an upload's own job counts. |
| BI3 | Closed | |
| BI4 | Closed | |
| BI5 | Closed | |
| BI6 | Closed | Text. |
| BI7 | Partly | The remainder is in the ROADMAP, honestly; see BK4. |
| BI8 | Closed | |
| BI9 | Partly | The remainder is in the ROADMAP, honestly. |
| BI10 | Closed | As restated by the author; `from_dir` not re-read. |
| BI11 | Closed | |
| BI12 | Closed | Text. |
| BI13 | Closed as a notice | Off and on again is not noticed, and that is not in the ROADMAP. |
| BI14 | Open | In the ROADMAP. |
| BI15 | Closed | |
| BI16 | Closed | |
| BI17 | Closed | The real grant still passes `plan.confirmed`. |
| BJ1 | Partly | Closed for the reported case; left are BK1, BK2 and the ROADMAP's remainder. |
| BJ2 | Partly | Memory closed; disk and reading time in the ROADMAP, honestly; see BK3. |
| BJ3 | Closed | |
| BJ4 | Closed | Newlines are escaped too, so no line can be forged. |
| BJ5 | Closed | |
| BJ6 | Closed | Former addresses of translations too: the redirect names the original. |
| BJ7 | Closed | |
| BJ8 | Closed | |
| BJ9 | Closed | `stay_signed_in` is untested and not in the ROADMAP. |
| BJ10 | Closed by reading | To be run on the three servers. |
| BJ11 | Partly | Guide corrected; three items in the ROADMAP. |
| BJ12 | Open | In the ROADMAP. |
| BJ13 | Partly | Three items in the ROADMAP. |

## What a person should read before release, in order

1. `crates/corlith-cli/src/backup.rs`, `own_key` and the messages of `run_restore`, with `crates/corlith-backup/src/sanitise.rs:94-116` and `keep_ledger_key` in `crates/corlith-kernel/src/plugins.rs` (BK1, BK2). This decides whose plugins a restored site trusts.
2. `crates/corlith-backup/src/plugins.rs`, `Staged::add`, `settle_beside`, `settle_head` and `remove_left_over`.
3. `crates/corlith-kernel/src/deploy.rs`, `keep_installed` and `proceed`, with `ImportScope::Keeping` in `governance/mod.rs` and `begin_deploy` and `end_deploy` in `governance/operations.rs`.
4. `crates/corlith-kernel/src/maintenance.rs`, `now`, `ask` and `read`.
5. `crates/corlith-http/src/session.rs`, `start_over`, `end_replaced` and the store's `delete`, with the three callers in `crates/corlith-kernel/src/two_step.rs`.
6. `crates/corlith-kernel/src/state.rs`, `ENTRIES` and `put`: whoever adds an open entry later must know that it no longer moves the decision epoch.
7. `crates/corlith-backup/src/rows.rs`, `Weigh`, and `check_size` in `restore.rs`.
8. The result of one full run on the merged tree.

## Status of the findings (added by the author of the fixes)

"Fix written" means fix written, awaiting independent verification. Each finding was checked
against the code first. One part was wrong: the sign-in stamp of BK5. `backup.rs` in the last column
is `crates/corlith-cli/tests/backup.rs`.

| Finding | Status | Where | Test |
|---|---|---|---|
| BK1 | Fix written. A copy takes the head of the ledger along only if the site's own `backup.key` opened the archive it is made from. Restore and copy ask the same function, `Archive::own_key`. It is decided when the archive is opened, on the one handle that is read from then on, and where the site's key opens the archive every chunk is proved by that key. A key named with `--key-file` must still open it as well | `corlith-backup/src/archive.rs` (`open_for_site`, `own_key`), `sanitise.rs`, `corlith-cli/src/backup.rs` (`open`) | `a_backup_does_not_vouch_for_its_own_ledger` (`backup.rs`), with a copy of a foreign archive and one of the site's own. The second opening itself has no test: there is none any more |
| BK2 | Fix written. Where nothing vouches for the ledger, or for the plugins without one, and the server has no key, the restore makes `.ledger-key`, before the database is written, and takes it away again if that fails. So the adoption waits for `corlith plugin ledger-adopt`, in production too. This also covers an archive that has no head at all, which the finding does not name. No key is made for a ledger written with a key that is not here (its plugins are held for that, and the old site's key belongs there), nor for the site's own backup. A `.ledger-key` that cannot be read refuses the restore of such an archive before anything is changed. What the command prints now follows from the case. Before, it also pointed to `ledger-adopt` where the key was missing, which refuses without one | `corlith-backup/src/restore.rs` (`Trust`, `Ledger`), `corlith-cli/src/backup.rs` (`run_restore`, `held`); in the kernel's `plugins.rs` `kept_ledger_key` is public, no more | `a_server_without_a_ledger_key_holds_what_nothing_vouches_for` (`backup.rs`), in development and in production, with a plugin that runs; `a_restore_that_fails_half_way_leaves_nothing` (`hostile.rs`) |
| BK3 | Fix written. The error names the table and the row's primary key, with control characters written out, for `create` and `sanitise`. The guide says it at `max_body_bytes` and at the backup. Whether field validation lets such a document through was not looked at | `corlith-backup/src/rows.rs` (`encode_of`), `corlith-db/src/transfer.rs` (`TableShape::key`) | `a_row_that_does_not_fit_is_named` (`rows.rs`) |
| BK4 | Audit record written: `kept` names the documents, also when the import changed nothing else. What counts as installed is in the ROADMAP | `corlith-kernel/src/governance/mod.rs` (`ImportScope::kept`) | `bi7_what_a_deploy_installs_outlives_its_import` (`corlith-kernel/tests/deploy.rs`) |
| BK5, sign-in stamp | No defect. `UserService` has no clock of its own: the password path takes `Utc::now()` (`authenticate_detailed` in `corlith-auth/src/user.rs`), the link `Timestamp::now()`, the same system clock. Nothing was changed | | |
| BK5, remainders | BI13's is in the ROADMAP. `stay_signed_in` has a test: signing in anew is made to fail, which stops the time between the two statements | `corlith-kernel/src/two_step.rs` | `staying_signed_in_remembers_the_session_before_the_new_one` |
| BK5, render test | Fix written. The last step fills all sixteen places again, four of them with error pages | | `renders_under_way_are_bounded_and_error_pages_go_without_first` (`corlith-http/tests/ssr.rs`) |
| BK5, plugin directory | Not new, and no link is followed: left as it is | | |

Each guard was removed once and the test run (rule 11), on SQLite. Those that different tests, or
different places in one, show were removed together, in three builds.

| Removed | Fails |
|---|---|
| BK1: a copy takes the head of any archive along | `a_backup_does_not_vouch_for_its_own_ledger` |
| BK1: any key named with `--key-file` counts as the site's own | the same |
| A named key that is wrong is passed over where the site's own opens the archive | `a_site_is_backed_up_and_put_back_by_the_operator` |
| BK2: no key is made | `a_server_without_a_ledger_key_holds_what_nothing_vouches_for`, `a_restore_that_fails_half_way_leaves_nothing` |
| BK2: the key stays when the restore fails | `a_restore_that_fails_half_way_leaves_nothing` |
| BK2: a key that cannot be read stops nothing | the same |
| BK2: a ledger written with a key is not told apart | `a_server_without_a_ledger_key_holds_what_nothing_vouches_for` |
| BK2: `plugins.allow_unauthenticated_ledger` is not looked at | the same |
| BK3: the error does not name the row | `a_row_that_does_not_fit_is_named` |
| BK4: the audit record does not name what was kept | `bi7_what_a_deploy_installs_outlives_its_import` |
| BK5: `stay_signed_in` ends the session without the mark | `staying_signed_in_remembers_the_session_before_the_new_one` |
| BK5: one render does not give its place back | `renders_under_way_are_bounded_and_error_pages_go_without_first` |
