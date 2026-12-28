# Tool commands

<!-- Generated from the tool definitions by `cargo run -p corlith-cli --example command_reference`; do not edit by hand. -->

These commands are tools: each is declared once, and the same definition gives its command, its web API route (`POST /api/v1/tools/<name>`, described in `/api/v1/openapi.json`) and its entry in the agent interface (`POST /api/v1/agent`). The command line runs them as the operator, through the same checks as the other fronts (see the agent guide for those).

## Conventions

Every tool command takes:

| Option | What it does |
|---|---|
| `--format text\|table\|json\|yaml` | How to print the output (`text`, for a person, is the default). |
| `--fields a,b` | Print only these fields (of each row, for a list), in this order. |
| `--filter field=text` | For a command that lists: print only the rows whose field is this text (`field~text`: has it in it, whatever the case), of those it lists. Repeat it for more conditions. |
| `--yes` | Confirm a change that cannot be undone, without being asked. |
| `--no-input` | Never read standard input or ask: what would be asked is refused. |
| `--dry-run` | Report what would be done, through the same checks, and change nothing (refused by a tool that cannot). |

## Exit statuses

| Status | Meaning |
|---|---|
| 0 | Done. |
| 1 | Something else failed (storage, the database, a plugin). |
| 2 | The arguments did not parse. |
| 3 | What was named does not exist. |
| 4 | Not allowed: a permission, a token's scope. |
| 5 | The input was refused; so is a change of authority without the step-up (never asked of the operator). |
| 6 | It conflicts with the site's state. |
| 7 | A change that cannot be undone was not confirmed. |

## `corlith agent create`

Make an agent: an identity with an owner answerable for it and budgets, and no way to sign in. It can do nothing until it has a token.

| | |
|---|---|
| Tool | `agent.create` |
| Needs | `agents.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | no |
| Audit action | `agent.create` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `AGENT` (required) | Its name: lower-case letters, digits, `-` and `_`. It is never given to another agent. |
| `--calls-per-minute` | Requests it may make each minute (60 unless given). |
| `--changes-per-day` | Requests that change something it may make each day (200 unless given). |
| `--owner` (required) | The username of the account answerable for it, whose permissions bound it. |
| `--tokens-per-day` | Tokens of a model it may use each day (200000 unless given). |

## `corlith agent create-token`

Make a token for an agent, shown once. Its scope is named; it never does more than the agent's owner may at that moment.

| | |
|---|---|
| Tool | `agent.create_token` |
| Needs | `agents.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | no |
| Audit action | `api.token.create` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `AGENT` (required) | The agent's name. |
| `--expires-in-days` | How many days it lasts (90 unless given, 365 at most). |
| `--name` (required) | What the token is for, for people. |
| `--scopes` (required) | The permissions it may use, each one its owner holds. |

## `corlith agent delete`

Delete an agent and end its tokens. What it did keeps naming it, and its name stays taken.

| | |
|---|---|
| Tool | `agent.delete` |
| Needs | `agents.administer` |
| Changes authority (step-up) | yes |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `agent.delete` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `AGENT` (required) | The agent's name, e.g. `release-notes`. |

## `corlith agent list`

List the site's agents by name, with their owners, states and budgets, and whether all are paused.

| | |
|---|---|
| Tool | `agent.list` |
| Needs | `agents.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith agent pause`

Pause an agent: its next request, on any server, is refused.

| | |
|---|---|
| Tool | `agent.pause` |
| Needs | `agents.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `agent.pause` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `AGENT` (required) | The agent's name, e.g. `release-notes`. |

## `corlith agent pause-all`

Pause every agent, those made later included: their next requests, on any server, are refused.

| | |
|---|---|
| Tool | `agent.pause_all` |
| Needs | `agents.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `agent.pause_all` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith agent policy`

Show which classes of the site's data each model provider may be sent, and who asks it (set in the settings file).

| | |
|---|---|
| Tool | `agent.policy` |
| Needs | `agents.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith agent resume`

End an agent's pause (somebody else's pause: administrators only).

| | |
|---|---|
| Tool | `agent.resume` |
| Needs | `agents.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `agent.resume` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `AGENT` (required) | The agent's name, e.g. `release-notes`. |

## `corlith agent resume-all`

End the pause of every agent (administrators only); one paused by itself stays paused.

| | |
|---|---|
| Tool | `agent.resume_all` |
| Needs | `agents.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `agent.resume_all` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

## `corlith agent revoke-token`

End one token of an agent, named by its public prefix.

| | |
|---|---|
| Tool | `agent.revoke_token` |
| Needs | `agents.administer` |
| Changes authority (step-up) | yes |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `api.token.revoke` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `AGENT` (required) | The agent's name. |
| `PREFIX` (required) | The token's public prefix, as `agent show` lists it. |

## `corlith agent set-budgets`

Give an agent other limits, from its next request; one not named stays as it is.

| | |
|---|---|
| Tool | `agent.set_budgets` |
| Needs | `agents.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `agent.budgets` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `AGENT` (required) | The agent's name. |
| `--calls-per-minute` | Requests it may make each minute. |
| `--changes-per-day` | Requests that change something it may make each day. |
| `--tokens-per-day` | Tokens of a model it may use each day. |

## `corlith agent show`

Show one agent: its owner, state and budgets, what it used of them, and its tokens (never their secrets).

