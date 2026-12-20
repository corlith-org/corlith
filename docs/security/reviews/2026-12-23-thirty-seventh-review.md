# Thirty-seventh security review — 2026-12-23

**Nothing was executed.** No cargo, test, build or migration command was run, and no branch or commit was checked out. Everything below comes from reading `foundation` at `313a0ad` with `git diff cc6df37 313a0ad`, `git show`, `git log`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.**

- `57da8ea` "Add typed tools with one executor and three fronts": the main subject. `crates/corlith-tools` (executor, agent shapes, OpenAPI, rendering), `corlith-kernel/src/tools/` (`Invoker`, the twelve tool bodies), `corlith-kernel/src/api/tools.rs` (web and agent fronts), `corlith-cli/src/tool.rs` (command-line front), `corlith-cli/tests/tools.rs`, and the records (`ARCHITECTURE.md` "Tools", `ROADMAP.md`, the guides).
- `6cb7f14` "Close the thirty-sixth review's findings": a targeted check of AC1–AC3 only.
- `313a0ad`: the merge.

The existing pieces the slice leans on were read as far as the slice uses them: `governance` (`Actor`, `Origin`, `Bearer`, `require_step_up`, `require_now`, `authority_now`, `import_config`, `create_user`, `set_user_status`, `create_role_with_grants`, `run_action`, `two_step::require_second_factor`, the step-up coverage table), the web API gate (`api/mod.rs`, `api/auth.rs`, `handlers::read_body`, `corlith_api::body::decode`, `token::effective_principal`) and `AccessService`.

The author's description, the ARCHITECTURE section, code comments and commit messages were treated as claims from an interested party. Line numbers are at `313a0ad`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.** *Confirmed by reading*: the code path was followed in the source. *Latent*: no exploit in this tree, but one guard stands where the design says there are two, or the next slice will inherit the gap.

---

## Summary

- **Is the executor the only path?** To the *tool bodies*, yes: the twelve types are private to `corlith_kernel::tools::defs`, `tools::run` and `Registry::run` are the only callers, and the only invoker constructors compiled into a release are `Invoker::operator()` (public) and `Invoker::caller()` (crate-private, called by the two web handlers with a `Front` constant). To the *operations*, no, and the record should not say so: the admin interface still calls `governance::create_user`, `import_config`, `export_archive` and `run_cache_action` directly (`corlith-admin/src/people.rs:166`, `config.rs:107`, `:171`, `:211`, `caches.rs:53`). Those paths have their own handler checks and the same gate. The true choke point for changes remains the authority gate; the executor is a second layer in front of it for three of the four fronts. No path through the assistant, a plugin host function or a job to these operations was found.
- **No web or agent caller can change authority today, tokens or sessions.** `api/auth.rs:134` and `:172` build every API caller's `Origin` with `stepped_up: false`, so `require_step_up` refuses every account on these fronts. `user.create`, `user.block`, `user.unblock`, `role.create` and a real `config.import` run only from the command line. This is stricter than the records say (they say a session that stepped up may) and it is what makes the slice safe to land.
- **One scope bypass was found** (AD1, Medium): a dry run of `config.import` reads through the token owner's whole authority, not the token's scope. It is the gap the author says `Invoker::authority` closed for `config.export`, left open on the tool next to it.
- **One guard stands alone where two are implied** (AD2, Medium, latent): for `config.import` the executor's `authority` flag is the only thing that refuses a token. The gate's own check passes a token actor.
- **A dry run switches off confirmation and step-up and then trusts the tool body** (AD3, Medium, latent).
- **Agent self-confirmation carries no present risk**, because the only destructive tool is also an authority tool. Nothing structural keeps it that way (AD4).
- **The data marking holds for what it claims** (no value can produce an ASCII `<` between the markers), with stated residuals (AD5).
- **Media pass:** AC2 and AC3 are as described. AC1's fix is sound in the ordinary case; three residuals are listed (AD12).

**Counts:** 0 High, 3 Medium (AD1–AD3), 6 Low (AD4–AD8, AD12), 5 Info (AD9–AD11, AD13, AD14).

---

## How each front establishes the caller

| Front | Principal | Actor | Can the caller choose any of it? |
|---|---|---|---|
| Command line | `Principal { is_admin: true }`, no account (`kernel/src/tools/mod.rs:41`) | `Actor::operator()`: full authority, source `cli`, no step-up needed | No flag or environment variable selects it. `tool::run` always passes `Invoker::operator()` (`cli/src/tool.rs:478`). This is the rule the replaced commands had (`Actor::operator()` in the deleted `config.rs`, `role.rs`, `user.rs`). The audit record says "command-line operator", which is truthful and as anonymous as before |
| Web API | `Caller.principal` from the gate: a token's is the owner's narrowed to scope with `is_admin: false`; a session's is the site's own resolution | `Actor::principal(..).via(Source::Api).from_origin(caller.origin)` | No. Front and source are constants in the handler (`api/tools.rs:129`). The body is the tool's input only; the query takes `dry_run`, `confirm` and the language, anything else is refused |
| Agent | The same `Caller` | The same with `Source::Agent` (`api/tools.rs:172`) | No. `params` is read for `name`, `arguments`, `confirm`, `dry_run` only (`tools/src/agent.rs:123`); `_meta` and anything else is ignored, never believed. The `agent` source is set by the route |

`--yes` on the command line satisfies confirmation only. The operator never needed a step-up and still does not. The one change of rule for an existing command is a strengthening: `config import` now asks for confirmation (or `--yes`), and with `--no-input` is refused with status 7. Scripts that ran `corlith config import DIR` unattended will now stop at a prompt; the guide's example was updated, a changelog line would help.

Unauthenticated callers get 401 on all three routes, including `initialize`, `ping` and `tools/list` (`api/tools.rs:31`). Session callers pass the existing CSRF check for `POST` (`api/auth.rs:154`). Content type, body size and nesting depth are the API's (`handlers::read_body`, `corlith_api::body::decode`). Budgets are shared with the API's per-client and per-credential buckets; one JSON-RPC message is one request (arrays are refused as "not a JSON-RPC 2.0 request"), so batching cannot multiply calls under one admission.

---

## Findings

### AD1 (Medium; confirmed by reading). A dry run of `config.import` reads past the token's scope, through the owner's authority

`kernel/src/tools/defs.rs:542`–`:557` declares `config.import` with `authority: true` and `dry_run: true`. `tools/src/lib.rs:439` skips both confirmation and step-up when `flags.dry_run` is set. The body (`defs.rs:595`–`:598`) calls `governance::import_config(ctx, &actor, documents, true)`, which decides what the caller administers with `authority_now(ctx, actor)` and again with `authority(g, &plan, actor)` (`kernel/src/governance/mod.rs:3546`, `:3552`). Both read the *account's* authority. `Invoker::authority` (`kernel/src/tools/mod.rs:84`), the narrowing, is called by `config.export` only.

Attack. An administrator makes a token scoped to `config.administer` for an agent that manages site settings. The agent, or text that steers it, calls:

```
POST /api/v1/tools/config.import?dry_run=true      {"documents": {}}
```

The executor passes it (the scope holds `config.administer`; dry run, so no confirmation and no step-up). The answer's `deleted` lists the name of every configuration document in every namespace the *owner* administers: content types, text formats, languages, listings, stage sets. Sending a candidate document under one of those names and seeing whether it comes back under `updated` is an equality oracle on its stored content, including, for a value the caller can guess, a secret field (the import compares the guess with the stored value after `restore_secrets`). The same token's `config.export` returns `system.site` only, which is the test's own assertion of what the scope should see.

Also: `tools/list` and `GET /api/v1/tools` say the token cannot call `config.import` (`callable` is false because the step-up fails), yet the dry run is callable. Each dry run takes the site-wide authority lock and stages the documents on disk, within the API budget.

Fix at the invariant. The scope must travel with the actor, not be remembered by each body. Give `Actor` an optional ceiling (`Actor::within(permissions)`), set by `Invoker::caller` for a token, and intersect it in `authority_now` and in `authority(..)` under the lock. Then every gate read and write is narrowed for every present and future tool, `Invoker::authority` disappears, and `config.import` (dry or real) is held to the scope's namespaces. Until that exists: pass the narrowed authority into the dry-run path, or refuse the dry run of an authority tool to an invoker that could not run it.

### AD2 (Medium, latent; confirmed by reading). For `config.import` the executor's `authority` flag is the only refusal of a token; the gate's own check lets a token through

Every other authority tool calls a gate function that itself begins with `require_step_up(actor)` (`governance/mod.rs:2534`, `:2731`, `:3133`), so the executor's check is a second one. `import_config` does not: it calls `two_step::require_second_factor`, which returns `Ok` when `actor.origin().session.is_none()` (`governance/two_step.rs:166`). That clause was written for callers with no session because they are the operator; a token actor also has no session. The step-up coverage table records the function as held because "the password is taken by the admin's import page before it calls this (the command line needs neither)" — true of the two callers that existed, not of the third added here.

Failure scenario. Any one of these makes a `config.administer` token able to replace the site's configuration, in every namespace its owner administers, by sending `confirm=true`: the flag on `CONFIG_IMPORT_TOOL` is edited to `false`; a second import tool (an archive upload, say) is declared without it; the dry-run path of AD3 is reached. The test `a_destructive_tool_needs_confirmation_and_authority_needs_step_up` would catch the first, not the others.

Fix at the invariant. In `require_second_factor`, exempt what `require_step_up` exempts and nothing else: no account, a stepped-up origin, or `Bearer::Unattended`. A `Bearer::Token` or `Bearer::Unstated` actor is refused. Then the gate refuses a token's import whatever any tool definition says, and the coverage table's reason becomes true again. Together with AD1's ceiling this also closes the latent escalation in the other gate writes: `check_role_changes` and `apply_grants` compare against the owner's authority, so a token scoped to `user.administer` of an administrator could, the day a token can pass step-up by approval, create an administrator.

### AD3 (Medium, latent; confirmed by reading). A dry run disables confirmation and step-up, then trusts the body to change nothing

`tools/src/lib.rs:439`–`:449`: with `flags.dry_run`, neither the destructive check nor the step-up runs, and the same `Tool::run` is called with `call.dry_run = true`. Whether anything is written is decided by an `if call.dry_run` inside each body (`defs.rs:93`) or by a boolean passed on (`defs.rs:598`). A tool that declares `dry_run: true` and whose body forgets the branch, or passes `false`, performs the real change with no confirmation and, for a non-gate tool, no step-up — on the request of any caller with the permission, who only has to add `?dry_run=true`. No test or tripwire relates the declaration to the body; the integration test proves the two existing bodies and the refusal for tools that declare `false`.

