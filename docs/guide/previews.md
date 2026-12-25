# Previews: try changes on a copy of your site

A preview is a copy of your site on the same machine. You, or an agent that works for you, change
things there. Then you compare it with the live site and bring over what you want to keep. The live
site is not touched until you say so.

You work with previews on the command line of the server your site runs on. The administration shows
them ([below](#in-the-administration)), and changes nothing of them.

> Written, awaiting independent verification.

## A whole round

```sh
corlith preview create spring                      # copy the site
corlith preview run spring user create ada ada@example.org   # an account to sign in there with
corlith preview serve spring                       # http://spring.localhost:8100, until Ctrl-C
corlith preview diff spring                        # what differs
corlith preview promote spring --dry-run           # what would be brought over
corlith preview promote spring                     # shows the same, asks, and does it
corlith preview delete spring                      # when you are done
```

## What a preview is

| | |
|---|---|
| Content, settings, files, themes, plugins | Copied from the live site. Plugins are held until you look at them, as after a restore: `corlith preview run spring plugin ledger-adopt`. |
| Personal data | Taken out: accounts have no names, addresses or passwords, and what people sent is not there. `--whole` leaves it in; accounts then have their passwords, and no two-step sign-in. |
| Where it is | In `previews/`, beside the directory of your site's files, with a SQLite database of its own. The files are copied too, so a large site needs that much room again. It is no place for a site to live: [it is deleted when its time is over](#if-you-want-to-keep-one). |
| Its secrets | Its own. API tokens, sessions and secret settings of plugins are not in it. |
| What it does not do | It sends no mail, asks no other server for anything, publishes and takes down nothing by schedule, and tells search engines to stay away. Its web API is off unless you turn it on (`--web-api`). Your site's render service (`[ssr]`) is not used: the browser draws the pages, and everything else about them is the same. |
| How you recognise it | Every page of its administration says that it is a preview. |
| How long it lives | 14 days, or `--keep-days`. After that it cannot be used, its server stops, and the next `preview create` deletes it. |

### Options of `preview create`

| Option | Meaning |
|---|---|
| `--whole` | Leave personal data in. Think of who can reach the machine. |
| `--port` | The port it is served on. Without it, the first free one from 8100. |
| `--bind` | The address of the machine it listens on. Without it, only this machine reaches it (`127.0.0.1`). |
| `--address` | The address people reach it at, if a proxy passes requests on to it, such as `https://try.example.org`. It must have a host name of its own, not that of your site, and best not one under the same registered domain ([why](#a-host-name-for-a-preview)). A preview answers at its own address only, so the proxy has to pass the `Host` header on. |
| `--database-url-env` | The name of an environment variable that holds the URL of an empty database for it, on any server Corlith supports. A database with anything in it is refused. |
| `--web-api` | Turn its [web API](web-api.md) on, for an agent or a program that works in it. With the limits your site has on requests; pages of other origins may never call it. |
| `--keep-days` | After how many days it is over, up to 365. |

### A host name for a preview

A script that runs in a page of `try.example.org` may set cookies for all of `example.org`, your site
at `www.example.org` included. Whoever may write raw markup in the preview could so give a visitor of
your site a session of their choosing. Signing in always starts a new session, so nobody gets into a
visitor's account that way, but the visitor could work in somebody else's without noticing. If others
than you write in the preview, give it a name under another registered domain, such as
`example-try.net`.

### On a machine for development

A preview shows the frontend that was built (`assets.build_dir`), not the one of a development server
(`assets.dev_server_url`). Build the frontend before you serve a preview.

## Working in it

In the browser: serve it and sign in with an account you made there. `http://spring.localhost:8100`
works in current browsers without any set-up. In one that does not know such names, add
`127.0.0.1 spring.localhost` to the machine's list of hosts.

On the command line: put `corlith preview run spring` before a command, such as
`corlith preview run spring content list article`.

An agent: make the preview with `--web-api`, and in it an agent with a token of its own, as you would
at the live site ([Agents of your site](agent-identities.md)):

```sh
corlith preview create spring --web-api
corlith preview run spring user create ada ada@example.org
corlith preview run spring agent create helper --owner ada
corlith preview run spring agent create-token helper --name work --scopes content.view_published --expires-in-days 7
```

Give it the token and the preview's address; it works at `/api/v1/agent` there while the preview is
served. The token is worth nothing at the live site. The tool `preview.changes` tells it what was
changed since the preview was made, as far as it may see it. Without `--web-api` nothing answers
there, and an agent that runs on the server works through `corlith preview run`.

## Comparing

`corlith preview diff spring` lists changes in four groups:

- changed in the preview,
- changed on the live site since the preview was made,
- changed on both, and not alike: a conflict,
- changed on both alike.

It names content by type and key (or id), configuration by document, and which fields or settings
changed. It shows no text and no values; look at the two sites for those. `--json` prints it for a
program.

Accounts, roles, API tokens, agents, plugins and their settings, what people put on their public cards
and secrets are not compared. The setting that decides what of a card is public (`card.settings`) is
configuration, and is.

## In the administration

**Previews** in the administration of your site lists the previews with their age, when each is over and
whether personal data is in it. Below each it shows what the last `corlith preview diff` found, with the
time of that: it does not compare by itself. After changes were brought over nothing is shown there until
somebody compares again.

The page needs the permission **See the previews of the site**. It is restricted, since the names in a
comparison may be those of drafts and settings that an account cannot see otherwise.

You cannot bring changes over there. That needs both databases open and the reach of whoever runs the
server; the page gives you the commands.

## Bringing changes over

`corlith preview promote spring` shows what it would do and asks. It backs your site up first and
prints the command that puts the backup back.

| | |
|---|---|
| `--only WHICH` | Only these: `config`, `content`, `term`, a type such as `content/article`, or a name from the diff such as `config:menu.main`. Repeat it for more. |
| `--delete NAME` | Also delete here what you deleted in the preview. Give the whole name from the diff, once for each. |
| `--dry-run` | Show what it would do and a digest, and change nothing. |
| `--expect DIGEST` | Do exactly what the dry run with this digest showed, without asking. If anything changed since, nothing is done and the command fails, also when nothing is left to bring. |
| `--json` | Print JSON. |

A configuration document is brought whole. The plan names the values in it that differ, and says of
one that governs access what it decides: a text format, review stages, a listing, the settings of
account cards, a type, a presentation, what search covers. Look at those on both sites before you
agree.

What is brought is saved as if you had made the change yourself: with a new revision that names the
preview, so you can go back to the one before, and with a record in the audit log.

Not brought, but told:

- **Conflicts.** Decide for one side by hand, then compare again.
- **Deletions** you did not name.
- **What stands in for personal data.** If a text had a mail address in it, the copy has another one
  in its place. A change of that text would bring the wrong address, so make it on the live site.
- **Addresses, files, translations, page metadata** and the **stage** of an item in review. Upload a
  new image on the live site first, then choose it there.
- **A version that waits in review**, if its type has review stages in the preview and none on your
  site, and the item is published here: it would be public at once. Bring the stages first, or publish
  it in the preview. If the type has stages on your site, what is brought waits in review here, and the
  plan says so.
- **Accounts, roles and plugins.** Make those changes on the live site yourself.

If a promotion stops half way, what was brought is there and complete. Run `preview diff` again: it
shows what is left.

## Removing one

`corlith preview delete spring` deletes its files and its database, and `--expired` every preview
that is over. A database you named is emptied, not dropped. Stop the preview's server first. Of your
site's data nothing is ever deleted, only what `preview create` made. (`preview promote` keeps its
newest backups and removes older ones that it made itself; it says which.)

If `preview create` was stopped half way, the database you named may hold a whole copy of your site
that nothing marks as a preview's. It is not emptied for you then, and the preview stays in `preview
list` as not finished. Empty the database and delete the preview, or delete the preview alone with
`--leave-database`.

## If you want to keep one

Do not point your site's `database.url` at a preview's database and leave it at that: the database
would be emptied when the preview's time is over. Corlith does not start on it, and tells you so.
If it is to be your site's own from now on:

```sh
corlith preview adopt
```

It asks, takes the mark of the preview off and forgets the preview. Nothing in the database is
changed. Keep in mind what the copy left out: without `--whole` its accounts have no names, addresses
or passwords, its API tokens are gone, and its plugins are held. Files that were uploaded in the
preview are in its directory, whose place the command prints; copy them to your site's. The same is
needed after you restored a backup that was made in a preview.

`corlith backup create` works on such a database before you adopt it, and `corlith doctor` says what
is the matter.