| | |
|---|---|
| Tool | `agent.show` |
| Needs | `agents.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `AGENT` (required) | The agent's name, e.g. `release-notes`. |

## `corlith approval approve`

Approve a request: the call runs once, now, as yours, within what you and whoever asked may both do, and only if what it would do is still the plan you name (`approval.show`). For a person: refused to every API token.

| | |
|---|---|
| Tool | `approval.approve` |
| Needs | `approvals.decide` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `approval.approve` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `REQUEST` (required) | The request's id. |
| `PLAN` (required) | The plan you were shown, as `approval.show` names it. |

## `approval.ask` (not a command)

Ask a person to run a tool that an API token may not run itself: the call is planned as its dry run and stored, and nothing runs until a person approves exactly that plan. `approval.tools` says what may be asked for, `approval.mine` what became of it.

| | |
|---|---|
| Tool | `approval.ask` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `approval.ask` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | api, agent |

| Argument | |
|---|---|
| `--input` (required) | Its input, as the tool itself takes it. |
| `--reason` | Why, for the person who decides: one paragraph of at most 500 characters. |
| `--tool` (required) | The tool, e.g. `content.delete`. |

## `corlith approval disable`

Take no more requests from API tokens, and end every one that waits.

| | |
|---|---|
| Tool | `approval.disable` |
| Needs | `approvals.decide` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `approval.disable` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

## `corlith approval enable`

Let API tokens ask a person for the tools they may not run (`approval.tools`). Off on a new site; for full administrators.

| | |
|---|---|
| Tool | `approval.enable` |
| Needs | `approvals.decide` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `approval.enable` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

## `corlith approval list`

The requests that wait for a person (with `all`, those that ended too, as long as they are kept), newest first: who asks for which tool, never the text of a request.

| | |
|---|---|
| Tool | `approval.list` |
| Needs | `approvals.decide` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `--all` | Those that ended too. |

## `approval.mine` (not a command)

What this API token, or its agent, asked a person for, newest first, and what became of each request.

| | |
|---|---|
| Tool | `approval.mine` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | api, agent |

## `corlith approval refuse`

Refuse a request, with a note that whoever asked reads. For a person: refused to every API token.

| | |
|---|---|
| Tool | `approval.refuse` |
| Needs | `approvals.decide` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `approval.refuse` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `REQUEST` (required) | The request's id. |
| `--note` | Why, for whoever asked: at most 500 characters. |

## `corlith approval show`

One request whole, to whoever could make the call: who asks; what the site says it is about and would do; and apart from that the call and the reason, which the asker wrote. `plan` is what `approval.approve` takes.

| | |
|---|---|
| Tool | `approval.show` |
| Needs | `approvals.decide` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `REQUEST` (required) | The request's id, as `approval.list` gives it. |

## `corlith approval tools`

The tools that need a person: which of them an API token may ask for, with the input each takes, and why it may not ask for the others; and whether the site takes requests at all.

| | |
|---|---|
| Tool | `approval.tools` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith cache bins`

The bins of the cache with how many entries and bytes each holds (the memory tier: of the process that answers).

| | |
|---|---|
| Tool | `cache.bins` |
| Needs | `cache.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith cache clear`

Clear every cache, on every instance (the site is slower until it warms up again).

| | |
|---|---|
| Tool | `cache.clear` |
| Needs | `cache.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `cache.clear` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith cache invalidate`

Forget what is cached under the tags given, on every instance.

| | |
|---|---|
| Tool | `cache.invalidate` |
| Needs | `cache.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `cache.invalidate` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--tag` (required) | A tag (on the command line, repeat the option), such as `entity:content:<id>` or `config:system.site`. At least one, at most 100. |

## `corlith cache warm`

Render the front page and the newest items for visitors into the cache, in every language (what is cached already stays).

| | |
|---|---|
| Tool | `cache.warm` |
| Needs | `cache.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `cache.warm` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith config delete`

Delete one configuration document, or one value of it, through every check of an import.

| | |
|---|---|
| Tool | `config.delete` |
| Needs | `config.administer` |
| Changes authority (step-up) | yes |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `config.import` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `NAME` (required) | The document's name, such as `listing.news`. |
| `--key` | Remove only this value of the document: member names and list positions joined by dots. |

## `corlith config diff`

What differs between exported configuration files and the site, value by value (secrets are never compared).

| | |
|---|---|
| Tool | `config.diff` |
| Needs | `config.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `DIR` (required) | The directory of `<name>.yml` files to read. |

## `corlith config export`

Every configuration document the caller administers (secrets redacted but for the command line).

| | |
|---|---|
| Tool | `config.export` |
| Needs | `config.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `DIR` (required) | The directory to write `<name>.yml` files to (other `.yml` files there are removed). |

## `corlith config get`

One configuration document, or one value of it (a secret is never shown).

| | |
|---|---|
| Tool | `config.get` |
| Needs | `config.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `NAME` (required) | The document's name, such as `system.site`. |
| `--key` | One value of it: member names and list positions joined by dots, such as `a.0.b`. |

## `corlith config import`

Make the stored configuration match the documents given exactly: documents not given are deleted (site-local ones are kept). With `only`, import just the documents named and leave every other one as it is.

| | |
|---|---|
| Tool | `config.import` |
| Needs | `config.administer` |
| Changes authority (step-up) | yes |
| Effect | destructive (needs confirmation) |
| Idempotent | yes |
| Audit action | `config.import` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `DIR` (required) | The directory of `<name>.yml` files to read. |
| `--only` | Import only these documents (each one given, at least one); leave every other one as it is. |

## `corlith config set`

Store one configuration document, or one value of it, through every check of an import. Never a secret.

| | |
|---|---|
| Tool | `config.set` |
| Needs | `config.administer` |
| Changes authority (step-up) | yes |
| Effect | destructive (needs confirmation) |
| Idempotent | yes |
| Audit action | `config.import` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `NAME` (required) | The document's name, such as `system.site`. |
| `VALUE` (required) | The value to store (on the command line: YAML, so `true` is a boolean and `"true"` text). |
| `--key` | Change only this value of the document: member names and list positions joined by dots, such as `a.0.b`. What holds it must be there. |

## `corlith config status`

Which configuration documents differ between exported files and the site (secrets are never compared).

| | |
|---|---|
| Tool | `config.status` |
| Needs | `config.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `DIR` (required) | The directory of `<name>.yml` files to read. |

## `corlith content create`

Create an unpublished item (in its type's starting stage, for a type with review stages) through the content form's checks.

| | |
|---|---|
| Tool | `content.create` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | none |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for a term: its term set), e.g. `article`. |
| `TITLE` (required) |  |
| `--key` | Its stable key: lower-case letters, digits and `_` (needs `content.set_keys`; never one another item of the type has or had). |
| `--values` | Field values by field name, as JSON (each field type's form: text a string, a reference an id, formatted text `{"format": …, "value": …}`). |

## `corlith content delete`

Delete an item, its translations and its revisions (and what a `cascade` reference removes with it); recorded in the audit log. Destructive: confirmed, never run for an API token on any front and not offered to agents; both may ask a person for it through the approval inbox (`approval.ask`), where the site takes requests.

| | |
|---|---|
| Tool | `content.delete` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `content.delete` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for a term: its term set). |
| `ID` (required) | The item's id, or `key:<its key>`. |

## `corlith content describe`

Describe the content types and term sets you may write in: each field your entry form offers, with the JSON schema of its value and an example, as content.create and content.update take them.

| | |
|---|---|
| Tool | `content.describe` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--type` | Only this content type or term set, e.g. `article`. |

## `corlith content export`

Write every content item and term that has a stable key, and every menu's links, to a directory of content files: one file per item, named by its type and key, in a stable order (no ids, no accounts, no secrets). It is the operator's full copy: unpublished items and values access hides are written too. The operator's only; recorded in the audit log.

| | |
|---|---|
| Tool | `content.export` |
| Needs | `content.files` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `content.export` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `DIR` (required) | The directory to write content files to (created if needed; the content files there that this export does not write again are removed, and nothing else). |

## `corlith content import`

Create or update the items (with their translations, typed addresses and review stages), terms and menu links a directory of content files names by key, through the content form's checks: every file is checked before anything is written, then each item is saved in turn (a save refused part way leaves the earlier ones made); a second run changes nothing; a field is changed only as a file gives it (emptied only when given empty; a value the file does not give stays, and is named); nothing is deleted or taken down and no key is changed. Run it with --dry-run first; --expect with the digest it prints holds the run to it. The operator's only; recorded when it starts and when it ends, naming every revision written.

| | |
|---|---|
| Tool | `content.import` |
| Needs | `content.files`, `content.set_keys` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `content.import` |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `DIR` (required) | The directory of content files to read (a link, or anything outside it, is refused). |
| `--expect` | The digest the dry run printed: the run is refused, with nothing written, unless it would do exactly what the dry run listed — the same files, over the same versions. |

## `corlith content list`

A page of the items of a content type the caller may view, oldest change first (at most 50; long values cut).

| | |
|---|---|
| Tool | `content.list` |
| Needs | `content.view_published` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for terms: the term set), e.g. `article`. |
| `--cursor` | Where to continue: a previous page's `next_cursor`. |
| `--language` | Show each item in this language where the caller may read it so (default: the site's). |
| `--limit` | How many items (default 20, at most 50). |
| `--status` | Only `published` or `unpublished` items. |
| `--updated-since` | Only items changed at or after this time (RFC 3339). |

## `corlith content move-stage`

Move the newest version of an item to another review stage by one of its stage set's moves, with the checks of the content form: the move's own permission, the note it needs, and the rule that somebody else approves. A move into a published stage publishes that version. Never takes a published item down (`content.unpublish` does).

| | |
|---|---|
| Tool | `content.move_stage` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `content.stage.move` |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type. |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `MOVE` (required) | The move's name, as the stage set defines it (e.g. `submit`). |
| `--note` | A note for the item's history (some moves need one). |

## `corlith content preview-links`

The links that share a preview of an item now: who made each, until when it works, and whether anybody opened it. Never their addresses.

| | |
|---|---|
| Tool | `content.preview_links` |
| Needs | `admin.access`, `publishing.share_previews` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type. |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `--language` | Its translation in this language instead of the item itself. |

## `corlith content prune`

Delete the items and terms that have a key but no file in a directory of content files (with what deleting each removes too; an item that only refers to one loses the reference, and is listed), and the menu links a menu's file does not have, among the types and menus its manifest lists; each deletion recorded in the audit log. Run it with --dry-run first: a real run needs --expect, the digest of the set the dry run listed. A type with no file at all is refused, and a menu without its file is left as it is. The operator's only. Destructive: confirmed, never run for an API token on any front and not offered to agents until the approval inbox exists.

| | |
|---|---|
| Tool | `content.prune` |
| Needs | `content.files` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | yes |
| Audit action | `content.delete` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `DIR` (required) | The directory of content files to read (a link, or anything outside it, is refused). |
| `--expect` | The digest the dry run printed: a real run is refused unless it would delete exactly the set the dry run listed — the same items, at the same revisions, with the same items removed with them and the same items losing a reference, and the same links, stored as they were (so a changed or wrong directory deletes nothing unseen). |

## `corlith content publish`

Publish an item of a type without review stages (one with stages is published by a stage move, `content.move_stage`).

| | |
|---|---|
| Tool | `content.publish` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `content.publish` |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for a term: its term set). |
| `ID` (required) | The item's id, or `key:<its key>`. |

## `corlith content rekey`

Change the stable key an item has: its former key is retired for ever (only the operator can release it), so whatever named the item by it names nothing. Destructive: confirmed, never run for an API token on any front and not offered to agents; both may ask a person for it through the approval inbox (`approval.ask`), where the site takes requests.

| | |
|---|---|
| Tool | `content.rekey` |
| Needs | `admin.access`, `content.set_keys` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | yes |
| Audit action | none |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for a term: its term set). |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `KEY` (required) | Its new key: lower-case letters, digits and `_`, never one another item of the type has or had. |

## `corlith content release-key`

Release a retired stable key of a content type or a term set, so a later item may take it (the operator's only; recorded in the audit log). Whatever still names the key will name that item. Destructive: confirmed, never run for an API token, and not to be asked for through the approval inbox.

| | |
|---|---|
| Tool | `content.release_key` |
| Needs | `content.set_keys` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `content.key_release` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `TYPE` (required) | The content type, or with `term` the term set. |
| `KEY` (required) | The retired key. |
| `--term` | The type is a term set. |

## `corlith content revert`

Save an earlier revision's title and values as an item's new revision (refused when that would publish or take the item down).

| | |
|---|---|
| Tool | `content.revert` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | none |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type. |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `REVISION` (required) | The revision to restore. |

## `corlith content revisions`

An item's revisions the caller may see, newest first, with who made each (for whoever may change the item).

| | |
|---|---|
| Tool | `content.revisions` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for a term: its term set). |
| `ID` (required) | The item's id, or `key:<its key>`. |

## `corlith content sample`

Create made-up items of a content type, to try a site under development out (refused in production unless --allow-production is given).

| | |
|---|---|
| Tool | `content.sample` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | none |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `TYPE` (required) | The content type, e.g. `article`. |
| `--allow-production` | Also on a site that runs in production. |
| `--count` | How many (5 unless given, 50 at most). |
| `--published` | Publish them (not for a type with review stages). |

## `content.share_preview` (not a command)

Make a link that shows an item's newest version, which is not public, to anybody who has the link, until it ends, is withdrawn, or the version is published. It follows later saves. The address is answered this once.

| | |
|---|---|
| Tool | `content.share_preview` |
| Needs | `admin.access`, `publishing.share_previews` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `content.preview_link` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type. |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `--days` | Days the link works: 7 unless given, at most what the site allows. |
| `--language` | Its translation in this language instead of the item itself. |

## `corlith content show`

One item as the caller may view it (values over 64 KiB cut).

| | |
|---|---|
| Tool | `content.show` |
| Needs | `content.view_published` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type, e.g. `article`. |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `--language` | Show it in this language where the caller may read it so (default: the site's). |

## `corlith content types`

The content types the caller may see, with the fields it may see on a new item of each.

| | |
|---|---|
| Tool | `content.types` |
| Needs | `content.view_published` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith content unpublish`

Take a published item down (unpublish it). One of a type with review stages is taken down by a move of its published version: name it with `move`; a newer version in review stays as it is. Destructive: confirmed, never run for an API token on any front and not offered to agents; both may ask a person for it through the approval inbox (`approval.ask`), where the site takes requests.

| | |
|---|---|
| Tool | `content.unpublish` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | yes |
| Audit action | `content.unpublish` |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `TYPE` (required) | The content type. |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `--move` | For a type with review stages: the name of the move that takes the published version down. |
| `--note` | A note for the item's history, with `move` (some moves need one). |

## `corlith content update`

Change an item's title or values (only those given; `null` empties a value), never whether it is published, against the revision read (a change made meanwhile is a conflict).

| | |
|---|---|
| Tool | `content.update` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | none |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for a term: its term set). |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `--expected-revision` | The revision the change is made against (default: the one read now); another is a conflict. |
| `--set-key` | Give it this key, when it has none (needs `content.set_keys`; never a key another item has or had). A key it has is changed by `content.rekey` / `term.rekey`. |
| `--title` |  |
| `--values` | The values to change, by field name (`null` empties one; a field not named keeps its value). |

## `corlith content withdraw-preview-links`

Withdraw one link that shares a preview of an item, or all of them, whoever made them. They show nothing from then on.

| | |
|---|---|
| Tool | `content.withdraw_preview_links` |
| Needs | `admin.access`, `publishing.share_previews` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `content.preview_link` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type. |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `--language` | Its translation in this language instead of the item itself. |
| `--link` | Only this link, by its id (every link of the item unless given). |

## `corlith deploy`

Bring the site up to date, in this order: maintenance on, database migrations, the configuration in DIR (if given), one-time steps, caches cleared and warmed, maintenance off. When a step fails it stops there and maintenance stays on.

| | |
|---|---|
| Tool | `deploy.run` |
| Needs | `site.deploy` |
| Changes authority (step-up) | yes |
| Effect | destructive (needs confirmation) |
| Idempotent | yes |
| Audit action | `deploy.run` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `DIR` | The directory of `<name>.yml` files to read. |
| `--keep-maintenance` | Leave maintenance mode on at the end (for `corlith maintenance off` once the servers run the new version). |
| `--retry-after` | When visitors are told to come back meanwhile, in seconds (300 when not given). |
| `--take-over` | Begin although another deploy is recorded as running: only when it was killed. |

## `corlith deploy mark`

Record a one-time step as done without running it, or with `undo` as to be done again by the next deploy.

| | |
|---|---|
| Tool | `deploy.mark` |
| Needs | `site.deploy` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `deploy.step` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `STEP` (required) | The step's name, as `deploy status` lists it. |
| `--undo` | The next deploy does it again. |

## `corlith deploy status`

The last deploy, and the one-time steps with whether each is waiting or done.

| | |
|---|---|
| Tool | `deploy.status` |
| Needs | `site.status` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith doctor`

Check the site: pending migrations and one-time steps, plugins that do not run, standing warnings, storage, mail, cache, search, jobs and the keys the configuration names. The command exits with status 1 when it finds a problem.

| | |
|---|---|
| Tool | `site.doctor` |
| Needs | `site.status` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--strict` | Count warnings as problems. |

## `corlith import inspect`

Read an export file and list what a mapping file can name: the types of its entries with the values they have of their own (custom fields: how often each occurs, what its values look like, and an example with every letter as `a` and every digit as `9`; the names of the parts a value has are shown when most values have them and masked in the same way otherwise), its sets of terms, menus, authors and languages. With --write FILE, also write a mapping file to begin from: it proposes a field of the same name where one fits and `skip` elsewhere, and is to be read and edited by a person. A file that is there is never overwritten. Nothing of the site is changed. The operator's only.

| | |
|---|---|
| Tool | `import.inspect` |
| Needs | `import.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `EXPORT_FILE` (required) | The export file, on the machine the site runs on. |
| `--source` | What wrote the file (default: `wordpress-export`, the only one yet). |
| `--write` | Write a mapping file to begin from to this path; refused when something is there. |

## `corlith import messages`

What an import said of single things: those it did not bring and why, those that came otherwise than they were, and those it left as they are here. No agent reads it: it names what is not published.

| | |
|---|---|
| Tool | `import.messages` |
| Needs | `import.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--after` | Those after this message, by its id: the next page. |
| `--level` | Only `not_imported`, `changed`, `note`, or `kept` (what a rollback left). |
| `--limit` | At most this many (default 100, at most 1000). |
| `--run` | The run, by its id (default: the newest). |

## `corlith import rollback`

Delete what an import made: entries, terms, files, menus, links and redirects, each only while it is as the import left it and nothing else needs it. What was changed since is listed and kept; what was here before the import is not touched, and what the import changed of an earlier one's is not changed back. Files go two minutes after the entries that showed them, so it may wait that long. Run it with --dry-run first. The operator's only; each deletion recorded in the audit log. Destructive: confirmed.

| | |
|---|---|
| Tool | `import.rollback` |
| Needs | `import.administer` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | yes |
| Audit action | `import.rollback` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `--run` | The run, by its id (default: the newest that is not rolled back). |

## `corlith import run`

Import posts, pages, terms, menus and old addresses from a WordPress export file (the XML file its own export screen writes). Run it with --dry-run first: it says what would come, what has no place here and which addresses clash. Running it again goes on where a run ended, brings what is new or different in the file and never makes anything twice; what was changed here since is left as it is. Files of the old site are fetched only with --fetch-media, and only from the hosts named with --media-host. No accounts are made. The operator's only; recorded in the audit log.

| | |
|---|---|
| Tool | `import.run` |
| Needs | `import.administer`, `content.set_dates` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `import.run` |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `EXPORT_FILE` (required) | The export file, on the machine the site runs on. |
| `--fetch-media` | Fetch the files that entries show from the old site. |
| `--limit` | Stop after this many entries were made or changed; the next run goes on from there. |
| `--map` | A mapping file (YAML): which account an author is, and which type, field, term set and menu things go to. Without it, by the names the site uses. |
| `--media-host` | A host files may be fetched from (`old.example.com`); repeat it for more. |
| `--source` | What wrote the file (default: `wordpress-export`, the only one yet). |

## `corlith import status`

The imports that ran, newest first: what each read, how it stands and what it counted. No agent reads it: it speaks of what is not published.

| | |
|---|---|
| Tool | `import.status` |
| Needs | `import.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--limit` | At most this many runs (default 20, at most 200). |
| `--run` | One run, by its id. |

## `corlith jobs list`

List background jobs, newest first (never their payloads).

| | |
|---|---|
| Tool | `jobs.list` |
| Needs | `jobs.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--type` | Only this job type. |
| `--limit` | At most this many (default 50, at most 500). |
| `--queue` | Only this queue. |
| `--state` | Only jobs in this state: pending, running, succeeded, dead or cancelled. |

## `corlith jobs run-due`

Fire the schedules that are due and run the jobs that are due, one after another, then stop (for a site without a running worker).

| | |
|---|---|
| Tool | `jobs.run_due` |
| Needs | `jobs.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `job.run_due` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `--limit` | Run at most this many jobs (1000 unless given). |

