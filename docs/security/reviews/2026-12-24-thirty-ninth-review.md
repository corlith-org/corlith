# Thirty-ninth security review — 2026-12-24

**Nothing was executed.** No cargo, test, build or migration command was run, no branch or commit was checked out, and no file but this one was written. Everything below comes from reading `foundation` at `4257fad` with `git diff c94892d 4257fad`, `git show`, `git log`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the thirty-eighth review:

- `30656f2` (media: `corlith-media/src/files.rs`, `claim_while`, `verify_after_stop`; a targeted read).
- `81f14d9` (code and tests): `crates/corlith-tools` (`admit`, `Invoker::person_present`, `Invoker::planning`, the `Site` trait, `agent`, `render`), `corlith-kernel/src/tools/` (`mod.rs`, the new `site.rs` and `scan.rs`, `defs.rs`), the governance module (`Actor::for_request`, `is_unnarrowed_self`, `with_password`, `acting_for_request`, `request_actor`, `check_import`, `preview_import`, `api_tokens::create` and `revoke`, `two_step::own_account` and `require_second_factor`, the audit `form` column and migration `system/0007_audit_form`), `step_up.rs`, `api/auth.rs`, `api/mod.rs`, `api/handlers.rs`, `stages/items.rs`, `corlith-admin/src/config.rs`, `xtask`.
- `b7e5115`, `1e3a846`, `3758fe0`: records, test fixes, run records.

The author's description, the status table, code comments and commit messages were treated as claims from an interested party. Line numbers are at `4257fad`. Paths are relative to `crates/` unless they start with `docs/` or `xtask/`.

**Labels.** *Confirmed by reading*: the code path was followed in the source. *Latent*: no exploit in this tree, but one guard stands where the design says there are two, or the next slice inherits the gap.

Not read line by line: the roughly one hundred test files whose only change is `Actor::operator()` → `Actor::testing_operator()` and the like (judged by sampling `api_stages.rs` and `fourteenth_review.rs`), `corlith-admin/tests/*`, `corlith-media/tests/removals.rs`, the frontend changes, the catalogues, the command modules of `corlith-cli/src` through which the operator key is now passed, and `corlith-cli/tests/tools.rs` outside lines 690–770, 1177–1290, 1563–1880, 2082–2330 and 2934–2990.

---

## Summary

- **AE1 (the credential, not the route): closed for the case reported.** `admit` refuses a token every destructive or authority-changing tool on every front (`tools/src/lib.rs:558`), and `callable` is the same function. A request that sends both a bearer token and a session cookie is a token request (`kernel/src/api/auth.rs:105`: the `Authorization` header is read first and returns). The rule is written as "not a token", not as "a session or the operator" (AF3, latent).
- **AE2 (a narrowed actor is not its account): closed at the rules listed.** Residuals in AF7.
- **AE3 and AE4 (what a body is handed): closed by type for the database and the gate.** The fields of `Reads` and `Writes` are private to `tools/site.rs`, so no body in `defs.rs` or anywhere else can reach the context through them, and no global context exists. What "reads only" means is narrower than the records say (AF6).
- **AE5 (the second factor): closed for the paths reported, no lock-out found.** The proof is not tied to an account or a request (AF4, latent).
- **AE6 (one constructor): closed for attribution.** The task-local actor is a second source of "who acts" that the executor's binding does not cover (AF5, latent).
- **AE8 (the stored form): the fix introduces a regression in tamper evidence** (AF1, Medium): a record stored as the first form no longer has its `token` and `front` columns checked against that form, so both can be written into such a record without breaking the chain. The "newer version" report also softens and cuts short the alarm for a row whose `form` an attacker sets (AF2).
- **AE7, AE9, AE10:** as described, with the limits in AF8 and AF10.
- **Rules:** clean (AF11).

**Counts:** 0 High, 1 Medium (AF1), 7 Low (AF2–AF8), 3 Info (AF9–AF11).

---

## What was checked and found as claimed

- **Which credential wins.** `authenticate` (`kernel/src/api/auth.rs:98`–`:197`) takes the bearer token when an `Authorization` header is present and never looks at the session in that branch: `Bearer::Token`, `session: None`, `stepped_up: false`. A malformed or repeated header is refused, not ignored. Without the header, a state-changing request of a signed-in principal with no session object is refused as a CSRF failure (`:163`–`:166`), so no authenticated caller reaches a `POST` tool route with an unstated origin today.
- **The command line.** `Invoker::operator` needs the key; its actor's bearer is unstated, which `person_present` counts as present. That is the stated design ("the command line keeps `--yes`"). An agent with a shell is the operator; the record does not claim otherwise.
- **`callable`.** `Registry::callable` calls `admit` with a confirmed call, so the web list, the agent list and the executor agree on the token rule.
- **Token scope at use.** `effective_principal` resolves the owner's permissions on every request and intersects them with the scope; `for_request` sets the ceiling to that set for a token (`governance/mod.rs:1320`–`:1333`), and the gate intersects the ceiling again with what the account holds under its lock (`narrowed`, `:1528`). A permission the owner gains after a scoped token was minted is not gained by the token; one the owner loses is lost by the token on the next request. An unscoped token follows its owner (every declared permission for an administrator, never the administrator flag), which is what `docs/guide/web-api.md:60`–`:71` says.
- **Minting.** `api_tokens::create` is behind `require_step_up` (`governance/api_tokens.rs:271`), so no token mints anything today. The two new checks (`:314`, `:325`) are right: a narrowed actor's authority is never `Full`, so `authority.holds` is the ceiling.
- **Revocation.** `revoke` (`:451`–`:452`) lets a narrowed actor revoke exactly the token in its own origin. `DELETE` of the current token through the API still works for any scope.
- **The self-refusals keep asking the account.** Blocking, deleting and demoting oneself (`governance/mod.rs:2865`–`:2876`, `:2984`, `:3078`, `:3518`) use `user_id`, so a narrowed actor is refused them as its owner would be.
- **The second factor's callers.** `require_second_factor` is called by `import_config`, `preview_import` and five plugin functions, each of which calls its own password step-up first and passes the returned actor on (`governance/plugins.rs:482`, `:530`, `:627`, `:802`, `:1123`). The admin import and its preview build the actor in one helper (`admin/src/config.rs:162`–`:186`). No account: passes (the operator, the system, the installer). A stepped-up session: passes. A session with an authenticator and no step-up: refused with or without the password, as before. No legitimate path was found locked out, and none that passes with neither proof.
- **`PasswordConfirmed` construction.** A tuple struct with a private field in `kernel/src/step_up.rs:37`; the only constructor is in `confirm_password` (`:68`). No `Default`, no `Deserialize`; nothing stores it in a session.
- **The dry run's report.** `ImportSummary` has `created`, `updated`, `deleted` and `warnings` only (`corlith-entity/src/config.rs:165`). A stored secret document sent with a value is always in `updated` (`governance/mod.rs:3857`–`:3862`); the warnings come from subtype documents, which are not secrets. No remaining difference in output was found between a matching and a non-matching secret. The comparison itself still runs (`diff_dir` after `restore_secrets`) and its result is overwritten; the timing difference is one JSON equality inside a call that takes the gate's lock and writes a staging directory, and the caller has already given a password or a code.
- **API handlers.** No handler in `kernel/src/api/` builds an actor but `revoke_current_token`, through `Caller::actor` (`api/handlers.rs:399`). The gate's middleware wraps every route of the API router (`api/mod.rs:283`, `:378`–`:380`). The content handlers act on the narrowed principal, as before; nothing they do was narrowed further by this change.
- **Documented API use.** No documented use now fails. What changed for a token is a status: `config.import`, with `confirm=true` or `dry_run=true`, and `user.block` answer `403` where they answered `422` (step-up). Neither guide documented the `422` as a way in; `docs/guide/agents.md:181`–`:187` says the token is refused.
- **`timeout_at(lapses_at)` with a deadline already past.** The branch before it stops the deletion when the tick is at or past `lapses_at` (`media/src/files.rs`, the arm above `:2184`), so a renewal is only started before the deadline; if the task was woken late, `timeout_at` polls once and reports the timeout, which is treated as the stop. Safe in both cases.
- **The marker.** 128 bits from `SysRng`, hex-encoded (`tools/src/agent.rs:97`–`:104`).

---

## Findings

### AF1 (Medium; confirmed by reading). The stored form is believed over the columns: a token or a front can be written into any first-form record

Before this pass the form of a record's hash was derived from its columns at verification: a record with a token or a front had to hash in the second form. The thirty-eighth review relied on that ("adding a token to a first-form record is detected the same way").

Now `verify_on` takes the stored `form` when it names a form this version knows and hashes in it, without comparing it with the columns (`kernel/src/governance/audit.rs:721`–`:738`). `hash_as(FORM_V1)` does not include `token` or `front` whatever they hold (`:250`–`:277`). Every record this version writes without a token or a front stores `form = 'corlith-audit-v1'` (`:379`, `:403`).

Attack. Someone with the database credentials drops the append-only triggers (as the new test does) and runs one statement: `UPDATE audit_log SET token = '<id of a colleague's API token>', front = 'agent' WHERE id = '<a role grant made in the admin>'`. The record's stored form is still the first, its hash is recomputed without the two columns, it matches, the next record's `prev_hash` matches, the head is unchanged. `corlith audit verify` reports the chain intact, and the head noted outside the database agrees. The audit log, its export and `AuditEntry` now attribute a change to a token that did not make it. For records written before the migration (`form` empty) the attacker sets `form` to the first form's name in the same statement. Stripping a token from a second-form record is still detected; the regression is in the other direction, on every record that carried neither.

The test `ae8_stripping_or_altering_the_token_or_front_breaks_the_chain` alters only a record that was written with a token.

Fix at the invariant: a record's columns decide which forms are valid for it. In `verify_on`, a stored form this version knows must equal `content.derived_form()`; otherwise the record "was changed after it was written". Better, for the next form: hash every column always, the form's name included, so no column's coverage depends on another column. Test: write a record without a token, set `token`, then `front`, then both, with `form` left, set to the first form and emptied; each must break the chain at that record.

### AF2 (Low; confirmed by reading). An unknown form is taken at its word, and verification stops there

The `form` column is not a field of the hash; it only selects how the hash is computed. A row whose `form` is set to any unknown text is reported as "written by a newer version of Corlith … verify the chain with that version", and `verify_on` returns (`audit.rs:723`–`:735`). The report is not intact, so the command still fails: the alarm fires. Two things are lost:

- The wording tells the operator the cause is benign. On a site that has only ever run this version there is no newer version to verify with; the sentence should not be offered without that caveat.
- Nothing after that record is examined: later records that were changed, removed or inserted are not reported, and no head is given. One `UPDATE` of one column turns "record 4 120 was changed" for a rewritten tail into an upgrade notice at the first rewritten record.

Nothing bounds the claim. It cannot be bounded to the tail by form alone (a newer version would still write older forms for records they fit), but it can be corroborated: a database a newer version ran against carries migration steps this binary does not know.

Fix at the invariant: report it as a failure that is either a newer version's record or an altered one, and say which evidence distinguishes them (an applied migration this version does not know: check it and say so in the report); continue past the record checking what needs no form — sequence and `prev_hash` linkage against the stored hashes — and report the count of unvouched records and any break found after them.

### AF3 (Low, latent; confirmed by reading). `person_present` is "not a token", so every origin nobody thought of is a person

`kernel/src/tools/mod.rs:147`–`:149`: `self.actor.origin().bearer != Bearer::Token`. `Bearer::Unstated` (the default, "an actor that states nothing") and `Bearer::Unattended` ("no one is present", by its own documentation at `governance/mod.rs:1219`) both count as a person. The enum's documentation states the opposite principle: a path that forgets its origin "is refused rather than exempt".

Nothing reaches it today: `Invoker::caller` is the only non-test constructor beside `operator`, an authenticated web caller without a session cannot `POST`, and an anonymous one holds no permission. The scenario is the next front: a job, a schedule, the assistant or a plugin host call that runs a tool builds an invoker from `Actor::unattended(account)` or an actor with a default origin, and a destructive, non-authority tool runs for it with `confirmed: true` set by the caller's own code — the case AE1 was written to end, by another door. No test runs a destructive fake as an unattended or unstated invoker.

Fix at the invariant: an allow-list. A person is present when the actor is the operator's, or its bearer is `Session` and its account is signed in; everything else is not. Add the unattended and unstated invokers to `a_token_is_refused_what_destroys_or_changes_authority_on_every_front`.

### AF4 (Low, latent; confirmed by reading). The password proof names neither whose password nor when

`PasswordConfirmed` is `Copy` and carries nothing (`kernel/src/step_up.rs:36`–`:37`). `confirm_password(ctx, user, password)` returns it; `Actor::with_password(self, _proof)` accepts it for any actor (`governance/mod.rs:1449`–`:1452`). So the type proves "some password was confirmed at some time in this process", not "this actor's account gave its password in this request". The three current callers confirm the acting account's own password immediately before use, so nothing is wrong today.

Failure scenario. A handler takes an account id from a form (a "confirm as" field, a reset flow) and confirms that account's password, or keeps a proof in a struct across requests; the actor it marks is the signed-in session's. The gate reads `gave_password()` and passes. Neither the type nor a test would notice.

Fix at the invariant: the proof carries the account and the instant; `with_password` sets the flag only when the proof's account is the actor's and the proof is seconds old, and the type is neither `Copy` nor `Clone` (one proof, one actor).

### AF5 (Low, latent; confirmed by reading). The request's actor in a task-local is not the executor's bound actor, and its fallback is the unnarrowed account

`request_actor` (`governance/mod.rs:1603`–`:1612`) returns the task-local actor set by the API's gate, or `Actor::principal(principal)` when there is none or it is another account's.

1. **It is not bound.** The executor binds the invoker's actor to the tool's definition and, for a plan, to reading. The task-local actor is the request's, with its ceiling and without either binding. The day a `Reads` or `Writes` method reaches a service that records with `request_actor` (stage moves are the first candidate when content tools are ported), a plan, a dry run or a `read` tool records through it: `refuse_read_only` is asked of an actor that is not bound. It would also be recorded with source `api` on the agent front.
2. **The fallback widens.** Outside the scope — a spawned task (task-locals do not cross `tokio::spawn`), a job, a deferred event — the result is the account's actor with no ceiling, no token and no origin. Today it is used only to write a record, so the consequence is attribution: such a move is recorded as the account alone, which is the state AE6 reported. If the result is ever used for an authority decision, the fallback is the owner's whole authority.
3. **The tripwire** (`kernel/tests/thirty_eighth_review.rs:543`–`:567`) looks for the text `Actor::principal(` and `Actor::user(`. `Actor::unattended(` is public, passes every step-up by design, and is not looked for; nor is an import alias.

Fix at the invariant: one source of the acting actor. The executor runs each half inside a scope that replaces the request's actor with the bound one (or `request_actor` is unreachable from the handles by construction, with a scan of `site.rs`); the fallback for a principal that carries a token's narrowed permissions is narrowed to them; the tripwire adds `Actor::unattended(` outside the job and schedule modules that use it.

### AF6 (Low; confirmed by reading). "Reads only, by construction" is true of the database and the gate; the trusted file is now `site.rs`

What holds: a body cannot name the context, and `Reads` has no method that changes a row. What the records say beyond that does not hold:

