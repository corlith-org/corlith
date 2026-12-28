# Running from source and configuration notes

These are the detailed notes that used to live in the project README: running Corlith from
source, the Docker options, the test commands, and the reasoning behind the main settings.
The [self-hosting guide](self-hosting.md) is the complete reference for settings; the
[command-line reference](command-line.md) lists every command.

> **Status: pre-release.** Do not deploy Corlith yet.

## Getting started

You need Rust 1.97 or later (the workspace's `rust-version`, set by its dependencies: wasmtime
51 needs 1.97); CI and the container image build with a stable release at least that new.

All developer tasks go through one entry point; run `cargo xtask --help` for the list.
`cargo xtask ci` runs formatting, lints, every test suite, the frontend build and the browser tests.
CI does the same in several jobs: `cargo xtask checks` is all of it but the browser tests, which have
jobs of their own ([Quality](quality.md#running-it)). It also runs `cargo xtask coverage`,
`cargo xtask test-db <backend>` for Postgres, MySQL, MariaDB and SQLite, `cargo xtask perf`,
`cargo xtask bench` and `cargo xtask audit` as separate jobs. All of it runs
once a night and for every pull request; a push to `main` runs the lints, the frontend's tests, the
database tests on SQLite, the image checks and the audit.

### Serve locally

```sh
cargo xtask up                                   # Postgres on 127.0.0.1:54329 (for the tests;
                                                 # the server itself defaults to SQLite)
(cd frontend && npm ci && npm run build)         # admin frontend -> public/build
cargo run -p corlith-cli -- migrate             # schema and default content structure
printf '%s\n' 'a long admin password' | \
  cargo run -p corlith-cli -- user create admin admin@example.com --role administrator --password-stdin
cargo run -p corlith-cli -- serve               # http://localhost:8080, Ctrl-C to stop
```

The binary is `corlith` (`cargo run -p corlith-cli -- --help`): `serve`, `healthcheck`,
`migrate`, `user create|password|block|unblock`, `role create|list`, `jobs work|list|retry|cancel|prune`, `cache clear`, `plugin keygen|pack|verify|install|review|approve|reject|
enable|disable|uninstall|recover|list|versions|activate|rollback|keys|revoke-key`, `config export|import [--dry-run]` and
`ai draft|qualify|build` (`ai build <dir> [--out <file>] [--image <tag>] [--image-digest <sha256:…>]` compiles a draft inside
the build sandbox container, which must be exactly the image with that id, and writes the validated component). Enabling a plugin is bound to what was reviewed: `plugin review <id>`
prints the consent digest that `plugin enable <id> --grant-all-requested --reviewed <sha256>`
must repeat (it names the whole package and its signer). Disabling or uninstalling a
security-critical plugin needs each restriction it removes confirmed (`--confirm-restriction`,
listed by `plugin list` with the version and consent digest the confirmation is bound to);
an update or enabling that removes restrictions must name them (`--accept-removed`);
`plugin revoke-key <hex> --reason …` revokes a publisher key for good (audited) and `plugin recover`
runs an earlier version of the plugin it held again (audited). `plugin pack --key` signs a
publication time (`--published-at`, default now) and `[plugins.release_age]` makes the site wait
(24 hours by default) before an automatic upgrade activates, measured from it: see
[plugin authoring](../plugins/authoring.md). Passwords are read from standard input (`--password-stdin`) or
`CORLITH_PASSWORD`, never from arguments.

`corlith jobs work` runs only the job workers and the scheduler (for a process apart from the web server: set
`jobs.workers = false` there); it stops gracefully on Ctrl-C or SIGTERM. `jobs list [--state S] [--queue Q] [--type T]`
shows jobs (never their payloads), `jobs retry <id>` and `jobs cancel <id>` act on one, `jobs prune` deletes
finished jobs past their retention (or, with `--state succeeded|dead|cancelled --older-than-hours N`, those
that finished at least that long ago), and `cache clear` clears every cache on every server; each change is
audited as the command-line operator.

`corlith mail test <address>` sends a test message straight through the configured transport and says whether it accepted it
(the default log transport only logs); `mail suppress <address>`, `mail unsuppress <address>` and `mail suppressions`
manage the list of addresses no mail is sent to (also on the Mail page of the admin, `mail.administer`); each change is audited.

### Run in Docker (one container, SQLite)

The simplest install is one container and a volume; the database is a SQLite file in the
volume (`/app/storage/corlith.db`), so no database server is needed:

```sh
docker build -t corlith .
docker run -d --name corlith -p 8080:8080 -v corlith-data:/app/storage \
  -e CORLITH_APP__BASE_URL=https://cms.example.com -e CORLITH_HTTP__BEHIND_PROXY=false corlith
printf '%s\n' 'a long admin password' | \
  docker exec -i corlith corlith user create admin admin@example.com --role administrator --password-stdin
```

The image runs in production mode, which needs an `https://` base URL (links in account mail carry one-time tokens;
`CORLITH_APP__ALLOW_INSECURE_BASE_URL=true` accepts plain http by name, for a local trial) and a decision about the proxy:
`CORLITH_HTTP__BEHIND_PROXY=false` when clients reach the container directly, or `CORLITH_HTTP__TRUSTED_PROXIES` naming the
reverse proxy in front of it (see below).

Set `CORLITH_DATABASE__URL` to use Postgres (`postgres://…`), MySQL (`mysql://…`) or
MariaDB (`mariadb://…`) instead; `cargo xtask e2e --db sqlite` runs the browser suite
against exactly this setup (`compose.e2e.sqlite.yaml`).

### Run in Docker with the development database

```sh
cargo xtask dev        # builds the image and runs it with the compose database:
                       # http://localhost:8000
printf '%s\n' 'a long admin password' | \
  docker compose --profile app exec -T app corlith user create admin admin@example.com \
    --role administrator --password-stdin
cargo xtask down       # stop everything in compose.yaml
```

The image (`Dockerfile`) contains only the binary and the frontend build, runs as a
non-root user, listens on 8080 and reports its health with `corlith healthcheck`
(`GET /healthz`, 200 when the database answers).

Public pages can be rendered on the server for visitors without JavaScript and for search
engines. The render service is a separate small image (`docker build --target ssr -t
corlith-ssr .`: Node and the self-contained SSR bundle, no `node_modules`) listening on port
13714 of a private network; locally, `npm run build && npm run ssr` in `frontend/`. Point the
server at it with `CORLITH_SSR__ENABLED=true` and `CORLITH_SSR__URL=http://ssr:13714` (plain
`http` to a non-loopback host in production also needs `CORLITH_SSR__ALLOW_INSECURE_HTTP=true`;
never publish the service's port). It is optional: when it is down pages render in the
browser, and `/healthz` reports `ssr: unavailable` without failing. The admin is never
rendered on the server. `docker/dev.Dockerfile` is a developer
workspace with Rust, the `wasm32-wasip2` target and Node, for building plugins without local
toolchains: `docker compose --profile tools run --rm workspace bash`.

The development profile also starts `devmail`, a mail catcher whose web inbox is on http://127.0.0.1:18260, and opens
sign-up there (`CORLITH_ACCOUNTS__REGISTRATION=open`), so the sign-up and password-reset links can be followed. The browser
suites (`cargo xtask e2e`) start their own catcher on 127.0.0.1:18269 and a second copy of the site with sign-up closed
on 127.0.0.1:8081.

### Build the Page Designer to try

`npm run build:demo` in `frontend/` writes `public/demo`: the Page Designer with a page in it, as static files for any web
server, with no account and nothing kept on a server. See it with `node e2e/design-demo/site.ts 8457`, which prints its address.

### Package the example plugin

```sh
cargo xtask package-plugins
```

builds the guests and writes `target/plugins/hello.tar.gz`, signed with a development key
generated once into `target/plugins/dev-key/` (git-ignored). To install it on a server, trust
the key (`target/plugins/dev-key/trusted-keys.env` holds the `CORLITH_PLUGINS__TRUSTED_KEYS`
line) and upload the package under *Plugins*, or use `corlith plugin install`.

### Run the tests

```sh
cargo xtask test-rust       # Rust suites, plus the SMTP tests (starts db, objectstore and mail)
cargo xtask test-frontend   # Vitest with coverage
cargo xtask e2e             # Playwright against the Docker stack in compose.e2e.yaml
cargo xtask e2e --db sqlite # the same suite against the single-container SQLite install
cargo xtask test-db         # every crate's database tests on Postgres, MySQL, MariaDB, SQLite
cargo xtask locks           # is every Cargo.lock outside the workspace up to date (in checks)
```

`cargo xtask e2e` packages the example plugin (and the security-critical `guard` fixture),
installs Chromium, Firefox and WebKit for Playwright (the last two for the Page Designer's
specs alone), builds the
image and starts a throwaway production-mode stack on `127.0.0.1:8080` (admin `admin` /
`correct-horse-battery-staple` seeded with the CLI, the dev key trusted, unsigned plugins
refused, public pages rendered by the `ssr` service), runs the
specs and always tears the stack down. Every spec also fails on any Content Security Policy
violation in the browser.

## Configuration

Settings are read from `corlith.toml` in the working directory and overridden by
environment variables of the form `CORLITH_SECTION__KEY`, for example
`CORLITH_DATABASE__URL`. The database defaults to a SQLite file under `storage/`
(`database.connect_timeout_secs`, default 10, bounds opening a connection). The Docker
image runs in production mode by default; production mode refuses to start until
`app.base_url` is set, refuses an in-memory SQLite database, and refuses unsafe
settings such as unsigned plugins enabled (development is opt-in:
`CORLITH_APP__ENVIRONMENT=development`, as in `compose.yaml`).

Background jobs (`[jobs]`): `jobs.workers` (default `true`) runs workers and the scheduler inside `serve`;
`jobs.queues` names the queues and how many of their jobs run at once in one process (default
`backups = 1`, `default = 4`, `mail = 2`, `mail_resets = 4`, `packages = 2`); `lease_secs`, `heartbeat_secs`, `poll_interval_ms`,
`schedule_interval_secs`, `recovery_interval_secs` and `shutdown_grace_secs` tune the workers; `max_attempts`,
`timeout_secs` and `max_payload_bytes` are the defaults of a job; `[jobs.retention]` (`succeeded_hours`,
`dead_days`, `cancelled_hours`, `max_succeeded_per_type`) says how long finished jobs are kept and
`[jobs.quotas]` bounds the unfinished jobs of a module or package. The kernel's own periodic work
(expired sessions, plugin releases that finished their soak period, cache and job pruning) runs as named
schedules on this system; see the jobs page in the admin (`jobs.administer`).

Caching (`[cache]`): `cache.backend` is `chain` (the default: memory in front of the database, correct for
several servers), `memory`, `database` or `none`, with `memory_max_entries`, `memory_max_bytes`,
`memory_max_entry_bytes`, `sync_interval_ms` (how stale another server's memory may be after an
invalidation), `flight_timeout_ms` and `tag_retention_secs`. `cache.pages` (default `true`) caches the public
pages of visitors who are not signed in for `page_ttl_secs` (300); `page_http_max_age_secs` (default 0)
caps the `max-age` browsers may keep them (0: `Cache-Control: no-store`; pages are never `public`). The
caches page in the admin (`cache.administer`) shows what the cache did and clears it.

Mail (`[mail]`): `mail.transport` is `log` (the default: messages only appear in the log, nothing is sent) or `smtp`, with
`mail.host`, `port` (default by mode: 587, 465 or 25), `username` and `password`, `tls` (`start_tls`, the default and required;
`implicit`; or `none`), `from` (e.g. `Example <no-reply@example.com>`), `reply_to`, `timeout_secs`, `ca_file` for a relay with a
private certificate authority, and the budgets (`per_recipient_per_hour`, `global_per_minute`, `reset_per_minute`,
`verification_per_minute`, `admission_*`, `max_attempts`; keep the defaults unless measured). Production refuses `tls = "none"`
unless `mail.allow_plaintext` is set, and never sends credentials unencrypted except to this machine; a bad `[mail]`, or an unknown
key in it, stops the start. Mail is delivered by the workers of the `mail` queue.

Accounts (`[accounts]`): public sign-up is **off** by default. `accounts.registration = "open"` (`CORLITH_ACCOUNTS__REGISTRATION=open`)
adds `/register` and `/verify`: a visitor gives an address, follows the link mailed to it and chooses a username and a
password there, and whether to receive product and security update emails (off by default; changed later at `/account/address`; those emails are not sent yet), so an address cannot be claimed by someone who does not read its mail, and nothing a sign-up shows depends on
whether another address has an account; unconfirmed sign-ups appear as pending in "People" (delete, or send the link again; they
cannot be given roles) and are removed once their link has expired, three days after they were created at the latest, by an hourly
job (also while sign-up is closed). Redeeming a link is budgeted per client and per link, and password hashing runs at most twice
the number of processor cores at once. Opening registration needs
`mail.transport = "smtp"` (the site does not start otherwise). `accounts.password_reset` (default `true`) adds `/forgot-password`
and `/reset-password`, available whenever mail is sent; a reset ends every session of the account and mails the owner a notice,
as does a password change made by an administrator. Wherever mail is sent, `/account/address` lets a signed-in person confirm
their address, or change it by a link mailed to the new one. With registration closed or no mail transport the pages answer like any
unknown URL and the login page shows no link. Behind a reverse proxy set `http.trusted_proxies`: the mail budgets count the
resolved client address.

Text formats (`[text]`): `text.image_hosts` (default empty) lists the hosts whose HTTPS images formatted text may show
besides the site's own (e.g. `CORLITH_TEXT__IMAGE_HOSTS='["images.example.org"]'`); they are added to the content
security policy's `img-src`, and a format may only use hosts listed there. Every stored text format is compiled at start:
an invalid one, or one using an unlisted image host, stops the start.

Files and media (`[media]`): uploaded files live in `storage.files_dir` (default `storage/files`; never inside
`assets.build_dir`, which stops the start), or in an S3-compatible bucket (`[media.s3]`, `media.public_backend` /
`media.private_backend = "s3"`). `media.upload.max_bytes`, `media.upload.allowed_types`, quotas, upload slots and image
renditions are described in [docs/guide/self-hosting.md](self-hosting.md). Uploading needs the restricted
`media.upload` permission, which can never be granted to `anonymous` or `authenticated`. Back up the files directory
together with the database.

Behind a reverse proxy, list it in `http.trusted_proxies` (addresses or networks, e.g.
`CORLITH_HTTP__TRUSTED_PROXIES='["10.0.0.0/8"]'`) so login throttling counts each client
rather than the proxy; `X-Forwarded-For` is never believed from anyone else. Without it every
visitor behind the proxy shares the proxy's address, so one visitor could use up every per-client limit
(sign-in throttling, the mail budgets for password resets) for everyone. Production therefore refuses
to start when `http.bind` is a loopback, private, unique-local or link-local address (where a proxy
usually sits; `localhost` too) with no `http.trusted_proxies`, unless `http.behind_proxy = false` says
clients connect to that address directly (`behind_proxy = true` does not replace naming the proxy). The
same holds for a public or wildcard bind (`0.0.0.0`, as the container image uses): such a bind cannot be
told apart from one behind a proxy, and a proxy or NAT that adds no forwarding header (Docker's userland
proxy, some TCP load balancers) cannot be detected at all, so production needs the decision on every bind.
When a request still arrives from a private, loopback or link-local address carrying `X-Forwarded-For` or
`Forwarded` while no proxy is trusted, the application logs a warning once per start, lists it on
`/healthz` (a `warning:` line after `ok`) and on the admin dashboard.

`http.trusted_proxies` entries must be narrow: a range inside one internal block (loopback, RFC 1918,
link-local, `fc00::/7`) or a public range of at most a /24 (IPv4) or /48 (IPv6). A provider's published
proxy ranges are wider: list them with `http.trust_public_proxy_ranges = true`, and never wider than a /8
or /16 (`0.0.0.0/0` and `::/0` are always refused: every client could choose its own address). When every
forwarded hop is a trusted address, the client is the hop the trusted proxy appended, never the left-most.

Password-reset and sign-up requests that a client, network or global budget blocks are still admitted once
per address asked about and hour, as overflow jobs of which at most 50 per kind wait at once; the worker
empties them as it runs (an unknown address costs one lookup), so one visitor cannot lock every user out
of resets for the hour, and a request refused while the overflow is full is told to retry within a minute.

Plugin upgrades (a new version from the pinned publisher that asks for nothing new) activate
automatically, except upgrades of security-critical plugins — those that restrict access,
listings, saves or deletions — which wait beside the running version for an administrator's
approval: `plugins.install_gate = "stage_security_critical"` (the default); `"auto"`
activates every such upgrade, `"stage_all"` stages every one.

A plugin upgrade that would activate on its own also waits until its release is old enough:
`[plugins.release_age]` sets a soak period of 24 hours by default (`minimum_hours`; `0` turns it
off), measured from when this site first saw the release (or, if later, the publication time the
publisher signed; only a registry's attestation starts it earlier), so that a release from a stolen
key can be noticed and the key revoked before it reaches this site.
`undated` (`soak_from_arrival`, the default, `review` or `allow`) decides what a package without a
signed publication time gets, `overrides` sets a per-plugin age in hours, and `registry_keys`
trusts registries whose signed `urgent` attestation skips the wait. The plugins page shows
"waiting to soak until <time>" on such an update; the server activates it once it has soaked
and a version that traps shortly after activating is rolled back automatically (both audited).
Disabling or uninstalling a plugin that restricts access, and changing its settings, takes full
administrator authority and the password again, as enabling it does (removing a restriction needs what
adding one needs); so do enabling, approving, activating or rolling back to a version that removes
restrictions (the change's removed restrictions are listed and acknowledged, and a limited
plugin administrator is refused with 403). Renaming or deleting a content subtype is refused while an
enabled or held plugin subscribes to hooks scoped to that subtype by name, or has a type-level
restriction hook for the entity type (it receives every subtype and can branch on the subtype's name); the
conflict names the plugins and which kind. Disabled plugins and staged candidates bound to the subtype
are only a warning (audited with the change, and listed in the configuration import's dry run, which
reports the same conflicts as the import). Native module names `kernel`, `entity`, `auth`, `system`,
`jobs` and `cache` are reserved for the kernel's own modules: registering another module with one is
a build error.
See [plugin authoring](../plugins/authoring.md).

The publisher ledger (which keys are pinned or exempted for which plugins) is only as trustworthy as
the database unless it is authenticated: set `plugins.ledger_key` (or `CORLITH_PLUGINS__LEDGER_KEY`)
to 64 or more hex digits made by `corlith plugin ledger-key generate`, and keep it in the settings
file or the environment, never in the database. A new site without one makes its own at its first
start and keeps it in the plugin directory (`.ledger-key`); a site that already has plugins or
ledger entries never does. The first start with a key adopts the existing ledger
once, through the authority gate and with an audit record (`plugin.ledger_key.adopt`); from then on
every ledger entry carries an HMAC and an entry written straight into the database is not trusted.
Only a ledger that is exactly the head last exported to `.ledger-head` is adopted on its own: if
entries lie beyond it (anyone able to write to the database could have appended them), the key is
not adopted, the application still starts with a warning (dashboard, `/healthz`, plugins page,
`corlith plugin list`) and the plugins that depend on the ledger are held until an operator runs
`corlith plugin ledger-adopt`, which lists those entries and adopts only with an explicit
`--accept <hash>` or `--reject <hash>` for each (audited with both lists; rejected entries are never
trusted). **Without a key, production refuses to start while any plugin is installed** (in any state)
and refuses to install the first one, naming `plugins.ledger_key` and `corlith plugin ledger-key
generate`; development and test are unaffected. To run production without a key anyway, set the unsafe
`plugins.allow_unauthenticated_ledger = true`: every such start warns and is audited
(`plugin.ledger_unauthenticated`), and the plugins page and `corlith plugin list` still warn that the
ledger is not authenticated. If the key is set and the ledger is flagged as tampered with
(plugins are held and the page says so), find out who wrote to the database (the audit log and the
head exported to `.ledger-head` help), restore the ledger from a backup if you can, and review each
held plugin on the plugins page (disable, uninstall or recover it): its restrictions keep denying
meanwhile. Rotating the
key is not supported yet; keep a copy of it with your backups, as losing it leaves the ledger
unauthenticated.

`app.secret_key` is not used: nothing is signed with a site-wide key (sessions, CSRF tokens
and account tokens are random, server-stored values), so it is not a security control. A
value is accepted for compatibility and reported at startup as having no effect.