## `corlith jobs show`

Show one background job: its state, its times and why its attempts failed (never its payload).

| | |
|---|---|
| Tool | `jobs.show` |
| Needs | `jobs.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `ID` (required) | The job's id, as `jobs.list` gives it. |

## `corlith listing create`

Make a listing of content items: which types, under which conditions, in which order, and the page that shows it. Each reader sees only the items they may view. Refused when the name or the address is in use.

| | |
|---|---|
| Tool | `listing.create` |
| Needs | `listings.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `listing.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `NAME` (required) | Its key, e.g. `coming_events`. |
| `LABEL` (required) | What the administration calls it. |
| `--condition` | What every listed item fulfils (none: every item). |
| `--description` |  |
| `--empty-text` | Shown when nothing is listed. |
| `--groups` | Show groups of the items first. |
| `--page-size` | Items on one page (10 unless given). |
| `--path` | The address of its page, e.g. `/events` (none: it has no page). |
| `--show-field` | Show these fields beside the title in a table; none: each item in its summary. `author.bio`: of the items `author` names; `author.`: their title. |
| `--sort` | Earlier ones first (none: newest first). |
| `--title` | The title of its page (the label unless given). |
| `--type` (required) | The content types it lists, by key. |

## `corlith listing delete`

Delete a listing with its page and its feed; what it lists stays. Where a page of the site shows it, nothing is shown in its place. Destructive: confirmed, never run for an API token and not offered to agents.

| | |
|---|---|
| Tool | `listing.delete` |
| Needs | `listings.administer` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `listing.delete` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `NAME` (required) | The listing, by its key. |

## `corlith listing list`

Every listing: what it lists and the address of its page, if it has one.

| | |
|---|---|
| Tool | `listing.list` |
| Needs | `listings.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith listing update`

Change a listing: what is given replaces what it has, and everything else stays, the filters it offers visitors and its feed among it. Refused when the address is in use.

| | |
|---|---|
| Tool | `listing.update` |
| Needs | `listings.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `listing.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `NAME` (required) | The listing, by its key. |
| `--conditions` | What every listed item fulfils: these conditions in place of the ones it has. |
| `--description` |  |
| `--empty-text` | Shown when nothing is listed. |
| `--groups` | Show groups of the items first, in place of the groups it has. |
| `--label` | What the administration calls it. |
| `--no-groups` | Show the single items, not groups of them. |
| `--no-page` | Take its page away. |
| `--page-size` | Items on one page. |
| `--path` | The address of its page, which it gets if it has none. |
| `--show-fields` | Show these fields beside the title in a table; an empty list: each item in its summary. `author.bio`: of the items `author` names; `author.`: their title. |
| `--sort` | Earlier ones first, in place of the order it has. |
| `--title` | The title of its page. |
| `--types` | The content types it lists, by key: these and no others. |

## `corlith log list`

List the records of the application log, or of the audit log, newest first (each needs its own page's permission, and an audit record shows what you may read of it).

| | |
|---|---|
| Tool | `log.list` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--action` | Only records of this action (`user.update`) or family of actions (`user.`; the audit log). |
| `--limit` | At most this many (50 unless given, 200 at most). |
| `--log` | Which log: application (unless given) or audit. |
| `--offset` | Pass over this many first. |
| `--search` | Only records with this in their text (the audit log: in who did it, or to what). |
| `--severity` | Only records of this severity: info, warning or error (the application log). |
| `--source` | Only records from this source: a part of the site (`jobs`), or where a change of authority came from (`cli`). |

## `corlith log show`

Show one record of the application log or of the audit log whole, as far as you may read it.

| | |
|---|---|
| Tool | `log.show` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `ID` (required) | The record's id, as `log.list` gives it. |
| `--log` | Which log: application (unless given) or audit. |

## `corlith log undo`

Undo a recorded change from its audit record: put back what the record says was there, if nothing changed it since, with the permission the change itself needs. A dry run shows what would change, or what is in the way.

| | |
|---|---|
| Tool | `log.undo` |
| Needs | `audit.view` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | no |
| Audit action | `audit.undo` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `ID` (required) | The audit record's id, as `log.list --log audit` gives it. |

## `corlith maintenance off`

