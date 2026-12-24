# Seventy-second security review: agents as principals and the data policy (2026-12-24)

## Scope and method

**Scope.** `git diff 42510e7 c278761` (100 files, about 6,700 lines), in the worktree `a worktree of its own`, reset to `c278761`.

**Read.**
- `docs/AGENTS.md`; in `docs/ARCHITECTURE.md` the section "Agents as principals"; the diffs of `docs/PAGES.md`, `docs/ROADMAP.md` and the guides.
- In full: `crates/corlith-kernel/src/governance/agents.rs`, `crates/corlith-kernel/src/tools/agents.rs`, `crates/corlith-admin/src/agents.rs`, `crates/corlith-ai/src/gateway.rs`, `crates/corlith-kernel/tests/agents.rs`, `crates/corlith-admin/tests/agents.rs`, `crates/corlith-kernel/src/api/tools.rs`.
- The complete diffs of the remaining Rust files, apart from the provider test files under `crates/corlith-ai/tests/`, which the diff changes only for the new signature and which I did not open one by one.
- Frontend: `Show.tsx`, `TokenParts.tsx`, `BudgetFields.tsx`, the route and revision diffs, and both catalogues.
- Code outside the diff that the new code leans on: the API gate and authentication, `Actor::for_request`, `from_recorded`, `request_actor`, `author_of`, the tool executor's admission, `api_tokens::make` and `revoke`, idempotency, address follow-ups, scheduled publishing, cards, account tools, the backup table rules, and the provider HTTP clients.
- The vendored HTTP client (`reqwest-0.13.5`, `src/redirect.rs`) to settle BM1.

**Ran.** Only `git` and text searches. I built nothing and ran no test, so every finding is **confirmed by reading**, none by running. `target/agents/r72` was never created; nothing to delete. No commit, no push, no container, no outside host.

**Not read or not done.**
- `Admin/Agents/Index.tsx`, `agents.test.tsx` and `contract.ts` only by search.
- The shared "Tools", "API tokens", "authority gate" and "audit log" parts of `docs/ARCHITECTURE.md` were not re-read as prose; I read the code they describe.
- No database other than by reading the SQL; no load testing.

## Verdict per area

| Area | Verdict |
|---|---|
| An agent's token never exceeds owner and scope | **Go** |
| What an agent learns; a person's own rights | **Go with conditions** (BM4, BM6) |
| Budgets | **Go** (notes BM8, BM10, BM11, BM12) |
| Pausing | **Go with conditions** (BM5; BM9, BM15 are documentation) |
| Who may create, widen, resume, give tokens | **Go** |
| Attribution | **Go with conditions** (BM3, BM7) |
| Data policy | **Go with conditions** (BM1 fixed before release; BM2 and BM14 stated) |
| Admin page | **Go** (BM13 is a contract wording) |
| Tests, guide, ROADMAP | **Go with conditions** (add what the ROADMAP leaves unsaid, listed at the end) |

Nothing Critical or High. One Medium (BM1), six Low, eight Info.

## Findings

### BM1 — Medium — The provider clients follow redirects, so a prompt can go to a host the policy never judged

- **Where.** `crates/corlith-ai/src/anthropic.rs:363-367` (`http_client`) and `:246-256`; `crates/corlith-ai/src/openai.rs:114-116`.
- **What happens.** Both clients are `reqwest::Client::builder().build()`, with the default redirect policy.
  - The library follows up to 10 redirects (`redirect.rs:160-165`).
  - On 307 and 308 it sends the JSON body again (`redirect.rs:350-352`).
  - On a change of host it removes only `Authorization`, `Cookie` and proxy headers (`redirect.rs:239-252`), so the Anthropic provider's `x-api-key` goes to the new host too.
  - `check_service_url` checks `ai.base_url` only; a redirect to plain `http` is not refused.
- **Why it matters.** The gateway judges `Destination` from `ai.base_url` and `ai.self_hosted`, and the refusal and the log name that host. The request can end up somewhere else, sent by the site itself, with nothing logged. A proxy in front of a "self-hosted" model that redirects by mistake is enough.
- **Limits.** It needs the configured endpoint, or someone on a plain-http path, to answer with a redirect. A hostile provider could forward data anyway; the new harm is the wrong destination under the policy, the key leak and the downgrade. The client code predates this diff; the promise it breaks is new.
- **Sureness.** High on the code path, by reading the library source; not run.
- **Fix.** `.redirect(reqwest::redirect::Policy::none())` in both builders, and answer a 3xx as a provider error. Exploit test first: a local server that answers 307 to a second listener, asserting the second receives nothing.