- **`Reads::preview_import` writes to disk and takes the gate's lock** (`kernel/src/tools/site.rs:98`–`:103` → `governance/mod.rs:3829`). `check_import` restores the stored secrets into the documents and then stages them (`:3818`–`:3819`; `config_transfer.rs:615`–`:628`): every dry run writes the configuration, stored secrets included, as files in a temporary directory, removed when the value is dropped (not on a crash), and holds the gate's lock — which every authority change on the site waits for — while it compares. A plan is where this now happens. It is reachable only past the second factor, which is why this is Low. Fix: the preview compares in memory; nothing secret is staged for a report.
- **The guarantee is each method of `Reads`, by review.** The purity test covers the registered tools' plans; nothing holds `site.rs` itself. A method added to `Reads` that calls a service which warms, records or enqueues is a write from a plan that compiles. The scan looks at `defs.rs`; the file that decides is the other one. Fix: a scan of `impl Reads` that fails on any call into a gate function that is held, a `run_*_action`, a store's write, or the lock — and the ROADMAP item for package tools should say the handle's methods, not the body, are what review owns.
- **The scan of `defs.rs` is weaker than its description** (`kernel/src/tools/scan.rs`). It checks identifiers only inside functions (`:38`–`:41`): a closure in a `const` or `static`, and anything at module level, is not looked at. It matches names, so `use crate::governance::Actor as A;` at the top of the file and `A::user(id)` in a body pass (`user` is not in the list). It reads one file (`include_str!("defs.rs")`, `:93`): a tool implemented in a second file of the module, or in any other kernel module, and registered from `defs.rs` is not scanned. None of this breaks the type property — a body still has no context to call anything with — so the scan is a second line with holes, and ARCHITECTURE should describe it as that.
- **The handles can be had without the executor.** `corlith_tools::Site` is a public trait implemented for `AppContext`, and `Writes` is exported: any code holding a context and an invoker calls `ctx.writes(&invoker).create_user(..)` with no `admit` and no binding. Outside tests only the operator's invoker can be built outside the kernel, and it has full authority anyway; inside the kernel it is a way around the one executor. Make `reads` and `writes` callable by the registry alone (a sealed argument), or keep the implementation private to the tools module.

### AF7 (Low, latent; confirmed by reading). AE2: what is not converted, not tested, or not bounded

- **Not tested alone.** The enrolment-credentials rule (`governance/mod.rs:2896`) is never reached in the tests: the takeover rule refuses the same call first. The revocation rule (`api_tokens.rs:451`) has no test with a narrowed actor: none tries to revoke a sibling token of its owner. The two self-demotion changes (`:2871`, `:3517`) are asserted only as `is_err()`, which the limited-actor rules satisfy without them. Reverting any of these four alone leaves every test passing.
- **A minted token outlives the token that minted it.** A narrowed actor mints a scoped token within its ceiling with any expiry up to the maximum, and revoking or expiring the parent does not end the child. The day an approved token may pass the step-up, a leaked token with `api.tokens.own` in scope makes itself a successor before it is revoked. Fix: a token minted by a narrowed actor expires no later than its parent and is revoked with it (record the parent), or a narrowed actor mints nothing.
- **Not converted, and why each does or does not matter.** `paths/changes.rs:583` (`check_new_targets`) builds the account's whole view from `user_id` to decide which items a menu may link: a narrowed actor is checked against what its owner may see, not its scope — an oracle bounded by the owner's view, live when menus are a tool. `two_step::step_up` and `confirm` (`governance/two_step.rs:196`–`:220`, `:294`–`:320`) spend the owner's password and code budgets, and a pending setup can be voided by wrong codes, before `own_account` refuses the narrowed actor; each needs the owner's password first. The lock-out and last-administrator checks (`governance/mod.rs:2880`, `:3202`, `:3452`) ask the account, which is right.

### AF8 (Low; confirmed by reading, store behaviour not determined). Media: the look-again is one look, timed from a claim end the process may have wrong, and kept in memory

- **One look.** `verify_after_stop` returns for good the first time no row names the object (`media/src/files.rs:2238`). A late deletion matters only if a writer puts an object there later; if no writer has done so by the first look, a lease after the claim's end, the look ends and a landing after it is not found. The ROADMAP says "a landing after the last look is not caught"; the code comment and ARCHITECTURE read as if the key were watched.
- **The claim's end may be later than the process thinks.** A renewal that timed out here may have been applied by the database. The claim then ends up to three quarters of a lease later than `renewed_at + lease`, and the look comes a quarter lease after the real end, not a lease. Safe for the claim (it is longer), weaker for the look.
- **Lost on restart.** A database or store that stops answering is the situation in which an operator restarts the process. The pending look is dropped, and so is anything already found and not yet taken by a removal run (`:1956`); the error log line is the only durable trace, and only if the look had happened. Consequence: an original removed by a late deletion is discovered when a visitor's request for it fails. `RemovalReport::lost` is read by nothing but a log line.
- **Not counted.** Each stopped deletion, including every one refused at the cap, spawns a look that lives at least two leases and up to the hour's limit beyond. The cap bounds running deletions, not these tasks; the rate of the removal job bounds them in practice.

Fix: the durable column the ROADMAP already names, written at the stop, read by the removal job; the look repeated until the hour's limit rather than ended at the first empty answer.

### AF9 (Info; confirmed by reading). Two assertions left the changed tests

In cli `a_destructive_tool_needs_confirmation_and_authority_needs_step_up`: (1) the unconfirmed call is no longer made through the HTTP route (it was `POST /api/v1/tools/config.import` → `422` on `confirm`); it is made with `tools::run` and a session invoker a helper builds, so the route's mapping of a missing confirmation is not exercised for any caller; (2) `assert_eq!(envelope(error), api.json())`, which held the command line's refusal and the web API's to the same envelope for the same caller, is gone. Neither is a weakened expectation of the gate; both are lost coverage of the fronts. No test sends a destructive tool through the real web route as a signed-in session with a CSRF token — the one path the records now describe as open.

### AF10 (Info; confirmed by reading). AE9 and AE10: limits

- `cargo xtask release-features` inspects `-p corlith-cli` with default features on the host target (`xtask/src/main.rs:903`–`:935`), and matches crates whose name starts with `corlith`. A release built with `--features` or `--all-features`, or another binary target, is outside it. It is not a CI step (admitted).
- `nonce` falls back to the thread generator without a log line if the system generator fails (`tools/src/agent.rs:100`–`:102`); both are cryptographic. The test's last assertion is a search for the text `SysRng` in the function's source.
- `Actor::operator` is held by the key; an embedding host's first caller of `claim()` holds it (documented).

### AF11 (Info). Rules

Added lines of `crates/*/src`, `xtask/src`, `docs` and `frontend/src` were searched. No `unsafe`. Every `expect` and `panic!` is in a test module or in `scan.rs`, which is `#[cfg(test)]`. No TODO, FIXME, `todo!` or `dbg!`. No prohibited product word, no other system's name, no vendor's name or format.

---

## Tests that do not prove their claim

The author reverted the kernel guards of AE2, AE5, AE6 and AE8 in one build. Reading each of the ten tests of `thirty_eighth_review.rs` against a build with only its own guard reverted:

| Test | Its own guard | Alone, it would |
|---|---|---|
| `ae2_a_narrowed_actor_mints_nothing_wider_than_itself` | the two checks in `create` | Fail: each check has its own assertion (the unscoped mint, the scope past the ceiling) |
| `ae2_a_narrowed_actor_is_not_its_owner_for_the_takeover_rule` | `guard_account` | Fail on the password and the address. Its "nor may it demote" assertion is `is_err()` and proves nothing about the self-demotion change; the enrolment rule is not reached |
| `ae2_a_narrowed_actor_changes_no_two_step_setting_of_its_owner` | `own_account` | Fail |
| `ae2_a_ceiling_makes_an_actor_never_its_whole_account` | `is_unnarrowed_self` | Fail (it is the function's unit test) |
| `ae5_a_session_that_gave_no_password_imports_nothing` | `gave_password` in `require_second_factor` | Fail |
| `ae5_a_dry_run_import_asks_what_the_import_asks` | the second factor in `preview_import` | Fail (the token and the unstated actor would report) |
| `ae5_a_dry_run_compares_no_secret` | the `given` loop | Fail |
| `ae8_stripping_or_altering_the_token_or_front_breaks_the_chain` | the unknown-form branch | Fail at its last third only. Everything before it passes on `c94892d` too (it closes a test gap, not a code gap). It never adds a token to a record written without one (AF1) |
| `ae6_no_other_constructor_builds_a_requests_actor` | none (a text search) | Pass under every mutation, as the author says; misses `Actor::unattended(` and aliases (AF5) |
| `ae6_a_tokens_request_actor_carries_its_token_and_scope` | `for_request` | Fail if the narrowing is removed. It is not tied to `acting_for_request`; `api_stages::ae6_a_tokens_stage_move_names_the_token` is, and would fail alone |

Other gaps:

| Claim | Test | What it would still pass |
|---|---|---|
| A stored form is checked against the record | none | AF1 |
| No one but a session or the operator is a person | `a_token_is_refused_…` (unit and cli) | An unattended or unstated invoker running the destructive fake (AF3) |
| A narrowed actor revokes only its own token | none | Revoking a sibling token |
| A plan changes nothing | `every_tools_plan_changes_nothing` | A file written, a cache outside the database, a lock held; the staging directory of a dry-run import (AF6). It compares the database only |
| The scans find what they look for | the planted samples | A closure in a `const`, an alias, a second file (AF6) |
| A session confirms on the web API | cli `ae1_…` | The session is an invoker built in the test, not a request with a cookie and a CSRF token (AF9) |
| The look-again finds a late deletion | `ae7_a_late_deletion_landing_on_a_fresh_rendition_is_found_and_reported` | A landing after the first look; a restart (AF8). Judged by name: the test file was not read |

**Existing tests changed "toward the stronger behaviour".** Read: cli `a_destructive_tool_needs_confirmation_and_authority_needs_step_up` (stronger for the token; two front assertions lost, AF9), `ad1_a_scoped_tokens_dry_run_import_learns_nothing_past_its_scope` (`403` for `422`; the scope's narrowing is still shown with the approved invoker, with an owner counterpart), `ad2_a_token_never_passes_the_imports_second_factor_whatever_a_tool_says` (stronger: the bare session moved from the passing list to the refused one; its token loop still asserts `is_err()` with no kind), `ad1_the_gate_holds_every_write_to_the_callers_scope` (stronger, though `key.starts_with("grants")` makes the `roles` arm accept a `grants` error), tools unit `the_agent_front_is_offered_nothing_destructive_or_authority_changing` (one assertion removed, replaced by the new test), kernel `fourteenth_review::e6_…` (adds the proof; expectation unchanged). None weakens what the gate must refuse. The admin `config.rs` tests were not read.

---

## Record accuracy

- **ARCHITECTURE "Tools", "A plan gets a view that reads only (… no service that writes) … so a write from a plan — and so from a dry run — does not compile".** True of rows and of the gate. `Reads::preview_import` takes the gate's lock and writes a staging directory holding stored secrets (AF6). Say what the property covers.
- **ARCHITECTURE, threat table, "Which credential acted … The token and the front are inside the record's hash".** Inside the hash of a record written with one of them. For a record written with neither, both columns are outside the hash once `form` is stored (AF1).
- **ARCHITECTURE and `audit.rs`, "says the record was written by a newer version rather than that it was changed".** It says so of any text in `form` it does not know, which whoever can write the row chooses (AF2). `docs/guide/self-hosting.md` and `command-line.md` repeat it.
- **ARCHITECTURE, "only for an invoker a person is present for (`Invoker::person_present`: a session or the command line, never an API token)".** The code implements the last clause only (AF3).
- **ARCHITECTURE, "A tripwire fails a server source outside the gate's module that builds an account's actor any other way".** Two spellings of two constructors (AF5).
- **ARCHITECTURE, "A syntax-tree scan of `tools/defs.rs` fails a body that names the context, the database, the gate's module or lock, or an actor".** A function body in that file, by those names (AF6).
- **`step_up.rs`, "Proof that the acting account's password was confirmed in this request".** Proof that a password was confirmed (AF4).
- **Status table, AE3: "a write from a plan does not compile".** As the first item.
- **Status table, AE7, and `files.rs`: "the key is looked at again".** Once, unless a writer holds it at that moment (AF8). The ROADMAP's item (c) is accurate.
- **Status table, mutations.** Accurately states that the four kernel guards were reverted together and that AE3, AE4 and AE9 were not mutated.
- **ROADMAP Phase 3, "addressed … awaiting independent verification".** Accurate. Open item (e) of the thirty-seventh review's remains is accurate about what the purity test compares.
- **`docs/guide/agents.md`.** Accurate as written, including that a signed-in person may confirm a destructive tool on the web API.

---

## What could not be determined by reading

- Whether the tests pass on any database, and whether each recorded mutation fails as the table says.
- Whether dropping the gate's lock in `preview_import` rolls its transaction back on every backend with nothing written (assumed from the comment), and whether `lock_with_current_plugins` itself writes while synchronising plugin state.
- Whether `tempfile` places the staging directory with permissions that keep other local users out on each platform, and how long a crash leaves it.
- Whether `hold.of_object()` in `missing_after_stop` matches exactly the rows that name the object, and how each store answers `exists` for an object being written.
- Whether a storage key can be given to a new writer after a removal's claim lapses (carried from the thirty-eighth review).
- Whether release artifacts are built by the invocation the check inspects.
- How the admin's audit page and export present a record whose `token` was written after the fact (AF1), and whether the browser test of the import preview passes (the author did not run it).
- Whether `at` in `claim_while`'s timer arm is the scheduled tick or the time of waking; the conclusion on `timeout_at` holds for both.

---

## Verdict

**Go with conditions** for adding this tree to the main branch.

The Medium of the thirty-eighth review is closed where it was reported, the two structural findings (AE3, AE4) are closed by type rather than by test, and no path was found by which a web or agent caller changes authority or destroys anything with any credential. One fix in this pass made something worse than it was: AF1.

Conditions, before the main branch:

1. **AF1:** the verifier holds a stored, known form to the record's columns; a test adds a token and a front to a record written without them and expects the break. It is a few lines, and without it the audit log's attribution columns are unauthenticated for most records.
2. **AF2, the wording and the stop:** the report does not assert a newer version on the row's word, and the records correct the sentences listed under "Record accuracy".
3. **AF3:** `person_present` as an allow-list, with the unattended and unstated invokers in the test. Also a few lines.
4. **Records:** the other corrections under "Record accuracy".

Before the next slice ports any tool:

5. **AF5:** one source of the acting actor for a tool's body (the task-local replaced by the bound actor inside the executor), and `Actor::unattended(` in the tripwire.
6. **AF4:** the password proof bound to its account and its moment.
7. **AF6:** the preview without a staging directory; a scan or seal on `site.rs` and on `Site::reads`/`writes`.
8. **AF7, AF8, AF9** and the test gaps in the table.

---

## For the human reviewer

Eight places to read yourself, and the question to ask at each.

1. `crates/corlith-kernel/src/governance/audit.rs:230`–`:277` and `:719`–`:748`. *A record was written without a token; its `form` column says "first form". Someone writes a token id into its `token` column. Which line notices? Which line used to?*
2. The same lines, `:723`–`:735`. *The `form` column is outside the hash. If it holds a word this version does not know, should the tool tell the operator "a newer version wrote this" — and should it stop looking at the rest of the chain?*
3. `crates/corlith-kernel/src/tools/mod.rs:147`–`:149` beside `crates/corlith-kernel/src/governance/mod.rs:1207`–`:1222`. *"A person is present" is implemented as "not a token". Is a job a person? Is an actor that states nothing? Should this be a list of who is, rather than of who is not?*
4. `crates/corlith-kernel/src/step_up.rs:32`–`:37` and `crates/corlith-kernel/src/governance/mod.rs:1445`–`:1452`. *The proof is an empty value that can be copied. What ties it to the account the actor acts for, and to this request?*
5. `crates/corlith-kernel/src/governance/mod.rs:1584`–`:1612` beside `crates/corlith-tools/src/lib.rs:650`–`:665`. *The executor binds an actor to the tool's definition; the API's gate puts another actor in a task-local. If a service called from a tool asks the task-local, which restrictions does it get? And what does the fallback return for a token's principal?*
6. `crates/corlith-kernel/src/tools/site.rs`, every method of `Reads` (`:55`–`:152`), with `crates/corlith-kernel/src/governance/mod.rs:3785`–`:3868` and `crates/corlith-kernel/src/config_transfer.rs:615`–`:628` open. *This file is now where "a plan cannot write" is decided. Does any method here change something outside the database — and what holds the next method added to it?*
7. `crates/corlith-kernel/src/governance/api_tokens.rs:270`–`:330` and `:445`–`:460`. *A token that may one day pass the step-up mints a successor inside its scope. When the first is revoked, what happens to the second?*
8. `crates/corlith-media/src/files.rs:2221`–`:2265`. *The key is looked at once, a lease after the claim's end as this process believes it, and the answer is kept in memory. What does an operator learn if the process was restarted in between — which is what one does when the database hangs?*

**Closing judgement.** This first tool-surface slice has reached the point where what remains can be carried as recorded open items into the next slice, once AF1 and AF3 are fixed; neither is structural, both are a handful of lines with a test. The structure the last two reviews asked for is now there: one decision in `admit`, the credential rather than the route, a ceiling that travels on the actor, and bodies that are handed typed handles instead of the site. The remaining findings are about the edges of that structure — which file is trusted (`site.rs`), how many places say who is acting (`request_actor`), what a proof value proves — and each can be fixed without moving it. The one thing that should not be carried forward silently is the pattern AF1 shows: a fix for an Info finding changed what a security check trusts, and its test was written for the case that still worked; the next slice's fix passes need the mutation and the "other direction" test for every guard they touch, one guard per build.

## Status of the findings after the fix pass

Written, awaiting independent verification. Commits `591de4d` and `ac86bb8`.

| Finding | Fix | Exploit test, failing before the fix | Mutations, one guard per build (SQLite) |
|---|---|---|---|
| AF1 | A stored first- or second-form name must be the one the record's token and front allow. Every new record is written in a third form that hashes the token, the front and the form's own name whatever they hold. Older forms still verify. | `af1_a_token_or_front_written_into_a_record_without_them_breaks_the_chain`; `af1_every_form_holds_its_token_and_front_in_every_direction` (strip, alter and add, in each form and with no stored form) | Guard removed; the derived form written instead of the third; the third form not hashing token and front. Each failed a test. |
| AF2 | An unknown form is a break at that record, and the records after it are still checked. A newer version is named only when the unknown records are the chain's last and the ledger holds a migration this version does not know. | `af2_an_unknown_form_is_a_break_and_the_records_after_it_are_still_checked` | The early stop restored; the migration evidence ignored; the "known forms follow" flag ignored. Each failed. |
| AF3 | A person is present only for the operator, or for a session whose account is the actor's own. The match has no wildcard arm. | `a_person_is_present_only_for_a_session_or_the_operator`; `ae1_…on_every_front` extended to unattended and unstated callers | The earlier guard is the mutation; both tests failed. |

AF4 to AF9 are recorded in the roadmap's open items as work for before the next tool slice.
The mutations ran on SQLite only; the fixed code's suites passed on PostgreSQL, MySQL,
MariaDB and SQLite.

## Status of AF4 to AF9 after the second fix pass

Written, awaiting independent verification (2026-12-25). Each exploit test was run against the
unfixed code first and failed there, except where the table says it is coverage of code that
was already right. Mutations: each guard was reverted alone, in a build of its own, and its test
run (SQLite).

| Finding | Fix | Exploit test, failing before the fix | Mutation, one guard per build |
|---|---|---|---|
| AF4 | `PasswordConfirmed` names its account and its moment on the kernel's clock and is neither `Copy` nor `Clone`; `Actor::with_password` refuses a proof of another account; the actor keeps it in one slot its copies share, and `require_second_factor` uses it up, accepting it only within `step_up::PROOF_LIFETIME` (thirty seconds) | kernel `thirty_ninth_review.rs`: `af4_a_password_proof_is_refused_for_another_account` (failed: the import passed with another account's password); `af4_a_password_proof_is_used_once_and_expires` (new API) | the account check removed; the lifetime check removed; the proof copied instead of taken (and made `Clone`). Each failed its test |
| AF5 | Each half of a tool runs with its bound actor as the request's (`corlith_tools::Site::acting`, the kernel's runs it in `acting_for_request`); the admin's state-changing requests set the request's actor too (`principal::acting_layer`); outside every scope `request_actor` returns a detached actor (`Actor::detached`: source `unattended`, held to the principal's permissions, bound never to change authority), never the whole account; the schedule runner records its moves as its own records are, and a cancellation caused by an unpublishing as detached; the AE6 tripwire names `Actor::unattended`, matches a constructor named as a value, and refuses a renamed `Actor` or gate module | kernel unit `governance::tests::no_request_actor_falls_back_to_the_whole_account`; tools unit tests (each half notes whether it ran in its own scope); tripwire `ae6_no_other_constructor_builds_a_requests_actor` (it found `Actor::user` named as a value in `editorial/schedule.rs`, which the earlier spelling missed) | `request_actor` falling back to `Actor::principal` again: failed |
| AF6 | `preview_import` reads the actor's authority and the store as they are, takes no lock of the gate's, and compares in memory (`ConfigStore::diff_values`); the import itself imports from memory too (`import_values_deferred`), so no staging directory exists any more; `Site::reads`/`writes` take a `corlith_tools::Admitted` only the executor makes; every method of `Reads` is listed with what it touches in `tools/scan.rs` (`READS`) and scanned for calls that write, lock, record, enqueue, warm or touch the disk; every file of the tools module but `mod.rs`, `site.rs` and `scan.rs` is scanned whole (constants, statics, imports, renames, globs) | `af6_a_dry_run_import_waits_for_no_gate` (failed: timed out behind the held gate); scan unit tests `the_scan_finds_a_body_that_writes_around_its_handle` (a closure in a constant, an alias, a gate function imported under its name, a glob, a static), `the_read_view_scan_finds_a_write`, `every_read_of_a_plan_is_listed_and_writes_nothing` | the preview taking the gate's lock again: failed |
| AF7 | The four rules each have a test that fails on its revert alone; the two self-demotion checks are asked first (before the takeover and limited-actor rules, which made them unreachable for a narrowed actor); a token made by a request that came with a token records its parent (`api_tokens.parent_id`, migration `api/0002_token_parent`, classified), expires no later than it and is revoked with it (and its descendants, in the revocation's transaction; the record lists them); `check_new_targets` checks against the actor's view held to its ceiling (`Actor::narrowed_principal`); the password step-up refuses a narrowed actor before any password or code is checked | `af7_a_narrowed_actor_is_held_to_the_enrolment_credentials_rule` (failed before: refused by the takeover rule, not this one — the setup now passes the takeover rule), `af7_a_narrowed_actor_revokes_no_sibling_token` (coverage: passed before, fails on the revert), `af7_a_narrowed_administrator_is_refused_its_own_demotion_as_such` and `…_deleting_its_role_is_refused_as_a_demotion` (failed: refused by another rule), `af7_a_token_minted_by_a_token_is_revoked_with_it`, `af7_a_narrowed_actors_menu_links_are_checked_against_its_scope`, `af7_a_narrowed_actor_spends_no_step_up_budget_of_its_owner` (each failed) | each rule back to `user_id()` (enrolment, revocation); each self-demotion check back to `Authority::Full`; descendants not revoked; the owner's whole view for menu links; the narrowed refusal in the password step-up removed. Each failed its test |
| AF8 | The look after a stopped deletion is a row of `file_removal_looks` (media migration `0005_looks`, classified): written before the deletion is left to run on, brought forward at its stop, taken back when it ends of itself; the removal job of any instance takes due looks and repeats each every quarter lease until its limit; a lost original stays listed (`FileStore::lost_originals`) until its file goes — `corlith db check-file-uses`, the warning `file_originals_lost` on the health endpoint and the status page —, a lost rendition is reported once and rendered again on its next request | media `removals.rs`: `af8_the_look_after_a_stopped_deletion_survives_a_restart` and `…_is_repeated_until_its_limit` (both failed: nothing reported); `af8_a_lost_original_stays_listed_until_its_file_goes`, `af8_a_deletion_left_to_run_on_is_recorded_for_a_look_at_once` (new API; it holds the record made before a stop, which a process that dies never reaches); kernel `file_uses.rs` `af8_a_lost_original_is_reported_on_the_health_endpoint` | no look recorded before the deletion is left to run on; a look ended at its first empty answer. Each failed its test |
| AF9 | Test only: the unconfirmed `config.import` goes through `POST /api/v1/tools/config.import` from a browser signed in through the sign-in page (session cookie and CSRF token): 422 on `confirm`, and its envelope is the executor's and the command line's for the same caller; confirmed, 422 on `step_up` | cli `a_destructive_tool_needs_confirmation_and_authority_needs_step_up` (coverage: passed on the unfixed code, which was right) | — |

Also changed: AG1 made the AF1 tests restate the chain as older versions wrote it before
restating a record in an older form (a change records twice, as it starts and when done, and an
older form may no longer follow a third-form record); the cases are the same.

Runs after the last change of this pass: `cargo fmt --all --check` and `cargo clippy --workspace
--all-targets --all-features -- -D warnings` clean; the complete suites of corlith-tools,
corlith-entity, corlith-media, corlith-kernel, corlith-admin, corlith-cli and corlith-api on
SQLite, PostgreSQL, MySQL and MariaDB: 1,616 passed, 0 failed, 0 ignored on each. Not run:
Playwright, fuzz targets, workflows, the other crates' suites (not touched).