Turn maintenance mode off, whoever turned it on (a deploy's too).

| | |
|---|---|
| Tool | `maintenance.off` |
| Needs | `site.maintenance` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `maintenance.set` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

## `corlith maintenance on`

Turn maintenance mode on: everyone but the signed-in accounts that may use the site during it gets “503 Service Unavailable”.

| | |
|---|---|
| Tool | `maintenance.on` |
| Needs | `site.maintenance` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `maintenance.set` |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `--retry-after` | When visitors and programs are told to come back, in seconds (300 when not given; at most a day). |

## `corlith maintenance status`

Whether the site is in maintenance mode, and since when.

| | |
|---|---|
| Tool | `maintenance.status` |
| Needs | `site.status` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith media list`

The files of the media library, newest first, 50 at a time: your own, or every file with `media.administer`. A value of an image field names one as `{"file_id": id, "alt": text}`, of a file field as `{"file_id": id, "description": text}`.

| | |
|---|---|
| Tool | `media.list` |
| Needs | `media.upload` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--offset` | Leave out this many of the newest: the `next_offset` of the page before. |

## `corlith media renditions add`

Add an image rendition: a copy of every picture in another size or format, made in the background. Refused when the name is in use, or where the server's settings file decides the renditions.

| | |
|---|---|
| Tool | `media.add_rendition` |
| Needs | `media.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `media.renditions.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `NAME` (required) | Its key, e.g. `card`. |
| `--image-format` | `jpeg`, `png`, `gif` or `webp` (the picture's own unless given). |
| `--label` | What the administration calls it (the name unless given). |
| `--operation` (required) | How a copy is made, step by step. |
| `--quality` | Of a JPEG, 1 to 100 (82 unless given). |

## `corlith media renditions build`

Queue the making of the renditions images do not have yet, as background jobs (one that waits already is not queued again).

| | |
|---|---|
| Tool | `media.build_renditions` |
| Needs | `media.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `media.renditions.build` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--rendition` | Only this rendition, by its name in the settings (every one unless given). |

## `corlith media renditions change`

Change an image rendition: what is given replaces what it has, and everything else stays. The copies made before are removed and made anew.

| | |
|---|---|
| Tool | `media.change_rendition` |
| Needs | `media.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `media.renditions.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `NAME` (required) | The rendition, by its key. |
| `--image-format` | `jpeg`, `png`, `gif` or `webp`. |
| `--label` | What the administration calls it. |
| `--operation` | How a copy is made: these steps in place of the ones it has. |
| `--own-format` | Keep each picture's own format. |
| `--quality` | Of a JPEG, 1 to 100. |

## `corlith media renditions flush`

Remove the made renditions of images (each is made again when a page shows it).

| | |
|---|---|
| Tool | `media.flush_renditions` |
| Needs | `media.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `media.renditions.flush` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--rendition` | Only this rendition, by its name in the settings (every one unless given). |

## `corlith media renditions list`

The site's image renditions: how each is made, and which presentations and entry forms name it.

| | |
|---|---|
| Tool | `media.list_renditions` |
| Needs | `media.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith media renditions remove`

Remove an image rendition and the copies made with it; the pictures stay. Refused while a presentation or an entry form names it. Destructive: confirmed, never run for an API token and not offered to agents.

| | |
|---|---|
| Tool | `media.remove_rendition` |
| Needs | `media.administer` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `media.renditions.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `NAME` (required) | The rendition, by its key. |

## `corlith menu add`

Add one link to a menu: to an item or a term (by id), a path of this site or another site's URL.

| | |
|---|---|
| Tool | `menu.add` |
| Needs | `menus.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `menu.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `MENU` (required) | The menu, e.g. `main`. |
| `ID` (required) | The link's key within the menu: lower-case letters, digits, `-` and `_`. |
| `--disable` | Hide it. |
| `--enable` | Show it again (`menu.update`). |
| `--item` | Point at this content item: its id, or `key:<type>/<key>`. |
| `--parent` | Put it below the link with this key (`menu.add`, `menu.update`). |
| `--path` | Point at this path of the site, e.g. `/about`. |
| `--position` | Its position among its siblings (lower first). |
| `--term` | Point at this term: its id, or `key:<term set>/<key>`. |
| `--title` | The text shown (an item's or a term's title when empty). |
| `--top` | Move it to the top level (`menu.update`). |
| `--url` | Point at this URL of another site (`https:`, `mailto:`, `tel:`). |

## `corlith menu create`

Make an empty menu. It is shown where a placement of the site puts it. Refused when the name is in use.

| | |
|---|---|
| Tool | `menu.create` |
| Needs | `menus.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `menu.create` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `MENU` (required) | The menu's key, e.g. `service`: lower-case letters, digits and `_`, beginning with a letter. It cannot be changed later. |
| `LABEL` (required) | What people call it, e.g. `Service`. |

## `corlith menu list`

Every menu's links as stored, depth first (each with its menu, its key and its parent's).

| | |
|---|---|
| Tool | `menu.list` |
| Needs | `menus.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith menu remove`

Remove one link (without links below it) from a menu. Destructive: confirmed, never run for an API token on any front and not offered to agents; both may ask a person for it through the approval inbox (`approval.ask`), where the site takes requests.

| | |
|---|---|
| Tool | `menu.remove` |
| Needs | `menus.administer` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `menu.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `MENU` (required) | The menu, e.g. `main`. |
| `ID` (required) | The link's key within the menu: lower-case letters, digits, `-` and `_`. |
| `--disable` | Hide it. |
| `--enable` | Show it again (`menu.update`). |
| `--item` | Point at this content item: its id, or `key:<type>/<key>`. |
| `--parent` | Put it below the link with this key (`menu.add`, `menu.update`). |
| `--path` | Point at this path of the site, e.g. `/about`. |
| `--position` | Its position among its siblings (lower first). |
| `--term` | Point at this term: its id, or `key:<term set>/<key>`. |
| `--title` | The text shown (an item's or a term's title when empty). |
| `--top` | Move it to the top level (`menu.update`). |
| `--url` | Point at this URL of another site (`https:`, `mailto:`, `tel:`). |

## `corlith menu rename`

Change what people call a menu. Its key and its links stay.

| | |
|---|---|
| Tool | `menu.rename` |
| Needs | `menus.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `menu.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `MENU` (required) | The menu's key, e.g. `service`: lower-case letters, digits and `_`, beginning with a letter. It cannot be changed later. |
| `LABEL` (required) | What people call it, e.g. `Service`. |

## `corlith menu update`

Change one link of a menu: its title, where it points, its position, whether it is shown, and the link it is below (`parent`, or `top` for none; the links below it move with it).

| | |
|---|---|
| Tool | `menu.update` |
| Needs | `menus.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `menu.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `MENU` (required) | The menu, e.g. `main`. |
| `ID` (required) | The link's key within the menu: lower-case letters, digits, `-` and `_`. |
| `--disable` | Hide it. |
| `--enable` | Show it again (`menu.update`). |
| `--item` | Point at this content item: its id, or `key:<type>/<key>`. |
| `--parent` | Put it below the link with this key (`menu.add`, `menu.update`). |
| `--path` | Point at this path of the site, e.g. `/about`. |
| `--position` | Its position among its siblings (lower first). |
| `--term` | Point at this term: its id, or `key:<term set>/<key>`. |
| `--title` | The text shown (an item's or a term's title when empty). |
| `--top` | Move it to the top level (`menu.update`). |
| `--url` | Point at this URL of another site (`https:`, `mailto:`, `tel:`). |

## `corlith preview changes`

What was changed in this preview since it was made: which items the caller may view, which of their fields it may see, and which configuration it administers. Names only, no values. At a site that is no preview `preview` is null and nothing is named. An item deleted in the preview is not named here.

| | |
|---|---|
| Tool | `preview.changes` |
| Needs | `content.view_published` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith role create`

Create a role (not an administrator role) with the given permissions.

| | |
|---|---|
| Tool | `role.create` |
| Needs | `role.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | no |
| Audit action | `role.create` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `NAME` (required) | The key, e.g. `editor`. |
| `LABEL` (required) | The label people see, e.g. `Editor`. |
| `--grant` | Permissions to grant, e.g. `admin.access`. |

## `corlith role delete`

Delete a role with its grants: who had it loses what it gave (never a built-in role).

| | |
|---|---|
| Tool | `role.delete` |
| Needs | `role.administer` |
| Changes authority (step-up) | yes |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `role.delete` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `ROLE` (required) | The role's key, e.g. `editor`. |

## `corlith role grant`

Grant permissions to a role, through the authority gate with the permission page's rules (the command line only today: no web front carries a step-up).

| | |
|---|---|
| Tool | `role.grant` |
| Needs | `role.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `role.grants` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `ROLE` (required) | The role's key, e.g. `editor`. |
| `--confirm-restricted` | Grant a restricted permission to `authenticated`, knowing it gives it to everyone (a dry run does without). |
| `--permission` (required) | The permissions, e.g. `content.view_published`. |

## `corlith role list`

List roles and their permissions.

| | |
|---|---|
| Tool | `role.list` |
| Needs | `role.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith role permissions`

What one role is granted.

| | |
|---|---|
| Tool | `role.permissions` |
| Needs | `role.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `ROLE` (required) | The role's key, e.g. `editor`. |

## `corlith role revoke`

Revoke permissions from a role, through the authority gate with the permission page's rules (the command line only today: no web front carries a step-up).

| | |
|---|---|
| Tool | `role.revoke` |
| Needs | `role.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `role.grants` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `ROLE` (required) | The role's key, e.g. `editor`. |
| `--permission` (required) | The permissions, e.g. `content.view_published`. |

## `corlith routes`

Every route of the site with what it needs: the modules' pages, the web API's operations and the tools.

| | |
|---|---|
| Tool | `routes.list` |
| Needs | `site.status` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith search status`

The search index in use, how many documents it holds and the last rebuild.

| | |
|---|---|
| Tool | `search.status` |
| Needs | `search.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith state delete`

Remove a key from the site's key/value store, for a repair.

| | |
|---|---|
| Tool | `state.delete` |
| Needs | `config.administer` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | yes |
| Audit action | `state.delete` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `NAMESPACE` (required) | The namespace, e.g. `search`. |
| `KEY` (required) | The key, e.g. `rebuild`. |

## `corlith state get`

Show what the site's key/value store holds under a key (never a secret, nor what something is allowed by).

| | |
|---|---|
| Tool | `state.get` |
| Needs | `config.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `NAMESPACE` (required) | The namespace, e.g. `search`. |
| `KEY` (required) | The key, e.g. `rebuild`. |

## `corlith state list`

List the keys of a namespace of the site's key/value store that are read and written by hand.

| | |
|---|---|
| Tool | `state.list` |
| Needs | `config.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `NAMESPACE` (required) | The namespace, e.g. `search`. |

## `corlith state set`

Write a value into the site's key/value store, for a repair (never a secret, nor what something is allowed by).

| | |
|---|---|
| Tool | `state.set` |
| Needs | `config.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `state.set` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `NAMESPACE` (required) | The namespace, e.g. `search`. |
| `KEY` (required) | The key, e.g. `rebuild`. |
| `VALUE` (required) | The value, as JSON (a text in its quotation marks). |

## `corlith status`

The site's version, database and its migrations, storage, mail, jobs, search, cache backend and scheduled backups.

| | |
|---|---|
| Tool | `site.status` |
| Needs | `site.status` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith term create`

Create a published term in a term set (its parent and position are its `parent` and `position` values).

| | |
|---|---|
| Tool | `term.create` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `content.publish` |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for a term: its term set), e.g. `article`. |
| `TITLE` (required) |  |
| `--key` | Its stable key: lower-case letters, digits and `_` (needs `content.set_keys`; never one another item of the type has or had). |
| `--values` | Field values by field name, as JSON (each field type's form: text a string, a reference an id, formatted text `{"format": …, "value": …}`). |

## `corlith term create-set`

Make a term set, whose terms can be put below one another and in an order. Refused when the name is in use.

| | |
|---|---|
| Tool | `term.create_set` |
| Needs | `structure.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `subtype.create` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `NAME` (required) | Its key, e.g. `topics`: lower-case letters, digits and `_`, beginning with a letter. It cannot be changed here later. |
| `LABEL` (required) | What people call it, e.g. `Topics`. |
| `--description` |  |

## `corlith term delete`

Delete a term and its revisions (the terms below it move to the top); recorded in the audit log. Destructive: confirmed, never run for an API token on any front and not offered to agents; both may ask a person for it through the approval inbox (`approval.ask`), where the site takes requests.

| | |
|---|---|
| Tool | `term.delete` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `content.delete` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for a term: its term set). |
| `ID` (required) | The item's id, or `key:<its key>`. |