### BM2 — Low — The policy does not cover what a plugin sends out itself, and the guide says "everything"

- **Where.** `docs/guide/agent-identities.md` ("Everything the site sends to a model passes this check, and what is not listed is not sent"); `docs/ARCHITECTURE.md` ("Every request to a model passes `corlith_ai::gateway::ModelGateway`"); `crates/corlith-kernel/src/plugin_outside.rs:130-147`.
- **What happens.** A plugin with an outside connection sends through `ctx.outbound.fetch`, not through the gateway. A package that calls a model service directly is held by its capabilities and consent, not by `[ai.data]`.
- **Sureness.** Medium: I confirmed the separate path exists; I did not trace which site data a plugin can read before sending.
- **Fix.** Say so in the guide and the architecture, and add a ROADMAP line (a data class on outside connections, or a host call that goes through the gateway).

### BM3 — Low — Two records that follow an agent's write name only its owner

- **Where.**
  - `crates/corlith-kernel/src/paths/follow_ups.rs:557-570` (`eviction_actor`), fed by `paths/mod.rs:442-461` (`cause()` stores only the account id as `by`).
  - `crates/corlith-kernel/src/editorial/schedule.rs:941-954`.
- **What happens.**
  - When an agent's save pushes an address out, the eviction's audit record is written as `Actor::unattended(owner).via(System)`: kind `user`, the owner's name, no agent, no token.
  - When an agent unpublishes an item with a pending scheduled publication, `schedule.cancel` is recorded as `Actor::detached(author)`, again the owner alone. The revision's attribution holds the agent, but only `author_id` is read.
- **Why it matters.** "One actor, two names, everywhere" does not hold for these derived records. The save itself and its revision are attributed correctly.
- **Sureness.** High on the code; medium on how often an agent's scope reaches these paths.
- **Fix.** Store the whole `Recorded` in `cause()` (as the content records already do), and build the cancel actor with `Recorded::of_revision(attribution, author)`. Then search for other `Actor::unattended(id)` and `Actor::detached(id, …)` built from an id alone.

### BM4 — Low — An agent with `user.view` in its scope reads its owner's address through the tools

- **Where.** `crates/corlith-kernel/src/tools/accounts.rs:60-110` (`user.list`) and `:215-225` (`user.show`), against `crates/corlith-kernel/src/api/handlers.rs:386` and `:453-457`.
- **What happens.** `/me` answers `email: null` to an agent, and `may_see_email` hides the owner's address on `/users`. The tools `user.show` and `user.list` need only `user.view`, are offered on both web fronts, and return `email` for every account, the owner's included.
- **Why it matters.** The stated rule ("never the owner's address") holds on two operations only. The tools file is not in this diff; the rule it undercuts is.
- **Sureness.** Medium-high, by reading; not run.
- **Fix.** Either hide `email` in those tools from an actor that names an agent unless it holds `user.administer`, or state in the guide that `user.view` in an agent's scope gives it every address.

### BM5 — Low — Pausing through the tools asks for a step-up, though the gate and the documents say it needs none

- **Where.** `crates/corlith-kernel/src/tools/agents.rs:297-307` and `:381-387` (`agent.pause` and `agent.pause_all` inherit `authority: true`); `crates/corlith-tools/src/lib.rs:739-747`; against `governance/agents.rs:634-636` and ARCHITECTURE ("Pausing only reduces, so it asks for no step-up").
- **What happens.** On the web tool front a signed-in session must step up to pause, and no API token of a person can pause at all. The admin page and the command line pause without. The generated `tool-commands.md` says "step-up: yes", so the documents disagree with each other.
- **Why it matters.** The emergency stop cannot be automated with a token, which is the opposite of what the gate's rule intends. It fails closed; nothing opens.
- **Sureness.** High; the kernel test expects 403 for `agent.pause_all` by token.
- **Fix.** Decide one rule. If pausing is meant to be open: `authority: false`, effect `Write`, for the two pause tools, keeping `refuse_agent` at the gate so an agent still cannot. If not, correct the architecture and the guide.

### BM6 — Low — An agent whose scope holds `agents.administer` reads every agent, its tokens' public parts and the provider's host

- **Where.** `crates/corlith-kernel/src/tools/agents.rs:468-480`, `:526-534`, `:633-641` (`agent.list`, `agent.show`, `agent.policy`: `authority: false`, `Effect::Read`); the module comment at `:1-5` says "All of them change authority, so none is open to an API token, an agent's own included".
- **What happens.** The three reading tools are open to any token whose scope names the permission. They return every agent's owner's username, budgets, usage, each token's prefix, name, scopes and last use, and the model provider's host.
- **Sureness.** High, by reading.
- **Fix.** Correct the comment. Either accept this as the scope's meaning and say so in the guide, or refuse an agent-named actor in these three plans.

### BM7 — Low — A copy "without personal data" keeps agents' names beside the accounts it anonymises

- **Where.** `crates/corlith-backup/src/tables.rs:396-413` (`agents`: `name` Keep, `owner_id` Keep), against `users.username` → `user-<id>`.
- **What happens.** People name agents after themselves or their work (`ada-helper`). In the sanitised copy that name sits beside the owner's id and identifies the account.
- **Sureness.** High on the code; the severity is a judgement.
- **Fix.** A treatment that writes `agent-<id>`, as `AccountName` does for accounts.

### BM8 — Info — A replayed idempotent create costs a change

- **Where.** `crates/corlith-kernel/src/api/handlers.rs:265-271` (`run` counts before the operation) and the claim in `create_item`.
- **What happens.** A retry with the same `Idempotency-Key`, which writes nothing, is counted again. A call refused by validation is counted too; that one is documented.
- **Fix.** State it in the guide, or give the change back on `Claim::Replay`.

### BM9 — Info — The module comment says a pause is ended "by them or with full authority"; the code says full authority only

- **Where.** `crates/corlith-kernel/src/governance/agents.rs:16-18` against `:673-683`.
- **What happens.** A holder of the permission who paused another's agent cannot end their own pause, because `manages` wants the owner or full authority. The guide and ARCHITECTURE are right; the comment is not.

### BM10 — Info — Budgets are the owner's own to raise

- **Where.** `governance/agents.rs:598-632`, `:171-175`, `:62`.
- **What happens.** An owner with the permission and a step-up sets their agent's budgets up to `Budgets::MAX`, and may own 50 agents. Nobody else's consent is involved, and an administrator can only pause. Deleting and recreating gives fresh counters and uses a name up for ever.
- **Assessment.** By reasoning this is what the design says; worth one sentence in the guide ("a budget protects against the program, not against its owner").

### BM11 — Info — An agent's tokens count in its owner's allowance of tokens

- **Where.** `crates/corlith-kernel/src/governance/api_tokens.rs`, the count of active tokens by `user_id` in `make`.
- **What happens.** An administrator who makes tokens for another account's agent can use up that account's allowance of active tokens. The agent itself cannot mint.

### BM12 — Info — The token meter believes the provider

- **Where.** `crates/corlith-ai/src/gateway.rs` (`settle`).
- **What happens.** It gives back whatever the provider reports as unused. A provider that reports 1 and 1 returns nearly the whole reservation. The Anthropic provider's server-side refusal fallback can also cost more than one turn, beside the retries the ROADMAP names.
- **Assessment.** Not reachable today: no agent reaches a model.

### BM13 — Info — `PAGES.md` says every response under `/admin/agents…` is `no-store`

- **Where.** `crates/corlith-admin/src/lib.rs:564-579`: `no_store` is registered for four patterns; the pause, resume, pause-all and resume-all routes are not among them.
- **Assessment.** They answer with redirects and show no secret. Low confidence that it matters; either add them or reword the contract.

### BM14 — Info — The "denied default" is denial of two labels, not of an unlabelled request

- **Where.** `crates/corlith-ai/src/provider.rs` (`data`), `crates/corlith-ai/src/assistant.rs` (the label in `draft`), `crates/corlith-admin/src/assistant.rs:164`, `crates/corlith-cli/src/ai.rs:166`.
- **What happens.** `data: vec![]` passes. The compiler forces a caller to write the field, not to write it truthfully.
- **Callers today.** There is one production caller, `PluginAssistant::draft`. It labels `package_source` exactly when `brief.existing` is set, and both the admin and the command line pass `existing: None`. So today no site data reaches a provider through the gateway, the labels are truthful, and the policy is exercised only by tests and the qualification suite's built-in sample.
- **Assessment.** The risk begins with the second caller. A constructor per data source (content read → label attached) would make the label follow the data.

