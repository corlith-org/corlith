# Forty-first security review — 2026-12-25

**Nothing was executed.** No cargo, test, build or migration command was run, no branch or commit was checked out, and no file but this one was written. Everything below comes from reading `foundation` at `88c1d20` with `git diff 0d15490 88c1d20`, `git show`, `git log`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** Two commits:

- `8e8cc81`, the fix pass for the thirty-ninth review's AF4–AF9 and the fortieth's AG1–AG5: `corlith-kernel/src/step_up.rs`, `principal.rs`, `app.rs`, `api/auth.rs`, `two_step.rs`, `governance/{mod,two_step,plugins,api_tokens,audit}.rs`, `editorial/schedule.rs`, `paths/changes.rs`, `config_transfer.rs`, `tools/{mod,site,scan,defs}.rs`, `corlith-tools/src/lib.rs`, `corlith-entity/src/config.rs`, `corlith-media/src/{files,schema}.rs`, `corlith-admin/src/config.rs`.
- `14694b7`: the tools `role.permissions`, `role.grant`, `role.revoke` (`governance::change_grants`), `config.import`'s `only` (`governance::ImportScope`), and the design of the content tools in `docs/ARCHITECTURE.md` ("Tools", "Content tools").

The author's description, both status tables, code comments and commit messages were treated as claims from an interested party. Line numbers are at `88c1d20`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.** *Confirmed by reading*: the code path was followed in the source. *Latent*: nothing reaches it in this tree; the next slice inherits it.

Not read line by line: `corlith-kernel/tests/thirty_eighth_review.rs` and `thirty_ninth_review.rs` beyond the tests quoted below, `corlith-media/tests/removals.rs`, `corlith-cli/tests/tools.rs` outside lines 3100–3330, the test files whose only change is `Origin::testing`, the second half of `tools/scan.rs` (the `READS` table's entries and the read-view scan's visitor), the unchanged parts of `corlith-media/src/files.rs`, the catalogues and the frontend type change.

---

## Summary

- **AF4 (the password proof): closed.** The proof names its account and its moment, is taken out of a slot the actor's copies share, and is checked for freshness at use on the kernel's monotonic clock. No current flow needs it twice. A tool's plan and commit would (AH5, latent).
- **AF5 (who acts): closed for attribution; no background path lost authority.** `request_actor` has one consumer, the audit record of a stage move, and a failure to record never stops the move. Two residuals in what the function returns (AH6, latent).
- **AF6: closed.** The preview takes no lock and stages nothing; the import stages nothing either; the handles need a value only `corlith-tools` can make.
- **AF7: closed as reported.** Residuals in the token tree are Info (AH9).
- **AF8: closed for the restart and the single look.** Two gaps in what the operator is told and one in when the look is recorded (AH8).
- **AG1–AG3: closed.** No chain written by any one committed version, or by versions run in order, fails the new rule (AH7).
- **`role.grant` / `role.revoke`:** one function for the rules (`apply_grants`), but the wrapper reports a change it did not make for an administrator role (AH1), leaves out the page's self-lock-out rule and answers the no-change case before any authority is read (AH3).
- **`config.import --only`:** the documents named are checked; the stored documents that depend on them are not (AH2). An empty `only` is a full, deleting import (AH4).
- **Content tools design:** recording a save as a revision is acceptable with conditions; see the design review.

**Counts:** 0 High, 0 Medium, 8 Low (AH1–AH8), 4 Info (AH9–AH12).

---

## What was checked and found as claimed

### AF4

- **How it is used up.** `PasswordSlot` is `Option<Arc<Mutex<Option<PasswordConfirmed>>>>` (`kernel/src/governance/mod.rs:1383`–`:1396`). `Actor::clone` shares the `Arc`, so a copy of the actor has the same slot; `use_password` (`:1617`) takes the proof out under the mutex, and a second ask, by the actor or any copy, finds nothing. A poisoned mutex is recovered, not unwrapped. Two copies racing take it once.
- **Whose and when.** `with_password` (`:1606`) refuses a proof whose account is not the actor's; `use_password` checks the account again and `fresh_at(now)` (`kernel/src/step_up.rs:55`–`:57`): `now >= at && now - at <= PROOF_LIFETIME`, both readings of `ctx.clock.monotonic()`, the first taken in `confirm_password` after the password check, the second at the gate (`governance/two_step.rs:180`).
- **A failed gate.** The proof is taken whether or not the gate then passes (an account with an authenticator is refused after the take). That is neither replay nor lock-out: the proof lives in one request's actor, and the next request confirms the password again under the step-up budget.
- **Order in the gate.** `require_second_factor` returns for no account, a stepped-up origin and an unattended one before it looks at the proof, and only a session's proof is taken (`:172`–`:181`).
- **Flows that pass the gate twice.** None found. The admin's preview and import are two requests, each building its actor in `importer` after the upload is read (`admin/src/config.rs:162`–`:186`, `:202`, `:228`). The five plugin functions each call `step_up` and then the gate on the next line (`governance/plugins.rs:489`–`:490` and the four like it). `import_config_in` returns into `preview_import_in` for a dry run and otherwise asks once (`governance/mod.rs:4179`–`:4182`).

### AF5

- **Placement.** `principal::acting_layer` is the innermost layer of the assembled module routes (`kernel/src/app.rs:520`–`:525`), inside `corlith_http::stack` (session, security) and outside every handler. It covers every route of the server-rendered interface that is not `GET`, `HEAD` or `OPTIONS`. The API router is mounted separately and keeps its own scope (`api/mod.rs:379`). The layer authorises nothing: it sets a task-local a handler may read; a request that fails its CSRF check is still refused by the stack around it.
- **One consumer.** `request_actor` is called from one place: `stages/items.rs:1028`, the audit record of a stage move, reached from `stage_save`, `stage_create` and `make_move`. `record_move` logs a failure and lets the move stand (`:890`–`:907`). The authority for the move is decided on the `Principal` handed to those functions, which this pass does not change.
- **The detached actor, precisely** (`governance/mod.rs:1483`–`:1488`): the account's actor, bearer `Unattended`, source `unattended`, a ceiling of the principal's permissions, bound `no_authority = true`, `read_only = false`. What it can do: write an audit record; pass any gate function that asks neither `require_step_up` nor `require_second_factor`, within the ceiling. What it cannot: anything behind either step-up gate (the binding is checked before every exemption, the unattended one included). With no request at all it carries the principal it was called with; `cancel_on_unpublish` gives it an empty ceiling (`editorial/schedule.rs:941`).
- **Background paths.** Jobs, mail, search indexing, media collection and plugin jobs do not call `request_actor` and never relied on its fallback. A plugin's host write uses `save_unattended`, which records no move. The schedule runner still decides on the scheduling account's principal as resolved now (`schedule.rs:650`–`:661`), makes the move with it, and now records it as `Actor::unattended(scheduled_by).via(Source::System)` (`:712`–`:716`). **No path was found that runs with less authority than it needs, and none with more:** the only thing that changed for any of them is the source and ceiling written into one audit record. A scheduled unpublish is carried out as before.

### AF6

- `preview_import_in` (`governance/mod.rs:4115`–`:4151`) reads `authority_now` and `ctx.db`, calls `check_import` with them and `ConfigStore::diff_values`, and takes no lock. `check_import` no longer has a staging step; `import_values_deferred` plans from YAML text made in memory (`entity/src/config.rs:662`–`:729`), validating each name first.
- `Admitted` has a private field and no constructor (`tools/src/lib.rs:283`–`:284`); it is made in `Holder::call` and the `testing`-only `plan_value`. Any module of `corlith-tools` can make one; nothing outside the crate can.
- The body scan reads every `.rs` file of `kernel/src/tools/` but three, at module level too, and treats imports separately (`tools/scan.rs:22`–`:210`). It does not descend into subdirectories (AH10).

### AF7

- Both self-demotion checks are first after the authority is read (`governance/mod.rs:3037`–`:3047`, `:3729`–`:3744`).
- `plugins::step_up` refuses a narrowed actor before the password is read (`governance/plugins.rs:180`–`:182`); `two_step::step_up` and `confirm` both go through it (`governance/two_step.rs:202`, `:303`), so neither budget is spent and a pending setup cannot be voided by a narrowed actor. The refusal is the same whatever password is sent, so it tells a token nothing about the password.
- **The token tree.** A child's owner is always its parent's owner: a narrowed actor's authority is never `Full`, and a limited actor mints only for its own account (`governance/api_tokens.rs:303`–`:316`). So deleting the owner removes both (the foreign key on `user_id` cascades), and a changed credential epoch ends both. The parent is read under the gate's lock and must be unrevoked and unexpired (`:353`–`:372`); `expires_at` is not nullable, so "no later than the parent" is always defined. Creation and revocation both hold the lock, so a child cannot be made while its parent is being revoked. `revoke_descendants` (`:556`–`:587`) runs in the revocation's transaction, selects only unrevoked children and revokes them before descending, so a cycle written by hand ends after one round; depth is bounded by the per-account limit on active tokens. `parent_id` is not in the list or show output; it appears in the `api_token.create` record and the descendants in the revocation's (`with`), both read by holders of `audit.view`.

### AG1–AG3

- The generation check is before the hash check and after the unknown-form branch (`governance/audit.rs:847`–`:866`); a record with no stored form counts as the form its columns derive (generation 0).
- The unknown-form report no longer contains "verify the chain with that version" and ends with the head (`:908`–`:934`).
- `Origin`'s `bearer` and `stepped_up` are private; the constructors are `pub(crate)` except `testing` (`governance/mod.rs:1281`–`:1357`). `Origin::default()` and `with_token` are public and state nothing about presence.

### The role tools' fronts

`role.grant` and `role.revoke` declare `authority: true`, so `admit` refuses a caller no person is present for (`tools/src/lib.rs:601`) and the agent front does not offer them. `cli/tests/tools.rs:3211`–`:3225` sends both through the real web route with a token (403) and through the agent interface (`not_found`). The gate asks `require_step_up` itself first (`governance/mod.rs:3503`).

---

## Findings

### AH1 (Low; confirmed by reading). `role.grant` on an administrator role reports a change that was not made, and records nothing

`RoleGrants::plan` (`kernel/src/tools/defs.rs:649`–`:672`) reads the role and does not look at `is_admin`. `change_grants` (`governance/mod.rs:3495`–`:3526`) computes `wanted`, finds it differs from the stored grants, and calls `apply_grants`, which skips an administrator role without an error (`:3321`–`:3323`: `continue`). `change_grants` then returns `(wanted, true)`, and the tool's commit builds its output with `is_admin: false` (`defs.rs:687`).

Scenario. `corlith role grant administrator --permission user.administer --yes` prints `administrator: user.administer` with no "No changes" line and exits 0; the JSON says `"is_admin": false, "changed": true`. Nothing was written and no `role.grants` record exists. `role.permissions administrator` then says "every permission". An authority tool's report and its declared audit action are both false for this input; a script that grants a list of roles their permissions and reads `changed` is told the administrator role was changed.

No authority is gained or lost, which is why this is Low. It is the case the author's claim "nothing when nothing changes" does not cover: here nothing changes and the tool says something did.

Fix at the invariant: `change_grants` reports what was stored, not what was asked. Refuse an administrator role in `change_grants` with the page's reason (it holds every permission; its grants are not kept), and compute the returned grants and `changed` from the role's grants read back under the lock after `apply_grants`. Test: grant to and revoke from an administrator role through the tool; expect a refusal, no record, and stored grants unchanged.

### AH2 (Low; confirmed by reading). `config.import --only` does not check the stored documents that depend on the ones it changes

Three of `check_import`'s checks walk the documents given and look other documents up in "given, else stored" (`governance/mod.rs:4073`, `:4085`, `:4087`):

- `display::check_import` iterates `documents` only (`kernel/src/display.rs:1282`) and resolves each one's content type from the import or the store.
- `search::check_import` returns at once unless the search settings document is among `documents` (`kernel/src/search.rs:529`–`:531`).
- `language::configuration::check_import` checks the overlays among `documents` against their originals.

In a full import that is complete: every document that will exist is in `documents`, or is deleted. With `ImportScope::Only`, `only()` first reduces `documents` to the names (`config_transfer.rs:628`–`:642`), so a stored presentation, entry form, search settings document or translation overlay that depends on a named document is never looked at.