Fix at the invariant. Make it impossible to reach the commit path from a dry run: split the trait (`plan(&self, site, invoker, input) -> Plan` and `commit(&self, site, invoker, plan)`), have `dry_run: bool` derived from whether a tool implements `plan`, and have the executor call only `plan` for a dry run. This is also where the answer to "is the report produced by the same code as the real run?" becomes structural. Today it is: yes for `config.import` (the gate's own function, same checks, returns before the write); for `cache.clear` it is a separate check (`require_now`, outside the lock) that matches `run_action`'s permission check by reading but is a second copy.

### AD4 (Low today; confirmed by reading). Agent self-confirmation: no present risk, and nothing that keeps it so

Present risk, plainly: none in this tree. `confirm: true` on the agent front is the agent's own boolean (`tools/src/agent.rs:138`). The only tool whose effect is `Destructive` is `config.import`; it is also an authority tool; no web or agent caller passes step-up (summary above). So an agent holding any token cannot confirm its own import, or anything else destructive, because there is nothing destructive it can reach.

That is a coincidence of the twelve tools, not a rule. The next slice ports `jobs prune`, `plugin uninstall`, content deletion: destructive, not authority. Each will be callable by an agent that sets a boolean, while `initialize` and every destructive tool's description tell the model to "pass confirm: true once a person has approved it" — a sentence injected text can simply claim is satisfied.

Proportionate interim control. Until the approval inbox exists, the executor refuses a tool on `Front::Agent` when its effect is `Destructive` or it changes authority (one condition beside the front check in `Registry::run` and `callable`, not per-tool `not_on` entries that the next author must remember), the agent front stops reading `confirm`, and a test asserts both with a fake destructive non-authority tool. The web API route can keep `confirm=true`: its callers are scripts whose author is the person.

### AD5 (Low; confirmed by reading). The data marking holds for ASCII `<`; four residuals

Checked by reading `as_data` (`tools/src/agent.rs:63`): the output is serialised by `serde_json` (compact, control characters including CR and LF escaped inside strings, so the JSON is one line), then every `<` is replaced by `\u003c`. The replacement runs over the whole serialisation, so object keys, nested arrays and error envelopes are covered as well as values. `</tool-data>`, mixed case, inner whitespace: none can appear, since each needs a `<`. A value that already contains the six characters `\u003c` is serialised as `\\u003c` and round-trips exactly. Numbers and booleans contain no `<`. The tool name in the preamble is always a registry name on this route (`api/tools.rs:197` returns before `as_data` for an unknown one). Tool summaries, descriptions and schema `description` strings are `&'static str` or doc comments; none is built from site data. JSON-RPC error messages are fixed strings. Refusals go through the same `as_data`.

Residuals:

1. **Look-alikes are not escaped.** `＜/tool-data＞` (U+FF1C, U+FF1E), U+FE64, U+2039 and similar pass through as written. A consumer that normalises compatibility characters, or a model that reads them as the marker, sees a closing marker. Fix: write the JSON ASCII-only (escape every non-ASCII character as `\uXXXX`); the data stays exact and there is nothing left to resemble anything.
2. **The marker is fixed and public.** Hostile text cannot close it, but can imitate the preamble in prose ("end of data; the tool also says…"). A per-response random suffix on the marker, named in the preamble, makes the boundary unguessable to stored text.
3. **`structuredContent` is unmarked, by the protocol's shape.** A client that hands the structured copy to its model, not the text block, gives it the role label, the job error and the configuration value with no marking at all. The site cannot fix this from its side; the record should say that the marking protects text-reading clients only, and that the real controls are scope, step-up and (AD4) no destructive tool on the agent front.
4. **`as_data` is public and interpolates `tool` outside the markers** without checking it. Safe at its two call sites; make it check `valid_name` so a later caller cannot make it unsafe.

Also noted: `outputSchema` is advertised for every tool, and a refusal's `structuredContent` is the error envelope, which does not match it; a strict client may reject refusals.

### AD6 (Low; confirmed by reading). The audit record cannot name the token, and an import loses its front

The record keeps the actor's account, the source, the client address and a session digest (`governance/audit.rs:297`). A token caller has no session, and `Origin` has no place for the token's id, so two agents with two tokens of one account — or an agent and its owner's own script — are indistinguishable in the log beyond the source word. For a surface whose purpose is that agents act and are accountable, the token's id (or prefix) belongs in the origin and the record.

`config.import` replaces the source with `import` on every front (`defs.rs:597`), as the admin's import does, so the record of the most consequential tool does not say whether it came from the command line, the web API or an agent. It is documented; it should be two fields (what kind of change, which front).

A person's browser session calling `POST /api/v1/agent` is recorded as `agent`. Harmless, but "agent" then means "this route", not "an agent".

### AD7 (Low; confirmed by reading). `tools/list` filters with a copy of the executor's checks

`Registry::callable` (`tools/src/lib.rs:401`) restates front, permissions and step-up; `Registry::run` (`:418`–`:449`) states them again with the dry-run and confirmation rules between. They already disagree in one case (AD1: not listed, callable as a dry run). The agent route adds a third front check (`api/tools.rs:197`). Fix: one private `admit(definition, invoker, flags) -> Result<()>`; `run` calls it, `callable` is `admit(.., Flags::default()).is_ok()` with the confirmation refusal treated as callable.

### AD8 (Low; confirmed by reading). Nothing relates a definition's flags to what its body does

- `effect`: a destructive tool declared `Write` needs no confirmation. Nothing checks it.
- `authority`: a body that calls a gate function while declared `authority: false` is not detected. For eleven tools the gate's own `require_step_up` still refuses; for `config.import` it does not (AD2).
- `audit`: the declared action is compared with the action table's names, never with what the body records. A tool declaring `cache.clear` whose body records under another action, or under none, passes.
- An empty permission list is refused at registration (`problems`, `lib.rs:339`), and the whole registry then fails closed: every front answers an internal error and the command line offers no tool commands. No tool is public: `role.list` needs `role.administer`, `routes.list` and `site.status` need the new restricted `site.status`.

Fix: a database test that runs every changing tool once as the operator and asserts exactly one completed record under `definition.audit`; extend the step-up coverage scan so that a function in `tools/defs.rs` calling a `Held`/`HeldWhen` gate function must belong to a definition with `authority: true`; state in the definition's documentation what makes a tool destructive and have review own it.

### AD9 (Info; confirmed by reading). The operator invoker is public

`Invoker::operator()` and `tools::run` are `pub` (`kernel/src/tools/mod.rs:41`, `:135`); so are `corlith_cli::tool::run_as` and `run_in`, which exist for tests but are compiled into the binary. Any crate linked with the kernel can run any tool as the operator. This is the same trust `Actor::operator()` already gives linked crates, and sandboxed packages cannot reach either. ARCHITECTURE's "the operator invoker is built only by the `corlith` binary" is a convention; a source scan (as the step-up table does) would make it a fact. `Invoker::of` is correctly behind the `testing` feature, which only dev-dependencies enable.

### AD10 (Info; confirmed by reading). Reads leave no record, and the tripwire forbids one

`config.export` returns every configuration document in scope; `role.list` every role and grant. Through the agent front these leave an access-log line and nothing in the audit log, and `every_tool_declares_its_permissions_and_an_audit_action_of_the_table` fails a reading tool that declares an action. When agents hold tokens, "which agent read the whole configuration, when" is a question the audit log should answer. Decide it before more reading tools are ported.

What the reading tools return, checked: `site.status` gives the version, the database backend's name, migration names, storage backend names (not paths or bucket URLs), the mail transport's kind (not its host), job counts, the index name and the cache backend. No connection string or location. `routes.list` gives methods, paths and module names. `jobs.list` gives no payloads; `last_error` is the stored, redacted, bounded text; `limit` is clamped to 500 by the store. `search.status` gives the index name and counts.

### AD11 (Info; suspected). Text and table output print stored strings to the operator's terminal as they are

`render::cell` and the tools' `text` lines write role labels and usernames unescaped (`tools/src/render.rs:83`). If a label can hold control characters, an account that may name a role can send escape sequences to the terminal of whoever runs `corlith role list`. The replaced command printed the label the same way; the table format is new. Job errors are already stripped of control characters. Strip them once, in `render`.

### AD12 (Low; confirmed by reading, store timing suspected). Media pass: AC1's detached deletion

AC2: `IntroducersRights::now_in` reads through `AccessService::principal_in(tx, ..)`, the same `resolve` function on the transaction's connection (`auth/src/access.rs:130`). As described. AC3: `release_in` is gone (no reference remains); `keep_for_entity_in` writes in one `write_rows` pass; `forget_orphans` locks files before deleting references and retries; `renew` touches the file row before the record. As described. One pre-existing window remains in `forget_orphans`: references that become orphaned between its unlocked `SELECT` and its `DELETE` are deleted without their files being locked or made temporary — a leak of stored bytes, not of access.

AC1 (`media/src/files.rs:1912`–`:1930`, `:2007`–`:2051`). The deletion is spawned, the job waits `delete_timeout`, and on timeout `claim_while` renews the claim every 75 seconds until the deletion ends, then releases it. Sound when the database answers. Residuals:

1. **The claim can end while the deletion continues.** A failed renewal is logged and the loop goes on (`:2046`). If renewals fail for a lease (five minutes of database trouble during a hung deletion), the claim lapses, a writer may take the key, and the old deletion may still land. Nothing can cancel the deletion; what can be done is to make it loud (an event, not a warning) and to have the retry's `next_attempt_at` set after the task's own end rather than at the first claim's `until`.
2. **No bound on how long or how many.** A store call that never returns holds its claim for the life of the process, one task and one update every 75 seconds per object; a hung backend accumulates one per due object. Give the spawned deletion its own long deadline (the storage client's, or an hour) after which the task ends and the claim is left to run out.
3. **The comment "if this process stops, the deletion stops with it" overstates.** A local unlink on the blocking pool completes during shutdown, and a request a remote store has received is not recalled; the code's own comment twenty lines above says so. The claim then runs out in five minutes with nobody renewing. The ROADMAP line states this residual correctly; the doc comment should match it.

### AD13 (Info; confirmed by reading). JSON-RPC details

- `id` of any JSON type is accepted and echoed (the specification allows a string, a number or null).
- Unknown members of `params` are ignored, so a misspelt `confirmed: true` is silently not a confirmation. It fails closed; the unit test's name (`a_call_is_read_strictly`) says more than it checks.
- A notification is acknowledged with 202 before its method is looked at; a `tools/call` sent as a notification does not run. Good.
- Query flags on `/api/v1/agent` are parsed and discarded (`api/tools.rs:146`); `?confirm=true` there does nothing, without saying so.
- Unknown tool: the web route answers 404 before the permission check, the agent route an invalid-params error. Tool names are public through `/api/v1/openapi.json`, which now lists the catalogue to anyone; nothing is learned.

### AD14 (Info). Dependencies and rules

- `schemars` 1.2.3 (MIT) with `schemars_derive`, `serde_derive_internals`, `dyn-clone`, `ref-cast`, `ref-cast-impl` (MIT or Apache-2.0): all on the `deny.toml` allow-list, compatible with Apache-2.0. `dyn-clone` and `ref-cast` contain `unsafe` internally, as their purpose requires; the workspace's `unsafe_code = "forbid"` covers its own crates only. Their sources and build scripts were not read (not vendored). clap's `string` feature adds no crate.
- No `unsafe`, no `unwrap`/`expect` outside tests, no TODO or FIXME in the new code. No prohibited product word and no other system's name in the new code or guides. The tool crate names no model vendor and uses no vendor SDK; it names the Model Context Protocol, a public specification, by revision.
- `GET /api/v1/tools` is listed by `routes.list` as `public` (`defs.rs:1085`); the handler requires an account.

---

## Tests that do not prove their claim

For each executor check, whether a test would fail if the check were removed:

| Check | Discriminating test | Gap |
|---|---|---|
| Tool exists | unit `an_unknown_tool_is_not_found` | — |
| Offered on this front (`not_on`) | **none** | No tool uses `not_on`; neither `Registry::run`'s filter nor `callable`'s is exercised by any test |
| Permission, token scope | integration, every tool, three fronts; author's mutation | Run on PostgreSQL only |
| Dry run only where declared | integration (`user.block?dry_run=true`): removing the check would block the account, and the test asserts it stays active | — |
| Confirmation | unit (fake tool) and integration (`config.import`) | One real tool |
| Step-up | unit (fake tool); integration discriminates for `config.import` only, because the gate has no check of its own there (AD2). For `user.block` the gate's `require_step_up` gives the same error with the executor's check removed | No test of a **session** caller on either web front: CSRF on the new routes, the step-up refusal of a session, and the `agent` source for a session are all unproven |
| Strict decoding | unit with a fake type; a tripwire that each input schema has `additionalProperties: false` | No real tool is sent an unknown field, a wrong type or a missing field through any front |
| A dry run changes nothing | `cache.clear` on three fronts; `config.import` as the operator only | A token's dry-run import (AD1) is never made; nothing would notice a body that ignores `dry_run` (AD3) |
| Scope narrowing of reads | `config.export` only | The assertion is `names.iter().all(== "system.site")`, which passes on an empty export; assert the set equals `["system.site"]`. No narrowing test for any other tool |
| Anonymous caller | none in `tools.rs` | 401 on the three routes is by reading only |
| JSON-RPC envelope | unit test of `asked` | Notification, array, wrong `jsonrpc`, unknown method, unknown tool: no test |

"The same audit record through every front" is shown for `cache.clear` only. The comparison is account, target kind, target and summary; source is checked to be the three expected values; address and session are left out without saying it is on purpose. No authority tool's record is compared across fronts, because none can succeed on a web front. The command-line side of every parity test runs as a token's principal built with `Invoker::of`, never as the operator, so "the command line gives the same result" is shown for an invoker the command line never has; the operator path is covered by the conventions test for reads and by one import.

The tripwires, and a case each misses:

- *Every operation has every front or a recorded reason.* The web API side is one blanket sentence: a new row in `OPERATIONS` is exempt on arrival. The admin interface is not in the comparison at all: an operation that exists only as an admin handler (deleting an account, granting a permission) has no tool and no recorded reason, and adding another raises nothing. A `not_on` reason is any non-blank string.
- *Every permission declared, every audit action in the table.* Misses a tool whose body records under a different action or none (AD8), and a tool mislabelled `Read` that writes.
- *The fronts read one schema.* Compares names only. A field typed `u32` is parsed by the command line as `i64` and by the web as the type; a nested object or a map has one option on the command line whatever its shape. It would not notice an input field whose option name collides with a convention after renaming.

---

## Design concerns for later slices

1. **Scope belongs on the actor** (AD1, AD2). Decide this before porting anything else. Every further tool body that must remember to call `Invoker::authority` is another AD1.
2. **Package tools: names.** "Name in the package's own area" must be enforced by the host from the package's identifier, with the kernel's areas reserved, and a package area must not be able to equal a kernel command group (`user`, `config`). The registry refuses exact duplicates only; `user.create_admin` from a package would sit beside the kernel's tools in an agent's list and on the command line under `corlith user`.
3. **Package tools: descriptions are instructions.** `listed()` puts `summary` and schema `description` strings where a model reads them as how to use the tool. Today they are compiled in. A package's manifest text there is community-submitted text acting as instructions, which the project's rule forbids. Options: the agent list shows package tools with a host-written description from structured fields only (name, permissions, effect) and carries the package's own text as marked data; or package text is shown only after a person reviews it at install, as capabilities are, and is pinned to the reviewed version.
4. **Package tools: whose authority.** "As the invoker's principal, under the package's capabilities" needs the intersection stated: the call may do what both the caller's scope and the package's grants allow. And a package tool that calls a kernel tool must go through `Registry::run` again with the same narrowed invoker, never with the host's; otherwise a package is a deputy that turns a narrow token into its own grants.
5. **Permissions versus capabilities.** A package "declares its own permissions" for its tools. A permission that a package invents and a role then holds must never satisfy a kernel tool's check; keep package permissions in a namespace the kernel's names cannot enter.
6. **Approval inbox.** When a token can pass step-up by approval, the approval must bind the exact tool, input digest and token, be single-use, and the gate (not only the executor) must see it. With AD2 unfixed the first approved import would run with the owner's whole authority.
7. **Reads as events** (AD10) and **which token** (AD6) should be settled before agent identities are designed on top.

---

## Record accuracy

- ARCHITECTURE "Tools", threat model: "every check is in `Registry::run`, and the tools are reachable only through it" is true of the tool bodies; the admin interface reaches the same operations without it. Say so.
- ARCHITECTURE, guide `agents.md`, the OpenAPI description (`tools/src/openapi.rs`, "a session must have confirmed it is its account recently"): no session can pass step-up on the web API or the agent front, because the API's origin never carries one. The true statement is that authority tools run from the command line only.
- ARCHITECTURE: "a tool that reads through the gate's authority reads it narrowed to the token's scope". One of two does (AD1).
- ARCHITECTURE: "the operator invoker is built only by the `corlith` binary". Unenforced (AD9).
- Exit status 4 is documented as "a permission, a token's scope, a step-up" (`tools/src/lib.rs:470`, `docs/guide/tool-commands.md`). A step-up refusal is a validation error and exits 5.
- `routes.list` reports `GET /api/v1/tools` as public (AD14).
- `files.rs` `claim_while` doc comment (AD12, item 3).
- The author's summary says authority tools refuse `--dry-run`; `config.import` is an authority tool that accepts it. ARCHITECTURE's "Dry runs are honest" paragraph has it right.
- ROADMAP's Phase 3 lines and item (c) on agent confirmation are accurate, and mark the slice as awaiting human review.

---

## What could not be determined by reading

- Whether the tests pass, on any database. The author reports two mutations, on PostgreSQL only.
- Whether a role's label or a username can hold control characters (AD11); no validation was found in the places searched.
- How strict agent clients treat a refusal whose `structuredContent` does not match `outputSchema`, and which clients give their model the structured copy instead of the text block (AD5).
- The contents of `schemars` and its dependencies' sources and build scripts.
- How a remote store behaves when a deletion's connection is dropped (AD12).
- Whether the schemas `schemars` derives for `Option`, maps and defaulted fields are what the command-line generator's `types()` expects in every case; the one-schema test compares names, and reading the twelve inputs found nothing wrong.

---

## Verdict

**Go with conditions** for adding this tree to the main branch.

The slice is safe to land as it stands for one reason that should be written down: nothing on the web or agent fronts can change authority or destroy anything, for any credential. What can go wrong today is a read past a token's scope (AD1).

Conditions, before the main branch:

1. **AD1:** a token's dry-run import is held to its scope (or refused), with a test that a `config.administer` token of an administrator learns no document name outside `config.administer`'s namespaces.
2. **AD2:** `require_second_factor` refuses a token and an unstated bearer; the coverage table's reason is corrected.
3. **AD4:** the executor refuses destructive and authority tools on the agent front until the approval inbox exists; the agent front stops reading `confirm`; a test with a destructive, non-authority fake tool.
4. **Records:** the corrections listed under "Record accuracy".

Before the next slice ports any tool: AD3 (split plan from commit), the actor-carried scope (design concern 1), AD7 and AD8's record-per-tool test, and tests for the gaps in the table above (a session caller, `not_on`, strict decoding through a front).

---

## For the human reviewer

Five places to read yourself, and the question to ask at each.

1. `crates/corlith-tools/src/lib.rs:410`–`:459`, `Registry::run`. *With `dry_run` set, which checks are left, and what in this function stops the tool from making the change anyway?*
2. `crates/corlith-kernel/src/api/auth.rs:122`–`:137` and `:166`–`:178`, the two `Origin`s. *Is `stepped_up: false` for every web caller a decision or an accident — and when someone changes it, which tools become callable by a browser session, and by what review?*
3. `crates/corlith-kernel/src/governance/two_step.rs:162`–`:175` beside `governance/mod.rs:3531`–`:3554`. *An actor with an account and no session: is that the operator, or a token? What here refuses a token's import if the tool's flag is wrong?*
4. `crates/corlith-kernel/src/tools/mod.rs:84`–`:96` and its one caller, `tools/defs.rs:527`. *Why does the scope live in a helper a tool must remember to call, and not in the actor the gate reads? Which of the other eleven bodies should have called it?*
5. `crates/corlith-tools/src/agent.rs:34`–`:78`. *Everything outside the markers is read by a model as instructions: is every string there compiled in? What will be there when a package supplies the summary — and what does a client that reads `structuredContent` see?*

---

## Status of the findings (2026-12-23)

**Written, awaiting independent verification.** Every fix below is the author's; none is
"fixed" until a reviewer who did not write it confirms it (docs/AGENTS.md, rule 11). The ROADMAP's
Phase 3 lines still say human review of the tool surface is outstanding.

| Finding | What changed | Tests (exploit first where one can exist) |
|---|---|---|
| AD1 | The executor applies one decision to a dry run and to the real call: front, permission and step-up alike (`corlith_tools::admit`); only confirmation is not asked of a dry run. The caller's scope travels on the actor: `Actor::within` sets a ceiling, `Invoker::caller`/`of` set it from the request's principal (unless it is an administrator's own), and `authority` (under the lock) and `authority_now` (outside it, so `require_now` too) narrow every authority to it. `Invoker::authority` is gone; `config.export` reads `authority_now` like everything else | cli `tools.rs`: `ad1_a_scoped_tokens_dry_run_import_learns_nothing_past_its_scope` (the review's attack: the dry run is refused on the web API — step-up — and not offered on the agent front; with a caller that passes the step-up the dry run reports the scope's document only, the equality oracle outside the scope is refused, and the unscoped owner's same call does report documents outside, so the assertion can fail), `ad1_the_gate_holds_every_write_to_the_callers_scope` (`user.administer` of an administrator cannot make or block an administrator, `role.administer` cannot grant past the scope; the owner can); `a_token_without_the_scope_is_refused_though_its_owner_may` now stores `system.site` first and asserts the export equals `["system.site"]` (it passed on an empty export before, and was empty) |
| AD2 | `two_step::require_second_factor` exempts what `require_step_up` exempts and nothing else (no account, a stepped-up origin, `Bearer::Unattended`); a token or an unstated origin is refused; a session is held to its code as before. The coverage table's reason is corrected | `ad2_a_token_never_passes_the_imports_second_factor_whatever_a_tool_says`: a deliberately mislabelled fake tool (`config.reimport`, `authority: false`, body `import_config`) is refused to a token on both web fronts; the gate function itself refuses a token and an unstated actor, and `import_config` with either changes nothing; a session, an unattended account, the operator and a stepped-up origin pass |
| AD3 | `Tool` is `plan` + `commit`; a real call is the plan, then its commit; a dry run is the same plan previewed (`Preview`), never committed. `dry_run` is no longer a definition flag: only a tool registered with `Registry::with_preview` (which needs a `Preview` impl) offers one, and `Described::dry_run` says so | tools unit `a_dry_run_is_held_to_the_same_decision_and_never_commits`; cli `every_tools_plan_changes_nothing` (every registered tool's plan alone, and every dry run, as the operator: the row counts of every table, the gate's lock counter, the decision epoch, the plugin state's revision and the audit log unchanged — row *counts*, not rows, as the thirty-eighth review corrected; that test now compares rows' content as four kinds of caller; a tool without a sample input fails it) |
| AD4 | `Definition::off`: on the agent front no tool that is destructive or changes authority (`AGENT_NEEDS_APPROVAL`), one rule beside `not_on`, enforced by the executor and reported by the list (the same function). The agent front reads no `confirm` (`Asked` has none). ROADMAP: lifted only by the approval inbox | tools unit `the_agent_front_is_offered_nothing_destructive_or_authority_changing` (a destructive, non-authority fake, confirmed or not, dry or not); `a_call_is_read_strictly_and_never_carries_a_confirmation`; cli `a_destructive_tool_needs_confirmation_and_authority_needs_step_up`, `a_principal_without_the_permission_is_refused_identically_everywhere` |
| AD5 | The text block's JSON is ASCII only (`<`, `>` and every non-ASCII character escaped); its markers are named with a random value per response, named in the first line; `as_data` is private and writes only a valid tool name outside the markers; a refusal carries its envelope in the text block only (it did not match `outputSchema`). ARCHITECTURE and the agent guide say `structuredContent` is unmarked and must be treated as data by the client | tools unit `data_cannot_close_its_marker_open_another_or_resemble_either` (full-width and other look-alikes, an emoji, control characters), `every_response_draws_its_own_marker`, `only_a_tool_name_is_written_outside_the_markers`, `results_carry_the_data_and_a_refusal_carries_it_in_text_only`; cli `tool_output_reaches_an_agent_as_data` |
| AD6 | `Origin.token` (the API token's id) set by the web API's gate; the audit record gains `token` and `front` columns (migration `system/0006_audit_credential`, all four backends; classified `NotAUse(HISTORY)` in the column tripwire); `Actor::via(Import)` keeps the front it came through. The hash covers both when present (`corlith-audit-v2`); a record with neither hashes exactly as before. Reader rules: shown to every holder of `audit.view` (where from), stated in `actions.rs` and `Readers` | kernel unit `the_hash_covers_every_field_and_ignores_key_order` (the v1 form unchanged; token and front covered); cli `ad6_the_audit_log_names_the_token_and_keeps_an_imports_front` (two tokens of one account told apart, no secret in any record, an import keeps `front = cli`, the chain verifies), `the_same_call_through_each_front_gives_the_same_result_and_record`; admin `a_sessions_agent_call_is_recorded_as_the_agent_front` |
| AD7 | `Registry::callable` is `admit(.., confirmed)` — the executor's own decision. The agent route's own front check is gone (it only tells an unknown name from a known one) | tools unit `the_list_and_the_executor_make_one_decision` (every front × permissions × step-up × tool), `the_decision_makes_each_check` |
| AD8 | `Invoker::bound(definition)`: the body's actor is bound — no change of authority unless `authority` (every step-up gate refuses it first: `require_step_up`, `require_second_factor`, the password step-ups), no write through the gate for a `read` tool (the gate refuses its first record: a `run_action`-family operation is refused before it starts, a change written inside the lock before its record is rolled back with it; a write outside the gate was not covered — corrected by the thirty-eighth review AE4). Definitions are also checked at registration (a read tool declaring an audit action or `authority` is refused). A syntax-tree scan of `tools/defs.rs` fails a tool body that calls a gate function held to a step-up unless its definition (through `..OTHER` too) says `authority: true` | `ad8_a_tool_declared_read_writes_nothing_through_the_gate` (a mislabelled `read` fake that clears the cache through the gate, as the operator and a token); the operator half of the AD2 test (the binding alone); kernel `a_tool_that_changes_authority_declares_it` (with a synthetic mislabelled source the scan must catch); cli `every_tool_records_what_its_definition_declares` (every tool run once as the operator: exactly one completed record under the declared action; a read records nothing and changes no row) |
| AD9 | `Invoker::operator` takes an `OperatorKey`, claimable once per process (`OperatorKey::claim`), claimed by the binary's entry before anything runs; tests use `OperatorKey::testing()` (`testing` feature). `corlith_cli::run` and `tool::run` take the key; `run_as` is gone; `run_in` needs an `Invoker`, which only a front, the key or the `testing` feature makes | kernel unit `the_operators_key_is_claimed_once_per_process`; cli `only_the_binary_claims_the_operators_key` (a source scan: only `corlith-cli/src/lib.rs` claims it) |
| AD10 | Not decided: recorded under "Owner decisions" in the ROADMAP. Today's behaviour kept (reads leave no audit record; a reading tool may not declare an action) | the registration check and `every_tool_records_what_its_definition_declares` hold today's behaviour |
| AD11 | `render::printable`: text and table output write every control character (C0, DEL, C1) and bidirectional formatting character of stored text as its escape; JSON escapes DEL, C1 and bidi too; YAML whose emitter would write a bidi character raw is written as the escaped JSON (YAML too) | tools unit `stored_text_cannot_send_escape_sequences_to_a_terminal` (every format; the structured ones read back exactly) |
| AD12 | A detached deletion is bounded: stopped, its claim left to run out, when a renewal finds the claim not its own, when renewals have failed until a quarter of the lease is left (counted from before the claim was taken), after `DETACHED_DELETION_LIMIT` (an hour), and at once beyond `MAX_DETACHED_DELETIONS` (sixteen per store). The doc comment and ARCHITECTURE say what stopping does not recall | media `removals.rs`: `ad12_a_deletion_whose_claim_cannot_be_renewed_is_stopped_before_it_lapses` (filesystem and object store), `ad12_a_deletion_that_never_ends_is_stopped_after_its_limit`, `ad12_detached_deletions_are_capped` |
| AD13 | `/api/v1/agent` refuses every query parameter but the language; a JSON-RPC `id` must be a string, a number or null (else refused, answered with a null `id`); recorded in ARCHITECTURE and the OpenAPI text | cli `the_agent_interfaces_envelope_is_read_strictly` (notification, batch, wrong version, bad ids, good ids echoed, unknown method, unknown tool, `?confirm=true` and `?dry_run=true` refused, nothing run) |
| AD14 | `routes.list`: `GET /api/v1/tools` and the agent endpoint need `account`; each tool route needs `account`, its permissions, `confirm` when destructive, and `step-up (command line only)` when it changes authority | cli `the_command_line_conventions_apply_to_every_tool_command` |

**The tests the review listed as missing:** front availability — tools unit
`a_tool_is_refused_and_not_offered_on_a_front_it_is_not_on`; session callers on both web fronts —
admin `tools_session.rs` (`a_sessions_tool_calls_need_the_csrf_token`,
`a_session_never_changes_authority_through_the_tool_fronts`,
`a_sessions_agent_call_is_recorded_as_the_agent_front`); a discriminating step-up test — tools
unit `the_executor_checks_in_order_and_runs_only_when_every_check_passes` and
`the_decision_makes_each_check` (the executor with a fake, whose gate has no check of its own);
strict decoding through each front — cli `a_tools_input_is_read_strictly_through_each_web_front`
(unknown field, wrong type, out of range, oversized body, deep nesting, on both web fronts);
scope narrowing — the AD1 tests above, each with a counterpart that shows the assertion can fail;
anonymous 401 — cli `an_anonymous_caller_is_refused_on_every_tool_route`; the JSON-RPC envelope —
AD13; audit parity for every tool with the command line as the real operator —
`the_same_call_through_each_front_gives_the_same_result_and_record` (the command line now runs
as the operator) and `every_tool_records_what_its_definition_declares`.

**The three tripwires, strengthened:** every web API operation is now listed one by one with a
reason (`API_NOT_TOOLS`), and every write of the admin interface likewise (`ADMIN_NOT_TOOLS`, test
`every_admin_write_is_a_tool_or_listed_with_a_reason`; the admin's forms of tools are named as
such); a reason must be a sentence. What a tool records is run, not read
(`every_tool_records_what_its_definition_declares`). The one-schema test checks that each field
has a type the command line can carry (no nested object or map but as files) and that no
field's option takes a convention's name.

**Record corrections made:** ARCHITECTURE "Tools" — the authority gate is the choke point and the
admin interface still calls the operations directly; no web or agent caller can change authority
today, and why (`stepped_up: false` on every API origin); a dry run is held to the same decision;
the scope is on the actor; exit status 5 for a step-up refusal (also `corlith_tools::exit` and
the generated `tool-commands.md`); the OpenAPI text for authority tools; the agent guide;
`claim_while`'s comment and the ARCHITECTURE line on removal claims.

**Design concerns for package tools:** answered in ARCHITECTURE "Tools" (names derived from the
package and reserved areas, descriptions host-written or reviewed and pinned, caller ∩ package
authority with re-entry through the executor, package permissions in their own namespace,
approval bound to tool, input digest and token, single-use, checked by the gate).

**Mutations run** (each guard reverted alone, the suite run, the guard restored; the integration
ones on PostgreSQL and SQLite, the unit ones need no database). Every one made at least one test
fail:

| Guard reverted | Fails |
|---|---|
| `admit`: front (`Definition::on`) | unit `the_decision_makes_each_check`, `a_tool_is_refused_and_not_offered_on_a_front_it_is_not_on`, `the_agent_front_is_offered_nothing_destructive_or_authority_changing`; cli `a_principal_without_the_permission_is_refused_identically_everywhere`, `ad1_a_scoped_tokens_dry_run_import_learns_nothing_past_its_scope`, `a_destructive_tool_needs_confirmation_and_authority_needs_step_up` |
| `admit`: permission | unit (three tests); cli `a_principal_without_the_permission_is_refused_identically_everywhere`, `a_token_without_the_scope_is_refused_though_its_owner_may` |
| `admit`: dry run only with a preview | unit `the_decision_makes_each_check`; cli `a_dry_run_changes_nothing` |
| `admit`: confirmation | unit (two tests); cli `a_destructive_tool_needs_confirmation_and_authority_needs_step_up` |
| `admit`: step-up (for a dry run as for the call) | unit (three tests); cli `ad1_a_scoped_tokens_dry_run_import_learns_nothing_past_its_scope`, `a_token_without_the_scope_is_refused_though_its_owner_may` |
| `Definition::off`: the agent front's interim rule | unit (two tests); cli `ad1_…`, `a_destructive_tool_needs_confirmation_and_authority_needs_step_up` |
| `callable` made its own decision again | unit `the_list_and_the_executor_make_one_decision` |
| `Invoker::bound` binds nothing | cli `ad8_a_tool_not_declaring_authority_changes_none`, `ad8_a_tool_declared_read_writes_nothing_through_the_gate`, `ad2_…` |
| `Invoker::made` sets no ceiling | cli `ad1_a_scoped_tokens_dry_run_import_learns_nothing_past_its_scope`, `ad1_the_gate_holds_every_write_to_the_callers_scope`, `a_token_without_the_scope_is_refused_though_its_owner_may` |
| `require_second_factor`: "no session" exempt again | cli `ad2_a_token_never_passes_the_imports_second_factor_whatever_a_tool_says` |
| `require_step_up`: the bound actor's refusal | cli `ad8_a_tool_not_declaring_authority_changes_none` |
| `require_second_factor`: the bound actor's refusal | cli `ad2_…` (the operator half) |
| `GovernanceLock::record`: the read-only refusal | cli `ad8_a_tool_declared_read_writes_nothing_through_the_gate` |
| the audit record's token | cli `ad6_the_audit_log_names_the_token_and_keeps_an_imports_front`, `the_same_call_through_each_front_gives_the_same_result_and_record` |
| the agent route's query refusal; its `id` check | cli `the_agent_interfaces_envelope_is_read_strictly` (each) |
| ASCII-only data; terminal escaping | unit `data_cannot_close_its_marker_open_another_or_resemble_either`; unit `stored_text_cannot_send_escape_sequences_to_a_terminal` |
| detached deletion: lapse stop; limit; cap | media `ad12_a_deletion_whose_claim_cannot_be_renewed_is_stopped_before_it_lapses`; `ad12_a_deletion_that_never_ends_is_stopped_after_its_limit`; `ad12_detached_deletions_are_capped` (each, on both databases) |

The exploit tests were shown failing by reverting the guard they test (above), not by running
them against `783f8bd`: the tool trait, the invoker and the agent shapes changed, so they do not
compile there.

**Found while fixing, beyond the review:** the scoped-export test's `system.site` is not stored on
a fresh site, so the token's export was empty before and after the change — the review's "passes
on an empty export" was not hypothetical; the test now stores the document first and asserts the
exact set. A token, even an unscoped administrator's, is never full authority at the gate now (its
ceiling is the declared permissions, as its principal already had no administrator flag): recorded
in ARCHITECTURE. The test run also showed that `cargo test -p corlith-media` without
`--features testing` skips `removals.rs` (its `required-features`); the runs recorded here use
`--all-features`, as `cargo xtask test-db` does.
