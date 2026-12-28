# Self-hosting guide

This guide is for the person who runs a Corlith site: it covers installing, configuring,
starting, protecting and upgrading it.

> **Status: pre-release.** Corlith is under construction and the README says not to deploy it.
> This guide describes what the code does today. Prebuilt binaries and
> upgrade tooling do not exist yet; see [docs/ROADMAP.md](../ROADMAP.md) for what
> is planned.

Other guides: [site builders](site-builders.md), [command line](command-line.md),
[agents](agents.md). The index is [README.md](README.md).

## What you need

- A way to build the image. Today you build it yourself from the repository:
  `docker build -t corlith .` (the `Dockerfile` builds the frontend and the `corlith` binary).
- Docker, if you use the image or the Compose file. Without Docker you need Rust (stable) with
  the `wasm32-wasip2` target and Node.js 24 or later, as the README describes.
- A database. SQLite needs nothing extra. Postgres 15 or later, MySQL 8.4 or later, or MariaDB
  10.11 or later need a server you run. Older releases are refused at start-up.
- A public `https://` URL for the site and, usually, a reverse proxy that ends TLS.
- For sign-up and password reset: an SMTP server that accepts your mail.

The container runs as a non-root user (uid 10001), listens on port 8080 and keeps its data
in `/app/storage`.

## Set up a new site

`corlith setup` makes a site in the browser: language, database, name and address, mail, a starting
point and the first administrator. When it is done you are signed in, and the same command goes on as
the site's server. It works once: a site that has an account is never set up again, whatever happens to
its settings file or its database. `corlith serve` never shows a setup page.

