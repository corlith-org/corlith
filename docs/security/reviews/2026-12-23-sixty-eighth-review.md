# Review 68 — operator tools: accounts, state, maintenance and deploy

Reviewed at `foundation` = `c279557`, the changes since `c4ab1b7` named in the brief (merge `730121e`, commit `4dfc243`, merge `9892df8`). Backup/restore, pages/themes and the database, session and file-cleanup fixes were left to the second reviewer.

**How the findings were established: every finding below was read from the code. I ran no test and built nothing** (a full test run was going on beside me, and none of the findings depends on timing or on a database's behaviour that reading leaves open). No target directory and no scratch file was made, so there is nothing to delete. Nothing was changed, committed or pushed.

## Verdict: go with conditions

Nothing found breaks the gate, the takeover rules, the step-up or the last-administrator rule, and the one-time sign-in link and the dry run hold up under the cases asked about. The conditions:

1. **BI1 before publication**: `user.show` tells a holder of `user.view` which accounts have no second step, which the pages show only to `user.administer`.
2. **BI2 before publication, or an open item with the tool taken off the agent front meanwhile**: `media.build_renditions` queues the same jobs again on every call, without bound.
3. **BI3 to BI10 into `docs/ROADMAP.md`** as open items (or fixed); BI5, BI6 and BI10 are at least corrections of the guide and can be made at once.

## Findings

### BI1 — Medium — `user.show` shows the state of two-step sign-in to `user.view`
- **Where**: `crates/corlith-kernel/src/tools/accounts.rs:60-75` and `171-179` (`USER_SHOW_TOOL` takes `permissions: &[USER_VIEW]` from `USER_LIST_TOOL`), `211-227` (the plan), `crates/corlith-kernel/src/tools/site.rs:619` (`account_facts`). Compare `crates/corlith-admin/src/people.rs:71-77` (list: `user.view`) and `:150-164` (form: `user.administer`, the only place that sets `two_step_enrolled`), `crates/corlith-admin/src/view.rs:365-367` ("the people form only").
- **What happens**: an account, an API token narrowed to `user.view`, or the agent interface (the tool only reads) calls `user.show` for any username and gets `two_step`, `two_step_required` and `email_confirmed_at`. Through the administration the same person sees the list only: username, address, status, roles, last sign-in. So one door tells them which administrators sign in with a password alone, and the other does not.
- **What to do**: leave these three fields out (or `null`) unless the invoker holds `user.administer`, or ask that permission of the tool; add the case to the test that holds tools to their pages.
- **Proved**: read from the code.

### BI2 — Low — `media.build_renditions` queues duplicates without bound, on the web API and the agent interface
- **Where**: `crates/corlith-kernel/src/tools/operate.rs:719-739` (`authority: false`, `effect: Write`, `idempotent: true`, `not_on: &[]`), `crates/corlith-kernel/src/media.rs:843-900` (`build_renditions`), `:287-298` (`MediaDerive`, no unique key; `NewJob::new` leaves `unique_key: None`).
- **What happens**: each call reads every file and enqueues one job per image and rendition not recorded as made. A second call before the workers are through enqueues all of them again: with 10 000 images and 5 renditions, 50 000 jobs a call. Any holder of `media.administer` may repeat it, a token and an agent included, since the tool is neither destructive nor a change of authority. `media.flush_renditions` beside it is classed `Write` although it removes stored objects, so flush and build can be alternated without confirmation. The definition says `idempotent: true`, which for the queue is not so.
- **What to do**: give the job a unique key of file and rendition (the queue has `NewJob::unique_key`), or refuse a build while one is still queued; consider `not_on` the agent front for both, and `idempotent: false` until then.
- **Proved**: read from the code.

### BI3 — Low — Maintenance mode fails open when its state cannot be read
- **Where**: `crates/corlith-kernel/src/maintenance.rs:77-86` (`stored`), `:146-152` (`now`).
- **What happens**: (a) a process that has never read the state and gets an error from the database treats the site as not in maintenance; (b) an entry that is there but cannot be parsed is an error too, and with nothing known before it means "off" — for example servers of the old version during a deploy by a newer one that writes the entry differently, which is exactly when maintenance matters. After a first good read a failure keeps the last answer, as documented.
- **What to do**: an entry that is present and unreadable means "on"; a first read that fails should answer 503 as well (the site cannot serve much without its database anyway). Say in ARCHITECTURE which way it fails.
- **Proved**: read from the code.

### BI4 — Low — With `cache.sync_interval_ms = 0` every request queues behind one lock and one database read
- **Where**: `crates/corlith-kernel/src/maintenance.rs:131-156`, the arms at `:136-140`.
- **What happens**: `0` is a documented value of the setting ("checks the database on every read"). Then nothing is ever fresh, and a request that finds the lock taken waits for it (`(Err(_), _) => self.asking.lock().await`) instead of going by what is known. Every page request, API request and webhook of the process passes one at a time through a key/value read; one slow read holds all of them.
- **What to do**: with a zero interval read without the lock, or keep a small floor for this one question (the documented bound is one second at most, not zero at least).
- **Proved**: read from the code.

### BI5 — Low — No sign-in link for an account whose address was ever changed, and the guide does not say so
- **Where**: `crates/corlith-auth/src/account.rs:681` (link only with a confirmed address), `crates/corlith-auth/src/user.rs:786-806` (a changed address clears `email_verified_at`); `docs/guide/command-line.md:134`, `docs/guide/tool-commands.md:1699`.
- **What happens**: an administrator corrects somebody's address on the people page; from then on `corlith user sign-in-link` answers "Only an active account with a confirmed address…". Nothing confirms the address of an existing account (confirmation exists only for a sign-up), so the refusal is for good. The link does not use the address at all: the operator hands it over.
- **What to do**: drop the condition for this link (keep "active"), or give the operator a way to confirm an address; name the condition in the guide either way.
- **Proved**: read from the code.

### BI6 — Low — `--recovery` does not recover the second step, and the guide suggests it does
- **Where**: `docs/guide/command-line.md:134` ("for someone who lost their second step"); `crates/corlith-kernel/src/two_step.rs:184-197` (the link is no step-up), `:383-391` (replacing an authenticator asks for the password and a code).
- **What happens**: someone who lost their authenticator signs in with a recovery link and cannot replace it, since that asks for the code they do not have; at the next sign-in they are locked out again. For an account whose role requires a second step that was never set up, the link gives a whole session without the setup. What recovers is `user two-step-reset`, the line below in the guide.
- **What to do**: say in the guide and in the tool's summary what the link is for (one session, to look or to act where no step-up is asked) and point to `two-step-reset`.
- **Proved**: read from the code.

### BI7 — Low — A deploy imports files exported before the upgrade after it has installed the new version's modules
- **Where**: `crates/corlith-kernel/src/app.rs:1428-1438` (modules installed while the application is built, phase 2), `crates/corlith-kernel/src/deploy.rs:604-622` (phase 3: `ImportScope::Everything`), `docs/guide/self-hosting.md` (upgrade step 3: `corlith deploy ./config`).
- **What happens**: the import makes the store hold exactly the documents of `DIR` in every namespace the operator administers, which is all of them. Documents a module of the new version has just created at its installation (a content type, a text format, a menu) are not in a directory exported before the upgrade, so they are deleted, or the import is refused because something needs them and the deploy stops at "configuration" with maintenance on. The guide's upgrade steps lead straight into it.
- **What to do**: have the deploy name in its report the documents its import deleted that this same deploy installed, or keep them; at least say in the guide that the directory must come from an export made after the modules were installed.
- **Proved**: read from the order in the code; I did not look for a module that today creates such a document at installation, so this is a hazard of the order, not a demonstrated loss.

### BI8 — Low — `user.sessions` reads every live session of the site for one account
- **Where**: `crates/corlith-http/src/session.rs:464-500` (`stored_sessions`), `crates/corlith-kernel/src/tools/accounts.rs:484-494` (`user.sessions`: read, `user.administer`, every front).
- **What happens**: a session's row does not say whose it is outside its data, so each call reads and decodes all rows that have not run out, 500 at a time. The comment says "for an administrator's question, not for a page", but the tool is on the web API and the agent interface and can be asked again and again within the API's budget. It also asks no takeover rule: a limited user administrator lists the sessions of an administrator (keys that sign nobody in, and when each ends).
- **What to do**: command line only, or a bound and a cursor; decide whether listing follows the takeover rule that ending does.
- **Proved**: read from the code.

### BI9 — Low — `corlith doctor` is said to only read, and starts the site
- **Where**: `crates/corlith-cli/src/tool.rs:765-800`; `crates/corlith-kernel/src/app.rs:1428-1480`; `docs/ARCHITECTURE.md:3040` ("only reads"), `docs/guide/command-line.md:24`; the test `the_doctor_reports_and_changes_nothing` in `crates/corlith-cli/tests/operations_cli.rs`.
- **What happens**: with no migration pending the command builds the application, and that installs modules the site does not have yet (with their one-time steps recorded as done), revokes forbidden grants, queues follow-ups. A new version whose new module has no migration is installed by the check that was meant to come before the deploy, outside maintenance. The test proves only that migrations are not applied.
- **What to do**: say what it does, or give the check a way to build without installing; name the test for what it asserts.
- **Proved**: read from the code.

### BI10 — Low — What a deploy could refuse before it changes anything is refused after the migrations
- **Where**: `crates/corlith-cli/tool.rs:737-763` (`deploy`: only the flags are checked first), `crates/corlith-kernel/src/tools/operations.rs` (`DeployRun::plan`: `Documents::from_values`).
- **What happens**: a directory with a document whose name is malformed is found out in the plan, which runs after maintenance is on and the migrations are applied; the deploy is recorded as stopped at "configuration" and the site stays in maintenance for something that reading the directory would have shown.
- **What to do**: check the shape of the documents before the application is built.
- **Proved**: read from the code.

### Info
- **BI11** A sign-in with a link does not stamp `last_login_at` (`crates/corlith-auth/src/user.rs:1312` is the password's path only): `user show` goes on saying "Last signed in: never". The audit log has it.
- **BI12** `deploy::installed` (`crates/corlith-kernel/src/deploy.rs:373-390`) writes "done" records of one-time steps directly, not through the gate and without an audit record, although `state.rs` calls these entries decision-bearing and ARCHITECTURE says the gate alone writes the state. Harmless as used; the sentence is wider than the code.
- **BI13** `maintenance off` by any holder of the permission during a running deploy opens the half-changed site; the deploy neither notices nor says so (its end finds the maintenance not its own).
- **BI14** `--take-over` from a deploy that is in fact alive neutralises only its end: it goes on importing, running one-time steps (possibly beside the new one) and clearing caches. The guide says "check that it is gone"; the command cannot.
- **BI15** `state.set` commits under the authority lock (every authority-tagged cache entry forgotten, decision epoch moved) for entries no decision rests on, and writes and records also when the value is the one already held.
- **BI16** The default `robots.txt` (`crates/corlith-paths/src/robots.rs:10`) names `/reset-password` and not `/sign-in-link`. The page is `no-store`; consistency only.
- **BI17** A dry run of `role.grant` for `authenticated` without `--yes` is refused for the missing confirmation, although a dry run is not asked for confirmation elsewhere.

## What I checked and found right

**1. The one-time sign-in link**
- *Who makes one*: the gate itself refuses everyone but the command line's operator (`governance/accounts.rs:137-140`), besides the tool's `not_on` and its plan.
- *Twice, and two at once*: redemption runs under the gate's lock and deletes the token in its transaction; the second request finds none. The budgets (per link, per client) and a first look come before the lock, as for password resets, so bogus links never queue for it.
- *After blocking, a password change, ended sessions*: each deletes the tokens (`end_credentials`, `end_sessions`), and redemption looks at the account again. *A role that begins to require a second step, or an authenticator set up since*: refused at use unless issued for recovery, which both records say.
- *The secret*: stored as a digest; the audit records carry `recovery` and the expiry only; the access log writes paths without queries; the page and its redirects are `no-store` with `Referrer-Policy: no-referrer`; the frontend takes the query out of the address; the link is in the command's output (text and JSON) and nowhere else. A dry run makes and prints none.
- *The existing session*: whoever was signed in is signed out, a pending second step is forgotten, the session id is changed and the CSRF token rotated; the POST is under the CSRF check; it counts as no step-up.

**2. The dry run**
- One commit point (`GovernanceLock::commit`, for the record lock too) rolls back while the task-local is set. Every function a `Change` names takes one lock, writes through the lock's own handles (nested transactions are savepoints of it), and does its mail, cache and file work only after a release that succeeded. The cache invalidation and change hooks before the commit are in the transaction. No function spawns a task. Nothing retries on the rehearsal's error.
- The rehearsed call is the real one's (`role.create` passes the same `confirmed`); a function that finds nothing to change returns its own answer. The executor holds a dry run to the same front, permission, presence and step-up.
- Left behind: the CPU of a password hash for `user.create --dry-run`, nothing else.

**3. Account and role changes**: `user.assign_role`/`remove_role` go through `update_user_locked` with the page's constant (`ROLES_KEEP`), roles read under the lock; delete, block and role deletion are the pages' functions. Takeover rule, self-demotion, last administrator, step-up and the `user.update` record are the same. `user.end_sessions` asks the takeover rule.

**4. `state`, `config`, `log`**
- `state`: operator only, to read as to write, checked in the reads and again in `put`; keys, plugin data, the media record, maintenance, deploy and step records are refused, an unknown namespace too; what is open is named key by key and holds progress marks and a language choice.
- `config get/status/diff`: only what the invoker administers, secrets redacted for the operator too. `config set/delete`: the gate's one import with every check, the namespace's permission asked first, a secret refused, site-local and unregistered documents refused.
- `log`: the pages' permissions (`events.view`, `audit.view` with `admin.access`) and the audit log's own redaction, for one record as for a page; terminal output is escaped.

**5. Maintenance**: the language prefix is taken off before the check, so `/fr/login` stays open; HEAD and every method pass the same layer; plugin webhooks, plugins' public pages, previews, file addresses, sitemap and feeds answer 503; the whole web API and the agent interface pass `admit`, where a token is always refused and a session needs the permission; no alias or redirect can sit under `/login`; the page cache is inside the check and the 503 is `no-store`; a token cannot switch it (authority tools need a person). The operator always has the command line, and signing in with its second step and the link stay open.

**6. Deploy**: order as documented; maintenance before the migrations where the gate's tables allow; a build that fails after the begin is recorded as the deploy's failure; a second deploy is refused under the lock; a deploy taken over from changes neither record nor maintenance at its end; a person's maintenance outlives it; a step is recorded only once done, a new module's are recorded with its installation; confirmation is asked before anything begins. A kill at any point leaves "running" with maintenance on, which `--take-over` resolves, as documented. I found no difference between SQLite and the others in this code beyond the single writer.

**7. Lists extended in tests**: the `step_up_coverage` exemptions say what the code does (`state::put` refuses all but the operator first; `fail`/`record_failure` only call `end_deploy`); `authority_writers` gained the two raw link functions, called from the gate only; `scan.rs` describes `rehearse_change` honestly as writing and rolling back; the CLI list's new entries (`log follow`, `completion`, `POST /sign-in-link`) are not operations with a missing tool. `state.rs`'s source test counts uses per file and takes the namespaces on trust, but an unlisted key of a known namespace is refused by default, so the gap fails closed.

**Tests that prove less than they say**: `the_doctor_reports_and_changes_nothing` (BI9). No test redeems one link from two requests at once, and none takes over from a deploy that is still running; both are right by reading.

## What I did not check
- Backup and restore, pages and themes, the database, session and file-cleanup fixes (the second reviewer's).
- Anything by running: no test, no build, no site under load; PostgreSQL, MySQL and MariaDB behaviour is taken from the code and its comments.
- The Fluent parser of `corlith-i18n/src/exchange.rs`, `content.describe`/`content.sample` and `--filter` beyond their access checks; `jobs.run_due` beyond that it runs jobs as themselves; the frontend beyond the sign-in link page and its hook; browser tests.
- Whether any module of this release creates configuration documents at installation (BI7).

End of review 68

## Status of the findings (added by the author of the fixes)

"Fix written" means fix written, awaiting independent verification. BI10 was not so as reported; what
is behind it was. Tests are named with the finding's number unless said otherwise.

| Finding | Status | Where | Test |
|---|---|---|---|
| BI1 | Fix written. Whether the address is confirmed, whether there is a second step and whether a role requires one are given only to an invoker that the gate finds to hold `user.administer`; the others get `null`. Decided where the facts are read, so no other tool gets them either | `tools/site.rs` `account_facts`, `tools/accounts.rs` | admin `tools_session.rs` `bi1_…`: the tool and the pages, asked by the same person in the same session |
| BI2 | Fix written. One job waits per file and rendition, whoever queues it (an upload too); `queued` counts what was added. `idempotent: true` is so with that | `media.rs` `MediaDerive::queued` | cli `operator_tools.rs` `renditions_are_made_and_removed` |
| BI3 | Fix written. An entry that cannot be read is on, as a person's: no deploy turns it off. A process that knows nothing and gets no answer is on too. `/healthz` and signing in do not ask, an administrator's session goes on, and `maintenance off` removes what it cannot read | `maintenance.rs`, `governance/operations.rs` | `maintenance.rs` (unit), admin `maintenance.rs`, cli `operations_cli.rs`, each `bi3_…` |
| BI4 | Fix written. With an interval of zero every request asks for itself. Those that wait for a process's very first answer all go by it, however long it took | `maintenance.rs` `now`, `ask` | `maintenance.rs` (unit), two `bi4_…` |
| BI5 | Fix written. The account must be active, no more. Messages (en, fr), guide and ARCHITECTURE say so | `corlith-auth/src/account.rs` `issue_sign_in` | admin `sign_in_link.rs` `bi5_…` |
| BI6 | Corrected in the guide, the tool's summary and its option: one session, no step-up, the second step is asked again next time; `two-step-reset` is what recovers | `docs/guide/command-line.md`, `tools/accounts.rs` | admin `sign_in_link.rs` `bi6_…` holds the text to what happens |
| BI7 | Fix written. The import of a deploy keeps the documents that modules stored at their installation in the same deploy, or in one before it that did not end well, and names them in a warning. It stays an import: what the files have is imported as they have it, and the next import of the same files deletes the others. Not covered: a deploy that could not begin before the migrations (of the gate's own tables) and whose build then failed leaves no record, so the next one does not know | `deploy.rs`, `governance/mod.rs` `ImportScope::Keeping`, `app.rs` | kernel `deploy.rs`, two `bi7_…` |
| BI8 | Fix written. On the command line only; 100 000 sessions of the site are looked at, and the answer says when there are more; asked by who may end the sessions (the gate's own check) | `corlith-http/src/session.rs`, `governance/accounts.rs` `may_see_sessions`, `tools/site.rs` `account_sessions` | cli `operator_tools.rs` `bi8_…`, http `sessions.rs` `bi8_…` |
| BI9 | Fix written in part, the rest said. The command looks for modules not installed as it does for migrations, reports them and builds nothing. A build that writes nothing at all is no small change (follow-ups, the reference index, grants no role may hold, the ledger's adoption, the jobs' schedules), so ARCHITECTURE, the module and the guide say what a doctor's start does. The test is now `the_doctor_reports_and_applies_no_migration` | `app.rs` `waiting`, `corlith-cli/src/tool.rs` | cli `operations_cli.rs` `bi9_…` |
| BI10 | **Not so as reported**: the command reads the directory before it opens the database, and `Documents::from_dir` refuses a malformed name and invalid YAML there. A document of no namespace, or a site-local one, did get as far as the import. Fix written for those: refused before the application is built | `config_transfer.rs` `check_names`, `corlith-cli/src/tool.rs` | cli `operations_cli.rs` `bi10_…`, all four cases |
| BI11 | Fix written | `corlith-auth/src/account.rs` `redeem_sign_in` | in `bi5_…` |
| BI12 | Sentence corrected in ARCHITECTURE and in the function's documentation | `deploy.rs` `installed` | none (text) |
| BI13 | Notice written: a warning in the report, and the error of a deploy that stops says that maintenance is off. Turned off and on again meanwhile is not noticed; the audit log has both | `governance/operations.rs` `end_deploy`, `deploy.rs` | kernel `deploy.rs` `bi13_…` |
| BI14 | Open (ROADMAP): a check between two phases would be small, but not one that also holds for an import or a one-time step already running, which needs a lease that is renewed | | |
| BI15 | Fix written: the record lock, and nothing written or recorded for the value that is there | `state.rs` `put` | cli `operator_tools.rs` `bi15_…` |
| BI16 | Fix written, for sites that have not stored a `robots.txt` of their own | `corlith-paths/src/robots.rs` | `robots.rs` (unit) `robots_text` |
| BI17 | Fix written: the rehearsal of a grant is a confirmed one; every other refusal is the dry run's too | `tools/defs.rs` | cli `operator_tools.rs` `bi17_…` |

**What was run**, on SQLite only (Windows): the unit tests of `corlith-kernel` and its `deploy.rs`
and `media.rs`; `operations_cli.rs`, `operator_tools.rs` and `tools.rs` of `corlith-cli`;
`maintenance.rs`, `sign_in_link.rs` and `tools_session.rs` of `corlith-admin`; `sessions.rs` of
`corlith-http`; `authority_gate.rs`, `authority_writers.rs` and `step_up.rs`; everything of
`corlith-auth`, `corlith-paths` and `corlith-i18n`; clippy for the crates changed (without
`corlith-i18n`, of which only texts changed). Not run: PostgreSQL and MySQL/MariaDB, the other tests
of the kernel, the administration and the command line, the frontend.

**Each guard was taken out** (behind a switch in a temporary build, one switch at a time) and its
test failed; the second test of BI4 did not at first, and was corrected: the condition on
`user.administer` (BI1), the job's key (BI2), an unreadable entry taken for on and a first read that
fails (BI3), asking without the lock and going by the first answer (BI4), the condition on the
address put back (BI5), keeping what was installed, taking it over from the deploy before, leaving
it in a failed deploy's record and noting it when an installation fails half way (BI7), the takeover
rule, the bound and the absence on the web (BI8; the last without a switch), looking for modules
(BI9), the check of the names (BI10), the stamp (BI11), the notice (BI13), the comparison and the
record lock (BI15), the line of `robots.txt` (BI16), the confirmed rehearsal (BI17).

These fixes were written by an agent. The independent verification and a human review are outstanding.