## `corlith term list`

A page of the terms of a term set the caller may view, oldest change first (at most 50; long values cut).

| | |
|---|---|
| Tool | `term.list` |
| Needs | `term.view_published` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for terms: the term set), e.g. `article`. |
| `--cursor` | Where to continue: a previous page's `next_cursor`. |
| `--language` | Show each item in this language where the caller may read it so (default: the site's). |
| `--limit` | How many items (default 20, at most 50). |
| `--status` | Only `published` or `unpublished` items. |
| `--updated-since` | Only items changed at or after this time (RFC 3339). |

## `corlith term rekey`

Change the stable key a term has: its former key is retired for ever (only the operator can release it). Destructive: confirmed, never run for an API token on any front and not offered to agents; both may ask a person for it through the approval inbox (`approval.ask`), where the site takes requests.

| | |
|---|---|
| Tool | `term.rekey` |
| Needs | `admin.access`, `content.set_keys` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | yes |
| Audit action | none |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for a term: its term set). |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `KEY` (required) | Its new key: lower-case letters, digits and `_`, never one another item of the type has or had. |

## `corlith term update`

Change a term's title or values (its parent and position included), against the revision read.

| | |
|---|---|
| Tool | `term.update` |
| Needs | `admin.access` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | none |
| Recorded as a revision | yes |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type (for a term: its term set). |
| `ID` (required) | The item's id, or `key:<its key>`. |
| `--expected-revision` | The revision the change is made against (default: the one read now); another is a conflict. |
| `--set-key` | Give it this key, when it has none (needs `content.set_keys`; never a key another item has or had). A key it has is changed by `content.rekey` / `term.rekey`. |
| `--title` |  |
| `--values` | The values to change, by field name (`null` empties one; a field not named keeps its value). |

## `corlith translations export`

Write the interface's wording in one language to a file for a translator, each message under its English text.

