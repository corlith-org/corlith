# Thirty-eighth security review — 2026-12-23

**Nothing was executed.** No cargo, test, build or migration command was run, no branch or commit was checked out, and no file but this one was written. Everything below comes from reading `foundation` at `a0a0476` with `git diff 783f8bd a0a0476`, `git show`, `git log`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** The fix pass for the thirty-seventh review:

- `1aa560e` "Bound the deletions the removal job stops waiting for" (media; a targeted read).
- `aff389b` "Hold every tool call to one decision, the caller's scope and its definition": `crates/corlith-tools` (`admit`, `Registry::run`, `with_preview`, `Tool::plan`/`commit`, `agent`, `render`), `corlith-kernel/src/tools/` (`Invoker`, `bound`, `OperatorKey`, the twelve bodies), the governance module (`Actor::within`, `bound_to`, `authority`, `authority_now`, `require_now`, `require_step_up`, `two_step::require_second_factor`, the audit hash, the `token` and `front` columns, migration `system/0006_audit_credential`), `corlith-kernel/src/api/tools.rs`, `corlith-cli/src/tool.rs`, and the tests.
- `0ea5ad6`: the records (the thirty-seventh review's status table, `ARCHITECTURE.md` "Tools", `ROADMAP.md`, the guides).

The author's description, the status table, code comments and commit messages were treated as claims from an interested party. Line numbers are at `a0a0476`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.** *Confirmed by reading*: the code path was followed in the source. *Latent*: no exploit in this tree, but one guard stands where the design says there are two, or the next slice inherits the gap.

Not read line by line: `corlith-admin/tests/tools_session.rs`, `corlith-media/tests/removals.rs`, the generated `docs/guide/tool-commands.md`, and the parts of `corlith-cli/tests/tools.rs` before line 400 and after line 2000 (the reason tables and the envelope tests). They are judged by name and by the status table only.

---

## Summary

- **AD1 (dry-run read past the scope): closed at the invariant, for tool callers.** The scope is a ceiling on the actor (`governance/mod.rs:1419`), intersected in both places the gate reads an actor's authority (`authority`, `:2486`; `authority_now`, `:3622`), and a dry run now meets the same step-up as the call (`tools/src/lib.rs:495`). No path was found by which one of the twelve bodies reads or writes through the gate with the owner's authority. Residual: a handful of gate rules read the *account* directly and do not see the ceiling (AE2, latent).
- **AD2 (second factor passing for a token): closed at the invariant** for a token and an unstated origin (`governance/two_step.rs:166`–`:183`). Residual: a browser session without an authenticator still passes it without having given a password on that route, and the gate asks nothing at all of a dry-run import (AE5, latent).
- **AD3 (dry run trusting the body): closed for the path reported.** A dry run cannot reach `commit`: `Holder::run_value` (`tools/src/lib.rs:361`–`:383`) is the only caller of either half and takes the preview branch. What remains is that `plan` is write-capable: it receives the same site handle and the same bound actor as `commit`, and its purity is a test of row counts, not a property of its type (AE3).
- **The agent-front restriction is a rule about a URL, not about a credential** (AE1, Medium, latent). The same token calls `POST /api/v1/tools/<name>?confirm=true`. It protects nothing today only because nothing needs protecting: the one destructive tool is also an authority tool, which no web caller can run. It will not protect the first destructive, non-authority tool that is ported.
- **The audit hash change is sound.** The two forms cannot collide, both new columns are inside the hash, stripping them is detected, and old records hash as before (AE8 lists what is untested).
- **Rules:** no `unsafe`, no `unwrap`/`expect` outside tests, no TODO or FIXME, no prohibited product word, no other system's name, no vendor format in the added lines.

**Counts:** 0 High, 1 Medium (AE1, latent), 6 Low (AE2–AE7), 4 Info (AE8–AE11).

---

## What was checked and found as claimed

- **One decision.** `admit` (`tools/src/lib.rs:468`) is called by `Registry::run` (`:580`), by `callable` (`:562`) and by the test-only `plan_only` (`:595`); there is no early return around it in `run`. The agent route's own front check is gone (`kernel/src/api/tools.rs:210` only tells a registered name from an unregistered one). One copy of a front check remains, harmlessly: `GET /api/v1/tools` filters with `definition.on(Front::Api)` before reporting `callable` (`api/tools.rs:89`); it calls the same `Definition::on`.
- **Order of checks and what a refusal tells.** Front, permission, dry run offered, confirmation, step-up. A caller without the permission is told which permission; a caller on the agent front learns that a name is registered but not offered (a `not_found` inside a result) as against not registered (a JSON-RPC error). Tool names, permissions and flags are already public to any signed-in caller through `GET /api/v1/tools` and the OpenAPI description, so nothing is learned.
- **No forged plan.** `Plan` types are not deserialisable and no front takes one; `run_value` computes the plan and hands that same value to `commit` or to the preview. For `config.import` the commit runs the gate's import again under its lock on the same documents, so what is shown and what is done are decided twice from one input, never from a caller's report. `user.block` plans a name into an id and commits the id within one call.
- **Names.** The registry is an exact-match map of names that `valid_name` holds to lower-case `area.verb`; there are no aliases and no case folding on either web route.
- **Token scope arithmetic.** `effective_principal` (`corlith-api/src/token.rs:249`) drops the administrator flag always, and gives an unscoped token every declared permission of an administrator owner or the owner's own set; a scope entry the owner no longer holds grants nothing. `Invoker::made` (`kernel/src/tools/mod.rs:108`) sets the ceiling to exactly that set unless the principal is an administrator's own (a session). So "a token's declared permissions when it has no scope" is: everything its owner holds, as a limited authority — never full.
- **The ceiling only narrows.** `within` intersects, `bound_to` only sets flags, and both live outside `Origin`, so `from_origin` and `via` do not clear them. `importer` (`tools/defs.rs:619`) clones the invoker's actor and keeps both.
- **No regression in the admin import or the command line.** The admin page's actor is `Principal::actor()` with a session bearer; the operator has no account. The five plugin functions that also call `require_second_factor` call the password step-up first. No non-test code was found that calls a second-factor gate with a bare `Actor::user(id)`.
- **The four stop conditions of a detached deletion** (`media/src/files.rs`, `claim_while`): over the cap (abort at once), a renewal that finds the claim not its own, three quarters of the lease gone since the last successful renewal (measured from an instant taken *before* the claim and before each renewal, which errs on the safe side), and the hour's limit. The counter is released by a drop guard.

---

## Findings

### AE1 (Medium, latent; confirmed by reading). The interim agent control is on the front, and the same credential has the other front

`Definition::off` (`tools/src/lib.rs:218`–`:224`) refuses a destructive or authority-changing tool when `invoker.front() == Front::Agent`. The front is the route. A token is the same on both routes, and `POST /api/v1/tools/<name>?confirm=true` takes the confirmation from the query (`kernel/src/api/tools.rs:62`–`:77`). The unit test asserts exactly this: `thing.prune`, destructive and not an authority tool, is refused on the agent front and then "ran on the web API" for a caller that never stepped up (`tools/src/lib.rs:918`–`:920`).

Present risk: none. The only destructive tool is `config.import`, which is also an authority tool, and no web caller passes the step-up.

Failure scenario. The next slice ports `jobs.prune` or content deletion: destructive, not authority. An operator gives an agent a token. The agent's client is pointed at `/api/v1/agent`, where the tool is not offered — but the agent, or text that steers it, has any way to make an HTTP request (most agent runtimes have one) and calls `/api/v1/tools/jobs.prune?confirm=true` with the same token. `GET /api/v1/tools` even tells it the tool is `callable`. The "person's approval" the control exists to wait for is again the agent's own boolean, moved from the body to the query string.

ARCHITECTURE states the assumption ("the web API keeps `confirm=true`, whose callers are scripts a person wrote") and then lists "Destructive calls by an agent — Not offered" in its threat table as stopped. The site cannot tell a script from an agent by the route it chose.

Fix at the invariant. The boundary is the credential, not the URL. Until the approval inbox exists: a call whose origin's bearer is a token (`Bearer::Token`) is refused any tool that is destructive or changes authority on every front, unless the token is of a kind a person created for unattended scripts and that kind is recorded on the token (a flag set at creation, shown on the token pages, and recorded in the audit log). The rule belongs in `admit` beside the front rule, reading the invoker (a `may_confirm()` on `Invoker`), and `callable` then reports it. A session keeps `confirm=true`, since a person is present.

### AE2 (Low, latent; confirmed by reading). Four gate rules read the account, not the narrowed authority

The ceiling is applied where the gate computes an `Authority`. These rules look at the acting *account* beside it and do not see the ceiling. None is reachable by a tool today (none is a tool, and each sits behind a step-up no web caller passes); each becomes live the day an approved token, or a newly ported tool, reaches it.

1. **Token minting** (`kernel/src/governance/api_tokens.rs:282`–`:315`). A limited actor may mint for itself with `api.tokens.own`; the requested scopes are then checked against `plan.actor(&lock, owner.id)`, the owner's whole authority, and `scopes: None` is allowed. An actor narrowed to `api.tokens.own` could mint an unscoped token of its owner: a credential wider than the one that asked. Fix: an actor with a ceiling mints only scoped tokens, each scope inside the ceiling.
2. **The takeover rule's self exemption** (`governance/mod.rs:2573`): "changing one's own account is not a takeover". For a narrowed actor the account holds more than the actor does. A token scoped to `user.administer`, of an administrator, could change its owner's address or password once `update_user` or `set_password` is callable — and then sign in as the administrator. Fix: with a ceiling, the actor's own account is guarded like any other (the ceiling must cover its roles).
3. **Own-account two-step changes** (`governance/two_step.rs:149`): `refuse_nothing` only. Same shape.
4. **Self-demotion checks** (`governance/mod.rs:2740`, `:3385`) are skipped for a narrowed administrator, because they test `Authority::Full`. Harmless while the limited-actor rules refuse the same changes; noted so the pair is read together.

Fix at the invariant: give `Actor` one question, "does this actor stand for its whole account?", false whenever a ceiling is set, and have every rule that exempts or trusts "self" ask it.

### AE3 (Low; confirmed by reading). `plan` can write; only a row-count test says it does not

`Tool::plan` receives `&AppContext` and the invoker bound exactly as for `commit` (`tools/src/lib.rs:375`, `:581`). Nothing in its type prevents a write. A plan of a writing tool that calls a gate function commits and records, in a dry run too. `ConfigImport::plan` is one boolean away from that: it calls `governance::import_config(.., true)` (`kernel/src/tools/defs.rs:652`), the same function `commit` calls with `false`.

The guard is the test `every_tools_plan_changes_nothing`, which compares the row count of every table, three counters and the audit total, as the operator, for the registered tools with one sample input each. It misses an update in place outside the gate (the ROADMAP says so), a write to the cache, the file system (the import's dry run stages documents on disk), outbound mail or a job whose row is gone before the second count, and a plan that writes only for some inputs or some callers.

Fix at the invariant, in two steps. First, cheap and sufficient for the gate: the executor binds the invoker *for the plan* as read-only whatever the definition says (`bound_to(definition.authority, false)`), and binds it to the definition only for `commit`. The gate then refuses any record during a plan, so no gate change can commit from one — a dry run included — by construction. A dry-run import records nothing and is unaffected. Second, for writes outside the gate: hand `plan` a view of the site whose database handle is a read-only transaction.

### AE4 (Low; confirmed by reading). The binding covers the gate; a body writes around it freely

`Invoker::bound` narrows the *actor*. A tool body holds the whole `AppContext`:

- `ctx.config.set(name, data)` and `delete` are public and ask for no witness (`corlith-entity/src/config.rs:485`, `:509`). A tool declared `read` could rewrite a configuration document: no gate, no record, and no change in any row count, so `every_tool_records_what_its_definition_declares` passes it.
- `crate::pages::clear_all(&ctx.cache)`, the job store, the key-value store, mail and the file store are likewise direct.
- A body may pass any actor it likes. `Actor::system()` and `Actor::operator()` are public and used throughout the kernel; kernel services called from a body act as the system on their own (paths, languages, text formats, cards). They carry neither the ceiling nor the binding.

So "a `read` tool writes nothing" is true of the gate only, and the status table's "its change rolls back" is inexact in both directions: for the `run_action` family (`governance/mod.rs:869`) the first record is refused before the operation starts, so there is nothing to roll back; for a write outside the gate nothing is rolled back.

Accounts and roles are held properly: their stores need the gate's witness. The gap is every store that does not.

Fix at the invariant: the same read-only view as AE3 for a tool declared `read`, for both halves; and a syntax-tree scan of `tools/defs.rs`, as the step-up scan already does, that fails a body naming `Actor::system`, `Actor::operator`, `Actor::unattended` or a direct write of a store that has a gate function. Before package tools exist this must be a property of the handle they are given, not a scan.

### AE5 (Low, latent; confirmed by reading). Two places where the executor is still the only guard of an import

1. `require_second_factor` returns `Ok` for a `Bearer::Session` origin that has not stepped up when the account has no authenticator (`governance/two_step.rs:172`–`:182`). That is right for the admin page, which took the password itself a few lines earlier. The gate cannot tell that page from a browser session calling `POST /api/v1/tools/...` with a CSRF token, which gave no password. Today `admit` refuses it (the tool says `authority`) or the binding does (it does not). A gate that could tell would not depend on either: have the admin page pass proof that it took the password (the `SteppedUp` value that `two_step::step_up` already makes), and refuse a session without it.
2. `import_config` asks nothing of a dry run (`governance/mod.rs:3653`: the second factor is inside `if !dry_run`), not even `refuse_unbound_authority`. The read is now narrowed to the scope, which is what AD1 needed. Inside the scope it is still an equality oracle on stored secrets — `restore_secrets` runs before the comparison — while `config.export` redacts those secrets for the same caller. Only the executor's step-up keeps a `config.administer` token from it. Fix: the dry run reports a document that carries a secret field as changed-or-not without comparing the secret, or the gate holds the dry run to `require_step_up` as it holds the import.

### AE6 (Low; confirmed by reading). "Which token" and "the scope travels on the actor" are true of the tool fronts only

`Origin.token` is set by the API's gate, and reaches the audit record when the handler passes the caller's origin on: the tool fronts and `revoke_current_token` do. A stage move made through the content API with a token is recorded with `Actor::principal(principal)` and a default origin (`kernel/src/stages/items.rs:1020`–`:1035`): no token, no address. Likewise the ceiling is set by `Invoker::made` and nowhere else; `Principal::actor()` (`kernel/src/principal.rs:29`) and the API handlers build actors without one. No scope bypass follows today, because those handlers check the narrowed principal before they act and the gate functions they reach are step-up gated. The records read more broadly than this (see "Record accuracy").

Fix at the invariant: build the actor of every API request in one place, from the `Caller` — origin, token and ceiling together — and let handlers obtain an actor no other way.

### AE7 (Low; confirmed by reading, store behaviour suspected). Media: a renewal that hangs is not a renewal that fails

`claim_while` awaits `renew_claim` inside the timer's branch with no deadline of its own (`media/src/files.rs`, the `sleep_until(next)` arm). "Renewals have failed until a quarter of the lease is left" is checked only when the timer fires again. If the database accepts the connection and does not answer, the loop is parked in that await: the lapse check, the hour's limit and the deletion's own end are all unobserved, the claim runs out, and the deletion runs on past it — the case the change set out to end. The test simulates a failure that returns at once. Fix: race the renewal against `lapses_at` (`timeout_at`), and treat the timeout as the stop.

The residual the author records — a request a remote store already received may be carried out after the claim ran out — is not bounded by the final pass. That pass deletes the key once more; it removes late bytes, it does not restore an object a late deletion removed from under a new writer. What bounds it is time only: the stop leaves at least a quarter of the lease (75 seconds) between the abort and the lapse. Whether a new writer can ever be given the same key was not determined.

### AE8 (Info; confirmed by reading). The audit hash: sound, with three things untested

`Content::hash` (`kernel/src/governance/audit.rs:217`–`:244`) serialises a JSON array whose first element is the form's name. The first form has fifteen elements, the second seventeen and another name, so no record of one form can equal a record of the other. `token` and `front` are the last two elements of the second form, so both are covered, and (`null`, front) differs from (token, `null`). Which form a record uses is decided by its own columns at verification as at writing:

- nulling both columns of a second-form record makes verification compute the first form, which does not match the stored hash: detected, as a hash mismatch at that record;
- adding a token to a first-form record is detected the same way;
- recomputing the hash as well breaks the next record's `prev_hash`; rewriting every later record is the limit the module already documents (compare the head with one kept elsewhere).

Records written before the migration have both columns `NULL`, read as `None` on every backend (nullable columns, no default; the token is a UUID's text and the front a source's name, so neither is ever the empty string). The chain continues across the migration and may mix forms freely. The token column holds the token's id; neither the secret, its digest nor its prefix is written. It is shown to every holder of `audit.view` with the address and session digest, stated in `actions.rs` and `Readers`, and classified in the column tripwire.

Untested: (1) no test nulls or alters `token` or `front` in a stored record and expects verification to fail — the downgrade case is shown by reading only; (2) an older binary verifying a chain that holds second-form records reads fifteen columns and reports a break that is not one — worth a line in the upgrade notes, since `corlith audit verify` is what an operator runs when worried; (3) the form's name is derived, not stored, which is fine while there are two.

### AE9 (Info; confirmed by reading). `OperatorKey` guards one constructor

A static flag swapped once (`kernel/src/tools/mod.rs:43`–`:49`), claimed first thing in `run_main` (`cli/src/lib.rs:828`) and passed down by reference; the key is neither `Clone` nor constructible elsewhere, and `serve` runs in the same process after the claim, so a later `claim()` there gets nothing. As described. Three limits:

- `Actor::operator()` is public and needs no key. Any linked crate calls the gate as the operator directly, as eleven command modules of the binary do. The key keeps linked code out of the *tools* as the operator, not out of the operator's authority.
- A host that embeds the kernel without `corlith_cli::main` has no claim made; the first caller of `claim()` wins.
- `OperatorKey::testing`, `Invoker::of` and `plan_only` are behind the `testing` feature, enabled only from `[dev-dependencies]`; a plain `cargo build --release -p corlith-cli` does not contain them. A binary produced by an invocation that also builds test targets (`cargo test`, `cargo build --all-targets`) does, by feature unification. The release pipeline should build the binary alone, and the binary can refuse to start if the kernel reports the feature (a public constant from `cfg!(feature = "testing")`).

### AE10 (Info; confirmed by reading). Agent output and terminal output: small residuals

- The marker value is eight bytes from `rand::random` (`tools/src/agent.rs:91`), a cryptographic generator: unguessable to stored text, which cannot write `<` in any case. The test only shows two responses differ, which a counter would pass.
- `ascii_json` (`:74`) covers keys, values and the refusal envelope alike, since it runs over the whole serialisation. DEL (U+007F) is ASCII and passes as written; it cannot affect the markers.
- `render::steers` omits U+061C (a bidirectional mark) and U+2028/U+2029 (line and paragraph separators, which can break a table row on some terminals). `printable` does not escape a backslash, so a stored literal `\u{1b}` prints the same as an escaped control character: ambiguous to the eye, not dangerous.

### AE11 (Info). Rules

Added lines of `crates/*/src`, the guides, ARCHITECTURE and ROADMAP were searched. No `unsafe`. Every `expect` is in a test module or in `step_up_coverage.rs`, which is `#[cfg(test)]`. No TODO, FIXME, `todo!` or `dbg!`. No prohibited product word, no other system's name, no model vendor's name or format; the Model Context Protocol is named as a public specification by revision.

---

## Tests that do not prove their claim

The exploit tests were shown by reverting guards, not by running against `783f8bd`. Reading each against the vulnerable behaviour: the AD1 pair, the AD2 test, the AD4 unit test and the AD8 pair would each have failed there, so they discriminate. The gaps:

| Claim | Test | What it would still pass |
|---|---|---|
| A plan changes nothing (AD3) | `every_tools_plan_changes_nothing` | An update in place, a cache, file-system or mail write, a write for another caller or input (AE3). As the operator only |
| A `read` tool's change rolls back (AD8) | `ad8_a_tool_declared_read_writes_nothing_through_the_gate` | The fake's operation is `async { Ok(()) }`: there is no change whose absence is asserted, only the refusal and the audit count. A gate function that wrote before its first record would pass. No read-bound actor is run against a function that writes inside the lock |
| A read changes no row (AD8) | `every_tool_records_what_its_definition_declares` | Row counts: a direct `config.set` (AE4) |
| Scope holds every write (AD1) | `ad1_the_gate_holds_every_write_to_the_callers_scope` | Asserts `is_err()` with no kind; the owner's counterpart shows the inputs are valid, so this is weak rather than wrong. No case for the four rules of AE2 |
| Only the binary is the operator (AD9) | `only_the_binary_claims_the_operators_key` | Scans for `claim`; `Actor::operator()` anywhere passes |
| The marker is unguessable (AD5) | `every_response_draws_its_own_marker` | A counter |
| The hash detects stripped columns (AD6) | none | AE8 |
| List and executor agree (AD7) | `the_list_and_the_executor_make_one_decision` | Fakes, confirmed real calls only; dry runs are not compared with a list, and the web list's own front filter is outside it |
| A deletion never outlives its claim (AD12) | `ad12_a_deletion_whose_claim_cannot_be_renewed_is_stopped_before_it_lapses` | A renewal that hangs (AE7) |
| The agent control (AD4) | the unit test | It asserts the tool runs on the web API for the same caller (AE1) |

No test drives a browser session through a mislabelled tool, and none calls a dry-run import as a session (AE5).

**The one flaky report** (`every_tool_records_what_its_definition_declares`, SQLite, once, under a mutation). A nondeterminism is visible by reading. For each reading tool the test takes `snapshot()` — the row count of every table of the site — runs the tool, and takes it again, directly after the changing tools before it in `sample_inputs` (`cache.clear`, `user.create`, `role.create`, `config.import`). The application under test has work that lands on its own time: invalidations deferred to a spawned task "once a connection is free" (`kernel/src/pages.rs:213`), the pending-invalidation retry every five seconds (`:748`), and whatever the import's deferred events and the job runner write. A row written by such a tail between the two snapshots of a later *read* is reported as "reads but changed rows"; on SQLite, with one writer, tails land later. Which tail it was cannot be told by reading. The same race is in `every_tools_plan_changes_nothing`, less exposed. The test should settle the application's tracked tasks before each snapshot, or count only tables no background work writes.

---

## Record accuracy

- **ARCHITECTURE, threat table, "Destructive calls by an agent — Not offered".** True of the route. An agent's token reaches the web API route, where `confirm=true` is read (AE1). Say that the control is by front, that it holds today only because no destructive tool is callable by any web caller, and what the boundary will be.
- **ARCHITECTURE, "An agent principal exceeding its token's scope … so no tool body can read or change past it".** True of what a body reads and changes *through the gate's authority*. A body reads by permission alone where it uses a service directly (`role.list` lists every role), and can write around the gate (AE4).
- **ARCHITECTURE, "A definition that understates its body … none for a read, and no row changed".** No row *count* changed. The ROADMAP's item (e) has it right.
- **ARCHITECTURE, "A token is never an administrator's full authority, even unscoped" and "The caller's scope travels with the actor".** Of an actor a tool front built. Other API handlers build actors without a ceiling (AE6).
- **ARCHITECTURE and the agent guide, "the audit record names the API token".** For changes made through the tool fronts. A token's stage move names neither token nor address (AE6).
- **Status table, AD8: "its change rolls back".** See AE4.
- **Status table, AD3, and ARCHITECTURE "That a plan changes nothing is tested, not assumed … compares the rows of every table".** Compares the row counts.
- **ROADMAP, Phase 3: "findings AD1–AD14 are fixed".** AD10 is recorded as undecided two lines below, and the line itself says "awaiting independent verification". "Addressed" is the accurate word.
- **`files.rs`, `claim_while`: "so it never runs on past its claim".** Unless a renewal hangs (AE7).
- The agent guide's sentences on the step-up, dry runs, `structuredContent` and attribution are accurate as written, and plainly say a destructive tool takes `confirm=true` on the web API.

---

## What could not be determined by reading

- Whether the tests pass, on any database; whether each recorded mutation fails as the table says.
- Which background write produced the flaky failure, and under which mutation.
- Whether any gate function other than the `run_action` family writes and commits before its first record, which is what "a read-bound actor writes nothing through the gate" rests on. The functions followed (`create_user`, `set_user_status`, `create_role_with_grants`, `import_config`, `run_action`, `run_account_action`) record inside the lock or before the operation.
- Whether a storage key can be given to a new writer after a removal's claim lapses, and how a remote store treats a deletion whose connection was dropped (AE7).
- Whether a statement on a stalled database connection returns an error in bounded time on each backend (AE7 depends on it not doing so).
- Whether release artifacts are built by an invocation that excludes test targets (AE9).
- How the admin audit page and the audit export present the two new fields (the ROADMAP says the page does not show them yet).

---

## Verdict

**Go with conditions** for adding this tree to the main branch.

The three Medium findings of the thirty-seventh review are closed where they were reported, at the gate rather than in each body, and no bypass of the new mechanisms was found that a caller can use in this tree. The slice remains safe for the reason the last review gave: no web or agent caller can change authority or destroy anything, with any credential.

Conditions, before the main branch:

1. **AE1, the record:** ARCHITECTURE's threat table and the "Who may call what today" paragraph say that the agent restriction is by route, why it holds today, and that it must become a rule on the credential before any destructive, non-authority tool is ported. A ROADMAP line under item (c) says the same.
2. **AE3, the first step:** the executor binds the plan's invoker read-only at the gate. It is a few lines, it makes "no gate change from a plan or a dry run" a fact, and it removes the one-boolean distance in `ConfigImport::plan`.
3. **Records:** the other corrections under "Record accuracy".

Before the next slice ports any tool:

4. **AE1, the rule:** destructive and authority tools refused to a token on every front, in `admit`, until the approval inbox; a test with the fake `thing.prune` on the web API as a token.
5. **AE2:** the ceiling in token minting and in the self exemptions, each with a test using the approved-token invoker.
6. **AE4:** a read-only site view for `plan` and for `read` tools, and the body scan for foreign actors and direct store writes.
7. **AE5, AE6, AE7** and the test gaps in the table, including a settled snapshot in the two whole-site tests.

---

## For the human reviewer

Seven places to read yourself, and the question to ask at each.

1. `crates/corlith-tools/src/lib.rs:214`–`:230` (`Definition::off`) beside `crates/corlith-kernel/src/api/tools.rs:60`–`:77` and `:117`–`:139`. *An agent holds a token. What stops it from calling the web API route with `confirm=true` — and is "which URL it used" something the site should ever treat as "a person approved this"?*
2. `crates/corlith-tools/src/lib.rs:361`–`:383` (`run_value`) and `:567`–`:583` (`run`). *`plan` gets the same site and the same bound invoker as `commit`. What, other than a test of row counts, stops a plan from writing? Should the plan's actor be read-only at the gate?*
3. `crates/corlith-kernel/src/governance/mod.rs:1412`–`:1449` (`within`, `narrowed`) with its two users at `:2486` and `:3622`, then `crates/corlith-kernel/src/governance/api_tokens.rs:282`–`:315` and `governance/mod.rs:2562`–`:2575`. *The ceiling narrows `Authority`. Where does the gate look at the account itself — "is this me?", "what does the owner hold?" — and is a narrowed token "me"?*
4. `crates/corlith-kernel/src/tools/mod.rs:105`–`:119` (`made`) and `crates/corlith-kernel/src/principal.rs:26`–`:31`. *Why does a tool call get a narrowed actor and every other API call a plain one? Should there be two ways to turn a request into an actor?*
5. `crates/corlith-kernel/src/governance/two_step.rs:158`–`:183` beside `crates/corlith-admin/src/config.rs:176`–`:211` and `governance/mod.rs:3645`–`:3660`. *A session that never gave its password on this route passes this check when the account has no authenticator. What tells the gate the admin page took the password? And what does a dry run of an import compare a guessed secret against?*
6. `crates/corlith-kernel/src/governance/audit.rs:214`–`:244` and `verify_on` below it. *Take a record with a token, null the token column by hand: which line notices? Is there a test that does it?*
7. `crates/corlith-kernel/src/tools/defs.rs`, any body, with `crates/corlith-entity/src/config.rs:485` open beside it. *The body holds the whole site. Which stores can it write without the gate, and what would the audit log show if a tool declared `read` did?*

---

## Status of the findings (fix pass, written, awaiting independent verification)

Fixed on the worktree branch on top of `c94892d`. **Written, awaiting independent verification; human review still outstanding.** Every exploit test below was first run against the unfixed code — `c94892d` with only the new tests (and, for AE7, the new test hook) added, in a scratch export outside the tracked tree, removed afterwards — and failed there, as noted. Then each guard was reverted on the fixed code to see its test fail again (mutations, table at the end).

| Finding | What changed | Tests (exploit tests failed on `c94892d`) |
|---|---|---|
| AE1 | The credential decides, not the route. `admit` refuses every tool that is destructive or changes authority to an invoker no person is present for — `Invoker::person_present`, false for an API token (`Bearer::Token`) on every front —, after the permission and dry-run checks and before the confirmation and the step-up (`corlith_tools::TOKEN_NEEDS_APPROVAL`, access denied); `callable` reports it. A session keeps `confirm=true` and the step-up; the command line keeps `--yes`. The agent front's own rule (`Definition::off`) stays. The unit test that asserted a destructive fake ran for a caller that never stepped up on the web API is replaced by one that refuses a token on every front and runs it for a session and the command line. ARCHITECTURE's threat table and "Who may call what today", the agent guide and ROADMAP item (c) say so | cli `ae1_a_token_is_refused_what_destroys_or_changes_authority_on_every_front` (a destructive, non-authority fake `cache.purge` as a token on all three fronts — **failed on `c94892d`: it ran**; the real route `POST /api/v1/tools/config.import?confirm=true` and `?dry_run=true` with a token answer 403; a session runs the fake); tools unit `a_token_is_refused_what_destroys_or_changes_authority_on_every_front`, `the_decision_makes_each_check`, `the_list_and_the_executor_make_one_decision` (now with token invokers) |
| AE2 | One question, `Actor::is_unnarrowed_self(account)` — false whenever a ceiling is set —, asked by every rule that exempts or trusts "self": the takeover rule (`guard_account`), the enrolment-credentials rule of `update_user`, own two-step changes (`two_step::own_account`: no scope grants them, so a narrowed actor never makes one), and token revocation (a narrowed actor revokes only the token it acts with, or with `api.tokens.administer`). Token minting: a narrowed actor mints no unscoped token, and every requested scope must be held by the owner **and** by the actor's own (narrowed) authority. The self-demotion checks of `update_user` and `delete_role` ask whether the account is an administrator's, not whether the actor's authority is full. Rules that refuse a change to oneself (block, delete, demote) keep asking `user_id`, so a narrowed actor meets them | kernel `ae2_a_narrowed_actor_mints_nothing_wider_than_itself` (**failed on `c94892d`: an unscoped token was minted**), `ae2_a_narrowed_actor_is_not_its_owner_for_the_takeover_rule` (**failed: its owner's password changed**), `ae2_a_narrowed_actor_changes_no_two_step_setting_of_its_owner` (**failed: cancelled**), `ae2_a_ceiling_makes_an_actor_never_its_whole_account` |
| AE3 | `plan` receives a read-only view by type: `Tool::plan(&self, site: &C::Reads<'_>, input)`, `Tool::commit(&self, site: &C::Writes<'_>, plan)` over the new `corlith_tools::Site` trait; the kernel's `tools::Reads` holds no public context, pool, gate transaction or writing service and has no method that writes. The executor binds the plan's invoker to reading whatever the definition says (`Invoker::planning`: `bound_to(authority, false)`), so a change through the gate from a plan is refused too. `ConfigImport::plan` calls the gate's `preview_import`, which shares the import's checks (`check_import`) but has no write path (not `import_config(.., true)`). The purity test is the second line of defence: it compares the **content** of every schema-declared column of every row (settled first), as four kinds of caller | cli `every_tools_plan_changes_nothing` (the operator, a stepped-up session, a token, an approved token; plans and dry runs); a write of a row from a plan does not compile (no test can show it run). *Corrected by the thirty-ninth review (AF6):* the property covers rows and the gate only; `Reads::preview_import` takes the gate's lock and stages the documents, stored secrets included, in a temporary directory |
| AE4 | A tool body gets no `&AppContext`: its commit gets `tools::Writes`, whose writes (`clear_caches`, `create_user`, `set_user_status`, `create_role`, `import_configuration`) each act as the commit's bound invoker through the gate. `Actor::system()` is crate-private (tests use `Actor::testing_system()`, `testing` feature), `Actor::operator` needs the operator key (AE9). A syntax-tree scan of `tools/defs.rs` fails a body naming the context, the database or pool, the gate's module or lock, or an actor (`tools/scan.rs`, with planted bodies it must catch). "Its change rolls back" is corrected in the thirty-seventh review's table and ARCHITECTURE to what happens: the read-bound actor's first record is refused — before the operation for the `run_action` family, rolling back the lock's writes for the functions that record last | kernel `no_tool_body_reaches_past_its_handle`, `the_scan_finds_a_body_that_writes_around_its_handle`; cli `ad8_a_tool_declared_read_writes_nothing_through_the_gate` (now a real cache clear whose absence is asserted, with a writing counterpart that does clear), `ad8_a_read_bound_actor_leaves_no_row_a_gate_function_wrote` (a role row written inside the lock is rolled back) |
| AE5 | `require_second_factor` lets a session through only with `Actor::with_password(proof)` — `step_up::PasswordConfirmed`, made only by `confirm_password` — or a recent step-up, never on the absence of an authenticator; the plugin gates carry the proof their own password step-up made. The admin's import **and its preview** take the password and pass the proof (the preview form now asks for the password: frontend, its unit test and its browser test changed). The dry run (`preview_import`) asks the same second factor at the gate, and reports a secret document sent with a value as updated without comparing it with the stored secret (one sent `REDACTED` keeps the stored value: unchanged) | kernel `ae5_a_session_that_gave_no_password_imports_nothing` (**failed on `c94892d`: it imported**), `ae5_a_dry_run_import_asks_what_the_import_asks` (**failed: a token's dry run reported**), `ae5_a_dry_run_compares_no_secret` (**failed: `[false, true]`, an equality oracle**); cli `ad2_…` (a session without the proof now refused, with it passes); admin `config.rs` (a preview without the password, or a wrong one, reports nothing) |
| AE6 | One constructor of a request's actor, `Actor::for_request(principal, origin, source)`: a token's carries its id and is narrowed to its scope. `Caller::actor` (every API handler and the tool fronts; `revoke_current_token` uses it) and the admin's `Principal::actor` call it. The API's gate runs every request inside `governance::acting_for_request`, so a service that records without being handed an actor (`stages::items::record`, a stage move) records the request's actor (`request_actor`). A tripwire fails any server source outside the gate's module that builds an account's actor from a principal or an id, or calls `for_request` outside the two extractors. corlith-api's documented behaviour does not change: no API handler builds an actor but `revoke_current_token`, whose own-token revocation the narrowed-actor rule keeps | kernel `ae6_a_tokens_stage_move_names_the_token` in `api_stages.rs` (**failed on `c94892d`: the record named no token**), `ae6_no_other_constructor_builds_a_requests_actor`, `ae6_a_tokens_request_actor_carries_its_token_and_scope` |
| AE7 | (`corlith-media`) every await of `claim_while` has a deadline: a renewal is raced against the point where a quarter of the lease is left and counts as failed if it has not answered (`timeout_at`), the release after the deletion's end against a quarter of the lease. After a stop the key is looked at once more a lease after the old claim's end as this process reckons it (again every quarter lease only while a write holds it, up to the hour's limit; *corrected by the thirty-ninth review, AF8:* one look, a landing after it is not caught); an object a file's row names that is missing is logged and reported (`RemovalReport::lost`), and a rendition is rendered again on its next request. The residual is recorded in ARCHITECTURE and ROADMAP: a late remote deletion landing on a fresh object is bounded only by the time left on the claim at the stop, detected afterwards, not prevented; the look-again is in memory only | media `ae7_a_deletion_whose_claim_renewal_hangs_is_stopped_before_it_lapses` (**failed on `c94892d` with only the hang hook added: never stopped**; run in the fix's own worktree before the fix), `ae7_a_late_deletion_landing_on_a_fresh_rendition_is_found_and_reported` (needs the new report field: shown by mutation) |
| AE8 | Each audit record stores the form its hash was computed in (`form`, migration `system/0007_audit_form` on every backend, classified in the column tripwire); verification uses it, derives it for older records, and for a form it does not know says the record "was written by a newer version of Corlith … verify the chain with that version" — not intact, not called changed. The self-hosting and command-line guides say an older release verifying a newer chain reports a break. *Superseded by the thirty-ninth review:* the stored form was believed over the columns, so a token and a front could be written into a first-form record (AF1), and the unknown form was taken at the row's word and ended verification (AF2) | kernel `ae8_stripping_or_altering_the_token_or_front_breaks_the_chain` (drops the append-only triggers as an attacker with the credentials would; nulls or alters `token`, `front`, both, and the form: each breaks the chain at that record, putting it back mends it; an unknown form is "written by a newer version") |
| AE9 | `Actor::operator(&OperatorKey)`: the binary's commands are handed the key down from `run_main`; tests use `Actor::testing_operator()` (`testing` feature). The embedding case is documented (ARCHITECTURE "Tools", the key's doc). `cargo xtask release-features` fails if `cargo tree -e features -p corlith-cli --no-dev-dependencies` enables any workspace crate's `testing`, `observe` or `statement-count` feature (it enables none today) | cli `only_the_binary_claims_the_operators_key` (now also fails while `Actor::operator(` is called outside the binary's commands and the kernel's invoker, or a testing constructor is named by a server source; with a planted source it must catch); xtask `the_release_check_finds_test_only_features`; `cargo xtask release-features` run: no test-only feature |
| AE10 | The marker's nonce is 128 bits asked of the operating system's generator (`rand::rngs::SysRng`; the thread's cryptographic generator only if that fails). DEL is escaped in agent JSON. `render::steers` covers U+061C, U+2028 and U+2029 | tools unit `every_response_draws_its_own_marker` (64 draws: 32 hex digits, consecutive ones differ in at least 16 digits and share no 8-digit prefix, the source asks `SysRng` — **failed on `c94892d`: 16 digits**), `agent_json_escapes_del` (**failed: DEL as written**), `bidirectional_marks_and_separators_are_escaped` (**failed: U+061C as written**) |
| AE11 | Rules: no `unsafe`, no `unwrap`/`expect` outside tests, no TODO/FIXME, no prohibited product word, no other system's name | — |

**Tests that did not prove their claim.**

| Gap | Now |
|---|---|
| AD8 "read" fake did nothing | `ad8_a_tool_declared_read_writes_nothing_through_the_gate`: the fake really clears the caches; a cached value survives the refused call and is recomputed only after a writing tool's clear. `ad8_a_read_bound_actor_leaves_no_row_a_gate_function_wrote`: a function that writes inside the lock before recording leaves no row |
| AD9 scan only looked for `claim` | `only_the_binary_claims_the_operators_key` fails while `Actor::operator(` is used outside the binary's commands (and the kernel's invoker and definition) |
| AD12 lapse test did not hang | `ae7_a_deletion_whose_claim_renewal_hangs_is_stopped_before_it_lapses` |
| AD1 writes test asserted no kind | `ad1_the_gate_holds_every_write_to_the_callers_scope` asserts each refusal's kind (a validation error on `roles` / the grants, access denied for the administrator's account) |
| AD5 marker test passed a counter | `every_response_draws_its_own_marker` (AE10) |
| AD6 no test stripped the columns | AE8's test |
| The race in `every_tool_records_what_its_definition_declares` | Every snapshot settles the application's own work first (`pages.settle()`, the pending invalidations retried, the address follow-ups an authority change records carried out by the application's runner) and compares row content; the read-through cache's entries are compared by key (a read may refill one). The tail that raced was found: a `path_follow_ups` row of `role.create` carried out between a read's two snapshots (1 failure in 30 runs before the follow-ups were settled). After: both whole-site tests run 30 times on SQLite, 30 passed |

**Record corrections.** ARCHITECTURE: the threat table's "Destructive calls by an agent", "An agent principal exceeding its token's scope", "A definition that understates its body", "Which credential acted"; "Who may call what today"; "The caller's scope travels with the actor"; "a plan changes nothing … compares the rows" (now content, as four callers); the media removal residual (AE7). The thirty-seventh review's status table: AD8 "its change rolls back" and AD3 "rows" (row counts). ROADMAP Phase 3: "fixed" → "addressed", AD10 named as an owner decision; item (c) the interim control on the credential; item (e) of the thirty-seventh review's remains. `files.rs`, `claim_while`: the comment says what holds now. The agent guide: the token rule and attribution.

**Mutations** (each guard reverted on the fixed code, the tests run, the guard restored). The kernel guards were reverted together in one build — AE2's `is_unnarrowed_self` ignoring the ceiling and both minting checks, AE5's password proof, the dry run's second factor and its secret rule, AE6's request scope around API requests, AE8's unknown-form check —: on SQLite and Postgres every AE2, AE5, AE6 and AE8 test above failed (9 of 10 in `thirty_eighth_review.rs`, the remaining one being the source tripwire, and `ae6_a_tokens_stage_move_names_the_token`). Being one build, each test's failure is not shown to come from its own guard alone. AE1's `person_present` check reverted alone: the tools unit tests `a_token_is_refused_…` and `the_decision_makes_each_check`, and cli `ae1_…` and `a_destructive_tool_needs_confirmation_and_authority_needs_step_up`, failed on SQLite and Postgres. AE7 (media): renewal without `timeout_at`, and `verify_after_stop` returning at once, each failed its test on SQLite and Postgres. AE10: shown failing on `c94892d`. Not mutated: AE3 and AE4 (their guarantee is the handles' types; the scans carry planted samples they must catch), AE9 (the scan carries a planted source).

**Existing tests whose expectation changed, and why** (each to the stronger behaviour, none weakened): cli `a_destructive_tool_needs_confirmation_and_authority_needs_step_up` (a token is now refused before confirmation and the step-up are asked — 403 instead of 422; confirmation and the step-up are asserted for a session and the operator instead), `ad1_a_scoped_tokens_dry_run_import_learns_nothing_past_its_scope` (403 for a token instead of the step-up's 422), `ad2_a_token_never_passes_the_imports_second_factor_whatever_a_tool_says` (a session without the password proof is now refused; with it, it passes), `ad1_the_gate_holds_every_write_to_the_callers_scope` (the refusal's kind asserted); tools unit `the_agent_front_is_offered_nothing_destructive_or_authority_changing` (its assertion that a destructive fake ran on the web API for a caller that never stepped up is removed: AE1 makes that the token's refusal, asserted by the new test); kernel `fourteenth_review::e6_a_partial_import_neither_revokes_translate_grants_nor_is_refused` (the session's import carries the password proof, as the admin page now gives it); admin `config.rs` (previews send the password). The web API's documented behaviour otherwise is unchanged: corlith-api's own suite was run unchanged.

**Run after the last code change** (`cargo test --all-features --no-fail-fast -p corlith-tools -p corlith-kernel -p corlith-admin -p corlith-cli -p corlith-api -p corlith-media -p corlith-i18n -p xtask`, each database in turn): SQLite 1511 passed, 1 failed — `corlith-media` `deadlock::aa5_a_file_released_between_the_read_and_the_lock_does_not_deadlock`, which fails on `c94892d` too (ROADMAP open item); Postgres 1512 passed; MySQL 1512 passed; MariaDB 1511 passed, 1 failed — `corlith-admin` `search::searches_are_limited_per_client_and_account` (a rate-limit timing test), which passed three times out of three when run again alone. `cargo clippy --workspace --all-targets --all-features -- -D warnings` and `cargo fmt --all --check` clean; `cargo xtask release-features` passes; the frontend's config page unit tests (vitest), `tsc` and `eslint` pass. Not run: the browser end-to-end suite (the import spec was changed for the preview's password), fuzz targets, CI workflows.
