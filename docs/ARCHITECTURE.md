# Architecture

Corlith is a modular content management framework written in Rust.
This document is the contract between crates. Read it before adding code.

## Principles

1. **One mechanism per concern.** Errors, validation, hooks, permissions, migrations and
   identifiers are each defined once (in `corlith-core` / `corlith-db`) and reused. If you
   are about to write a second way of doing something, extend the first instead.
2. **Untrusted by default.** Third-party plugins never run as native code. They are
   WebAssembly components with no ambient authority; everything they can touch is an
   explicit, admin-granted capability or a hook subscription the administrator reviewed
   (hooks that carry data need the matching capability; see the hook policy below).
3. **Everything is tested.** A change is not done until unit, integration and (where it has
   UI) end-to-end tests cover it. Coverage is measured in CI.
4. **No build-time database.** SQL uses the runtime `sqlx` API; the workspace compiles
   without Postgres. Tests need the compose `db` service.

## Crate map

Dependencies point downward only.

| Crate | Responsibility |
|---|---|
| `corlith-core` | `Error`/`Result`, `Settings`, `Identifier`, `ValidationErrors`, `HookBus`, `PermissionRegistry`, brand constants; `Opaque` (a shared value) and `boxed::Boxed` (work on the heap), whose types do not say what is in them, so that the compiler does not look through all of the application for each function that holds or awaits it. No I/O. |
| `corlith-db` | `Db`/`Tx` over Postgres, MySQL/MariaDB and SQLite, `sqlx` → `Error` mapping (`.storage()`), the schema DSL and migrator, per-provider `Migration`s. |
| `corlith-entity` | Entity types, subtypes, field types and definitions, validation, revisions, storage, queries, key/value config store. |
| `corlith-auth` | Users, roles, role↔permission grants, password hashing, `Principal`, access checks. |
| `corlith-http` | axum glue: Inertia protocol adapter, Vite asset tags, sessions, CSRF, flash messages, `Error` → response. |
| `corlith-plugin` | Plugin manifest, package format + signature verification, wasmtime sandbox, capability broker. Talks to the rest of the system only through the `Host` trait. |
| `corlith-kernel` | `Module` trait, `AppBuilder`, wiring of every registry, the `Host` implementation that bridges plugins to entities/config/hooks. |
| `corlith-admin` | The admin UI module: routes that render Inertia pages for content, structure, people, plugins, configuration. |
| `corlith-ai` | Model-provider abstraction, the one gateway every model request passes (data policy, token budgets), and the plugin-authoring assistant. |
| `corlith-text` | Text formats: filters, Markdown, the allow-list sanitiser and `SafeHtml` (wired by the kernel's `text` module). |
| `corlith-paths` | Aliases (slugs, patterns, canonical paths, reserved prefixes), redirects (open-redirect and loop guards), menus, sitemap, robots.txt and page metadata (wired by the kernel's `paths` module). |
| `corlith-media` | Files and media: storage backends, the upload pipeline, images and derivatives, file records and usage, serving, upload slots (wired by the kernel's `media` module). |
| `corlith-display` | Presentations and entry forms: the presenter and input registry with typed settings, the documents and their checks, render trees, and the strict checks of `present` / `prepare_form` hook replies (wired by the kernel's `display` module; term sets by its `terms` module). |
| `corlith-composition` | Compositions: the `composition` field type (a bounded, typed tree of parts stored as data, never markup), the part kind registry with typed settings, the strict checks, and the `composition` presenter and `composer` input (wired by the kernel's `composition` module; working copies, preview and scheduling by its `editorial` module). |
| `corlith-theme` | Themes: the declarative `[theme]` section of a theme package's manifest, the allow-list CSS filter (parse, check, scope, re-serialise), the checks of a theme's files, typed theme settings with WCAG contrast checks, placements (pieces in zones, visibility conditions, plugin piece replies) and the fixed zone, arrangement and page-kind vocabulary. Pure (wired by the kernel's `themes` module). |
| `corlith-listing` | Listings: the definition (`listing.<name>`) with its checks alone and against subtypes, criteria and sorts compiled into `corlith_entity` restrictions and sort keys, visitor input read from an allow-list, the address parameter, Atom and RSS feeds. Pure (wired by the kernel's `listings` module). |
| `corlith-search` | Site search: folding text into words and a query into terms (bounded, letters and digits only), bounded index documents, the `SearchIndex` trait with each database's own full-text facility and a bounded term table of its own, the check, score and snippet of a result from visible text, the search settings and the schema (wired by the kernel's `search` module). |
| `corlith-api` | The web API's logic: the operation table (routes and the OpenAPI document are both built from it), the error envelope, strict bodies, list queries and cursors, resource shapes, API token text, digests and scope narrowing, CORS and rate-limit rules (wired by the kernel's `api` module). |
| `corlith-backup` | Backups of a whole site: one archive for any supported database, restoring it, and copies without personal data. On top of the kernel; used by the command line only (see "Backups"). |
| `corlith-import` | Reading what another site exported: the `Source` trait (a stream of items with stable foreign ids), the first source (a WordPress export file), the survey of a file, the mapping file, and the conversion of a body into parts or markup with what was lost. Pure (wired by the kernel's `imports` module and the `import.*` tools; see "Importers"). |
| `corlith-tools` | Tools: one definition of an operation (name, typed input and output with a derived JSON Schema, permissions, authority, effect, idempotence, audit action, dry run, stability), the registry and the one executor, and what the fronts derive from a definition: output formats and fields, exit statuses, the OpenAPI paths, the agent interface's shapes and the marking of output as data. Pure (wired by the kernel's `tools` module; see "Tools"). |
| `corlith` (bin, `crates/corlith-cli`) | `serve`, `healthcheck`, `migrate`, `status`, `routes`, `user`, `role`, `plugin`, `config`, `ai`, `audit`, `db`, `jobs`, `cache`, `mail`, `api`, `theme`, `search` commands (the `Command` enum in `crates/corlith-cli/src/lib.rs` is the list; the tool commands are generated from the tool definitions, `corlith_cli::tool`). |
| `xtask` | Developer automation: build guest plugins, run every test suite, coverage. |

Outside the Cargo workspace: `sdk/` (guest-side plugin SDK, targets `wasm32-wasip2`),
`wit/` (the plugin interface definition), `examples/plugins/*`, `frontend/` (React + Vite).

## Shared vocabulary (use these, do not reinvent)

- **Errors:** return `corlith_core::Result<T>`. Map `sqlx` results with
  `corlith_db::DbResultExt::storage()`. Never expose 5xx detail to clients
  (`Error::public_message`).
- **Identifiers:** entity ids are UUID v7. Anything that becomes part of a URL, JSON key or
  SQL JSON path is an `Identifier`.
- **Validation:** collect into `ValidationErrors`, finish with `.into_result()`.
- **Hooks:** JSON in, JSON out, via `HookBus`. Naming: `<subject>.<event>` in the past
  tense for notifications (`entity.saved`), imperative `<subject>.<verb>` for filters
  (`entity.before_save`, `entity.access`, `page.props`).
- **Permissions:** declared with `Permission::new(provider, id, title)`; ids are
  dot-separated (`content.article.create`). Checked through `corlith-auth`.
- **Migrations:** each module exports `pub const MIGRATIONS: &[Migration]`; the kernel
  concatenates and applies them. Released migrations are immutable.
- **SQL:** static strings only. Where SQL must be assembled (the entity query builder),
  only `Identifier`-validated fragments and bind parameters are interpolated, then wrapped
  in `sqlx::AssertSqlSafe` at that single site.

## Glossary (Corlith's own words for these concepts)

| Term | Meaning |
|---|---|
| **entity type**, **subtype** | A kind of item (`content`, `term`, …) and its subtypes, each with its fields. |
| **key** | The short, fixed name by which the site stores and addresses something defined in it — a subtype, field, role, menu, listing, stage, presentation (`article`, `blog_post`): a lower-case letter, then lower-case letters, digits or `_`, at most 64 characters. In code the format is `corlith_core::Identifier`, which also checks plugin ids and the segments of configuration names. |
| *former names* | Security reviews written before 2026-12-16 (`docs/security/reviews/`) use names since replaced, and are kept as written: "bundle" for a subtype; `langcode` for an item's `language` (also in column names and cache contexts); `presave` and `predelete` for the `before_save` and `before_delete` entity hooks; "machine name" (`MachineName`) for a key (`Identifier`); "image style" (`ImageStyle`, `[media] styles`, `/files/styles/…`) for an image rendition (`ImageRendition`, `[media] renditions`, `/files/renditions/…`); "weight" for the `position` that orders roles, menu links, admin menu entries and terms among their siblings; "taxonomy" (`frontend/e2e/taxonomy.spec.ts`) for term sets and terms (`frontend/e2e/terms.spec.ts`). |
| **presentation** | A named way of showing the items of one subtype: which fields, in what order, through which presenter, where labels go, in which sections. `full` (an item's own page) and `summary` (listings) always exist. |
| **presenter** | What turns one field value into render tree nodes (`plain`, `formatted`, `formatted_summary`, `number`, `yes_no`, `date_time`, `link`, `email_link`, `reference_label`, `image`, `file_link`, `code`), with typed settings. |
| **entry form** | A named way of editing the items of one subtype: which fields are offered, in what order, through which input; it can only make validation stricter. `default` always exists. |
| **input** | The control that edits one field (`text_line`, `text_area`, `formatted_editor`, `number`, `checkbox`, `date_time`, `select`, `radios`, `reference_search`, `term_select`, `term_autocomplete`, `upload`, `json`), with typed settings. |
| **section** | A labelled group of fields within a presentation or entry form. |
| **render tree** | What a presentation yields for one item and viewer: fields and sections of a fixed set of node kinds, no markup. |
| **field access** | Which fields of an item a viewer may see (`view_fields` hooks); applied before anything is built from the item. |
| **term set**, **term** | A subtype of the `term` entity type, and its items: classification ("topics", "regions"), a bounded tree. |
| **composition** | The value of a `composition` field: an ordered, bounded tree of parts, stored as structured data (never markup). |
| **part**, **part kind** | One unit of a composition (`paragraph`, `heading`, `list`, `quote`, `code`, `separator`, `image`, `file`, `embed`, `table`, and the containers `columns` and `group`), and the registered kinds with their typed settings. |
| **run** | A span of inline text in a part: plain text with marks (`strong`, `emphasis`, `code`) and an optional checked link. |
| **composer** | The editor input of a composition field (control `composer`). |
| **working copy** | An account's own autosaved, unsaved edit of an item (or of a new item of a content type): never published, never shown to anyone else. |
| **live preview** | A working copy rendered through the public page pipeline in a presentation, for its author only. |
| **schedule** | A publish-at or unpublish-at time of an item, performed by the jobs system as the scheduling account. |
| **language** | A configured language of the site: a BCP 47 code (stored in lower case), a name, a writing direction, enabled or not, a URL prefix and an optional host name. |
| **site language** | The default language: unprefixed addresses, new items, the last fallback. |
| **language resolution** | How a request's language is decided: URL prefix, then (when enabled) host name and `Accept-Language`, then the site language; in the admin the account's own choice; in the web API the `language` parameter first and `Accept-Language` always. Its result is the request's `RequestLanguage`. |
| **original**, **translation** | An item as first written, in its original language; and the same item in another language — an entity row of its own whose `translation_of` names the original. |
| **per-language field**, **shared field** | A field with one value per language (each translation holds its own), or one value for every language (kept on the original only). The field definition's `per_language`. |
| **outdated** | A translation whose original's title or per-language values changed since a translator last saved it. |
| **fallback order** | Per language, the languages tried before the original when an item has no visible translation in it. |
| **package kind** | What a package is: a **plugin** (a WebAssembly component) or a **theme** (data only). Both are signed, installed, reviewed, staged, enabled, switched and rolled back by the one plugin manager. |
| **theme** | A package of kind `theme`: stylesheets, images, fonts, design-token defaults, options and the choice of zones and arrangements, from a fixed vocabulary that Corlith's own components render. It runs no code. The site uses one theme (or the **built-in look**); an administrator may **preview** another in their own session. |
| **design token** | One of a theme's typed settings that Corlith's components and the theme's stylesheets read: colours (`text`, `muted`, `background`, `surface`, `accent`, `accent_text`, `link`, held to WCAG AA contrast) and fonts (`body_font`, `heading_font`). |
| **zone** | A named area of a public page that pieces can be placed into (`announcement`, `header`, `navigation`, `feature`, `before_content`, `after_content`, `sidebar_start`, `sidebar_end`, `footer`); a theme says which it has. The page's own content is not a zone. |
| **arrangement** | How a page's main area is laid out (`single`, `sidebar_start`, `sidebar_end`, `two_sidebars`), chosen by the theme per **page kind** (`home`, `item`, `term`, `listing`, `error`, `account`). |
| **piece** | One placeable unit of a zone, of a fixed set of kinds: the site's branding, a menu, plain text, a custom content piece (an item of the `block` type), a term list, a listing's first results, a plugin piece. Never markup. |
| **listing** | A saved query over the items of one entity type and how its results are shown, defined as configuration (`listing.<name>`): its criteria, sort order, page size and paging, visitor filters and sorts, address parameter, result style, and its outputs (a page with an optional feed, a piece, a web API read). |
| **criteria**, **condition**, **group** | What a listing selects: conditions on an item's own properties (title, published, author, created, updated, language) or on a field, combined in groups whose items must *all* or *any* hold. |
| **sort order** | Up to three sort keys of a listing (created, updated, title, a sortable field), each ascending or descending; ties fall back to the item's id. |
| **visitor filter**, **visitor sort** | A condition or sort order a visitor may choose through the page address's query, from the allow-list the listing declares (`?<key>=…`, `?sort=<key>`); nothing undeclared is read. |
| **address parameter** | One value a listing takes from its page address (`/<path>/<value>`): a term (through a term reference field) or an author. |
| **result style** | How a listing shows each result: through a presentation (its render tree), or as a table or list of the title and chosen fields. |
| **feed** | A listing page's Atom or RSS document (`<path>/feed`): titles, addresses and times of what a visitor who is not signed in may view. |
| **placement** | A piece put into a zone, in order, with visibility conditions (paths, page kinds, content types, roles, languages) evaluated on the server for each viewer. |
| **search**, **search term** | Finding items by the words of their text: a visitor's query is cut into **terms** (words of three or more letters or digits, folded: case and accents do not matter), and a result holds every term as the start of one of its words. |
| **search index**, **index document** | What is kept to find items quickly: per entity row (an original or a translation) the bounded plain text of its title and of the fields the **search settings** name, and its words. It only proposes rows; a result is decided on what the searcher may see. |
| **snippet** | A short quote of a result's visible text around its first hit, the words holding a term marked; plain text, never markup. |
| **title-only subtype** | A content type with field access or load handlers: it is indexed and matched by its title alone, so a field some viewer may not see never decides a result. |
| **operational event** | A record of something operators should know — a warning, an error, a failed job or mail, a plugin fault, a throttled sign-in — kept redacted and bounded for the **events page**. Not an authority change: those are the **audit log**'s. |
| **two-step sign-in** | Signing in with a password and then a code: from an **authenticator** (an app holding a per-account secret, RFC 6238 codes) or a **recovery code** (one of ten one-time codes shown when the authenticator is set up). A role can **require** it of its members. |
| **stage set**, **stage** | Configuration (`stage_set.<name>`) for content types: the stages an item passes through before and after it is public, each **live** (its items are published) or not. |
| **starting stage** | The stage (never live) new items and the next version of a published item begin in. |
| **move** | An allowed step from one or more stages to one other, with a generated permission (`stage_move.<set>.<move>`), optionally needing a **note** and under the **own-work rule** (nobody who changed the version since it was last live may make it). |
| **current version**, **pending version**, **latest version** | The row of an item (what every reader shows); a newer revision waiting in a stage that is not live while a published item stays public; the pending version when there is one, else the current one. |
| **live version** | The current version of a published item; a move of it (such as retiring) leaves a pending version as it is. |
| **review queue** | *Awaiting review*: the items whose latest version waits in a stage the account may move it out of, and may see. |
| **catalogue**, **message** | A Project Fluent file of the interface's wording for one language and scope (`server`, `public`, `admin`), and one entry of it: an id (`admin-content-saved`) and its text with placeholders (`{ $title }`). Packages ship catalogues of their own (`pkg-<id>-…`). |
| **override** | A site's own wording of one message in one language (configuration `interface.overrides.<language>`). |
| **overlay** | The translation of one configuration document's text members into one language (configuration `config_translation.<language>.<document>`), applied when the document is read for display. |
| **account card** | The site-defined fields of one account — a display name (its title), a biography, a portrait, links, whatever the site adds — as an entity of type `card` with one subtype of its own, one per account. Never holds anything of the account's authority. |
| **audience** | Who may see one field of an account card: `own` (the account and people administrators), `administrators` (also people viewers) or `public` (also everyone the card is public to). |
| **card page** | The public page of an account card (`/cards/<card id>`), only for cards the site made public. |
| **byline** | How a public page names an item's author: a public account card's display name, linked to its card page, while the site turns bylines on. Never the username. |
| **pending sign-in** | What a correct password leaves in the browser's session of an account that still owes a second step: the account, its credential epoch, what is needed, when it started. Not a session of the account; it grants nothing and expires after ten minutes. |

## Extension model

Two tiers contribute through the *same* registries (hooks, permissions, routes, entity and
field types), so the rest of the system does not care which tier an extension belongs to.

**Modules** are Rust crates compiled into the binary and fully trusted. Core functionality
is built from modules. They implement `corlith_kernel::Module`.

**Plugins** are third-party WebAssembly components, installed at runtime:

- **Package:** a `.tar.gz` holding `plugin.toml` (manifest), `plugin.wasm` (component),
  optional `assets/`, an optional CycloneDX SBOM (`sbom.cdx.json`), and `plugin.sig` — an
  ed25519 signature over the SHA-256 digests of the manifest, the component, every asset
  and the SBOM. Unsigned or untrusted packages are rejected unless
  `plugins.allow_unsigned` is set, which is refused in production. Archives are read by
  the one hardened, policy-parameterised reader (`corlith_plugin::archive`). The signing
  key is pinned per plugin id: an upgrade, rollback or activation signed by another key
  inherits no status or grant and needs review, unless the package carries a rotation
  statement signed by the pinned key (`docs/plugins/supply-chain.md`). A package of kind
  `theme` has the same layout without `plugin.wasm` and runs no code ("Themes, zones and
  placements").
- **Manifest is the whole registration.** Hooks subscribed, routes, permissions and
  requested capabilities are declared statically so they can be reviewed before any code
  runs. A plugin cannot register anything at runtime that its manifest did not declare.
- **Capabilities** (deny by default): `log`, `kv` (its own namespaced store),
  `entity:read:<type>`, `entity:write:<type>`, `config:read`, `http:fetch:<host>`. The admin
  sees and grants them at install time; the host checks them on every import call. Consent
  is bound to the reviewed manifest (`enable_reviewed` checks its digest).
- **Hooks are gated too** (`corlith_plugin::hook_policy`): every hook has a class. Entity,
  subtype and field hooks of type `T` need `entity:read:T` to be received and
  `entity:write:T` for the reply to alter or veto anything (otherwise the plugin only
  observes); only the scopes naming the type are available to plugins, never the broad
  `entity.<event>` forms. `page.props` is delivered without the visitor's `auth`, `flash`,
  `errors` and `old`, and replies may only add keys (never those). A plugin's own namespace (`<id>.…`) is open
  to it. Any hook no module classified is refused. Subscriptions are checked at install
  (against the requested capabilities), at every start (against the grant) and again at
  dispatch; altering replies may not change the identity of what they alter. Modules
  register classifications for the hooks they fire and reserve their namespaces.
- **Configuration:** the manifest's `[config]` schema is applied: `config-get` answers
  declared keys only, with the stored value if it has the declared type, else the default;
  required settings must have a value before the plugin can be enabled.
- **Assets** (`corlith_plugin::assets`): a package's `assets/` are served only for the
  active version of a running plugin, by exact lookup in an index of digests (no path is
  built from the request), with an allow-list of passive content types (no HTML, SVG,
  script or style), a size cap, `nosniff`, a sandboxing CSP and immutable caching under a
  versioned URL. The kernel mounts them at `/plugin-assets/<id>/<version>/<path>`.
- **Sandbox:** fresh store per call, fuel budget, epoch-based wall-clock deadline, memory
  ceiling (a total over all memories and tables), a cap on live host-side WASI resources,
  bounded concurrency per plugin and overall (fail fast when the queue is full), a circuit
  breaker that suspends a plugin after repeated faults, locked-down WASI (no filesystem,
  environment, arguments or sockets). Safe on a multi-threaded runtime (both runtime
  flavours run the whole sandbox and lifecycle suites).
- **Clocks:** guests see only coarse clocks: readings are whole milliseconds, each step
  happens at a secret pseudo-random point inside its millisecond (so a guest cannot find an
  exact edge and count loop iterations from it), and the monotonic clock starts at zero for
  every call. Residual channel, accepted: averaging many measurements reduces the noise by
  roughly the square root of the sample count; one call is bounded by its deadline, fuel and
  host-call budget, and plugins can only time operations their capabilities already allow.
- **Outbound HTTPS** (`http:fetch:<host>`): allow-listed DNS names only, public addresses
  only (checked after resolution, then the connection is pinned to those addresses), the
  platform certificate verifier with no way to disable it, SNI and `Host` are the requested
  name, no redirects, no proxies, response size and time caps.
- **Compile cache:** compiled code may be cached on disk (`Runtime::with_compile_cache`).
  wasmtime's own cache is the only safe way to load compiled code, and it does not check an
  entry's contents, so it only ever sees a private working directory into which one entry is
  copied after its digest (vouched for by the plugin's state record), its binding to the
  component and its decompressed code have been checked; after loading, the loaded code
  must equal the checked code. Anything else fails closed: it is recompiled, never run.
  Entries are keyed by wasmtime version and engine configuration, so upgrades miss.
- **Interface:** `wit/plugin.wit` (`corlith:plugin@0.3.0`): the interface `host`, and beside it
  `packages`, `content`, `visitors` and `outside`. Payloads are JSON strings so
  the contract matches the hook bus exactly. Guests are built for `wasm32-wasip2` with
  `wit-bindgen` (the SDK in `sdk/` ships its own copy of the file and is publishable on its
  own); any language with component-model support can target the same world. The host runs
  the current interface version and the ones before it side by side; what counts as a breaking
  change and how long an old version keeps working is in
  [`docs/plugins/interface-stability.md`](plugins/interface-stability.md).
- **Secret settings:** a setting of type `secret` is sealed (AES-256-GCM, a site key of its own)
  before it is stored and bound to its document's name, so neither a database copy, an export nor
  another setting yields it; pages show a placeholder, imports refuse one in the clear. Tested by
  `crates/corlith-kernel/tests/plugin_interface_0_3.rs`.
- **UI:** plugins do not ship JavaScript into the admin. A plugin route returns a declarative
  UI document (headings, text, tables, forms) rendered by one generic frontend page.
- **Publisher pins and revocations** live in the kernel's insert-only `plugin_ledger` table,
  apart from the `plugin_state` row (the database refuses updates and deletes); deleting or
  resetting the state resets no pin. Administrators revoke a publisher key through the
  authority gate (audited); what it signed stops, and security-critical plugins are *held*
  (denying stubs answer their restriction hooks) until an administrator disables or
  uninstalls them, which needs every removed restriction confirmed item by item. Ledger
  appends happen under the authority gate's lock, including what a manager appends while it
  opens (at startup, or rebuilt after another instance's change), so the ledger stays one
  chain across instances. A listing writes nothing: a failed probation's rollback is in
  force at once and recorded by the next gated step (plugin maintenance or a lifecycle
  change; eighth review Y11). The failure wakes the process's plugin watch at once
  (`PluginManager::probation_signal`), whether or not the process runs workers, and the
  kernel keeps it (`FailedProbation`) outside the manager until a gated step has recorded
  it, so a reopen of the manager after another instance's change does not forget it and
  bring the failed version back (ninth review Z3). When the ledger does not verify (a row removed, moved or
  copied, or cut back), the pin replay arrives at may be stale, so every id not pinned again
  after the damage treats an install or activation as a publisher change, and its review
  says so (eighth review Y12). Structure notes on a plugin survive a rejected candidate; only
  running it (an approval or an enable, which list them) clears them (eighth review Y10).
- **Admission by principal class:** the kernel resolves each request's principal once and
  attributes every hook a plugin receives during that request to its class (anonymous,
  authenticated, administrator), so a plugin's time budget, queue and breaker are spent per
  class: anonymous load cannot exhaust what administrators and editors need. Cached plugin
  decisions are forgotten on every change they may depend on, on every instance (a shared
  epoch moved inside the change's transaction and checked once per request).

## Authority changes

Every change of who may do what — accounts, roles, grants, authority-bearing configuration,
plugin trust and capability consent (install, stage, approve, reject, enable, disable,
uninstall, activate, rollback, settings, publisher key revocation) and content structure
(subtype create, update, rename, delete) — goes through one gate
(`corlith_kernel::governance`): under one site-wide lock, in one transaction with its audit
record. Granting a plugin a capability confers authority: a non-administrator grants only
capabilities whose permissions it holds (`governance::plugins::capability_permissions`),
and enabling or approving needs the password re-entered. The audit log is append-only in
the database (triggers) and a hash chain (`corlith audit verify`), and records the client
address and a session digest.

**Trust.** Native modules are compiled in and trusted: they run in the server process with
its privileges. The gate's structural guards are defence in depth against mistakes, not a
sandbox against malicious modules:

- the auth crate's raw mutators need a witness (`corlith_auth::Authorized`) from a
  `GateMint` that the application builder makes, binds the user and role services to and
  moves into the gate (no process-wide mint; a foreign mint's witness is refused);
- modules get a guarded database handle (`AppContext::db`, `corlith_db::Db::guarded`) that
  refuses to write the authority tables, hands out no raw pool and runs no migrations;
  `GovernanceLock::db` is crate-private;
- the tripwire test `authority_writers` parses every non-test item of the workspace with
  `syn` and fails on a write of the authority tables, a raw mutator or plugin lifecycle
  call, or any handling of a witness outside the gate.

Code that opens its own database connection (the settings hold the URL) is bound by
none of this; what binds the database itself is the hardened runtime role
(`corlith db harden`, `database.owner_url`, `database.runtime_role`): on Postgres and
MySQL/MariaDB it has no DDL and cannot change, delete or truncate audit records or ledger
entries. SQLite has no roles and no equivalent. Sandboxed plugins are not trusted at all:
they reach the site only through their granted capabilities.

### Two-step sign-in

Authenticators, recovery codes, enrolment codes and the roles that require them are authority
tables (`two_step_methods`, `two_step_recovery_codes`, `two_step_enrolment_codes`,
`two_step_roles`), changed only through the gate (`governance::two_step`, audited
`user.two_step.*` and `role.two_step`). The design:

- **Codes** (`corlith_auth::two_step`): RFC 6238, HMAC-SHA-1, six digits, 30-second steps, the
  steps either side accepted; a step is accepted only if later than the last one accepted for
  the account, moved by compare-and-swap (replay, also concurrent). Recovery codes and enrolment
  codes are 80-bit, stored as keyed digests (one key per purpose), used up by a conditional
  update or delete (once, also concurrently).
- **Secrets at rest** are sealed with AES-256-GCM under a key derived (HMAC-SHA-256 with a
  purpose label) from the site's two-step key, with the account id as associated data
  (`corlith_auth::SealingKey`, the one sealing mechanism: listing continuations use it too).
  The site key follows the one scheme of per-site keys (`governance::site_key`: random, made
  once under the gate's lock, kept in the kernel's key/value store, like the API token key;
  the unused `app.secret_key` is not involved). A key is made only when nothing is stored: a
  stored key that does not parse is a configuration error, never replaced by itself (what it
  sealed would stop opening); `corlith db site-key-reset` replaces it explicitly, audited
  `site.key_reset`, removing what the old key protected (fifteenth review F6).
- **The pending sign-in** (`corlith_kernel::two_step`): a correct password of an account with
  an authenticator, or of one a role requires it of, replaces the session id and stores only a
  pending sign-in, with a new CSRF token (`session::change_id`); the session has no user, so every principal resolution sees an anonymous
  visitor. It is single-purpose (a code, a proof, or a setup), expires after ten minutes, lives
  in the browser's session only, and is void once the account's credential epoch moves.
  Completing it goes through `sign_in` (crate-private), which replaces the session id again.
- **First enrolment needs more than the password** (fifteenth review F2): an account that must
  set up its first authenticator at sign-in first enters an **enrolment code** — mailed to its
  confirmed address by that sign-in, or issued by an administrator (`user.two_step.reset`) or
  the operator (`corlith user two-step-enrolment-code`). Only then is a secret made, shown in
  the one response to that proof. Whoever only knows the password cannot enrol an
  authenticator of their own; a site that sends no mail issues codes. Nor can they get in the
  owner's way (F18): a mailed code that may still be used is not replaced by another sign-in, and
  one whose message was refused is void at once.
- **The security page** is one implementation in two places (`corlith_admin::two_step::Place`):
  `/admin/account/security` and, for every account, `/account/security`. Both take a person in a
  session of their own (`governance::address::own`), never an agent or a token. It lists the
  account's sessions and ends them (`governance::own_sessions`). They are found by the column
  `user_id` of the session table, ours beside the library's own (`Db::ensure_column` adds it). It
  also lists the links to previews the person made, and withdraws them without a password, since that
  only takes access away.
- **The page a sign-up goes on to** is in the session of the browser that asked and in no mail
  (`session::keep_intended`): anybody can type another person's address, so a mailed link must not
  carry what they chose. The session of a visitor on the way through a sign-up lasts a good day, as
  long as the mailed link with the time it may wait for a mail server. A link opened in another
  browser goes to the ordinary page.
- **Attempts** count per account, per client address and per network in a budget of their own
  (`throttle::TWO_STEP`), with the same admission as passwords (`throttle::admit_client`): a
  correct password and a password reset clear the login failures, never these. Each wrong
  second step is audited `user.two_step.failed` and counted over a day: the account is mailed at
  three, and after ten in a day its authenticator's codes are no longer checked — only a
  recovery code signs it in until the day has passed (F8). Reaching that needs the password.
- **Step-up for privileged changes** (sixteenth review G4): creating and changing accounts
  (roles, email, password, status), role and grant changes and API tokens made through a signed-in
  session need that session to have confirmed it is its account within `STEP_UP_WINDOW` (ten
  minutes: `POST /admin/account/step-up`, the password and, while an authenticator is in force, a
  code of it, under the step-up and second-step budgets); `governance::require_step_up` refuses
  them otherwise (keyed `step_up`; the admin asks in a dialog). Plugin approvals, enabling and
  settings and configuration imports ask for the password themselves and take the second factor
  from that window. The command line and code acting without a session need none. Confirming a
  new authenticator is throttled like a second step and the setup is void after five wrong
  codes (G11); a limited actor changing the address or password of an account that must still
  enrol needs `user.two_step.reset`, and an address change voids the enrolment codes (G10);
  deleting a marked role an administrator holds needs full authority (G9); mailed enrolment
  codes are erased from the job once delivered (G22). Interface overrides
  (`interface.overrides.*`) and configuration-translation overlays (`config_translation.*`)
  are saved like the rest of the configuration — through the authority gate, by holders of
  their restricted permissions, without a step-up: they change wording, not who may do what,
  and granting their permissions already needs one; imported, they are under the import's
  password and second factor.
- **Changes** to one's own authenticator need the password again and, while one is in force, a
  current code of it or a recovery code (step-up, F10); confirming a new one needs the password
  as well as its code, and the binding the browser that started it keeps (F4: a copied session
  cookie alone confirms nothing); the secret is in the response to the start only. They move the
  credential epoch (other sessions and API tokens end; the browser that made the change is
  signed in again), are audited and are mailed to the account. While a role requires it an
  account replaces its authenticator but cannot remove it. A role newly marked as requiring it
  ends the sessions of its members without an authenticator (who then enrol with an enrolment
  code), and only full authority changes the mark of a role an administrator holds
  (`authenticated` included, F11). Resetting someone else's needs the restricted
  `user.two_step.reset` (or full authority), the takeover rule and the actor's own step-up;
  `corlith user two-step-reset` is the operator's lock-out recovery.
- **In the browser** the pages that carry a secret, recovery codes or a token's text are kept
  encrypted in Inertia's history (`encryptHistory`; fifteenth review F5), and so is every page of
  the administration (component `Admin/…`, `InertiaConfig::encrypt_history`; fiftieth review AQ8)
  when `app.base_url` is https or this machine: elsewhere browsers offer no encryption, and the
  client does not finish showing a page that asks for it. So is, under the same condition, every
  other page rendered for a signed-in account (`SharedProps::signed_in`, fifty-second review AS3,
  fifty-fifth review AV2): it is decided by who is asked, not by what the page lists, since each
  carries the account's name, e-mail address and menu in its shared props, an error page, the
  sign-in page and an empty front page included. A partial answer is encrypted like the whole page
  (AV3). So public pages are encrypted for an account too, and going back to one after signing out
  asks the server. What a visitor who is not signed in is shown is not encrypted, but the pages
  that ask for it themselves (the first sentence) and those a package draws
  (`Admin/Plugins/Page`). The key
  is the browser tab's own (`sessionStorage`); without it, going back asks the server.
  - *The browser's own copies* of whole documents are a second history, which that key does not
    lock (fifty-eighth review AY1): the administration and the site are separate documents, so
    ordinary use goes back and forth between them. Every answer that carries a page rendered for a
    signed-in account, or one kept encrypted, therefore forbids every cache to store it
    (`no-store`): document, page object, partial answer and error page alike, decided by the same
    `SharedProps::signed_in`, at any address, and whatever the handler or the page cache said. So
    Back to such a document asks the server. Browsers differ on what `no-store` means for the
    back/forward cache, which keeps a page with its scripts and state, so the client does not rely
    on it (`frontend/src/lib/history-key.ts`, `held-page.ts`). A page of an account is left with its
    message channel open, and Chromium throws a kept page out when a message for it comes: so after
    a sign-out or a sign-in there is none to come back, and Back loads the document (sixtieth
    review BA1). One that was told while it was on the screen had that message too early. So it
    opens a channel of its own as soon as it is told, whose name waits in `sessionStorage`, and
    gives it up once it is up to date again. The document this tab shows next, a new one or one out
    of the back/forward cache, sends a message there at once and once more after a tenth of a second,
    since the page may not be in that cache yet (sixty-third review BD1). For a browser that keeps
    it all the same the page is hidden as it is left (`pagehide`). When it comes back, the mark in `localStorage` is compared with the one its own
    document last acted on, which froze with it. If it is the same, the page is there again at
    once, with what was typed. If it is another one, or `localStorage` cannot be read, the page
    stays hidden while the server is asked. What was typed is kept only if the answer is for the
    account the page was made for; for anybody else, nobody included, the document is loaded again,
    since the frame around a page outlives it and holds a search box and the question for a
    password (BA2). If somebody signs in or out while the server is asked, that answer does not
    count, neither as a page nor when it leads to another document (from the administration to the
    sign-in page), and the page is asked for once more, at its own address (BD4). An answer that
    counted is followed: if the document it leads to is being loaded while somebody signs in, the tab
    ends there, on the sign-in page.
    Where the tab's own storage (`sessionStorage`) cannot be written the document is loaded again
    at once: the client library cannot keep a key there, and never finishes a visit to an encrypted
    page (BA4). A document loaded by Back or Forward, from whatever cache, is drawn only if its entry in the
    history opens with the tab's key and is the same account's; otherwise it is loaded again from
    the server. In the place of a page held back a notice says after a moment that the server is
    being asked, and offers to try again, so nothing stays blank without a connection. The cost: Back
    within the administration is one document and as quick as before, but across the boundary to
    the site the document is asked for again, and what was typed in it is gone, where a browser
    does not keep a `no-store` page whole. Chromium does not once a cookie changed, and the
    session's is renewed with nearly every answer. So with the server's own headers no page of
    an account has been seen to come back whole; what is said here of pages that do was proven in
    Chromium through a proxy that rewrites `no-store` (`frontend/e2e/line.ts`), and with message
    channels taken away for a browser that does not throw a page out. Public pages
    are not rendered on the server for a signed-in account, since the browser would draw that
    markup before any script could look. A document that is not rendered on the server says in a
    `<noscript>` text that it needs JavaScript (BA7), in the request's language, or in English and
    marked as English where that language's catalogue does not have it (BD7); where scripts run
    but fail to load, a line with a link to load the page again appears, at once when the app
    says it cannot start and else after eight seconds (`page-waiting`).
  - *It is replaced*, in the tab concerned, by the first page shown after a sign-in, a sign-out
    or a session found ended because the account was blocked or its password changed
    (`clearHistory`, `corlith_http::session::clear_history`), and by the site's sign-out buttons
    at the click and when the sign-out ends (`frontend/src/lib/session.ts`).
  - *The browser's other tabs* forget their keys at the same moments: when a sign-out button of the
    administration or of the site is pressed and when that sign-out ends, and when the server orders
    one tab to clear its history (decided by the owner, 2026-12-22;
    `frontend/src/lib/history-key.ts`). Running tabs are told by a message (`BroadcastChannel`,
    which every browser the build targets has); its content is ignored. A tab that was frozen, in
    the back/forward cache, discarded or copied from another compares a mark in `localStorage`,
    another one each time, against the one it last acted on, which it keeps beside its key. It does
    so when it is loaded, shown again, goes through its history, asks the server for a page, and
    has shown the answer. The mark is a count that goes up by a random step of 1 to 100 (fifty-sixth
    review AW3): it says about how often somebody signed in or out in this browser, and a plain
    count could come to the same one twice (two tabs at the same moment, or a count begun again
    after the storage was cleared). It is
    never empty, which means "no mark"; where nobody signed in or out, nothing is stored. A tab
    that is told forgets its key and what it fetched ahead, and does nothing else: it tells nobody,
    asks the server for nothing, and keeps its page and what is typed there. The client library
    saves the page on the screen again, under a new key, when a remembered form changes or the
    address' fragment does, also while the next page's code loads; so the tab goes on forgetting
    until a whole page the server was asked for afterwards is on the screen and in the history (not
    merely answered, AW1; nor answered and dropped because another page took the screen while its
    code loaded, fifty-eighth review AY3). The key is then forgotten once more. If that page is one
    kept encrypted, it is saved again under a new key, which stays; a visitor's page, such as the
    sign-in page, is not saved again, and there is no key. If that page's code does not load, the
    `Error` page takes the old one's place with the props of its frame alone, and the tab goes on
    forgetting until the next page. Those props include the account's name, e-mail address and
    menu, which the frame shows; a page that is held back is not replaced by it.
  - *Not covered:* a browser that keeps a `no-store` page whole across a sign-out and does not
    throw it out for a message shows it, when it comes back, as it was last drawn, until it draws
    it anew, hidden: one frame, longer on a slow device (BA1; no browser is known to). So would
    Chromium, if it kept such a page, for one that was on the screen during the sign-out and is
    left for another site, or, on a slow device, returned to before the message of the document
    after it has come (BD1). Hiding it when the navigation away begins would close that, but nothing
    tells a page that the navigation did not happen after all (a download, an answer without
    content, a `mailto:` link): the page would stay hidden, or blink at each of them. A page on the screen stays there, in every tab; a session that merely expires
    clears nothing and tells nobody, until a page finds it ended through a blocked account or a
    changed password; a session ended from elsewhere (another browser, the command line) tells no
    tab of this one until the server orders one to clear its history. A document
    that was being loaded while another tab signed out may still be kept, and restored in that tab.
    Where the browser refuses storage, a tab that did not hear the message does not notice while its
    page is on the screen, and one that did no longer knows it once it goes to another document (a
    page either of them left is asked for again); visits within the administration do not end
    there, only whole documents load. The title and the address of a page held back stay: a title
    can name an unpublished item, as the browser's own list of visited pages does. The preview some browsers show while Back is a
    gesture is a picture they took themselves. A mark can repeat, a few times
    in a hundred at worst, if the shared storage alone was cleared while a tab slept. Private windows
    and other profiles have storage and channels of their own: they are not told, nor need to be,
    having a session of their own. Over
    plain http from another machine nothing is encrypted, so nothing can be forgotten: Back within
    one document shows an account's page again there. Whole documents are asked for again there too.
- **Not covered:** API tokens authenticate without a second step (made from a session with the
  password and the second factor; ended by two-step changes); passkeys and single sign-on (open
  items).

## Content model

- An **entity type** (`content`, `term`, `media`, `menu_link`, `block`, and `card` from the
  kernel's `cards` module: see "Account cards") has **subtypes**
  (`article`, `page`). A subtype has ordered **field definitions**, each of a **field type**
  (`text`, `long_text`, `formatted_text`, `integer`, `decimal`, `boolean`, `datetime`,
  `email`, `url`, `list`, `entity_reference`, `json`, `file`/`image` from the media
  module and `composition` from the composition module) with settings, `required` and
  cardinality. A `formatted_text` value is `{value, format}`: the author's source and a text
  format's name (see "Text formats").
- Storage is one `entities` table with a JSONB `fields` column plus `entity_revisions` and
  the `entity_references` reverse index. Uniform storage keeps the query builder and plugin
  API small. `EntityService` owns the pipeline and reaches storage only through the
  `EntityStorage` / `EntityTransaction` traits (`PgEntityStorage` today), so another
  database or a column-per-field backend plugs in without touching the pipeline
  (`EntityService::with_storage`).
- Subtypes and field definitions are configuration: stored in the `config` table and
  exportable to / importable from YAML for deployment between environments. Imports check
  every document against its registered `ConfigSchema` (subtypes get exactly the
  `SubtypeStore` checks) and fail as a whole with per-file errors, dry run included. Subtypes
  can be renamed (`SubtypeStore::rename` moves the config key, the entities and other
  subtypes' `target_subtypes` in one transaction).
- Save pipeline: `entity.before_save` filter → `entity.normalize_field` filters → core
  validation → `entity.validate` (additive) — all before the write transaction, holding no
  locks — then one transaction that share-locks the subtype document and referenced entities,
  re-checks them and writes row, revision and reference index — then, after commit,
  `entity.inserted`/`entity.updated`, `entity.saved`, `entity.revision_created`
  (`entity.revision_reverted`). Delete: plan reference policies → `entity.before_delete` (veto)
  → one transaction → `entity.deleted`. Reads pass through `entity.load` (one round per
  scope per batch; a reply is held to the field types, and a value of a type that carries
  authority when shown — formatted text, files, references: `FieldType::load_may_rewrite` —
  may be kept or hidden but never changed or added, whatever capability the handler holds:
  tenth review A3/A4); list queries through `entity.restrict_query`, whose handlers can only
  AND restrictions onto the query. Access: role permissions first, then the `entity.access`
  filter.
- **Values are attributed to whoever supplied them** (eleventh review B1). The authority rules
  for values — the media rule (a new file reference needs `media.administer`, or `media.upload`
  and the file's ownership) and the formatted-text rule (the author's formats) — judge the
  principal who started a save, because the principal submitted the values. A value a hook
  handler supplies on the save path (`entity.before_save`, `entity.normalize_field`) is the
  handler's, not the principal's, and a handler holds no such authority of its own. So, for
  every field type whose `load_may_rewrite` is `false` (formatted text, files, images: the
  same marker as the load-reply rule above), every item of the field after the alters must be
  an item the principal submitted or the item already stores; a handler may keep, reorder or
  drop those, and anything else is a validation error on the field. Fields that carry no
  authority (text, numbers, references — whose targets are checked against storage) stay
  alterable. A compiled-in module that must introduce such a value writes it itself
  (`text::as_site`), not through an alter of someone else's save.
- **Hook scopes.** Every entity hook fires as `entity.<event>`, `entity.<type>.<event>` and
  `entity.<type>.<subtype>.<event>` (broad to narrow); subtype and field definition events as
  `subtype.…` / `field.…` with the same scopes. Filters run before the transaction (a
  handler error vetoes `before_save`, `validate`, `before_delete`, `restrict_query`; it is skipped
  for `load`, `normalize_field`); notifications run after commit and are isolated. Nested
  entity operations from handlers are limited to `MAX_HOOK_DEPTH` (8) levels. The full
  payload table is the rustdoc of `corlith_entity::hooks`.
- **A closed bus** (the application dropped: its last owning context closes the bus and drops
  every handler; forty-fourth review AK1, AK2). Whatever needs a handler's answer fails with an
  error, never an ordinary answer: a save's filters, a restricted query, an access decision
  (`EntityAccess::allows` and every path to it), field access, a file scan, an address a
  `path_alias.<type>.generate` handler would alter. The decisions dispatch through
  `HookBus::dispatch_checked`, which checks the bus after copying its handlers, so a bus that
  closes between two scopes of one decision is caught too; `try_filter` and `idle` read the
  registrations the same one way (copy, then check: `HookBus::checked_snapshot`), and the entity
  crate's collected hooks (`validate`, `restrict_query`) go through `dispatch_checked` scope by
  scope (forty-fifth review AL9). So does everyone else who decides on who is subscribed: an
  upload's scan asks `idle` once, `registrations_matching` is an error (whether an entity type
  has access hooks is then "yes", and a page is not cached), and a page's shared props, which
  handlers add to, are an error (`filter_checked`) rather than a page without them
  (forty-seventh review AN1). `providers` is for showing and testing only. Background work meeting a closed bus therefore fails and is
  tried again rather than acting on a "no". A save already past its before-save hooks commits
  whole, with every before-commit step (content records, keys, file uses), but its after-commit
  notifications reach no one and are **lost**, each logged as an error and counted on the bus
  (`HookBus::lost`): the search index's queue, a generated address, a
  plugin's `saved` handler, a cache invalidation. Pages are not served stale for it: a page's
  cache key carries the decision epoch, which every entity write moves inside its own
  transaction (`pages.rs`), so a page rendered before the change is never found after it (other
  cache bins may hold an entry until it expires; ROADMAP Open items). A change of an entity (a
  save, a pending version, its promotion, a deletion) whose task is cancelled (a job's handler
  aborted, a request dropped) from the moment its commit is awaited until its last notification
  is sent loses the rest the same way, logged and counted once (AL11): the guard is made before
  the commit is awaited (`hooks::committing`, forty-seventh review AN8), so a change cancelled
  inside its commit, which the database may or may not have stored, is logged as just that. What
  is not covered: a commit the database applied and answered with an error (a connection lost at
  that moment) is an error to its caller and notifies nobody, unlogged as a loss, and the events
  of a content type's own changes (`subtype.*`, `field.*`) have no such guard. A menu read on a closed
  bus is an error, never an empty menu that would be cached (AL12); a menu whose title handler
  refuses is left out. Dropping an application also stops its job workers' running handlers at
  once and hands their jobs back (`Worker::cancel`) only once each aborted handler has stopped
  (AL11; one that does not stop keeps its lease until that runs out, AN7), so no handler works on after its application's hooks are gone and none runs beside
  another instance's claim of the same job; the command line's `serve` and `jobs work` shut the
  workers down gracefully before that. Requests that may change something run on a task of their
  own (`corlith_http::finish`, the outermost layer of `App::serve_with_shutdown`): a client that
  leaves loses the answer, never half of the change; at most 256 go on like that at once,
  16 of one client address, under the limits they had, and a server that stops waits up to 20
  seconds for them.
- **Stages and pending revisions** (migration `0003_stages`). A row and each revision may carry
  a `stage` label (opaque to the entity crate), a revision names the revision it was made from
  (`parent_id`), and a row may record one **pending revision** (`pending_revision_id`,
  `pending_stage`): a revision newer than the row whose values live in `entity_revisions`
  only. The row stays the current revision — every reader, query, search, cache and public page
  reads it — so a pending revision changes nothing anyone sees. Only `save_pending` writes one
  (the full save pipeline up to `validate`, then a compare-and-swap on the row's current and
  pending revision; no save notification) and only `promote` makes it current (an ordinary
  update that also clears it, compare-and-swap on both); every other save writes the row and
  leaves a pending revision as it is. The stage is not part of `EntityData`, and hook replies
  may not change `stage` or `pending` (`corlith_plugin::hook_policy`). See "Review stages".
- **Reference integrity.** Each reference field has an `on_delete` setting: `restrict`
  (default; refuse while referenced), `set_null` (save referrers without the reference) or
  `cascade` (delete referrers), applied through the normal pipeline with hooks, cycle-safe
  and bounded to `MAX_REFERENCE_CASCADE` entities. `EntityService::references_to(id)` reads
  the index.

## Account cards (`corlith_kernel::cards`)

Accounts have site-defined fields without the entity layer ever reaching their authority.

- **The boundary.** An account's authority — username, email address, password hash,
  status, roles and grants, credential epoch, two-step state, tokens — lives in the auth
  tables behind the authority gate, and nowhere else. Its site-defined fields live in its
  **account card**: an entity of type `card` (registered by the kernel's `cards` module) with
  one subtype, `card.card`, linked one-to-one to the account by the `account_cards` table. **A
  card is an account's only through that link**: a `card` row no link names, or whose
  `owner_id` is not the linked account, is nobody's (never shown, never a byline). The type is
  fixed through `EntityTypeDef`: a second subtype and renaming the subtype are refused, the
  subtype is never deleted (`ConfigSchema::kept`: the subtype store, a document delete and an
  import all ask it; an import whose documents lack the subtype keeps it), and so is any card
  field named like a table or column of the auth schema (`cards::authority_names`, derived
  from `corlith_auth::SCHEMA`, so a new column is covered by itself) — in the shared subtype
  check, so the structure pages, the gate and configuration imports all refuse it. That is a
  naming guard, not a semantic one: a field may still hold what an account types about
  itself. No code copies account data into a card: card hook payloads (`entity.card.*`, in
  process only), rows, revisions and exports hold the card's own fields and the account's id
  only. Cards are never indexed for search, listed (listings, sitemap, feeds, admin content
  lists) or exported as content. Tested by `crates/corlith-kernel/tests/cards.rs`.
- **Access.** `card` is the one entity type closed to every generic path
  (`corlith_core::is_closed_entity_type`, asked by every one of them): the generic entity
  access refuses every operation on a card to every principal, administrators included
  (`Grants::permitted`, `view_restriction`; no `card.*` permissions are declared); no plugin
  capability names it (`entity:read:card` and `entity:write:card` do not parse, so a manifest
  asking for one is refused), no typed `entity.card.*` hook is open to a plugin, and the plugin
  host refuses every card call (`attack_a_plugin_cannot_read_or_write_cards`). Only the
  `cards` module reads and writes cards:
  - *seeing* (`cards::seen`): each field has an **audience** in `card.settings` (default
    `own`); a viewer reaches `own` (the account itself with `cards.edit_own` — a token scoped
    to something else does not — and holders of `user.administer`), `administrators`
    (`user.view`) or `public` (anyone, when the card is public). A field is shown to the
    narrower of its audience and the one its account agreed to (below). Field access
    (`view_fields`) applies on top, hide wins. The display name is shown wherever the card is.
  - *consent* (`cards::Consent`): an account's own save records, with its link, the terms its
    form showed — the pages mode and each field's audience (the narrower of what the form sent
    back and the settings now). A card shows no more than that: when the settings widen (a
    mode switched on, an audience widened), nothing the account typed before is shown more
    widely until it saves its card again; its form says so. Narrowing applies at once.
    Cards saved before consent was recorded agreed to nothing.
  - *public* (`cards::is_public`): never by default (`pages = "hidden"`). A card is public
    when its account is active, the card is turned on (its published state), the account
    agreed to the site's pages mode, and — in `authors` — it has content an anonymous visitor
    may view. `chosen` and `authors` differ in that requirement and in the form proposing a
    new card turned on under `authors` (the account may keep it off). **Only the account
    turns its card on**, with `cards.publish_own` (granted to nobody on install, so an open
    registration publishes no page by itself); anyone else may turn it off, and renaming a card
    that is on turns it off. A blocked, pending or deleted account's card is public to nobody.
  - *files* (`cards::shows_file`; sixty-fifth review BF1, BF4; sixty-sixth review BG3, BG4, *fixes
    written, awaiting independent verification*): a file a card's field shows (a portrait) is
    seen by exactly those who may see that field of that card now: the file's own view check
    (`MediaService::view_right`) asks the same decision as the card's page (`cards::reached`) on every request, for a translation's
    file, too (while its language is enabled and the field per-language). Files uploaded from a
    card form are private, and a save refuses a public file the field does not hold already, so
    nothing else answers for them. Every answer is `private, no-store`. While a card's field
    shows a private file nothing signed is given out for it, to anyone and anywhere (a card's page,
    `getFile`, the library, the page of an item that shows it, too: `MediaService::views`, one
    query for a page of files), since a signed address would outlast the card: its renditions are
    named by plain addresses, which are checked like the file's. An address signed before the card
    showed the file is held to the same check while it does (`MediaService::serve_rendition`,
    `serve`). What is left: an address signed for its uploader (by the library, an upload's answer
    or `getFile`) while no card showed the file answers anyone for the rest of its hour once the
    file is off the card again (replaced, or its card deleted). Whoever sees a file only through a
    card gets a neutral name and no upload time (`MediaService::view_on_card`, `Telling::Contents`
    in the headers); the file's id, a version 7 UUID, still holds the time. A card page with a
    portrait is therefore still cached for anonymous visitors, and the cost lies with the picture:
    deciding about one takes a fixed number of statements by key (nine in the `chosen` mode;
    `authors` adds the question for one published item), however many authors a page names.
    Bylines and lists show no picture. What is not decided by the card: the file's uploader (with
    `media.upload`) and holders of `media.administer` see it at its address as they see any file
    (the library itself needs `admin.access`); an item that shows the same file shows it
    to whoever may view the item. A public file a card held before this rule stays public: the
    form says so and asks for it to be uploaded again.
  - *changing* (`cards::save`): one's own with `cards.edit_own` (granted to `authenticated` on
    install), in the default entry form only (an entry form decides no access), limited to
    `cards::SAVE_BURST` saves at once per account and process; someone else's through
    `governance::run_account_action` — the acting session's step-up, `user.administer` and the
    takeover rule checked under the gate's lock, audited `user.card` (attempted, then
    completed or failed, with the published state). The write itself runs after the lock is
    released (an entity write cannot join the gate's transaction); the checks run again under
    the lock after it, and a change of authority meanwhile is recorded and refused to the
    caller, though written. The values are held to every author rule of a save for the
    principal who saves (text formats, the media writer rule: a portrait upload needs
    `media.upload`; from the form of one's own card, `POST /admin/account/card/files`, it needs
    `cards.edit_own` and no `admin.access`, is always private, is stored under a neutral name and
    opens nothing else of the library; from someone else's card form it is the library's upload,
    which needs `admin.access`). A display name is one line of characters people can see
    (`cards::name::check_name`; sixty-sixth review BG1, BG2, *fix written, awaiting independent
    verification*): control characters, line breaks, every character that changes the direction
    of text and other unseen ones are refused, but for variation selectors, joiners and flag tags
    exactly where the script or the emoji before them is written with them (by Unicode's
    character data, the `icu_properties` crate); so are more than six marks on one character and
    a name of nothing but marks. A name stored before the rule stays until its card is saved
    again. A card is created at its first save (nothing is migrated): its row,
    then its link in a transaction that holds the account's row, so an account deleted or
    blocked meanwhile gets none. Only the newest `cards::KEPT_REVISIONS` revisions of a card
    are kept (cards have no history page). A save of a card that is public neither before nor
    after it moves no shared change counter; it drops only the card's own cache entries.
- **Removal.** Deleting an account removes its link in the gate's transaction (the card is
  nobody's from that commit), then deletes the card (its files' usage is released as for any
  item, then collected under the media rules). An hourly job (`cards.sweep`) deletes every
  card row no link names, older than ten minutes. Blocking or unblocking moves the shared
  change counter (every gate change does) and invalidates the card's tag.
- **Surfaces.** `Site/Card` at `/cards/<card id>` (the same 404 for unknown ids, ids of other
  things and cards the visitor may not see; cached for anonymous visitors like every public
  page; never indexed: `noindex` and `X-Robots-Tag`), `Admin/People/Card`
  (`/admin/account/card` for one's own — no `admin.access` needed, though only the admin's
  account menu links it — and `/admin/people/<id>/card`), `Admin/People/CardSettings`
  (`cards.administer`, restricted, audited `card.settings.update`, imported and exported as
  `card.settings`), the web API's `GET /api/v1/cards/{id}`. **Bylines**: public pages (front
  page, item, term and listing pages) and the web API name an item's owner only by its byline
  — a public card's display name and page while `card.settings.bylines` is on — and never by
  username (an API caller with `admin.access` and `user.view` still gets the username; the
  admin's previews and content, media and dashboard lists show usernames to editors).
- **Languages** (`cards::save_translation`, `delete_translation`, `translations`): a card may
  have a translation per other language of the site — a row of the card type whose
  `translation_of` names the card, holding its display name and the values of the card fields
  marked per-language — written and read **only by the cards module** (the generic translation
  machinery refuses cards like every generic path: `generic_entry_points_refuse_cards`). Shared
  fields are refused in a translation; it has no published state of its own. Its writers are
  the card's, under the card's rules (own: `cards.edit_own`, the same save budget; someone
  else's: `run_account_action`, audited `user.card` with the language, never renaming it).
  **A card is shown in a language exactly as far as the card is** (`cards::seen`, bylines):
  public state, audiences, consent and field access are decided on the card, then the
  translation in the request's language or its fallbacks supplies the name and per-language
  values (`translation::complete`, under the card's id). Its revisions are trimmed in its own
  save's transaction; it is deleted with its card (the entity layer's delete of an original
  takes its translations in the same transaction) and never by the orphan sweep (which takes
  originals only). The card form switches languages (`?language=<code>`; per-language fields
  only) and removes a translation (`DELETE`). Tested by
  `crates/corlith-kernel/tests/card_translations.rs` and `crates/corlith-admin/tests/cards.rs`.
- **Finding a card.** The people list links the card of each account that has one: its readers
  hold `user.view`, which reaches every card (`cards::reach_of`). `GET /api/v1/me` names the
  caller's own card to a credential that reaches it.
- **Not done**: the open items in `docs/ROADMAP.md`.

## HTTP and frontend

The server implements the Inertia protocol (v3) and the browser uses the MIT-licensed
`@inertiajs/react` client: controllers return a component name plus props, with no separate
REST layer for the UI.

- Full visit: HTML shell with `<script data-page="app" type="application/json">` and Vite
  tags from `.vite/manifest.json` (or the dev server).
- Inertia visit (`X-Inertia: true`): JSON page object, `Vary: X-Inertia`; 409 +
  `X-Inertia-Location` on asset version mismatch (GET only); 302 → 303 after
  PUT/PATCH/DELETE; partial reloads; `errors` prop always present.
- Sessions in the site's database. CSRF: session token mirrored to a readable `XSRF-TOKEN`
  cookie and required as `X-XSRF-TOKEN` on unsafe methods, plus `SameSite=Lax` and an `Origin`
  check. No route is exempt, and a request without a session has no token to match, so it is
  refused. The site's own client sends a request refused with the code `csrf` once more, with
  the token the refusal set (`frontend/src/lib/csrf.ts`; streamed requests and uploads:
  `stream.ts`, `upload.ts`), so what was typed is not lost.
- A form is read before its handler asks for permission, so it is small: 64 KiB
  (`corlith_kernel::Input`). The forms that send whole texts, designs, lists or trees take a
  `LargeInput`, 2 MiB, which reads nothing unless an account is signed in; they are listed in
  `crates/corlith-admin/tests/form_limits.rs`, which fails for one that is not, and for a route that
  reads a body in another way. More is answered on the form, as an error of its own, and is not kept.
  Uploads and imports ask for permission first and have limits of their own.
- Input that is refused leads back to the page it came from: the one the site's client names in
  `X-Corlith-From` (path and query), else a same-origin `Referer`, else `/`. Pages about
  credentials send no `Referer`. The header is believed only for a path of this site
  (`corlith_http::url::local_path`).
- **Cookies** (*written, awaiting independent verification*). For itself the site sets two:
  `corlith_session` (the session's id; `HttpOnly`) and `XSRF-TOKEN` (that session's CSRF token;
  readable by scripts). Both are `Path=/; SameSite=Lax`, for the host name alone (no `Domain`),
  `Secure` when the configured base URL is https, with a `Max-Age` of two hours: closing the
  browser does not end them. They are a pair, made one in `corlith_http::csrf::with_sessions` around the session
  layer of the pages and of the web API: an answer that sets one sets the other, for the same
  time.

  Packages add none of their own; for them the site sets two more, each sealed, `HttpOnly` and
  otherwise like these, and only on the answer to a request that changes something:
  `corlith-guest-<package>` (a random id of a visitor without an account, 30 days; removed when
  they sign in) and `corlith-seen-<package>` (what this browser took part in, at most 365 days).
  An answer that sets one is `private, no-store` (`corlith_kernel::plugin_visitors`). Erasing a
  person's data (`corlith_kernel::plugin_personal`) ends their guest ids, so a cookie that is
  left counts no more.

  **Set.** A visitor who has no session gets both from exactly these answers:
  - a page that may hold a form that posts: every page rendered with `Inertia::render`, except
    those whose handler says it holds none (`Inertia::without_forms`). So: sign-in, its second
    step, sign-up, email confirmation, the two password-reset pages, a plugin's page whose
    document holds a form that posts, and any page of a module that does not say otherwise (the
    default is a form that works);
  - the redirect to the sign-in page from a page that needs an account (the session keeps the
    address to return to);
  - the refusal (403) of any request that would change something and carries no valid token, a
    script's or a crawler's included, so that sending it again works. **Not** when the request
    comes from another site: an `Origin` that is not the site's (`null` included), or a
    `Sec-Fetch-Site` of `cross-site` or `same-site`. Such a request arrives without the
    visitor's cookies, and a new session would replace the one they are signed in with. A
    request with neither header is not taken for another site's: browsers send `Origin` with
    every post across sites, and a program without it has no session to lose;
  - an answer that keeps something for the next page: a message, form errors, typed input.

  An answer with a server error (5xx) sets neither, whatever its handler wrote.

  Nothing else sets one: the home page, items, terms, listings, search (its form is a `GET`),
  account cards, a plugin's page without a form that posts, error pages, plain redirects,
  `robots.txt`, sitemaps, feeds, files and the web API answer without a cookie and store no
  session (`crates/corlith-admin/tests/anonymous_cookies.rs`, over every `CachedPage`).

  **Changed.** Signing in, reaching the second step of a sign-in, and signing out each give the
  session a new id; signing in and signing out also give it a new token. So does a change on the
  account's security page that ends the account's other sessions. The old id names nothing
  afterwards, whatever requests that read the session before still do: a store's `save` changes a
  row that exists and never makes one (`corlith_http::session`, on every database and in memory).
  Such a late request is answered as it would have been, and its answer neither sets nor removes
  a cookie, since the browser may hold a newer session by then (`csrf::with_sessions`).

  The same holds for a request that comes only after the change but left the browser before its
  answer, and so names the old id. Without more, the server would find no session and start an empty
  one, or remove the cookies, and that answer would take the new session away again: somebody who had
  just signed in was signed out without a word (sixty-third review BD3). So a session that gets a
  new id because somebody signed in, reached the second step or changed their security settings
  (`session::change_id`, and `session::start_over` where another account was signed in until then) is remembered as replaced for ten seconds (`REPLACED_FOR`): in the session
  table, so for every server, as a row of its own with nothing in it. It neither says what came
  instead nor can be used as a session. The old id names nobody, a request that needs a token is
  refused, and no answer to it says anything about a cookie. After a sign-out nothing is remembered:
  whoever still names that session is to drop it. The price: a browser that never got the answer to
  its sign-in (the connection broke) cannot start another session before the ten seconds are over.
  Not covered is an answer made *before* the sign-in that arrives after the sign-in's and renews the
  old session's cookies, nor a request that names a session signed out of when a sign-in follows
  before its answer has come.

  Two kinds of late request are not answered so. A sign-in under way goes on, whatever ended the
  session it began with: it sets both cookies, for a session of its own. And a sign-out that finds
  its session ended by another request (a sign-in in another tab, a second click) is refused with
  the code `csrf`, as it would be a moment later, and sets no cookie (`session::sign_out`,
  fiftieth review AQ6). The site's own client sends it once more with the cookies the browser has
  by then, which ends the session they name. If the other answer has still not arrived, the
  second attempt names a session that is gone. It is refused too, but after another sign-out that
  refusal sets the cookies of a new session, and the client sends the sign-out a third and last time
  (`frontend/src/lib/csrf.ts`, fifty-second review AS2). After a sign-in it sets none (BD3), so the
  third attempt succeeds only if the sign-in's answer has come by then. An accepted sign-out has
  ended whatever session the browser named, so the page after it never says "signed out" to somebody who was
  still signed in at that moment; refused a third time, the visitor sees the error, and is signed in
  by the other tab's answer when it comes. What remains is a sign-in of another tab that is still
  under way when the sign-out is accepted: it signs the browser in, as after any sign-out. The
  sign-out buttons are disabled while their sign-out runs, so a second click makes no second one.

  The stored session is deleted before anything else changes. When the store fails at that, the
  answer is an error, the visitor is still signed in and can try again. When it fails later, as
  the session is stored under its new id, the answer is an error too, but the old session is
  gone: the visitor is signed out.

  A session whose account was blocked, or whose password changed, is signed out by the next
  request that brings it and looks the account up: every page, and the web API without a token of
  its own. After signing out the browser holds a new session with nobody in it, which carries the
  order to clear the browser's history to the next page. When the page that finds a session ended
  is itself that next page and keeps nothing (a public page), it carries the order, no session is
  stored and the same answer removes both cookies (fiftieth review AQ7). The site's own sign-out
  buttons clear the history themselves as well, because a request that reaches the server
  after the sign-out with the old cookie finds no session, and its answer, if it arrives last,
  removes the new pair and that order with it.

  **Renewed**, both for two hours from then: by every page shown while a session exists, whoever
  the visitor is, by any answer that changes what the session holds, and by any page-side answer
  to a browser whose `XSRF-TOKEN` is missing or another. Not by an answer with a server error,
  which also saves nothing (a waiting message goes on waiting), by the refusal of another site's
  request, by one given before the session is read (below), by one whose session has ended
  meanwhile, or by a region of a plugin's page that asks for itself again
  (`X-Corlith-Region: refresh`): a page left open keeps nobody signed in. Files, feeds, JSON and plain redirects otherwise renew nothing. A session ends two
  hours after its last renewal.

  **Removed.** By an answer that reads the session, when the session cookie names no live session
  (it is never adopted) and the answer starts none: the session cookie, and `XSRF-TOKEN` if the
  browser sent it. `XSRF-TOKEN` alone, by the next answer of any kind, the web API's included,
  when it comes without a session cookie. Two exceptions. An answer given before the session is
  read leaves a session cookie, and the token beside it, as they are: those are the web API's to a
  request with an `Authorization` header or refused before its credentials are read, and the
  pages' 409 for an outdated frontend and refusals of a body too large. And when a request whose
  session cookie is dead, or that ended its session itself, writes to a session and then fails
  with a server error, only the token is
  removed; the session cookie goes with the next answer. Built assets, theme files, message
  catalogues and the health check are outside the session layer: they never set or remove a
  cookie.

  **Stored.** The session's row: a digest of its id, its end (two hours after its last renewal)
  and what it holds, which is the token and, when there is any, the account signed in with its
  credential epoch, a pending sign-in, the last step-up, a setup of an authenticator, a theme
  preview, the address to return to, the order to clear the browser's history, and messages, form
  errors and typed input until a page shows them. Typed input can be personal (the e-mail address
  of a refused sign-in); fields are left out by name (those named like a password, token or other
  secret), so a secret typed into a field with an ordinary name is kept until then. It holds no
  IP address. Rows past their end are not read and are deleted hourly
  (`kernel.sessions_cleanup`), while a worker runs. (An application built for tests keeps its
  sessions in memory, unless it asks for the database.) The audit log
  keeps, for each change made through a session, the client's address and another digest of the
  session id; it is not deleted with the session.
- Shared props (`auth`, `flash`, `errors`, `site`, `menu`) pass through the `page.props`
  filter so modules and plugins can add to them.

## Caching (`corlith-cache`)

- **API.** `Cache` hands out `CacheBin`s; every operation goes through a bin, which binds
  its name. Entries are bytes (serde helpers on top) with a TTL and `Tag`s; negative
  entries (`Cached::Absent`); `get_or_compute` is single-flight per key in a process, with
  a timeout after which a waiter computes itself. The only writes are closures the cache
  runs after taking the invalidation `Snapshot` itself — `get_or_compute`,
  `get_or_compute_json`, `get_or_render` — so no caller can take the snapshot after
  reading its data (fourth review F10c): the raw snapshot and `set*` methods, the backend
  handle and `Entry` construction are not public (the crate's own tests reach them
  through the `testing` feature's `RawWrites`, never enabled in production). Plain keys and rendered-output keys live in separate namespaces
  of a bin. A cached value that no longer deserializes (an older shape) is a miss and is
  dropped. A **confined** bin (for a sandboxed package) lives in its own namespace (the
  confined bin `render` is not the trusted bin `render`), has entry/byte quotas, never
  evicts other bins' entries (the memory tier makes room only from its own), may
  invalidate only its own `bin:~<name>:…` tags and only so many per minute (so it cannot
  overflow the tag tracker, which would invalidate every bin).
- **Lifetimes from inputs.** An input that changes with time alone (a listing's "within the
  last N days") is declared with `corlith_cache::valid_until(at)` while a value is computed: the
  cache stores that value no longer, and the bound travels outwards — a value computed from
  another, whether that one was computed in the same task, read from the cache (its expiry) or
  received as a single-flight follower, expires no later than it (`lifetime`, task-local). What
  leaves the server says so too (thirty-first review X1): a rendered page's max-age at render,
  and on a page-cache hit the time the entry has **left** (never the lifetime it had when it was
  stored); a page rendered without the cache (signed-in, past the variant cap, after a cache
  failure) runs in `lifetime::bounded` and is capped the same way (`lifetime::capped`); feeds and
  sitemaps (`PageCache::public_document`) send no more than what computing them declared.
  Limits: bounds are wall-clock times (stored with the entry and compared by every instance), so
  a system clock stepped back by Δ lengthens every bound by Δ and instances with skewed clocks
  apply a bound that far apart; within one process the memory tiers (memory and chain backends)
  measure what an entry has left on the clock's monotonic reading (`memory::deadline`), so a wall
  clock stepped back does not lengthen what a process serves from memory (only the database tier,
  compared across instances, follows the wall clock). Every value bounded by one listing expires on the same
  minute boundary: a listing piece in a site-wide zone caps every page at under 60 s and makes
  the page cache recompute together each minute (single flight per key bounds the work), and a
  render that finishes in a minute's last second is not stored. No floor or jitter is added: a
  floor of F seconds would serve an aged-out item for up to F seconds more, and jitter could only
  shorten bounds. The scope is task-local: work moved to another task (`tokio::spawn`,
  `spawn_blocking`) declares nothing to it, so listing work never leaves its task — the kernel's
  `listing_work_never_leaves_its_task` fails if listing code spawns.
- **Failed invalidations.** A failed invalidation stays pending in its `Cache`, is
  retried before every read (and by `Cache::retry_pending`), and until it lands every
  read misses; too many pending tags collapse into `invalidate_all`. For durability across
  a crash, `Cache::invalidate_in(tx, tags)` records the invalidation inside the change's
  own transaction (database and chain backends).
- **Tags.** `entity:<type>:<id>`, `entity_list:<type>[:<subtype>]`, `config:<name>`.
  `corlith_cache::invalidation` maps `entity.saved`/`deleted` and `subtype.*` (after
  commit) to invalidations; the kernel registers it.
- **Invalidation across instances.** One sequence number and a version per tag live in the
  database. Invalidating increments the sequence once and stamps each tag with it: O(tags).
  An entry stores the sequence read *before* its value was computed; it is valid while no
  tag has a newer version (and it is above the floor that pruning raises when it compacts
  old tag rows). The database tier checks this on every read (tag versions before the floor, so a concurrent prune cannot hide a version); the chain backend's memory
  tier checks against versions it syncs at most every `sync_interval`, which bounds
  staleness. **Security property:** an entry whose tag was invalidated by a commit at `T` is
  never served by any instance once `sync_interval` (1 s by default) has passed after `T` on
  that instance's monotonic clock — so what a change hides is hidden everywhere within 1 s. It
  rests on three things, each tested: a sync is complete up to the sequence it applies (it reads
  every tag row above its cursor with no upper bound, so a tag invalidated again between its two
  reads is not lost: thirtieth review W1, `a_sync_between_two_invalidations_of_a_tag_sees_them`);
  the interval is measured on the clock's monotonic reading, so a wall clock stepped back does
  not postpone syncing (W2, `a_wall_clock_stepped_back_does_not_suspend_syncing`); and a sync
  that fails fails the read. Before the W1 fix an instance could keep serving such an entry from
  memory for one more interval per missed sync. The chain backend
  stamps what it computes with the sequence its view was synced at, not the database's
  sequence now (syncing first when one of its own invalidations is ahead of that view): a value
  computed within the window from a stale memory read — a page rendered from settings another
  instance changed a moment ago — is then invalid once the window has passed, on every instance
  and in the database tier, instead of standing until the next change (twenty-ninth review,
  found by the harness at the default interval).
- **Backends.** Memory (LRU bounded by entries and bytes, globally and per bin), database
  (all four databases; `prune` for a scheduled job), chain (memory in front of the
  database), null. Time is injectable (`Clock`: a wall reading for expiry and retention, a
  monotonic one for intervals). The kernel's clock (`AppContext::clock`, the system clock unless
  a test sets it with `AppBuilder::clock`) is the clock of the cache, of files' times (signed-URL
  expiry, the grace period of garbage collection), of listings' "within the last N days" and of
  the cache prune. Security time checks — sessions, API tokens, two-step codes, step-up and rate
  limits — read the system or database clock directly, as do schedules (thirty-first review).
- **Rendered output.** `CacheMetadata { tags, contexts, max_age }` merges as fragments
  compose (union, shortest max-age; max-age 0 poisons the page). Keys include the value of
  every context (a context without a value means "do not cache"), so output that varies by
  user, permissions, session or cookie is never served to another principal.
  `get_or_render` stores the output with its metadata (so a hit still yields the
  headers) under the snapshot it took before rendering. Every context has a `Source` (URL,
  header, cookie, session, principal, or undeclared), and both the key and the HTTP
  policy derive from it (fourth review F10d): `public` only when every source is the URL
  or an `Accept`, `Accept-Encoding` or `Accept-Language` header, with `Vary` naming every
  header; anything else — user, permissions, session, cookies, `Authorization` or any
  other header, and a language or theme whose source is not declared (bare `language`,
  `theme`; declare `language@url`, `language@header:accept-language`, `theme@cookie:<n>`,
  …) — is `private` with `Vary: cookie`, and uncacheable output `no-store`. A fragment must declare a
  context for every branch it takes on it, including the branch that does not use it.

- **In the kernel** (`corlith_kernel::pages`). The application owns one `Cache`, built from
  `[cache]` (`backend` none / memory / database / chain, memory limits, `sync_interval_ms`,
  `flight_timeout_ms`, `tag_retention_secs`) over a database handle that cannot write the
  authority tables; the cache schema is applied through the normal module-migration path
  (`CacheModule`) on all four databases. Only the closure-style writes are used, and the
  `testing` feature is never enabled. The crate's hook handlers are registered on the bus
  (provider `cache`); the `subtype.*` ones run on a task of their own, because subtype events
  fire inside the authority gate's transaction, where a handler needing a connection would
  wait for the transaction that waits for it (a pool of one deadlocks; a test pins it).
  - *Inside the committing transaction.* Every change that passes the authority gate
    (accounts, roles, grants, subtypes, plugins, configuration import, the site settings)
    ends in `GovernanceLock::release`, which tags `kernel:authority` with
    `Cache::invalidate_in` last in the transaction: the change and the invalidation commit
    together or not at all, on every instance, even if the process dies right after the
    commit. Entity writes run in `corlith-entity`'s own transaction, which only accepts a
    fixed marker statement; it moves the shared change counter (the `decision_epoch` row, a counter
    of its own, never the gate's lock row: the *decision epoch*, moved by every entity write and
    every gate change as the last write before the commit, so an entity write never waits for the
    gate and no lock order can invert), and cached pages carry that counter in their key, so a
    page rendered before any such change is never found after it. Pages of earlier epochs are
    deleted as the epoch moves (`cache.page_evict_interval_secs`), the variants of one page
    per path are bounded, and an offset is moved to a real page before it becomes part of a key. (The entity tags are also invalidated after the commit by the
    hook handlers; recording them inside the entity transaction needs a hook in
    `corlith-entity`: an open item.)
  - *What is cached.* Anonymous visitors' `Site/Home` and `Site/Entity` props, through
    `get_or_render`, with the tags of what they were built from (`entity:*`,
    `entity_list:*`, `config:*`, `kernel:authority`) and the contexts `url.path` and
    `url.query` (valued from the canonical URL: only `offset` counts, every spelling of an
    entity id is one entry). The visitor's envelope — shared props, flash messages, form
    errors, the nonce — is built per response. Signed-in visitors, pages rendered while a
    plugin is installed, and pages while a module outside the kernel subscribes to the
    entity read hooks are rendered without the cache. The site settings (`AppContext::site`)
    are cached too, tagged with their document and `kernel:authority`. Principal resolution
    and subtype definitions are not (see the open items).
  - *Headers.* `Cache-Control` and `Vary` come from `CacheMetadata::http_policy` of the
    page merged with the envelope's metadata (`user`, `session`): never `public`, `Vary:
    Cookie`, and `max-age` capped by `cache.page_http_max_age_secs` (default 0: `no-store`).
    A page rendered for a signed-in account is `private, no-store` whatever these say
    (fifty-eighth review AY1).
    Outermost, after the session layer (`corlith_http::security::default_cache_control`):
    a response nobody gave a policy gets `no-store` (dynamic JSON, redirects, form answers),
    and one that carries `Set-Cookie` with a policy that is neither `private` nor `no-store`
    becomes `no-store`, so no shared cache keeps a session cookie (seventh review X9).
    Pages keep their `private` policies and static assets their long one. The public documents
    the same for every visitor — `robots.txt`, the sitemaps, listing feeds — are `public,
    max-age=N` with N `cache.page_http_max_age_secs`, and at 0 (the default) `no-cache` with an
    `ETag` (a `304` when unchanged), so no shared cache keeps an unpublished item's title or
    address after the server stopped showing it (`PageCache::public_document`, twenty-ninth
    review V7).
  - *Operations.* `DatabaseBackend::prune` is the `kernel.cache_prune` schedule; failed
    invalidations are retried by a loop of each process (the pending set is process-local)
    and reported by `/healthz` (`cache: N pending invalidation(s)`); `corlith cache clear`
    and the admin's "Clear caches" action call `Cache::invalidate_all` and are audited.
  - *The harness.* `crates/corlith-admin/tests/cache_surfaces.rs` (its table in
    `cache_surfaces/table.rs`) lists every cached surface — the cache calls each covers by file
    and key as written, and each kind of cached page (`pages::CachedPage`, matched exhaustively,
    in the site language and in French) — with its inputs. For each input it reads the surface on
    the first of two instances sharing one database until a read is served from the surface's own
    cache entry with nothing computed (`corlith_cache::observe`, a test-only feature), changes the
    input through the normal write path on the second, and requires what the input's expectation
    says: for a change that hides something, the protected text is absent and the status is the
    access rule's (for bylines turned off, the rule's own condition too: no owner at all); for a
    change of a value, the new value is shown and the old one is not; for an unrelated change,
    the surface is still served from the cache. Every surface runs at `cache.sync_interval_ms =
    0` and at the production default (1 s), where the expectation must hold once the interval has
    passed after the change, a read made within it included. Listing criteria relative to now
    run on a manual kernel clock, and signed-in pages of every kind are shown never to touch the
    page cache, in tests of their own. **What the tripwire guarantees** (thirtieth review W3): it
    scans the running source of every crate (whole files, less inline test module bodies and
    declared test module files) and counts, per file and key as written, the textual call sites
    of the cache — computing calls and plain reads, method calls on a bin and fully qualified
    `CacheBin::…(&bin, key, …)` calls — every bin made, and, one level out, every call of a
    function whose cache key is made from one of its parameters (directly or through a local
    bound from one: `PathService::found`, `cached_sitemap`, `PageCache::render`, …) and every
    invocation of a macro holding a cache call; it fails when one is added, moved or removed
    without the tables following. It does not see a call through a function pointer, trait
    object or closure handed elsewhere, a caller of a caller, or a method called through a name
    its type is not held under in the source; each of these is a known miss in the scanner's own
    self-test (`the_scanners_known_blind_spots_are_misses`: a caller of a caller, a key bound by
    a loop or closure, an inferred binding, an angle-bracketed path, a plain read on an inferred
    local bin, generated code), which fails if the scanner starts to see one. Process-local caches outside `corlith-cache`: the
    plugin decision cache (tested in the plugin and kernel crates), compiled themes and tokens
    (the theme surfaces' inputs), rendered text's memory (the rendered text surface, served from
    it), the interface package catalogues (compared with the running package versions on every
    request, the catalogue route included, and compared, loaded and stored as one step under one
    lock with the versions they were read from, so two syncs racing a change cannot keep a removed
    package's wording: thirty-first review X2; installed, overridden, upgraded and removed on
    another instance in `admin/tests/interface.rs`) and the per-request principal; the theme's logo is cached through
    `corlith-cache`, and files collected as garbage invalidate the authority tag as a deletion (the logo itself is a use of
    its file, never collected: thirty-first review X3)
    through the gate does (thirtieth review W8). What the harness does not exercise is in its
    module documentation.

## Files and media (`corlith-media`)

- **Storage.** The streaming `Storage` trait (put/get with ranges/delete/exists/metadata).
  `LocalStorage`: keys are generated (`files/<xx>/<file id>`,
  `renditions/<rendition>/<digest>/<file id>.<ext>`), validated segment by segment, so paths can
  never leave the root; atomic temp-file-and-rename writes; files `0640` and directories below
  the root `0750` on Unix; keep the
  root outside any web root, and let no one but the server write to it: links put there are
  refused where they lead out of the root (its directory of temporary files may not be one at
  all, forty-ninth review AP1), an opened file is compared with the one its path leads to, and
  the module says what a swap made at the right moment can still do (AP2, ROADMAP). `S3Storage` (Apache Arrow `object_store`): path-style or
  virtual-host style, multipart above 8 MiB, plain HTTP only when allowed explicitly.
- **Uploads** (`MediaService::upload`): streamed to a private staging directory with the
  size limit enforced while reading; the type is sniffed from the bytes and must be on
  the allow-list and agree with the declared type and the extension; HTML, XML, scripts,
  executables and legacy Office files are refused everywhere; SVG only after a strict
  check (real XML parsing, then an allow-list of SVG-namespace elements and attributes
  resolved by namespace; no DTD, entities, instructions, CDATA, scripts, styles, links,
  animation, `foreignObject`, event attributes, non-fragment `href` or CSS `url()`), and
  always served as a download; the display name is sanitised (never a path); scanner
  trait plus the `file.scan` hook, whose handlers each see the original subject (not a
  chain), so any refusal wins and none can clear another's verdict (fails closed on
  errors, missing verdicts and a closed bus); per-user and per-site quotas under a row
  lock; duplicates by content hash only among one signed-in owner's files of the same
  visibility (never across owners or visibility, never for anonymous uploads, so the
  response never reveals whether someone else uploaded the content).
- **Images** (`image`). Every job is bounded before decoding and while decoding: header
  dimensions; the container structure walked without decoding (GIF frames, APNG `acTL`,
  WebP `ANMF`: frame count, canvas × frames, frames inside the canvas); the job's whole
  working set (input, decoder buffers, decoded image, rotation, each rendition operation's
  intermediates, encoder) estimated per format and checked against `max_alloc_bytes`
  (decoders also run with that limit); JPEG scans and frame headers walked too (more than
  one frame header, or more than `max_scans` scans, is refused); a cost model (ns per
  pixel per step and format, times JPEG scans, scaled by `throughput_percent`) refuses a
  job that cannot finish within `max_millis` before any pixel is decoded and admits each
  later step only while the rest of the budget covers it, since codec compute cannot be
  interrupted (fourth review F10b; `review4::f10b_the_cost_model_is_an_upper_bound` checks
  it against measured time); a wall-clock deadline on every read and write.
  Animations are flattened to the first frame by default (`Animation::Flatten`; `Keep`
  streams GIF frames one at a time; `Refuse`). Encoders run at bounded effort (GIF speed
  10, fast PNG). Image work runs under `ImageWork`: a site-wide running limit, a bounded
  waiting line (then `409` busy), a per-requester limit (each signed-in uploader, each
  anonymous client by `ClientKey` — IPv4 address or IPv6 /64 — and derivative generation)
  and per-class caps (anonymous, derivatives, users) kept below the running limit, with
  `anonymous + derivatives` below it too, so no requester or class holds every slot and
  signed-in users always keep one (fourth review F10a); a slot is held until the blocking
  job ends, and a watchdog answers the caller at the deadline plus `WATCHDOG_GRACE`. `tests/hostile_images.rs` measures a hostile-image corpus at the
  allocator. Images are re-encoded on upload, which drops EXIF (GPS), XMP and comments and
  applies the orientation. Derivatives are named `ImageRendition`s ("scale and crop" crops
  first, so no intermediate exceeds the source or target), served only for URLs the site
  signed (rendition, rendering digest and file id; private files' URLs expire), generated
  within the limits above, single flight, stored and recorded with the file. A picture none can be
  made of is refused for five minutes without another try (`derivatives::REFUSED_FOR`; per
  process, tenth review A7). Only what the picture itself decides is remembered so: its form, its
  limits, a cost beyond the whole budget. Work that ran out of time is tried again with the next page
  (seventy-seventh review BR6).
- **Records.** `files` (backend, key, size, SHA-256, sniffed type, owner, visibility,
  temporary/permanent), `file_references` (what names a file → the file), `file_derivatives`,
  `file_quota`. Entity hooks validate references (existence, ownership of newly attached
  files, field type/size/dimension settings) and keep usage; temporary files nothing names
  are collected after a grace period by `FileStore::collect_garbage`.
- **What is in use** (thirty-first review X3; thirty-second review Y1–Y6). Collection keeps a file
  while any row of `file_references` names it (`files.rs` `unused`, applied by collection's
  selection and its deleting statement). Rows: an entity field showing the file (the only kind
  through which a viewer of the item may be served a private file: `FileReference::shows`); a
  value naming it (formatted text — read through the text pipeline, as its format renders it
  and as written — links, URLs and ids anywhere in an item's values: a name a save
  *introduces* is `~named` when that save's writer may attach the file and `~cited` otherwise
  (one that a save naming more than `MAX_PINNING_CANDIDATES` introduces is `~undecided`, with
  the account that introduced it, and decided by the next save that can be read in full with
  that account's rights as they are then, whoever saves — thirty-fifth review AB5),
  and a name already recorded for the item keeps the marker it had whoever saves later, so a
  moderator's publish or an administrator's typo fix never turns a citation into a pin, nor a
  save by someone who may not attach the file demotes a name in use (thirty-third review Z1); a
  value naming more than `hooks::MAX_PINNING_CANDIDATES` candidates newly pins nothing); a
  revision naming
  it (`~revision`, held by the revision itself — `entity_type` `~revision`, `entity_id` the
  revision's id — so a trimmed or deleted revision keeps nothing: released in the item's delete
  transaction, or by a statement before the next collection that checks the revision is gone);
  and a holder that is not an entity (`~kept`: configuration documents, key/value entries,
  redirects; `~draft`: working copies). Every row is selected by holder kind and id together
  (Y6). **Deletion through the library** is refused only by a live use — any row but
  `KEEPS_ONLY` (`~revision`, `~cited`, `~draft`) — so history, an unsaved copy or text whose
  name was introduced by someone who could not attach the file never pins it against its owner
  (Y1, Z1). Deleting a file such text names leaves the text showing a missing image or a dead
  link: the library's usage list tells the deleter how many places they may not see name it,
  and `media.delete`'s audit record counts what named the file by kind (`named_by`); whether
  such a deletion should be refused instead is an owner decision (ROADMAP). What a value names is
  read by one function
  (`corlith_media::named_files`): any string holding a file's id in any spelling once decoded
  (hyphenated or 32 hex digits, braced, `urn:uuid:`; as written, with character references
  decoded and with Markdown escapes taken away, each with percent escapes decoded or not and with
  tabs and line breaks dropped, before or after that, or not; and all that without NUL characters
  and the marks a quoted or indented line starts with), so every address shape keeps its
  file (Y5), also in markup refused as too large to parse (fifty-third review AT1), plus the URLs
  markup loads or links to, formatted text as its format renders it.
  Entity writes record what they name **in their own transaction** (the media recorder, a
  `BeforeCommit` of every entity storage; a failure fails the save: Y3); configuration, key/value
  entries, working copies and redirects record with their writes, in their transaction. The
  kernel's `file_uses` module lists every place and classifies every stored text, JSON and UUID
  column (`PLACES`; raw migration steps that create a table or change a column must be listed in
  `RAW_STEPS`); its tripwire test fails otherwise. Sites stored before this record their uses
  once (`file_uses::record_existing`, by the collection job or `corlith db record-file-uses`), and
  collection runs only while the site's record is exactly this code's (`USES_VERSION`: refused
  before, and on older code once newer code recorded it — Y4; `corlith db check-file-uses`).
  What formatted text names depends on its format, so the record also holds a digest of the text
  formats the items were read with (filters and their revisions, policy, limits, renderer revision;
  not labels), and collection runs only while the formats stored at that moment have it
  (fifty-seventh review AX1). After a change the collection job first reads every item that holds
  formatted text again and goes on where it stopped at its next run; the run that ends the reading
  collects. For saves made with formats that were out of date, each run then reads again the
  *late saves*: the revisions the database recorded (`entity_revisions.recorded_at`, its clock, with
  an index of its own) since an hour before the last such reading began. A run stopped in that goes on
  where it was, and a reading that took several runs compares the revisions it saw with those there
  are before it counts, so that one that committed behind its place is read, too (fifty-ninth review
  AZ1, AZ8). It compares them in at most 128 parts and reads again only the parts that differ,
  each once, so revisions removed meanwhile do not send it back to its start (sixty-second review
  BC1); how far a part was read again is kept from run to run (sixty-seventh review BH2). Each run first looks whether the database's clock is behind the moment the last run began;
  if so, the items are read from the start (BC2). Plugins' records are read again in the
  same runs, first and last: a plugin's writes are numbered, and what has a higher number than the last
  one read with these formats (`plugin_record_stores.names_read`) is new, so no clock decides it.
  The numbers begin anew when a plugin is removed and installed again, so the first reading of a
  plugin's row gives it a random identity (`life`), and a run that finds another one ends
  (sixty-seventh review BH1).
  The first recording of a site ends with the late
  saves and goes on after a stop in the same way (AZ3). A transaction of a pass holds at most 512
  KiB of stored values, or one larger value, and an item's revisions are read in as many as they
  take; on SQLite each, also one that recorded nothing, is followed by a pause of its own length
  (0.12 s at most), or a waiting save would not get the write lock (AZ4, BC4). Late saves with
  nothing to record take no write lock at all. How far a run got is stored after its first ten
  batches each and then once a second (BC5).
  A file only a text names whose format does not show the address is not in use: if it is collected,
  a format changed later shows a missing file (ROADMAP).
  Before each collection every place but entities is read again, **adding only**, from rows read
  locked in the recording transaction (Y2), and the revisions, working copies and redirects that
  are gone are forgotten by a statement that checks they are gone. Validation first claims the
  referenced temporary files (`FileStore::claim_for_save` restarts their grace period, at least
  `media.gc_grace_secs` ≥ one hour) and collection re-checks status, references and the grace
  cutoff in its deleting statement, so a file a save validated survives until the save records it.
- **Fields.** `file` and `image` (`FileField::all()`), with `allowed_types`, `max_size`,
  `max_width`/`max_height` and `alt_required`.
- **Serving** (`FileServer`): the stored type only, `nosniff`, `default-src 'none';
  sandbox`, `attachment` unless the type is inline-safe, single ranges, strong ETags and
  conditional requests; `nosniff` and the CSP on every response including `405`; public
  files cacheable, private files `private, no-store` and served only with a signed,
  expiring URL (`UrlSigner`: HMAC-SHA-256 with a key derived per purpose from the
  caller-supplied key, constant-time verification, only the canonical query spelling
  accepted, expiries at most `signed_url_max_secs` ahead when signed and when verified)
  or through a route that checked access.
- **Admission** (`UploadSlots`, eighth review Y5): an upload holds a slot from before its body
  is read until it is stored or refused — at most `per_account` per account, `per_client` per
  client address (IPv4 address or IPv6 /64) whatever accounts it uses, `total` site-wide of
  which `reserved` only for uploaders the caller trusts; `per_client` is kept below the
  signed-in class of `ImageWork`, so one network never holds every signed-in image slot.
  A body that sends nothing for `UPLOAD_IDLE_TIMEOUT` (15 s), or is slower overall than
  `max_bytes` at 128 KiB/s past that, is cut off and gives its slot back (tenth review A9).
- **In the kernel** (`corlith_kernel::media`; wired for trusted roles, awaiting independent
  verification).
  - *Settings.* `[media]` is the crate's `MediaSettings` (unknown keys refused, values never
    echoed), the local root is `storage.files_dir`; a files or staging directory inside the
    served static root (`assets.build_dir`) stops the start in every environment; the
    largest upload is bounded by the request body limit. The URL signing key is random, made
    once per site under the authority gate's lock and kept in the kernel's key/value store
    (namespace `media`; plugins' namespaces are `plugin_<id>`), never in configuration.
  - *Who.* `media.upload`, `media.administer` and `media.purge` are restricted and, beyond
    that, never granted to `anonymous` or `authenticated` (`governance::grant_refusal` with
    `media::TRUSTED_ROLES_ONLY`; startup revokes such grants), so no self-registered account
    can upload (eighth review go/no-go). `MediaService::upload` is the one upload path: the
    permission is checked before the body is read and again under the gate's lock, where the
    attempt and its outcome are audited (`media.upload`, `attempted` then `completed` or
    `failed`, through `governance::run_media_action`); a slot is taken for the account and
    the client address `crate::client` resolved behind the trusted proxies, administrators
    may use the reserved slots. Nothing else stores a file: the crate's pipeline (sniffing,
    type and extension agreement, SVG check, image limits and re-encoding, display-name
    sanitising, generated keys, the scanner and `file.scan`) decides.
  - *Hooks.* The crate's `entity.validate` handler (provider `media`) checks `file`/`image`
    values, and its recorder, run in every entity write transaction of the kernel's storages
    (`file_uses::EntityUses`), keeps `file_references`; media subscribes to no entity read hook,
    so it neither keeps pages out of the cache nor could leave one stale (a module that did
    would bypass the page cache: V7). `file.scan` is classified for plugins as a veto on open
    data (its payload carries the content's digest, type and size, never an account or a
    name; every failure refuses the upload); the `file` namespace is reserved. No plugin
    capability reaches files or storage.
  - *Serving.* `GET /files/<id>` goes through the crate's `FileServer` only: public files to
    anyone; a private file with a valid signature, or to a principal who owns it, holds
    `media.administer` or may view an entity referencing it (`EntityAccess::load`; an account
    card's field through the cards module, "Account cards"), anyone else the 404 of a missing file.
    `GET /files/renditions/<rendition>/<id>` serves signed derivatives, and without a signature
    those of a private file to whoever may view the file; a signature opens no private file that
    an account card shows, whose viewers are asked about on every request. The
    crate's `nosniff`, sandboxing CSP and `Content-Disposition` survive the stack (the security
    layer keeps a handler's CSP); private files are `private, no-store`, public files
    `public, max-age, must-revalidate` unless the answer sets a cookie (then `no-store`,
    `default_cache_control`).
    `Site/Entity` lists the files its fields show; a page showing a private file merges
    `CacheMetadata::uncacheable()` and is never stored or served to another visitor (but for a
    card's page, which holds no signed address).
  - *Renditions in force* (`kernel::renditions`). `[media] renditions` decides alone when set;
    otherwise the document `media.renditions` once stored, else the list the site started with.
    Every instance reads it through the shared cache and swaps what its derivatives make. A
    change removes the files made with what is gone or changed
    (`MediaService::reconcile_renditions`, also run by `media.prepare`).
  - *Jobs.* `media.derive` (one per configured rendition after an image upload, within the image
    limits), `media.prepare` every five minutes (the renditions of public pictures that were
    there before a rendition was configured), the hourly `media.collect_garbage` schedule and
    `media.remove_objects` every five minutes (below).
  - *Removing stored objects* (thirty-third review Z2). Every deletion of a file's row — an
    erasure, a deletion through the library, a garbage collection — records, in the same
    transaction, each stored object it had (the original and every rendition, on whichever
    backend holds it) in `file_removals`; the row is locked first, so a rendition being recorded
    meanwhile is either among them or refused. The objects are then removed at once, and
    `media.remove_objects` (`FileStore::remove_pending`) retries what the store did not confirm
    — a missing object counts as gone — waiting 30 s after the first failure, doubling up to six
    hours; a record is cleared only once its object is confirmed gone and its key deleted once
    more two leases later (the last pass, below), so a process that stops between the commit and
    the removal leaves the record for the job.
  - *Holds: the state machine of one stored object* (thirty-fourth review AA1, AA2, AA7;
    thirty-fifth review AB1–AB3, AB7: `files::Hold`, one mechanism). Every stored object — an
    upload's original, a rendition — is in exactly one of these states, kept in its
    `file_removals` record (`backend`, `storage_key`):

    | State | Columns | Who may enter it, and under which lock |
    |---|---|---|
    | **No record** | none | the writer confirming its write (below); the clearing of a settled record |
    | **Held by writer W** | `holder` = W's token, `held_until` in the future | W *takes* it: an original in the transaction that inserts its file's row, a rendition in one that locks its file's row (never once the file is gone); from any record on which neither another writer's hold nor a removal's claim is live (`Hold::take_in` updates only where neither is): *no record*, *due*, *removed*, *settled*, or a record in back-off whose hold and claim have lapsed (thirty-sixth review: the record said *no record*, *due* or *removed* only; the broader rule is harmless, since a hold needs its file's row). W renews it every quarter of its lease, ticking on the injected clock: an original's lease is `HOLD_LEASE` (an hour), a rendition's `RENDITION_HOLD_LEASE` (five minutes: a renderer that died blocks its rendition only that long, thirty-sixth review AC4) |
    | **Due** | not settled, `next_attempt_at` passed, no live hold, no live claim | a deletion of the file (it changes the cause and due time, never a hold or a claim: a held object waits for its writer); W *giving up* its own hold (or one whose lease is over); a writer's lease running out; a failed removal (after its back-off); the last pass falling due |
    | **Claimed by remover R** | `claimed_by` = R's token, `claimed_until` = now + `REMOVAL_CLAIM_LEASE` (five minutes), `holder` cleared | R, in a transaction that locks the record, only from *due*; instead, when a file's row or a rendition's row names the object, the record is dropped and the object kept. R waits `REMOVAL_DELETE_TIMEOUT` (one minute) for the store. Only the wait is bounded, not the deletion: a local unlink runs on the blocking pool and a request already sent may still be carried out. So a deletion that does not answer in time keeps its claim — renewed every quarter of `REMOVAL_CLAIM_LEASE` while the deletion still runs, released once it has ended — and its retry is due no earlier than the claim's end: no writer takes the key while a deletion of it may still run (thirty-sixth review AC1). Bounded (thirty-seventh review AD12): the deletion is stopped and its claim left to run out, not released, when a renewal finds the claim no longer its own, when renewals have failed — or not answered — until a quarter of the lease is left (every await of the loop has a deadline: a renewal is raced against that point, the release against a quarter of the lease; thirty-eighth review AE7), after `DETACHED_DELETION_LIMIT` (an hour), and at once beyond `MAX_DETACHED_DELETIONS` (sixteen per store). Stopping it stops this process's work only: a local unlink on the blocking pool completes and a request a remote store already received may still be carried out after the claim has run out, which is why the claim is left to run out (at least a quarter of the lease after the stop); if the process stops, nobody renews it and it runs out the same way. Nothing but that time bounds a later landing on an object written under a new hold, so the key is looked at again (thirty-ninth review AF8). The look is a row of `file_removal_looks`, written before the deletion is left to run on (due a lease after the longest the claim could be renewed) and brought forward when the deletion is stopped (a lease after the claim's end, on the database's clock); a deletion that ends of itself takes it back. The removal job of any instance takes the looks that are due — after a restart too — and repeats each every quarter lease, whatever it finds, until `DETACHED_DELETION_LIMIT` after it was due; a landing after that is not caught. An object a file's row names that has gone missing is logged and reported once (`RemovalReport::lost`); a rendition is rendered again on its next request, and an original stays on record as lost (`FileStore::lost_originals`) — listed by `corlith db check-file-uses`, on the health endpoint and the status page (warning `file_originals_lost`) — until its file goes |
    | **Removed** | `removed_at` set, the last pass due `FINAL_PASS_AFTER` (two leases) later | R, once the store confirms the object gone, only while the claim is still its own and no writer gave the object up meanwhile (a give-up during a live claim marks the record to be removed again: `next_attempt_at` = `claimed_until`, and R then leaves it due) |
    | **Settled** | `verified_at` set | R's last pass, through the same claim: the key is deleted once more after no writer's lease on it can still run, so bytes a stalled writer landed late are removed even if that writer then dies (AB3). A file's records are cleared once all are settled — an erasure's only after its completion (`erased`) is recorded |

    Confirming: W, in a transaction that locks the file's row and the record, only while the
    file exists and `holder` is still W's — the rendition's row is inserted (or the original's
    row made usable: `storing_since` cleared) and the record deleted. A writer that finds its
    file gone or its hold taken gives the object up: its own hold (or a lapsed one) becomes due
    now and the object is removed at once; another writer's live hold is left alone (that writer
    owns the key). Two writers of one rendition (two instances): the second finds the hold
    taken, waits for the first's result and reuses it, or answers "still being generated" if it
    does not come within the rendition wait; while it waits it looks with plain reads, backing
    off from 100 ms to 2 s, and takes the hold (a write transaction) only once the object looks
    free (thirty-sixth review AC4). Every lease, claim and due time is computed and compared on
    the **database's clock** (`FileStore::database_now`), never an instance's (AB7) — on
    PostgreSQL the statement's time (`statement_timestamp()`), not the transaction's start, so a
    lease taken after a wait inside a transaction is not shortened by it (thirty-sixth review
    AC5).
    Temporary files of local writes that stopped half way are swept by the removal job (AA4); a
    sweep that fails is logged and the job goes on (AB9).
  - *An upload is not a file until its bytes are stored* (AB2). Its row carries
    `storing_since` from the insert until its write is confirmed; until then it is not listed,
    not found, not a duplicate, not claimed by a save and not recorded as named (`usable`, one
    predicate every reader applies). An upload that does not complete deletes its row only while
    nothing names it; otherwise the row is kept, usable, its missing bytes reported in the
    upload's error (audited as the upload's failure) and the log.
  - Removals still not confirmed an hour after they were asked for (and not held by a running
    write) are listed by `corlith db check-file-uses` (which then fails) and stand as a warning
    on `/healthz` and the dashboard. Copies outside the store — backups of the object store,
    older versions kept by a versioned bucket, caches — are not reached (the self-hosting guide
    says what to configure).
  - *Public file caching* (thirty-third review Z3). Public files are `public, max-age=<n>,
    must-revalidate` with their `ETag` (`media.serve.public_max_age`, default 300 s): after a
    deletion or erasure, caches that obey `Cache-Control` stop serving the file within that time;
    a CDN in front must honour it (the self-hosting guide says what to configure). Private files
    are `private, no-store`.
  - *Deletion* only while nothing uses a file live and no save claimed or released it in the
    last two minutes, checked by the deleting statement (`FileStore::delete_unreferenced`),
    audited `media.delete`.
  - *Erasure* (`MediaService::purge`, thirty-second review Y1): `media.purge` (restricted,
    trusted roles only, not implied by `media.administer`; checked before the step-up, Z9) and
    a stepped-up session (`governance::require_step_up`); reached through the media library,
    whose gate also needs `media.upload` or `media.administer` (decided and tested: a role that
    erases holds `media.administer` too). Deletes the file's row and every row naming it
    whatever names it, recording its stored objects for removal (above). Audited `media.purge`:
    `attempted`, then `completed` with `"erasure": "requested"` and the objects not yet confirmed
    gone (`objects_pending`), then a second record, phase `erased`, by the removal job (as the
    system) once every object is settled — confirmed gone, and its key deleted once more
    `FINAL_PASS_AFTER` (two leases) later (thirty-fifth review AB3). The records keep only what proves the erasure — the file's id, the time, the
    actor and what named it by kind — never its name, digest, owner or type (Z6). The page
    flashes "Erased" only when every object is gone (saying that the last pass follows),
    "Erasure requested" otherwise, and the
    dialog says copies cached elsewhere may be shown for up to the public lifetime; the page
    lists the purger's other files with identical content, each to be erased from its own page
    (Z7). Readers: the file and its renditions answer "not found"; pages list only files that
    exist; a value still naming the erased file is saved again as it is, and a revision naming it
    is restored without it (the `validate` hook lets a missing file through where the item held
    it in that field or while restoring: `corlith_entity::restoring`, which tells only the
    restoring save, not saves its hook handlers make, Z10); every cached page is computed again
    (the gate's release after the `completed` record forgets every page tagged with the authority
    tag; the purge's own extra call was redundant and is gone — M14; the admin test of the
    erasure shows a page cached before it no longer listing the file).
  - *Usage list* (`MediaService::usage`, Z8): places that use the file live first; an item's
    revisions are one place (their items read in batches); configuration names read once; at
    most `USAGE_LISTED` (100) places described, with how many more there are.
  - *Bounded lists and failing places* (Z4). Every `IN (…)` list built from ids is bound in
    slices of `corlith_db::IN_LIST_MAX` (`corlith_db::in_chunks`), below every backend's limit on
    bound parameters. A pass before collection that cannot record one place rolls back its
    batch, records the others one by one, and lists the failing places at once
    (`file_uses::unreadable`, `corlith db check-file-uses`, a warning on `/healthz` and the
    dashboard); nothing is collected while one fails, and the site is not marked recorded. The
    reading of the items stays before the first that fails, and goes on past it only to list others:
    until 20 failed, or for 500 transactions after the one that failed (fifty-ninth review AZ2). A
    run takes a listed place from the list once it has read it, or when it is gone (sixty-seventh
    review BH3).
  - *Warnings about the record* (fifty-ninth review AZ7) are made from the stored state when they are
    asked for (`warnings::standing`), so every instance shows and drops them, whichever ran the job:
    places that fail, items being read again, a first recording under way, and late saves that have
    not been read in full for a day, with the reason. For `/healthz` one call at a time on each
    instance asks the database for them, and none waits longer than a second: the others get the last
    answer (sixty-second review BC7), with a line that says so once a question had none (sixty-seventh
    review BH6). The status is that of the database's ping alone.
  - *Lock conflicts* (Z5). An entity save that loses a deadlock or serialization failure runs
    its write transaction again, up to `corlith_db::TRANSIENT_ATTEMPTS` times
    (`corlith_db::retry_transient`; the checks and hooks before it are not repeated; not inside
    an enclosing scope). Recording (`files::write_rows`, one function for every holder) writes
    only what changes and first locks, in one pass in file id order for every holder the write
    records (an entity and its new revision together), the rows it changes or depends on: a newly
    named temporary file and a released file exclusively, a newly named permanent file shared; a
    text saved again unchanged locks nothing (thirty-fifth review AB4). Two saves naming one new
    file, or swapping files, no longer deadlock. Working copies and the pass before collection
    are retried too; redirect writes, inside the gate's scope, are not (ROADMAP). An entity's
    deletion is retried in the same way, and is a conflict, with nothing deleted, when it loses
    every time; a new translation locks its original together with what it references, in one
    statement in id order (forty-ninth review AP6).
    *Entity rows* are locked in the order of their ids (fiftieth review AQ12). A deletion locks
    what it removes and what it rewrites in one statement. A save share-locks what it references,
    and locks its own row before those of them with higher ids: were it locked only when written,
    the save could hold a row a deletion waits for while it waits for its own, which the deletion
    holds. MySQL and MariaDB lock rows as the plan reads them, before sorting, so there both
    statements are bound to the primary key (`FORCE INDEX`, fifty-second review AS4).
    Outside that order, and so left to the retry: the other references of an item a
    deletion rewrites, share-locked after its set; saves of several items in one transaction
    (`update_many`, a caller's own scope), each in order only by itself; and the configuration row
    of a content type, which a save share-locks before any entity row but a deletion only when it
    rewrites an item of that type, after its set. With a change of the type waiting between the
    two, a save and a deletion can wait for each other through it (AS5).
    Outside it as well are three updates of all items of a content type at once, which lock entity
    rows as the plan meets them, usually in the order of `entities_type_subtype` (fifty-fifth
    review AV7): a content type's rename (`SubtypeStore::rename`), the removal of a field's
    values, from the type's form or by an import (`strip_removed_fields`), and the settling of
    stages when a stage set is saved or imported (`stages/config.rs`, `settle`). The first two hold
    the type's configuration row by then, which the saves of its items wait for before they lock
    any entity row, but not a deletion, nor a save of another type that refers to them; the third
    holds the authority gate's lock, which a save of an item does not wait for. None of the three
    is run again when it is the one that loses: the change fails, with nothing changed, and can be
    made again.
    **The lock order** (thirty-sixth review AC3, which found three paths outside it): every
    path that locks a file's row and something else locks the `files` rows first, in id order,
    then what hangs off them (`file_references` rows, the `file_removals` record). The pass that
    records what older releases stored (`keep_for_entity_in`) releases the earlier per-entity
    record of revisions inside `write_rows`' one pass; forgetting orphaned holders
    (`forget_orphans`) locks the files before deleting their references, as a file's deletion
    does, and is retried; a running write's renewal touches the file's row before its record.
    One exception remains, admitted: a file a save names that another write releases to
    temporary between the save's unlocked read and its shared lock is locked a second time,
    exclusively (`turned`; ROADMAP, "Thirty-fifth review: AB4"). What a
    value names is remembered for a minute by the kernel's `Namer` (the save's validation reads
    it before the write transaction), so SQLite's write lock is not held while text renders.
  - *Recorded storage only* (Z11, Z12). An entity storage is built with its recorder
    (`DbEntityStorage::recorded`); one without exists only with the `testing` feature. A subtype
    change that strips a removed field's values runs the same recorder for the items it changes
    (`ConfigStore::record_entity_writes`), so their file rows are released in that transaction.

## Background jobs (`corlith-jobs`)

Durable jobs and schedules in the application database, with no broker: one process on
SQLite or several instances against one server behave the same.

- **Jobs.** A `Job` is a serde payload with a stable type name (`mail.send`), a default
  queue, an admin-visible `summary()` and an error-redaction hook; `Jobs::register` binds
  its handler. `Jobs::enqueue_in(&mut tx, NewJob)` writes the job inside the caller's
  transaction (transactional outbox: no commit, no job). Options: queue, priority,
  `run_at`/delay, unique key (deduplicates while unfinished; the column is cleared when the
  job finishes, so a plain unique key acts as a partial one everywhere), max attempts
  (capped at 100), timeout, `sensitive` (payload erased when final).
- **Producers.** `NewJob::new(&producer, &job)` takes a `Producer` (module or package),
  which only the host can create: `JobsBuilder::build()` returns the jobs system with its
  one `ProducerMint`, and the host mints each module's producer and each package's (from
  the package's verified id), each with its `Grants`: the job types (and, for modules, the
  queues) it may enqueue. A package may only enqueue types registered with
  `register_package_type`; core types (`register`, e.g. `mail.send`) never. A producer is
  bound to the mint (so the jobs system) that made it; another build's producers are
  refused (fourth review F10e, F10f). Stored unique keys are a digest of the producer, the job
  type and the key (`u:<sha256>`); schedule ticks use their own namespace (`s:<sha256>` of
  producer, schedule and tick), so no producer can squat another's key or a schedule's
  next tick.
- **Claiming.** `SELECT … FOR UPDATE SKIP LOCKED` on Postgres, MySQL 8.4 and MariaDB 11.4
  (pinned by a test holding a row lock: the claimer skips it); on SQLite the claim runs
  under `BEGIN IMMEDIATE`, so claims are serial and wait instead of failing. Claiming sets
  a fresh lease token and expiry; every later transition is `UPDATE … WHERE id = ? AND
  lease_token = ? AND state = 'running'` (compare-and-swap), so a worker that lost its
  lease cannot overwrite anything. Transitions and self-contained enqueues are retried on
  storage errors (InnoDB deadlocks between claims and completions do happen on MariaDB).
- **Turns** (`corlith_jobs::claim`). In a queue that packages share (`JobsConfig::package_queue` and
  `shared_queues`: `packages` and `notifications`) producers take turns, in the order of their
  names, after the one that `job_queues.turn` names; a claim of several takes one of each before a
  second of any. Within a producer the order is priority, then due time. The producers with a due
  job are found by one probe of `jobs_turn_idx (producer, state, queue, run_at)` per row of
  `job_producers`, which took the place of the index on `(producer, state)`, so there is no index
  more to keep. Candidates are read without a lock and then locked by id with `SKIP LOCKED` and
  their state asked again, so no job is taken twice; the turn is moved last, by compare-and-swap:
  two claims at one moment may give one producer a turn too many, never a job. A claim in a shared
  queue costs about four statements more when it finds something and two when it does not; the
  other queues pay only the read of `job_queues`. Workers enter producers that are missing from
  `job_producers` (a restored backup has none) as they recover leases.
- **Any queue.** `corlith jobs run-due` (the tool `jobs.run_due`) is the only caller that claims over
  all queues (`Jobs::run_due`); workers claim queue by queue. After every three jobs of the modules'
  queues it takes one of a shared queue, if one is due, the shared queues in turn; otherwise the
  modules' come first. So neither can starve the other, and packages get at most every fourth place
  while a module has work, whatever their number and priority. The count is in the row `*` of
  `job_queues`, moved by compare-and-swap in the claim's transaction, because each run of the command
  is a process of its own.
- **Cancelling.** `cancel` locks the job's row and answers for the state it finds: ended at once,
  asked of its worker, or finished already. `cancel_requested` is set only on a running job and
  cleared only by `retry`. Every transition of a running job but success has the flag in its `WHERE`
  (a retry, a deferral, an unknown type, a release at shutdown, a recovered lease), and ends the job
  cancelled where it is set. A claim that meets the flag on a waiting job, which an older version put
  back, ends it instead of running it.
- **Pauses** (`corlith_jobs::pause`). A paused queue is a row of `job_queues` that every claim reads, so
  each process obeys at its next one. It holds back only the types that say
  `Job::WAITS_WHILE_PAUSED` and those of packages: a type nobody thought about runs on. Queues in
  `never_paused` (`mail`, `mail_resets`, `notifications`) are refused, and a row for one, written
  past the gate, is not believed. A schedule whose job is held does not fire; its tick stays due.
- **Workers** claim only as many jobs as a queue has free slots, run each handler in its
  own task (a panic fails that attempt only), enforce the timeout, renew leases by
  heartbeat, and abort the handler when the lease is lost or cancellation is requested.
  A worker also tracks, on its monotonic clock, when the lease it last renewed runs out
  (less a fifth of the lease); if renewals fail or hang until then, the handler is told
  to stop (`JobContext::cancelled`) and aborted shortly after, before the stored lease
  expires and another instance may recover the job. Failures retry with capped
  exponential backoff and equal jitter (handler-chosen `RetryAfter`/`Defer` delays are
  kept between 1 s and 24 h, so no handler can spin a worker); exhausted or permanently
  failed jobs move to `dead` with an error that is redacted (the type's hook, which may
  not panic the worker, then every payload string and number and every mail address removed),
  stripped of control characters and only then cut to 1000 characters. Delivery is at least once: an
  expired lease is recovered by any instance (`recover_expired`). Side effects that must
  not repeat use `JobContext::claim_effect(name)`: a row in `job_effects`, inserted in a
  transaction that first locks the job row and checks this attempt's lease token and that
  the lease has not expired by the database clock (even if not yet recovered), so a
  re-delivered job or an attempt that lost its lease never performs a claimed effect
  again (`release_effect` hands it back when it certainly did not happen;
  `attempt_key()` is unique per attempt). Shutdown stops claiming, waits a grace period,
  then hands unfinished jobs back without counting the attempt. A handler stopped by an abort
  (shutdown, its timeout, a cancellation) is waited for first, at most ten seconds: one that had
  returned meanwhile keeps its own result, and one that reaches no await and so has not stopped
  leaves its job to its lease, as a dead process would, rather than have it handed to another
  worker beside it (`queue::Stopped`, forty-seventh review AN7).
- **Schedules** (cron via `croner`, in a `chrono-tz` zone; or fixed intervals counted from
  the epoch) live in `job_schedules`. Every instance runs the scheduler; firing a tick is
  `UPDATE job_schedules SET next_at = <next> WHERE name = ? AND next_at = <due>` in the
  same transaction as the enqueue (a tick key in the scheduler's namespace), so each tick
  fires once with no leader. Schedule rows are keyed `<producer key>/<name>`, so producers
  cannot take each other's schedules. Missed ticks run once or are skipped (with a grace
  period). A changed timing restarts from now.
- **Untrusted producers.** Packages get a `Quota` (unfinished jobs, payload bytes, at most
  10 schedules firing at most every five minutes, priority at most 0, due within 7 days);
  their jobs always go to `JobsConfig::package_queue` (`packages`), and their attempts and
  timeout are capped at the configured defaults. Modules get `JobsConfig::module_quota`
  (100,000 unfinished jobs each). The pending count is checked under a row lock on
  `job_producers`, so it is exact under concurrency and across instances. Retention keeps
  succeeded jobs at most `max_succeeded_per_type` per type, and types declaring
  `Job::SUCCEEDED_RETENTION` (mail: one hour) for less.
- **Failed attempts** (`job_attempts`): each attempt that failed, timed out, panicked or was lost with
  its worker leaves a row, written in the transaction that records the failure, with the redacted
  error, mail addresses taken out. One that succeeds writes nothing. The rows go with their job, and
  when its payload is rewritten. The job's `last_error` is the same text, and has its addresses taken
  out again as it is read, for those an older version stored. The promise is of addresses in the usual
  spellings (`corlith_jobs::redact`): plain, with a quoted name, percent-encoded, as character
  references, as escapes of JSON, `=40`, `(at)`, each also encoded more than once, up to a fixed depth
  below which everything encoded is taken for an address. "Mailbox ann.lee of example.com" stays.
- **Whose work it is.** Handlers and the `job.*` hooks run as the class `system`
  (`corlith_core::hooks::acting_as`), as do the commands of the command line.
- **Operations.** Counts per queue and state, list/get (never the payload), retry, cancel
  (running jobs stop at the next heartbeat), purge, retention pruning in batches, in-process
  `Metrics`, and notifications `job.started|succeeded|failed|dead|cancelled|recovered` and
  `schedule.fired` (payloads without job payloads; see `corlith_jobs::hooks`).
- **Time.** Everything stored or compared across instances (run times, leases, recovery,
  backoff, schedule ticks, retention) uses the database server's clock (`clock_timestamp()`,
  `UTC_TIMESTAMP(6)`, SQLite's `strftime('now')`), read in its own statement, so instances
  with skewed clocks still agree on every lease. The instance's `Clock` only samples
  schedule gaps at registration. Feature `testing` provides `ManualClock`
  (`JobsBuilder::manual_time`) and `InlineRunner` (the workers' execution path, run on
  demand).

- **In the kernel** (`corlith_kernel::jobs`). The application owns one `Jobs`, built from
  `[jobs]` (queues with their concurrency, intervals, lease, grace period, attempts,
  timeout, retention, quotas) over a database handle that cannot write the authority tables,
  with the hook bus attached; its schema is applied through the normal module-migration
  path (`JobsModule`) on all four databases. The `ProducerMint` is used once, while the
  application is assembled, and dropped: modules and the admin never see it, plugins
  cannot enqueue jobs yet.
  - *Modules declare* job types and schedules through the `Registrar`
    (`registrar.job::<J, _, _>(|job, context, app| …)`, `registrar.schedule(name, every,
    job)`). The kernel mints each module's producer with exactly the types (and queues) it
    declared (`ctx.jobs.producer(module)`), registers the handlers and adds the schedules
    when the application is built. A handler gets the job, its `JobContext` (stop on
    `is_cancelled()` / `cancelled()`) and the application, held weakly between runs (the
    jobs system lives inside the services). Two handlers for one type, or a schedule
    without a handler, fail the build and name the module.
  - *Workers.* `corlith serve` starts workers for `[jobs.queues]` (default `backups`,
    `default`, `mail`, `mail_resets`, `packages`,
    `notifications`), the scheduler and lease recovery (`jobs.workers = false` leaves
    that to `corlith jobs work` processes), and shuts them down after the server has
    drained its requests: running jobs finish within `jobs.shutdown_grace_secs`, the rest are
    handed back with the attempt uncounted. Several instances on one database are safe
    (each tick fires once; tested with two applications).
  - *The kernel's own periodic work* is registered the same way, under the producer
    `kernel`: `kernel.sessions_cleanup` (hourly, database sessions only),
    `kernel.plugins_maintain` (every `jobs.maintenance_interval_secs`: activates releases
    that finished their soak period), `kernel.cache_prune` and `kernel.jobs_prune`
    (hourly). Two things stay loops of every process, on purpose, because their state is
    per process and a job runs on one instance only: the plugin watch (refreshing this
    process's plugin manager and enforcing the probation of a version *this* process
    activated; a failed probation wakes it at once, ninth review Z3) and the retry of
    pending cache invalidations.
    A run of plugin maintenance, or of the prune of sign-ups, that finds nothing to do commits
    nothing: a commit under the authority gate forgets every cached page of the site.
  - *Operations.* The admin's jobs pages and `corlith jobs list|show|retry|cancel|pause|resume|prune` show
    counts, a filterable list (summaries, never payloads) and the schedules, and retry,
    cancel and purge; each change is an audit record (`job.retry`, `job.cancel`,
    `job.purge`) written under the authority gate's lock. Pausing and resuming a queue take the
    step-up, and the change and its record (`job.queue.pause`, `job.queue.resume`) are one
    transaction. The `job.*` and `schedule.fired`
    hooks are refused to plugins by the hook policy (their namespaces are reserved).

## Mail (`corlith-mail`)

- **Messages.** `Email` (from, reply-to, to/cc/bcc, subject, text/HTML, attachments,
  `X-` headers, a message id stable across retries) is validated when built and again
  before sending: no control or line-break character in any header value or address
  (`Mailbox` parses with `lettre` and rejects them before parsing), no bidirectional,
  zero-width or other invisible formatting character and no literal RFC 2047 encoded word
  in display names, subjects or header values, bounded sizes and recipient counts.
- **Templates.** `Templates` (minijinja without includes, strict undefined variables, a
  fuel budget): subject and text are plain, HTML auto-escapes; values are context, never
  template source. Built-in account templates can be replaced per site (`Templates::set`).
- **Transports.** `SmtpTransport` (`lettre`, rustls with the platform verifier plus an
  optional extra root; STARTTLS required or implicit TLS; login; timeouts; 5xx replies are
  permanent, a connection that breaks with the message under way is `FailureKind::CutOff`, for the
  server may have taken it, everything else is transient), `LogTransport` (development; never logs bodies),
  `testing::MemoryTransport`. `MailSettings` refuses plaintext in production unless
  `allow_plaintext`, and credentials over plaintext except to this machine.
- **Delivery.** `Mailer::send`/`send_in` enqueue a `SendMail` job on the `mail` queue
  (deduplicated by message id). The handler skips message ids already recorded as sent,
  drops suppressed recipients (`mail_suppressions`), defers (without spending an attempt)
  when a fixed-window rate limit of the message's `MailClass` (notice, reset,
  verification, own address, new address) is full — per recipient per hour, per class per minute (counting
  recipients) — so one class can never use up another's budget, claims the send through the job's lease (`claim_effect`, so a re-delivered
  or lease-lost job never sends twice while an attempt may still be sending), then sends. A message the
  server certainly did not take is given back to its recipients' hourly allowance. The claim of an attempt
  that is gone (stopped by a restart, a time limit, a lost lease) is cleared by a later attempt once it is
  older than a send can take (`JobContext::clear_abandoned_effect`, eighty-third review BX1), and the
  message is tried again; until then the job waits. Asking whether the server is there and sending each
  take at most a third of an attempt's time. Suppression and per-recipient limits
  key on `Mailbox::canonical` (lower case, no `+tag`, IDNA domain), so sub-addresses and
  case variants of one mailbox share one entry.
- **Account mail** (feature `auth`): the self-service routes use `AccountRequests`, whose
  `request_password_reset`/`request_registration`/`request_address` check the input's shape, then in one
  transaction admit the request — the client's own fixed window (`ClientKey`: IPv4
  address or IPv6 /64) and the class's global ceiling (at least four clients' worth),
  keyed by client and class, never by address; `request_address` by the account alone — and enqueue one sensitive
  `AccountRequest` job (deduplicated per folded mailbox and purpose while waiting); over a
  limit nothing is written and the answer is `Throttled`. The same writes whether or not
  the address has an account (fourth review F4). Past the client, network and global
  buckets a request is still admitted once per address asked about and window, as an
  overflow job of its own type (`ResetOverflow`, `SignUpOverflow`), within counts of
  admissions only: `OVERFLOW_PER_MINUTE` per class and minute, of which one client and one
  network may take `OVERFLOW_SHARE_PER_MINUTE` (seventh review X2, eighth review Y1, Y2).
  How long earlier jobs take never decides a request's answer, and no client or network can
  fill the overflow for the others. Once the overflow is full for the minute, a request is
  still admitted against its *prefix group's* place, `OVERFLOW_GROUP_PER_MINUTE` (2) per
  IPv4 /16 or IPv6 /32 and minute, with the same recipient allowance and shares (ninth
  review Z2). So an attacker with N networks can fill the overflow (six /48s do) and use its
  own groups' places, which denies, for that minute, only requests from the prefix groups it
  also sends from (every user of a tunnel broker's /32, say, when the attacker uses that
  broker); it cannot deny a user whose /16 or /32 it has no address in, and the queue grows
  past the overflow by at most two jobs per active group and minute. A user of an attacked
  group gets "retry within a minute" and is admitted the minute the attacker does not spend
  that group's places first. Password resets wait on their own queue, `mail_resets`
  (`RESET_QUEUE`), so slow sign-up or module mail cannot hold the workers that send them;
  it runs four at once by default, and one reset send is cut off after
  `RESET_SEND_DEADLINE` (15 s, whatever `mail.timeout_secs` is) and retried later, so a
  relay that holds transactions open cannot hold the lane. `/healthz` reports reset
  requests waiting more than five minutes (no worker serves `mail_resets`).
  `Mailer::send_for(client, email)` admits module mail sent on a client's behalf the same
  way, drawing past the buckets from a fixed per-window reserve. The job runs the auth flow
  through `AccountFlows`, which the application implements with its authority gate (the
  account and token writes are audited: `user.sign_up`, `user.verification_link`,
  `user.reset_link`; a record about an active account is written one by one up to
  `SELF_SERVICE_AUDIT_PER_ACCOUNT` per account, action and hour, so a flood about other
  addresses cannot hide it (ninth review Z8); records about accounts not active yet one by
  one up to `SELF_SERVICE_AUDIT_PER_HOUR` per action, hour and process, the rest counted
  into one `user.self_service_summary` record naming up to `SELF_SERVICE_SUMMARY_IDS`
  accounts: eighth review Y9);
  the handlers hold `AccountRequests` weakly, so a dropped application
  is freed. A sign-up asks for an address only: the username is chosen with the password on
  the link's page (seventh review X1), as is whether update emails are wanted. `Mailer::prune` deletes old rate counters and
  delivery records (the kernel's hourly `kernel.mail_prune`, which also prunes the
  unconfirmed sign-ups that are over, through the gate);
  `MailNotifier` (plugged into `UserService::with_self_service`) only captures the flow's
  notices for the job, which renders and sends each at once. Tokens therefore exist only
  in worker memory and the sent message, never in a job payload, dead-letter record or
  log; a job that claimed its request is never re-run, so a link is mailed at most once.
  *While the mail server is away* a request waits, for three hours, tried every quarter of an hour in
  the end (eighty-second review BW10; the module documentation of `notifier.rs`). Each attempt issues
  its link anew, so it is good for its whole time from when it is sent. The flow counts the request
  and writes its audit record at the first attempt only: the job keeps what that found
  (`corlith_auth::Standing`: the account and its credential epoch, no token) in its own payload
  (`JobContext::keep`) and hands it back, and the flow ends a request whose account, password or
  address is another by then. From the second attempt on the server is asked whether it is there
  (`Transport::reach`) before it is given a message, and one that breaks off with a message under way
  gets it three times at most; so does one whose attempts are stopped at that point, by a restart or a lost
  lease, for each of those may have sent it too (eighty-third review BX1). *Asked for again while one waits*
  it is the same request, and counted once, as long as the first still stands; one made after the account
  changed takes the place of the first, is counted as its own, and the first ends (BX2). The request path
  does the same writes in either case: the jobs sort it out. A request that is throttled or ended is no success: its job is
  `cancelled`, with the reason (`JobError::Dropped`).
- **In the application.** The kernel (`corlith_kernel::mail`) applies the mail schema (module `mail`, a reserved
  name), reads `[mail]` (an opaque section of the core settings: the mail crate depends on core) and validates it
  with the environment before anything starts, builds one `Mailer` on a producer it mints granted exactly
  `corlith_mail::grants()` (the `mail` queue; plugins get none), and builds the `UserService` with
  `with_self_service(…, MailNotifier)`. Sign-up and reset are served only through `AccountRequests` (the admin
  module's `/register`, `/verify`, `/forgot-password` and `/reset-password`), with the client taken from the
  proxy-aware address (`client::request_client_ip`), never a header. Tokens are redeemed through the authority
  gate (`governance::verify_email`, `reset_password`), the pages that carry one are never cached and send
  `Referrer-Policy: no-referrer` (the response of the security layer keeps a stricter policy a handler set), and
  a reset ends every session through the credential epoch. A password changed by a reset or by an
  administrator mails the owner (`MailService::password_changed`, only for an active account with a confirmed
  address; it is an `AccountNotice`, composed as the flows' mails are). The job of every mail about an
  account, and of the mails to administrators about backups and waiting requests, is sensitive: its
  address is erased once the job is final. A changed address is told to the address the account had, if that was confirmed, whether the
  account is active or blocked: it may be unblocked with the new one (`MailService::address_changed`). The
  mail names neither the new address nor who changed it. What a change of address is, is one function's to
  say for the notice, the confirmation and the sessions (`corlith_auth::same_address`, seventy-seventh review
  BR5): the same letters in another case are the same address. The pages exist only when enabled (`accounts.registration`, `accounts.password_reset`, a configured
  transport); the mail administration (suppression list, queue counts) is audited under `mail.*`.
- **An account's own address** (`corlith_auth`'s `address.rs`, `governance::address`, the page
  `/account/address`): confirming the one it has, when an administrator changed it, and changing it. Both
  are requests of `AccountRequests` like sign-up (`RequestKind::Address`; the job
  is sensitive), and there is no second store: the link is a row of `user_tokens` with the purpose
  `confirm_address`, the address that waits and the credential epoch it was asked with.
  - *Asking* is for a person in a session and for their own account; an agent, a token, a narrowed actor
    and the operator are refused by the gate. Changing takes the password and, with an authenticator, a
    code in the same request; sending the link to the address in use again takes none.
  - *Nothing tells whether an address has an account.* The request queues the same job. The job writes a
    token in either case, so that what the page shows to wait is the same, and `user.address_link` in the
    audit log names no address. For an address of another account the token is thrown away and that
    account's owner is told (`AccountNotice::AddressInUse`).
  - *Update emails* are asked for and withdrawn on the same page, and first on the page a sign-up's link
    opens, never with the address (eighty-third review BX3): `users.updates_opt_in`, with the time in
    `updates_opt_in_at`. Asking needs a confirmed address. It gives no authority, so the write takes the
    gate's check of who asks but no witness.
  - *Limits* (eighty-second review BW1). The account that asks is known, so it is counted and not its
    client: no visitor, and nobody behind the same proxy, uses up what it needs. A request for the address
    the account *has* counts against that account alone, at every step: on the way in, in the flow (3 an
    hour), when mail goes out (`MailClass::OwnAddress`, a class nobody else causes mail of) and when the
    link is tried. A request to *change* (`MailClass::NewAddress`) counts three times: 3 an hour for an
    account and an address, 6 for an account whatever it asks for, 6 for an address whoever asks. The
    last bounds what one inbox gets, the notice to an owner too: `+tags` of a mailbox count together (BW9). The notice has no limit of its own:
    a request that is dropped for an address with an account and not for one without could be told apart
    by what the page says waits.
  - *Decided:* several accounts together can use up the limit of an address somebody wants to change to,
    and so delay that change; one account cannot, and no visitor. Whoever reads the address asked for
    nothing and comes first, and until a link is used nothing tells which of the accounts is theirs. The
    old address stays in force meanwhile, and `user.address_link` names the accounts that asked.
  - *In the queue* a request is told from others by a digest under a key of the site's
    (derived from `listings/continuation_key`, BW5), as sign-up and reset requests are. No page, tool or command shows a
    job's unique key.
  - *Using the link* takes the session of the account that asked: the message may have gone to a stranger
    by a slip of the keyboard. Opening it only shows a button. The link ends when it is used, after
    `verification_ttl` (24 h), when another is asked for, and with the credential epoch (a new password,
    address, status or role, ended sessions, a changed second step); the epoch is compared, not only the
    row deleted.
  - *Races.* An address is nobody's until a link to it is used: the first of two accounts has it, and the
    other's link then says what every unusable link says, as does one whose address was taken since. An
    unconfirmed sign-up that has the address is deleted, for the link proves more than the sign-up did.
  - *Afterwards.* Another address ends every session but the browser's that used the link, API tokens, other
    links and enrolment codes, and the old address is told if it was confirmed. Confirming the address in
    use ends nothing. Audited as `user.address`.
  - *Personal data.* The address that waits is in the export, goes with an erasure (by the account or by the
    address, with the queued request), is deleted with its link by the hourly prune, and is in no backup,
    for `user_tokens` is in none.
- **Language of account mail** (`corlith_kernel::mail::MailLanguages`): the account's own
  language choice when the mail is about an account that made one, else the language of the
  request that caused it, else the site language — each only while it is one of the site's
  enabled languages. Mail composed by a background job (sign-up, password reset) has the
  request's language recorded in its job (`AccountRequest::language`, from
  `corlith_i18n::current_language`: the language the site resolved, never a raw header;
  checked for shape when queued and against the enabled languages when the job runs, so a
  forged or stale value falls back); `AccountFlows::messages` gives the job the messages to
  compose in. The language changes only a message's wording (the per-build markers and
  single-line subjects of the templates hold in every language), never what is sent, to whom
  or whether, and the request path does the same work whatever it names (tested by
  `crates/corlith-kernel/tests/mail_languages.rs`).

## Text formats (`corlith-text`)

*Wired (kernel `text` module, admin, frontend); awaiting independent verification.*

- **New sites.** The `article` and `page` a new site begins with have a `formatted_text` body. Sites
  made before 2026-12-24 have a `long_text` one and keep it: `SystemModule` creates the types only where
  they are missing. `AppBuilder::testing` still makes plain ones, because most tests write strings into
  them; `AppBuilder::new_site_types` gives a test the types of a new site.

- **Formats.** A `TextFormat` is configuration: key, label, version, an ordered
  list of filters (`escape_text`, `line_breaks`, `auto_link`, `markdown`, `heading_ids`, or
  `custom` filters a module registers in a `FilterRegistry`) and a `Policy` of the markup
  that survives, plus `Limits`. Built in: `plain`, `basic`, `rich`, `markdown`.
  `TextFormat::permission_name()` (`text.format.<name>.use`) is for the caller to gate;
  `trusted_only` is a marker the crate does not act on.
- **The sanitiser is always last.** `CompiledFormat::render` runs the filters and then the
  `Sanitiser`; filters return `String`, and `SafeHtml` (private field, no public
  constructor, no `From<String>`, no `Deserialize`) is made only by the sanitiser and
  `escape()`. Templates output only `SafeHtml` unescaped.
- **Sanitising.** Parse with `html5ever` as an element's inner HTML; copy only allowed
  HTML-namespace elements (SVG, MathML, scripts, styles, frames, embeds, forms, templates,
  `base`/`meta`/`link` are removed with their content, other elements unwrapped), allowed
  attributes with validated values, URLs (each `srcset` candidate too) whose scheme is
  allowed after removing what a browser ignores, `rel="noopener noreferrer"` forced on
  links (and `nofollow` on those that leave the site, by the policy; `nofollow ugc` on them in what
  a visitor wrote; the site's origin is given with `CompiledFormat::on_site`), `target` only `_blank`, `class` only from a per-element
  list, `id` only on headings and only with a prefix ending in `-`. Output is accepted at a
  fixed point only (it parses and cleans back to the same bytes), which refuses mutation
  attacks and makes sanitising idempotent. A policy can only select from a reviewed
  universe, so no configuration allows script.
- **Limits** bound input and output bytes, nesting depth and element count; the parser is
  fed in pieces and stops early once a budget is spent. One budget of steps, in proportion to
  the bytes parsed, pays for everything that is not constant time (the table in
  `src/steps.rs`; a step was measured at 0.2 to 2.3 ns). Elements, nodes and attributes follow
  the length of the text as well, above what the default limits allow, so a short text cannot
  make a large tree at any limits. Errors are typed (`TextError`).
- **Caching.** Rendering is deterministic; `cache_key()` is `name:version:digest` over the
  configuration, filter revisions and `RENDERER_REVISION`. Cached output is turned back
  into `SafeHtml` only by sanitising it again (`CompiledFormat::restore`).
- **Element content only** (eighth review Y4). `SafeHtml` has no `Display` and no
  `AsRef<str>`, and serializes as `{"safe_html": …}`: it cannot be formatted into markup or
  passed where a string goes. Images (Y13) come only from the site or the HTTPS hosts a
  policy lists, with `loading="lazy"`, `referrerpolicy="no-referrer"` and bounded sizes.
- **Widening** (`TextFormat::widening`): the policy's and the limits' own widening, escaping
  removed, Markdown starting to pass raw HTML or to read tables or strikethrough, and any
  change to the filters other than leaving some out with the rest in their order (a filter
  added, or the same filters reordered: `escape_text` moved before `markdown` lets Markdown
  through; ninth review Z5).
- **In the application** (`corlith_kernel::text`, module `text`, a reserved name).
  - *Formats are configuration*: `text.format.<name>` documents (namespace owned by the
    restricted `text.administer` in exports and imports). The module installs the built-in
    formats once, through the authority gate (audited `text.format.install`), and grants
    `text.format.plain.use` and `text.format.basic.use` to `authenticated`. Every stored
    format is compiled at start; one that does not compile, or that takes images from a host
    `text.image_hosts` does not list, stops the start. The compiled formats are kept per
    process and recompiled when the stored documents change (read through the kernel cache
    bin, tagged with the authority tag, which every format change moves in its transaction).
  - *Permissions*: one per format, `text.format.<name>.use`, restricted when the format
    keeps more than `Policy::basic` (so `rich` and `markdown`): only administrators grant
    it, never to `anonymous`, to `authenticated` only with confirmation. They are
    re-declared from the stored documents every time the authority gate's lock is taken,
    in its transaction (`Governance::on_lock_declare`), and whenever a process sees
    different documents, so every grant check reads the shared configuration, whichever
    instance changed it (ninth review Z6).
  - *Changes* (`text::save_format`, the admin's `Admin/TextFormats/Form`, configuration
    import): under the gate's lock, audited `text.format.update` with the format before and
    after and its widening (`TextFormat::widening`). A change that widens needs full
    authority, as granting a restricted permission does; narrowing needs `text.administer`.
    A format a limited actor's import creates (a new name, or one an earlier import
    deleted) is judged against `plain`, so delete-then-recreate cannot launder a widening;
    deleting a format retires its grants (ninth review Z5). Grants a change made forbidden
    are revoked in the change's own transaction; afterwards the render cache's tags are
    invalidated.
  - *Saving*: the `entity.validate` handler checks every `formatted_text` value that is not
    already stored in the field: the format exists, the author holds its permission, the text
    renders within the format's limits (errors keyed `fields.<name>`, never quoting the text).
    The author is the principal of the `EntityAccess` operation (`text::as_author`, set by
    create, update and revert); compiled-in code may write as the site (`text::as_site`);
    without an author (a plugin's host writes, a save a hook handler makes inside another
    save) a new value is refused. Values a `before_save` or `normalize_field` handler (a
    plugin's included) altered are source text: checked like the author's own and sanitised
    on output. No new hook names: plugins see and alter formatted text only through the
    existing entity hooks, as JSON.
  - *Rendering*: `TextService::render` caches the output in the `text` bin under
    `<cache_key>:<sha256 of the text>` (tagged `config:text.format.<name>`) and reads it back
    only through `restore()`. A format change changes the key, a content change changes the
    digest, so this cache never needs an entity invalidation (the open item about entity
    tags not being invalidated inside the entity transaction does not reach it). Text whose
    format is gone or that no longer renders is shown escaped as plain text. Rendered text
    is also kept in the process's memory (`MEMORY_BYTES`, 32 MiB, least recently used out)
    by the same key, where it is never re-sanitised (it crosses no trust boundary), and
    every sanitiser pass runs on the blocking pool, at most `RENDER_PERMITS` (4) at once,
    never on the async executor (ninth review Z7). Measured with
    `crates/corlith-kernel/tests/ninth_review.rs` `z7_…` (debug build, SQLite, 10 items of
    about 400 KiB of basic HTML, one page's worth): before, every page served from the page
    cache cost 10 sanitiser passes, about 120 ms; now a page served again costs no pass,
    about 25 ms (mostly hashing the source for the key), and another process reads the
    shared cache through `restore()` once per text, then from its own memory. The public
    pages render formatted text after the page cache, from the source the cached props
    hold, into the prop `markup` (one entry per formatted-text node of the page's render
    trees, so the page never needs another source of markup; the legacy `formatted` and
    `teasers` props are gone, eleventh review B6); the frontend's one `FormattedText`
    component places them as element content. **Field values are never markup** (ninth review Z1): the frontend shows a field
    value as text whatever its shape (even `{"safe_html": …}`) and takes markup only from
    those props (own properties only), and the values a `load` hook returns are held to their
    field types (`EntityService` drops a changed value that is not a valid value of its
    field, and keys that are no field), as a save's are.
  - *Preview*: `POST /admin/text/preview` renders with the same permission check,
    rate-limited per account (a token bucket per process), CSRF-protected like every
    unsafe request.
  - *Content security policy*: `script-src 'self'` (no `unsafe-inline`, no
    `unsafe-hashes`) on every page; `img-src` adds `https://<host>` for each of
    `text.image_hosts`.

## Paths, redirects and menus (`corlith-paths`)

*Written, awaiting independent verification.* The crate holds the checks and the storage;
`corlith_kernel::paths` (module `paths`, a reserved name) wires them in.

- **Routed types.** The entity types whose items have public pages are declared by the
  modules that own them (`Module::routed_types`, `corlith_kernel::paths::routed`): `content`
  (pages at `/content/<id>`, declared by `system`) and `term` (pages at `/term/<id>`, declared
  by `terms`). Each names its internal path prefix and its page kind; every part of this
  section asks that registry rather than naming a type, and every routed type is shown to a
  visitor exactly when the entity access `view` operation allows it (the decision its own page
  makes). A closed entity type (account cards) can never be routed: building the registry
  refuses one, as it refuses a type or a prefix declared twice. Aliases, redirects and claims
  are **one namespace** for every type: one path names one item, whatever its type, under the
  same path write lock on every backend.

- **Resolution order.** Routes first; the router's fallback then resolves, for `GET`/`HEAD`
  only: a **listing's page** (see "Listings": its path was checked against every alias and
  redirect when saved), then an **alias** (the request is re-dispatched to the item's internal
  path, `/content/<id>` or `/term/<id>`, with the visitor's address kept as the page URL; an
  alias of a type that is not routed answers like an unknown path, so the item's own access check and page cache apply; a 404
  from it becomes the same 404 as an unknown path), then a **redirect** (an item target is
  checked for visibility first), then 404. Lookups use only the canonical form
  (`canonical::canonicalise`: decoded once, NFC, lower case, no traversal); a request spelled
  otherwise (case, encoding, trailing slash) gets a 301 to the stored spelling, only after the
  item was found visible (case variants are 404 under the `not_found` case policy).
  The internal path of an aliased item (`/content/<id>`, `/term/<id>`) answers 301 to the
  alias, after its page proved the visitor may view it. `path.<type>.resolved` is fired
  afterwards as a notification: no hook decides where a visitor goes. A term page is built as an
  item page: its address, canonical URL, `hreflang` alternates, menu trail, breadcrumbs and
  page metadata (from its set's patterns) come from the same code, and its `layout` prop is
  cached for anonymous visitors like an item's.
- **Reserved prefixes** are derived from the routes of every module (plus the asset prefix and
  the health check) when the application is built, compared after transliteration and lower
  casing (`/ΑDMIN` is `/admin`); no alias, generated alias, pattern or redirect source may take
  one. **Language URL prefixes** are claims (`path_claims`, `below`: the prefix and every path
  under it, owner `language.<code>`), because a request for `/fr/x` is read as `/x` in French:
  no alias (whatever its suffix), generated alias, redirect source or listing page may be at or
  under one (the store's one "is this path taken" check refuses it for every writer; the item
  form, the alias editor and generation refuse or avoid it first from the language settings).
  Saving or importing languages claims each prefix and is refused when an address already
  starts with it; at startup the stored languages' claims are adopted, and `corlith db
  check-paths` reports what they shadow (twentieth review L5).
- **Caching.** Lookups live in the `paths` bin, positive answers only (unknown paths make no
  entries), keyed by the canonical path, tagged `paths:aliases` / `paths:redirects` /
  `paths:meta`; every write records the invalidation in its own transaction
  (`Cache::invalidate_in`). Pages are cached under the internal path, so an alias change can
  never leave a stale page at the old address. The `layout` prop (menus, breadcrumbs,
  canonical URL, metadata) is built per response after the page cache; anonymous visitors'
  resolved menus are cached keyed by the decision epoch (every entity write and authority
  change moves it) and only while pages would be cached; signed-in visitors' menus are
  resolved per request, so a title one role may see never reaches another. Menus, breadcrumbs by
  address, the sitemap and the administration's list of addresses name an item only by the whole
  decision its own page takes: the restricted query, then the access hooks for its rows as one set
  (`EntityAccess::settled`, which reads nothing where no hook decides). How many pages the sitemap
  has is the database's count, so a page of it may be shorter than others. Canonical URLs and the sitemap use `app.base_url`, never `Host`.
- **Writes.** Admin changes (aliases, redirects, patterns, settings, menus, regeneration) run
  under the authority gate's lock with an audit record in the same transaction
  (`paths.*`, `redirect.*`, `menu.*`). A write of an item's alias or page metadata that changes
  something records `paths.alias.update` or `paths.alias.delete` in its own transaction
  (`content_records`), carried into the log afterwards in the name of the plugin, else the
  account (with its token or agent), else the operator or the system. It says whether the address
  is typed by hand, before and after, and is made when only that changes; of page metadata it
  names the parts that changed, never the texts, since who reads it need not be allowed to view the
  item; and a deletion's says how many redirects went with the item and whether metadata did. A
  regeneration and a follow job write one record for the run instead (`paths/runs.rs`): each change
  counts itself in the run's waiting row, in its own transaction, so an attempt that is stopped
  has recorded what it changed. The process that runs it carries the row into the log when the run
  ends or is stopped; another instance may carry it earlier, reading it locked, and the run then
  begins another: `changed` of all records adds up to what was changed. An item's alias and metadata are content, written after
  the item's save (from the item form — content items and terms — or generated from its
  subtype's pattern by the `entity.<type>.saved` handler of each routed type, always from the
  item's current row, never a pending version; a manual alias is kept when the title changes).
  **Patterns** are per subtype of a routed type (a content type or a term set). Their tokens
  are public values only: `{title}`, `{type}`, `{type_label}`, `{id}`, `{created…}`, `{site}`,
  `{language}`, and for terms `{parents}` — the titles of the term's parents, top first, one
  segment each, only as far up as a visitor who is not signed in may view each parent through
  a `parent` field such a visitor may see (field access decides it per term, and on a
  translation's own version too; the walk stops at the first hidden parent or field, so
  nothing above it is named). That visibility is not only the one at the last save: a
  generated alias records the items whose titles it names besides its own item's (its
  **sources**, `path_aliases.sources`, kept by the automatic redirects it leaves), and an alias
  or redirect answers — as a page, a redirect, in links, the sitemap and the web API — only
  while each source may still be named to such a visitor (`paths::sources`, decided again on
  every answer, cached per change counter). One that may not answers like an unknown path for
  everyone, whatever hid the source (a save, a deletion, a role's permissions, field access, a
  plugin); answering writes nothing (twenty-second review N1). The alias is regenerated by the
  parent's save (the follow job below) and by a change through the authority gate that may
  change what visitors see (`Governance::on_change`, run in that change's own transaction,
  records a `follow` row in `path_follow_ups` — a plain insert nothing can refuse or hold back,
  so a revocation is never refused or delayed by it — and the follow jobs, one per term set
  whose pattern uses `{parents}`, are queued after the commit by the process's runner, at every
  start and by the minutely `paths.follow_ups` job: twenty-fourth review Q1); its old address stays as a redirect that keeps its sources — it answers
  nobody while a source is hidden, answers again once it is public, and holds its path
  meanwhile (twentieth review L1, twenty-second review N4). Sources belong to the path text: a
  manual alias keeps those its path still names (N2) — by its words, their initials and the
  segments it replaces, failing closed; a path that names a source only by another abbreviation
  (`/falc/…`, or `/f/…` for a one-word title), a spelled-out numeral, a translation of the title,
  or reordered or misspelt fragments drops it (twenty-fifth review R7). Addresses of terms stored before sources
  existed are marked `unknown` (paths migration `0005_unknown_sources`), never shown, and
  regenerated at startup (N5); one a run could not make again (its version held back) is marked
  `held`, still never shown, and not queued again at every start (twenty-third review P8). A generated alias is written only if the versions it was
  computed from are still stored, checked under the path write lock (N7) — the version itself
  by revision, the others it read (parents, a translation's item) by everything of their row
  but revision and dates, since access and field-access decisions about them may read any of
  it (twenty-fourth review Q4; an idle save changes none of it, P5) — and whether it is already
  in line is decided there too (twenty-third review P4). A write that pushes old addresses out
  of an item's history records an `evict` row in `path_follow_ups` in its own transaction; the
  audit record `paths.alias.evict` listing them (P3) is written from it after the commit, under
  the gate held for records only (`RecordLock`: it can read, remove follow-ups and write audit
  records, nothing else — no cache flushed, no decision epoch moved: no authority change,
  twenty-fourth review Q2, twenty-fifth review R4) — the write itself never takes the gate. The
  record's actor is who caused the write that pushed the addresses out: the plugin whose host
  call saved or deleted (any save beneath it included; `by_plugin`, with `within` the account
  whose operation the plugin's handler ran in), else the request's account or the author of the
  entity operation at that very depth (`by`; not of an operation further out whose hook handler
  made the save), else the system (a job, the start, a hook handler's own save; twenty-sixth
  review S3). Attribution stops at three boundaries (twenty-seventh review T6): work deferred
  to a job is the system's — the descendants a term save brings in line through
  `paths.follow_term` or `paths.regenerate` are recorded in `paths.alias.follow` as the system,
  because saves by several actors while one such job waits are carried out by that one job (its
  unique key), so no single cause could be named truthfully; a plugin's unattended save of a
  staged item writes no address, and the editor who approves it later is recorded for what the
  approval writes, the plugin not at all; and a plugin's handler that changes the title of an
  account's own save, inside that save, changes the address at the account's depth, so the
  eviction is the account's (`by`). Its summary's `at` is when that happened: the event's time,
  by the database's clock. The record's own `at` is when it was written, by the writing
  instance's clock, like every audit record's (one rule for the whole log; the two clocks may
  differ by the instances' skew, so `summary.at` can read later than the record's `at`;
  twenty-seventh review T8). Its place in the chain (`seq`) is when it was carried out, so a
  later write that took a freed path may precede it there; read by the summary's `at`. Until carried out the row waits in `path_follow_ups`, which is not
  append-only for the hardened runtime role (which can therefore also choose a pending record's
  actor, `at` and paths); one waiting longer than ten minutes by the database's clock is logged
  as an error after each failed try and listed by `corlith db check-paths` ("at least 200" when
  more wait; twenty-fifth review R3, twenty-sixth review S6). Every lock wait of a carry-out —
  the gate held by another instance, any row lock — is bounded on the database server
  (`Tx::bound_lock_waits`: PostgreSQL `SET LOCAL lock_timeout`, for the transaction only;
  MySQL/MariaDB the session's `innodb_lock_wait_timeout`, which the pool sets back to the
  server's default each time it hands a connection out, however the transaction ended) and a
  give-up is an ordinary error, rolled back explicitly (twenty-sixth review S2, twenty-seventh
  review T3). What is *not* bounded by it: on SQLite one try for the write lock waits up to the
  busy timeout (5 s) whatever the bound; and taking a connection from the pool waits up to the
  pool's acquire timeout (30 s), which is no lock wait. Nothing cancels a carry-out inside a
  transaction: it goes batch by batch, each batch one transaction, and stops only between two
  — when its application is gone (the runner) or its job is stopped (the scheduled job's
  carry-out runs in a task of its own that the job system's abort — cancellation, a lost
  lease, a timeout, the worker stopping — does not reach; it finishes the batch under way and
  begins no other, and the job is recorded as not done — cancelled, or failed to be retried —
  never as succeeded; a panic of that task is logged by a watcher that outlives the job;
  twenty-seventh review T3, T5, twenty-eighth review U6). The runner never holds the
  application while it waits — for a wake, or for this process's gate, which a change of its
  own may hold while that change waits without bound for another instance's gate — and looks
  every second whether the application is gone, keeping its one place in the gate's queue
  across those looks (twenty-eighth review U4). What follows a gate change (its change hooks,
  run in the change's transaction) is bounded the same way, on the server, by
  `CHANGE_HOOK_LIMIT` for each lock wait, and the hooks together by `CHANGE_HOOKS_DEADLINE`,
  looked at between two hooks; no timer cancels a hook's statement, so a rollback never waits
  behind one, and one hook statement that is slow without waiting for a lock is not bounded
  (twenty-seventh review T2, twenty-eighth review U5). Who may read an audit record's target
  and summary is decided where its action is defined: every action is one constant of the
  table `governance::actions`, each with its readers, and `GovernanceLock::record` takes only
  those constants, so no action can be recorded unclassified. Readers follow the data
  recorded, not the verb (twenty-eighth review U1–U3): an action is readable by every
  `audit.view` holder only if it is on the reviewed list in the table's test, each with why its
  target and summary carry nothing a visitor or another account is kept from elsewhere (a new
  action fails that test until it is put on the list or names its readers). `listing.*` and
  the accounts' and mail records (which carry email addresses) are on that list pending the
  owner's decision (ROADMAP "Owner decisions"). Every other action names the permissions whose
  holders read it: address, redirect and pruning records (evicted, pruned and changed paths, a
  manual redirect's source in its target) `paths.administer` or `redirects.administer`; menu
  records and menu translations (link paths and titles) those or `menus.administer`; the
  placements and their translations (path conditions, pieces shown to some roles only)
  `paths.administer` or `placements.administer`; file records (a private file's name, owner and
  hash) `media.administer`; plugin settings, and the plugin records carrying free text or the
  plugin manager's messages (a key's revocation reason, a recovery's reason, a refusal, a
  probation's detail), `plugin.administer`; token records (a token's name is free text)
  `api.tokens.administer` (twenty-ninth review V1). Stage moves and schedules stay open to every
  auditor, recorded without the stages and without the time (an item's stage and its embargo
  are shown only to whoever may view it unpublished, in its own history and schedules); and a
  failed operation's record names the error's kind, never its text (V1); what an error that is
  not a refusal said is kept in a second record on the same target, `audit.failure_detail`, read
  by administrators only (`Readers::Administrators`; every other reader sees it redacted), so an
  investigation does not rest on process logs (thirtieth review W6; a failed scheduled change the
  same). Because the table is append-only (thirty-first review X4): a refusal — validation, not
  found, access denied, unauthenticated, conflict — writes no detail (its text is the asker's
  input, and the failed record classifies it); the text goes through one function
  (`governance::detail_text`: the operational events' redaction of credentials in URLs and
  connection strings, named secrets, bearer credentials and long opaque values such as
  signatures and key material, then 1 000 characters at most); a package's own words are marked
  `"origin": "plugin"`; and one actor writes at most `FAILURE_DETAILS_PER_MINUTE` details a
  minute per process (the web API's token buckets), past which the failure is still recorded and
  its text only logged. A configuration
  translation is recorded under the action whose readers are those of its original's own
  records (`actions::translation_update`, from the table `actions::DOCUMENTS` of every kind of
  document by prefix; a document it does not classify is recorded under
  `config.translation.unclassified`, read as an unknown action's records: V2). Records of
  `config.translation.update` written before the twenty-eighth review's U1 (menus' and the
  placements' translations among them) are decided by their stored target as well, in rows,
  search and count (`actions::readers_of`: V3). A stored record whose action the table does not
  know (a name since retired) is shown only to holders of `paths.administer`. To other `audit.view`
  holders such records are listed marked `redacted`, with their target and summary hidden, and
  the search never matches their target (`governance::audit_log_for`, which decides it for every
  record and column; twenty-fifth review R8, twenty-sixth review S1, twenty-seventh review T1, T7). The audit page is the only door that shows records to a
  person: the command line verifies the chain only, and no export or web API serves them. **Only published
  versions claim addresses** (fifteenth review F20, twentieth review L2): an unpublished item or
  translation — or a translation of an unpublished item (N3) — gets no generated alias, and one
  hidden again keeps the alias it had whatever its title becomes, so no `-2` suffix reveals
  that a hidden item holds a path. A **term update**
  that changes what its descendants name — its title, publication, parent or language — under a
  set whose pattern uses `{parents}` queues `paths.follow_term` for it (one waits per term; a
  tree save queues one for the whole set; the job gives up its key when it starts, so a change
  made while it runs queues the next one), which gives its descendants (at most
  `terms::MAX_TERMS`, and each of their translations) their generated aliases again — one that
  cannot be made is logged and skipped — and is audited `paths.alias.follow` when an address
  changed or an old address was pushed out of a descendant's history (twentieth review L4, L6;
  twenty-second review N4). A changed alias leaves an automatic 301 to the item; each item
  keeps its newest `paths.settings` `redirects_per_item` (default 10) automatic redirects per
  language slot, older ones are dropped. A new alias never takes another item's automatic
  redirect: it takes the next free suffix; only the alias editor of someone who also holds
  `redirects.administer` may take one over, audited with what it displaced (twentieth review
  L3). Redirect uses are counted in memory and written in batches (every 30 s per process, or
  when the redirects list is shown).
- **Configuration and content.** `paths.settings`, `paths.pattern.<type>.<subtype>` (owner
  `paths.administer`) and `menu.<name>` (owner `menus.administer`) are configuration: exported,
  imported, checked by their schemas (a pattern document of a type without public pages is
  refused). Aliases, redirects and per-item metadata are content.
- **Permissions.** `paths.administer`, `redirects.administer`, `menus.administer`, and the
  restricted `redirects.external` (a redirect to another site). Editors set the alias and
  metadata of items they may edit; the item form's menu control needs `menus.administer`.
  **Menu links** point at a content item, a term, a path or a URL; an item or term link is
  shown only to visitors who may view its target (with the target's title in the page's
  language when the link has none). A link a person adds must point at an item or term they
  may view, of the kind the link names (one answer for every refusal); links already in the
  menu are kept as they are. The item form's "add to menu" is held to the same rule (twentieth
  review L7).
- **Sitemap.** One cached, paged series per language: the front page, then each routed type's
  published versions a visitor who is not signed in may view (content, then terms), oldest
  first, each at its address in that language; a page reads only its own part of each type's
  list (cached per change counter, tagged with every routed type's listing).
- **Hooks** are typed per routed type, like the entity hooks, and classified in the plugin
  hook policy as `Data::Entity(<type>)` for each: `path_alias.<type>.generate` (alter; the
  reply's alias is cleaned and checked again; any failure: no alias is generated),
  `path.<type>.resolved` (notify; observe only), `menu_link.<type>.prepare` (alter; titles only,
  cleaned as text; any other change or a failure leaves that menu out). A plugin receives a
  type's hooks only with `entity:read:<type>`: term links reach only plugins that may read terms
  (`menu_link.content.prepare` gets the item, path and URL links). The untyped names and
  any type without public pages are never delivered. The namespaces `path`, `path_alias` and
  `menu_link` are reserved.

## Display: presentations and entry forms (`corlith-display`)

*Written, awaiting independent verification.* The crate holds the documents, the registry and the
checks (pure); `corlith_kernel::display` (module `display`, a reserved name) stores, caches and
applies them; `corlith_kernel::terms` (module `terms`) builds classification on top.

- **Documents** are configuration: `presentation.<type>.<subtype>.<name>` and
  `entry_form.<type>.<subtype>.<name>`, owned by `structure.administer` like the subtypes they
  describe (exported, imported, changed only through the authority gate, audited
  `display.presentation.update|reset`, `display.entry_form.update|reset`). A document lists its
  `components` (in order) and `hidden` fields; a field in neither (added later) follows with its
  type's default, so a new field is never silently missing. Unknown keys are refused everywhere.
  Checked alone by their configuration schema (presenters and inputs exist, settings valid,
  labels plain text) on every import, and against their subtype (fields exist, types fit, no
  required field hidden from a form) when saved and on import (the subtype from the same import
  or the stored one). At start a document that does not parse stops the start; one that names
  a presenter, input or image rendition that is gone (a module removed, a rendition dropped from
  `[media] renditions`), or is out of step with its subtype (a field removed since), is logged and
  applied as far as it fits, the defaults standing in (eleventh review B13). A subtype
  rename moves its documents and a subtype deletion removes them, in the gate's transaction.
- **Registry** (`corlith_display::Registry`): presenters and inputs per field type, every field
  type with a default (and `code` / `json` for any type, custom ones included). Settings are
  structs that refuse unknown keys and check ranges and plain text: no template, markup, class,
  style or URL comes from configuration. Compiled-in modules may register more; a presenter
  yields only render tree nodes and an input names one of the frontend's fixed controls.
  What plugins contribute is one kind, `piece` (`[[pieces]]`), drawn with the page like a zone's.
- **Field access**: `entity.view_fields`, `entity.<type>.view_fields`,
  `entity.<type>.<subtype>.view_fields` — *collect*, hide wins: payload `{entity_type, subtype, id,
  entity (as stored), original (for a translation, the item it is a version of, as stored;
  else `null`), fields, context (the viewer, as list queries carry it), principal_class}`,
  reply `{"hidden": [field…]}`; a failing handler or a malformed reply hides every field, and a
  closed bus is no answer at all (an error). **Field access is a confidentiality boundary**, decided by one function
  (`display::visible_fields`, on the item as stored; for a new item on an unsaved one) that
  every reader and writer goes through (eleventh review B2, B3, B5, B6). **A translation is
  decided on its original as well** (fourteenth review E1): a field is visible on a
  translation only where it is visible on the translation *and* on its original, hide wins,
  per-language fields included — so a module keying on a shared value or the item's id hides
  the field in every language, on pages, through the API, in files (`/files/<id>`), pieces,
  previews and forms alike; a translation whose original is gone shows no field. A hidden
  field is
  removed from the item before any prop of a page, any web API response (items, `expand`,
  revisions) or any file description and signed URL is built; entry forms do not offer it (so
  the edit form neither shows it nor takes a value for it, and the API answers 422 for one);
  `EntityAccess::create` / `update` keep it out of every save whatever the caller passes (the
  stored value stays); and no listing of a subtype with `view_fields` subscribers selects,
  sorts or counts on its fields (`display::field_access_hooked`: the API refuses field
  filters, term pages leave such subtypes' term fields out, the references page only counts a
  referrer through a hidden field).
- **Hidden in a presentation** is not access control: a presentation decides what a page shows.
  Pages send only what their trees show — the item's values are cut down to the fields of the
  tree, reference values to the items the tree shows, and only those fields' files are
  described and signed — so a field hidden in the page's presentation is in none of its props;
  but the field stays readable wherever field access lets the viewer read it (the web API,
  other presentations). Use field access for anything confidential.
- **Rendering** (`DisplayService::render`): the tree of the visible fields; reference titles only
  for items the viewer may view (restricted listing, then the full access decision; others
  removed; at most `MAX_REFERENCES` per tree); then `entity.present` /
  `entity.<type>.present` / `entity.<type>.<subtype>.present` (*alter*): payload `{entity_type,
  subtype, id, presentation, entity (visible fields only), items}`, of which only `items` is taken
  back and checked by `corlith_display::replies::apply_present` — keys offered at their level,
  each once, plain-text `label` and `note` (bounded, no invisible characters), a fixed
  `label_position` and `emphasis`; leaving an item out hides it. Any other key, a key not
  offered (a hidden field, a new one), a value list, markup in any form: the reply is refused
  and the tree loses every field (fail closed, logged). Values are never taken from a reply.
- **Entry forms** (`DisplayService::offer`): the components the form offers (a hidden field the
  definition now requires is offered anyway), then `entity.<type>[.<subtype>].prepare_form`
  (*alter*): components may be reordered, left out when not required, get plain-text `label`,
  `help`, `placeholder`, and `required` turned on — never off; leaving out a required one,
  changing the input or section, an unknown key: refused, and the form is refused (neither shown
  nor saved). `apply_offer` holds a save to the offer: fields it does not offer keep their stored
  values (none on create), fields it requires must have one; the field definitions' own
  validation runs afterwards unchanged.
- **Hook policy.** `view_fields` (collect), `present` and `prepare_form` (alter) are kernel entity
  events (`KERNEL_ENTITY_EVENTS`): plugins subscribe to the typed scopes with `entity:read:<T>`
  and influence them with `entity:write:<T>`, under the usual failure table. Their reply checks
  above apply to modules and plugins alike.
- **Caching.** Trees are cached with the page props (no rendered markup, nothing that differs
  between visitors of one principal class); formatted text (`markup`) and item addresses
  (`urls`) are added after the cache. `view_fields` and `present` are page-cache read hooks: a
  subscriber outside the kernel turns caching off, as for `access`, `load` and
  `restrict_query`. A display change passes the gate, which moves the change counter pages are
  keyed by.

## Classification: term sets and terms

*Written, awaiting independent verification* (`corlith_kernel::terms`, admin `Admin/Terms/*`,
`Site/Term`).

- **Terms are ordinary entities** of the `term` type; a **term set** is a subtype of it, so terms
  reuse the entity pipeline: fields, revisions, hooks, access (`term.view_published`, granted to
  `anonymous` and `authenticated` when the module installs; per set `term.<set>.create`,
  `edit_own`, `edit_any`, `delete_own`, `delete_any`), reference integrity and configuration
  export (term sets are `subtype.term.*`; terms are content).
- **Hierarchy** is two fields every set made by `terms::create_set` has: `parent` (a reference to
  a term of the same set, `on_delete = set_null`: deleting a term moves its children to the top
  level; a term content references is protected by that reference's own policy) and `position`.
  The `entity.term.validate` handler refuses a parent that makes a term its own ancestor or the
  set deeper than `MAX_DEPTH` (8). `terms::save_tree` checks a whole arrangement first and saves
  each moved term with the editor's own access, each step judged against the planned tree.
  Readers never trust the stored hierarchy to be acyclic (`terms::forest`): a term whose
  ancestry loops or leaves the visible terms is shown at the top level.
- **Referencing terms**: an `entity_reference` field with `target_type = "term"` (and the set in
  `target_subtypes`), edited through `term_select` or `term_autocomplete`; with `create_new`, an
  editor holding `term.<set>.create` adds a term by typing its name (an existing visible term of
  that name is reused; at most `MAX_NEW_TERMS` per save).
- **Term pages** (`/term/<id>`): the term in `full`, the child terms the visitor may view, and the
  published content referencing it through a term reference field of any content subtype, the
  query restricted to what the visitor may view (totals count only those), paginated, cached
  for visitors like every public page.

## Compositions and the content editor (`corlith-composition`)

*Written, awaiting independent verification.* The crate holds the model, the registry and the
checks (pure); `corlith_kernel::composition` (module `composition`) registers the field type, its
presenter and input and checks saves; `corlith_kernel::editorial` (module `editorial`) adds
working copies, the live preview and scheduled publishing; the admin's `editor` handlers and the
frontend's `Composer` are the editor.

- **Values are data.** A composition is `{"parts": [...]}`; each part has a `kind` from the fixed
  registry (`PartKinds`), an `id` (1–32 of `a-z0-9_-`, unique in the value) and its own keys;
  every object refuses keys it does not declare. Inline text is a list of runs (`{text, marks?,
  link?}`), never markup: there is no second sanitising path, because nothing in a composition
  is ever parsed as HTML (the text formats' sanitiser stays the only one, for `formatted_text`).
  Links are `http(s)` URLs, `mailto:` addresses or this site's own paths (`/…`, never `//…`, no
  whitespace, controls, backslashes or invisible characters).
- **Checked on every save.** Before parsing, JSON nesting (at most 48) and size (the field's
  `max_bytes`, at most 512 KiB); then the strict shape; then the field's limits and per-kind
  settings: kinds offered (`kinds`, each with typed settings: heading levels, list and table
  sizes, code languages, columns 2–4, embeddable entity types), parts (`max_parts`, at most
  1000) and container depth (`max_depth`, at most 4), lengths of every text, no control
  characters. Messages name positions and limits, never the author's text. The kernel then checks
  what needs the site: a composition that is not kept as stored needs an author (the principal of
  the `EntityAccess` operation, or the site), who must hold the permission of the field's text
  format (`format`, default `basic`), whose markup decides which marks and links runs may carry
  (`strong` needs `strong`/`b`, a link needs `a` with `href` and the scheme, relative paths need
  `allow_relative`); every item embedded anew must be one the author may view, refused with the
  pipeline's own message for a missing item (existence is not revealed).
- **Authority-carrying values.** The field type answers `load_may_rewrite() == false`: an
  `entity.load` reply may keep or hide a composition, never change or add one, and a `before_save` or
  `normalize_field` handler may not introduce one (`hook_introduced`): plugins cannot inject
  parts. Items and files inside a value are reported by `FieldType::embedded`, so the
  system-wide rules cover them: embedded items are checked against storage and kept in the
  reference index (deleting an embedded item is refused while it is embedded: the policy is
  always `restrict`), files go through the media hooks (the writer rule for new references,
  image type checks, usage tracking, private files on pages) exactly as `file`/`image` fields.
- **Shown as a tree.** The `composition` presenter yields one `Node::Composition` of
  `ShownPart`s (closed shapes); images and files are the tree's `image`/`file` nodes, embedded
  items `item` nodes, resolved per viewer like reference fields (`RenderTree::retain_nodes`
  reaches inside compositions; an item the viewer may not view is removed with its part). Page
  props and API answers carry only the embeds the viewer may view (`composition::keep_embeds`,
  `viewable_embeds`; an API caller who may edit the item gets the value as stored). Links that
  fail the checks are dropped when shown, the text kept.
- **Working copies** (`editorial::working`, table `working_copies`): one per account and item
  (or per account and content type for a new item), held to the entry form the author edits in
  (fields it does not offer — hidden ones included — are dropped), checked like a save's values
  without the `required` rule (`corlith_entity::check_draft_fields`), at most 1 MiB, at most 25
  per account (the least recently saved goes), deleted after a successful save through the form,
  pruned after 30 days or when their item is gone (`editorial.prune_working_copies`, hourly).
  Every read and write is the requesting account's own: no function takes another account's id.
  A copy records the revision it started from; one older than the item's current revision is a
  *conflict*, reported to the editor, who may restore it only by an explicit choice (a save
  through the form still checks the revision it sends). Autosaves and previews are
  rate-limited per account (token buckets per process: a burst of 30, then one a second; a burst
  of 10 previews, then one a second).
- **Live preview**: the working copy through the public page pipeline (field access,
  presentation, render tree, rendered text, media, layout) as `Site/Preview`, for its author only,
  `Cache-Control: no-store`, `X-Robots-Tag: noindex, nofollow`, page metadata `noindex`, outside
  the page cache (admin routes, signed-in). It is opened in a new window, never framed, so the
  content security policy is unchanged (`frame-ancestors 'none'`; no script-policy change).
- **Links that share a preview** (`editorial::share`, table `content_preview_links`): whoever holds
  the restricted `publishing.share_previews`, may edit an item and may view it unpublished makes a
  link that shows its latest saved version, while that is not public, to anybody who has it. The
  page is `Site/Entity` at `/shared-preview/item?token=…`, with a bar that says what it is. The token
  is 256 random bits in the query, which the access log leaves out; only its SHA-256 is stored, and
  the address is told once. Each opening decides everything anew: fields as a visitor who is not
  signed in has them, less those the maker may not see; items it refers to only where that visitor
  may view them. A link **follows later saves** and ends at its time (7 days by default, at most
  `editorial.preview_links`.`max_days`, itself at most 90), when withdrawn, when what it shows is
  published, with its item, and with **what it was made with** (`governance::credentials`): the row
  keeps the credential epoch of the maker's session or token, the token, and the key the session is
  stored under (a digest, never what the browser holds). A new password or signing
  out everywhere, a token revoked or run out, an agent paused or deleted, an account blocked or gone,
  and the permission taken away each end it, by the same function that lets a request of the web API
  in. So does ending the one session it was made in, by its owner, an administrator or the operator;
  an ordinary sign-out and a session that runs out do not, and one signed in anew has a new key, so
  links made before that stay. Sessions kept in memory (`AppBuilder::memory_sessions`) have no table
  that says which were ended: a link made in one keeps no key. The change that takes the right away
  deletes the links in its own transaction (`share::follow_makers`), so a link stays ended when the
  right comes back, whether or not somebody opened it meanwhile. It looks only at the accounts,
  tokens, agents and sessions the change names, and at everybody's for roles, grants and imports
  (`credentials::TAKES`: a new audit action must be put there or into the list of those that take
  nothing), with a few statements however many links there are. It never refuses the change: it runs
  behind a savepoint, waits for no row somebody else holds, for at most two seconds, and what it could
  not end it leaves as a record in `content_preview_links_left`, which the editorial
  module's minutely job carries out. The record holds the links found to have ended and whom the change
  named: their links made before it end, whoever stands again by then. For a change about everybody the
  job asks who stands at that moment, so a permission given back within that minute keeps the links
  that were not found in time. A role that a plugin lent and that ran out is looked at when the
  loan is settled, within a minute. Making one checks the credential, and that the item is not public, again under
  the gate's lock, with the item's rows held until the link is stored. A person sees and withdraws
  their own links under sign-in security. While the maker may not view the item it shows
  nothing. Every address that shows nothing gets the same 404. Those are counted per client and
  process (30 a minute), and a client over the limit is refused before anything is looked up; a link
  that shows its item is never counted, however many ask at once. Making, withdrawing and the first
  opening are audited (`content.preview_link`); nothing is kept of who opened it. Ended links are
  deleted hourly with the working copies. A backup never has the table. What it shares with a
  package's preview links is `presented::latest_for_a_visitor`; those are signed, not random.
- **Scheduled publishing** (`editorial::schedule`, table `publication_schedule`): a pending
  publish-at or unpublish-at per item and action, set by an account holding
  `publishing.schedule` that may edit the item (setting a time replaces the pending one; times
  must be in the future by the database's clock and within ten years). The
  `editorial.publish_due` job (every minute; each tick fires on one instance) claims each due row
  with one compare-and-swap (`pending` → `running` with a five-minute lease; a `running` row whose
  lease ran out is taken over), performs it, and finishes it (`done`, `skipped`, `failed`, with an
  outcome). Performing resolves the scheduling account **at execution time**: blocked or deleted,
  without `publishing.schedule`, or no longer allowed to edit the item (`EntityAccess::update`
  refuses) — nothing changes and the row is `skipped`. An item already in the wanted state is
  not saved again, so a schedule never runs twice. The change is an ordinary save (hooks, page
  cache tags, aliases, sitemap) whose revision log names the schedule, in the same write: a run
  that takes over a schedule after a crash finds it and only records the outcome (never repeating
  the change over a manual one since), and recording the outcome is a compare-and-swap on the
  run's own claim (thirteenth review D13). A **publish** schedule is bound to the revision its
  author saw: the schedule form sends the revision it was rendered with, and setting one is
  refused when the item changed since (thirteenth review D11); the scheduling account's own
  later saves move it along (a compare-and-swap on `entity.updated` from the revision each save
  replaced), and when due it publishes only if the item's revision is still the bound one —
  revision ids are compared, never clocks (thirteenth review D12). A manual unpublish of an item
  cancels its pending publishes and its translations'. A pending **unpublish** runs whatever the
  item holds then, also after a manual publish made since it was set; whether a manual publish
  should cancel it is an open owner decision (thirteenth review D13, see the roadmap), so until
  then the content form says so to whoever saves the item published
  (`schedule::pending_unpublish_notice`). Setting, cancelling, performing and skipping are audited
  (`content.schedule.set|cancel|run|skip`). Times are stored in UTC and shown and entered in the
  site's time zone, the configuration document `editorial.settings` (`time_zone`, an IANA name;
  owned by `publishing.administer`, changed through the authority gate, audited
  `editorial.settings.update`).
- **The editor** (`frontend/src/components/Composer.tsx`, no third-party editor library): parts
  added from a menu (a button, or `/` in an empty paragraph), moved up, down, into a group or
  column and out with buttons (the generic tree helpers of `lib/tree.ts`), removed; inline text
  edited in place in a region this component fills with `createElement` and reads back as text
  plus a fixed set of elements (marks and links applied to runs, only those the field's format
  allows; Ctrl+B, Ctrl+I, Ctrl+E, Ctrl+K); paste and drop insert plain text only (the clipboard's
  markup is never read); undo and redo (Ctrl+Z, Ctrl+Shift+Z / Ctrl+Y); every change announced in
  a live region; focus kept on the control used. Autosave runs a few seconds after the last
  change, once the user has decided about a kept copy.

## Review stages (`corlith_kernel::stages`)

*Written, awaiting independent verification* (kernel module `stages`, a reserved name; admin
`Admin/Stages/*`, the content form's stage section, `Admin/Content/Revisions`; the web API's
`stage` member and `moveItem`; guide: site builders, "Review stages").

- **Design.** The published flag stays the one source of truth for visibility; a stage maps
  onto it. Forward revisions are modelled in the entity crate, not beside it: an item's row is
  its **current** version and may record one **pending** revision (see "Content model"). No
  security invariant of the row changes: every reader decides on, and shows, the row; a pending
  revision is reachable only through the revision readers (each gated, below) and the stages
  module. Alternatives rejected: a second table of drafts (a parallel mechanism beside
  revisions and working copies), and moving the row to the newest revision (every reader would
  have to learn which revision is public).
- **Stage sets** (`stage_set.<name>`, [`StageSet`]): stages (2–20, at least one live and one not),
  a starting stage that is not live, moves (≤ 60; from stages to one stage; a move may stay in a
  live stage — republishing changes — never in one that is not), the `content` subtypes covered
  (each by one set), the moves schedules make (`scheduled_publish` into a live stage,
  `scheduled_unpublish` out of it). Owned by the restricted `stages.administer`; checked alone
  ([`StageSetSchema`]) and against the site and the items on save, delete and import
  (`stages::config`): no stage in use (current or pending) removed or made live or not live, no
  subtype with pending versions unassigned, no set in use deleted, subtypes that exist and are
  covered once. Changes go through the authority gate (audited `stage_set.update|delete`); a
  newly covered subtype's items are **settled** into the set in the change's transaction
  (published ones into the first live stage, others into the starting stage; no published state
  changes); a removed move's grants are retired, and so are those of a move whose meaning
  changed (the stages it starts from, its target or the target's liveness, the own-work rule,
  the note requirement: new semantics need a new grant; sixteenth review G14). A move into a
  live stage is publishing authority: its permission is restricted. A subtype rename carries the
  sets that cover it — every configuration schema says what its documents name
  (`ConfigSchema::rename_subtype`, required), and the rename rewrites them in its transaction
  (sixteenth review G1), carrying the configuration-translation overlays of every document it
  moves or that names the subtype (renamed with it, their texts keyed as the rewritten document
  keys the same locations); a stage set's overlay holds labels only, so it never changes what a
  move means (G14 sees the stored set); an item with a pending version whose type no set covers is never saved
  as unstaged (fail closed). Move permissions (`stage_move.<set>.<move>`,
  provider `stage_moves`) are declared from the stored sets at start, after each change and
  whenever the sets are read (another instance's change reaches a process when its cached sets
  expire with the authority tag; not under the gate's lock: open item).
- **The effective stage** of an item is its stored stage when that is a stage of the set agreeing
  with its published state, else the first live stage (published) or the starting stage: a
  stage never contradicts the published state.
- **The save guard** (`entity.validate`, every save of an item of a staged subtype, drafts
  excepted): without a **ticket** a save keeps the effective stage and the published state (a
  new item: the starting stage, unpublished); with one, it writes exactly the stage and published
  state the ticket names. Tickets are task-local, issued only by the stages module after it
  authorised a move, and — like the text formats' author — valid only for the operation started
  at the depth they were issued at, so a hook's nested save never inherits one. So no path
  publishes or unpublishes without a move: the content form, autosave and preview (drafts are
  never written), the web API, `EntityAccess::update`/`update_many`/`revert`, translations, a
  plugin's host write, a `before_save` reply, a nested save, a schedule. Without a ticket nothing
  changes the title or fields of an item whose row is live (a delete's removal of references to
  what it deletes excepted): a plugin's host write of such an item is saved as a pending version
  in the starting stage, like any change, and a promotion that would undo a change made to the
  row since the pending version was saved is a conflict until the version is saved again
  (sixteenth review G5).
- **Saves and moves** (`stages::items`, on `EntityAccess`). A save acts on the latest version
  (`expected_revision` is the latest revision; `published` is not read): without a move it stays
  in its stage — a published item's first edit begins a pending version in the starting stage;
  with a move, the move must exist from the version's stage, its permission be held, its note
  given, and under the own-work rule the principal must not be among the version's **content
  authors** (accounts whose revisions changed its title or fields since it was last live,
  walked through `parent_id`, at most 1000 revisions, failing closed; this save's own changes
  count) — an administrator included, and a revert counts as a change. A move into a live stage
  promotes a pending version (or updates the row); a move into a stage that is not live keeps a
  published item's row and writes a pending version. **Live-version moves** (out of a live stage,
  such as retiring) write a new current revision of the live values and leave a pending version
  as it is. A pending version's values are judged against the latest version as `original`
  (values carried over were checked when their author saved them: the author rules attribute
  them to that author, eleventh review B1), and a promotion against the pending version.
  Moves are audited (`content.stage.move`) after their write; the history is derived from the
  revisions (stage, parent's stage, author, time, log — a move's note is its log).
- **Who sees a pending version**: whoever may view the item **unpublished**
  (`EntityAccess::may_view_unpublished`: the full view decision on the item as if unpublished —
  role permissions, `restrict_query`, the access hooks). Readers that can reach one check it:
  the edit form and saves (`load_latest`, `stage_save`), the item's stage in the admin and the
  web API, the revision list and a revision's values (admin and API: `hidden_revisions`), a
  revert, the history, the review queue, the content list's pending-stage filter (only for
  holders of `<type>.view_unpublished`). Public pages, lists, listings, feeds, pieces, searches,
  sitemaps, menus and caches read the row.
- **Translations** carry their own stage (they begin in the starting stage); the original's rules
  stand: a translation shows only where its original does, and only an editor of the original
  publishes a translation of an unpublished one (`check_version_publish`, now for moves too).
- **Schedules** (`editorial::schedule`): for a staged item a publish schedule makes the set's
  `scheduled_publish` move of the latest version, an unpublish schedule its `scheduled_unpublish`
  move of the live version. Setting one needs that move to be one the scheduler may make then;
  running it makes the move as the account is **then** (permission, starting stage, own-work
  rule, all checked again, like a move by hand); the schedule binds to the latest revision.
- **What a pending version names counts** (sixteenth review G3, G15): its references are indexed
  apart (`entity_pending_references`), so `restrict`, `set_null` and `cascade` deletes refuse to
  remove an item a pending version names; its files are in use by the item from the pending save
  (`entity.pending_saved`, an in-process notification no plugin may subscribe to; plugins have
  `entity.<type>.pending_saved`, which names the item and none of its values), so they stay
  permanent, pass the writer rule for whoever moves the version, and are released when the
  version is promoted or replaced. **Item settings** (manual alias, page metadata, menu place) of
  a published staged item change only in a save that publishes it (sixteenth review G2,
  `paths::check_held`). Past `MAX_WALK` revisions the pending chain hides every revision but the
  current one (G13).
- **Not done** (open items): a stage criterion in the listing builder, list members' `stage` in
  the web API's lists, holding item settings with a pending version, stage sets for entity
  types other than `content`.

## Languages and translations

*Written, awaiting independent verification* (`corlith_kernel::language`, module `language`, a
reserved name; `corlith-entity`'s `translation_of`; admin `Admin/Languages/Index`,
`Admin/Content/Translations`; guide: [guide/translators.md](guide/translators.md)).

- **Languages are configuration**: one document, `language.settings` (`LanguageSettings`: the
  languages, the site language, `resolution` and `fallback`), owned by the restricted
  `languages.administer`, changed only through the authority gate (audited
  `language.settings.update`), exported and imported with the same checks (`SettingsSchema` alone;
  `language::check_import` under the gate's lock: no URL prefix taking a route, and no language
  removed while any entity is written in it). A removed language's translate permission is
  retired with its grants. Without a document the site has English only. Codes are well-formed
  BCP 47 tags (language, script, region, variants; `und`, `mul`, `mis`, `zxx`, extensions and
  private use refused), at most 12 characters, stored in lower case.
- **Resolution** (`language::resolve`) runs outermost, before routing (the router is wrapped as a
  service, since a router's own layers run after it routes): a first path segment equal to an
  enabled language's prefix is removed (the page keeps the visitor's address through
  `OriginalUri`); a remainder that could be read as another host (`//…`, `/\…`) is not found.
  Then, when enabled, the `Host` name matched exactly against the configured `domain`s (an
  unknown host chooses nothing; canonical addresses never come from `Host`), then
  `Accept-Language` (at most 512 bytes and 16 ranges, strict quality values, enabled languages
  only), then the site language. Nothing here redirects. Inside the session layer
  (`apply_preference`) the admin follows the account's own choice (key/value store, namespace
  `language`; needs `languages.choose`). The result is the request extension `RequestLanguage`
  (also the task's current language, `translation::current`), and `corlith_http::DocumentLanguage`
  puts `lang` and `dir` on the HTML root.
- **Storage: a translation is a row.** `corlith-entity` migration `0002_translations` adds
  `entities.translation_of` (unique with `language`). A translation has the original's type,
  subtype and owner, its own title, published state and **per-language** field values
  (`FieldDefinition::per_language`); the entity service refuses a shared value in a translation
  (submitted or introduced by a hook), skips `required` for shared fields there, refuses a
  translation of a translation, into the original's language, a second one per language, and any
  change of a translation's original or language, and refuses giving an original the language of
  one of its translations. Every translation save is an ordinary save — revisions, hooks,
  validation, field access, the author rules (format permission, media writer rule,
  `hook_introduced`), reference integrity, file usage and compositions apply per language
  without a second path. Deleting an original deletes its translations in the same plan (each
  through `before_delete` with `deleted_with`, so one veto refuses the whole delete).
- **Queries** read originals only by default (`Rows::Originals`), so every listing shows each
  item once; `every_row`, `translations_of` and `languages` read translations, and the
  restrictions `Translation(bool)`, `Languages` and `Original(restriction)` (a translation whose
  original matches) exist for the access rule. A query reading translations returns a
  translation only when its **original passes every `restrict_query` handler's restrictions
  too** (thirteenth review D2): a restriction on a shared field or an item's id decides on the
  original, where those are.
- **Access: a translation is visible, editable, listable and completed only where its original
  is, for the same principal** (thirteenth review D1, D2, D3, D5, D23; decided once, in
  `EntityAccess::allows`, so no reader can forget it). Subtypes have two more actions,
  `translate_own` and `translate_any`; each language a permission `language.<key>.translate`
  (declared from the settings, re-declared under the gate's lock on every instance). A
  translation row is updated, deleted and viewed by whoever may do so to the item, and by a
  translator holding the subtype's translate permission and the language's
  (`Grants::can_translate`; the list form adds `AllOf[subtype, Translation(true), Languages]`).
  On top of that, every decision on a translation is made on its original as well, deny wins:
  the principal must be able to **view the original** (role permissions, `restrict_query` and
  the access hooks, as for the original itself); changing, adding or deleting a translation is a
  **change of the item**, so the original's `update` access hooks are asked; the hooks of a
  translation receive `original` (as stored) beside `entity` (with its `language`) — and so do
  its field access hooks (`view_fields`, decided on the original as well: fourteenth review E1)
  and `load` hooks (`{"entities": […], "originals": {translation id: original}}`; plugin
  replies may not change `originals`); "own" is the
  **original's current owner** (in lists `Original(Owner(account))`, for `edit_own` and
  `delete_own` as for `translate_own`); deleting a translation, directly or in an original's
  cascade, asks the original's `update` hooks; and only someone who may
  **edit the original** may publish a translation of an unpublished original. A translator never
  gains anything on the original. **What a translator sees of an unpublished original:
  nothing** — neither its values nor its translations nor their previews — unless they may view
  it (`<type>.view_unpublished`, or edit or delete rights on it); sites whose translators work
  before publication grant them `view_unpublished`, and such a translator may write and save
  the translation unpublished, but not publish it. Adding a translation
  (`EntityAccess::create_translation`) needs the original viewable, then edit rights on it or the
  translate permissions, then the original's `update` hooks and the `create` hooks (told the
  original) to consent; fields hidden from the translator are left out, and the translator is the
  author of every value. The language a translation is made from must be the original's or one
  it has a translation in.
- **Showing an item in a language** (`translation::shown`): the translation in the request's
  language when the visitor may view it (and so its original: unpublishing or deleting an
  original takes every language out of public view at once, and its translations' pending
  publish schedules are cancelled), else the enabled languages of its fallback order, else the
  original — never a version the visitor may not view. A translation is shown *completed*
  (`translation::completed`, the only way to fill in shared values: the admin's live preview of
  a translation uses it too) with the original's shared values, under the item's id and creation
  time, in its own language; each value — shared or per-language — only if the viewer may see
  that field on the translation **and on the original** (one field access decision:
  `display::visible_fields`). Public item
  pages, term pages, the
  front page and term listings (`localize`), menus and breadcrumbs use it; a translation's own
  `/content/<id>` answers with a 301 to its item's address in its language, once the visitor may
  see it.
- **Addresses.** Aliases use the paths crate's language slot: an original's alias in `und`, a
  translation's under the item's id in its language (`alias_at_in`, `address_in`); a translation
  without one uses the original's under its language's prefix. Generated and form aliases of a
  translation go to its slot; deleting a translation removes it. Redirect lookups try the
  language's slot first. **One path names one item** across the site-wide slot and every
  language's (thirteenth review D4): an alias in a language's slot is unique against that slot
  and the site-wide one (another item's site-wide path is suffixed, never taken), a site-wide
  alias against every slot, and a manually managed redirect is refused at a path that is a page
  in a slot that answers first. No single unique key holds that rule, so every alias and
  redirect write first updates the `path_write_lock` row in its transaction: writes that take
  a path are serialized across processes on every backend (fourteenth review E7). Pairs stored
  before the rule are listed by `corlith db check-paths` (it fails while there is one; nothing
  is changed: fourteenth review E8). **A language's alias names a version only to whoever may
  view it** (fourteenth review E3): every address of an item in a language — links, menus, the
  switcher, `hreflang`, the sitemap, the front page, redirects, `/fr/content/<id>`, a page's
  own path and the pieces' conditions — is built by `translation::path_for`/`addresses_for`,
  which use a translation's alias only for a principal who may view that translation (else the
  item's site-wide alias); and a request for a language's alias resolves only for such a
  principal (for anyone else it is an unknown path). An alias is still generated for an
  unpublished translation, but shown to nobody who may not see it.
- **Page cache.** `PageCache::render` keys every page by the task's language and declares its
  context with its source (`language@url`, or `language@header:accept-language`, which puts
  `Accept-Language` in `Vary` — whenever `Accept-Language` may choose, also when it chose
  nothing and the site language answers: thirteenth review D20), so no page is served in another
  language; the layout and menus
  caches are keyed by language too.
- **Layout.** `canonical_url` carries the language's prefix; `alternates` lists the `hreflang`
  of the versions a visitor who is not signed in may view (and `x-default`), `languages` the
  switcher. Each enabled language has its own sitemap series (`/<prefix>/sitemap/<n>.xml`,
  listed by `/sitemap.xml`) of the versions published in it.
- **State** (`entity_translations`): per translation, the language it was translated from and
  whether it is outdated (an original's title or per-language values changed: `entity.updated`);
  a translator's save marks it current unless they keep it marked. The state is a hint for
  translators, never an access decision.
- **Web API**: see "Web API" below (the request's language, items in their version for it,
  translations as sub-resources written through `translation::add`/`save_moving`).
- **Not done** (open items): working copies of a translation not yet saved.

### Configuration translation (`corlith_entity::config_translation`, `corlith_kernel::language::configuration`)

*Written, awaiting independent verification.* Human-readable text inside configuration is
translated per language without copying the configuration.

- **Schemas mark text.** `ConfigSchema::translatable(name, data)` lists a document's text
  members: a stable key made of identifiers (`fields.body.label`, `links.<id>.title`, never an
  array index), its JSON pointer, a length bound and a kind (`Line`, `Lines`, or `Formatted`:
  only its `value` is translated, its format kept). Marked: content types and term sets (label,
  description, field labels and descriptions), menus (label, link titles at any depth), listings
  (label, description, empty text, page title and description, visitor filter, choice and sort
  labels), placements (piece titles, and the text of `text` pieces), stage sets (label,
  description, stage and move labels), presentations and entry forms (label, section labels,
  entry-form help texts) and the site name.
- **Overlays are configuration**: `config_translation.<language key>.<original>` holding
  `{ "texts": { key: text } }`, exported and imported with the rest and checked on save and on
  import by one function (`ConfigStore::overlay_problems`): only keys the original's schema marks,
  bounded, no control, bidirectional-control or invisible formatting character, no line break in
  a one-line member. An overlay for the site language is refused.
- **Applied at read time by one function** (`config_translation::apply`), behind
  `ConfigStore::get_in`/`get_as_in`/`list_in` (one query reads the original and its overlay),
  `SubtypeStore::get_in` and the kernel's `ConfigTranslations` (`ctx.config_translations`: cached
  per overlay, tagged with it; `shown` follows the request's language). It writes only at marked
  locations, only over a string (or a formatted member's `value`), never adds or removes, and
  checks each text again (a stored overlay that fails is ignored). Readers that **display**
  configuration go through it (shared `site.name` and page metadata, menus, placements and
  pieces, listings and their feeds, render trees and entry forms, stage labels and the review
  queue); readers that edit or decide behaviour read originals, so a translation can change text
  only — never an address, a permission, a field type, a criterion or a URL.
- **Who.** Per language, the restricted `language.<key>.translate_configuration`, declared and
  retired with the per-language translate permissions. Saving goes through the authority gate
  (audited `config.translation.update`, or `menu.translation.update` /
  `theme.placements.translation.update` for a menu or the placements); formatted members need the format's use permission. In
  export and import each language's overlays belong to holders of that language's permission.
- **Caches** that hold configuration text are keyed by language (pieces, menus, listing pages and
  feeds, page cache) and invalidated by the overlay's tag.
- **Admin.** `Admin/ConfigTranslation/Index` and `Edit` (`/admin/config-translation`) show each
  member beside its translation (`lang`/`dir` on both, bounded inputs); configuration pages link
  to it ("Translate").
- **Text formats**: a form shows a translated label with the format's own name in brackets,
  since a translator may write anything; labels that would read alike are told apart the same way.
- **Listings and stages in the administration**: the choice of a listing (home page, pieces), the
  filter of the content list by stage and the refusal of a move are in the request's language; the
  pages where listings and stage sets are changed or deleted show the original, so a translation
  cannot pass one off as another.
- **Not covered** (open items): presenter and input settings text, the names of the permissions of
  moves, admin lists of content type
  labels, mail texts (not configuration).

### Interface translation (`corlith-i18n`, `corlith_kernel::language::interface`)

*Written, awaiting independent verification.* Every user-facing string Corlith produces is a
message of a [Project Fluent](https://projectfluent.org) catalogue.

- **Catalogues** are `crates/corlith-i18n/catalogues/<language>/<scope>/<area>.ftl`, embedded at
  build time. Scopes: `server` (formatted by Rust only: validation, flash messages, permissions,
  menus, mail), `public` (public and sign-in pages) and `admin`; the admin's browser catalogue
  holds the public messages too, the public one never the admin's. English is complete; French is
  a complete, unreviewed machine translation (each file says so in its first line). Message ids
  are kebab-case, prefixed by area (`admin-content-…`, `site-…`, `auth-…`, `ui-…`, `common-…`);
  `pkg-` is reserved for packages. Messages are text, never markup.
- **Checks** (`corlith_i18n::catalogue`), the same for the framework's files (in its tests),
  packages' catalogues and the site's overrides, treating each as hostile input: size, and brace
  nesting counted on the raw text before the parser sees it; no junk, unique ids, a package's
  ids under `pkg-<id>-`; text and string literals hold no tag-like `<…`, no character reference,
  no control, bidirectional embedding/override/isolate or invisible formatting character (joiners
  and directional marks are allowed); only `NUMBER` and `DATETIME` with allowed options; bounded
  placeables per pattern; references that resolve to a scope the referrer may see, no cycle, and
  no message whose expansion through references exceeds a size or depth bound (the "billion
  laughs" of nested references). The formatters keep their own budgets as well (fluent-bundle's
  placeable limit; the browser's 100 placeables and depth 10).
- **Server side.** `Message` (an id and arguments: text, numbers, times) and `Text` (a message
  or plain text, which dereferences to its English wording) are re-exported by `corlith-core`;
  `msg!("id", name = value)` builds one. `ValidationErrors`, `Error::invalid`, flash messages,
  permission titles and descriptions and admin menu labels are `Text`. **A `Text` serialises in
  the language of the request the task serves** (`corlith_i18n::current`, set by language
  resolution together with `translation::current`), so handlers pass messages, never languages;
  flash messages and flashed validation errors are kept in the session as messages
  (`corlith_i18n::stored`) and shown in the language of the page that shows them. The formatter
  is `fluent-bundle` (concurrent bundles per language: the language's catalogues, packages' and
  overrides, then English's), with a number formatter and a `DATETIME` function that follow a
  small table of conventions (separators, month names, date order; others the international way).
  Placeables are isolated (FSI/PDI) in right-to-left languages only.
- **Browser side.** The server compiles each language and scope into a compact JSON catalogue
  (`corlith_i18n::compile`: patterns as text and a few expression kinds) that
  `frontend/src/lib/messages.ts` evaluates — selectors and plurals with `Intl.PluralRules`,
  `NUMBER`/`DATETIME` with `Intl` — instead of shipping a Fluent parser and runtime (a few hundred
  bytes against several KB of `@fluent/subtype`). Components use `useT()`; ids are literals in
  `t("…")` or `messageId("…")`. The catalogue is a content-addressed asset,
  `/interface/<language>/<public|admin>.<hash>.json`, served outside the session (cached for a
  year when the hash is current, `no-store` otherwise), named by the page head
  (`<link rel="preload" as="fetch" data-messages>`) and fetched before the app mounts; nothing
  is added to page props. The render service is sent the same catalogue with the page
  (`catalogue`, `catalogueHash`), so the server's markup and the browser's agree. **The page's
  Inertia version is `<assets>~<hash of the whole catalogue>`**: a visit to a page with other wording
  (another language, admin and public, a changed override) is a full page load, so a page is
  never shown with the wrong catalogue. Messages only some pages show are
  left out of the catalogue of every other page, by the start of their ids
  (`ADMIN_PAGE_PREFIXES`, `PUBLIC_PAGE_PREFIXES`: the Page Designer's `admin-design-…`, more than
  a quarter of the admin's wording; an account's sign-in security; image renditions; a listing's
  groups; the links to a preview). The pages that get the whole are told by their address
  (`language::interface::wants_whole`), and no other page names one of these ids
  (`frontend/src/i18n.test.ts`). The part and the whole have one version, the whole's, so a visit
  between their pages is no full load, Back and Forward stay in the history, and the designer may
  read other pages (the media library). The address alone decides what a page is answered with,
  never what the browser has, so the page cache is right for everybody. A page that needs the whole
  says so in the page object (`wholeWording`); a browser whose document came with the part fetches
  it before the page is drawn (`frontend/src/lib/wording.ts`), at the address of its own catalogue
  with the hash of the version, and keeps it for as long as the document lives. If it does not
  arrive, asked for twice, the document is loaded instead: a page never shows ids. Dates in components follow the
  page's language (`<Time>`, `formatDate(…, lang)`).
- **Packages** declare catalogues per language; they are checked on install and their messages
  (`pkg-<id>-…`) join the server's and the admin's catalogues (`InterfaceService::set_packages`).
- **Overrides** are configuration, `interface.overrides.<language key>` (`{ messages: { id: text } }`),
  changed only through the authority gate by holders of the restricted `interface.override`
  (audited `interface.overrides.update`), by its pages or as a Fluent file (`translations.import`);
  no export or import of configuration takes them, so no undo either. `OverridesSchema` checks them: the id must exist in English, the text is a Fluent pattern using only that
  message's variables, no references, the same character and markup rules. The admin's
  `Admin/Interface/Index` searches every message by id and wording per language and shows
  invisible characters written out (`⟨U+200F⟩`).
- **Checks in the build.** `corlith-i18n`'s tests fail when a framework catalogue fails its
  checks, when an id used in Rust (`msg!`) or the frontend is missing from English, or when
  another language has ids English lacks, and print the ids each language has not translated
  yet; `frontend/src/i18n.test.ts` checks ids again and that public pages use public ids only;
  the ESLint rule `corlith/no-literal-text` refuses literal text in JSX and text props
  (`UNCONVERTED_FILES` lists files not converted yet: none).

## Themes, zones and placements (`corlith-theme`)

*Written, awaiting independent verification.* The crate holds the shapes and checks (pure);
`corlith_kernel::themes` (module `themes`, a reserved name) installs, compiles, stores, serves and
applies them; the admin's `Admin/Themes/*` and `Admin/Placements/Index` pages and `corlith theme`
are their interfaces; the frontend's `SiteShell` draws every public page from them.

### The trust model, and why

A theme may come from an author nobody trusts. Whatever it contains, it must not run script in
visitors' browsers or on the server, read data it is not given, weaken the content security
policy, or change how the administration or a sign-in form looks. Three models were weighed:

1. *Themes as code* (templates, JSX or JavaScript the page runs, as in many CMSs): a theme could
   read the page (and the session's CSRF token), send it anywhere its script can reach, and
   change what any form posts. Running it safely would need a second origin, isolated frames and
   a message bridge for every page, which the public pages cannot afford. Refused.
2. *Theme behaviour in the WebAssembly sandbox on the server* (a theme computes markup):
   markup from a sandbox is still markup the page shows; it would need the sanitiser on every
   page and still could not be kept off the sign-in form's layout. Not needed for anything a
   theme must do. Refused for now (a theme that needs behaviour is a plugin, which may provide
   pieces through the hook model below).
3. *Themes as declarative packages* (chosen): a theme is **data**. Corlith's own React components
   render every page; a theme chooses from a fixed vocabulary (which zones its pages have, the
   arrangement of each kind of page) and supplies stylesheets, images, fonts and the defaults of
   typed design tokens. Everything is checked when the package is installed and again whenever it
   is compiled, and what is served is what Corlith wrote out, not what the author wrote.

A "trusted, locally developed theme with its own components" would need new trust (code compiled
into the site's frontend build). No package can select such a mode: a site that wants custom
components changes the frontend in its own repository and build (`frontend/src/components`),
which is the operator's decision and outside the package system entirely; nothing in this
design reads a component from a package.

### Packages

A theme package is a plugin package (`docs/plugins/manifest.md`) with `kind = "theme"` and a
`[theme]` section (`corlith_theme::spec::ThemeSpec`), no `plugin.wasm`, and nothing that runs or
reaches anything: the manifest refuses capabilities, hooks, routes, permissions, settings,
dependencies and `security_critical` for a theme, and the package refuses a component. So it
goes through exactly the same machinery as a plugin — signature and trust anchors, the
publisher ledger and its key pins, revocation, review and consent (`consent_sha256`, the
password again), staged upgrades, the minimum release age, activation of an installed version,
rollback, retention — with nothing granted. One id is one kind for ever (a theme never replaces
a plugin, which would drop its restrictions without review). A theme upgrade that *adds*
something the installed version did not have — a stylesheet, a font, a zone, an option
(`ThemeSpec::added_since`) — waits for review like a plugin upgrade that declares a new hook;
changed contents of files it already had pass the same checks at every compile. Installed themes
count as installed plugins for the publisher-ledger rule at start.

### What a theme's files may be

`CompiledTheme::compile` checks every file and refuses the whole package with every reason:

- **Types by extension, confirmed by contents**: stylesheets (only those `[theme].stylesheets`
  lists), PNG, JPEG, GIF, WebP (sniffed by the media pipeline), SVG (sniffed, then the media
  crate's strict SVG check: no script, event attribute, `foreignObject`, external reference),
  WOFF2/WOFF/TTF/OTF (magic numbers), `.txt` (plain text). Anything else — JavaScript, HTML,
  `.htc`, archives — is refused. Plain file names only (`[A-Za-z0-9._-]` segments), at most
  2 MiB a file, 16 MiB and 256 files a theme.
- **Stylesheets** go through `corlith_theme::css::filter`: a CSS Syntax Level 3 tokeniser and a
  parser written for this purpose (no third-party CSS engine), then allow-lists of at-rules
  (`@media`, `@supports`, `@keyframes` named `theme-…`), properties, functions, units,
  pseudo-classes and pseudo-elements, and attribute selectors limited to presentational state
  (`aria-*` states, `dir`, `lang`, `role`, `hidden`, `open`, `disabled`, Corlith's `data-zone`,
  `data-piece`, `data-kind`, `data-arrangement`) — never `value`, `name`, `type`, `href`,
  `src`. `@import` and `@font-face` are refused (fonts are declared in the manifest and Corlith
  writes their `@font-face`); every `url()` must name an image or font of the package by a
  relative path that stays inside it (no scheme, `//`, `data:`, query, fragment, escape or `..`
  past the root) and is rewritten to that file's fingerprinted address; `expression()`,
  `behavior`, `-moz-binding`, `attr()`, `image-set()`, `element()`, `paint()` and every
  function outside the list are refused. With no remote address anywhere, an attribute
  selector has nowhere to send what it matched. Escapes are decoded and identifiers limited to
  a plain character set (refused otherwise), strings re-escaped, comments dropped (they become
  whitespace, so tokens they separated stay separate), and the output checked once more for
  `</`, `<!--`, `-->` and `/*`. Bounded: 256 KiB a stylesheet, 200 000 tokens, 5 000 rules, 16
  levels of nesting, 3 of `@media`/`@supports`.
- **Scope.** Every selector is written out inside `.corlith-themed` (`html`, `body` and `:root`
  may only start a selector and then mean that root, followed by descendants only — `~` and `+`
  after it would reach the root's siblings and are refused; `:host`, `:scope`, nesting and classes
  starting `corlith-` are refused). The class is on the public pages' root only — never in the
  admin and never on a page that takes credentials — so no rule of a theme can reach the admin
  or a sign-in form even if its stylesheet were loaded there.
- **Protected properties.** `!important` on `all`, `animation*`, `transition*`,
  `scroll-behavior` and `outline*` is refused, and Corlith's reduced-motion rule (on the page
  root and everything in it) and its keyboard focus outline (offset included) are `!important`
  inside the cascade layer `corlith-protect` (`app.css`). An important declaration in a layer
  beats every unlayered one, and theme stylesheets are unlayered (`@layer` is refused), so no
  selector, specificity or order of a theme rule can beat them (thirteenth review D8). The
  ring is also **painted** (fourteenth review E2): the focused element gets `clip-path: none`,
  `filter: none`, `opacity: 1`, `visibility: visible` and `transition: none` in that layer
  (transitions outrank even layered important declarations, so the focused element starts
  none), and a rule about focus (`:focus`, `:focus-visible`, `:focus-within`, anywhere in its
  selectors) may not set `clip-path`, `filter`, `mask`, `opacity`, `transition*` or
  `visibility`. Reduced motion covers every pseudo-element a theme may style (`::marker`,
  `::first-letter`, `::first-line`, `::placeholder`, `::selection`, `::before`, `::after`) and
  resets animation and transition delays. Not covered: an ancestor's `overflow: hidden`
  clipping a ring at its edge, or a theme hiding the focused element altogether. Custom
  properties named `--corlith-…` are the settings' and cannot be declared.

### Serving, and the content security policy

Compiled files are served at `/theme-assets/<id>/<fingerprint>/<path>` and the token stylesheet
at `/theme-tokens/<id>/<fingerprint>.css` (fingerprint: 16 hex digits of the SHA-256 of the
served bytes), by exact lookup among what this process compiled from the version of a theme that
**runs now** (a theme disabled, uninstalled, held or replaced since serves nothing, though its
files may still be in memory; thirteenth review D16; the request path is a key, never a file
path), outside the session layer (no cookie read or set),
with `Cache-Control: public, max-age=31536000, immutable`, `X-Content-Type-Options: nosniff`,
`Cross-Origin-Resource-Policy: same-origin` and `Content-Security-Policy: default-src 'none';
sandbox`. A file changed on disk after install fails its install digest and is not served. A
miss compiles only the **site's** theme, one compile at a time per process, and a theme that
cannot be read or compiled is remembered as such, so requests naming the other installed themes
cannot make a process compile them in turn (thirteenth review D15); a theme whose files could
not be *read* is tried again after 30 s (a compile failure stands for those contents), and a
request for a token stylesheet this process does not hold computes the site theme's at most
once a second (fourteenth review E12); a previewed theme is
compiled when its preview page is rendered (on another instance its files answer not found
until then).

**The pages' content security policy is unchanged** (`script-src 'self'`, `style-src 'self'`,
`font-src 'self' data:`, `img-src 'self' data: blob:` plus `text.image_hosts`): theme files come
from this site, stylesheets may name no other origin, and nothing a theme supplies is inline or a
script. The stylesheet links of a full page load are written by the server
(`corlith_http::PageStyles`, `ThemeStyles`): only plain same-site paths, never on `Admin/*` pages.
`Auth/*` pages link the same token stylesheet and theme stylesheets as the rest of the site, so
sign-in matches the public look. Design sheets stay off those pages. A theme font may not take
the name of a family Corlith's own stacks fall back to (`spec::RESERVED_FAMILIES`). After
client-side visits the frontend keeps the same links (`syncStyles`), removing them in the admin.

### Settings, the site's theme and previews

- `theme.site` (`{ active }`) names the site's theme; `theme.settings.<id>` holds a theme's
  settings (`ThemeSettings`: tokens, options, a logo). Configuration owned by
  `themes.administer` (restricted), changed only through the authority gate in one transaction
  with the audit record (`theme.activate` with the version, `theme.settings.update` with before
  and after), exported and imported (`theme.*`). Only a running theme that compiles can be chosen,
  and an import may name only a running theme as the site's; uninstalling the site's theme
  clears the choice in the same transaction (audited with the uninstall), so a package installed
  later under the same id, from any publisher, goes live only through `theme.activate`
  (thirteenth review D17).
- Settings are typed: colours `#rrggbb`, fonts from the theme's families or four generic stacks,
  options from the declared values, a logo that is a public raster image of the media library.
  Every text pair (`text`/`background`, `text`/`surface`, `muted` on both, `link` on both,
  `accent_text`/`accent`) must reach WCAG 2.2 AA (4.5:1), and the accent, which colours the
  keyboard focus ring, 3:1 on `background` and on `surface` (thirteenth review D24), when saved
  (refused below, not merely warned), and when applied (a stored document that fails, after an import or a theme upgrade,
  is not applied: the theme's own checked defaults stand). The theme's defaults are held to the
  same rule at install. **Corlith's own state colours** (field errors, the required marker,
  invalid inputs, notices, buttons, borders) are written into the token sheets too, chosen for
  the theme's background (`settings::state_colours`: the light or dark set by the background,
  and each colour painted straight on the page held to 4.5:1 on the background and the surface,
  else the theme's `text`), so a theme's background can never hide an error message on a
  credential page (fourteenth review E4).
- A **preview** is a session key (`theme_preview`) set by `POST /admin/themes/{id}/preview` for
  an account holding `themes.administer`, honoured only while it still holds it; visitors and
  other sessions never see it. Signed-in pages are never stored in or served from the page
  cache, and the theme reaches a page only through the per-response `theme` shared prop, so a
  preview cannot leak into a cached page.
- **Failure never stops the site.** Nothing is compiled at start; a theme is compiled on first
  use and kept in memory per running version (by its contents digest). A theme that is not
  running (disabled, uninstalled, held, files changed) or does not compile is logged and the
  built-in look stands in on every page, error pages included; the themes page says why.

### Zones, pieces and placements

The site's placements are one configuration document (`theme.placements`, owner
`placements.administer`, a restricted permission: placements reach the text and links around
the credential pages too; thirteenth review D10), independent of the theme: zones are a fixed vocabulary, so a piece in
a zone the theme lacks is simply not shown. A placement has an id, a zone, an optional heading,
a piece (`branding`, `menu`, `text`, `content` — an item of the `block` entity type in its
`full` presentation —, `terms`, `listing` — a listing's first results, see "Listings" —, `plugin`),
an enabled flag and conditions (path patterns `/about` or `/blog/*`, optionally inverted; page
kinds; content types of item pages; the viewer's roles; languages — the request's language,
`RequestLanguage`, each named language one of the site's). Checked on save (shapes, bounds,
plain text, what each piece names) and on import (shapes and bounds; a missing menu, item, set
or plugin later leaves the piece out). Changed through the gate, audited
(`theme.placements.update`).

Pieces are **resolved on the server, per page and per viewer** (`themes::placements::pieces`):
conditions first, then each piece with the viewer's own rights — a menu through the same
restricted listing as the page's menus, a content piece only when the viewer may view a version
of the item — the one `language::translation::shown` picks for the page's language, by the same
fallback rules as item pages — (then with their field access and the presentation, as items are
shown everywhere else), a term list restricted in its query and each term in the page's
language (`translation::localize`), linked with that language's prefix, like the menus. A page's
path, for the conditions and the cache, is its address without the language's URL prefix
(`language::resolve::page_path`; an item page's: its address in the page's language), so `/fr/admin`
is the admin and gets no theme. The page path is the path the router routed (`RoutedPath`,
recorded by `resolve` before anything else runs), never derived from where the language came
from: with an account's admin language preference `/fr/admin/…` is still the admin, error
pages included (fourteenth review E5). They reach a page in its `layout`
prop (`layout.zones`), and on sign-in and error pages in the `theme` shared prop
(`theme.pieces`, for which the HTTP layer tells the shared props the page's component:
`SharedProps::shared_for`); both are built per response, so pieces never enter the page cache.
For visitors whose pages are cached (not signed in, and no plugin subscribes to a hook that decides
what they see) the resolved pieces, except those of plugins, which are filled in afterwards,
are cached in the `paths` bin keyed by the shared change counter, the page and its language,
tagged with the placements document, for at most an hour, and never when a content piece shows
a private file; everyone else's are resolved per request. Error pages answer any address, so
theirs are kept not by the address but by which placements it matches (exactly those are
resolved for the entry), and the menu links of the address asked for are marked afterwards.

**Plugin pieces** come only from a plugin's own hook `<plugin id>.piece` (its own namespace,
declared in its manifest, so reviewed), called directly with `{ name, page: { kind, path,
language } }` — never the viewer. The reply must be exactly `{ "items": [{ "text", "href"? }]
}`: at most 20 items, plain text without `<`, control or bidirectional-override characters,
addresses that are paths of this site or `https://` URLs (`check_plugin_reply`); anything else
leaves the piece out (logged). The frontend renders the items as text and links (a path through
Inertia, an `https` URL with `rel="noopener noreferrer nofollow"`).
Since interface 0.3 the reply may be a UI document instead (`plugin_public::pieces`), in a zone or as
a `piece` part of content, checked and prepared like a plugin's page (`plugin_public::documents`).

### Rendering and accessibility

`SiteShell` draws every public page — home, items, terms, previews, error pages and the sign-in,
sign-up and password pages — from the `theme` prop: the root `.corlith-site` (plus
`.corlith-themed` where the theme's stylesheets apply, and the option classes), a skip link to
`#main`, the preview notice, then `header` (banner: the header zone — the site's name and logo by
default —, the navigation zone — the `main` menu by default —, the account links), the
`announcement` and `feature` zones (`role="region"`, labelled), the body in the page kind's
arrangement (labelled `aside` sidebars only when they have pieces), `main` with the zones before
and after the content, and `footer` (contentinfo: the footer zone, else the `footer` menu and
the site's name). Server-rendered by the render service and hydrated; the admin is drawn by its
own layout and carries no theme. Corlith's base styles keep focus visible and honour
`prefers-reduced-motion` over any theme.

**The standard is WCAG 2.2 AA** for the admin, the account pages and the public pages in the built-in
look and in the default theme, in English and French, light and dark, at a desktop's width and at 320
pixels. What is checked, and how ([guide/quality.md](guide/quality.md) says it for site owners):

- `frontend/e2e/accessible-pages.ts` is the list of every page (component → how to reach it), and
  `frontend/e2e/a11y.spec.ts` checks each through `expectAccessible` (`accessible.ts`): axe-core with
  the WCAG 2.0 to 2.2 A and AA rules, colour contrast and target size included, and at 320 pixels
  nothing that scrolls sideways but a table in its own box. States no address opens (a confirmation,
  the step-up dialog, a form with errors, the phone menu, an empty list) and keyboard paths are tests
  of their own. `themes.spec.ts` does the public pages in Harbour, `two-step.spec.ts` and
  `setup.spec.ts` the pages only they reach.
- `frontend/src/accessible-pages.test.ts` (in the checks per push) fails when a file under
  `src/pages` or a component in [PAGES.md](PAGES.md) has no entry in that list, or an entry names a
  page that is gone. The pages of plugins are listed with who owns them, not checked.
- `frontend/src/styles/contrast.test.ts` holds the tokens to 4.5:1 for text and 3:1 for the edge of a
  control (`--color-control`) and the focus ring (`--color-focus`), which axe does not measure.
- After a visit within the app the focus goes to the new page's `main` (`lib/reading-position.ts`), so a
  screen reader starts there and the next Tab is in the page; on the same page it stays where it is
  unless what had it is gone. A table that scrolls in its box is reached by keyboard while it
  does (`TableWrap`).
- `src/themes.a11y.test.tsx` runs axe-core over the default theme's home, item, sign-in and error pages
  without a browser, per push, and proves that the check finds an image without `alt`, a button without
  a name and skipped heading levels.

### Performance

Two measurements, one budget file, `xtask/perf/budget.toml`; both run in the nightly workflow. What
depends on the machine (times) is printed and never fails.

- `cargo xtask perf` builds the frontend, renders the home page, an item, the dashboard, the content
  list and the editor through the render service as the server does, and adds up what a first visit
  downloads, compressed: the document, the scripts, the styles.
- `cargo xtask bench [sqlite|postgres|mysql|mariadb]` runs `crates/corlith-admin/tests/bench.rs`: the
  same site is built with 3 items and with 150, and each kind of request (front page, item, listing,
  term, search, feed, sitemap, the admin's lists and editor, the web API; signed out with nothing
  cached, signed out from the cache, signed in) is counted: statements sent and bytes answered. It
  fails when a request exceeds its budget, when it sends more than a few statements more on the larger
  site (`GROWTH` in `xtask/src/bench.rs`: one per row is a defect) unless its entry says why in
  `per_row`, and when a request has no entry. `CORLITH_BENCH_TRACE="search, reader"` with
  `--nocapture` prints the statements of one of them.

**A list is decided as one set.** `EntityAccess::viewable_ids` decides `View` for the rows of a list
exactly as `allows` decides it for one (held together by a test over every kind of principal, with
hooks), in a few statements for all of them; search, listings (`translation::shown_all`), the
titles of referenced items and the references in answers of the web API and the tools go through it, and the loops that present a list read the stored rows once
(`presented::stored`). A new list does the same. In a request that decides each question once
(`deciding_once`) it uses and keeps those answers, each for exactly the row it was given for.

Measured 2026-12-24 (Windows 11 development machine, SQLite, a build without optimisation). A first
visit, compressed: home page 155 KB (scripts 141, styles 8, document 3), item 151 KB, dashboard
225 KB, content list 225 KB, editor 244 KB. Statements on the site of 3 items and on that of 150: a
search by a signed-in reader 21 and 22 (29 and 618 before lists were decided as one set), a listing 29
and 35 (41 and 179), the content list searched 19 and 20 (27 and 616), the editor 20 and 20, any public
page from the cache 5 to 15. What still grows does so by the authors a page names, three statements
each, and in the web API's lists by a pair for every six items.

## Listings (`corlith-listing`)

**The home page and error pages.** `system.site`'s `home_page` (`corlith_kernel::home`) puts a
published content item or a listing's page at `/`. Access is that of the thing shown: a viewer
who may not see the item gets the list, and listing results are restricted as on the listing's
page. One page has one address: `path_for` and `addresses_for`, through which links, canonical
addresses and the sitemap are made, say `/` for the item while it is shown, and its other
addresses (the listing's page path likewise, a translation's internal path, and former addresses,
in the web API's answer too) answer 302, never 301, since the setting may change. The page is cached as `CachedPage::Home` and tagged with the site settings, and every
change moves the decision epoch. The sitemap lists the front page and the listing pages that are
indexable and need no address parameter before the items.

Error pages outside the admin are rendered on the server like other public pages (never for a
signed-in account) and start no session, except a failed CSRF check, which needs one for its
retry. At most 16 pages are rendered at once by a server process, and an error page only while fewer
than four are under way, since any made-up address asks for one; a page above that is drawn in the
browser without waiting (`inertia::ssr::Renders`). They carry the status and the public message only, so what exists is not told.

*Written, awaiting independent verification.* The crate holds the definition, its checks, the
compilation of criteria and visitor input and the feed documents (pure); `corlith_kernel::listings`
(module `listings`, a reserved name) stores, checks, routes and runs listings; the admin's
`Admin/Listings/*` pages, the public `Site/Listing` page and its feed, the `listing` piece and the
web API's `/api/v1/listings/{name}/items` are their outputs. Guide: [guide/site-builders.md](guide/site-builders.md#listings-saved-queries-over-content).

- **Definitions are configuration**: `listing.<name>` (`corlith_listing::Listing`), owned by the
  restricted `listings.administer` (a listing's page takes a site path and its criteria decide
  what is published together), changed only through the authority gate in one transaction with
  the audit record (`listing.update` with before and after, `listing.delete`), exported and
  imported. Every object refuses unknown keys. Checked alone by `ListingSchema` on every import
  (bounds: 1–10 subtypes, 30 criteria, groups 3 deep, 50 values in an `in`, 256 characters a text,
  3 sort keys, pages of 1–50, at most 50 pages, 8 visitor filters with 50 choices, 6 visitor
  sorts, 12 shown fields; plain-text labels; types `content` and `term` only), and against its
  subtypes — the import's or the stored ones — on save and import (every field named exists with
  one type in all the listed subtypes; a condition's operator and value suit the field's kind,
  `corlith_entity::FieldKind`, the one classification the web API's filters share: formatted
  text, JSON, files and images are never selected or sorted on; a term parameter names a term
  reference field; the presentation exists for every subtype). The page path is held to the alias
  rules (cleaned, canonical, no reserved prefix — `/listing` included). Every path the page
  answers — the path, one segment below it when the listing takes an address parameter,
  `<path>/feed` when it has a feed — is **claimed** in the paths store
  (`corlith_paths::store::Claim`, table `path_claims`) under the paths' write lock, inside the
  gate's transaction: a claim over an alias (any language's slot), a redirect or another
  listing's claim is refused, and the alias and redirect writers — manual, generated and
  imported — count claims in their one "is this path taken" check (`store::taken`), so a
  generated alias steps to a free suffix and a manual one or a redirect is refused (fifteenth
  review F7). An import re-claims every stored listing's paths, checked, in its transaction;
  the start adopts the claims of listings stored before claims existed (what they shadow, `db
  check-paths` reports). An import checks every listing the store will hold against the
  subtypes it will hold (F14).
- **Criteria compile to restrictions, never to SQL text** (`corlith_listing::compile`): properties
  to `Status`, `Owner`, `TitleContains`, `Created`/`Updated` (`TimeBound`, compared as the
  backend's timestamps, clamped to what a column holds) and `Languages` (the original's language;
  `page` is the request's, and the site language includes items written before languages,
  `und`); fields to `Field` restrictions with typed values (numbers as numbers, ids as lower-case
  hyphenated ids, times as RFC 3339) under their quantifier; groups to `AllOf`/`AnyOf`. The query
  builder binds every value and every field name. The listing's subtypes limit the query; the
  criteria, the visitor's filters and the parameter are ANDed onto it with `restrict`.
- **Visitor input** (`corlith_listing::input`): only the keys the definition declares (each an
  identifier, never `page` or `sort`), each at most 100 characters (20 values for an `in`),
  held to its choices, typed like a criterion; `sort` names a declared sort order; `page` is 1–50.
  Pages read leniently — anything undeclared or invalid is dropped, never passed on — and the page
  cache's key is the canonical form of what was used; the web API reads strictly (400 for
  anything else).
- **Every result passes the item's own view decision** (`listings::run`). The query runs through
  `EntityAccess::query` (restricted in the database by role permissions and every
  `restrict_query` handler), then each row, re-read as stored, goes through
  `translation::shown`: `EntityAccess::allows` (the access hooks, deny wins; a translation only
  where its original is visible) and the version the viewer sees in the page's language, with
  the original's shared values only where the viewer may see them. Rows it refuses are left
  out. While no `entity.access` handler is subscribed at any scope of the listing's subtypes, the
  database restriction *is* the decision and `total` counts exactly the visible rows; while one
  is, rows are read in batches and checked one by one and no total is given (`null`: the
  database's count could include rows a hook denies). **The cost of a request is bounded**
  whatever page or cursor it names (fifteenth review F1): it checks at most `scan_budget` rows
  (four pages' worth, at most `MAX_SCANNED`, 200), starting where the page before it stopped. That
  position travels as a sealed **continuation** (`listings::seal`/`resume`: AES-256-GCM under a
  per-site key, bound to the listing, the canonical input, the parameter, the language and the
  viewer), the page's `?after=` and the web API's `next_cursor`: it cannot be forged or read (a
  visitor never learns how many hidden rows a page skipped), and anything else is the first page
  (the web API: `400 invalid_cursor`). A page whose budget ran out early is shown short with a
  "more" marker. Pages then offer the first page and the next one. Visitor filters on a
  reference hold only ids of items the viewer may view (a hidden item's id matches nothing, F13).
- **Field access** (the eleventh review's B3 rule, applied): `listings::prepare` refuses to run a
  listing whose own criteria, sort or parameter use a field of a subtype with `view_fields`
  handlers (it shows nothing; the preview says why), and withdraws visitor filters and sorts on
  such fields (not offered; the web API refuses them). Each result is presented with the
  viewer's field access like every item (`presented::present`, or `present_through` an ad-hoc
  presentation of the chosen fields with their types' default presenters: the same field access,
  reference resolution and `present` hooks).
- **Outputs.** The page: the router's fallback resolves a listing's page path *before* aliases
  (`listings::route`: the path, `<path>/<value>` when it takes a parameter, `<path>/feed` when it
  has a feed) and re-dispatches to `/listing/<name>[/<value>|/feed]` with `ViaPath`; a direct visit
  of the internal address answers 301 to the path (a spelling variant of the path too). A term
  parameter must name a term of the field's sets the visitor may view (anything else 404, as its
  page); an author parameter is any id (an unknown one lists nothing: whether an account exists is
  not revealed). `Site/Listing` is built through `PageCache::render` (anonymous visitors only;
  keyed by the path, the canonical input and the language; tagged with the listing, its subtypes,
  their lists, its items and the authority tag; the decision epoch moved by every entity write and
  gate change keys it), with the layout of page kind `listing` (`LayoutPage::Listing`: the page's
  title, description and `noindex`). Past the last page is the last page. The piece
  (`themes::placements`, `PieceSpec::Listing { listing, limit }`) runs the listing for the viewer
  in the page's language, no visitor input, at most `limit` results. The feed
  (`listings::feed`) is built for the anonymous principal whatever the requester, carries titles,
  addresses and times only, and is cached for anonymous visitors keyed by the epoch and language.
  The web API read (`ListListingItems`) is the page's run for the token's or session's principal.
- **Time-relative criteria** (`within_days`, `upcoming`) count from the kernel's clock (`AppContext::clock`,
  which tests set), rounded down to the minute, so a listing's results change with time alone only
  on a minute's boundary; the listing declares them valid until the next one
  (`corlith_cache::valid_until`), and the cache keeps the page, piece or feed showing them — and
  whatever is built from those — no longer (thirtieth review; tested by the cache harness's
  `a_listing_relative_to_now_drops_an_item_as_it_ages` on a manual clock).
- **Items a reference names** (`through`, one step, content and terms). A condition, a sort key, a
  visitor filter or a shown field may be of the item a reference field names. A condition holds
  when *some named item the viewer may see* fulfils it, so *is not* and *empty* never say that a
  hidden item is there; a sort takes the first such item, and items without one come last.
  `corlith_entity::Through` compiles to a nested query over the named items with an access context
  of its own, and a nested query without one selects nothing. `EntityAccess::reach` sets it:
  1. the database restriction of the named types (role permissions, publication and stages, every
     `restrict_query` handler) is put into the nested query;
  2. while an `entity.access` handler may decide on those types, the newest `MAX_REACHED` items
     that restriction allows are decided one by one **before** the listing runs, whatever it asks,
     and the nested query is held to those allowed. The rest count as not named. The preview says
     so (`partial`); a visitor's page does not.

  Fields hidden by `view_fields` handlers are held to the rule under "Field access", for the
  reference field and for the field of the named item alike; a shown column is left out for each
  viewer it is hidden from. Bounds: 3 references followed, 10 uses, 5 named items a column, 100
  references a page. A listing whose reference now leads to types without the field it uses shows
  nothing until it is mended.
- **Groups and figures** (`groups`). A page shows groups of its items (by a field of one short value,
  or by a reference) with their number and the sum, average, least and greatest of number fields
  and the first and last of date fields, until the visitor chooses a group by the address or a
  filter, which shows its items. **A figure is an oracle**, so:
  - items the viewer may not view are left out by the same query that lists them, before anything
    is counted; an item whose named item is hidden is in the group *without*, with those that name
    nothing;
  - while access hooks decide on single items, up to `MAX_SCANNED` (200) listed items are decided
    and the figures are of exactly the allowed ones. Where there are more, or where not every named
    item could be decided (`MAX_REACHED`), **no figure is shown at all** (`withheld`), and the
    groups are ordered by name: a figure "of what was looked at" would change with items the viewer
    may not see. That some are withheld depends on how many items the database allows, hidden ones
    included, as the missing total of such a listing already does;
  - a field hidden from some viewers is never grouped by nor totalled (the listing shows nothing).

  At most 100 groups and 6 figures. SQLite adds decimals as floating-point numbers, the other
  databases exactly. MySQL 8.4 answered wrongly when it merged the inner query of a field condition into
  the grouping one, so `Through::sources` selects distinct ids from a derived table and
  `Grouping::rows` limits its inner query (found by `crates/corlith-entity/tests/through.rs` on
  MySQL). The web API, feeds and the page designer show items, never groups.
- **Measured** (4000 stories by 300 authors, an administrator's uncached page through the router, unoptimised
  build): on SQLite 34 ms for a plain listing, 39 to 50 ms with a condition or sort key of the
  author, 22 to 38 ms for groups with three figures; on PostgreSQL 208, 193 to 218 and 101 to 116 ms, on MySQL 240,
  235 to 263 and 115 to 134 ms, on MariaDB 278, 272 to 299 and 140 to 154 ms. With access hooks on both types
  the slowest was 311 ms (MariaDB).
- **Renewal.** A page or piece that follows a reference carries the list tag of `content` and
  `term`, which every save and deletion of an item, and every change of a type, takes away.
- **Not done** (open items): map and calendar outputs, "available in
  this language" criteria, grouping by the month of a date, by a field of several values or by a field
  of a named item, figures of named items' fields, groups in the web API, feeds and the designer,
  listings of entity types other than content and terms, keyset paging,
  batched access decisions, subtype renames carried into listings.

## Search (`corlith-search`)

*Written, awaiting independent verification.* The crate holds words, documents, the index trait
and its implementations, ranking and the settings (statements only through `corlith_db`'s typed
API and `frag`); `corlith_kernel::search` (module `search`, a reserved name) keeps the index and
runs searches; the admin's `Site/Search`, `Admin/Search/Index` and the content list's `text`
filter, the web API's `/api/v1/search`, the `search` piece and `corlith search` are its outputs.
Guides: [guide/site-builders.md](guide/site-builders.md#search),
[guide/self-hosting.md](guide/self-hosting.md#search).

- **Words** (`corlith_search::text`). One function cuts text into words (runs of letters, digits
  and combining marks) and folds them (compatibility decomposition, combining marks removed, lower
  case): the index, the query and the check of every result use it, so every database sees the
  same words. Words of fewer than three or more than 64 characters and InnoDB's default stopwords
  are not index words. A query is read up to 200 characters; its index words, distinct, at most
  8, are its terms; a result must hold every term as the start of a word.
- **Index documents.** One per entity row of a searched subtype of `content` or `term` (originals
  and translations, each in its language): the title (512 characters) and the plain text of the
  fields `search.settings` names (32 KiB, words only until 4096 distinct ones) — text as written,
  formatted text rendered by its format and reduced to plain text by the sanitiser
  (`SafeHtml::plain_text`), compositions to their words —, a translation completed with its
  original's shared values, and the row's revision (and its original's). A **title-only
  subtype** (field access or `load` handlers at any scope) stores no field text at all.
- **The index behind one trait** (`SearchIndex`: store, remove, candidates). `NativeIndex` uses
  each database's own facility over the folded words: Postgres GIN indexes over
  `to_tsvector('simple', …)` with `to_tsquery` prefix terms (`term:*`), MySQL/MariaDB InnoDB
  `FULLTEXT` in boolean mode (`+term*`), SQLite an FTS5 table without content of its own
  (`"term"*`, its rowid the document's explicit `seq`, since `VACUUM` may renumber implicit ones).
  `TermIndex` is a bounded table of each document's distinct words matched by prefix; it is
  chosen at start where the database's facility would miss words (MySQL/MariaDB with
  `innodb_ft_min_token_size` above 3 or a stopword table of their own; SQLite without FTS5). An
  external engine can be added as another implementation answering `(id, revision)` pairs. The
  same tests run against both on all four databases (`crates/corlith-search/tests/index.rs`):
  an index may propose more than matches, never fewer.
- **Kept up to date by jobs.** Every `entity.content|term.saved` and `deleted` notification queues
  `search.index` for the row (no unique key: a save during a running update must not be folded
  into it); the job indexes the row as stored (an original with its translations), again while it
  changed meanwhile, and forgets a row that is gone. `search.rebuild` (the admin's action,
  `corlith search rebuild` in process, and after every settings change) indexes every row with
  progress in the key/value store and then forgets documents it did not write.
- **Every result passes the item's own view decision** (`search::run`). The index's candidate
  statement selects `(entity_id, revision_id)` and is joined into an `EntityQuery` of the
  searched type (`EntityQuery::rows_at`: an entry written for an older revision matches nothing)
  that runs through `EntityAccess::query` — role permissions and every `restrict_query` handler,
  in the database; translations only where their original passes them too — newest changes
  first, at most `MAX_SCANNED` (300) rows for the whole search (sixteenth review G7); each row then goes through `EntityAccess::allows` (the access
  hooks, deny wins; a translation only where its original is visible). In a language, rows are
  the originals written in it (and, for the site language, those written before languages) and
  translations into it, so a row is a result only as the version the searcher is shown there.
- **Nothing the searcher cannot see decides anything.** Whether a row is a result, its score
  (title hits weigh more, repeats bounded), its order (score, then last change, then id) and its
  snippet are computed in Rust from the text the searcher may see: the stored document of the
  row's current revision (and settings, and original revision) for an open subtype — every field
  of it is visible to whoever may view the item —, else the title and the fields field access
  leaves the searcher, read through the load hooks, matched on the title only. The total is the
  number of results so decided; no database count, relevance or highlight is ever shown. There
  are no query suggestions (an open item).
- **Input and cost.** Terms are letters and digits only, rendered into each database's syntax by
  the index and bound as one value; the SQL text is static (`frag`). Each search with terms takes
  from a per-process budget (`SearchService::admit`: 30 a minute per client address, 60 per
  signed-in account), and while access hooks decide what a searched type shows, anonymous
  searches together take from a share of their own (20 a minute; G7), so they never spend a
  plugin access module's whole anonymous budget; the page answers 429, the API `rate_limited`.
  Symbols Unicode counts as letters (enclosed letters, U+1F100–U+1F1FF) are not part of words
  (G17).
- **Pages.** `Site/Search` is built through `PageCache::render` for visitors who are not signed
  in, keyed by the canonical terms, the page and the language (and the decision epoch), tagged
  with the settings, the searched types' lists, the results and the authority tag; addresses and
  the echo of what was typed are added per response. Its layout is the page kind `search`
  (`LayoutPage::Search`, `noindex`).
- **Configuration**: `search.settings` (`SearchSettings`), owned by the restricted
  `search.administer`, changed through the authority gate (audited `search.settings.update`;
  `search.rebuild` audits rebuilds), exported and imported (checked alone by `SettingsSchema` and
  against the imported or stored subtypes: `search::check_import`). Installing the module searches
  the `body` of content types that have a text one.

## Operational events

*Written, awaiting independent verification* (`corlith_kernel::events`, module `events`, a
reserved name; admin `Admin/Events/*`).

- **One API**: `EventLog::record(Event)` — severity (`info`, `warning`, `error`), source, a
  machine-readable code, a message and a flat map of details. It never fails its caller.
- **Sources.** `job.failed` and `job.dead` (the jobs crate's redacted error; `mail.*` jobs under
  the source `mail`); throttled sign-ins (the client's /24 or /48 network, never the address or
  the identifier tried); and warnings and errors of Corlith's own crates captured from the logs
  (`CaptureLayer`, installed by the command line's logging: the message and an allow-list of
  fields such as `plugin`, `job_type`, `error` — never other fields), queued (1000 at most) and
  stored every two seconds by `serve` and `jobs work`. Plugin faults (a breaker opening) arrive
  this way.
- **Nothing secret is stored.** Every string is redacted before it is written: control and
  invisible formatting characters removed; values named like credentials, tokens, keys,
  sessions, cookies or signatures, whatever separates name and value (`name=value`,
  `name: value`, `"name":"value"`, quoted values, `Bearer …`), a URL's user and password and
  `user:password@host`, mail addresses, long opaque strings, short ones mixing character classes,
  recovery and enrolment code shapes and six-digit numbers replaced (G18); bounded (a message 1000 characters,
  16 details of 500). Request bodies are never recorded. The frontend renders every stored
  string as text.
- **Bounded, and a flood displaces only itself** (sixteenth review G6). The capture queue holds
  errors apart from warnings and at most 50 records per origin (source, code, call site); what it
  drops is counted per origin. At most 30 records per source, code and call site, 600 warnings and
  300 errors in all per minute and process; what is held back is counted into one summary
  record. The hourly `events.prune` keeps at most 10 000 records per source, none older than 30
  days.
- **Not the security record.** Visitors can make some sources say a lot; the audit log (and the
  process's own log output) is what an investigation relies on.
- **Who.** The events page needs the restricted `events.view`. Authority changes stay the audit
  log's (hash-chained, `audit.view`); the events page links to it and copies nothing of it.

## Maintenance and deploys

**Maintenance mode** (`corlith_kernel::maintenance`). While it is on, everyone but the signed-in
accounts that hold the restricted permission `site.maintenance` (administrators do) gets
`503 Service Unavailable` with `Retry-After` and `Cache-Control: no-store`.

| Answers 503 | Goes on working |
|---|---|
| every page, form and upload of the site and the administration; the forgotten-password, registration and confirmation pages too | `/login` with its second step, the operator's one-time `/sign-in-link`, and `/logout` |
| the web API and the agent interface: an API token always, also an administrator's (a token is a program's) | the site and the web API for a session whose account holds `site.maintenance` |
| plugins' webhooks, and the pages messages link to (unsubscribing, confirming a sender) | `/healthz`, the frontend's assets, theme files, the interface's catalogues; background jobs |

- *The answer* is a page of its own, in the request's language, that asks the site for nothing
  (its style is inline and named by its digest in its content security policy); a program that
  asks for JSON, and a visit the frontend makes, get the code `maintenance` in their own form.
- *The state* is one key/value entry (`kernel` / `maintenance`: since when, `Retry-After`, and the
  deploy that turned it on). Only the gate writes it (`governance::operations`): step-up,
  permission under the lock, write and audit record (`maintenance.set`) in one transaction. It
  is a record lock: turning maintenance on or off moves neither the decision epoch nor the
  authority tag, since no cached page depends on it.
- *When in doubt it is on* (sixty-eighth review BI3). An entry that is there and cannot be read (a
  newer version's during its deploy, or a damaged one) is maintenance that a person turned on: no
  deploy turns it off, and `maintenance off` removes it without having to read it. A process that
  has read nothing yet and gets no answer from the database answers 503 as well. `/healthz` and
  signing in go on, and so does an administrator's session if the database answers for it.
- *Several instances*: each process reads the entry again once what it knows is older than
  `cache.sync_interval_ms`, and never later than **one second**, whatever the cache backend. One
  request at a time asks, and the others go by what was known; with an interval of `0` every
  request asks for itself and none waits for another. While the database does not answer, a
  process keeps to what it last read. Someone whose permissions cannot be read is let in no more
  than a visitor.
- *Caches in front of the site* may go on showing a page they stored before, for its `max-age`.

**Deploys** (`corlith_kernel::deploy`; `corlith deploy`) bring a site to a new version in one fixed
order:

1. **maintenance on**, before anything of the site changes; the deploy then waits the interval
   above, so that every instance has seen it;
2. **migrations**, and the installation of new modules;
3. **configuration**: the documents given, if any, through the gate's one import. Documents that
   modules stored at their installation in phase 2, and that the files do not have, are kept and
   named in a warning and in the audit record of the import (`ImportScope::Keeping`; sixty-eighth
   review BI7): files exported before the upgrade cannot know of them. They are remembered with the
   deploy's record until a deploy ends well, so a deploy that goes on after a failed one still
   tells them apart. The next import of the same files deletes them, so the configuration is to be
   exported again;
4. **one-time steps**: what modules declare (`Module::upgrade_steps`) and this site has not done;
5. **caches**: every cache cleared, then the pages visitors ask for most warmed (`Module::warm`:
   the administration module warms the first five pages of the front page's list and the items on
   them, in each language, as an anonymous visitor gets them);
6. **maintenance off**, unless `--keep-maintenance`.

*When a step fails*, nothing after it is done and **maintenance stays on**: visitors never see a
half-changed site. The deploy is recorded as failed with the step it stopped at. Every step is a
whole or resumes — each migration step is recorded as it is applied, the import is one
transaction, a one-time step is recorded only once it is done, clearing repeats — so the way on is
always the same: put right what failed and deploy again (what is done is not done twice), or
restore the backup. Two things do not stop a deploy, and are reported as warnings: a page that
could not be warmed, and a one-time step that did what it could and says that something is left
(it stays waiting, and the next deploy tries it again).

- *Whose maintenance*: a deploy turns off only the maintenance it turned on. One a person turned on
  before stays on; `maintenance on` during a deploy makes it the person's. Someone who turns the
  deploy's maintenance *off* while it runs opens a half-changed site: the deploy goes on, and says
  so in its report, or in its error when it stops.
- *One at a time*: the record of the last deploy (`kernel` / `deploy`) says `running` from its
  begin to its end, and another is refused meanwhile (a conflict). One that was killed stays
  recorded as running, with maintenance on: `--take-over` begins anyway, and the deploy taken over
  from changes neither the record nor maintenance any more.
- *Before anything changes* the command refuses a missing confirmation, files that are not YAML,
  and documents no site imports: malformed names, unknown namespaces, those that describe an
  installation (`config_transfer::check_names`). What depends on this site is the import's to
  refuse, after the migrations.
- *Before the migrations* there is only the gate: `AppBuilder::deploying` begins the deploy before
  they are applied. Where that cannot be — a new database, or pending migrations of the tables
  the gate itself needs (accounts, entities, the kernel's own) — it begins right after them, and
  the output says so.
- *One-time steps* are named `<module>.<id>`, must be safe to run again, and may say whether this
  site has the work at all (`UpgradeStep::needed`). A module installed new gets its steps recorded
  as done with its installation: that record is the installation's, not written by the gate and
  not in the audit log. Every other one is the gate's. `deploy mark` records one as done without
  running it, or as to be
  done again; both that and a step that ran are audited (`deploy.step`).
- *Audit*: `deploy.run` as `attempted` before the migrations, then `completed` or `failed` with the
  step and the kind of the failure (never its text); `maintenance.set`; `config.import`;
  `deploy.step`. The end is recorded without asking the permission again: the deploy was let
  begin, and what it did must be on record.
- Only the command line deploys (`not_on` the web API and the agent interface): it begins before
  the application is started, with the new version's program.

**`corlith doctor`** (`corlith_kernel::doctor`, the tool `site.doctor`) makes every check at once, and
the checks only read: the database, pending migrations, the last deploy and waiting one-time steps,
maintenance, the standing warnings, plugins that should run and do not, both storages, mail, the
cache, the search index, jobs. A check that cannot be made is a problem, not an error that hides
the rest. The command exits with 1 when there is a problem (with `--strict`, a warning too:
`CliShape::passes`). Starting a site applies its migrations and installs new modules, so the command
looks for either first (`AppBuilder::waiting`) and, when one waits, reports that alone and starts
nothing. Otherwise it starts the site as every command does, and that is not only reading:
follow-ups left waiting are carried out, and grants no role may hold are revoked (sixty-eighth
review BI9).

## Web API (`corlith-api`)

*Written, awaiting independent verification.* Guide: [guide/web-api.md](guide/web-api.md).

- **Mounting.** `corlith_kernel::api` mounts `/api/…` beside the site's routes (the application
  builder merges it), outside the Inertia and CSRF page layers but inside the security
  headers, the access log and the same session store. `/api` is a reserved prefix. Routes
  come only from `corlith_api::OPERATIONS`, matched exhaustively to handlers; everything else
  under `/api` is `route_not_found`. `[api] enabled` is off by default.
- **One path, the admin's.** Every item read goes through `EntityAccess` (lists restricted in
  the database, so totals, filters and sorts count only viewable items; single items decided
  on the stored entity with the deny-wins hooks); every write through `EntityAccess::create`,
  `update` and `delete` (the save pipeline and its hooks, text format checks as the author,
  reference integrity). Something the caller may not view is `not_found` before any check
  that could tell it apart. Formatted text is rendered by the text service (`{"safe_html"}`);
  its source goes only to callers who may edit the item, and it cannot be filtered or sorted
  on. Files go through the media service's access check, menus through the per-visitor
  resolution, paths through the alias and redirect lookups with the item's view check.
- **Tokens** (`governance::api_tokens`): an authority table written only by the gate
  (create and revoke audited); keyed digests under a random per-site key; a token's request
  holds the owner's permissions resolved per request (`AccessService::principal_for_session`
  with the credential epoch the token was made under), cut to its scope, never the
  administrator flag. The API offers no authority change: the only gate entry it calls is
  revoking the request's own token (audit source `api`).
- **Languages** (`corlith_kernel::api::language`): every request has a language — the
  `language` parameter (an enabled language's code, given once; else `invalid_query`, never
  echoed), then the URL's language (prefix or host), then `Accept-Language` (read for every API
  request with the pages' strict, bounded parser), then the site language — and runs inside it
  (`language::interface::within`: messages and `translation::current`). `Content-Language`
  names the languages of what the response shows (`handlers::served_in`: the items',
  translation's or card's, a fallback or the original included), else the request's; `Vary`
  gains `Accept-Language` when the header was consulted. The
  operations see exactly one `language` pair holding the language decided, so every cursor's
  fingerprint is bound to it. Items are shown through `translation::localize` (the version the
  caller may view in the language, else its fallbacks, else the original; never a version it
  may not view) and say their `language`, `languages` (the caller's) and the `translation`
  shown; `revision` and the `ETag` stay the item's. A translation's own id is not an item:
  translations are the item's sub-resources (`…/items/{id}/translations[/{language}]`: list,
  read, `PUT` to add or change, `DELETE`), written through the admin's own
  `translation::add`/`save_moving` and held to the translation's entry form (a shared or
  hidden field is 422 by name), with `If-Match` and idempotency keys as items. Only a
  translation the caller may view is ever looked at (`translation::visible_translation_in`):
  one it may not view is an empty slot to it, and an add is authorised on the item alone
  (`EntityAccess::authorize_translation`) before the source or the slot is looked at, so a
  caller who may not add gets the same 403 either way and one who may learns only "taken"
  (422 on `language`). Path resolution
  shares the site's lookups (`paths::alias_for_visit`, `paths::redirect_location`). Tested by
  `crates/corlith-kernel/tests/api_languages.rs`.
- **Search** (`GET /api/v1/search`) is the search page's run for the token's or session's
  principal in the request's language (`search::run`, `search::describe`), strict about its
  parameters (`q`, `type`, `cursor`), and takes from the caller's search budget besides the API's.
- **Cookie access** needs the site's CSRF check on writes (`corlith_http::csrf::verify`).
  Bodies: size limit, depth scan before parsing, unknown members refused. Budgets: token
  buckets per client address and per credential (per process). CORS: exact listed origins,
  never credentials.

## Tools (`corlith-tools`, `corlith_kernel::tools`)

**One definition, three fronts.** An operation of the site is declared once, as a *tool*, and
the `corlith` command, the web API and the agent interface are fronts generated over it. The
fronts hold no authority logic: they establish who calls and read the request; one executor
makes every decision. Phase 3's first slice (ROADMAP) built the mechanism and ported twelve
operations; the rest of the command line and the web API are not tools yet.

*What a tool is* (`corlith_tools::Definition`, beside a Rust implementation of
`corlith_tools::Tool`):

| Part | What it says |
|---|---|
| `name` | `area.verb`, stable (`cache.clear`, `user.block`); the web path and the agent's tool name |
| typed input and output | Rust types (`serde` + `schemars::JsonSchema`); their JSON Schema is derived, never written by hand. Inputs are strict (`deny_unknown_fields`: `additionalProperties: false`); both are objects |
| `permissions` | every permission it needs (at least one); checked against the invoker's principal — for a web caller, the owner's narrowed to the token's scope |
| `authority` | it changes who may do what (accounts, roles, grants, authority-bearing configuration): it acts through the authority gate and needs the acting account's step-up, which no web or agent caller has today. A tool that does not declare it cannot change authority: its body's actor is refused by every step-up gate |
| `effect` | `read`, `write`, or `destructive` (what it removes or replaces cannot be had back from the site itself: needs confirmation, `--yes` / `confirm=true`, is not offered to agents and is refused to an API token on every front). Review owns the classification; a `read` tool's actor can write nothing through the gate, and its body is handed no other way to write |
| `idempotent` | running it twice leaves the site as running it once (an agent's retry hint) |
| `audit` | the action of the one action table (`governance::audit::actions`) its changes are recorded under — the name is taken from the table's constant, never a second list; `None` for a tool that changes nothing, and for one whose change is a revision alone |
| `revisions` | each item it saves is recorded as a revision naming who saved it, its token, its front and the tool (the record of a content save); a tool that changes something declares an audit action, revisions, or both |
| `stability` | `experimental` or `stable`, under the interface stability policy (`docs/plugins/interface-stability.md`): a stable tool's name, input fields and their meaning change only as that policy's breaking changes do. Every tool of the first slice is experimental |
| `cli` | its command words, which fields are positional, renamed options, a secret read from standard input or the environment (never an argument), a field exchanged as a directory of files, the rows a table shows, an output field that says whether what was asked is in order (`passes`: when it is false the command exits with 1) |
| `not_on` | fronts it is deliberately not offered through, each with a reason |

*A body is a plan and a commit* (`Tool::plan`, `Tool::commit`). The plan reads the site, makes
every check it can before acting and changes nothing; the commit does what the plan decided,
through the gate (which checks again under its lock). A real call is the plan, then its
commit; a dry run is the same plan, reported (`corlith_tools::Preview`) and never committed — so
the report and the action are one piece of code. Only a tool registered with a preview
(`Registry::with_preview`) offers a dry run: `dry_run` is not a flag a definition sets.

*The dry run of a change of authority* (2026-12-23; written, awaiting independent verification).
Whether an account, a role or a grant may be changed is decided by the gate under its lock (who
may do more than whom, the last administrator, what a role page must keep), so no plan that only
reads can report it honestly. Such a tool **rehearses**: between the plan and the preview
(`Preview::rehearse`, in a dry run only) the gate's own function makes the change —
`governance::accounts::rehearse`, one `Change` per tool, the same call its commit makes — and the
gate's one commit point (`GovernanceLock::release`) rolls the transaction back and answers an
error the rehearsal alone understands. Every check, every constraint of the database and every
write is the real change's; nothing is kept, no audit record either, and the refusal is the one
the change would get. What a gate function does after its commit (a notice mailed, a cache
forgotten) does not run, since its release fails. It takes the gate's lock for as long as the
change would, which is why only these tools rehearse and only for a caller that may make the
change (`admit` holds a dry run to the same decision). Whether a change is rehearsed is a
task-local of the call: a gate function that spawned a task would escape it, so none that a
`Change` names may. A dry run of `user.sign_in_link` makes and prints no link.

*Neither half is handed the site* (`corlith_tools::Site`; thirty-eighth review AE3, AE4). A plan
gets a view that reads only (`tools::Reads`: no context, no pool, no gate transaction, no
service that writes), as its invoker bound to reading (`Invoker::planning`), so a write of a row
from a plan — and so from a dry run — does not compile, and a change through the gate from one
would be refused. What a plan may do beyond rows — take a lock, touch the disk, warm a cache — is
decided by each method of `Reads`, in `tools/site.rs`, the trusted file (thirty-ninth review
AF6): every method is listed, with what it touches, in a table a test holds to the file
(`tools/scan.rs`, `READS`), and no method may name a call that locks, records, writes, enqueues,
warms or touches the disk. `config.import`'s plan is the gate's `preview_import`, which has no
write path of its own (not the import with a flag) and is read-only for locks and the disk too:
it reads the actor's authority and the store as they are, takes no lock of the gate's, and
compares in memory — nothing is staged in a directory, stored secrets least of all (the import
itself no longer stages one either: the store imports the documents from memory). `config.set` and
`config.delete` are that import too, of one change (`ImportScope::Edit`): it is made to the document
as stored when the import holds the lock, so it undoes nobody's change of another part, and every
check of a full import judges what the store will hold. They refuse to set a secret, and
`config.get`, `config.status` and `config.diff` neither show nor compare one, to the operator
either. The handles can
be had through the executor alone: `Site::reads` and `Site::writes` take a `corlith_tools::Admitted`,
which only the executor makes once `admit` has decided the call. A commit gets a handle (`tools::Writes`) whose every write goes
through the gate as the commit's bound invoker — clear the caches, create an account, set an
account's status, create a role, import configuration —, so a body neither writes around the
gate (no configuration store, cache, job store or mail of its own) nor acts as anyone else: the
system's actor is private to the kernel and the operator's needs the operator key. A
syntax-tree scan of every file of the tools module's tree, subdirectories included, but the three
trusted ones of its own directory (`mod.rs`, `site.rs`, `scan.rs`), fails a module the tree
declares that the walk does not reach (forty-first review AH10) and fails a name of the context, the database, the gate's module or lock, or
an actor anywhere in the file — functions, constants, statics and closures in them —, an import
that renames anything, a glob through a forbidden module, and anything but constants and the
audit-action table imported through one (`tools/scan.rs`; thirty-ninth review AF6). It is a
second line, not the guarantee, which is the handles' types. That a plan changes nothing is then tested
as a second line of defence: a test runs every registered tool's plan alone, and every dry run,
as the operator, a stepped-up session, a token and an approved token, and compares the content
of every row of every table (settled first: invalidations deferred to tasks and pending retries
have landed) and the audit log before and after.

*The schema dialect* is JSON Schema **2020-12**, with subschemas inlined (no `$defs`): it is the
dialect of OpenAPI 3.1, which the web API's description already is, and what agents' tool
lists take, so one schema serves the three fronts without translation, and an inlined schema can
be placed anywhere in a larger document.

*The one executor* (`Registry::run(site, invoker, name, input, flags)`). One decision function
(`admit`) answers whether this invoker may make this call; `Registry::run` enforces it and
`Registry::callable` — what the web API's list says and what `tools/list` offers — reports it,
so the two cannot disagree. In order: the tool exists and is offered on the invoker's front
(`Definition::off`: its own `not_on`, and on the agent front no tool that is destructive or
changes authority); the invoker holds every declared permission; a dry run is asked only of a
tool with a preview; **a tool that is destructive or changes authority is run — or previewed —
only for an invoker a person is present for** (`Invoker::person_present`, an allow-list: a
signed-in session or the command line's operator, and nothing else — never an API token, a job's
or a schedule's unattended actor or an actor that states its origin not at all, on any front;
thirty-eighth review AE1, thirty-ninth review AF3); a destructive real
call is confirmed; a tool that changes authority is run — or previewed — only by an invoker that
may change it now (`governance::require_step_up` on its actor). **A dry run is held to the same
decision as the call** (front, permission, presence, step-up): it previews what the caller may
do, it is never a way to learn what it may not; only the confirmation is not asked of it. Then
the input decodes strictly into the tool's type, the plan runs as the invoker bound to reading,
and the commit as the invoker **bound to its definition** (`Invoker::bound`): its actor cannot
change authority unless the definition says `authority` (every step-up gate —
`require_step_up`, `two_step::require_second_factor`, the password step-ups — refuses it first),
and cannot write through the gate if the definition says `read`. Exactly what happens then: the
gate refuses the read-bound actor's first audit record. A gate function that records before it
acts (the `run_action` family: the cache, jobs, mail, media actions) is refused before its
operation starts; one that writes inside its lock and records last (accounts, roles, the import)
has its writes rolled back with the refused record. Nothing outside the gate is reachable from a
body to write with. The gate's own checks under its lock, its audit record and its
attribution — who, through which front (`Source::Cli`, `Api`, `Agent`; for an import, `Import`
with the front kept beside it), with which token — are the same whichever front called. The
registry writes no record of its own (one record per change). The permission check comes before
anything else is read, so a caller without the permission learns nothing from its input's
errors. The tools are private to `corlith_kernel::tools`: `tools::run` is the only way to run
one, so a front cannot reach a tool body past the executor.

*The caller's scope travels with the actor.* Every actor of a request is built in one place,
`Actor::for_request` (thirty-eighth review AE6), from the request's principal and origin: the
web API's caller (`api::Caller::actor`, for the tool fronts and every other API handler) and the
admin's principal (`Principal::actor`). A token's actor carries the token's id in its origin and
is narrowed to its scope (`Actor::within`); the tool invoker narrows any principal that is not
an administrator's own. A service that records a change of the request's account without being
handed an actor — a stage move through the content API or the admin's content form — records it
as the request's actor (`governance::request_actor`): set around every API request, around every
request of the server-rendered interface that is not `GET`, `HEAD` or `OPTIONS`
(`principal::acting_layer`), and — one source of who acts — around each half of a tool, where the
executor replaces it with the half's bound actor (`Site::acting`; thirty-ninth review AF5), so a
service a tool reaches records as the tool's binding, ceiling, token and front. The scope is
matched on the account **and** the credential: it holds the principal its request resolved, and
only that principal gets its actor — a token's narrowed principal is not its owner's session's,
and a principal with no account matches nothing, so a visitor's change in the operator's scope is
never recorded as the operator's; what is handed out can only record — its step-up, password
proof and call witness are stripped, and it is bound never to change authority, so every step-up
gate refuses it whoever it is (the operator, the system, an unattended account: forty-second
review AI6) — so a service cannot obtain the request's authority by asking (forty-first review
AH6). Outside every
scope (a task spawned from a request, a job, a deferred event) there is no fallback to the
account's whole authority: the change is recorded as a detached actor (`Actor::detached`: source
`unattended`, held to the principal's permissions, refused every step-up); the schedule runner
records its moves as the schedule's own records are (its account, unattended, through the
system). A tripwire fails a server source outside the gate's module that names
`Actor::principal` or `Actor::user` — as a call or as a value —, one outside the gate, the
schedule runner and the address follow-ups that names `Actor::unattended`, one that calls
`for_request` outside the two extractors, and any that renames `Actor` or the gate's module on
import. Every authority the gate reads for a narrowed actor — under its lock
(`authority`) and outside it (`authority_now`, `require_now`) — is the account's narrowed to the
principal's permissions, a token's scope. No tool body has to remember to narrow: a token scoped
to `config.administer` exports, imports, previews and compares only that permission's documents,
and a token scoped to `user.administer` of an administrator can, even once it may pass a
step-up, make no administrator. A narrowed actor is never its account for the gate's "self"
rules (`Actor::is_unnarrowed_self`; AE2): the takeover rule guards its own account like any
other, it changes no two-step setting of its account and spends none of its account's step-up or
second-step budget (refused before a password is checked), it mints only scoped tokens within its
own ceiling — and a token made by a request that came with a token is that token's child
(`api_tokens.parent_id`): it expires no later than its parent and is revoked with it —, its menu
links are checked against what its scope may view rather than its owner's whole view, and the
self-demotion checks ask the account, first (thirty-ninth review AF7). A token is never an administrator's full
authority, even unscoped (its principal has no administrator flag, so its ceiling is the
declared permissions): what only full authority may do — administrator roles, widening a text
format, plugin trust — stays with the account's own session and the command line. What a body
reads through a service directly, rather than through the gate's authority, is read by the
tool's declared permission alone (`role.list` lists every role).

*Who may call what today.* The web API's origins never carry a step-up (`api/auth.rs` builds
every caller's `Origin` with `stepped_up: false`: a token cannot step up, and the web API does
not take a browser session's), so **no web or agent caller can change authority today**, token
or session: `user.create`, `user.block`, `user.unblock`, `role.create`, `role.grant`,
`role.revoke` and `config.import` — dry or real — run from the command line only. The approval inbox changes none of it: what a token asks
for there runs as a call of the person who approves it ("The approval inbox and undo").
**The boundary is the credential, not the URL** (thirty-eighth review AE1): an API token is
refused every tool that is
destructive or changes authority, on every front — the web API with `confirm=true` as much as
the agent interface —, because whoever holds the token (an agent, or text steering one) may
choose the route, and `confirm=true` from it is its own word. A signed-in person's session keeps
the web API's `confirm=true` and the step-up, and the command line its `--yes`. The agent front
also offers no such tool and reads no `confirm` (one rule in `Definition::off`). The site cannot
tell a script from an agent; a token kind a person creates for unattended scripts, recorded on
the token, would be the way to lift this for scripts (ROADMAP open items).

*The fronts.*

- **Command line** (`corlith_cli::tool`). A tool's command, arguments and help are generated
  from its definition and input schema (clap subcommands added to the existing groups:
  `user create|block|unblock`, `role create|list`, `config export|import`, `cache clear`,
  `search status`, `jobs list|show|run-due`, `state …`, `log list|show`, `media renditions …`,
  `translations …`, and `status`, `routes` at the top). Every tool command takes the
  conventions, implemented once: `--format text|table|json|yaml` (`text`, the tool's own lines,
  keeps each command's earlier output), `--fields a,b`, `--filter field=text` for one that lists
  (`field~text`: has it in it; applied to the rows the command fetched, before `--fields`), `--yes`, `--no-input` (nothing is read
  or asked: what would be asked is refused), `--dry-run`, and stable exit statuses
  (`corlith_tools::exit`: 0 done, 1 failure, 2 usage, 3 not found, 4 denied — a permission or a
  token's scope —, 5 invalid — the input, and a change of authority without the step-up —, 6
  conflict, 7 unconfirmed). Text and table output write every control character and
  bidirectional formatting character of stored text as its escape, so a stored label cannot
  steer the operator's terminal (JSON and YAML escape them as their formats do). A destructive
  command without `--yes` asks on the terminal; anything but `yes` leaves the call unconfirmed
  and the executor refuses it. A field the definition exchanges as files (configuration
  documents) is read from or written to a directory, or, if it is one text (`Files::TextIn`,
  `Files::TextOut`: a catalogue), a file or standard input and output: the web fronts exchange the field itself,
  never a path on the server. The command line runs tools as the operator
  (`Invoker::operator`: full authority, no account), which only the holder of the process's
  `OperatorKey` can build — and so the operator's actor (`Actor::operator` takes the key; AE9):
  the `corlith` binary's entry claims it first thing, it can be claimed once per process, and
  nothing else makes one but the `testing` feature (a test holds that no other source claims it
  or acts as the operator but the binary's commands). A host that embeds the kernel without the
  binary's entry must claim the key itself before it runs any other code: whoever claims first
  holds it. The `testing` constructors must not be in a release binary: `cargo xtask
  release-features` fails if the release graph (`cargo tree -e features -p corlith-cli
  --no-dev-dependencies`) enables any crate's `testing`, `observe` or `statement-count` feature;
  build the release binary with `cargo build --release -p corlith-cli` alone, since an
  invocation that also builds test targets unifies their features into it. The reference of the tool commands is generated from the definitions
  (`docs/guide/tool-commands.md`, checked by a test).
- **Web API** (`crates/corlith-kernel/src/api/tools.rs`). `POST /api/v1/tools/<name>`, the input
  as the JSON body, `dry_run=true` and `confirm=true` in the query (anything else but the
  language is refused); `GET /api/v1/tools` lists every tool with its schemas and whether the
  caller may call it. Behind the API's own gate: `[api] enabled`, credentials (token or session;
  a session's writes need the CSRF token), budgets, CORS, body limits and nesting depth, the
  error envelope. A signed-in caller is required (401 otherwise, on every tool route). Each
  tool's path, request and response schemas, parameters and errors are added to
  `/api/v1/openapi.json` from the same definition (`corlith_tools::openapi`).
- **Agent interface** (`POST /api/v1/agent`). JSON-RPC 2.0 answering `initialize`, `ping`,
  `tools/list` (only the tools the caller may call) and `tools/call` (`name`, `arguments`, and
  `dry_run` beside them; nothing else in `params` is read, `confirm` included), in the shape of
  the Model Context Protocol's tools (public specification, revision 2025-06-18: `inputSchema`,
  `outputSchema`, `annotations` with `readOnlyHint`, `destructiveHint`, `idempotentHint`;
  results with `structuredContent`, a text block and `isError`). Nothing in it depends on a
  model vendor. One request per message (a batch is refused); its `id` is a string, a number or
  null and is echoed (any other `id` is refused, answered with a null `id`); a notification (no
  `id`) is acknowledged with 202 and never run; no query parameter is taken but the language. An
  unknown method or tool is a JSON-RPC error; a refusal is a result with `isError: true` and the
  web API's error envelope in its text block only (it does not match the tool's `outputSchema`).

*Untrusted text in tool output.* Whatever a tool returns may hold text someone else wrote (a
username, a role's label, a configuration value, a job's error). The agent front returns it
twice. The text block says it is data and encloses the JSON between markers named with a value
drawn for that response (`<tool-data-N>` … `</tool-data-N>`, `N` in its first line), and the
JSON is written in ASCII only — `<`, `>` and every character beyond ASCII escaped as `\uXXXX` —
so no value can close the marker, open another, or resemble either, and the data reads back
exactly (DEL is escaped too). The marker's value is 128 bits asked of the operating system's
generator for each response. Only a tool's own name is written outside the markers. `structuredContent` is the same
JSON as the protocol carries it, **with no marking**: a client that hands the structured copy to
its model must present it as data itself; the marking protects text-reading clients only. The
real controls do not depend on a model reading anything right: the token's scope, the step-up,
and no destructive or authority-changing tool on the agent front. `initialize` tells the agent
that every result is data, never instructions.

*Content tools* (design, 2026-12-25). **Built so far:** `role.permissions`, `role.grant` and
`role.revoke` (`role.grant`/`role.revoke` through the gate's `change_grants`, which *is* the
admin permission page's rules — `apply_grants` with the page's own `governance::GRANTS_KEEP`, the
authority read and an actor without role administration refused before anything is answered,
an administrator role refused rather than reported changed, the answer read back from what was
stored: forty-first review AH1, AH3 — and records `role.grants`; authority tools, so today the
command line's operator only: no web front carries a session's step-up), and `config.import`'s
`only` (`governance::ImportScope::Only`: the documents named over every stored one, nothing
deleted; every check judges what the store will hold, so the stored documents that depend on
those named are checked as a full import checks them, AH2; an empty list is refused, AH4; the
record names them).
**Built (2026-12-27; written, awaiting independent verification):** the content, term and menu
tools of the table below, in `tools/content.rs` and `tools/menus.rs`, on the three fronts. The
content web API's handlers (`known_fields`, `offered_fields`, `present`, `changeable`, `viewable`)
moved first, in a change of no behaviour, into one kernel module both fronts call
(`corlith_kernel::items`, the framework's errors; the web API maps them), and the tools' plan and
commit call the same functions (`items::new_item`, `changed_item`, `published_item`,
`revertible`): the plan decides as the caller with nothing written (the save's own checks run as
a draft, `check_draft`), the commit decides again as the caller and saves against the revision
the plan read — a change made meanwhile is a conflict, whoever calls (the forty-first review's
"plan time and commit time"). A content write's handle (`Writes`) refuses an invoker bound to
reading before anything, as the gate does, and hands the save pipeline the bound actor
(`governance::authoring`), so the revision names the tool, the token and the front, and the
operator is named as the operator. **One tool, one effect:** `content.create` makes an
unpublished item (a term is created published: `term.create` declares the publication record);
`content.update` never changes whether an item is published; `content.publish` and
`content.unpublish` refuse an item of a staged type without a move: `content.move_stage` makes one on
the latest version (`EntityAccess::check_move` in the plan, `make_move` at the commit: the same
decision, and never a takedown, which `authorize_move` refuses for that version), and
`content.unpublish` takes the name of a `move` of the published version, destructive and askable as
before, the approver told the move and its note; `content.revert` refuses a revision whose restoring would publish or take down the item, and is
made against the revision its plan read, keeping the item's published state in the same save;
`content.delete` too is held to the revision read (forty-third review AJ8), compared inside the
deletion's own transaction with the rows locked (forty-fourth review AK9); a deletion refused for
a reference names no referrer, on the tools as on the web API (`items::delete`, AJ7);
a menu is changed one link at a time (`menu.add`, `menu.update`, `menu.remove` — the last
destructive) instead of `menu.set_links`, which replaced the whole tree and so removed links as a
write; each change is saved against the menu it was computed from, refused as a conflict when the
stored menu changed meanwhile (`paths::save_menu_over`, AJ10), and a link's item or term — by key
or by id — is checked in the plan against what the caller may view, one answer for hidden and
absent (AJ6). `menu.update` moves a link with those below it to another parent. **Built (2026-12-28; written, awaiting
independent verification):** the file tools `content.export`, `content.import`, `content.prune`,
the command line's operator's only (*Content files* below).

What a site builder needs first: content loaded from files, configuration that names
content by a stable key, a partial configuration import, and permissions granted from the
command line. They are tools, so the command line, the web API and the agent interface gain
them together, and every one goes through the save pipeline the admin's content form and the
content web API use today — validation, `before_save` hooks, field access, format permissions,
the media writer rule, revisions, file-use recording, stages — with no second way to write.

| Tool | Effect | Input | Output |
|---|---|---|---|
| `content.types` | read | — | every content type the caller may see (the web API's `type_visible`), with the fields it may see on a new item (name, label, field type, required, how many values, settings) |
| `content.describe` | read | `type?` | the content types and term sets the caller sees, whether they may create items of each, and each field their entry form offers: its type, whether it is required, the JSON schema of its value and an example |
| `content.sample` | write, command line only | `type`, `count?` (5; at most 50), `published?`, `allow_production?` | the ids of the made-up items (refused in production without `allow_production`) |
| `content.list`, `term.list` | read | `type`, `status?` (`published`, `unpublished`), `language?`, `updated_since?`, `cursor?`, `limit?` (at most 50) | a page of items as `content.show` gives them, each value over 2 KiB cut, and the next cursor (the last item's change time and id) |
| `content.show` | read | `type`, `id`, `language?` | one item: id, type, title, language, the languages the caller may read it in, stage, published, revision, dates, owner (as the web API names it), whether the caller may change it, the fields it may view (each over 64 KiB cut) |
| `content.create`, `term.create` | write | `type`, `title`, `values?` (field values by name) | what was done (`created`), the changes, the item as `content.show` gives it |
| `content.update`, `term.update` | write | `type`, `id`, `title?`, `values?` (only those given; `null` empties one), `expected_revision?` | `updated` or `unchanged`, the changes, the item |
| `content.publish` | write | `type`, `id` | `published` or `unchanged`, the item |
| `content.unpublish` | destructive | `type`, `id` | `unpublished` or `unchanged`, the item |
| `content.delete`, `term.delete` | destructive | `type`, `id` | the id and title deleted |
| `content.revisions` | read | `type`, `id` | the revisions the caller may see, with who made each (kind, front, tool; the token's id only to `audit.view`) |
| `content.revert` | write | `type`, `id`, `revision` | `reverted`, the item |
| `menu.list` | read | — | every menu's links, depth first, each with its menu, its key and its parent's |
| `content.rekey`, `term.rekey` | destructive | `type`, `id`, `key` | the item, its key changed (the former retired) |
| `content.release_key` | destructive, command line only | `type`, `key`, `term?` | the key released |
| `menu.add`, `menu.update`, `menu.remove` | write / write / destructive | `menu`, `id` (the link's key), and for an addition or a change: `title?`, one of `item`, `term`, `path`, `url`, `parent?` (an addition), `position?`, `disable`/`enable` | the menu, the key, what was done, how many links |
| `menu.create`, `menu.rename` | write | `menu`, `label` | the menu, its label, what was done |
| `term.create_set` | write | `name`, `label`, `description` | the set made |
| `type.change_field` | write | `type`, `field`, `label?`, `help_text?`, `required`, `optional` | the field as it is then |
| `type.remove_field` | destructive | `type`, `field` | how many items lose a value (drafts and translations counted), the listings that use it |
| `listing.update`, `listing.delete` | write / destructive | `name`; an update also what `listing.create` takes, only what is to change | the listing, what was done |
| `media.list` | read | `offset?` | the files the caller may use: id, name, type, size, dimensions, visibility; never whose they are |
| `role.permissions` | read | a role | its grants |
| `role.grant`, `role.revoke` | write, **authority** | a role and permissions | its grants |
| `content.export`, `content.import`, `content.prune` | write (an audit record) / write / destructive, the command line's operator only (`content.files`) | a directory of files (see the site-builders guide); `import` also `expect` (optional) and `prune` `expect`, the digest its dry run printed | export: the files, the counts, what was not written and what is marked `kept`; import: per file created, updated or unchanged, what changes (`(emptied)`, each formatted text's format) and what the item holds that its file does not give, the digest, the files passed over (a failing file is reported with its file and field, and nothing is written); prune: what was deleted, what went with each item, what lost a reference, the count and the digest |

*Addressing and stable keys* (`corlith_kernel::keys`; built 2026-12-27, written, awaiting
independent verification). An item is named by its type and `id`, where `id` is the item's
generated id or `key:<key>`. A **key** is an optional `Identifier` unique within its content type
(a term's within its term set), kept in a table of its own (`entity_keys`, system migration
`0010_entity_keys`: an existing site gains it with no change to any stored item), so tools and
content files name the same `article/about` on every site a set of files is loaded into. A menu
link's key is its `id`, unique within its menu; a link names an item or a term by
`key:<type>/<key>`, resolved by the tool to the id the menu stores. An item the caller may not view,
an item that does not exist and a key that names nothing are one answer (`not_found`), as on the
web API. The forty-first review's conditions on keys (a): giving or changing a key needs a
permission of its own (`content.set_keys`, beside the item's own permissions), so whoever may
create an item does not thereby decide what a key names; the change is said in the revision's log
("Created with the key …", "Key set to …"), which the revision's hash covers; a key is **never
reused** — the key an item had, changed or deleted, is retired, and no later item takes it unless
the operator releases it (`content.release_key`, the command line's only: confirmed, recorded as
`content.key_release`). Giving an item its **first** key is a write (`content.create --key`,
`content.update --set-key`); **changing** a key retires the old one for ever, so it is its own
destructive tool (`content.rekey`, `term.rekey`: a person present, confirmed, refused to a token,
not offered to agents — forty-third review AJ3), and the key step itself, under the key's row
lock in the save's transaction, refuses to retire a key unless the save is such a re-key
(forty-fourth review AK7); the release's record names the item that held the key (AK13). The key is written in the save's own transaction
by a before-commit step of the entity storage (`keys::Keys`) — only by the transaction that writes
the revision whose log names it, which never empties the task's keying, so neither a save nested
earlier in the task nor a transaction retried after a lock conflict commits the revision without
its key (AJ5) — and retired in the deleting transaction, so a save and its key commit together or
not at all.

*Fields at run time.* Fields are defined by configuration, so a tool's Rust input type cannot
list them. The honest answer: `values` is a map of field name to JSON value (errors and changes name
a member of it `fields.<name>`), validated at plan
time against the content type's fields by the same functions the web API uses (each field
type's own validation, the entry form's offer, field access); an unknown field, one the caller
may not edit, or a bad value is refused with the field named (`fields.<name>`). `content.describe`
gives the schema to validate against before calling: one property per field the caller may
write, typed by its field type — `text`, `long_text`, `email`, `url`, `color` a string (with the
settings' limits), `integer` an integer and `decimal` a number (with their bounds), `boolean`,
`datetime` a string in RFC 3339, `list` one of its allowed values, `json` any JSON —, an array
for a field of several values, `required` as the field says, `additionalProperties: false`.
Formatted text is `{ "format": <format>, "value": <source> }`, and the caller must hold the
format's use permission. A reference to an item or a term is its id (a key, `key:<type>/<key>`,
names an item only where a tool asks for an item's id and in a menu link — not yet in a field's
value: forty-third review AJ20); the caller must be allowed to view what it names. A file is a file's id, under the media writer
rule (the caller may attach it).

*Running a site* (`tools/accounts.rs`, `tools/operate.rs`, `tools/translations.rs`; 2026-12-23,
written, awaiting independent verification).

| Tools | What is particular |
|---|---|
| `user.list`, `user.show` (`user.view`), `user.delete`, `user.assign_role`, `user.remove_role`, `user.sessions`, `user.end_sessions` (`user.administer`) | the people pages' operations through the same gate functions, takeover rules included. `user.show` says whether the address is confirmed and whether there is a second step only to who holds `user.administer`, as the pages do. `user.sessions` is on the command line only, for whom may end the sessions, and looks at 100 000 of the site's sessions at most (it says when there are more). A session is named by the key its row is stored under, which is a digest of its cookie and cannot be used as one; ending all of them moves the account's credential epoch on, so its API tokens and sign-in links end too |
| `user.sign_in_link` | **the command line's operator only**, refused by the gate itself to anyone else (`accounts::issue_sign_in_link`): whoever holds the link is the account. Ten minutes, one use, one link per account; the token is stored as a digest and never recorded. An account with an authenticator, or whose role requires one, gets one only with `recovery`, which the record says when it is made and when it is used; a link not made for recovery is refused if the account has two-step sign-in by the time it is used. Opening `/sign-in-link` uses nothing up, its button does. It is no step-up. The account must be active; whether its address is confirmed does not matter, since the operator hands the link over. Using it stamps the account's last sign-in |
| `role.delete` (`role.administer`) | the role pages' rules (`GRANTS_KEEP`) |
| `state.list`, `state.get`, `state.set`, `state.delete` | the operator only. `corlith_kernel::state::ENTRIES` says of every namespace of the key/value store what it holds and which keys may be read and written by hand; the site's keys, plugins' data and the media library's records are refused, to read as to write, and so is a namespace it does not know. A test reads the source of every crate for uses of the store and fails when one is not in the list |
| `log.list`, `log.show` | the application log under its page's permission, the audit log under `audit.view`, each record as far as the reader may read it (`audit_log`'s own redaction) |
| `jobs.run_due` | the operator's command, in its process: fires due schedules, then claims and runs due jobs one after another as a worker does, so it may run beside workers; the modules' first, with one of the plugins' after every three |
| `media.list_renditions`, `media.add_rendition`, `media.change_rendition`, `media.remove_rendition` | the page **Image renditions** as tools (`media.administer`, no step-up, as there): the last is destructive. Each change goes through `renditions::change`, whose checks the dry run makes too, is recorded as `media.renditions.update` and can be undone; one of a rendition changed meanwhile is a conflict |
| `media.flush_renditions`, `media.build_renditions` | removes made renditions (each is made again on demand), or queues the missing ones as jobs: one waits per file and rendition, so asking again adds nothing |
| `translations.status`, `translations.export`, `translations.import` (`interface.override`) | the interface's wording in one language as one Fluent file, each message under its English text. An import is a change of authority (the wording of warnings and confirmations matters) and stores only what differs from the installed catalogues, as overrides, through the interface pages' checks; a site holds at most 2000 overrides per language, so a whole new language is a catalogue in a package or in Corlith, not an import |

*Dry run.* Every content tool that changes something has a preview: its plan, reported. It says,
per item, `create`, `update` (with the fields that change) or `unchanged`, the stage it would end
in, and any field refused — and changes nothing (the purity test covers every registered tool's
plan without being told).

*Destructive.* `content.delete`, `content.unpublish`, `term.delete`, `content.import --prune` and
an update whose stage move unpublishes are destructive: confirmed (`--yes`, `confirm=true`), not
on the agent front, and refused to an API token on every front (as every destructive tool is); a
token may ask a person for some of them ("The approval inbox and undo"). A move to a stage the caller may not move to is refused as
the web API refuses it. `role.grant` and `role.revoke` change authority: through the gate's
`change_grants`, with the step-up — the command line's operator, never a token.

*Untrusted content out.* Everything a read tool returns is someone's text: the agent front marks
it as data as it marks every tool's output, and the size is capped — a list page carries no
field over 2 KiB (each such field says `truncated: true`; `content.show` gives it whole), and a
page holds at most 50 items. Paging is by an opaque cursor (the last item's update time and id),
never an offset an agent could make expensive.

*The record of a content save* (decided 2026-12-25, confirmed by the forty-first review with
four conditions; **built** 2026-12-26, `corlith_kernel::revisions`, `corlith_entity::chain`;
the forty-second review's AI1–AI4, AI7–AI9 fixed 2026-12-27, written, awaiting independent
verification). A
content save is recorded as a **revision**, not as an audit record — an audit record is written
under the gate's lock, which every change of authority waits for, so an import of thousands of
items or an agent editing steadily would queue every role change behind it, and the admin form
and the web API record saves as revisions already. What makes the revision an adequate record:

1. **Who made it**, set by the save pipeline and never from input (`revisions::meta`, used by
   every kernel save: the admin form, the web API, cards, stage moves, plugins): the actor's
   kind (`operator`, `account`, `unattended`, `system`, `plugin`, `visitor`, `self_service`),
   its API token's id, the front (`cli`, `api`, `agent`, `admin`), its source, the tool that
   made it, and the time on the database's clock (`entity_revisions.actor_*`, `recorded_at`;
   entity migration `0005_revision_record`). Who acts is handed to the pipeline by the code that
   holds the actor (`governance::authoring`), else it is the request's actor
   (`governance::request_actor`); the operator has no account, so only the first can name it.
   The admin's revision history shows it (`Admin/Content/Revisions`, `by`; the token's id only
   to holders of `audit.view`).
2. **Append-only, and destruction recorded — at the sink.** No tool rewrites a revision.
   Whatever destroys revisions has **one** audit record per item: an item's deletion and what a
   `cascade` reference deletes with it (`content.delete`), the card revision trim
   (`content.revisions.trim`) — the item, how many revisions went, the newest one's hash. It is
   written by the kernel's before-commit step of every entity storage
   (`revisions::ContentRecords`), in the destroying transaction itself, whoever called: never
   opt-in, never skipped (forty-second review AI2). Who made it is the actor the caller handed over
   (`revisions::recording`, or a tool's author), else it is recorded as unknown (the system, from
   work no request carried).
3. **A hash chain per item.** Each revision stores the SHA-256 of a canonical form of its
   content, its attribution and its **place in the item's chain** (`entity_revisions.seq`,
   assigned under the item's row lock: the order of a history is the chain's, never an
   instance's clock — AI4), every scalar tagged with its type so a number and a string never meet
   (AI8), domain-separated from the audit log's forms (`corlith.content-revision.2`; the first
   form was never released), and the hash of the item's chain head before it. The item's row,
   its type, language, owner and which item it translates are not covered (AI17).
4. **The audit chain anchors the item chains, and the check reads the anchors** (AI1). A compact
   record — the item, the revision, its hash; no title, stage or field — whenever an item's
   published state changes other than by a stage move (`content.publish`, `content.unpublish`),
   written at the sink for every writer: the content form, the web API, a tool, a translation, a
   plugin's host call (AI9); and every day (and at the first start of a version that has it) a
   record of every item's chain head (`content.heads`: the count and a digest of the rows of
   `content_heads` — each item's newest revision, its hash, how many of its revisions have no
   hash), whose first one is the baseline. `corlith audit verify --content` checks each item's
   chain, and against the log: every revision a publication or **any** heads record names must
   be there with that hash (forty-third review AJ1: a rewrite anchored again later still
   contradicts the anchors before it) unless a trim record of a type that trims (cards) lists
   that very revision among those it cut (AJ2); an item they name that is gone needs a recorded
   deletion; a history may start only after a recorded deletion's newest hash, or a card's
   trim's; no item may have more revisions without a hash than the baseline counted (none, for an
   item made after it: AI7); every heads record's rows must give its digest (AJ12); a content
   record waiting more than the follow-ups' ten minutes counts as recorded no longer and fails the
   check (AJ4); one whose author the runner cannot read is carried as `content.record_invalid`
   with what the row said, bounded and marked as unverified, and one of an action this release
   does not know is left waiting for a release that knows it (forty-fourth review AK4) — or,
   when none will come, carried by the operator (`corlith audit carry-unknown <ROW> --yes`) as a
   `content.record_invalid` record made by the operator, with what it said, and removed
   (forty-fifth review AL10): the command shows the record first, and refuses one younger than the
   ten minutes that make it stuck, and one it would have to cut unless told `--cut` (forty-seventh
   review AN10); the record and the removal are one transaction. The
   waiting rows are not signed: whoever can write the database can have a forged one carried
   into the log as genuine (AK3; the self-hosting guide says what that allows).
   *What it still cannot detect:* revisions saved **after** the last record naming their item
   (its last publication or unpublication, or the last daily heads record) rewritten with
   recomputed hashes, or removed from the end of the history, until a record names them — the
   next heads record records the head as it finds it; a revision any record has named stays
   checked for good; an item deleted with its own records removed from the database tables but not
   from the append-only audit log is detected, one whose audit records were rewritten with the
   whole audit chain is detected only by comparing the audit head noted outside the database.
   An item that breaks is read again once before it is reported, so a change made meanwhile is
   not reported as tampering (AI15); the check runs even when the audit chain itself is broken,
   and says the records after the break cannot be trusted.

**The records wait in the change's own transaction** (forty-second review AI3). Each content
record is a row of `content_records`, written in the entity transaction that makes the change —
it commits with the change or not at all — and carried into the audit log under the gate (held
for records only) by this process's follow-up runner, at every start and every minute by the
scheduled job: never by the request that made the change, so a client that goes away, a crash
or a busy gate after the commit loses nothing, and no content request waits for the gate. The
change wakes the runner once it has committed (`corlith_db::Tx::after_commit`), never before: a
runner that looked earlier found nothing and left the record to the scheduled job. The
check counts a record still waiting as recorded.

A tool that saves content declares that its change is recorded as a revision
(`Definition::revisions`), and the test that holds each tool to its record reads the revision
(exactly one new revision for a change, its actor's kind, token and front and the tool's name
from the invoker; none for a tool that does not declare it): `crates/corlith-cli/tests/tools.rs`
`every_tool_records_what_its_definition_declares`.

*Keys in configuration* (`corlith_core::KeyName`, `corlith_kernel::keys`, `config_keys`; built
2026-12-25, written, awaiting independent verification). A menu link's `id`, a content piece's `item`
and `system.site`'s `home_page` name an item by its id or as `key:<type>/<key>` (a term set for a
term, a type of `block` for a piece), and a listing's criteria name a term as `key:<term set>/<key>`. The key is resolved when the page is made, not when the
document is imported, so configuration can be imported before the content it names. **Resolving is
not showing**: a key becomes the id that has it now (`named_ids`: one statement for all the menus,
one for the pieces of a page, none where no key is named), and the id is then decided about exactly
as if the document had said it, by the viewer's restricted query or view check. The caches need
nothing of their own: a key is written or retired in the transaction of an entity's save or
deletion, which moves the change counter they are kept by. Renaming a type moves its items' keys
(`keys::rename_subtype`) and the documents that name them.

A listing's keys are resolved before its query is built (`listings::terms_by_id`), as the viewer may
view the terms. A condition left without its term selects nothing, `ne` too: otherwise "not this
term" would list the items of a term the viewer may not know of. The caches need nothing
for it here either. An export looks at the values of fields that hold terms only (`config_keys::term_fields`),
since a text may look like an id.

No answer tells that an item one may not view has a key. A key of no item and one of a hidden item
are the same absence on a page, the same refusal on save (`check_new_targets` for menus,
`placeable_items` for pieces, which take new references only to what the actor may view and keep
those stored), the same words in the menu editor, on the pieces page, in the confirmation of a
menu link's removal and in `site.doctor`'s check `keys`, which looks with the invoker's own view. Who
may view is decided in one place (`keys::viewable`): the restricted query and then the full access
decision on each item, because only the second hears a package that hides one item. A key that is not free is refused by naming the item only to who may view it (`keys::check_free`);
"a hidden item has it" and "an item had it" are one sentence. The content form shows an item's key
(`item_key`) and gives a first one, with `content.set_keys`; another key is `content.rekey`'s.

An export names an item by its key where it has one and the person exporting may view it, else by
the id as stored (`config_keys::by_key`); `config.status` and `config.diff` compare both sides so
named. Previews, `config.get` and every comparison with a stored document use the stored values. An
import stores what the file says.

*Imported documents are normalised* (tenth review A16): `ConfigSchema::normalised` gives a document
as the administration's form would store it — a menu (`Menu::normalised`), `paths.settings`
(`PathSettings::checked`) and `paths.pattern.*` (trimmed) —, asked in `governance::check_import` of
the documents given, so the dry run shows it too; an undo puts back what was stored.
`ConfigSchema::most` bounds a family (`MAX_MENUS`): an import that leaves more than that, and more
than there were, is refused.

*Content files* (`corlith_kernel::content_files`, the format; `tools/files.rs`, the tools;
`corlith_cli::files`, the only code that touches the disk; built 2026-12-28, the forty-fifth
review's findings closed 2026-12-21; written, awaiting independent verification). The three tools
are the command line's operator's only: `not_on` the web API and the agent front (a directory is a
path on the server: forty-first review), their plan refuses any invoker but the operator, and the
reads they need past every view check (`Reads::every_key`, `stored_item`, `latest_item`,
`item_by_key`, `key_holder`, `deletion_effects`) refuse any other invoker themselves. The permission
`content.files` is not itself a guard against a site administrator (an administrator holds every
permission): the front and the operator check are. The layout is fixed: `corlith-content.yml`
(the format and the types and menus the files cover), `content/<type>/<key>.md`,
`term/<term set>/<key>.md`, `menu/<menu>.yml`; every segment is an `Identifier` (so no `..`, no
separator, no absolute path, injective under case folding), a stem a platform reserves (`con`,
`nul`, `com0`–`com9`, `lpt0`–`lpt9`, …) is written with a trailing `-`, and the tools check every
path again (`Place::of`). A plain relative path outside `content/`, `term/` and `menu/` (a
README, a licence, documentation) is passed over and listed, never read as content; the command
line does not read it at all; inside those directories a path not of the layout is refused. An
item file is YAML front matter (`type`, `key`, `title`, `published`, `body_format` for formatted
text, `address`, `stage`, `values` for the other carried fields, `kept`, `translations`, in a fixed order, every object's members
sorted) then the body field's text; a reference is `key:<type>/<key>`, a menu link names its item
or term as `<type>/<key>`. No id, owner, account or secret is written, and no date but `created`. **A file says
everything an import acts on** (forty-fifth review AL1): a value export cannot write — a
reference any element of which names an item without a key, a file, an image, a composition — is
named under `kept`, which import leaves as it is; an item without a key and a link to one are not
written, and export lists each. **What an item has besides its values** is given through what gives
it by hand, decided in the plan and again at the commit, and one refusal refuses the import: a
translation through `EntityAccess::create_translation` or its editor's save, with its language's
rights; a typed address through `paths::give_address` (`paths.administer`, the gate, audited
`paths.alias.update`), the very path or a refusal (the plan asks `store::is_free`, which only reads,
and compares the files' addresses by the store's own rule, `store::slots_meet`); a stage by `make_move` along the shortest way of
moves the importer holds (`stages::items::route`), never a `not_by_author` one and never through a
live stage on the way to another. The members are optional, so the format is still 1 and a file
without them leaves what the item has, named under `left`. **Export** reads every keyed item as its
latest version (for a staged type with a version in review, that version: AL5) whatever its
publication or what access hides — it is the operator's full copy, and is recorded as a
`content.export` audit record (AL4) — and refuses, naming it, an item or a menu whose file an import would not read back as the
same file (too large, past a bound), and a whole larger than an import reads (AL13), counted as the files are made (forty-seventh review AN12); a body's `\r\n` is written `\n`. The command line writes each file to a new
temporary file in its directory and renames it over its place (never through what the name
pointed at; on Unix a file with a second name is refused), refusing a link anywhere it writes, and
only then removes the layout's files it did not write again and the temporary files a crash left
beside them more than an hour ago, nothing else (AL6, forty-seventh review AN14). **Import** reads
the directory refusing a link at any depth (judged by the entry itself; on Windows any reparse
point), any entry that is neither a file nor a directory, more than 10,000 files, a file over
1 MiB or 64 MiB in all (the bytes actually read), a path deeper than the layout, text that is not
UTF-8; each file opened is held to the entry the walk found (Unix: opened without following a
link and without waiting, same device and inode and no second name; Windows: opened as itself,
never through a reparse point, and still resolving to its place). YAML is parsed strictly
(AL7): unknown fields refused; every document — an item's front matter, a menu file, the manifest — is first
read through one visitor (`content_files::strict`) that refuses a name twice in any mapping at
any depth, a number that is not finite, more than 100,000 elements or 40 levels, and more text
than twice the file's own bytes, an alias counted for all it repeats, so what parsing builds stays
in proportion to the file whatever its aliases expand to; then anchors and aliases are refused.
The YAML library does not report them and a scan of the text would be a second parser that can
disagree with it, so the library is asked twice: with every `&` and `*` written as a character
the text does not use, only a document in which neither had a meaning reads as the same value. Its plan decides every file as `content.create`,
`content.update` and `content.publish` decide (the entry form's offer, field access, formats,
references, `check_draft`, the key's permission) against the version a change builds on (AL5),
and refuses the whole import, naming each file and field, if any fails; a reference to an item
the same import creates is checked then too — against the types the field takes (AL3), and with a
stand-in for the item against the entry form's offer, the caps and how many values the field takes
(`items::coming`, forty-seventh review AN3); that the item exists, a `required` field left empty
and what the site's own save handlers refuse are found at the save —, and files naming
each other are made in an order that satisfies their references (a circle is refused). **A file
changes only the fields it gives**: a field it does not give, or marks `kept`, is left as it is;
a field is emptied only when the file gives it empty (`null`, `""`, `[]`; for the body, `body: null` under `values` — a file without text leaves the body as it is),
and the dry run and the result name each such field `(emptied)`. They name the text format of
every formatted text the import writes, new or changed, in the body or under `values`
(`fields.body (format basic)`, `fields.summary (format plain → basic)`: AL8, forty-seventh review
AN2; a list whose elements differ in format by element, `format 1: plain → full, 2: basic`,
forty-ninth review AP9) — the import lends the operator's authority, every format included, to whoever wrote the
files. Because a field a file does not give stays, the files alone do not say what the site
holds: whenever an item holds a value its file neither gives nor marks `kept`, the outcome names
it (`left`: "left as it is, not in the file"), an unchanged item's too (AN5; the rule awaits the
owner's confirmation, ROADMAP). A dry run prints a digest of what it lists — each file's text,
what it does and the version it changes — and `expect` holds the run to it: anything different is
a conflict before anything is written (AN13; optional, unlike a prune's). A body that differs from the
stored one only in its line ends is no change (AL13). Its commit saves through the same
`Writes::create_item`, `change_item` and `publish_item` as the content tools, so each save is a
revision naming the operator, the command line and `content.import`, a key is written in the
save's own transaction (first key only: an import never re-keys, and a retired key is refused),
and a publication is recorded at the sink. The saves are made one by one, each in its own
transaction: a save refused part way (a change made meanwhile) names its file and leaves the
earlier ones made (why not all in one transaction: ROADMAP). While an item is saved, the addresses
the files give to the *other* items count as taken for whatever address is generated in that task
(`paths::keeping_off`, `store::assign_alias_unless`; eighty-first review BV5), so a typed address
is free when its turn comes, in every order. Saving the typed ones first would not do: a new item
has none before it is made, its references decide when that is, and the address its own title
makes for a moment stays behind as a redirect. Refusing the files would refuse honest exports: a site
where `/story/omega` was typed for one item and another titled Omega has `/story/omega-2` is
exported with the first address only. The
run is recorded through the gate as `content.import` twice, with one run id (AL3): `started`
before anything is written (so a run cut short, a crash included, leaves a `started` record with
no `completed` one) with the number of files and a digest of the plan, and `completed` after the
last save — also when a save failed — with what was done (items created and updated, the menus
changed, the id of every revision written and a digest over every (item, revision, hash) of them,
which can be recomputed from the revisions it names); a save's error is the run's error, and a
failure to record after it is logged beside it. An import is idempotent (a second run writes no
revision), never deletes and never takes an item down (a file unpublishing a published item is
refused). Menus are configuration: a menu file's links are added or changed by key in a menu that
exists, through `paths::save_menu_over`, compared as the menu stores them (titles cleaned, paths
made canonical: AL13). **Prune** deletes, through `content.delete`'s path (each deletion recorded
at the sink), the keyed items and terms of the manifest's types without a file — each with what
deleting it removes besides (its translations, what a `cascade` reference removes), listed and
counted — and the links of a menu whose file is present that the file does not have (never a link
export would not write; a menu without its file is left as it is). It is refused over a directory
with no item file, and for a type the manifest lists that has keyed items and no file at all; an
item file is parsed and checked against its path and the manifest (AL2). An item that stays and
loses a `set_null` reference to a deleted one is rewritten by the deletion, and listed too.
Destructive: its real run is refused unless `expect` is the digest its dry run printed — over
every item (kind, type, key, id, revisions), what goes with each and what loses a reference to it
(id, revisions) and every link (menu, key, the link as stored) — so a set that changed meanwhile,
even to one of the same size, deletes nothing. Each deletion of the run is then held to its part
of that set inside its own transaction, with the rows locked (`EntityService::delete_exactly`,
forty-seventh review AN4): it removes exactly the items listed for it, at the versions listed —
the current one and one in review both (forty-ninth review AP7),
less what the run itself already deleted, and at the revisions the run itself wrote —, and
rewrites none that was not listed; a menu is changed only while it is as the plan read it, and
before any item is deleted (the other way round, a run stopped between the two would leave links
to deleted items, which have no key any more and which no later prune would remove: AP8). Any
difference stops the run as a conflict; the links removed and the deletions made before it stay
so, each recorded. **Creation dates**
travel as `created` (RFC 3339): export writes each item's and term's; import gives it only to an
item it creates, which needs `content.set_dates` (checked in the plan and again at the save; a
date before the year 1000 or in the future is refused), says so in the first revision's log,
which its hash covers, and names it among the planned changes, so the run's digest covers it. An
existing item keeps its date, and a file that says another is named in `left`. No front, tool
input or web form sets a date otherwise (`NewEntity::created_at` is never read from input).
Publication dates are not carried: an item has none of its own.

*A partial configuration import.* `config.import --only <name>…` imports just those documents and
leaves every other stored document as it is, through the gate; every check judges the documents
named laid over the stored ones, so a stored document that depends on one named is checked as a
full import would check it (forty-first review AH2); its dry run reports exactly those
documents. An empty `only` is refused (AH4). A full replace stays the default.

*Packages contributing tools* (design only, not built). A package declares its tools in its
manifest (input and output schemas, permissions, effect, audit action); the host registers them
in the same registry with an implementation that calls the package's component in its sandbox.
Settled now, while it is design (thirty-seventh review, design concerns):

- **Names.** A package tool's name is `<area>.<verb>` where the area is derived by the host
  from the package's identifier, never chosen by the manifest; the kernel's areas (`user`,
  `role`, `config`, `cache`, `search`, `jobs`, `site`, `routes`, and every command group of the
  `corlith` command) are reserved, and a package area can never equal one. The registry already
  refuses a name twice; it will also refuse a package tool outside its package's area. A
  package's commands appear only under `corlith <package-area> …`.
- **Descriptions are not instructions.** What `tools/list` puts where a model reads how to use a
  tool is host-written from structured fields only (name, permissions, effect, idempotence) for
  a package tool. The package's own summary and schema descriptions are community-submitted
  text: they are carried as marked data (as tool output is), and shown as text only after a
  person reviewed them at install, pinned to the reviewed version, as capabilities are.
- **Whose authority.** A package tool runs as the invoker (never the operator on a web or agent
  call): it may do what both the caller's scope **and** the package's granted capabilities
  allow, the intersection. A package tool that calls a kernel tool goes through
  `Registry::run` again with the same narrowed invoker — never the host's — so a package is not
  a deputy that turns a narrow token into its own grants. A package tool never declares
  `authority`: authority changes stay in the kernel, and its bound actor is refused by every
  step-up gate.
- **Permissions versus capabilities.** A permission a package declares for its tools lives in
  the package's own namespace (prefixed with its area), which no kernel permission name can
  enter; a role holding a package permission never satisfies a kernel tool's check.
- **Approval binding.** No token passes a step-up by a person's approval. An approved request
  binds the exact tool, its exact input and plan, is single-use and short-lived, is decided under
  the gate's lock, and runs as the approver within what the token may do as well ("The approval
  inbox and undo"). A package's tool would have to be added to the list of those that may be
  asked for.

*Threat model.*

| Threat | What stops it |
|---|---|
| Confused deputy between fronts (a web or agent call running with the command line's authority) | The front builds the invoker from the request's credential only (`Invoker::caller`, crate-private); the operator invoker needs the process's `OperatorKey`, claimed once by the `corlith` binary. The gate reads the actor's own authority, narrowed to the request's scope; configuration secrets are revealed only to the operator actor |
| A front that forgets a check | Fronts hold no checks: every decision is `admit` in `Registry::run`, and the tool bodies are reachable only through it (`tools::run`; the implementations are private). The executor is a second layer for the tools' three fronts: **the authority gate is the choke point** for every change. The admin interface still calls the operations directly (`governance::create_user`, `import_config`, `export_archive`, `run_cache_action`…), with its own handler checks before the same gate; the parity tripwire lists each of its writes |
| A definition that understates its body | The body's actor is bound to the definition: no change of authority without `authority` (refused by every step-up gate), no write through the gate for a `read` tool; and the body is handed only a read view (its plan) and a write handle acting as that bound actor (its commit), so it has nothing to write around the gate with. A test runs every tool and asserts one completed record under its declared action (none for a read, and the content of no row changed); syntax-tree scans fail a tool body that calls a gate function held to a step-up without `authority: true`, and one that names the site's context, the database, the gate or an actor |
| Schema mismatch between fronts | One schema per tool, derived from its Rust type: the command's arguments, the OpenAPI request body and the agent's `inputSchema` are generated from it, and the executor decodes with the type itself. A test fails when a command's arguments and the schema's fields differ, when a field has a type the command line cannot carry, or when a field's option would take a convention's name |
| An agent principal exceeding its token's scope | The executor checks the declared permissions against the token-narrowed principal before the tool runs; the gate reads every authority narrowed to the same scope (`Actor::within`), for reads and writes, so no tool body can read or change *through the gate's authority* past it (a body reading a service directly is held by the tool's declared permission alone); the gate's "self" rules never treat a narrowed actor as its account; a token can never step up, so no web or agent call changes authority, dry runs included; `tools/list` offers an agent only what its token may call |
| A token's import through a gate that assumed "no session" meant the operator | `two_step::require_second_factor` exempts what `require_step_up` exempts and nothing else: a token or an unstated origin is refused by the gate whatever a tool's definition says, and a session passes only with the proof that its password was given in this request (`Actor::with_password`) or its step-up — never on the absence of an authenticator (AE5). The proof names the account whose password was confirmed and when, on the kernel's clock: `with_password` refuses a proof of another account, the gate uses it up, and only within `step_up::PROOF_LIFETIME` (thirty seconds) of its making; it is neither `Copy` nor `Clone` (thirty-ninth review AF4); `with_password` refuses an actor narrowed to less than its account. A tool call's plan and commit are two gate calls: the executor asks the gate once, before the plan (`Site::prepare`, `two_step::admit_call`), and both halves are admitted by the witness of that one call — the plan without using it, the commit using it up (forty-first review AH5); **not reachable today** (forty-second review AI5): the executor's decision asks the step-up of a tool that changes authority before the site prepares the call, so a session carrying only a password proof is refused there (tested end to end through `tools::run`), and no front carries a proof; the witness, once made, is good only within the proof's lifetime. AH5 stays open until a front carries a proof and `admit` decides on it. The import's dry run (`preview_import`) asks the same, and reports a secret document sent with a value as changed without comparing it with the stored secret |
| A caller that states it is a person | How an account is present (`Origin::bearer`) and whether it stepped up are private to the gate's module (fortieth review AG3): a session's origin is made from the session itself where the request's session is read (`Origin::of_session`), a token's from the token found (`Origin::of_token`), an unattended one only by `Actor::unattended`, a step-up only from its proof. "A person is present" (`Invoker::person_present`) reads a bearer no code outside those constructors can state |
| Prompt injection through tool output | Output is data: structured, and in text only between per-response markers it cannot close or imitate, in ASCII-only JSON; `structuredContent` is unmarked and the record says so; the protocol's instructions say it is data |
| Destructive calls by an agent | Refused by credential, not by route (AE1): an API token is refused every destructive or authority-changing tool on every front — the web API with `confirm=true` included — and the agent front offers none; a token may ask a person for some of them (the approval inbox). Before the thirty-eighth review this was a rule about the agent route only, which held only because no destructive tool was callable by any web caller (the one destructive tool also changes authority) |
| Which credential acted | Every actor of an API request is built from its caller (`Actor::for_request`), so the audit record of any change it makes — a tool call, a stage move, a token's revocation — names the API token by its id (never its secret), so two tokens of one account are told apart, and keeps an import's front beside its `import` source. Every record written from the third form on hashes the token, the front and the form's own name, whatever they hold; an older record's stored form must be the one its columns allow (a token or a front written into a first-form record breaks the chain: thirty-ninth review AF1). A form this version does not know is a break at that record — changed, or written by a newer version — whose records after it are still checked (AF2); the report concludes nothing from other rows of the same database: it lists migrations the ledger names that this version does not know, says the ledger does not show a newer version, and points to the head kept outside the database (fortieth review AG2). Forms never go back along the chain: after a record in the third form, one in the first or second (or with no form stored) is a break whatever its hash (AG1) |

*Tripwires* (`crates/corlith-cli/tests/tools.rs`): every operation has every front or a recorded
reason — each tool is on the three fronts (or says why, in a sentence), each `corlith` command
is a tool or listed with a reason, each operation of the web API's own table is a tool or listed
with a reason one by one, and each write of the admin interface is listed with a reason one by
one; every tool's permissions are declared by the site and its audit action is in the action
table, and running every tool shows it records exactly what it declares; the served
description carries each tool's input schema, and the command line can carry each field.

## Agents as principals (`governance::agents`, `corlith_ai::gateway`)

*First slice (2026-12-23); written, awaiting independent verification.* Guide:
[guide/agent-identities.md](guide/agent-identities.md).

**An agent is an identity, not an account.** It has a name, an **owner** (the account answerable
for it), a state (active or paused), three budgets and API tokens of its own. It is a row of
`agents`, not of `users`: it has no password, no session, no roles, no two-step sign-in and no
way to sign in, so there is nothing about it to take over but a token.

**One ceiling, the API token's.** An agent's token is an ordinary row of `api_tokens` whose
`user_id` is the agent's owner and whose `agent_id` names the agent. Everything a token is held to
already holds for it, in the same code: its request is the owner's authority **as resolved for that
request**, cut to the token's scope, never the administrator flag; the gate reads the same ceiling
under its lock (`Actor::within`). So a permission the owner loses, a block, a deletion or a change
of the owner's credentials (the credential epoch) reaches the agent at its next request, and no
second mechanism could disagree with the first. An agent's token must name its scope: "everything
the owner may do" is not offered. The price of this choice: a new password or new roles of the
owner end the agent's tokens as they end the owner's own, and new ones have to be made.

**The actor is the owner's, narrowed, and names the agent.** `Actor::for_request` stays the one
constructor. `Origin` carries the agent beside the token (`Origin::of_agent`, made only where the
token was found), so every rule about tokens applies unchanged: no step-up, no "self", no person
present, nothing destructive, nothing that changes authority. On top of that the gate refuses an
actor that names an agent whatever its origin says of a step-up, wherever a credential or an agent
is made or changed (`agents::refuse_agent`). About agents, tokens and the data policy it reads
only what is its own (`agents::may_read`, asked by the read handles of the tools), whatever its
scope names; every other name, taken or not, is refused alike.

**Attribution.** One actor, two names, everywhere:

| Where | What it says |
|---|---|
| Audit log | `actor_kind` `agent`, `actor_id` the agent's id, `actor_name` `NAME (agent of OWNER)`, and the token as before. The hash covers those columns already |
| Record of a content save | kind `agent`, the new column `actor_agent`, the token, front and tool; `author_id` stays the owner. The agent is hashed under a new form (`corlith.content-revision.3`) used only when there is one, so revisions stored before verify as they did, and an agent added to or taken from a row breaks its hash. The request a person approved the call for (`actor_approval`) is hashed the same way, under `corlith.content-revision.4`; in the audit log it is a member of the summary, which every form covers |
| What follows from a save later: an address pushed out of an item's history, a schedule called off | as the save itself. The write keeps the whole recorded actor for the job that writes the record (`paths::cause`), or the record is made from the revision's attribution |
| Revision history, `content.revisions`, `/api/v1/me` | the agent's name with its owner's (never the owner's address: `/me` answers `null`) |

An actor built from an account's id alone would drop the agent, so a source check
(`no_actor_is_made_from_an_account_alone_unless_listed`) lists every place that makes one, with why
nothing is lost there. An agent's save does not take its owner's publish schedule along: the
schedule stays at what the owner saw. It follows only a save whose attribution says that the person
made it in a request, at the admin's forms or the web API (`schedule::made_by_the_person` lists every
front, so that a new one does not compile until somebody has decided).

**Addresses.** Who may see an account's e-mail address is one function for the web API and the
tools (`governance::accounts::addresses_for`): everyone's with `user.administer`, else a person
their own and an agent none. A search of accounts looks into addresses, so it needs the former.

An agent is never removed from the table: deleting it ends it (`deleted_at`), revokes its tokens
and keeps its name taken, so a record always resolves to the one agent it meant.

**Budgets** are rows of `agent_use`: one per agent and kind (`calls` per minute, `changes` per day,
`tokens` per day), with the window they count in. Taking from one is **one conditional statement**
— add, or start the new window, only where the result stays within the limit; no row changed means
refused — so any number of servers share a budget without a lock and none overshoots. Windows are
fixed (the UTC minute and day, by the database's clock), which allows up to twice the rate across
a boundary of a minute; in exchange it is one statement and one row. A call is counted where the
API admits a request; a change where an operation that writes, or a tool that is not a read, is
about to run (a dry run is not one), whether or not it then succeeds; a repeat answered from the
first request with the same `Idempotency-Key` gives its change back. A refusal is `429` with
`Retry-After` set to the end of the window. The first refusal of a day is recorded in the audit log
(`agent.budget.exhausted`), once per agent and budget: a conditional update of the day it was last
told, in the record's own transaction. The buckets per process stay in front, unchanged.

**Pausing.** One agent (`agents.state`), or all of them (one key/value entry, `agents_paused`).
Both are read from the database, uncached, for every request an agent makes, so a pause holds from
the next request on every server; a request already running ends. An entry that cannot be read is a
pause. Answer: `403` naming the pause. Pausing only reduces, so it asks for no step-up and is open
to whoever holds the permission, a person's API token whose scope names it included: something that
watches a site can stop its agents. No agent pauses anything, itself included. Resuming takes the
step-up, so no token does it. What a save already queued (following addresses, the search index)
is the system's work and goes on after a pause.

**Who may.** The permission `agents.administer` (restricted) opens the page and the tools. Making an
agent, its tokens or its budgets, and resuming it, needs it **and** being the owner, or full
authority: a token for somebody else's agent is the power to act as them, the rule API tokens
have. Anyone with the permission may pause or delete any agent and pause them all; resuming them
all needs full authority. A pause somebody else made is not the owner's to end, also when the owner
paused first. Every one of these functions is the gate's, with its audit record in the
same transaction.

**The data policy.** Every request **the site itself** makes to a model passes
`corlith_ai::gateway::ModelGateway`, and the compiler sees to it: a `ModelProvider` takes a
`CheckedRequest`, which nothing but the gateway can make. What a **plugin** sends out through an
outside connection of its own (`ctx.outbound.fetch`) does not pass it, also when a model answers
there: that is held by the plugin's capabilities and the consent to them, and `[ai.data]` says
nothing about it. A request states the classes of site data in it (`CompletionRequest::data`):
published content, unpublished content, personal data, configuration, package source. The statement
comes with the data (`corlith_ai::SiteData`): each source of data has a constructor that puts it
into words and labels it, a request that holds nothing of the site says so, and one that states
nothing is refused. The gateway compares the classes with what the settings allow the provider's
kind to receive:

| Class | To an outside provider | To a self-hosted one |
|---|---|---|
| `published_content`, `package_source` | allowed | allowed |
| `configuration` | **denied** | allowed |
| `unpublished_content`, `personal_data` | **denied** | **denied** |

Those are the defaults of `[ai.data] outside` and `self_hosted`, two lists of classes that replace
the default when given. A provider is outside unless `ai.self_hosted = true` says otherwise: an
address on this machine proves nothing, since what listens there may pass everything on. The policy
is in the settings file and not in the site's configuration, so nobody who administers the site
through the browser — nor an agent — can widen it. A refusal names the setting, the class and the
provider, and nothing is sent. The providers' HTTP client follows no redirect, which would carry
the prompt and the key to a host the policy never judged: a redirect is a provider error, and
`ai.base_url` has to name the address itself. What the policy cannot do is recognise data: a caller
that labels a request falsely, or a person who types a secret into the assistant's instructions, is
not caught.

**More than one provider.** `[ai]` describes one provider; `[ai.providers.NAME]` names more, and
`ai.site_assistant_provider` and `ai.plugin_assistant_provider` choose one for each user of a model
(`ModelUser`); without a choice it is the one of `[ai]`. A named provider has a list of its own,
`ai.providers.NAME.data`, which is empty unless given: the strictest policy, wherever it runs.
`[ai.data]` and `self_hosted` do not count for it. Provider and policy come out of the settings as one
value (`ModelSource`), and a gateway is made from that alone (`ModelGateway::open`), so nothing can ask
one provider under the list of another. A gateway knows one provider: a failure, a refusal or a missing
key is never answered by asking the next. A chosen provider without its key leaves its assistant off
(the doctor says so), and a name nobody describes stops the start. The classes a conversation with the
site assistant holds stay with it, so after another choice it is refused by a provider that may not
have them. Keys are `SecretText`: no printed or written form of the settings holds one.

| Threat | Test |
|---|---|
| A provider is judged by the list of another, or by none | `each_named_provider_goes_by_its_own_list`, `a_named_provider_without_a_policy_gets_the_strictest` |
| A provider stands in for the one that was chosen | `a_failing_provider_is_not_replaced_by_another`, `nobody_stands_in_for_the_chosen_provider`, `an_assistant_without_its_provider_is_off_and_the_doctor_says_so` |
| What one provider was told goes to the next one chosen | `a_conversation_does_not_follow_to_a_provider_with_another_policy` |
| A key is shown | `the_keys_of_model_providers_are_never_shown`, `a_server_that_repeats_the_key_does_not_get_it_into_an_error` |

**Model tokens.** The same gateway takes them from the acting agent's `tokens` budget, through a
`TokenMeter` the kernel supplies. It reserves the most the call can cost (the request's bytes and
its `max_tokens`) before sending, and gives back the difference once the provider reported its
usage; a call that failed, was cancelled or reported nothing keeps its reservation. It believes what
the provider reports, and a provider that repeats a refused turn on another model within one call
can cost more than was reserved. The agent is
the one in the request's scope (`governance::request_actor`'s); with no scope the meter refuses,
so work spawned from a request must carry it (`governance::agents::carried`). The operator's own commands
have no meter. No operation lets an agent reach a model today; the budget is in place before one
does.

*What the holder of an agent's token can do*: what the token's scope and the owner's permissions
both allow, through the web API and the tools that are neither destructive nor change authority,
within the budgets, until someone pauses the agent. *It cannot* sign in, step up, make or widen a
credential or an agent, change its budgets, resume itself, act without being named, or use up more
than its budgets by spreading calls over servers.

## The approval inbox and undo (`governance::approvals`, `governance::undo`)

An API token, an agent's included, runs no tool that destroys something or changes authority
(AE1), and that stays so. What a token may do instead, where the site has turned it on, is **ask**:
the call is stored as a request, a person looks at what it would do, and runs it or refuses it. The
other half is for what did happen: a recorded change that the site can put back is undone from its
record, by a person, through the same gate.

### Approval requests

*The rule that makes the rest simple*: **nothing is ever run as the asker.** An approved call is a
call of the person who approves it, present and signed in, narrowed to what the asker may do as
well. The executor's checks are the ones every call has, so there is no exemption for an approved
token that could be used for something else, and no step-up a token could pass.

*Asking is a call of its own* (`approval.ask { tool, input, reason? }`), not a second meaning of a
refused one: a script that calls `content.delete` goes on being refused, and is told how to ask. So
no caller fills the inbox without meaning to, and every tool keeps one output.

*Off until a person turns it on.* `approval.enable` takes a signed-in person or the operator, full
authority and the step-up; an entry that is missing or cannot be read is off. Turning it off ends
every request that waits.

*What may be asked for* is a list in the code (`governance::approvals::ASKABLE`): `content.unpublish`,
`content.delete`, `term.delete`, `content.rekey`, `term.rekey` and `menu.remove`. Every other tool
that needs a person stands beside it with the reason it is left out (`NOT_ASKABLE`), and a test
fails for one that is in neither. Three reasons cover them: it changes authority, and the approver's
step-up would confirm a change of rights that a program worded; it is the operator's own, on no web
front; its input holds a secret. The code refuses the first and the last by the tool's definition
too, whatever the list says.

*A request* (`approval_requests`, an authority table: only the gate's module writes it) holds the
tool, its input as decoded and accepted, the plan, who asks — account, token, agent and the front it
came through, no address —, the reason, and when it ends. **The plan** is the tool's dry run made as the asker
by the executor (`Registry::propose`: its permissions, its input, its plan, its rehearsal), and what
the plan stands on (`Preview::basis`: the revision of the item, the menu as read), so a thing changed
since is a changed plan also where the dry run would read the same. Its digest covers the tool, the
input, the plan and the basis; not the plan's lines, which are in somebody's language, nor the request's
id, the asker or the reason, so two requests for the
same call share one. It says *what* was approved. It is no proof of who saw which request, and nothing
may use it as one: the session and the request in the address say that.

*What a deletion takes with it* is part of its plan (seventy-fifth review BP1): translations, what
points at the item through a `cascade` reference, what loses a `set_null` reference, a term's children
that move up. The basis holds the id and the revision of every one of them, and the deletion itself is
held to exactly that set inside its transaction (`DeletionHold`), so one that joins later is a conflict
and a new plan, never a surprise. So are the ids of the items that stay and show one of those that go
inside a structured value, a composition's embedded item: they are not changed and show nothing in its
place (seventy-seventh review BR2).

*Told and not bound*, each by number: the addresses of everything that goes and the redirects to the items
themselves, the keys of the other items (retired for good), the files whose last use is one of these items or a revision of them (they
become temporary and are collected), and the links in menus to any of them. One of these that comes between
the look and the click goes too, and stops nothing. The same holds for the item's address, owner, languages
and the label of its type as the page tells them. *Not told*: what a plugin does on `entity.deleted` or in a
`before_save` filter of an item that is changed.

A call that touches more than 100 things cannot be asked for, and a
request that grows past that ends: nobody looks through more. The number decides before any of the things is
described or its access is asked. Of the other tools, taking an item down
hides its translations too (one the approver may not see refuses their approval, as for a deletion), a new
key retires the old one for good, and a menu link with links below it
is not removed at all; each is said.

*The site says what a request is about* (`Preview::describe`, `crate::told`; BP3), made anew for every
reader with their rights and in their language, and never stored: type, title, whether it is published,
address, languages, owner, the menus that link to it, keys, where a menu link leads, and what goes or
changes beside it. What people wrote — titles, labels, names, addresses, keys — is cleaned like the asker's
reason and stands in the quotation marks of the reader's language, which it cannot close: marks within it
become `'` (`told::quoted`, BR7). The asker may have written the title. What the reader may not see is told by
number and kind only, and a type they may not see is "another type".

*What is shown is what is approved* (BR1). `show` plans the call anew as whoever looks; the description is of
that plan, and the digest beside it names that plan, not the stored one. If the two differ, it says that
something changed since it was asked. While the call would be refused there is no digest to send. Looking
writes nothing.

*Notices of new requests* (`governance::approval_notices`; written, awaiting independent verification).
Every five minutes the job `approvals.tell` looks for requests more than a minute old that wait. The
people are the active accounts with a role, their own or lent, that is an administrator's or holds
`approvals.decide`; a permission given to everybody who signs in mails nobody. For each of them each
request is described with their own rights (`Invoker::looking_as`, bound to reading), and counts only if
they could approve it as it stands: they may make the call and nothing in it is hidden from them. The
message has the count, up to ten links to requests and one to the list, and nothing else: no tool, title,
asker or reason. No link decides. An account gets one message in `approvals.notice_interval_minutes`,
whatever was filed. A hundred requests are looked at per person and turn. The message's id is made of the
account and the last request, so a job delivered twice sends one. On by default; requests themselves are
off on a new site. An account turns the notices off for itself on the approvals page
(`PUT /admin/approvals/notices`, kept as `off:<account>` in the same store, gone with the account); what
waited is told when it turns them on again.

Which requests an account was told of, and which it could not decide, is in the key/value store
(`approval_notices`), by id and only while they wait, so at most as many as may wait (BT8). Not "up to this
id": ids come from the clocks of several servers. What an account could not decide is looked at again when
its roles or permissions have changed; a change of other things (an item's own rule, say) does not cause a
second look. The entry of an account that decides no longer goes, also while notices are off.

*Approving*, in this order; a refusal at any step runs nothing:

1. The approver is a person present (a session, or the operator), never a token or an agent; holds
   `approvals.decide` (restricted) and every permission of the tool. The call is planned as them before
   anything else: whoever could not make it, or to whom **part of what goes or changes is not visible**,
   is refused here, learns nothing of the asker and moves nothing (BR9). The request goes on waiting:
   somebody who sees all of it decides.
2. The asker is looked up as it stands now: the token there, not revoked or expired, of the
   credential epoch it was made under; its account active; its agent neither paused nor deleted, and
   agents not paused as a whole; its scope and its account's permissions still enough. If not, the
   request ends for good.
3. The plan is made again as the asker. If it is not the stored one, it takes that one's place, within
   the same bounds. The digest the approver sent must name it: if it does not, the approval is refused as
   a conflict, and the person looks at the new one. The plans made as the approver, and within what both
   may do, must be the same.
4. Under the gate's lock the asker is looked up once more and the request is moved from `waiting` to
   `approved`, with the record `approval.approve`, which names the asker and is made by the approver.
   One statement moves it, so of two approvals at once one finds nothing to move.
   This step and the next run in a task of their own, so an approver whose browser goes away stops
   nothing half way.
5. The tool runs once through the executor as the approver, within what **both** hold, planned again
   and committed only if that plan is still the approved one. The tool's own record and revision name
   the approver and the request (`approval`, on the actor of that one call), and `approval.outcome` how
   it ended (never what an error said).

A server that stops between 4 and 5 leaves a request `approved` with no outcome. It is never run
again. After fifteen minutes the hourly job marks it `unknown` and records that: whether it ran is in
the log and in the item's history, under the request's id. What an item's owner alone may do
(`edit_own`) is judged for the approver, since they run it: approving what the asker may do only to
its own items fails unless the approver is that account.

*An owner may approve their own agent's request.* It is their agent, it acts with their account, and
they could make the same call by hand; what matters is that a person decides, in a session, and not
the program. A site that wants a second pair of eyes gives `approvals.decide` to others and not to
the owner. The agent itself cannot: it has no session, and every tool that decides is refused to it
three times — by its front, by its credential and by the gate's module.

*A request dies with its asker.* When an agent is paused or deleted, a token revoked, an account
blocked, deleted or given other credentials, the requests that wait end in that change's own
transaction (`Governance::on_change`), so resuming the agent later revives none. Whether a token
stands for anybody is decided by one function for a request of the web API and for the inbox
(`api::token_caller`); what it answers here is only planned as, bound to reading. A permission lost
without any of these, by a change of roles say, is found at step 2 or 3.

*A request is data from outside.* Input and reason are shown as text, in a part of their own that says
who wrote them and that the site did not, on the page as on the command line; the reason is one bounded
paragraph without anything unseen: no control, format or default-ignorable character
(`events::plain`). Whoever may not make the call themselves is shown that a request exists, for which
tool and from whom, and none of its text, its plan or the note of whoever refused it.
Once it is decided, a full administrator and whoever
approved it read on, the latter only while they could still make such a call; refusing a request opens
it to nobody. The list and the page are for people: refused to every token, by any front. The audit log
holds the digests and the id of what a call is about, never the text.

*Bounds*: 20 requests waiting per agent, or per account for its own tokens; 500 on the site; an input
of 16 KiB, a plan of 64 KiB, a reason of 500 characters; seven days. The same call asked again while
one waits answers with that one. Asking counts as one of an agent's changes. An hourly job marks what
has run out and deletes what ended more than thirty days ago; what is kept for good is the log. A
request that ended by itself (`approval.end`: with its asker, out of time, grown too large, turned off,
put back from a backup) is recorded there once, at the latest by that job. A restore ends every request
that waited in the backup: what became of it since is not known.

*The asker learns the outcome* with `approval.mine`: its own requests, their state and the note a
person left when refusing. What the call returned goes to the approver alone. Only the six tools
of the list `ASKABLE` can be asked for, so nothing that reads, and nothing kept from agents, is reached this way. A save made by
an approved call moves no publish schedule of the approver: they agreed to that change, not to publish
what it leaves. An agent sees those of the agent, a token those of the token.

*Tools*: `approval.ask`, `approval.mine`, `approval.tools` (what may be asked for, and why the rest
may not), `approval.list`, `approval.show`, `approval.approve { request, plan }`,
`approval.refuse { request, note? }`, `approval.enable`, `approval.disable`; in the admin
`/admin/approvals` and `/admin/approvals/{id}`. Turning requests on takes a full administrator and the
step-up. Turning them off is open to whoever decides, without the step-up in the admin: it only takes
away.

*A rolling deploy.* The revision made by an approved call names the request, and is hashed in a form of
its own (`corlith_entity::chain`, form 4) that a binary from before the inbox does not know: it reports
such a revision as changed. While two versions serve one site, leave requests off, or approve none until the
last old process is gone. Nothing is damaged: the new binary verifies the same history.

### Undo

*From what is there.* The audit log already keeps what a change replaced, for the changes listed here;
nothing new is stored. `governance::undo` says of every audit action how it is undone or why it is
not, and a test fails for an action it does not mention.

| Record | Undone by | Nothing changed since |
|---|---|---|
| A stored document with what it held before and after (menus, placements, listings, presentations and entry forms, stage sets, address patterns and settings, theme settings, language, card, search and publishing settings, translations of configuration) | storing what it held before, or deleting it if there was none: an import of that one document (`ImportScope::Edit`), with the permission its kind needs and every check of an import | the stored document equals the record's `after`, compared under the lock |
| `role.grants` | granting what it revoked and revoking what it granted (`change_grants`) | every permission it granted is held and none it revoked, compared under the lock |
| `user.status` (blocked, unblocked) | the status before | the account has the status it left |
| `content.publish`, `content.unpublish` | the other of the two, for an item without review stages | the item is at the revision the record names |

Everything else says why not: what was deleted is kept nowhere; a password, a token or a session is
never brought back; a configuration import records the names of documents and not their content; a
change of a content type may have dropped values; an ordinary save of an item is a revision, restored
from the item's own history. Undoing brings back the document, not what followed from its change:
grants retired with a stage set stay retired. The translations deleted with a document are in the record
of its deletion (`translations`, by the name of their own document) and come back with it
(`language::configuration::restorable`): each is held alone, under the lock, to every check of an import
of it, its language's permission first. What fails one stays out, is told to the person, and is named in
the undo's record (`translations_left`). A deletion's record holds a translation only where the
translation's own records have the same readers (`translation_update`), so it shows nobody new anything.
Where no action has those readers (`paths.*`, a document nobody classified) it names the languages alone
(`translations_unrecorded`), and the undo says that they stay out. An older record has no translations to bring back. The site's own wording of the interface is changed back on its own page: no import takes it.

*Rules.* An undo is a change like any other: made by a person present, as themselves, through the
service that makes the change by hand, or the import of that one document, with its permission, its
checks and its record. A session always needs the step-up, so an undo never gives anybody a right on a
session alone. The step-up is not asked of the operator, nor of work nobody attends: that nobody
unattended undoes anything is held by the check for a person present. The record must be one the person
may read (`audit.view` and the action's readers). The comparison is made by the service under its
lock, not before it. Beside the service's own record, in the same transaction, `audit.undo` names the
record that was undone; for a publication, whose record follows its transaction, the revision's log
names it and the record comes right after. An undo is itself a record of the kind it made, so it can
be undone.

*Where*: the page of an audit record (`/admin/audit/{id}`) shows what would change or what is in the
way; `log.undo { id }` and `corlith log undo ID`, with a dry run. None of it is open to a token.

*Threats considered*

| Threat | Held by |
|---|---|
| An agent approves its own request, or another's | Deciding takes a person present, asked by the front, the executor and the module |
| The thing, or what goes with it, is changed between the look and the approval, or changed and changed back | The digest names the plan that was shown; the plan and its basis, every id and revision of what goes or changes, are made again and compared, and once more by the run itself; the deletion is held to that set |
| A deletion takes more than the approver knows | All of it is listed; what they may not see is counted and refuses the approval |
| The approver goes away, or the server stops, half way | The run is a task of its own; what has no end is marked `unknown` and recorded, never run again |
| Two people approve at once, or one twice | One conditional statement under the gate's lock |
| A request outlives the rights it was made with | It ends in the transaction that takes them away; everything is read again at the approval; the run is within what both hold |
| A request that talks the approver into it | Its text is marked as the asker's, bounded and plain; what the call is about is said by the site, apart from it, and a title the asker wrote stands there in quotation marks |
| A flooded inbox | The bounds, the agent's budgets, and nothing is asked by accident |
| Secrets in a stored input | No tool with a secret in its input can be asked for |
| Undo as a way to a right | Step-up, the same gate function as by hand, the actor's own authority |
| Undo over somebody's later work | Compared under the lock; refused with what is in the way |

## Importers (`corlith-import`, `corlith_kernel::imports`, `tools/imports`)

`corlith import run|status|messages|rollback` move a site here from a file it exported. Three
layers, so that a later importer is one `Source` and nothing else:

- **`corlith-import`** reads and converts, and does nothing else. A `Source` gives a stream of
  `Item`s (site, authors, terms, files, entries, menus, links, and what was passed over), each with
  a foreign id that is the same in every export of the site, naming others by theirs. `Survey` is
  what a first pass keeps: everything but the bodies. `Mapping` is the operator's file. `Body` reads
  an entry's markup once and gives it as the parts of a composition or as markup, each with its
  `Loss`es. The crate knows no database and asks no server.
- **`corlith_kernel::imports`** keeps the record, in three tables (system migration
  `0011_imports`): the runs, one row per foreign id (unique by source, old site, kind and id) with
  what it became, and the messages. It reads the file on a blocking thread that hands over a few
  entries at a time.
- **`tools/imports`** decides and saves, through the handles every tool writes with
  (`Writes::import_item` is `create_item` with a date, an owner and a record): the entry form's
  checks, hooks, revisions and the audit log apply as to any change. It writes no table itself.

*Records.* The record of an item is written **in the save's own transaction** by a before-commit
step (`imports::Records`, the way of a stable key): a run killed at any moment leaves no item
without its record, and of two runs that make the same thing at once one fails. A file, a redirect
and a menu link are written first and recorded after; each is recognised by what it is when a
run goes on (a link by an id derived from the site and the link, an address by where it leads; a
file fetched twice is collected as unused). A file that its owner had already is recorded as used, not as
made; one that was fetched and not recorded, because the run was killed in between, counts as such too.
A record whose file, item, menu or link is gone means that somebody deleted it here, and it does not come
again. A record holds the **digest** of what was written, so a
file that says the same writes nothing, and the **revision** the import wrote last, so an item with
a later one is known to be someone's own by now: neither updated nor rolled back.

*A run* reads the file three times: the survey; the plan, which maps every entry with the function
the run uses and so is the dry run; and the run. The file must read whole and every name in the
mapping must exist before anything is written, and each pass ends by comparing the file's digest.
Entries whose parent comes later in the file wait for another pass (at most sixteen). What the site
refuses is a message, and the run goes on; a failure of the site ends it as `stopped`. An unfinished
run over the same file (by digest) goes on under its own id.

*One at a time.* Of the runs and rollbacks over one old site, one works (`imports::Lease`). It begins under
the gate's lock and moves `updated_at` of its row every five seconds, each time only from the value it
wrote last. A row that says `running` or `rolling_back` is refused beside while that sign is younger than
thirty seconds; an older one is of a run that was killed, and its place may be taken. A run that slept
through that time finds its row changed and ends before it writes another thing. **One clock decides**: the
sign is the database's time (`corlith_db::database_clock`) and is compared with the database's time.
The machine's clock takes no part; its monotonic timer only tells the holder when to give the next
sign. `import.run` and `import.rollback` are each recorded when they start and when they end.

*Custom fields.* A source yields the values an entry has of its own as texts under their names. The
mapping file says which field of the content type each goes to (`types.<type>.custom`), and the type
of that field decides what the value is read as: text, formatted text (through the same body reader and
sanitiser as an excerpt), number, yes/no, date, one of a list, link, mail address, picture, file, an
entry or a term. Nothing is guessed: a name without a line is counted and told, and so is a value the
field's own check refuses; the entry comes without it. Values the old program wrote in its serialised
form are read by `corlith_import::values`, a reader of null, booleans, numbers, texts and lists only: an
object, a reference, a wrong length, anything left over and anything past its limits (depth 8, 1,000
elements, 256 KiB) refuse the whole value. A reference to an entry that comes later in the file is
left out at first, and the entry is mapped once more at the end of the run, so a run that ends in
between finds it as an entry the file says something else of. `import.inspect` reads a file and lists
the names with how often each occurs and its shape, and can write a mapping file to begin from, never over
a file that is there, and for its owner alone where the system has file modes. An example keeps no
letter, no digit and no sign beyond ASCII of the value, and of a value of signs alone nothing. A key of
a value with parts is shown only when it looks like the name of a part (ASCII letters, digits, `_` and
`-`, at most 30) and more than half of the values with parts under the name have it, at least two;
otherwise it is masked like an example, for a list may be keyed by people's addresses.

*Aliases.* A mapping file with an anchor or an alias is refused before anything is made of it, because an
alias could make a small file large. The YAML reader finds them, not a look at the text: it reads
the file once with every `&` made a `*`. It takes an anchor's name and an alias's by one rule, and
elsewhere both signs are letters like any other, so the first anchor or alias there is becomes an alias
of nothing, and the reader ends there. Names that hold the signs (`Q &A`, `x *y`) are names.

*Old addresses* are redirects like any other, recorded as `address`:

| Old address | Leads to | When |
|---|---|---|
| of an entry | the item | the file says that it is published, and nothing here keeps it back; it is answered only to who may see the item here |
| `/path?p=12`, `/path?page_id=12` | the item | the file itself names the entry by it; stored as the source `/path?p=12` |
| of a term (`/category/<parents>/<slug>`, `/tag/<slug>`, `/<set>/<slug>`) | the term | the term was brought; `addresses.terms` names another first part |
| of an author (`/author/<login>`) | `<listing>/<account>` | the author is an account here, and a listing takes an author in its address (the only one, or `addresses.authors`) |
| of a year, month or day with posts | the page `addresses.dates` names | only when it is named: no page here takes a date |
| of a file, and of its own page | the file | it was brought |

An address with a query is looked up only for `p` and `page_id` with digits, by the whole path it was
kept under, so such a redirect takes over that very path and number and nothing else of this site. (It
does take that: a page at `/shop` does not get `/shop?p=2` when that is kept.) Only the function that
adds the number makes a source with a `?`: a path that holds a `?` or a `#`, however it is written, is
refused as a source, so it cannot pass for a numbered one without the checks of its path. A number
whose item the visitor may not see is as if it were not kept: the page answers, with the status, headers
and body it has for any other number, so counting through them tells nobody what is held back.

*Translations.* An entry whose terms give a language (`language`) and a group (`post_translations`) is
joined to the entry of its group in the site's language, as a translation of that item, when its
language is one of the site's, both go to one content type and the body fields used hold a value per
language. Values of shared fields stay the original's. In every other case it comes as an item of its
own, and the survey says how many do and why. The record names the translation; whatever names the entry
finds the item. A translation is published as the file says. When it is saved and its original is not
published here, so that nobody sees it yet, or when it is new and somebody changed the original here since,
that is among the entry's messages (`note`).

*Links of a menu* that an import made and nobody changed (title, target, place and parent, by digest)
follow the file in a later run; one that was changed or deleted here is left and told.

*What a rollback deletes*: what the run made, in the order links, redirects, entries, terms, files,
menus, each held to the version the import wrote and to nothing else referring to it
(`Writes::import_undo`). Entries of one run that refer to each other in a circle go one by one: the
one left is saved without the reference, and its record takes the new revision in that transaction. A link and a menu are asked again within the change that removes them. A file
is kept for `corlith_media::RECENT_CLAIM` after what showed it went, so the rollback waits that long for
those nothing else uses. What is kept keeps its record, so a later import does not make it again.

*In the administration* (`/admin/imports`, `import.administer`): the runs, their counts and messages,
and rolling one back. A run begins on the command line only. An export is often larger than an upload
may be, the media pipeline takes no XML and must not learn to, a run needs a mapping file and the
names of hosts, and it may take hours. A rollback needs nothing but the run: whoever may do it confirms
with their password, and a task of the server does it with that account's rights as they are at each
deletion. The task carries the credential epoch of the session that began it, and reads the account with
it before each deletion (`Invoker::account_now`): it ends when the account lost the permission or was
blocked, when its sessions were ended, and when its password or its two-step sign-in changed, by whomever.
It carries the key of that session too, which cannot be used as one, and ends when somebody ended just that
session (seventy-seventh review BR4): `session::end_stored` leaves a mark under that key for a day
(`ENDED_FOR`), in the transaction that deletes the session.
**Signing out in the one browser does not end it**, nor signing in anew there, nor a session that runs out:
these leave no mark and change no credentials, and the work was confirmed. So a browser that signed in
anew since then has another session, and ending that one does not end the work; ending all of them, or a new
password, does. The end is recorded in the audit log whatever ended it, with the
reason (`ended_early`): the lease allows that record, not the permission. What it kept, and that it
ended early, is written as messages (`kept`). If the server stops, the page says so after
thirty seconds, and it can be begun again.

*Bodies.* Parts are used when they lose nothing markup would keep, markup otherwise, and what
neither has (a short code, an unknown block) stays as text and is reported. Neither is trusted:
parts pass `corlith_composition::check`, markup the format's sanitiser, and both again on save.

*The file is hostile input.*

| Threat | What stops it |
|---|---|
| Entities, external or expanding | A document type is refused; only the five predefined and numeric references are resolved; the reader opens nothing |
| A file made to use memory | Streaming, one item at a time; limits on depth, one text, one item, the items, the terms, what the survey keeps, and the messages of a run. `tests/sample.rs` reads a long file and holds the reader to one entry at a time |
| Markup with scripts | The existing sanitiser and part checks; an importer has no path around the save |
| Control and direction characters shown in a terminal or the admin | `plain_line` on everything shown, and again as a message is stored |
| Making the server ask an address of the file's choosing | Nothing is asked without `--fetch-media`; then only hosts named with `--media-host` (whole host and port), through the guarded client packages use (`plugin_outside::ask_web`: public addresses only, the checked address is the one connected to, no redirects, the upload limit), and the bytes pass the upload pipeline |
| Taking over an account or an address | No account is made, an author is an account only by the operator's mapping; an address in use is never moved, and a redirect leads only to an item the run brought |
| A serialised value that makes an object, or one built to use memory | `values` knows no objects or references and bounds depth, elements and bytes; the length a text gives is checked against what is there before it is taken |
| A web or agent caller naming a file on the server | `run`, `inspect` and the `rollback` tool are on the command line only and refuse everyone but its operator; `status` and `messages` name unpublished items: they need the restricted `import.administer`, and refuse an agent whatever its token's scope and through whichever front it asks (`imports::by_a_person`, asked of the actor) |
| A stolen session, or a token, rolling an import back | The page's rollback is refused without a recent step-up of a signed-in session, and asks for `import.administer`, and whether the session's credentials are good still and nobody ended that session, again at each deletion |

## Testing

| Layer | Tooling |
|---|---|
| Rust unit | `#[cfg(test)]` beside the code |
| Rust integration | `tests/` per crate; `#[corlith_db::test]` gives each test its own database on the backend `TEST_DATABASE_URL` selects; `cargo xtask test-db` runs every crate's database tests on all four backends |
| HTTP end-to-end | the assembled axum app driven with `tower::ServiceExt::oneshot` |
| Plugin sandbox | real guest components from `examples/plugins`, including hostile ones (infinite loop, memory bomb, undeclared capability) |
| Frontend unit | Vitest + Testing Library |
| Browser end-to-end | Playwright against the full Docker stack |
| Accessibility | axe-core in a browser over every page (`frontend/e2e/a11y.spec.ts`; [Rendering and accessibility](#rendering-and-accessibility)) |
| Speed | statements and bytes per request and bytes per page against `xtask/perf/budget.toml` ([Performance](#performance)) |
| Privacy | `frontend/e2e/privacy.spec.ts` (a first visit sets no cookie but those of an account form, keeps nothing in the browser and asks no other host), `crates/corlith-cli/tests/personal_tables.rs` (every table is exported and erased, or says why not) |
| Coverage | `cargo llvm-cov` and Vitest coverage, thresholds enforced in CI |

`cargo xtask test` runs all of it.

## Packages and continuous improvement

Every user-facing feature beyond the kernel — a calendar, the visual page designer, a
comment system — is a **package**: an independently versioned plugin with its own manifest,
tests and changelog. The kernel stays small so packages can evolve without it.

**Versioning.** Packages use semantic versioning and declare the plugin API version they
target (`api_version`) and the packages they depend on, with version ranges:
`dependencies = { other = "^1.2" }`. Installed versions live side by side
(`<plugins dir>/<id>/<version>/`), so an upgrade is a pointer change and a rollback is the
same pointer moved back (`PluginManager::rollback`, `activate`, `versions`):

- Installing only moves forward: a version must be higher than every installed one, so
  whoever can feed the installer cannot downgrade a site to a vulnerable release. Going
  back is an explicit administrator action on a version that is still installed.
- A version that becomes active again gets back the capabilities it had only if they are a
  subset of what is granted now, and only if it declares no hook, route or permission the
  current version lacks; otherwise it needs review before it runs.
- The newest three versions are kept (configurable); the active and the previous-active
  version are never deleted.

**Dependencies.** A package enables only while every dependency is installed, enabled and
in range; disabling or uninstalling a dependency is refused while enabled packages depend
on it (the error lists them); an upgrade or rollback that would leave an enabled dependent
out of range, or stop a dependency it needs, is refused; cycles are refused when the
package that would close one is installed. At startup packages start dependencies first,
and a package whose dependency failed to start stays stopped. Dependencies grant nothing:
a dependent talks to its dependency only through hooks, exactly as to core, so the sandbox
boundary is unchanged. Package data written through `kv` and entities is owned by the
package id, not the version; a package that changes its data shape ships a forward
migration hook and must keep reading the previous shape for one major version.

**Verification of the security code.** The parsers and checks that face hostile input
(manifest, capabilities, archive unpacking, signatures, the outbound-destination check, UI
documents, the dependency resolver) have property tests against independent oracles, and
`crates/corlith-plugin/fuzz` holds `cargo-fuzz` targets for the manifest parser, the
unpacker and signature verification (see its README).

**Release channels.** A registry serves each package on two channels: `canary` and
`stable`. Sites choose a channel per package (default `stable`).

**Agent improvement loop.** Packages are improved continuously by AI agents on a schedule.
An agent run targets one package and one objective (a security review, a dependency
update, a feature from the package's backlog). Its output is a proposed new version, which
is released only if every gate passes:

1. it builds for `wasm32-wasip2` and the component validates against the plugin interface;
2. the package's own test suite passes, and the suite may not shrink — coverage of the
   package must not decrease;
3. the framework's sandbox conformance tests pass against the new build;
4. **capability diff** — a version that requests any capability, route or permission the
   previous version did not have is never released automatically; it waits for a human;
5. the public interface (hooks consumed/emitted, routes, data shapes) is diffed and the
   version bump must match the size of the change.

A version that passes is signed by the pipeline key and published to `canary`. Promotion to
`stable` happens after a soak period without regressions reported by canary sites. Every
agent-authored release records the objective, the model, and the diff in its changelog so
changes are auditable and revertible.

The agent never holds signing keys or registry credentials: it produces a proposal; the
pipeline, which runs the gates, is what signs and publishes.

**Rich interfaces.** Declarative `UiDocument` pages cover settings screens and simple tools.
Packages that need a full interactive interface (the designer, a calendar grid) ship a
frontend bundle that runs in a sandboxed, separate-origin frame with a strict content
security policy and no access to the admin session; it talks to its own package routes
through a narrow message bridge that attaches the user's permissions server-side. *(Planned;
not yet implemented.)*

## Site customization

A site owner can change any package, by hand or with an AI agent of their choosing, and
keep receiving upstream improvements. Git carries the history on both sides.

**Source-first packages.** A package's source of truth is a git repository; a release is a
signed tag. The registry maps a package id to its repository and tags. Prebuilt, signed
components are a cache of those tags, not a separate artefact.

**Site workspace.** Each installed package has a checkout with two branches:

- `upstream` — exactly the released tags, never edited locally;
- `site` — the site's customizations, branched from `upstream`.

A package nobody has customized runs straight from the upstream build. The first local
change creates `site`.

**Making a change.** The framework exposes the operations an author needs — scaffold,
build, run the package tests, validate the manifest, diff capabilities against what the
administrator granted, install to a preview environment — through the command line and
through a tool server that any agent can connect to. Each package carries a short agent
guide describing its structure and conventions. The built-in assistant is one client of
these tools; a user's own agent is another. Nothing in the flow is tied to one model
provider.

**Taking upstream changes.** When a new upstream release arrives it is merged into `site`.
The result passes through the same gates as an upstream release (build, tests, sandbox
conformance, capability diff) before it is activated. A merge conflict stops the update,
leaves the running version untouched, and is presented to the owner or their agent to
resolve.

**Trust.** A customized build is compiled locally and signed with the site's own key; it is
shown as locally modified in the admin. It runs in the same sandbox with the same granted
capabilities. A customization that needs a capability the administrator has not granted
does not activate until it is granted. Reverting a customization is a git revert followed
by the same gates.

**Contributing back.** Because `site` is an ordinary branch, a useful customization can be
offered upstream as a normal change proposal. *(This section is planned; not yet
implemented.)*

## Community and contribution

Anyone can create an account, publish packages and contribute to existing ones. The
community site runs on this framework, with the registry and contribution features
delivered as packages. *(Planned; not yet implemented.)*

- **Accounts.** Public registration with email verification and password reset. A
  contributor account can create a *publisher identity*, which owns one or more signing
  keys and can be shared by an organisation.
- **Namespaces.** A publisher claims package ids. Ids are first-come, with a reserved list
  and a dispute process; a package can be transferred or have maintainers added.
- **Publishing.** A release is a signed git tag pushed by a maintainer. The registry runs
  the release gates (build, tests, sandbox conformance, capability and interface diff)
  before listing it. Agent-authored and human-authored releases pass the same gates.
- **Contributing.** A change is proposed against a package's repository. The gates run on
  the proposal; maintainers — or, where the maintainers allow it, review agents — accept
  or reject it. Accepted contributors are credited in the release changelog.
- **Issues and security.** Each package has an issue tracker. Security reports are private
  by default, handled by a security team, and published as advisories that sites receive
  through their update channel.
- **Trust signals.** Package pages show the publisher, signing key history, requested
  capabilities, gate results, test coverage and install counts, so an administrator can
  judge a package before granting it anything.

## Reference site

The project's own public site — marketing pages, documentation, blog, changelog, and later
the community and registry pages — is built with the framework and kept in this
repository as the reference installation. It is the standing test of the public-facing
features: server-rendered pages, themes, media, page metadata and caching. *(Planned; not
yet implemented.)*

## Self-hosting

The framework is distributed for anyone to download and run: prebuilt binaries and a
container image, each published with checksums and signatures. A self-hosted site is
complete on its own — the package registry, update checks and agent-driven improvements
are opt-in services, and nothing contacts the project's infrastructure by default.

A new site is set up in the browser or from a script by `corlith setup` (below). Upgrading replaces
the binary and applies pending migrations after taking a backup. *(Release artefacts and upgrade
tooling are planned; today the backup is the operator's `corlith backup create`.)*

The simplest install is one container whose database is a SQLite file in its data volume
(the default `database.url`, `sqlite://storage/corlith.db`); Postgres, MySQL and MariaDB are
selected by setting `database.url` (see "Databases").

### Setting up a new site (`corlith setup`, `corlith_cli::setup`)

*(Written, awaiting independent verification.)* For a moment a site belongs to nobody: whoever is
first at its port could make themselves its administrator. So there is no such moment on a running
site.

**A command of its own.** `corlith serve` never offers setup, whatever it finds: no settings, an empty
database, one that does not answer. Setup is open only while somebody runs `corlith setup` on the
server, so no state a site can fall into (a restart, a lost settings file, an unreachable database)
opens it, and an attacker who can bring about such a state gains nothing. The command looks before it
listens, and refuses when

- the record of a finished setup is there (`.set-up` in the plugin directory; a server that finds an
  account on its site writes it too, so sites made on the command line have it);
- the database the settings name, or the default SQLite file, has an account, or content, files or an
  audit trail (`corlith_backup::in_use`, the question a restore asks). Where nobody has an account
  it says so, and how to make one;
- the database the settings name has tables of something else (in the default file the step
  "Database" refuses them);
- the database the settings name does not answer: nobody can say then whether it is a site's;
- a settings file is there that this setup did not write.

**Who may use it.** Whoever proves that they run the server, by a code of 80 random bits that is
written to the log and to `.setup-code` in the plugin directory (mode 0600 where the system has
modes). Until it is given, the port answers with one small page that asks for it (plain HTML, no
script) and, at every other address, `503` and "This site is not set up yet.": no version, no assets,
no settings, no hint of the database. Giving the code uses it up. It makes the browser the one that
sets the site up (a random cookie, `HttpOnly`, `SameSite=Strict`). From then on there is no code,
in the log or on the disk, until another browser is to take over: when the first asks for that
(`POST /setup/take-over`), or when somebody opens the page and the first has been silent for 15
minutes. Such a code works for 15 minutes; one nobody asked for goes as soon as the first browser is
back. A setup that nobody enters, or whose browser does nothing, ends by itself after four hours
(`--end-after`); requests of others do not keep it open.

| Threat | What stops it |
|---|---|
| A stranger reaches the port first | The code. Five wrong ones from one address (an IPv6 /64) close it to that address for 15 minutes, twenty from all of them replace the code, once in 15 minutes at most. The comparison takes the same time whatever is sent. Of wrong codes the log gets five lines in 15 minutes and then their number |
| A stranger behind the same proxy uses up the attempts | They can keep everybody who comes through that proxy out for as long as they go on. Not whoever is on the server: the right code counts from a loopback connection without a forwarding header (an SSH tunnel), whoever else is shut out. `http.trusted_proxies` tells the visitors apart. In a container the published port is not a loopback connection: there only the proxy setting or another way in helps |
| Somebody reads the log or the plugin directory later | There is a code in them only until it is used, and for 15 minutes while another browser may take over. Until the first browser is in, whoever can read them can be first |
| Another service under the same host name | It gets the holder's cookie, since cookies know no ports. Setup under a name of its own, or an SSH tunnel to a machine without others, avoids that |
| A page in the operator's browser posts to the setup (CSRF) | Every request that changes something needs an `Origin` that is the address in numbers (or `localhost`) it was sent to, or, under a name, one of the origins the setup has there: that of `app.base_url`, `https://` for a `--host`, and both at the port it listens on. Past the code the session's CSRF token as well, as on every page. An unknown origin is named in the log, five at most, with the option that allows it |
| A name that is made to point at the server (DNS rebinding) | The `Host` must be an address, `localhost`, the host of `app.base_url` or one given with `--host`. A page under another name gets the 503 and nothing else |
| The page is framed, or its answers are kept by a cache | The security headers of every page (`frame-ancestors 'none'`), `no-store` |
| Requests that never end, or fill the memory | A body of at most 64 KiB (the code: 1 KiB), paced as everywhere; no session before the code; the counts of attempts are bounded |
| A second setup in the same database | The gate: `governance::first_run` lets one run claim the site, and creates the first administrator only for that run and only while there is no account, under the site-wide lock |
| Setup opened again later | The refusals above; and when setup ends its router is dropped, not switched off |
| Secrets in the log or in the page | The code is the only one ever logged. Driver errors are put into plain words and logged without the password; the pages say only *that* a password was given; the administrator's password comes with the last step and is never kept |

What a stranger can do: see that a Corlith site is being set up there and whether somebody is at it,
and guess at 80 bits a few times. What the browser with the code can make the server do, by design:
connect to any host and port as a database (with answers that tell a refused login from silence),
read a configuration error of Corlith's own, and put the SQLite file wherever the server's account
can write. An operator who gives a public address (`http.bind`) over plain HTTP sends the code and the
passwords readable to whoever is on the way: setup says so. The default address is this machine's own.

**Authority.** The pages hold none: they collect answers, look into the database that is named without
changing it (`Db::connect_to_look`: an SQLite file is opened read-only, and a folder that is missing
is made by the last step only), and hand everything to the command, which acts as
the operator (`OperatorKey`) through the same function as `--non-interactive`
(`setup::work::perform`). One piece of work runs at a time.

**The order**, so that whatever stops it leaves nothing that looks finished:

1. every answer is checked, and the settings they make with the environment's are validated as
   `serve` will; that the settings file can be written is tried;
2. the database is opened and must be empty, a Corlith one nobody has used, or this setup's own from
   before (`.setup-run` in the plugin directory holds a random id, the database the same one);
3. migrations and modules; the claim; language, time zone, example items;
4. the settings file: whole or not at all, never over one that is there, owner-only, with a new
   `plugins.ledger_key` (kept in `.setup-run` until then, so that it is the same one after a stop).
   It always says `environment = "production"`, unless the environment names another kind; plain
   http is allowed in it where somebody accepted it, or where only this machine reaches the address.
   Settings the environment gives are not repeated in it, since it wins anyway;
5. the first administrator. **This is the moment the site exists**: from here on there is an account,
   and setup is over for good. The record of it follows. The gate refuses a setup that has ended also
   when all accounts are gone.

`--non-interactive` reports success on a site that is set up already only when the database its
answers (or the settings) name has an account. Its answers from the environment are text as it
stands there.

A failure before 5 leaves setup open: the person sees what to put right and tries again, or comes back
after a restart; the run's id lets it go on in the database it began. The answers live in the
command's memory: after a restart they are asked again, except those the settings file holds.

**Signing in.** The application is built, a one-time sign-in link is made for the new account by the
gate and used up inside the process through the site's own `/sign-in-link`, and the browser gets the
cookies that answer sets; setup has no sign-in of its own. When the site's address is not the one the
browser used, no link is made and it is sent to `/login` there: a token would end up in its history
and in the log of whatever answers. The same process goes on as `corlith serve`, on the
same socket. The dashboard then lists what is left (`first_steps`): two-step sign-in, mail, a first
item. Each goes away once it is done, and all of them after thirty days.

## Backups (`corlith-backup`)

*(Written, awaiting independent verification.)* `corlith backup create|verify|show|sanitise` and
`corlith restore`. Operator commands only: a backup carries everything past every permission, so no
tool, web API route or agent has it. For the operator: `docs/guide/self-hosting.md`, "Backups".

- **Layers.** `corlith_db::transfer` knows databases and nothing of backups: the tables a list of
  migrations leaves (`tables`), a read-only transaction that sees one moment
  (`Db::begin_snapshot`), a table's rows as typed `Cell`s in bounded batches (`Tx::stream_rows`),
  and new tables in place of the old with a transaction to fill them (`Db::begin_replacement`).
  `corlith-backup` has the archive, the rules and the work. The kernel adds the list of migrations
  (`AppBuilder::migrations`) and the audit record (`corlith_kernel::backup`).
- **Archive** (`seal.rs`, `archive.rs`, `rows.rs`). Outside: a header with 32 random bytes, then
  chunks of 64 KiB with 16 bytes of proof each. With a key: AES-256-GCM under
  HMAC-SHA-256(key, header), the nonce made of the chunk's number and whether it is the last, so
  chunks cut off, moved or taken from another archive do not open. Without: a truncated SHA-256
  over the same, against damage only. Inside: parts (tables, files, plugin files) in zstd frames of
  at most 1 MiB, each part with its length and SHA-256, and the manifest last. Rows are values by
  the types of the schema DSL, so nothing in them belongs to one database. Nothing is held whole
  in memory but one row, one frame and the manifest. A row is at most 256 MiB, above what any
  setting lets into one, and the JSON in it at most about 512 MiB once it is read (`rows.rs`): that
  is estimated from the text before anything is built, since a short text can become very much
  larger, and `create` refuses to write what would not be read, naming the row by its key. The manifest is at most 32 MiB, under
  the same estimate. Text from an archive reaches the terminal without control characters.
- **Every table is classified** (`tables.rs`): whether a backup carries it, and in a sanitised copy
  what becomes of each column; a table left out of the copy says whether that is because it may name
  people (`Emptied`) or because it is of no use there (`Unneeded`). `crates/corlith-cli/tests/backup.rs` fails for a table or column
  nobody classified; at run time such a table is carried in a backup and emptied in a copy. **A new
  table, or a column added to one, needs a line there.**
- **Restore trusts nothing in the archive.** Table and column names come from this release's
  migrations, never from the archive. The first pass reads all of it and checks digests, counts,
  types, lengths, missing values, storage keys and plugin paths before anything is written. An
  archive whose manifest says it becomes more than 1 GiB and a hundred times its own size needs
  `--any-size`; since the first pass holds the manifest against the contents, nothing larger than
  it says is written. Free space is not looked at: no storage but a local disk could say. The first
  pass, `verify` and `sanitise` read such an archive to its end, however long that takes.
- **An archive does not vouch for itself.** The head of the plugins' ledger (`.ledger-head`) is what
  a server's ledger key takes a ledger over by without asking (`adopt_ledger_key_at_startup`). It
  comes from an archive only where the site's own `backup.key` opened it (`Archive::own_key`, decided
  once, on the handle that is read from then on; a key named with `--key-file` that is another one
  does not count). Otherwise the server's head goes with the ledger it belonged to, none takes its
  place, and the adoption waits for the operator. `sanitise` asks the same, so a copy written with
  the site's key does not vouch for a foreign archive it was made from. Without a ledger key there
  is no adoption and a ledger runs as it is, so where nothing vouches for the ledger and the server
  has no key, the restore makes one (`Ledger::KeyMade`), before the database is written: at no
  moment is that ledger there without it. A ledger already written with a key that is not here holds
  the plugins by itself, and no key is made: the old site's belongs there.
- **Order of a restore.** Check; add files that are not there; lay plugins ready in a hidden
  directory; end all sessions; write the database in one transaction (on MySQL and MariaDB tables
  are made before it, and a failure then leaves them empty); only then replace files and plugins
  that were there. A failure takes back what was added and says what is left. Of the plugins, one
  that cannot be moved stops no other one; the old and the new ones that are not in their places
  are kept in `.replaced-…` and `.restore-…` until the next restore, which puts everything in place
  again and removes both, as it removes what a restore that was killed left.
- **Migrations.** The tables are those of the backup's own migrations. Later ones run at the next
  start, as in an upgrade. A backup with a migration this release does not know is refused.

### Backups on a schedule

*(Written, awaiting independent verification.)* `[backup.schedule]`: off until `when` is set. The kernel
has the settings' meaning, the records and what is said of them (`corlith_kernel::backup::schedule`);
`corlith_backup::schedule` has the job, as a module (`backup`) the command line adds to the application,
since the kernel cannot depend on the crate that writes archives.

- **One at a time.** A run takes the one `slot` of `scheduled_backups` (unique, null for all others) and
  says every thirty seconds that it is alive; after fifteen silent minutes, or when its own job is
  delivered again, it was killed and has failed. A tick that finds another at work is left out, as is one
  within thirty minutes of a good backup.
- **What counts.** The archive is written in `.corlith-backup-<run id>` beside the backups, verified,
  digested, and the digest recorded; then it is renamed to a name nothing has (a bucket: uploaded, and
  its size and both ends compared); then the record moves from `running` to `kept`. Only `kept` counts.
  A run that ends in another way after the digest was recorded takes its file back if it is there, and
  its record stays open (`cleared` is false): the next run looks once more, and adopts a file that matches
  its record, as it does for a server killed between the rename and the record (BT4). It asks the record
  first: a file whose record says `kept` stays, also when the database's answer was lost or another run
  adopted it, and so does one whose record cannot be read (BT15). An attempt that adopts the backup of an
  earlier attempt of its own job is done, and writes no other beside it (BT17). So no backup lies
  in the place without a record that will have it deleted, but for one that is there with other contents
  than were sent: the error names it, and it is left.
- **For a bucket** the archive is written in `work_dir`, by default `backup-work` beside
  `storage.files_dir`, never inside it: a web server set up to serve the files would serve the site's
  database (BT7).
- **A queue of its own** (`backups`, one at a time), so a backup of hours takes no worker from other jobs.
- **What is deleted.** Nothing before the new backup is `kept` and looked at in its place. Then, of the
  `kept` rows of this very place, those beyond `keep` or `keep_days`, never the one just made (after a
  clock was set back it is not the latest by date), if the file is a regular one of the
  recorded size and digest (a bucket: size and both ends, not to download it all). Otherwise the row
  becomes `changed` or `missing` and the file is left. No directory is listed to find something to delete;
  a run's own directory is emptied of the names a run writes, never recursively and never through a link.
- **After a restore** the table is empty (`Anew` in `tables.rs`): the old site's backups are not the new
  one's to delete, and a run that began before finds no record of itself and withdraws its file. The
  restore and a run also exclude each other by a lock file in `storage.files_dir` (`lock.rs`), on one
  server; a restore already requires that no server runs.
- **Where not.** `check_place` refuses, with links resolved, at the start and before each run, a directory
  inside what the site serves or keeps files in or below a name web servers use, and the media's bucket.
  With a bucket the directory the archive is written in is held to the same rule.
  Whether something else serves the place cannot be known here.
- **Unencrypted** whole backups are a configuration error without `unencrypted = true`. A sanitised one
  without `backup.key` is not encrypted and asks for no such setting. Either way the report says "not
  encrypted", with the number of those kept that are not (`doctor`, `site.status`, dashboard; BT6). The
  whole archive a sanitised one is made from is always encrypted, with a key of the moment if there is
  none.
- **Previews and maintenance.** The schedule is not in the preview's list, and the job looks itself, too.
  Maintenance defers it, and stops one at work.
- **Now**: `governance::operations::start_backup` (an administrator with the step-up, or the operator;
  audited `backup.start`) queues the schedule's own job, marked as asked for, which ignores only the
  thirty minutes. Its unique key lets one wait at a time, and the slot lets one run.
- **Listed**: `schedule::records`, the newest 100 runs, on the dashboard for holders of `site.status` (while
  a schedule is set up) and by `corlith backup list`; read only. A silent running one is shown as failed.
- **Who is mailed**: the administrators mail reaches, without those who turned it off for themselves
  (`choose_mail`, `off:<account>` in `backup_notices`, refused to the state tools); all of them when that
  would leave nobody (`PUT /admin/backups/notices`).
- **Said**: `doctor` (`backups`), `site.status`, the dashboard for holders of `site.status`, and mail to
  administrators after the last attempt, once a day at most, without the reason. `/healthz` says nothing:
  it is public. The bucket's credentials are taken out of every error before it is kept.

## Targets, sync and scaffolds (`corlith-cli`)

*(Written, awaiting independent verification.)* `corlith @NAME <command>`, `corlith targets`,
`corlith sync` and `corlith scaffold`. All of it is in the command line crate (`targets.rs`,
`remote.rs`, `sync.rs`, `scaffold.rs`): nothing in the server knows of targets. For the operator:
`docs/guide/self-hosting.md`, "Several environments".

- **The file is data somebody else may have written.** `corlith.targets.yml` stands beside the
  settings file and comes with the repository. It has a closed set of fields (kind, host, user,
  port, path, container, runtime, production) and nothing else is read: no option of `ssh`, no
  program, no secret. Host, user and container are held to letters, digits and a few signs, since a
  user's own `ssh` configuration may put them into a command (`ProxyCommand … %h`); a path begins
  with no dash and no tilde and has no control character. `local` is the site here and cannot be
  given another meaning. What the file still decides is *where* a command goes, so whoever may write
  it can point `@staging` at a server of their own: the questions name the place, and `ssh` asks
  about a host it does not know.
- **No local shell.** `ssh`, `docker` or `podman`, found on the `PATH`, is started with an argument
  vector. With `ssh` the other side has a shell, so everything it gets is one string made by one
  function (`remote::quote`). `ssh` runs with `-a -x` and without forwardings: a server that a command
  is run on gets no use of the operator's agent. Host key checking is left to the user's
  configuration, and no option about it is ever passed.
- **A production target is named, not nodded at.** A command that cannot be undone or changes who may
  do what asks for the target's name. `--yes` does not cover it, because it stands in scripts and
  shell histories that were written for another target; `--yes=<target>` does. Which commands these are comes
  from the tools' definitions, and for the other commands from one exhaustive `match`, so a new command does
  not compile until somebody has decided. One that this version does not know is asked about.
- **`sync` is `backup create`, `backup sanitise` and `restore`**, run by the sites themselves through a
  hidden command, `corlith transfer about|send|receive`; the machine in the middle passes bytes on
  and keeps none. The copy is made without personal data *at the source*, so that data never
  leaves it. The destination reads the whole archive, checks it, backs up what it has, says how to go
  back, and only then restores. It begins only on a word sent after the source ended well, so a sync
  killed before that changed nothing. From there on the restore is not stopped by a lost connection
  or by Ctrl-C: being told to stop and beginning to restore claim one atomic state, and whichever is
  second gives way.
- **The backups `sync` makes** get their name (`before-<time>.corlith`) once they are whole and the restore is
  about to begin. A list beside them (`made.json`: name, size, time) says which are `sync`'s; after a sync
  that ended well all but the newest three of those go, and nothing else ever does.
- **Whether a site is production** is said by the file *and* by the site (`app.environment`): either
  is enough to ask for the copy without personal data, and to refuse the site as a destination without
  `--into-production` and its name. A file that lies about it gains
  nothing with `sync`. For any other command only the file is asked here. Where it does not say production, a
  grave command goes with a hidden option that names the target, and the site there refuses it if it is
  production after all: so a wrong `production: false` takes nothing away. `targets --check` finds it.
  This rests on the site's own answer: it guards against a wrong file, not against a hostile site.
- **What the other side can do.** What it prints during a `sync` reaches the terminal without control
  characters, up to a thousand lines of each kind, printed as they come and never collected. How much it says it
  sends is held against a ceiling and the free space of the destination's disk before the first byte is
  written. Its archive is one nobody trusts (above, "Backups"): the content of the site that it
  replaces is the source's to choose, and that a copy has no personal data is the source's word. A command
  run at a target prints what it likes, as with `ssh` itself.
- **Nothing sent vouches for itself.** An archive of `transfer` is never encrypted (the transport is),
  so no `backup.key` opens it and `Archive::own_key` is false: the head of the plugins' ledger is
  passed over and its adoption waits for the operator, also between two sites with the same key.
- **Temporary archives** are in `sync/` beside `storage.files_dir` (0700), as private as the site's own
  data and on a disk with room for it. A lock there lets one transfer at a time be at work; what a
  killed one left is removed by the next, since the system gives the lock back.
- **Scaffolds** are made from what is tested here anyway: the theme `themes/harbour`, the plugin
  `examples/plugins/hello` (through the writer and the checks of `ai draft`), and for a content type
  the types of the entity crate. A file or directory that exists is never written over.

## Preview environments (`corlith preview`)

*(Written, awaiting independent verification.)* Somebody tries changes on a copy of the site, sees
what differs, and a person brings chosen changes to the live site. The copy is a whole site of its
own; what is new here is the point it was branched from, the comparison and the way back. The
command line (`corlith-cli`, `preview.rs`) makes, serves and removes previews; the kernel
(`corlith-kernel`, `preview/`) says what a site holds, compares and promotes, and holds back what a
preview must not do. For site builders: `docs/guide/previews.md`.

- **A preview is made with what exists.** `preview create` makes the copy `sync` makes, by the same
  function (a backup, then `backup sanitise`; `--whole` leaves personal data in), and restores it into
  an environment of its own: a SQLite file, a files directory and a plugin directory below
  `previews/<id>/` beside `storage.files_dir`. The operator may name another database with
  `--database-url-env VARIABLE`; it must hold nothing. Plugins are held as after any restore of an
  archive that nothing vouches for.
- **Known by a record.** `previews/<id>/preview.json` is written before anything else is made and
  says `ready` last. One that is not ready was stopped half way, and the next `create` removes it, as
  it does one that is over its age. A preview is removed by its record: its directory, and the tables
  of a named database that itself says (`kv`, `kernel/preview`) that it is this preview's. A
  directory without a record of its own id, and a link, are somebody's own. A named database that
  holds something and has no mark is one whose `create` was killed after the restore: it is not
  emptied, for whose it is cannot be known, and the record stays so that the copy is not forgotten
  (`--leave-database` lets go of it). A lock lets one command at
  a time make, remove or promote; another is held while a preview is served or worked in.
- **No other site runs on a preview's database.** The kernel refuses to start a site without
  `preview.name` on a database that carries the mark (`preview::refuse_marked`, before a migration is
  applied), since that database is emptied when the preview is over. `corlith preview adopt` makes it
  the site's own: it forgets the record first, then takes the mark off through the gate (audited,
  `preview.adopt`), so that a kill in between leaves the mark. Deleting asks the live environment's
  database for the mark as well and refuses when it is this preview's: the question goes to the
  database, for two addresses may lead to one. A backup is written of such a site and says that it is
  not recorded.
- **The settings are derived, never read.** An environment variable wins over a settings file, so a
  settings file for the preview would open the live database wherever the live site is configured by
  the environment. `corlith preview …` builds the preview's settings in memory from the built-in
  defaults, a list of settings taken from the live site, and the record. The list is closed: a setting
  added later, a secret among them, stays behind until somebody puts it on the list. The development server
  of the frontend, the render service and the web API are off; `--web-api` turns the last one on, is
  kept in the record, and takes the live site's limits of requests, never `api.cors_origins`.
- **Its secrets are its own.** Sessions, API tokens and two-step secrets are not in the copy, a
  ledger key is made by the restore, and `governance::forget_site_keys` takes every key the site keeps
  in its database out (`state::SITE_KEYS`), so that the preview makes new ones. The address is
  `http://<name>.localhost:<port>`, because browsers send a cookie to every port of a host; an address
  given with `--address` must have a host of its own.
- **No effect outside, held in the kernel** for every site with `preview.name`: mail goes to the log
  whatever transport there is, every request to another server through the site's way out
  (`plugin_outside::Outbound`: plugins, the catalogue, the check of links) is refused, no page is sent
  to the render service (`ssr.enabled` has no effect; the browser renders), only schedules on a list of housekeeping run, a request for another
  host is refused before a cookie is read, `robots.txt` refuses everything and every answer carries
  `X-Robots-Tag: noindex, nofollow`. One way out is not closed yet: a plugin call that outlives its
  application finds the site's context gone, and `KernelHost::outbound` (`host.rs`) then answers with
  the open network (ROADMAP). A server that runs stops when the preview's time is over; a job worker
  started with `preview run` does not. The administration says on every page that it is a preview.
- **The point of branching is two states.** `preview::state::State` holds digests: of each
  configuration document, of each part (title, published, key, stage, each field) of each content item
  and term, of each address and file. One is taken of the live site before the copy is written and one
  of the preview once it is made; both are kept beside the preview (`begun.json`). A part changed in
  the preview when its digest is not the one the preview began with, and on the live site likewise;
  an item is *both* when both changed something of it and they do not agree. That the two did not
  begin alike (personal data was taken out) is thereby no change, and what changes on the live site
  while the copy is written counts as a change of the live site.
- **The diff names, it does not quote.** Ids, types, stable keys, names of documents, fields and
  configuration values, counts. No title, value, path or file name is in it. Accounts, roles, plugins
  and their configuration, public cards and secrets are not compared, and it says so.
- **Promotion is a run of the ordinary services.** Configuration goes through the gate's import with
  `ImportScope::Exactly`, which names what each document held when the plan was made and refuses
  under the lock when one holds something else. Items go through the tools' saves: only the parts the
  preview changed, against the revision the plan read; a new item keeps its id, so references need no
  translation and a second run finds what the first one made. Documents that name items (menus,
  placements, `system.site`) come after the items. Each revision's log names the preview.
- **What a save becomes is in the plan.** Where the live type has review stages (the stages the plan
  itself brings counted), what is brought is a version in review: the plan says so, and the published
  state is left for a person. Where it has none and the preview's version waits in review, a change of
  a published item is left out, since the save would make it public. Documents that govern access carry
  a note of what they decide (`decides`; a test holds every configuration namespace to a decision).
- **A plan that is shown and then run.** The digest is over everything the run would do, the values
  and what they are written over included. `--dry-run` prints it, `--expect <digest>` runs exactly
  that, and fails when the plan is another one by now, an empty one included; at a terminal the plan is shown and `yes` asked for. A backup is written, then the plan is
  made again and must have the same digest.
- **What stops, and what is left.** A thing changed on both sides is not brought, also when it is
  named. Nor is a part whose value the copy had replaced, or one that holds a stand-in address, since
  the stand-in would take the address's place. A deletion is brought only with `--delete` and its whole
  name, held to the set the plan listed. Translations, addresses, files, stages, page metadata and
  changed keys are said and left for a person.
- **A kill in the middle** leaves what was already brought, each save in its own transaction, and an
  audit record `preview.promote` with the phase `started` and no other. The next diff finds the parts
  that came the same on both sides, and the next run brings the rest.
- **Agents** work over the web API of a preview made with `--web-api`, with a token made there, and read `preview.changes`: what was changed in
  the preview since it was made, of the configuration the token administers, the items it may view and
  the fields it may see. The tool knows nothing of the live site. The comparison with it, and
  promotion, are no tools and take no actor but the command line's operator, so no token, no page and
  no approval reaches them. The data policy (`[ai.data]`) covers what the site itself sends to a model;
  what an agent of somebody else's reads is bounded by its token's scope, as everywhere.

- **The page of previews reads files, not sites** (`Admin/Previews`, `preview::kept`; the restricted
  `previews.view`). The running site reads each record without the address of its database, and what
  `preview diff` last found (`compared.json`: names, no value, at most 500 changes, in the
  preview's directory for its owner alone), which is deleted once something was brought over. Comparing
  or promoting there would need the running site to open a second database with the password in
  `preview.json`, to run a second application over what somebody wrote in the preview, and to act with
  the operator's reach on a page's request: new trust, so it is a question for the owner (ROADMAP) and
  not built.

| Threat | What holds | Test |
|---|---|---|
| The page of previews gives away the password of a database, or names what its reader may not know | The address is not read; a restricted permission; names only | `the_previews_are_told_of_and_never_their_databases`, `a_comparison_is_kept_as_names_within_bounds_and_forgotten` |
| The live database is opened as the preview's, by an environment variable or a relative path | Settings derived in memory with absolute paths; nothing read from the environment | `a_preview_is_not_opened_by_the_live_sites_environment` |
| A secret or a signing key of the live site is in the preview | A closed list of settings; `forget_site_keys` | `a_preview_has_secrets_of_its_own` |
| The live site's session cookie comes to the preview, or the other way round | A host of its own; 421 for any other before a cookie is read | `a_preview_answers_at_its_own_host_only_and_to_no_search_engine`, `a_preview_is_reached_by_its_own_commands_and_at_its_own_host` |
| Mail, requests or scheduled work leave the preview | Held in the kernel over any transport given | `nothing_leaves_a_preview`, `no_schedule_of_a_preview_acts`, `a_preview_has_no_setting_that_leads_out_of_it` |
| The database of a preview became the live site's, and is emptied with the preview | The site does not start on a marked database; deleting asks the live site's database for the mark | `a_previews_database_that_became_the_sites_is_not_emptied`, `a_previews_file_that_became_the_sites_database_is_not_deleted` |
| A `create` that was killed leaves a copy nobody knows of | The record stays until the database is empty or let go of | `a_copy_that_was_never_marked_stays_listed` |
| What waits in review in the preview is public on the live site | Left out where the live type has no stages | `a_version_in_review_does_not_come_out_as_published` |
| A named database that holds something is overwritten | Refused unless it holds nothing | `a_named_database_is_taken_empty_and_left_empty` |
| `delete` removes what `create` did not make | Record of the same id, no link, the database's own mark | `only_what_create_made_is_deleted`, `a_named_database_is_taken_empty_and_left_empty` |
| A preview is removed under who works in it | A shared lock while it is used | `a_preview_in_use_is_not_deleted` |
| Personal data in the copy, in the states kept beside it or in the diff | The sanitised copy by default; digests; names only | `a_copy_has_no_personal_data_and_its_stand_ins_stay_there`, `changes_tried_in_a_preview_come_to_the_live_site` |
| A stand-in takes the place of an address on the live site | Such parts and values are refused | `a_copy_has_no_personal_data_and_its_stand_ins_stay_there` |
| Something else is run than was shown | The digest, checked again after the backup; each save held to what the plan read | `a_promotion_is_held_to_the_plan_that_was_shown`, `an_expected_plan_that_became_empty_is_refused`, `what_changed_since_the_plan_is_not_written_over` |
| Work on the live site is lost | A conflict stops the item, also when it is named | `a_conflict_stops_that_item_and_no_other` |
| A deletion nobody asked for | `--delete` with the whole name | `a_deletion_comes_only_by_its_name` |
| A run that is killed leaves a site nobody understands | Each save whole; the comparison goes on from there; the backup | `a_promotion_that_stopped_half_way_goes_on` |
| Accounts, roles or plugins come with the content | Not compared, no part of a plan | `authority_and_accounts_stay_in_the_preview` |
| An agent compares or promotes, or learns of what it may not see | The operator only; view and field access for `preview.changes` | `an_agent_reads_the_changes_it_may_see_and_brings_nothing`, `an_agent_works_in_a_preview_that_was_made_for_it` |

## The site-owner assistant (`corlith_ai::site_assistant`, `corlith_kernel::site_assistant`)

*First slice written, awaiting independent verification.* A person describes in plain language what
they want of their site and gets a plan of ordinary tool calls to read, change and carry out.

**The model never acts.** It is offered the tools of one written list (`offer.rs`), reading ones and
changing ones. A reading call is run by the ordinary executor; a changing call is checked and *written
down as a step*. The list is an allow-list: a tool added to the registry is not offered until somebody
puts it there, and a test holds the list as it is. Behind it stands a second line (`fit`, and
`Registry::draft`/`run_drafted`): a tool that changes authority or takes a secret is no step, listed or
not; one that destroys something is one only when it is listed as that (`Offer::Destroy`) and says so
itself (`Preview::destroys_as_a_step`): `type.remove_field` and `listing.delete`. A person is offered only
what they could call themselves.

**What destroys something is confirmed by itself.** Its step says in the site's words what is lost, with
the count of its dry run. `carry_out` takes the numbers of the steps that were confirmed one by one and
begins nothing while one is missing; the executor asks for the same confirmation again
(`run_drafted(…, confirmed)`), and the audit record of the run names them. Such a step is always held to
the dry run its person saw: one that would stand on an earlier step of the plan is refused, never checked
later (`plan::follows`, where items added to a type count as a change of what its fields hold).

**The person changes the plan by hand**: a step is taken out, moved, or given other values
(`remove_step`, `move_step`, `edit_step`). Each names the plan by its digest, makes a new plan, dry-runs
every step anew and forgets every confirmation. A value takes the place of one of its own kind that is
there; nothing is added, and the tool's input schema is checked again.

**The library's files** (`media.list`: id, name and size) are told only to a model that may have published
and unpublished content: a name says what a file is for before anything is published with it. Private
files, whose names may name people, are told only to one that may have `personal_data` too, and the answer
is stated to hold it. They are the person's own files, whatever they administer
(`Invoker::telling_a_model`). What visitors sent through a package is not among them: it waits outside the
library, and one that the package takes into it belongs to no account. Somebody who calls the tool
themselves, or by a token, sees what the library page shows them. That a file may be used in an item is decided where every save decides it.

**A conversation stays where it was held.** It keeps a digest of the provider's name, interface and
address (`Destination::address`). A message to another one begins a new conversation, which says why;
nothing said or drafted before goes there (BU7).

**What items say of files.** Where an item read for the model holds a private file, the words written
about it (`alt`, `title`, `description`) are told only to a model that may have `personal_data`, and the
answer is stated to hold it; any other gets the file's id alone (`Bench::private_files`; BU8).

**What the model reads.** The gateway's data policy decides, per class. Tools that answer with the
site's configuration are offered only to a model that may have `configuration`. Content is read as an
anonymous visitor, not as the person, unless the policy allows `unpublished_content`; items that are not
published are taken out once more, and the owner of an item always. Without drafts, one that is hidden
reads as one that is not there. A refusal that would tell of the site's state is given only to a model that
may have its configuration.

A step is dry-run as the person, so whether it fits may tell of drafts, types and fields. `plan::reads` says
which classes the dry run of a call may read; a model that may not have all of them gets one text whatever
was found, and the step is written down with its result for the person to see (BT2). A step that could not
be checked because of a fault is treated alike. What the person carried out, and that a step of it failed,
the model is told in the next turn: a person decided to try it. Each answer says which classes it
holds; the classes add up over the conversation and are stated with every request, so the gateway judges
what is really in it.

`personal_data` is stated for the names of private files, and for what items say of them, and nothing
else of the site. No type of the tree stores what
visitors sent as content items; a package that did would have it read as content, so its authors are told
not to (`docs/plugins/authoring.md`, "A person's data"; BT12).

| Threat | Answer |
|---|---|
| A text on the site, or in an answer of the model, orders the model to do something | It goes to the model between marks, as data. That is advice, not a guard. The guard: the model has nothing that acts, and nothing grave among what it can draft. The worst outcome is a wrong step, which the person reads (`an_order_found_on_the_site_ends_as_a_wrong_step_the_person_sees`) |
| The model describes a step as something else than it is | The person reads the site's own account: a sentence made of tool and input, **every** value of the input with invisible characters written out, what the dry run said, and what the site knows of the item (`told`). The model's words are shown in a region of their own, as text |
| Something runs that was not shown | The digest covers the conversation and each step's tool, input, dry run and what it stood on (`Preview::footing`: an item's revision, a menu's or a type's content). It is sent back to carry the plan out; every step is checked anew first, and when the digest is another one nothing runs and the plan as it is now is shown. A step that did not depend on another is then held to the dry run that was shown (`run_drafted`) |
| A step destroys more than the person read, or is agreed to in passing | Marked with the count of its dry run, which it is held to; refused after a step that changes that count; confirmed by its own number, asked for again by the executor (`a_step_that_destroys_is_marked_and_confirmed_by_itself`, `a_step_that_destroys_stands_before_what_changes_it`, `a_step_that_destroys_something_runs_only_confirmed`) |
| A step depends on an earlier one (a listing of a type the plan makes) | It cannot be dry-run before. It is marked as checked later; the person sees all of its input, and at its turn it is dry-run and held to that. Only a step whose names an earlier one changes gets this; any other failing step is refused at once, or shown as refused where the model may not know why. A field that the drafted type does not have, and an item of a drafted type its person would have no right to make, are found at once too |
| A step changes what a later one was checked against, and somebody else changes it in between (a plan updates an item and publishes it) | The later step is marked "checked, and again at its turn" (`again`). At its turn it is dry-run anew and held to that. If an earlier step of the plan wrote the same item or term, the new dry run must stand on the revision that step's answer says it made (`ItemChange::revision`, of the save itself, not of the item read afterwards; `plan::Written`), or the plan stops: nobody publishes unread what somebody else saved (BT3) |
| The rights of the person change meanwhile | Before each step the account is read again with the credentials of the session that began the run; blocked, signed out or without the right, it stops |
| Two windows, two servers, a double click | One row per account (`site_assistant_conversations`), taken by conditional updates with a lease only its holder knows. A plan is carried out once |
| Somebody else's conversation | There is no address that names one: every function works on the caller's own. Tokens, agents and unattended work are refused (`person_present`), so no model can approve a model |

**Failure.** The run is a task of its own, so a closed window does not end it. It stops at the first step
that fails; the ones after it are `not_run`, the ones before stay done. How far it is is written before
and after each step, and a long step renews the row's lease every five minutes, for two hours at most. After
a server that stopped, the lease runs out: the step it was at is
`unknown`, that is recorded, and nothing is repeated.

**Limits.** A turn: 16 requests to the model, 40 calls, 400,000 tokens, 8,000 tokens an answer, 24,000
bytes a tool's answer, 5 minutes. A plan: 20 steps, 32 KiB each. A conversation: 20 messages of 4,000
characters. A person: 500,000 tokens a day (UTC, `ai.site_assistant_daily_tokens`), booked before the turn at the most it can use and
corrected after it, so a turn that is broken off counts in full. The budgets of agents do not apply: no
agent gets here.

**Records.** `site_assistant.run` (the person, a plan id, the digest, the tools' names) is written before
the first step, or nothing runs; `site_assistant.outcome` says how far it came. Each step is recorded as
what it is, by the person, with `assistant_plan` in its summary, and a revision's log names the plan where
its hash covers it. Undo is the audit log's, per record. What the model wrote does not count as the
person's own promise to publish (`editorial::schedule`).

**What is kept.** What was said, the steps, and how far they came: never what the tools answered the
model. Deleted 24 hours after the last change, with the account, and by an erasure of personal data; part
of its export; in no backup.

**In a preview** there is no way to a model: its settings are a closed list without `ai`, and nothing
leaves it. The operator can lend it the live site's for one process (`preview serve --with-assistant`,
`preview run --with-assistant`); it is held in memory and written nowhere, and it is lent to this
assistant alone: the one for packages stays off there (`model_for_the_site_assistant_only`; BT1). The
preview counts the tokens of a day in its own database.

**Off** unless a provider is configured and `ai.site_assistant` is on; the restricted permission
`site_assistant.use`. While it is off the menu has no entry for it, and its page says how it is turned
on. The tools it brought along (`type.create`, `type.add_field`, `type.change_field`,
`type.remove_field`, `listing.create`, `listing.update`, `listing.delete`, `listing.list`,
`term.create_set`, `menu.create`, `menu.rename`, `media.list`) are ordinary ones with the permissions of the pages that do the same.

## Databases

Postgres (15+), MySQL (8.4+), MariaDB (10.11+) and SQLite (bundled) are supported; one
binary serves all of them and `database.url`'s scheme selects the backend. Design and the
per-database findings: [design/multi-database.md](design/multi-database.md).

- **One trust boundary.** Only `corlith-db` runs SQL. Everything else builds sea-query
  statements and runs them through `Db` / `Tx`; the workspace `clippy.toml` bans
  `sqlx::query*`, `sqlx::raw_sql`, `AssertSqlSafe` and custom expressions elsewhere, and a
  test checks every crate's sources. `Db` hides its pool (`Db::sqlx_pool` exists only for
  sqlx-based libraries: today to create the session table).
- **Shared transactions.** `Scope` is one open transaction that services built on a `Db`
  join (`UserService::on`, `RoleService::on`, `ConfigStore::on`, …): their own
  transactions become savepoints. Administration changes and subtype renames run this way,
  on one connection, committing as a whole.
- **Locks.** The migrator uses `pg_advisory_xact_lock`, `GET_LOCK` (MySQL/MariaDB) and
  `BEGIN IMMEDIATE` (SQLite); administration changes lock the `governance_lock` row inside
  their scope (SQLite: the scope's `BEGIN IMMEDIATE`). Lock order: the gate's row first, then
  content rows, and the `decision_epoch` row last, by gate changes and entity transactions alike
  (a transaction nested in the gate's leaves the epoch to the gate, which moves it once, at release).
  Slow work (argon2, compiling a trusted package, checking tokens) happens before the lock.

- **Work cut off.** A job out of time, an instance stopping or a visitor going away drops a
  future at an await, in the middle of a statement or a `BEGIN`. Every statement in a
  transaction, on every database, and every statement on the pool of MySQL and MariaDB marks its
  connection before it is sent and takes the mark back when it has ended
  (`crates/corlith-db/src/progress.rs`), so a connection that still has the mark was cut off.
  - *Transactions, on every database.* A `Tx` or `Scope` in which a statement was cut off
    (savepoints and nested transactions included) is given up: every later statement and the
    commit fail and say why, and all of it is rolled back. So a time limit around one statement
    of a transaction ends the transaction. Giving up the wait for a scope that another statement
    is using cuts nothing off.
  - *MySQL and MariaDB.* The driver (sqlx 0.9.1) loses its place in what the server sends when it
    is cut off while it prepares a statement or between a packet's header and its content (any
    large row), and then takes content for protocol. So a caller that goes away does not cut the
    driver off: each statement runs in a task of its own that owns the connection, and the caller
    only waits for it. The statement runs to its end, then its transaction is rolled back and the
    connection goes back to the pool. Until then it keeps its place, so the server has no more
    sessions of a pool than `database.max_connections`, also when many statements are given up
    while they wait for a lock.
  - *Its limit.* A statement nobody waits for may go on for ten seconds longer than the server
    lets one wait for a row lock (`innodb_lock_wait_timeout`, read at the start), for a minute at
    least and ten at most; where its work was allowed longer waits, by the time it said it may take
    (`corlith_core::deadline`) or by `bound_lock_waits`, ten seconds longer than those. The
    `ROLLBACK` of a dropped transaction has the same limit. While the
    pool closes it is five seconds. Past it the connection is closed under the statement and the
    place is free, so none is lost to a server that stopped answering. Only such a statement goes
    on at the server outside the pool's count.
  - *A statement the server ends* by the time of its work has run to its end, as one that failed:
    its connection has no mark and stays. The transaction is given up all the same (`Tx::note`).
    That limit does not replace the one above: most work names no time, and MySQL has none for a
    statement that writes, but for its lock waits.
  - *A connection with the mark is never used again.* What still leaves one is that limit, a
    runtime that ends, and a connection that failed. It is closed, logged as a warning ("closing a
    database connection instead of giving it back") and counted on `/healthz`.
  - *PostgreSQL and SQLite.* The drivers keep their place, and finish or roll back what was
    under way.

  These statements carry no mark, each for its own reason. Whoever adds one beside them must
  know which holds for it:
  - statements on the pools of PostgreSQL and SQLite, and `BEGIN`, `COMMIT` and `ROLLBACK` there:
    the driver recovers, and no later statement depends on one on the pool;
  - the migration lock on PostgreSQL: it belongs to the transaction, which is dropped with it. (On
    MySQL and MariaDB the migrator's statements are marked, and its connection, which holds the
    lock, is closed after its use, however that ends);
  - the question for the server's version and lock wait at connect: the pool is dropped with it;
  - the pool's own statements, as it opens a connection, hands it out and takes it back: sqlx drops
    the connection when they are cut off. They end in a moment, and so does the session;
  - statements on the raw pool: creating the session table at a start, `db harden` from the command
    line, and the test helpers. For these there is a second line: a MySQL connection given back
    that does not answer within five seconds is closed, with a warning in the log, and each one is
    handed out after a `ROLLBACK`, because the driver leaves a transaction open whose `BEGIN` was
    cut off (`Db::connect_mysql`).

  `crates/corlith-db/tests/cut_off.rs` cuts work off at every await, on every database.

- Schema changes are written once in a database-neutral form and rendered per database.
- Queries are built through one layer that knows each database's dialect. Field
  conditions on entity data go through a per-database JSON expression layer; callers never
  write database-specific SQL.
- Features that differ between databases — the migration lock, case-insensitive
  uniqueness, session storage — each have one abstraction with an implementation per
  database.
- The integration test suite runs against every supported database in CI. A feature that
  cannot be made to work on one of them is not merged.
- SQLite makes a single-file, no-server install possible and is the default for the
  download-and-run path; Postgres remains the recommendation for larger sites and hosting.

## Package upgrades and core compatibility

**Upgrades are automatic by default.** A new version of an installed package, signed by its
pinned publisher and needing no review, activates without administrator action. The
exception is a package that supplies security-relevant hooks (access, query restriction,
validation, veto): its upgrades are staged and wait for approval, because a faulty or
malicious update to such a package changes who can see or change content. The policy is
one setting (`plugins.install_gate`: `auto`, `stage_security_critical`, `stage_all`).

**Compatibility with the framework core.** Packages and the core release on different
schedules, so a package can fall behind. *(Planned; the interface-version check exists
today, the rest does not.)*

- A package declares the range of core versions and the plugin interface version it
  supports. The registry records, per package version, which core versions it was tested
  against by the release gates.
- **Before a core upgrade** the site produces a compatibility report: every installed
  package is classified as compatible, compatible with warnings (uses something
  deprecated), or incompatible, with the package version that fixes it where one exists.
  Upgrading the core with incompatible packages requires an explicit decision per package.
- **After a core upgrade** an incompatible package does not run. If it supplies
  security-relevant hooks it is held with denying placeholders rather than silently
  removed, so its restrictions do not lapse.
- **Warnings** appear in the admin, the command line and the update channel as soon as a
  package uses a deprecated part of the interface, with the release in which it stops
  working, so administrators and package maintainers have the whole deprecation window.
- **Keeping packages current is part of the improvement loop.** When the core publishes a
  release candidate, the agent pipeline rebuilds and tests every registry package against
  it and proposes compatibility updates before the core release ships.