| | |
|---|---|
| Tool | `translations.export` |
| Needs | `interface.override` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `LANGUAGE` (required) | The language's code (`fr`). |
| `FILE` (required) | The file to write (`-`: standard output, and nothing else is printed). |
| `--which` | Which messages: all (unless given), missing or overrides. |

## `corlith translations import`

Read a translated file of the interface's wording: what it words otherwise than the installed catalogues becomes the site's own wording.

| | |
|---|---|
| Tool | `translations.import` |
| Needs | `interface.override` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `interface.overrides.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `LANGUAGE` (required) | The language's code (`fr`). |
| `FILE` (required) | The file to read (`-`: standard input). |
| `--replace` | Also drop the site's own wording of messages the file does not have. |

## `corlith translations status`

How much of the interface each language of the site has wording for, and how much of it the site words itself.

| | |
|---|---|
| Tool | `translations.status` |
| Needs | `interface.override` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--language` | Only this language, by its code (`fr`). |

## `corlith type add-field`

Add one field to a content type, after the ones it has. Items keep their values; the new field is empty in each.

| | |
|---|---|
| Tool | `type.add_field` |
| Needs | `structure.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `subtype.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type, by its key. |
| `--field` (required) | The field. |

## `corlith type change-field`

Change how a field of a content type is presented to who fills it in: its label, its help and whether it is required. Its key, its field type and every value stay. An item without a value of a field that becomes required can be saved again only with one.

| | |
|---|---|
| Tool | `type.change_field` |
| Needs | `structure.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | yes |
| Audit action | `subtype.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `TYPE` (required) | The content type, by its key. |
| `FIELD` (required) | The field, by its key. |
| `--help-text` | Help shown beside it in the form (as it is unless given; empty: none). |
| `--label` | What the form calls it from now on (as it is unless given). |
| `--optional` | An item can be saved without it from now on. |
| `--required` | An item cannot be saved without it from now on. |

## `corlith type create`

Make a content type with its fields, ready for items. Refused when the name is in use.

| | |
|---|---|
| Tool | `type.create` |
| Needs | `structure.administer` |
| Changes authority (step-up) | no |
| Effect | write |
| Idempotent | no |
| Audit action | `subtype.create` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `NAME` (required) | Its key, e.g. `event`: lower-case letters, digits and `_`, beginning with a letter. It cannot be changed here later. |
| `LABEL` (required) | What people call it, e.g. `Event`. |
| `--description` |  |
| `--field` | Its fields, in the order of the form. Every item has a title beside them: give none here. |

## `corlith type remove-field`

Remove a field from a content type, and with it its value from every item: the dry run says from how many. Earlier versions of the items keep theirs. Destructive: confirmed, never run for an API token and not offered to agents.

| | |
|---|---|
| Tool | `type.remove_field` |
| Needs | `structure.administer` |
| Changes authority (step-up) | no |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `subtype.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `TYPE` (required) | The content type, by its key. |
| `FIELD` (required) | The field, by its key. |

## `corlith user assign-role`

Give an account a role, its others unchanged (a role you hold every permission of).

| | |
|---|---|
| Tool | `user.assign_role` |
| Needs | `user.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `user.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |
| `ROLE` (required) | The role's key, e.g. `editor`. |

## `corlith user block`

Block a user: they can no longer sign in (the last active administrator cannot be blocked).

| | |
|---|---|
| Tool | `user.block` |
| Needs | `user.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `user.status` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |

## `corlith user create`

Create an active user account, with roles.

| | |
|---|---|
| Tool | `user.create` |
| Needs | `user.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | no |
| Audit action | `user.create` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |
| `EMAIL` (required) |  |
| `--password-stdin` | Read the password from the first line of standard input (otherwise `CORLITH_PASSWORD` is used). |
| `--role` | Roles to assign (each must exist), e.g. `administrator`. |
| `--time-zone` | Also set the site's time zone, such as `Europe/Berlin`. Without it, and while the site has none, a terminal is asked for it when an administrator is created. |

## `corlith user delete`

Delete an account (never the last active administrator's); what it wrote stays.

| | |
|---|---|
| Tool | `user.delete` |
| Needs | `user.administer` |
| Changes authority (step-up) | yes |
| Effect | destructive (needs confirmation) |
| Idempotent | no |
| Audit action | `user.delete` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |

## `corlith user end-sessions`

Sign an account out: of one session, or of every one, which also ends its API tokens and any sign-in link.

| | |
|---|---|
| Tool | `user.end_sessions` |
| Needs | `user.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | no |
| Audit action | `user.sessions.end` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |
| `--session` | Only this session, as `user.sessions` names it. |

## `corlith user list`

List accounts by username, with their roles.

| | |
|---|---|
| Tool | `user.list` |
| Needs | `user.view` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--limit` | At most this many (50 unless given, 500 at most). |
| `--offset` | Pass over this many first. |
| `--search` | Only accounts with this in their username or email address (needs `user.administer`). |
| `--status` | Only accounts of this status: active, blocked or pending. |

## `corlith user remove-role`

Take a role from an account, its others unchanged (the last active administrator keeps theirs).

| | |
|---|---|
| Tool | `user.remove_role` |
| Needs | `user.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | no |
| Audit action | `user.update` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |
| `ROLE` (required) | The role's key, e.g. `editor`. |

## `corlith user sessions`

List the sessions an account is signed in on.

| | |
|---|---|
| Tool | `user.sessions` |
| Needs | `user.administer` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `USERNAME` (required) |  |

## `corlith user show`

Show one account: its status and its roles; to who administers accounts also whether its address is confirmed and whether it uses two-step sign-in.

| | |
|---|---|
| Tool | `user.show` |
| Needs | `user.view` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `USERNAME` (required) |  |

## `corlith user sign-in-link`

Make a link that signs an active account in for one session, once, within ten minutes. It confirms no change that asks for the password and resets no second step: `user two-step-reset` does that. For an account that uses two-step sign-in it is made only with --recovery, which is recorded.

| | |
|---|---|
| Tool | `user.sign_in_link` |
| Needs | `user.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | no |
| Audit action | `user.sign_in_link` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli |

| Argument | |
|---|---|
| `USERNAME` (required) |  |
| `--recovery` | Also for an account that uses two-step sign-in, whose second step the link passes over this once: the next sign-in asks for it again. The record says so. |

## `corlith user unblock`

Unblock a user.

| | |
|---|---|
| Tool | `user.unblock` |
| Needs | `user.administer` |
| Changes authority (step-up) | yes |
| Effect | write |
| Idempotent | yes |
| Audit action | `user.status` |
| Recorded as a revision | no |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |
