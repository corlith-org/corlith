# Tool commands

<!-- Generated from the tool definitions by `cargo run -p corlith-cli --example command_reference`; do not edit by hand. -->

These commands are tools: each is declared once, and the same definition gives its command, its web API route (`POST /api/v1/tools/<name>`, described in `/api/v1/openapi.json`) and its entry in the agent interface (`POST /api/v1/agent`). The command line runs them as the operator, through the same checks as the other fronts (see the agent guide for those).

## Conventions

Every tool command takes:

| Option | What it does |
|---|---|
| `--format text\|table\|json\|yaml` | How to print the output (`text`, for a person, is the default). |
| `--fields a,b` | Print only these fields (of each row, for a list), in this order. |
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
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api, agent |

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
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `DIR` (required) | The directory to write `<name>.yml` files to (other `.yml` files there are removed). |

## `corlith config import`

Make the stored configuration match the documents given exactly: documents not given are deleted (site-local ones are kept).

| | |
|---|---|
| Tool | `config.import` |
| Needs | `config.administer` |
| Changes authority (step-up) | yes |
| Effect | destructive (needs confirmation) |
| Idempotent | yes |
| Audit action | `config.import` |
| Dry run | yes |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `DIR` (required) | The directory of `<name>.yml` files to read. |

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
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `--type` | Only this job type. |
| `--limit` | At most this many (default 50, at most 500). |
| `--queue` | Only this queue. |
| `--state` | Only jobs in this state: pending, running, succeeded, dead or cancelled. |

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
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `NAME` (required) | The key, e.g. `editor`. |
| `LABEL` (required) | The label people see, e.g. `Editor`. |
| `--grant` | Permissions to grant, e.g. `admin.access`. |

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
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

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
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

## `corlith status`

The site's version, database and its migrations, storage, mail, jobs, search and cache backend.

| | |
|---|---|
| Tool | `site.status` |
| Needs | `site.status` |
| Changes authority (step-up) | no |
| Effect | read |
| Idempotent | yes |
| Audit action | none (changes nothing) |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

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
| Dry run | no |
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
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |
| `EMAIL` (required) |  |
| `--password-stdin` | Read the password from the first line of standard input (otherwise `CORLITH_PASSWORD` is used). |
| `--role` | Roles to assign (each must exist), e.g. `administrator`. |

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
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |
