<h1 align="center">Corlith</h1>

<p align="center">
  <strong>A harness CMS, written in Rust.</strong><br>
  A small, safe kernel that people and AI agents act through,<br>
  with every feature delivered as a versioned package.
</p>

<p align="center">
  <a href="docs/guide/README.md">Guides</a> ·
  <a href="AGENTS.md">AGENTS.md</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="docs/ROADMAP.md">Roadmap</a> ·
  <a href="SECURITY.md">Security</a>
</p>

> [!WARNING]
> **Pre-release.** Corlith is under active construction. Do not run a real site on it yet.
> The [roadmap](docs/ROADMAP.md) shows what is built, what is planned, and every known gap.

## The idea in one minute

Most content management systems give plugins the run of the server. Install the wrong one
and it can read your database, your files and your visitors' data.

Corlith starts from the opposite assumption: **nothing is trusted by default**. A plugin, an
AI agent and a person at a keyboard all go through the same narrow kernel, which checks what
each one is allowed to do and records what it did.

```mermaid
flowchart LR
    P["People<br/>(admin interface)"] --> K
    A["AI agents<br/>(web API)"] --> K
    X["Plugins<br/>(WebAssembly sandbox)"] --> K
    K{{"Kernel<br/>permissions · authority gate · audit log"}}
    K --> C[("Content, configuration,<br/>files, users")]
```

## What you get

| | |
|---|---|
| **Model your content** | Content types and fields you define in the browser. Revisions on every save. Structure exports as configuration you can keep in version control. |
| **Plugins you can install from strangers** | Each plugin runs in a WebAssembly sandbox with hard limits on CPU, memory and time. It is signed by its publisher and can only use the capabilities you grant it. |
| **A fast admin without a separate API layer** | The server sends pages straight to a React admin using the Inertia protocol. Public pages can be rendered on the server for visitors and search engines. |
| **Your choice of database** | SQLite, Postgres, MySQL and MariaDB. The whole test suite runs against all four. |
| **Built for agents as well as people** | A documented web API with tokens that can never do more than their owner, and an assistant that drafts plugins from a plain-language description inside the same sandbox as any other plugin. |
| **Safe text and files** | Rich text always passes through an allow-list sanitiser. Uploads are checked by their contents, re-encoded and served from a sandboxed route. |
| **The everyday pieces** | Users, roles and permissions; clean URLs, redirects and menus; categories (term sets); background jobs; page caching; mail; a sitemap. |

## Try it

You need [Docker](https://docs.docker.com/get-docker/). This builds one container that keeps
its data in a SQLite file, so there is no database to set up.

```sh
git clone https://github.com/corlith-org/corlith.git
cd corlith
docker build -t corlith .

docker run -d --name corlith -p 8080:8080 -v corlith-data:/app/storage \
  -e CORLITH_APP__BASE_URL=http://localhost:8080 \
  -e CORLITH_APP__ALLOW_INSECURE_BASE_URL=true \
  -e CORLITH_HTTP__BEHIND_PROXY=false \
  corlith

printf '%s\n' 'choose a long password' | \
  docker exec -i corlith corlith user create admin admin@example.com \
    --role administrator --password-stdin --time-zone Europe/Berlin
```

Open <http://localhost:8080> and sign in as `admin`. `--time-zone` is the clock
your site shows times on: name your own.

The two `BASE_URL` lines allow plain `http` for a local trial only. A real site needs an
`https://` address; the [self-hosting guide](docs/guide/self-hosting.md) explains why and how.

## Find your guide

| You want to… | Read |
|---|---|
| Download and install a release | [Installing](docs/guide/installing.md) (there is none yet) |
| Run your own site | [Self-hosting](docs/guide/self-hosting.md) |
| Build and manage a site in the admin | [Site builders](docs/guide/site-builders.md) |
| Connect a program or an AI agent | [Web API](docs/guide/web-api.md) · [Agents](docs/guide/agents.md) |
| Write a plugin | [Plugin authoring](docs/plugins/authoring.md) |
| Look up a command | [Command-line reference](docs/guide/command-line.md) |
| Work on Corlith itself | [Running from source](docs/guide/from-source.md) · [Architecture](docs/ARCHITECTURE.md) · [Working agreement](docs/AGENTS.md) |

## Where the project stands

- **Built and tested:** the content model, users and permissions, the plugin sandbox and
  signed packages, the React admin, background jobs, caching, mail and sign-up, formatted
  text, media, URL paths and menus, the display layer, categories and the web API. Some of
  the newest of these still await independent security review.
- **In progress:** the block-based content editor, translations, themes as packages, search.
- **Planned:** the package registry, scheduled AI-driven package improvement, git-based
  customization of packages, a WordPress importer, a plugin catalogue and managed hosting.

Corlith is written largely by AI agents working under a strict
[working agreement](docs/AGENTS.md), and every security-relevant change is sent to an
independent reviewing agent before it counts as fixed. Those [reviews are published](docs/security/reviews/), including the
findings that are still open. An external security audit is planned before the first public
release.

## Working on Corlith

```sh
cargo xtask ci        # formatting, lints, every test suite, the frontend build, browser tests
cargo xtask test-db   # the database tests on Postgres, MySQL, MariaDB and SQLite
cargo xtask --help    # everything else
```

You need Rust 1.97 or later (stable) with the `wasm32-wasip2` target, Node.js 24 or later, and Docker with
Compose. [Running from source](docs/guide/from-source.md) has the details.

| Path | Contents |
|---|---|
| `crates/` | The framework, one crate per concern |
| `frontend/` | The React admin and public pages |
| `wit/`, `sdk/` | The plugin interface and the Rust SDK for writing plugins |
| `examples/plugins/` | A reference plugin and sandbox test fixtures |
| `docs/` | Guides, architecture, roadmap and security reviews |
| `xtask/` | Developer automation |

## Security

Please report vulnerabilities privately; [SECURITY.md](SECURITY.md) says how, and describes
the plugin trust model.

## License

Corlith is licensed under the [Apache License, Version 2.0](LICENSE). Contributions are
accepted under the same licence, with a sign-off on each commit;
[CONTRIBUTING.md](CONTRIBUTING.md) explains how.

The name "Corlith" and its logo are not covered by that licence; see
[TRADEMARKS.md](TRADEMARKS.md).

Corlith is an independent project. It is not affiliated with, endorsed by, or derived from
any other content management system.