### BM15 — Info — Work an agent's request queued goes on after a pause or a deletion

- **What happens.** By reasoning, address follow-ups, indexing and similar jobs started by a save run as the system later. The ROADMAP names only the request under way.
- **Assessment.** Agents cannot create schedules (`schedule::set` is reached from the admin editor and a plugin's person route only), and the bulk tools are the operator's, so the effect is small.

## Answers to the places named

**Can a token do more than its owner and scope?** I found no way.
- A token authenticates in one place (`api/auth.rs:115`), behind one gate.
- The operations, both tool fronts and the agent interface share `admit`, which checks the pause and the calls budget before anything else. There is no upload or preview operation for tokens.
- The principal is read from the database for each request, uncached, with the credential epoch. A blocked or deleted owner answers 401.
- A token whose agent is gone, is another account's, or has no scope answers 401; this is tested with rows changed by hand.
- An agent id cannot be put into a request: `Origin.agent` is private and `of_agent` has one caller.
- A second step of the owner's: tokens are not held to it; this is the existing rule for API tokens and I did not examine it further.

**What an agent learns; a person's own rights.**
- It learns its owner's id, username and roles from `/me`, by design.
- Addresses: see BM4. Other agents: see BM6.
- Step-up, tokens, two-step and the erasing of personal data are closed: the token origin never steps up, `refuse_agent` stands at the gate, and `is_unnarrowed_self` is false for an agent.
- The owner's own card is readable only with `cards.edit_own` in scope.
- Deleting content through the web API is open to an agent with the permission. The guide's "no tool that destroys" is true only of tools.

**Budgets.**
- The statement is correct on all four databases, by reading: `used` is set before `window_start`, the condition is evaluated on the locked row, and there is no overflow because `used ≤ limit − amount`.
- Clocks are the database's. A slower server counts in the newer window and its give-back is dropped, which is on the safe side.
- Changing a budget does not reset use.
- Running out is recorded once per agent, budget and day, in the record's own transaction.
- The counter is charged outside the operation's transaction, so a rolled-back change stays charged.
- Dry runs are free; the bulk tools are not offered on the web fronts; the command line has no agent.
- The per-process bucket is keyed by token, so an agent does not use up its owner's.
- Notes: BM8, BM10, BM11, BM12.

**Pausing.**
- Both pauses are read from the database for each request; an unknown state counts as paused; a failed read refuses.
- An agent made after "pause all" is paused.
- The owner cannot take over somebody else's pause; this is tested.
- Requests under way finish, and queued work goes on (BM15). Tool front: BM5.

**Who may create, widen, resume, give tokens.**
- All of these are under the gate's lock with their record, with step-up where they add something.
- Two requests at once are serialised by the lock, and the name has a unique key.
- Names are `[a-z0-9_-]`, and usernames cannot contain a space or a bracket, so neither can imitate `NAME (agent of OWNER)`.
- Deletion keeps the row and the name.

**Attribution.**
- The save, its revision and gate records name the agent.
- The hash: the form string differs and the agent is appended, so no record of one form reads as the other, and taking the agent out breaks the hash. An older binary would report agent revisions as changed, which is a false alarm and not a hole.
- Exceptions: BM3, BM7.
- The personal data export covers what plugins keep by address; agents are not part of it and it is closed to tokens.

**Data policy.**
- No way round the gateway inside the crate graph: `CheckedRequest` has a private field, and the `testing` constructors are behind a feature only dev-dependencies enable.
- Streaming and retries stay with the one provider.
- Exceptions: BM1 (redirects) and BM2 (plugins).
- "Self-hosted" is the operator's word in the settings file or environment and needs `base_url`.
- The log line holds class, provider and setting, no content.

**Admin page.**
- Both permissions are checked on every route.
- The token is in one `no-store` response with encrypted history, and absent on the next read (tested).
- React escapes names.
- The French and English catalogues have the same keys.

**Tests.**
- `FOR_NO_TOKEN` is a tightening, not an exemption: for five tools the "approved token" must be refused where the test formerly required success.
- The kernel tests prove what their names say, on rows and over HTTP.
- Not covered by any test: BM1, BM3, BM4.

**ROADMAP.** What it lists is honest. Missing lines: BM1 until fixed, BM2, BM3, BM4, BM5, BM7, BM8 and BM15.

## What a person should read before release, in order

1. `crates/corlith-ai/src/anthropic.rs:363-367` and `crates/corlith-ai/src/openai.rs:114-116` (BM1).
2. `crates/corlith-kernel/src/governance/agents.rs:403-456` and `:1002-1082` (who may; what each request passes).
3. `crates/corlith-kernel/src/api/auth.rs:105-160` and `crates/corlith-kernel/src/api/mod.rs:362-407` (the one place a token becomes an actor).
4. `crates/corlith-kernel/src/governance/agents.rs:1145-1227` (the conditional statement).
5. `crates/corlith-kernel/src/tools/agents.rs:297-331` and `:468-480` (BM5, BM6).
6. `crates/corlith-kernel/src/tools/accounts.rs:60-110` (BM4).
7. `crates/corlith-kernel/src/paths/follow_ups.rs:557-570` and `crates/corlith-kernel/src/editorial/schedule.rs:941-954` (BM3).
8. `crates/corlith-backup/src/tables.rs:396-414` (BM7).
9. `docs/guide/agent-identities.md`, the sections "Stop it" and "Which data a model may be sent", against BM2, BM5 and BM14.

## Status of the findings (added by the author of the fixes)

"Fix written" means fix written, awaiting independent verification. Each finding was checked
against the code first. All hold but BM13, which had no effect: see there. `agents.rs` in the last column is
`crates/corlith-kernel/tests/agents.rs`.

| Finding | Status | Where | Test |
|---|---|---|---|
| BM1 | Fix written. Both providers share one client that follows no redirect. A 3xx is a configuration error that names `ai.base_url` and neither the key, nor the body, nor where it points, and it is not repeated | `corlith-ai/src/retry.rs` (`http_client`, `status_failure`) | `bm1_no_provider_is_followed_to_another_host` (`corlith-ai/tests/hostile_providers.rs`), written first and seen to fail: both providers, 301, 302, 303, 307 and 308, streamed and not |
| BM1, the other clients | One more was wrong and is fixed: the client of the object storage followed redirects, so an upload could be sent on to a host nobody configured. Right as they were, by reading: server rendering (`corlith-http`, two places) and the plugins' outside connections, which also serve the catalogue, the link check and the import of media, follow none; mail speaks SMTP, which has no redirects; the health check speaks to a socket. Site to site and Docker go through other programs | `corlith-media/src/storage/s3.rs` (`NoRedirects`) | `no_request_follows_a_redirect_to_another_host` (`s3.rs`) |
| BM2 | Documented: the guide and ARCHITECTURE say that the policy does not cover what a plugin sends out itself. Open in the ROADMAP | | none: nothing was built |
| BM3 | Fix written. An address write keeps the whole recorded actor for the job that writes the record, and a schedule called off is recorded from the revision's attribution. Found beside it: an agent's save took its owner's publish schedule along, so the schedule published what the owner had not seen; now it stays behind. A source check lists every actor made from an account's id alone, with a reason each. It reads names: it does not see one made inside a macro, nor an id recorded without an actor | `corlith-kernel/src/paths/mod.rs` (`cause`), `paths/follow_ups.rs`, `text.rs`, `editorial/schedule.rs` | `bm3_what_follows_from_an_agents_save_names_the_agent` (`agents.rs`), `no_actor_is_made_from_an_account_alone_unless_listed` (`step_up_coverage.rs`) |
| BM4 | Fix written. One function says whose addresses somebody sees, for the web API and the tools. It holds for people too: without `user.administer` the tools show a person their own address only. Found beside it: the search of `user.list` told addresses piece by piece; it needs `user.administer` now, as on `/users`. The audit log hides the records of accounts from who may not administer them already | `corlith-kernel/src/governance/accounts.rs` (`addresses_for`) | `bm4_the_tools_show_no_address_the_web_api_hides` (`agents.rs`) |
| BM5 | Fix written. `agent.pause` and `agent.pause_all` declare no change of authority: no step-up, and open to a person's token whose scope names the permission. The gate still refuses an agent. Resuming is as it was. The reference is corrected | `corlith-kernel/src/tools/agents.rs` | `bm5_a_persons_token_pauses_and_does_not_resume`, `an_agent_mints_nothing_changes_no_authority_and_has_no_persons_rights` (`agents.rs`) |
| BM6 | Fix written. The read handles refuse an agent all but itself, with one answer for another agent and for a name nobody has | `corlith-kernel/src/governance/agents.rs` (`may_read`), `tools/site.rs` | `bm6_an_agent_reads_about_itself_alone` (`agents.rs`) |
| BM7 | Fix written: `agent-<id>` | `corlith-backup/src/tables.rs`, `sanitise.rs` | `a_sanitised_copy_has_no_personal_data` (`corlith-cli/tests/backup.rs`) |
| BM8 | Fix written. An answer repeated from the first request gives its change back, for items and translations alike. An agent with no change left is still refused before the repeat is recognised | `corlith-kernel/src/api/handlers.rs` (`run`), `governance/agents.rs` (`CountedChange`) | `bm8_a_repeat_gives_its_change_back` (`agents.rs`), for an item; a translation takes the same way and has no test of its own |
| BM9 | Comment corrected | `corlith-kernel/src/governance/agents.rs` | |
| BM10, BM11, BM15 | In the guide and the ROADMAP | | |
| BM12 | In the gateway's documentation, ARCHITECTURE and the ROADMAP | | |
| BM13 | The contract held already: an answer nobody gave a policy gets `no-store` from the HTTP layer (`default_cache_control`), which the finding missed by reading the routes alone. The four routes now say it themselves too, so it no longer hangs on that default | `corlith-admin/src/lib.rs` | `the_page_of_agents_makes_limits_and_stops_them` (`corlith-admin/tests/agents.rs`) holds the header; it passes without the four entries too |
| BM14 | Fix written. What a request holds of the site is a type of its own, made by a constructor per source of data: the source of a package, the one there is. A request that holds nothing says so; one that states nothing is refused | `corlith-ai/src/site_data.rs`, `gateway.rs`, `prompt.rs` | `a_request_that_does_not_state_its_data_is_refused`, `the_assistant_labels_the_package_it_starts_from` (`gateway.rs`) |

With them the default of the policy changed: an outside provider is not sent the site's
configuration unless the settings say so. A provider of the site's own still is; package source
goes to both (`what_the_defaults_deny_is_not_sent`, `ai_data_policy_settings`).

Each guard was removed once and the test run (rule 11), on SQLite; some in one build, where their
tests are separate. The agent tests pass on SQLite, PostgreSQL and MySQL.

| Removed | Fails |
|---|---|
| The refusal of redirects in the client of the model providers | `bm1_no_provider_is_followed_to_another_host` |
| The refusal of redirects in the client of the object storage | `no_request_follows_a_redirect_to_another_host` |
| The recorded actor in what an address write leaves for its job | `bm3_what_follows_from_an_agents_save_names_the_agent` |
| The agent and the token in the record of a schedule called off | the same |
| The schedule that stays behind at an agent's save | the same |
| Nothing removed: a new actor made from an account's id | `no_actor_is_made_from_an_account_alone_unless_listed` |
| The agent's exception from "one's own address" | `bm4_the_tools_show_no_address_the_web_api_hides`, `an_agent_never_has_more_than_its_owner_now_nor_than_its_scope` |
| The refusal of the search | `bm4_the_tools_show_no_address_the_web_api_hides` |
| Pausing without a step-up | `bm5_a_persons_token_pauses_and_does_not_resume` |
| The refusal to an agent that reads about others | `bm6_an_agent_reads_about_itself_alone` |
| The treatment of an agent's name in a copy | `a_sanitised_copy_has_no_personal_data` |
| The change given back | `bm8_a_repeat_gives_its_change_back` |
| `no-store` of the route of a pause | nothing: the default of the HTTP layer gives it (BM13) |
| The refusal of a request that states nothing | `a_request_that_does_not_state_its_data_is_refused` |
| `configuration` left out of the default for outside | `what_the_defaults_deny_is_not_sent`, `ai_data_policy_settings` |