Scenario. `corlith config import ./config --only subtype.content.post --yes`, where the new `post` removes the field `summary`, changes a field's type, or makes a field required. The stored presentation and entry form of `post` still name `summary` (or hide the newly required field), and the stored search settings still search it. A full import of a directory holding the same subtype and the same display documents is refused ("a field that is not the subtype's", "a required field hidden from a form"); the partial one is accepted. The dry run reports one updated document and no problem. The site is left with configuration no import would have accepted whole: a form on which a required field cannot be filled, a presentation naming a field that is gone.

The listings, stage-set and language checks are not affected: they are given `after`, the whole of what the store will hold.

Reachable only by the operator and by a session that passes the second factor, which is why this is Low. The author's claim "same checks" is true of the documents named and not of the result.

Fix at the invariant: every check judges what the store will hold. For `Only`, give the three checks `after` as the documents to walk (or the named documents plus every stored document that names one of them). Test: a partial import of a subtype that drops a field a stored entry form shows is refused with the entry form's name, on the dry run and the import.

### AH3 (Low, latent; confirmed by reading). `change_grants` is not the page's rules whole: no self-lock-out rule, and the no-change answer comes before any authority

Two differences from `save_grants` as the admin page calls it:

1. **`keep`.** The page passes `KEEP = [admin.access, role.administer]` (`admin/src/people.rs:28`, `:282`): a limited actor must still hold both afterwards. `change_grants` passes `&[]` (`governance/mod.rs:3522`), for which `Plan::keeps` is always true (`:2771`–`:2777`). A limited role administrator can revoke `role.administer` or `admin.access` from the role it holds itself, which the page refuses as a self-lock-out. `keeps_role_administration` still holds the site as a whole.
2. **The early return.** When `wanted == current` the function releases the lock and returns the role's stored grants (`:3512`–`:3515`) before `apply_grants` reads the actor's authority or calls `refuse_nothing`. An actor that passes `require_step_up` and holds nothing is told any role's grants, and whether a role exists (`:3505`).

Neither is reachable today: the tool needs `role.administer`, the web API never carries a session's step-up (`api/auth.rs:169`–`:171`), so the only caller that gets past the gate's first line is the operator. Both are live the day a stepped-up session or an approved token reaches this function, or another kernel caller uses it.

Fix at the invariant: `change_grants` reads the authority and refuses an actor with none before it answers anything, and takes the same `keep` the page uses (move `KEEP` into the kernel so both name one constant). Tests: a limited role administrator revoking `role.administer` from its own role is refused as a self-lock-out; an account with no authority asking for a no-op is refused, not answered.

### AH4 (Low; confirmed by reading). An empty `only` is a full import, which deletes

`ConfigImport::plan` maps an empty `only` to `ImportScope::Everything` (`kernel/src/tools/defs.rs:831`–`:835`), and `only` defaults to empty. A caller that computes the list of documents to import and arrives at none sends `"only": []` with a handful of documents and `confirm=true`: every stored document not among those given is deleted, within the caller's namespaces. "Import only these: none" and "replace everything" are opposite requests and share one encoding. The command line is less exposed (an empty `--only ""` names a document that is not given, and is refused), the web API and any generated client are not.

Fix at the invariant: absence and emptiness differ. `only: Option<Vec<String>>`; `Some` of nothing is refused on `only` ("name at least one document"); `None` is the full import. Test: `{"documents": {one}, "only": []}` is refused and deletes nothing.

### AH5 (Low, latent; confirmed by reading). A proof used up by a plan is gone for the commit

The executor runs a tool's plan and then its commit with invokers made from one actor (`tools/src/lib.rs:465`–`:484`); their actors are copies and share the password slot. `config.import`'s plan calls `preview_import_in`, which asks `require_second_factor`; its commit calls `import_config_in`, which asks it again. An actor that passes the gate on the password proof passes the plan and is refused at the commit, after the preview said the import would go through.