1. Build Corlith (see [What you need](#what-you-need)), go to the folder the site is to live in, and run

   ```sh
   corlith setup
   ```

   It listens on `http.bind`, `127.0.0.1:8080` unless you say otherwise (`CORLITH_HTTP__BIND`).
2. Open the address it prints and give the **setup code**. The code is in the command's output and in
   the file `.setup-code` in the plugin directory (`storage/plugins`). It proves that you run the
   server, works once, and is replaced after twenty wrong attempts; an address that sends five wrong
   ones waits 15 minutes. Until somebody gives it, every other address answers "This site is not set up
   yet." **Whoever can read the output or that file can use the code**, so give it soon.
3. Answer the steps. The database is tried at once. SQLite needs nothing prepared; for the other
   databases create an empty database and a user first. Nothing is final before the last step.
4. The settings are written to `corlith.toml`, readable by the server's account only. Next time start
   the site with `corlith serve`. The site is one for production, also at an address of your own
   computer; set `CORLITH_APP__ENVIRONMENT=development` before setup if you want to develop on it.

To go on in another browser, choose "Go on in another browser" on any step: a new code is written, for
15 minutes. If the first browser is gone, open the page in the other one 15 minutes after the first
was last used, or start the command again. A setup that nobody uses ends by itself after four hours;
`--end-after <HOURS>` changes that. If something starts the command again by itself, as a container's
restart policy does, it is open again, with a new code.

What is left to do is on the first page of the administration: two-step sign-in, mail, a first item.
Back up the plugin ledger's key, which is in the settings file, and set a key for backups
([Backups](#backups)): setup makes none, because it must be kept away from the server.

**On a server far away** use an SSH tunnel, so that nobody else can reach the setup or read what you
type: `ssh -L 8080:127.0.0.1:8080 server`, then open <http://127.0.0.1:8080/setup>. Give the site's real
address in the step "Site"; you are sent to its login page at the end. Through the tunnel the right
code is accepted even while strangers use up the attempts of everybody else. (Not in a container, which
does not see that you come from its own machine: publish the port on `127.0.0.1` only, as
[below](#in-a-container), and no stranger reaches it.)

**Under a name.** Setup answers to addresses in numbers, `localhost` and the address in
`app.base_url`. If you reach it under another name, start it with `corlith setup --host
cms.example.com`; that means `https://`, or the port the setup listens on. For anything else give all
of it: `--host http://cms.example.com:8000`. This holds for every proxy, whether it passes the name on
or puts another one in its place. When setup refuses a name or a page, its output says which option
allows it.

**Behind a proxy** also set `CORLITH_HTTP__TRUSTED_PROXIES`: otherwise all visitors look like one, and a
stranger who keeps sending wrong codes keeps you out as long as they like (a tunnel still works).

**If it stops half way**, start `corlith setup` again: it goes on in the database it began. It never
writes over a settings file it did not write, and it refuses a database that is in use.

**Settings you give as environment variables** are not asked for and not written to the file.

### Without a browser

```sh
corlith setup --non-interactive --answers answers.toml
```

```toml
language = "en"                        # or "fr"
start = "empty"                        # or "example"

[database]
kind = "postgres"                      # "sqlite" (the default, with `path`), "mysql", "mariadb"
host = "db.internal"
name = "corlith"
user = "corlith"

[site]
name = "Harbour"
address = "https://cms.example.com"
time_zone = "Europe/Berlin"
reached = "proxy"                      # or "direct" (the default)
proxy = "10.0.0.5"

[mail]
transport = "later"                    # or "smtp", with host, port, tls ("start_tls" or
                                       # "implicit"), username, password and from
[administrator]
username = "admin"
email = "admin@example.com"
```

Every answer can also be an environment variable, `CORLITH_SETUP__SITE__NAME` for `site.name`; it wins
over the file and is taken as it stands, without quotes. Give passwords that way:
`CORLITH_SETUP__DATABASE__PASSWORD` and `CORLITH_SETUP__ADMINISTRATOR__PASSWORD` (or
`CORLITH_PASSWORD`). The command sets the site up and ends; then run `corlith serve`. When the database
has an account already it changes nothing and succeeds, so a container can run it at every start. A
database in use without an account is an error: make one with `corlith user create`.

**Afterwards take the passwords away.** The variables of a container stay readable for as long as it
exists, and nobody deletes an answers file but you. Remove `CORLITH_SETUP__ADMINISTRATOR__PASSWORD` (or
`CORLITH_PASSWORD`) and the file, sign in, and change the password.

### In a container

```sh
docker run --rm -it -p 127.0.0.1:8080:8080 -v corlith-data:/app/storage corlith setup
docker run -d --name corlith -p 8080:8080 -v corlith-data:/app/storage corlith
```

The first command sets the site up and serves it until you press Ctrl-C; the second runs it from then
on. The settings are in the volume, in `/app/storage/corlith.toml`: the image names that file
(`CORLITH_SETTINGS_FILE`). It holds secrets, so whoever copies the volume has them.

- The image is one for production. Plain `http://` needs the tick in the step "Site", except for an
  address of your own computer.
- A container you run by environment variables alone needs no such file and starts as before. One with
  its own `/app/corlith.toml` goes on reading that as long as there is none in the volume.
- The image's health check fails while the setup is open: there is no site yet.

## Start with Docker Compose

`compose.yaml` is a **development** file. It exists so the test suites have databases, and it
also has an optional profile that runs the application. Do not use it as a production
deployment. It is a quick way to see the site run.

### The services

Every published port is bound to `127.0.0.1` and is deliberately not the default for its
program, so it does not collide with a database or mail server you already run.

| Service | Profile | Image | Host address | Purpose |
|---|---|---|---|---|
| `db` | none (always) | `postgres:17-alpine` | `127.0.0.1:54329` | Postgres. Login `corlith` / `corlith`, database `corlith`. Allows 400 connections for the parallel tests. |
| `mysql` | none | `mysql:8.4` | `127.0.0.1:33069` | Throwaway MySQL test server. Root password `corlith`. Data is in memory. |
| `mariadb` | none | `mariadb:11.4` | `127.0.0.1:33079` | Throwaway MariaDB test server. Root password `corlith`. Data is in memory. |
| `mail` | none | `axllent/mailpit:v1.35.1` | SMTP `127.0.0.1:10259`, web API `127.0.0.1:18259` | Mail catcher for the mail crate's tests. It refuses recipients outside `example.com` and `example.test`, so the application cannot use it. |
| `objectstore` | none | `versity/versitygw:v1.12.0` | `127.0.0.1:39009` | S3-compatible storage for the media crate's tests. |
| `devmail` | `app` | `axllent/mailpit:v1.35.1` | web inbox `127.0.0.1:18260` | Mail catcher for the running application. Shows sign-up and reset links. |
| `app` | `app` | built from `Dockerfile` | `127.0.0.1:8000` | The application, on `db` and `devmail`. |
| `workspace` | `tools` | built from `docker/dev.Dockerfile` | none | Rust, `wasm32-wasip2` and Node, for building plugins without installing them. |

Services without a profile start with a plain `docker compose up -d <service>`. Services with
a profile start only when you name the profile.

### Run the application from Compose

```sh
docker compose --profile app up -d --build
printf '%s\n' 'a long admin password' | \
  docker compose --profile app exec -T app corlith user create admin admin@example.com \
    --role administrator --password-stdin --time-zone Europe/Berlin
```

Then open <http://localhost:8000>. The `app` service sets `CORLITH_APP__ENVIRONMENT` to
`development`, so the production checks below do not apply to it. It also opens sign-up
(`CORLITH_ACCOUNTS__REGISTRATION=open`) and sends mail to `devmail`, whose inbox is at
<http://127.0.0.1:18260>.

Stop everything with `docker compose down` (add `-v` to delete the volumes `db-data` and
`app-storage`).

### Run one container with SQLite

This is an install by settings alone, for those who keep all settings in the environment. The usual
first start is [setup](#set-up-a-new-site). The database is a file in the
data volume.

```sh
docker build -t corlith .
docker run -d --name corlith -p 8080:8080 -v corlith-data:/app/storage \
  -e CORLITH_APP__BASE_URL=https://cms.example.com \
  -e CORLITH_HTTP__BEHIND_PROXY=false \
  corlith
printf '%s\n' 'a long admin password' | \
  docker exec -i corlith corlith user create admin admin@example.com \
    --role administrator --password-stdin --time-zone Europe/Berlin
```

The image runs in production mode, so the start-up checks below apply. The two settings in the
example are the ones production insists on: the public URL and the proxy decision.

Passwords must be at least 12 characters long. `--time-zone` is the clock your site shows times on:
name your own.

## Choose a database

`database.url` selects the database by its scheme. One binary serves all four.

| Database | `database.url` | Notes |
|---|---|---|
| SQLite | `sqlite://storage/corlith.db` (the default) | No server. The file is created if missing; its folder only by `corlith setup`, and the other commands say which one is missing. Uses a write-ahead log, and writers take turns. Good for one container and small sites. It has no database roles, so `corlith db harden` does not apply. |
| Postgres | `postgres://user:password@host:5432/dbname` (`postgresql://` also works) | Version 15 or later. The recommendation for larger sites. |
| MySQL | `mysql://user:password@host:3306/dbname` | Version 8.4 or later. |
| MariaDB | `mariadb://user:password@host:3306/dbname` | Version 10.11 or later. `mysql://` also reaches MariaDB; the server's version string tells the two apart. |

Create the empty database and a user for it first. Corlith creates the tables itself when it
starts or when you run `corlith migrate`.

Notes:

- Production refuses an in-memory SQLite database, because its data would vanish when the
  server stops. That includes `sqlite::memory:`, an empty path, `mode=memory` and `vfs=memdb`.
- `database.max_connections` (default 10) sets the size of the connection pool. Multiplied by the
  number of Corlith processes you run, it must stay below your server's own connection limit
  (151 by default on MySQL and MariaDB, shared with everything else that uses the server). Leave
  room for a few more: with `database.owner_url` set, up to two for each process,
  and those of the command line.
- On MySQL and MariaDB a statement goes on when the visitor who caused it leaves, and keeps its
  connection until it has ended. So people who leave do not add connections beyond the pool, but
  many who leave while their statements wait for a lock can fill it, as they would by staying.
  - A statement that nobody waits for any more is given ten seconds more than the server's
    `innodb_lock_wait_timeout` as it was when Corlith started, and never less than one minute or
    more than ten. With the server's default of 50 seconds that is one minute.
  - After that its connection is closed, although the server may still be busy with the statement.
    Only then can the server hold more connections than the pool: one more for each place and each
    further minute (or whatever the limit is) that such a statement runs.
  - Each such closure is a warning in the log, `closing a database connection instead of giving it
    back`, and `/healthz` counts them. A few come from a server that was restarted. If the number
    grows, look for statements that run for minutes, and restart Corlith after you raise
    `innodb_lock_wait_timeout`.
- On Postgres, MySQL and MariaDB you can run the site as a low-privilege role. See
  [Harden the database role](#harden-the-database-role).
- Several Corlith servers can share one Postgres, MySQL or MariaDB database. They share the job
  queue and the caches. They do not share plugin files; see [Backups](#backups).

## Settings

Settings come from three places, later ones winning:

1. The built-in defaults.
2. A TOML file named `corlith.toml` in the working directory. Use `--settings <FILE>` or
   `CORLITH_SETTINGS_FILE` to name another file (the image names `/app/storage/corlith.toml`). When
   the one the variable names is not there, `corlith.toml` in the working directory is read.
3. Environment variables named `CORLITH_<SECTION>__<KEY>`, with two underscores between the
   section and the key. For example, `database.url` is `CORLITH_DATABASE__URL`, and
   `plugins.release_age.minimum_hours` is `CORLITH_PLUGINS__RELEASE_AGE__MINIMUM_HOURS`.

Lists are written as JSON in an environment variable:
`CORLITH_HTTP__TRUSTED_PROXIES='["10.0.0.5"]'`. In the file they are TOML arrays. Booleans
are `true` and `false`.

An invalid value stops the start with a message that names the setting. Settings that are
secret (`plugins.ledger_key`, `mail.password`) are never printed.

The tables below list every setting. "Required in production" is explained in
[Start-up checks in production](#start-up-checks-in-production).

### `[app]`

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `name` | `CORLITH_APP__NAME` | `Corlith` | The site name shown in the interface and in the mail templates. |
| `base_url` | `CORLITH_APP__BASE_URL` | `http://localhost:8080` | The public URL of the site, with no trailing slash. Links in account mail are built from it. Required in production, and it must be `https://`. |
| `environment` | `CORLITH_APP__ENVIRONMENT` | `development` | `development`, `test` or `production`. Production turns warnings into refusals. The container image sets `production`. |
| `allow_insecure_base_url` | `CORLITH_APP__ALLOW_INSECURE_BASE_URL` | `false` | Unsafe. Lets production use an `http://` base URL. Use only for a local trial. |
| `secret_key` | `CORLITH_APP__SECRET_KEY` | empty | Has no effect. Nothing in Corlith is signed with a site-wide key. A value is accepted so old files keep loading, and start-up reports it as ignored. |

### `[http]`

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `bind` | `CORLITH_HTTP__BIND` | `127.0.0.1:8080` | Address and port to listen on. The image sets `0.0.0.0:8080`. |
| `behind_proxy` | `CORLITH_HTTP__BEHIND_PROXY` | unset | Production needs a decision. `false` says clients connect to the server directly. `true` says a proxy is in front, but it does not replace naming the proxy in `trusted_proxies`. |
| `trusted_proxies` | `CORLITH_HTTP__TRUSTED_PROXIES` | empty list | Addresses or networks of the reverse proxies whose `X-Forwarded-For` header is believed. See [Run behind a reverse proxy](#run-behind-a-reverse-proxy). |
| `trust_public_proxy_ranges` | `CORLITH_HTTP__TRUST_PUBLIC_PROXY_RANGES` | `false` | Allows public ranges wider than a /24 (IPv4) or /48 (IPv6) in `trusted_proxies`, up to a /8 or /16. For a provider's published ranges. |
| `trust_wide_internal_proxy_ranges` | `CORLITH_HTTP__TRUST_WIDE_INTERNAL_PROXY_RANGES` | `false` | Allows internal ranges wider than a /16 (IPv4) or /56 (IPv6) in `trusted_proxies`, such as `10.0.0.0/8` or `fc00::/7`. Every host in a trusted range can choose the client address the site sees, so set this only if every host in the range is yours. |

### `[database]`

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `url` | `CORLITH_DATABASE__URL` | `sqlite://storage/corlith.db` | The database. The scheme selects the backend. |
| `max_connections` | `CORLITH_DATABASE__MAX_CONNECTIONS` | `10` | Size of the connection pool of one process. Must be above zero; a site with plugins needs at least 3 (see "Few connections" in the plugin authoring guide). See the notes under [Choose a database](#choose-a-database) before you raise it. |
| `connect_timeout_secs` | `CORLITH_DATABASE__CONNECT_TIMEOUT_SECS` | `10` | How long opening a connection may take, in seconds. Must be above zero. |
| `owner_url` | `CORLITH_DATABASE__OWNER_URL` | unset | Postgres, MySQL and MariaDB only. The schema owner's connection. When set, migrations run on it and `url` is the low-privilege runtime role. Must be the same kind of server as `url`. Refused on SQLite. |
| `runtime_role` | `CORLITH_DATABASE__RUNTIME_ROLE` | unset | The runtime role that `url` signs in as. After every migration run its privileges are granted again. One to 32 lowercase letters, digits or underscores, starting with a letter. |

### `[plugins]`

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `dir` | `CORLITH_PLUGINS__DIR` | `storage/plugins` | Where installed plugin packages live. The image sets `/app/storage/plugins`. |
| `trusted_keys` | `CORLITH_PLUGINS__TRUSTED_KEYS` | empty list | Hex ed25519 public keys of publishers you trust. `<hex>@<prefix>` trusts a key only for plugin ids that start with `<prefix>`. A malformed entry stops the plugin manager from opening. |
| `revoked_keys` | `CORLITH_PLUGINS__REVOKED_KEYS` | empty list | Publisher keys (64 hex digits) that are revoked whatever the database says. A key you revoke while the site runs is also recorded in the plugin directory; add it here too. |
| `trust_official_publisher` | `CORLITH_PLUGINS__TRUST_OFFICIAL_PUBLISHER` | `true` | Trust the publisher key that comes with Corlith, for every plugin id, as if it stood in `trusted_keys`. `false` leaves only your own keys. A plugin pinned to another publisher stays with it either way. |
| `allow_unsigned` | `CORLITH_PLUGINS__ALLOW_UNSIGNED` | `false` | Accept packages without a valid signature. Refused in production. |
| `install_gate` | `CORLITH_PLUGINS__INSTALL_GATE` | `stage_security_critical` | How an upgrade that needs no review is activated. `stage_security_critical` stages upgrades of plugins that restrict access, queries, validation or deletions, and activates the rest. `auto` activates every upgrade. `stage_all` stages every upgrade for approval. |
| `ledger_key` | `CORLITH_PLUGINS__LEDGER_KEY` | made by a new site in `.ledger-key` | Secret of at least 64 hex digits that authenticates the publisher ledger. Make one with `corlith plugin ledger-key generate`. Production refuses plugins without it. |
| `allow_unauthenticated_ledger` | `CORLITH_PLUGINS__ALLOW_UNAUTHENTICATED_LEDGER` | `false` | Unsafe. Lets production run plugins with no `ledger_key`. Every start warns and writes an audit record. |
| `fuel_per_call` | `CORLITH_PLUGINS__FUEL_PER_CALL` | `500000000` | Computation budget for one call into a plugin. Must be above zero. |
| `max_memory_bytes` | `CORLITH_PLUGINS__MAX_MEMORY_BYTES` | `67108864` (64 MiB) | Memory ceiling for one plugin instance. Must be above zero. |
| `call_timeout_ms` | `CORLITH_PLUGINS__CALL_TIMEOUT_MS` | `2000` | Wall-clock limit for one call into a plugin. Must be above zero. Until then a plugin that computes without end takes turns of 5 ms with whatever else its processor serves: on a server with one processor each such call adds about that much to every wait for the database or a socket. |

**Slow plugins.** One plugin with slow database queries does not stop another. Two of them at once can: while
both are at work, some calls of other plugins get no answer in time. Then a piece of a page is missing or a
form asks to try again, and a plugin that decides who may see something says no. The site's own pages and the
administration go on. If you see `busy` in the log often, turn off the plugins it names as slow, or give the
site more connections (`database.max_connections`, where the database allows it).

`[plugins.release_age]` sets the soak period for automatic upgrades:

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `minimum_hours` | `CORLITH_PLUGINS__RELEASE_AGE__MINIMUM_HOURS` | `24` | How old a release must be before it replaces the running version on its own. `0` turns the wait off. At most 8760 (one year). |
| `undated` | `CORLITH_PLUGINS__RELEASE_AGE__UNDATED` | `soak_from_arrival` | What a package with no signed publication time gets. `soak_from_arrival` starts the wait when this site first saw it. `review` waits for an administrator. `allow` does not wait. |
| `overrides` | file only | empty | A table of plugin id to hours, replacing `minimum_hours` for that plugin. `0` means no wait. |
| `registry_keys` | `CORLITH_PLUGINS__RELEASE_AGE__REGISTRY_KEYS` | empty list | Hex keys (64 digits) of registries whose signed `urgent` attestation skips the wait. |

Example `overrides` in the file:

```toml
[plugins.release_age.overrides]
my_trusted_plugin = 0
```

`[plugins.catalogue]` says where **Plugins > Browse** finds its plugins:

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `enabled` | `CORLITH_PLUGINS__CATALOGUE__ENABLED` | `true` | `false`: nothing to browse, and no request for it. |
| `address` | `CORLITH_PLUGINS__CATALOGUE__ADDRESS` | `https://corlith.org/downloads/plugins/index.json` | The list's address, or the absolute path of a folder of this server that holds `index.json`. |
| `keys` | `CORLITH_PLUGINS__CATALOGUE__KEYS` | empty list | Hex keys that sign the list. Empty: the keys that come with Corlith, for its own list only. Another address needs keys here. |
| `reserve` | `CORLITH_PLUGINS__CATALOGUE__RESERVE` | empty list | Hex key of that list's reserve, which says which keys sign it when they change. Without it only you can change them, in `keys`. |
| `daily_look` | `CORLITH_PLUGINS__CATALOGUE__DAILY_LOOK` | `true` | `false`: the site never looks for updates on its own, and does not ask whether it should. |

**What leaves your server.** Nothing, until an administrator opens Browse and presses **Show the
plugins**. From then on your server fetches the whole list when somebody presses **Look again**, and once
a day if an administrator said yes to that. The request carries no address, version or list of your
plugins. Like every request it comes from your server's address, and fetching a plugin or its pictures
shows which plugin that address wanted. To run a list of your own, see
[Running a catalogue](running-a-catalogue.md).

### `[accounts]`

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `registration` | `CORLITH_ACCOUNTS__REGISTRATION` | `closed` | `closed`: only administrators create accounts, and the sign-up pages do not exist. `open`: anyone may sign up with an address and confirm it by mail. `open` needs `mail.transport = "smtp"`, or the site will not start. |
| `password_reset` | `CORLITH_ACCOUNTS__PASSWORD_RESET` | `true` | Password reset by mail. It works only while a mail transport is configured. |

### `[mail]`

The `[mail]` section is read when the site starts. An unknown key stops the start, and
messages about a bad value never show the value.

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `transport` | `CORLITH_MAIL__TRANSPORT` | `log` | `log` only writes messages to the log and sends nothing. `smtp` sends through a mail server. |
| `host` | `CORLITH_MAIL__HOST` | empty | The SMTP server. Required with `smtp`. |
| `port` | `CORLITH_MAIL__PORT` | by `tls` | `587` for `start_tls`, `465` for `implicit`, `25` for `none`. |
| `username` | `CORLITH_MAIL__USERNAME` | unset | SMTP login. Set `username` and `password` together or not at all. |
| `password` | `CORLITH_MAIL__PASSWORD` | unset | SMTP password. Quote it in a file. Never shown. |
| `tls` | `CORLITH_MAIL__TLS` | `start_tls` | `start_tls` upgrades a plain connection and requires the upgrade. `implicit` uses TLS from the first byte. `none` is unencrypted. |
| `allow_plaintext` | `CORLITH_MAIL__ALLOW_PLAINTEXT` | `false` | Lets production use `tls = "none"`. |
| `ca_file` | `CORLITH_MAIL__CA_FILE` | unset | Path to a PEM file with an extra trusted certificate authority, for a relay with a private one. |
| `timeout_secs` | `CORLITH_MAIL__TIMEOUT_SECS` | `60` | Limit for one whole send. Must be above zero with `smtp`. A send never takes more than a third of `jobs.timeout_secs`, and one of a password reset never more than 15 seconds. |
| `from` | `CORLITH_MAIL__FROM` | `Corlith <no-reply@localhost.localdomain>` | The sender of every message, for example `Example <no-reply@example.com>`. Set a real address. |
| `reply_to` | `CORLITH_MAIL__REPLY_TO` | unset | Reply-to address. |
| `per_recipient_per_hour` | `CORLITH_MAIL__PER_RECIPIENT_PER_HOUR` | `20` | Messages one address may receive per hour, per class of mail. |
| `global_per_minute` | `CORLITH_MAIL__GLOBAL_PER_MINUTE` | `600` | Module mail sent per minute, all recipients together. |
| `reset_per_minute` | `CORLITH_MAIL__RESET_PER_MINUTE` | `120` | Password-reset mail per minute. |
| `verification_per_minute` | `CORLITH_MAIL__VERIFICATION_PER_MINUTE` | `120` | Sign-up mail per minute. As much again for links to the address an account has, and for links to a new one. |
| `admission_per_client` | `CORLITH_MAIL__ADMISSION_PER_CLIENT` | `20` | Sign-up or reset requests one client may make per window, and requests one account may make to confirm or change its address. |
| `admission_per_network` | `CORLITH_MAIL__ADMISSION_PER_NETWORK` | `200` | Requests all clients of one network (IPv4 /24, IPv6 /48) may make per window. |
| `admission_global` | `CORLITH_MAIL__ADMISSION_GLOBAL` | `2000` | Requests all clients together may make per window. |
| `admission_window_secs` | `CORLITH_MAIL__ADMISSION_WINDOW_SECS` | `3600` | Length of that window in seconds. |
| `max_attempts` | `CORLITH_MAIL__MAX_ATTEMPTS` | `8` | Delivery attempts before a message is given up on. |

`per_recipient_per_hour`, `global_per_minute`, `reset_per_minute`, `verification_per_minute` and `max_attempts` must be above zero. Keep the defaults of the budget keys
unless you have measured a need to change them.

### `[jobs]`

Background jobs send mail and do the site's regular upkeep. See [Background workers](#background-workers).

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `workers` | `CORLITH_JOBS__WORKERS` | `true` | Run workers and the scheduler inside `corlith serve`. Set `false` to run them with `corlith jobs work`. |
| `queues` | file only | `backups = 1`, `default = 4`, `mail = 2`, `mail_resets = 4`, `packages = 2`, `notifications = 2` | A table of queue name to how many of its jobs run at once in one process. The queues you name are added to these; one of these that you name gets your number. `backups` makes the [scheduled backups](#backups-on-a-schedule). Names are lower-case snake case. Values from 1 to 1024. `mail_resets` carries password-reset requests on a lane of their own (four at once, and each send cut off after 15 s whatever `mail.timeout_secs` is, so one slow relay transaction cannot hold the lane); a worker process that serves mail should serve it too. `notifications` holds what plugins could not be told at once, apart from the jobs they made themselves. `/healthz` reports password-reset requests that have waited more than five minutes, the sign that no worker serves this queue. |
| `poll_interval_ms` | `CORLITH_JOBS__POLL_INTERVAL_MS` | `1000` | How often an idle queue looks for due jobs. |
| `lease_secs` | `CORLITH_JOBS__LEASE_SECS` | `60` | How long a claimed job stays valid without renewal. |
| `heartbeat_secs` | `CORLITH_JOBS__HEARTBEAT_SECS` | `15` | How often a running job renews its lease. At most half of `lease_secs`. |
| `schedule_interval_secs` | `CORLITH_JOBS__SCHEDULE_INTERVAL_SECS` | `5` | How often schedules are checked. |
| `recovery_interval_secs` | `CORLITH_JOBS__RECOVERY_INTERVAL_SECS` | `30` | How often expired leases are recovered. |
| `shutdown_grace_secs` | `CORLITH_JOBS__SHUTDOWN_GRACE_SECS` | `30` | On shutdown, how long running jobs may finish before they are handed back. |
| `maintenance_interval_secs` | `CORLITH_JOBS__MAINTENANCE_INTERVAL_SECS` | `15` | How often the plugin maintenance schedule runs (releases that finished their soak are activated). |
| `max_attempts` | `CORLITH_JOBS__MAX_ATTEMPTS` | `5` | Attempts before a job is dead, unless the job says otherwise. At most 100. |
| `timeout_secs` | `CORLITH_JOBS__TIMEOUT_SECS` | `300` | Wall-clock limit for one attempt. |
| `max_payload_bytes` | `CORLITH_JOBS__MAX_PAYLOAD_BYTES` | `262144` | Largest job payload anyone may enqueue. |

`poll_interval_ms`, `lease_secs`, `heartbeat_secs`, `schedule_interval_secs`, `recovery_interval_secs`, `maintenance_interval_secs`, `timeout_secs`, `max_attempts` and `max_payload_bytes` must be above zero.

`[jobs.retention]` says how long finished jobs are kept. All four must be above zero.

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `succeeded_hours` | `CORLITH_JOBS__RETENTION__SUCCEEDED_HOURS` | `24` | Keep succeeded jobs this long. |
| `dead_days` | `CORLITH_JOBS__RETENTION__DEAD_DAYS` | `30` | Keep dead jobs this long. |
| `cancelled_hours` | `CORLITH_JOBS__RETENTION__CANCELLED_HOURS` | `24` | Keep cancelled jobs this long. |
| `max_succeeded_per_type` | `CORLITH_JOBS__RETENTION__MAX_SUCCEEDED_PER_TYPE` | `10000` | Most succeeded jobs kept per job type, whatever their age. |

`[jobs.quotas]` limits unfinished jobs. All three must be above zero.

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `module_max_pending` | `CORLITH_JOBS__QUOTAS__MODULE_MAX_PENDING` | `100000` | Unfinished jobs one built-in module may have at once. |
| `package_max_pending` | `CORLITH_JOBS__QUOTAS__PACKAGE_MAX_PENDING` | `1000` | Unfinished jobs one sandboxed plugin may have at once. |
| `package_max_payload_bytes` | `CORLITH_JOBS__QUOTAS__PACKAGE_MAX_PAYLOAD_BYTES` | `65536` | Largest payload a plugin may enqueue. |

`[plugins.quotas]` limits what each plugin keeps and sends, each held to its own.

| Setting | Environment variable | Default | Meaning |
|---|---|---|---|
| `max_records` | `CORLITH_PLUGINS__QUOTAS__MAX_RECORDS` | `100000` | Records in all of its collections. |
| `max_record_bytes` | `CORLITH_PLUGINS__QUOTAS__MAX_RECORD_BYTES` | `268435456` | Bytes its records take together. |
| `mail_per_hour` | `CORLITH_PLUGINS__QUOTAS__MAIL_PER_HOUR` | `500` | Messages it may send in any sixty minutes. |
| `max_media_bytes` | `CORLITH_PLUGINS__QUOTAS__MAX_MEDIA_BYTES` | `1073741824` | Bytes of the files it saved in the media library; as many again for files visitors sent it, in the holding area. |

### `[cache]`

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `backend` | `CORLITH_CACHE__BACKEND` | `chain` | `chain` keeps memory in front of the database and is correct for several servers. `memory` is correct for one process only. `database` uses only the shared database. `none` caches nothing. |
| `memory_max_entries` | `CORLITH_CACHE__MEMORY_MAX_ENTRIES` | `10000` | Memory tier: most entries. |
| `memory_max_bytes` | `CORLITH_CACHE__MEMORY_MAX_BYTES` | `67108864` | Memory tier: most bytes. |
| `memory_max_entry_bytes` | `CORLITH_CACHE__MEMORY_MAX_ENTRY_BYTES` | `1048576` | Memory tier: largest single entry. Must not exceed `memory_max_bytes`. |
| `sync_interval_ms` | `CORLITH_CACHE__SYNC_INTERVAL_MS` | `1000` | With `chain`: how long another server's memory may keep serving an entry after it was invalidated. `0` checks the database on every read. |
| `flight_timeout_ms` | `CORLITH_CACHE__FLIGHT_TIMEOUT_MS` | `10000` | How long a computation waits for another one computing the same key. |
| `tag_retention_secs` | `CORLITH_CACHE__TAG_RETENTION_SECS` | `604800` (7 days) | Pruning compacts tag versions older than this. |
| `pages` | `CORLITH_CACHE__PAGES` | `true` | Cache public pages for visitors who are not signed in. |
| `page_ttl_secs` | `CORLITH_CACHE__PAGE_TTL_SECS` | `300` | The longest a cached public page is reused. |
| `page_http_max_age_secs` | `CORLITH_CACHE__PAGE_HTTP_MAX_AGE_SECS` | `0` | The longest `max-age` browsers may keep a page shown to a visitor who is not signed in. `0` sends `no-store`, which pages shown to a signed-in account always get. Must not exceed `page_ttl_secs`. |
| `page_evict_interval_secs` | `CORLITH_CACHE__PAGE_EVICT_INTERVAL_SECS` | `10` | At most this often, pages that can no longer be found are deleted. `0` deletes whenever something changed. |

`memory_max_entries`, `memory_max_bytes`, `memory_max_entry_bytes`, `flight_timeout_ms`, `tag_retention_secs` and `page_ttl_secs` must be above zero.

### `[ssr]`

Server-side rendering of public pages through a separate render service. It is optional. When
it is down, or already busy with sixteen pages (four for an error page), pages render in the browser, as they always do for a signed-in account. Build the service with
`docker build --target ssr -t corlith-ssr .`. It listens on port 13714 and is unauthenticated,
so never publish its port.

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `enabled` | `CORLITH_SSR__ENABLED` | `false` | Render public pages on the server. |
| `url` | `CORLITH_SSR__URL` | `http://127.0.0.1:13714` | Origin of the render service. |
| `timeout_ms` | `CORLITH_SSR__TIMEOUT_MS` | `1500` | Limit for one render. A slower render falls back to the browser. |
| `max_response_bytes` | `CORLITH_SSR__MAX_RESPONSE_BYTES` | `2097152` | Largest accepted response. |
| `failure_threshold` | `CORLITH_SSR__FAILURE_THRESHOLD` | `3` | Consecutive failures after which the service is skipped for a while. |
| `cooldown_ms` | `CORLITH_SSR__COOLDOWN_MS` | `30000` | How long rendering stays off after that. |
| `allow_insecure_http` | `CORLITH_SSR__ALLOW_INSECURE_HTTP` | `false` | Lets production use a plain `http://` URL to a host that is not this machine. Needed when the render service is on a private network. |

When enabled, `timeout_ms`, `max_response_bytes` and `failure_threshold` must be above zero.

### `[ai]`

See [agents.md](agents.md) for what these settings do.

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `provider` | `CORLITH_AI__PROVIDER` | `anthropic` | `anthropic` or `openai_compatible`. |
| `api_key` | `CORLITH_AI__API_KEY` | unset | API key. Required for `anthropic`. Optional for `openai_compatible`. |
| `model` | `CORLITH_AI__MODEL` | provider default | Model name. Required for `openai_compatible`. |
| `base_url` | `CORLITH_AI__BASE_URL` | unset | API origin. Required for `openai_compatible`. Give the address the model is served at: redirects are not followed. |
| `tool_calling` | `CORLITH_AI__TOOL_CALLING` | `native` | `native` or `prompted`. |
| `timeout_secs` | `CORLITH_AI__TIMEOUT_SECS` | provider default | Limit for one HTTP attempt. Must be above zero. |
| `max_retries` | `CORLITH_AI__MAX_RETRIES` | provider default | Retries after a failed attempt. |
| `allow_insecure_http` | `CORLITH_AI__ALLOW_INSECURE_HTTP` | `false` | Lets production use plain `http://` to a host that is not this machine. |
| `self_hosted` | `CORLITH_AI__SELF_HOSTED` | `false` | Says that the provider is your own, so `data.self_hosted` holds for it and not `data.outside`. Needs `base_url`. |
| `site_assistant` | `CORLITH_AI__SITE_ASSISTANT` | `false` | Lets people with the permission describe in plain language what the site should have and carry out the plan the model draws up. See [the site assistant](site-assistant.md). |
| `site_assistant_daily_tokens` | `CORLITH_AI__SITE_ASSISTANT_DAILY_TOKENS` | `500000` | How many tokens the site assistant may use in a day (UTC) for one person: at least 30000. |
| `data.outside` | `CORLITH_AI__DATA__OUTSIDE` (e.g. `'["published_content"]'`) | `["published_content", "package_source"]` | The kinds of the site's data an outside provider may be sent. A list replaces the default. See [which data a model may be sent](agent-identities.md#which-data-a-model-may-be-sent). |
| `data.self_hosted` | `CORLITH_AI__DATA__SELF_HOSTED` | `["published_content", "configuration", "package_source"]` | The kinds a provider of your own may be sent. |
| `site_assistant_provider` | `CORLITH_AI__SITE_ASSISTANT_PROVIDER` | unset | The name of the provider the site assistant asks. Unset: the one the settings above describe. |
| `plugin_assistant_provider` | `CORLITH_AI__PLUGIN_ASSISTANT_PROVIDER` | unset | The same for the assistant that drafts plugins, `corlith ai draft` and `corlith ai qualify`. |

### `[ai.providers.NAME]`

More model providers, each under a name of your choice: small letters, digits and single underscores,
at most 32 characters, beginning with a letter. A provider is asked only where `site_assistant_provider`
or `plugin_assistant_provider` names it. See
[more than one provider](agents.md#more-than-one-provider).

| Key | Environment variable, for the name `local` | Default | Meaning |
|---|---|---|---|
| `provider` | `CORLITH_AI__PROVIDERS__LOCAL__PROVIDER` | must be set | `anthropic` or `openai_compatible`. |
| `api_key` | `CORLITH_AI__PROVIDERS__LOCAL__API_KEY` | unset | As in `[ai]`. |
| `data` | `CORLITH_AI__PROVIDERS__LOCAL__DATA` | `[]` | The kinds of the site's data this provider may be sent. Without the list it is sent nothing of the site; `ai.data` does not count for it. |
| `model`, `base_url`, `tool_calling`, `timeout_secs`, `max_retries`, `allow_insecure_http` | `CORLITH_AI__PROVIDERS__LOCAL__MODEL` and so on | as in `[ai]` | As in `[ai]`. `openai_compatible` needs `model` and `base_url`. |

### `[text]`

Text formats (see the site builders guide).

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `image_hosts` | `CORLITH_TEXT__IMAGE_HOSTS` (e.g. `'["images.example.org"]'`) | `[]` | Hosts (`name` or `name:port`, lower case, no scheme) whose HTTPS images formatted text may show besides the site's own, for example `["images.example.org"]`. They are added to the content security policy's `img-src`, and a text format can allow images only from hosts listed here. Empty: images come only from this site. |

Every stored text format is checked when the server starts. A format that is invalid, or that
takes images from a host not listed here, stops the start with a message naming it; fix the
format (or the setting) and start again. No looser format is used instead.

### `[assets]` and `[storage]`

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `assets.build_dir` | `CORLITH_ASSETS__BUILD_DIR` | `public/build` | Where the compiled frontend lives. When the working directory has no `public/build`, the one beside the program is used, as a release has it. The image sets `/app/public/build`. |
| `assets.dev_server_url` | `CORLITH_ASSETS__DEV_SERVER_URL` | unset | Serve assets from a Vite development server. Refused in production. |
| `storage.files_dir` | `CORLITH_STORAGE__FILES_DIR` | `storage/files` | Directory of uploaded files (the media library's local storage). Keep it outside `assets.build_dir`: the start is refused if it is inside it, because everything there is served without checks. The image sets `/app/storage/files`. The user the server runs as must own it and everything in it (on Unix the server sets the directories it writes to to mode `0750`, which only their owner may do): after restoring it as another user, change the owner. |

### `[media]`

Files and images: uploads by trusted roles, file and image fields, and how files are stored
and served (see the site builders guide). Every key is optional; a misspelt key stops the
start with a message naming `media`, and no value is ever echoed. The local files directory
is `storage.files_dir` (`media.local_root` is refused).

| Key | Default | Meaning |
|---|---|---|
| `public_backend`, `private_backend` | `local` | Where new public and private files go: `local` (the files directory) or `s3` (below). |
| `s3.endpoint`, `s3.region`, `s3.bucket`, `s3.access_key_id`, `s3.secret_access_key` | unset | An S3-compatible object store (Amazon S3, MinIO, Garage, Ceph, R2, …). The secret is never shown in logs or debug output. Give the endpoint that answers itself, and the bucket's own region: a redirect is not followed, and the error names `media.s3.endpoint` and `media.s3.region`. |
| `s3.virtual_hosted_style` | `false` | Address the bucket as a host name instead of the first path segment. |
| `s3.allow_http` | `false` | Allow a plain `http://` endpoint (a local test server or a private network). |
| `s3.prefix`, `s3.timeout_secs` | `""`, `30` | A key prefix such as `site-a/`, and the per-request timeout. |
| `temp_dir` | the system temporary directory | Where uploads are staged while they are checked. Must not be inside `assets.build_dir`. |
| `upload.max_bytes` | `20971520` (20 MiB) | Largest upload. No request may be larger than 8 MiB, and there is no setting for that yet: a file gets through up to just under 8 MiB whatever is set here, and that smaller limit is what people are shown. |
| `upload.allowed_types` | JPEG, PNG, GIF, WebP, PDF, plain text; on a new site also MP4 and WebM films and MP3 and M4A sound (`video/mp4`, `video/webm`, `audio/mpeg`, `audio/mp4`) | Accepted types. A site made before films and sound were in the list keeps the types it had: name them all here to add some. Of films and sound only the type is checked; what a phone wrote into them, such as the place, stays in them. A film has to fit the limit of `upload.max_bytes` too, so only short ones do; longer ones belong with a video service. HTML, XML, scripts, executables and legacy Office files can never be allowed; `image/svg+xml` can, and is then checked strictly and always downloaded, never shown inline. |
| `upload.strip_metadata` | `true` | Re-encode images on upload: drops EXIF (with GPS positions), XMP and comments and applies the orientation. |
| `upload.duplicates` | `reuse` | The same uploader uploading the same content again: `reuse`, `allow` or `reject`. |
| `upload.image.*` | see the media crate | Decompression-bomb and cost limits for images (pixels, frames, memory, time). Keep the defaults unless measured. |
| `quotas.user_bytes`, `quotas.user_files`, `quotas.site_bytes`, `quotas.site_files` | unlimited | Storage quotas per uploader and for the whole site. |
| `uploads.total`, `uploads.reserved`, `uploads.per_account`, `uploads.per_client` | `8`, `1`, `2`, `2` | Uploads in progress at once: site-wide, how many of those only administrators may take, per account, and per client address (the address resolved behind `http.trusted_proxies`). |
| `image_work.*` | see the media crate | Concurrent image decoding and encoding. |
| `renditions` | `medium` (800 wide) and `large` (1600 wide) on a new site; none on one made before those existed, whose media library suggests them | Image renditions (derivatives); `[]` for none. Set here, they are the site's and the administration only shows them; left out, they are kept on the page **Media → Image renditions**. For example `[{ name = "thumb", operations = [{ op = "scale", width = 320 }] }]`; generated by a background job after each upload and served only from signed URLs. |
| `serve.public_max_age` | `300` | How long, in seconds, a browser or a shared cache may serve a public file without asking again (`public, max-age=<n>, must-revalidate`, with an `ETag`, so asking again is a cheap `304` while the file exists). It is also how long a deleted or erased public file may still be shown from those caches: keep it short (see "Erasing files" below). Private files are always `private, no-store`. |
| `gc_grace_secs` | `21600` (6 h) | How long an uploaded file nothing uses is kept before the hourly `media.collect_garbage` job deletes it. At least `3600` (1 h): a shorter value stops the start. |
| `signed_url_max_secs` | `604800` (7 days) | Longest a signed URL (private files, image renditions) may be valid. |

Who may upload is a permission, not a setting: see the site builders guide. The URL signing
key is made once per site and kept in the database (nothing to configure, and it is not part
of configuration exports).

#### Erasing files

An administrator holding `media.purge` (with `media.administer`, which opens the media library)
can erase a file whatever names it. What happens, and what is outside Corlith's reach:

- The file's record goes, and each stored copy (the original and every image rendition) is
  recorded for removal in the same database transaction, then removed from the files directory
  or the bucket. A removal storage refuses (a permission error, an object store that times out)
  is retried by the `media.remove_objects` job every five minutes, waiting longer after each
  failure (up to six hours between attempts), until storage confirms the copy gone. Two hours
  later the job deletes each copy's key once more (the last pass, below). The audit log records
  the erasure as requested, then a second record (phase `erased`) once every copy is confirmed
  gone **and** the last pass is done; the records keep the file's id and what named it by kind,
  not its name or digest. `corlith db check-file-uses` lists removals still not done after an hour, and
  `/healthz` and the dashboard show a warning while there are any. Deletions through the library
  and garbage collection remove stored copies the same way.
- **Caches.** Browsers and any cache in front of the site keep a public file for up to
  `media.serve.public_max_age` seconds (default 300). A CDN or caching reverse proxy in front of
  `/files/` must honour the origin's `Cache-Control` (do not override it with a longer lifetime,
  and do not serve stale copies past it — `stale-while-revalidate` or `stale-if-error` settings
  of the CDN would); otherwise purge `/files/<id>` and `/files/renditions/*/<id>` there yourself
  after an erasure. Copies a visitor already downloaded are beyond any site's reach.
- **What "erased" means.** The "Erased …" message says that the store answered each deletion
  with success (or that the copy was already missing), and that no upload or rendition of the
  file was still being written: a copy being written when the erasure was asked for is removed
  by its writer once it lands. The `erased` record says more: two hours later (two leases of a
  write's hold), the key of every copy was deleted once more, so a copy that a writer paused for
  over an hour (a suspended machine) landed late is gone even if that writer then stopped for
  good. A writer that lands a copy more than two hours after losing its hold, and then stops
  before removing it, is the one case left: no lease can fence a store write. An erasure does
  **not** reach the copies listed below.
- **Clocks.** Holds, removals and their waits are measured on the database server's clock, not
  each server's own, so a server whose clock is off neither takes over a running write nor keeps
  a stalled one. Collection's grace period and signed URLs still use each server's clock: run
  NTP everywhere.
- **Bucket versioning.** On an S3 bucket with versioning enabled, a deletion only adds a delete
  marker: the earlier version keeps the bytes. For erasure to remove them, use an unversioned
  bucket, or add a lifecycle rule that expires non-current versions (and delete markers) after
  as short a time as an erasure may wait. A bucket with object lock keeps them regardless.
- **Incomplete uploads.** A large file goes to the bucket as a multipart upload, published only
  when it completes. Corlith aborts an upload that fails, but one interrupted by a crash leaves
  its parts, which no key names and Corlith cannot list. Add a lifecycle rule that aborts
  incomplete multipart uploads after a day (`AbortIncompleteMultipartUpload`; MinIO, Garage and
  Ceph have equivalents). On the files directory, a write interrupted by a crash leaves a
  temporary file in `<root>/.tmp`; the `media.remove_objects` job removes those untouched for
  an hour.
- **Backups** of the database, the files directory or the bucket still hold the file until they
  expire: keep backups for no longer than an erasure may wait, or remove the file from them.
- **Identical copies.** An upload of the same bytes by another account is a separate file; the
  erasing page lists the identical files the administrator may manage, to be erased each from
  its own page.

### Themes

Themes have no server setting: the site's theme, its settings and the pieces in its zones are
configuration (`theme.*`, exported and imported with `corlith config`). What matters to an
operator:

- Theme files are served at `/theme-assets/…` and `/theme-tokens/…` by the application itself,
  `public, max-age=31536000, immutable`, without cookies. A caching reverse proxy may keep them:
  every change has a new address. They are part of the plugin directory (`plugins.dir`): a theme
  is a package, signed and pinned like a plugin, so `plugins.trusted_keys` must trust its
  publisher.
- The content security policy is the same with any theme: theme files come from the site itself.
- A theme that cannot be used (its files changed on disk, a stylesheet that no longer passes the
  checks) is logged at warning level and replaced by the built-in look; the site starts and every
  page renders. `corlith theme list` shows which theme is used and why one cannot be.

### `[backup]`

| Setting | Default | Meaning |
|---|---|---|
| `key` | unset | The secret backups are encrypted with: at least 64 hexadecimal digits. Never printed. See [Backups](#the-key). |

`[backup.schedule]`, for [backups the site makes by itself](#backups-on-a-schedule):

| Setting | Default | Meaning |
|---|---|---|
| `when` | unset | When, as a cron expression: `0 3 * * *` is every night at three. At least an hour apart. Unset: never. |
| `time_zone` | UTC | The time zone of `when`, such as `Europe/Paris`. |
| `dir` | unset | The directory they are written to, as an absolute path. It must exist. Either this or `bucket`. |
| `work_dir` | `backup-work` beside `storage.files_dir` | With `bucket`: where a backup is written before it is sent, as an absolute path that exists. The same rules as for `dir`. |
| `keep` | `7` | How many are kept: so many of those the schedule made, and as many of those somebody asked for. |
| `keep_days` | unset | For how many days each is kept, instead of `keep`. The newest always is. |
| `contents` | `whole` | `whole`, or `sanitised` for [copies without personal data](#a-copy-for-development), which do not bring the site back. Without `backup.key` a sanitised copy is **not encrypted**, whatever `unencrypted` says. |
| `unencrypted` | `false` | Write whole backups although there is no `backup.key`. Without it the site does not start with such settings. Whoever has the file of a backup that is not encrypted can read it. |

`[backup.schedule.bucket]`, to write to S3-compatible object storage instead of a directory:
`endpoint`, `region`, `bucket`, `prefix`, `virtual_hosted_style`, `allow_http` and `timeout_secs`
(120) mean what they do in [`[media.s3]`](#media). Give `access_key_id` and `secret_access_key` in the
environment (`CORLITH_BACKUP__SCHEDULE__BUCKET__ACCESS_KEY_ID`,
`CORLITH_BACKUP__SCHEDULE__BUCKET__SECRET_ACCESS_KEY`).

### `[approvals]`

| Setting | Default | Meaning |
|---|---|---|
| `notices` | `true` | Tell those who may decide a [request](approvals.md) of new ones by mail. On by itself, but requests are off on a new site, so nobody gets mail before you turn them on. |
| `notice_interval_minutes` | `60` | The least time between two such messages to one person: 5 to 10080. |

### `[preview]`

Set by `corlith preview` for the copies it makes ([Previews](previews.md)); leave it out of your
site's settings file. You may set it for a copy you made by hand.

| Setting | Default | Meaning |
|---|---|---|
| `name` | unset | Makes this site a preview of that name: it sends no mail, asks no other server for anything (the render service of `[ssr]` neither), publishes nothing by schedule, is closed to search engines and answers at the host of `app.base_url` only. |
| `made_from` | unset | The file that says what the preview held when it was made. `corlith preview` writes it. |

### Other settings

| Name | Meaning |
|---|---|
| `--log-format` or `CORLITH_LOG_FORMAT` | Log format, `text` or `json`. Logs go to standard error. `json` writes one object per line. Default `text`. |
| `RUST_LOG` | Log level filter. `corlith serve` and `corlith jobs work` default to `info`; other commands default to `warn`. |
| `CORLITH_PASSWORD` | A password for `user create`, `user password` and `db harden`, instead of standard input. |

### Addresses, sitemap and `robots.txt`

There is no settings section for these: the sitemap switch, `robots.txt`, transliteration and
the case policy are site configuration (**URL aliases → Settings**, exported with the
configuration). Absolute links — the canonical URL of every public page, the sitemap and the
`Sitemap:` line of `robots.txt` — are built from `app.base_url` only, never from the request's
`Host` header, so set `app.base_url` to the public address. `/robots.txt`, `/sitemap.xml` and
`/sitemap/<n>.xml` are served by the application (with `Cache-Control: public, max-age=300`);
a reverse proxy should pass them through. Redirect use counts are written in batches every
30 seconds per instance, so a crash can lose up to that much counting.

### Languages

Languages are site configuration, not settings: they are set on the admin's Languages page and
travel with configuration export and import. Three things concern the operator:

- **Host names per language.** When the languages page lets host names choose the language, every
  host must reach the application with its `Host` header intact, and each must be configured on
  the page exactly (lower case, no port). Any other host name chooses nothing (the site
  language), and canonical addresses, `hreflang` alternates and sitemaps are always built from
  `app.base_url`, never from `Host`. Serve one host per base URL if links must stay on the
  language's host.
- **Shared caches.** Public pages vary by the language prefix (part of the URL) or, when the
  browser's preferred languages choose, by `Accept-Language`, which the response names in `Vary`.
  A proxy cache in front of the site must honour `Vary` (pages are `private` today in any case).
- **Prefixes and routes.** A language prefix may not start one of the site's own addresses; the
  check uses the routes of the modules compiled in and the files mounted beside them (the
  frontend assets, `/theme-assets`, `/theme-tokens`, the health check), so it is repeated on
  every save and import.

### Search

Search needs no service of its own: it uses the database's own full-text facility — Postgres
`tsvector` (GIN indexes), MySQL/MariaDB InnoDB `FULLTEXT`, SQLite FTS5 (part of the bundled
SQLite) — over words Corlith folds itself, so all four answer alike. `corlith search status`
names the index in use.

- **MySQL and MariaDB** must index words of three characters: `innodb_ft_min_token_size` at most
  3 (the default) and no stopword table of your own (`innodb_ft_server_stopword_table`,
  `innodb_ft_user_stopword_table` unset). Otherwise Corlith uses a term table of its own (slower
  on large sites) and logs why at start. Changing these server settings needs a restart of the
  database, then `corlith search rebuild`.
- **SQLite** must have FTS5: the bundled library does; a build against a system SQLite without
  it fails the search migration.
- The index is kept by background jobs (`search.index`, on the `default` queue): run workers
  ([Background workers](#background-workers)). `corlith search rebuild` re-indexes in place after
  a restore or a change of the database's full-text settings.
- Searches are limited to 30 a minute per client address and 60 per signed-in account, per
  process; behind a reverse proxy, configure `http.trusted_proxies` so the client address is
  the visitor's.

### Visitors who do not want to be counted

*Written, awaiting independent verification.* When a visitor's browser asks for it with Global Privacy
Control (`Sec-GPC: 1`) or Do Not Track (`DNT: 1`), plugins are not sent the events that count page
views, missing pages, searches, followed short links, and what is done on a page or with a plugin's
piece. Their numbers are then lower than those of the web server's log. Only these events are left
out: a plugin still answers these visitors' requests and gets what they send it, such as a form, an
order or a sign-up, and the pages are the same for them.

### Cookies

*Written, awaiting independent verification.* Corlith sets two cookies, both for its own forms
and sign-in, none for statistics or advertising:

| Cookie | What it holds | How long |
|---|---|---|
| `corlith_session` | The id of a session stored in the site's database. Scripts cannot read it. | Two hours, renewed by each page viewed. Closing the browser does not end it. |
| `XSRF-TOKEN` | A random value of that session, sent back with every form so that no other site can submit one in the visitor's name. Scripts can read it. | The same: it is set, renewed and removed with the session. |

The browser sends both to your site's host name only (on any port, so also to another service on
the same name), and over https only when `app.base_url` is an https address. They are
`SameSite=Lax`: sent when a visitor follows a link to your site from another one, and not with
what a page of another site loads from yours or posts to it. Pages on other host names of the
same domain (`shop.example.org` beside `www.example.org`) do not count as another site for this.

**Who gets none.** Someone who reads the site without signing in gets neither, and no session is
stored for them: not from the home page, an item, a term, a listing, a card, the search page, a
plugin's page without a form that is sent, a feed, a file, an error page or the web API.

**When they are set.** Both together, when one of these happens:

- a page with a form that is sent to the site opens: sign-in and its second step, sign-up,
  confirming an address, password reset, a plugin's page with such a form, or any page of a
  module of your own that does not say it has none;
- a page that needs an account sends the visitor to the sign-in page (the session remembers the
  page to return to);
- a request that would change something arrives without a valid `XSRF-TOKEN` value and is
  refused, whoever sent it (a form left open too long, a script, a crawler). Not when the browser
  says it comes from another site's page: that is refused without a cookie, so it cannot sign the
  visitor out. Current browsers say so; a request that says nothing about where it comes from
  counts as the site's own;
- the site keeps something for the visitor's next page: a message, form errors, what was typed.

**While they exist.** Every page viewed renews both for two hours, signed in or not, unless it is
answered with a server error. Files, feeds and other answers that are not pages do not, unless
they change what the session holds or the browser has lost its `XSRF-TOKEN`. Signing in and
signing out replace both with new values, and a sign-in that waits for its second step has a new
session id too. The old session is deleted on the server at that moment and cannot come back. If
the server cannot delete it, signing out shows an error and the visitor is still signed in. If it
fails after that, there is an error too, but the visitor is signed out. Someone who signs in and
signs out in two tabs at the same moment is signed out, or shown an error and may still be
signed in.

When an account is blocked, every browser signed in to it is signed out in the same way by its
next request that looks up the account (any page does). When its password changes, so is every
browser signed in with the old one. When someone changes the two-step sign-in of their own
account, their other browsers are signed out, and the one they used gets a new session id. After
signing out a browser still holds both cookies, for a new session with nobody in it, until two
hours after they were last renewed. A public page that finds its visitor's sign-in ended (a
blocked account, a changed password) removes both instead.

**When they are removed.** By the browser, two hours after they were last renewed. Earlier, by the
site's next answer that reads the session, when that no longer exists on the server (the web API
does not read it for a request made with an API token), or, for an `XSRF-TOKEN` that is left
alone, by the site's next answer.

**What the server stores beside them.** One row for each session: a digest of its id (not the id
itself), when it ends, and the random value. As needed also: the account signed in and a number
that tells whether that account's sessions have been ended since, where a sign-in stands, when
the person last confirmed their password, an authenticator being set up, a theme being previewed,
the page to return to, a note to clear the browser's history, and, until the next page shows
them, messages, form errors and typed input. Typed input can be personal, such as an e-mail
address. Fields named like a password or another secret are left out; a secret typed into any
other field is not recognised. The row holds no IP address. It ends two hours after it was last
renewed, as its cookie does, or when the person signs out; if the browser forgets the cookie
earlier, the row stays until then. Rows past their end are not used, and are deleted within the
hour after, as long as [background workers](#background-workers) run. Apart from sessions, the
site stores IP addresses in two places: with recent sign-in, sign-up and password-reset attempts,
to limit them (they are deleted once they no longer count), and in the audit log, with a digest
of the session id, for each change made through a session. The audit log is kept. The Events page
names only the network (not the address) a throttled sign-in came from.

**What else the browser stores.** Not cookies, and never sent to the server: a number in the site's
local storage, which goes up by a random step whenever someone signs in or out in that browser, or a
page finds that the session was ended (a blocked account, a changed password), and a copy of it in
the session storage of each tab that shows the site afterwards. By comparing them, a tab notices
that it must forget the key of its encrypted history, which is kept in its session storage too. The
number names no person, session or time, but it only grows, so it shows roughly how often somebody
signed in or out in that browser, and after some use few browsers hold the same one. It stays until
the site's data is cleared. A browser in which nobody ever signed in gets
neither. Where the browser refuses storage nothing is kept, and only the tabs that are running then
are told of a sign-out. A private window or another browser profile has a storage of its own.

Only the site's own code is described here: look at what a reverse proxy and its logs, plugins,
or content embedded from elsewhere add.

### Operational events

Warnings and errors of Corlith's own code, failed jobs and mail, plugin faults and throttled
sign-ins are kept for the admin's Events page (`events.view`): at most 10 000 records, 30 days,
redacted (no passwords, tokens, keys, session ids or mail addresses). `serve` and `jobs work`
store the warnings and errors they log every two seconds; the standard error log is unchanged
and remains the complete record.

## Start-up checks in production

When `app.environment` is `production`, Corlith checks its settings before it starts and
refuses to run if one is unsafe. Each refusal names the setting. Fix the setting and start
again. Nothing has been changed when a check refuses.

| Message begins | Why | How to resolve |
|---|---|---|
| `app.base_url must be set in production` | The default `http://localhost:8080` describes a developer machine. | Set `CORLITH_APP__BASE_URL` to the public URL. |
| `app.base_url must be an https:// URL in production` | Password-reset and sign-up links carry one-time tokens. Over plain http anyone on the path could read and use them. | Serve the site over https and use an `https://` base URL. For a local trial only, set `app.allow_insecure_base_url = true`. |
| `app.base_url must not end with a slash` | The URL is joined to paths. | Remove the trailing `/`. |
| `database.url must not be an in-memory SQLite database in production` | The data would be lost when the server stops. | Use a file or a database server. |
| `http.behind_proxy must be decided in production` | Without a decision every visitor could share the proxy's address, so one visitor could use up everyone's rate limits. | See [Run behind a reverse proxy](#run-behind-a-reverse-proxy). |
| `http.behind_proxy = true needs the proxy named in http.trusted_proxies` | `true` alone does not tell the server which address to believe. | Add the proxy's address or network to `http.trusted_proxies`, or set `behind_proxy = false` if clients connect directly. |
| `http.trusted_proxies: ... covers public addresses wholesale` or `... is a public range wider than a /24` | A range that wide lets any client choose its own address. | Name your proxy's own addresses. For a provider's published ranges, set `http.trust_public_proxy_ranges = true`. `0.0.0.0/0` and `::/0` are always refused. |
| `http.trusted_proxies: ... is an internal range wider than a /16` (or `/56`) | Every host in the range could choose its own client address: on a shared network, other tenants and pods. | Name your proxy's own addresses or its narrow network. If every host in the range is yours, set `http.trust_wide_internal_proxy_ranges = true`. |
| `plugins.allow_unsigned is not permitted in production` | Unsigned plugins would run unchecked. | Remove the setting and sign your packages. |
| `assets.dev_server_url is not permitted in production` | It points the site at a development server. | Remove it. |
| `plugins.ledger_key is not set: in production the publisher ledger must be authenticated` | A plugin is installed (in any state) and there is no ledger key. Anyone who can write to the database could plant a trusted publisher. The same message refuses installing the first plugin. A new site makes its own key; this one had plugins before, or its plugin directory cannot be written or lost the file `.ledger-key`. | Restore that file if there was one. Otherwise run `corlith plugin ledger-key generate` and set the result as `plugins.ledger_key`. Only if you accept the risk, set `plugins.allow_unauthenticated_ledger = true`. |
| `plugins.ledger_key must be at least 64 hexadecimal digits` | The key is too short or not hexadecimal. | Generate one with `corlith plugin ledger-key generate`. |
| `plugins.ledger_key is a throwaway key published for the end-to-end test stacks` | That key is public. | Generate a real one. |
| `mail.tls = "none" sends mail unencrypted` | Production refuses unencrypted mail. | Use `start_tls` or `implicit`, or set `mail.allow_plaintext = true` for a trusted private network. |
| `mail credentials are never sent over an unencrypted connection` | A username and password with `tls = "none"` to a host that is not this machine. | Use `start_tls` or `implicit`. |
| `accounts.registration = "open" needs a mail transport` | Sign-up cannot send confirmation links. | Set `mail.transport = "smtp"` and `mail.host`, or keep registration closed. |
| `mail.<key> is not a mail setting` | A misspelt key in `[mail]`. | Correct the key. |
| `storage.files_dir is inside assets.build_dir` (any environment) | Uploaded files would be served as static files, without any check. | Move the files directory outside the built frontend. The same applies to `media.temp_dir`. |
| `media: ...`, `media.local_root is not a setting`, `media.public_backend must be ...` (any environment) | `[media]` has a misspelt key, an invalid value, or names a backend that is not configured. | Correct the setting; the local directory is `storage.files_dir`. |
| `database.owner_url: SQLite has no database roles` or `must name the same database server type` | The role settings do not fit the database. | Remove `owner_url`, or point it at the same kind of server as `url`. |
| `ai.base_url uses plain http to a non-loopback host` and `ssr.url uses plain http ...` | Calls to a model or render service would be unencrypted. | Use https, or set the service's `allow_insecure_http`. Loopback addresses need nothing. |

Some problems cannot be found from the settings alone. The running site notices them and
reports them as warnings. A warning does not stop the site. It appears in the log once per
start, as a `warning:` line on `/healthz`, and on the admin dashboard:

- Requests arrive from a private or loopback address carrying `X-Forwarded-For` or `Forwarded`
  while `http.trusted_proxies` is empty. Name the proxy.
- `plugins.allow_unauthenticated_ledger` is set without a ledger key.
- A ledger key is waiting to be adopted. See [Authenticate the plugin ledger](#authenticate-the-plugin-ledger).
- No unused file is collected for now: a stored place cannot be read for the files it names, the text
  formats changed or the database's clock was set back and the items are being read again, or what was
  saved has not been read in full for a day. Every server shows this one, whichever ran the job. If
  the database is slow, `/healthz` shows the last answer it had, and says so if it got none since. Run `corlith db check-file-uses`.

## Run behind a reverse proxy

Corlith limits sign-in attempts, sign-up and reset requests, and mail per client address. If a
reverse proxy sits in front of the site and Corlith does not know it, every visitor appears to
come from the proxy. One visitor could then use up the limits for everyone. So production makes
you say how clients reach the server. The same goes for changes that are carried out after their
browser has left: 16 at once for one address, so behind a proxy that is missing from
`http.trusted_proxies` all visitors share 16 places, and one more is cut off halfway.

- **Clients connect directly** (no proxy, or a load balancer that keeps client addresses): set
  `http.behind_proxy = false`.
- **A reverse proxy is in front**: put its address or network in `http.trusted_proxies`, for
  example `["10.0.0.5"]` or `["10.0.3.0/24"]`. Then `X-Forwarded-For` is believed only when the
  request comes from one of those addresses. Corlith uses the right-most hop that is not itself
  a trusted proxy. Nobody else's `X-Forwarded-For` is ever believed.

The decision is needed on every bind address, including `0.0.0.0` (the container's default).
A proxy that adds no forwarding header, such as Docker's userland proxy or some TCP load
balancers, cannot be detected. If you set `behind_proxy = false` while such a proxy is in
front, all visitors share one address.

Rules for `http.trusted_proxies` entries:

- A range inside one internal block is accepted if it is a /16 (IPv4) or /56 (IPv6) or
  narrower; loopback is accepted at any width. The internal blocks are `127.0.0.0/8`,
  `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.0.0/16`, `::1/128`, `fc00::/7` and
  `fe80::/10`.
- A wider internal range is accepted only with `http.trust_wide_internal_proxy_ranges = true`.
  Everything inside a trusted range is trusted as a proxy: each host in it can choose the
  client address the site sees.
- A public range must be a /24 (IPv4) or /48 (IPv6) or narrower.
- A wider public range, up to a /8 (IPv4) or /16 (IPv6), is accepted only with
  `http.trust_public_proxy_ranges = true`.
- Anything wider is refused. `0.0.0.0/0` and `::/0` are always refused.

Configure the proxy to:

- End TLS and forward to `http.bind` (port 8080 in the image).
- Add the real client address to `X-Forwarded-For`.
- Pass the `Host` header and the original scheme through, so redirects and links match
  `app.base_url`.

Keep in mind that trusting a wide internal range such as `10.0.0.0/8` lets any host inside it
choose its own client address with the header. Name the narrowest range that covers your
proxies.

The container health check runs `corlith healthcheck`, which asks `GET /healthz` on
`http.bind` (a wildcard address means this machine) and succeeds only on a 200 answer. The
answer is `ok` when the database responds, followed by optional lines for the render service,
pending cache invalidations, connections to MySQL or MariaDB that this process closed under an
unfinished statement since it started (`database:`; see [Choose a database](#choose-a-database)),
password-reset requests waiting more than five minutes (`mail:`;
check that a worker process serves the `mail_resets` queue) and warnings. It is `503` with `database unavailable` otherwise.

Files visitors send with a package's form share 16 MiB of memory at a time, at most half of it for one
network. A few patient senders from several networks can keep that share busy, and other visitors' forms
with files are then told to come back; ordinary forms, accounts and the administration have room of
their own. To stop them, limit slow requests or those addresses in the reverse proxy.

## Set up mail

Mail is needed for password reset, for sign-up, and for people to confirm or change their own email
address (`/account/address`). The default `log` transport sends nothing: it only logs. With `log`, none
of these pages exist. The page for one's own address has no setting of its own: it exists wherever mail
is sent. Its links work for 24 hours, and its mail counts against the same limits per address and per
client as sign-up mail.

A typical SMTP set-up:

```toml
[mail]
transport = "smtp"
host = "smtp.example.com"
port = 587
tls = "start_tls"
username = "corlith"
password = "the smtp password"
from = "Example <no-reply@example.com>"

[accounts]
registration = "open"
password_reset = true
```

Then check it:

```sh
corlith mail test you@example.org
```

`mail test` sends a message straight through the configured transport, not through the queue,
so a failure is reported at once. With the `log` transport it tells you the message was only
logged.

Mail delivery is done by the workers of the `mail` queue, so make sure workers run (see
[Background workers](#background-workers)).

Stop or allow mail to an address:

```sh
corlith mail suppress someone@example.org
corlith mail unsuppress someone@example.org
corlith mail suppressions --limit 100
```

When the mail server cannot be reached, messages wait and are tried again. A link somebody asked for
(sign-up, password reset, confirming an address) is tried for three hours, at least every 15 minutes, so
after a shorter outage it arrives by itself, once, and works for its full time. If the account's password
or address changed meanwhile, nothing is sent and the job ends as cancelled, with the reason. After three
hours the job is dead and the person has to ask again.

A suppressed address is skipped, not sent to. The same list is on the Mail page of the admin.
Each change is audited. The site does not read bounce or complaint reports, so a bouncing
address is not suppressed for you.

Corlith does not sign mail with DKIM. Use a sending domain you control and set up SPF with
your mail provider.

## Background workers

Jobs send mail, remove expired sign-ups, run plugin maintenance and prune old data. Jobs live in
the application database, so several servers can share one queue.

By default `corlith serve` runs the workers and the scheduler (`jobs.workers = true`).

To run them in a separate process:

1. On the web server, set `jobs.workers = false`.
2. Run `corlith jobs work` with the same settings. It stops on Ctrl-C or SIGTERM. Running jobs
   get `jobs.shutdown_grace_secs` to finish, and the rest are handed back.

A server that is told to stop takes no new requests, answers those under way, gives changes whose
browser has left up to 20 seconds, and then running jobs their `jobs.shutdown_grace_secs`. Let your
process manager wait longer than both together, 90 seconds with the defaults, or it cuts
off what is still being written: `stop_grace_period: 90s` in Docker Compose (which waits only 10
seconds by itself), `docker stop --time 90`, `TimeoutStopSec=90` in a systemd unit,
`terminationGracePeriodSeconds: 90` in Kubernetes.

Look at and manage jobs:

```sh
corlith jobs list --state dead
corlith jobs show <JOB_ID>
corlith jobs retry <JOB_ID>
corlith jobs cancel <JOB_ID>
corlith jobs prune
```

The admin has a Jobs page for the same (permission `jobs.administer`), and a page for each job.
They say why each failed attempt failed. They never show a job's payload, and mail addresses are taken
out of what they say. An account mail, for example, says that the mail server refused it, but not whose
address it was. This finds addresses in the usual spellings, also encoded ones and `ann (at) example.com`.
It does not find one put into words, such as "mailbox ann.lee of example.com".

A job that you cancel while it runs stops at its server's next look, or ends as cancelled if it fails
or its server goes away. It does not run again unless you retry it. If it finishes its work first, it
has succeeded.

Plugins share the queue `packages` and take turns in it: a plugin with a thousand due jobs does not
hold up the others. Within one plugin, jobs go by priority, then by when they are due.

On a site without workers, `corlith jobs run-due` runs the jobs of Corlith and its modules first, mail
among them, and one job of a plugin after every three. So a plugin's job gets its turn even if every run
stops at its `--limit`.

### Pausing a queue

```sh
corlith jobs pause packages
corlith jobs resume packages
```

The Jobs page has the same buttons. Both ask you to confirm who you are, both are in the audit log
(`job.queue.pause`, `job.queue.resume`). Every server and every `corlith jobs work` obeys the next time
it looks for a job, which is within `jobs.poll_interval_ms`. Jobs that run go on to their end. The Jobs
page, `corlith doctor` and `corlith status` say which queues are paused.

A pause never holds back what security or the law needs:

| Queue | While it is paused |
|---|---|
| `packages` | All jobs of plugins wait, and their schedules. |
| `backups` | The scheduled backup waits. No backup is made until you resume. |
| `default` | Only this waits: making smaller versions of images, preparing them ahead, building the search index anew, and making addresses anew. Everything else runs on: ending old sessions and lent roles, publishing at a set time, deleting files, trimming logs. |
| `mail`, `mail_resets` | Cannot be paused. Password resets, confirmations of an address and security notices go through them. |
| `notifications` | Cannot be paused. Plugins learn here that an item or a person was deleted, so that they delete their part. |

Ending a session, blocking an account, revoking a token and erasing personal data do not wait for a
queue at all: they are done when you ask for them.

A schedule that came due during a pause runs at most once after it, however often it was missed. A plugin whose
jobs wait can queue only as many as its quota allows.

## Authenticate the plugin ledger

The publisher ledger records which signing key each plugin is pinned to, which keys are
revoked, and when a release was first seen. Without a key it is only as trustworthy as the
database. Anyone who can write to the database could add a pin for their own key. So in
production, with any plugin installed, you need a ledger key.

A new site makes one at its first start when `plugins.ledger_key` is not set, and keeps it in the
plugin directory as `.ledger-key`, readable by the server's account only. It does so only where that
directory plainly lasts as long as the site: the SQLite database lies in a folder above it, or uploaded
files are stored locally in the folder it is in. With another database and files in a bucket, or with
several servers that share no folder, set a key yourself, the same on every server; Browse says so too. Back that file up apart
from the database. The site never makes one once plugins or ledger entries exist, and never
replaces the file.

**If the file is lost or damaged,** the site starts and holds all plugins (their restrictions keep
denying); nothing is recorded meanwhile. Put the file back and restart: everything runs as before. Without
a copy, move a damaged file away, run `corlith plugin ledger-key generate --file`, restart, and decide on each
entry with `corlith plugin ledger-adopt` (below): a new key vouches for nothing the old one had vouched for.
`corlith restore` makes the file too, on a server without a key, when nothing vouches for the record
in the backup ([below](#restore)).
**When you move a site,** take the whole plugin directory with the database.
 A key in the settings goes before the
file. To keep the key further away from the site's data, copy the file's content into
`CORLITH_PLUGINS__LEDGER_KEY` and remove the file: the key must stay the same.

For a site from before that, make a key yourself:

```sh
corlith plugin ledger-key generate
```

Set the printed value as `plugins.ledger_key` (or `CORLITH_PLUGINS__LEDGER_KEY`). It is shown
once and stored nowhere. Keep it in the settings file or the environment, never in the
database.

The first start with a key adopts the existing ledger once, through the authority gate, and
writes an audit record (`plugin.ledger_key.adopt`). From then on every entry carries a keyed
signature, and an entry written straight into the database is not trusted.

The ledger is adopted on its own only when it is exactly the head last exported to the file
`.ledger-head` in the plugin directory, and was never signed with another key. If there are entries beyond that head, the key is not
adopted. The site still starts and shows a warning. The plugins whose publisher facts depend
on the ledger are held, and their restrictions keep denying. To resolve it:

1. Run `corlith plugin ledger-adopt` with no options. It lists the extra entries with their
   hashes.
2. Decide on every one. Run it again with `--accept <hash>` or `--reject <hash>` for each.
   A rejected entry stays in the ledger but is never trusted.

If the ledger is reported as tampered with while a key is set, plugins are held. Find out who
wrote to the database (the audit log and `.ledger-head` help), restore the ledger from a backup
if you can, and review each held plugin in the admin: disable it, uninstall it, or recover it.

A key put in the place of another is never adopted on its own: `corlith plugin ledger-adopt` then
asks about every entry, and what was rejected before stays rejected. So put the old key back if
you have it. Keep a
copy with your backups, apart from the database backups.

## Harden the database role

By default Corlith uses one database account for everything. That account can change or
delete audit records and ledger entries. On Postgres, MySQL and MariaDB you can instead run
the site as a role that cannot.

1. Point `database.url` at the schema owner's account, with `owner_url` unset.
2. Run:

   ```sh
   printf '%s\n' 'the runtime role password' | corlith db harden --role corlith_app --password-stdin
   ```

   `db harden` applies pending migrations, creates the role (or sets its password), and grants
   it what it needs. The role reads and writes the application's tables, but cannot change or
   delete audit records or ledger entries, truncate, or change the schema.
3. Change the settings so the site runs as the role:

   ```toml
   [database]
   url = "postgres://corlith_app:the-runtime-role-password@db/corlith"
   owner_url = "postgres://owner:owner-password@db/corlith"
   runtime_role = "corlith_app"
   ```

With these set, migrations run on `owner_url`, and the role's privileges are granted again
after every migration run, so new tables are covered.

SQLite has no roles, so there is no equivalent. Whoever can open the database file can change
anything in it. The audit chain and the append-only checks still help you detect changes.

`corlith audit verify` recomputes the audit log's hash chain. It fails if a record was changed,
removed from the middle, or added outside the chain, and it prints the head. Note the head
somewhere outside the database, so you can later detect a rewrite of the whole log.

Content saves are recorded as revisions, not in the audit log. Each revision records who made
it (the kind of actor, the API token's id, the front, the tool) and the database's time, and
each item's revisions form a hash chain of their own, in the order of each revision's place in
it (never a server's clock). `corlith audit verify --content` checks every item's chain as well
and lists each break by item and revision. It also names every `content import` that has no
record of its end (cut short, or still running), and fails when the revisions an import wrote no
longer give the digest its record carries. The chain is not keyed: someone who can write the
database can rewrite a history and recompute its hashes, or cut its newest revisions. What
catches that is the audit log, which the check compares each chain with:

- deleting an item, and the trim of an account card's old revisions, record the item, how many
  revisions went and the newest one's hash (`content.delete`, `content.revisions.trim`), for
  every deletion whoever makes it;
- publishing or unpublishing an item other than by a stage move records the revision and its
  hash (`content.publish`, `content.unpublish`), whoever saves it;
- every day, and at the first start of a release that does it, every item's newest revision and
  its hash are recorded (`content.heads`, with the rows in `content_heads`); the first such record
  is the baseline of revisions written before the chain existed.

These records are written in the change's own transaction (the table `content_records`) and
carried into the audit log within a minute by the server, so a client that goes away or a crash
after the change loses none; the check counts one still waiting as recorded while it is young,
and fails when one has waited longer than ten minutes (`corlith db check-paths` lists it too). A
waiting record of an action this release does not know (written by a newer release, during a
rolling upgrade or after a rollback) is left waiting for a release that knows it: it holds up
nothing, and once it has waited ten minutes the check fails on it until that release carries it.
When no such release will come (a rollback you keep, or a row written into the database by hand),
carry it yourself: `corlith audit carry-unknown <ROW>` (the row's id is listed by
`corlith db check-paths`) shows what the record says; with `--yes` it is recorded as a
`content.record_invalid` record made by you, with what it said, marked unverified, and removed;
the check then no longer fails on it. A record younger than ten minutes is refused (a newer
release running beside this one may still carry it), and so is one too long to be carried whole,
unless you add `--cut`: what is cut is lost, so copy the row first if you need it.
A waiting record whose author cannot be read is carried as a `content.record_invalid` record that
keeps what the row said (its summary and author, bounded and marked as unverified) rather than
holding up the others. Every heads record is checked, not only the latest, and a trim excuses
only the card revisions it lists.

**What someone who can write the database can still forge.** Waiting records are not signed: the
server carries a well-formed row of `content_records` into the audit log within a minute, naming
whoever the row says made the change, and from then on it is part of the log. Through that table
such a person can (a) record a deletion of any item that never happened, so the item's later
disappearance is excused and an account is named for it; (b) give that deletion record a hash of
their choosing, from which a present item's history may then start, so the front of its history
can be cut wherever no heads record and no publication names the revisions cut; (c) record a trim
of an account card listing any of its revisions, which excuses every anchor of the card naming
them. The audit chain itself has no key either, so the same person could append to it directly:
this is no new power, but the content check is no defence against someone with write access to
the database — only the audit head you note outside the database is. **What the check cannot see:** revisions saved after the last
record that names their item — its last publication or unpublication, or the last daily heads
record — can be rewritten with recomputed hashes, or removed from the end of the history, without
a break until a record names them; the next daily heads record then records the head as it finds
it. A revision any record has named stays checked for good. Keep the audit head you noted outside
the database: a rewrite of the audit log itself is seen only against it.

Verify the chain with the release that wrote it, or a newer one. Each record names the form its
hash was computed in. A release that meets a form it does not know fails at that record: the
record was changed, or a newer release wrote it, and it cannot vouch for it. It still checks the
records after it. It lists any migrations the database's ledger names that it does not know, but
it does not conclude anything from them: whoever can rewrite records can add ledger rows too. To
tell an upgrade from tampering, compare the last verified head it prints with the head you noted
outside the database, and check which releases you deployed. A release from before the form was
recorded reports such a record as changed. Forms never go back: after a record in the newest
form, a record in an older one is a failure (an older release appended it after a newer one — a
rollback, or an instance left behind — or someone rewrote it).

Such a break is permanent. Every later `corlith audit verify` fails at that record, the admin's
**Audit log** page shows the chain broken, and verification stops there: records written after
it are not checked by this release again. There is no way yet to note that a break was examined
and accepted (an "acknowledged break" record is an open item in
[docs/ROADMAP.md](../ROADMAP.md)), so after one honest rollback the check can no longer tell you
anything new. Avoid it: see [Upgrade](#upgrade).

## Two-step sign-in

Accounts can add an authenticator app as a second sign-in step, and roles can require it (see
the [site-builder guide](site-builders.md#two-step-sign-in)). Nothing needs configuring. What
an operator should know:

- **Lock-out recovery.** When someone has lost both their phone and their recovery codes, and no
  administrator with the reset permission can sign in, run
  `corlith user two-step-reset <USERNAME>` on the server. It is audited as the command-line
  operator.
- **Enrolment codes.** An account a role requires two-step sign-in of sets up its first
  authenticator only after an enrolment code: Corlith mails one to its confirmed address when
  mail is configured. Without mail (or for an account without a confirmed address), give the
  person a code from their page under **People**, or from
  `corlith user two-step-enrolment-code <USERNAME>` (shown once, works once, for 24 hours). After a reset of someone a role requires it of, they need one too.
- **Clocks.** Codes change every 30 seconds and one step either side is accepted, so the
  server's clock must be right within about 30 seconds: run NTP (or your platform's time sync).
- **Secrets at rest.** Authenticator secrets are stored encrypted (AES-256-GCM, each bound to
  its account) under a per-site key that Corlith makes on first use and keeps in the database's
  key/value store (namespace `auth`, like the API token key). Encryption therefore protects
  copies of the two-step tables alone (an export, a log, a partial dump), not a full copy of the
  database: protect database backups as you would the accounts themselves. Recovery codes are
  stored only as keyed digests.
- **Backups.** `corlith restore` puts back secrets and site key together. If you restore by other
  means, restore the database as a whole: secrets sealed under one site key do not open under
  another, so mixing tables from different backups locks those accounts out (reset them with the
  command above).
- **A damaged key.** Corlith never replaces a stored site key it cannot read (a truncated
  restore, a manual change): two-step sign-in (or the web API's tokens) stops with an error
  naming the key, so nothing is lost silently. Restore the key from a backup, or replace it with
  `corlith db site-key-reset --key two-step --yes` (every authenticator, recovery code and
  enrolment code is removed; members of roles that require two-step sign-in enrol again), `--key
  api-token` (every API token is revoked), `--key listing-continuation` (links to later
  listing pages stop working) or `--key plugin-secrets` (every secret setting of every plugin is
  removed and must be entered again). Each is audited.
- **Proxies.** Wrong codes are limited per client address and network like passwords, so set
  `http.trusted_proxies` correctly (see `[http]`).

## Backups

> Written, awaiting independent verification.

`corlith backup create` writes the whole site to one file, while it runs:

```sh
corlith backup create /backups/site-2026-12-23.corlith
corlith backup verify /backups/site-2026-12-23.corlith
```

The file does not depend on the database: a backup of a PostgreSQL site restores into MySQL,
MariaDB or SQLite, and the other way round. No dump program is needed. The commands are in the
[command reference](command-line.md#corlith-backup).

### The key

Set a key, or whoever has the file has the site:

```sh
openssl rand -hex 32    # at least 64 hexadecimal digits
```

Put it in `backup.key` (`CORLITH_BACKUP__KEY`), or in a file named with `--key-file`. Backups are
then encrypted with AES-256-GCM, and one that was changed, cut short or put together from others
does not open. **Keep a copy of the key somewhere else than the backups and the server.** Without
it an encrypted backup is lost. To change the key, set another one; keep the old one for as long as
you keep backups made with it.

Without a key a backup is written as it is, and the command says so. Damage is still found, but
nothing proves who wrote the file. With a key set, a file that is not encrypted is refused unless
you add `--unencrypted`.

The key opens every backup made with it. Let only the server's own account read the file it is in,
whether that is the settings file or one named with `--key-file`: the commands read it whatever
its permissions are, and do not warn.

### What is in a backup

| Part | Notes |
|---|---|
| The database | Every table of Corlith and of what plugins keep, as of one moment. Tables of your own in the same database are not in it; the command names them. |
| Uploaded files | From `storage.files_dir` and the bucket of `[media.s3]`, whichever the site uses. Sizes of images made from them are made again when they are asked for. |
| Installed plugins | Their packages, the keys revoked at run time (`.revoked-keys`) and the head of the ledger (`.ledger-head`). |
| A manifest | Format, Corlith's version, the time, the migrations applied, each table with its columns, number of rows and digest, the sum of the files, and a few settings for you to read (addresses and directories, never a secret). |

Left out, because the site makes them anew: sessions, links sent by mail that work once (a
password reset, a confirmation), codes to set up two-step sign-in, counters of failed sign-ins and
of mail, caches and the search index. The manifest names these tables.

**Secrets.** A backup holds password hashes, the digests of API tokens, two-step secrets, secret
settings of plugins, and the per-site keys the last two are sealed with (they are in the database).
Treat it as you would the accounts. It never holds keys and passwords of the server's configuration:
`backup.key`, `plugins.ledger_key` or the file `.ledger-key`, the database's, mail server's or
bucket's passwords, `ai.api_key` and the keys in `[ai.providers]`. Keep those yourself, and with them:

| What | Where | Why |
|---|---|---|
| The settings file and environment | `corlith.toml`, `CORLITH_…` | They are not in a backup. |
| The ledger key | `plugins.ledger_key`, or `.ledger-key` in the plugin directory | Without it the plugins of a restored site are held. |
| The audit head | printed by `corlith audit verify` | Lets you detect a rewrite of the whole audit log. |

**Files that change meanwhile.** The database is read first, as of one moment, and then the files its
rows name. A file uploaded after that moment is not in the backup, and neither is its row. A file
deleted between the two is in the database's part but not among the files: the manifest counts and
names it as missing, and so does the command. A file that was missing before is named in the same
way. Do not install, upgrade or remove plugins during a backup: their packages are read last.

A backup keeps what is erased from the site later, a person's data and files too. Delete backups
after a time you can answer for, and after restoring one, erase again what was erased since.

`backup create` does not apply migrations, so it can be run with a new release before the upgrade.
It is recorded in the audit log, with the digest it printed. It stops at a row that is longer than
256 MiB or would take more than about 512 MiB of memory, and names the row's table and key. No content
gets there with the default `api.max_body_bytes`; raise that to 16 MiB or more and a document of very
many short values can. While migrations are pending it is not,
and it says so.

### Backups on a schedule

The site can make its backups itself. Off until you say when and where:

```toml
[backup]
key = "..."               # or CORLITH_BACKUP__KEY

[backup.schedule]
when = "0 3 * * *"
time_zone = "Europe/Paris"
dir = "/srv/corlith-backups"
keep = 14
```

- **The directory** must exist: it is never made, so a disk that is not mounted is a failure you see
  and not a full system disk. The server's account must be able to write to it. It may not be inside
  `assets.build_dir`, `storage.files_dir` or `plugins.dir`, nor below a directory with a name web
  servers use (`public`, `www`, `htdocs` and the like). Corlith cannot see what else your web server
  serves: choose a place it does not. Best is another disk or machine; a backup beside the site is lost
  with it.
- **A bucket** instead: set `[backup.schedule.bucket]`. It may not be the one of `[media.s3]`, and must
  not be readable by the public, which Corlith cannot check. Give the key the right to read, write and
  delete there and nothing else, and let a lifecycle rule abort incomplete uploads. While a backup is
  made it is on this server's disk: in the directory `backup-work` beside `storage.files_dir`, or in
  `work_dir`. That directory is held to the rules of `dir` above. If the files directory is itself below a
  directory a web server may serve, the site does not start until you set `work_dir` to a place that is
  not. A backup whose run is stopped after it was sent is taken out of the bucket again; when the bucket
  does not answer just then, the next run finds it and counts it.
- **Each backup is read back** before it gets its name, and only then counts. Until then it is in a
  directory `.corlith-backup-…` beside the others, which the next run clears away should the server stop.
- **Old ones are deleted** only after a new one succeeded, and only those this schedule made: it keeps a
  record of each, and deletes a file only if its contents are still what was written (in a bucket: its
  size, beginning and end). Backups you made yourself, files that were changed, links, and whatever else
  is there stay. So do the ones made before you changed `dir` or `bucket`, or restored the site: delete
  those yourself.
- **None is made** in a preview, in maintenance mode, or while `corlith restore` runs on the same server;
  one that is due is made afterwards. A backup that maintenance or a restart of the server stopped after
  its file was written takes that file away again if it can within twenty seconds. A large one often
  cannot: then the next attempt finds the file, counts it as the backup that was due, and writes no
  second one.
- **A failure** is tried again twice. Then administrators are told by mail, once a day at most. The
  dashboard, `corlith status` and `corlith doctor` say when the last good one was made, what went wrong,
  and when none was made although it was due. They also say when backups are **not encrypted**, all or some
  of those kept: set `backup.key`, and the unencrypted ones go as new ones take their place.
- **An administrator can turn the mail off** for their own account, on the dashboard. If every
  administrator that mail reaches turned it off, all of them are mailed again, and the dashboard says so.
- **Every run is on record.** The dashboard, for whoever may see the site's status (while a schedule is
  set up), and `corlith backup list` show the newest 100: when, what became of each, how large, whether encrypted, asked for or
  scheduled, where, and why one is not kept. A run that made no backup is forgotten after 90 days.
- **Do not start a second server on a raw copy of the database** with the same `dir` or bucket: the copy
  has the records too, and would delete the first one's backups by its own count. `corlith restore` and
  `corlith preview` leave the records out.

**To make one now**, an administrator presses *Back up now* on the dashboard and confirms who they are,
or the operator runs `corlith backup now`. It is the scheduled backup with the same settings and place,
made however lately the last one was, and it takes the place of no scheduled one: those asked for are counted towards `keep` by themselves. It is refused while
one is being written or one that was asked for waits, and it is in the audit log (`backup.start`).

Backups are made by the [background workers](#background-workers), in a queue of their own (`backups`):
one at a time, however many servers there are, and no other job waits for them. With several, each must see the directory at the same path. Try a restore now and
then: a backup nobody restored is a hope.

### Restore

Set up the server with its settings (any of the four databases), do not start it, and run:

```sh
corlith restore /backups/site-2026-12-23.corlith
```

- **Stop the server and its workers first**, all of them. Nothing stops a running server from
  writing to the database that is being replaced.
- The site must be empty: no accounts, content, files, plugins or audit records of anybody but the
  site itself. A site whose server was started once and not used is empty. `--replace` restores into
  a site in use and **deletes all it has**; make a backup of it first. Files only the replaced site
  had stay in its storage.
- **It says first what it puts in place**: the day the backup was made, the release, and whether it
  is a copy without personal data. Such a copy does not replace a site in use unless you add
  `--sanitised` to `--replace`.
- Everything is checked before anything is written: every digest, every row against the tables of
  this release, every path. The release must know all migrations of the backup, so it is the one
  that made it or a later one. Later migrations are applied after the restore.
- If it fails, it says what it leaves. The files it added are removed. On PostgreSQL and SQLite the
  database is written in one transaction and is as it was. MySQL and MariaDB cannot undo making
  tables: once that began, the tables are empty after a failure, and you run the restore again.
- Files and plugins that were there are replaced last, after the database. If that fails, the site
  is already the restored one, and the command names what is not in its place and says that the
  restore is not finished. **Correct what stopped it, and run the same restore again with
  `--replace`.** Until then the plugins that were replaced are kept in a directory `.replaced-…` in
  the plugin directory, and those still to come in `.restore-…`; the next restore removes both.
- A backup that says it becomes more than a hundred times as large as its file (and more than 1 GiB)
  is refused, because a small file made to do harm can fill the disk. `--any-size` restores it all
  the same. The command does not compare the size with the free space: `corlith backup show` tells
  you how many bytes the files and plugins take.
- Files go into the storage they were in (`local` or `s3`). If that is not configured here,
  `--files-to local` puts them all into another one.
- With `database.owner_url` set, the restore uses that account.

What does not come back as it was:

| | After a restore | Otherwise |
|---|---|---|
| Sessions | Everybody has to sign in again. | |
| Links sent by mail that work once | They do not work; people ask for new ones. | |
| Passwords, two-step sign-in | As in the backup. | |
| API tokens | All revoked: one may have been revoked after the backup because it leaked. | `--keep-api-tokens` |
| Jobs that waited or ran | Cancelled, mail among them: most were done after the backup was made. `corlith jobs retry` runs one. | `--keep-jobs` |
| Revoked publisher keys | Those of the backup and those of the server. | |

**Maintenance mode** is part of the site, so a backup and a copy for development hold it as it was,
and it comes back that way: a backup made during maintenance restores a site that is still in it.
Run `corlith maintenance status`, and `corlith maintenance off` if you do not want it. Making a backup
or restoring one turns it neither on nor off, and `corlith restore` asks you to stop the server
anyway. A backup made while `corlith deploy` ran also says that a deploy runs; the next one then
needs `--take-over`. The one-time steps a site has done are in the backup too: after you go back,
the next deploy does again those that were done since.

If the connection to the database is lost in the very last step, it is not known whether the backup is
in. The restore then says so. It leaves the files and the ledger key it added, and names the key. The
plugins of the backup are not in place, and the database may expect them: **do not start the server, and
stop it if it runs**, until you have run the restore again with `--replace` and it ended well. After
[`corlith sync`](#copying-one-environment-to-another) the copy is gone, so there you run the sync again, or go back with the
command it printed.

The audit log is restored with its chain, so `corlith audit verify` still holds, and the restore is
its next record. A head you wrote down after the backup was made is not in it any more.

If the old site had a ledger key, its plugins need it: set the old site's `plugins.ledger_key`, or put
its `.ledger-key` in the plugin directory. Until then they are held (unless
`plugins.allow_unauthenticated_ledger` is set).

**The record of trusted publishers.** If the old site had no ledger key, what happens depends on
whether this server's own `backup.key` opens the backup. Set the old site's key there when you move a
site.

- **It does.** The `.ledger-head` in the backup vouches for the record. A server with a ledger key
  takes the record over that far; one without runs on it as the old site did, and in production asks
  for a key first.
- **It does not**: the backup is not encrypted, or only a key named with `--key-file` opens it.
  Whoever wrote the file could have written the record and its head, so the head is not taken. The
  plugins are held, the restore says so, and you decide with
  [`corlith plugin ledger-adopt`](command-line.md#plugins) on each entry. A server without a ledger
  key would hold nothing, so the restore makes one, `.ledger-key` in the plugin directory: keep a
  copy of it apart from the database, and if several servers do not share that directory, set its
  content as `plugins.ledger_key` on all of them.

A copy made by `corlith backup sanitise` is judged by the backup it was made from: only from one that
the site's own key opened does it take the head along.

### A copy for development

```sh
corlith backup sanitise /backups/site-2026-12-23.corlith --out dev.corlith
```

This writes a second file without personal data. It is not encrypted unless you name a key for it
with `--out-key-file`. Nothing proves who wrote one that is not encrypted, so its plugins are held
where you restore it until you decide ([above](#restore)), unless that server's own ledger key wrote
the record of them.

- Accounts stay, with their roles, as `user-…` with an address that reaches nobody and a password
  nobody knows. Make yourself an account after restoring (`corlith user create`).
- Gone: sign-in secrets, API tokens, the audit log, operational events, account cards, jobs, mail
  and its lists, everything plugins keep (records, messages, uploads, connections, links) and their
  settings, drafts being edited, the site's own keys.
- Mail addresses in what is left, content and settings, are replaced where they are written with
  `@` or, in links, `%40`. One written in another way (`&#64;`, "ann at example.org") stays.
- Only files that are public and used by content keep their bytes. The others are left out, and
  their names too.
- A table this release does not know is emptied and named.

**What it cannot do:** recognise a name, a telephone number or a face. What people wrote into content,
unpublished items and old revisions too, stays, and so do the pictures in it. If content of your
site is about people, do not pass the copy on without looking at it.

In the image, `/app/storage` is a volume and holds the SQLite database, the plugin directory
and the files directory. Write backups somewhere else, and copy them to another machine.

Several servers must share one plugin directory today (a shared volume), because package files
are on the local disk. This is listed as an open item in [docs/ROADMAP.md](../ROADMAP.md).

You can also export the site's configuration (content types, fields, site name, plugin
settings) as YAML files:

```sh
corlith config export ./config-backup
```

That is a good record of your structure, but it does not contain content, accounts or plugins.

## Several environments

> Written, awaiting independent verification.

Name the places your site runs at, and run any `corlith` command there from your own machine:

```sh
corlith @staging status
corlith sync @production @local
```

### The file of targets

`corlith.targets.yml` stands beside `corlith.toml` and can go into your repository:

```yaml
targets:
  production:
    kind: ssh
    host: www.example.org
    user: deploy            # optional, as is `port`
    path: /srv/site         # where its corlith.toml is; a relative path begins in the home directory
    production: true
  staging:
    kind: container
    container: corlith-staging
    runtime: docker         # or podman; docker unless you say
    host: test.example.org  # optional: the container is on this server
    production: false
  copy:
    kind: local
    path: ../copy
    production: false
```

- `local` is always the site here. It needs no entry.
- `production` has to be there. It decides what you are asked before a command runs.
- **No secrets go into it.** Keys, passwords, jump hosts and everything else about the connection are
  those of your `ssh` (`~/.ssh/config`, your agent) and your `docker` or `podman`.
- At the target, `corlith` must be on the `PATH` of the account, and its login shell one that reads
  what `sh` reads (`bash`, `dash`, `zsh`, `ksh`). Settings that only your service manager sets as
  `CORLITH_…` variables are not there for a command run with `ssh`: put them into the target's
  `corlith.toml`. For a `local` target the `CORLITH_…` variables of your own shell are left out.

`corlith targets` lists them. `corlith targets --check` connects to each and says which site answers.

**What such a file can do.** It says where a command goes, so take it as seriously as the rest of a
repository that is not yours. Read it, or run `corlith targets`, before you use its names: somebody
who may change it can point `@staging` at a server of their own, which then gets what you send there
(the input of `--password-stdin`, say), and shows you what it likes. `ssh` asks you about a server it
does not know. The file cannot start another program, pass options to `ssh`, turn off the check of host
keys, or lend your `ssh` agent to the server: `corlith` starts `ssh` with `-a -x`.

### Commands at a target

`corlith @staging <command>` runs the command there, with its arguments, input, output, colours and exit
status. File names in it are the target's. In PowerShell, where `@staging` means something else, write
`--target staging` (or `'@staging'`).

At a target with `production: true`, a command that cannot be undone, or that changes who may do what or
what may run, asks you to type the target's name. `--yes` does not answer that, because it is
in scripts and in your shell's history from the last time you did the same to staging. Say
`--yes=production` instead:

```sh
corlith @production user delete bob --yes=production
```

If the file says `production: false` and the site there says of itself that it is production
(`app.environment`), it refuses such a command, does nothing, and says so. Correct the file, or give the
name. A site of an earlier version does not know this question and refuses every such command: upgrade
it first, or give the name.

### Copying one environment to another

```sh
corlith sync @production @local
corlith sync @production @staging --yes --while-running
```

`sync` puts a copy of the first site in place of the second: database, uploaded files and plugins.
Both must run the same version of Corlith, or the second a later one. The databases may be of different
kinds.

- **From production, personal data is taken out first**, at the production server, as `corlith backup
  sanitise` does; [what stays in](#a-copy-for-development) is the same. That is so when
  the file says `production: true` and also when the site itself does (`app.environment`).
  `--with-personal-data` copies it as it is, after asking for the name of the source. For a source that is not
  production, `--sanitise` takes personal data out.
- **Never into production by mistake.** A destination that is production, by the file or by its own
  `app.environment`, is refused unless you add `--into-production` and type its name
  (`--yes=<name>` in a script). A staging server that runs in production mode needs it too.
- **Stop the destination's server first.** `sync` refuses while something listens on its `http.bind`. A
  container ends with its server, so there use `--while-running` and restart the container
  right after: until then it answers from what it remembers.
- **What the destination has is backed up first**, to `sync/before-<time>.corlith` beside its
  `storage.files_dir`, encrypted if it has a `backup.key`. The command prints the `corlith
  restore` that puts it back. They hold everything the site had, so once a copy is in place only the
  newest three that `sync` made there are kept, and the output names those it removed.
  `--keep-backups` keeps all. A file you put there, or changed, is never removed; nor are those made by a
  version before this one.
- **If it is stopped or the connection breaks** before the copy has wholly arrived, the destination is as it
  was. After that the destination finishes by itself, also when you press Ctrl-C or the connection
  is gone. What a failed restore leaves is as described [above](#restore): run the sync again, or go back
  with the printed command.
- **The copies made on the way** are in the same directory, open only to the site's own account, and
  are removed at the end. One left by a process that was killed is removed by the next `sync`. The
  source needs room for two copies of the site for a while, the destination for two (its
  backup and the copy). Your own machine keeps none.
- **What the source says it sends is not believed**: more than 64 GiB, or so much that less than 1 GiB
  of the destination's disk would stay free, is refused before the first byte is kept. `--any-size`
  takes it.
- **Plugins** come along, but a copy proves nothing about who published them: `corlith plugin list` may show them as
  held until you run `corlith plugin ledger-adopt`, as after [restoring](#restore) a backup that is
  not your own. That is so after every `sync`. Going back holds the destination's own plugins
  too if it has no `backup.key`: nothing vouches for them in a backup that is not encrypted.
- Files in a bucket go into one the destination has, or with `--files-to local` into its directory.

Two names for the same server are not noticed: `sync` compares what the file says, and the paths here.

## Upgrade

For a downloaded release, step by step: [Installing](installing.md#upgrade).

To upgrade:

1. Back up with `corlith backup create`, and check the file with `corlith backup verify`. There is no
   downgrade: this file is the way back, with the release that made it.
2. Stop every server and worker on the older version (see the notes for why), and build or fetch
   the new image.
3. Run `corlith deploy` with the new version (with the directory of your configuration files, if
   you keep them: `corlith deploy ./config`). It turns maintenance mode on, applies the database
   migrations, imports the configuration, runs the one-time steps of the new version, clears and
   warms the caches, and turns maintenance mode off. If a step fails, it stops there and
   maintenance mode stays on: put it right and run it again. See the
   [command-line reference](command-line.md#corlith-deploy). If it warns that it kept documents
   your files do not have, export the configuration again with `corlith config export ./config`.
4. Start the servers and workers.
5. Run `corlith doctor`: it exits with a non-zero status if something is wrong.

To look at the site yourself before visitors do, run `corlith deploy --keep-maintenance`, start the
servers, sign in as an administrator, and then run `corlith maintenance off`.

`corlith serve` still applies pending migrations and installs new modules before it listens, and
`corlith migrate` does it without starting the server; neither runs one-time steps nor turns on
maintenance mode. Most other commands also migrate when they start.

Notes:

- Released migrations are never changed, so you can upgrade forward. There is no downgrade.
- **Never let two releases write to one database at once, and do not roll back past a release
  that changed the audit log's hash form** (the third form, written by every release from the
  one that recorded token and front in the chain on). An older release appending to the log
  after a newer one breaks the audit chain at its first record, and that break stays: every
  later `corlith audit verify` fails there and checks nothing after it (see
  [Harden the database role](#harden-the-database-role)). Stop every server and worker on the
  old release before the new one starts, and after a rollback expect the audit check to fail
  for good from that point.
- Before a release exists, the project may change a migration. The roadmap notes that a database
  created before the `pending` account status was folded into the first auth migration must be
  recreated. Do not keep data you cannot lose on a pre-release build.
- With several servers on one database, start one first so the migration runs once, then roll
  out the rest. Migrations take a lock, so two servers starting together wait for each other.
- **Stop every server and worker on the older version before starting the new one** — do not
  roll a release out while older servers keep running. Which stored files are in use is
  recorded by each save; a newer release may record more than an older one, and a server on
  the older release saves without recording it. Until the new release has recorded the site,
  an older server also still deletes files that only the new release would find in use. If one
  did run beside the new release, stop it and run `corlith db record-file-uses` at once: it reads
  everything stored again, but does not bring back a file already deleted. A release from before
  file uses were recorded at all also deletes files that only text, configuration or other places
  name, and nothing stored can stop a server of it that is already running. After the upgrade,
  `corlith db check-file-uses` says whether the record is this release's (the first
  collection run, or `corlith db record-file-uses`, makes it so); a server on older code than
  the record collects nothing. After rolling back to an older release (every server and worker
  on it), `corlith db record-file-uses --as-this-version --yes` marks the record for the older
  code so it collects again — files only the newer release knew to be named may then be
  collected, so do it only once no newer server runs. The same check lists places whose files
  could not be read (nothing is collected until they can) and stored copies of deleted files
  storage keeps refusing to remove.
- **After an upgrade that raises the record's version, the first collection run reads everything
  stored once.** The job has the time limit of every job (`jobs.timeout_secs`, five minutes). On a
  large site it goes on at its next run where it was stopped, and nothing is collected until it is
  done; to have it done at once, run `corlith db record-file-uses`, which has no limit (and reads
  everything from the start). A development build from before version 4 that marked its site 3 is
  covered as well: its items are read again. Version 5 adds what plugins keep: their records and
  the files they saved.
- **An upgrade to the release that finds late saves by the database's clock** adds an index to the
  table of revisions (`entity_revisions_recorded`). On a site with very many revisions this takes a
  while, and on PostgreSQL saves wait for it. The release in which plugins keep records does the
  same for the table of those (`plugin_records_version_idx`).
- **After a change of the text formats** the next collection run first reads every item with
  formatted text again, because the format decides which addresses a text shows. That is a change of
  a format's rules (not of its label), a format added or removed, also one no item uses, and an
  upgrade that changes how text is rendered. Nothing is collected until the reading is done. The
  dashboard and `/healthz` of every server show a warning
  meanwhile, and `corlith db check-file-uses` says so. A reading that takes longer than the job may
  goes on at the next hourly run; `corlith db record-file-uses` does it at once. An address that
  only the format puts together (say, one with a stray `</b>` in the middle) keeps its file only
  while the format shows it: its file is collected after the grace period (`media.gc_grace_secs`),
  and does not come back when the format is widened later.
- **Every collection run reads the saves of about the last two hours again**, in short transactions,
  also when nothing changed, and what plugins wrote to their records since the last run. After a large import or a bulk edit that can take several runs; each
  goes on where the last was stopped. If no run gets to the end of it, no file is collected, and a
  warning says so once that has lasted a day. If a stored place cannot be read, it says that:
  repair it first. Otherwise more is saved than the runs read in their time: raise
  `jobs.timeout_secs`.
- **What the readings cost.** They are made of short transactions, so that a save never waits long,
  and that takes longer than one large one would: on SQLite each transaction is followed by a pause
  as long as itself. A first recording, and the reading after a change of the text formats, therefore
  take longer than in earlier releases. The hourly run costs little unless much was saved: in a build
  without optimisation, 20,000 saved versions without formatted text took it 5 to 15 seconds, and
  4,000 with a line of formatted text 5 seconds to a minute, depending on the database.
- **If the database's clock is set back** and is still behind the moment the last collection run began
  when the next one begins, that run reads every item with formatted text again, as after a change of
  the text formats. A clock put right before then is not noticed. Keep the clock of the
  database server right: after a jump of more than an hour, in either direction, a save made around
  it can in rare cases be missed.
- **A place that cannot be read** for the files it names stops the collection of files until it can.
  `corlith db check-file-uses` lists the first 20, and the log says why each failed. A run lists what
  it finds at once and ends soon after the first, so on a large site more may appear once those are
  repaired; `corlith db record-file-uses` looks at every place in one go.
- **Before rolling back to an earlier release, or running one beside this one,** wait until
  `corlith db check-file-uses` prints `outstanding: 0 hold(s) of writes, 0 removal(s) not
  settled, 0 upload(s) not stored`. Stop new uploads first (for example, stop every server but
  one and let it go quiet): the job settles removals within about two hours of their last
  attempt. An earlier release does not know this release's removal claims, last passes or
  uploads in flight: it may overwrite a removal's claim with a write (and lose that write's
  bytes), and it lists a row whose bytes are still in flight as a file, so a save may name it.
  A release from before holds were recorded (media migration `0003_holds`) deletes the original
  of an upload still being written once its hold's lease time passes, while its row stays.
  Removals it does not finish (the last pass) stay recorded, and this release finishes them
  when it runs again.
- Plugins upgrade on their own under the rules of `plugins.install_gate` and
  `[plugins.release_age]`. Upgrades that need review wait for an administrator. See the
  [site builders guide](site-builders.md#install-and-review-plugins).

## Where to go next

- Writing a plugin: [docs/plugins/authoring.md](../plugins/authoring.md).
- Every command: [command-line.md](command-line.md).
- What is planned: [docs/ROADMAP.md](../ROADMAP.md).
- Security reports and the plugin trust model: [SECURITY.md](../../SECURITY.md).
