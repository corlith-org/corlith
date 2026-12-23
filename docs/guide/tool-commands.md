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
| Recorded as a revision | no |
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
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api, agent |

| Argument | |
|---|---|
| `DIR` (required) | The directory to write `<name>.yml` files to (other `.yml` files there are removed). |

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
| `--key` | Its stable key: lower-case letters, digits and `_` (needs `content.set_keys`; never one
another item of the type has or had). |
| `--values` | Field values by field name, as JSON (each field type's form: text a string, a reference
an id, formatted text `{"format": …, "value": …}`). |

## `corlith content delete`

Delete an item, its translations and its revisions (and what a `cascade` reference removes with it); recorded in the audit log. Destructive: confirmed, never run for an API token on any front and not offered to agents until the approval inbox exists.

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

Create or update the items, terms and menu links a directory of content files names by key, through the content form's checks: every file is checked before anything is written, then each item is saved in turn (a save refused part way leaves the earlier ones made); a second run changes nothing; a field is changed only as a file gives it (emptied only when given empty; a value the file does not give stays, and is named); nothing is deleted or taken down and no key is changed. Run it with --dry-run first; --expect with the digest it prints holds the run to it. The operator's only; recorded when it starts and when it ends, naming every revision written.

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
| `--expect` | The digest the dry run printed: the run is refused, with nothing written, unless it would
do exactly what the dry run listed — the same files, over the same versions. |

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
| `--expect` | The digest the dry run printed: a real run is refused unless it would delete exactly the
set the dry run listed — the same items, at the same revisions, with the same items
removed with them and the same items losing a reference, and the same links, stored as
they were (so a changed or wrong directory deletes nothing unseen). |

## `corlith content publish`

Publish an item of a type without review stages (one with stages is published by a stage move).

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

Change the stable key an item has: its former key is retired for ever (only the operator can release it), so whatever named the item by it names nothing. Destructive: confirmed, never run for an API token on any front and not offered to agents until the approval inbox exists.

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
| `KEY` (required) | Its new key: lower-case letters, digits and `_`, never one another item of the type has
or had. |

## `corlith content release-key`

Release a retired stable key of a content type or a term set, so a later item may take it (the operator's only; recorded in the audit log). Whatever still names the key will name that item. Destructive: confirmed, never run for an API token on any front and not offered to agents until the approval inbox exists.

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

Take an item of a type without review stages down (unpublish it). Destructive: confirmed, never run for an API token on any front and not offered to agents until the approval inbox exists.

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
| `TYPE` (required) | The content type (for a term: its term set). |
| `ID` (required) | The item's id, or `key:<its key>`. |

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
| `--expected-revision` | The revision the change is made against (default: the one read now); another is a
conflict. |
| `--set-key` | Give it this key, when it has none (needs `content.set_keys`; never a key another item
has or had). A key it has is changed by `content.rekey` / `term.rekey`. |
| `--title` |  |
| `--values` | The values to change, by field name (`null` empties one; a field not named keeps its
value). |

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
| `--parent` | Put it below the link with this key (`menu.add` only; none: the top level). |
| `--path` | Point at this path of the site, e.g. `/about`. |
| `--position` | Its position among its siblings (lower first). |
| `--term` | Point at this term: its id, or `key:<term set>/<key>`. |
| `--title` | The text shown (an item's or a term's title when empty). |
| `--url` | Point at this URL of another site (`https:`, `mailto:`, `tel:`). |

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

Remove one link (without links below it) from a menu. Destructive: confirmed, never run for an API token on any front and not offered to agents until the approval inbox exists.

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
| `--parent` | Put it below the link with this key (`menu.add` only; none: the top level). |
| `--path` | Point at this path of the site, e.g. `/about`. |
| `--position` | Its position among its siblings (lower first). |
| `--term` | Point at this term: its id, or `key:<term set>/<key>`. |
| `--title` | The text shown (an item's or a term's title when empty). |
| `--url` | Point at this URL of another site (`https:`, `mailto:`, `tel:`). |

## `corlith menu update`

Change one link of a menu: its title, where it points, its position, whether it is shown.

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
| `--parent` | Put it below the link with this key (`menu.add` only; none: the top level). |
| `--path` | Point at this path of the site, e.g. `/about`. |
| `--position` | Its position among its siblings (lower first). |
| `--term` | Point at this term: its id, or `key:<term set>/<key>`. |
| `--title` | The text shown (an item's or a term's title when empty). |
| `--url` | Point at this URL of another site (`https:`, `mailto:`, `tel:`). |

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
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `NAME` (required) | The key, e.g. `editor`. |
| `LABEL` (required) | The label people see, e.g. `Editor`. |
| `--grant` | Permissions to grant, e.g. `admin.access`. |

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
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `ROLE` (required) | The role's key, e.g. `editor`. |
| `--confirm-restricted` | Grant a restricted permission to `authenticated`, knowing it gives it to everyone. |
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
| Dry run | no |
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
| `--key` | Its stable key: lower-case letters, digits and `_` (needs `content.set_keys`; never one
another item of the type has or had). |
| `--values` | Field values by field name, as JSON (each field type's form: text a string, a reference
an id, formatted text `{"format": …, "value": …}`). |

## `corlith term delete`

Delete a term and its revisions (the terms below it move to the top); recorded in the audit log. Destructive: confirmed, never run for an API token on any front and not offered to agents until the approval inbox exists.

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

Change the stable key a term has: its former key is retired for ever (only the operator can release it). Destructive: confirmed, never run for an API token on any front and not offered to agents until the approval inbox exists.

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
| `KEY` (required) | Its new key: lower-case letters, digits and `_`, never one another item of the type has
or had. |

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
| `--expected-revision` | The revision the change is made against (default: the one read now); another is a
conflict. |
| `--set-key` | Give it this key, when it has none (needs `content.set_keys`; never a key another item
has or had). A key it has is changed by `content.rekey` / `term.rekey`. |
| `--title` |  |
| `--values` | The values to change, by field name (`null` empties one; a field not named keeps its
value). |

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
| Recorded as a revision | no |
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |
| `EMAIL` (required) |  |
| `--password-stdin` | Read the password from the first line of standard input (otherwise `CORLITH_PASSWORD` is used). |
| `--role` | Roles to assign (each must exist), e.g. `administrator`. |
| `--time-zone` | Also set the site's time zone, such as `Europe/Berlin`. Without it, and while the site has none, a terminal is asked for it when an administrator is created. |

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
| Dry run | no |
| Stability | experimental |
| Fronts | cli, api |

| Argument | |
|---|---|
| `USERNAME` (required) |  |