No invoker carries a proof today (the admin's import calls the gate functions directly; the web API offers no password), so nothing fails. It will the day the admin's import page, or any page that takes the password, is moved onto the tool, which is the stated direction ("no second way to write").

Also: `with_password` does not refuse a narrowed actor (`governance/mod.rs:1606`–`:1612`); the two callers each refuse one earlier. And "one proof, one gate" means one gate *call*, not one change: say so where the type is documented.

Fix at the invariant: decide which it is. Either a proof admits one tool call (the executor asks the gate once and hands the commit a witness of it), or the plan of a tool is never where a proof is spent (the preview checks that a fresh proof is present without taking it; only the commit takes it). A test runs `config.import` through `tools::run` with an actor that gave its password and expects the import, not a refusal after the preview. `with_password` refuses a narrowed actor itself.

### AH6 (Low, latent; confirmed by reading). `request_actor`: no account matches no account, and the scope hands out the request's whole actor

`kernel/src/governance/mod.rs:1793`–`:1802`.

1. **`None == None`.** The earlier code required the scoped actor to have an account. The new comparison is `actor.user_id() == principal.user_id()`, which is true for a principal that is not signed in inside a scope whose actor has no account: the operator (every command-line tool half runs in one, `tools/site.rs:39`–`:47`), and any later scope of the system or a plugin. The change such a principal makes is then recorded as the operator's, with the operator's source. The doc comment says "a visitor who is not signed in is no one, as before", and the unit test asserts it only outside every scope. Nothing reaches it today (no tool body makes a move). The content tools will: the operator's invoker has no account, so its principal is indistinguishable here from a visitor's.
2. **What is handed out.** Inside an admin request the result is now a copy of the session's actor with its origin, a recent step-up included, where it used to be an actor with no origin. The one caller only records. A later caller that passes the result to a gate function acts with the session's step-up without having been handed it by the request's handler.

Fix at the invariant: who acts is passed, not looked up, wherever it decides anything. For the record: match on the actor's kind, not on the absence of an account (a visitor's principal gets a visitor's actor whatever the scope); and return from `request_actor` a type that can only be recorded with (or strip the step-up and the password slot from the copy). The content tools should hand their bound actor to the save pipeline explicitly rather than rely on the task-local. Test: `request_actor(&Principal::default())` inside `acting_for_request(Actor::testing_operator(), …)` is not the operator.

### AH7 (Low; confirmed by reading). AG1: no committed version writes a chain the rule fails; a rollback or a mixed deployment does, for good

**Plainly:** every commit from `591de4d` on, `0d15490` and `7351813` included, writes only the third form (`audit.rs:426` at each: `let form = FORM_V3`). Every commit before it writes the first or second form, or no form. A chain written by any one of them, or by any sequence of them run in order, has every generation-0 record before its first third-form record and verifies under the new rule. `git tag` lists no release. **An upgrade to this tree raises no false alarm.**

The rule fails exactly where the fortieth review said the old code was silent: a binary from before `591de4d` appending after one from `591de4d` or later, that is, a rollback or two instances of different versions during a deployment. That is the intended report. Two consequences are not recorded where an operator would read them:

- The failure is permanent. The chain fails at that record on every later verification, the admin's audit page shows it broken, and `audit verify` exits with "the audit log was tampered with". There is no way to note that a break was examined and accepted, so after one honest rollback the alarm can never again tell the operator anything.
- Verification stops at that record (`:862`), as it does at any changed record, so nothing written after the rollback is checked by this version again.

Fix: none needed to the rule. `docs/guide/self-hosting.md` should say, in the upgrade section and not only under the audit log, that two versions must not write to one database at once and that a rollback past the third form leaves a break that stays; and the roadmap should carry "an acknowledged break" (a chained record, written by the operator, that names an earlier break and from which verification goes on) as an open item before the first release.

### AH8 (Low; confirmed by reading, store behaviour not determined). Media: a lost original is never un-lost, a look that cannot be recorded is not kept anywhere, and a lost key is not looked at again

`corlith-media/src/files.rs`.

1. **The advice cannot be followed to an end.** A row with `lost_at` set is deleted only when no file's row names the object (`:2341`–`:2364`). The check command tells the operator to "restore them from a backup or delete the files" (`cli/src/db.rs:342`–`:346`). After the bytes are restored the row stays, `lost_originals` keeps listing the file, the health endpoint keeps warning and `check-file-uses` keeps failing, until the file is deleted. A warning that survives its remedy is one operators learn to ignore.
2. **No look when the database does not answer at the wrong moment.** `expect_look` is awaited when the store's deletion times out; if it fails, a warning is logged and the deletion is left to run on regardless (`:2035`–`:2038`). `look_after_stop` then tries once, within a lease, and logs "it is taken later" (`:2319`–`:2332`), which is false when the first write failed too. The in-memory look this pass removed did not need the database at that moment. The case is narrow (the store hangs and the database fails within the same minute) and it is the case AF8 was about.
3. **A key found lost is not looked at again.** `set_look` upserts on `(backend, storage_key)` and leaves `lost_at` (`:2265`–`:2290`); the due query takes only rows with `lost_at` null (`:2374`). A later stopped deletion of the same key (the file was restored, replaced, deleted again) records no effective look while the old row stands.

Fix: a lost row is re-examined by the removal job and cleared when the object is in the store again; a look that could not be written is retried by the task that renews the claim (it already wakes every quarter lease) or kept in memory until it is; `set_look` on a row with `lost_at` set clears it when the row's file has changed. Tests: restore the bytes and expect the warning to clear; fail `expect_look` once and expect a look all the same.

### AH9 (Info, latent; confirmed by reading). The token tree: what the record does not say

- Parentage is read from `actor.origin().token` (`governance/api_tokens.rs:353`), not from the actor being narrowed. An actor narrowed by `within` with no token in its origin (a detached actor, a later delegated one) mints an unparented token. `create` is behind `require_step_up`, which refuses a detached actor and every token, so nothing mints this way now.
- A request already authenticated with a child when its parent is revoked runs to its end. Ordinary for bearer tokens; not written down.
- Descendants are revoked with `revoked_at` only; `revoked_by` stays empty (`:574`–`:582`). The revocation's record lists them, so nothing is lost; the token pages will show a revoked token with no one named.
- Revoking a parent that is already revoked returns before the sweep (`:519`–`:522`). Children cannot be made under a revoked parent, so there is nothing to sweep unless rows were restored from a backup taken between the two.
- The test covers one generation, the operator's revocation, and `<=` on the expiry. A grandchild, a parent past its expiry, a revoked parent asked to mint, and a narrowed actor revoking its own token with children are not tested.

### AH10 (Info; confirmed by reading). The body scan reads one directory

`tool_bodies` lists `kernel/src/tools/*.rs` (`tools/scan.rs:212`–`:229`). A `tools/content/` directory, which is where a dozen content tools are likely to go, is not scanned, and the test's only presence check is for `defs.rs`. Walk the directory tree, and fail on any file of the module the walk does not reach.

### AH11 (Info). Record accuracy

See "Record accuracy" below; listed as a finding so it is tracked.

### AH12 (Info). Rules

Added lines of `crates/*/src`, `docs` and `frontend/src` were searched. No `unsafe`. Every added `expect` is in `tools/scan.rs`, which is test code; no added `unwrap` or `panic!` outside tests. No TODO, FIXME, `todo!` or `dbg!`. None of the prohibited product words, no other system's name, no vendor's name or format. `role.revoke` carries the flag `--confirm-restricted`, which means nothing for a revocation (the two tools share an input type); `role.grant` and `role.revoke` are authority tools with no dry run.

---

## Tests that do not prove their claim

Read against a build with only the named guard reverted. "By name" means the test's body was not read.

| Test | Its guard | Alone, it would |
|---|---|---|
| `af4_a_password_proof_is_refused_for_another_account` | the account check in `with_password` | Fail (by name and its doc comment) |
| `af4_a_password_proof_is_used_once_and_expires` | the take; `fresh_at` | Fail on each: second preview, a copy's import, a proof a second past its lifetime, one a second inside it. It never runs the import through the executor (AH5) |
| `no_request_actor_falls_back_to_the_whole_account` | the detached fallback | Fail. Its last assertion ("a visitor is no one, inside a scope or out") is made outside every scope only (AH6) |
| tools unit tests of `Site::acting` | the scope around each half | Fail if a half runs outside its scope (the fake notes it) |
| `af6_a_dry_run_import_waits_for_no_gate` | no lock in the preview | Fail (by name) |
| `the_scan_finds_a_body_that_writes_around_its_handle` | the scan | Fail for each planted sample. No sample is in a subdirectory (AH10) |
| `af7_a_token_minted_by_a_token_is_revoked_with_it` | parent recorded; expiry; sweep | Fail on each. One generation; the actor is an unattended one with a token id attached, which no request produces (AH9) |
| `af7_a_narrowed_actor_spends_no_step_up_budget_of_its_owner` | the refusal in `plugins::step_up` | Fail (by name) |
| the two `af7_…_demotion…` tests | the checks moved first | Fail (by name; the table says each was refused by another rule before) |
| `ag1_a_record_after_a_third_form_record_in_an_older_form_is_a_break` | the generation check | Fail |
| `ag1_older_forms_before_the_first_third_form_record_still_verify` | the other direction | Pass with or without the guard: it shows the rule raises no false alarm, which is its purpose |
| `af8_…` (media) | the durable look | By name only |
| `a_grant_change_needs_the_step_up_and_the_pages_rules` | `require_step_up`; `apply_grants` | Fail without the step-up. The limited actor's refusal is asserted as any validation error |
| `a_grant_change_is_recorded_once_and_only_when_it_changes` | the early return | Fail if the no-op recorded |
| cli `a_partial_import_changes_only_the_documents_named` | `ImportScope::Only` | By name: it shows that other documents are kept and the record names the document |

Gaps:

| Claim | Test | What still passes |
|---|---|---|
| The grant tools apply the page's rules | the two tests of `role_grants.rs` | An administrator role (AH1); a restricted permission by a limited actor; `anonymous`; the confirmation for `authenticated`; the self-lock-out the page refuses (AH3); role administration kept |
| A partial import makes the same checks | the cli test | A stored document that depends on a named one (AH2); an empty `only` (AH4); a name not given; a narrowed caller naming a document outside its namespaces |
| A proof admits a change | `af4_…used_once…` | A tool whose plan and commit both ask (AH5) |
| A visitor is no one in any scope | `no_request_actor_…` | The operator's scope (AH6) |
| A lost original is reported until it is dealt with | `af8_a_lost_original_stays_listed_until_its_file_goes` | Restoring the bytes (AH8) |

Mutations were run on SQLite only, by the author's account. The guards mutated are in Rust, not in SQL, so that is acceptable for all of them but the descendants' sweep and the look table, whose statements differ by backend; the suites are said to pass on all four.

---

## Design review: the content tools

Read as a design; nothing of it is built, and the guides say so plainly.

### How content changes are recorded

**The question.** Every write tool declares one audit action and is held to one record of it. A content save writes a revision, not an audit record. The proposed default: a tool may declare that its change is recorded as a revision; a deletion, and anything else that leaves no revision, writes an audit record.

**View: accept the default, with four conditions.** Writing an audit record for every save is the wrong answer for a reason outside the audit log itself: an audit record is written under the authority gate's lock, which every change of authority on the site waits for. An import of some thousands of items, or an agent editing steadily, would put every content write in that queue and every role change behind it. It would also make the admin form and the web API the two fronts that record less than the tools, or change both. The revision is the right record of a save. It is not yet an adequate one. What it must be:

1. **The revision carries who acted, set by the pipeline from the bound actor and never from input:** the actor's kind (an operator has no account, so `author_id` alone records "nobody"), the account, the token's id, the front, the source, the tool's name, and the time on the database's clock. No tool input, front-matter field or permission lets a caller choose any of them; `content.set_dates` covers dates only and its use is itself recorded on the revision.
2. **Revisions are append-only for every tool, and whatever destroys revisions is in the audit log.** Deleting an item, pruning old revisions and any later "purge" each write one audit record naming the item, how many revisions went, and the hash of the newest (see 3). Otherwise the cheapest way to erase what a token did to an item is to delete the item.
3. **Tamper evidence without the gate's lock: a chain per item.** Each revision stores a SHA-256 over its content in a fixed form (type, language, title, fields, published, stage, the columns of condition 1) and the hash of the item's revision before it. That costs one read of the row already being superseded and no global lock. It makes a changed or removed revision in the middle of an item's history detectable. It does not detect a rewritten tail, so:
4. **The audit chain anchors the item chains at the points that matter.** One compact audit record, naming the item, the revision's id and its hash, and nothing a reader of `audit.view` may not see (no title, no stage: the twenty-ninth review's V1), for: a deletion; an unpublishing and a publishing that is not a stage move (a stage move is recorded already; taking a page down is the embargo case and must not be the one content change without a chained record); and each run of `content.import`, as one record with the counts and a digest over every (item, revision, hash) it wrote. A single `content.create` or `content.update` writes no audit record.

With these, the tool's declaration is "recorded as a revision", and the test that holds it reads the revision: exactly one new revision for a change, none for a call that changes nothing, and its actor, token and front equal the invoker's. That test is the equal of the audit one only if it asserts all three.

If condition 3 is judged too much for the first slice, the minimum to start building read tools and `content.create`/`content.update` is 1, 2 and 4; 3 must land before a token or the agent front may write content, since those are the writers no person watched.

### What else will be hard to make safe

- **An effect that depends on the input.** "An update whose stage move unpublishes is destructive" and "`content.import` is destructive with `--prune`". `admit` decides on the tool's static definition: confirmation, the token rule and the agent front's offer are all read from `Definition.effect`. A tool that is `write` and sometimes destroys is admitted as `write`. Either such inputs are refused by the write tool (`content.update` refuses a move that unpublishes and points to `content.unpublish`; pruning is its own tool, `content.prune`), or the bound actor carries "may not destroy" and the save pipeline refuses, as the gate does for `no_authority`. The first is simpler and should be the rule: one tool, one effect. `menu.set_links` replaces a menu's links, so it removes links: decide its effect on the same rule.
- **Plan time and commit time.** Fields are validated "at plan time". The content type, the entry form, a format's permission and the caller's own permissions can change between the plan and the commit, and for a preview shown to a person the gap is minutes. The commit must validate again through the same function and write under the item's revision check. `expected_revision` is optional in the design: for an update by a token it should default to the revision the plan read, so an agent cannot silently overwrite an edit made meanwhile.
- **`content.describe` and `content.types`.** "As the caller may write it" is right for `describe`. `content.types` returns every field of a visible type "with its settings": apply field access there too, and leave out settings of fields the caller may not view (allowed values, reference targets and defaults say things about content). Both outputs are built from configuration, which is someone's text: labels and help texts of fields. On the agent front a schema is read with more trust than a tool's output. It must be marked as data like any output, never placed in the tool list's own input schema, and capped.
- **Keys resolved at read time.** (a) *Squatting.* Configuration may name `key: page/hero` before the item exists, and "starts working when the content arrives". Whoever may create a `page` and set its key decides what a zone or a menu shows. Setting or changing a key needs a permission of its own, a key change is recorded on the revision, and a key freed by a deletion is not silently taken by the next item (refuse reuse, or record it). (b) *Access.* Resolution at read time must apply the reader's view check at render: an unpublished item named by key renders nothing for a visitor, and "names nothing" and "may not be seen" are one outcome. (c) *Caches.* A page that rendered nothing for a missing key must be invalidated when the key appears, and when it goes. (d) *The check command* lists dangling keys: it must not be an oracle for items the caller may not see.
- **Content files.** A directory is a path on the machine where the kernel runs. On the web API and the agent front a caller-named server path is an arbitrary read (a failing file is "reported with its file and field") and, for `content.export`, an arbitrary write as the server's user. The file tools must be command-line only (`not_on` the other two) or take and return an archive in the request body. On the command line: refuse symbolic links by opening without following them rather than by checking and then opening; refuse junctions and other reparse points on Windows; the name encoding must be injective under case folding, or two keys become one file on a case-insensitive disk and an export overwrites; say what an export does to files already in the directory. The front matter is YAML from outside: bound its size, depth and aliases, refuse duplicate keys. `format` in the front matter must be one the caller may use, or a file is a way to store raw markup without the format's permission. `stage` in the front matter is a move and goes through the caller's move permissions, never a column write. `--atomic` is one transaction of unbounded size: cap the run. A pruning run over an empty or wrong directory deletes everything in its scope: require the count in the confirmation and refuse a directory with no item files.
- **Size caps.** The list's caps are stated (2 KiB a field, 50 items). `content.show` "gives it whole": an item's long field straight into an agent's context is unbounded; cap it with a range. Inputs need caps too: the size of `fields`, the number of values of a field, files per import, bytes per file.
- **Lists as oracles.** `content.list` filters by `stage`. A stage is shown only to whoever may view the item unpublished; a filter that silently drops what the caller may not see is fine, a count or a cursor that moves past hidden items is not. The cursor holds an update time and an id: validate it as input and do not let it reveal an item the caller cannot list.
- **The operator's principal.** Content tools on the command line act for an invoker with no account. The save pipeline takes a `Principal`; a visitor has none either. See AH6: hand the pipeline the bound actor.
- **The handlers moved into one module.** Right, and it is the largest risk of the slice: five functions that decide what a caller may see and change will be moved while two fronts depend on them. Move them first, in a commit that changes no behaviour and adds no tool, with the web API's tests untouched.

---

## Record accuracy

- **`docs/guide/command-line.md`, "they run from the command line, or for a signed-in person who has confirmed it is them"; `tool-commands.md` and the tools' summaries, "the command line, or a session that stepped up"; ARCHITECTURE, "the command line or a stepped-up session only".** No front carries a session's step-up to a tool: the web API builds every session origin with `stepped_up: false` (`api/auth.rs:169`–`:171`) and offers no way to give a password. Today `role.grant` and `role.revoke` run for the operator alone. Say so until a front exists.
- **ARCHITECTURE, "Destructive" paragraph: "through the gate's `grant` and `revoke`".** Through `change_grants`. There is no gate function named `revoke`.
- **ARCHITECTURE and `command-line.md`, "applies the admin permission page's rules" / "through the same rules as the Permissions page".** `apply_grants` is shared. The page's `keep` is not passed, and an administrator role is reported as changed (AH1, AH3).
- **ARCHITECTURE and guides, `--only`: "the same checks".** Of the documents named (AH2).
- **`governance/mod.rs:1791`, "A visitor who is not signed in is no one, as before".** Not inside a scope whose actor has no account (AH6).
- **`step_up.rs`, "one proof is given to one actor, and the gate that accepts it uses it up".** Accurate; it should add that a tool's plan and commit are two gates (AH5).
- **`files.rs:2329`, "it is taken later".** Only if the first look was written (AH8).
- **Status table, AF8: "a lost original stays listed until its file goes".** Accurate, and the problem (AH8).
- **Status table, AF5: "held to the principal's permissions, bound never to change authority".** Accurate. It can still write a record and pass gate functions that ask no step-up.
- **`docs/guide/self-hosting.md` on forms never going back.** Accurate. It should say the break is permanent (AH7).
- **`docs/guide/agents.md`, `site-builders.md`, ROADMAP on the content tools.** Accurate: "not built", "designed", "no place accepts a key yet". No guide describes a content tool as existing.
- **ROADMAP open items AF4–AF9 and the fortieth review's.** Kept open and marked "fix written, awaiting independent verification". Accurate.

---

## What could not be determined by reading

- Whether any test passes on any database, and whether each recorded mutation fails as the tables say.
- Whether `corlith_http::stack` applies the CSRF check as a layer around the module routes for every non-`GET` method (taken from earlier reviews; `corlith-http` was not read), and whether any `GET` route makes a stage move. `request_actor`'s only consumer is the move's record, so a `GET` that changed anything else is not affected by the layer.
- What principal the command-line operator's invoker carries, and so how the content tools would reach `request_actor` (AH6).
- Whether `ConfigStore::list("")` returns every stored document on each backend. `overlaid` and `staged` both build "exactly what the store should hold" from it, and `import_values_deferred` deletes what is not in that map.
- How each backend's collation compares configuration names that differ only in case, for a named document against a stored one.
- Whether the health endpoint shows a warning's text to a caller who is not signed in (the lost-originals warning names a count and a command).
- Whether `hold.of_object()` matches exactly the look's row, and how each store answers `exists` for an object being written (carried).
- Whether the read-view scan's visitor catches a call made through a helper function of `site.rs` outside `impl Reads` (the visitor was not read).
- Whether the upsert in `set_look` behaves alike on the four backends when two instances write the same key at once.

---

## Verdict

**Go with conditions** for adding this tree to the main branch.

The eleven findings of the last two reviews are closed where they were reported, by structure more often than by test, and nothing in this tree lets a web or agent caller change authority, destroy anything or act with more than its scope. No background path lost the authority it needs. No existing chain fails verification. The new tools reuse the gate rather than copy it. What is wrong is at their edges, and all of it is reachable only by the operator today.

Conditions, before the main branch:

1. **AH1:** an administrator role is refused by `change_grants`, and the tool reports what was stored. A few lines and a test.
2. **AH4:** an empty `only` is refused.
3. **Records:** the corrections under "Record accuracy", the first above all: the guides tell a reader a signed-in person can run the grant tools, and none can.

Before the next slice builds any content tool:

4. **AH2:** the partial import judges what the store will hold.
5. **AH3, AH5, AH6:** `change_grants` with the page's `keep` and the authority read first; the proof and the executor's two halves; `request_actor` matched on kind, and the bound actor handed to the save pipeline.
6. **The recording decision,** as in the design review: revisions as the record, with conditions 1, 2 and 4 before any write tool, and 3 before a token or an agent writes content.
7. **One tool, one effect:** no write tool whose input can make it destructive.
8. **AH8, AH10** and the test gaps in the table.

---

## For the human reviewer

Eight places to read yourself, and the question to ask at each.

1. `crates/corlith-kernel/src/governance/mod.rs:3495`–`:3526` beside `:3317`–`:3323`. *The role is an administrator role. `apply_grants` skips it and returns `Ok`. What does `change_grants` return, and what does the command print?*
2. The same function, `:3505`–`:3515` and `:3522`, beside `crates/corlith-admin/src/people.rs:28` and `:277`–`:284`. *The page passes two permissions the actor must keep; the tool passes none. And when nothing would change, which line has read the actor's authority before the role's grants are returned?*
3. `crates/corlith-kernel/src/governance/mod.rs:4055`–`:4095` with `crates/corlith-kernel/src/config_transfer.rs:616`–`:642` and `crates/corlith-kernel/src/display.rs:1276`–`:1300`. *`--only` names a content type that loses a field. The entry form that shows that field is stored and not named. Which of these checks looks at the entry form?*
4. `crates/corlith-kernel/src/tools/defs.rs:829`–`:836`. *A client sends `"only": []`. Is that "import nothing" or "delete everything I did not send"? Which should a destructive tool assume?*
5. `crates/corlith-kernel/src/governance/mod.rs:1383`–`:1396` and `:1617`–`:1621`, beside `crates/corlith-tools/src/lib.rs:465`–`:484`. *The plan and the commit are run with copies of one actor, and the gate is asked in both. Who has the proof when the commit asks?*
6. `crates/corlith-kernel/src/governance/mod.rs:1793`–`:1802`. *The scope's actor is the operator; the principal is a visitor's. Both have no account. Which actor comes back? And inside an admin request, should a service deep in the kernel be able to obtain the session's stepped-up actor by asking for it?*
7. `crates/corlith-media/src/files.rs:2339`–`:2364` beside `crates/corlith-cli/src/db.rs:331`–`:347`. *The command says "restore them from a backup or delete the files". The operator restores. Which line removes the row? Does the warning ever clear?*
8. `docs/ARCHITECTURE.md`, "Content tools", the paragraphs "Destructive", "Keys in configuration" and "Content files". *`content.update` is declared `write`. Its input can unpublish. Where is the confirmation asked, given that `admit` reads the definition and not the input? Who may give an item the key a menu is already waiting for? And on the web API, whose disk is "a directory"?*

**Closing judgement.** The hardening pass did what the last two reviews asked and did it at the invariant: the proof is a value that can be spent, the acting actor has one source inside a tool, the preview is a read, a token's descendants die with it, and the look after a stopped deletion is a row. The second half of the diff, the first tools written after that structure existed, shows where the next mistakes will come from. They are not in the gate; they are in the thin functions that wrap it: `change_grants` trusting what it asked for rather than what was stored, `only` treating "none" as "all", a partial import inheriting checks written for a whole one. Each wrapper restated an existing rule slightly differently. The content tools will add a dozen such wrappers over the save pipeline, and their record will be a revision rather than a chained entry, so the discipline that held the gate's functions (the rule in one place, the report read back from what was written, the other-direction test) has to be applied to them before they are written, not after the next review finds the first one.

---

## Status of the findings after the fix pass

Written, awaiting independent verification (2026-12-26). Each exploit test was run on the
unfixed code first and seen to fail (SQLite); then each guard was reverted alone, one guard per
build, and the test named was seen to fail again (SQLite; the guards are Rust, the statements
they guard are each backend's own and the suites pass on all four).

| Finding | Fix | Test | Mutation (guard reverted alone) |
|---|---|---|---|
| AH1 | `change_grants` refuses an administrator role (`role`: it holds every permission and keeps no grants) and returns the role's grants **read back after the write**, `changed` computed from what is stored, never from what was asked | kernel `role_grants.rs`: `ah1_an_administrator_role_is_refused_not_reported_changed` — through the gate and through `tools::run` for `role.grant` and `role.revoke`; no record, grants unchanged; the other direction: an ordinary role is changed and recorded once (failed before: `Ok((…, true))`) | the refusal removed: failed |
| AH2 | Every check of an import judges what the store will hold: presentations and entry forms, search settings (given `after`, the documents named laid over the stored ones, for either scope), and for an import of only some documents the stored translation overlays whose original is named are checked too | kernel `display.rs`: `ah2_a_partial_import_checks_the_stored_documents_that_depend_on_it` — dropping a field a stored presentation shows is refused on the dry run and the import, naming the presentation, the store unchanged; dropping a field nothing names is imported (failed before: the dry run accepted it) | the presentations' check given the named documents again: failed |
| AH3 | `change_grants` *is* the page's rules: the authority is read first and an actor that may not administer roles is refused before anything about the role is answered; `apply_grants` with the page's own keep, now one kernel constant (`governance::GRANTS_KEEP`, which `corlith-admin`'s `KEEP` is) | `role_grants.rs`: `ah3_a_limited_role_administrator_cannot_lock_itself_out` (revoking `admin.access` from its own role refused, keyed `grants`; revoking what it need not keep is not) and `ah3_a_no_op_is_answered_only_to_a_role_administrator` (an actor with no authority, and one without `role.administer`, refused for a no-op, an existing role and a missing one alike; the operator's no-op answered). Failed before: `Ok` for each | keep passed as `&[]`: the first failed; the authority refusal removed: the second failed |
| AH4 | `config.import`'s `only` is `Option`: absent is the full import, an empty list is refused on `only`; the gate refuses `ImportScope::Only` of no documents too | kernel `forty_first_review.rs`: `ah4_an_empty_only_list_is_refused_and_deletes_nothing` — real and dry, through the tool, and at the gate (preview and import); a list naming one document imports it and deletes nothing (failed before: a full, deleting import) | the tool's refusal reverted to a full import: failed; the gate's refusal removed: failed |
| AH5 | A proof admits one tool call: the executor asks the site once per admitted call, before its plan (`corlith_tools::Site::prepare`); the kernel asks the gate there (`two_step::admit_call` → `require_second_factor`, which uses the proof up) for a tool that changes authority, and both halves are made from the actor it returns — a witness the plan (bound to reading) is admitted by without using it and the commit uses up. `with_password` refuses a narrowed actor itself. `step_up.rs` says that "one proof, one gate" means one gate *call* | `forty_first_review.rs`: `ah5_a_password_proof_admits_the_plan_and_the_commit_of_one_call` (the plan and the commit of one `config.import` call are both admitted; a second commit and the original actor are refused) and `ah5_a_narrowed_actor_is_given_no_password_proof`; `corlith-tools`: `both_halves_of_a_call_are_made_from_one_preparation` (prepared once, both halves from it, a refused call not prepared). Failed before: no witness, and the narrowed actor given the proof | the kernel's witness not made (`prepare` returning `None`): `ah5_a_password…` failed; `with_password`'s narrowed refusal removed: `ah5_a_narrowed…` failed; the executor's halves made from the invoker, not the prepared one: `both_halves…` failed |
| AH6 | `request_actor` matches the account **and** the credential: the scope now holds the principal its request resolved (`acting_for_request(actor, principal, …)`, at its four callers), only that principal gets its actor, and a principal with no account matches nothing; what it hands out is `Actor::for_record` — no step-up, password proof or call witness | kernel lib `governance::tests::ah6_the_request_actor_is_never_another_callers_or_stepped_up`: a visitor inside the operator's scope, the operator's own no-account principal, a stepped-up session (handed out without its step-up; `require_step_up` refuses the copy), and a token's narrowed principal of the same account in a session's scope (detached). Failed before | the match on the principal removed (account only): failed; "no account" made to match "no account" again: failed; the step-up left on the copy: failed |
| AH7 | No code (as the review says). `docs/guide/self-hosting.md`: the upgrade section says never to let two releases write at once and what a rollback past the third form leaves; the audit section says the break is permanent and verification stops there. ROADMAP open item: an "acknowledged break" record | — | — |
| AH8 | (1) The removal job looks again at every original found lost and clears it once its bytes are back (the health warning, the status page and the check command with it); the check command says so. (2) A deletion whose look cannot be recorded is not left to run on: it is stopped at once, its claim left to run out, and its look is written by a task that retries every quarter lease until it is written or the deletion's limit passes (`look_after_stop`, which no longer says "it is taken later" when that is not known). (3) A new look at a key found lost clears the old finding | `corlith-media` `removals.rs`: `ah8_a_restored_original_is_no_longer_listed_as_lost`, `ah8_a_key_found_lost_is_looked_at_again`, `ah8_a_deletion_does_not_run_on_without_its_look` (a test-only fault fails the next look write). Each failed before | the look at lost originals removed: the first failed; the upsert leaving `lost_at` again: the second failed; the deletion left to run on (the old behaviour) when its look is not recorded: the third failed |
| AH9 | A narrowed actor with no token in its origin mints nothing (parentage follows the narrowing); descendants are revoked with `revoked_by`; revoking a token already revoked still sweeps its descendants, and records it only when it swept any | `forty_first_review.rs`: `ah9_three_generations_are_revoked_with_the_first_each_naming_who`, `ah9_revoking_a_revoked_parent_still_sweeps_its_descendants` (a child's row restored through the unguarded handle, as a restore would), `ah9_a_narrowed_actor_without_a_credential_mints_nothing`. The thirty-eighth review's `ae2_a_narrowed_actor_mints_nothing_wider_than_itself` now acts with a token, so each of its refusals is still the ceiling's (not this rule's) | the narrowed actor's refusal disabled: `ah9_a_narrowed…` failed; `revoked_by` left off the descendants: `ah9_three…` failed; the sweep skipped for a parent already revoked: `ah9_revoking…` failed (its first run had failed at the restore itself — the site's handle may not write the tokens table —, so it was rerun through the unguarded handle and this mutation is its evidence) |
| AH10 | The body scan walks the tools module's tree (a subdirectory's `mod.rs` is a body; only the three files of the module's own directory are trusted), and fails a module the tree declares that the walk does not reach (`#[path]`, a missing file) | kernel lib `tools::scan::the_scan_reads_every_file_of_the_tree_and_every_declared_module` (a temporary tree; nothing written into the source tree). Failed before: the subdirectory was not read | the walk limited to the module's own directory again: failed |
| AH11 | Records corrected: `command-line.md` (only the command line can run the grant tools today, and why; the page's rules whole; `--only` checks what depends on the named documents; `"only": []` refused), the two tools' summaries (and so `tool-commands.md`, regenerated), ARCHITECTURE ("Who may call what today" lists `role.grant`/`role.revoke`; `change_grants`, not a gate `revoke`; the partial import's checks; `request_actor`; the witness; the scan), `step_up.rs`, `files.rs` | the reference test (`the_command_reference_is_current`) | — |
| AH12 | `role.revoke` has its own input without `confirm_restricted` (the flag meant nothing for a revocation); `role.grant` keeps it | the generated reference; the tools' schema tests | — |

**Correction (forty-second review, 2026-12-27).** The AH5 row overstates: no caller reaches the
witness through the executor — `admit` asks the step-up of an authority tool before the site
prepares the call, so a session carrying only a password proof is refused (end to end:
`crates/corlith-kernel/tests/forty_second_review.rs`
`ai5_a_password_proof_alone_is_refused_by_the_executor`), and no front carries a proof. **AH5 is
open.** The AH6 row's "what it hands out … no step-up" did not cover an operator's, the system's
or an unattended account's copy, which passed every gate by what they are; fixed by AI6 (written,
awaiting independent verification).

Runs at this commit: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets
--all-features -- -D warnings` clean; the complete suites of corlith-tools, corlith-entity,
corlith-media, corlith-kernel, corlith-admin, corlith-cli and corlith-api on SQLite: 1,635
passed, 1 failed — the authority writers' tripwire, which flagged the tool site's call of a
function whose name said "witness"; it was renamed (`two_step::admit_call`) and the tripwire, the
step-up coverage table and the AH5 tests passed again. PostgreSQL, MySQL and MariaDB: run after
the content record's change that follows this one, over both (see the report of that pass). Not
run: Playwright, fuzz targets, workflows.
