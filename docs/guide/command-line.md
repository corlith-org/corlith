# Command-line reference

This is a reference for every `corlith` command and option. It is written from the command
definitions in `crates/corlith-cli`. `corlith --help` and `corlith <command> --help` print the
same information from the binary.

> **Status: pre-release.** Commands may change before a first release. See
> [docs/ROADMAP.md](../ROADMAP.md) for what is planned.

Other guides: [self-hosting](self-hosting.md), [site builders](site-builders.md),
[agents](agents.md). The index is [README.md](README.md).

## How commands work

- The binary is `corlith`. In a source checkout, run it as
  `cargo run -p corlith-cli -- <command>`. In the container image it is the entry point, so
  `docker exec <container> corlith <command>` works.
- Commands read the same settings as the server: `corlith.toml` in the working directory and
  `CORLITH_SECTION__KEY` environment variables. See the [settings tables](self-hosting.md#settings).
- Most commands open the whole application first. That applies pending database migrations
  and installs new modules, exactly as `serve` does. The exceptions are `healthcheck` (it only
  asks a running server), `plugin keygen`, `plugin pack`, `plugin verify`,
  `plugin ledger-key generate` and `ai draft`/`ai qualify`/`ai build`, which do not need the
  database for their work, `doctor`, which reports pending migrations and new modules and applies or installs none (it opens
  the application only when neither waits), `targets`, `sync` and `scaffold`, and the
  `backup` commands, which leave migrations alone (all but `backup now` and `backup list`).
- Changes made from the command line run as the **command-line operator**, which has full
  authority. They are audited like any other change. See [agents.md](agents.md#actors-and-authority).
- Passwords are never taken from arguments. Use `--password-stdin` to read the first line of
  standard input, or set `CORLITH_PASSWORD`.
- A command that fails prints `Error: <message>` to standard error and exits with a non-zero
  status.
- Many commands are **tools**: the same operation is on the web API and the agent interface
  (unless its reference says why not). They take `--format text|table|json|yaml`, `--fields`,
  `--filter FIELD=TEXT` (for a list; `FIELD~TEXT` for text within it), `--yes`, `--no-input` and
  `--dry-run`, and exit with stable
  statuses (3 not found, 4 denied, 5 invalid, 6 conflict, 7 not confirmed). Their reference,
  generated from their definitions, is [tool-commands.md](tool-commands.md).

### Global options

These go before or after the command.

| Option | Environment variable | Default | Meaning |
|---|---|---|---|
| `--settings <FILE>` | `CORLITH_SETTINGS_FILE` | `corlith.toml` | The settings file. The file may be absent. Environment variables override it. |
| `--log-format <text\|json>` | `CORLITH_LOG_FORMAT` | `text` | Log format. Logs go to standard error. |
| `--version` | none | none | Print the version. |
| `--help` | none | none | Print help for the command. |

The `RUST_LOG` environment variable sets the log level. `serve` and `jobs work` default to
`info`. Everything else defaults to `warn`.

## Run the site

| Command | Purpose |
|---|---|
| `corlith serve` | Run the web server on `http.bind` until Ctrl-C or SIGTERM. Applies migrations first and, unless `jobs.workers = false`, runs the job workers. In-flight requests finish before it stops. |
| `corlith setup [--host <NAME>]… [--end-after <HOURS>]` | Set a new site up in the browser, with a one-time code from this command's output, and then run it. Ends by itself when nobody uses it for four hours (`--end-after`). Refused once the site has an account. See [Set up a new site](self-hosting.md#set-up-a-new-site). |
| `corlith setup --non-interactive [--answers <FILE>]` | The same from a TOML file and `CORLITH_SETUP__…` variables, for scripts and containers; it ends when the site is there. When its database has an account already it changes nothing and succeeds. |
| `corlith healthcheck` | Exit successfully only if the server on `http.bind` answers `GET /healthz` with 200. A wildcard bind address is tried on this machine. Gives up after 5 seconds. |
| `corlith migrate` | Apply pending database migrations and install new modules, then say what changed, or that nothing was to do. |
| `corlith status` | The site's version, database and its migrations (applied, pending), storage, mail, jobs by state, search, cache backend and how [scheduled backups](self-hosting.md#backups-on-a-schedule) stand. |
| `corlith doctor [--strict]` | Check the site: pending migrations, modules not installed yet and one-time steps, plugins that do not run, warnings, storage, mail, the model providers chosen by name, cache, search, jobs and the keys the configuration names. Exits with 1 when it finds a problem, with `--strict` also for a warning. |
| `corlith routes` | Every route with what it needs: the modules' pages (their handlers decide), the web API's operations and the tools (their permissions). |

```sh
corlith serve
corlith healthcheck
corlith migrate
```

### `corlith maintenance`

| Command | Purpose |
|---|---|
| `maintenance on [--retry-after <SECONDS>]` | Everyone but signed-in administrators (accounts with the permission *Turn maintenance mode on and off, and use the site during it*) gets a page that says to come back later, with status 503 and `Retry-After` (300 seconds unless given; at most a day). API tokens are refused too. Signing in, `/healthz` and static files go on working, and so do background jobs. Given again, it changes `Retry-After`. Audited. |
| `maintenance off` | Turn it off, whoever turned it on. Audited. |
| `maintenance status` | Whether it is on, since when, and whether a deploy turned it on. |

Every server follows within a second. A cache in front of the site may show a page it stored before
for as long as the page allowed.

### `corlith deploy`

| Command | Purpose |
|---|---|
| `deploy [DIR] [--keep-maintenance] [--retry-after <SECONDS>] [--take-over] [--yes]` | Bring the site up to date with this version of the program. |
| `deploy status` | The last deploy, and each one-time step: waiting, done, marked as done or not needed. |
| `deploy mark <STEP> [--undo]` | Record a one-time step as done without running it; with `--undo`, the next deploy does it again. Audited. |

`deploy` does six things, always in this order:

1. maintenance on;
2. database migrations, and new modules installed;
3. the configuration in `DIR` imported, if you give it (as `config import` does: documents that are
   not in `DIR` are deleted);
4. the one-time steps of this version that the site has not done;
5. every cache cleared, then the front page and the newest items warmed;
6. maintenance off (with `--keep-maintenance` it stays on).

**When a step fails, the deploy stops there and maintenance stays on.** Nothing after the step is
done, and visitors keep seeing the maintenance page. Put right what the message says and run
`corlith deploy` again: what is done is not done twice. Or go back: `corlith restore` with the
backup you made before (`corlith backup create`; a deploy makes none). A page that could not
be warmed, and a one-time step that says something is left to do, are printed as warnings and do
not stop it.

- Maintenance that you turned on yourself before the deploy stays on after it.
- A second deploy is refused while one is running. If one was killed, check that it is gone and give
  `--take-over`.
- Files that no site imports (not YAML, a name that is not a document's, a document that describes
  another installation) are refused before anything changes.
- Documents that the new version's modules create when this deploy installs them are kept although
  your files do not have them, and the deploy names them in a warning. Run `corlith config export`
  afterwards: the next deploy of the old files deletes them.
- If somebody turns maintenance mode off while a deploy runs, it goes on and says so at the end.
- It asks for confirmation unless `--yes` is given. It has no dry run: use
  `config import <DIR> --dry-run` and `doctor` before it.

```sh
corlith doctor
corlith deploy ./config --yes
corlith deploy status
```

## People and roles

### `corlith user`

| Command | Purpose |
|---|---|
| `user create <USERNAME> <EMAIL> [--role <ROLE>]... [--password-stdin] [--time-zone <ZONE>]` | Create an active account. `--role` is repeatable. `--time-zone` also sets the site's time zone. |
| `user password <USERNAME> [--password-stdin]` | Set a user's password. |
| `user block <USERNAME>` | Block an account. It can no longer log in. |
| `user unblock <USERNAME>` | Unblock an account. |
| `user list [--search <TEXT>] [--status <STATUS>] [--limit <N>] [--offset <N>]` | List accounts by username, with their roles. `--filter roles=editor` keeps those with a role, of the accounts listed. |
| `user show <USERNAME>` | One account: status, roles, confirmed address, two-step sign-in. (Over the web API, the last two only for someone who may administer accounts.) |
| `user delete <USERNAME> [--yes]` | Delete an account; what it wrote stays. Never the last active administrator's. |
| `user assign-role <USERNAME> <ROLE>`, `user remove-role <USERNAME> <ROLE>` | Give an account a role, or take one from it; its other roles stay. |
| `user sessions <USERNAME>` | The sessions an account is signed in on. On the command line only. It looks through at most 100 000 sessions of the site and says when there are more. |
| `user end-sessions <USERNAME> [--session <KEY>]` | Sign an account out of one session (`KEY` as `user sessions` prints it), or of every one, which also ends its API tokens and any sign-in link. |
| `user sign-in-link <USERNAME> [--recovery]` | Print a link that signs the account in once, within ten minutes, without its password. A newer link replaces it. The account must be active; its address need not be confirmed. For an account with two-step sign-in it is refused unless you say `--recovery`: the link then passes over the second step **once**. It does not help someone who lost their authenticator for longer than that session: they cannot replace it without a code, and the next sign-in asks for one again. Use `user two-step-reset` for them. The link also confirms nothing: a change that asks for the password still asks. Audited when it is made and when it is used. Send it only to the account's owner: whoever opens it is signed in as them. |
| `user two-step-reset <USERNAME>` | Remove an account's authenticator and recovery codes (lock-out recovery). The account then signs in with its password alone, or sets up a new authenticator if a role requires one. Audited; ends the account's sessions and API tokens. |
| `user two-step-enrolment-code <USERNAME>` | Issue the account the enrolment code it enters at its next sign-in before it sets up the authenticator a role requires (for a site that sends no mail, or an account without a confirmed address). Printed once; works once, for 24 hours. Audited. |

Passwords must be at least 12 characters. Without `--password-stdin`, the password comes from
`CORLITH_PASSWORD`.

```sh
printf '%s\n' 'a long admin password' | \
  corlith user create admin admin@example.com --role administrator --password-stdin \
    --time-zone Europe/Berlin
```

The [time zone](site-builders.md#dates-and-times) is the site's: every page shows times on that
clock. Leave the option out and a terminal asks for it, suggesting this machine's, when you create
an administrator and the site has none yet. A password that is piped in leaves nobody to ask: the
command then says that the site has no time zone, and the dashboard asks the administrator.

### `corlith role`

| Command | Purpose |
|---|---|
| `role create <NAME> <LABEL> [--grant <PERMISSION>]...` | Create a role that is not an administrator role, with the given permissions. `NAME` is a key such as `editor`. `--grant` is repeatable. |
| `role list` | List roles and their permissions. |
| `role delete <ROLE> [--yes]` | Delete a role with its grants; who had it loses what it gave. Never a built-in role. |
| `role permissions <ROLE>` | What one role is granted. |
| `role grant <ROLE> --permission <PERMISSION>... [--confirm-restricted]` | Grant permissions to a role, through the Permissions page's rules (who may grant what, restricted permissions, never `anonymous`, role administration kept, and no one removing their own access to the page). `--confirm-restricted` grants a restricted permission to `authenticated`, which gives it to everyone who signs in. An administrator role holds every permission and keeps no grants: granting to it is refused. |
| `role revoke <ROLE> --permission <PERMISSION>...` | Revoke permissions from a role, through the same rules (an administrator role is refused). |

```sh
corlith role create editor "Editor" --grant admin.access --grant user.view
corlith role list
corlith role grant editor --permission content.view_unpublished
corlith role revoke editor --permission user.view
```

`role grant` and `role revoke` change who may do what, so they need the acting person's step-up.
**Today only the command line can run them:** no web front carries a signed-in person's step-up
(the web API builds every caller's origin without one and takes no password), an API token is
refused them, and an agent is not offered them. Granting or revoking what a role already has or
lacks changes nothing and records nothing; the answer is the role's grants as stored.

The built-in roles are `anonymous`, `authenticated` and `administrator`.

## Configuration

### `corlith config`

| Command | Purpose |
|---|---|
| `config export <DIR>` | Write every configuration document to `<DIR>/<name>.yml`. Site-local documents are never exported. Menu links, pieces in zones and the home page name content by its key where it has one ([keys](site-builders.md)), so they mean the same item on another site. |
| `config import <DIR> [--only <NAME>]... [--dry-run] [--yes]` | Make the stored configuration match the documents in `<DIR>`. Within the namespaces it covers, it creates, updates and deletes. With `--only`, it imports just the documents named (each must be in `<DIR>`) and leaves every other stored document as it is: nothing is deleted, and the stored documents that depend on the ones named (presentations, entry forms, search settings, translations) are checked as a full import would check them. Through the web API, `"only": []` is refused: name at least one document, or leave `only` out for a full import. `--dry-run` only shows what would change. It cannot be undone: it asks for confirmation unless `--yes` is given (with `--no-input`, it is refused instead). |

| `config status <DIR>` | Which documents differ between the files in `<DIR>` and the site: only in the files, only on the site, or changed. |
| `config diff <DIR>` | The same, with each value that differs. |
| `config get <NAME> [--key <KEY>]` | Print one document, or one value of it. `KEY` names members and list positions joined by dots: `resolution.url_prefix`, `languages.0.name`. |
| `config set <NAME> <VALUE> [--key <KEY>] [--dry-run] [--yes]` | Store one value, or without `--key` the whole document. `VALUE` is YAML: `true` is a boolean, `'"true"'` is text. |
| `config delete <NAME> [--key <KEY>] [--dry-run] [--yes]` | Delete one document, or one value of it. |

`set` and `delete` go through every check of an import: a value that does not fit is refused, and so
is deleting something that other documents or content still need. A secret is never printed,
compared or set by these commands: `status` and `diff` only say that a document is a secret.

```sh
corlith config export ./config
corlith config diff ./config
corlith config get system.site --key name
corlith config set system.site "My site" --key name --yes
corlith config import ./config --dry-run
corlith config import ./config --yes
corlith config import ./config --only system.site --only subtype.content.post --yes
```

Imports run as the operator through the same planner and checks as the admin's import, and are
audited.

### `corlith content` files

| Command | Purpose |
|---|---|
| `content export <DIR>` | Write every content item and term that has a key, and every menu, as content files below `<DIR>` (created if needed; each file written to a temporary file and renamed into place, then the content files there that this export does not write again are removed, with any temporary file an interrupted export left more than an hour ago, nothing else). It is your full copy: unpublished items, drafts in review and values access hides are written too, with each item's translations, the address somebody typed and the review stage. No ids, accounts, dates or secrets. Lists what it could not write; a value it cannot write is marked `kept`, which an import leaves as it is. Refuses an item too large for an import to read. Recorded in the audit log. |
| `content import <DIR> [--dry-run] [--expect <DIGEST>]` | Create or update the items, terms and menu links the files name by key. Every file is checked before anything is written; then the items are saved one by one, so a save refused part way (something changed meanwhile) names its file and leaves the earlier ones made. A field is changed only as a file gives it, and emptied only when a file gives it empty (the dry run says `emptied`, and names the text format of every formatted text it would write); a field a file does not give, or marks `kept`, is left as it is, and one the item holds that is neither is named (`left as it is, not in the file`). `--expect` with the digest the dry run printed refuses the run, with nothing written, unless it does exactly what was listed. A second run changes nothing. Translations, addresses and stage moves are named each in the dry run; one you may not make refuses the import. Never deletes, never takes an item down, never changes a key. Recorded as `content.import` when it starts and when it ends, and each save as a revision. Files outside `content/`, `term/` and `menu/` (a README) are not read. |
| `content prune <DIR> [--dry-run] [--yes] [--expect <DIGEST>]` | Delete the items and terms with a key but no file, among the types the manifest lists (with what deleting each removes besides, listed and counted; an item that stays and loses a reference to a deleted one is listed too), and the links of each menu whose file is there that the file does not have. A real run needs `--expect` with the digest the dry run printed, and is refused if the set changed since, even to one of the same size (checked again as each item is deleted: the run stops at the first difference); refused over a directory with no item file, and for a listed type with keyed items and no file at all. It cannot be undone: it asks for confirmation unless `--yes` is given. |

Only the operator can run them: a link anywhere in the directory, a file outside the layout, a
file over 1 MiB or more than 10,000 files is refused. See the
[site-builders guide](site-builders.md#content-files) for the format.

### `corlith import`

| Command | Purpose |
|---|---|
| `import run <FILE> [--dry-run] [--map <FILE>] [--limit <N>] [--fetch-media --media-host <HOST>…]` | Import posts, pages, terms, menus and old addresses from a WordPress export file. `--dry-run` prints what would come, what has no place here and which addresses clash, and changes nothing. Running it again goes on where a run ended and makes nothing twice. Files are fetched only with `--fetch-media`, and only from the hosts named. |
| `import inspect <FILE> [--write <FILE>]` | List what a mapping file can name: types with the values entries have of their own (custom fields), term sets, menus, authors, languages. `--write` also writes a mapping file to begin from; a file that is there is not overwritten. Changes nothing of the site. |
| `import status [--run <ID>] [--limit <N>]` | The imports that ran, how each stands and what it counted. |
| `import messages [--run <ID>] [--level not_imported\|changed\|note\|kept] [--after <ID>] [--limit <N>]` | What an import said of single things. |
| `import rollback [--run <ID>] [--dry-run] [--yes]` | Delete what an import (the newest, unless named) made and nobody changed since; what is kept is listed. Asks for confirmation unless `--yes` is given. |

`run`, `inspect` and `rollback` are the operator's only here; the admin's page of imports (`/admin/imports`) shows the runs and rolls one back too. See [Moving a site](moving-a-site.md).

## Jobs, cache and mail

### `corlith jobs`

| Command | Purpose |
|---|---|
| `jobs work` | Run workers and the scheduler for the queues in `jobs.queues` until Ctrl-C or SIGTERM. Use it in a process apart from the web server, which then needs `jobs.workers = false`. |
| `jobs list [--state <STATE>] [--queue <QUEUE>] [--type <TYPE>] [--limit <N>]` | List jobs, newest first. Never shows payloads. `STATE` is `pending`, `running`, `succeeded`, `dead` or `cancelled`. `--limit` defaults to 50 and is at most 500. |
| `jobs show <ID>` | Show one job: its state, queue and times, why each failed attempt failed, and what may be done with it. Never its payload. `--format json` gives it to a script. |
| `jobs run-due [--limit <N>]` | Fire the schedules that are due and run the jobs that are due, one after another, then stop: for a site without running workers (call it from the system's scheduler), or to see at once what would run next. |
| `jobs retry <ID>` | Run a dead or cancelled job again from its first attempt. |
| `jobs cancel <ID>` | Cancel a pending job at once, or ask the worker of a running one to stop it. |
| `jobs pause <QUEUE>` | Pause a queue on every server. What may wait in it waits, the rest runs on: see [Pausing a queue](self-hosting.md#pausing-a-queue). |
| `jobs resume <QUEUE>` | Let the jobs of a paused queue run again. |
| `jobs prune [--state <STATE> --older-than-hours <N> [--queue <QUEUE>]]` | Delete finished jobs. With no options, deletes those past their retention (`[jobs.retention]`). With `--state` (`succeeded`, `dead` or `cancelled`), deletes jobs in that state that finished at least `--older-than-hours` ago (default 0). `--older-than-hours` and `--queue` need `--state`. |

```sh
corlith jobs list --state dead --queue mail
corlith jobs retry 0190a1b2-0000-7000-8000-000000000000
corlith jobs prune --state succeeded --older-than-hours 48
```

Each change is audited as the operator.

### `corlith cache`

| Command | Purpose |
|---|---|
| `cache clear` | Clear every cache, on every server. The site is slower until it warms up again. Audited. |
| `cache invalidate --tag <TAG>...` | Forget only what is cached under the tags given (up to 100), on every server. Tags are such as `entity:content:<id>` or `config:system.site`. Audited. |
| `cache bins` | What each bin of the cache holds: entries and bytes, in memory and in the database. The memory rows are those of the process that answers: this command, not your server. |
| `cache warm` | Render the first pages of the front page's list and the items on them into the cache, in every language. With `cache.backend = "memory"` it warms nothing for your server, whose memory is its own. Audited. |

### `corlith media renditions`

| Command | Purpose |
|---|---|
| `media renditions list` | The site's renditions: how each is made, and which presentations and entry forms name it. |
| `media renditions add <NAME> --operation <JSON>...` | Add one, such as `media renditions add card --operation '{"op":"scale_and_crop","width":600,"height":400}'`. `--label`, `--image-format`, `--quality`. |
| `media renditions change <NAME>` | Change what is given (`--operation`, `--label`, `--image-format` or `--own-format`, `--quality`); the rest stays. |
| `media renditions remove <NAME>` | Remove one with the copies made. Refused while a presentation or an entry form names it. |
| `media renditions flush [--rendition <NAME>]` | Remove the made renditions (smaller versions) of images. Each is made again when a page shows it. |
| `media renditions build [--rendition <NAME>]` | Queue the making of the renditions that images do not have yet, as background jobs. One that waits already is not queued again. |

### `corlith log`

| Command | Purpose |
|---|---|
| `log list [--log application\|audit] [--severity <SEVERITY>] [--source <SOURCE>] [--action <ACTION>] [--search <TEXT>] [--limit <N>] [--offset <N>]` | The records of the application log, or of the audit log, newest first. `--severity` is for the application log, `--action` for the audit log (`user.update`, or `user.` for the family). |
| `log show <ID> [--log application\|audit]` | One record whole. |
| `log follow [--log …] [--lines <N>] [--every <SECONDS>] [--json]` | The last records and then each new one as it comes, until Ctrl-C. Takes the conditions of `log list`. |

### `corlith state`

What the site keeps for itself between requests, for a repair by hand. Keys, plugins' own data and
the record that decides which files may be removed are refused, to read as to write.

| Command | Purpose |
|---|---|
| `state list <NAMESPACE>` | The keys of `language`, `link_check`, `paths`, `search` or `kernel` that hold something. |
| `state get <NAMESPACE> <KEY>` | What a key holds, as JSON. |
| `state set <NAMESPACE> <KEY> <VALUE>`, `state delete <NAMESPACE> <KEY> [--yes]` | Write a value (JSON: a text goes in its quotation marks), or remove it. Audited. |

```sh
corlith log follow --severity error
corlith state get search rebuild
```

### `corlith search`

| Command | Purpose |
|---|---|
| `design check` | Look at every designed page as it is stored: the kinds of parts in use, and the pages that show a file, an item or a plugin's part that is gone, or whose design cannot be read. Changes nothing; fails when there are any. |
| `search rebuild` | Index every searched item again, in this process (the site keeps searching meanwhile), and forget what is no longer searched. Audited (`search.rebuild`). Needed after switching the database's full-text configuration; settings changes in the admin queue a rebuild themselves. |
| `search status` | The index in use (`postgres-tsvector`, `mysql-fulltext`, `sqlite-fts5` or `terms`), how many documents it holds and the last rebuild. |

### `corlith mail`

| Command | Purpose |
|---|---|
| `mail test <ADDRESS>` | Send a test message straight through the configured transport and report whether it was accepted. The `log` transport only logs. |
| `mail suppress <ADDRESS>` | Stop all mail to the address. It is skipped, not sent, until you allow it again. |
| `mail unsuppress <ADDRESS>` | Allow mail to the address again. |
| `mail suppressions [--limit <N>]` | List suppressed addresses, newest first. `--limit` defaults to 100 and is at most 500. |

```sh
corlith mail test you@example.org
corlith mail suppress bouncing@example.org
corlith mail suppressions --limit 20
```

Changes are audited as the operator.

### `corlith personal`

| Command | Purpose |
|---|---|
| `personal export <ADDRESS>` | Print as JSON what plugins and the site assistant keep about the person with that e-mail address: records about them, queued messages and jobs, files they sent or that were made for them, links to private files, forms sent within the day, addresses that wait to be confirmed, and what plugins tell of their own values. Includes plugins that are turned off. `unreached` lists where there may be more. |
| `personal erase <ADDRESS> [--yes]` | Delete that for good, and the site's own queued mail and jobs that carry the address. Without `--yes` it only says how much there is. Fails, after saying what is left (also in the words of the plugin that had to leave it), unless everything went. |

**The export does not hold** the account itself, content the person wrote, their entries in the audit
log, their API tokens, or mail the site itself has queued to them.

Both are audited as the operator, without the address. An erasure does not touch the person's own account,
but forgets what is kept beside it, such as the language they chose for the administration. Mail that is
being sent at that moment is asked to stop and counted apart: erase again in a few minutes.

Queued mail **to other people** goes too when it mentions the address, for example a notice to an
administrator that names the person. The count says how many messages were deleted, not to whom they were
going.

One thing is kept: an address in the list of those that get no mail (`mail suppressions`) stays
there, or the site would write again to somebody who complained. The export shows it; remove it with
`mail unsuppress`. What a browser is remembered for is a cookie in that browser and nowhere on the
site. Backups are not changed.

### `corlith backup`

What a backup holds, and what a restore does: [self-hosting](self-hosting.md#backups).

| Command | Purpose |
|---|---|
| `backup create <FILE> [--key-file <FILE>]` | Write the database, uploaded files and installed plugins to one new file, while the site runs. Encrypted with `backup.key` or the key in `--key-file`; without either it is not encrypted, and says so. Applies no migrations. |
| `backup now` | Start the [scheduled backup](self-hosting.md#backups-on-a-schedule) at once (audited). A worker makes it. Refused without a schedule, while one is being written and while one that was asked for waits. |
| `backup list [--json]` | The newest 100 runs of the [scheduled backup](self-hosting.md#backups-on-a-schedule): when, what became of each, its size, whether encrypted, asked for or scheduled, where it went and why it is not kept. |
| `backup verify <FILE>` | Read a whole backup and check that nothing in it is damaged or missing. Fails otherwise. Needs no database. |
| `backup show <FILE> [--json]` | Say what a backup holds, from its manifest only. `--json` prints the whole manifest. Needs no database. |
| `backup sanitise <FILE> --out <FILE> [--out-key-file <FILE>]` | Make a copy for development, with personal data removed or replaced. The copy is encrypted only with `--out-key-file`. |

`verify`, `show`, `sanitise` and `restore` read an encrypted backup with `backup.key` or the key in
`--key-file <FILE>`. With a key set they refuse a backup that is not encrypted, unless
`--unencrypted` is given. No command replaces a file that exists.

`create` is audited as the operator, and so is `sanitise` on a machine that has the site. When
migrations are pending, or there is no site, they say that nothing was recorded.

### `corlith restore`

| Option | Meaning |
|---|---|
| `<FILE>` | The backup. |
| `--replace` | Also into a site that is not empty. Everything it has is replaced, for good. |
| `--sanitised` | With `--replace`: also a copy without personal data in place of a site in use. |
| `--any-size` | Also a backup that says it becomes more than a hundred times as large as its file. |
| `--keep-api-tokens` | Keep the API tokens. Without it all are revoked. |
| `--keep-jobs` | Let jobs that waited run, mail among them. Without it they are cancelled. |
| `--files-to <STORAGE>` | Put every file into `local` or `s3`, whichever it was in. |
| `--key-file <FILE>`, `--unencrypted` | As above. |

Stop the server first. The command says first which backup it is (day, release, whether it is a
copy without personal data). Everything is checked before anything is written, and a failure says
what state the site is in. Audited as the operator.

### `corlith @NAME`, `corlith targets`

| Command | Purpose |
|---|---|
| `corlith @<NAME> <COMMAND> …` | Run a command at the site of a target from `corlith.targets.yml`, over `ssh` or in a container. Input, output and exit status are the command's own (`ssh` exits with 255 when it cannot connect). In PowerShell: `corlith --target <NAME> <COMMAND> …`. |
| `corlith targets [NAME]… [--check]` | List the targets. `--check` connects to each, says which site answers, and fails when one does not or when it is production and the file does not say so. |

`--settings` and `--log-format` may stand before the target; the file of targets is looked for beside the
settings file. At a production target, a command that cannot be undone or changes who may do what asks
for the target's name; `--yes=<NAME>` gives it, `--yes` alone does not (exit status 7). A site that says of
itself that it is production refuses such a command also when the file does not (exit status 7). The file and the
rest: [several environments](self-hosting.md#several-environments).

### `corlith sync`

`corlith sync <FROM> <TO>` puts a copy of one target's site in place of another's. From production it
has no personal data. What it replaces is backed up first.

| Option | Meaning |
|---|---|
| `--sanitise` | Take personal data out also when `FROM` is not production. |
| `--with-personal-data` | Copy a production site as it is. Asks for its name. |
| `--into-production` | Let `TO` be a production site. Asks for its name. |
| `--while-running` | Also while the destination's server runs. Restart it afterwards. |
| `--files-to <STORAGE>` | As for `corlith restore`. |
| `--any-size` | As for `corlith restore`; also a copy of more than 64 GiB, or one that leaves less than 1 GiB of the destination's disk free. |
| `--keep-backups` | Keep every backup `sync` made of `TO`. Without it the newest three stay. |
| `--yes[=<NAME>]` | Do not ask. Alone it covers replacing a site that is not production; the other questions want the name they are about. Repeatable. |

```sh
corlith @staging status --format json
corlith sync @production @local
corlith sync @production @staging --yes --while-running
```

### `corlith preview`

A copy of this site to try changes on: what differs, and chosen changes brought over
([Previews](previews.md)).

| Command | What it does |
|---|---|
| `corlith preview create NAME` | Copy this site, without personal data unless `--whole` is given. `--port`, `--bind`, `--address`, `--database-url-env VARIABLE` (an empty database), `--web-api`, `--keep-days`. At a production target `--whole` asks for its name. |
| `corlith preview list` | The previews of this site. `--json`. |
| `corlith preview serve NAME` | Run its web server until Ctrl-C, or until the preview is over. |
| `corlith preview run NAME COMMAND…` | Run a command there, such as `corlith preview run spring status`. `--with-assistant` before the name, here and with `serve`, lends the preview your site's language model for [the site assistant](site-assistant.md), and for nothing else there. |
| `corlith preview diff NAME` | What changed there, here, or on both since it was made: names, never values. `--json`. |
| `corlith preview promote NAME` | Show what would be brought here, ask, back this site up and bring it. `--only`, `--delete`, `--dry-run`, `--expect DIGEST`, `--json`. |
| `corlith preview delete NAME` | Delete it, or with `--expired` every one that is over. `--leave-database` leaves a database you named as it is. |
| `corlith preview adopt` | Make a preview's database, which `database.url` was pointed at, this site's own: it is no longer emptied with the preview. Asks, or `--yes`. |
| `corlith preview changes` | Run at a preview (`corlith preview run NAME preview changes`): what was changed there. A tool. |

### `corlith api token`

Tokens of the [web API](web-api.md). Each acts as its account, narrowed to its scope, until it
expires or is revoked.

| Command | Purpose |
|---|---|
| `api token create --user <NAME> --name <TEXT> [--scope <PERMISSION>]… [--expires-in-days <N>]` | Make a token for the account and print it once, on its own line. Without `--scope` it may do everything the account may; `--expires-in-days` defaults to 90 and is at most 365. |
| `api token list [--user <NAME>]` | List tokens, newest first, by prefix, state, owner, expiry and scope (never their secrets). |
| `api token revoke <ID or PREFIX>` | Revoke a token at once, by its id or its `crlt_…` prefix. |

```sh
corlith api token create --user alice --name "CI deploy" --scope content.view_published
corlith api token list --user alice
corlith api token revoke crlt_3f9a1c2b0d4e
```

Changes are audited as the operator.

## Database and audit

### `corlith db`

| Command | Purpose |
|---|---|
| `db harden --role <ROLE> [--password-stdin]` | Postgres, MySQL and MariaDB only. Create the low-privilege runtime role (or set its password) and grant it what it needs. Run it as the schema owner. The role has no schema changes and cannot change or delete audit records or ledger entries. It then prints the settings that make the site run as that role. Fails on SQLite, which has no roles. `ROLE` is 1 to 32 lowercase letters, digits or underscores, starting with a letter. |
| `db check-paths` | List every path that names more than one item across the site-wide alias slot and a language's (or an alias and a manually managed redirect), stored before such writes were refused. Fails while there is one. Also lists every alias or redirect a listing's page answers instead (listings resolve first: an alias created at a listing's path, its feed or, when it takes an address parameter, one segment below it). Nothing is changed: give each item its own alias on the Paths page, delete the redirect, or move the listing's page. Run it after upgrading a site that had translations. Since listings claim their paths (an alias or redirect can no longer be created there, nor a listing saved over one), only what was stored before is listed. It also lists, and fails on, every follow-up of an address write or authority change that has waited more than ten minutes to be carried out (an eviction's audit record among them reaches the audit log only then); the log says why carrying it out fails. |
| `db check-file-uses` | Say whether unused files are collected, and if not, why: the record of which stored files are in use is not this version's, the text formats changed since the items were read or the database's clock was set back, no run got to the end of what was saved in its time, or a stored place cannot be read (the first 20 are listed). Fails when a place cannot be read, when newer code recorded the site, or when storage keeps refusing to remove copies of deleted files. |
| `db record-file-uses [--as-this-version --yes]` | Read everything stored for the files it names, from the start and without a time limit, instead of waiting for the hourly collection runs. Adds only, so it is safe at any time. Needed after a server on an older version ran beside this one. With `--as-this-version --yes`, after a rollback, the record newer code made is marked as this version's, so that it collects again; files only the newer version knew to be in use may then be deleted (this step is audited). |
| `db site-key-reset --key <two-step\|api-token\|listing-continuation\|plugin-secrets> --yes` | Replace a site key that is stored but can no longer be read (the site refuses to replace one by itself: what it protects would stop working silently). `two-step` removes every authenticator, recovery code and enrolment code; `api-token` revokes every API token; `listing-continuation` only voids links to later listing pages; `plugin-secrets` removes every secret setting of every plugin (enter them again). Without `--yes` nothing happens. Audited. |

```sh
printf '%s\n' 'the role password' | corlith db harden --role corlith_app --password-stdin
```

See [Harden the database role](self-hosting.md#harden-the-database-role).

### `corlith audit`

| Command | Purpose |
|---|---|
| `audit verify` | Recompute the audit log's hash chain. Fails if a record was changed, removed from the middle or added outside the chain, and fails at a record whose form this version does not know (changed, or written by a newer version; nothing in the database tells which, so it points you to the head you noted outside it, and still checks the records after it) and at a record in an older form than one before it. Prints the number of records and the head. Note the head outside the database. |
| `audit verify --content` | Also check every content item's chain of revisions against what the audit log records of it. Fails, listing the item and the revision, if a revision was changed, removed from the middle of an item's history, reordered or slipped in, if a revision without a hash follows one with a hash, if an item's current revision is missing, if a revision a publication or any chain-heads record names is missing or has another hash (a card's trim excuses only the revisions it lists), if an item they name is gone with no recorded deletion, if an item has more revisions without a hash than the baseline counted, if any heads record's rows no longer give its digest, or if a content record has waited more than ten minutes to reach the log. It runs even when the audit log itself is broken, and says so. It cannot see revisions saved after the last record that names their item rewritten with recomputed hashes, or removed from the end of the history, until a record names them (see the self-hosting guide). |
| `audit carry-unknown <ROW> [--cut] [--yes]` | Carry a waiting content record that names an action this version does not know (left by a rollback, or written into the database by hand), which would otherwise fail `audit verify --content` for ever: it is recorded as a `content.record_invalid` record made by you, with what it said, marked unverified, and removed. `db check-paths` lists such records with their ids. It shows what the record says first (characters that cannot be seen, or that this version does not know, as `\u` escapes; letters written from right to left are shown as they are, and can turn the order of the digits and punctuation beside them; so are letters that look like others, and any accents and strokes on a letter or digit) and, without `--yes`, changes nothing. Refused for a record this version knows (the server carries those), for one younger than ten minutes (a newer release may still carry it) and, without `--cut`, for one too long to be carried whole (the rest would be lost). |

```sh
corlith audit verify
```

## Plugins

`corlith plugin` has commands for plugin authors (sign and pack) and for site operators
(install, review, enable, upgrade, revoke). The full detail of each is in
[docs/plugins/authoring.md](../plugins/authoring.md), which is kept in step with the command
definitions. This table gives only the purpose of each command and its options.

| Command | Options | Purpose |
|---|---|---|
| `plugin keygen` | `--out <DIR>`, `--keep-existing` | Generate an ed25519 signing key pair into a directory. |
| `plugin pack <SRC>` | `--out <FILE>`, `--key <FILE>`, `--component <FILE>`, `--sbom <FILE>`, `--rotation <PREVIOUS_KEY_FILE>`, `--published-at <RFC3339>` | Pack a plugin directory into a signed `.tar.gz` package. |
| `plugin verify <FILE>` | `--trust <PUBLIC_KEY or @file>` (repeatable) | Check a package, whether it says whom its records are about, and whether this site's trust policy accepts it. |
| `plugin search [WORDS]` | `--look` | Search the plugins this site can browse. `--look` fetches the list first and is needed the first time: it says whom your server asks. |
| `plugin install <ID or FILE>` | none | Install a plugin from that list by its id (`forms`), or a package file (`forms-1.0.0.tar.gz`, `./forms`). A new plugin starts disabled. An upgrade that needs review is staged beside the running version. |
| `plugin outdated` | `--look` | List installed plugins with a newer version, and those whose version was withdrawn. |
| `plugin update <ID>` | none | Fetch the newest version of an installed plugin. Your upgrade settings decide what happens next, as for a file. |
| `plugin review <ID>` | `--candidate` | Show what a plugin (or, with `--candidate`, its staged update) asks for, and the consent digest to enable it with. |
| `plugin enable <ID>` | `--grant <CAPABILITY>` (repeatable) or `--grant-all-requested`; `--reviewed <SHA256>`; `--accept-removed <HOOK>` (repeatable) | Grant capabilities and enable an installed plugin. `--reviewed` is required. |
| `plugin approve <ID> <VERSION>` | `--grant` or `--grant-all-requested`; `--reviewed <SHA256>`; `--accept-removed <HOOK>` | Approve the update staged for review. |
| `plugin reject <ID>` | none | Discard the staged update. The running version is unchanged. |
| `plugin disable <ID>` | `--confirm-restriction <ITEM>` (repeatable), `--confirm-version <VERSION>`, `--confirm-digest <SHA256>` | Disable a plugin. A security-critical plugin needs each restriction it removes confirmed. |
| `plugin uninstall <ID>` | same as `disable` | Uninstall a plugin and delete its files. |
| `plugin recover <ID>` | `--version <VERSION>`, `--contents <SHA256>`, `--accept-removed <HOOK>`, `--reason <TEXT>` | Run an earlier installed version of a held plugin again, despite its revoked signer. Audited. |
| `plugin keys` | none | List trusted and revoked publisher keys. |
| `plugin revoke-key <KEY>` | `--reason <TEXT>` | Revoke a publisher key for good. Audited. |
| `plugin list` | none | List installed plugins with versions, trust, interface and dependencies. |
| `plugin versions <ID>` | none | List the installed versions of a plugin. |
| `plugin activate <ID> <VERSION>` | none | Make an installed version the active one. |
| `plugin rollback <ID>` | none | Return to the version that was active before. |
| `plugin catalogue build <PAGES>` | `--packages <DIR>`, `--out <DIR>`, `--key <FILE>` (repeatable), `--trust <PUBLIC_KEY>` | Make the signed list of plugins and its files, for a web server to serve. See [Running a catalogue](running-a-catalogue.md). |
| `plugin catalogue renew <DIR>` | `--key <FILE>` (repeatable), `--trust <PUBLIC_KEY>` | Sign the same list again with today's date. |
| `plugin catalogue check <DIR>` | `--trust <PUBLIC_KEY>` (repeatable), `--reserve <PUBLIC_KEY>` | Read a catalogue as a site would, and say how many days are left before sites call it old. |
| `plugin catalogue appoint <DIR>` | `--reserve <FILE>`, `--key <FILE>` (repeatable), `--also <PUBLIC_KEY>` (repeatable), `--trust <PUBLIC_KEY>` | With the reserve: say which keys sign the list from now on, and sign it with them. Every other key ends. For a change of keys and after a theft. |
| `plugin ledger-key generate` | `--file` | Print a new ledger key (64 hex digits) for `plugins.ledger_key`. Shown once and stored nowhere. With `--file` it is written to `.ledger-key` in the plugin directory, in place of a lost one. |
| `plugin ledger-adopt` | `--accept <ENTRY_HASH>` (repeatable), `--reject <ENTRY_HASH>` (repeatable) | List the ledger entries beyond the exported head, or decide on each of them so the ledger key can be adopted. |

For `plugin enable` and `plugin approve`, one of `--grant` or `--grant-all-requested` is
required, and they cannot be used together.

Examples:

```sh
corlith plugin search forms --look
corlith plugin install forms
corlith plugin list
corlith plugin review reading_list
corlith plugin enable reading_list --grant-all-requested --reviewed <SHA256 from review>
corlith plugin ledger-key generate
```

## Themes

A theme is a package of kind `theme`: `corlith plugin pack|verify|install|review|enable|approve|
reject|versions|activate|rollback|disable|uninstall` manage it like a plugin. `corlith theme` adds:

| Command | What it does |
|---|---|
| `corlith theme check <dir or .tar.gz>` | Every check an install makes (manifest, files, stylesheets), without a site; prints each problem with its file and line. |
| `corlith theme list` | Installed themes, whether each can be used (and why not), and which one the site uses. |
| `corlith theme use <id>` / `corlith theme use --built-in` | The site's theme: an installed, enabled theme that compiles, or the built-in look. Audited as the operator. |
| `corlith theme settings <id> [--file settings.json]` | Show a theme's settings, or replace them with the file's (`{ "tokens": {…}, "options": {…}, "logo": "<file id>" }`, checked like the admin's form, contrast included). Audited. |

## The AI assistant

`corlith ai` drafts plugin source with a language model. Drafts are never installed or enabled
by these commands. See [agents.md](agents.md) for how the model is configured and how drafts
are checked.

| Command | Options | Purpose |
|---|---|---|
| `ai draft` | `--instructions <TEXT or @file>`, `--out <DIR>`, `--plugin-id <ID>` | Draft a plugin from instructions and write its source files. `--out` must not exist or must be empty. A leading `@` in `--instructions` reads the instructions from a file. |
| `ai qualify` | `--sdk <DIR>`, `--image <IMAGE>`, `--image-digest <SHA256>`, `--no-compile`, `--provider <NAME>` | Run the qualification suite against the model the plugin assistant asks, or with `--provider` against that provider of `[ai.providers]`. Exits non-zero unless the model qualifies. `--sdk` defaults to `sdk/corlith-plugin-sdk` (or `CORLITH_PLUGIN_SDK`). `--no-compile` skips the sandboxed compile check. |
| `ai build <DIR>` | `--out <FILE>`, `--image <IMAGE>`, `--image-digest <SHA256>` | Build a draft directory inside the locked-down build container and write the validated component. Nothing is compiled on this machine. `--out` defaults to `<DIR>.wasm` and must not exist. |

`--image-digest` takes `sha256:` and 64 hex digits, as
`docker image inspect --format '{{.Id}}'` prints it. A tag that moved to another image is then
refused.

```sh
corlith ai draft --instructions "Log every saved article" --out drafts/save_logger
corlith ai qualify --no-compile
corlith ai build drafts/save_logger --out save_logger.wasm
```

## The site assistant

| Command | Options | Purpose |
|---|---|---|
| `assist [WISH]` | `--new`, `--remove <STEP>` | Say in plain language what the site should have. A language model draws up a plan, the command prints it as the site describes it, and carries it out only when you type `yes`. Without a wish it shows the plan there is. `--new` begins again, `--remove` takes one step out. Needs `ai.site_assistant`. |

See [the site assistant](site-assistant.md).

```sh
corlith assist "Add a listing of coming events at /events"
```

## The interface's wording

| Command | Purpose |
|---|---|
| `translations status [--language <CODE>]` | How much of the interface each language of the site has wording for, and how much the site words itself. |
| `translations export <LANGUAGE> <FILE> [--which all\|missing\|overrides]` | Write one language's wording to a file, each message under its English text (`-`: to standard output). |
| `translations import <LANGUAGE> <FILE> [--replace] [--dry-run]` | Read such a file back: what it words otherwise than the installed catalogues becomes the site's own wording. `--replace` also drops the site's wording of messages the file does not have. |

See the [translators guide](translators.md#changing-the-wording-on-one-site).

## Start something new

| Command | Purpose |
|---|---|
| `scaffold theme <NAME> [--out <DIR>] [--label <TEXT>]` | A theme in a new directory, a copy of the default one under your name. It passes `corlith theme check`. |
| `scaffold content-type <NAME> [--out <DIR>] [--label <TEXT>]` | A content type with a summary and a text, as `subtype.content.<NAME>.yml` in a directory of configuration files (`config` unless given). |
| `scaffold plugin <NAME> [--out <DIR>] [--label <TEXT>]` | A plugin with a page, a form and a hook, in the form `corlith ai build` builds. |

`NAME` has lower case letters, digits and `_`. No site, network or language model is needed. What exists is
never written over. Each command says what to do next.

```sh
corlith scaffold content-type event
corlith config import config --only subtype.content.event
corlith scaffold theme quiet && corlith theme check quiet
```

## Sample content

`content describe [--type <TYPE>]` prints the content types and term sets with their fields, the
JSON schema of each value and an example. `content sample <TYPE> [--count <N>] [--published]` creates made-up
items to try a site out with. On a site whose `app.environment` is `production` it is refused
unless you add `--allow-production`.

## Shell completion

`corlith completion bash|zsh|fish|powershell|elvish` prints a script that completes commands and
options, and in bash, zsh, fish and PowerShell the names of your targets (in PowerShell without
`@`, after `--target` and `sync`). It needs no site.

```sh
corlith completion bash > ~/.local/share/bash-completion/completions/corlith
```

## Exit status

Every command exits with 0 on success and a non-zero status on failure, so you can use them in
scripts. Tool commands exit with stable statuses that say why (see
[tool-commands.md](tool-commands.md#exit-statuses)); the others exit with 1. `corlith healthcheck` is built for container health checks, and `corlith doctor` for a check before and after a change. `corlith ai qualify` exits
non-zero when the model does not qualify.
