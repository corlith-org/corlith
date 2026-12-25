# Corlith guides

These guides describe what Corlith does today. Corlith is **pre-release**: some features are
planned and not built yet. [docs/ROADMAP.md](../ROADMAP.md) is the list of what is planned, and
its "Open items" section lists known gaps.

## Pick your guide

| You are... | Read | It covers |
|---|---|---|
| Downloading and installing a release | [Installing](installing.md) | Which file is yours, checking the download, installing on Linux, macOS, Windows or Docker, and upgrading. No development tools needed. |
| Running your own site | [Self-hosting](self-hosting.md) | Requirements, Docker Compose, choosing a database, every setting, start-up checks, reverse proxies, mail, background workers, the plugin ledger key, database hardening, backups and upgrades. |
| Translating content | [Translators](translators.md) | What a translation is, who may translate, translating an item through its Translations page, addresses per language, what visitors see, and the admin in your language. |
| Building and managing a site in the admin | [Site builders](site-builders.md) | Signing in, confirming with your password, people, roles and permissions, content types, content, configuration export and import, the audit log, sign-up and password reset, the Mail page, installing and reviewing plugins, themes and the pieces in their zones. |
| Describing changes in plain language | [The site assistant](site-assistant.md) | Turning it on, reading the plan a language model draws up, carrying it out, what the model is told, and what is kept. |
| Trying changes before the live site has them | [Previews](previews.md) | Making a copy of your site, working in it alone or with an agent, seeing what differs, and bringing chosen changes over. |
| Moving a site here | [Moving a site](moving-a-site.md) | Importing a WordPress export file: preparing types, the mapping file, images, old addresses, running it again, taking it back, and what does not come over. |
| Connecting a program or an agent | [Web API](web-api.md) | Turning the API on, API tokens and their scope, cookie access and CSRF, errors, listing, filtering, paging, writing with `If-Match` and idempotency keys, with curl examples. |
| Letting programs work on your site | [Agents of your site](agent-identities.md) | Making an agent with an owner, tokens and budgets, pausing one or all, what is recorded, and which data a model may be sent. |
| Deciding what programs ask for, or undoing a change | [Approvals and undo](approvals.md) | Letting tokens ask a person, deciding a request, and putting back what the audit log recorded. |
| Asking how accessible, fast and private it is | [Accessibility, speed and privacy](quality.md) | The standard, what is checked and how, what is not, and running the measurements yourself. |
| Using the `corlith` command | [Command-line reference](command-line.md) | Every command and option, grouped by area, with an example for each. |
| The commands that are tools | [Tool commands](tool-commands.md) | Generated from the tool definitions: each command's permission, effect, audit action, arguments, and the shared options and exit statuses. |
| An AI agent, or directing one | [Agents](agents.md) | Actors and authority, what an agent may do today, why outside text is data, configuring a model (including a self-hosted one), and how generated plugin code is sandboxed. |
| Running a list of plugins | [Running a catalogue](running-a-catalogue.md) | Making, signing and serving the list that sites browse, keeping it, and changing its keys. |
| Writing a theme | [Theme authoring](../themes/authoring.md) | The theme package, zones and arrangements, the page structure to style, what stylesheets may contain, design tokens and options, checking, packing and signing. |
| Writing a plugin | [Plugin authoring](../plugins/authoring.md) | The manifest, capabilities, hooks, the SDK, building, signing, packaging and the install, review and upgrade commands. |

## Plugin author documents

- [Plugin authoring guide](../plugins/authoring.md): the full guide, including every
  `corlith plugin` command.
- [Manifest reference](../plugins/manifest.md): every key of `plugin.toml`.
- [Supply chain](../plugins/supply-chain.md): reproducible builds, software bills of materials,
  publisher keys and rotation.
- [Interface stability](../plugins/interface-stability.md): what counts as a breaking change to
  the plugin interface, and how long old versions keep working.

## Project documents

- [README](../../README.md): an overview and a quick trial in Docker.
- [Running from source and configuration notes](from-source.md): building, the Docker
  options, the test commands and the reasoning behind the main settings.
- [Architecture](../ARCHITECTURE.md): how the crates fit together.
- [Releasing](../RELEASING.md): for the owner of the repository: what to set up, every step of a
  release and how to take one back.
- [Changelog](../../CHANGELOG.md): what each release changes.
- [Page contract](../PAGES.md): what the server sends each admin page.
- [Working agreement for agents](../AGENTS.md): the rules for anyone changing the code.
- [Security policy](../../SECURITY.md): the plugin trust model and how to report a vulnerability.
